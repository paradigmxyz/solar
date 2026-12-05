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
# emit; gen.py; build; check-final. Each step's exit and peak RSS go to OUT/steps. The kernel
# replay and negatives are replay.sh and neg.sh. LEAN_MEMORY (MB, default 12000) caps each Lean
# process of the builds.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
certify=$(cd "$here/.." && pwd)
lean=$(realpath "$1"); solar=$(realpath "$2"); out=$(realpath -m "$3"); name=erc20_any
mem=${LEAN_MEMORY:-12000}
mkdir -p "$out"
[[ -x /usr/bin/time ]] || { echo "refused: /usr/bin/time (GNU time) is missing; it records each step's peak RSS" >&2; exit 1; }
# shellcheck source=../inputs.sh
source "$certify/inputs.sh"
step() { local n=$1; shift
  /usr/bin/time -v -o "$out/$n.time" "$@" > "$out/$n.log" 2>&1; local rc=$?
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
for f in Certified/$name/*.lean $te scripts/verify/uniswap-v2/UniswapV2ERC20.sol Certified/uv2_erc20/options \
    Certified/uv2_erc20/gen/UniswapV2ERC20/manifest.json Certified/uv2_erc20/gen/UniswapV2ERC20/Manifest.lean; do
  sha256sum "$f"; done > "$out/artifacts.sha256"
LEAN_NUM_THREADS=${LEAN_NUM_THREADS:-1} step build lake build -v "-KleanMemory=$mem" "$name" || exit 1
proof_same "after the build"
# check-final: the published theorem's type is exactly the statement module's Statement, that
# module imports no proof module, and its axioms are propext, Classical.choice and Quot.sound.
# The statement binds the stage export's bytecode to runtimeBytes, and gen.py refuses an export
# whose bytecode is not this run's emit; the checker's HEX gate, which reads a statement whose
# first conjunct binds runtimeBytes, is not passed.
step check_final lake env "$certify_bin" check-final "$name" "$name.Proof" || { cat "$out/check_final.log" >&2; exit 1; }
proof_same "after check-final"
echo "$(proof_digest)  $te" > "$out/proof.after"
echo "run done"
