//! The block and transaction a contract's code reads: `block.timestamp`, `block.number`,
//! `block.chainid`, `tx.origin` and every other member of the `block` and `tx` globals.
//!
//! The published statement fixes one block and one transaction (solidity-lean
//! `SolidCore/Refinement/Statement.lean`: `blockEnv` and `txEnv`), and the source proofs' symbolic
//! step has no case for these reads, so a contract whose code reads them is outside the certified
//! subset. They are named here, `environment`, rather than left to a proof that cannot be built.
//! `msg.sender` and `msg.value` are inside it, and `gasleft`, `blockhash` and `selfdestruct` are
//! named where identifiers are.

use serde::Deserialize;
use serde_json::Value;

/// What the check reads of a node of the AST JSON: its kind.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node<'a> {
    node_type: &'a str,
}

/// What the check reads of a member access: the member and what it is a member of.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemberAccess<'a> {
    member_name: &'a str,
    #[serde(borrow)]
    expression: Base<'a>,
}

/// What the check reads of the expression a member is read from.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Base<'a> {
    node_type: &'a str,
    #[serde(default)]
    referenced_declaration: Option<i64>,
    #[serde(borrow)]
    type_descriptions: Types<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Types<'a> {
    #[serde(default)]
    type_string: Option<&'a str>,
}

/// Each read of the block or the transaction among `nodes` (the contract's code and the library and
/// free functions it runs inline), with why it is outside the subset, in their order. A member
/// access the AST JSON does not describe as expected is named too, never skipped.
pub(super) fn reads<'a>(nodes: &[&'a Value]) -> Vec<(&'a Value, String)> {
    let mut out = Vec::new();
    for &v in nodes {
        if !Node::deserialize(v).is_ok_and(|n| n.node_type == "MemberAccess") {
            continue;
        }
        match MemberAccess::deserialize(v) {
            Ok(m) => {
                if let Some(global) = global(&m.expression) {
                    out.push((
                        v,
                        format!(
                            "`{global}.{}` is read: the published statement fixes one block and one transaction, and the source proofs have no case for it",
                            m.member_name
                        ),
                    ));
                }
            }
            Err(e) => out.push((v, format!("a member access of the AST JSON cannot be read: {e}"))),
        }
    }
    out
}

/// `block` or `tx` when the expression is that global (an identifier of its magic type that names
/// no declaration of the source), not a variable of the same name.
fn global(e: &Base<'_>) -> Option<&'static str> {
    if e.node_type != "Identifier" || e.referenced_declaration.is_none_or(|r| r >= 0) {
        return None;
    }
    match e.type_descriptions.type_string? {
        "block" => Some("block"),
        "tx" => Some("tx"),
        _ => None,
    }
}
