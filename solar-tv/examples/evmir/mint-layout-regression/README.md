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
attempt, with a 180-second deadline by default. Use a fresh output directory.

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

## Verify a proposal

Use the clean archived checker and the pinned Rust replay binary from the
bundle. Build the modified compiler in its detached checkout with a separate
target directory. The verifier runs one job at a time and uses a 40-minute
budget by default.

```sh
archive="$PWD/target/nanocodex-m1"
PYTHONPATH="$archive/checkout/solar-tv:$PWD/solar-tv" \
  uv run --locked python solar-tv/tools/nanocodex_verify.py \
  --bundle "$archive/mint-layout-failure" \
  --archive "$archive/checkout" --bin-dir "$archive/build/debug" \
  --proposal target/nanocodex-m2/mint-layout-proposal \
  --build-dir target/nanocodex-m3/build \
  --output target/nanocodex-m3/checked
```

The verifier checks the patch, archived tools, and standard-JSON inputs
against their fingerprints. It recaptures the physical-entry layout pair
and binds both assembled runtimes to the strict `erc20_layout_refines`
certificate for each ABI selector. The replay compares the candidate with
the archived pre-pass image at the four saved mint gas budgets.

The verdict records the proof assumptions, both runtime fingerprints,
and the full Rust observations at the mint and burn boundaries. A second
compiler build exercises a source patch that leaves the faulty layout
algorithm in place. The other controls substitute an unpriced proof policy,
raise the fixed witness budget, and replay the old broken target image
against Lean's candidate prediction. Only the original policy and fixture
and matching replay can yield an accepted verdict. The certificate applies
to the selected ABI entries of the captured pass pair.
