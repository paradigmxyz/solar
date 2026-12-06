//! The external functions of a contract, from solc's ABI and method identifiers, and the valid
//! calls of each: a selector and its arguments. A word argument may be any word (the published
//! statement's `fullScopeValue`: every argument below 2^256), so dirty words are valid calls
//! too. Dynamic arrays of words, `bytes` and `string` are encoded as the ABI lays them out.

use crate::{generator, obs::Call};
use revm::primitives::U256;
use serde::Deserialize;

pub(crate) use generator::{Arg, Param, encode};

/// One parameter of solc's JSON ABI.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AbiParam {
    #[allow(dead_code)]
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    #[allow(dead_code)]
    pub internal_type: Option<String>,
    pub components: Option<Vec<AbiParam>>,
    #[allow(dead_code)]
    pub indexed: Option<bool>,
}

/// One entry of solc's JSON ABI, by its `type`.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum AbiItem {
    #[serde(rename_all = "camelCase")]
    Function {
        name: String,
        inputs: Vec<AbiParam>,
        #[allow(dead_code)]
        outputs: Vec<AbiParam>,
        state_mutability: String,
    },
    #[serde(rename_all = "camelCase")]
    Constructor {
        inputs: Vec<AbiParam>,
        #[allow(dead_code)]
        state_mutability: String,
    },
    Event {
        #[allow(dead_code)]
        name: String,
        #[allow(dead_code)]
        inputs: Vec<AbiParam>,
        #[allow(dead_code)]
        anonymous: bool,
    },
    Error {
        #[allow(dead_code)]
        name: String,
        #[allow(dead_code)]
        inputs: Vec<AbiParam>,
    },
    #[serde(rename_all = "camelCase")]
    Fallback {
        #[allow(dead_code)]
        state_mutability: String,
    },
    #[serde(rename_all = "camelCase")]
    Receive {
        #[allow(dead_code)]
        state_mutability: String,
    },
}

/// One external function (or the constructor, with an empty selector).
#[derive(Clone, Debug)]
pub struct Function {
    pub signature: String,
    pub selector: Vec<u8>,
    pub payable: bool,
    /// Its parameters, or why the generator cannot build its calls.
    pub params: Result<Vec<Param>, String>,
}

fn canonical(param: &AbiParam) -> String {
    let ty = param.ty.as_str();
    if let Some(rest) = ty.strip_prefix("tuple") {
        let inner: Vec<String> = param.components.iter().flatten().map(canonical).collect();
        return format!("({}){rest}", inner.join(","));
    }
    ty.to_string()
}

/// The parameters the generator builds of `inputs`, by their canonical types.
fn inputs(inputs: &[AbiParam]) -> Result<Vec<Param>, String> {
    inputs
        .iter()
        .map(|p| generator::params(&canonical(p)))
        .collect::<Result<Vec<_>, _>>()
        .map(|v| v.concat())
}

/// The external functions in `abi` with selectors from `hashes` (solc's method identifiers).
pub fn functions(
    abi: &[AbiItem],
    hashes: &std::collections::BTreeMap<String, String>,
) -> Result<Vec<Function>, String> {
    let mut out = vec![];
    for item in abi {
        let AbiItem::Function { name, inputs: ins, state_mutability, .. } = item else { continue };
        let signature =
            format!("{name}({})", ins.iter().map(canonical).collect::<Vec<_>>().join(","));
        let sel = hashes
            .get(&signature)
            .ok_or_else(|| format!("solc gives no method identifier for {signature}"))?;
        let selector = crate::obs::unhex(sel)?;
        let payable = state_mutability == "payable";
        let params = generator::signature_params(&signature);
        debug_assert_eq!(params, inputs(ins));
        out.push(Function { signature, selector, payable, params });
    }
    Ok(out)
}

/// The constructor's parameters (none when the ABI declares no constructor).
pub fn constructor(abi: &[AbiItem]) -> Result<Vec<Param>, String> {
    match abi.iter().find_map(|i| match i {
        AbiItem::Constructor { inputs: ins, .. } => Some(ins),
        _ => None,
    }) {
        None => Ok(vec![]),
        Some(ins) => inputs(ins),
    }
}

/// A call of `f` on `args` with `value` from `storage`.
pub fn call(f: &Function, args: &[Arg], value: U256, storage: &[(U256, U256)]) -> Call {
    let mut data = f.selector.clone();
    data.extend(encode(args));
    Call { data, value, storage: storage.to_vec() }
}
