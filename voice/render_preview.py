"""Превью голоса Mimi: экран будущего установщика, реплика печатается под озвучку.
Склеивает cand_a/b/c.wav и пишет voice_preview.mp4 рядом со скриптом."""
import os, subprocess, sys
import numpy as np, soundfile as sf
from PIL import Image, ImageDraw, ImageFont, ImageFilter
import imageio_ffmpeg

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
FF = imageio_ffmpeg.get_ffmpeg_exe()
W, H, FPS = 1280, 720, 30
TEXT = ("Привет-привет! Я Мими, и сегодня я помогу тебе поставить систему. "
        "Не переживай, это совсем быстро. Я буду рядом на каждом шаге, договорились?")
LABELS = {"a": "Голос A · звонкий и игривый", "b": "Голос B · мягкий, немного стеснительный",
          "c": "Голос C · бодрый и дерзкий"}

BG, CARD, INK, MUTED, ACCENT, CHIP = (238, 237, 245), (255, 255, 255), (30, 28, 46), (120, 118, 140), (92, 84, 230), (232, 230, 252)
F = lambda name, s: ImageFont.truetype(os.path.join(r"C:\Windows\Fonts", name), s)


def cutout(path):
    im = Image.open(path).convert("RGB")
    a = np.asarray(im).astype(np.int16)
    white = (a.min(axis=2) > 225)
    # фон = белые пиксели, связанные с краем картинки
    from collections import deque
    h, w = white.shape
    bg = np.zeros_like(white)
    q = deque([(y, x) for y in range(h) for x in (0, w - 1) if white[y, x]] +
              [(y, x) for x in range(w) for y in (0, h - 1) if white[y, x]])
    for y, x in q:
        bg[y, x] = True
    while q:
        y, x = q.popleft()
        for ny, nx in ((y + 1, x), (y - 1, x), (y, x + 1), (y, x - 1)):
            if 0 <= ny < h and 0 <= nx < w and white[ny, nx] and not bg[ny, nx]:
                bg[ny, nx] = True; q.append((ny, nx))
    alpha = Image.fromarray(np.where(bg, 0, 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(0.8))
    out = im.convert("RGBA"); out.putalpha(alpha)
    return out.crop(out.getbbox())


def rounded(d, box, r, fill):
    d.rounded_rectangle(box, r, fill=fill)


def wrap(d, text, font, width):
    lines, cur = [], ""
    for word in text.split():
        t = (cur + " " + word).strip()
        if d.textlength(t, font=font) <= width:
            cur = t
        else:
            lines.append(cur); cur = word
    if cur:
        lines.append(cur)
    return lines


def main():
    mimi = cutout(os.path.join(ROOT, "art", "found", "88519b734f1b6723656bd0aa049817ef.jpg"))
    mh = 600; mimi = mimi.resize((int(mimi.width * mh / mimi.height), mh), Image.LANCZOS)
    os.makedirs(os.path.join(ROOT, "art"), exist_ok=True)
    mimi.save(os.path.join(ROOT, "art", "mimi_hello.png"))
    PAD = 48
    shadow = Image.new("RGBA", (mimi.width + 2 * PAD, mimi.height + 2 * PAD), (60, 50, 120, 0))
    sa = Image.new("L", shadow.size, 0); sa.paste(mimi.getchannel("A").point(lambda v: int(v * 0.16)), (PAD, PAD))
    shadow.putalpha(sa.filter(ImageFilter.GaussianBlur(16)))

    keys = [k for k in "abc" if os.path.exists(os.path.join(HERE, f"cand_{k}.wav"))]
    sr, gap, segs, audio, pos = 24000, 1.0, [], [], 0.6
    audio.append(np.zeros(int(sr * pos), np.float32))
    for k in keys:
        w, sr = sf.read(os.path.join(HERE, f"cand_{k}.wav"), dtype="float32")
        segs.append((k, pos, pos + len(w) / sr)); audio.append(w); audio.append(np.zeros(int(sr * gap), np.float32))
        pos += len(w) / sr + gap
    audio = np.concatenate(audio); total = len(audio) / sr
    wav_path = os.path.join(HERE, "preview_audio.wav"); sf.write(wav_path, audio, sr)
    hop = sr // FPS
    env = np.array([np.sqrt(np.mean(audio[i:i + hop] ** 2)) for i in range(0, len(audio), hop)])
    env = np.convolve(env / (env.max() + 1e-6), np.ones(3) / 3, "same")

    fT, fB, fS, fC = F("seguibl.ttf", 34), F("segoeui.ttf", 27), F("seguisb.ttf", 19), F("seguisb.ttf", 17)
    base = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(base)
    d.text((56, 40), "MimiOS", font=F("seguibl.ttf", 26), fill=INK)
    d.text((56 + d.textlength("MimiOS ", font=F("seguibl.ttf", 26)), 46), "установка Windows 10 Lite", font=fS, fill=MUTED)
    for i in range(6):           # шаги установки
        x = 900 + i * 54
        d.rounded_rectangle((x, 50, x + 42, 58), 4, fill=ACCENT if i == 0 else (214, 212, 230))
    cx0, cy0, cx1, cy1 = 520, 130, 1224, 560
    card_sh = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    ImageDraw.Draw(card_sh).rounded_rectangle((cx0, cy0 + 14, cx1, cy1 + 14), 32, fill=(70, 60, 140, 40))
    base.paste(card_sh.filter(ImageFilter.GaussianBlur(24)), (0, 0), card_sh.filter(ImageFilter.GaussianBlur(24)))
    d = ImageDraw.Draw(base)
    rounded(d, (cx0, cy0, cx1, cy1), 32, CARD)
    d.text((cx0 + 48, cy0 + 40), "Привет! Я Mimi", font=fT, fill=INK)
    d.text((cx0 + 48, cy0 + 88), "и я проведу тебя через установку", font=F("seguisb.ttf", 24), fill=ACCENT)
    by = cy1 - 96
    rounded(d, (cx0 + 48, by, cx0 + 248, by + 52), 26, ACCENT)
    d.text((cx0 + 148, by + 26), "Начнём", font=F("seguisb.ttf", 21), fill=(255, 255, 255), anchor="mm")
    rounded(d, (cx0 + 264, by, cx0 + 470, by + 52), 26, CHIP)
    d.text((cx0 + 367, by + 26), "Без звука", font=F("seguisb.ttf", 21), fill=ACCENT, anchor="mm")
    lines = wrap(d, TEXT, fB, cx1 - cx0 - 96)

    proc = subprocess.Popen([FF, "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS),
                             "-i", "-", "-i", wav_path, "-c:v", "libx264", "-preset", "medium", "-crf", "18",
                             "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k", "-shortest",
                             os.path.join(HERE, "voice_preview.mp4")], stdin=subprocess.PIPE, stderr=subprocess.DEVNULL)
    nframes = int(total * FPS) + 1
    for n in range(nframes):
        t = n / FPS
        fr = base.copy(); d = ImageDraw.Draw(fr)
        cur = None
        for k, s, e in segs:
            if s - 0.4 <= t <= e + gap - 0.01:
                cur = (k, s, e)
        prog = 0.0 if not cur else min(1.0, max(0.0, (t - cur[1]) / (cur[2] - cur[1])))
        shown = int(len(TEXT) * prog)
        y, used = cy0 + 150, 0
        for ln in lines:
            take = max(0, min(len(ln), shown - used))
            d.text((cx0 + 48, y), ln[:take], font=fB, fill=INK)
            used += len(ln) + 1; y += 40
        if cur:
            lab = LABELS[cur[0]]
            tw = d.textlength(lab, font=fC)
            rounded(d, (cx0, cy1 + 28, cx0 + tw + 36, cy1 + 64), 18, CHIP)
            d.text((cx0 + 18, cy1 + 46), lab, font=fC, fill=ACCENT, anchor="lm")
        e = env[min(n, len(env) - 1)]
        bob = int(4 * np.sin(t * 2.2)) - int(10 * e)
        mx, my = 150, H - mimi.height - 40 + bob
        fr.paste(shadow, (mx + 12 - PAD, my + 18 - PAD), shadow)
        fr.paste(mimi, (mx, my), mimi)
        proc.stdin.write(fr.tobytes())
    proc.stdin.close(); proc.wait()
    print("ok", total, "s ->", os.path.join(HERE, "voice_preview.mp4"))


if __name__ == "__main__":
    main()
