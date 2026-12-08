//! Independent direct-MIR world replay. Original IR is reparsed and interpreted; the fixture
//! supplies storage, environment values and initial memory, never a translated recipe.

use super::{Input, Request, word};
use alloy_primitives::{U256, keccak256};
use serde_json::json;
use solar_config::EvmVersion;
use solar_evmir::op;
use solar_mir_interpreter::{
    Host, Options,
    replay::{StateInput, StateOutcome, run_state},
};
use std::{collections::BTreeMap, str::FromStr};

struct Context {
    owner: U256,
    reads: BTreeMap<u8, U256>,
    history: BTreeMap<U256, U256>,
    blobs: Vec<U256>,
    balances: BTreeMap<U256, U256>,
    nonces: BTreeMap<U256, u64>,
    codes: BTreeMap<U256, Vec<u8>>,
    storage: BTreeMap<U256, U256>,
    transient: BTreeMap<U256, U256>,
    warm_addresses: Vec<U256>,
    warm_slots: Vec<(U256, U256)>,
    static_permission: bool,
}

impl Host for Context {
    fn read(&mut self, opcode: u8, operands: &[U256]) -> Option<U256> {
        match (opcode, operands) {
            (op::BALANCE | op::EXTCODESIZE | op::EXTCODEHASH, &[address]) => {
                self.warm(address);
                let code = self.codes.get(&address).map(Vec::as_slice).unwrap_or_default();
                Some(match opcode {
                    op::BALANCE => self.balances.get(&address).copied().unwrap_or_default(),
                    op::EXTCODESIZE => U256::from(code.len()),
                    _ if code.is_empty()
                        && self.nonces.get(&address).copied().unwrap_or_default() == 0
                        && self.balances.get(&address).copied().unwrap_or_default().is_zero() =>
                    {
                        U256::ZERO
                    }
                    _ => U256::from_be_bytes(keccak256(code).0),
                })
            }
            (op::BLOCKHASH, &[number]) => {
                let current = *self.reads.get(&op::NUMBER)?;
                Some(if number < current && current - number <= U256::from(256) {
                    self.history.get(&number).copied().unwrap_or_default()
                } else {
                    U256::ZERO
                })
            }
            (op::BLOBHASH, &[index]) => Some(
                usize::try_from(index)
                    .ok()
                    .and_then(|n| self.blobs.get(n))
                    .copied()
                    .unwrap_or_default(),
            ),
            (_, []) => self.reads.get(&opcode).copied(),
            _ => None,
        }
    }

    fn storage(&mut self, slot: U256) -> U256 {
        self.warm_slots.push((self.owner, slot));
        self.storage.get(&slot).copied().unwrap_or_default()
    }

    fn transient(&mut self, slot: U256) -> U256 {
        self.warm_slots.push((self.owner, slot));
        self.transient.get(&slot).copied().unwrap_or_default()
    }

    fn is_static(&self) -> bool {
        self.static_permission
    }
}

impl Context {
    fn warm(&mut self, address: U256) {
        self.warm_addresses.push(address);
    }
}

pub(super) fn replay(request: &Request, input: &Input) -> Result<[String; 2], String> {
    if request.gas || input.gas_policy.is_some() || input.gas.is_some() {
        return Err("direct MIR replay does not assign EVM gas costs".into());
    }
    if input.memory.size > 65536
        || !input.memory.size.is_multiple_of(32)
        || input.memory.data.len() as u64 > input.memory.size
        || input.calldata.len() > 65536
        || input.accounts.len() > 33
        || input.accounts.iter().any(|account| {
            account.storage.len() > 64 || account.transient.len() > 64 || account.code.len() > 65536
        })
        || input.block.hashes.len() > 256
        || input.blob_hashes.len() > 64
        || !input.creation_gas.is_empty()
    {
        return Err("direct MIR replay input limit".into());
    }
    let owner = word(request, &input.address)?;
    let caller = word(request, &input.caller)?;
    let version = EvmVersion::from_str(&request.evm_version).map_err(|e| e.to_string())?;
    let cells = |values: &[(String, String)]| {
        values
            .iter()
            .map(|(k, v)| Ok((word(request, k)?, word(request, v)?)))
            .collect::<Result<BTreeMap<_, _>, String>>()
    };
    let root = input
        .accounts
        .iter()
        .find(|account| word(request, &account.address).ok() == Some(owner))
        .ok_or("missing MIR owner")?;
    let fields = [
        (op::ADDRESS, input.address.as_str()),
        (op::CALLER, input.caller.as_str()),
        (op::ORIGIN, input.origin.as_str()),
        (op::GASPRICE, input.gas_price.as_str()),
        (op::SELFBALANCE, root.balance.as_str()),
        (op::COINBASE, input.block.coinbase.as_str()),
        (op::TIMESTAMP, input.block.timestamp.as_str()),
        (op::NUMBER, input.block.number.as_str()),
        (
            op::PREVRANDAO,
            if version >= EvmVersion::Paris {
                input.block.prevrandao.as_str()
            } else {
                input.block.difficulty.as_str()
            },
        ),
        (op::GASLIMIT, input.block.gas_limit.as_str()),
        (op::CHAINID, input.chain_id.as_str()),
        (op::BASEFEE, input.block.base_fee.as_str()),
        (op::BLOBBASEFEE, input.block.blob_base_fee.as_str()),
        (op::SLOTNUM, input.block.slot.as_str()),
        (op::CALLVALUE, "0"),
    ];
    let reads = fields
        .into_iter()
        .map(|(op, value)| Ok((op, word(request, value)?)))
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let history = cells(&input.block.hashes)?;
    let blobs =
        input.blob_hashes.iter().map(|v| word(request, v)).collect::<Result<Vec<_>, _>>()?;
    let mut balances = BTreeMap::new();
    let mut nonces = BTreeMap::new();
    let mut codes = BTreeMap::new();
    for account in &input.accounts {
        let address = word(request, &account.address)?;
        balances.insert(address, word(request, &account.balance)?);
        nonces.insert(address, account.nonce);
        codes.insert(address, account.code.clone());
    }
    let args = super::super::words(request, "arg")?;
    let mut base_warm = vec![owner, caller];
    base_warm.extend(
        input.warm_addresses.iter().map(|a| word(request, a)).collect::<Result<Vec<_>, _>>()?,
    );
    base_warm.extend((1..=9).map(U256::from));
    if version >= EvmVersion::Cancun {
        base_warm.push(U256::from(10));
    }
    if version >= EvmVersion::Prague {
        base_warm.extend((11..=17).map(U256::from));
    }
    if version >= EvmVersion::Osaka {
        base_warm.push(U256::from(256));
    }
    if version >= EvmVersion::Shanghai {
        base_warm.push(word(request, &input.block.coinbase)?);
    }
    let base_slots = input
        .warm_slots
        .iter()
        .map(|(a, k)| Ok((word(request, a)?, word(request, k)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let execute = |text: &str| -> Result<String, String> {
        let mut context = Context {
            owner,
            reads: reads.clone(),
            history: history.clone(),
            blobs: blobs.clone(),
            balances: balances.clone(),
            nonces: nonces.clone(),
            codes: codes.clone(),
            storage: cells(&root.storage)?,
            transient: cells(&root.transient)?,
            warm_addresses: base_warm.clone(),
            warm_slots: base_slots.clone(),
            static_permission: input.is_static,
        };
        let execution = run_state(
            text,
            StateInput {
                function: request.selector.as_deref(),
                arguments: &args,
                memory: &input.memory.data,
                memory_size: input.memory.size,
                calldata: &input.calldata,
            },
            &mut context,
            Options { evm_version: version, fuel: 1_000_000, depth: 128 },
        )?;
        let (status, values, data, memory, keep_world) = match execution.outcome {
            StateOutcome::Return(values) => {
                ("return", values, Vec::new(), Some(execution.memory), true)
            }
            StateOutcome::Success(data) => ("success", Vec::new(), data, None, true),
            StateOutcome::Revert(data) => ("revert", Vec::new(), data, None, false),
            StateOutcome::OutOfGas => ("out-of-gas", Vec::new(), Vec::new(), None, false),
            StateOutcome::Invalid => ("exception", Vec::new(), Vec::new(), None, false),
            StateOutcome::Unsupported(reason) => return Err(reason),
        };
        for &(key, _) in &execution.storage {
            context.warm_slots.push((owner, key));
        }
        for &(key, _) in &execution.transient {
            context.warm_slots.push((owner, key));
        }
        let mut storage = context.storage;
        let mut transient = context.transient;
        if keep_world {
            for &(key, value) in &execution.storage {
                storage.insert(key, value);
            }
            for &(key, value) in &execution.transient {
                transient.insert(key, value);
            }
        }
        let normalized = |slots: &BTreeMap<U256, U256>| {
            slots
                .iter()
                .filter(|(_, value)| !value.is_zero())
                .map(|(key, value)| json!([key.to_string(), value.to_string()]))
                .collect::<Vec<_>>()
        };
        let keep_transient = status == "return";
        let mut accounts = input
            .accounts
            .iter()
            .map(|account| {
                let address = word(request, &account.address)?;
                let is_root = address == owner;
                let slots = if is_root { storage.clone() } else { cells(&account.storage)? };
                let transient =
                    if is_root { transient.clone() } else { cells(&account.transient)? };
                Ok((
                    address,
                    json!([
                        address.to_string(),
                        account.nonce.to_string(),
                        account.balance,
                        account.code,
                        normalized(&slots),
                        if keep_transient { normalized(&transient) } else { Vec::new() },
                        false,
                        false
                    ]),
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        accounts.sort_by_key(|(address, _)| *address);
        let mut warm_addresses = Vec::new();
        let mut warm_slots = Vec::new();
        if keep_transient {
            for address in context.warm_addresses {
                if !warm_addresses.contains(&address) {
                    warm_addresses.push(address);
                }
            }
            for slot in context.warm_slots {
                if !warm_slots.contains(&slot) {
                    warm_slots.push(slot);
                }
            }
            warm_addresses.sort_unstable();
            warm_slots.sort_unstable();
        }
        let logs = if keep_world {
            execution
                .logs
                .iter()
                .map(|log| {
                    json!([
                        owner.to_string(),
                        log.topics.iter().map(|topic| topic.to_string()).collect::<Vec<_>>(),
                        log.data
                    ])
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        Ok(json!({
            "returndata": if status == "return" { execution.return_data } else { Vec::new() },
            "warm_addresses": warm_addresses.iter().map(U256::to_string).collect::<Vec<_>>(),
            "warm_slots": warm_slots.iter().map(|(a, k)| json!([a.to_string(), k.to_string()])).collect::<Vec<_>>(),
            "creation_index": 0,
            "outcome": status,
            "values": values.iter().map(U256::to_string).collect::<Vec<_>>(),
            "data": data,
            "memory": memory,
            "accounts": accounts.into_iter().map(|(_, account)| account).collect::<Vec<_>>(),
            "logs": logs,
        })
        .to_string())
    };
    Ok([execute(&request.before)?, execute(&request.after)?])
}
