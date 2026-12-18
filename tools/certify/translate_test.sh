#!/usr/bin/env bash
# Check the translation launcher's pin and argument boundary without a Lean build.
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
app="$tmp/compiler"
checker="$tmp/checker with spaces"
pin="$app/tools/certify/solidity-lean.translation.rev"
mkdir -p "$app/tools/certify" "$app/scripts" "$checker/scripts/translation"
cp "$here/../../scripts/translate" "$app/scripts/"
cat >"$checker/scripts/translation/certify.py" <<'PY'
import sys
from pathlib import Path

assert sys.flags.isolated and sys.dont_write_bytecode
assert sys.argv[1:] == ["verify", "./a $store", "one two"]
Path("launched").touch()
PY
git -C "$checker" init -q
git -C "$checker" add .
git -C "$checker" -c user.name=fixture -c user.email=test@example.org commit -qm fixture
git -C "$checker" rev-parse HEAD >"$pin"

cd "$tmp"
launch() { "$app/scripts/translate" "$1" verify './a $store' 'one two'; }
refuse() {
    if launch "$1" 2>error; then
        echo "accepted: $2" >&2
        exit 1
    fi
    test ! -e launched
    grep -Fq "$2" error
}

launch "$checker"
test -f launched
rm launched
refuse "$checker/scripts" "root of the checker checkout"
touch "$checker/extra"
refuse "$checker" "clean checker checkout"
rm "$checker/extra"
echo '# changed' >>"$checker/scripts/translation/certify.py"
refuse "$checker" "clean checker checkout"
printf '%040d\n' 0 >"$pin"
refuse "$checker" "expected solidity-lean at"
echo HEAD >"$pin"
refuse "$checker" "invalid checker revision"
