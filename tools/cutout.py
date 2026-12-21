"""Вырезает персонажа с белого фона: фон = светлые пиксели, связанные с краем;
оставляет самую большую связную фигуру (подписи и мелочь отпадают). python cutout.py in out [crop x0,y0,x1,y1] [height]"""
import sys
import numpy as np
from PIL import Image, ImageFilter
from scipy import ndimage

src, dst = sys.argv[1], sys.argv[2]
crop = tuple(int(v) for v in sys.argv[3].split(',')) if len(sys.argv) > 3 and sys.argv[3] != '-' else None
height = int(sys.argv[4]) if len(sys.argv) > 4 else 900
im = Image.open(src).convert('RGBA')
if crop: im = im.crop(crop)
a = np.asarray(im).astype(np.int16)
light = (a[..., :3].min(axis=2) > 222) | (a[..., 3] < 20)
lab, n = ndimage.label(light)
edge = set(np.unique(np.concatenate([lab[0], lab[-1], lab[:, 0], lab[:, -1]]))) - {0}
sizes_l = ndimage.sum(light, lab, range(1, n + 1))
big = {i + 1 for i, v in enumerate(sizes_l) if v > light.size * 0.002}   # крупные замкнутые просветы (между ног, под рукой)
bg = np.isin(lab, list(edge | big))
fg = ~bg
flab, fn = ndimage.label(fg)
if fn > 1:
    sizes = ndimage.sum(fg, flab, range(1, fn + 1))
    fg = flab == (int(np.argmax(sizes)) + 1)
alpha = Image.fromarray((fg * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(0.7))
out = im.copy(); out.putalpha(alpha)
out = out.crop(out.getbbox())
k = height / out.height
out = out.resize((max(1, int(out.width * k)), height), Image.LANCZOS)
out.save(dst, optimize=True)
print(dst, out.size)
