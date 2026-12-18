//! The certification driver.
//!
//! `solar-certify` compiles a contract with solar, exports its backend stages and source facts as
//! [`solar_certify_schema`] documents, checks the provenance of every input against the pins in
//! `tools/certify/pins.json`, asks Lean to prove the requested tier through a
//! [`CertifyRequest`](solar_certify_schema::request::CertifyRequest), and writes the run's
//! record, verdict and receipt manifest. Lean's answers are read only from schema documents, never
//! from its output. See the crate's README.

#![cfg_attr(not(test), warn(unused_crate_dependencies))]
// NOTE: the workspace routes file reads through the compiler's source map; the driver reads its
// own inputs and outputs (pins, documents, receipts), never compiler sources.
#![allow(clippy::disallowed_methods)]

#[cfg(test)]
use {snapbox as _, tempfile as _};

mod advice;
pub mod bind;
pub mod cli;
pub mod closure;
pub mod error;
pub mod generic;
pub mod guard;
pub mod inputs;
pub mod lake;
pub mod negatives;
pub mod pins;
pub mod provenance;
pub mod resources;
pub mod run;
pub mod sandbox;
pub mod scan;
pub mod solc;
pub mod step;
pub mod store;
pub mod util;
pub mod verdict;

pub use error::{Error, Result};
