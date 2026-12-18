#!/bin/bash
# Refusing control for the stage match: the driver's stage0 with echo's return replaced by a revert.
#   control_stage.sh DRIVER_CLONE BACKEND_OUT BACKEND_CACHE OUT NAME
set -uo pipefail
export PATH=$HOME/.elan/bin:$PATH LEAN_NUM_THREADS=1
clone=$1 bout=$2 bcache=$3 out=$4 name=$5
rm -rf "$out"; mkdir -p "$out/Mut"
src="$clone/Certified/$name/gen/Entry/Stage0.lean"
sed -e "s/namespace SolarTV.Export.$name.Entry/namespace SolarTV.Export.mut.Entry/" -e "s/end SolarTV.Export.$name.Entry/end SolarTV.Export.mut.Entry/" -e "s/\.ret (\.const 0) (\.const 32)/.revert (.const 0) (.const 32)/" "$src" > "$out/Mut/Stage0.lean"
diff "$src" "$out/Mut/Stage0.lean"
python3 "$(dirname "$(readlink -f "$0")")/gen_match.py" "$bout/Entry/ModelPaths.lean" SolarTV.Export.mut.Entry.stage0 "$out/EntryMatch.lean" Mut.Stage0
if [[ -n "${FORK:-}" ]]; then sed -i "s/\.dencun\b/.$FORK/g" "$out/EntryMatch.lean"; fi
lp=$(cd "$bcache/solar-tv" && lake env printenv LEAN_PATH)
cd "$clone"
export LEAN_PATH="$out:$JOINT:$lp"
lake env lean -j1 --root="$out" -o "$out/Mut/Stage0.olean" "$out/Mut/Stage0.lean" || exit 2
if lake env lean -j1 --tstack=65536 --memory=6000 --root="$out" "$out/EntryMatch.lean" > "$out/EntryMatch.log" 2>&1; then
  echo "CONTROL ACCEPTED (unexpected)"; exit 1
else
  echo "CONTROL REFUSED (expected)"; grep -m5 "error" "$out/EntryMatch.log" | cut -c1-300
fi
