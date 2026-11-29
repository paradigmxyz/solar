#!/usr/bin/env bash
# Run solar-verify on a spec tree for one property set: Midnight at the pinned
# commit with specs/00-header.spec, the files alt/NAME.spec includes and
# alt/NAME.spec applied. Certora gives each conf its own summaries and ghost
# knobs; specs that model one property's environment (a reverting oracle, a
# division-by-zero obligation at every mulDiv) live in alt/ so they never reach
# the shared tree run.sh builds.
#
#   crates/verify/midnight/run-alt.sh NAME [FILE.sol ...] [-- solar-verify args]
#
# alt/NAME.spec may start with "#include PATH" lines (relative to this
# directory) naming other spec files to apply first. FILE defaults to the files
# listed in alt/NAME.spec's "#targets" lines. MIDNIGHT_OUT and SOLAR_VERIFY as
# for run.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
name=$1; shift
alt="$here/alt/$name.spec"
[ -f "$alt" ] || { echo "run-alt: no $alt" >&2; exit 2; }
rev=$(cat "$here/midnight.rev")
work="$root/target/midnight"
out=${MIDNIGHT_OUT:-$work/alt-$name}
src="$work/src-$rev"
mkdir -p "$work"
if [ ! -d "$src" ]; then
  rm -rf "$src.tmp.$$"
  git clone -q https://github.com/morpho-org/midnight "$src.tmp.$$"
  git -C "$src.tmp.$$" checkout -q "$rev"
  rm -rf "$src.tmp.$$"/{.git,lib,test,certora,rocq,audits}
  mv "$src.tmp.$$" "$src" 2>/dev/null || rm -rf "$src.tmp.$$"
fi
spec=$(mktemp "$work/alt.XXXXXX.spec")
trap 'rm -f "$spec"' EXIT
cat "$here/specs/00-header.spec" > "$spec"
while read -r inc; do cat "$here/$inc" >> "$spec"; done < <(sed -n 's/^#include[[:space:]]\+//p' "$alt")
cat "$alt" >> "$spec"
python3 "$root/crates/verify/uniswap-v2/apply_specs.py" --src "$src" --out "$out" --spec "$spec" --search src
mkdir -p "$out/harness"
cp "$here"/harness/*.sol "$out/harness/" 2>/dev/null || true
files=(); args=()
while [ $# -gt 0 ]; do
  if [ "$1" = "--" ]; then shift; args=("$@"); break; fi
  files+=("$1"); shift
done
if [ ${#files[@]} -eq 0 ]; then mapfile -t files < <(sed -n 's/^#targets[[:space:]]\+//p' "$alt" | tr ' ' '\n' | grep .); fi
bin=${SOLAR_VERIFY:-$root/target/release/solar-verify}
cd "$out"
status=0
for f in "${files[@]}"; do
  echo "== $f"
  "$bin" --json "${args[@]}" "$f" || status=1
done
exit $status
