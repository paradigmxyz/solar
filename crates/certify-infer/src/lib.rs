//! Untrusted inference of the certificates solar's certification hands to Lean.
//!
//! Everything here reads the stage documents `solar -Zemit-lean-stages` writes
//! ([`solar_certify_schema::stage`] and its `stages.json` manifest) and computes data the kernel
//! re-checks: the assembly checker's certificate ([`asm`], [`frames`]) and the fixed-fuel
//! resource numbers of a loop ([`fuel`], [`gas`]) and where its bound comes from ([`limit`],
//! [`sym`]), and a loop's invariant and measure ([`invariant`], over the [`leaves`] of its
//! cut-point check). Nothing in a certificate is a reason to pass: a wrong inference only fails the
//! proof.

#![cfg_attr(not(test), warn(unused_crate_dependencies))]

pub mod asm;
pub mod ctx;
pub mod frames;
pub mod fuel;
pub mod gas;
pub mod input;
pub mod invariant;
pub mod leaves;
pub mod limit;
mod program;
pub mod stage_fuel;
pub mod sym;

pub use asm::{InferError, Inferred, infer, infer_known, infer_route, outside};
pub use input::Contract;

/// How deep the readers of untrusted input nest before refusing: the positional JSON of
/// [`leaves`] and of candidates, z3's S-expressions and the formulas and words read from them
/// ([`invariant`]), and the symbolic words a block of the final EVM IR builds ([`sym`]). Well
/// within a thread's stack, and far past any export (15 levels at most).
pub const MAX_DEPTH: usize = 256;

/// How many values (JSON values, S-expression tokens and the nodes `let` substitution makes)
/// those readers take before refusing, and how many nodes a symbolic word spans as a tree.
pub const MAX_NODES: usize = 1 << 22;
