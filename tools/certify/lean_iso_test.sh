#!/usr/bin/env bash
# Tests of tools/certify/lean_iso.sh on a fake lean: it runs in a further user namespace and
# cannot remount the read-only build directory writable or write there, while its output still
# moves to the path it was asked for.
#   bash tools/certify/lean_iso_test.sh
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
if ! unshare -r -m true 2>/dev/null; then
    echo "skip: unprivileged user namespaces are unavailable"
    exit 0
fi
tmp="$(mktemp -d "${HOME:?}/.lean_iso_test.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/ro/.iso" "$tmp/out" "$tmp/bin"
cat > "$tmp/lean" <<'EOF'
#!/bin/sh
out=
while [ $# -gt 0 ]; do
    if [ "$1" = -o ]; then out=$2; shift 2; else shift; fi
done
if mount -o remount,bind,rw "$CERTIFY_ISO_RO" 2>/dev/null; then
    echo "remounted the read-only build directory" >&2
    exit 1
fi
if echo pwned 2>/dev/null > "$CERTIFY_ISO_RO/marker"; then
    echo "wrote the read-only build directory" >&2
    exit 1
fi
echo ok > "$out"
EOF
chmod +x "$tmp/lean"
cp "$here/lean_iso.sh" "$tmp/bin/lean_iso.sh"
CERTIFY_REAL_LEAN="$tmp/lean" CERTIFY_ISO_DIR="$tmp/ro/.iso" CERTIFY_ISO_RO="$tmp/ro" \
    bash "$tmp/bin/lean_iso.sh" A.lean -o "$tmp/out/A.olean"
[[ "$(cat "$tmp/out/A.olean")" == ok ]] || { echo "FAIL: output not moved" >&2; exit 1; }
[[ ! -e "$tmp/ro/marker" ]] || { echo "FAIL: wrote marker in read-only directory" >&2; exit 1; }
echo "all lean_iso tests pass"
