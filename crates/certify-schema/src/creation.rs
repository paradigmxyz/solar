//! A request's creation code (`creation_code`, 2.7).
//!
//! A request may name one `creation_code` document: the contract's creation code as deployed,
//! without constructor arguments (`init_hex`), that code's SHA-256 (`init_sha256`), and the
//! constructor arguments appended at deployment (`args_hex`), which are exactly the request's
//! `constructor_args` as 32-byte big-endian words. A request without one keeps its runtime-only
//! meaning. Only 2.7 has the kind, and only a request of 2.7 may name it.
//!
//! A document is read for its request ([`CreationCode::read_for`]): its bytes the SHA-256 the
//! request's one `creation_code` reference lists ([`CreationCode::reference`]), then strictly, at
//! 2.7, its `init_hex` nonempty and the bytes `init_sha256` digests ([`CreationCode::validate`]),
//! about the request's contract and with the request's arguments
//! ([`CreationCode::check_request`]).

use crate::{
    Body, Hex, Int, Kind, Sha256,
    request::{CertifyRequest, DocumentRef},
};
use alloy_primitives::U256;
use serde::{Deserialize, Serialize};
use sha2::Digest;

/// The `creation_code` document's body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CreationCode {
    /// The contract, the request's.
    pub contract: String,
    /// The creation code without constructor arguments (solar's `--emit=bin`): never empty.
    pub init_hex: Hex,
    /// The SHA-256 of the bytes `init_hex` encodes.
    pub init_sha256: Sha256,
    /// The constructor arguments appended at deployment: the request's `constructor_args`, each a
    /// 32-byte big-endian word; empty when there are none.
    pub args_hex: Hex,
}

impl CreationCode {
    /// The document of `contract`'s creation code `init`, deployed with the constructor arguments
    /// `args`; refused when `init` is empty or an argument is not a static word.
    pub fn new(contract: &str, init: Hex, args: &[Int]) -> Result<Self, String> {
        let doc = Self {
            contract: contract.to_string(),
            init_sha256: digest(&init),
            init_hex: init,
            args_hex: args_hex(args)?,
        };
        doc.validate()?;
        Ok(doc)
    }

    /// Refused unless the document holds by itself: `init_hex` nonempty and `init_sha256` the
    /// SHA-256 of its bytes.
    pub fn validate(&self) -> Result<(), String> {
        if self.init_hex.0.is_empty() {
            return Err("creation_code: init_hex is empty".into());
        }
        let digest = digest(&self.init_hex);
        if digest != self.init_sha256 {
            return Err(format!(
                "creation_code: init_sha256 {} is not the SHA-256 of init_hex's bytes, {digest}",
                self.init_sha256
            ));
        }
        Ok(())
    }

    /// Refused unless the document is `request`'s: about its contract, with `args_hex` exactly
    /// its `constructor_args` as 32-byte big-endian words.
    pub fn check_request(&self, request: &CertifyRequest) -> Result<(), String> {
        if self.contract != request.contract {
            return Err(format!(
                "the creation_code document is about {:?}; the request certifies {:?}",
                self.contract, request.contract
            ));
        }
        let want =
            args_hex(&request.constructor_args).map_err(|e| format!("creation_code: {e}"))?;
        if self.args_hex != want {
            return Err(format!(
                "creation_code: args_hex {:?} is not the request's constructor_args as words, {:?}",
                self.args_hex.to_string(),
                want.to_string()
            ));
        }
        Ok(())
    }

    /// Reads the `creation_code` document `text` for `request`, which names it: refused unless the
    /// request names exactly one ([`Self::reference`]) and `text`'s bytes are the SHA-256 it lists;
    /// then read strictly, at 2.7 and checked by itself ([`Self::validate`], which its decoder
    /// runs), and against the request ([`Self::check_request`]).
    pub fn read_for(text: &str, request: &CertifyRequest) -> Result<Self, String> {
        let reference =
            Self::reference(request)?.ok_or("the request names no creation_code document")?;
        let got = Sha256(sha2::Sha256::digest(text.as_bytes()).into());
        if got != reference.sha256 {
            return Err(format!(
                "creation_code {}: its bytes' SHA-256 is {got}; the request lists {}",
                reference.path, reference.sha256
            ));
        }
        let doc = Self::read(text).map_err(|e| format!("creation_code: {e}"))?;
        doc.check_request(request)?;
        Ok(doc)
    }

    /// The one `creation_code` document `request` names: `None` when it names none, refused when it
    /// names several.
    pub fn reference(request: &CertifyRequest) -> Result<Option<&DocumentRef>, String> {
        let named: Vec<_> =
            request.documents.iter().filter(|d| d.kind == Kind::CreationCode).collect();
        match named[..] {
            [] => Ok(None),
            [one] => Ok(Some(one)),
            _ => Err(format!(
                "the request names {} creation_code documents; it names at most one",
                named.len()
            )),
        }
    }
}

/// The constructor arguments `args` as deployment appends them: each a 32-byte big-endian word.
/// Refused when an argument is negative or not below 2^256.
pub fn args_hex(args: &[Int]) -> Result<Hex, String> {
    let mut out = Vec::with_capacity(32 * args.len());
    for (i, a) in args.iter().enumerate() {
        // A negative argument's `-` is no digit.
        let Ok(word) = U256::from_str_radix(a.as_str(), 10) else {
            return Err(format!(
                "constructor_args[{i}] {a} is not a static word (0 <= v < 2^256), so it is not one word of args_hex"
            ));
        };
        out.extend_from_slice(&word.to_be_bytes::<32>());
    }
    Ok(Hex(out))
}

/// The SHA-256 of `bytes`.
fn digest(bytes: &Hex) -> Sha256 {
    Sha256(sha2::Sha256::digest(&bytes.0).into())
}
