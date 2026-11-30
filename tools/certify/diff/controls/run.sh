#!/usr/bin/env bash
# The refusing controls of solar-certify-diff, each against the unedited baseline:
#   1. baseline: tools/certify/examples/counter.sol agrees on every leg (exit 0);
#   2. solar's runtime with its ADD made a SUB (--solar-runtime) diverges (exit 1);
#   3. SolidCore reading controls/counter_unchecked.sol (--lean-source) diverges (exit 1);
#   4. frontend: solar's AST as solar_ast_retype.sh rewrites it shows a mismatch.
# Needs: DIFF (the harness), LEAN_DIR (a built solidity-lean checkout at tools/certify/solidity-lean.rev),
# SOLC (the pinned solc), SOLAR, LAKE.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../../../.." && pwd)"
src="$root/tools/certify/examples/counter.sol"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
common=(--lean-dir "$LEAN_DIR" --solc "$SOLC" --solar "$SOLAR" --lake "$LAKE" --work "$work")
fail() { echo "controls: FAIL: $*" >&2; exit 1; }
status() { set +e; "$@" >/dev/null 2>&1; local s=$?; set -e; echo $s; }

s=$(status "$DIFF" check --source "$src" --contract Counter "${common[@]}" --out "$work/base.json")
[[ $s == 0 ]] || fail "baseline exit $s, expected 0 ($(head -c 400 "$work/base.json"))"
echo "controls: baseline agrees"

runtime="$("$SOLAR" "$src" -Ogas --evm-version osaka --emit=bin-runtime 2>/dev/null |
  python3 -I -c 'import json,sys; print(list(json.load(sys.stdin)["contracts"].values())[0]["bin-runtime"])')"
mutated="${runtime/81019081/81039081}"
[[ $mutated != "$runtime" ]] || fail "the ADD of inc is not where the control expects it"
s=$(status "$DIFF" check --source "$src" --contract Counter "${common[@]}" --solar-runtime "$mutated" --out "$work/sub.json")
[[ $s == 1 ]] || fail "mutated solar runtime exit $s, expected 1"
grep -q '"solar-vs-solidcore"' "$work/sub.json" || fail "mutated runtime: no solar-vs-solidcore divergence"
echo "controls: a SUB for ADD in solar's bytes is refused"

s=$(status "$DIFF" check --source "$src" --contract Counter "${common[@]}" --lean-source "$here/counter_unchecked.sol" --out "$work/unchecked.json")
[[ $s == 1 ]] || fail "unchecked source exit $s, expected 1"
grep -q '"solc-vs-solidcore"' "$work/unchecked.json" || fail "unchecked source: no solc-vs-solidcore divergence"
echo "controls: a source read with unchecked arithmetic is refused"

printf 'control\t%s\tCounter\n' "$src" > "$work/list.tsv"
"$DIFF" frontend --list "$work/list.tsv" --out-dir "$work/fe0" "${common[@]}" >/dev/null 2>&1
python3 -I -c 'import json,sys; r=json.load(open(sys.argv[1])); sys.exit(0 if r["ast_mismatches"] == 0 and r["importer"]["same"] else 1)' "$work/fe0/control.json" ||
  fail "frontend baseline is not clean"
SOLAR="$SOLAR" "$DIFF" frontend --list "$work/list.tsv" --out-dir "$work/fe1" --lean-dir "$LEAN_DIR" --solc "$SOLC" \
  --solar "$here/solar_ast_retype.sh" --lake "$LAKE" --work "$work" >/dev/null 2>&1
python3 -I -c 'import json,sys; r=json.load(open(sys.argv[1])); sys.exit(0 if r["ast_mismatches"] > 0 else 1)' "$work/fe1/control.json" ||
  fail "frontend: a retyped identifier was not reported"
echo "controls: a retyped identifier in solar's AST is reported"
echo "controls: all 4 pass"
