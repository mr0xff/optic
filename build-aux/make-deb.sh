#!/bin/sh
# Gera o pacote Debian a partir do último commit:
#   meson dist (com as crates em rust/vendor) → optic_X.orig.tar.xz
#   → dpkg-buildpackage (fonte + binário) → lintian.
# Uso: build-aux/make-deb.sh [pasta de saída, por omissão _deb]
set -eu
src=$(cd "$(dirname "$0")/.." && pwd)
out=$(realpath -m "${1:-$src/_deb}")
version=$(dpkg-parsechangelog -l "$src/debian/changelog" -S Version)
upstream=${version%-*}

rm -rf "$out"
mkdir -p "$out"
meson setup "$out/dist-build" "$src" -Dimpl=rust > /dev/null
meson dist -C "$out/dist-build" --no-tests --formats xztar
cp "$out/dist-build/meson-dist/optic-$upstream.tar.xz" "$out/optic_$upstream.orig.tar.xz"
tar -C "$out" -xf "$out/optic_$upstream.orig.tar.xz"
git -C "$src" archive HEAD debian | tar -x -C "$out/optic-$upstream"

cd "$out/optic-$upstream"
dpkg-buildpackage -us -uc ${DPKG_BUILDPACKAGE_OPTS:-}
cd "$out"
lintian --fail-on error --info "optic_${version}_$(dpkg --print-architecture).changes"
ls -l "$out"/*.deb
