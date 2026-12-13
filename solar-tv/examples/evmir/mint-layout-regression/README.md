# ERC20Mock mint regression bundle

This fixture is the first NanoCodex repair input. It pins the compiler
revision immediately before the gas-mode layout fix. The test calls
`mint(0x2222, 0)` in Cancun with warm storage slots, then compares the two
runtime images from the first physical-entry `block-layout` capture.
[Gas-boundary analysis](../../../CORRECTNESS.md#erc20mock-storage-write-gas-boundaries)

| Entry execution gas | Before layout | After layout |
| ---: | --- | --- |
| 2,916 | Out of gas | Out of gas |
| 2,917 | Success | Out of gas |
| 2,927 | Success | Out of gas |
| 2,928 | Success | Success |

## Reproduce

Run from the current Solar repository. Use a fresh directory under the
existing target directory for the historical worktree and its build.
The script uses the historical checkout's Python validator and Lean models.
The selected Python environment must support Python 3.14.

```sh
root="$PWD/target/nanocodex-mint"
revision=315627af25dc165f18d425baad6abddfc4281d06
mkdir -p "$root"
git worktree add --detach "$root/checkout" "$revision"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_BUILD_JOBS=1 LEAN_NUM_THREADS=1
cargo build --locked -j1 --manifest-path "$root/checkout/Cargo.toml" \
  --target-dir "$root/build" -p solar-compiler -p solar-tv-replay
(cd "$root/checkout/solar-tv" && lake build SolarTV)
export PYTHONPATH="$root/checkout/solar-tv"
python solar-tv/tools/mint_failure_bundle.py --checkout "$root/checkout" \
  --bin-dir "$root/build/debug" --output "$root/bundle"
python solar-tv/tools/mint_failure_bundle.py --checkout "$root/checkout" \
  --bin-dir "$root/build/debug" --output "$root/reproduced" \
  --from-bundle "$root/bundle"
```

The second invocation verifies the saved file hashes and repeats capture,
assembly, Lean checking, and Rust replay from the clean historical
checkout. It checks the new IR and bytecode hashes and the full Rust
observations against the original bundle. Reuse the pinned binaries from
the first invocation so the executable fingerprints match exactly.

## Bundle version 1

`bundle.json` records the source revision, tool fingerprints, pinned
compiler input and output fingerprints, capture identity, gas proof
obligation, check outcomes, and SHA-256 hashes for the saved artifacts.

- `before.evmir` and `after.evmir` are the captured pass inputs and outputs.
  The corresponding `.bin` files contain the assembled runtimes.
- `world.json` contains the calldata, journal, warm slots, and witness budget.
- `symbolic.json` and `symbolic.log` record the rejection of the strict
  `--mint-layout` proof at the success-path gas budget.
- `concrete.json` and `concrete.log` record the fixed-budget
  `--gas=refine` check. The kernel checks the witness and the independent
  Rust replay matches its observations.
- `rust-replay.json` records direct bytecode replay at all four gas budgets
  in the table.

The command exits successfully with `routing.route` set to `repair` when
the expected symbolic rejection, the concrete counterexample, and the raw
replay all agree. Other outcomes produce a `triage` receipt with the
available diagnostics. The `repair` status admits the bundle to the
NanoCodex proposal command.

## Request a NanoCodex proposal

Use a local NanoCodex checkout and a signed-in Codex provider. The command
builds a text-only SDK adapter with Rust 1.100.0 and starts one model
attempt, with a 180-second deadline by default. Use a fresh output directory
and configure the proposal profile. [NanoCodex setup](../../../docs/nanocodex-quickstart.md#set-up-the-checker-and-archived-compiler)

```sh
PYTHONPATH=solar-tv uv run --locked python solar-tv/tools/nanocodex_proposal.py \
  --nanocodex ../nanocodex \
  --bundle target/nanocodex-mint/bundle \
  --output target/nanocodex-m2/mint-layout
```

The default credential file is `~/.nanocode/auth.json`. Use `--auth-file`
to select another signed-in Codex credential file. The SDK sends the
archived layout source and the fingerprinted bundle to the selected model.
The model has no filesystem or shell tools. The command applies its text
edits only to the layout source in a detached checkout at the bundle's
revision.

Review `proposal.patch`, `explanation.txt`, and `nanocodex.log` in the
output directory. The run also saves the prompt, raw response, adapter
build log, and `receipt.json` with the inputs, tool fingerprints, and
proposal status. A proposal receipt records a patch prepared for review.

## Stage the reviewed correction

The saved proposal preserved every existing unconditional fallthrough.
That changed earlier layout rounds and increased revert-path gas despite
preserving the saved successful mint calls. The reviewed correction
reserves only gas-mode fallthroughs from storage-writing blocks into
shared joins and preserves the entry trace before a storage write. It
ports the narrower layout rule to the archived compiler revision.

Stage the checked-in response in a fresh directory using the archived
bundle and the verification profile. This uses the saved edits locally.

```sh
archive="$PWD/target/nanocodex-m1"
proposal="$PWD/target/nanocodex-m3/repaired-proposal"
export PYTHONPATH="$archive/checkout/solar-tv:$PWD/solar-tv"
uv run --locked python - "$archive/mint-layout-failure" "$proposal" <<'PY_STAGE'
from pathlib import Path
import sys

from tools import mint_failure_bundle as mint, nanocodex_proposal as proposal
from validator import audit

bundle, run = (Path(arg).resolve() for arg in sys.argv[1:])
_, files = mint.bundle_snapshot(bundle)
run.mkdir(parents=True, mode=0o700)
checkout = run / "checkout"
proposal.clone_checkout(checkout, mint.REVISION)
source = (checkout / proposal.LAYOUT).read_text()
fixture = Path("solar-tv/examples/evmir/mint-layout-regression/repaired-response.json")
(run / "response.txt").write_bytes(fixture.read_bytes())
staged = proposal.stage_patch(run, source, proposal.LAYOUT)
audit.write(run / "receipt.json", {
    "version": 1,
    "base_revision": mint.REVISION,
    "compiler_path": proposal.LAYOUT,
    "bundle_sha256": proposal.digest(files["bundle.json"]),
    "supersedes_patch_sha256": "c3227338e1c0033a516aa7c9af7246f6039aa183e698b230afa7e68f53818405",
    **staged,
})
PY_STAGE
```

## Verify a proposal

Use the clean archived checker and the pinned Rust replay binary from the
bundle. Build the modified compiler in its detached checkout with a separate
target directory. Set `NANOCODEX_SANDBOX` to the verification profile. The
verifier runs one job at a time and uses a 40-minute budget by default.

```sh
archive="$PWD/target/nanocodex-m1"
PYTHONPATH="$archive/checkout/solar-tv:$PWD/solar-tv" \
  uv run --locked python solar-tv/tools/nanocodex_verify.py \
  --bundle "$archive/mint-layout-failure" \
  --archive "$archive/checkout" --bin-dir "$archive/build/debug" \
  --proposal target/nanocodex-m3/repaired-proposal \
  --build-dir target/nanocodex-m3/build \
  --output target/nanocodex-m3/checked
```

The verifier checks the patch, archived tools, and standard-JSON inputs
against their fingerprints. It takes the baseline IR from the archived
bundle and the after IR from the candidate's physical-entry layout capture.
The archived compiler assembles both proof inputs. The strict
`erc20_layout_refines` certificate binds their exact runtimes for each ABI
selector. The replay compares them at the four saved mint gas budgets.
The candidate's recaptured pre-pass IR is saved alongside the proof inputs.
Regenerate earlier receipts that used it as the proof baseline. Passing the
saved replay budgets is only one part of the gas-refinement check.

The verdict records the proof assumptions, both runtime fingerprints,
and the full Rust observations at the mint and burn boundaries. The
zero-address replay also compares out-of-gas and revert at 160 and 161 gas
for mint and 226 and 227 gas for burn in the archived fixture. A second
compiler build exercises a source patch that leaves the faulty layout
algorithm in place. The other controls substitute an unpriced proof policy,
raise the fixed witness budget, and replay the old broken target image
against Lean's candidate prediction. Only the original policy and fixture
and matching replay can yield an accepted verdict. The certificate applies
to the selected ABI entries of the captured pass pair.

## Compare independent proposals

Use the single-proposal receipt and adapter from the earlier run. Each
NanoCodex request gets the exact same prompt, model, and deadline as that
run. Two or three requests can run concurrently. Each saves its own
response and only edits the layout source in its detached checkout.

```sh
archive="$PWD/target/nanocodex-m1"
single="$PWD/target/nanocodex-m2"
verified="$PWD/target/nanocodex-m3"
batch="$PWD/target/nanocodex-m4/comparison-run"
export PYTHONPATH="$archive/checkout/solar-tv:$PWD/solar-tv"
uv run --locked python solar-tv/tools/nanocodex_swarm.py propose \
  --bundle "$archive/mint-layout-failure" \
  --baseline "$single/mint-layout-proposal" \
  --adapter "$single/mint-layout-proposal/solar-tv-propose" \
  --output "$batch"
uv run --locked python solar-tv/tools/nanocodex_swarm.py compare \
  --bundle "$archive/mint-layout-failure" \
  --baseline "$single/mint-layout-proposal" \
  --baseline-verdict "$verified/m3-verdict.json" \
  --baseline-compiler "$verified/candidate-solar" \
  --archive "$archive/checkout" --bin-dir "$archive/build/debug" \
  --output "$batch"
```

The proposal command takes the same optional `--auth-file` as the
single-proposal command. Run comparison with `--report-dir` to recheck the
same saved responses in a new directory.

The comparison rebuilds and checks each candidate serially. It uses the
validated single-agent run for the relative size ranking and checks the
held-out behavior against a separate build by the pinned original compiler.
A cached proof can be reused when both capture and byte images,
the fixture, the checker, and the replay runner match. Rust then replays
every saved sample for the candidate.

The held-out benchmark is the total deployed runtime bytes of the pinned
Morpho Blue contract at the corpus's Cancun settings. Each passing
candidate compiles it twice and must produce identical outputs. Smaller
runtimes rank higher and equal byte counts share a rank. The benchmark
measures size on Morpho Blue. Each measured runtime must match the pinned
ABI and replay observations for the five tested Morpho entries. The
Lean correctness gate proves the selected ERC20Mock entries. The comparison
records both timings and the difference from the single-agent binary for
review.

The [transfer pilots](../../nanocodex-transfer/README.md) use the same
adapter for a MIR storage-slot pass and a standalone Rust search.
