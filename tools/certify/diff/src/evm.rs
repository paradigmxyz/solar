//! The real-EVM legs: revm (the EVM Foundry's forge runs), set up as the published statement's
//! `Target.run` is: the code at the fixed callee with the call's storage, one call from the fixed
//! caller that holds exactly the call value, the Osaka rules, chain 1, block 1 at time 1.

use crate::obs::{Call, Obs, Outcome};
use revm::{
    Context, ExecuteEvm, MainBuilder, MainContext,
    bytecode::Bytecode,
    context::{TxEnv, result::ExecutionResult},
    database::{CacheDB, EmptyDB},
    primitives::{Address, B256, Bytes, TxKind, U256, hardfork::SpecId},
    state::AccountInfo,
};
use std::collections::BTreeMap;

/// The account that sends every call (Statement.lean's `callerAddress`).
pub const CALLER: u64 = 0x2000;
/// The account the contract runs at (Statement.lean's `selfAddress`).
pub const SELF: u64 = 0x1000;
/// The gas the message carries (Statement.lean's `gasLimit`), plus room for the transaction's
/// intrinsic cost, which a message call does not pay.
pub const GAS: u64 = 10_000_000 + 1_000_000;

pub fn address(n: u64) -> Address {
    let mut b = [0u8; 20];
    b[12..].copy_from_slice(&n.to_be_bytes());
    Address::from(b)
}

/// Runs `call` against `code` installed at the callee.
pub fn run(code: &[u8], call: &Call) -> Result<Outcome, String> {
    let mut db = CacheDB::new(EmptyDB::default());
    let bytecode = Bytecode::new_raw(Bytes::copy_from_slice(code));
    db.insert_account_info(
        address(SELF),
        AccountInfo {
            nonce: 1,
            balance: U256::ZERO,
            code_hash: bytecode.hash_slow(),
            code: Some(bytecode),
            ..Default::default()
        },
    );
    for (k, v) in &call.storage {
        db.insert_account_storage(address(SELF), *k, *v).map_err(|e| format!("{e:?}"))?;
    }
    db.insert_account_info(
        address(CALLER),
        AccountInfo { nonce: 0, balance: call.value, ..Default::default() },
    );
    let mut evm = Context::mainnet()
        .with_db(db)
        .modify_cfg_chained(|c| {
            c.spec = SpecId::OSAKA;
            c.chain_id = 1;
            c.disable_nonce_check = true;
            c.tx_gas_limit_cap = Some(u64::MAX);
        })
        .modify_block_chained(|b| {
            b.number = U256::from(1);
            b.timestamp = U256::from(1);
            b.beneficiary = Address::ZERO;
            b.gas_limit = 30_000_000;
            b.basefee = 0;
            b.difficulty = U256::ZERO;
            b.prevrandao = Some(B256::ZERO);
        })
        .build_mainnet();
    let tx = TxEnv {
        caller: address(CALLER),
        gas_limit: GAS,
        gas_price: 0,
        kind: TxKind::Call(address(SELF)),
        value: call.value,
        data: Bytes::copy_from_slice(&call.data),
        nonce: 0,
        chain_id: Some(1),
        ..Default::default()
    };
    let out = evm.transact(tx).map_err(|e| format!("revm refused the transaction: {e:?}"))?;
    let initial = call.storage_map();
    let obs = match out.result {
        ExecutionResult::Success { logs, output, .. } => {
            let mut storage = initial;
            if let Some(acct) = out.state.get(&address(SELF)) {
                for (k, slot) in &acct.storage {
                    storage.insert(*k, slot.present_value);
                }
            }
            storage.retain(|_, v| !v.is_zero());
            let logs = logs
                .into_iter()
                .filter(|l| l.address == address(SELF))
                .map(|l| {
                    (
                        l.data.topics().iter().map(|t| U256::from_be_bytes(t.0)).collect(),
                        l.data.data.to_vec(),
                    )
                })
                .collect();
            Obs { success: true, output: output.data().to_vec(), logs, storage }
        }
        ExecutionResult::Revert { output, .. } => {
            Obs { success: false, output: output.to_vec(), logs: vec![], storage: initial }
        }
        ExecutionResult::Halt { reason, .. } => {
            let r = format!("{reason:?}");
            if r.contains("OutOfGas") || r.contains("StackOverflow") || r.contains("CallTooDeep") {
                return Ok(Outcome::Resource(r));
            }
            Obs { success: false, output: vec![], logs: vec![], storage: initial }
        }
    };
    Ok(Outcome::Done(obs))
}

/// A deployment: the creation code run as the callee's code with no storage (so `address(this)`
/// is the fixed callee, as in SolidCore's construction), its output the runtime code.
pub struct Deployed {
    pub returned: bool,
    pub runtime: Vec<u8>,
    pub storage: BTreeMap<U256, U256>,
}

pub fn deploy(initcode: &[u8]) -> Result<Deployed, String> {
    let call = Call { data: vec![], value: U256::ZERO, storage: vec![] };
    match run(initcode, &call)? {
        Outcome::Done(o) => {
            Ok(Deployed { returned: o.success, runtime: o.output, storage: o.storage })
        }
        Outcome::Resource(r) => Err(format!("the constructor hit a resource limit ({r})")),
        Outcome::NoResult => unreachable!(),
    }
}
