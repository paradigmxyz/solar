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
    [--tier compiled|functional|open-functional|certified|lifecycle] [-- SOLAR_OPTIONS...]
```

`solar-certify pins` checks `tools/certify/pins.json` against `solidity-lean.rev`,
`solar-verify.pin` and `toolchain.sha256`; `solar-certify pins --write DIR` regenerates it from a
solidity-lean checkout at the pin.

`run --prepare-only` stops after the request and any requested differential check, prints the
`PREPARED` line and exits 0. Otherwise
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
2. The arguments: the source exists, the name is lowercase letters, digits and `_`, the contract
   an identifier, `--loops` a number.
3. The pinned solidity-lean checkout, as `tools/certify/checkout.sh` finds it (`pins::checkout`):
   `SOLIDITY_LEAN_DIR` at `tools/certify/solidity-lean.rev`, or with `CERTIFY_PIN_BASE` one clean
   inputs commit on the pin, else the driver's own checkout in `target/certify/solidity-lean`.
4. The run's directory `CERTIFY_EXAMPLES/NAME` (default `Certified/NAME`): the source, the
   solar options (`options`, one per line, checked as `check_options` did), `loops`,
   `heartbeats` and `recdepth`.
5. solar: `SOLAR`, else this checkout's `target/debug/solar` (built unless
   `CERTIFY_SKIP_BUILD`); a native executable whose commit's compiler sources are this checkout's.
6. The compile (`--emit=bin-runtime`) and the export (`-Zemit-lean-stages` and
   `-Zemit-certify-facts`, under the namespace a `shape.json` names in `export_ns`, whose last
   segment must be the contract): the export must leave the bytecode as it is, the bytecode must
   be the pin `bytecode.hex` (written when missing), and the stage manifest must name the source
   with its SHA-256, the bytecode with its SHA-256, and every stage file with its own.
7. The `certify_request`, naming every document with its SHA-256, the pins
   (`tools/certify/pins.json`, checked against the files it comes from) among them.

## macOS and Linux

On macOS, use the Rust driver's `--prepare-only` mode to compile, export stages and write a proof
request. The optional EVM2 cross-check also runs natively and compares SolidCore with the two
compilers' bytecode. All three legs read a read-only copy of the source bytes named by the request.
Build both binaries with Rust 1.100 and use a solidity-lean checkout at the
repository's pin, with the two modules listed in the [differential runner guide] already built.

[differential runner guide]: ../../tools/certify/diff/README.md

```sh
cargo +1.100.0 build --locked -j1 --bin solar --bin solar-certify
cargo +1.100.0 build --locked -j1 --manifest-path tools/certify/diff/Cargo.toml

solc_bin="$(command -v solc)"
solc_sha="$(shasum -a 256 "$solc_bin" | cut -d ' ' -f 1)"
SOLAR="$PWD/target/debug/solar" SOLIDITY_LEAN_DIR=/path/to/solidity-lean \
  target/debug/solar-certify run tools/certify/examples/counter.sol --prepare-only \
  --name counter_experiment \
  --diff-tool tools/certify/diff/target/debug/solar-certify-diff \
  --diff-solc "$solc_bin" --diff-solc-sha256 "$solc_sha"
```

Use [while_sum.sol] with `--name while_sum_experiment` for the loop example.
The report counts resource-limited calls separately.

[while_sum.sol]: ../../tools/certify/examples/while_sum.sol

With `--diff-tool` and `--diff-solc`, the driver gives the runner the exact runtime bytes from
its request. It requires agreement for the same contract, source, solc pin, and runtime hash.
The runner sends its report through stdout (`--out -`), and the driver writes the checked report
and runner fingerprint to `Certified/NAME/diff.json`. A full run includes that file in its receipt
manifest. Linux blocks socket creation in the differential worker, including access to host Unix
sockets. The check compares sampled calls and is independent of what the Lean theorem proves.

### Native Counter certification

The Counter pilot compiles the pinned Solidity on macOS, generates an independent statement
that binds the fresh runtime bytes, and checks the published proof and its entire closure in
Lean. It uses the reviewed Counter specification and proof recipe from the pinned solidity-lean
checkout, including the checked non-vacuity witness.

```sh
uv run --no-project python tools/certify/native_counter.py \
  --lean-dir /path/to/solidity-lean \
  --driver target/debug/solar-certify --solar target/debug/solar \
  --out target/certify/counter-native
```

Use a fresh output directory. The runner records the source, proof request, runtime, compiler,
Lean executable and closure fingerprints in `native-replay.json`. A byte-change control must
fail the fresh-byte check before the unmodified theorem is replayed.

The native receipt records Seatbelt isolation and a Lean memory limit. The pinned package builds
can reuse Lake's compiled artifacts. This pilot uses a known Counter proof. The generic
`solar-certify run` production route and its cgroup-attested receipts use an x86-64 Linux host or
guest with the current toolchain and solc pins.
Build the binaries in that environment and run under the existing [Linux resource admission].
Omit `--prepare-only` and `--diff-solc-sha256` there. The full driver uses the repository's
solc binary pin. Keep the checkout, pinned Lean toolchain and proof work directory inside the
guest so the verifier sees the guest's native executables and cgroups.

[Linux resource admission]: ../../tools/certify/admit.sh

### Native WhileSum certification

The WhileSum example uses the annotated while-loop route. It regenerates the loop obligations
and NatSpec proof from the Solidity, exports the current compiler stages, and checks the
published theorem and its separate success witness in native Lean. The work directory is a
fresh clone of the pinned solidity-lean tree, seeded with the supplied checkout's Lake cache.

Use the official [solc 0.8.35 macOS binary] and a native Z3. The runner checks the solc digest.
Build the spec exporter from the same branch and record its digest in the run's spec receipt.

[solc 0.8.35 macOS binary]: https://github.com/argotorg/solidity/releases/tag/v0.8.35

```sh
cargo +1.100.0 build --locked -j1 --bin solar
cargo +1.100.0 build --locked -j1 -p solar-verify --bin solar-verify
uv run --no-project python tools/certify/native_while_sum.py \
  --lean-dir /path/to/solidity-lean --solar target/debug/solar \
  --solar-verify target/debug/solar-verify --solc /path/to/solc-0.8.35 \
  --z3 "$(command -v z3)" --out target/certify/while-sum-native
```

The record names the iteration and gas bounds, the exact runtime fingerprint, and the two
kernel replay receipts. The final replay also requires Lean to refuse a changed runtime byte.

### Native Events and Bank certification

Both examples use the Solidity and reviewed lowering recipes from the pinned
solidity-lean tree. The runner checks the recipe's AST against a fresh import, regenerates the
backend proofs, then replays the final theorem for the current runtime in the native Lean kernel.

The Events certificate checks the NatSpec success condition. The Bank certificate
checks the exported success conditions and postconditions for `deposit`,
`depositFor`, and `balanceOf` in the fixed call frame. It proves the balance and
total updates, the returned balances, and the quantified preservation of every
other account's balance. The mapping proof uses the explicit premise
`SolidCore.Spec.MapSlotsSeparated [0]`. Native replay records this premise in
its receipt and rechecks the conditional theorem. The source-to-runtime proof
also checks logs and covers calls with the certificate's stated gas bound.

Build `solar` and `solar-verify` as above, then build the EVM2 differential runner.

```sh
cargo +1.100.0 build --locked -j1 --manifest-path tools/certify/diff/Cargo.toml
uv run --no-project python tools/certify/native_runtime.py --contract Bank --tier certified \
  --lean-dir /path/to/solidity-lean --solar target/debug/solar \
  --solar-verify target/debug/solar-verify --solc /path/to/solc-0.8.35 \
  --z3 "$(command -v z3)" --out target/certify/bank-native \
  --diff tools/certify/diff/target/debug/solar-certify-diff
```

Choose `--contract Events --tier certified` to run Events. Use a fresh output directory and a
pinned checkout with its Lake cache initialized.
`--cache PATH` can seed it from a previous native run's solidity-lean checkout.
The runner records the proof, replay and differential reports, the cache path, and the assumption
that reused dependency artifacts came from a trusted build. It rebuilds the replay checker from
the pinned source.
The EVM2 check uses the exact certified runtime for the Solar leg and compares it with solc's
runtime and SolidCore on the same sampled calls.

### Native ERC20Mock path certificate

Run `solar-certify-diff check --erc20-mock-paths` on the pinned OpenZeppelin
ERC20Mock. Supply the extracted project via `--project-root`, the original
`contracts/mocks/token/ERC20Mock.sol` via `--source`, and its flattened source
for SolidCore via `--lean-source`. Both EVM2 legs compile the original project.

The sequence funds the owner with `mint`, then checks `transfer`, `approve`, and
`transferFrom` from a distinct spender. A second `transferFrom` exceeds the
remaining allowance and must revert; a `burn` then removes part of the owner's
balance and a second `burn` of more than the remaining balance must revert. Each
step uses the agreed storage from the previous step. The report records the
callers, calldata, return or revert data, logs, and full resulting storage for
all seven calls.

On macOS, run the certificate and the native kernel replay with the pinned solc
and solidity-lean checkout. Build `solar` and the EVM2 runner as above, and have
`forge` and `cast` on your path.

```sh
uv run --no-project python tools/certify/native_erc20_mock.py \
  --lean-dir /path/to/solidity-lean --solar target/debug/solar \
  --solc /path/to/solc-0.8.35 --diff tools/certify/diff/target/debug/solar-certify-diff \
  --out target/certify/erc20-mock-native
```

The theorem binds these concrete calls and the starting storage to the exact
Osaka runtime. It checks each observation in SolidCore and in EthLib, with
EthLib's frame gas fixed at 10,000,000. This covers the sampled calls and their
state transitions. A separate EVM2 check covers deployment. The runner
requires the fresh-byte gate to reject a changed byte and writes the input,
runtime and kernel replay fingerprints to `record.json`.

For the symbolic backend check, add `--symbolic-backend` and choose a fresh
output directory. Lean compares the final EVM IR with the exact emitted bytes
for `transfer`, `approve`, `transferFrom`, `mint`, and `burn` from every caller
below `2^160` other than the contract, with arbitrary calldata and storage and
gas from 26,078,021. Lean checks that these calls never reach the dynamic string
getter blocks outside the assembly check's scope.

For nonpayable calls with enough calldata and canonical addresses, Lean also
checks the exact token effects. This covers the balance debit and credit,
approval, finite allowance spending, the unlimited allowance sentinel, logs,
custom-error payloads, and rollback. The sequence proof uses the complete
storage observed after approval as the starting storage of `transferFrom`.
It checks that a successful approval sets the next call's initial allowance
when the owner and spender match.

The mode runs the same calls in solidity-lean and on both solc's and Solar's
bytecode in EVM2, with two sequences starting from the deployment state. Cases include
self-transfer, zero spender, insufficient balance, allowance exhaustion,
rollback after an allowance write, the unlimited allowance sentinel, mint and burn
successes, zero-account rejections, overflow and insufficient-balance reverts.

Add `--symbolic-source` in place of `--symbolic-backend` to replay the
Solidity-to-runtime theorem. The driver imports the pinned ERC20Mock source and
applies the source checker patch in its scratch solidity-lean checkout. The
patch proves the ABI encoding of static custom errors and the wrapping storage
updates in the token paths against the SolidCore interpreter.

The theorem covers canonical, nonpayable ABI calls with symbolic callers,
addresses, amounts and starting storage. It connects SolidCore to final EVM IR
and the exact Osaka runtime through the same token observations. The existing
caller and gas bounds apply. The second call in the approval sequence uses
the full observed storage of the first call. The EVM2 matrix independently
compares sampled calls and deployment on the original Solidity inputs. The
receipt binds both the model patch and the kernel replay to the emitted bytes.

### Native Solady WETH path certificate

[WETH](native_solady_weth.py) certifies Solady's `deposit`, `receive`, and
`transfer` paths. `deposit` and `receive` run the inline-assembly `_mint` block of
Solady's ERC20; `transfer` runs the inherited ERC20 transfer block. The script
extracts the pinned `src/tokens/ERC20.sol` and `src/tokens/WETH.sol` from
`testdata/Solady.sol`, checks their digests and the `forge flatten` output, and
compiles the project with the pinned solc and Solar at Osaka. Build `solar`, the
EVM2 runner, `forge`, and `cast` as for ERC20Mock, then run:

```sh
uv run --no-project python tools/certify/native_solady_weth.py \
  --lean-dir /path/to/solidity-lean --solar target/debug/solar \
  --solc /path/to/solc-0.8.35 --diff tools/certify/diff/target/debug/solar-certify-diff \
  --out target/certify/weth-native --symbolic-source
```

The EVM2 certificate `--solady-weth-paths` checks a fresh deployment with
`deposit` of 100 and 0, a `receive` of 25, a `deposit` of 7, a `transfer` of 30,
a self-transfer of 5, a reverting transfer above the remaining balance, and the
`TotalSupplyOverflow` reverts of `deposit` and `receive` with value `2^256 - 1`;
the matrix checks two sequences and 21 compared calls, and the script runs the
matrix mode. The Lean input comes from the source checker patch in
[erc20-source/solidity-lean.patch](erc20-source/solidity-lean.patch),
which gives SolidCore the static-error and unchecked-storage rules introduced
for ERC20Mock and the Yul operations the mint and transfer blocks use
(including memory stores and loads, hashing, storage reads and writes, `log3`,
and raw `revert`). The importer accepts only that builtin allowlist, plain
word locals, and literal state-constant values; blocks using unsupported
builtins or storage references such as `.slot` or `.offset` stay opaque and
cannot be erased, and unsupported evaluation fails closed instead of inventing
a result.
The symbolic source theorem covers deposit, receive, and transfer for every
caller below `2^160` other than the contract, every call value below `2^256`
for the payable paths, every canonical transfer argument, and arbitrary
starting storage, with gas from 25,636,006. The backend theorem checks the final
exported EVM stage `evm11` and proves the supported calls never enter the blocks
outside the assembly checker's fragment; its runtime block check executes only
the receive, deposit, and transfer routes. The runner replays the theorem in
Lean's kernel, requires the fresh-byte control to fail on a changed byte, and
records the Solady snapshot, source, runtime, EVM2, and replay fingerprints in
`record.json`. Use `--symbolic-backend` in place of `--symbolic-source` to
replay the backend theorem instead.

## Around Lean

- `CERTIFY_CLEAN_BUILD=1` removes every build directory of the checkout and its path dependencies
  (not `.lake/packages`), lake's configuration cache and the driver's `.lake/certify*` files
  first; without it the run records the trusted-build caveat.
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
  `memory.swap.max` 0, one job included. A `--prepare-only` run needs no cgroup and starts
  lake only for an explicitly requested differential check. The package's oleans are snapshotted
  before the builds and any change outside the module list Lean's report names fails the run
  (`guard_build.py`).
- The kernel replay's receipt is checked once, by `run::check_replay`, wherever it is read (the
  proof's `lake::check_receipt` and the decision alike): it must be of the run's published theorem
  and statement, allow exactly `propext`, `Classical.choice` and `Quot.sound`, and account for the
  whole closure; any other receipt fails the run before the final check.
- The negative controls (`--no-negatives` skips them): the expected classes come from the pinned
  checkout's `Certify/Negative/negatives-table.json`. For each mutation, the first stage with a
  site for it is edited, written beside the original with a copy of the stage manifest, and
  named by `certify_request.<id>.json`, whose `negative` carries the id and expected class; the
  mutant passes when Lean's report refuses a theorem with that class. Without the table no
  control runs, the run records a caveat and cannot reach `CERTIFIED`.
- solar-verify: the `pins` document's `BinaryPin` has no fields for `solar-verify.pin`'s
  `binary` and `tree`, so `provenance::check_solar_verify` reads them (and checks the binary's
  SHA-256) from `tools/certify/solar-verify.pin` until a schema minor version adds them.

## Files of a run

Relative to the run's directory (`run::Layout`):

| file | kind | written by |
|---|---|---|
| `gen/<Contract>/stages.json` and its stages | `stage_manifest`, `stage` | solar `-Zemit-lean-stages` |
| `facts/<Contract>/interface.json`, `source_facts.json` | `interface`, `source_facts` | solar `-Zemit-certify-facts` |
| `certify_request.json` | `certify_request` | the driver |
| `lean_report.json`, `replay_receipt.json` | `lean_report`, `replay_receipt` | Lean |
| `record.json`, `verdict.json`, `MANIFEST.json` | `record`, `verdict`, `run_manifest` | the driver |
| `receipts.sha256` | one `<sha256>  <path>` line per receipt | the driver |

## Modules

- `run`: the argument and option checks, the compile and export, the manifest checks, the
  request, the decision from Lean's report and replay, and the record, verdict and manifest.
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

`tests/it` ports `tools/certify/test.sh`'s refusals that come before any Lean runs; it uses the
workspace's solar (`SOLAR`, else `target/debug/solar`; build it with `cargo build --bin solar`)
and is skipped without one outside CI. Snapshots are blessed with `SNAPSHOTS=overwrite`.
