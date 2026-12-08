//! Independent checks of transaction admission and the Amsterdam gas meter.

use alloy_consensus::{
    EMPTY_OMMER_ROOT_HASH, EthereumTxEnvelope, Header, Receipt, ReceiptEnvelope, Transaction,
    TrieAccount, TxEip1559, TxEip2930, TxEip4844, TxEip7702, TxLegacy, TxType, proofs,
    transaction::{Recovered, SignerRecoverable},
};
use alloy_eips::{
    Decodable2718, Encodable2718, Typed2718,
    eip1559::BaseFeeParams,
    eip4844::DATA_GAS_PER_BLOB,
    eip4895::Withdrawal,
    eip7840::BlobParams,
    eip7928::{
        ITEM_COST, compute_block_access_list_hash_with_buf, total_bal_items,
        validate_block_access_list,
    },
};
use alloy_primitives::{Address, B64, B256, Bloom, Bytes, U256, logs_bloom};
use evm2::{
    BaseEvmTypes, Evm, Precompiles, SpecId, TxResult, Version,
    bytecode::Bytecode,
    env::BlockEnv,
    ethereum::{LazyTxEip7702, TxEnvelope, ethereum_tx_registry, initial_gas_and_reservoir},
    evm::{AccountInfo, InMemoryDB, PendingState},
    interpreter::{GasTracker, InstrStop},
    registry::HandlerError,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Read},
};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    SetCode {
        fork: String,
        sender: Address,
        block_gas_limit: u64,
        base_fee: U256,
        #[serde(default)]
        beneficiary: Address,
        accounts: Vec<Account>,
        inspect: Vec<Address>,
        tx: Box<TxEip7702>,
    },
    #[serde(alias = "amsterdam_transaction")]
    AmsterdamDynamicFee {
        sender: Address,
        block_gas_limit: u64,
        base_fee: U256,
        #[serde(default = "default_blob_base_fee")]
        blob_base_fee: U256,
        #[serde(default)]
        beneficiary: Address,
        accounts: Vec<Account>,
        inspect: Vec<Address>,
        #[serde(default)]
        envelope: EnvelopeKind,
        tx: Value,
    },
    #[serde(alias = "amsterdam_block")]
    AmsterdamDynamicFeeBlock {
        block_gas_limit: Option<u64>,
        header_gas_used: Option<u64>,
        #[serde(default)]
        header_state_root: Option<B256>,
        #[serde(default)]
        header_receipts_root: Option<B256>,
        #[serde(default)]
        header_logs_bloom: Option<Box<Bloom>>,
        #[serde(default)]
        header_withdrawals_root: Option<B256>,
        #[serde(default)]
        header_blob_gas_used: Option<u64>,
        #[serde(default)]
        system_calls: bool,
        #[serde(default)]
        check_access_list: bool,
        #[serde(default)]
        withdrawals: Vec<Withdrawal>,
        base_fee: Option<U256>,
        blob_base_fee: Option<U256>,
        beneficiary: Option<Address>,
        headers: Option<Box<BlockHeaders>>,
        accounts: Vec<Account>,
        inspect: Vec<Address>,
        transactions: Option<Vec<DecodedMessage>>,
        wire_transactions: Option<Vec<Bytes>>,
    },
    AmsterdamHeader {
        parent: Box<Header>,
        header: Box<Header>,
    },
    Reservoir {
        limit: u32,
        intrinsic: u32,
        charges: Vec<Debit>,
    },
    NestedReservoir {
        limit: u32,
        intrinsic: u32,
        actions: Vec<FrameAction>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockHeaders {
    parent: Header,
    header: Header,
    #[serde(default)]
    recent_hashes: BTreeMap<String, B256>,
}

#[derive(serde::Serialize)]
struct HeaderCheck {
    valid: bool,
    parent_hash: B256,
    base_fee: u64,
    excess_blob_gas: u64,
    blob_base_fee: U256,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecodedMessage {
    sender: Address,
    #[serde(default)]
    envelope: EnvelopeKind,
    tx: Value,
}

struct WireBlock {
    root: B256,
    fields: Vec<Value>,
}

/// Transactions with their recovered senders, in block order.
type SenderTransactions = Vec<(Option<Address>, TxEnvelope)>;

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EnvelopeKind {
    Legacy,
    AccessList,
    #[default]
    DynamicFee,
    Blob,
    SetCode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Account {
    address: Address,
    nonce: u64,
    balance: U256,
    code: Bytes,
    #[serde(default)]
    storage: Vec<(U256, U256)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Debit {
    Execution(u32),
    State(u32),
    Refill(u32),
    Rollback(()),
}

pub(super) fn replay() -> Result<Value, String> {
    let mut bytes = Vec::new();
    io::stdin().lock().take(131_073).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > 131_072 {
        return Err("transaction replay request exceeds 128 KiB".into());
    }
    match serde_json::from_slice(&bytes).map_err(|e| e.to_string())? {
        Input::SetCode {
            fork,
            sender,
            block_gas_limit,
            base_fee,
            beneficiary,
            accounts,
            inspect,
            tx,
        } => {
            if accounts.len() > 32
                || inspect.len() > 32
                || tx.authorization_list.len() > 16
                || tx.input.len() > 4096
                || tx.access_list.len() > 32
                || accounts.iter().any(|a| a.code.len() > 4096 || !a.storage.is_empty())
            {
                return Err("transaction replay fixture exceeds limits".into());
            }
            let spec = super::world::spec(&fork)?;
            let mut evm =
                transaction_evm(spec, block_gas_limit, base_fee, U256::ONE, beneficiary, accounts);
            let tx = LazyTxEip7702::from_signed_authorizations(*tx);
            let recovered = tx.authorizations().map(|auth| auth.authority()).collect::<Vec<_>>();
            let tx = Recovered::new_unchecked(TxEnvelope::Eip7702(tx), sender);
            let result = match evm.transact(&tx) {
                Ok(executed) => executed.commit(),
                Err(error) => {
                    return Ok(json!({
                        "admitted":false,"reason":error.to_string(),"authorities":recovered,
                    }));
                }
            };
            let cache = &evm.overlay_db().cache;
            let accounts = inspect
                .iter()
                .map(|address| {
                    cache.accounts.get(address).and_then(Option::as_ref).map(|account| {
                        let code = account
                            .code
                            .as_ref()
                            .or_else(|| cache.contracts.get(&account.code_hash));
                        json!([
                            account.nonce,
                            code.map(|code| code.original_byte_slice()).unwrap_or_default()
                        ])
                    })
                })
                .collect::<Vec<_>>();
            let balance = |address: &Address| {
                cache
                    .accounts
                    .get(address)
                    .and_then(Option::as_ref)
                    .map_or(U256::ZERO, |account| account.balance)
            };
            Ok(json!({"admitted":true,"success":result.status,"output":result.output.to_vec(),
                "authorities":recovered,
                "spent":result.total_gas_spent,"refund":result.refunded,"accounts":accounts,
                "floor_gas":result.floor_gas,"gas_used":result.tx_gas_used(),
                "execution_gas":result.execution_gas_spent(),"state_gas":result.state_gas_spent(),
                "sender_balance":balance(&sender),"beneficiary_balance":balance(&beneficiary)}))
        }
        Input::AmsterdamDynamicFee {
            sender,
            block_gas_limit,
            base_fee,
            blob_base_fee,
            beneficiary,
            accounts,
            inspect,
            envelope,
            tx,
        } => {
            let tx = decode_envelope(envelope, tx)?;
            check_amsterdam_fixture(&accounts, &inspect, [&tx])?;
            let mut evm = transaction_evm(
                SpecId::AMSTERDAM,
                block_gas_limit,
                base_fee,
                blob_base_fee,
                beneficiary,
                accounts,
            );
            let Some(result) = transact_amsterdam(&mut evm, sender, tx)? else {
                return Ok(json!({"admitted": false}));
            };
            Ok(dynamic_observation(&evm, &result, sender, beneficiary, &inspect))
        }
        Input::AmsterdamDynamicFeeBlock {
            block_gas_limit,
            header_gas_used,
            mut header_state_root,
            mut header_receipts_root,
            mut header_logs_bloom,
            mut header_withdrawals_root,
            mut header_blob_gas_used,
            system_calls,
            check_access_list,
            withdrawals,
            base_fee,
            blob_base_fee,
            beneficiary,
            headers,
            accounts,
            inspect,
            transactions,
            wire_transactions,
        } => {
            if (system_calls || check_access_list) && headers.is_none() {
                return Err("Amsterdam system calls and access-list checks require headers".into());
            }
            if transactions.as_ref().is_some_and(|rows| rows.len() > 16)
                || wire_transactions.as_ref().is_some_and(|rows| rows.len() > 16)
                || withdrawals.len() > 16
            {
                return Err(
                    "Amsterdam block fixture supports at most 16 messages and 16 withdrawals"
                        .into(),
                );
            }
            let (transactions, wire) = match (transactions, wire_transactions) {
                (Some(rows), None) => {
                    let decoded = rows
                        .into_iter()
                        .map(|row| Ok((Some(row.sender), decode_envelope(row.envelope, row.tx)?)))
                        .collect::<Result<Vec<_>, String>>()?;
                    (decoded, None)
                }
                (None, Some(raw)) => {
                    let (decoded, wire) = decode_wire_block(&raw)?;
                    (decoded, Some(wire))
                }
                _ => return Err("supply exactly one transaction list".into()),
            };
            let observe = |mut result: Value| {
                if let Some(wire) = &wire {
                    result["wire_fields"] = json!(wire.fields);
                    if result["admitted"] == true {
                        result["transactions_root"] = json!(wire.root);
                    }
                }
                Ok(result)
            };
            if withdrawals.iter().any(|withdrawal| withdrawal.amount == 0)
                || withdrawals
                    .windows(2)
                    .any(|pair| pair[0].index.checked_add(1) != Some(pair[1].index))
            {
                return observe(json!({"admitted": false}));
            }
            check_amsterdam_fixture(&accounts, &inspect, transactions.iter().map(|row| &row.1))?;
            let mut header_transactions_root = None;
            let mut header_requests_hash = None;
            let mut header_access_list_hash = None;
            let (block_gas_limit, header_gas_used, mut evm) = if let Some(headers) = headers {
                if block_gas_limit.is_some()
                    || header_gas_used.is_some()
                    || base_fee.is_some()
                    || blob_base_fee.is_some()
                    || beneficiary.is_some()
                    || header_state_root.is_some()
                    || header_receipts_root.is_some()
                    || header_logs_bloom.is_some()
                    || header_withdrawals_root.is_some()
                    || header_blob_gas_used.is_some()
                {
                    return Err("headers replace the separate block fields".into());
                }
                let BlockHeaders { parent, header, recent_hashes } = *headers;
                let history_count = recent_hashes.len();
                let recent_hashes = recent_hashes
                    .into_iter()
                    .map(|(number, hash)| {
                        Ok((number.parse::<u64>().map_err(|e| e.to_string())?, hash))
                    })
                    .collect::<Result<BTreeMap<_, _>, String>>()?;
                if recent_hashes.len() != history_count {
                    return Err("duplicate recent block number".into());
                }
                let checked = replay_header(&parent, &header)?;
                if !checked.valid
                    || recent_hashes.keys().any(|&number| {
                        number >= parent.number || header.number.saturating_sub(number) > 256
                    })
                {
                    return observe(json!({"admitted": false}));
                }
                header_transactions_root = Some(header.transactions_root);
                header_state_root = Some(header.state_root);
                header_receipts_root = Some(header.receipts_root);
                header_logs_bloom = Some(Box::new(header.logs_bloom));
                header_withdrawals_root = header.withdrawals_root;
                header_blob_gas_used = header.blob_gas_used;
                let mut evm = transaction_evm(
                    SpecId::AMSTERDAM,
                    header.gas_limit,
                    U256::from(checked.base_fee),
                    checked.blob_base_fee,
                    header.beneficiary,
                    accounts,
                );
                if replay_state_root(&evm) != parent.state_root {
                    return observe(json!({"admitted": false}));
                }
                evm.set_block(BlockEnv::<BaseEvmTypes> {
                    number: U256::from(header.number),
                    timestamp: U256::from(header.timestamp),
                    prevrandao: U256::from_be_bytes(header.mix_hash.0),
                    slot_num: U256::from(header.slot_number.unwrap_or_default()),
                    ..*evm.block()
                });
                let database = evm.overlay_db_mut();
                for distance in 0..256u64 {
                    if let Some(number) = parent.number.checked_sub(distance) {
                        let hash = if distance == 0 {
                            checked.parent_hash
                        } else {
                            recent_hashes.get(&number).copied().unwrap_or_default()
                        };
                        database.insert_block_hash(&U256::from(number), &hash);
                    }
                }
                if check_access_list {
                    evm.state_mut().enable_bal_builder();
                    header_access_list_hash = header.block_access_list_hash;
                }
                if system_calls {
                    let beacon = header.parent_beacon_block_root.ok_or("missing beacon root")?;
                    super::amsterdam_system::before_transactions(
                        &mut evm,
                        beacon,
                        checked.parent_hash,
                    )?;
                    header_requests_hash = header.requests_hash;
                }
                (header.gas_limit, header.gas_used, evm)
            } else {
                let limit = block_gas_limit.ok_or("missing block_gas_limit")?;
                let used = header_gas_used.ok_or("missing header_gas_used")?;
                let evm = transaction_evm(
                    SpecId::AMSTERDAM,
                    limit,
                    base_fee.ok_or("missing base_fee")?,
                    blob_base_fee.unwrap_or_else(default_blob_base_fee),
                    beneficiary.unwrap_or_default(),
                    accounts,
                );
                (limit, used, evm)
            };
            let mut execution = 0u64;
            let mut state = 0u64;
            let mut cumulative = 0u64;
            let mut blob_gas_used = 0u64;
            let transaction_count = transactions.len();
            let mut receipts = Vec::with_capacity(transaction_count);
            let mut envelopes = Vec::with_capacity(transaction_count);
            let mut logs = Vec::new();
            for (sender, tx) in transactions {
                let Some(sender) = sender else { return observe(json!({"admitted": false})) };
                let limit = tx.gas_limit();
                let tx_type = TxType::try_from(tx.ty()).map_err(|error| error.to_string())?;
                blob_gas_used += tx
                    .blob_versioned_hashes()
                    .map_or(0, |hashes| (hashes.len() as u64) * DATA_GAS_PER_BLOB);
                // Amsterdam checks all three block gas budgets independently.
                if limit.min(evm.version().tx_gas_limit_cap)
                    > block_gas_limit.saturating_sub(execution)
                    || limit > block_gas_limit.saturating_sub(state)
                    || blob_gas_used > 21 * DATA_GAS_PER_BLOB
                {
                    return observe(json!({"admitted": false}));
                }
                if check_access_list {
                    evm.state_mut().bump_bal_index();
                }
                let Some(result) = transact_amsterdam(&mut evm, sender, tx)? else {
                    return observe(json!({"admitted": false}));
                };
                execution += result.execution_gas_spent();
                state += result.state_gas_spent();
                cumulative += result.tx_gas_used();
                let mut receipt = dynamic_receipt(&result);
                receipt["cumulative_gas"] = json!(cumulative);
                receipt["envelope_type"] = json!(tx_type as u8);
                receipts.push(receipt);
                logs.extend(result.logs.iter().cloned());
                envelopes.push(ReceiptEnvelope::from_typed(
                    tx_type,
                    Receipt {
                        status: result.status.into(),
                        cumulative_gas_used: cumulative,
                        logs: result.logs,
                    }
                    .with_bloom(),
                ));
            }
            let gas_used = execution.max(state);
            if check_access_list {
                evm.state_mut().bump_bal_index();
            }
            apply_withdrawals(&mut evm, &withdrawals)?;
            let requests_hash = if system_calls {
                let Some(hash) = super::amsterdam_system::after_withdrawals(&mut evm, &logs)?
                else {
                    return observe(json!({"admitted": false}));
                };
                Some(hash)
            } else {
                None
            };
            let withdrawals_root = proofs::calculate_withdrawals_root(&withdrawals);
            let state_root = replay_state_root(&evm);
            let receipts_root = proofs::calculate_receipt_root(&envelopes);
            let bloom = logs_bloom(&logs);
            let transactions_root = wire.as_ref().map(|wire| wire.root);
            let access_list = evm.overlay_db_mut().bal_context.take_alloy_bal();
            let mut access_list_rlp = Vec::new();
            let access_list_hash = if let Some(list) = &access_list {
                validate_block_access_list(list, transaction_count)
                    .map_err(|error| error.to_string())?;
                if total_bal_items(list) > block_gas_limit / ITEM_COST as u64 {
                    return observe(json!({"admitted": false}));
                }
                Some(compute_block_access_list_hash_with_buf(list, &mut access_list_rlp))
            } else {
                None
            };
            let header_matches = gas_used == header_gas_used
                && header_state_root.is_none_or(|expected| expected == state_root)
                && header_receipts_root.is_none_or(|expected| expected == receipts_root)
                && header_logs_bloom.is_none_or(|expected| *expected == bloom)
                && header_withdrawals_root.is_none_or(|expected| expected == withdrawals_root)
                && header_blob_gas_used.is_none_or(|expected| expected == blob_gas_used)
                && transactions_root.is_none_or(|root| {
                    header_transactions_root.is_none_or(|expected| root == expected)
                })
                && header_requests_hash.is_none_or(|expected| requests_hash == Some(expected))
                && header_access_list_hash
                    .is_none_or(|expected| access_list_hash == Some(expected));
            let mut observation = json!({
                "admitted": true,
                "execution_gas": execution,
                "state_gas": state,
                "cumulative_gas": cumulative,
                "header_gas_used": gas_used,
                "header_matches": header_matches,
                "state_root": state_root,
                "receipts_root": receipts_root,
                "logs_bloom": bloom,
                "withdrawals_root": withdrawals_root,
                "blob_gas_used": blob_gas_used,
                "receipts": receipts,
                "accounts": dynamic_accounts(&evm, &inspect)
            });
            if let Some(hash) = requests_hash {
                observation["requests_hash"] = json!(hash);
            }
            if let Some(list) = access_list {
                observation["block_access_list_hash"] = json!(access_list_hash);
                observation["block_access_list_items"] = json!(total_bal_items(&list));
                observation["block_access_list"] = json!(list);
                observation["block_access_list_rlp"] = json!(Bytes::from(access_list_rlp));
            }
            observe(observation)
        }
        Input::AmsterdamHeader { parent, header } => Ok(json!(replay_header(&parent, &header)?)),
        Input::NestedReservoir { limit, intrinsic, actions } => nested(limit, intrinsic, actions),
        Input::Reservoir { limit, intrinsic, charges } => {
            if charges.len() > 64 {
                return Err("gas replay permits at most 64 charges".into());
            }
            let Some(mut gas) = begin(limit, intrinsic) else {
                return Ok(Value::Null);
            };
            let snapshot = |meter: &GasTracker| {
                json!([
                    meter.remaining(),
                    meter.reservoir(),
                    meter.state_gas_spent(),
                    meter.state_gas_spilled()
                ])
            };
            let mut trace = vec![snapshot(&gas)];
            for charge in charges {
                if charge.apply(&mut gas).is_err() {
                    trace.push(Value::Null);
                    break;
                }
                trace.push(snapshot(&gas));
            }
            Ok(json!(trace))
        }
    }
}

fn decode_envelope(kind: EnvelopeKind, tx: Value) -> Result<TxEnvelope, String> {
    match kind {
        EnvelopeKind::Legacy => serde_json::from_value::<TxLegacy>(tx).map(TxEnvelope::Legacy),
        EnvelopeKind::AccessList => {
            serde_json::from_value::<TxEip2930>(tx).map(TxEnvelope::Eip2930)
        }
        EnvelopeKind::DynamicFee => {
            serde_json::from_value::<TxEip1559>(tx).map(TxEnvelope::Eip1559)
        }
        EnvelopeKind::Blob => {
            serde_json::from_value::<TxEip4844>(tx).map(|tx| TxEnvelope::Eip4844(tx.into()))
        }
        EnvelopeKind::SetCode => serde_json::from_value::<TxEip7702>(tx)
            .map(|tx| TxEnvelope::Eip7702(LazyTxEip7702::from_signed_authorizations(tx))),
    }
    .map_err(|error| error.to_string())
}

fn decode_wire_block(raw: &[Bytes]) -> Result<(SenderTransactions, WireBlock), String> {
    let wires = raw
        .iter()
        .map(|raw| {
            let tx = EthereumTxEnvelope::<TxEip4844>::decode_2718_exact(raw)
                .map_err(|error| error.to_string())?;
            if tx.encoded_2718() != raw.as_ref() {
                return Err("noncanonical EIP-2718 envelope".into());
            }
            Ok(tx)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let root = proofs::calculate_transaction_root(&wires);
    let mut fields = Vec::with_capacity(wires.len());
    let mut decoded = Vec::with_capacity(wires.len());
    for tx in wires {
        let (envelope, contents) = match &tx {
            EthereumTxEnvelope::Legacy(tx) => ("legacy", json!(tx.tx())),
            EthereumTxEnvelope::Eip2930(tx) => ("access_list", json!(tx.tx())),
            EthereumTxEnvelope::Eip1559(tx) => ("dynamic_fee", json!(tx.tx())),
            EthereumTxEnvelope::Eip4844(tx) => ("blob", json!(tx.tx())),
            EthereumTxEnvelope::Eip7702(tx) => ("set_code", json!(tx.tx())),
        };
        let signature = tx.signature();
        let sender = tx.recover_signer().ok();
        fields.push(json!({
            "envelope": envelope, "tx": contents,
            "parity": signature.v(), "r": signature.r(), "s": signature.s(),
            "sender": sender,
        }));
        let tx = match tx {
            EthereumTxEnvelope::Eip7702(tx) => {
                TxEnvelope::Eip7702(LazyTxEip7702::from_signed_authorizations(tx.strip_signature()))
            }
            other => other.into(),
        };
        decoded.push((sender, tx));
    }
    Ok((decoded, WireBlock { root, fields }))
}

fn check_amsterdam_fixture<'a>(
    accounts: &[Account],
    inspect: &[Address],
    transactions: impl IntoIterator<Item = &'a TxEnvelope>,
) -> Result<(), String> {
    if accounts.len() > 32
        || inspect.len() > 32
        || accounts.iter().any(|a| a.code.len() > 4096 || a.storage.len() > 64)
        || transactions.into_iter().any(|tx| {
            tx.gas_limit() >= 1 << 32
                || tx.input().len() > 4096
                || tx.authorization_list().is_some_and(|list| list.len() > 16)
                || tx
                    .access_list()
                    .is_some_and(|list| list.len() > 32 || list.storage_keys_count() > 128)
        })
    {
        return Err("Amsterdam envelope fixture exceeds the replay scope".into());
    }
    Ok(())
}

fn transact_amsterdam(
    evm: &mut Evm<'_, BaseEvmTypes>,
    sender: Address,
    tx: TxEnvelope,
) -> Result<Option<TxResult>, String> {
    let tx = Recovered::new_unchecked(tx, sender);
    match evm.transact(&tx) {
        Ok(executed) => Ok(Some(executed.commit())),
        Err(
            HandlerError::InvalidNonce { .. }
            | HandlerError::InvalidChainId { .. }
            | HandlerError::IntrinsicGasTooLow { .. }
            | HandlerError::GasLimitBelowFloor { .. }
            | HandlerError::InsufficientFunds { .. }
            | HandlerError::RejectCallerWithCode
            | HandlerError::NonceOverflow
            | HandlerError::GasLimitMoreThanBlock { .. }
            | HandlerError::TxGasLimitGreaterThanCap { .. }
            | HandlerError::FeeCapLessThanBaseFee { .. }
            | HandlerError::BlobFeeCapLessThanBlobBaseFee { .. }
            | HandlerError::EmptyBlobs
            | HandlerError::TooManyBlobs { .. }
            | HandlerError::BlobVersionNotSupported
            | HandlerError::EmptyAuthorizationList
            | HandlerError::PriorityFeeGreaterThanMaxFee,
        ) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn default_blob_base_fee() -> U256 {
    U256::ONE
}

fn replay_header(parent: &Header, header: &Header) -> Result<HeaderCheck, String> {
    for candidate in [parent, header] {
        if candidate.withdrawals_root.is_none()
            || candidate.requests_hash.is_none()
            || candidate.parent_beacon_block_root.is_none()
            || candidate.base_fee_per_gas.is_none()
            || candidate.blob_gas_used.is_none()
            || candidate.excess_blob_gas.is_none()
            || candidate.block_access_list_hash.is_some() != candidate.slot_number.is_some()
        {
            return Err("header fixture requires BPO5 or Amsterdam fields".into());
        }
    }
    if parent.gas_limit < 5_000
        || parent.gas_used > parent.gas_limit
        || parent.blob_gas_used.is_some_and(|used| used > 21 * DATA_GAS_PER_BLOB)
        || parent
            .excess_blob_gas
            .zip(parent.blob_gas_used)
            .and_then(|(excess, used)| excess.checked_add(used))
            .is_none()
    {
        return Err("header fixture requires a validated parent".into());
    }
    let blob_params = BlobParams {
        target_blob_count: 14,
        max_blob_count: 21,
        update_fraction: 11_684_671,
        ..BlobParams::osaka()
    };
    let parent_hash = parent.hash_slow();
    let base_fee =
        parent.next_block_base_fee(BaseFeeParams::ethereum()).ok_or("missing base fee")?;
    let excess_blob_gas =
        parent.next_block_excess_blob_gas(blob_params).ok_or("missing excess blob gas")?;
    let blob_base_fee = U256::from(blob_params.calc_blob_fee(excess_blob_gas));
    let adjustment = parent.gas_limit / 1024;
    let valid = header.parent_hash == parent_hash
        && parent.number.checked_add(1) == Some(header.number)
        && parent.timestamp < header.timestamp
        && header.gas_limit >= 5_000
        && parent.gas_limit.abs_diff(header.gas_limit) < adjustment
        && header.gas_used <= header.gas_limit
        && header.base_fee_per_gas == Some(base_fee)
        && header.excess_blob_gas == Some(excess_blob_gas)
        && header.extra_data.len() <= 32
        && header.difficulty.is_zero()
        && header.nonce == B64::ZERO
        && header.ommers_hash == EMPTY_OMMER_ROOT_HASH
        && header.block_access_list_hash.is_some();
    Ok(HeaderCheck { valid, parent_hash, base_fee, excess_blob_gas, blob_base_fee })
}

fn transaction_evm(
    spec: SpecId,
    block_gas_limit: u64,
    base_fee: U256,
    blob_base_fee: U256,
    beneficiary: Address,
    accounts: Vec<Account>,
) -> Evm<'static, BaseEvmTypes> {
    let mut db = InMemoryDB::default();
    for account in accounts {
        let code = if account.code.len() == 23 && account.code.starts_with(&[0xef, 1, 0]) {
            Bytecode::new_eip7702(Address::from_slice(&account.code[3..]))
        } else {
            Bytecode::new_legacy(account.code)
        };
        db.insert_account_info(
            &account.address,
            AccountInfo::default()
                .with_nonce(account.nonce)
                .with_balance(account.balance)
                .with_code(code),
        );
        for (slot, value) in account.storage {
            db.insert_account_storage(&account.address, &slot, &value);
        }
    }
    let block = BlockEnv::<BaseEvmTypes> {
        gas_limit: U256::from(block_gas_limit),
        basefee: base_fee,
        blob_basefee: blob_base_fee,
        beneficiary,
        ..Default::default()
    };
    let registry = ethereum_tx_registry(spec);
    let initial = db.cache.clone();
    let mut evm = Evm::<BaseEvmTypes>::new(spec, block, registry, db, Precompiles::base(spec));
    evm.overlay_db_mut().cache = initial;
    evm
}

fn dynamic_observation(
    evm: &Evm<'_, BaseEvmTypes>,
    result: &TxResult,
    sender: Address,
    beneficiary: Address,
    inspect: &[Address],
) -> Value {
    let cache = &evm.overlay_db().cache;
    let balance = |address: &Address| {
        cache
            .accounts
            .get(address)
            .and_then(Option::as_ref)
            .map_or(U256::ZERO, |account| account.balance)
    };
    let mut observation = dynamic_receipt(result);
    observation["admitted"] = json!(true);
    observation["sender_balance"] = json!(balance(&sender));
    observation["beneficiary_balance"] = json!(balance(&beneficiary));
    observation["accounts"] = json!(dynamic_accounts(evm, inspect));
    observation
}

fn dynamic_accounts(evm: &Evm<'_, BaseEvmTypes>, inspect: &[Address]) -> Vec<Option<Value>> {
    let cache = &evm.overlay_db().cache;
    inspect
        .iter()
        .map(|address| {
            cache.accounts.get(address).and_then(Option::as_ref).map(|account| {
                let code =
                    account.code.as_ref().or_else(|| cache.contracts.get(&account.code_hash));
                let slots = cache
                    .storage
                    .get(address)
                    .map(|storage| {
                        storage
                            .slots
                            .iter()
                            .filter(|(_, value)| !value.is_zero())
                            .map(|(key, value)| (*key, *value))
                            .collect::<BTreeMap<_, _>>()
                    })
                    .unwrap_or_default();
                json!([
                    account.nonce,
                    account.balance,
                    code.map(|code| code.original_byte_slice()).unwrap_or_default(),
                    slots.into_iter().map(|(key, value)| [key, value]).collect::<Vec<_>>()
                ])
            })
        })
        .collect()
}

fn dynamic_receipt(result: &TxResult) -> Value {
    let logs = result
        .logs
        .iter()
        .map(|log| json!([log.address, log.data.topics(), log.data.data.to_vec()]))
        .collect::<Vec<_>>();
    json!({"stop":super::world::stop_name(result.stop),"output":result.output.to_vec(),
        "spent":result.total_gas_spent,"refund":result.refunded,"floor_gas":result.floor_gas,
        "gas_used":result.tx_gas_used(),"execution_gas":result.execution_gas_spent(),
        "state_gas":result.state_gas_spent(),"logs":logs,"created_address":result.created_address})
}

fn replay_state_root(evm: &Evm<'_, BaseEvmTypes>) -> B256 {
    let cache = &evm.overlay_db().cache;
    proofs::state_root_unhashed(cache.accounts.iter().filter_map(|(address, account)| {
        let account = account.as_ref()?;
        let slots = cache.storage.get(address).into_iter().flat_map(|storage| {
            storage.slots.iter().filter_map(|(key, value)| {
                (!value.is_zero()).then_some((B256::from(key.to_be_bytes()), *value))
            })
        });
        Some((
            *address,
            TrieAccount {
                nonce: account.nonce,
                balance: account.balance,
                storage_root: proofs::storage_root_unhashed(slots),
                code_hash: account.code_hash,
            },
        ))
    }))
}

fn apply_withdrawals(
    evm: &mut Evm<'_, BaseEvmTypes>,
    withdrawals: &[Withdrawal],
) -> Result<(), String> {
    let database = evm.overlay_db_mut();
    let mut pending = PendingState::default();
    for withdrawal in withdrawals {
        let amount = withdrawal.amount_wei();
        if amount.is_zero() {
            continue;
        }
        let address = withdrawal.address;
        let original = database.cache.accounts.get(&address).and_then(Option::as_ref);
        let mut current = pending.account_info(&address).or(original).cloned().unwrap_or_default();
        current.balance =
            current.balance.checked_add(amount).ok_or("withdrawal balance exceeds a word")?;
        pending.insert_account(address, original.cloned(), Some(current));
    }
    database.commit_pending(&pending);
    Ok(())
}

impl Debit {
    fn apply(self, gas: &mut GasTracker) -> Result<(), InstrStop> {
        match self {
            Self::Execution(cost) => gas.spend(cost.into()),
            Self::State(cost) => gas.spend_state(cost.into()),
            Self::Refill(amount) => {
                gas.refill_reservoir(amount.into());
                Ok(())
            }
            Self::Rollback(()) => {
                gas.rollback_state_gas();
                Ok(())
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FrameAction {
    Debit(Debit),
    Frame(FrameChange),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum FrameChange {
    Refund(i32),
    Enter(ChildGas),
    Finish(Exit),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChildGas {
    forward: u32,
    stipend: u32,
    reserved: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Exit {
    Success,
    Revert,
    Halt,
}

fn begin(limit: u32, intrinsic: u32) -> Option<GasTracker> {
    let version = Version::base(SpecId::AMSTERDAM);
    let (limit, intrinsic) = (u64::from(limit), u64::from(intrinsic));
    if intrinsic > limit.min(version.tx_gas_limit_cap) {
        return None;
    }
    let (execution, reservoir) = initial_gas_and_reservoir(version, limit, intrinsic, 0);
    Some(GasTracker::new_with_execution_gas_and_reservoir(execution, reservoir))
}

fn nested(limit: u32, intrinsic: u32, actions: Vec<FrameAction>) -> Result<Value, String> {
    if actions.len() > 64 {
        return Err("nested gas replay permits at most 64 actions".into());
    }
    let Some(mut gas) = begin(limit, intrinsic) else {
        return Ok(Value::Null);
    };

    let snapshot = |meter: &GasTracker, depth| {
        json!([
            meter.remaining(),
            meter.reservoir(),
            meter.state_gas_spent(),
            meter.state_gas_spilled(),
            meter.refunded(),
            depth,
        ])
    };
    let mut trace = vec![snapshot(&gas, 0)];
    let mut callers = Vec::new();
    for action in actions {
        match action {
            FrameAction::Debit(debit) => {
                if debit.apply(&mut gas).is_err() {
                    trace.push(Value::Null);
                    break;
                }
            }
            FrameAction::Frame(FrameChange::Refund(amount)) => gas.record_refund(amount.into()),
            FrameAction::Frame(FrameChange::Enter(ChildGas { forward, stipend, reserved })) => {
                if gas.spend_state(reserved.into()).is_err() || gas.spend(forward.into()).is_err() {
                    trace.push(Value::Null);
                    break;
                }
                callers.push((gas, reserved));
                gas = GasTracker::new_with_execution_gas_and_reservoir(
                    u64::from(forward) + u64::from(stipend),
                    gas.reservoir(),
                );
            }
            FrameAction::Frame(FrameChange::Finish(exit)) => {
                let Some((mut parent, reserved)) = callers.pop() else {
                    trace.push(Value::Null);
                    break;
                };
                let stop = match exit {
                    Exit::Success => InstrStop::Stop,
                    Exit::Revert => InstrStop::Revert,
                    Exit::Halt => InstrStop::OutOfGas,
                };
                gas.settle_gas(stop);
                parent.merge_child_gas(gas, stop);
                if !stop.is_success() {
                    parent.refill_reservoir(reserved.into());
                }
                gas = parent;
            }
        }
        trace.push(snapshot(&gas, callers.len()));
    }
    Ok(json!(trace))
}
