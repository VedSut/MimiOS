//! Отрисовка: tiny-skia для фигур и картинок, ab_glyph для текста.
//! Вся разметка задаётся в логических координатах 1280x720, холст сам масштабирует под окно.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Transform};

pub const LW: f32 = 1280.0;
pub const LH: f32 = 720.0;

#[derive(Clone, Copy)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self { Rgba(r, g, b, 255) }
    pub fn alpha(self, a: u8) -> Self { Rgba(self.0, self.1, self.2, a) }
}

pub const BG: Rgba = Rgba::rgb(243, 235, 233);
pub const CARD: Rgba = Rgba::rgb(255, 255, 255);
pub const INK: Rgba = Rgba::rgb(51, 33, 28);
pub const MUTED: Rgba = Rgba::rgb(126, 100, 92);
pub const ACCENT: Rgba = Rgba::rgb(203, 70, 115);
pub const CHIP: Rgba = Rgba::rgb(251, 227, 234);
pub const LINE: Rgba = Rgba::rgb(236, 222, 218);
pub const DANGER: Rgba = Rgba::rgb(190, 44, 52);
pub const DANGER_CHIP: Rgba = Rgba::rgb(253, 232, 226);
pub const OK: Rgba = Rgba::rgb(46, 170, 110);

pub struct Fonts {
    pub medium: FontRef<'static>,
    pub semibold: FontRef<'static>,
    pub bold: FontRef<'static>,
    pub extrabold: FontRef<'static>,
}

impl Fonts {
    pub fn load() -> Self {
        let f = |b: &'static [u8]| FontRef::try_from_slice(b).expect("font");
        Fonts {
            medium: f(include_bytes!("../assets/fonts/Manrope-Medium.ttf")),
            semibold: f(include_bytes!("../assets/fonts/Manrope-SemiBold.ttf")),
            bold: f(include_bytes!("../assets/fonts/Manrope-Bold.ttf")),
            extrabold: f(include_bytes!("../assets/fonts/Manrope-ExtraBold.ttf")),
        }
    }
}

pub struct Canvas {
    pub pm: Pixmap,
    pub s: f32,
    pub ox: f32,
    pub oy: f32,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        let w = w.max(1);
        let h = h.max(1);
        let s = (w as f32 / LW).min(h as f32 / LH);
        let ox = (w as f32 - LW * s) / 2.0;
        let oy = (h as f32 - LH * s) / 2.0;
        Canvas { pm: Pixmap::new(w, h).unwrap(), s, ox, oy }
    }

    pub fn width(&self) -> u32 { self.pm.width() }
    pub fn height(&self) -> u32 { self.pm.height() }

    /// физические координаты окна -> логические
    pub fn to_logical(&self, x: i32, y: i32) -> (f32, f32) {
        ((x as f32 - self.ox) / self.s, (y as f32 - self.oy) / self.s)
    }

    pub fn clear(&mut self, c: Rgba) {
        self.pm.fill(tiny_skia::Color::from_rgba8(c.0, c.1, c.2, c.3));
    }

    fn paint(c: Rgba) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color_rgba8(c.0, c.1, c.2, c.3);
        p.anti_alias = true;
        p
    }

    fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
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

    fn tf(&self) -> Transform {
        Transform::from_row(self.s, 0.0, 0.0, self.s, self.ox, self.oy)
    }

    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        if let Some(p) = Self::rrect_path(x, y, w, h, r) {
            let tf = self.tf();
            self.pm.fill_path(&p, &Self::paint(c), FillRule::Winding, tf, None);
        }
    }

    pub fn rrect_stroke(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Rgba) {
        if let Some(p) = Self::rrect_path(x, y, w, h, r) {
            let tf = self.tf();
            let mut st = tiny_skia::Stroke::default();
            st.width = width;
            self.pm.stroke_path(&p, &Self::paint(c), &st, tf, None);
        }
    }

    /// мягкая тень: несколько расширяющихся полупрозрачных слоёв
    pub fn soft_shadow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32, a: u8) {
        let steps = 10;
        for i in 0..steps {
            let t = (i + 1) as f32 / steps as f32;
            let e = spread * t;
            let alpha = ((a as f32) * (1.0 - t).powf(1.6) / 3.0) as u8;
            if alpha == 0 { continue; }
            self.rrect(x - e, y - e + spread * 0.45, w + 2.0 * e, h + 2.0 * e, r + e, Rgba(74, 47, 40, alpha));
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgba) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            let tf = self.tf();
            self.pm.fill_path(&p, &Self::paint(c), FillRule::Winding, tf, None);
        }
    }

    /// галочка внутри квадрата (x, y, size)
    pub fn check(&mut self, x: f32, y: f32, size: f32, c: Rgba) {
        let mut pb = PathBuilder::new();
        pb.move_to(x + size * 0.25, y + size * 0.52);
        pb.line_to(x + size * 0.43, y + size * 0.70);
        pb.line_to(x + size * 0.76, y + size * 0.32);
        if let Some(p) = pb.finish() {
            let tf = self.tf();
            let mut st = tiny_skia::Stroke::default();
            st.width = size * 0.13;
            st.line_cap = tiny_skia::LineCap::Round;
            st.line_join = tiny_skia::LineJoin::Round;
            self.pm.stroke_path(&p, &Self::paint(c), &st, tf, None);
        }
    }

    /// живая Mimi: ноги в точке (x, y), высота h; q — упругое сжатие по осям
    pub fn doll(&mut self, d: &crate::puppet::Puppet, x: f32, y: f32, h: f32, q: (f32, f32), m: &crate::puppet::Motion) {
        let u = h / 500.0 * self.s;
        let tf = Transform::from_translate(self.ox + x * self.s, self.oy + y * self.s).pre_scale(u * q.0, u * q.1).pre_translate(-d.size().0 / 2.0, -500.0);
        d.draw(&mut self.pm, tf, m, 1.0, None);
    }

    /// картинка уже отмасштабирована под текущий scale, рисуем в физических координатах
    pub fn image_phys(&mut self, img: &Pixmap, lx: f32, ly: f32) {
        let x = (self.ox + lx * self.s).round() as i32;
        let y = (self.oy + ly * self.s).round() as i32;
        self.pm.draw_pixmap(x, y, img.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }

    // ---------- текст ----------

    pub fn text_width(&self, font: &FontRef, size: f32, text: &str) -> f32 {
        let sf = font.as_scaled(PxScale::from(size));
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

    /// текст с базовой линией y (логические координаты); возвращает ширину
    pub fn text(&mut self, font: &FontRef, size: f32, x: f32, y: f32, c: Rgba, text: &str) -> f32 {
        let ps = size * self.s;
        let sf = font.as_scaled(PxScale::from(ps));
        let mut px = self.ox + x * self.s;
        let py = self.oy + y * self.s;
        let start = px;
        let (w, h) = (self.pm.width() as i32, self.pm.height() as i32);
        let data = self.pm.data_mut();
        let mut prev = None;
        for ch in text.chars() {
            let id = sf.glyph_id(ch);
            if let Some(p) = prev { px += sf.kern(p, id); }
            let g = id.with_scale_and_position(PxScale::from(ps), ab_glyph::point(px, py));
            if let Some(og) = font.outline_glyph(g) {
                let b = og.px_bounds();
                og.draw(|gx, gy, cov| {
                    let xx = b.min.x as i32 + gx as i32;
                    let yy = b.min.y as i32 + gy as i32;
                    if xx < 0 || yy < 0 || xx >= w || yy >= h { return; }
                    let a = cov.min(1.0) * (c.3 as f32 / 255.0);
                    if a <= 0.0 { return; }
                    let i = ((yy * w + xx) * 4) as usize;
                    let inv = 1.0 - a;
                    data[i] = (c.0 as f32 * a + data[i] as f32 * inv) as u8;
                    data[i + 1] = (c.1 as f32 * a + data[i + 1] as f32 * inv) as u8;
                    data[i + 2] = (c.2 as f32 * a + data[i + 2] as f32 * inv) as u8;
                    data[i + 3] = (255.0 * a + data[i + 3] as f32 * inv) as u8;
                });
            }
            px += sf.h_advance(id);
            prev = Some(id);
        }
        (px - start) / self.s
    }

    pub fn text_center(&mut self, font: &FontRef, size: f32, cx: f32, y: f32, c: Rgba, t: &str) {
        let w = self.text_width(font, size, t);
        self.text(font, size, cx - w / 2.0, y, c, t);
    }

    /// перенос по словам
    pub fn wrap(&self, font: &FontRef, size: f32, text: &str, width: f32) -> Vec<String> {
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let mut cur = String::new();
            for word in para.split_whitespace() {
                let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if self.text_width(font, size, &cand) <= width || cur.is_empty() {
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

    /// RGBA (premultiplied, на непрозрачном фоне = обычный) -> BGRA для GDI
    pub fn to_bgra(&self, out: &mut Vec<u8>) {
        let d = self.pm.data();
        out.resize(d.len(), 0);
        for (o, i) in out.chunks_exact_mut(4).zip(d.chunks_exact(4)) {
            o[0] = i[2];
            o[1] = i[1];
            o[2] = i[0];
            o[3] = 255;
        }
    }
}

/// масштабирование RGBA-картинки (для персонажа: один раз на каждый размер окна)
pub fn scale_image(src: &Pixmap, height: f32) -> Pixmap {
    let k = height / src.height() as f32;
    let w = ((src.width() as f32 * k).round() as u32).max(1);
    let h = (height.round() as u32).max(1);
    let mut out = Pixmap::new(w, h).unwrap();
    let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
    out.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::from_scale(k, k), None);
    out
}
