//! Отрисовка всех окон MimiOS: tiny-skia для фигур и картинок, ab_glyph для текста (Manrope).
//! Координаты логические (dp), холст умножает их на масштаб DPI.

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Transform};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self { Rgba(r, g, b, 255) }
    pub fn a(self, a: u8) -> Self { Rgba(self.0, self.1, self.2, a) }
    pub fn mix(self, o: Rgba, t: f32) -> Rgba {
        let l = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgba(l(self.0, o.0), l(self.1, o.1), l(self.2, o.2), l(self.3, o.3))
    }
}

/// палитра: светлая и тёмная, общие для всех приложений MimiOS
#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    pub bg: Rgba,
    pub card: Rgba,
    pub hover: Rgba,
    pub press: Rgba,
    pub ink: Rgba,
    pub muted: Rgba,
    pub faint: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub chip: Rgba,
    pub line: Rgba,
    pub pink: Rgba,
    pub danger: Rgba,
    pub ok: Rgba,
    pub warn: Rgba,
    pub sel: Rgba,
    pub shadow: Rgba,
    pub glass: Rgba,
    /// «голос Mimi»: фон её реплик и подсказок (какао, как её худи) и текст на нём
    pub voice: Rgba,
    pub on_voice: Rgba,
    /// поверхность карточек и групп
    pub surface: Rgba,
    /// боковая панель и док: какао
    pub side: Rgba,
    pub side_in: Rgba,
    pub side_hover: Rgba,
    pub on_side: Rgba,
    pub side_muted: Rgba,
    /// светлая карточка-обложка страницы и отмеченный пункт боковой панели
    pub hero: Rgba,
    /// светлый тон акцента для контуров и отметок на какао
    pub glow: Rgba,
    pub on_hero: Rgba,
    /// выбранная вкладка
    pub nav: Rgba,
    pub on_nav: Rgba,
    /// выключенный переключатель, пустая часть шкалы
    pub off: Rgba,
    /// графики: память, диск, сеть, видеокарта (процессор — цвет акцента)
    pub g_mem: Rgba,
    pub g_disk: Rgba,
    pub g_net: Rgba,
    pub g_gpu: Rgba,
}

/// палитра «Какао»: нейтральные цвета постоянны, акцент приходит из обоев или настроек
pub fn palette(dark: bool, accent: Rgba) -> Pal {
    use crate::look::tone;
    let c = Rgba::rgb;
    if !dark {
        let ac = tone(accent, 0.54, 0.08, 0.17);
        let white = c(255, 255, 255);
        Pal {
            dark, bg: c(247, 241, 240), card: white, surface: white,
            hover: c(246, 238, 236), press: c(236, 224, 221),
            ink: c(51, 33, 28), muted: c(122, 96, 88), faint: c(140, 116, 108),
            accent: ac, on_accent: white, chip: white.mix(ac, 0.13), sel: white.mix(ac, 0.15),
            line: c(240, 229, 227), pink: ac, danger: c(196, 48, 56), ok: c(38, 116, 90), warn: c(160, 98, 12),
            shadow: c(74, 47, 40), glass: Rgba(255, 252, 251, 250), voice: c(74, 47, 40), on_voice: c(252, 243, 238),
            side: c(74, 47, 40), side_in: c(94, 64, 55), side_hover: c(88, 59, 50), on_side: c(247, 234, 229), side_muted: c(206, 180, 170),
            glow: tone(accent, 0.86, 0.06, 0.10), hero: tone(accent, 0.875, 0.05, 0.075), on_hero: c(74, 47, 40), nav: c(74, 47, 40), on_nav: white, off: c(228, 213, 209),
            g_mem: c(138, 90, 68), g_disk: c(66, 146, 124), g_net: c(196, 136, 40), g_gpu: c(107, 111, 168),
        }
    } else {
        let ac = tone(accent, 0.74, 0.08, 0.14);
        let sf = c(45, 32, 28);
        Pal {
            dark, bg: c(32, 22, 19), card: c(50, 36, 31), surface: sf,
            hover: c(60, 44, 38), press: c(72, 53, 46),
            ink: c(250, 239, 234), muted: c(196, 170, 160), faint: c(160, 133, 123),
            accent: ac, on_accent: c(44, 24, 20), chip: sf.mix(ac, 0.18), sel: sf.mix(ac, 0.24),
            line: c(66, 49, 43), pink: ac, danger: c(238, 108, 108), ok: c(112, 196, 162), warn: c(232, 172, 84),
            shadow: c(0, 0, 0), glass: Rgba(44, 31, 27, 250), voice: c(247, 232, 224), on_voice: c(74, 47, 40),
            side: c(24, 16, 14), side_in: c(48, 34, 29), side_hover: c(42, 30, 26), on_side: c(247, 234, 229), side_muted: c(178, 151, 141),
            glow: tone(accent, 0.84, 0.06, 0.11), hero: tone(accent, 0.40, 0.05, 0.075), on_hero: c(255, 242, 238), nav: c(247, 232, 224), on_nav: c(58, 37, 31), off: c(84, 64, 56),
            g_mem: c(210, 160, 132), g_disk: c(116, 194, 172), g_net: c(228, 178, 92), g_gpu: c(156, 160, 214),
        }
    }
}

impl Pal {
    /// палитра для всего, что лежит на какао: док, боковая панель, игровая панель
    pub fn on_cocoa(&self) -> Pal {
        let ac = self.glow;
        Pal { dark: true, bg: self.side, card: self.side, surface: self.side_in, hover: self.side_hover, press: self.side_in, ink: self.on_side, muted: self.side_muted,
              faint: self.side_muted.mix(self.side, 0.12), line: self.side_in, chip: self.side_in, off: self.side_in.mix(self.on_side, 0.12), sel: self.side_in, accent: ac, on_accent: self.nav_dark(),
              // какао тёмное и в светлой теме: выбранная вкладка и цвета «хорошо», «осторожно», «плохо» нужны светлые
              nav: Rgba::rgb(247, 232, 224), on_nav: Rgba::rgb(58, 37, 31), ok: Rgba::rgb(136, 214, 182), warn: Rgba::rgb(232, 172, 84), danger: Rgba::rgb(250, 162, 153), ..*self }
    }
    fn nav_dark(&self) -> Rgba { Rgba::rgb(74, 47, 40) }
    /// док одинаковый в обеих темах: какао со светлым рядом приложений
    pub fn dock(&self) -> (Rgba, Rgba) {
        if self.dark { (Rgba(42, 28, 24, 250), Rgba::rgb(62, 44, 38)) } else { (Rgba(74, 47, 40, 250), Rgba::rgb(98, 67, 58)) }
    }
}

pub struct Fonts {
    pub medium: FontRef<'static>,
    pub semibold: FontRef<'static>,
    pub bold: FontRef<'static>,
    pub extrabold: FontRef<'static>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum F { Medium, Semi, Bold, Extra }

static FONTS: OnceLock<Fonts> = OnceLock::new();

/// Medium, SemiBold, Bold, ExtraBold
pub static MANROPE: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Manrope-Medium.ttf"),
    include_bytes!("../assets/fonts/Manrope-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Manrope-Bold.ttf"),
    include_bytes!("../assets/fonts/Manrope-ExtraBold.ttf"),
];

pub fn fonts() -> &'static Fonts {
    FONTS.get_or_init(|| {
        let f = |b: &'static [u8]| FontRef::try_from_slice(b).expect("font");
        Fonts {
            medium: f(MANROPE[0]),
            semibold: f(MANROPE[1]),
            bold: f(MANROPE[2]),
            extrabold: f(MANROPE[3]),
        }
    })
}

fn font(f: F) -> &'static FontRef<'static> {
    let fs = fonts();
    match f { F::Medium => &fs.medium, F::Semi => &fs.semibold, F::Bold => &fs.bold, F::Extra => &fs.extrabold }
}

struct Glyph { w: i32, h: i32, ox: i32, oy: i32, cov: Vec<u8> }

thread_local! {
    static GLYPHS: RefCell<HashMap<(F, u16, u32, u8), Option<Glyph>>> = RefCell::new(HashMap::new());
}

/// Во сколько раз поправить высоту букв, чтобы верх строчных пришёлся на границу точек: у мелкого текста
/// иначе размыты верхние края. Ширина не меняется, вёрстка остаётся прежней.
fn snap_y(f: F, px: f32) -> f32 {
    static XH: OnceLock<[f32; 4]> = OnceLock::new();
    let xh = XH.get_or_init(|| [F::Medium, F::Semi, F::Bold, F::Extra].map(|f| {
        let fr = font(f);
        fr.outline_glyph(fr.glyph_id('x').with_scale(PxScale::from(1000.0))).map(|g| -g.px_bounds().min.y / 1000.0).unwrap_or(0.4)
    }))[f as usize] * px;
    if px > 40.0 || xh < 3.0 { 1.0 } else { (xh.round() / xh).clamp(0.9, 1.1) }
}

fn with_glyph<R>(f: F, id: GlyphId, px: f32, subx: u8, cb: impl FnOnce(Option<&Glyph>) -> R) -> R {
    let key = (f, id.0, (px * 4.0) as u32, subx);
    GLYPHS.with(|g| {
        let mut g = g.borrow_mut();
        if g.len() > 6000 { g.clear(); }
        let e = g.entry(key).or_insert_with(|| {
            let fr = font(f);
            let gl = id.with_scale_and_position(PxScale { x: px, y: px * snap_y(f, px) }, ab_glyph::point(subx as f32 / 4.0, 0.0));
            // тонкие штрихи мелкого текста чуть плотнее, крупный не трогаем
            let ink = 0.78 + 0.22 * ((px - 14.0) / 18.0).clamp(0.0, 1.0);
            fr.outline_glyph(gl).map(|og| {
                let b = og.px_bounds();
                let w = b.width() as i32;
                let h = b.height() as i32;
                let mut cov = vec![0u8; (w.max(0) * h.max(0)) as usize];
                og.draw(|x, y, c| {
                    let i = (y as i32 * w + x as i32) as usize;
                    if i < cov.len() { cov[i] = (c.clamp(0.0, 1.0).powf(ink) * 255.0).round() as u8; }
                });
                Glyph { w, h, ox: b.min.x as i32, oy: b.min.y as i32, cov }
            })
        });
        cb(e.as_ref())
    })
}

/// картинка с кэшем отмасштабированной копии
pub struct Img {
    pub pm: Pixmap,
    cache: RefCell<Option<(u32, u32, Pixmap)>>,
}

impl Img {
    pub fn new(pm: Pixmap) -> Self { Img { pm, cache: RefCell::new(None) } }
    pub fn png(bytes: &[u8]) -> Self { Img::new(Pixmap::decode_png(bytes).expect("png")) }
    pub fn w(&self) -> u32 { self.pm.width() }
    pub fn h(&self) -> u32 { self.pm.height() }
    fn scaled(&self, w: u32, h: u32) -> std::cell::Ref<'_, Option<(u32, u32, Pixmap)>> {
        let ok = matches!(&*self.cache.borrow(), Some((cw, ch, _)) if *cw == w && *ch == h);
        if !ok {
            let mut out = Pixmap::new(w.max(1), h.max(1)).unwrap();
            let (sx, sy) = (w as f32 / self.pm.width() as f32, h as f32 / self.pm.height() as f32);
            // большие уменьшения делаем в два шага, чтобы не было «лесенки»
            let q = if sx < 0.5 { tiny_skia::FilterQuality::Bicubic } else { tiny_skia::FilterQuality::Bilinear };
            if sx < 0.35 {
                let mw = (self.pm.width() as f32 * sx * 2.0).max(1.0) as u32;
                let mh = (self.pm.height() as f32 * sy * 2.0).max(1.0) as u32;
                let mut mid = Pixmap::new(mw, mh).unwrap();
                mid.draw_pixmap(0, 0, self.pm.as_ref(), &PixmapPaint { quality: q, ..Default::default() },
                    Transform::from_scale(mw as f32 / self.pm.width() as f32, mh as f32 / self.pm.height() as f32), None);
                out.draw_pixmap(0, 0, mid.as_ref(), &PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() },
                    Transform::from_scale(w as f32 / mw as f32, h as f32 / mh as f32), None);
            } else {
                out.draw_pixmap(0, 0, self.pm.as_ref(), &PixmapPaint { quality: q, ..Default::default() }, Transform::from_scale(sx, sy), None);
            }
            *self.cache.borrow_mut() = Some((w, h, out));
        }
        self.cache.borrow()
    }
}

pub struct Canvas {
    pub pm: Pixmap,
    pub s: f32,
    clip: Option<(f32, f32, f32, f32)>,
    /// маска обрезки и её прямоугольник в точках: нужна только фигурам на границе, живёт между кадрами
    mask: Option<((i32, i32, i32, i32), Mask)>,
    clip_stack: Vec<Option<(f32, f32, f32, f32)>>,
}

/// как рисовать фигуру при текущей обрезке
#[derive(Clone, Copy, PartialEq)]
enum Cut { Whole, Masked, Outside }

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.0, c.1, c.2, c.3);
    p.anti_alias = true;
    p
}

pub fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 { return None; }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// цвет с умноженной прозрачностью, если точка закрыта на долю k
fn premul(c: Rgba, k: f32) -> [u32; 4] {
    let a = c.3 as f32 * k;
    let m = |v: u8| (v as f32 * a / 255.0 + 0.5) as u32;
    [m(c.0), m(c.1), m(c.2), (a + 0.5) as u32]
}

/// положить цвет q поверх точек d: по два канала за одно умножение, деление на 255 точное, с округлением
fn over(d: &mut [u8], q: [u32; 4]) {
    let (inv, q) = (255 - q[3], q[0] | q[1] << 8 | q[2] << 16 | q[3] << 24);
    let mul = |v: u32| { let v = v * inv + 0x80_0080; ((v + (v >> 8 & 0xFF_00FF)) >> 8) & 0xFF_00FF };
    for d in d.chunks_exact_mut(4) {
        let v = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        d.copy_from_slice(&(q + mul(v & 0xFF_00FF) + (mul(v >> 8 & 0xFF_00FF) << 8)).to_le_bytes());
    }
}

impl Canvas {
    pub fn new(w: u32, h: u32, s: f32) -> Self {
        Canvas { pm: Pixmap::new(w.max(1), h.max(1)).unwrap(), s, clip: None, mask: None, clip_stack: Vec::new() }
    }
    pub fn pw(&self) -> u32 { self.pm.width() }
    pub fn ph(&self) -> u32 { self.pm.height() }
    /// размер в dp
    pub fn w(&self) -> f32 { self.pm.width() as f32 / self.s }
    pub fn h(&self) -> f32 { self.pm.height() as f32 / self.s }

    fn tf(&self) -> Transform { Transform::from_scale(self.s, self.s) }

    pub fn clear(&mut self, c: Rgba) {
        self.pm.fill(tiny_skia::Color::from_rgba8(c.0, c.1, c.2, c.3));
    }

    /// ограничить рисование прямоугольником (вложенно: пересечение с текущим)
    pub fn push_clip(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.clip_stack.push(self.clip);
        let r = match self.clip {
            Some((cx, cy, cw, ch)) => {
                let x0 = x.max(cx);
                let y0 = y.max(cy);
                let x1 = (x + w).min(cx + cw);
                let y1 = (y + h).min(cy + ch);
                (x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
            }
            None => (x, y, w, h),
        };
        self.clip = Some(r);
    }

    pub fn pop_clip(&mut self) {
        self.clip = self.clip_stack.pop().unwrap_or_default();
    }

    /// точка вне обрезки: нарисованного там не видно
    pub fn hides(&self, x: f32, y: f32) -> bool {
        self.clip.is_some_and(|(cx, cy, cw, ch)| x < cx || y < cy || x >= cx + cw || y >= cy + ch)
    }

    /// Точки, которые обрезка оставляет видимыми (левый верх включая, правый низ исключая)
    fn clip_px(&self) -> (i32, i32, i32, i32) {
        let (pw, ph) = (self.pm.width() as i32, self.pm.height() as i32);
        let Some((x, y, w, h)) = self.clip else { return (0, 0, pw, ph) };
        let e = |v: f32, m: i32| ((v * self.s).round() as i32).clamp(0, m);
        (e(x, pw), e(y, ph), e(x + w, pw), e(y + h, ph))
    }

    /// Маска во всё окно замедляет каждую фигуру в разы, поэтому готовим её, только если фигуру (границы в точках) и правда режет
    fn cut(&mut self, l: f32, t: f32, r: f32, b: f32) -> Cut {
        if self.clip.is_none() { return Cut::Whole; }
        let k @ (x0, y0, x1, y1) = self.clip_px();
        if x1 <= x0 || y1 <= y0 || r <= x0 as f32 || b <= y0 as f32 || l >= x1 as f32 || t >= y1 as f32 { return Cut::Outside; }
        let (pw, ph) = (self.pm.width(), self.pm.height());
        // край окна режет и без маски
        if (l >= x0 as f32 || x0 == 0) && (t >= y0 as f32 || y0 == 0) && (r <= x1 as f32 || x1 == pw as i32) && (b <= y1 as f32 || y1 == ph as i32) { return Cut::Whole; }
        if !matches!(&self.mask, Some((m, v)) if *m == k && v.width() == pw && v.height() == ph) {
            let Some(mut m) = Mask::new(pw, ph) else { return Cut::Outside };
            for row in m.data_mut()[y0 as usize * pw as usize..y1 as usize * pw as usize].chunks_exact_mut(pw as usize) { row[x0 as usize..x1 as usize].fill(255); }
            self.mask = Some((k, m));
        }
        Cut::Masked
    }

    /// границы фигуры в точках с запасом grow (dp) на толщину линии и точкой на сглаживание
    fn cut_path(&mut self, p: &tiny_skia::Path, grow: f32) -> Cut {
        let (b, s) = (p.bounds(), self.s);
        self.cut((b.left() - grow) * s - 1.0, (b.top() - grow) * s - 1.0, (b.right() + grow) * s + 1.0, (b.bottom() + grow) * s + 1.0)
    }

    fn fill(&mut self, p: &tiny_skia::Path, c: Rgba, rule: FillRule) {
        let cut = self.cut_path(p, 0.0);
        if cut == Cut::Outside { return; }
        let tf = self.tf();
        self.pm.fill_path(p, &paint(c), rule, tf, self.mask.as_ref().filter(|_| cut == Cut::Masked).map(|m| &m.1));
    }

    fn stroke(&mut self, p: &tiny_skia::Path, c: Rgba, st: &tiny_skia::Stroke) {
        // острый угол выступает дальше половины толщины
        let cut = self.cut_path(p, st.width * st.miter_limit.max(1.0) / 2.0);
        if cut == Cut::Outside { return; }
        let tf = self.tf();
        self.pm.stroke_path(p, &paint(c), st, tf, self.mask.as_ref().filter(|_| cut == Cut::Masked).map(|m| &m.1));
    }

    /// готовая картинка точка в точку
    fn put(&mut self, pm: &Pixmap, x: i32, y: i32, opacity: f32) {
        let cut = self.cut(x as f32, y as f32, (x + pm.width() as i32) as f32, (y + pm.height() as i32) as f32);
        if cut == Cut::Outside { return; }
        self.pm.draw_pixmap(x, y, pm.as_ref(), &PixmapPaint { opacity, ..Default::default() }, Transform::identity(), self.mask.as_ref().filter(|_| cut == Cut::Masked).map(|m| &m.1));
    }

    pub fn clip_rect_phys(&self) -> (i32, i32, i32, i32) {
        match self.clip {
            Some((x, y, w, h)) => ((x * self.s).floor() as i32, (y * self.s).floor() as i32,
                                   ((x + w) * self.s).ceil() as i32, ((y + h) * self.s).ceil() as i32),
            None => (0, 0, self.pm.width() as i32, self.pm.height() as i32),
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgba) { self.rrect(x, y, w, h, 0.0, c); }

    /// Скруглённый прямоугольник: из них состоит почти весь интерфейс, поэтому без общего растеризатора.
    /// Середина заливается сплошь, доля закрытой точки считается только на кромке
    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        if c.3 == 0 || !(w > 0.0 && h > 0.0) { return; }
        let s = self.s;
        let (l, t, rt, b) = (x * s, y * s, (x + w) * s, (y + h) * s);
        let r = (r * s).min((rt - l) / 2.0).min((b - t) / 2.0).max(0.0);
        let (x0, y0, x1, y1) = self.clip_px();
        let (x0, y0, x1, y1) = (x0.max(l.floor() as i32), y0.max(t.floor() as i32), x1.min(rt.ceil() as i32), y1.min(b.ceil() as i32));
        if x1 <= x0 || y1 <= y0 { return; }
        let pw = self.pm.width() as usize;
        let src = |k: f32| premul(c, k);
        let full = src(1.0);
        let solid = full.map(|v| v as u8);
        for (py, row) in (y0..y1).zip(self.pm.data_mut()[y0 as usize * pw * 4..].chunks_exact_mut(pw * 4)) {
            let cy = py as f32 + 0.5;
            let ky = (b.min(py as f32 + 1.0) - t.max(py as f32)).clamp(0.0, 1.0);
            // насколько строка зашла в скругление и где на ней начинается сплошная середина
            let dy = (t + r - cy).max(cy - (b - r)).max(0.0);
            let inset = if dy > 0.0 { r - (r * r - (dy + 0.5).powi(2)).max(0.0).sqrt() + 1.0 } else { 0.0 };
            let m0 = ((l + inset).ceil() as i32).clamp(x0, x1);
            let m1 = ((rt - inset).floor() as i32).clamp(m0, x1);
            let mut edge = |row: &mut [u8], px: i32| {
                let cx = px as f32 + 0.5;
                let dx = (l + r - cx).max(cx - (rt - r)).max(0.0);
                let k = if dx > 0.0 && dy > 0.0 { (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) }
                    else { (rt.min(px as f32 + 1.0) - l.max(px as f32)).clamp(0.0, 1.0) * ky };
                if k > 0.0 { over(&mut row[px as usize * 4..][..4], src(k)); }
            };
            for px in (x0..m0).chain(m1..x1) { edge(row, px); }
            let mid = &mut row[m0 as usize * 4..m1 as usize * 4];
            if ky >= 1.0 && full[3] == 255 { for d in mid.chunks_exact_mut(4) { d.copy_from_slice(&solid); } } else { over(mid, src(ky)); }
        }
    }

    pub fn rrect_stroke(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Rgba) {
        if let Some(p) = rrect_path(x, y, w, h, r) {
            let st = tiny_skia::Stroke { width, ..Default::default() };
            self.stroke(&p, c, &st);
        }
    }

    /// Мягкая тень под карточкой: плотность плавно падает с расстоянием до её края
    pub fn shadow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32, col: Rgba, a: u8) {
        if !(w > 0.0 && h > 0.0) { return; }
        let s = self.s;
        // тень чуть ниже карточки, а гаснуть начинает на столько же внутри себя: снизу не остаётся ровной полосы
        let (sp, k) = (spread * s, spread * 0.35 * s);
        let (l, t, rt, b) = (x * s, y * s + k, (x + w) * s, (y + h) * s + k);
        let r = (r * s).min((rt - l) / 2.0).min((b - t) / 2.0).max(0.0);
        let col = col.a((a as f32 * 0.74) as u8);
        const N: usize = 128;
        let tone: [[u32; 4]; N + 1] = std::array::from_fn(|i| premul(col, (1.0 - i as f32 / N as f32).powf(1.8)));
        let at = |d: f32| tone[(((d + k) / (sp + k)).clamp(0.0, 1.0) * N as f32) as usize];
        let (x0, y0, x1, y1) = self.clip_px();
        let (x0, y0, x1, y1) = (x0.max((l - sp).floor() as i32), y0.max((t - sp).floor() as i32), x1.min((rt + sp).ceil() as i32), y1.min((b + sp).ceil() as i32));
        if x1 <= x0 || y1 <= y0 { return; }
        let pw = self.pm.width() as usize;
        let m = r.max(k);
        let m0 = ((l + m).ceil() as i32).clamp(x0, x1);
        let m1 = ((rt - m).floor() as i32).clamp(m0, x1);
        for (py, row) in (y0..y1).zip(self.pm.data_mut()[y0 as usize * pw * 4..].chunks_exact_mut(pw * 4)) {
            let cy = py as f32 + 0.5;
            let qy = (t - cy).max(cy - b) + r;
            for px in (x0..m0).chain(m1..x1) {
                let cx = px as f32 + 0.5;
                let qx = (l - cx).max(cx - rt) + r;
                let d = qx.max(qy).min(0.0) + (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() - r;
                over(&mut row[px as usize * 4..][..4], at(d));
            }
            over(&mut row[m0 as usize * 4..m1 as usize * 4], at(qy - r));
        }
    }

    /// тень только вокруг карточки: под непрозрачной её всё равно не видно
    pub fn shadow_around(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32, col: Rgba, a: u8) {
        let Some(hole) = rrect_path(x + 1.0, y + 1.0, w - 2.0, h - 2.0, r) else { return };
        let steps = 9;
        for i in 0..steps {
            let t = (i + 1) as f32 / steps as f32;
            let e = spread * t;
            let alpha = ((a as f32) * (1.0 - t).powf(1.7) / 2.6) as u8;
            if alpha == 0 { continue; }
            let Some(p) = rrect_path(x - e, y - e + spread * 0.35, w + 2.0 * e, h + 2.0 * e, r + e) else { continue };
            let mut b = PathBuilder::new();
            b.push_path(&p);
            b.push_path(&hole);
            if let Some(p) = b.finish() { self.fill(&p, col.a(alpha), FillRule::EvenOdd); }
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgba) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            self.fill(&p, c, FillRule::Winding);
        }
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, c: Rgba) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            let st = tiny_skia::Stroke { width, ..Default::default() };
            self.stroke(&p, c, &st);
        }
    }

    /// дуга (для круговых индикаторов), углы в радианах от «12 часов» по часовой
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, width: f32, c: Rgba) {
        let mut pb = PathBuilder::new();
        let n = (((a1 - a0).abs() * r / 3.0) as usize).clamp(4, 200);
        for i in 0..=n {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            let (x, y) = (cx + r * a.sin(), cy - r * a.cos());
            if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
        }
        if let Some(p) = pb.finish() {
            let st = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
            self.stroke(&p, c, &st);
        }
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: Rgba) {
        self.polyline(&[(x0, y0), (x1, y1)], width, c);
    }

    pub fn polyline(&mut self, pts: &[(f32, f32)], width: f32, c: Rgba) {
        if pts.len() < 2 { return; }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] { pb.line_to(p.0, p.1); }
        if let Some(p) = pb.finish() {
            let st = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
            self.stroke(&p, c, &st);
        }
    }

    /// закрашенная область под графиком (pts слева направо, низ = base)
    pub fn area(&mut self, pts: &[(f32, f32)], base: f32, c: Rgba) {
        if pts.len() < 2 { return; }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, base);
        for p in pts { pb.line_to(p.0, p.1); }
        pb.line_to(pts[pts.len() - 1].0, base);
        pb.close();
        if let Some(p) = pb.finish() {
            self.fill(&p, c, FillRule::Winding);
        }
    }

    pub fn path_fill(&mut self, p: &tiny_skia::Path, c: Rgba) {
        self.fill(p, c, FillRule::Winding);
    }

    /// прозрачность и сдвиг всего кадра по вертикали (анимации появления окон-«слоёв»);
    /// alpha 0..1, dy в dp: >0 — вниз
    pub fn fade_shift(&mut self, alpha: f32, dy: f32) {
        let w = self.pm.width() as usize * 4;
        let h = self.pm.height() as usize;
        let d = self.pm.data_mut();
        let sh = (dy * self.s).round() as isize;
        if sh > 0 {
            let sh = (sh as usize).min(h);
            d.copy_within(0..(h - sh) * w, sh * w);
            d[..sh * w].fill(0);
        } else if sh < 0 {
            let sh = ((-sh) as usize).min(h);
            d.copy_within(sh * w..h * w, 0);
            d[(h - sh) * w..].fill(0);
        }
        if alpha < 0.999 {
            let k = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
            for b in d.iter_mut() { *b = ((*b as u32 * k) >> 8) as u8; }
        }
    }

    /// залить всё, кроме скруглённого «окошка» (затемнение с подсветкой)
    /// закрасить уголки прямоугольника снаружи скругления (обрезать содержимое карточки по её форме)
    pub fn corners(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        for (cx, cy, sx, sy) in [(x, y, 1.0, 1.0), (x + w, y, -1.0, 1.0), (x, y + h, 1.0, -1.0), (x + w, y + h, -1.0, -1.0)] {
            let k = 0.5523 * r;
            let mut pb = PathBuilder::new();
            pb.move_to(cx, cy);
            pb.line_to(cx + sx * r, cy);
            pb.cubic_to(cx + sx * (r - k), cy, cx, cy + sy * (r - k), cx, cy + sy * r);
            pb.close();
            if let Some(p) = pb.finish() { self.path_fill(&p, c); }
        }
    }

    pub fn fill_except(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        let (cw, ch) = (self.w(), self.h());
        let Some(hole) = rrect_path(x, y, w, h, r) else { self.rect(0.0, 0.0, cw, ch, c); return };
        let mut pb = PathBuilder::new();
        pb.push_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, cw, ch).unwrap());
        pb.push_path(&hole);
        let Some(path) = pb.finish() else { return };
        self.fill(&path, c, FillRule::EvenOdd);
    }

    pub fn path_stroke(&mut self, p: &tiny_skia::Path, width: f32, c: Rgba) {
        let st = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
        self.stroke(p, c, &st);
    }

    /// картинка, вписанная в прямоугольник (dp); opacity 0..1
    pub fn image(&mut self, img: &Img, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        let pw = (w * self.s).round().max(1.0) as u32;
        let ph = (h * self.s).round().max(1.0) as u32;
        let px = (x * self.s).round() as i32;
        let py = (y * self.s).round() as i32;
        if pw == img.w() && ph == img.h() {
            self.put(&img.pm, px, py, opacity);
            return;
        }
        let sc = img.scaled(pw, ph);
        if let Some((_, _, spm)) = sc.as_ref() {
            self.put(spm, px, py, opacity);
        }
    }

    /// картинка со скруглёнными углами, заполняет прямоугольник целиком (лишнее обрезается)
    pub fn image_round(&mut self, img: &Img, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let k = (w / img.w() as f32).max(h / img.h() as f32);
        let (dw, dh) = (img.w() as f32 * k, img.h() as f32 * k);
        let (cw, ch) = (((w * self.s).round() as u32).max(1), ((h * self.s).round() as u32).max(1));
        let Some(mut tmp) = Pixmap::new(cw, ch) else { return };
        let (sw, sh) = ((dw * self.s).round().max(1.0), (dh * self.s).round().max(1.0));
        if let Some((_, _, spm)) = img.scaled(sw as u32, sh as u32).as_ref() {
            tmp.draw_pixmap(((cw as f32 - sw) / 2.0).round() as i32, ((ch as f32 - sh) / 2.0).round() as i32, spm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        let mut m = Mask::new(cw, ch).unwrap();
        if let Some(p) = rrect_path(0.0, 0.0, cw as f32, ch as f32, r * self.s) { m.fill_path(&p, FillRule::Winding, true, Transform::identity()); }
        tmp.apply_mask(&m);
        self.put(&tmp, (x * self.s).round() as i32, (y * self.s).round() as i32, 1.0);
    }

    /// картинка с произвольным преобразованием (для питомца: отражение, сжатие)
    pub fn image_tf(&mut self, img: &Img, tf_dp: Transform, opacity: f32) {
        let tf = tf_dp.post_scale(self.s, self.s);
        let p = PixmapPaint { opacity, quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        let cut = self.cut(f32::MIN, f32::MIN, f32::MAX, f32::MAX);
        if cut == Cut::Outside { return; }
        self.pm.draw_pixmap(0, 0, img.pm.as_ref(), &p, tf, self.mask.as_ref().filter(|_| cut == Cut::Masked).map(|m| &m.1));
    }

    // ---------- текст ----------

    pub fn text_width(&self, f: F, size: f32, text: &str) -> f32 {
        let sf = font(f).as_scaled(PxScale::from(size));
        let mut w = 0.0;
        let mut prev = None;
        for ch in text.chars() {
            let id = sf.glyph_id(ch);
            if let Some(p) = prev { w += sf.kern(p, id); }
            w += sf.h_advance(id);
            prev = Some(id);
        }
        w
    }

    /// текст, y = базовая линия; возвращает ширину в dp
    pub fn text(&mut self, f: F, size: f32, x: f32, y: f32, c: Rgba, text: &str) -> f32 {
        let ps = size * self.s;
        let sf = font(f).as_scaled(PxScale::from(ps));
        let mut px = x * self.s;
        let py = (y * self.s).round() as i32;
        let start = px;
        let (cx0, cy0, cx1, cy1) = self.clip_rect_phys();
        let (cx0, cy0) = (cx0.max(0), cy0.max(0));
        let (cx1, cy1) = (cx1.min(self.pm.width() as i32), cy1.min(self.pm.height() as i32));
        let w = self.pm.width() as i32;
        let data = self.pm.data_mut();
        let ca = c.3 as u32;
        let mut prev = None;
        for ch in text.chars() {
            let id = sf.glyph_id(ch);
            if let Some(p) = prev { px += sf.kern(p, id); }
            let ix = px.floor();
            let subx = ((px - ix) * 4.0) as u8;
            if px / self.s > (cx1 as f32 / self.s) + 4.0 { break; }
            with_glyph(f, id, ps, subx, |g| {
                if let Some(g) = g {
                    let gx0 = ix as i32 + g.ox;
                    let gy0 = py + g.oy;
                    for gy in 0..g.h {
                        let yy = gy0 + gy;
                        if yy < cy0 || yy >= cy1 { continue; }
                        let row = (gy * g.w) as usize;
                        for gx in 0..g.w {
                            let xx = gx0 + gx;
                            if xx < cx0 || xx >= cx1 { continue; }
                            let cov = g.cov[row + gx as usize] as u32;
                            if cov == 0 { continue; }
                            let a = cov * ca / 255;
                            let i = ((yy * w + xx) * 4) as usize;
                            let inv = 255 - a;
                            data[i] = ((c.0 as u32 * a + data[i] as u32 * inv) / 255) as u8;
                            data[i + 1] = ((c.1 as u32 * a + data[i + 1] as u32 * inv) / 255) as u8;
                            data[i + 2] = ((c.2 as u32 * a + data[i + 2] as u32 * inv) / 255) as u8;
                            data[i + 3] = ((255 * a + data[i + 3] as u32 * inv) / 255) as u8;
                        }
                    }
                }
            });
            px += sf.h_advance(id);
            prev = Some(id);
        }
        (px - start) / self.s
    }

    pub fn text_center(&mut self, f: F, size: f32, cx: f32, y: f32, c: Rgba, t: &str) {
        let w = self.text_width(f, size, t);
        self.text(f, size, cx - w / 2.0, y, c, t);
    }

    pub fn text_right(&mut self, f: F, size: f32, rx: f32, y: f32, c: Rgba, t: &str) {
        let w = self.text_width(f, size, t);
        self.text(f, size, rx - w, y, c, t);
    }

    /// текст, обрезанный многоточием по ширине
    pub fn text_fit(&mut self, f: F, size: f32, x: f32, y: f32, maxw: f32, c: Rgba, t: &str) -> f32 {
        let s = self.ellipsize(f, size, t, maxw);
        self.text(f, size, x, y, c, &s)
    }

    pub fn ellipsize(&self, f: F, size: f32, t: &str, maxw: f32) -> String {
        if self.text_width(f, size, t) <= maxw { return t.to_string(); }
        let chars: Vec<char> = t.chars().collect();
        let (mut lo, mut hi) = (0usize, chars.len());
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            let s: String = chars[..mid].iter().collect::<String>() + "…";
            if self.text_width(f, size, &s) <= maxw { lo = mid } else { hi = mid - 1 }
        }
        chars[..lo].iter().collect::<String>().trim_end().to_string() + "…"
    }

    pub fn wrap(&self, f: F, size: f32, text: &str, width: f32) -> Vec<String> {
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let mut cur = String::new();
            for word in para.split_whitespace() {
                let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if self.text_width(f, size, &cand) <= width || cur.is_empty() {
                    cur = cand;
                } else {
                    lines.push(std::mem::take(&mut cur));
                    cur = word.to_string();
                }
            }
            lines.push(cur);
        }
        lines
    }
}

/// x-координата каждой позиции курсора в строке (для полей ввода)
pub fn caret_positions(f: F, size: f32, text: &str) -> Vec<f32> {
    let sf = font(f).as_scaled(PxScale::from(size));
    let mut out = vec![0.0];
    let mut w = 0.0;
    let mut prev = None;
    for ch in text.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev { w += sf.kern(p, id); }
        w += sf.h_advance(id);
        out.push(w);
        prev = Some(id);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// свой скруглённый прямоугольник не отличить от нарисованного библиотекой
    #[test]
    fn rrect_like_library() {
        for (x, y, w, h, r) in [(3.0, 4.0, 40.0, 30.0, 12.0), (3.3, 4.6, 41.2, 28.7, 9.0), (10.0, 10.0, 20.0, 20.0, 10.0), (5.4, 7.7, 50.0, 0.8, 0.0), (6.1, 5.2, 4.0, 44.0, 2.0), (-8.0, -5.5, 70.0, 40.0, 16.0)] {
            for c in [Rgba::rgb(74, 47, 40), Rgba(200, 90, 40, 90)] {
                let (mut a, mut b) = (Canvas::new(80, 80, 1.25), Canvas::new(80, 80, 1.25));
                for q in [&mut a, &mut b] { q.clear(Rgba::rgb(247, 241, 240)); }
                a.rrect(x, y, w, h, r, c);
                b.path_fill(&rrect_path(x, y, w, h, r).unwrap(), c);
                let d = a.pm.data().iter().zip(b.pm.data()).map(|(p, q)| p.abs_diff(*q)).max().unwrap();
                // библиотека различает 4 ступени по высоте, поэтому на кромке расходится до четверти
                assert!(d <= 52, "{x} {y} {w} {h} {r}: {d}");
            }
        }
    }

    /// тень плавно гаснет вниз от края карточки: без ровной полосы и без скачков
    #[test]
    fn shadow_fades() {
        let mut c = Canvas::new(150, 150, 1.25);
        c.shadow(20.0, 20.0, 60.0, 50.0, 12.0, 16.0, Rgba::rgb(74, 47, 40), 120);
        let a = |x: usize, y: usize| c.pm.data()[(y * 150 + x) * 4 + 3];
        let v: Vec<u8> = (88..116).map(|y| a(62, y)).collect();
        assert!(v[0] > 60 && v[27] == 0, "{v:?}");
        assert!(v.windows(2).all(|p| p[0] >= p[1] && p[0] - p[1] <= 12), "{v:?}");
        assert!(v.windows(5).all(|p| p[0] == 0 || p[0] > p[4] || p[0] < 4), "{v:?}");
    }

    /// обрезка оставляет внутри то же, что нарисовано без неё, а снаружи — ничего
    #[test]
    fn clip_keeps_picture() {
        let draw = |c: &mut Canvas| {
            let col = Rgba::rgb(200, 90, 40);
            for (x, y) in [(2.0, 3.0), (18.5, 14.2), (30.0, 33.3), (60.0, 60.0)] {
                c.rrect(x, y, 21.0, 13.0, 5.0, col);
                c.rrect_stroke(x + 1.0, y + 9.0, 17.0, 12.0, 4.0, 2.0, col.a(120));
                c.polyline(&[(x, y), (x + 9.0, y + 1.0), (x, y + 2.0)], 3.0, col);
            }
        };
        let (mut a, mut b) = (Canvas::new(100, 100, 1.25), Canvas::new(100, 100, 1.25));
        draw(&mut a);
        b.push_clip(8.0, 12.0, 40.0, 36.0);
        draw(&mut b);
        for (i, (p, q)) in a.pm.data().chunks(4).zip(b.pm.data().chunks(4)).enumerate() {
            let (x, y) = (i % 100, i / 100);
            if (10..60).contains(&x) && (15..60).contains(&y) { assert!(p.iter().zip(q).all(|(p, q)| p.abs_diff(*q) <= 1), "{x} {y}: {p:?} {q:?}"); } else { assert_eq!(q, [0; 4], "{x} {y}"); }
        }
    }

    #[test]
    fn nested_clip_comes_back() {
        let c = Rgba::rgb(255, 0, 0);
        let px = |c: &Canvas, x: usize, y: usize| c.pm.data()[(y * 40 + x) * 4 + 3];
        let mut a = Canvas::new(40, 40, 1.0);
        a.push_clip(0.0, 0.0, 20.0, 20.0);
        a.push_clip(10.0, 10.0, 30.0, 30.0);
        a.rect(0.0, 0.0, 40.0, 40.0, c);
        assert_eq!((px(&a, 5, 5), px(&a, 15, 15), px(&a, 25, 25)), (0, 255, 0));
        // мышь видит ровно то же, что глаз
        assert_eq!((a.hides(5.0, 5.0), a.hides(15.0, 15.0), a.hides(25.0, 25.0)), (true, false, true));
        a.pop_clip();
        a.rect(0.0, 0.0, 40.0, 40.0, c);
        assert_eq!((px(&a, 5, 5), px(&a, 25, 25)), (255, 0));
        a.pop_clip();
        a.rect(0.0, 0.0, 40.0, 40.0, c);
        assert_eq!(px(&a, 25, 25), 255);
        assert!(!a.hides(25.0, 25.0));
    }
}
