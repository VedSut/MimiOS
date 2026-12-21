//! Отрисовка всех окон MimiOS: tiny-skia для фигур и картинок, ab_glyph для текста (Manrope).
//! Координаты логические (dp), холст умножает их на масштаб DPI.

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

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
    /// поверхность групп настроек (на светлой теме — белая, на тёмной — чуть светлее фона)
    pub surface: Rgba,
}

pub const LIGHT: Pal = Pal {
    dark: false,
    bg: Rgba::rgb(243, 242, 249),
    card: Rgba::rgb(255, 255, 255),
    hover: Rgba::rgb(240, 238, 251),
    press: Rgba::rgb(228, 225, 250),
    ink: Rgba::rgb(36, 27, 41),
    muted: Rgba::rgb(102, 92, 112),
    faint: Rgba::rgb(160, 152, 170),
    accent: Rgba::rgb(92, 84, 230),
    on_accent: Rgba::rgb(255, 255, 255),
    chip: Rgba::rgb(234, 232, 252),
    line: Rgba::rgb(228, 226, 240),
    pink: Rgba::rgb(232, 106, 146),
    danger: Rgba::rgb(222, 64, 92),
    ok: Rgba::rgb(40, 164, 104),
    warn: Rgba::rgb(226, 150, 40),
    sel: Rgba::rgb(226, 223, 253),
    shadow: Rgba::rgb(70, 60, 140),
    glass: Rgba(250, 249, 255, 246),
    voice: Rgba::rgb(78, 52, 46),
    on_voice: Rgba::rgb(252, 243, 234),
    surface: Rgba::rgb(255, 255, 255),
};

pub const DARK: Pal = Pal {
    dark: true,
    bg: Rgba::rgb(22, 21, 30),
    card: Rgba::rgb(33, 31, 45),
    hover: Rgba::rgb(44, 41, 60),
    press: Rgba::rgb(54, 50, 76),
    ink: Rgba::rgb(242, 237, 244),
    muted: Rgba::rgb(166, 158, 176),
    faint: Rgba::rgb(108, 105, 130),
    accent: Rgba::rgb(132, 122, 255),
    on_accent: Rgba::rgb(255, 255, 255),
    chip: Rgba::rgb(52, 47, 84),
    line: Rgba::rgb(50, 47, 66),
    pink: Rgba::rgb(240, 122, 160),
    danger: Rgba::rgb(240, 94, 118),
    ok: Rgba::rgb(70, 200, 130),
    warn: Rgba::rgb(240, 170, 60),
    sel: Rgba::rgb(58, 52, 100),
    shadow: Rgba::rgb(0, 0, 0),
    glass: Rgba(30, 28, 42, 246),
    voice: Rgba::rgb(246, 232, 218),
    on_voice: Rgba::rgb(70, 46, 40),
    surface: Rgba::rgb(31, 29, 41),
};

pub struct Fonts {
    pub medium: FontRef<'static>,
    pub semibold: FontRef<'static>,
    pub bold: FontRef<'static>,
    pub extrabold: FontRef<'static>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum F { Medium, Semi, Bold, Extra }

static FONTS: OnceLock<Fonts> = OnceLock::new();

pub fn fonts() -> &'static Fonts {
    FONTS.get_or_init(|| {
        let f = |b: &'static [u8]| FontRef::try_from_slice(b).expect("font");
        Fonts {
            medium: f(include_bytes!("../assets/fonts/Manrope-Medium.ttf")),
            semibold: f(include_bytes!("../assets/fonts/Manrope-SemiBold.ttf")),
            bold: f(include_bytes!("../assets/fonts/Manrope-Bold.ttf")),
            extrabold: f(include_bytes!("../assets/fonts/Manrope-ExtraBold.ttf")),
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

fn with_glyph<R>(f: F, id: GlyphId, px: f32, subx: u8, cb: impl FnOnce(Option<&Glyph>) -> R) -> R {
    let key = (f, id.0, (px * 4.0) as u32, subx);
    GLYPHS.with(|g| {
        let mut g = g.borrow_mut();
        if g.len() > 6000 { g.clear(); }
        let e = g.entry(key).or_insert_with(|| {
            let fr = font(f);
            let gl = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(subx as f32 / 4.0, 0.0));
            fr.outline_glyph(gl).map(|og| {
                let b = og.px_bounds();
                let w = b.width() as i32;
                let h = b.height() as i32;
                let mut cov = vec![0u8; (w.max(0) * h.max(0)) as usize];
                og.draw(|x, y, c| {
                    let i = (y as i32 * w + x as i32) as usize;
                    if i < cov.len() { cov[i] = (c.min(1.0) * 255.0) as u8; }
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
    mask: Option<Mask>,
    clip_stack: Vec<Option<(f32, f32, f32, f32)>>,
}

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
        self.set_clip(Some(r));
    }

    /// текущая маска обрезки (для прямого вывода картинок в pm)
    pub fn clip_mask(&self) -> Option<Mask> { self.mask.clone() }

    pub fn pop_clip(&mut self) {
        let c = self.clip_stack.pop().flatten();
        self.set_clip(c);
    }

    fn set_clip(&mut self, c: Option<(f32, f32, f32, f32)>) {
        self.clip = c;
        self.mask = c.and_then(|(x, y, w, h)| {
            let mut m = Mask::new(self.pm.width(), self.pm.height())?;
            let r = Rect::from_xywh(x * self.s, y * self.s, w.max(0.01) * self.s, h.max(0.01) * self.s)?;
            m.fill_path(&PathBuilder::from_rect(r), FillRule::Winding, false, Transform::identity());
            Some(m)
        });
    }

    pub fn clip_rect_phys(&self) -> (i32, i32, i32, i32) {
        match self.clip {
            Some((x, y, w, h)) => ((x * self.s).floor() as i32, (y * self.s).floor() as i32,
                                   ((x + w) * self.s).ceil() as i32, ((y + h) * self.s).ceil() as i32),
            None => (0, 0, self.pm.width() as i32, self.pm.height() as i32),
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
        if let Some(r) = Rect::from_xywh(x, y, w, h) {
            let tf = self.tf();
            self.pm.fill_rect(r, &paint(c), tf, self.mask.as_ref());
        }
    }

    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        if c.3 == 0 { return; }
        if let Some(p) = rrect_path(x, y, w, h, r) {
            let tf = self.tf();
            self.pm.fill_path(&p, &paint(c), FillRule::Winding, tf, self.mask.as_ref());
        }
    }

    pub fn rrect_stroke(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Rgba) {
        if let Some(p) = rrect_path(x, y, w, h, r) {
            let tf = self.tf();
            let st = tiny_skia::Stroke { width, ..Default::default() };
            self.pm.stroke_path(&p, &paint(c), &st, tf, self.mask.as_ref());
        }
    }

    /// мягкая тень под карточкой
    pub fn shadow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32, col: Rgba, a: u8) {
        let steps = 9;
        for i in 0..steps {
            let t = (i + 1) as f32 / steps as f32;
            let e = spread * t;
            let alpha = ((a as f32) * (1.0 - t).powf(1.7) / 2.6) as u8;
            if alpha == 0 { continue; }
            self.rrect(x - e, y - e + spread * 0.35, w + 2.0 * e, h + 2.0 * e, r + e, col.a(alpha));
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgba) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            let tf = self.tf();
            self.pm.fill_path(&p, &paint(c), FillRule::Winding, tf, self.mask.as_ref());
        }
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, c: Rgba) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            let tf = self.tf();
            let st = tiny_skia::Stroke { width, ..Default::default() };
            self.pm.stroke_path(&p, &paint(c), &st, tf, self.mask.as_ref());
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
            let tf = self.tf();
            let st = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
            self.pm.stroke_path(&p, &paint(c), &st, tf, self.mask.as_ref());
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
            let tf = self.tf();
            let st = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
            self.pm.stroke_path(&p, &paint(c), &st, tf, self.mask.as_ref());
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
            let tf = self.tf();
            self.pm.fill_path(&p, &paint(c), FillRule::Winding, tf, self.mask.as_ref());
        }
    }

    pub fn path_fill(&mut self, p: &tiny_skia::Path, c: Rgba) {
        let tf = self.tf();
        self.pm.fill_path(p, &paint(c), FillRule::Winding, tf, self.mask.as_ref());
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
    pub fn fill_except(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        let (cw, ch) = (self.w(), self.h());
        let Some(hole) = rrect_path(x, y, w, h, r) else { self.rect(0.0, 0.0, cw, ch, c); return };
        let mut pb = PathBuilder::new();
        pb.push_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, cw, ch).unwrap());
        pb.push_path(&hole);
        let Some(path) = pb.finish() else { return };
        let tf = self.tf();
        self.pm.fill_path(&path, &paint(c), FillRule::EvenOdd, tf, self.mask.as_ref());
    }

    pub fn path_stroke(&mut self, p: &tiny_skia::Path, width: f32, c: Rgba) {
        let tf = self.tf();
        let st = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
        self.pm.stroke_path(p, &paint(c), &st, tf, self.mask.as_ref());
    }

    /// картинка, вписанная в прямоугольник (dp); opacity 0..1
    pub fn image(&mut self, img: &Img, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        let pw = (w * self.s).round().max(1.0) as u32;
        let ph = (h * self.s).round().max(1.0) as u32;
        let px = (x * self.s).round() as i32;
        let py = (y * self.s).round() as i32;
        if pw == img.w() && ph == img.h() {
            let p = PixmapPaint { opacity, ..Default::default() };
            self.pm.draw_pixmap(px, py, img.pm.as_ref(), &p, Transform::identity(), self.mask.as_ref());
            return;
        }
        let sc = img.scaled(pw, ph);
        if let Some((_, _, spm)) = sc.as_ref() {
            let p = PixmapPaint { opacity, ..Default::default() };
            self.pm.draw_pixmap(px, py, spm.as_ref(), &p, Transform::identity(), self.mask.as_ref());
        }
    }

    /// картинка с произвольным преобразованием (для питомца: отражение, сжатие)
    pub fn image_tf(&mut self, img: &Img, tf_dp: Transform, opacity: f32) {
        let tf = tf_dp.post_scale(self.s, self.s);
        let p = PixmapPaint { opacity, quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        self.pm.draw_pixmap(0, 0, img.pm.as_ref(), &p, tf, self.mask.as_ref());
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
