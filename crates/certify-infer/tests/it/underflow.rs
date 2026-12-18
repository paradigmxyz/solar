//! A final EVM IR whose heights fall below zero: `tests/underflow/erc20_like_Token` is the export
//! of its `token.sol` (`solar token.sol -Ogas --evm-version osaka --emit=bin-runtime
//! -Zemit-lean-stages=gen`), an ERC20 whose `transferFrom` calls `_transfer` and then
//! `_approve`, which `approve` calls too. Both return by a dynamic jump, which the checker sends
//! to every return label, so `_approve`'s return from `approve` reaches `transferFrom`'s return
//! site, whose call of `_approve` then runs from two words and its LOG takes five.
//! `tools/certify/asm_cert.py` gives the same lowest entry heights, -1 for blocks 2 and 9, and
//! writes them into a certificate Lean cannot state; the inference refuses instead.

use snapbox::{assert_data_eq, str};
use solar_certify_infer::{Contract, InferError, infer, infer_known};
use std::{collections::BTreeMap, path::Path};

fn contract() -> Contract {
    Contract::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/underflow/erc20_like_Token"))
        .unwrap()
}

#[test]
fn a_negative_entry_height_is_refused() {
    let c = contract();
    let Err(InferError::Underflow(why)) = c.asm_cert() else { panic!("not refused") };
    assert_data_eq!(
        why.clone(),
        str![
            "the stack heights of the final EVM IR have no entry height the assembly checker accepts: bb2 is entered with -1 words from bb7, whose run from its lowest entry height, 2 words (from bb9), takes more words than that; bb7 returns by a dynamic jump, which the checker sends to every return label (bb2, bb9), so a return from one call site reaches the others, whose frames hold more words"
        ]
    );
    let code = c.code();
    let loop_ = infer(&c.program, code, false, None, &BTreeMap::new()).unwrap_err();
    let known = infer_known(&c.program, code, None).unwrap_err();
    assert_eq!(loop_, InferError::Underflow(why.clone()));
    assert_eq!(known, InferError::Underflow(why));
}
