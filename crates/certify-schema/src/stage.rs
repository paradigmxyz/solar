//! The backend stages: lowered MIR and EVM IR programs, mirroring solidity-lean's
//! `SolarTV.MIR.Lowered` and `SolarTV.EVM.Program` constructor for constructor.
//!
//! `solar -Zemit-lean-stages` writes one [`Stage`] document per artifact (see
//! `crates/codegen/src/lean_stages.rs`). Every value the backend fixes late (entry heaps, heap
//! floors, allocation placements, published return buffers, data offsets and sizes) is already
//! resolved: a stage document never holds a placeholder.

use crate::Word;
use serde::{Deserialize, Serialize};

/// One stage of one contract's backend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Stage {
    /// The contract whose runtime code this is.
    pub contract: String,
    /// The stage's number within its kind: `0` for the first lowered MIR and for scheduled EVM
    /// IR, then one more for each later artifact of that kind that differs from the last.
    pub index: u32,
    /// The pass that produced it (`lower-evm-shaped`, `stack-schedule`, `legalize-revert`...).
    pub pass: String,
    /// The program, by kind.
    pub program: Program,
}

/// A stage's program, by kind: `{"mir": {...}}`, `{"sched": {...}}` or `{"evm": {...}}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Program {
    /// Lowered MIR (`MIR.Lowered.Module`).
    Mir(mir::Module),
    /// The runtime EVM IR as stack scheduling emits it (`EVM.Program.Program`).
    Sched(evm::Program),
    /// The runtime EVM IR after an EVM IR pass (`EVM.Program.Program`).
    Evm(evm::Program),
}

impl Program {
    /// The kind's name, as the stage manifest writes it.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Mir(_) => "mir",
            Self::Sched(_) => "sched",
            Self::Evm(_) => "evm",
        }
    }
}

/// Effects shared by MIR and EVM IR (`SolarTV.Machine`).
pub mod machine {
    use super::*;

    /// `SolarTV.CallKind`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "lowercase")]
    pub enum CallKind {
        /// `CALL`.
        Call,
        /// `CALLCODE`.
        Callcode,
        /// `DELEGATECALL`.
        Delegatecall,
        /// `STATICCALL`.
        Staticcall,
    }

    /// `SolarTV.ImmutableRead`: how an immutable's placeholder word is decoded.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub enum ImmutableRead {
        /// As it is.
        Word,
        /// Sign-extended from byte `byte`.
        SignExtend {
            /// `byte`.
            byte: Word,
        },
        /// Shifted left by `bits`.
        ShiftLeft {
            /// `bits`.
            bits: Word,
        },
    }

    /// `SolarTV.Effect`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[allow(missing_docs)]
    pub enum Effect {
        Mload,
        Mstore,
        Mstore8,
        Msize,
        Sload,
        Sstore,
        Tload,
        Tstore,
        Calldataload,
        Calldatasize,
        Callvalue,
        Caller,
        Address,
        Returndatasize,
        Log { topics: u32 },
        Keccak256,
        Env { name: String },
        Call { kind: CallKind },
        Calldatacopy,
        Mcopy,
        Returndatacopy,
        Gas,
        Immutable { id: u32, bytes: u32, read: ImmutableRead },
        Codecopy,
        Create,
        Create2,
    }
}

/// Lowered MIR (`SolarTV.MIR.Lowered`).
pub mod mir {
    use super::{evm::Op, machine::Effect, *};

    /// `Operand`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub enum Operand {
        /// The value numbered `id`.
        Value {
            /// `id`.
            id: u32,
        },
        /// A constant.
        Const {
            /// `word`.
            word: Word,
        },
    }

    /// `Placement`: where an allocation lives.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub enum Placement {
        /// At a fixed address.
        Static {
            /// `address`.
            address: Word,
        },
        /// On the heap, of a fixed size.
        Dynamic {
            /// `size`.
            size: Word,
        },
    }

    /// `Inst`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[allow(missing_docs)]
    pub enum Inst {
        Pure {
            dst: u32,
            op: Op,
            args: Vec<Operand>,
        },
        Effect {
            dst: Option<u32>,
            effect: Effect,
            args: Vec<Operand>,
        },
        Ne {
            dst: u32,
            a: Operand,
            b: Operand,
        },
        Assume {
            negated: bool,
            op: Op,
            args: Vec<Operand>,
        },
        Word {
            dst: u32,
            arg: Operand,
        },
        Call {
            dst: Option<u32>,
            callee: u32,
            args: Vec<Operand>,
            extras: Vec<Option<u32>>,
            publish: Option<Word>,
        },
        Low {
            dst: u32,
            bits: u32,
            arg: Operand,
        },
        Select {
            dst: u32,
            condition: Operand,
            yes: Operand,
            no: Operand,
        },
        HeapFloor {
            dst: u32,
            floor: Word,
        },
        Alloc {
            dst: u32,
            placement: Placement,
        },
    }

    /// `Terminator`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[allow(missing_docs)]
    pub enum Terminator {
        Jump { target: u32 },
        Branch { condition: Operand, yes: u32, no: u32 },
        Ret { offset: Operand, size: Operand },
        Revert { offset: Operand, size: Operand },
        Stop,
        Invalid,
        Switch { key: Operand, default: u32, cases: Vec<(Operand, u32)> },
        TailCall { callee: u32, args: Vec<Operand> },
        Leave { values: Vec<Operand> },
    }

    /// `Block`: its phis (each a value and its operand from each predecessor), instructions and
    /// terminator.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(deny_unknown_fields)]
    #[allow(missing_docs)]
    pub struct Block {
        pub phis: Vec<(u32, Vec<(u32, Operand)>)>,
        pub insts: Vec<Inst>,
        pub term: Terminator,
    }

    /// `Function`. A function the runtime entry cannot reach has no blocks.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Function {
        /// The function's name, for people; not part of the Lean term.
        pub name: String,
        /// The blocks, by the compiler's block number.
        pub blocks: Vec<Block>,
        /// Every value of every parameter, in order.
        pub params: Vec<u32>,
        /// The free memory pointer a runtime entry stores when it starts.
        pub entry_heap: Option<Word>,
    }

    /// `Module`: the functions, by the compiler's function number, and the runtime entry.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(deny_unknown_fields)]
    pub struct Module {
        /// `functions`.
        pub functions: Vec<Function>,
        /// `entry`.
        pub entry: u32,
    }
}

/// EVM IR (`SolarTV.EVM` and `SolarTV.EVM.Program`).
pub mod evm {
    use super::{machine::Effect, *};

    /// `EVM.Op`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[allow(missing_docs)]
    pub enum Op {
        Eq,
        Sub,
        Add,
        Mul,
        And,
        Or,
        Xor,
        Iszero,
        Not,
        Div,
        Sdiv,
        Mod,
        Smod,
        Exp,
        Addmod,
        Mulmod,
        Signextend,
        Lt,
        Gt,
        Slt,
        Sgt,
        Byte,
        Shl,
        Shr,
        Sar,
        Clz,
        Calldatasize,
        Returndatasize,
        Push {
            value: Word,
        },
        Pop,
        /// `index` is a `Fin 256`: `DUP<index + 1>`.
        Dup {
            index: u8,
        },
        /// `index` is a `Fin 256`: `SWAP<index + 1>`.
        Swap {
            index: u8,
        },
        /// `first` and `second` are `Fin 32` indices.
        Exchange {
            first: super::Fin32,
            second: super::Fin32,
        },
    }

    /// `EVM.Memory.Op`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[allow(missing_docs)]
    pub enum MemoryOp {
        Stack { op: Op },
        Load,
        Store,
        StoreByte,
        Size,
        Copy,
        Hash,
    }

    /// `EVM.Program.Instr`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[allow(missing_docs)]
    pub enum Instr {
        Op { op: MemoryOp },
        Effect { effect: Effect, arity: u32 },
        Jump { target: u32 },
        Jumpi { target: u32 },
        PushLabel { target: u32 },
        JumpDyn,
        JumpiDyn,
        JumpTable { targets: Vec<u32> },
        Stop,
        Ret,
        Revert,
        Invalid,
    }

    /// One block in program order: its label, for people, and its instructions. Jump targets
    /// are block positions in `Program::blocks`.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(deny_unknown_fields)]
    pub struct Block {
        /// The compiler's label of the block; not part of the Lean term.
        pub label: u32,
        /// The instructions.
        pub instrs: Vec<Instr>,
    }

    /// `EVM.Program.Program`: the blocks in program order.
    #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(deny_unknown_fields)]
    pub struct Program {
        /// `blocks`.
        pub blocks: Vec<Block>,
    }
}

/// A `Fin 32`: a number below 32.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Fin32(u8);

impl Fin32 {
    /// The number, when it is below 32.
    pub const fn new(n: u8) -> Option<Self> {
        if n < 32 { Some(Self(n)) } else { None }
    }

    /// The number.
    pub const fn get(self) -> u8 {
        self.0
    }
}

impl<'de> Deserialize<'de> for Fin32 {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let n = u8::deserialize(d)?;
        Self::new(n).ok_or_else(|| {
            serde::de::Error::custom(format_args!("{n} is not a Fin 32 index (at most 31)"))
        })
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Fin32 {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Fin32".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A Fin 32 index: an integer from 0 to 31.",
            "type": "integer",
            "minimum": 0,
            "maximum": 31
        })
    }
}
