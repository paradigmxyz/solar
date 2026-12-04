//! The ERC20Mock transfer and delegated transfer sequence from a fresh deployment.

use crate::{
    abi::{self, Arg, Function},
    evm,
    obs::{Call, Obs, Outcome},
    storage_pairs,
};
use alloy_primitives::U256;

pub(crate) fn run(
    functions: &[Function],
    code: &[u8],
    mut storage: Vec<(U256, U256)>,
) -> Result<Vec<(String, Call, Obs)>, String> {
    let owner = evm::CALLER;
    let spender = 0x3000;
    let recipient = 0x4000;
    let steps = [
        ("mint(address,uint256)", owner, &[owner, 100][..], true),
        ("transfer(address,uint256)", owner, &[recipient, 17][..], true),
        ("approve(address,uint256)", owner, &[spender, 30][..], true),
        ("transferFrom(address,address,uint256)", spender, &[owner, recipient, 12][..], true),
        ("transferFrom(address,address,uint256)", spender, &[owner, recipient, 19][..], false),
    ];
    let mut calls = Vec::with_capacity(steps.len());
    for (signature, caller, words, expected_success) in steps {
        let f = functions
            .iter()
            .find(|f| f.signature == signature)
            .ok_or_else(|| format!("the ERC20Mock ABI lacks {signature}"))?;
        let args: Vec<_> = words.iter().map(|&word| Arg::W(U256::from(word))).collect();
        let call = Call { caller, ..abi::call(f, &args, U256::ZERO, &storage) };
        let outcome = evm::run(code, &call)?;
        let Outcome::Done(observed) = outcome else {
            return Err(format!("ERC20Mock reference {signature} did not complete"));
        };
        if observed.success != expected_success {
            return Err(format!(
                "unexpected ERC20Mock reference {signature}: {}",
                observed.render()
            ));
        }
        storage = storage_pairs(&observed.storage);
        calls.push((signature.to_owned(), call, observed));
    }
    Ok(calls)
}
