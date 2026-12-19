#!/usr/bin/env python3
"""Gera as fixtures de OCR (imagem + .json com as palavras esperadas).

Só precisa de python3-cairo e de GdkPixbuf (para gravar JPEG com EXIF).
As imagens geradas ficam no repositório (usadas por rust/tests/fixtures.rs):
só é preciso voltar a correr isto se o texto ou o formato das fixtures mudar.

    python3 tests/fixtures/generate.py            # todas
    python3 tests/fixtures/generate.py menu-precos  # só as indicadas
"""

import json
import math
import random
import struct
import sys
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
# Dados inventados: o cartão imita só o aspeto de um documento (texto pequeno sobre um padrão).
CARD_LINES = [
    ('1.', 'MARQUES', True), ('2.', 'SRA ANA RITA', True), ('3.', '12.03.1990 LISBOA', False),
    ('4a.', '05.06.2023  4c. IMT', False), ('4b.', '05.06.2038', False), ('5.', 'MARQU900312AR7XK 11', False),
    ('8.', 'RUA DAS FLORES 27, PORTO,', False), ('', '4050 265', False), ('9.', 'AM/B/BE', True),
]
CARD_ROWS = [115, 147, 213, 245, 277, 309, 437, 467, 533]
# Menu de cafetaria: prato à esquerda, preço alinhado à direita, longe do prato.
MENU_LINES = [
    ('Galão e torrada', '3,20 €'), ('Café expresso', '0,80 €'), ('Meia de leite', '1,40 €'),
    ('Tosta mista', '3,50 €'), ('Sumo de laranja natural', '2,90 €'), ('Pastel de nata', '1,30 €'),
    ('Croissant com fiambre', '2,60 €'), ('Água das Pedras', '1,50 €'),
]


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


def card_photo(dark: bool = False) -> tuple[GdkPixbuf.Pixbuf, list[str]]:
    """Foto de telemóvel (1500×2000) de um cartão com padrão de segurança colorido.

    - dark=False: cartão claro, texto pequeno pouco contrastado, desfocado
      (desenhado a 1/3 e ampliado).
    - dark=True: cartão nítido mas bem mais escuro do que a mesa: um limiar global
      para a foto inteira cai entre os dois e o cartão fica todo preto.
    """
    w, h, k = 1500, 2000, (1 / 2 if dark else 1 / 3)
    surf = cairo.ImageSurface(cairo.FORMAT_RGB24, round(w * k), round(h * k))
    cr = cairo.Context(surf)
    cr.scale(k, k)
    table = cairo.LinearGradient(0, 0, w, h)
    table.add_color_stop_rgb(0, 0.90, 0.90, 0.89)
    table.add_color_stop_rgb(1, 0.84, 0.84, 0.83)
    cr.set_source(table)
    cr.paint()
    shadow = cairo.RadialGradient(0, h * 0.85, 50, 0, h * 0.85, 900)
    shadow.add_color_stop_rgba(0, 0, 0, 0, 0.25)
    shadow.add_color_stop_rgba(1, 0, 0, 0, 0)
    cr.set_source(shadow)
    cr.paint()

    cx, cy, cw, ch, r = 315, 770, 920, 580, 22
    cr.new_sub_path()
    cr.arc(cx + cw - r, cy + r, r, -math.pi / 2, 0)
    cr.arc(cx + cw - r, cy + ch - r, r, 0, math.pi / 2)
    cr.arc(cx + r, cy + ch - r, r, math.pi / 2, math.pi)
    cr.arc(cx + r, cy + r, r, math.pi, 3 * math.pi / 2)
    cr.close_path()
    card = cairo.LinearGradient(cx, cy, cx + cw, cy + ch)
    tint = 0.62 if dark else 1.0
    card.add_color_stop_rgb(0, 0.78 * tint, 0.84 * tint, 0.95 * tint)
    card.add_color_stop_rgb(0.5, 0.92 * tint, 0.82 * tint, 0.90 * tint)
    card.add_color_stop_rgb(1, 0.90 * tint, 0.80 * tint, 0.88 * tint)
    cr.set_source(card)
    cr.fill_preserve()
    cr.save()
    cr.clip()
    cr.set_line_width(0.8)
    cr.set_source_rgba(0.55, 0.40, 0.75, 0.55)
    for i in range(140):
        y0 = cy + i * 5
        cr.move_to(cx, y0)
        for x in range(0, cw + 10, 10):
            cr.line_to(cx + x, y0 + 6 * math.sin(x / 37 + i / 5))
        cr.stroke()
    cr.set_source_rgba(0.85, 0.40, 0.55, 0.5)
    for radius in range(60, 700, 9):
        cr.arc(cx + cw * 0.95, cy + ch * 0.6, radius, 0, 2 * math.pi)
        cr.stroke()
    cr.select_font_face('DejaVu Sans', cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
    cr.set_font_size(26)
    cr.set_source_rgba(0.8, 0.4, 0.5, 0.18)
    cr.translate(cx + 620, cy + 420)
    cr.rotate(-0.5)
    for i in range(8):
        cr.move_to(-200, i * 30)
        cr.show_text('CARTAOCARTAOCARTAOCARTAO')
    cr.restore()
    cr.set_source_rgb(0.35, 0.35, 0.37)
    cr.rectangle(cx + 55, cy + 150, 200, 235)
    cr.fill()

    cr.set_source_rgb(0.08, 0.20, 0.55)
    cr.select_font_face('DejaVu Sans', cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
    cr.set_font_size(62)
    cr.move_to(cx + 70, cy + 78)
    cr.show_text('PT')
    cr.set_font_size(30)
    cr.move_to(cx + 200, cy + 52)
    cr.show_text('CARTA DE CONDUÇÃO')
    words = ['PT', 'CARTA', 'DE', 'CONDUÇÃO']
    for (num, text, bold), y in zip(CARD_LINES, CARD_ROWS):
        cr.set_source_rgb(0.25, 0.22, 0.25)
        cr.select_font_face('DejaVu Sans', cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_NORMAL)
        cr.set_font_size(17)
        cr.move_to(cx + 285, cy + y)
        cr.show_text(num)
        cr.set_source_rgb(*((0.05, 0.04, 0.06) if dark else (0.28, 0.25, 0.30)))
        cr.select_font_face('DejaVu Sans', cairo.FONT_SLANT_NORMAL,
                            cairo.FONT_WEIGHT_BOLD if bold else cairo.FONT_WEIGHT_NORMAL)
        cr.set_font_size(22)
        cr.move_to(cx + 330, cy + y)
        cr.show_text(text)
        words += ([num] if num else []) + text.split()

    # Ruído de sensor (determinista).
    surf.flush()
    data, stride = surf.get_data(), surf.get_stride()
    rng = random.Random(4)
    sw, sh = surf.get_width(), surf.get_height()
    for _ in range(int(sw * sh * 0.02)):
        i = rng.randrange(sh) * stride + rng.randrange(sw) * 4
        d = rng.randint(-18, 18)
        for c in range(3):
            data[i + c] = max(0, min(255, data[i + c] + d))
    surf.mark_dirty()
    photo = to_pixbuf(surf).scale_simple(w, h, GdkPixbuf.InterpType.BILINEAR)
    return photo, words


def menu_photo() -> tuple[GdkPixbuf.Pixbuf, list[str]]:
    """Foto (3000×2000) de uma folha de menu clara: duas colunas afastadas, com os
    preços alinhados à direita ~800 px depois do prato mais comprido."""
    w, h = 3000, 2000
    surf = cairo.ImageSurface(cairo.FORMAT_RGB24, w, h)
    cr = cairo.Context(surf)
    table = cairo.LinearGradient(0, 0, w, h)
    table.add_color_stop_rgb(0, 0.42, 0.36, 0.30)
    table.add_color_stop_rgb(1, 0.33, 0.28, 0.23)
    cr.set_source(table)
    cr.paint()
    sheet = cairo.LinearGradient(0, 0, w, 0)
    sheet.add_color_stop_rgb(0, 0.97, 0.96, 0.92)
    sheet.add_color_stop_rgb(1, 0.90, 0.89, 0.85)
    cr.set_source(sheet)
    cr.rectangle(420, 250, 2160, 1500)
    cr.fill()
    cr.set_source_rgb(0.12, 0.10, 0.09)
    cr.select_font_face(FONT, cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_NORMAL)
    cr.set_font_size(56)
    left = 620
    widest = max(cr.text_extents(dish).x_advance for dish, _ in MENU_LINES)
    right = left + widest + 800 + max(cr.text_extents(price).x_advance for _, price in MENU_LINES)
    words = []
    for i, (dish, price) in enumerate(MENU_LINES):
        y = 470 + i * 150
        cr.move_to(left, y)
        cr.show_text(dish)
        cr.move_to(right - cr.text_extents(price).x_advance, y)
        cr.show_text(price)
        words += dish.split() + price.split()

    # Ruído de sensor (determinista).
    surf.flush()
    data, stride = surf.get_data(), surf.get_stride()
    rng = random.Random(8)
    for _ in range(int(w * h * 0.01)):
        i = rng.randrange(h) * stride + rng.randrange(w) * 4
        d = rng.randint(-14, 14)
        for c in range(3):
            data[i + c] = max(0, min(255, data[i + c] + d))
    surf.mark_dirty()
    return to_pixbuf(surf), words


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


def menu() -> None:
    photo, words = menu_photo()
    photo.savev(str(HERE / 'menu-precos.jpg'), 'jpeg', ['quality'], ['88'])
    prices = [price.split()[0] for _, price in MENU_LINES]
    write_case('menu-precos', 'menu-precos.jpg', words, required=prices)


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

    # Cartão numa foto: texto pequeno sobre um padrão colorido, desfocado e comprimido.
    photo, words = card_photo()
    photo.savev(str(HERE / 'cartao-foto.jpg'), 'jpeg', ['quality'], ['50'])
    write_case('cartao-foto', 'cartao-foto.jpg', words, min_ratio=0.6)

    # Cartão escuro sobre uma mesa clara: precisa do limiar adaptativo.
    photo, words = card_photo(dark=True)
    photo.savev(str(HERE / 'cartao-mesa.jpg'), 'jpeg', ['quality'], ['85'])
    write_case('cartao-mesa', 'cartao-mesa.jpg', words, min_ratio=0.8)

    menu()
    print('fixtures geradas em', HERE)


if __name__ == '__main__':
    only = {'menu-precos': menu}
    if sys.argv[1:]:
        for name in sys.argv[1:]:
            only[name]()
        print('geradas:', ' '.join(sys.argv[1:]))
    else:
        main()
