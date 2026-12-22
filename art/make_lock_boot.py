"""Экран блокировки (Astolfo, размытие и тонировка, Mimi справа) и логотип загрузки HackBGRT (24-битный BMP)."""
from PIL import Image, ImageDraw, ImageFilter, ImageFont
import os
HERE = os.path.dirname(os.path.abspath(__file__))
FONT = os.path.join(HERE, "..", "apps", "mimi", "assets", "fonts", "Manrope-ExtraBold.ttf")

# --- экран блокировки и входа
bg = Image.open(os.path.join(HERE, "out/Windows/Web/4K/Wallpaper/Windows/img0_3840x2160.jpg")).convert("RGB")
bg = bg.filter(ImageFilter.GaussianBlur(7))
tint = Image.new("RGB", bg.size, (28, 18, 52))
bg = Image.blend(bg, tint, 0.38).convert("RGBA")
# тот же фон без Mimi: на нём apps/mimi/src/greet.rs рисует живую
os.makedirs(os.path.join(HERE, "out/Windows/Web/Screen"), exist_ok=True)
bg.convert("RGB").resize((960, 540), Image.LANCZOS).save(os.path.join(HERE, "out/Windows/Web/Screen/mimios_welcome.png"), optimize=True)
mimi = Image.open(os.path.join(HERE, "mimi_hello.png")).convert("RGBA")
h = int(bg.height * 0.34)
mimi = mimi.resize((int(mimi.width * h / mimi.height), h), Image.LANCZOS)
x, y = bg.width - mimi.width - int(bg.width * 0.07), bg.height - mimi.height - int(bg.height * 0.04)
sh = Image.new("RGBA", mimi.size, (0, 0, 0, 0)); sh.putalpha(mimi.getchannel("A").point(lambda v: v * 0.45))
bg.alpha_composite(sh.filter(ImageFilter.GaussianBlur(18)), (x + 14, y + 18))
bg.alpha_composite(mimi, (x, y))
os.makedirs(os.path.join(HERE, "out/Windows/Web/Screen"), exist_ok=True)
bg.convert("RGB").save(os.path.join(HERE, "out/Windows/Web/Screen/mimios_lock.jpg"), quality=92)
bg.convert("RGB").resize((960, 540), Image.LANCZOS).save(os.path.join(os.environ.get("PREVIEW", HERE), "lock_preview.png"))

# --- логотип загрузки: аватар Mimi и надпись на чёрном (как фон загрузки)
W, H = 440, 400
im = Image.new("RGB", (W, H), (0, 0, 0))
src = Image.open(os.path.join(HERE, "mimi_hello.png")).convert("RGBA")
head = src.crop((0, 0, src.width, src.width)).resize((240, 240), Image.LANCZOS)
disc = Image.new("RGBA", (240, 240), (0, 0, 0, 0))
ImageDraw.Draw(disc).ellipse((0, 0, 239, 239), fill=(92, 84, 230, 255))
disc.alpha_composite(head)
m = Image.new("L", (240 * 4, 240 * 4), 0); ImageDraw.Draw(m).ellipse((0, 0, 240 * 4 - 1, 240 * 4 - 1), fill=255)
im.paste(disc.convert("RGB"), ((W - 240) // 2, 10), m.resize((240, 240), Image.LANCZOS))
d = ImageDraw.Draw(im)
f = ImageFont.truetype(FONT, 56)
t = "MimiOS"
tw = d.textlength(t, font=f)
d.text(((W - tw) / 2, 280), t, font=f, fill=(255, 255, 255))
os.makedirs(os.path.join(HERE, "out/boot"), exist_ok=True)
im.save(os.path.join(HERE, "out/boot/splash.bmp"))
im.save(os.path.join(os.environ.get("PREVIEW", HERE), "boot_preview.png"))
print("ok")
