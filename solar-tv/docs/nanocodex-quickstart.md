# NanoCodex quickstart

M5 runs the same proposal workflow on an archived Solar MIR bug and a
standalone Rust search. NanoCodex proposes edits in isolated checkouts.
Solar TV checks the compiler patch in Lean and replays it with the Rust
MIR interpreter. The search has its own reference checker and benchmark.
[Fixtures and proof scope](../examples/nanocodex-transfer/README.md)

## Set up the checker and archived compiler

Run the commands from the Solar repository root with Rust 1.100.0, uv,
Python 3.14, and the pinned Lean toolchain. Reuse the binaries if you
already built them.

Set `NANOCODEX_SANDBOX` to an operator-configured command prefix before
running either pilot. The prefix receives the executable and its arguments.
For local verification, use a profile that denies network access, withholds
credentials and access to trusted processes, and limits writes to the
candidate checkout, build, and capture directories. Keep the archived tools,
supervisor, and verification outputs outside those writable directories.
The same variable can point to a provider profile for the trusted adapter
when requesting new proposals. That profile needs access to the selected
auth file and provider network endpoint.

```sh
export PYTHONPATH="$PWD/solar-tv" CARGO_BUILD_JOBS=1 LEAN_NUM_THREADS=1
cargo +1.100.0 build --locked -j1 -p solar-compiler -p solar-tv-replay
(cd solar-tv && lake build SolarTV)
```

The `prepare` step also needs the compiler from before the stride fix. If
`target/nanocodex-m5/compiler-build/debug/solar` is missing, build it in a
separate checkout:

```sh
archive="$PWD/target/nanocodex-m5/stride-archive"
mkdir -p "$PWD/target/nanocodex-m5"
git clone --shared --no-checkout "$PWD" "$archive"
git -C "$archive" checkout --detach 958994d70e2986a424679b677a8fb09f4bb11efb
cargo +1.100.0 build --locked -j1 --manifest-path "$archive/Cargo.toml" \
  --target-dir "$PWD/target/nanocodex-m5/compiler-build" -p solar-compiler
```

## Build the NanoCodex adapter

For new proposals, give the build helper the path to your local NanoCodex
checkout. Cargo builds the adapter using that checkout's SDK and lockfile.
The helper generates a separate Cargo manifest under `target/`.

```sh
uv run --locked python - ../nanocodex <<'PY'
import sys
from pathlib import Path

from tools.nanocodex_proposal import ROOT, build_adapter

sdk = Path(sys.argv[1]).resolve(strict=True)
build_dir = ROOT / "target/nanocodex-m2/adapter-setup"
build_dir.mkdir(parents=True)
print(build_adapter(sdk, build_dir))
PY
```

The helper prints the executable snapshot in the adapter setup directory.
You can skip this build when using saved replies.

## Run both M5 pilots

Start with a fresh run directory. The `prepare` step reproduces the two
original failures.

```sh
run="target/nanocodex-m5/run-$(date +%s)"
runner=solar-tv/tools/nanocodex_transfer.py

uv run --locked python "$runner" prepare --output "$run" \
  --lowering-compiler target/nanocodex-m5/compiler-build/debug/solar \
  --checker-compiler target/debug/solar --replay target/debug/solar-tv-replay
```

Choose one proposal mode for this run.

**Reuse saved replies.** Pass a prior M5 run containing both proposal
receipts. The runner checks that each reply matches the prompt and source
and reproduces its recorded patch. This mode runs locally.

```sh
uv run --locked python "$runner" propose --output "$run" \
  --responses-from target/nanocodex-m5/transfer
```

**Request new proposals.** The adapter sends each reduced failure and
editable source file to the Codex service. The default model is
`gpt-6.2-sol`. This example uses an existing Codex sign-in. If your
credentials are in `~/.nanocode/auth.json`, omit `--auth-file`.

```sh
uv run --locked python "$runner" propose --output "$run" \
  --adapter target/nanocodex-m2/adapter-setup/solar-tv-propose \
  --auth-file "$HOME/.codex/auth.json"
```

Verify the patches in order and read the combined verdict.

```sh
uv run --locked python "$runner" verify --output "$run" \
  --checker-compiler target/debug/solar --replay target/debug/solar-tv-replay
cat "$run/results.json"
```

The `compiler/` and `search/` directories each contain the proposed diff
and the verification evidence. The reproduced compiler proof covers the
specified MIR functions in the pinned world. The standalone checker
covers the bounded inputs in the fixture and the held-out probe workload.
The verifier applies the receipt's patch to a fresh checkout. The separately
built search supervisor selects a seeded workload and counts the worker's
probes. The receipt includes the seed so the measurement can be repeated.
