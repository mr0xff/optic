#!/bin/sh
# Regenera as capturas de data/screenshots/ usadas no README e na metainfo:
# gera imagens de demonstração e fotografa a janela com rust/examples/harness.rs.
# Uso: build-aux/capturas.sh   (depois de `meson install -C build`, com o prefixo em _install)
set -eu
top=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export OPTIC_PKGDATADIR="${OPTIC_PKGDATADIR:-$top/_install/share/optic}"
mkdir "$tmp/img"
python3 -I "$top/build-aux/capturas-imagens.py" "$tmp/img"
cd "$top/rust"
cargo build --release --example harness
harness="$top/rust/target/release/examples/harness"

"$harness" "$tmp/a" "$tmp/img/01-cardapio.jpg" \
    "resize:1200x800;wait;wait;shot;text-mode;ocr;drag:8:29;wait;shot"
"$harness" "$tmp/b" "$tmp/img/02-por-do-sol.jpg" \
    "resize:1200x800;wait;wait;editor;wait;straighten:4;aspect:16:9;wait;shot"

out="$top/data/screenshots"
cp "$tmp/a/00.png" "$out/visualizador.png"
cp "$tmp/a/01.png" "$out/modo-texto.png"
cp "$tmp/b/00.png" "$out/editor.png"
echo "Capturas atualizadas em $out"
