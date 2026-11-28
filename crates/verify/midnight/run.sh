#!/usr/bin/env bash
# Fetch Morpho Midnight at the pinned commit, apply the specs and run solar-verify.
#
#   crates/verify/midnight/run.sh [FILE.sol ...] [-- solar-verify args]
#
# FILE defaults to every file named in targets.txt. SOLAR_VERIFY defaults to
# target/release/solar-verify. MIDNIGHT_OUT picks the output tree (default
# target/midnight/spec), so concurrent runs can use their own.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
rev=$(cat "$here/midnight.rev")
work="$root/target/midnight"
out=${MIDNIGHT_OUT:-$work/spec}
src="$work/src-$rev"
mkdir -p "$work"
if [ ! -d "$src" ]; then
  rm -rf "$src.tmp.$$"
  git clone -q https://github.com/morpho-org/midnight "$src.tmp.$$"
  git -C "$src.tmp.$$" checkout -q "$rev"
  rm -rf "$src.tmp.$$"/{.git,lib,test,certora,rocq,audits}
  mv "$src.tmp.$$" "$src" 2>/dev/null || rm -rf "$src.tmp.$$"
fi
spec=$(mktemp "$work/all.XXXXXX.spec")
trap 'rm -f "$spec"' EXIT
cat "$here"/specs/*.spec > "$spec"
python3 "$root/crates/verify/uniswap-v2/apply_specs.py" --src "$src" --out "$out" --spec "$spec" --search src
mkdir -p "$out/harness"
cp "$here"/harness/*.sol "$out/harness/" 2>/dev/null || true
files=(); args=()
while [ $# -gt 0 ]; do
  if [ "$1" = "--" ]; then shift; args=("$@"); break; fi
  files+=("$1"); shift
done
if [ ${#files[@]} -eq 0 ]; then mapfile -t files < <(grep -v '^#' "$here/targets.txt" | grep .); fi
bin=${SOLAR_VERIFY:-$root/target/release/solar-verify}
cd "$out"
status=0
for f in "${files[@]}"; do
  echo "== $f"
  "$bin" --json "${args[@]}" "$f" || status=1
done
exit $status
