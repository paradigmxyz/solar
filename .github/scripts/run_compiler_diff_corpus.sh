#!/usr/bin/env bash
# Scheduled compiler-diff corpus checks: pinned solc artifacts + runtime semantic
# tests, with a generated runtime-harness campaign. Not for PR jobs.
set -euo pipefail

workspace="${GITHUB_WORKSPACE:-$(pwd)}"
runner_temp="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
solc_version="${SOLC_VERSION:-0.8.39}"
suite_dir="$workspace/testdata/solidity/test/libsolidity/semanticTests"
syntax_dir="$workspace/testdata/solidity/test/libsolidity/syntaxTests"
solc_path="$runner_temp/solc/solc-$solc_version"
solar_path="$workspace/target/debug/solar"
work="$runner_temp/compiler-diff-corpus"
report_dir="$workspace/target/compiler-diff"

compiler_diff() {
  uv run --project "$workspace/tools/compiler-diff" compiler-diff "$@"
}

cd "$workspace"
mkdir -p "$runner_temp/solc" "$work" "$report_dir"

curl -fsSL --retry 3 --retry-delay 2 \
  "https://github.com/ethereum/solidity/releases/download/v${solc_version}/solc-static-linux" \
  -o "$solc_path"
chmod +x "$solc_path"
"$solc_path" --version
cargo build -p solar-compiler --bin solar

# Artifact comparisons over upstream semanticTests (source, ABI, AST, storage).
compiler_diff --dir "$work" --version "$solc_version" \
  import-directory "$suite_dir" --format solc --allow-skips
compiler_diff --dir "$work" --version "$solc_version" run \
  --ast --storage-layout --continue-on-failure \
  --compiler "solc=$solc_path --standard-json" \
  --compiler "solar=$solar_path --standard-json -Zvalidate-ir=true"
compiler_diff --dir "$work" --version "$solc_version" compare \
  --continue-on-failure \
  --check abi --check methods --check userdoc --check devdoc \
  --check ast --check storage-layout

# Runtime differentials over the same upstream semanticTests corpus.
anvil --silent --port 8545 > "$runner_temp/compiler-diff-anvil.log" 2>&1 &
anvil_pid=$!
cleanup() {
  kill "$anvil_pid" 2>/dev/null || true
  wait "$anvil_pid" 2>/dev/null || true
}
trap cleanup EXIT
for _ in {1..60}; do
  if cast block-number --rpc-url http://127.0.0.1:8545 >/dev/null 2>&1; then
    break
  fi
  sleep 1
done
cast block-number --rpc-url http://127.0.0.1:8545 >/dev/null

compiler_diff --dir "$work" --version "$solc_version" semantic \
  --root "$suite_dir" \
  --solc "$solc_path --standard-json" \
  --solar "$solar_path --standard-json -Zvalidate-ir=true" \
  --cast cast --rpc-url http://127.0.0.1:8545 \
  --out "$report_dir/semantic-report.json" \
  "$suite_dir"

# End-to-end negative control: a mutated candidate must fail the runtime diff.
SOLC="$solc_path" SOLAR="$solar_path" CAST=cast \
  RPC_URL=http://127.0.0.1:8545 \
  COMPILER_DIFF_NEGATIVE_OUT="$runner_temp/compiler-diff-negative" \
  "$workspace/.github/scripts/run_compiler_diff_negative.sh"

# Sharded generated runtime-harness campaign through the unified fuzz path.
fuzz_count="${COMPILER_DIFF_FUZZ_COUNT:-8}"
fuzz_shards="${COMPILER_DIFF_FUZZ_SHARDS:-2}"
fuzz_budget="${COMPILER_DIFF_FUZZ_BUDGET_S:-180}"
for ((shard_index = 0; shard_index < fuzz_shards; shard_index++)); do
  compiler_diff --dir "$runner_temp/compiler-diff-fuzz" --version "$solc_version" fuzz \
    --grammar "$workspace/fuzz/fandango/solidity-runtime-source.fan" \
    --contract FandangoRuntime \
    --initial-population "$workspace/fuzz/fandango/runtime-corpus" \
    --population-size 24 --mutation-rate 0.4 --crossover-rate 0.4 \
    --seed 1 --count "$fuzz_count" --runtime-cases 4 \
    --runtime-budget "$fuzz_budget" \
    --shard-count "$fuzz_shards" --shard-index "$shard_index" \
    --rpc-url http://127.0.0.1:8545 --cast cast \
    --continue-on-failure \
    --compiler "solc=$solc_path --standard-json" \
    --compiler "solar=$solar_path --standard-json -Zvalidate-ir=true"
done

# Error-fixture diagnostics report. Kept non-blocking until its expectation
# baseline is reviewed; the report is uploaded with the job artifacts.
if [[ -d "$syntax_dir" ]]; then
  set +e
  diagnostics_work="$runner_temp/compiler-diff-diagnostics"
  {
    compiler_diff --dir "$diagnostics_work" --version "$solc_version" \
      import-directory "$syntax_dir" --format solc --allow-skips --errors
    compiler_diff --dir "$diagnostics_work" --version "$solc_version" run \
      --errors --continue-on-failure \
      --compiler "solc=$solc_path --standard-json" \
      --compiler "solar=$solar_path --standard-json -Zvalidate-ir=true"
    compiler_diff --dir "$diagnostics_work" --version "$solc_version" compare \
      --continue-on-failure --check diagnostics
  } > "$report_dir/diagnostics.log" 2>&1
  echo "diagnostics comparison exit: $?"
  set -e
fi
