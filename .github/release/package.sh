#!/usr/bin/env bash
# Packs the built binary for a release: an archive with the binary and licenses
# and an MCPB package (an MCP extension for desktop clients).
#   .github/release/package.sh <target> <version without v>
# The result is in dist/.
set -euo pipefail

target=$1
version=$2
root=$(cd "$(dirname "$0")/../.." && pwd)
name="bystrex-v${version}-${target}"

case "$target" in
  *-windows-*) binary=bystrex.exe; platform=win32 ;;
  *-apple-darwin) binary=bystrex; platform=darwin ;;
  *-linux-*) binary=bystrex; platform=linux ;;
  *) echo "unknown platform: $target" >&2; exit 1 ;;
esac

if [ "${OS:-}" = Windows_NT ]; then py=python; else py=python3; fi

dist="$root/dist"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$dist" "$work/$name" "$work/mcpb/server"

docs="LICENSE README.md README.ru.md THIRD_PARTY.md"
cp "$root/target/$target/release/$binary" "$work/$name/"
for f in $docs; do cp "$root/$f" "$work/$name/"; done

cd "$work"
if [ "$platform" = win32 ]; then
  "$py" -m zipfile -c "$dist/$name.zip" "$name"
else
  tar -czf "$dist/$name.tar.gz" "$name"
fi

cp "$name/$binary" mcpb/server/
cp "$name/LICENSE" "$name/THIRD_PARTY.md" mcpb/
sed -e "s/@VERSION@/$version/" -e "s/@BINARY@/$binary/" -e "s/@PLATFORM@/$platform/" \
  "$root/.github/release/manifest.json" > mcpb/manifest.json
cd mcpb
"$py" -m zipfile -c "$dist/$name.mcpb" manifest.json server LICENSE THIRD_PARTY.md

ls -l "$dist"
