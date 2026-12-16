//! What binds a contract's stages to its source, compiler, options and bytecode, and where stack
//! scheduling put each MIR block and value.

use crate::{Hex, Sha256};
use serde::{Deserialize, Serialize};

/// A source file and its digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourceFile {
    /// The path as solar was given it.
    pub path: String,
    /// The SHA-256 of its bytes.
    pub sha256: Sha256,
}

/// The kind of a stage file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum StageKind {
    /// Lowered MIR.
    Mir,
    /// Scheduled EVM IR.
    Sched,
    /// EVM IR after a pass.
    Evm,
}

/// One stage of the export, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StageEntry {
    /// The stage's document, relative to the manifest (`Stage0.json`, `Mir1.json`, `Sched.json`,
    /// `Evm3.json`...).
    pub file: String,
    /// The SHA-256 of that file.
    pub sha256: Sha256,
    /// The name Lean gives the stage's definition (`stage0`, `mir1`, `sched`, `evm3`...).
    pub definition: String,
    /// Its kind.
    pub kind: StageKind,
    /// Its index within its kind.
    pub index: u32,
    /// The pass that produced it.
    pub pass: String,
    /// The invocation of that pass in its pipeline, counted from 0 over every enabled
    /// invocation of that pass name: for MIR from the start of the module's whole pipeline,
    /// semantic passes included; for EVM IR from the start of the EVM IR pipeline. A pass that
    /// runs once, such as `backend-prepare` or `stack-schedule`, is always 0.
    pub pass_run: u32,
    /// The artifact this one was compared against and differs from, as solar named it: the stage
    /// before it, so that a pass's input and output are the pair `(previous, file)`. `null` for
    /// the first lowered MIR.
    pub previous: Option<String>,
}

/// The compiler that exported the stages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Compiler {
    /// Its version string (`0.8.39+commit.43f3cbb9.solar.0.3.1-dev`).
    pub version: String,
    /// The full commit it was built from, 40 hex digits; `null` when built outside git.
    pub commit: Option<String>,
    /// Whether its worktree had no changes to tracked files when it was built.
    pub tree_clean: bool,
    /// The SHA-256 of the running executable.
    pub binary_sha256: Sha256,
    /// The cargo profile (`debug`, `release`...).
    pub profile: String,
}

/// Program data after the code, such as creation code the runtime code copies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DataEntry {
    /// What the data holds (`data_key`): the first 8 bytes, in hex, of the SHA-256 of its kind
    /// and content.
    pub key: String,
    /// Its offset in the runtime bytecode.
    pub offset: u64,
    /// Its size in bytes.
    pub size: u64,
}

/// An immutable's placeholder in the runtime bytecode: a run of zero bytes the deployment code
/// overwrites.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ImmutablePlaceholder {
    /// The immutable.
    pub id: u32,
    /// The offset of its bytes.
    pub start: u64,
    /// Their count.
    pub bytes: u32,
}

/// The runtime bytecode the stages are checked against.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Bytecode {
    /// The whole runtime bytecode, data included, as `--emit=bin-runtime` prints it.
    pub hex: Hex,
    /// The SHA-256 of those bytes.
    pub sha256: Sha256,
    /// Where the code ends and program data starts (the length when there is no data).
    pub code_end: u64,
}

/// What binds a contract's stages to its source, compiler, options and bytecode
/// (`-Zemit-lean-stages`'s `stages.json`). A Lean binding of a stage pair names both files and
/// their digests from here, and the driver records this file's own SHA-256
/// (`Record::stage_manifest_sha256`), which the Lean side pins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StageManifest {
    /// The contract.
    pub contract: String,
    /// The Lean namespace of its definitions (`-Zlean-stages-namespace`, then the contract).
    pub namespace: String,
    /// The sources compiled, in the order solar read them.
    pub sources: Vec<SourceFile>,
    /// The compiler.
    pub compiler: Compiler,
    /// The command line after the program's name.
    pub arguments: Vec<String>,
    /// The EVM version.
    pub evm_version: String,
    /// The optimization goal (`gas`, `size`, `none`...).
    pub optimization: String,
    /// The stages, in order: lowered MIR by index, scheduled EVM IR, EVM IR by index.
    pub stages: Vec<StageEntry>,
    /// The runtime bytecode.
    pub bytecode: Bytecode,
    /// Program data after the code.
    pub data: Vec<DataEntry>,
    /// Immutable placeholders, by offset.
    pub immutables: Vec<ImmutablePlaceholder>,
    /// The import remappings the compile resolved imports with, in order.
    pub remappings: Vec<Remapping>,
    /// The digest of the transitive source closure: [`closure_sha256`] of `sources`
    /// (every file the compile read, imports included) and `remappings`.
    pub source_closure_sha256: Option<Sha256>,
}

/// An import remapping: in files under `context` (empty for all), an import starting with
/// `prefix` resolves under `path`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Remapping {
    /// The context.
    pub context: String,
    /// The prefix.
    pub prefix: String,
    /// The target path.
    pub path: String,
}

/// The digest of a source closure, over an unambiguous encoding: the bytes
/// `solar-certify closure 2` and a zero byte; the number of sources as a big-endian u64; for
/// each source, sorted by path bytewise, the path's length in bytes (big-endian u64), the path's
/// bytes and the 32 bytes of its digest; the number of remappings (big-endian u64); and for each
/// remapping, in order, its context, prefix and path, each as its length (big-endian u64) and
/// its bytes. A closure that names one path twice has no digest.
pub fn closure_sha256(sources: &[SourceFile], remappings: &[Remapping]) -> Result<Sha256, String> {
    use sha2::Digest;
    fn field(h: &mut sha2::Sha256, bytes: &[u8]) {
        h.update((bytes.len() as u64).to_be_bytes());
        h.update(bytes);
    }
    let mut sorted: Vec<&SourceFile> = sources.iter().collect();
    sorted.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    if let Some(w) = sorted.windows(2).find(|w| w[0].path == w[1].path) {
        return Err(format!("the closure names {:?} twice", w[0].path));
    }
    let mut h = sha2::Sha256::new();
    h.update(b"solar-certify closure 2\x00");
    h.update((sorted.len() as u64).to_be_bytes());
    for s in sorted {
        field(&mut h, s.path.as_bytes());
        h.update(s.sha256.0);
    }
    h.update((remappings.len() as u64).to_be_bytes());
    for r in remappings {
        field(&mut h, r.context.as_bytes());
        field(&mut h, r.prefix.as_bytes());
        field(&mut h, r.path.as_bytes());
    }
    Ok(Sha256(h.finalize().into()))
}

/// Where a value sits on the scheduled stack.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Slot {
    /// The return address.
    Ret,
    /// A word no value owns.
    Junk,
    /// The MIR value with this number.
    Value(u32),
}

/// Where a MIR block starts in the scheduled EVM IR and the stack layout at its entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ScheduledBlock {
    /// The MIR block.
    pub block: u32,
    /// The EVM IR block and the instruction in it where it starts, counted before label and jump
    /// fusion; `null` when it was not emitted.
    pub start: Option<(u32, u32)>,
    /// The stack at its entry, from the top.
    pub layout: Vec<Slot>,
    /// Whether it floats (emitted where a predecessor falls into it).
    pub floating: bool,
    /// The MIR block it falls through to, if any.
    pub continues: Option<u32>,
}

/// An internal call site's return.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ScheduledCall {
    /// The MIR block that calls.
    pub block: u32,
    /// The EVM IR block the callee returns to.
    #[serde(rename = "return")]
    pub return_block: Option<u32>,
    /// The stack below the call's arguments, from the top.
    pub below: Vec<Slot>,
}

/// One function's schedule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ScheduledFunction {
    /// The MIR function.
    pub function: u32,
    /// Its entry EVM IR block.
    pub entry: Option<u32>,
    /// Whether it returns to its caller.
    pub returns: bool,
    /// Whether scheduling rebuilt its body before emitting it.
    pub rebuilt: bool,
    /// Why the map is not exported for it, if it is not.
    pub unsupported: Option<String>,
    /// Its blocks.
    pub blocks: Vec<ScheduledBlock>,
    /// Its internal call sites.
    pub calls: Vec<ScheduledCall>,
}

/// Where stack scheduling put each MIR block and value (`schedule.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    /// The contract.
    pub contract: String,
    /// Each scheduled function.
    pub functions: Vec<ScheduledFunction>,
}
