#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""16/32px 可辨识性证明：真实渲染小尺寸后最近邻放大，供肉眼核查（不参与交付）。"""
import os, sys
from PIL import Image, ImageDraw, ImageFont
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import render_logo as R

OUT = os.path.dirname(os.path.abspath(__file__))
DIRS = [("A", "01-refined-glass", "A_dark", "A_light"),
        ("B", "02-monogram-app", "B_dark", "B_light"),
        ("C", "03-liquid-symbol", "C_dark", "C_light")]
SS = 4
f_lab = ImageFont.truetype(r"C:\Windows\Fonts\consola.ttf", 13)


def tile(size, bg, key, pal, pad=0.0):
    S = size * SS
    img = Image.new("RGB", (S, S), bg)
    dr = ImageDraw.Draw(img)
    inner = S * (1 - 2 * pad)
    off = (S - inner) / 2
    R.draw_mark(dr, key, off, off, inner / 1024.0, pal)
    return img.resize((size, size), Image.LANCZOS)


def zoom(img, f):
    return img.resize((img.width * f, img.height * f), Image.NEAREST)


sheet = Image.new("RGB", (1240, 520), "#F6EFE0")
dr = ImageDraw.Draw(sheet)

x = 30
for key, slug, dark, light in DIRS:
    y = 40
    for size, factor in [(16, 10), (32, 5)]:
        pad = 0.10 if key != "B" else 0.0
        t = tile(size, "#0A0A0A", key, dark, pad=pad)
        z = zoom(t, factor)
        sheet.paste(z, (x, y))
        dr.text((x + z.width + 12, y + 6), f"{size}px dark", font=f_lab, fill="#3A434E")
        t2 = tile(size, "#FCF0D8", key, light, pad=pad)
        z2 = zoom(t2, factor)
        sheet.paste(z2, (x, y + 190))
        dr.text((x + z2.width + 12, y + 196), f"{size}px light", font=f_lab, fill="#3A434E")
        y += 190
    dr.text((x, 8), slug, font=f_lab, fill="#0F4C81")
    x += 400

sheet.save(os.path.join(OUT, "size-proof.png"))
print("wrote", os.path.join(OUT, "size-proof.png"), sheet.size)
