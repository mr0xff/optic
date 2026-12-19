#!/bin/sh
# Script de `meson dist`: copia as crates para rust/vendor no tarball, para que o
# pacote Debian (e qualquer build sem rede) compile só com o que vem no tarball.
set -eu
root="${MESON_DIST_ROOT:?corre só a partir de meson dist}"
cd "$root/rust"
cargo vendor --locked --versioned-dirs vendor > /dev/null
# O tarball é o do autor: o empacotamento Debian é acrescentado à parte (build-aux/make-deb.sh).
rm -rf "$root/debian"
# Ficheiros que o dpkg-source ou o lintian rejeitam dentro de crates de terceiros.
find vendor -name '*.orig' -delete
