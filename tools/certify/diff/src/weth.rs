//! Solady WETH deposit and receive replays from a fresh deployment.

use crate::{
    abi::Function,
    evm,
    obs::{Call, Obs, Outcome},
    storage_pairs,
};
use alloy_primitives::U256;

#[derive(Clone, Copy)]
pub(crate) enum Mode {
    Certificate,
    Matrix,
}

struct Step {
    function: &'static str,
    caller: u64,
    value: U256,
    success: bool,
}

impl Step {
    fn new(function: &'static str, caller: u64, value: u64, success: bool) -> Self {
        Self { function, caller, value: U256::from(value), success }
    }

    fn with_value(mut self, value: U256) -> Self {
        self.value = value;
        self
    }
}

const DEPOSIT: &str = "deposit()";
const RECEIVE: &str = "receive()";

pub(crate) fn run(
    mode: Mode,
    functions: &[Function],
    code: &[u8],
    deployed: Vec<(U256, U256)>,
) -> Result<Vec<(String, Call, Obs)>, String> {
    let deposit = functions
        .iter()
        .find(|f| f.signature == DEPOSIT)
        .ok_or_else(|| format!("the WETH ABI lacks {DEPOSIT}"))?;
    let scenarios = match mode {
        Mode::Certificate => vec![certificate()],
        Mode::Matrix => matrix(),
    };
    let mut calls = Vec::new();
    for scenario in scenarios {
        let mut storage = deployed.clone();
        for step in scenario {
            let data = if step.function == DEPOSIT { deposit.selector.clone() } else { Vec::new() };
            let call =
                Call { caller: step.caller, data, value: step.value, storage: storage.clone() };
            let outcome = evm::run(code, &call)?;
            let Outcome::Done(observed) = outcome else {
                return Err(format!("WETH reference {} did not complete", step.function));
            };
            if observed.success != step.success {
                return Err(format!(
                    "unexpected WETH reference {}: {}",
                    step.function,
                    observed.render()
                ));
            }
            storage = storage_pairs(&observed.storage);
            calls.push((step.function.to_owned(), call, observed));
        }
    }
    Ok(calls)
}

fn certificate() -> Vec<Step> {
    let owner = evm::CALLER;
    let spender = 0x3000;
    let recipient = 0x4000;
    vec![
        Step::new(DEPOSIT, owner, 100, true),
        Step::new(DEPOSIT, owner, 0, true),
        Step::new(RECEIVE, recipient, 25, true),
        Step::new(DEPOSIT, spender, 7, true),
        Step::new(DEPOSIT, owner, 0, false).with_value(U256::MAX),
        Step::new(RECEIVE, recipient, 0, false).with_value(U256::MAX),
    ]
}

fn matrix() -> Vec<Vec<Step>> {
    let owner = 0xbeef0123;
    let spender = 0x71922;
    let recipient = 0x123456789abc;
    vec![
        vec![
            Step::new(DEPOSIT, owner, 46, true),
            Step::new(RECEIVE, spender, 0, true),
            Step::new(RECEIVE, recipient, 20, true),
            Step::new(DEPOSIT, owner, 5, true),
            Step::new(DEPOSIT, owner, 0, false).with_value(U256::MAX),
            Step::new(RECEIVE, recipient, 0, false).with_value(U256::MAX),
            Step::new(DEPOSIT, recipient, 1, true),
        ],
        vec![
            Step::new(DEPOSIT, spender, 0, true).with_value(U256::MAX),
            Step::new(RECEIVE, spender, 0, true),
            Step::new(DEPOSIT, owner, 1, false),
            Step::new(RECEIVE, owner, 0, true),
            Step::new(DEPOSIT, spender, 0, true),
            Step::new(RECEIVE, recipient, 1, false),
        ],
    ]
}
