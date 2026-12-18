#!/usr/bin/env bash
# Sampled mutation testing of solar-verify's soundness (see crates/verify/README.md, Soundness
# mutation testing). Draws seed files from the verifier's examples and cases in an order fixed by
# MUTATION_SEED, and runs MUTATION_PER_FILE mutants of each until MUTATION_FILES files have
# completed; a file the verifier rejects as a whole, or one where the oracle can test none of the
# proofs, does not count. Fails on a false proof, a verifier crash, a run without an oracle
# result, a timeout, any other status, or too few completed files. The log names only the file and
# the seed: rerun it locally to see the mutant and the counterexample.
set -euo pipefail

bin=$(realpath "${SOLAR_VERIFY:-target/release/solar-verify}")
seed=${MUTATION_SEED:-1}
files=${MUTATION_FILES:-6}
per_file=${MUTATION_PER_FILE:-12}
# Mutants of each file that must get a verdict for the file to count.
min_mutants=${MUTATION_MIN_MUTANTS:-$(((per_file + 1) / 2))}
out=$(realpath -m "${MUTATION_OUT:-target/verify-mutation}")
jobs=$(nproc)
# A run that asks for nothing tests nothing.
for v in files per_file min_mutants; do
    if ! [[ ${!v} =~ ^[1-9][0-9]*$ ]]; then
        echo "::error ::$v must be a positive number, not '${!v}'"
        exit 1
    fi
done
mkdir -p "$out"

cd crates/verify
# imports.sol needs the remappings of its args line. The others are broken on purpose (cases.rs
# checks them): spec_import_malformed.sol does not parse, which fails the run like any file that
# could not be read, and the real_check files have checks `--instrument` cannot write, so they
# prove nothing and no run of them gives evidence. The pool is sorted bytewise: a locale's collation would reorder
# it, and the same seed would draw other files on another machine.
mapfile -t pool < <(ls examples/*.sol tests/cases/*.sol |
    grep -vx -e 'tests/cases/imports\.sol' -e 'tests/cases/spec_import_malformed\.sol' \
        -e 'tests/cases/real_check\.sol' -e 'tests/cases/real_check_options\.sol' \
        -e 'tests/cases/real_check_parsed\.sol' | LC_ALL=C sort)
mapfile -t order < <(printf '%s\n' "${pool[@]}" |
    shuf --random-source=<(openssl enc -aes-256-ctr -pass "pass:$seed" -nosalt </dev/zero 2>/dev/null))
echo "seed=$seed files=$files per_file=$per_file of ${#pool[@]}"

done_files=0
fail=0
for f in "${order[@]}"; do
    [[ $done_files -ge $files ]] && break
    log="$out/$(basename "$f" .sol).log"
    code=0
    timeout 900 "$bin" mutate --soundness --sample "$per_file" --min-mutants "$min_mutants" \
        --seed "$seed" --runs 64 \
        --timeout 5000 --jobs "$jobs" "$f" >"$log" 2>&1 || code=$?
    case $code in
        0) done_files=$((done_files + 1)) ;;
        1)
            done_files=$((done_files + 1))
            echo "::error file=crates/verify/$f::false proof; rerun: solar-verify mutate --soundness --sample $per_file --min-mutants $min_mutants --seed $seed --runs 64 $f"
            fail=1
            ;;
        2)
            # A file the front end refuses (a case written to fail to resolve) never reaches the
            # control run, so ask the plain verifier whether it loads at all.
            front=0
            "$bin" --dry-run "$f" >/dev/null 2>&1 || front=$?
            if grep -q '^error: the file does not verify' "$log" || [[ $front -eq 2 ]]; then
                echo "skipped $f: the verifier rejects the whole file"
                continue
            fi
            echo "::error file=crates/verify/$f::mutate --soundness could not run"
            fail=1
            ;;
        3)
            echo "::error file=crates/verify/$f::runs without an oracle result"
            fail=1
            ;;
        4)
            echo "skipped $f: the oracle can test none of its proofs (not counted)"
            continue
            ;;
        5)
            echo "::error file=crates/verify/$f::the verifier crashed"
            fail=1
            ;;
        124)
            echo "::error file=crates/verify/$f::timed out after 15 minutes"
            fail=1
            ;;
        *)
            echo "::error file=crates/verify/$f::mutate --soundness exited with $code"
            fail=1
            ;;
    esac
    echo "$f: $(grep 'soundness results' "$log" | sed 's/^soundness results:: //' || echo 'no results')"
done
if [[ $done_files -lt $files ]]; then
    echo "::error ::only $done_files of $files files completed"
    fail=1
fi
exit "$fail"
