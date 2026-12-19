"""Gera as imagens de demonstração das capturas do README (ver build-aux/capturas.sh).

Uso: python3 build-aux/capturas-imagens.py <pasta>
Requer python3-cairo e gir1.2-gdkpixbuf-2.0.
"""
import math
import os
import random
import sys

import cairo
import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf  # noqa: E402

OUT = sys.argv[1]
random.seed(7)


def save_jpg(surface, path):
    surface.flush()
    tmp = path + ".png"
    surface.write_to_png(tmp)
    pb = GdkPixbuf.Pixbuf.new_from_file(tmp)
    pb.savev(path, "jpeg", ["quality"], ["92"])
    os.remove(tmp)


def wood(cr, w, h):
    g = cairo.LinearGradient(0, 0, w, h)
    g.add_color_stop_rgb(0, 0.36, 0.22, 0.13)
    g.add_color_stop_rgb(1, 0.24, 0.14, 0.08)
    cr.set_source(g)
    cr.paint()
    for _ in range(260):
        y = random.uniform(-50, h + 50)
        cr.set_line_width(random.uniform(1, 6))
        a = random.uniform(0.03, 0.10)
        cr.set_source_rgba(0.12, 0.06, 0.02, a) if random.random() < 0.6 else cr.set_source_rgba(0.55, 0.36, 0.2, a)
        cr.move_to(0, y)
        amp, ph = random.uniform(3, 18), random.uniform(0, 6)
        for x in range(0, w + 40, 40):
            cr.line_to(x, y + amp * math.sin(x / 300 + ph))
        cr.stroke()
    # vinheta
    v = cairo.RadialGradient(w / 2, h / 2, min(w, h) * 0.3, w / 2, h / 2, max(w, h) * 0.75)
    v.add_color_stop_rgba(0, 0, 0, 0, 0)
    v.add_color_stop_rgba(1, 0, 0, 0, 0.45)
    cr.set_source(v)
    cr.paint()


def shadow(cr, x, y, w, h, r=40, a=0.5):
    for i in range(r, 0, -2):
        cr.set_source_rgba(0, 0, 0, a * 0.04)
        cr.rectangle(x - i + 18, y - i + 26, w + 2 * i, h + 2 * i)
        cr.fill()


def text(cr, s, x, y, size, family="DejaVu Serif", bold=False, italic=False, rgb=(0.15, 0.12, 0.1), align="left"):
    cr.select_font_face(family, cairo.FONT_SLANT_ITALIC if italic else cairo.FONT_SLANT_NORMAL,
                        cairo.FONT_WEIGHT_BOLD if bold else cairo.FONT_WEIGHT_NORMAL)
    cr.set_font_size(size)
    ext = cr.text_extents(s)
    if align == "right":
        x -= ext.x_advance
    elif align == "center":
        x -= ext.x_advance / 2
    cr.set_source_rgb(*rgb)
    cr.move_to(x, y)
    cr.show_text(s)
    return ext.x_advance


def menu(path):
    W, H = 3000, 2000
    s = cairo.ImageSurface(cairo.FORMAT_RGB24, W, H)
    cr = cairo.Context(s)
    wood(cr, W, H)
    # chávena
    cx, cy = 2520, 430
    for i in range(30, 0, -3):
        cr.set_source_rgba(0, 0, 0, 0.05)
        cr.arc(cx + 25, cy + 35, 300 + i, 0, 2 * math.pi)
        cr.fill()
    cr.set_source_rgb(0.95, 0.94, 0.91)
    cr.arc(cx, cy, 300, 0, 2 * math.pi)
    cr.fill()
    cr.set_source_rgb(0.88, 0.86, 0.82)
    cr.arc(cx, cy, 200, 0, 2 * math.pi)
    cr.fill()
    g = cairo.RadialGradient(cx - 40, cy - 40, 20, cx, cy, 170)
    g.add_color_stop_rgb(0, 0.62, 0.42, 0.25)
    g.add_color_stop_rgb(1, 0.30, 0.17, 0.08)
    cr.set_source(g)
    cr.arc(cx, cy, 170, 0, 2 * math.pi)
    cr.fill()
    # folha do menu
    px, py, pw, ph = 620, 170, 1450, 1680
    shadow(cr, px, py, pw, ph)
    pg = cairo.LinearGradient(px, py, px + pw, py + ph)
    pg.add_color_stop_rgb(0, 0.98, 0.96, 0.91)
    pg.add_color_stop_rgb(1, 0.92, 0.89, 0.82)
    cr.set_source(pg)
    cr.rectangle(px, py, pw, ph)
    cr.fill()
    ink = (0.17, 0.13, 0.10)
    accent = (0.55, 0.20, 0.12)
    text(cr, "Café Aurora", px + pw / 2, py + 200, 130, bold=True, rgb=accent, align="center")
    text(cr, "Rua das Flores, 27 · Porto", px + pw / 2, py + 285, 46, italic=True, rgb=ink, align="center")
    cr.set_source_rgb(*accent)
    cr.set_line_width(4)
    cr.move_to(px + 200, py + 345)
    cr.line_to(px + pw - 200, py + 345)
    cr.stroke()
    y = py + 470
    sections = [
        ("Pequeno-almoço", [("Galão e torrada", "3,20 €"), ("Croissant com fiambre", "2,90 €"),
                            ("Pastel de nata", "1,30 €"), ("Sumo de laranja natural", "2,50 €")]),
        ("Almoço", [("Sopa do dia", "2,40 €"), ("Bifana no pão", "4,50 €"),
                    ("Tosta mista", "3,80 €"), ("Salada de grão com atum", "6,90 €")]),
    ]
    for title, items in sections:
        text(cr, title, px + 160, y, 70, bold=True, rgb=accent)
        y += 105
        for name, price in items:
            adv = text(cr, name, px + 160, y, 56, rgb=ink)
            text(cr, price, px + 160 + adv + 40, y, 56, bold=True, rgb=accent)
            y += 88
        y += 60
    text(cr, "Aberto todos os dias das 8h às 19h", px + pw / 2, py + ph - 90, 44, italic=True, rgb=ink, align="center")
    # luz quente
    lg = cairo.LinearGradient(0, 0, W, H)
    lg.add_color_stop_rgba(0, 1, 0.85, 0.6, 0.10)
    lg.add_color_stop_rgba(1, 0, 0, 0, 0.10)
    cr.set_source(lg)
    cr.paint()
    save_jpg(s, path)


def landscape(path, tilt_deg=-4.0):
    W, H = 4000, 3000
    s = cairo.ImageSurface(cairo.FORMAT_RGB24, W, H)
    cr = cairo.Context(s)
    cr.translate(W / 2, H / 2)
    cr.rotate(math.radians(tilt_deg))
    cr.scale(1.15, 1.15)
    cr.translate(-W / 2, -H / 2)
    horizon = H * 0.58
    sky = cairo.LinearGradient(0, 0, 0, horizon)
    sky.add_color_stop_rgb(0, 0.16, 0.20, 0.42)
    sky.add_color_stop_rgb(0.55, 0.85, 0.45, 0.42)
    sky.add_color_stop_rgb(1, 0.99, 0.75, 0.45)
    cr.set_source(sky)
    cr.rectangle(-W, -H, 3 * W, horizon + H)
    cr.fill()
    sun = cairo.RadialGradient(W * 0.62, horizon - 120, 10, W * 0.62, horizon - 120, 700)
    sun.add_color_stop_rgba(0, 1, 0.95, 0.8, 1)
    sun.add_color_stop_rgba(0.25, 1, 0.85, 0.55, 0.8)
    sun.add_color_stop_rgba(1, 1, 0.7, 0.4, 0)
    cr.set_source(sun)
    cr.rectangle(-W, -H, 3 * W, horizon + H)
    cr.fill()
    layers = [((0.36, 0.25, 0.38), 520, 0.0011), ((0.24, 0.16, 0.28), 380, 0.0017), ((0.13, 0.09, 0.17), 230, 0.0025)]
    for k, (rgb, amp, f) in enumerate(layers):
        cr.set_source_rgb(*rgb)
        cr.move_to(-W, horizon)
        ph = random.uniform(0, 6)
        for x in range(-W, 2 * W, 20):
            yy = horizon - amp * (0.55 + 0.45 * math.sin(x * f + ph)) * (0.7 + 0.3 * math.sin(x * f * 3.1 + ph))
            cr.line_to(x, yy + k * 60)
        cr.line_to(2 * W, horizon)
        cr.close_path()
        cr.fill()
    water = cairo.LinearGradient(0, horizon, 0, 2 * H)
    water.add_color_stop_rgb(0, 0.80, 0.55, 0.45)
    water.add_color_stop_rgb(0.3, 0.25, 0.22, 0.38)
    water.add_color_stop_rgb(1, 0.08, 0.08, 0.16)
    cr.set_source(water)
    cr.rectangle(-W, horizon, 3 * W, 2 * H)
    cr.fill()
    for _ in range(140):
        y = random.uniform(horizon + 10, horizon + 900)
        x = W * 0.62 + random.gauss(0, 120 + (y - horizon) * 0.4)
        ln = random.uniform(40, 260)
        cr.set_source_rgba(1, 0.85, 0.6, random.uniform(0.15, 0.5) * (1 - (y - horizon) / 1000))
        cr.set_line_width(random.uniform(3, 8))
        cr.move_to(x - ln / 2, y)
        cr.line_to(x + ln / 2, y)
        cr.stroke()
    save_jpg(s, path)


def poster(path):
    W, H = 2000, 2800
    s = cairo.ImageSurface(cairo.FORMAT_RGB24, W, H)
    cr = cairo.Context(s)
    cr.set_source_rgb(0.95, 0.93, 0.88)
    cr.paint()
    cr.set_source_rgb(0.12, 0.35, 0.55)
    cr.rectangle(0, 0, W, 1300)
    cr.fill()
    for i in range(9):
        cr.set_source_rgba(1, 0.78, 0.25, 0.9 - i * 0.08)
        cr.arc(W * 0.7, 700, 520 - i * 55, 0, 2 * math.pi)
        cr.set_line_width(18)
        cr.stroke()
    text(cr, "FESTIVAL", 160, 1600, 230, family="DejaVu Sans", bold=True, rgb=(0.12, 0.35, 0.55))
    text(cr, "DE JAZZ", 160, 1830, 230, family="DejaVu Sans", bold=True, rgb=(0.85, 0.35, 0.2))
    text(cr, "12 a 15 de março · Jardim do Morro", 160, 2050, 72, family="DejaVu Sans", rgb=(0.15, 0.15, 0.15))
    text(cr, "Entrada livre", 160, 2200, 72, family="DejaVu Sans", bold=True, rgb=(0.15, 0.15, 0.15))
    save_jpg(s, path)


menu(f"{OUT}/01-cardapio.jpg")
landscape(f"{OUT}/02-por-do-sol.jpg")
poster(f"{OUT}/03-cartaz.jpg")
