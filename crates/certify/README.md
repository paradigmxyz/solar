# solar-certify

The certification driver: it compiles a contract with solar, exports its backend stages and
source facts as [`solar-certify-schema`](../certify-schema) documents, checks the provenance of
every input against the pins, asks Lean to prove the requested tier through a `certify_request`,
and writes the run's record, verdict and receipt manifest. It replaces the orchestration of
`scripts/certify` and `tools/certify`'s shell and Python helpers; until the Lean side reads the
schema documents, those stay and the Lean-text outputs keep working.

Lean and the driver talk through files only: the driver reads Lean's answers from `lean_report`
and `replay_receipt` documents, never from Lean's output.

## Usage

```bash
cargo run -p solar-certify -- run FILE.sol [--contract C] [--name NAME] [--loops N] \
    [--tier compiled|functional|open_functional|certified|lifecycle] [-- SOLAR_OPTIONS...]
```

`solar-certify pins` checks `tools/certify/pins.json` against `solidity-lean.rev`,
`solar-verify.pin` and `toolchain.sha256`; `solar-certify pins --write DIR` regenerates it from a
solidity-lean checkout at the pin, whose `.lake/packages` must hold every package its manifest
pins, each exactly at its revision: each package's `sha256` is `provenance::package_digest` of
that checkout (every file outside `.git` and `.lake` directories, by path, kind and content).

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
   refused when `CI=true` or `GITHUB_ACTIONS` is set (to any value). Outside CI too, a run that
   would write a record, a verdict or a receipt manifest refuses them: only `--prepare-only`
   accepts them, as a scratch run that writes no verdict (it prints its `PREPARED` or `BLOCKED`
   line, and `certify: a scratch run ...` on standard error), no record and no manifest.
2. The arguments: the source exists, the name is `[a-z][a-z0-9_]*_` and 8 hex digits (the rule
   the library stanza and the inputs commits read too; by default the source's stem and the first
   8 hex digits of its SHA-256, as `generic.py`'s `run_name`), the contract an identifier, `--loops`
   a number.
3. The pinned solidity-lean checkout, as `tools/certify/checkout.sh` finds it (`pins::checkout`):
   `SOLIDITY_LEAN_DIR` at `tools/certify/solidity-lean.rev`, or with `CERTIFY_PIN_BASE` one clean
   inputs commit on the pin, else the driver's own checkout in `target/certify/solidity-lean`.
4. The run's inputs `CERTIFY_EXAMPLES/NAME` (default `Certified/NAME`): the source, the
   solar options (`options`, one per line, checked as `check_options` did), `loops`,
   `heartbeats`, `recdepth` and the bytecode pin `bytecode.hex`. Everything the run writes goes
   to its own directory `.lake/certify-runs/NAME` in the checkout, made afresh each run and outside
   its source tree, so the exporter's files never meet the modules Lean writes for the run under
   `Certified/NAME` or a committed export: the export, a copy of the source, the request and every
   document it names, Lean's reports (each part writes `<module>.report.json` there), the record,
   the verdict and the receipt manifest.
5. solar: `SOLAR`, else this checkout's `target/debug/solar` (built with
   `SOLAR_BUILD_PROVENANCE=1` unless `CERTIFY_SKIP_BUILD`, since only such a build claims a clean
   tree); an ELF executable whose commit's compiler sources are this checkout's.
6. The compile (`--emit=bin-runtime`) and the export (`-Zemit-lean-stages` and
   `-Zemit-certify-facts` into the run's directory, under the run's own namespace
   `-Zlean-stages-namespace=SolarTV.Export.NAME`, or under the one the inputs' `shape.json` names
   in `export_ns`, whose last segment must be the contract): the export must leave the bytecode
   as it is, the bytecode must be the pin `bytecode.hex` (written when missing), the stage
   manifest must name the run's namespace, and it must pass the provenance check every route
   passes (below, [Provenance on every route](#provenance-on-every-route)).
7. The generic route's envelope (`generic`): a `source_facts` document without what the statement
   reads (each feature's name, line and detail, each loop's function and line) is refused; a source
   outside the subset, a runtime bytecode with opcodes outside the fragment, or a final EVM IR
   outside the loop checker's fragment, without a stack bound it accepts or with an entry height
   below zero (a return the checker sends to every return label reaching a call site whose frame
   holds more words, which `asm_cert.py` wrote into a certificate Lean cannot state) ends the run
   `BLOCKED` (exit 3) before any build.
8. The `certify_request`, naming every document with its SHA-256: the export (`stage_manifest`,
   `interface`, `source_facts`), `pins.json` (checked against the files it comes from),
   `solc_ast.json` from the pinned solc (`SOLC`, else the checkout's or the home's cache), and
   `asm_cert.json`: the loop checker's certificate
   `solar-certify-infer` infers (route `loop`, else `known`, as `asm_cert.py` picked) with the gas
   bound `gasBoundL` at the block fuel `certify.py` fixed (the final EVM IR's blocks times the
   square of one more than its call sites, times one more than the iterations the first lowered
   MIR's loops run), the bound the Python driver's statement states. A functional or certified run
   adds `spec_export.json` from this checkout's solar-verify (below: `--emit-spec-json` on the
   run's copy of the source), and is refused, as `generic.py` refused it, when no function has a
   spec. The request carries the routes and constructor widths
   the generic route chooses. Not yet: `any_caller` and the zero-call succeeds witness, which
   `generic.py` decides from its Lean probe (the request states the fixed caller, and a spec
   without succeeds-if conditions is recorded as a caveat); `loop_fuel` and `loop_candidate`,
   since the loop routes that need them are `BLOCKED` before the request; and `backend_output`,
   since the driver runs no backend.

## Provenance on every route

Every route of a run, the loop routes included, starts from one export, and
`run::compile_and_export` checks it once, in `run::check_provenance`, before anything reads it.
The stage manifest must name:

- the run's source with its SHA-256, the bytecode solar printed with its SHA-256, and every stage
  document with the digest of the file beside it;
- the solar that ran: `compiler.commit` is the commit its `--version` reports,
  `compiler.binary_sha256` the SHA-256 the driver hashed before the compile, and
  `compiler.tree_clean` is true (only a scratch run, `--prepare-only` with
  `CERTIFY_ALLOW_FOREIGN_SOLAR=1`, accepts an unclean tree);
- exactly the `arguments` the driver ran solar with: the source, the run's options,
  `--emit=bin-runtime` and the export flags;
- the `evm_version` and `optimization` the options state (`--evm-version`, `-O` or `--optimize`;
  an option the run leaves out leaves solar's default, which the `arguments` check already binds);
- no remapping, and a `source_closure_sha256` that is `manifest::closure_sha256` of its sources.

Only that check makes a `run::Provenance`, every `run::Export` carries one, and `run::finish`, the
one writer of a record, refuses a record whose commit, solar digest or options are not the ones
the check passed. A loop the generic route does not unroll (`Route::LoopErasure`,
`Route::While`) is exported and checked as any other source and then ends `BLOCKED` at the
envelope (step 7), before any request, so no loop route writes a record yet; when one is enabled,
it starts from the same checked export. `tests/it/provenance.rs` edits each field after solar
writes it, on a plain source and on a counted loop, and every edit is refused.

`tools/certify`'s loop route (`generic.py`'s loop branch, then `loop_final.py`) did not run
through `scripts/certify`: it published a `CERTIFIED` verdict at the bounded loop tier after
comparing the source's digest, the runtime bytes with a fresh compile and the shape of the stage
list, and only the presence of a compiler name. No stage digest, compiler commit, tree state or
binary digest from the manifest, option, EVM version, optimization or bytecode pin was compared
(its gate's own comment says so), the solar digest was checked only when `CERTIFY_SOLAR_SHA256`
was set, and `CERTIFY_ALLOW_FOREIGN_SOLAR=1` waived the foreign-solar check with no CI refusal and
no caveat. `scripts/certify` itself checked the stage digests, the sources and the bytecode, but
not the manifest's compiler, arguments, EVM version or optimization against the run.

## The binding gate

```bash
cargo run -p solar-certify -- bind INVENTORY.json --report REPORT.json [--wp-dir DIR] \
    --inventory-sha256 SHA256 [--solar PATH] [--work DIR] [--lake LAKE] [--no-sandbox] [--runs N]
    [--jobs N] [--control NAME]
cargo run -p solar-certify -- bind discover --jobs JOBS.json --solar BIN --base DIR --work DIR \
    --out DIR/INVENTORY.json --base-commit COMMIT [--base-repository OWNER/NAME] [--parallel N] \
    --wp-dir DIR --checker-repository NAME --checker-commit COMMIT [--lake LAKE]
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
so a file changed after it was hashed is never compiled. wpgate runs through `lake exe`, which
cannot run a copy: the digest of `.lake/build/bin/wpgate` must be the pinned
`checker.executable_sha256` before the first pair, before and after each pair and after the last,
and any other digest fails the run. A job's input kind comes from its source's extension, and a declared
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
   repository, in order (`git rev-list --reverse BASE..HEAD`).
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
   `lake exe wpgate pair --before F --before-sha256 H --after F --after-sha256 H --report PATH` in
   `--wp-dir`, with a new build directory of its own in `WPGATE_BUILD_DIR` (`fresh_imports`);
   only the `lean_report` it writes is read: the theorem checked, its axioms among `propext`,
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
   read: the compiler's digest is required). `--control NAME` runs one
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
run directory (unless `--no-sandbox`), and a child cgroup of `CERTIFY_CGROUP_PARENT` capped at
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

- Before the run's first lake process (`lake env which lean`, which runs the checkout's
  lakefiles, and every build after it), `provenance::lean_toolchain` checks what Lean runs on,
  and refuses on any difference: the checkout's `lean-toolchain` names the pinned toolchain; the
  directory elan installs it in (`ELAN_HOME`, else `~/.elan`, `toolchains/` and the name with
  `/` as `--` and `:` as `---`) is, every file of it, the one `tools/certify/toolchain.sha256`
  records, with executable `bin/lean` and `bin/leanchecker`; and `.lake/packages` holds exactly
  the pinned packages, each a git checkout whose `HEAD` is the pinned `rev`, whose working tree is
  that commit (no edited, missing, untracked or ignored file outside `.lake`; a submodule lake
  left empty is accepted), and whose files have the pinned `sha256`. Only then does lake run, and
  the toolchain `lake env` names must be that directory. The packages must be fetched before the
  run; a run fetches nothing. `provenance::tests::lean_inputs_are_checked_before_lake` refuses an
  edited toolchain file, another `lean-toolchain`, a package at another revision, with an edited
  tracked file, with an untracked file, of another digest, and an unpinned package, each with a
  fake lake that records no call.
- `CERTIFY_CLEAN_BUILD=1` removes every build directory of the checkout and its path dependencies
  (not `.lake/packages`), lake's configuration cache and the driver's `.lake/certify*` files but
  the runs' directories (`.lake/certify-runs`) first; without it the run records the
  trusted-build caveat.
- Every module builds through the hidden `solar-certify step` wrapper (after `CERTIFY_WRAP`): a
  mount namespace whose home is read-only but the package's `.lake/build` and the run's directory,
  where each part writes its `<module>.report.json` (`sandbox.sh`), and a child cgroup of the
  delegated cgroup `CERTIFY_CGROUP_PARENT` whose `memory.max` is the byte count
  `CERTIFY_LAKE_JOBS * LEAN_MEMORY` MiB and `memory.swap.max` 0, both read back, made as
  `admit.sh replay` makes its step (an absolute parent below the root that enables memory for its
  children and holds the driver's cgroup, and a step that did not exist; a refusal removes it);
  the build starts held (`solar-certify hold`) and runs only once the cgroup admits it, and its
  admission goes to `admission/<step>.json` and into the manifest. However the step ends, what is
  left in its cgroup is killed (`cgroup.kill`) and the cgroup is removed with the cgroups made in
  it, deepest first, and one that cannot be removed fails the step; a TERM, INT or HUP to the
  wrapper does the same and then ends it with that signal. Without `CERTIFY_CGROUP_PARENT` no
  Lean step runs. Before any lake process starts, the run is also admitted against its own cgroup
  as `admit.sh JOBS MB` admits it: not the root cgroup, its `memory.max` a byte count of at least
  `CERTIFY_LAKE_JOBS * LEAN_MEMORY` MiB and its `memory.swap.max` 0, one job included; the
  refusals before Lean and `--prepare-only` start no lake, so they need no such cgroup. The
  package's oleans are snapshotted before the builds and any change outside the module list
  Lean's report names fails the run (`guard_build.py`).
- The kernel replay's receipt is checked once, by `run::check_replay`, wherever it is read (the
  proof's `lake::check_receipt` and the decision alike): it must be of the run's published theorem
  and statement, allow exactly `propext`, `Classical.choice` and `Quot.sound`, and account for the
  whole closure; any other receipt fails the run before the final check.
- The kernel replay, `lake env .lake/certify-tool/certify replay REQUEST --memory
  CERTIFY_REPLAY_MEMORY --shards CERTIFY_REPLAY_SHARDS --document replay_receipt.json`, runs in a fresh step cgroup C of
  `CERTIFY_CGROUP_PARENT`, as the Lean side's `Certify/README.md` requires: C's `memory.max` is
  `N x MB` MiB plus 1024 MiB for the replay's coordinator and launcher (exactly `N x MB` let one
  step-wide OOM kill the coordinator), its `memory.swap.max` 0, both read back exactly; C, its
  `cgroup.procs` and its `cgroup.subtree_control` belong to the running user; the parent holds
  the driver's own cgroup, so that the driver may move lake into C (checked before anything is
  made), enables the memory controller in its subtree and C does not (the replay moves C's
  processes into its coordinator leaf and enables it there). Only lake, held until C admits it,
  and the replay it starts enter C. After it exits, C's admission and each shard's (from the
  result's `admission`: cgroup, cap and `memory.peak`) go to `admission/`, the result's `admission`
  object (with each shard's `oom_kill` and the shard cgroups it left) to
  `replay_admission.json`, and whatever is left in C is killed (`cgroup.kill`) and C is removed with
  the coordinator leaf, as a build step's cgroup is; a refusal once C is made removes it; a shard
  the OOM killer ran in, a shard cgroup left behind or a C that cannot be removed fails the run. A
  TERM, INT or HUP to the driver while the replay runs kills everything in C (`cgroup.kill`),
  removes C and ends the driver with that signal, as the step wrapper does. The
  launcher also runs in the step sandbox (`lake::replay_sandbox`), entered straight from the held
  process with no wrapper and no PID namespace (from inside one, the namespace's waiting parent
  reads as pid 0 in `cgroup.procs`, and the replay could not move it out of C): the home is
  read-only but the package's `.lake/build`, where lake takes its build lock, and the run's
  directory, where the receipt and the shard records (`replay/`) go, and `.lake/certify-tool` is
  read-only again. The replay re-invokes `.lake/certify-tool/certify`, the certify executable the
  driver froze before any module of the run built (never the package's `.lake/build/bin/certify`,
  which a build may write), as `certify replay-shard` for each shard, so the run is refused unless
  it and the driver's hold command stay readable and executable there, unchanged: under a read-only
  mount, not hidden by a fresh temporary directory (`/tmp` and the like), not writable, executable
  files on a file system without `noexec`.
- The final check, `lake env .lake/certify-tool/certify check-final REQUEST PROOF_MODULE HEX
  --report check_final.json`, always gets the proof module: the first module `NAME.Final` imports (its
  file found through the modules plan's `plan` probe) that is `NAME.<...>` but not
  `NAME.Statement`; and HEX, the run's runtime bytecode as the stage manifest's `bytecode.hex`
  holds it (lowercase), so its fresh-byte gate checks that the statement module's
  `runtimeBytes` are exactly the bytes solar emitted. A negative control's final check gets the
  same HEX. Every option of a Lean command is passed exactly once, with its value.
- The negative controls (`--no-negatives` skips them): the expected classes come from the pinned
  checkout's `Certify/Negative/table.json`. For each mutation, the first stage with a
  site for it is edited, written beside the original with a copy of the stage manifest, and
  named by `certify_request.<id>.json`, whose `negative` carries the id and expected class. The
  mutant's modules are built in order until one fails, or all build and the final check runs; it
  passes when a report its planned modules wrote (`<module>.report.json`, the modules plan's
  `plan` probe lists them) or `check_final.json` refuses a theorem with that class. The modules
  step's own report only plans and is never read for a class. Without the table no control runs,
  the run records a caveat and cannot reach `CERTIFIED`.

## The spec exporter

Two solar-verify binaries are in play, and they need not be one:

- The run's `spec_export` comes from this checkout's `crates/verify`, under the same rule as
  solar: `SOLAR_VERIFY`, else `target/debug/solar-verify`, built with
  `SOLAR_BUILD_PROVENANCE=1 cargo build --locked -p solar-verify --bin solar-verify` unless
  `CERTIFY_SKIP_BUILD` (as `generic.py`'s `build_solar_verify`). It must be an ELF executable
  whose `--version` names a full commit and `Tree Clean: true` (only a provenance build of a
  clean tree says so), and that commit's compiler sources (`crates`, which holds
  `crates/verify`, `Cargo.toml`, `Cargo.lock`) must be this checkout's committed ones
  (`CERTIFY_ALLOW_FOREIGN_SOLAR=1` accepts another with a caveat, and is refused in CI). The run
  writes `spec_exporter.json` (its path, commit and SHA-256), records the same object as the
  record's `solar_verify`, and lists `spec_export.json` and `spec_exporter.json` among the
  manifest's receipts.
- `tools/certify/solar-verify.pin` (commit 47fd2559, a build without `--emit-spec-json`) stays
  the loop routes' exporter: `tools/certify/loop_final.py`'s `spec_exporter` and
  `loop_cuts.py`'s `heads_exporter`, which the driver does not run yet (its loop routes are
  `BLOCKED`). `pins.json` carries it as `solar_verify`, "the spec exporter the loop routes
  use, when it is not this checkout's", and `solar-certify pins` checks it there; the
  `BinaryPin` has no fields for the pin's `binary` and `tree`, so
  `provenance::check_solar_verify` reads them (and checks the binary's SHA-256) from the pin
  file until a schema minor version adds them; `CERTIFY_SPEC_VERIFY_BINARY` and
  `CERTIFY_SPEC_VERIFY_TREE` override them, and the run records them with the rest of its
  environment. This checkout's build is not pinned in
  `pins.json`: it is built at run time, and debug builds are not reproducible across machines,
  so its digest is the run's record, not a pin.

## The step sandbox needs unprivileged user namespaces

Every Lean build of a run, and every compile and Lean check of `bind` without `--no-sandbox`,
runs in a new user and mount namespace that the driver enters without privileges (`unshare`).
Where the host forbids it, the driver refuses before the step starts, with
`unprivileged user namespaces are unavailable`. On Ubuntu 24.04 AppArmor restricts them by default;
allow them with

```bash
sudo sysctl kernel.apparmor_restrict_unprivileged_userns=0
```

(and `/etc/sysctl.d/` to keep it across reboots). Elsewhere, `kernel.unprivileged_userns_clone=1`
(Debian kernels) and a non-zero `user.max_user_namespaces` are the usual settings.

## Files of a run

Relative to the run's directory (`run::run_dir`, `.lake/certify-runs/NAME` in the checkout;
`run::Layout`):

| file | kind | written by |
|---|---|---|
| `gen/<Contract>/stages.json` and its stages | `stage_manifest`, `stage` | solar `-Zemit-lean-stages` |
| `facts/<Contract>/interface.json`, `source_facts.json` | `interface`, `source_facts` | solar `-Zemit-certify-facts` |
| `certify_request.json` | `certify_request` | the driver |
| `lean_report.json` (the modules plan), `<module>.report.json` (each part), `check_final.json`, `replay_receipt.json` | `lean_report`, `replay_receipt` | Lean |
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
- `negatives`: typed edits of stage documents for the negative controls; the expected refusal
  classes are data, in `negatives.json`.

## Tests

```bash
cargo nextest run -p solar-certify
```

`bind`'s tests run every check and control on committed exports of the exporter's solar
(`tests/fixtures/bind/exports`) with a fake Lean, and the real compile with the workspace's solar
when it exports stage documents (skipped otherwise). `tests/it` ports `tools/certify/test.sh`'s refusals that come before any Lean runs; it uses the
workspace's solar (`SOLAR`, else `target/debug/solar`; build it with `cargo build --bin solar`)
and is skipped without one outside CI. Snapshots are blessed with `SNAPSHOTS=overwrite`.
