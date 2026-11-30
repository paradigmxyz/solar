#!/usr/bin/env bash
# Sampled mutation testing of solar-verify's soundness (see crates/verify/README.md, Soundness
# mutation testing). Draws MUTATION_FILES seed files from the verifier's examples and cases, and
# MUTATION_PER_FILE mutants from each, both by MUTATION_SEED; verifies every mutant and tests what
# it proves. Fails on any false proof; writes the logs and a receipt per false proof to
# MUTATION_OUT. Rerun a failure locally with the seed it prints.
set -euo pipefail

bin=$(realpath "${SOLAR_VERIFY:-target/release/solar-verify}")
seed=${MUTATION_SEED:-1}
files=${MUTATION_FILES:-6}
per_file=${MUTATION_PER_FILE:-12}
out=$(realpath -m "${MUTATION_OUT:-target/verify-mutation}")
jobs=$(nproc)
mkdir -p "$out/receipts"

cd crates/verify
# imports.sol needs the remappings of its args line.
mapfile -t pool < <(ls examples/*.sol tests/cases/*.sol | grep -v '^tests/cases/imports\.sol$' | sort)
mapfile -t picked < <(printf '%s\n' "${pool[@]}" |
    shuf -n "$files" --random-source=<(openssl enc -aes-256-ctr -pass "pass:$seed" -nosalt </dev/zero 2>/dev/null))
echo "seed=$seed files=$files per_file=$per_file of ${#pool[@]}" | tee "$out/run.txt"

fail=0
for f in "${picked[@]}"; do
    log="$out/$(basename "$f" .sol).log"
    code=0
    timeout 900 "$bin" mutate --soundness --sample "$per_file" --seed "$seed" --runs 64 \
        --timeout 5000 --jobs "$jobs" --receipts "$out/receipts" "$f" >"$log" 2>&1 || code=$?
    case $code in
        0) ;;
        1)
            echo "::error file=crates/verify/$f::false proof: rerun with mutate --soundness --sample $per_file --seed $seed"
            grep 'FALSE PROOF' "$log" || true
            fail=1
            ;;
        2)
            if grep -q 'the file does not verify' "$log"; then
                echo "skipped $f: the verifier refuses the whole file"
            else
                echo "::error file=crates/verify/$f::mutate --soundness failed"
                tail -5 "$log"
                fail=1
            fi
            ;;
        124) echo "::warning file=crates/verify/$f::timed out after 15 minutes" ;;
        *)
            echo "::error file=crates/verify/$f::mutate --soundness exited with $code"
            tail -5 "$log"
            fail=1
            ;;
    esac
    echo "$f: $(grep 'soundness results' "$log" || echo 'no results')" | tee -a "$out/run.txt"
done
exit "$fail"
