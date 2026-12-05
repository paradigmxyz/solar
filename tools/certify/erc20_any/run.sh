#!/usr/bin/env bash
# The any-caller acceptance of the pinned UniswapV2ERC20.transfer chain on fresh bytes.
#
#   tools/certify/erc20_any/run.sh LEAN_DIR SOLAR_STAGES_BIN OUT
#
# LEAN_DIR: solidity-lean at the submitted commit after scripts/verify/uniswap_v2_gen.sh,
# uniswap_v2_transfer_slice.sh and prep.sh. SOLAR_STAGES_BIN: the candidate compiler prep.sh
# pinned (EXPECT_SOLAR_SHA256, EXPECT_SOLAR_COMMIT). OUT: logs and receipts.
# EXPECT_PROOF_COMMIT and EXPECT_PROOF_SHA256 (both required) pin the submitted proof,
# Contracts/UniswapV2/ERC20/Certified/TransferExpected.lean: the checkout's file must be the blob
# at EXPECT_PROOF_COMMIT, the one LEAN_DIR's HEAD commits, with that sha256. The runner never
# writes it: a wrong or stale proof is refused before the fresh emit and generation, and its
# digest is checked again after gen.py, the build and check-final.
# Steps: the proof's pins; solidity-lean's certify executable (built into
# LEAN_DIR/.lake/certify-tool before any generated module, as scripts/certify builds it); fresh
# emit; gen.py; build; the toolchain against tools/certify/toolchain.sha256; the sealed import
# snapshot (plan.py seal: the closure of erc20_any.Final as the build resolved it, copied into new
# read-only files no other descriptor can write, hashed and stamped); check-final (its result to
# OUT/check_final.json); gen.py --check (the checkout's generated modules are this run's); the
# binding (OUT/bind.lean: in the snapshot's environment, the checked statement is the statement
# module's text elaborated again and runtimeBytes is the fresh emit's runtime bytes, by decide
# +kernel); the run manifest. check-final and the binding import from the snapshot alone
# (sealed.sh), and the snapshot's bytes and stamps are checked after each. Each step's exit and peak RSS go to
# OUT/steps. The run manifest, OUT/run.json (plan.py write), records what check-final accepted: the
# checkout's HEAD, the fresh emit, the certify and solar executables, the toolchain and its file
# list, the seal, the generation check and the binding, every input file's digest and every module of the final theorem's
# closure, at its snapshot olean. run.sh prints its SHA-256 last (also OUT/run.json.sha256); the
# kernel replay (replay.sh) and the negatives (neg.sh) take the manifest and that digest, refuse a
# checkout or snapshot that is not the run's and import from the same snapshot. An OUT that already
# holds a manifest or a snapshot is refused; the snapshot is read-only (chmod -R u+w to remove it).
# LEAN_MEMORY (MB, default 12000) caps each Lean process of the builds.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
certify=$(cd "$here/.." && pwd)
lean=$(realpath "$1"); solar=$(realpath "$2"); out=$(realpath -m "$3"); name=erc20_any
mem=${LEAN_MEMORY:-12000}
mkdir -p "$out"
[[ -e $out/run.json || -e $out/run.json.sha256 ]] && { echo "refused: $out already holds a run manifest" >&2; exit 1; }
[[ -e $out/snapshot || -e $out/seal.json ]] && { echo "refused: $out already holds a sealed snapshot" >&2; exit 1; }
[[ -x /usr/bin/time ]] || { echo "refused: /usr/bin/time (GNU time) is missing; it records each step's peak RSS" >&2; exit 1; }
# shellcheck source=../inputs.sh
source "$certify/inputs.sh"
# shellcheck source=sealed.sh
source "$here/sealed.sh"
# step NAME CMD...: CMD with its output to OUT/NAME.log. STDOUT=FILE sends its stdout to FILE alone.
step() { local n=$1; shift
  if [[ -n ${STDOUT:-} ]]; then /usr/bin/time -v -o "$out/$n.time" "$@" > "$STDOUT" 2> "$out/$n.log"
  else /usr/bin/time -v -o "$out/$n.time" "$@" > "$out/$n.log" 2>&1; fi
  local rc=$?
  echo "$n exit=$rc peak_rss_kb=$(awk '/Maximum resident/{print $NF}' "$out/$n.time") $(date -u +%FT%TZ)" | tee -a "$out/steps"
  return $rc; }
cd "$lean" || exit 1
# The producer: only the pinned candidate binary (prep.sh's EXPECT_SOLAR_SHA256 and
# EXPECT_SOLAR_COMMIT) may emit, and its commit must be the stage export's.
: "${EXPECT_SOLAR_SHA256:?pin the candidate binary}" "${EXPECT_SOLAR_COMMIT:?pin the candidate commit}"
[[ $(sha256sum < "$solar" | cut -c1-64) == "$EXPECT_SOLAR_SHA256" ]] || { echo "refused: $solar is not the pinned binary" >&2; exit 1; }
[[ $("$solar" --version | head -1) == *"commit.${EXPECT_SOLAR_COMMIT:0:8}"* ]] || { echo "refused: $solar is not commit $EXPECT_SOLAR_COMMIT" >&2; exit 1; }
grep -q "commit.${EXPECT_SOLAR_COMMIT:0:8}" Certified/uv2_erc20/gen/UniswapV2ERC20/manifest.json || { echo "refused: the stage export is another compiler's" >&2; exit 1; }
# The submitted proof, checked in place and never rewritten: its sha256, its blob at the pinned
# commit, and that commit's blob as the checkout's HEAD commits it. No fetch: a pin the checkout
# does not have is refused too.
te=Contracts/UniswapV2/ERC20/Certified/TransferExpected.lean
: "${EXPECT_PROOF_COMMIT:?pin the commit of the submitted proof}" "${EXPECT_PROOF_SHA256:?pin the sha256 of the submitted proof}"
proof_digest() { sha256sum < "$te" | cut -c1-64; }
[[ -f $te ]] || { echo "refused: $te is missing" >&2; exit 1; }
[[ $(proof_digest) == "$EXPECT_PROOF_SHA256" ]] || { echo "refused: $te has sha256 $(proof_digest), not EXPECT_PROOF_SHA256 $EXPECT_PROOF_SHA256" >&2; exit 1; }
pin_blob=$(git rev-parse -q --verify "$EXPECT_PROOF_COMMIT^{commit}:$te") || { echo "refused: the checkout has no $te at EXPECT_PROOF_COMMIT $EXPECT_PROOF_COMMIT" >&2; exit 1; }
[[ $(git hash-object "$te") == "$pin_blob" ]] || { echo "refused: $te is not the proof at EXPECT_PROOF_COMMIT $EXPECT_PROOF_COMMIT" >&2; exit 1; }
[[ $(git rev-parse -q --verify "HEAD:$te") == "$pin_blob" ]] || { echo "refused: the checkout's HEAD $(git rev-parse HEAD) commits another $te than EXPECT_PROOF_COMMIT (stale pin)" >&2; exit 1; }
echo "$(proof_digest)  $te  blob $pin_blob  commit $EXPECT_PROOF_COMMIT" > "$out/proof.before"
proof_same() { [[ $(proof_digest) == "$EXPECT_PROOF_SHA256" ]] || { echo "refused: $te changed during the run ($1)" >&2; exit 1; }; }
# The checker of the published statement, built from the checkout before any generated module.
certify_bin="$lean/.lake/certify-tool/certify"
build_certify_tool "$lean" "$mem" env LEAN_NUM_THREADS="${LEAN_NUM_THREADS:-1}" > "$out/certify_tool.log" 2>&1 || {
  cat "$out/certify_tool.log" >&2; echo "refused: solidity-lean's certify executable does not build" >&2; exit 1; }
echo "certify $(sha256sum < "$certify_bin" | cut -c1-64)" > "$out/identities"
mapfile -t opts < Certified/uv2_erc20/options
# The flattened port's digest is taken before the emit and must hold after it: gen.py binds the
# imported AST to exactly these bytes (FLAT_SHA256).
flat=scripts/verify/uniswap-v2/UniswapV2ERC20.sol
flat_sha=$(sha256sum < "$flat" | cut -c1-64)
(cd scripts/verify/uniswap-v2 && "$solar" "${opts[@]}" --emit bin-runtime UniswapV2ERC20.sol) > "$out/fresh.json" || exit 1
[[ $(sha256sum < "$flat" | cut -c1-64) == "$flat_sha" ]] || { echo "refused: $flat changed during the emit" >&2; exit 1; }
echo "solar $(sha256sum < "$solar" | cut -c1-64) $("$solar" --version | head -1)" >> "$out/identities"
echo "flat $flat_sha  $flat" >> "$out/identities"
FLAT_SHA256=$flat_sha python3 "$here/gen.py" "$lean" "$out/fresh.json" "$name" || exit 1
proof_same "after gen.py"
LEAN_NUM_THREADS=${LEAN_NUM_THREADS:-1} step build lake build -v "-KleanMemory=$mem" "$name" || exit 1
proof_same "after the build"
# The sealed import snapshot of this build: check-final, the binding of the bytes, the replay and
# the negatives all import from it, so the result, the bytes and the replay are of one build.
tc=$(cd "$(dirname "$(readlink -f "$(lake env which lean)")")/.." && pwd) || { echo "refused: cannot find the toolchain" >&2; exit 1; }
bash "$certify/toolchain_digest.sh" "$tc" "$certify/toolchain.sha256" "$out/toolchain.files" || exit 1
STDOUT=$out/closure.json step closure lake env "$certify_bin" check-final --closure "$name.Final" || {
  cat "$out/closure.log" >&2; echo "refused: cannot list the closure of $name.Final" >&2; exit 1; }
seal_sha=$(python3 "$here/plan.py" seal "$out" --closure "$out/closure.json" --toolchain "$tc") || exit 1
sealed_env "$out/snapshot/lib" "$out/snapshot/sys"
seal_same() { python3 "$here/plan.py" sealed "$out/seal.json" "$seal_sha" >> "$out/sealed.log" || {
  echo "refused: the sealed snapshot changed ($1)" >&2; exit 1; }; }
seal_same "after sealing"
# check-final: the published theorem's type is exactly the statement module's Statement, that
# module imports no proof module, and its axioms are propext, Classical.choice and Quot.sound.
# The statement binds the stage export's bytecode to runtimeBytes; the checker's HEX gate, which
# reads a statement whose first conjunct binds runtimeBytes, is not passed: the binding step below
# checks the checked statement against the statement module and its runtimeBytes against this
# run's emit.
STDOUT=$out/check_final.json step check_final "${SEALED[@]}" "$certify_bin" check-final "$name" "$name.Proof" || {
  cat "$out/check_final.log" "$out/check_final.json" >&2; exit 1; }
# The generated modules, the statement among them, are this run's generation (gen.py --check
# writes nothing); the binding reads the statement module's text from them.
step gen_check env "FLAT_SHA256=$flat_sha" python3 "$here/gen.py" "$lean" "$out/fresh.json" "$name" --check || {
  cat "$out/gen_check.log" >&2; echo "refused: the generated modules are not this run's" >&2; exit 1; }
python3 "$here/plan.py" bind "$out/fresh.json" "Certified/$name/Statement.lean" > "$out/bind.lean" || exit 1
step bind "${SEALED[@]}" "$tc/bin/lean" "$out/bind.lean" || {
  cat "$out/bind.log" >&2; echo "refused: the checked statement is not the statement module's of this run's emit" >&2; exit 1; }
seal_same "after check-final, the generation check and the binding"
proof_same "after check-final"
[[ $(sha256sum < "$flat" | cut -c1-64) == "$flat_sha" ]] || { echo "refused: $flat changed during the run" >&2; exit 1; }
echo "$(proof_digest)  $te" > "$out/proof.after"
# The run manifest: what check-final just accepted, for the replay and the negatives.
run_sha=$(python3 "$here/plan.py" write "$lean" "$out" --fresh "$out/fresh.json" --check-final "$out/check_final.json" \
  --certify "$certify_bin" --solar "$solar" --toolchain "$tc" --seal "$out/seal.json" --seal-sha "$seal_sha" \
  --bind "$out/bind.lean" --bind-log "$out/bind.log" --bind-time "$out/bind.time" \
  --gen-check "$out/gen_check.log" --gen-check-time "$out/gen_check.time") || exit 1
echo "run done; run manifest $out/run.json sha256 $run_sha"
