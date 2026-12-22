"""Набор значков MimiOS: плоские двухтонные формы в палитре системы, без градиентов.
Каждый значок рисуется на холсте 1024 px и ужимается до 16..256 в многоразмерный .ico.

    python icons.py <out_dir>      -> out_dir/*.ico и out_dir/preview.png
"""
import math, os, sys
from PIL import Image, ImageDraw

S = 1024
PUR = (203, 84, 122)
PUR_D = (94, 60, 50)
PUR_L = (241, 160, 186)
LAV = (251, 224, 231)
PINK = (138, 90, 68)
PINK_L = (214, 178, 160)
WHITE = (255, 255, 255)
PAPER = (255, 251, 250)
LINE = (222, 196, 190)
INK = (74, 47, 40)
GRAY = (160, 140, 132)


def canvas():
    im = Image.new('RGBA', (S, S), (0, 0, 0, 0))
    return im, ImageDraw.Draw(im)


def rr(d, box, r, fill):
    d.rounded_rectangle(box, radius=r, fill=fill)


# ------------------------------------------------------------------ глифы (белые, по центру области)
def g_lines(d, cx, cy, s, col=WHITE):
    for i, w in enumerate((1.0, 1.0, 0.65)):
        y = cy - s * 0.32 + i * s * 0.32
        rr(d, (cx - s * 0.45, y - s * 0.07, cx - s * 0.45 + s * 0.9 * w, y + s * 0.07), s * 0.07, col)


def g_down(d, cx, cy, s, col=WHITE):
    rr(d, (cx - s * 0.09, cy - s * 0.5, cx + s * 0.09, cy + s * 0.1), s * 0.09, col)
    d.polygon([(cx - s * 0.38, cy - s * 0.05), (cx + s * 0.38, cy - s * 0.05), (cx, cy + s * 0.38)], fill=col)
    rr(d, (cx - s * 0.48, cy + s * 0.42, cx + s * 0.48, cy + s * 0.56), s * 0.07, col)


def g_note(d, cx, cy, s, col=WHITE):
    d.ellipse((cx - s * 0.42, cy + s * 0.12, cx - s * 0.06, cy + s * 0.46), fill=col)
    d.ellipse((cx + s * 0.12, cy + s * 0.02, cx + s * 0.48, cy + s * 0.36), fill=col)
    d.polygon([(cx - s * 0.14, cy + s * 0.3), (cx - s * 0.06, cy + s * 0.3), (cx - s * 0.06, cy - s * 0.3),
               (cx + s * 0.4, cy - s * 0.42), (cx + s * 0.48, cy - s * 0.42), (cx + s * 0.48, cy + s * 0.2),
               (cx + s * 0.4, cy + s * 0.2), (cx + s * 0.4, cy - s * 0.24), (cx - s * 0.06, cy - s * 0.12),
               (cx - s * 0.06, cy + s * 0.3)], fill=col)
    rr(d, (cx - s * 0.14, cy - s * 0.34, cx - s * 0.04, cy + s * 0.3), s * 0.04, col)
    rr(d, (cx + s * 0.38, cy - s * 0.46, cx + s * 0.48, cy + s * 0.2), s * 0.04, col)


def g_picture(d, cx, cy, s, col=WHITE):
    d.ellipse((cx + s * 0.12, cy - s * 0.42, cx + s * 0.38, cy - s * 0.16), fill=col)
    d.polygon([(cx - s * 0.5, cy + s * 0.42), (cx - s * 0.12, cy - s * 0.12), (cx + s * 0.12, cy + s * 0.16),
               (cx + s * 0.26, cy + s * 0.02), (cx + s * 0.5, cy + s * 0.42)], fill=col)


def g_play(d, cx, cy, s, col=WHITE):
    d.polygon([(cx - s * 0.26, cy - s * 0.4), (cx + s * 0.4, cy), (cx - s * 0.26, cy + s * 0.4)], fill=col)


def g_monitor(d, cx, cy, s, col=WHITE):
    rr(d, (cx - s * 0.5, cy - s * 0.42, cx + s * 0.5, cy + s * 0.22), s * 0.08, col)
    rr(d, (cx - s * 0.08, cy + s * 0.2, cx + s * 0.08, cy + s * 0.4), 0, col)
    rr(d, (cx - s * 0.28, cy + s * 0.36, cx + s * 0.28, cy + s * 0.48), s * 0.06, col)


def g_person(d, cx, cy, s, col=WHITE):
    d.ellipse((cx - s * 0.2, cy - s * 0.5, cx + s * 0.2, cy - s * 0.1), fill=col)
    d.pieslice((cx - s * 0.42, cy - s * 0.02, cx + s * 0.42, cy + s * 0.82), 180, 360, fill=col)


def g_heart(d, cx, cy, s, col=WHITE):
    r = s * 0.24
    d.ellipse((cx - 2 * r, cy - r * 1.4, cx, cy + r * 0.6), fill=col)
    d.ellipse((cx, cy - r * 1.4, cx + 2 * r, cy + r * 0.6), fill=col)
    d.polygon([(cx - 1.93 * r, cy - r * 0.1), (cx + 1.93 * r, cy - r * 0.1), (cx, cy + r * 1.9)], fill=col)


# ------------------------------------------------------------------ папки
def folder(glyph=None, front=PUR_L, back=PUR):
    im, d = canvas()
    rr(d, (90, 170, 470, 330), 60, back)                       # язычок
    rr(d, (90, 230, 934, 840), 80, back)                       # задняя стенка
    rr(d, (90, 330, 934, 860), 80, front)                      # передняя
    if glyph:
        glyph(d, 512, 600, 300)
    return im


# ------------------------------------------------------------------ диски и система
def drive(kind):
    im, d = canvas()
    body = {'system': PUR, 'hdd': GRAY, 'usb': PINK, 'net': PUR_D}[kind]
    rr(d, (110, 330, 914, 720), 90, body)
    rr(d, (170, 600, 854, 640), 20, (255, 255, 255, 90))
    d.ellipse((760, 430, 840, 510), fill=(160, 255, 190) if kind != 'hdd' else (200, 255, 210))
    if kind == 'system':
        g_heart(d, 300, 470, 150)
    if kind == 'usb':
        rr(d, (360, 230, 664, 340), 20, PINK_L)
    if kind == 'net':
        rr(d, (494, 720, 530, 820), 0, INK)
        rr(d, (330, 800, 694, 850), 25, INK)
    return im


def disc():
    im, d = canvas()
    d.ellipse((130, 130, 894, 894), fill=LAV)
    d.ellipse((150, 150, 874, 874), fill=PAPER)
    d.pieslice((150, 150, 874, 874), 200, 250, fill=PINK_L)
    d.pieslice((150, 150, 874, 874), 20, 70, fill=PINK_L)
    d.ellipse((392, 392, 632, 632), fill=PUR)
    d.ellipse((462, 462, 562, 562), fill=(0, 0, 0, 0))
    return im


def this_pc():
    im, d = canvas()
    rr(d, (110, 170, 914, 700), 70, PUR)
    rr(d, (160, 220, 864, 650), 40, LAV)
    g_heart(d, 512, 430, 230, PINK)
    rr(d, (452, 690, 572, 800), 0, PUR_D)
    rr(d, (300, 780, 724, 860), 40, PUR_D)
    return im


def recycle(full):
    im, d = canvas()
    if full:
        for (x, y, c) in ((330, 170, PINK_L), (470, 120, LAV), (590, 190, PINK)):
            rr(d, (x, y, x + 160, y + 200), 30, c)
    rr(d, (200, 290, 824, 380), 45, PUR_D)
    rr(d, (420, 230, 604, 320), 40, PUR_D)
    d.polygon([(250, 380), (774, 380), (720, 880), (304, 880)], fill=PUR)
    rr(d, (300, 840, 724, 900), 30, PUR)
    for x in (400, 512, 624):
        rr(d, (x - 22, 470, x + 22, 790), 22, PUR_L)
    return im


def network():
    im, d = canvas()
    d.ellipse((140, 140, 884, 884), fill=PUR)
    w = 34
    d.ellipse((140 + w, 140 + w, 884 - w, 884 - w), outline=LAV, width=w)
    d.ellipse((350, 140, 674, 884), outline=LAV, width=w)
    rr(d, (160, 495, 864, 529), 17, LAV)
    rr(d, (230, 320, 794, 352), 16, LAV)
    rr(d, (230, 672, 794, 704), 16, LAV)
    return im


def user():
    im, d = canvas()
    d.ellipse((120, 120, 904, 904), fill=LAV)
    g_person(d, 512, 560, 620, PUR)
    return im


# ------------------------------------------------------------------ файлы
def page(tag=None, tag_col=PUR, glyph=None, glyph_col=PUR):
    im, d = canvas()
    # тёплая кромка: белый лист не теряется на белой карточке
    rr(d, (204, 64, 820, 960), 72, LINE)
    d.polygon([(584, 60), (824, 60), (824, 300)], fill=(0, 0, 0, 0))
    d.polygon([(220, 80), (640, 80), (804, 244), (804, 944), (220, 944)], fill=PAPER)
    rr(d, (220, 80, 804, 944), 60, PAPER)
    d.polygon([(600, 80), (804, 80), (804, 284)], fill=(0, 0, 0, 0))
    d.polygon([(600, 80), (804, 284), (640, 284), (600, 244)], fill=LINE)
    d.line([(220 + 3, 140), (220 + 3, 884)], fill=LINE, width=6)
    if glyph:
        glyph(d, 512, 560, 380, glyph_col)
    if tag:
        rr(d, (160, 690, 720, 870), 50, tag_col)
    return im


def badge(im, text_lines):
    """прямоугольная плашка-метка (без текста: цветом и формой)"""
    return im


def mimios_logo():
    """логотип: круг с двумя висячими ушками, как у Mimi"""
    im, d = canvas()
    d.ellipse((150, 210, 874, 934), fill=PUR)
    d.ellipse((60, 150, 330, 560), fill=PINK)        # левое ухо
    d.ellipse((694, 150, 964, 560), fill=PINK)       # правое ухо
    d.ellipse((150, 210, 874, 934), fill=PUR)
    d.ellipse((330, 470, 420, 580), fill=WHITE)      # глаза
    d.ellipse((604, 470, 694, 580), fill=WHITE)
    d.arc((420, 560, 604, 720), 20, 160, fill=WHITE, width=34)
    return im


ICONS = {
    'folder': lambda: folder(),
    'folder_documents': lambda: folder(g_lines),
    'folder_downloads': lambda: folder(g_down),
    'folder_music': lambda: folder(g_note),
    'folder_pictures': lambda: folder(g_picture),
    'folder_videos': lambda: folder(g_play),
    'folder_desktop': lambda: folder(g_monitor),
    'folder_user': lambda: folder(g_person),
    'folder_favorite': lambda: folder(g_heart, front=PINK_L, back=PINK),
    'this_pc': this_pc,
    'drive_system': lambda: drive('system'),
    'drive': lambda: drive('hdd'),
    'drive_usb': lambda: drive('usb'),
    'drive_net': lambda: drive('net'),
    'drive_disc': disc,
    'recycle_empty': lambda: recycle(False),
    'recycle_full': lambda: recycle(True),
    'network': network,
    'user': user,
    'file': lambda: page(),
    'file_text': lambda: page(glyph=g_lines, glyph_col=LINE),
    'file_image': lambda: page(glyph=g_picture, glyph_col=PINK),
    'file_audio': lambda: page(glyph=g_note, glyph_col=PUR),
    'file_video': lambda: page(glyph=g_play, glyph_col=PUR),
    'file_archive': lambda: page(tag=True, tag_col=PUR_D),
    'file_pdf': lambda: page(tag=True, tag_col=PINK),
    'file_code': lambda: page(tag=True, tag_col=INK),
    'mimios': mimios_logo,
}
SIZES = [256, 128, 64, 48, 40, 32, 24, 20, 16]


def save_ico(im, path):
    # Pillow сам ужимает до каждого размера (LANCZOS)
    im.resize((256, 256), Image.LANCZOS).save(path, format='ICO', sizes=[(s, s) for s in SIZES])


def main(out):
    os.makedirs(out, exist_ok=True)
    tiles = []
    for name, fn in ICONS.items():
        im = fn()
        save_ico(im, os.path.join(out, name + '.ico'))
        im.resize((256, 256), Image.LANCZOS).save(os.path.join(out, name + '.png'))
        tiles.append((name, im))
    # превью: 64 и 24 px на светлом и тёмном фоне
    cols = 7
    rows = (len(tiles) + cols - 1) // cols
    sheet = Image.new('RGB', (cols * 200, rows * 120 * 2), (238, 237, 245))
    dk = Image.new('RGB', (cols * 200, rows * 120), (30, 29, 40))
    sheet.paste(dk, (0, rows * 120))
    for i, (name, im) in enumerate(tiles):
        for half in (0, 1):
            x, y = (i % cols) * 200, (i // cols) * 120 + half * rows * 120
            sheet.paste(im.resize((64, 64), Image.LANCZOS), (x + 20, y + 20), im.resize((64, 64), Image.LANCZOS))
            sm = im.resize((24, 24), Image.LANCZOS)
            sheet.paste(sm, (x + 110, y + 40), sm)
    sheet.save(os.path.join(out, 'preview.png'))
    print(len(tiles), 'icons ->', out)


if __name__ == '__main__':
    main(sys.argv[1])
