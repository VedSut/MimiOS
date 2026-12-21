"""Тема окон MimiOS: перекраска стандартной aero.msstyles.

Синие акценты Windows (выделение, флажки, кнопки в фокусе, ссылки, полосы прокрутки при наведении)
переводятся в акцент MimiOS, зелёные полосы прогресса тоже. Серые элементы не трогаются.
Светлая тема: фиолетовый #5C54E6, тёмная: розовый #E86A92.

    python build_theme.py <aero.msstyles> <out_dir>
Пишет out_dir/MimiOS/{mimios_light,mimios_dark}.msstyles и превью-листы в out_dir/preview.
"""
import io, os, struct, sys, colorsys, shutil
import numpy as np
from PIL import Image

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'tools'))
import msres

VARIANTS = {
    'mimios_light': (92, 84, 230),
    'mimios_dark': (232, 106, 146),
}
BLUE = (180.0, 242.0)      # синий Windows от голубого до королевского, градусы
GREEN = (95.0, 150.0)      # зелёный прогресс
T_COLOR, T_FILENAME = 204, 206


def hsv_arrays(rgb):
    r, g, b = [rgb[..., i] / 255.0 for i in range(3)]
    mx, mn = np.maximum(np.maximum(r, g), b), np.minimum(np.minimum(r, g), b)
    d = mx - mn
    h = np.zeros_like(mx)
    m = d > 1e-6
    rm, gm, bm = m & (mx == r), m & (mx == g) & (mx != r), m & (mx == b) & (mx != r) & (mx != g)
    h[rm] = ((g - b)[rm] / d[rm]) % 6
    h[gm] = (b - r)[gm] / d[gm] + 2
    h[bm] = (r - g)[bm] / d[bm] + 4
    h *= 60.0
    s = np.where(mx > 0, d / np.maximum(mx, 1e-6), 0)
    return h, s, mx


def hsv_to_rgb(h, s, v):
    h = (h / 60.0) % 6
    i = np.floor(h).astype(int)
    f = h - i
    p, q, t = v * (1 - s), v * (1 - s * f), v * (1 - s * (1 - f))
    out = np.zeros(h.shape + (3,))
    for k, (a, b_, c) in enumerate([(v, t, p), (q, v, p), (p, v, t), (p, q, v), (t, p, v), (v, p, q)]):
        sel = i == k
        out[sel, 0], out[sel, 1], out[sel, 2] = a[sel], b_[sel], c[sel]
    return out


def band_weight(h, s, band, smin=0.07):
    lo, hi = band
    edge = 8.0
    w = np.clip((h - lo) / edge, 0, 1) * np.clip((hi - h) / edge, 0, 1)
    return w * np.clip((s - smin) / 0.05, 0, 1)


def recolor_rgb(rgb, accent, bands):
    """rgb: float array (...,3) 0..255 -> перекрашенный"""
    th, ts, tv = colorsys.rgb_to_hsv(*[c / 255 for c in accent])
    h, s, v = hsv_arrays(rgb)
    w = np.zeros_like(h)
    for band in bands:
        w = np.maximum(w, band_weight(h, s, band))
    if not w.any():
        return rgb, False
    # насыщенность масштабируется к насыщенности акцента; яркость сохраняется,
    # но насыщенные тона подтягиваются к яркости акцента, чтобы не темнели
    ns = np.clip(s * ts, 0, 1)
    nv = np.clip(v + (tv - v) * s * 0.35, 0, 1)
    new = hsv_to_rgb(np.full_like(h, th * 360), ns, nv) * 255
    out = rgb * (1 - w[..., None]) + new * w[..., None]
    return out, True


def recolor_png(data, accent, bands):
    im = Image.open(io.BytesIO(data))
    mode = im.mode
    im = im.convert('RGBA')
    a = np.asarray(im).astype(np.float64)
    rgb, changed = recolor_rgb(a[..., :3], accent, bands)
    if not changed:
        return None
    a[..., :3] = rgb
    out = Image.fromarray(np.clip(a + 0.5, 0, 255).astype(np.uint8), 'RGBA')
    if mode in ('RGB', 'P', 'L'):
        out = out.convert('RGB')
    buf = io.BytesIO()
    out.save(buf, 'PNG', optimize=True)
    return buf.getvalue()


def parse_props(v):
    i, props = 0, []
    while i + 32 <= len(v):
        name, typ, cls, part, state, short, _res, size = struct.unpack_from('<8i', v, i)
        dlen = 0 if short else size + ((8 - size % 8) % 8)
        props.append((i, name, typ, cls, part, state, short, size))
        i += 32 + dlen
    return props


def build(src, out_dir):
    res = msres.read_all(src)
    cmap = res[('CMAP', 'CMAP')][1].decode('utf-16le').split('\0')
    vlang, variant = res[('VARIANT', 'NORMAL')]
    props = parse_props(variant)
    # какие картинки принадлежат прогресс-барам
    progress_imgs = set()
    for off, name, typ, cls, part, state, short, size in props:
        if typ == T_FILENAME and not short and size >= 4 and 'progress' in cmap[cls].lower():
            progress_imgs.add(struct.unpack_from('<i', variant, off + 32)[0])
    os.makedirs(os.path.join(out_dir, 'MimiOS'), exist_ok=True)
    for vname, accent in VARIANTS.items():
        changes = {}
        nimg = 0
        for key, (lang, data) in res.items():
            if key[0] in ('IMAGE', 'STREAM'):
                bands = [BLUE] + ([GREEN] if key[0] == 'IMAGE' and key[1] in progress_imgs else [])
                new = recolor_png(data, accent, bands)
                if new is not None:
                    changes[key] = (lang, new)
                    nimg += 1
        # цвета в таблице свойств
        v = bytearray(variant)
        ncol = 0
        for off, name, typ, cls, part, state, short, size in props:
            if typ == T_COLOR and not short and size >= 4:
                r, g, b = v[off + 32], v[off + 33], v[off + 34]
                bands = [BLUE] + ([GREEN] if 'progress' in cmap[cls].lower() else [])
                rgb, changed = recolor_rgb(np.array([[r, g, b]], dtype=np.float64), accent, bands)
                if changed:
                    nr, ng, nb = [int(round(x)) for x in np.clip(rgb[0], 0, 255)]
                    if (nr, ng, nb) != (r, g, b):
                        v[off + 32:off + 35] = bytes((nr, ng, nb))
                        ncol += 1
        changes[('VARIANT', 'NORMAL')] = (vlang, bytes(v))
        dst = os.path.join(out_dir, 'MimiOS', vname + '.msstyles')
        shutil.copyfile(src, dst)
        msres.write(dst, changes)
        print(f'{vname}: {nimg} images, {ncol} colors -> {dst}')
        sheet(changes, res, os.path.join(out_dir, 'preview', vname + '.png'))


def sheet(changes, res, path):
    """лист «до/после» для проверки глазами"""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    pairs = []
    for key, (lang, new) in changes.items():
        if key[0] == 'IMAGE':
            a, b = Image.open(io.BytesIO(res[key][1])).convert('RGBA'), Image.open(io.BytesIO(new)).convert('RGBA')
            if 8 <= a.width <= 120 and 8 <= a.height <= 120:
                pairs.append((a, b))
    pairs = pairs[:120]
    cw, ch, cols = 260, 130, 6
    rows = (len(pairs) + cols - 1) // cols
    canvas = Image.new('RGBA', (cw * cols, ch * max(rows, 1)), (245, 245, 245, 255))
    for i, (a, b) in enumerate(pairs):
        x, y = (i % cols) * cw, (i // cols) * ch
        canvas.alpha_composite(a, (x + 8, y + 8))
        canvas.alpha_composite(b, (x + 130, y + 8))
    canvas.convert('RGB').save(path)


if __name__ == '__main__':
    build(sys.argv[1], sys.argv[2])
