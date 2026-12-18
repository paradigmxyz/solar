# solar-certify

The certification driver: it compiles a contract with solar, exports its backend stages and
source facts as [`solar-certify-schema`](../certify-schema) documents, checks the provenance of
every input against the pins, asks Lean to prove the requested tier through a `certify_request`,
and writes the run's record, verdict and receipt manifest. It replaces the orchestration of
`scripts/certify` and `tools/certify`'s shell and Python helpers; until the Lean side reads the
schema documents, those stay and the Lean-text outputs keep working.

Lean and the driver talk through files only: the driver reads Lean's answers from `lean_report`
and `replay_receipt` documents, never from Lean's output.

## Source-to-bytecode translation

Use [scripts/translate](../../scripts/translate) from this repository to
check a compilation, save the proof, and replay it in a separate process.
This is not the release tier. `run --tier compiled --prepare-translation`
is an input producer only; its successful exit is **not** a proof.

Use Linux with Python 3.10+, a clean checkout of each repository, the
pinned solc 0.8.35 and Lean toolchain, and trusted build directories. Run
from the compiler root. Use a new directory for the checker, not the
exporter's optional `SOLIDITY_LEAN_DIR`. The
[translation pin](../../tools/certify/solidity-lean.translation.rev)
selects this command only. It does not move either historical driver pin.

```bash
export LEAN_NUM_THREADS=1
unset SOLIDITY_LEAN_DIR LEAN LEAN_PATH
out=$(mktemp -d)
checker="$out/solidity-lean"
git clone https://github.com/paradigmxyz/solidity-lean.git "$checker"
git -C "$checker" switch --detach "$(cat tools/certify/solidity-lean.translation.rev)"
(
    cd "$checker"
    lake exe cache get
    lake build -KleanMemory=9000 Certify.Translation.Main Certify.Translation.Entry
)
SOLAR_BUILD_PROVENANCE=1 VERGEN_IDEMPOTENT=0 cargo build --locked --release \
    -p solar-compiler --bin solar -p solar-certify --bin solar-certify \
    -p solar-verify --bin solar-verify
export SOLAR="$PWD/target/release/solar" SOLAR_CERTIFY="$PWD/target/release/solar-certify"
export SOLC=/absolute/path/to/solc-0.8.35
cases=tools/certify/examples/lifecycle
scripts/translate "$checker" "$cases/ImmutableCtor.sol" --contract ImmutableCtor \
    --from-source --emit-deployed 37 --out "$out/immutable"
scripts/translate "$checker" "$cases/LoopRuntime.sol" --contract LoopRuntime \
    --from-source --creation 8 --out "$out/loop"
```

The first command checks the linked runtime installed by the constructor,
not the zero-filled template. It writes `runtime.bin` only after replay and
a uniform sufficient gas bound. The second checks deployment and later
calls with a per-call gas bound. The input `8` sets the initial limit; it
does not bound the loop argument. Both check one creation frame, not a
transaction or every constructor input. Neither statement is a theorem
about every program the compiler accepts.

Keep the reported `inputs_sha256` separately. To verify independently
with the same trusted checker, use
`scripts/translate "$checker" verify "$out/loop/store" "$INPUTS_SHA256"`.
Do not take the expected digest from the supplied store. The verifier
checks the proof terms against the requested statement and reconstructs
the final module. Never import a received module. The checkout check
does not authenticate ignored build artifacts, executables or the host.
See the [checker guide](https://github.com/paradigmxyz/solidity-lean/blob/507d4b58246089b810902851938227e7aaa6b946/scripts/translation/README.md)
for checker locking, trust assumptions, statements and exit codes.

## Usage

```bash
cargo run -p solar-certify -- run FILE.sol [--contract C] [--name NAME] [--loops N] \
    [--tier compiled|functional|certified|lifecycle] [-- SOLAR_OPTIONS...]
```

`run --tier open_functional` is refused before any step: the driver has no route for a contract
that calls out yet.

`solar-certify pins` checks `tools/certify/pins.json` against `solidity-lean.rev`,
`solar-verify.pin` and `toolchain.sha256`; `solar-certify pins --write DIR` regenerates it from a
solidity-lean checkout at the pin.

`run --prepare-only` stops after the request, prints the `PREPARED` line and exits 0. Otherwise
`run` then builds solidity-lean's certify executable once and runs that frozen copy,
`.lake/certify-tool/certify`, by absolute path under `lake env`: its `modules` step, then the
builds of the module list Lean's report names, the kernel replay (`replay`) and the final check
(`check-final`); it writes the record, verdict, `receipts.sha256` and `MANIFEST.json`, and its last
line is the verdict's.

`run` takes the steps of `scripts/certify` in its order and with its messages; every refusal
prints `certify: error: MESSAGE` and exits non-zero:

1. The environment: a fixture cgroup root (`CERTIFY_CGROUP_ROOT`, `CERTIFY_PROC_ROOT`,
   `CERTIFY_TEST_CGROUP_ROOT`, `CERTIFY_TEST_PROC_ROOT`) is refused first; a variable the driver
   parses must be UTF-8, `CERTIFY_LAKE_JOBS`, `LEAN_MEMORY` and `CERTIFY_REPLAY_MEMORY` are positive
   integers, and the escape hatches `CERTIFY_ALLOW_UNPINNED` and `CERTIFY_ALLOW_FOREIGN_SOLAR` are
   refused when `CI=true` or `GITHUB_ACTIONS` is set (to any value).
2. The arguments: the source exists, the name is `[a-z][a-z0-9_]*_` and 8 hex digits (the rule
   the library stanza and the inputs commits read too; by default the source's stem and the first
   8 hex digits of its SHA-256, as `generic.py`'s `run_name`), the contract an identifier, `--loops`
   a number.
3. The pinned solidity-lean checkout, as `tools/certify/checkout.sh` finds it (`pins::checkout`):
   `SOLIDITY_LEAN_DIR` at `tools/certify/solidity-lean.rev`, or with `CERTIFY_PIN_BASE` one clean
   inputs commit on the pin, else the driver's own checkout in `target/certify/solidity-lean`.
4. The run's directory `CERTIFY_EXAMPLES/NAME` (default `Certified/NAME`): the source, the
   solar options (`options`, one per line, checked as `check_options` did), `loops`,
   `heartbeats` and `recdepth`. Everything the run writes past its inputs goes to a fresh
   directory of its own, `target/certify/runs/NAME.<random>` in the driver's checkout (outside
   the solidity-lean checkout, so no cache cleanup reaches it), made with mode 0700 and held
   open. The source staged there is the bytes the stage manifest was checked against, read once.
   The request's SHA-256 is kept: before the run reports it, before `PREPARED` and before each
   Lean step, the request is read again through the open directory without following a link and
   must match, and the directory's name must still name it.
5. solar: `SOLAR`, else this checkout's `target/debug/solar` (built with
   `SOLAR_BUILD_PROVENANCE=1` unless `CERTIFY_SKIP_BUILD`, since only such a build claims a clean
   tree); an ELF executable whose commit's compiler sources are this checkout's.
6. The compile (`--emit=bin-runtime`) and the export (`-Zemit-lean-stages` and
   `-Zemit-certify-facts`, under the namespace a `shape.json` names in `export_ns`, whose last
   segment must be the contract): the export must leave the bytecode as it is, the bytecode must
   be the pin `bytecode.hex` (written when missing), and the stage manifest must name the source
   with its SHA-256, the bytecode with its SHA-256, and every stage file with its own.
7. The generic route's envelope (`generic`): a source outside the subset, read from
   `source_facts`, or a runtime bytecode with opcodes outside the fragment ends the run `BLOCKED`
   (exit 3) before any build, as does a final EVM IR outside the loop checker's fragment, without
   a stack bound, or with an entry height below zero.
8. The `certify_request`, naming every document with its SHA-256: the export, `pins.json`
   (`tools/certify/pins.json`, checked against the files it comes from), `solc_ast.json` from
   the pinned solc, and the loop checker's `asm_cert.json` (route `loop`, else `known`, with the
   gas bound at the fuel `certify.py` fixed), with the routes and constructor widths the generic
   route chooses. The solc
   is `SOLC`, which must name an existing file (never a name looked up on `PATH`), else the
   first executable copy with the pin's SHA-256 in the checkout's or the home's cache; its
   canonical path is the one hashed, run and recorded, and a run without it is refused.

## The binding gate

```bash
cargo run -p solar-certify -- bind INVENTORY.json --report REPORT.json [--wp-dir DIR] \
    --inventory-sha256 SHA256 [--solar PATH] [--work DIR] [--lean-toolchain DIR] [--no-sandbox] \
    [--runs N] [--jobs N] [--control NAME]
cargo run -p solar-certify -- bind discover --jobs JOBS.json --solar BIN --base DIR --work DIR \
    --out DIR/INVENTORY.json --base-commit COMMIT [--base-repository OWNER/NAME] [--parallel N] \
    --wp-dir DIR --checker-repository NAME --checker-commit COMMIT [--lean-toolchain DIR]
```

`bind` checks a `binding_inventory` exactly and writes a `binding_report`; it exits 0 only when the
report is ok, and any failure, omission or error exits non-zero and still writes the report once
the inventory can be read. Every reason it fails is printed as `bind: REASON`; the report's own
`why` holds those outside any one job, pair or control (the inventory, the bases, the run's
directory and the admission), and each job, pair and control holds its own.

Every input is hashed from the bytes that are used. The inventory is read once, and its digest
and parse come from the same bytes. solar is copied once into the new directory `<work>.solar`
(file and directory mode 0555); the copy is hashed, checked against the pin and is the only binary
any compile runs. Each job copies its closure into its own `jobs/<job>/input`, hashes the
copies against the inventory and compiles from them, in that directory with the relative source,
so a file changed after it was hashed is never compiled. The gate runs wpgate from a view of the
package, the new directory `<work>.wpgate` (for `bind discover` too): every entry of
`--wp-dir` (resolved to a realpath once), of its `.lake` and of `.lake/build` is a symbolic link
to the package's own, except `.lake/build/bin`, a read-only directory holding only a read-only
copy of the package's `.lake/build/bin/wpgate`, read once. wpgate finds its package from its own
path, so it reaches the package through the view, and the file that runs is the copy the gate
hashed. No program runs to find the Lean toolchain: it is `--lean-toolchain`, an absolute
directory, else the elan toolchain the package's `lean-toolchain` names under `ELAN_HOME` (else
`~/.elan`), and before anything runs its realpath must hold an executable regular `bin/lean`, no
symbolic link out of it, and exactly the files `tools/certify/toolchain.sha256` records. The
copy's digest must be the pinned `checker.executable_sha256` before the first pair, before and
after each pair and after the last, and its device, inode, size and change times must be the
same before and after each pair; anything else fails the run. Every step starts its program by
absolute path, never one found on a `PATH`, and the step wrapper itself sets the program's
directory and, for a Lean check, its only variables. A job's input kind comes from its source's extension, and a declared
input that disagrees is refused; the digest chain records the closure the export observed, which
the job's declared closure must equal.

1. The inventory is read once: its SHA-256 is that of the bytes parsed, and must be
   `--inventory-sha256`. Before anything runs the gate refuses: fewer than two `--runs`, a solar
   binary whose SHA-256 is not the pinned `compiler.binary_sha256`, no job, duplicate job or pair
   ids, a transition (job, previous, file) listed twice, pairs naming unknown or failing jobs,
   sources outside the inventory's directory (`..`, `.`, absolute paths, symbolic links out of
   it), malformed commits or digests, an option the gate owns or one that stops the compile
   (`--version`, `--help`, `--emit*`, `-o`, `--out-dir*`, `--language*` (the job's `input`
   gives the language), `--standard-json`, `-Zemit-lean-stages*`, `-Zlean-stages-namespace*`,
   `-` for stdin), an argument solar would read as another input file (one that is not an
   option, a remapping or the value of an option that takes one), a job whose `sources` omit its source (a job that
   must fail lists only its source), and a `source_closure_sha256` that is not
   `manifest::closure_sha256` of the job's `sources` and the `[context:]prefix=path` remappings
   of its options.
2. The solar checkout's `HEAD` must be one base plus exactly the allowed patches of its
   repository, in order: from `HEAD`, each allowed patch, last first, has exactly one parent in
   its stored commit object, and the first's is the base. Every commit object read, the base's
   included, must hash (SHA-1, or SHA-256 for a 64-digit ID) to the ID it is stored as. Git runs
   from `/usr/bin:/bin` with the caller's variables and configuration dropped and replacement
   objects off, and a checkout with replacement refs, a grafts file or a shallow history is
   refused.
3. Each job compiles `--runs` times (default 1), each run into a new directory
   `WORK/run/jobs/<id>/run<n>` (an existing one is refused),
   after its source's digest and every closure file's digest on disk are checked (a changed file
   fails the job without compiling) and the solar binary is hashed again, with its options, the
   source as given, `--emit=bin-runtime` and `-Zemit-lean-stages=<dir>/gen`. Without `--solar` the driver builds solar with
   `SOLAR_BUILD_PROVENANCE=1`. A job that compiles must exit 0 and leave exactly the stage
   documents `stages.json` lists, each with its digest, a chain from `Stage0.json` (no previous;
   pass `input` for a MIR input, the lowering pass otherwise), the bytecode's digest, the
   inventory's compiler commit, the binary that ran (and the pinned one), a clean tree, the sources
   it read equal to the job's closure exactly (and `stages.json`'s `source_closure_sha256`, when
   present, the job's), and each
   stage's Lean file listed with its digest in `manifest.json`; it gets a `DigestChain` whose
   `options_sha256` is that of the options, one per line. A job that must fail must exit non-zero
   and leave no bindable file (`Stage*`, `Mir*`, `Sched*`, `Evm*`, `stages*`, `manifest*`,
   `Manifest*`, `Bytecode*` `.lean` or `.json`, nor a `.staging` or `.pending` directory). Every
   later run must exit as run 0 did and leave the same files with the same bytes, once each
   run's own directory path is replaced by `<run>`; any difference fails the job.
4. Each pair's stages must be adjacent stages of its job with the pair's pass and invocation.
   Lean must be handed the export's own two Lean files with their checked digests. Lean runs
   `<view>/.lake/build/bin/wpgate pair --before F --before-sha256 H --after F --after-sha256 H
   --report PATH` in `--wp-dir` with only these variables: `PATH`, the toolchain's `bin` then
   `/usr/bin:/bin`; `LEAN_SYSROOT`, the toolchain; `LEAN_PATH`, the package's and the toolchain's
   libraries; and `WPGATE_BUILD_DIR`, a new build directory of its own (`fresh_imports`). Only a
   `lean_report` that did not exist before the check and that a check exiting 0 wrote is read, and
   nothing else counts towards a control: the theorem checked, its axioms among `propext`,
   `Classical.choice` and `Quot.sound`, and `probes.imports` (`[{path, sha256}]`) the export's
   Lean files with the digests their check recorded, besides `.olean` files under the package's
   `.lake/build`. The report's `probes.package_imports` (`[{path, sha256}]`), folded with
   `manifest::closure_sha256` without remappings, must be the pinned `checker.imports_sha256`,
   and every theorem of `checker.theorems` must be checked, on those axioms, with exactly its
   pinned statement once `{before}` and `{after}` are replaced by the pair's two stage
   definitions (`<namespace>.<definition>` from `stages.json`). The report records the checker
   the gate observed (`checker`) when the executable did not change and every pair gave the
   same imports digest. The pair's files are hashed again before and after Lean. A pair without
   a result is an omission.
5. The refusing controls (`bind::Control`), each in its own directory under `WORK/controls`,
   must each be refused for their own reason: `omitted-pair`, `extra-file`,
   `substituted-import`, `stale-import`, `failed-compile-leftover`, `stage0-mislabelled`,
   `wrong-compiler`, `non-fresh-output`, `stale-binding-module`, `wrong-checker-binary`,
   `wrong-checker-imports`, `wrong-theorem-statement`, `missing-compiler-digest` and
   `null-compiler-digest` (the last two edit the inventory's text, which must be refused as it is
   read: the compiler's digest is required). Its own reason is the driver's check the control is
   for refusing the job or pair it edits (`Control::caught`), recorded where that check
   refuses, or, for `omitted-pair`, the pair without a result; for the last two, exactly the
   refusal of the field. A reason's words never count, nor does Lean's exit, a missing report or
   anything a report says. `--control NAME` runs one
   control as the gate's run instead, so its refusal fails the report and the command exits 1
   with the control's own reasons.

Compiles, and then Lean checks, run `--jobs` at a time (default 1); the report keeps the
inventory's order.

`bind discover` compiles each job of a jobs file (`{"jobs": [{"id", "source", "options"}]}`,
sources relative to `--base`) once, each into a new directory under `--work`, and writes the
`binding_inventory` the exports imply, in `--base` so its sources resolve: one job `<id>-<contract>`
per exported contract of a source that compiled, one job `<id>` expected to fail per source whose
compile exited non-zero, and one pair per MIR stage whose pass is `dce` (its previous stage and
invocation from `stages.json`, theorem `WPGatePair.refines`, module empty). The compiler is the
exports' commit and the binary's digest; the allowed patches are the checkout's commits between
`--base-commit` and `HEAD`. The checker is pinned from one probe run of wpgate in `--wp-dir` on
the first pair: the executable's digest, the imports digest of its report and the statement of
every theorem it reports, with the pair's stage definitions abstracted to `{before}` and
`{after}`; its repository and commit are `--checker-repository` and `--checker-commit`, and
discovery refuses when no pair is found. A source that compiles without exporting a contract
cannot be an inventory job and is printed. The inventory is validated as `bind` loads it before it is written.

Every compile and Lean run goes through the step wrapper: the read-only home but its output or
run directory (unless `--no-sandbox`, which only `bind` without `--wp-dir` accepts: the Lean
check runs only in the sandbox), and a child cgroup of `CERTIFY_CGROUP_PARENT` capped at
`CERTIFY_LAKE_JOBS * LEAN_MEMORY` MB without swap. Without `CERTIFY_CGROUP_PARENT`, or when the
gate's own cgroup fails the admission a run passes before Lean, the report fails before anything
runs and `bind discover` refuses. The admissions go to the report, one per invocation, named
by the control (`main` for the inventory's own run), the job and the step:
`bind-<control>-<job>-run<N>-compile` for a compile and `bind-<control>-<job>-<pair>-lean` for a
pair's check, so no run or control overwrites another's record. An
admitted step starts as the hidden `solar-certify hold`, which waits in its cgroup until the
admission is read and then runs the command in the same process, so a command that ends at once
is still admitted.

## Around Lean

- `CERTIFY_CLEAN_BUILD=1` removes every build directory of the checkout and its path dependencies
  (not `.lake/packages`) and, by name, the `.lake` caches `guard::CLEAN_BUILD_CACHES` lists
  (`build`, `config`, `certify-tool`, `certify-sysroot`, `certify-toolchain`) first; without
  it the run records the trusted-build caveat. The checkout's `.lake` is opened once without
  following a link and the caches are removed through that handle; a `.lake` that is a symbolic
  link is refused, so what it points at is never removed.
- Each Lean step sees its request at `/tmp/certify-run` (`sandbox::RUN_MOUNT`), in its
  sandbox's own fresh `/tmp`, as a sealed copy: the request, its source, every document it
  names and every stage of its stage manifest, read through the descriptor the driver holds
  without following a link, checked against the digests the run recorded
  (`run::request_inputs`), written into a fresh tmpfs inside the sandbox and then remounted
  read-only. The `modules`, `replay` and `check-final` steps run in a sandbox whose home is
  read-only but the package's `.lake/build`, and for the `modules` step also the run's library
  `Certified/<name>` (`lake::run_library`), which the driver makes, refusing a link at it or at
  `Certified`; the lakefile stays read-only, so it must already declare that library. Each build's
  step wrapper gets the descriptor, the
  request and its digest (`--run-fd`, `--request`, `--request-sha256`) and makes the same copy,
  and the further sandbox of each Lean process mounts that copy again over its own fresh `/tmp`
  (`CERTIFY_RUN_MOUNT`). No path, name or link outside the sandbox reaches the copy, so a step
  that changes the run's files by the directory's own path, through a hard link, or after the
  directory moved still reads what the run checked, and whatever it leaves changed fails the run
  at its end. The only writable part is the run's `out/` (Lean's report, the replay's receipt
  and the final check's document) and `replay/` (the pinned replay's closure): each is opened
  once per request without following a link, before anything is removed, and that one handle
  removes a stale document, is mounted writable in each step of the request (passed to a build's
  wrapper as `--output`) and reads what it wrote; a process outside that renames the directory
  or links another in its place cannot redirect a step's writes. The driver copies the replay's
  receipt to `replay_receipt.json`. A wrapper that refuses to start a step exits 125
  (`step::REFUSED`), which is never a module that does not check.
  The output of every lake process goes to the run's `lake.log`, opened through the held
  directory and never through a link.
- The run ends with the digests the driver took, never taken again: before the record, receipts,
  manifest or verdict is written, the source, the request, every document it names (the
  exports, the pins and solc's AST) and the replay's receipt are read again through the held
  directory and must still have them. The verdict is written
  last, by an atomic rename, as is `PREPARED`'s, only after the request, its source and every
  document it names pass the same check; a refused run leaves no verdict.
- The kernel replay runs in its own step cgroup, `certify-replay-PID` in
  `CERTIFY_CGROUP_PARENT`, capped at `CERTIFY_REPLAY_SHARDS * CERTIFY_REPLAY_MEMORY` MiB plus
  1024 MiB for its coordinator and lake, without swap, and made as `admit.sh replay` makes it.
  The replay is the first process of its own PID namespace and moves itself into the step once
  the process that waits for it has forked off, so the driver and that process stay in the
  driver's cgroup and the step holds only processes the replay can move. The replay then
  delegates in the step (solidity-lean's `Certify/Audit/Cgroup.lean`): its processes into
  `certify-replay-N-coordinator`, and each shard into `certify-replay-N-shard-K`, capped at
  `CERTIFY_REPLAY_MEMORY` MiB without swap. However the replay ends, the step is killed and
  removed with the cgroups made in it. A run without `CERTIFY_CGROUP_PARENT` refuses the
  replay.
- Every module builds through the hidden `solar-certify step` wrapper (after `CERTIFY_WRAP`): a
  mount namespace whose home is read-only but the package's `.lake/build` (`sandbox.sh`), and,
  when `CERTIFY_CGROUP_PARENT` names a delegated cgroup, a child cgroup capped at
  `CERTIFY_LAKE_JOBS * LEAN_MEMORY` MB without swap (made as `admit.sh replay` makes its step:
  an absolute parent below the root that enables memory for its children and holds the driver's
  cgroup, a step that did not exist, caps read back, the step removed on a refusal), whose
  admission goes to `admission/<step>.json` and into the manifest. However the step ends, what
  is left in its cgroup is killed (`cgroup.kill`) and the cgroup is removed with the cgroups made
  in it, deepest first, and one that cannot be removed fails the step; a TERM, INT or HUP to the
  wrapper does the same and then ends it with that signal. Before any lake process starts, the run is
  admitted against its own cgroup as `admit.sh JOBS MB` admits it: not the root cgroup, its
  `memory.max` a byte count of at least `CERTIFY_LAKE_JOBS * LEAN_MEMORY` MiB and its
  `memory.swap.max` 0, one job included; the refusals before Lean and `--prepare-only` start no
  lake, so they need no such cgroup. The library modules the run's modules import outside the
  run (read from their headers) must each be listed in `tools/certify/run_imports.json`, which
  holds the SHA-256 of every module's source at the solidity-lean pin it names, and every listed
  source must be the pin's (`guard::RunImports`). So must every module of the package that the
  listed ones import, directly or through one another, unless the package has built it already
  (the certify executable's closure); anything else fails the run before any build. A module's
  source is looked up in the package and in every `srcDir` its lakefile sets, and a module two
  of those directories have fails the run.
  The package's oleans are then snapshotted, those library modules built, each through the step
  wrapper as the run's modules are, then the module list Lean's report names, and any change
  outside that list and the listed library modules fails the run (`guard_build.py`).
- The kernel replay's receipt is checked once, by `run::check_replay`, wherever it is read (the
  proof's `lake::check_receipt` and the decision alike): it must be of the run's published theorem
  and statement, allow exactly `propext`, `Classical.choice` and `Quot.sound`, and account for the
  whole closure; any other receipt fails the run before the final check.
- The negative controls: unless the run passes `--no-negatives`, each mutation with a site in
  the run's stages is written as a mutant in its own directory,
  `negatives/<id>/` (`guard::write_mutants`), and goes through Lean there: the directory, held,
  is the one each step mounts, so Lean reads the mutant's request at
  `<mount>/certify_request.json` and writes only its reports. Each control's builds are guarded
  as the run's are, but build no library module: a control importing one the run did not import
  fails the controls. The positive run's oleans (its modules' and the listed library modules')
  are checked byte-identical before and after each control (`guard::Positive`), and a change
  fails the controls. A control passes when a report of its parts or its final check refuses some
  theorem with the class solidity-lean's table expects, wherever it does: the class alone is credited, not
  the obligation it is refused at. A run whose mutants cannot be written, or any of whose
  controls does not pass, records the caveat `negatives: ...` and stays below `CERTIFIED`, as
  a run with `--no-negatives` does.
- solar-verify: the `pins` document's `BinaryPin` has no fields for `solar-verify.pin`'s
  `binary` and `tree`, so `provenance::check_solar_verify` reads them (and checks the binary's
  SHA-256) from `tools/certify/solar-verify.pin` until a schema minor version adds them.

## Files of a run

Relative to the run's own directory under `target/certify/runs` (`run::Layout`), which the
`request:` line names:

| file | kind | written by |
|---|---|---|
| `gen/<Contract>/stages.json` and its stages | `stage_manifest`, `stage` | solar `-Zemit-lean-stages` |
| `facts/<Contract>/interface.json`, `source_facts.json` | `interface`, `source_facts` | solar `-Zemit-certify-facts` |
| `certify_request.json` | `certify_request` | the driver |
| `out/lean_report.json`, `out/replay_receipt.json`, `out/check_final.json` | `lean_report`, `replay_receipt` | Lean |
| `replay/` | the pinned replay's closure | Lean |
| `replay_receipt.json` | `replay_receipt`, the bytes the driver read from `out/` | the driver |
| `lake.log` | the output of every lake process | the driver |
| `record.json`, `verdict.json`, `MANIFEST.json` | `record`, `verdict`, `run_manifest` | the driver |
| `receipts.sha256` | one `<sha256>  <path>` line per receipt | the driver |

## Modules

- `run`: the argument and option checks, the compile and export, the manifest checks, the
  request, the decision from Lean's report and replay, and the record, verdict and manifest.
- `bind`: the binding gate, its checks, the Lean check behind a trait, and the refusing controls
  as typed edits.
- `cli`: the command line.
- `pins`, `provenance`: `tools/certify/pins.json`, the pinned checkout, the solar binary's
  provenance, the clean-tree check and the toolchain digest.
- `resources`, `sandbox`: cgroup v2 admission, per-step child cgroups and the read-only-home
  mount namespace for Lean steps, and the olean guard.
- `lake`: `lake build` of the module list Lean's report names, behind a trait tests fake.
- `scan`: the export checks and the code scan.
- `verdict`: the driver's last line and exit status.
- `negatives`: typed edits of stage documents for the negative controls; each expected refusal
  class is the one solidity-lean's `Certify/Negative/table.json` gives the mutation's entry, read
  from the pinned checkout (whose table must have the digest `LEAN_TABLE_SHA256`).

## Tests

```bash
cargo nextest run -p solar-certify
```

`bind`'s tests run every check and control on committed exports of the exporter's solar
(`tests/fixtures/bind/exports`) with a fake Lean, and the real compile with the workspace's solar
when it exports stage documents (skipped otherwise). `tests/it` ports `tools/certify/test.sh`'s refusals that come before any Lean runs; it uses the
workspace's solar (`SOLAR`, else `target/debug/solar`; build it with `cargo build --bin solar`)
and is skipped without one outside CI. Snapshots are blessed with `SNAPSHOTS=overwrite`.
