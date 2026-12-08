#!/bin/sh
# Install the Ebe compiler, with the vendor packages and licences that come with it, from a
# GitHub release.
#
#   curl -fsSL https://ebe.mevlyshkin.com/install.sh | sh
#
# It installs the latest nightly into $EBE_HOME (by default ~/.ebe): `bin/ebe`, `vendor/`,
# `LICENSES/` and `toolchain.json`, after checking the archive against the release's
# SHA256SUMS. Running it again updates the install in place. Settings, all optional:
#   EBE_CHANNEL   `nightly` (the default) or `stable` (the latest tagged release)
#   EBE_VERSION   a release to pin: `nightly-2026-12-05`, or a version such as 0.2.0
#   EBE_HOME      where to install; ~/.ebe when unset
#   EBE_REPO      the GitHub repository to install from; Leinnan/ebe when unset
#   EBE_DIST_URL  where the archives are, in place of the GitHub release (for mirrors and
#                 tests; a file:// URL works)
#   EBE_NO_MODIFY_PATH  set to leave the shell profile alone (this script never edits it;
#                 the setting is for symmetry with install.ps1)
#
# Ebe programs are linked with the system's C compiler driver, `cc`, which has to be
# installed as well (the Xcode command line tools on macOS, build-essential or the like on
# Linux).

set -eu

say() { printf 'ebe-install: %s\n' "$1"; }
fail() { printf 'ebe-install: error: %s\n' "$1" >&2; exit 1; }

repo="${EBE_REPO:-Leinnan/ebe}"
home="${EBE_HOME:-$HOME/.ebe}"
channel="${EBE_CHANNEL:-nightly}"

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

if command -v curl > /dev/null 2>&1; then
    fetch() { curl --proto '=https,file' --tlsv1.2 -fsSL --retry 3 "$1" -o "$2"; }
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

mkdir -p "$home"
# the work directory is inside EBE_HOME, so that what is unpacked moves into place by rename
work="$home/.install-$$"
rm -rf "$work"
mkdir "$work"
trap 'rm -rf "$work"' EXIT INT TERM

releases="https://github.com/$repo/releases"
if [ -n "${EBE_DIST_URL:-}" ]; then
    base="$EBE_DIST_URL"
elif [ -n "${EBE_VERSION:-}" ]; then
    case "$EBE_VERSION" in
        nightly-[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]) base="$releases/download/$EBE_VERSION" ;;
        nightly) fail "EBE_VERSION names a release, such as nightly-2026-12-05; for the latest nightly leave it unset" ;;
        *) base="$releases/download/v${EBE_VERSION#v}" ;;
    esac
else
    case "$channel" in
        nightly)
            # the rolling `nightly` release names the dated release that holds the archives
            fetch "$releases/download/nightly/NIGHTLY" "$work/NIGHTLY" || fail "could not find the latest nightly at $releases"
            tag="$(tr -d ' \r\n' < "$work/NIGHTLY")"
            case "$tag" in
                nightly-[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]) ;;
                *) fail "the latest nightly is named \`$tag\`, which is not a nightly release" ;;
            esac
            base="$releases/download/$tag"
            ;;
        stable) base="$releases/latest/download" ;;
        *) fail "EBE_CHANNEL is \`nightly\` or \`stable\`, not \`$channel\`" ;;
    esac
fi

say "downloading $archive from $base"
fetch "$base/$archive" "$work/$archive" || fail "could not download $base/$archive"
fetch "$base/SHA256SUMS" "$work/SHA256SUMS" || fail "could not download $base/SHA256SUMS"

want="$(grep " $archive\$" "$work/SHA256SUMS" | cut -d ' ' -f 1)"
[ -n "$want" ] || fail "SHA256SUMS has no line for $archive"
got="$(digest "$work/$archive")"
[ "$want" = "$got" ] || fail "the checksum of $archive is $got, where SHA256SUMS says $want"

tar -xzf "$work/$archive" -C "$work"
new="$work/ebe-$target"
[ -x "$new/bin/ebe" ] && [ -d "$new/vendor" ] && [ -f "$new/toolchain.json" ] || fail "$archive does not hold an Ebe toolchain"
"$new/bin/ebe" --version > /dev/null 2>&1 || fail "the downloaded ebe does not run on this machine"

# stop the daemons of every `ebe` build, the one being replaced among them; their projects
# start new ones as needed
"$new/bin/ebe" daemon stop --everywhere > /dev/null 2>&1 || true

# move each part into place by rename: the vendor packages, the licences, the compiler, and
# toolchain.json last, which marks the install as complete
for part in vendor LICENSES; do
    if [ -e "$home/$part" ]; then
        mv "$home/$part" "$work/old-$part"
    fi
    mv "$new/$part" "$home/$part"
done
mkdir -p "$home/bin"
mv -f "$new/bin/ebe" "$home/bin/ebe"
for file in README.md CHANGELOG.md toolchain.json; do
    mv -f "$new/$file" "$home/$file"
done

say "installed $("$home/bin/ebe" --version) in $home"
case ":$PATH:" in
    *":$home/bin:"*) ;;
    *) say "add $home/bin to your PATH, for example: echo 'export PATH=\"$home/bin:\$PATH\"' >> ~/.profile" ;;
esac
if ! command -v cc > /dev/null 2>&1; then
    say "Ebe links programs with \`cc\`, which was not found: install a C toolchain"
fi
