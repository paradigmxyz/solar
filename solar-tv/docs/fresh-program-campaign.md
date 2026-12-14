# Fresh-program differential campaign

M6 runs generated Solidity through solc and all three Solar optimization
modes. SolSmith builds typed runtime harnesses. Fandango starts from the
OpenZeppelin 5.6.1 `ERC20Mock` source and mutates the amount expressions in
`mint` and `burn`. The import closure comes from the pinned archive. The
campaign uses the existing `compiler-diff` standard-JSON runner to retain
all inputs, compiler attempts, and compile replay commands.
The campaign saves a fingerprinted copy of each executable under `tools/`.
The compiler runner enforces a 30-second limit on each compile.

The replay starts each sequence with the same accounts and installs each
emitted runtime at the same address. It executes each call in the pinned
Rust EVM on Cancun, with 2,000,000 gas and zero call value. It compares
completion status, return or revert bytes, ordered logs, account balances,
nonces, and storage. Each agreeing step supplies the shared prestate for the
next step. Gas charges and refunds are recorded. The comparison allows them
to vary by build. This campaign starts at runtime entry and covers the
listed calldata sequences.

Solar TV captures the changed MIR and EVM IR for two agreeing programs
from each lane, selected by source hash, and checks eight pass captures
per program. Those checks cover the input domains and assumptions stated
in each Lean report. Capture must preserve the ABI and both emitted
bytecode images. Runtime mismatches also enter the pass sampling lane.
Pass triage reuses the saved compiler request and checks that its deployed
bytecode matches the runtime replay, for each affected optimization mode.
Unavailable replays and failed triage attempts retain their own statuses.
Use the first saved differing call to investigate the runtime difference
and the pass reports to see whether Lean can localize it.

## Reproduce

Run from the repository root with the pinned tools. Use a fresh directory
under the existing target directory.

```sh
out=$(mktemp -d "$PWD/target/tv-m6-campaign.XXXXXX")
fuzz/bin/solsmith --seed 7 --count 16 --require-default-features \
  --out-dir "$out/solsmith" --metadata "$out/solsmith.json"

mkdir "$out/population"
uv run --locked --all-packages python - "$out/population" <<'PY'
import gzip
import json
import sys
from pathlib import Path

archive = Path("testdata/projects/openzeppelin-5.6.1.json.gz")
unit = "contracts/mocks/token/ERC20Mock.sol"
source = json.loads(gzip.decompress(archive.read_bytes()))["sources"][unit]["content"]
(Path(sys.argv[1]) / "ERC20Mock.sol").write_bytes(source.encode())
PY

PYTHONHASHSEED=7 uv tool run --quiet --python "$(cat .python-version)" \
  --from 'fandango-fuzzer==1.1.1' fandango fuzz \
  -f fuzz/fandango/erc20-mock.fan --initial-population "$out/population" \
  --random-seed 7 --population-size 16 --mutation-rate 0.8 --crossover-rate 0.2 \
  -n 12 --directory "$out/fandango" --filename-extension .sol --progress-bar off

PYTHONPATH=solar-tv uv run --locked --all-packages python \
  solar-tv/tools/check_fuzz_campaign.py \
  --solsmith "$out/solsmith" --fandango "$out/fandango" \
  --solc "$(command -v solc)" --solar target/debug/solar \
  --replay target/debug/solar-tv-replay --output "$out/verified"
```

Run a single saved call against its four adjacent runtime images. This also
works for a mismatch after earlier writes because the fixture stores the
prestate at the differing call.

```sh
PYTHONPATH=solar-tv uv run --locked --all-packages python \
  solar-tv/tools/check_fuzz_campaign.py \
  --solar target/debug/solar --replay target/debug/solar-tv-replay \
  --replay-step "$out/verified/cases/solsmith-0000/world-0-1.json"
```

Use the compiler attempt's `input.json` and the saved world for source
reduction. Keep a candidate only when recompiling under the original mode
settings and replaying that world preserves the same observed difference.
Then add the smallest confirmed wrong-code case as a UI or Foundry regression.
[Existing Fandango reducer and regression workflow](../../fuzz/fandango/README.md#use-solsmith)

## Verification receipt

The bounded run executed 16 SolSmith programs and 12 distinct Fandango
programs. Fandango retained the original ERC20Mock seed and generated 11
variants. Repeating both generation commands reproduced the same files
byte for byte. The four compiler builds succeeded for every program, and
each program produced three distinct Solar runtime images.

| Lane | Programs | Sequences | Calls | Runtime differences |
| --- | ---: | ---: | ---: | ---: |
| SolSmith | 16 | 128 | 384 | 0 |
| Fandango | 12 | 48 | 288 | 0 |
| Total | 28 | 176 | 672 | 0 |

The calls included 651 successes and 21 reverts. Lean 4.34.1 verified all
16 sampled MIR and 16 sampled EVM IR captures. All four sampled compiles
preserved their output with capture enabled. The sample selected 32 of
848 changed captures. The report lists the rest as unselected and records
each checked pass and its assumptions.

The [historical loop regression](../../fuzz/fandango/runtime-regressions/cross_block_storage_loop.json)
also agreed across all four builds. Pinned Rust replayed its 11 calls and
confirmed the final result `0xcf0d`. A control replaced the Solar gas-mode
runtime with a program that returns one. Single-step replay flagged that
build. The campaign found zero new wrong-code cases to promote.

| Input or tool | SHA-256 |
| --- | --- |
| solc `0.8.36+commit.8a079791` | `e6ab1dfce8808d041cf8b6e430d605694db48aa3ad50ffcfe358eabd6619959f` |
| Solar `0.3.1-dev+commit.9bea5bd1` | `ce872f0809c59fa08554e8b2b97c1f3897c1ba0b481a67c9df8c5f47edb06f48` |
| Rust 1.100.0 replay, evm2 `7c9f3b6d` | `e6c90a2f73d91585e9a384b96cbf618f4f875b34f408929bfb95ed792c143973` |
| Fandango 1.1.1 grammar | `e7eaee49987a00f5b87fa507d10583dedaf3d07a4540b2bb8251d7ec1cf3ab68` |
| ERC20Mock seed | `fb8983f5a9605b1f870158696d1cbf386be6e5f399fd9323d812399eec2d61e1` |
| OpenZeppelin 5.6.1 archive | `32e09e2f7476ae918a7a576c7f3c70e50dca5ba630e656846d00ace3666a8093` |
| Ordered generated filenames and source hashes | `be249045b006cffcdac0b4d9158bcd322d843eab5820aa7702d2c6181367dde3` |

Receipts are under `target/tv-m6-campaign.l5mUvZ/`. The campaign report
links the retained compiler inputs, outputs, call worlds, and Lean reports.

| Receipt | SHA-256 |
| --- | --- |
| `verified/report.json` | `c6ff0dae1cad94d13509f934640a5bb5d9c2609c0af72e6a205fb88161353d9f` |
| `historical/report.json` | `f8871350a454cf6d676ed532925946c20e8bddc55f9469011561f147c93b0c94` |
| `control/report.json` | `dc31ecd499af80facb104f69555075b9bb9260ab071e0999fe2d28fcdaa8bbcf` |
