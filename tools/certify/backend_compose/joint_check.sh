#!/bin/bash
# Joint check: compile the backend adapter proofs, the stage match, the Entry certificate, the
# property and the receipt against the certification driver's own solidity-lean build.
#   [NAME=...] [CERT=...] [FORK=fusaka] [PROPERTY=EntryProperty] joint_check.sh DRIVER_CLONE BACKEND_OUT BACKEND_CACHE OUT [return-to-revert]
set -euo pipefail
export PATH=$HOME/.elan/bin:$PATH LEAN_NUM_THREADS=1
clone=$1 bout=$2 bcache=$3 out=$4 override=${5:-} name=${NAME:-entry_f4f02513} fork=${FORK:-}
here=$(dirname "$(readlink -f "$0")")
rm -rf "$out"; mkdir -p "$out/BackendAdapter"
cp "$bout"/proofs/BackendAdapter/{Bytes,Mir,Eth}.lean "$out/BackendAdapter/"
cp "$bout"/Entry/{SymbolicAbi,ModelSteps,ModelPaths,ModelAdapters}.lean "$out/"
python3 "$here/gen_match.py" "$out/ModelPaths.lean" "SolarTV.Export.$name.Entry.stage0" "$out/EntryMatch.lean" "$name.gen.Entry.Stage0"
sed "s/entry_f4f02513/$name/g" "$here/${CERT:-EntryCertificate}.lean" > "$out/EntryCertificate.lean"
mods="BackendAdapter/Bytes BackendAdapter/Mir BackendAdapter/Eth SymbolicAbi ModelSteps ModelPaths ModelAdapters EntryMatch EntryCertificate"
if [[ -n "${PROPERTY:-}" ]]; then cp "$here/$PROPERTY.lean" "$out/EntryProperty.lean"; mods="$mods EntryProperty"; fi
if [[ -n "${RECEIPT:-}" ]]; then cp "$here/EntryReceipt.lean" "$here/EntryReplay.lean" "$out/" 2>/dev/null || cp "$here/EntryReceipt.lean" "$out/"; mods="$mods EntryReceipt"; fi
if [[ -n "$fork" ]]; then
  # Instantiate the EthLib side of the adapters at another fork: every `.dencun` the copied
  # sources name becomes `.$fork`. The kernel rechecks every step against that fork.
  for f in "$out"/BackendAdapter/*.lean "$out"/*.lean; do sed -i "s/\.dencun\b/.$fork/g" "$f"; done
  echo "fork: $(grep -l "\.$fork" "$out"/*.lean "$out"/BackendAdapter/*.lean | wc -l) files at .$fork, $(grep -c "\.dencun" "$out"/*.lean "$out"/BackendAdapter/*.lean | awk -F: "{s+=\$2} END {print s}") .dencun left"
fi
if [[ "$override" == return-to-revert ]]; then
  # Refusing control: the runtime with its RETURN (0xf3, offset 48) replaced by REVERT (0xfd).
  grep -q "leaf ⟨\[243, 91, 95, 95, 253\]" "$out/SymbolicAbi.lean"
  sed -i "s/leaf ⟨\[243, 91, 95, 95, 253\]/leaf ⟨[253, 91, 95, 95, 253]/" "$out/SymbolicAbi.lean"
  grep -n "imageBlock1" -A1 "$out/SymbolicAbi.lean" | head -2
fi
lp=$(cd "$bcache/solar-tv" && lake env printenv LEAN_PATH)
cd "$clone"
# The backend adapters import these; the driver's own build does not need them.
LEAN_NUM_THREADS=4 lake -KleanMemory=6000 build +SolarTV.MIR.Program +SolidCore.Refinement.Solar.AssembleSim > "$out/upstream-build.log" 2>&1 || { tail -30 "$out/upstream-build.log"; exit 1; }
echo "upstream: $(tail -1 "$out/upstream-build.log")"
export LEAN_PATH="$out:$lp"
for m in $mods; do
  start=$(date +%s)
  if lake env lean -j1 --tstack=65536 --memory=6000 --root="$out" -o "$out/$m.olean" "$out/$m.lean" > "$out/$m.log" 2>&1; then
    echo "OK $m $(( $(date +%s) - start ))s"; grep -h "depends on axioms\|does not depend" "$out/$m.log" || true
  else
    echo "FAIL $m"; grep -h -A6 "error" "$out/$m.log" | head -60; exit 1
  fi
done
sha256sum "$out"/*.lean "$out"/BackendAdapter/*.lean > "$out/SHA256SUMS"
