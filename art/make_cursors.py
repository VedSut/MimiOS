"""Курсоры MimiOS: стрелка с лапкой, рука-лапка, косточка (ожидание), стрелка с косточкой (фон).
Рисуются с 4-кратным сглаживанием, пишутся как многоразмерные .cur (32/48/64) и .ani.
Вывод: art/out/Windows/Cursors/MimiOS.   Запуск: python make_cursors.py [--preview]"""
import io, math, os, struct, sys
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out", "Windows", "Cursors", "MimiOS")
SIZES = (32, 48, 64)
SS = 4                      # сглаживание
INK = (40, 30, 52, 255)     # обводка
WHITE = (255, 255, 255, 255)
ACCENT = (92, 84, 230, 255)
PINK = (240, 128, 168, 255)
COCOA = (122, 84, 72, 255)


def canvas(n):
    return Image.new("RGBA", (n * SS, n * SS), (0, 0, 0, 0))


def down(img, n):
    return img.resize((n, n), Image.LANCZOS)


def poly(d, pts, k, fill, outline=None, width=0):
    pts = [(x * k, y * k) for x, y in pts]
    if outline:
        d.line(pts + [pts[0]], fill=outline, width=int(width * k), joint="curve")
        for x, y in pts:
            r = width * k / 2
            d.ellipse((x - r, y - r, x + r, y + r), fill=outline)
    d.polygon(pts, fill=fill)


def ell(d, cx, cy, rx, ry, k, fill):
    d.ellipse(((cx - rx) * k, (cy - ry) * k, (cx + rx) * k, (cy + ry) * k), fill=fill)


def paw(d, cx, cy, s, k, pad, beans, outline=None, ow=0.0, spread=1.0):
    """лапка: подушечка и четыре пальчика; s — радиус подушечки (в единицах 32-px сетки)"""
    toes = [(-1.05 * spread, -1.25 * spread, 0.42), (-0.38 * spread, -1.75 * spread, 0.45), (0.38 * spread, -1.75 * spread, 0.45), (1.05 * spread, -1.25 * spread, 0.42)]
    if outline:
        ell(d, cx, cy + 0.15 * s, s * 1.0 + ow, s * 0.82 + ow, k, outline)
        for tx, ty, tr in toes:
            ell(d, cx + tx * s, cy + ty * s, tr * s + ow, tr * s * 1.15 + ow, k, outline)
    ell(d, cx, cy + 0.15 * s, s * 1.0, s * 0.82, k, pad)
    for tx, ty, tr in toes:
        ell(d, cx + tx * s, cy + ty * s, tr * s, tr * s * 1.15, k, pad)
    if beans:
        ell(d, cx, cy + 0.25 * s, s * 0.55, s * 0.42, k, beans)
        for tx, ty, tr in toes:
            ell(d, cx + tx * s, cy + ty * s + 0.05 * s, tr * s * 0.55, tr * s * 0.6, k, beans)


def arrow(n, with_paw=True):
    """стрелка на сетке 32: остриё в (1,1)"""
    img = canvas(n)
    d = ImageDraw.Draw(img)
    k = n * SS / 32
    pts = [(2, 1.5), (2, 23.5), (7.2, 18.6), (10.6, 26.6), (14.2, 25.0), (10.9, 17.3), (17.8, 17.3)]
    poly(d, pts, k, WHITE, INK, 2.2)
    if with_paw:
        paw(d, 7.1, 14.6, 1.45, k, ACCENT, None, spread=1.3)
    return img, (1 / 32, 1 / 32)


def hand(n):
    """рука-лапка: щёлкает верхний пальчик"""
    img = canvas(n)
    d = ImageDraw.Draw(img)
    k = n * SS / 32
    paw(d, 15.5, 19.5, 6.3, k, WHITE, PINK, INK, 1.4)
    return img, (13.2 / 32, 6.0 / 32)


def bone(img, cx, cy, ln, r, ang, k, fill=WHITE, outline=INK, ow=1.4):
    d = ImageDraw.Draw(img)
    ca, sa = math.cos(ang), math.sin(ang)
    ends = [(cx - ca * ln / 2, cy - sa * ln / 2), (cx + ca * ln / 2, cy + sa * ln / 2)]
    nx, ny = -sa, ca
    knobs = []
    for ex, ey in ends:
        knobs += [(ex + nx * r * 0.8, ey + ny * r * 0.8), (ex - nx * r * 0.8, ey - ny * r * 0.8)]
    shaft = [(ends[0][0] + nx * r * 0.55, ends[0][1] + ny * r * 0.55), (ends[1][0] + nx * r * 0.55, ends[1][1] + ny * r * 0.55),
             (ends[1][0] - nx * r * 0.55, ends[1][1] - ny * r * 0.55), (ends[0][0] - nx * r * 0.55, ends[0][1] - ny * r * 0.55)]
    for layer, grow in ((outline, ow), (fill, 0.0)):
        for x, y in knobs:
            ell(d, x, y, r + grow, r + grow, k, layer)
        sh = [(x * k, y * k) for x, y in shaft]
        if grow:
            d.line(sh + [sh[0]], fill=layer, width=int(grow * 2 * k))
        d.polygon(sh, fill=layer)


def busy_frames(n, count=12):
    k = n * SS / 32
    out = []
    for i in range(count):
        img = canvas(n)
        bone(img, 16, 16, 15, 3.4, math.pi * 2 * i / count, k)
        out.append(img)
    return out, (0.5, 0.5)


def working_frames(n, count=12):
    k = n * SS / 32
    out = []
    for i in range(count):
        img, _ = arrow(n, with_paw=False)
        bone(img, 23, 23, 9.5, 2.2, math.pi * 2 * i / count, k, ow=1.1)
        out.append(img)
    return out, (1 / 32, 1 / 32)


def cur_bytes(images, hot):
    """ICO/CUR с несколькими размерами; hot — доля размера"""
    pngs = []
    for im in images:
        b = io.BytesIO()
        im.save(b, format="PNG")
        pngs.append((im.size[0], b.getvalue()))
    head = struct.pack("<HHH", 0, 2, len(pngs))
    off = 6 + 16 * len(pngs)
    ents, data = b"", b""
    for sz, png in pngs:
        hx, hy = round(hot[0] * sz), round(hot[1] * sz)
        ents += struct.pack("<BBBBHHII", sz % 256, sz % 256, 0, 0, hx, hy, len(png), off + len(data))
        data += png
    return head + ents + data


def ani_bytes(frames_by_size, hot, jiffies=5):
    """RIFF ACON: кадры — многоразмерные CUR"""
    count = len(next(iter(frames_by_size.values())))
    def chunk(tag, body):
        return tag + struct.pack("<I", len(body)) + body + (b"\0" if len(body) & 1 else b"")
    anih = struct.pack("<9I", 36, count, count, 0, 0, 0, 0, jiffies, 1)
    icons = b"".join(chunk(b"icon", cur_bytes([frames_by_size[s][i] for s in SIZES], hot)) for i in range(count))
    body = b"ACON" + chunk(b"anih", anih) + chunk(b"LIST", b"fram" + icons)
    return b"RIFF" + struct.pack("<I", len(body)) + body


def main():
    os.makedirs(OUT, exist_ok=True)
    for name, fn in (("arrow", arrow), ("link", hand)):
        imgs, hot = [], None
        for n in SIZES:
            im, hot = fn(n)
            imgs.append(down(im, n))
        open(os.path.join(OUT, f"{name}.cur"), "wb").write(cur_bytes(imgs, hot))
    for name, fn in (("busy", busy_frames), ("working", working_frames)):
        by, hot = {}, None
        for n in SIZES:
            fr, hot = fn(n)
            by[n] = [down(f, n) for f in fr]
        open(os.path.join(OUT, f"{name}.ani"), "wb").write(ani_bytes(by, hot))
    if "--preview" in sys.argv:
        prev = Image.new("RGBA", (64 * 4 + 50, 80), (236, 232, 244, 255))
        x = 10
        for name, fn in (("arrow", arrow), ("link", hand)):
            prev.alpha_composite(down(fn(64)[0], 64), (x, 8)); x += 74
        prev.alpha_composite(down(busy_frames(64)[0][1], 64), (x, 8)); x += 74
        prev.alpha_composite(down(working_frames(64)[0][2], 64), (x, 8))
        prev.save(os.path.join(HERE, "out", "cursors_preview.png"))
    print("ok", OUT)


if __name__ == "__main__":
    main()
