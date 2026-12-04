//! Run both compiled legs in EVM2 under the published statement's Osaka environment.

use crate::obs::{Call, Obs, Outcome};
use alloy_consensus::{TxLegacy, transaction::Recovered};
use alloy_primitives::{Address, Bytes, TxKind, U256};
use evm2::{
    BaseEvmTypes, Evm, Precompiles, SpecId,
    bytecode::Bytecode,
    ethereum::{TxEnvelope, ethereum_tx_registry},
    evm::{AccountInfo, InMemoryDB, env::BlockEnv},
    interpreter::InstrStop,
};
use std::collections::BTreeMap;

/// The default caller (Statement.lean's `callerAddress`).
pub const CALLER: u64 = 0x2000;
/// The account the contract runs at (Statement.lean's `selfAddress`).
pub const SELF: u64 = 0x1000;
/// The message's gas plus room for the transaction's intrinsic charge.
const GAS: u64 = 10_000_000 + 1_000_000;

fn address(n: u64) -> Address {
    let mut bytes = [0; 20];
    bytes[12..].copy_from_slice(&n.to_be_bytes());
    Address::from(bytes)
}

/// Run one fresh transaction from the exact supplied storage and value.
pub fn run(code: &[u8], call: &Call) -> Result<Outcome, String> {
    let caller = address(call.caller);
    let callee = address(SELF);
    let mut db = InMemoryDB::default();
    db.insert_account_info(
        &callee,
        AccountInfo::default()
            .with_nonce(1)
            .with_code(Bytecode::new_legacy(Bytes::copy_from_slice(code))),
    );
    for (slot, value) in &call.storage {
        db.insert_account_storage(&callee, slot, value);
    }
    db.insert_account_info(&caller, AccountInfo::default().with_balance(call.value));
    let spec = SpecId::OSAKA;
    let block = BlockEnv::<BaseEvmTypes> {
        number: U256::ONE,
        timestamp: U256::ONE,
        gas_limit: U256::from(30_000_000),
        ..Default::default()
    };
    let initial = db.cache.clone();
    let mut evm = Evm::<BaseEvmTypes>::new(
        spec,
        block,
        ethereum_tx_registry(spec),
        db,
        Precompiles::base(spec),
    );
    evm.overlay_db_mut().cache = initial;
    let tx = Recovered::new_unchecked(
        TxEnvelope::Legacy(TxLegacy {
            chain_id: Some(1),
            gas_limit: GAS,
            to: TxKind::Call(callee),
            value: call.value,
            input: Bytes::copy_from_slice(&call.data),
            ..Default::default()
        }),
        caller,
    );
    let result = evm
        .transact(&tx)
        .map(evm2::ExecutedTx::commit)
        .map_err(|e| format!("EVM2 refused the transaction: {e}"))?;
    if result.stop.is_out_of_gas()
        || matches!(result.stop, InstrStop::StackOverflow | InstrStop::CallTooDeep)
    {
        return Ok(Outcome::Resource(format!("{:?}", result.stop)));
    }
    let success = result.stop.is_success();
    let (storage, logs) = if success {
        let storage = evm
            .overlay_db()
            .cache
            .storage
            .get(&callee)
            .into_iter()
            .flat_map(|account| &account.slots)
            .filter(|(_, value)| !value.is_zero())
            .map(|(slot, value)| (*slot, *value))
            .collect();
        let logs = result
            .logs
            .into_iter()
            .filter(|log| log.address == callee)
            .map(|log| {
                let topics = log
                    .data
                    .topics()
                    .iter()
                    .map(|topic| U256::from_be_slice(topic.as_slice()))
                    .collect();
                (topics, log.data.data.to_vec())
            })
            .collect();
        (storage, logs)
    } else {
        (call.storage_map(), Vec::new())
    };
    Ok(Outcome::Done(Obs { success, output: result.output.to_vec(), logs, storage }))
}

/// A deployment: the creation code run as the callee's code with no storage (so `address(this)`
/// is the fixed callee, as in SolidCore's construction), its output the runtime code.
pub struct Deployed {
    pub returned: bool,
    pub runtime: Vec<u8>,
    pub storage: BTreeMap<U256, U256>,
}

pub fn deploy(initcode: &[u8]) -> Result<Deployed, String> {
    let call = Call { caller: CALLER, data: vec![], value: U256::ZERO, storage: vec![] };
    match run(initcode, &call)? {
        Outcome::Done(o) => {
            Ok(Deployed { returned: o.success, runtime: o.output, storage: o.storage })
        }
        Outcome::Resource(r) => Err(format!("the constructor hit a resource limit ({r})")),
        Outcome::NoResult => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commits_storage_logs_and_return_data() {
        let call = Call {
            caller: CALLER,
            data: vec![],
            value: U256::ZERO,
            storage: vec![(U256::ONE, U256::from(7))],
        };
        let code = alloy_primitives::hex::decode("60025f55602a5f52600160205fa160205ff3").unwrap();
        let word = U256::from(42).to_be_bytes::<32>().to_vec();
        assert_eq!(
            run(&code, &call).unwrap(),
            Outcome::Done(Obs {
                success: true,
                output: word.clone(),
                logs: vec![(vec![U256::ONE], word)],
                storage: BTreeMap::from([(U256::ZERO, U256::from(2)), (U256::ONE, U256::from(7))]),
            }),
        );
    }

    #[test]
    fn rolls_back_storage_and_logs_on_revert() {
        let call = Call {
            caller: CALLER,
            data: vec![],
            value: U256::ZERO,
            storage: vec![(U256::ZERO, U256::from(7))],
        };
        let code = alloy_primitives::hex::decode("60025f55602a5f52600160205fa160205ffd").unwrap();
        assert_eq!(
            run(&code, &call).unwrap(),
            Outcome::Done(Obs {
                success: false,
                output: U256::from(42).to_be_bytes::<32>().to_vec(),
                logs: vec![],
                storage: call.storage_map(),
            }),
        );
    }

    #[test]
    fn forwards_value_and_reports_gas_exhaustion() {
        let call = Call { caller: CALLER, data: vec![], value: U256::from(123), storage: vec![] };
        let code = alloy_primitives::hex::decode("345f5260205ff3").unwrap();
        assert_eq!(
            run(&code, &call).unwrap(),
            Outcome::Done(Obs {
                success: true,
                output: call.value.to_be_bytes::<32>().to_vec(),
                logs: vec![],
                storage: BTreeMap::new(),
            }),
        );
        let code = alloy_primitives::hex::decode("5f63ffffffff52").unwrap();
        assert!(matches!(run(&code, &call).unwrap(), Outcome::Resource(_)));
    }
}
