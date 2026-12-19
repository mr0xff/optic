#!/usr/bin/env python3
"""Gera as fixtures de OCR (imagem + .json com as palavras esperadas).

Só precisa de python3-cairo e de GdkPixbuf (para gravar JPEG com EXIF).
As imagens geradas ficam no repositório, para que os testes Python e Rust
usem exatamente os mesmos ficheiros: só é preciso voltar a correr isto se
o texto ou o formato das fixtures mudar.

    python3 tests/fixtures/generate.py
"""

import json
import math
import struct
from pathlib import Path

import cairo
import gi

gi.require_version('GdkPixbuf', '2.0')
from gi.repository import GdkPixbuf  # noqa: E402

HERE = Path(__file__).parent
FONT = 'DejaVu Serif'

PAGE_BLOCKS = [
    ('Relatório de Ensaio', 64, cairo.FONT_WEIGHT_BOLD),
    ('O Optic é um visualizador de imagens para o ambiente GNOME que permite selecionar '
     'e copiar o texto contido nas fotografias. A primeira versão usa o motor Tesseract, '
     'que devolve uma caixa por palavra com a respetiva linha e bloco.', 46, cairo.FONT_WEIGHT_NORMAL),
    ('Este parágrafo verifica a ordem de leitura: as palavras têm de surgir pela ordem '
     'em que são lidas, linha a linha, para que a seleção e a cópia funcionem como '
     'num documento de texto normal.', 46, cairo.FONT_WEIGHT_NORMAL),
    ('Total a pagar: 1234,56 euros até 31 de janeiro de 2027.', 46, cairo.FONT_WEIGHT_NORMAL),
]

SIGN_LINES = ['SAÍDA DE EMERGÊNCIA', 'Mantenha esta porta', 'sempre desimpedida']
TILTED_LINES = ['Texto ligeiramente inclinado', 'para testar o alinhamento', 'das caixas de cada palavra']


def wrap(cr: cairo.Context, text: str, width: float) -> list[str]:
    lines, current = [], ''
    for word in text.split():
        candidate = f'{current} {word}'.strip()
        if current and cr.text_extents(candidate).x_advance > width:
            lines.append(current)
            current = word
        else:
            current = candidate
    if current:
        lines.append(current)
    return lines


def draw_lines(cr, lines, x, y, size, weight=cairo.FONT_WEIGHT_NORMAL, spacing=1.45):
    cr.select_font_face(FONT, cairo.FONT_SLANT_NORMAL, weight)
    cr.set_font_size(size)
    for line in lines:
        y += size
        cr.move_to(x, y)
        cr.show_text(line)
        y += size * (spacing - 1)
    return y


def a4_page() -> tuple[cairo.ImageSurface, list[str]]:
    """Página A4 a 300 dpi (2480×3508), texto a ~11 pt."""
    w, h, margin = 2480, 3508, 236
    surf = cairo.ImageSurface(cairo.FORMAT_RGB24, w, h)
    cr = cairo.Context(surf)
    cr.set_source_rgb(1, 1, 1)
    cr.paint()
    cr.set_source_rgb(0.05, 0.05, 0.05)
    y, words = margin, []
    for text, size, weight in PAGE_BLOCKS:
        cr.select_font_face(FONT, cairo.FONT_SLANT_NORMAL, weight)
        cr.set_font_size(size)
        y = draw_lines(cr, wrap(cr, text, w - 2 * margin), margin, y, size, weight) + size
        words += text.split()
    return surf, words


def sign_photo() -> tuple[cairo.ImageSurface, list[str]]:
    """'Foto' de um aviso (1600×1200), fundo com gradiente."""
    w, h = 1600, 1200
    surf = cairo.ImageSurface(cairo.FORMAT_RGB24, w, h)
    cr = cairo.Context(surf)
    grad = cairo.LinearGradient(0, 0, w, h)
    grad.add_color_stop_rgb(0, 0.93, 0.93, 0.88)
    grad.add_color_stop_rgb(1, 0.78, 0.80, 0.74)
    cr.set_source(grad)
    cr.paint()
    cr.set_source_rgb(0.05, 0.35, 0.15)
    cr.rectangle(120, 200, w - 240, 220)
    cr.fill()
    cr.set_source_rgb(1, 1, 1)
    draw_lines(cr, SIGN_LINES[:1], 170, 250, 84, cairo.FONT_WEIGHT_BOLD)
    cr.set_source_rgb(0.1, 0.1, 0.1)
    draw_lines(cr, SIGN_LINES[1:], 170, 560, 96)
    return surf, ' '.join(SIGN_LINES).split()


def tilted() -> tuple[cairo.ImageSurface, list[str]]:
    """Texto rodado 4° (1800×1000)."""
    w, h = 1800, 1000
    surf = cairo.ImageSurface(cairo.FORMAT_RGB24, w, h)
    cr = cairo.Context(surf)
    cr.set_source_rgb(1, 1, 1)
    cr.paint()
    cr.translate(w / 2, h / 2)
    cr.rotate(math.radians(-4))
    cr.translate(-w / 2, -h / 2)
    cr.set_source_rgb(0, 0, 0)
    draw_lines(cr, TILTED_LINES, 150, 250, 80)
    return surf, ' '.join(TILTED_LINES).split()


def to_pixbuf(surf: cairo.ImageSurface) -> GdkPixbuf.Pixbuf:
    tmp = HERE / '.tmp.png'
    surf.write_to_png(str(tmp))
    try:
        return GdkPixbuf.Pixbuf.new_from_file(str(tmp))
    finally:
        tmp.unlink()


def exif_app1(orientation: int) -> bytes:
    tiff = b'II*\x00' + struct.pack('<IH', 8, 1)
    tiff += struct.pack('<HHIHH', 0x0112, 3, 1, orientation, 0) + struct.pack('<I', 0)
    payload = b'Exif\x00\x00' + tiff
    return b'\xff\xe1' + struct.pack('>H', len(payload) + 2) + payload


def write_case(name: str, image_name: str, words: list[str], **extra) -> None:
    spec = {'image': image_name, 'languages': 'por+eng', 'words': words, 'min_ratio': 0.9, **extra}
    (HERE / f'{name}.json').write_text(json.dumps(spec, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')


def main() -> None:
    page, words = a4_page()
    page.write_to_png(str(HERE / 'pagina-a4.png'))
    write_case('pagina-a4', 'pagina-a4.png', words, max_seconds=3.0)

    # Foto gravada "deitada" com EXIF 6: o visualizador e o OCR têm de a pôr direita.
    sign, words = sign_photo()
    stored = to_pixbuf(sign).rotate_simple(GdkPixbuf.PixbufRotation.COUNTERCLOCKWISE)
    ok, data = stored.save_to_bufferv('jpeg', ['quality'], ['92'])
    data = bytes(data)
    (HERE / 'aviso-exif6.jpg').write_bytes(data[:2] + exif_app1(6) + data[2:])
    write_case('aviso-exif6', 'aviso-exif6.jpg', words, oriented_size=[1600, 1200])

    surf, words = tilted()
    surf.write_to_png(str(HERE / 'inclinado.png'))
    write_case('inclinado', 'inclinado.png', words, min_ratio=0.8)
    print('fixtures geradas em', HERE)


if __name__ == '__main__':
    main()
