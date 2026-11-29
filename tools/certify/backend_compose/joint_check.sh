#!/bin/bash
# Joint check: compile the backend adapter proofs, the stage match and the Entry certificate
# against the certification driver's own solidity-lean build (one kernel environment).
#   joint_check.sh DRIVER_CLONE BACKEND_OUT BACKEND_CACHE OUT [return-to-revert]
set -euo pipefail
export PATH=$HOME/.elan/bin:$PATH LEAN_NUM_THREADS=1
clone=$1 bout=$2 bcache=$3 out=$4 override=${5:-} name=${NAME:-entry_f4f02513}
rm -rf "$out"; mkdir -p "$out/BackendAdapter"
cp "$bout"/proofs/BackendAdapter/{Bytes,Mir,Eth}.lean "$out/BackendAdapter/"
cp "$bout"/Entry/{SymbolicAbi,ModelSteps,ModelPaths,ModelAdapters}.lean "$out/"
python3 ~/lane/gen_match.py "$out/ModelPaths.lean" "SolarTV.Export.$name.Entry.stage0" "$out/EntryMatch.lean" "$name.gen.Entry.Stage0"
sed "s/entry_f4f02513/$name/g" ~/lane/${CERT:-EntryCertificate}.lean > "$out/EntryCertificate.lean"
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
for m in BackendAdapter/Bytes BackendAdapter/Mir BackendAdapter/Eth SymbolicAbi ModelSteps ModelPaths ModelAdapters EntryMatch EntryCertificate; do
  start=$(date +%s)
  if lake env lean -j1 --tstack=65536 --memory=6000 --root="$out" -o "$out/$m.olean" "$out/$m.lean" > "$out/$m.log" 2>&1; then
    echo "OK $m $(( $(date +%s) - start ))s"; grep -h "depends on axioms" "$out/$m.log" || true
  else
    echo "FAIL $m"; tail -40 "$out/$m.log"; exit 1
  fi
done
sha256sum "$out"/*.lean "$out"/BackendAdapter/*.lean > "$out/SHA256SUMS"
