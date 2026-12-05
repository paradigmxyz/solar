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
# EXPECT_BASE_PINS and EXPECT_BASE_PINS_SHA256 (both required) are the base pins and their
# SHA-256: plan.py pins of the independently built and admitted solidity-lean base (the same
# package, built with the recorded toolchain), every module file with its SHA-256.
# Steps: the proof's pins; solidity-lean's certify executable (built into
# LEAN_DIR/.lake/certify-tool before any generated module, as scripts/certify builds it); the
# flattened port frozen once into a private read-only copy, OUT/src.*/UniswapV2ERC20.sol, whose
# digest is the run's (the checkout's file must hold the same bytes before and after); fresh emit of
# that copy; gen.py on that copy; build; the toolchain against tools/certify/toolchain.sha256; the
# sealed import snapshot (plan.py seal: the closure of erc20_any.Final as the build resolved it,
# copied into new read-only files no other descriptor can write, hashed and stamped). Then, in
# confine.py's private session (its own mount namespace, where the snapshot, the toolchain, certify
# and this runner are copies the session made on its own read-only tmpfs and checked against the
# seal, the toolchain record and the certify digest; confine.py --gen, with no variable of the
# caller's): the emit again, by the session's sealed copy of solar on the bytes of its sealed copy
# of the frozen port, given on solar's standard input, and gen.py --check on that same copy, which
# writes the statement it generated (session.sh run from here on); plan.py
# preflight; check-final; the binding (plan.py bind: the checked environment read as data, no code
# of its modules run; final is a theorem of Statement and the claim is Expected of src, specAny or
# specScoped and runtimeBytes); the listing of the claim's environment, read as data too; plan.py
# pinned (every module of it, each file Lean opens for it, is the base pins' or the recorded
# toolchain's); only then the claim (plan.py claim: the claim's definitions elaborated again with
# only pinned modules imported, which must give the checked constants exactly); the run manifest
# (plan.py write, which also refuses unless every module the checked claim reaches, and every module
# of the claim's environment, is the base pins' or the recorded toolchain's). The session publishes
# its files to OUT/session only when all of that passed and its copies held. Each step's exit and
# peak RSS go to OUT/steps and OUT/session/steps. The run manifest, OUT/session/run.json, records
# what check-final accepted: the checkout's HEAD, the fresh emit, the certify and solar executables,
# the toolchain, the seal, the pins, the session's outputs (by name, beside the manifest), every
# input file's digest and every module of the final theorem's closure at its path in the session.
# run.sh prints its SHA-256 last (also OUT/session/run.json.sha256); the kernel replay (replay.sh)
# and the negatives (neg.sh) take the manifest and that digest and run in sessions of the same
# snapshot. An OUT that already holds a session or a snapshot is refused; the snapshot is read-only
# (chmod -R u+w to remove it).
# LEAN_MEMORY (MB, default 12000) caps each Lean process of the builds.
set -uo pipefail
unset CDPATH
here=$(cd "$(dirname "$0")" && pwd)
certify=$(cd "$here/.." && pwd)
lean=$(realpath "$1"); solar=$(realpath "$2"); out=$(realpath -m "$3"); name=erc20_any
mem=${LEAN_MEMORY:-12000}
mkdir -p "$out"
[[ -e $out/session || -e $out/session.failed ]] && { echo "refused: $out already holds a session" >&2; exit 1; }
[[ -e $out/snapshot || -e $out/seal.json ]] && { echo "refused: $out already holds a sealed snapshot" >&2; exit 1; }
[[ -x /usr/bin/time ]] || { echo "refused: /usr/bin/time (GNU time) is missing; it records each step's peak RSS" >&2; exit 1; }
# shellcheck source=../inputs.sh
source "$certify/inputs.sh"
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
: "${EXPECT_BASE_PINS:?give the base pins (plan.py pins of the admitted base build)}" "${EXPECT_BASE_PINS_SHA256:?pin the SHA-256 of the base pins}"
[[ $(sha256sum < "$EXPECT_BASE_PINS" | cut -c1-64) == "$EXPECT_BASE_PINS_SHA256" ]] || { echo "refused: $EXPECT_BASE_PINS is not the base pins with EXPECT_BASE_PINS_SHA256" >&2; exit 1; }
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
# The options are gen.py's own (it refuses a Certified/uv2_erc20/options that differs).
mapfile -t opts < <(python3 -I "$here/gen.py" --options) && (( ${#opts[@]} )) || exit 1
# The flattened port, frozen once: a private copy, read-only, whose digest is the run's. solar
# compiles that copy alone, on its standard input, with no variable of the caller's environment, and
# gen.py binds the imported AST to exactly these bytes (FLAT_SHA256, --flat); the session compiles
# and checks its own sealed copy of it. The checkout's file must hold the same bytes, now and
# after the session (the run manifest records it among the inputs).
flat=scripts/verify/uniswap-v2/UniswapV2ERC20.sol
src_dir=$(mktemp -d "$out/src.XXXXXX") || exit 1
src=$src_dir/UniswapV2ERC20.sol
cp -- "$flat" "$src" && chmod 0400 "$src" || exit 1
flat_sha=$(sha256sum < "$src" | cut -c1-64)
[[ $(sha256sum < "$flat" | cut -c1-64) == "$flat_sha" ]] || { echo "refused: $flat changed while it was copied" >&2; exit 1; }
env -i PATH=/usr/bin:/bin "$solar" "${opts[@]}" --emit bin-runtime - < "$src" > "$out/fresh.json" || exit 1
[[ $(sha256sum < "$src" | cut -c1-64) == "$flat_sha" ]] || { echo "refused: the frozen copy of $flat changed during the emit" >&2; exit 1; }
echo "solar $(sha256sum < "$solar" | cut -c1-64) $("$solar" --version | head -1)" >> "$out/identities"
echo "flat $flat_sha  $flat" >> "$out/identities"
FLAT_SHA256=$flat_sha python3 -I "$here/gen.py" "$lean" "$out/fresh.json" "$name" --flat "$src" || exit 1
proof_same "after gen.py"
LEAN_NUM_THREADS=${LEAN_NUM_THREADS:-1} step build lake build -v "-KleanMemory=$mem" "$name" || exit 1
proof_same "after the build"
# The sealed import snapshot of this build: check-final, the binding of the bytes, the replay and
# the negatives all import from it, so the result, the bytes and the replay are of one build.
tc=$(cd "$(dirname "$(readlink -f "$(lake env which lean)")")/.." && pwd) || { echo "refused: cannot find the toolchain" >&2; exit 1; }
bash "$certify/toolchain_digest.sh" "$tc" "$certify/toolchain.sha256" "$out/toolchain.files" || exit 1
STDOUT=$out/closure.json step closure lake env "$certify_bin" check-final --closure "$name.Final" || {
  cat "$out/closure.log" >&2; echo "refused: cannot list the closure of $name.Final" >&2; exit 1; }
seal_sha=$(python3 -I "$here/plan.py" seal "$out" --closure "$out/closure.json" --toolchain "$tc") || exit 1
python3 -I "$here/plan.py" sealed "$out/seal.json" "$seal_sha" >> "$out/sealed.log" || { echo "refused: the sealed snapshot changed after sealing" >&2; exit 1; }
proof_same "before the session"
certify_sha=$(sha256sum < "$certify_bin" | cut -c1-64)
# The private session: the emit and the generation check, from the session's sealed copies of
# solar and the frozen port, as a step of its own (--gen, session.sh gen), then
# check-final, the binding, the claim and the run manifest, all reading the sealed snapshot through
# the session's own mount (session.sh run).
# shellcheck disable=SC2016 # RUNNER is the session's, expanded there.
run_sha=$(ERC20_ANY_LEAN=$lean ERC20_ANY_FLAT_SHA=$flat_sha \
  ERC20_ANY_SEAL_SHA=$seal_sha ERC20_ANY_PINS=$(realpath "$EXPECT_BASE_PINS") \
  ERC20_ANY_PINS_SHA=$EXPECT_BASE_PINS_SHA256 ERC20_ANY_CERTIFY_SHA=$certify_sha \
  ERC20_ANY_SOLAR=$solar python3 -I "$here/confine.py" --seal "$out/seal.json" --seal-sha "$seal_sha" \
  --toolchain "$tc" --certify "$certify_bin" --certify-sha "$certify_sha" \
  --out "$out/session" --gen --solar "$solar" --solar-sha "$EXPECT_SOLAR_SHA256" \
  --flat "$src" --flat-sha "$flat_sha" -- bash -c '"$RUNNER/erc20_any/session.sh" run') || {
  echo "refused: the private session did not accept the run (its files are in $out/session.failed)" >&2; exit 1; }
[[ $run_sha =~ ^[0-9a-f]{64}$ ]] || { echo "refused: the session printed no run manifest digest" >&2; exit 1; }
proof_same "after the session"
[[ $(sha256sum < "$flat" | cut -c1-64) == "$flat_sha" ]] || { echo "refused: $flat changed during the run" >&2; exit 1; }
echo "$(proof_digest)  $te" > "$out/proof.after"
echo "run done; run manifest $out/session/run.json sha256 $run_sha"
