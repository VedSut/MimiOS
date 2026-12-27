//! Отрисовка: tiny-skia для фигур и картинок, ab_glyph для текста.
//! Вся разметка задаётся в логических координатах 1280x720, холст сам масштабирует под окно.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use std::cell::RefCell;
use std::collections::HashMap;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Transform};

pub const LW: f32 = 1280.0;
pub const LH: f32 = 720.0;

#[derive(Clone, Copy)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self { Rgba(r, g, b, 255) }
    pub fn alpha(self, a: u8) -> Self { Rgba(self.0, self.1, self.2, a) }
}

// палитра «Какао»: светлая тема Pal из apps/mimi/src/gfx.rs с акцентом «Малина»
pub const BG: Rgba = Rgba::rgb(247, 241, 240);
pub const CARD: Rgba = Rgba::rgb(255, 255, 255);
/// плашка внутри карточки: строка списка, поле ввода
pub const WELL: Rgba = Rgba::rgb(246, 238, 236);
pub const INK: Rgba = Rgba::rgb(51, 33, 28);
pub const MUTED: Rgba = Rgba::rgb(122, 96, 88);
/// контур пустой галочки, спокойный значок
pub const FAINT: Rgba = Rgba::rgb(140, 116, 108);
pub const ACCENT: Rgba = Rgba::rgb(185, 54, 101);
pub const CHIP: Rgba = Rgba::rgb(246, 229, 235);
/// большая карточка за Mimi
pub const HERO: Rgba = Rgba::rgb(255, 194, 209);
pub const LINE: Rgba = Rgba::rgb(240, 229, 227);
/// выключено или ещё впереди
pub const OFF: Rgba = Rgba::rgb(228, 213, 209);
pub const DANGER: Rgba = Rgba::rgb(196, 48, 56);
pub const DANGER_CHIP: Rgba = Rgba::rgb(253, 232, 226);
pub const OK: Rgba = Rgba::rgb(38, 116, 90);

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

struct Glyph { x: i32, y: i32, w: usize, cov: Vec<u8> }

thread_local! {
    /// буквы, уже переведённые в точки: шрифт, буква, размер и доли точки, поэтому картинка та же, что без запаса
    static GLYPHS: RefCell<HashMap<(usize, u16, u32, u32, u32), Option<Glyph>>> = RefCell::new(HashMap::new());
}

/// цвет с умноженной прозрачностью, если точка закрыта на долю k
fn premul(c: Rgba, k: f32) -> [u32; 4] {
    let a = c.3 as f32 * k;
    let m = |v: u8| (v as f32 * a / 255.0 + 0.5) as u32;
    [m(c.0), m(c.1), m(c.2), (a + 0.5) as u32]
}

/// Положить цвет q поверх точек d, деление на 255 точное, с округлением.
/// По четыре точки сразу: затемнение всего экрана — это миллионы точек
fn over(d: &mut [u8], q: [u32; 4]) {
    use std::arch::x86_64::*;
    let (inv, q) = (255 - q[3], q.map(|v| v as u8));
    let mut it = d.chunks_exact_mut(16);
    // SSE2 есть у любого 64-битного процессора
    unsafe {
        let (z, k, half, add) = (_mm_setzero_si128(), _mm_set1_epi16(inv as i16), _mm_set1_epi16(128), _mm_set1_epi32(i32::from_le_bytes(q)));
        let mul = |v| { let v = _mm_add_epi16(_mm_mullo_epi16(v, k), half); _mm_srli_epi16(_mm_add_epi16(v, _mm_srli_epi16(v, 8)), 8) };
        for d in &mut it {
            let v = _mm_loadu_si128(d.as_ptr() as _);
            let v = _mm_packus_epi16(mul(_mm_unpacklo_epi8(v, z)), mul(_mm_unpackhi_epi8(v, z)));
            _mm_storeu_si128(d.as_mut_ptr() as _, _mm_add_epi8(v, add));
        }
    }
    for (d, q) in it.into_remainder().iter_mut().zip(q.into_iter().cycle()) { let v = *d as u32 * inv + 128; *d = ((v + (v >> 8)) >> 8) as u8 + q; }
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

    /// Скруглённый прямоугольник: из них состоит почти весь интерфейс, поэтому без общего растеризатора.
    /// Середина заливается сплошь, доля закрытой точки считается только на кромке
    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        if c.3 == 0 || !(w > 0.0 && h > 0.0) { return; }
        let (s, ox, oy, pw) = (self.s, self.ox, self.oy, self.pm.width() as usize);
        let (l, t, rt, b) = (ox + x * s, oy + y * s, ox + (x + w) * s, oy + (y + h) * s);
        let r = (r * s).min((rt - l) / 2.0).min((b - t) / 2.0).max(0.0);
        let (x0, y0, x1, y1) = ((l.floor() as i32).max(0), (t.floor() as i32).max(0), (rt.ceil() as i32).min(pw as i32), (b.ceil() as i32).min(self.pm.height() as i32));
        if x1 <= x0 || y1 <= y0 { return; }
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
            let edge = |row: &mut [u8], px: i32| {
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
        if let Some(p) = Self::rrect_path(x, y, w, h, r) {
            let tf = self.tf();
            let mut st = tiny_skia::Stroke::default();
            st.width = width;
            self.pm.stroke_path(&p, &Self::paint(c), &st, tf, None);
        }
    }

    /// Мягкая тень вокруг карточки: плотность плавно падает с расстоянием до её края.
    /// Под самой карточкой не рисуется: карточка непрозрачная, там её не видно
    pub fn soft_shadow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32, a: u8) {
        if !(w > 0.0 && h > 0.0) { return; }
        let (s, ox, oy, pw) = (self.s, self.ox, self.oy, self.pm.width() as usize);
        // тень чуть ниже карточки, а гаснуть начинает на столько же внутри себя: снизу не остаётся ровной полосы
        let (sp, k) = (spread * s, spread * 0.35 * s);
        let (l, t, rt, b) = (ox + x * s, oy + y * s + k, ox + (x + w) * s, oy + (y + h) * s + k);
        let r = (r * s).min((rt - l) / 2.0).min((b - t) / 2.0).max(0.0);
        let col = Rgba(74, 47, 40, (a as f32 * 0.74) as u8);
        const N: usize = 128;
        let tone: [[u32; 4]; N + 1] = std::array::from_fn(|i| premul(col, (1.0 - i as f32 / N as f32).powf(1.8)));
        let at = |d: f32| tone[(((d + k) / (sp + k)).clamp(0.0, 1.0) * N as f32) as usize];
        let (x0, y0, x1, y1) = (((l - sp).floor() as i32).max(0), ((t - sp).floor() as i32).max(0), ((rt + sp).ceil() as i32).min(pw as i32), ((b + sp).ceil() as i32).min(self.pm.height() as i32));
        if x1 <= x0 || y1 <= y0 { return; }
        let m = r.max(k);
        let m0 = ((l + m).ceil() as i32).clamp(x0, x1);
        let m1 = ((rt - m).floor() as i32).clamp(m0, x1);
        for (py, row) in (y0..y1).zip(self.pm.data_mut()[y0 as usize * pw * 4..].chunks_exact_mut(pw * 4)) {
            let cy = py as f32 + 0.5;
            let qy = (t - cy).max(cy - b) + r;
            // насколько строка вошла в карточку: в скруглении закрыта середина, ниже — вся ширина
            let deep = (cy - (t - k)).min(b - k - cy);
            let (m0, m1) = if deep > r + 1.0 { (((l + 2.0) as i32).clamp(x0, x1), ((rt - 2.0) as i32).clamp(x0, x1)) } else { (m0, m1) };
            for px in (x0..m0).chain(m1.max(m0)..x1) {
                let cx = px as f32 + 0.5;
                let qx = (l - cx).max(cx - rt) + r;
                let d = qx.max(qy).min(0.0) + (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() - r;
                over(&mut row[px as usize * 4..][..4], at(d));
            }
            if deep < 1.0 { over(&mut row[m0 as usize * 4..m1 as usize * 4], at(qy - r)); }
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
            let (ix, iy) = (px.floor(), py.floor());
            let key = (font.font_data().as_ptr() as usize, id.0, ps.to_bits(), (px - ix).to_bits(), (py - iy).to_bits());
            GLYPHS.with(|g| {
                let mut g = g.borrow_mut();
                // shortcut: переполненный запас стирается целиком, при тысячах разных букв на экране вытеснять по одной
                if g.len() > 6000 { g.clear(); }
                let g = g.entry(key).or_insert_with(|| font.outline_glyph(id.with_scale_and_position(PxScale::from(ps), ab_glyph::point(px - ix, py - iy))).map(|og| {
                    let b = og.px_bounds();
                    let gw = b.width() as usize;
                    let mut cov = vec![0u8; gw * b.height() as usize];
                    og.draw(|gx, gy, v| if let Some(c) = cov.get_mut(gy as usize * gw + gx as usize) { *c = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8; });
                    Glyph { x: b.min.x as i32, y: b.min.y as i32, w: gw, cov }
                }));
                let Some(g) = g else { return };
                let (gx, gy) = (ix as i32 + g.x, iy as i32 + g.y);
                for (k, cov) in g.cov.iter().enumerate() {
                    if *cov == 0 { continue; }
                    let (xx, yy) = (gx + (k % g.w) as i32, gy + (k / g.w) as i32);
                    if xx < 0 || yy < 0 || xx >= w || yy >= h { continue; }
                    over(&mut data[((yy * w + xx) * 4) as usize..][..4], premul(c, *cov as f32 / 255.0));
                }
            });
            px += sf.h_advance(id);
            prev = Some(id);
        }
        (px - start) / self.s
    }

    pub fn text_center(&mut self, font: &FontRef, size: f32, cx: f32, y: f32, c: Rgba, t: &str) {
        let w = self.text_width(font, size, t);
        self.text(font, size, cx - w / 2.0, y, c, t);
    }

    /// текст, обрезанный многоточием по ширине
    pub fn ellipsize(&self, font: &FontRef, size: f32, t: &str, maxw: f32) -> String {
        if self.text_width(font, size, t) <= maxw { return t.to_string(); }
        let mut t = t.to_string();
        while t.pop().is_some() && self.text_width(font, size, &format!("{}…", t.trim_end())) > maxw {}
        format!("{}…", t.trim_end())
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
            // целым числом: так компилятор переставляет сразу по нескольку точек
            let v = u32::from_le_bytes([i[0], i[1], i[2], i[3]]);
            o.copy_from_slice(&(v & 0xFF00 | (v & 0xFF) << 16 | v >> 16 & 0xFF | 0xFF00_0000).to_le_bytes());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(a: &Canvas, b: &Canvas) -> u8 { a.pm.data().iter().zip(b.pm.data()).map(|(p, q)| p.abs_diff(*q)).max().unwrap() }

    /// свой скруглённый прямоугольник не отличить от нарисованного библиотекой, и со сдвигом холста тоже
    #[test]
    fn rrect_like_library() {
        for (x, y, w, h, r) in [(3.0, 4.0, 400.0, 300.0, 120.0), (3.3, 4.6, 412.0, 287.0, 32.0), (100.0, 100.0, 200.0, 200.0, 100.0), (54.0, 77.0, 500.0, 5.0, 0.0), (61.0, 52.0, 40.0, 440.0, 20.0), (-2000.0, -2000.0, 5280.0, 4720.0, 0.0)] {
            for c in [Rgba::rgb(74, 47, 40), Rgba(200, 90, 40, 90)] {
                let (mut a, mut b) = (Canvas::new(320, 240), Canvas::new(320, 240));
                for q in [&mut a, &mut b] { q.clear(BG); }
                a.rrect(x, y, w, h, r, c);
                let tf = b.tf();
                b.pm.fill_path(&Canvas::rrect_path(x, y, w, h, r).unwrap(), &Canvas::paint(c), FillRule::Winding, tf, None);
                // библиотека различает 4 ступени по высоте, поэтому на кромке расходится до четверти
                assert!(diff(&a, &b) <= 52, "{x} {y} {w} {h} {r}: {}", diff(&a, &b));
            }
        }
    }

    /// тень плавно гаснет вниз от края карточки: без ровной полосы и без скачков
    #[test]
    fn shadow_fades() {
        let mut c = Canvas::new(1280, 720);
        c.soft_shadow(200.0, 200.0, 600.0, 300.0, 32.0, 22.0, 120);
        let v: Vec<u8> = (500..532).map(|y| c.pm.data()[(y * 1280 + 500) * 4 + 3]).collect();
        assert!(v[0] > 40 && v[31] == 0, "{v:?}");
        assert!(v.windows(2).all(|p| p[0] >= p[1] && p[0] - p[1] <= 8) && v.windows(5).all(|p| p[0] < 4 || p[0] > p[4]), "{v:?}");
    }

    /// буквы из запаса ложатся так же, как нарисованные заново
    #[test]
    fn text_like_direct() {
        let f = Fonts::load();
        for (font, size, x, y, c) in [(&f.medium, 14.0, 20.3, 60.7, MUTED), (&f.extrabold, 32.0, 21.0, 61.0, ACCENT.alpha(140)), (&f.medium, 14.0, -4.0, 60.7, INK)] {
            let (mut a, mut b) = (Canvas::new(960, 540), Canvas::new(960, 540));
            for q in [&mut a, &mut b] { q.clear(BG); }
            let t = "Щёлкни, Wi‑Fi 46%";
            a.text(font, size, x, y, c, t);
            let ps = PxScale::from(size * b.s);
            let sf = font.as_scaled(ps);
            let (mut px, mut prev) = (x * b.s, None);
            for ch in t.chars() {
                let id = sf.glyph_id(ch);
                if let Some(p) = prev { px += sf.kern(p, id); }
                if let Some(g) = font.outline_glyph(id.with_scale_and_position(ps, ab_glyph::point(px, y * b.s))) {
                    let m = g.px_bounds().min;
                    g.draw(|gx, gy, v| {
                        let (xx, yy) = (m.x as i32 + gx as i32, m.y as i32 + gy as i32);
                        if xx < 0 { return; }
                        let (i, k) = (((yy * 960 + xx) * 4) as usize, v.min(1.0) * c.3 as f32 / 255.0);
                        for (n, v) in [c.0, c.1, c.2, 255].into_iter().enumerate() { let d = &mut b.pm.data_mut()[i + n]; *d = (v as f32 * k + *d as f32 * (1.0 - k)) as u8; }
                    });
                }
                px += sf.h_advance(id);
                prev = Some(id);
            }
            assert!(diff(&a, &b) <= 4, "{size}: {}", diff(&a, &b));
        }
    }

    #[test]
    fn ellipsis_fits() {
        let (c, f) = (Canvas::new(1280, 720), Fonts::load());
        assert_eq!(c.ellipsize(&f.medium, 14.0, "Игры", 200.0), "Игры");
        let t = c.ellipsize(&f.medium, 14.0, "Очень длинное название раздела", 100.0);
        assert!(t.ends_with('…') && t.chars().count() > 6 && c.text_width(&f.medium, 14.0, &t) <= 100.0, "{t}");
    }

    /// четыре точки разом и по одной дают одно и то же, и это честное смешивание
    #[test]
    fn over_is_exact() {
        for c in [Rgba(51, 33, 28, 110), Rgba(255, 0, 255, 1), Rgba(255, 255, 255, 254)] {
            let (q, was): (_, Vec<u8>) = (premul(c, 1.0), (0..=255).collect());
            let (mut a, mut b) = (was.clone(), was.clone());
            over(&mut a, q);
            for d in b.chunks_exact_mut(4) { over(d, q); }
            assert_eq!(a, b);
            for (i, v) in a.iter().enumerate() { assert_eq!(*v as u32, (was[i] as f32 * (255 - q[3]) as f32 / 255.0).round() as u32 + q[i % 4]); }
        }
    }

    #[test]
    fn bgra() {
        let mut c = Canvas::new(3, 1);
        c.clear(Rgba::rgb(1, 2, 3));
        let mut b = Vec::new();
        c.to_bgra(&mut b);
        assert_eq!(b, [3, 2, 1, 255].repeat(3));
    }

    /// обычный текст читается на своём фоне (4.5), контуры и неактивное видно (3)
    #[test]
    fn readable() {
        let lin = |v: u8| { let x = v as f32 / 255.0; if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) } };
        let lum = |c: Rgba| 0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2);
        let con = |a: Rgba, b: Rgba| { let (a, b) = (lum(a), lum(b)); (a.max(b) + 0.05) / (a.min(b) + 0.05) };
        let bad: Vec<String> = [
            ("ink/bg", INK, BG, 7.0), ("ink/card", INK, CARD, 7.0), ("ink/well", INK, WELL, 7.0), ("ink/chip", INK, CHIP, 7.0), ("ink/danger_chip", INK, DANGER_CHIP, 7.0),
            ("muted/bg", MUTED, BG, 4.5), ("muted/card", MUTED, CARD, 4.5), ("muted/well", MUTED, WELL, 4.5), ("muted/chip", MUTED, CHIP, 4.5), ("muted/danger_chip", MUTED, DANGER_CHIP, 4.5),
            ("accent/card", ACCENT, CARD, 4.5), ("accent/chip", ACCENT, CHIP, 4.5), ("accent/well", ACCENT, WELL, 4.5), ("accent/bg", ACCENT, BG, 4.5), ("card/accent", CARD, ACCENT, 4.5),
            ("ok/card", OK, CARD, 4.5), ("ok/well", OK, WELL, 4.5), ("ok/chip", OK, CHIP, 4.5),
            ("danger/card", DANGER, CARD, 4.5), ("danger/well", DANGER, WELL, 4.5), ("danger/chip", DANGER, CHIP, 4.5), ("danger/danger_chip", DANGER, DANGER_CHIP, 4.5), ("card/danger", CARD, DANGER, 4.5),
            ("faint/card", FAINT, CARD, 3.0), ("faint/well", FAINT, WELL, 3.0), ("muted/off", MUTED, OFF, 3.0),
        ].into_iter().filter(|(_, f, b, min)| con(*f, *b) < *min).map(|(n, f, b, _)| format!("{n} {:.2}", con(f, b))).collect();
        assert!(bad.is_empty(), "{bad:?}");
    }
}
