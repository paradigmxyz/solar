#![doc = include_str!("../README.md")]
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/paradigmxyz/solar/main/assets/logo.png",
    html_favicon_url = "https://raw.githubusercontent.com/paradigmxyz/solar/main/assets/favicon.ico"
)]
#![cfg_attr(docsrs, feature(doc_cfg))]

use alloy_primitives::Address;
use std::{fmt, num::NonZeroUsize, sync::OnceLock};

#[macro_use]
mod macros;

mod opts;
pub use opts::{CompileOpts, UnstableOpts};

mod lsp;
pub use lsp::LspArgs;

mod utils;

pub mod version;

pub use colorchoice::ColorChoice;

/// Whether the target is single-threaded.
///
/// We still allow passing `-j` greater than 1, but it should gracefully handle the error when
/// spawning the thread pool.
///
/// Modified from `libtest`: <https://github.com/rust-lang/rust/blob/96cfc75584359ae7ad11cc45968059f29e7b44b7/library/test/src/lib.rs#L605-L607>
pub const SINGLE_THREADED_TARGET: bool =
    cfg!(target_os = "emscripten") || cfg!(target_family = "wasm") || cfg!(target_os = "zkvm");

str_enum! {
    /// Compiler stage.
    #[derive(strum::EnumIs, strum::FromRepr)]
    #[strum(serialize_all = "kebab-case")]
    #[non_exhaustive]
    pub enum CompilerStage {
        /// Source code parsing.
        ///
        /// Includes lexing, parsing to ASTs, import resolution which recursively parses imported files.
        Parsing,
        /// ASTs lowering to HIR.
        ///
        /// Includes lowering all ASTs to a single HIR, inheritance resolution, name resolution, basic type checking.
        Lowering,
        /// Analysis.
        ///
        /// Includes type checking, computing ABI, static analysis.
        Analysis,
    }
}

impl CompilerStage {
    /// Returns the next stage, or `None` if this is the last stage.
    pub fn next(self) -> Option<Self> {
        Self::from_repr(self as usize + 1)
    }

    /// Returns the next stage, `None` if this is the last stage or the first stage if `None` is
    /// passed.
    pub fn next_opt(this: Option<Self>) -> Option<Self> {
        Self::from_repr(this.map(|s| s as usize + 1).unwrap_or(0))
    }
}

str_enum! {
    /// Compiler input language.
    #[derive(Default)]
    #[derive(strum::EnumIs)]
    #[strum(serialize_all = "lowercase")]
    #[non_exhaustive]
    pub enum Language {
        #[default]
        Solidity,
        Yul,
        Mir,
        EvmIr,
    }
}

impl Language {
    /// Returns whether this language is parsed as source code.
    pub const fn is_source(self) -> bool {
        matches!(self, Self::Solidity | Self::Yul)
    }
}

str_enum! {
    /// A version specifier of the EVM we want to compile to.
    ///
    /// Defaults to the latest version deployed on Ethereum Mainnet at the time of compiler release.
    #[derive(Default)]
    #[strum(serialize_all = "camelCase")]
    #[non_exhaustive]
    pub enum EvmVersion {
        // NOTE: Order matters.
        Homestead,
        TangerineWhistle,
        SpuriousDragon,
        Byzantium,
        Constantinople,
        Petersburg,
        Istanbul,
        Berlin,
        London,
        Paris,
        Shanghai,
        Cancun,
        Prague,
        #[default]
        Osaka,
        Amsterdam,
    }
}

impl EvmVersion {
    /// Returns the maximum deployed code size for this EVM version.
    pub fn runtime_code_size_limit(self) -> Option<usize> {
        match self {
            Self::Homestead | Self::TangerineWhistle => None,
            Self::Amsterdam => Some(65_536),
            _ => Some(24_576),
        }
    }

    /// Returns the maximum initcode size for this EVM version.
    pub fn initcode_size_limit(self) -> Option<usize> {
        match self {
            Self::Homestead
            | Self::TangerineWhistle
            | Self::SpuriousDragon
            | Self::Byzantium
            | Self::Constantinople
            | Self::Petersburg
            | Self::Istanbul
            | Self::Berlin
            | Self::London
            | Self::Paris => None,
            Self::Amsterdam => Some(131_072),
            _ => Some(49_152),
        }
    }

    pub fn can_overcharge_gas_for_call(self) -> bool {
        self >= Self::TangerineWhistle
    }
    pub fn supports_returndata(self) -> bool {
        self >= Self::Byzantium
    }
    pub fn has_static_call(self) -> bool {
        self >= Self::Byzantium
    }
    pub fn has_bitwise_shifting(self) -> bool {
        self >= Self::Constantinople
    }
    pub fn has_create2(self) -> bool {
        self >= Self::Constantinople
    }
    pub fn has_ext_code_hash(self) -> bool {
        self >= Self::Constantinople
    }
    pub fn has_chain_id(self) -> bool {
        self >= Self::Istanbul
    }
    pub fn has_self_balance(self) -> bool {
        self >= Self::Istanbul
    }
    pub fn has_base_fee(self) -> bool {
        self >= Self::London
    }
    pub fn has_blob_base_fee(self) -> bool {
        self >= Self::Cancun
    }
    pub fn has_prev_randao(self) -> bool {
        self >= Self::Paris
    }
    pub fn has_push0(self) -> bool {
        self >= Self::Shanghai
    }
    pub fn has_mcopy(self) -> bool {
        self >= Self::Cancun
    }
    pub fn has_clz(self) -> bool {
        self >= Self::Osaka
    }
    pub fn has_ext_call(self) -> bool {
        self >= Self::Prague
    }
    pub fn has_slot_num(self) -> bool {
        self >= Self::Amsterdam
    }
    pub fn has_extended_stack_ops(self) -> bool {
        self >= Self::Amsterdam
    }
    pub fn reachable_stack_depth(self) -> usize {
        if self.has_extended_stack_ops() { 235 } else { 16 }
    }
}

str_enum! {
    /// MIR optimization objective.
    #[derive(Default)]
    #[strum(serialize_all = "kebab-case")]
    #[non_exhaustive]
    pub enum OptimizationMode {
        /// Disable MIR optimization passes.
        None,
        /// Optimize for runtime gas.
        #[default]
        Gas,
        /// Optimize for bytecode size.
        Size,
    }
}

str_enum! {
    /// Revert reason string handling.
    ///
    /// Matches solc's `--revert-strings` and Standard JSON `settings.debug.revertStrings`.
    #[derive(Default)]
    #[strum(serialize_all = "camelCase")]
    #[non_exhaustive]
    pub enum RevertStrings {
        /// Keep user-supplied revert and require reason strings as written.
        #[default]
        Default,
        /// Drop user-supplied revert and require reason strings, keeping any side effects of
        /// evaluating them.
        Strip,
        /// Keep user-supplied reason strings and attach solc's messages to compiler-generated
        /// reverts, such as "Ether sent to non-payable function".
        Debug,
        /// Not implemented, matching solc.
        VerboseDebug,
    }
}

impl RevertStrings {
    /// Returns `true` if user-supplied revert reason strings are stripped.
    pub const fn is_strip(self) -> bool {
        matches!(self, Self::Strip)
    }

    /// Returns `true` if compiler-generated reverts carry `Error(string)` messages.
    pub const fn is_debug(self) -> bool {
        matches!(self, Self::Debug)
    }
}

str_enum! {
    /// Switch lowering strategy.
    #[derive(Default)]
    #[strum(serialize_all = "kebab-case")]
    #[non_exhaustive]
    pub enum SwitchLowering {
        /// Select a lowering from the optimization objective and cost model.
        #[default]
        Auto,
        /// Test every case in source order.
        Linear,
        /// Recursively split sorted cases.
        Binary,
        /// Dispatch through modulo buckets.
        Buckets,
        /// Dispatch through a dense indexed table.
        Dense,
        /// Dispatch through a collision-free indexed table.
        Perfect,
    }
}

str_enum! {
    /// Execution engine that generated code is tuned for.
    #[derive(Default)]
    #[strum(serialize_all = "kebab-case")]
    #[non_exhaustive]
    pub enum Tune {
        /// Tune for gas and bytecode size alone.
        #[default]
        None,
        /// Tune for an interpreter, which spends time on every executed instruction.
        Interpreter,
        /// Tune for a bytecode JIT, which resolves jump targets statically: emit no jump the JIT
        /// cannot resolve, and unroll small loops from the default optimizer runs.
        Jit,
    }
}

impl OptimizationMode {
    /// Returns whether codegen should favor bytecode size over runtime gas (`-O size`).
    #[inline]
    pub const fn is_size(self) -> bool {
        matches!(self, Self::Size)
    }

    /// Returns whether codegen should favor runtime gas over bytecode size (`-O gas`).
    #[inline]
    pub const fn is_gas(self) -> bool {
        matches!(self, Self::Gas)
    }

    /// Returns whether only the required passes run (`-O none`).
    #[inline]
    pub const fn is_none(self) -> bool {
        matches!(self, Self::None)
    }

    /// Returns the objective code is optimized for when `self` is the build's and `selected` the
    /// one its source selects, as `@custom:solar-optimize` does. A selection wins over the build's
    /// objective, `-O none` included.
    #[inline]
    pub const fn select(self, selected: Option<Self>) -> Self {
        match selected {
            Some(selected) => selected,
            None => self,
        }
    }
}

str_enum! {
    /// Type of output for the compiler to emit.
    ///
    /// Output names follow solc's `--combined-json`, extended with ETHDebug artifacts.
    #[strum(serialize_all = "kebab-case")]
    #[non_exhaustive]
    pub enum CompilerOutput {
        /// JSON ABI.
        Abi,
        /// AST JSON.
        Ast,
        /// Creation bytecode (deployment).
        Bin,
        /// Runtime bytecode (deployed).
        BinRuntime,
        /// Function signature hashes.
        Hashes,
        /// ETHDebug creation program, and the compilation record it references.
        Ethdebug,
        /// ETHDebug runtime program, and the compilation record it references.
        EthdebugRuntime,
        /// ETHDebug compilation record and resources, which hold the type and pointer tables, without
        /// bytecode generation.
        EthdebugResources,
        /// Legacy creation source map and source file list.
        Srcmap,
        /// Legacy runtime source map and source file list.
        SrcmapRuntime,
    }
}

impl CompilerOutput {
    /// Returns `true` for outputs produced by the codegen backend.
    pub fn is_codegen(self) -> bool {
        matches!(self, Self::Bin | Self::BinRuntime) || self.needs_debug_info()
    }

    /// Returns `true` for outputs that need final instruction debug metadata.
    pub fn needs_debug_info(self) -> bool {
        matches!(self, Self::Ethdebug | Self::EthdebugRuntime | Self::Srcmap | Self::SrcmapRuntime)
    }
}

/// `-Zdump=kind[,kind...][=paths...]`.
#[derive(Clone, Debug)]
pub struct Dump {
    pub kinds: Vec<DumpKind>,
    pub paths: Option<Vec<String>>,
}

impl Dump {
    /// Returns whether any requested dump requires the codegen pipeline.
    pub fn needs_codegen(&self) -> bool {
        self.kinds.iter().any(|kind| {
            matches!(
                kind,
                DumpKind::Mir
                    | DumpKind::MirCfg
                    | DumpKind::MirFinal
                    | DumpKind::EvmIr
                    | DumpKind::EvmIrRuntime
                    | DumpKind::EvmIrRuntimeScheduled
                    | DumpKind::DisasmDeploy
                    | DumpKind::DisasmRuntime
            )
        })
    }
}

impl std::str::FromStr for Dump {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (kinds, paths) = if let Some((kinds, paths)) = s.split_once('=') {
            let paths = paths.split(',').map(ToString::to_string).collect();
            (kinds, Some(paths))
        } else {
            (s, None)
        };
        let kinds = kinds
            .split(',')
            .map(|kind| kind.parse::<DumpKind>().map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        Ok(Self { kinds, paths })
    }
}

str_enum! {
    /// A kind of output to dump. See [`Dump`].
    #[strum(serialize_all = "kebab-case")]
    #[non_exhaustive]
    pub enum DumpKind {
        /// Print the AST.
        Ast,
        /// Print the HIR.
        Hir,
        /// Print textual MIR.
        Mir,
        /// Print MIR CFGs in DOT format.
        MirCfg,
        /// Print the final MIR the backend compiles, which `mir` prints only when optimizing.
        MirFinal,
        /// Print creation EVM IR.
        EvmIr,
        /// Print runtime EVM IR.
        EvmIrRuntime,
        /// Print runtime EVM IR as stack scheduling emits it, before the EVM IR pipeline.
        EvmIrRuntimeScheduled,
        /// Print deployment bytecode disassembly.
        DisasmDeploy,
        /// Print runtime bytecode disassembly.
        DisasmRuntime,
    }
}

str_enum! {
    /// How errors and other messages are produced.
    #[derive(Default)]
    #[strum(serialize_all = "kebab-case")]
    #[non_exhaustive]
    pub enum ErrorFormat {
        /// Human-readable output.
        #[default]
        Human,
        /// Solc-like JSON output.
        Json,
        /// Rustc-like JSON output.
        RustcJson,
    }
}

str_enum! {
    /// Human-readable error message style.
    #[derive(Default)]
    #[strum(serialize_all = "kebab-case")]
    #[non_exhaustive]
    pub enum HumanEmitterKind {
        /// ASCII decorations.
        Ascii,
        /// Unicode decorations (default).
        #[default]
        Unicode,
        /// Short messages.
        Short,
    }
}

/// A single import remapping: `[context:]prefix=path`.
#[derive(Clone)]
pub struct ImportRemapping {
    /// The remapping context, or empty string if none.
    pub context: String,
    pub prefix: String,
    pub path: String,
}

impl std::str::FromStr for ImportRemapping {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some((prefix_, path)) = s.split_once('=') {
            let (context, prefix) = prefix_.split_once(':').unzip();
            let prefix = prefix.unwrap_or(prefix_);
            if prefix.is_empty() {
                return Err("empty prefix");
            }
            Ok(Self {
                context: context.unwrap_or_default().into(),
                prefix: prefix.into(),
                path: path.into(),
            })
        } else {
            Err("missing '='")
        }
    }
}

impl fmt::Display for ImportRemapping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.context.is_empty() {
            write!(f, "{}:", self.context)?;
        }
        write!(f, "{}={}", self.prefix, self.path)
    }
}

impl fmt::Debug for ImportRemapping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ImportRemapping({self})")
    }
}

/// A single library address for linking: `[path.sol:]Name=0xADDRESS`.
#[derive(Clone, PartialEq, Eq)]
pub struct LibraryAddress {
    /// The source path, or `None` when the address applies to any source.
    pub source: Option<String>,
    /// The library name.
    pub name: String,
    /// The library's deployed address.
    pub address: Address,
}

impl std::str::FromStr for LibraryAddress {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some((name, addr)) = s.split_once('=') else {
            return Err("missing '='");
        };
        let name = name.trim();
        let (source, name) = if let Some((source, name)) = name.rsplit_once(':') {
            (Some(source.trim()), name.trim())
        } else {
            (None, name)
        };
        if name.is_empty() {
            return Err("empty library name");
        }
        let addr = addr.trim();
        if !addr.starts_with("0x") {
            return Err("library address must be prefixed with `0x`");
        }
        let address = addr.parse().map_err(|_| "invalid library address")?;
        Ok(Self {
            source: source.filter(|source| !source.is_empty()).map(str::to_owned),
            name: name.into(),
            address,
        })
    }
}

impl fmt::Display for LibraryAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(source) = &self.source {
            write!(f, "{source}:")?;
        }
        write!(f, "{}={:#x}", self.name, self.address)
    }
}

impl fmt::Debug for LibraryAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LibraryAddress({self})")
    }
}

/// Parses a `--libraries` argument the way `solc` does: a `Name=0xADDRESS` or
/// `[path.sol:]Name=0xADDRESS` spec, a comma- or whitespace-separated list of
/// those specs, or the path of a regular file that contains them.
///
/// An inline value with a single `=` is one spec, so a source path in it may
/// contain spaces.
pub fn parse_libraries_option(s: &str) -> Result<Vec<LibraryAddress>, String> {
    let path = std::path::Path::new(s);
    let data = if path.is_file() {
        let mut data = String::new();
        std::fs::File::open(path)
            .and_then(|mut file| std::io::Read::read_to_string(&mut file, &mut data))
            .map_err(|e| format!("failed to read libraries file `{s}`: {e}"))?;
        data
    } else if s.matches('=').count() == 1 {
        let spec = s.trim();
        return Ok(vec![spec.parse::<LibraryAddress>().map_err(|e| format!("{e} in `{spec}`"))?]);
    } else {
        s.to_owned()
    };
    let mut libraries = Vec::new();
    for spec in data.split(|c: char| c.is_whitespace() || c == ',') {
        let spec = spec.trim();
        if spec.is_empty() {
            continue;
        }
        libraries.push(spec.parse::<LibraryAddress>().map_err(|e| format!("{e} in `{spec}`"))?);
    }
    Ok(libraries)
}

/// Wrapper to implement a custom `Default` value for the number of threads.
#[derive(Clone, Copy)]
pub struct Threads(pub NonZeroUsize);

impl From<Threads> for NonZeroUsize {
    fn from(threads: Threads) -> Self {
        threads.0
    }
}

impl From<NonZeroUsize> for Threads {
    fn from(n: NonZeroUsize) -> Self {
        Self(n)
    }
}

impl From<usize> for Threads {
    fn from(n: usize) -> Self {
        Self::resolve(n)
    }
}

impl Default for Threads {
    fn default() -> Self {
        Self::resolve(usize::from(SINGLE_THREADED_TARGET))
    }
}

impl std::str::FromStr for Threads {
    type Err = <NonZeroUsize as std::str::FromStr>::Err;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse::<usize>().map(Self::resolve)
    }
}

impl std::fmt::Display for Threads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::fmt::Debug for Threads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Threads {
    /// Resolves the number of threads to use.
    pub fn resolve(n: usize) -> Self {
        Self(NonZeroUsize::new(n).unwrap_or_else(get_threads))
    }
}

fn get_threads() -> NonZeroUsize {
    static THREADS: OnceLock<NonZeroUsize> = OnceLock::new();
    *THREADS.get_or_init(|| std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN))
}

str_enum! {
    /// Audits source debug information around compiler passes.
    #[strum(serialize_all = "kebab-case")]
    pub enum Debugify {
        /// Report instructions without a location and lost source origins without rejecting the
        /// compilation.
        Report,
        /// Reject a pass that leaves an instruction without a location, for focused metadata
        /// tests.
        Check,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use strum::IntoEnumIterator;

    #[cfg(not(feature = "serde"))]
    use serde_json as _;

    #[test]
    fn selection_picks_the_objective_of_any_build() {
        use OptimizationMode::{Gas, None, Size};
        assert_eq!(Gas.select(Option::None), Gas);
        assert_eq!(Gas.select(Some(Size)), Size);
        assert_eq!(Size.select(Some(Gas)), Gas);
        assert_eq!(None.select(Some(Size)), Size);
        assert_eq!(None.select(Option::None), None);
    }

    #[test]
    fn string_enum() {
        for value in EvmVersion::iter() {
            let s = value.to_str();
            assert_eq!(value.to_string(), s);
            assert_eq!(value, s.parse().unwrap());

            #[cfg(feature = "serde")]
            {
                let json_s = format!("\"{value}\"");
                assert_eq!(serde_json::to_string(&value).unwrap(), json_s);
                assert_eq!(serde_json::from_str::<EvmVersion>(&json_s).unwrap(), value);
            }
        }
    }

    #[test]
    fn libraries_option_parses_specs_and_files() {
        use std::io::Write;

        let addr = "0x1111111111111111111111111111111111111111";
        let parsed = parse_libraries_option(&format!("Math={addr}")).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Math");
        assert_eq!(format!("{:#x}", parsed[0].address), addr);
        assert_eq!(parsed[0].source.as_deref(), None);

        let qualified = parse_libraries_option(&format!("src/Lib.sol:Math={addr}")).unwrap();
        assert_eq!(qualified[0].name, "Math");
        assert_eq!(qualified[0].source.as_deref(), Some("src/Lib.sol"));

        let heap = "0x2222222222222222222222222222222222222222";
        let list = parse_libraries_option(&format!("Math={addr}, Heap={heap}")).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Math");
        assert_eq!(list[1].name, "Heap");

        let dir = std::env::temp_dir();
        let path = dir.join(format!(
            "solar-libraries-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        {
            let mut file = std::fs::File::create(&path).unwrap();
            write!(file, "src/Lib.sol:Math={addr}\nHeap={heap}\n").unwrap();
        }
        let from_file = parse_libraries_option(path.to_str().unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(from_file.len(), 2);
        assert_eq!(from_file[0].name, "Math");
        assert_eq!(from_file[0].source.as_deref(), Some("src/Lib.sol"));
        assert_eq!(format!("{:#x}", from_file[0].address), addr);
        assert_eq!(from_file[1].name, "Heap");
        assert_eq!(from_file[1].source.as_deref(), None);

        let spaced =
            parse_libraries_option(&format!("dir with spaces/Lib.sol:Math={addr}")).unwrap();
        assert_eq!(spaced.len(), 1);
        assert_eq!(spaced[0].name, "Math");
        assert_eq!(spaced[0].source.as_deref(), Some("dir with spaces/Lib.sol"));

        assert!(parse_libraries_option("Math").is_err());
        assert!(parse_libraries_option("/no/such/solar-libraries-file").is_err());
    }
}
