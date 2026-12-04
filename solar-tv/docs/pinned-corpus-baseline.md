# Pinned Solar TV corpus baseline

The audit evaluates every changed pass region captured from Solady WETH,
OpenZeppelin ERC20Mock, Morpho Blue, and StatefulRoutes. Each input uses
Cancun, the standard JSON optimizer configuration from the evaluation
manifest, and seed 0 for the check order. The evaluator compiles each
input both with and without capture and compares the complete selected
contract output, including its ABI and its creation and runtime bytecode.

## Audit pins

The compiler and `solar-tv-replay` were built together from
`9bea5bd11ae7d737deefcb4932b068ea08e3d4c3` with Rust 1.100.0 and
`Cargo.lock`. The replay engine uses `evm2` at
`7c9f3b6deb23005fc84596ba1b13a6492d942014`. The prover uses Lean 4.34.1.

| Artifact | SHA-256 |
| --- | --- |
| Compiler binary | `ce872f0809c59fa08554e8b2b97c1f3897c1ba0b481a67c9df8c5f47edb06f48` |
| Rust replay binary | `e6c90a2f73d91585e9a384b96cbf618f4f875b34f408929bfb95ed792c143973` |
| Cargo lockfile | `07f6a55316b6c09ca265965d38aa28a4a5deedc8eaa6fdf36b0857090b0e961e` |
| Lean semantics and checker | `ea54d1bf0110a9b6fe8dd3254276ea4a55848abb37f2c14030fef6461c117852` |
| Pinned corpus manifest | `b08af7eb00ac67a5ef1200d50273beedc48d5517838ed67504bd1a76ba96b7b7` |
| StatefulRoutes manifest | `3193db94999b3c2378199626e15bda339217fd8c138c819b63cf451f2cb76c2f` |

The default budget is three seconds per prover invocation for the three
archive-backed contracts, matching the previous census. For StatefulRoutes
the budget is 90 seconds, matching its previous strict run. Verified counts
reflect the default validator configuration and the model assumptions in
each receipt. Scoped counts reflect proofs obtained on an explicit
initialized-heap or funded-call retry. Timeout counts depend on the stated
budget and host.

## Reproduce

```sh
cargo +1.100.0 build --locked -j1 -p solar-compiler -p solar-tv-replay
(cd solar-tv && LEAN_NUM_THREADS=1 lake build SolarTV)
LEAN_NUM_THREADS=1 uv run --locked python solar-tv/evaluate --all \
  --timeout 3 --seed 0 --output target/tv-gap-corpus
LEAN_NUM_THREADS=1 uv run --locked python solar-tv/evaluate \
  --manifest solar-tv/evaluation-stateful.json --all --timeout 90 \
  --seed 0 --output target/tv-gap-stateful
```

Run these commands serially. The saved census used a copied pair of
compiler and replay binaries, which share one directory. To use an
equivalent pin, pass `--solar` with the copied compiler's path and set
`SOLAR_TV_REPLAY` to the copied runner.

The retained retry manifests are the `*-ids.json` files in the audit
directory. To rerun one, use `--capture-ids FILE --timeout 60 --seed 0`
with a fresh output directory and, for a scoped pass, the corresponding
`--valid-heap` or `--funded-calls` flag. Use `--all --pass lower-dispatch --timeout 60`
for the dispatch retry.

## Results

The default census recorded 1,601 verified, 356 unsupported and 338 timed-out captures.
After the targeted retries, Lean has certificates for 1,854 of 2,295 captures.
Failed counts include replayed counterexamples and checker errors. The audit
recorded 0 inconclusive results.

| Contract | Captures | Verified | Scoped | Unsupported | Timed out | Failed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Solady WETH | 330 | 309 | 0 | 11 | 10 | 0 |
| OpenZeppelin ERC20Mock | 368 | 312 | 2 | 17 | 37 | 0 |
| Morpho Blue | 1524 | 1149 | 9 | 164 | 202 | 0 |
| StatefulRoutes | 73 | 73 | 0 | 0 | 0 | 0 |
| **Total** | 2295 | 1843 | 11 | 192 | 249 | 0 |

## Capture IDs and compiler outputs

The reference is the saved 2,228-capture rebased census and the saved
73-capture StatefulRoutes audit. IDs bind the region record and both
raw pass inputs. All four contracts preserved their ABI and exact creation
and runtime bytecode when capture was enabled. The three archive-backed
cases also match every capture ID in the post-layout inventory.

| Contract | Retained IDs | New IDs | Removed IDs |
| --- | ---: | ---: | ---: |
| Solady WETH | 330 | 0 | 0 |
| OpenZeppelin ERC20Mock | 225 | 143 | 148 |
| Morpho Blue | 956 | 568 | 569 |
| StatefulRoutes | 73 | 0 | 0 |

| Contract | Source or archive SHA-256 | Standard JSON input SHA-256 | Contract output SHA-256 |
| --- | --- | --- | --- |
| Solady WETH | `c11acaeeacb1e3b2fbf8d30751a8a1ed946ba5dd2bc83c59fdc987418e70da1a` | `b751f0da2642fba80d176248ff576b06d45601fda253d9de32f9a78e3b70a4c0` | `671d642b2c47309ccd86125a4b1e35b281d4d2c367df2b88acacfcffb1c3c978` |
| OpenZeppelin ERC20Mock | `32e09e2f7476ae918a7a576c7f3c70e50dca5ba630e656846d00ace3666a8093` | `c85c24c264a2ae9a97b32050f93426376c8cb20e15f6e5ad5dc1414ee46ce2c4` | `8efe9518546d56650661021128e470748164cb3d4d8a4a00a082b3e204f6fcad` |
| Morpho Blue | `00c2209827e5d5c705847cccdbb10e36101b2d800f2cb30fe3ee5773dcc26a00` | `01f4aaf9db4940ea9a62aba808ba1655ef399c671b6ed29875f8a91c3efeba53` | `572fab169696e9519f0d1737dfbdc3cbab1096475bd8dcc9b5c922808ec45bbb` |
| StatefulRoutes | `c238959957f733376ea73430c7974aae53da4ca7abea20885bb6f7dd91ebe94d` | `f5345069cad40e42e410d0b1557b1acd3acf51e0e1102e22ab8b475cbe25615e` | `5322eaf19402b77fbc90275c989c2a1e3786cf7995209af38dd54fb9c32f778f` |

## Largest remaining groups

The 60-second retries closed all 73 timed-out MIR `lower-dispatch`
captures and all 168 open EVM IR `cfg-simplify-early` captures. The
resulting totals are 74/74 and 300/300, respectively, including
StatefulRoutes.

| IR | Pass | Unsupported | Timed out | Open |
| --- | --- | ---: | ---: | ---: |
| EVM IR | `block-layout` | 68 | 11 | 79 |
| EVM IR | `compact-pushes` | 42 | 4 | 46 |
| MIR | `inline` | 12 | 30 | 42 |

EVM IR `block-layout` is the first group to triage. The three-second
audit often falls back to a region whose incoming stack cannot
execute the region. Rechecking the physical-entry proof with a
larger budget will distinguish remaining stack-provenance gaps
from budget limits, as the `cfg-simplify-early` retry did.

## What the checks establish

The Lean kernel checks each reported certificate for the admitted version
of the captured rewrite. Default certificates cover the supported
region, function, or module, with the individual receipt listing its
observable state, gas policy, and importer and compiler assumptions.
For example, several StatefulRoutes MIR certificates compare ordered
GAS and call requests under shared handlers. The physical gas and child
behavior are environment obligations for those certificates.

The scoped MIR proofs have explicit heap and placement premises.

- The `memory-dse` and `cse` cursor-reuse proofs require aligned logical
  memory covering bytes 64–95 and an initialized free-memory pointer
  between 128 and the uint64 maximum. The private-cursor-store variant
  requires a shared heap floor of at least 128 and restricts the checked
  graph to cursor-blind actions, disjoint reads, and paired writes.
- The `check-elim` proof requires a compiler-provided heap floor at most
  2^63. Lean checks that adding the rounded length cannot wrap. The
  uint64 length check remains active and backend placement supplies
  the floor bound.

The scoped EVM IR `late-word` and `peephole-early` proofs use zero-value
calls to known code with room for GAS on the stack, admitted memory
expansion, and depth below 1024. The original gas must cover the call
boundary and child debit under EIP-150. The child must return the same
status, data, journal, work, and actual debit under both funded budgets.
The certificate reaches the call return. The continuation requires its
own gas-sensitive correspondence proof.

The pinned Rust runner executed the emitted Cancun StatefulRoutes
runtime in four concrete cases. The writing callback committed its
state on success and rolled it back on revert. The dirty address and
truncated array were rejected. These observations cover the replay inputs,
while the per-capture Lean certificates cover their stated symbolic domains.

## Per-pass counts

| IR | Pass | Verified | Scoped | Unsupported | Timed out | Failed |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| EVM IR | `block-cse` | 8 | 0 | 1 | 2 | 0 |
| EVM IR | `block-layout` | 296 | 0 | 68 | 11 | 0 |
| EVM IR | `cfg-simplify` | 5 | 0 | 2 | 0 | 0 |
| EVM IR | `cfg-simplify-early` | 300 | 0 | 0 | 0 | 0 |
| EVM IR | `compact-pushes` | 72 | 0 | 42 | 4 | 0 |
| EVM IR | `copy-loop-blocks` | 2 | 0 | 0 | 0 | 0 |
| EVM IR | `dce` | 0 | 0 | 0 | 2 | 0 |
| EVM IR | `inline-returns` | 7 | 0 | 6 | 1 | 0 |
| EVM IR | `late-word` | 15 | 2 | 0 | 2 | 0 |
| EVM IR | `loop-layout` | 29 | 0 | 1 | 2 | 0 |
| EVM IR | `outline` | 1 | 0 | 0 | 6 | 0 |
| EVM IR | `peephole-early` | 33 | 1 | 0 | 2 | 0 |
| EVM IR | `reorder-expressions` | 0 | 0 | 0 | 1 | 0 |
| EVM IR | `reorder-pushes` | 3 | 0 | 0 | 2 | 0 |
| EVM IR | `stack-normalize` | 5 | 0 | 0 | 0 | 0 |
| EVM IR | `stack-reschedule` | 14 | 0 | 0 | 3 | 0 |
| EVM IR | `tail-merge` | 46 | 0 | 3 | 3 | 0 |
| EVM IR | `terminal-dedup` | 109 | 0 | 18 | 0 | 0 |
| MIR | `byte-run-loads` | 14 | 0 | 0 | 1 | 0 |
| MIR | `call-cleanup` | 1 | 0 | 0 | 0 | 0 |
| MIR | `cfg-simplify` | 118 | 0 | 0 | 32 | 0 |
| MIR | `check-elim` | 9 | 1 | 0 | 0 | 0 |
| MIR | `coalesce-allocs` | 1 | 0 | 0 | 0 | 0 |
| MIR | `cse` | 37 | 2 | 0 | 11 | 0 |
| MIR | `dce` | 63 | 0 | 0 | 26 | 0 |
| MIR | `dead-arg-elim` | 0 | 0 | 0 | 11 | 0 |
| MIR | `egraph` | 89 | 0 | 0 | 30 | 0 |
| MIR | `evm-inst-schedule` | 31 | 0 | 0 | 1 | 0 |
| MIR | `function-dce` | 0 | 0 | 0 | 3 | 0 |
| MIR | `indvar-simplify` | 3 | 0 | 0 | 0 | 0 |
| MIR | `inline` | 16 | 0 | 12 | 30 | 0 |
| MIR | `integer-cleanup` | 27 | 0 | 0 | 9 | 0 |
| MIR | `jump-threading` | 39 | 0 | 0 | 14 | 0 |
| MIR | `licm` | 1 | 0 | 0 | 0 | 0 |
| MIR | `lower-abi` | 59 | 0 | 2 | 7 | 0 |
| MIR | `lower-abi-encode` | 14 | 0 | 0 | 3 | 0 |
| MIR | `lower-alloc` | 8 | 0 | 10 | 2 | 0 |
| MIR | `lower-arithmetic` | 10 | 0 | 8 | 0 | 0 |
| MIR | `lower-builtins` | 3 | 0 | 1 | 2 | 0 |
| MIR | `lower-checks` | 32 | 0 | 0 | 0 | 0 |
| MIR | `lower-dispatch` | 74 | 0 | 0 | 0 | 0 |
| MIR | `lower-evm-shaped` | 3 | 0 | 0 | 1 | 0 |
| MIR | `lower-immutables` | 1 | 0 | 0 | 0 | 0 |
| MIR | `lower-integers` | 52 | 0 | 4 | 0 | 0 |
| MIR | `lower-mapping-slots` | 20 | 0 | 12 | 0 | 0 |
| MIR | `lower-memory-objects` | 26 | 0 | 2 | 0 | 0 |
| MIR | `lower-memory-zero` | 1 | 0 | 0 | 0 | 0 |
| MIR | `lower-slices` | 1 | 0 | 0 | 0 | 0 |
| MIR | `lower-structs` | 1 | 0 | 0 | 1 | 0 |
| MIR | `memory-dse` | 4 | 5 | 0 | 1 | 0 |
| MIR | `memory-dse-unread` | 1 | 0 | 0 | 0 | 0 |
| MIR | `merge-aborts` | 42 | 0 | 0 | 1 | 0 |
| MIR | `place-reads` | 28 | 0 | 0 | 6 | 0 |
| MIR | `sccp` | 11 | 0 | 0 | 1 | 0 |
| MIR | `simplify-phis` | 2 | 0 | 0 | 0 | 0 |
| MIR | `specialize` | 1 | 0 | 0 | 0 | 0 |
| MIR | `spell-width-tests` | 27 | 0 | 0 | 12 | 0 |
| MIR | `storage-dse` | 12 | 0 | 0 | 0 | 0 |
| MIR | `storage-promotion` | 12 | 0 | 0 | 0 | 0 |
| MIR | `word-sequence` | 3 | 0 | 0 | 3 | 0 |
| MIR | `word-sequence-early` | 1 | 0 | 0 | 0 | 0 |

## Audit receipts

The retained directory `target/tv-gap-baseline.yqkPJy` contains the binaries,
build logs, capture pairs, and checker receipts. The final index binds each
recorded capture ID to its receipts and assumptions.

| Artifact | SHA-256 |
| --- | --- |
| `target/tv-gap-baseline.yqkPJy/default-census.json` | `ce5bf9b59ab49c36798d8c9974917178ab0db25982d0aa58eee095baa33c11d1` |
| `target/tv-gap-baseline.yqkPJy/final-census.json` | `2f659a28c3e2b3bba1326c258bbcfdcbed080a5917b959800e755b8373ca3339` |
| `target/tv-gap-baseline.yqkPJy/artifact-parity.json` | `93524c30483788e2cbc679c9a165dc808a61fb1583d64181189e6de11021afd7` |
| `target/tv-gap-baseline.yqkPJy/replay.log` | `38c7df0eabc6264d2d2058dc86bab28942884a718b76eabd042f3f45c2f6c46d` |
| `target/tv-rebase-corpus/results.json` | `10347070b0619ac65548e40b47d895486cac7aab6a623e3ea117c254bba5bb09` |
| `target/tv-ci-layout/stateful-verified/results.json` | `5c3800e60a1356379aa6cc62a171a49bd227a3cec6273a3b0161789963199fb6` |
