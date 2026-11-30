//! A contract's external interface, its linearization and its NatSpec, from solar's own
//! front end (replacing every read of solc's AST and ABI by the driver).

use crate::{Int, Word};
use serde::{Deserialize, Serialize};

/// How one ABI word of a static parameter or result is read.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum WordType {
    /// `bool`: 0 or 1.
    Bool,
    /// An unsigned word of `bits` bits (`address` is 160; `bytes32` 256).
    Uint {
        /// Its width.
        bits: u16,
    },
    /// A signed word of `bits` bits.
    Int {
        /// Its width.
        bits: u16,
    },
    /// An enum with `count` members.
    Enum {
        /// Its member count.
        count: u16,
    },
    /// `bytesN` for `N < 32`: the high `bytes` bytes.
    FixedBytes {
        /// `N`.
        bytes: u8,
    },
}

/// A parameter or result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Param {
    /// Its name; empty when it has none.
    pub name: String,
    /// Its canonical ABI type (`uint256`, `(address,bool)[2]`...).
    pub abi_type: String,
    /// The ABI words of a static value, in order; `null` for a dynamic one.
    pub words: Option<Vec<WordType>>,
}

/// A function's state mutability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
#[allow(missing_docs)]
pub enum Mutability {
    Pure,
    View,
    Nonpayable,
    Payable,
}

/// What declares an external entry point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    /// A public or external function.
    Function,
    /// A public state variable's getter.
    Getter,
}

/// A source location.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Span {
    /// The file, as solar was given it.
    pub file: String,
    /// The byte offsets of its start and end.
    pub start: u32,
    /// The byte offset of its end.
    pub end: u32,
    /// The 1-based line of its start.
    pub line: u32,
    /// The 1-based column of its start, in characters.
    pub column: u32,
}

/// One NatSpec tag: `@notice`, `@custom:requires`...
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Tag {
    /// The tag without `@` (`custom:succeeds-if`, `inheritdoc`...).
    pub tag: String,
    /// Its text, trimmed.
    pub text: String,
    /// Where it is.
    pub span: Span,
}

/// An external entry point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Function {
    /// Its name.
    pub name: String,
    /// Its canonical signature (`transfer(address,uint256)`).
    pub signature: String,
    /// Its selector, the first four bytes of the signature's Keccak-256.
    pub selector: u32,
    /// What declares it.
    pub kind: EntryKind,
    /// Its parameters.
    pub inputs: Vec<Param>,
    /// Its results.
    pub outputs: Vec<Param>,
    /// Its state mutability.
    pub mutability: Mutability,
    /// The contract that declares it (a base, for an inherited one).
    pub declared_in: String,
    /// Its NatSpec, its `@inheritdoc` resolved.
    pub natspec: Vec<Tag>,
    /// Where it is declared.
    pub span: Span,
}

/// An event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// Its canonical signature.
    pub signature: String,
    /// Its first topic, the signature's Keccak-256; `null` for an anonymous event.
    pub topic: Option<Word>,
}

/// The constructor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Constructor {
    /// Its parameters.
    pub inputs: Vec<Param>,
    /// Whether it is payable.
    pub payable: bool,
    /// Its NatSpec.
    pub natspec: Vec<Tag>,
}

/// An immutable state variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Immutable {
    /// The id the stages' placeholders name.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// Its type.
    pub abi_type: String,
}

/// A storage variable's place, as solar's storage layout gives it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StorageVar {
    /// Its name.
    pub name: String,
    /// Its slot.
    pub slot: Int,
    /// Its byte offset in the slot.
    pub offset: u32,
    /// Its type, as the storage layout names it (`t_uint256`,
    /// `t_mapping(t_address,t_uint256)`...).
    #[serde(rename = "type")]
    pub ty: String,
    /// The contract that declares it.
    pub declared_in: String,
}

/// A contract's external interface, linearization, storage and NatSpec.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Interface {
    /// The contract.
    pub contract: String,
    /// Whether it is abstract, an interface or a library, rather than a concrete contract.
    pub concrete: bool,
    /// Its external entry points, by selector.
    pub functions: Vec<Function>,
    /// Its events.
    pub events: Vec<Event>,
    /// Its constructor, if it declares one.
    pub constructor: Option<Constructor>,
    /// Whether it has a fallback function, and if so whether it is payable.
    pub fallback: Option<Mutability>,
    /// Whether it has a receive function.
    pub receive: bool,
    /// Its immutables.
    pub immutables: Vec<Immutable>,
    /// Its storage variables.
    pub storage: Vec<StorageVar>,
    /// Its C3 linearization, the contract first.
    pub linearization: Vec<String>,
    /// The contract's own NatSpec (`@custom:invariant`...).
    pub natspec: Vec<Tag>,
}
