#!/bin/sh
# Install the Ebe compiler from a GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/ebe-lang/ebe/main/install.sh | sh
#
# It puts `ebe` in $EBE_HOME/bin (by default ~/.ebe/bin) after checking the archive against
# the release's SHA256SUMS. Settings, all optional:
#   EBE_VERSION   a version such as 0.2.0; the latest release when unset
#   EBE_HOME      where to install; ~/.ebe when unset
#   EBE_REPO      the GitHub repository to install from; ebe-lang/ebe when unset
#   EBE_DIST_URL  where the archives are, in place of the GitHub release (for mirrors and
#                 tests; a file:// URL works)
#
# Ebe programs are linked with the system's C compiler driver, `cc`, which has to be
# installed as well (the Xcode command line tools on macOS, build-essential or the like on
# Linux).

set -eu

say() { printf 'ebe-install: %s\n' "$1"; }
fail() { printf 'ebe-install: error: %s\n' "$1" >&2; exit 1; }

repo="${EBE_REPO:-ebe-lang/ebe}"
home="${EBE_HOME:-$HOME/.ebe}"

case "$(uname -s)" in
    Darwin) os=apple-darwin ;;
    Linux) os=unknown-linux-gnu ;;
    *) fail "there is no release for $(uname -s); build from source with: cargo install --path crates/ebe" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) fail "there is no release for $(uname -m) machines" ;;
esac
# a shell translated by Rosetta reports x86_64 on an Apple processor
if [ "$os" = apple-darwin ] && [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
    arch=aarch64
fi
target="$arch-$os"
archive="ebe-$target.tar.gz"

if [ -n "${EBE_DIST_URL:-}" ]; then
    base="$EBE_DIST_URL"
elif [ -n "${EBE_VERSION:-}" ]; then
    base="https://github.com/$repo/releases/download/v${EBE_VERSION#v}"
else
    base="https://github.com/$repo/releases/latest/download"
fi

if command -v curl > /dev/null 2>&1; then
    fetch() { curl --proto '=https,file' --tlsv1.2 -fsSL "$1" -o "$2"; }
elif command -v wget > /dev/null 2>&1; then
    fetch() { wget -q "$1" -O "$2"; }
else
    fail "curl or wget is needed to download the release"
fi

if command -v sha256sum > /dev/null 2>&1; then
    digest() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum > /dev/null 2>&1; then
    digest() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
    fail "sha256sum or shasum is needed to check the download"
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

say "downloading $archive from $base"
fetch "$base/$archive" "$work/$archive" || fail "could not download $base/$archive"
fetch "$base/SHA256SUMS" "$work/SHA256SUMS" || fail "could not download $base/SHA256SUMS"

want="$(grep " $archive\$" "$work/SHA256SUMS" | cut -d ' ' -f 1)"
[ -n "$want" ] || fail "SHA256SUMS has no line for $archive"
got="$(digest "$work/$archive")"
[ "$want" = "$got" ] || fail "the checksum of $archive is $got, where SHA256SUMS says $want"

tar -xzf "$work/$archive" -C "$work"
mkdir -p "$home/bin"
# stop the daemons of an `ebe` being replaced; their projects start new ones as needed
if [ -x "$home/bin/ebe" ]; then
    "$home/bin/ebe" daemon stop --all > /dev/null 2>&1 || true
fi
cp "$work/ebe-$target/ebe" "$home/bin/ebe.new"
chmod 755 "$home/bin/ebe.new"
mv -f "$home/bin/ebe.new" "$home/bin/ebe"

say "installed $("$home/bin/ebe" --version) in $home/bin"
case ":$PATH:" in
    *":$home/bin:"*) ;;
    *) say "add $home/bin to your PATH, for example: echo 'export PATH=\"$home/bin:\$PATH\"' >> ~/.profile" ;;
esac
if ! command -v cc > /dev/null 2>&1; then
    say "Ebe links programs with \`cc\`, which was not found: install a C toolchain"
fi
