#!/bin/sh
# Installs Bystrex from GitHub releases (Linux x86_64 and ARM64):
#   curl -fsSL https://raw.githubusercontent.com/bystrex/bystrex/main/install.sh | sh
# BYSTREX_VERSION=v0.0.1 — a specific version (the latest by default),
# BYSTREX_INSTALL_DIR — where to put the binary (~/.local/bin by default).
set -eu

repo=bystrex/bystrex
dir=${BYSTREX_INSTALL_DIR:-$HOME/.local/bin}
version=${BYSTREX_VERSION:-}

fail() { echo "bystrex: $*" >&2; exit 1; }

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL --proto '=https' --tlsv1.2 -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q --https-only -O "$2" "$1"; }
else
  fail "curl or wget is required"
fi

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-musl ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
  *) fail "no ready build for $(uname -s) $(uname -m); install from crates.io: cargo install bystrex-cli --locked" ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

if [ -z "$version" ]; then
  # 0.x versions are published as prereleases, and /releases/latest does not show them.
  fetch "https://api.github.com/repos/$repo/releases?per_page=1" "$tmp/releases.json"
  version=$(sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' "$tmp/releases.json" | head -n 1)
  [ -n "$version" ] || fail "could not find the latest version"
fi
case "$version" in
  v[0-9]*) ;;
  *) fail "invalid version: $version" ;;
esac

name="bystrex-$version-$target"
base="https://github.com/$repo/releases/download/$version"
echo "Downloading $name.tar.gz"
fetch "$base/$name.tar.gz" "$tmp/$name.tar.gz"
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS"

expected=$(grep " $name.tar.gz\$" "$tmp/SHA256SUMS" | cut -d ' ' -f 1)
[ -n "$expected" ] || fail "$name.tar.gz is not in SHA256SUMS"
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "$tmp/$name.tar.gz" | cut -d ' ' -f 1)
else
  actual=$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d ' ' -f 1)
fi
[ "$expected" = "$actual" ] || fail "checksum mismatch: the archive is damaged or tampered with"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
mkdir -p "$dir"
cp "$tmp/$name/bystrex" "$dir/bystrex.new"
chmod 755 "$dir/bystrex.new"
mv -f "$dir/bystrex.new" "$dir/bystrex"

echo "Installed: $dir/bystrex ($("$dir/bystrex" --version))"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "Add $dir to PATH: export PATH=\"$dir:\$PATH\"" ;;
esac
echo "New site: bystrex init my-site && cd my-site && bystrex dev"
