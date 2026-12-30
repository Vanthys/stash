#!/usr/bin/env bash
# build.sh <stash-<version>-<build>-linux-x64.tar.gz> <out>
# Builds the pacman package from an official Linux build. With
# PACMAN_SIGNING_KEY, an armored private key without a passphrase, also signs it and
# writes the repository database: <out> is then what pacman downloads from.
set -euo pipefail

tarball=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
here=$(dirname "$(realpath "$0")")

[[ $(basename "$tarball") =~ ^stash-([0-9.]+)-([0-9]+)-linux-x64\.tar\.gz$ ]] || {
  echo "not a Linux build: $tarball" >&2
  exit 1
}
version=${BASH_REMATCH[1]} build=${BASH_REMATCH[2]}

work=$(mktemp -d)
trap 'GNUPGHOME="$work/gnupg" gpgconf --kill all 2>/dev/null || true; rm -rf "$work"' EXIT
cp "$tarball" "$here/../com.vanthys.stash.desktop" "$work"
sums=$(cd "$work" && sha256sum "$(basename "$tarball")" com.vanthys.stash.desktop | awk '{printf "%s\x27%s\x27", sep, $1; sep=" "}')
sed -e "s/^pkgver=.*/pkgver=$version/" -e "s/^_build=.*/_build=$build/" \
  -e "s/^sha256sums=.*/sha256sums=($sums)/" "$here/PKGBUILD" > "$work/PKGBUILD"

# makepkg refuses to run as root, which CI containers do. Nothing is
# compiled, so the dependencies needn't be installed.
makepkg=(env HOME="$work" PKGDEST="$work" PKGEXT=.pkg.tar.zst makepkg --nodeps --noconfirm)
if [ "$EUID" = 0 ]; then
  chown -R nobody "$work"
  makepkg=(runuser -u nobody -- "${makepkg[@]}")
fi
(cd "$work" && "${makepkg[@]}")
package=$(basename "$work"/*.pkg.tar.zst)
cp "$work/$package" "$work/PKGBUILD" "$out"

[ -n "${PACMAN_SIGNING_KEY:-}" ] || exit 0
export GNUPGHOME="$work/gnupg"
install -d -m 700 "$GNUPGHOME"
gpg --batch --quiet --import <<< "$PACMAN_SIGNING_KEY"
cd "$out"
gpg --batch --yes --detach-sign "$package"
repo-add --sign stash.db.tar.gz "$package"
# Release assets can't be links.
for name in stash.db stash.files; do
  for suffix in "" .sig; do
    rm -f "$name$suffix"
    mv "$name.tar.gz$suffix" "$name$suffix"
  done
done
rm -f ./*.old ./*.old.sig PKGBUILD
