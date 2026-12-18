#!/usr/bin/env bash
# Installs the solc that tools/certify/pins.json pins at
# ~/solc-dl/solc-<version>, where the solar-certify tests look for it,
# after checking its SHA-256 against the pin.
set -euo pipefail

pins=tools/certify/pins.json
version="$(jq -r .body.solc.version "$pins")"
checksum="$(jq -r .body.solc.sha256 "$pins")"
directory="${HOME:?}/solc-dl"
mkdir -p "$directory"
download="$(mktemp "$directory/.solc-$version.XXXXXX")"
trap 'rm -f "$download"' EXIT
curl --fail --location --retry 3 --retry-delay 2 --silent --show-error \
  "https://github.com/ethereum/solidity/releases/download/v$version/solc-static-linux" \
  --output "$download"
printf '%s  %s\n' "$checksum" "$download" | sha256sum --check
chmod +x "$download"
mv "$download" "$directory/solc-$version"
"$directory/solc-$version" --version
