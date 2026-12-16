# solar-certify-diff

A certificate says solar's bytes behave like SolidCore's reading of solc's AST. This harness checks
that reading against the compilers and a real EVM, call by call: a contract whose source
semantics disagree with solc fails this harness. It can run standalone or as a precheck through
[`solar-certify run --diff-tool`](../../../crates/certify/README.md#macos-and-linux).

`check` runs every generated valid call of one contract through three legs and requires them to
agree byte for byte: success or failure, return or revert data, logs, and the callee's storage
after the call.

1. **solc on EVM2.** The pinned solc (checked by SHA-256 against
   `scripts/refinement/gen.sh` in the solidity-lean checkout) compiles the source with its default
   pipeline at `--evm-version osaka`. Its constructor runs on EVM2 and the
   runtime code it returns runs each call.
2. **solar on EVM2.** solar's runtime bytecode, compiled with the certify driver's options
   (`-Ogas --evm-version osaka` by default) or given with `--solar-runtime` (the bytes a
   certificate binds), runs each call on EVM2.
3. **SolidCore.** solidity-lean's front end (`scripts/solc_ast_to_lean_source.py` with the pinned
   solc) imports the source. Lean evaluates the source side of the published statement on each
   call, observed by `Source.observe`:
   - `SolidCore.Refinement.Source.result?` (`solidCore`, `SolidCore/Refinement/Statement.lean`)
     for a contract whose constructor takes no parameters;
   - `Source.resultFromArgs?` on the deployment's words (`solidCoreFromArgs`) for one whose
     constructor does.

   Every call also runs on the runtime code alone (`Generic.Loop.runtimeResult?`, the loop
   route's `solidCoreRuntime`). This leg is compared where the constructor takes no parameters.
   This is testing, not proof. The file runs with `#eval`, which refuses anything that depends
   on `sorry`.

Both EVM legs are set up like the statement's `Target.run`: the code at `0x1000` with the call's
storage, one call from `0x2000` holding exactly the call value, the Osaka rules, chain 1, block 1 at
time 1, and no fees. The constructor runs as the callee's own code, so `address(this)` is `0x1000`
there too, as in SolidCore's construction.

The calls are the statement's valid calls (`genericValid`): an external function's selector
followed by any words, dirty ones included, from storage that covers the slots the constructor
writes. Each function gets all-zero arguments, each parameter's edge values, random clean values
and one dirty word per parameter. Each of these runs from four storages: the constructor's, small
values, random words and values near 2^256 at the constructor's slots and slots 0 to 3. Each
function also gets one call with value 1, and payable functions get one with value 1000. Random
sequences then carry solc's storage from call to call. Everything is seeded (`--seed`) and
reproducible.

Comparison rules:
- A call on which solar's bytes stop on a resource limit (out of gas, 1024 stack items or 1024 call
  frames) is not compared. The statement lets the bytecode fail that way below its gas bound.
  When only solc's bytecode stops so, there is no completed solc result. A difference between
  solar and SolidCore on that call is still a divergence, but agreement is not counted: the call is
  neither compared nor agreeing (`skipped_solc_resource_limit`).
- Any other difference is a divergence, labeled `solc-vs-solidcore`, `solar-vs-solidcore`,
  `solc-vs-solar` or `solidcore-no-result`. A valid call on which `Source.run` gives no result
  refutes the published statement. A difference between the two SolidCore routes is labeled
  `solidcore-runtime-vs-solidcore`.
- The constructor's storage is compared the same way, with SolidCore's construction on the same
  words (`Source.deployArgs?` when the constructor takes parameters).

Exit status:

| status | meaning |
|---|---|
| 0 | every leg agrees on every compared call, and every function has a compared call (`DIFF-AGREE`) |
| 1 | a divergence |
| 2 | the harness could not run (wrong solc, a compiler or Lean failing) |
| 3 | incomplete: the front end refuses the contract, or a function has no compared call (a dynamic parameter the generator does not build) |

When requested by the driver, only status 0 plus agreement for the exact inputs lets the run proceed.

`corpus --list LIST.tsv --out-dir DIR --jobs N` runs `check` on each row (`id`, source,
contract) and writes one report per row and `summary.tsv`. Only empty lines and lines starting with
`#` are skipped; a line of whitespace or tabs is a malformed record. Any other line must be exactly
three non-empty, unpadded, tab-separated fields. Each id must be `[A-Za-z0-9._/-]` with no `__` and
no empty, `.` or `..` path segment, and must name its own report file (`/` becomes `__`), distinct
from the others and from `all.json` and `summary.tsv`. Otherwise the whole list is refused (exit
2) before anything runs. It exits 2 if any row errors, else 1
if any diverges, else 3 if any is incomplete or the list is empty, else 0.

`frontend --list LIST.tsv --out-dir DIR` compares solar's own front end with solc's:

- solar's solc-compatible AST, which solar builds from its HIR (types, resolved declarations,
  linearizations), against solc's AST. Only the fields the importer reads are compared, read from
  the importer itself. References are compared by the declaration they resolve to, and type
  identifiers with their AST ids left out.
- The importer's Lean output from each AST.
- Whether each compiler accepts the source.

Each report carries a verdict. It agrees only when both compilers accept the source, the ASTs
match on every importer field, and the importer prints the same Lean from each. Any difference
between the two front ends diverges, including only one compiler or importer accepting the source.
Both refusing is incomplete. The command exits as `corpus` does.

The refusing controls are Rust tests (`src/tests.rs`, `cargo nextest run --locked -j1`). They need
`DIFF_LEAN_DIR`, `DIFF_SOLC`, `DIFF_SOLAR` and `DIFF_LAKE`, and fail without them.
Set `DIFF_SOLC_SHA256` to run them against an explicitly fingerprinted native solc. The
unedited counter must agree, and each edit must be caught:
- a `SUB` for the `ADD` in solar's bytes;
- SolidCore reading the counter with unchecked arithmetic (`controls/counter_unchecked.sol`);
- one identifier retyped in solar's AST.

A fifth test checks that a run writes nothing under `--lean-dir`. The harness writes only under
`--work` and `--out`, and needs no network.

For `check`, use `--out -` to print the JSON report on stdout. In this mode, diagnostics
go to stderr.

```sh
cargo build --release --locked -j1 --manifest-path tools/certify/diff/Cargo.toml
tools/certify/diff/target/release/solar-certify-diff check --source tools/certify/examples/counter.sol \
  --contract Counter --lean-dir LEAN_DIR --solc SOLC --solar SOLAR --lake LAKE --out report.json
```

`LEAN_DIR` is a solidity-lean checkout at `tools/certify/solidity-lean.rev`, with
`SolidCore.Refinement.Statement` and `SolidCore.Refinement.Generic.StageFrom` built.

Both compiled legs use the same pinned EVM2 revision as the workspace. The Lean leg runs natively on
macOS and Linux. Peak RSS is recorded on Linux when GNU `time` is available. On macOS, pass
`--solc-sha256 DIGEST` to check the chosen native solc binary explicitly.
