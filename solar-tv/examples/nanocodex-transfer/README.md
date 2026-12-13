# NanoCodex transfer pilots

Both pilots use the same NanoCodex adapter and evidence stages. Each model
gets a reduced failure and one source file. The wrapper saves its response,
explanation, and a patch in an isolated checkout. Verification uses the
original inputs and the pinned checker for that case.

## Compiler

The archived compiler at `958994d70e2986a424679b677a8fb09f4bb11efb`
incorrectly adds the index when lowering a storage array slot with zero
stride. The reduced fixture uses slot 3 and index 7. The expected slot is
the data hash of slot 3, with the scratch store preserved. Lean and the
independent Rust MIR interpreter agree on the archived mismatch.

The candidate is rebuilt and runs the actual `lower-mapping-slots` pass on
the original fixture, a zero-stride fixture with an arbitrary 256-bit
index, and a fixture with stride 3 and index 7. Lean checks the unpriced
semantic effects in the fixed Cancun world, including the returned word
and scratch memory. The independent Rust interpreter reruns both concrete
fixtures. The compiler check covers those
direct MIR functions under the assumptions recorded in the proof reports.

## Standalone Rust search

The seeded search misses a match at the last index. The replay of
`lower_bound([1, 4], 4)` should return 1. A linear reference and an
independent partition check cover sorted inputs with lengths zero through
six, six representative byte values, and all 256 needles. The partition
must lie in bounds, with smaller bytes before it and greater or equal bytes
from it onward.

The separately built supervisor sends the input length and needle to the
sandboxed worker. The worker reads bytes through the supervisor's probe
service. The supervisor rejects out-of-range requests, counts every read,
and computes the verdict from the reference and the partition invariant.

For the held-out cost measurement, test all 256 needles on each of four
seeded, sorted 4,096-byte buffers. The runner repeats the measurement with
the recorded seed and compares the probe counts with the linear reference.
The search guarantee covers the enumerated inputs and the held-out fixture.
Probe count measures work without depending on a wall-clock timer.

## Evidence interface

| Record | Shared fields | Supplied by the case |
| --- | --- | --- |
| `case.json` | Source path and fingerprint, invariant, and replay-confirmed failure | MIR, selected pass and fork, proof pins, or the standalone fixture and reference |
| `receipt.json` | Model, prompt and adapter fingerprints, attempt deadline, patch fingerprint, and status | The editable source file |
| `verification/verdict.json` | Acceptance status, elapsed time, checker status and evidence, and replay observations | Kernel theorem and proof assumptions, or bounded Rust checks |
| `benchmark` in the verdict | Metric, baseline, candidate, and observations when a cost is measured | The held-out search workload and its input probe count |

The compiler case uses the installed validator and independent MIR replay
to establish a symbolic theorem and a concrete observation. The standalone
case supplies its own reference, finite checker, and cost metric. The
proposal protocol and artifact handling are shared.

## Reproduce

Use Rust 1.100 and Python 3.14. Provide a built validator, its compiler and
replay binaries, and the NanoCodex adapter built by the earlier pilot. Run
the jobs in order from the repository root.

```sh
archive="$PWD/target/nanocodex-m5/archive"
build="$PWD/target/nanocodex-m5/archive-build"
run="$PWD/target/nanocodex-m5/another-run"
revision=958994d70e2986a424679b677a8fb09f4bb11efb
mkdir -p "$PWD/target/nanocodex-m5"
git clone --shared --no-checkout "$PWD" "$archive"
git -C "$archive" checkout --detach "$revision"
cargo +1.100.0 build --locked --offline -j1 \
  --manifest-path "$archive/Cargo.toml" --target-dir "$build" -p solar-compiler
export PYTHONPATH="$PWD/solar-tv"
uv run --locked python solar-tv/tools/nanocodex_transfer.py prepare \
  --output "$run" --lowering-compiler "$build/debug/solar" \
  --checker-compiler target/debug/solar --replay target/debug/solar-tv-replay
uv run --locked python solar-tv/tools/nanocodex_transfer.py propose \
  --output "$run" --adapter target/nanocodex-m2/adapter-setup/solar-tv-propose
uv run --locked python solar-tv/tools/nanocodex_transfer.py verify \
  --output "$run" --checker-compiler target/debug/solar \
  --replay target/debug/solar-tv-replay
```

The proposal command accepts `--auth-file` as in the earlier pilot. It
sends the reduced failure and editable source, while the reference and
held-out workload are used during verification. After preparing a fresh
run, replace `--adapter` with `--responses-from <prior-run>` to restage
saved replies when their prompt, source, and resulting patch match.
The combined receipt is
`results.json`. Each case retains its original failure and its candidate
patch, checker output, and replay under the chosen run directory.
