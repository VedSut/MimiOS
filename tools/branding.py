"""Готовит оформление MimiOS из выбранных артов: обои, экран блокировки, аватарки, OEM-логотип.
Пишет в art/out (структура повторяет пути внутри Windows)."""
import os
from PIL import Image, ImageOps

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
A = os.path.join(ROOT, "art", "astolfo", "cand")
OUT = os.path.join(ROOT, "art", "out")


def src(name):
    return Image.open(os.path.join(A, name)).convert("RGB")


def fit(im, w, h, cx=0.5, cy=0.5):
    """заполнить w x h с обрезкой; cx, cy — куда смещать кадр"""
    return ImageOps.fit(im, (w, h), Image.LANCZOS, centering=(cx, cy))


def save(im, rel, **kw):
    p = os.path.join(OUT, rel)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    if p.lower().endswith(".jpg"):
        im.save(p, quality=kw.get("q", 90), optimize=True, progressive=True)
    elif p.lower().endswith(".bmp"):
        im.save(p)
    else:
        im.save(p, optimize=True)
    return p


main = src("a08.img")      # рабочий стол: Astolfo с гиппогрифом
lock = src("a01.img")      # экран блокировки
avatar_src = src("a11.img").crop((1056, 96, 2272, 1312))

# рабочий стол: основной файл + 4K-набор (по ним Windows выбирает под экран)
save(fit(main, 3840, 2160, 0.5, 0.4), "Windows/Web/Wallpaper/Windows/img0.jpg")
for name in os.listdir(os.path.join(ROOT, "art", "astolfo")) if False else []:
    pass
for w, h in [(1024, 768), (1200, 1920), (1366, 768), (1600, 2560), (2160, 3840), (2560, 1600), (3840, 2160), (768, 1024), (768, 1366)]:
    save(fit(main, w, h, 0.42 if h > w else 0.5, 0.4), f"Windows/Web/4K/Wallpaper/Windows/img0_{w}x{h}.jpg", q=88)

# экран блокировки: Windows по умолчанию показывает img100
for n in ["img100.jpg", "img102.jpg", "img104.jpg", "img105.jpg"]:
    save(fit(lock, 3840, 2160, 0.35, 0.5), f"Windows/Web/Screen/{n}")
for n in ["img101.png", "img103.png"]:
    save(fit(lock, 1920, 1080, 0.35, 0.5), f"Windows/Web/Screen/{n}")

# коллекция обоев MimiOS
for i, n in enumerate(["a08.img", "a01.img", "a03.img", "a06.img", "a12.img", "a13.img", "a11.img"]):
    save(fit(src(n), 3840, 2160), f"Windows/Web/Wallpaper/MimiOS/astolfo_{i + 1}.jpg", q=88)

# аватарка по умолчанию для всех пользователей
pics = "ProgramData/Microsoft/User Account Pictures"
for size, name in [(448, "user.png"), (192, "user-192.png"), (48, "user-48.png"), (40, "user-40.png"), (32, "user-32.png"),
                   (448, "guest.png")]:
    save(avatar_src.resize((size, size), Image.LANCZOS), f"{pics}/{name}")
for name in ["user.bmp", "guest.bmp"]:
    save(avatar_src.resize((448, 448), Image.LANCZOS), f"{pics}/{name}")

# логотип в «Система» панели управления
save(avatar_src.resize((120, 120), Image.LANCZOS), "Windows/System32/oobe/info/mimios.bmp")
print("branding ->", OUT)
for dp, _, fs in os.walk(OUT):
    for f in fs:
        print(os.path.relpath(os.path.join(dp, f), OUT))
