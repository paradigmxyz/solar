#!/usr/bin/env bash
# End-to-end negative control for the semantic runtime differential runner.
# The positive control runs solc against the candidate compiler as-is; the
# negative control mutates one source expression before the candidate compiles
# it (using fuzz/fandango/symbolic-fixtures/mutate.py) and requires a reported
# runtime mismatch. Requires a running Anvil RPC at RPC_URL.
set -euo pipefail

workspace="${GITHUB_WORKSPACE:-$(pwd)}"
runner_temp="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
rpc_url="${RPC_URL:-http://127.0.0.1:8545}"
cast_bin="${CAST:-cast}"
solc_bin="${SOLC:-solc}"
solar_bin="${SOLAR:-$workspace/target/debug/solar}"
python_bin="${PYTHON:-python3}"
mutate="$workspace/fuzz/fandango/symbolic-fixtures/mutate.py"
fixture="$workspace/tools/compiler-diff/tests/semantic_negative.sol"
out="${COMPILER_DIFF_NEGATIVE_OUT:-$workspace/target/compiler-diff-negative}"

compiler_diff() {
  uv run --project "$workspace/tools/compiler-diff" compiler-diff "$@"
}

cd "$workspace"
mkdir -p "$out"
"$cast_bin" block-number --rpc-url "$rpc_url" >/dev/null

# Positive control: an unmodified candidate must pass.
compiler_diff --dir "$out/positive-data" --version 0.8.39 semantic \
  --solc "$solc_bin --standard-json" \
  --solar "$solar_bin --standard-json" \
  --cast "$cast_bin" --rpc-url "$rpc_url" \
  --root "$(dirname "$fixture")" \
  --out "$out/positive.json" \
  "$fixture"

# Negative control: mutate the candidate's source and require a mismatch.
export SOLSYMDIFF_SOLC="$solar_bin"
export SOLSYMDIFF_MUTATION='["return a + b;", "return a + b + 1;"]'
set +e
compiler_diff --dir "$out/negative-data" --version 0.8.39 semantic \
  --solc "$solc_bin --standard-json" \
  --solar "$python_bin $mutate --standard-json" \
  --cast "$cast_bin" --rpc-url "$rpc_url" \
  --root "$(dirname "$fixture")" \
  --out "$out/negative.json" \
  "$fixture"
code=$?
set -e
if [[ $code -eq 0 ]]; then
  echo "negative control passed unexpectedly" >&2
  exit 1
fi

"$python_bin" - "$out/negative.json" <<'PY'
import json, sys

report = json.load(open(sys.argv[1]))
tests = report.get("tests", [])
differences = tests[0].get("differences", []) if tests else []
if report.get("status") != "mismatch" or not differences:
    raise SystemExit(f"negative control did not report a runtime mismatch: {report}")
diff = differences[0]
if diff.get("kind") != "call" or diff.get("signature") != "add(uint256,uint256)":
    raise SystemExit(f"unexpected first runtime difference: {diff}")
left = diff.get("solc", {}).get("call", {})
right = diff.get("solar", {}).get("call", {})
if left.get("status") != "ok" or right.get("status") != "ok" or left.get("data") == right.get("data"):
    raise SystemExit(f"runtime difference did not capture changed return data: {diff}")
print("negative control caught mutated add() return data")
PY
