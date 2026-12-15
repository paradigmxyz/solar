//! ERC20Mock token replays from a fresh deployment.

use crate::{
    abi::{self, Arg, Function},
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
    signature: &'static str,
    caller: u64,
    args: Vec<U256>,
    success: bool,
}

impl Step {
    fn new(signature: &'static str, caller: u64, args: &[u64], success: bool) -> Self {
        Self { signature, caller, args: args.iter().copied().map(U256::from).collect(), success }
    }

    fn with_amount(mut self, amount: U256) -> Self {
        *self.args.last_mut().unwrap() = amount;
        self
    }
}

const MINT: &str = "mint(address,uint256)";
const TRANSFER: &str = "transfer(address,uint256)";
const APPROVE: &str = "approve(address,uint256)";
const DELEGATE: &str = "transferFrom(address,address,uint256)";
const BURN: &str = "burn(address,uint256)";

pub(crate) fn run(
    mode: Mode,
    functions: &[Function],
    code: &[u8],
    deployed: Vec<(U256, U256)>,
) -> Result<Vec<(String, Call, Obs)>, String> {
    let scenarios = match mode {
        Mode::Certificate => vec![certificate()],
        Mode::Matrix => matrix(),
    };
    let mut calls = Vec::new();
    for scenario in scenarios {
        let mut storage = deployed.clone();
        for step in scenario {
            let f = functions
                .iter()
                .find(|f| f.signature == step.signature)
                .ok_or_else(|| format!("the ERC20Mock ABI lacks {}", step.signature))?;
            let args: Vec<_> = step.args.into_iter().map(Arg::W).collect();
            let call = Call { caller: step.caller, ..abi::call(f, &args, U256::ZERO, &storage) };
            let outcome = evm::run(code, &call)?;
            let Outcome::Done(observed) = outcome else {
                return Err(format!("ERC20Mock reference {} did not complete", step.signature));
            };
            if observed.success != step.success {
                return Err(format!(
                    "unexpected ERC20Mock reference {}: {}",
                    step.signature,
                    observed.render()
                ));
            }
            storage = storage_pairs(&observed.storage);
            calls.push((step.signature.to_owned(), call, observed));
        }
    }
    Ok(calls)
}

fn certificate() -> Vec<Step> {
    let owner = evm::CALLER;
    let spender = 0x3000;
    let recipient = 0x4000;
    vec![
        Step::new(MINT, owner, &[owner, 100], true),
        Step::new(TRANSFER, owner, &[recipient, 17], true),
        Step::new(APPROVE, owner, &[spender, 30], true),
        Step::new(DELEGATE, spender, &[owner, recipient, 12], true),
        Step::new(DELEGATE, spender, &[owner, recipient, 19], false),
        Step::new(BURN, owner, &[owner, 10], true),
        Step::new(BURN, owner, &[owner, 100], false),
    ]
}

fn matrix() -> Vec<Vec<Step>> {
    let owner = 0xbeef0123;
    let spender = 0x71922;
    let recipient = 0x123456789abc;
    vec![
        vec![
            Step::new(MINT, owner, &[owner, 46], true),
            Step::new(TRANSFER, owner, &[recipient, 47], false),
            Step::new(TRANSFER, owner, &[0, 1], false),
            Step::new(TRANSFER, owner, &[owner, 46], true),
            Step::new(TRANSFER, owner, &[recipient, 17], true),
            Step::new(APPROVE, owner, &[0, 12], false),
            Step::new(APPROVE, owner, &[spender, 12], true),
            Step::new(DELEGATE, spender, &[owner, recipient, 12], true),
            Step::new(DELEGATE, spender, &[owner, recipient, 1], false),
            Step::new(APPROVE, owner, &[spender, 18], true),
            Step::new(DELEGATE, spender, &[owner, recipient, 18], false),
            Step::new(DELEGATE, spender, &[owner, owner, 17], true),
            Step::new(MINT, owner, &[0, 1], false),
            Step::new(BURN, owner, &[0, 1], false),
            Step::new(BURN, owner, &[owner, 10], true),
            Step::new(BURN, owner, &[owner, 8], false),
            Step::new(MINT, owner, &[recipient, 0], false).with_amount(U256::MAX),
        ],
        vec![
            Step::new(MINT, spender, &[spender, 0], true).with_amount(U256::MAX),
            Step::new(TRANSFER, spender, &[owner, 0], true),
            Step::new(APPROVE, spender, &[owner, 0], true).with_amount(U256::MAX),
            Step::new(DELEGATE, owner, &[spender, recipient, 0], true).with_amount(U256::MAX),
            Step::new(DELEGATE, owner, &[spender, recipient, 0], true),
            Step::new(APPROVE, spender, &[owner, 0], true),
            Step::new(MINT, spender, &[spender, 1], false),
            Step::new(BURN, owner, &[recipient, 0], true).with_amount(U256::MAX),
            Step::new(MINT, spender, &[spender, 7], true),
            Step::new(BURN, owner, &[recipient, 1], false),
        ],
    ]
}
