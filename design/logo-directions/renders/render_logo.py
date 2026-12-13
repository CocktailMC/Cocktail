#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
Cocktail Manager · logo direction boards
用 Pillow 以 3x 超采样重绘展示板（矢量几何与 SVG 源文件一致），最后 LANCZOS 降采样。
用法: python render_logo.py <outdir>
"""
import sys, os, math
from PIL import Image, ImageDraw, ImageFont

OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__))
os.makedirs(OUT, exist_ok=True)

# ---------------- tokens ----------------
CREAM      = "#FCF0D8"
CREAM_DEEP = "#F0E4C0"
ICE        = "#B4D8F0"
LIME       = "#6CC054"
LIME_INK   = "#24780C"
VOID       = "#0A0A0A"
NAVY       = "#0F4C81"
MINT       = "#3DCF8E"
PAPER      = "#F6EFE0"
INK        = "#1A222C"
INK_SOFT   = "#3A434E"
MUTED      = "#6B6252"
MUTED_D    = "#8A93A0"
CHROME     = "#1A222C"
LINE       = "#E2D3B0"

FONT_DIR = r"C:\Windows\Fonts"
FD = {
    "cn_b":  os.path.join(FONT_DIR, "msyhbd.ttc"),
    "cn":    os.path.join(FONT_DIR, "msyh.ttc"),
    "en_b":  os.path.join(FONT_DIR, "segoeuib.ttf"),
    "en_sb": os.path.join(FONT_DIR, "seguisb.ttf"),
    "din":   os.path.join(FONT_DIR, "bahnschrift.ttf"),
    "mono":  os.path.join(FONT_DIR, "consola.ttf"),
    "monob": os.path.join(FONT_DIR, "consolab.ttf"),
}
_fcache = {}
def font(kind, size):
    key = (kind, max(1, round(size)))
    if key not in _fcache:
        _fcache[key] = ImageFont.truetype(FD[kind], key[1])
    return _fcache[key]

SS = 3  # board supersample

# ---------------- palettes ----------------
PAL = {
    "A_dark":  dict(structure=ICE,  liquid=CREAM,      lime=LIME, flesh=CREAM_DEEP, flesh_pith=CREAM),
    "A_light": dict(structure=NAVY, liquid=CREAM_DEEP, lime=LIME, flesh=CREAM_DEEP, flesh_pith=CREAM),
    "B_dark":  dict(tile=VOID,      letter=CREAM,      dot=LIME),
    "B_light": dict(tile=CREAM,     letter=NAVY,       dot=LIME),
    "C_dark":  dict(rim=ICE,        liquid=CREAM,      lime=LIME, flesh=CREAM),
    "C_light": dict(rim=NAVY,       liquid=CREAM_DEEP, lime=LIME, flesh=CREAM),
}

# ---------------- mark geometry ----------------
# 所有几何以 1024 网格书写；k = canvas px per 1024 unit；ox/oy = 该 1024 box 的左上角 canvas px
def draw_mark(d, kind, ox, oy, k, pal_name):
    pal = PAL[pal_name]
    P = lambda u, v: (ox + u * k, oy + v * k)
    w = lambda u: max(1, round(u * k))
    if kind == "A":
        d.rounded_rectangle((*P(492, 676), *P(532, 828)), radius=w(20), fill=pal["structure"])
        d.rounded_rectangle((*P(392, 816), *P(632, 856)), radius=w(20), fill=pal["structure"])
        pts = [P(96, 288), P(928, 288), P(512, 704), P(96, 288)]
        d.line(pts, fill=pal["structure"], width=w(52), joint="curve")
        for u, v in [(96, 288), (928, 288)]:
            cx, cy = P(u, v); r = w(26)
            d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=pal["structure"])
        d.polygon([P(160.8, 316), P(863.2, 316), P(512, 664)], fill=pal["liquid"])
        # 青柠轮片：绿皮厚环 + 浅色内瓤 + 奶油色径向分隔线，半圆片切面坐在杯沿上
        cx_, cy_ = 800.0, 262.0
        d.pieslice((*P(cx_ - 116, cy_ - 116), *P(cx_ + 116, cy_ + 116)), 180, 360,
                   fill=pal["lime"])
        d.pieslice((*P(cx_ - 90, cy_ - 90), *P(cx_ + 90, cy_ + 90)), 180, 360,
                   fill=pal["flesh_pith"])
        d.pieslice((*P(cx_ - 80, cy_ - 80), *P(cx_ + 80, cy_ + 80)), 180, 360,
                   fill=pal["flesh"])
        for deg in (-30, -90, -150):
            a = math.radians(deg)
            p1 = P(cx_ + 20 * math.cos(a), cy_ + 20 * math.sin(a))
            p2 = P(cx_ + 80 * math.cos(a), cy_ + 80 * math.sin(a))
            d.line([p1, p2], fill=pal["flesh_pith"], width=w(11))
            for q in (p1, p2):
                r = w(5.5)
                d.ellipse((q[0] - r, q[1] - r, q[0] + r, q[1] + r), fill=pal["flesh_pith"])
    elif kind == "B":
        d.rounded_rectangle((ox, oy, ox + 1024 * k, oy + 1024 * k), radius=w(232), fill=pal["tile"])
        d.arc((*P(258, 258), *P(766, 766)), 45, 315, fill=pal["letter"], width=w(132))
        cx, cy = P(766, 512); r = w(78)
        d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=pal["dot"])
    elif kind == "C":
        # 完整杯沿环
        d.ellipse((*P(116, 116), *P(908, 908)), outline=pal["rim"], width=w(48))
        # 液面圆盘
        cx, cy = P(512, 512); r = w(304)
        d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=pal["liquid"])
        # 青柠楔：切面与杯沿相切，压在环上
        def wedge(radius):
            pts = []
            for deg in range(50, -131, -5):
                a = math.radians(deg)
                pts.append(P(797.0 + radius * math.cos(a), 272.9 + radius * math.sin(a)))
            return pts
        d.polygon(wedge(112), fill=pal["lime"])
        d.polygon(wedge(68), fill=pal["flesh"])
        for deg in (-75, -5):
            a = math.radians(deg)
            p1 = P(797.0, 272.9)
            p2 = P(797.0 + 66 * math.cos(a), 272.9 + 66 * math.sin(a))
            d.line([p1, p2], fill=pal["lime"], width=w(10))
            r = w(5)
            d.ellipse((p2[0] - r, p2[1] - r, p2[0] + r, p2[1] + r), fill=pal["lime"])

# ---------------- board helpers ----------------
W, H = 1600, 1500
img = Image.new("RGB", (W * SS, H * SS), PAPER)
d = ImageDraw.Draw(img)

def rect(x0, y0, x1, y1, fill, radius=0, outline=None, width=0):
    d.rounded_rectangle((x0 * SS, y0 * SS, x1 * SS, y1 * SS),
                        radius=round(radius * SS), fill=fill,
                        outline=outline, width=round(width * SS))

def line(x0, y0, x1, y1, fill, width=1):
    d.line((x0 * SS, y0 * SS, x1 * SS, y1 * SS), fill=fill, width=max(1, round(width * SS)))

def text(x, y, s, kind, size, fill, anchor="lm", tracking=0):
    f = font(kind, size * SS)
    if not tracking:
        d.text((x * SS, y * SS), s, font=f, fill=fill, anchor=anchor)
        return d.textlength(s, font=f) / SS
    total = text_w(s, kind, size, tracking)
    cx = x
    if anchor[0] == "m":
        cx = x - total / 2.0
    elif anchor[0] == "r":
        cx = x - total
    for ch in s:
        d.text((cx * SS, y * SS), ch, font=f, fill=fill, anchor="l" + anchor[1])
        cx += d.textlength(ch, font=f) / SS + tracking
    return total

def text_w(s, kind, size, tracking=0):
    f = font(kind, size * SS)
    return sum(d.textlength(c, font=f) / SS + tracking for c in s) - (tracking if s else 0)

def wrap(s, kind, size, maxw):
    f = font(kind, size * SS)
    lines, cur = [], ""
    for ch in s:
        if ch == "\n":
            lines.append(cur); cur = ""; continue
        if cur and d.textlength(cur + ch, font=f) / SS > maxw:
            if ch in "，。、；：）」』】,.;:)":
                cur += ch; lines.append(cur); cur = ""
            else:
                lines.append(cur); cur = ch
        else:
            cur += ch
    if cur:
        lines.append(cur)
    return lines

DIRS = [
    dict(
        no="01", slug="01-refined-glass", key="A",
        title="精修杯形", en="REFINED GLASS",
        tag="忠于马天尼杯血统，重绘为可缩放的现代几何标记。",
        logic="重画旧杯：45° 杯壁、统一 52 描边、青柠轮片（绿皮/浅瓤/白色分隔线）坐杯沿，补圆角与光学修正。",
        adv="延续现有识别、最稳重；16px 仍是完整杯形，顶栏/文档/商店页都能用。",
        risk="最保守，差异只在工艺精度；对「更产品化」的诉求回应有限。",
        use="主品牌 mark、管理端顶栏、README/发行页；作为过渡最安全。",
        palette=[(CREAM, "酒液奶油"), (ICE, "杯梗冰蓝"), (LIME, "青柠"),
                 (VOID, "虚空底"), (NAVY, "管理端海军")],
        dark=("A_dark", "A_light"),
        note=["16px 仍可辨杯形", "完整杯梗 + 青柠片"],
    ),
    dict(
        no="02", slug="02-monogram-app", key="B",
        title="字母标 C·点", en="MONOGRAM",
        tag="把品牌压成 app icon：C 字＋青柠点，开口角度就是杯口。",
        logic="232 圆角 tile；C 笔画 132，开口 90°（马天尼杯夹角）；青柠点补在环中线上。",
        adv="16px 最稳（字母轮廓优先）；PWA / 商店 / 头像等小尺寸首选，最产品化。",
        risk="弱化「杯子」具象，老用户第一眼可能只读到 C；需要字标补语境。",
        use="app icon、favicon、移动端、PWA 安装、社交头像；与横向字标成对使用。",
        palette=[(VOID, "tile 深底"), (CREAM, "字母 C"), (LIME, "青柠点"),
                 (NAVY, "亮底 C"), (ICE, "辅助")],
        dark=("B_dark", "B_light"),
        note=["16px 仍可辨字母 C", "青柠点保留为点睛"],
    ),
    dict(
        no="03", slug="03-liquid-symbol", key="C",
        title="抽象液态符号", en="LIQUID SYMBOL",
        tag="去掉杯梗与杯脚，只留杯沿、液面与青柠：俯视一杯酒。",
        logic="杯沿环 r372 / 描边 48（完整圆环）；液面圆盘 r304；青柠楔 r112 切面与杯沿相切。",
        adv="最现代、最独特；缩放后是强图形记忆点，不撞「通用酒杯 icon」。",
        risk="识别成本最高，16px 可能先读成圆环/圆点；需要品牌教育。",
        use="官网/发行页 hero、周边、动效；不建议单独承担 16px favicon。",
        palette=[(ICE, "杯沿"), (CREAM, "液面"), (LIME, "青柠楔"),
                 (VOID, "虚空底"), (NAVY, "亮底环")],
        dark=("C_dark", "C_light"),
        note=["16px 只余液面圆盘", "识别成本最高"],
    ),
]

def build_board(dd):
    global d
    img = Image.new("RGB", (W * SS, H * SS), PAPER)
    d = ImageDraw.Draw(img)

    # header
    rect(0, 0, W, 120, VOID)
    rect(64, 40, 68, 92, LIME)
    text(92, 50, "DIRECTION " + dd["no"] + " / 03", "mono", 13, ICE, tracking=1.5)
    text(92, 78, dd["title"], "cn_b", 34, CREAM)
    tw = text_w(dd["title"], "cn_b", 34)
    text(92 + tw + 18, 84, dd["en"], "din", 15, CREAM_DEEP, tracking=3)
    text(W - 64, 52, "COCKTAIL MANAGER · LOGO DIRECTION", "mono", 12, "#7F8B99",
         anchor="rm", tracking=1.2)
    text(W - 64, 76, "2026-12 · 1024 GRID · SVG MASTER", "mono", 12, "#7F8B99",
         anchor="rm", tracking=1)

    # hero dark/light
    rect(0, 120, 800, 560, VOID)
    rect(800, 120, 1600, 560, CREAM)
    k = 300 / 1024.0 * SS
    draw_mark(d, dd["key"], 400 * SS - 150 * SS, 340 * SS - 150 * SS, k, dd["dark"][0])
    draw_mark(d, dd["key"], 1200 * SS - 150 * SS, 340 * SS - 150 * SS, k, dd["dark"][1])
    text(48, 158, "暗底", "cn_b", 15, CREAM)
    text(48, 184, "ON VOID  #0A0A0A", "mono", 11, "#7F8B99", tracking=1)
    text(848, 158, "亮底", "cn_b", 15, NAVY)
    text(848, 184, "ON CREAM  #FCF0D8", "mono", 11, "#8A7B5E", tracking=1)
    text(752, 158, "1024 母版 · 缩至 300", "cn", 10, "#6A7480", anchor="rm")
    text(1552, 158, "1024 母版 · 缩至 300", "cn", 10, "#8A7B5E", anchor="rm")
    text(400, 516, dd["tag"], "cn", 13, "#9AA3AC", anchor="mm")
    text(1200, 516, dd["tag"], "cn", 13, "#8A7B5E", anchor="mm")

    # size ladder
    rect(0, 560, W, 800, VOID)
    text(64, 600, "尺寸阶梯", "cn_b", 19, CREAM)
    text(64, 626, "SIZE LADDER", "mono", 11, "#7F8B99", tracking=1.5)
    text(64, 700, dd["note"][0], "cn", 13, ICE)
    text(64, 722, dd["note"][1], "cn", 13, ICE)
    ladder = [(1024, 170), (512, 130), (192, 192), (64, 64), (32, 32), (16, 16)]
    x = 300.0
    cy = 664
    for size, disp in ladder:
        kk = disp / 1024.0 * SS
        draw_mark(d, dd["key"], x * SS, (cy - disp / 2) * SS, kk, dd["dark"][0])
        text(x + disp / 2, 754, str(size), "mono", 11, CREAM, anchor="mm")
        if size in (1024, 512):
            text(x + disp / 2, 772, "缩略", "cn", 9, "#7F8B99", anchor="mm")
        x += disp + 40
    text(1536, 664, "暗底 favicon：16 / 32 保持杯形与青柠点", "cn", 12, "#8A93A0",
         anchor="rm")
    text(1536, 686, "所有尺寸由同一 SVG 源导出", "cn", 12, "#8A93A0", anchor="rm")

    # lockup
    rect(0, 800, W, 970, CREAM)
    text(64, 830, "横向锁定", "cn_b", 11, NAVY)
    text(64 + text_w("横向锁定", "cn_b", 11) + 10, 830, "HORIZONTAL LOCKUP", "mono", 11,
         NAVY, tracking=1.5)
    icon = 54
    draw_mark(d, dd["key"], 64 * SS, 892 * SS, icon / 1024.0 * SS, dd["dark"][1])
    wx = 64 + icon + 16
    text(wx, 918, "Cocktail", "en_sb", 42, NAVY)
    wtxt = text_w("Cocktail", "en_sb", 42)
    text(wx + wtxt + 12, 930, "MANAGER", "mono", 11, "#6B7C8C", tracking=2.2)
    icon2 = 34
    draw_mark(d, dd["key"], 720 * SS, 904 * SS, icon2 / 1024.0 * SS, dd["dark"][1])
    text(720 + icon2 + 11, 921, "Cocktail", "en_sb", 26, NAVY)
    icon3 = 22
    draw_mark(d, dd["key"], 1030 * SS, 912 * SS, icon3 / 1024.0 * SS, dd["dark"][1])
    text(1030 + icon3 + 8, 923, "Cocktail", "en_sb", 17, NAVY)
    text(1536, 921, "最小锁定整宽 120px", "cn", 11, "#8A7B5E", anchor="rm")

    # landing mocks
    text(64, 992, "落地模拟", "cn_b", 11, NAVY)
    text(64 + text_w("落地模拟", "cn_b", 11) + 10, 992, "ADMIN TOPBAR / ABOUT HERO", "mono",
         11, NAVY, tracking=1.5)
    rect(64, 1018, 780, 1074, CHROME, radius=3)
    line(64, 1074, 780, 1074, NAVY, 2)
    draw_mark(d, dd["key"], 84 * SS, 1028 * SS, 36 / 1024.0 * SS, dd["dark"][0])
    text(132, 1046, "Cocktail", "en_sb", 20, CREAM)
    rect(300, 1034, 396, 1058, "#0F2636", radius=2, outline=NAVY, width=1)
    text(348, 1046, "edge-26.10", "mono", 9, ICE, anchor="mm", tracking=0.5)
    text(756, 1046, "设置", "cn", 11, "#C4CCD6", anchor="rm")
    text(64, 1098, "ADMIN TOPBAR · 56px · icon 34", "mono", 10, "#8A7B5E", tracking=0.8)
    text(64, 1120, "顶栏是深 chrome（#1A222C），用暗底版 mark；字标继承奶油色。", "cn", 11,
         INK_SOFT)
    rect(860, 1018, 1536, 1150, CREAM, radius=4, outline=LINE, width=1)
    draw_mark(d, dd["key"], 900 * SS, 1054 * SS, 64 / 1024.0 * SS, dd["dark"][1])
    text(992, 1072, "Cocktail", "en_sb", 28, NAVY)
    text(992, 1102, "实例管理 · 热接管 · 可追溯", "cn", 12, MUTED)
    line(992, 1120, 1200, 1120, "#D9C9A4", 1)
    text(992, 1132, "edge 26.10 / scroll 26.11", "mono", 9, "#8A7B5E", tracking=0.5)
    rect(1470, 1046, 1500, 1076, LIME, radius=2)
    text(1470, 1090, "青柠点睛 ≤10%", "cn", 9, "#6B7C8C", anchor="mm")

    # notes
    line(64, 1180, 1536, 1180, LINE, 1)
    text(64, 1206, "方向说明", "cn_b", 15, NAVY)
    y = 1238
    for label, body in [("逻辑", dd["logic"]), ("优势", dd["adv"]),
                        ("风险", dd["risk"]), ("适用", dd["use"])]:
        text(64, y, label + "｜", "cn_b", 12, NAVY)
        ls = wrap(body, "cn", 12, 470)
        for i, ln in enumerate(ls):
            text(64 + 36, y + i * 19, ln, "cn", 12, INK_SOFT)
        y += 19 * len(ls) + 8

    text(620, 1206, "色板", "cn_b", 15, NAVY)
    sx, sy = 620, 1238
    for i, (hexv, name) in enumerate(dd["palette"]):
        bx = sx + (i % 4) * 100
        by = sy + (i // 4) * 96
        rect(bx, by, bx + 76, by + 62, hexv, radius=3,
             outline=("#D9C9A4" if hexv.upper() in (CREAM, CREAM_DEEP, PAPER) else None), width=1)
        text(bx, by + 76, hexv.upper(), "mono", 9, INK_SOFT, tracking=0.3)
        text(bx, by + 89, name, "cn", 9, MUTED)

    text(1100, 1206, "规范", "cn_b", 15, NAVY)
    specs = ["GRID 1024 × 1024", "STROKE 52 / 132 / 48", "CLEAR SPACE ≥ 25%",
             "MIN MARK 16px", "DARK + LIGHT TOKENS", "SVG MASTER · 无位图"]
    for i, s in enumerate(specs):
        text(1100, 1242 + i * 27, s, "mono", 11, INK_SOFT, tracking=0.8)
    text(1100, 1242 + len(specs) * 27 + 8, "禁用：紫渐变 / 霓虹 / emoji / SaaS 蓝紫", "cn",
         10, "#8A7B5E")

    # footer
    rect(0, 1440, W, 1500, VOID)
    text(64, 1470, "COCKTAIL MANAGER · LOGO DIRECTION " + dd["no"] + " / 03", "mono", 11,
         ICE, tracking=1.2)
    text(1536, 1470, "等待用户选择 · PENDING USER CHOICE", "cn", 11, CREAM_DEEP, anchor="rm")

    out = img.resize((W, H), Image.LANCZOS)
    path = os.path.join(OUT, dd["slug"] + ".png")
    out.save(path, optimize=True)
    print("wrote", path, out.size)

def build_icon(dd, size):
    S = size * 4
    canvas = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    dr = ImageDraw.Draw(canvas)
    if dd["key"] == "B":
        draw_mark(dr, "B", 0, 0, S / 1024.0, dd["dark"][0])
    else:
        dr.rounded_rectangle((0, 0, S - 1, S - 1), radius=round(232 / 1024 * S), fill=VOID)
        inner = S * 0.72
        off = (S - inner) / 2
        draw_mark(dr, dd["key"], off, off, inner / 1024.0, dd["dark"][0])
    out = canvas.resize((size, size), Image.LANCZOS)
    path = os.path.join(OUT, dd["slug"] + f"-icon-{size}.png")
    out.save(path, optimize=True)
    print("wrote", path, out.size)

if __name__ == "__main__":
    for dd in DIRS:
        build_board(dd)
        build_icon(dd, 1024)
        build_icon(dd, 512)
    print("done ->", OUT)
