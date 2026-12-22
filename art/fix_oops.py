"""Испуганная Mimi: в исходнике срезаны макушка и локти, а тени на коже серые.
Дорисовывает срезанное (поля PAD сверху и по бокам) и делает тени телесными.
Запуск из корня репозитория: python art/fix_oops.py [предпросмотр.png]. Исходник: art/mimi_oops_src.png."""
import sys
import numpy as np
from PIL import Image, ImageDraw

PAD = 50
K = 4  # сглаживание
src = Image.open('art/mimi_oops_src.png').convert('RGBA')
a = np.array(src).astype(float)
W, H = src.size

# серая тень -> телесная; пиксели на границе с кожей и линиями пересчитываются по доле серого
GRAY, SKIN, SHADE = (np.array(c, float) for c in ([179, 166, 158], [246, 194, 154], [219, 158, 122]))
rgb = a[:, :, :3]
near = np.abs(rgb - GRAY).sum(2) < 14
grow = near.copy()
for _ in range(2):
    g = grow.copy()
    g[1:] |= grow[:-1]; g[:-1] |= grow[1:]; g[:, 1:] |= grow[:, :-1]; g[:, :-1] |= grow[:, 1:]
    grow = g
edge = grow & ~near
d = SKIN - GRAY
t = np.clip(((rgb - GRAY) @ d) / (d @ d), 0, 1)[..., None]          # 0 серый, 1 кожа
fit = np.abs(rgb - (GRAY + d * t)).sum(2)
dark = np.clip(rgb @ GRAY / (GRAY @ GRAY), 0, 1)[..., None]          # серый с чёрной линией
fitd = np.abs(rgb - GRAY * dark).sum(2)
out = rgb.copy()
out[near] = SHADE
m = edge & (fit < 22) & (fit <= fitd)
out[m] = (SHADE + (SKIN - SHADE) * t)[m]
m = edge & (fitd < 40) & (fitd < fit)
out[m] = (SHADE * dark)[m]
a[:, :, :3] = out

# поля: края рисунка продолжаются наружу, лишнее срезает кривая
b = np.pad(a, ((PAD, 0), (PAD, PAD), (0, 0)), mode='edge')
hair = a[4, 300, :3]
b[:PAD + 9, PAD + 270:PAD + 526, :3] = np.where(b[:PAD + 9, PAD + 270:PAD + 526, :3].sum(2, keepdims=True) < 200, hair, b[:PAD + 9, PAD + 270:PAD + 526, :3])
b[:PAD, PAD:PAD + W, :3] = hair
old = np.zeros(b.shape[:2], bool); old[PAD:, PAD:PAD + W] = True

def curve(p0, t0, p1, t1, l):
    p0, t0, p1, t1 = (np.array(v, float) for v in (p0, t0, p1, t1))
    c0, c1 = p0 + t0 / np.hypot(*t0) * l, p1 + t1 / np.hypot(*t1) * l
    u = np.linspace(0, 1, 90)[:, None]
    return (1 - u) ** 3 * p0 + 3 * (1 - u) ** 2 * u * c0 + 3 * (1 - u) * u * u * c1 + u ** 3 * p1

# край силуэта: концы стоят на середине линии обводки
ends = [
    curve((265, 1), (.82, -.57), (531, 1), (-.78, -.62), 96),
    curve((1, 365), (-.74, .68), (1, 551), (-.85, -.53), 74),
    curve((759, 349), (.45, .9), (759, 575), (.97, -.25), 84),
]
mask = Image.new('L', (b.shape[1] * K, b.shape[0] * K), 0)
line = mask.copy()
for c in ends:
    q = [((x + PAD) * K, (y + PAD) * K) for x, y in c]
    ImageDraw.Draw(mask).polygon(q, fill=255)
    e = ImageDraw.Draw(line)
    e.line(q, fill=255, width=int(4.4 * K), joint='curve')
    for x, y in q: e.ellipse([x - 2.2 * K, y - 2.2 * K, x + 2.2 * K, y + 2.2 * K], fill=255)
size = (b.shape[1], b.shape[0])
m = np.array(mask.resize(size, Image.LANCZOS)) / 255.0
l = np.array(line.resize(size, Image.LANCZOS)) / 255.0
al = b[:, :, 3] / 255.0
al = np.where(old, al, m)
l = np.where(old & (al < .02), 0, l)
b[:, :, :3] *= (1 - l)[..., None]
b[:, :, 3] = np.maximum(al, l) * 255
res = Image.fromarray(np.clip(b + .5, 0, 255).astype('uint8'), 'RGBA')
res.save('installer/assets/img/mimi_oops.png')
res.resize((round(res.width * 500 / res.height), 500), Image.LANCZOS).save('apps/mimi/assets/img/mimi_oops.png')
if len(sys.argv) > 1:
    p = Image.new('RGB', res.size, (150, 205, 165)); p.paste(res, (0, 0), res); p.save(sys.argv[1])
