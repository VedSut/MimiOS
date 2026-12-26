//! Рисование на снимках: `Mimi.exe --draw файл`, и картинка поверх окон: `Mimi.exe --pin файл`.
//!
//! Нарисованное хранится фигурами в точках картинки. Готовые фигуры лежат на холсте в полном размере (`Work::done`):
//! он же уходит в файл и в буфер, а окно показывает его уменьшенным. Поверх рисуется только то, что сейчас тянут.

use crate::gfx::{caret_positions, Canvas, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use std::arch::x86_64::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use tiny_skia::{IntRect, PathBuilder, Pixmap};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type Pt = (f32, f32);
/// прямоугольник в точках: левый, верхний, правый, нижний края
type Px = (i32, i32, i32, i32);

const MSG: u32 = host::WM_APP_USER + 1;
const TEXT_FID: u64 = 0xD2A7;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool { Pick, Arrow, Frame, Line, Pen, Marker, Text, Num, Hide, Crop }

const TOOLS: [(Tool, Ic, &str); 10] = [
    (Tool::Pick, Ic::Pointer, "Выбрать: нажмите на нарисованное, потяните, чтобы подвинуть. Delete удалит"),
    (Tool::Arrow, Ic::Arrow, "Стрелка: потяните туда, куда она должна показывать"),
    (Tool::Frame, Ic::Max, "Рамка: обведите важное"),
    (Tool::Line, Ic::Line, "Линия: потяните от начала к концу"),
    (Tool::Pen, Ic::Pencil, "Карандаш: рисуйте от руки"),
    (Tool::Marker, Ic::Marker, "Маркер: проведите по строке. С Shift получится ровно"),
    (Tool::Text, Ic::Letter, "Текст: нажмите, где он нужен"),
    (Tool::Num, Ic::One, "Номера: каждый щелчок ставит следующее число"),
    (Tool::Hide, Ic::Hide, "Скрыть: обведите личное. В сохранённом файле его уже не разглядеть"),
    (Tool::Crop, Ic::Crop, "Обрезать: обведите то, что оставить"),
];
const COLORS: [Rgba; 6] = [Rgba::rgb(226, 56, 56), Rgba::rgb(255, 196, 20), Rgba::rgb(44, 160, 92), Rgba::rgb(38, 112, 232), Rgba::rgb(28, 26, 30), Rgba::rgb(255, 255, 255)];
const THICK: [f32; 3] = [3.0, 6.0, 11.0];

// ------------------------------------------------------------------ фигуры

#[derive(Clone, PartialEq, Debug)]
struct Shape { tool: Tool, pts: Vec<Pt>, text: String, col: Rgba, w: f32 }

/// перевод точек картинки в координаты холста
#[derive(Clone, Copy, PartialEq, Debug)]
struct Map { x: f32, y: f32, k: f32 }

impl Map {
    const ONE: Map = Map { x: 0.0, y: 0.0, k: 1.0 };
    fn to(&self, p: Pt) -> Pt { (self.x + p.0 * self.k, self.y + p.1 * self.k) }
    fn from(&self, p: Pt) -> Pt { ((p.0 - self.x) / self.k, (p.1 - self.y) / self.k) }
    fn rect(&self, r: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) { let a = self.to((r.0, r.1)); (a.0, a.1, (r.2 - r.0) * self.k, (r.3 - r.1) * self.k) }
}

/// Где и как крупно показать картинку в месте area (dp). zoom — точек экрана на точку картинки, None — вписать;
/// mid — точка картинки посередине. Возвращает и поправленную середину: дальше края картинка не уезжает
fn place(area: (f32, f32, f32, f32), crop: Px, s: f32, zoom: Option<f32>, mid: Pt) -> (Map, Pt) {
    let k = zoom.unwrap_or_else(|| fit_k(area, crop, s));
    let axis = |mid: f32, lo: i32, hi: i32, view: f32| {
        let (lo, hi, half) = (lo as f32, hi as f32, view / k / 2.0);
        if hi - lo <= half * 2.0 { (lo + hi) / 2.0 } else { mid.min(hi - half).max(lo + half) }
    };
    let mid = (axis(mid.0, crop.0, crop.2, area.2 * s), axis(mid.1, crop.1, crop.3, area.3 * s));
    let at = |a: f32, len: f32, m: f32| ((a + len / 2.0) * s - m * k).round() / s;
    (Map { x: at(area.0, area.2, mid.0), y: at(area.1, area.3, mid.1), k: k / s }, mid)
}

/// вписать, но не увеличивать
fn fit_k(area: (f32, f32, f32, f32), crop: Px, s: f32) -> f32 {
    (area.2 * s / (crop.2 - crop.0).max(1) as f32).min(area.3 * s / (crop.3 - crop.1).max(1) as f32).clamp(0.001, 1.0)
}

fn dist(a: Pt, b: Pt) -> f32 { (a.0 - b.0).hypot(a.1 - b.1) }

/// от точки до отрезка
fn to_line(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    dist(p, (a.0 + dx * t, a.1 + dy * t))
}

fn meet(a: Px, b: Px) -> Option<Px> { let r = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3)); (r.2 > r.0 && r.3 > r.1).then_some(r) }

/// чем писать поверх цвета
fn ink_on(c: Rgba) -> Rgba { if c.0 as u32 * 30 + c.1 as u32 * 59 + c.2 as u32 * 11 > 15000 { Rgba::rgb(28, 26, 30) } else { Rgba::rgb(255, 255, 255) } }

impl Shape {
    fn font(&self) -> f32 { self.w * 4.0 + 6.0 }
    fn radius(&self) -> f32 { self.w * 1.5 + 9.0 }
    fn head(&self) -> f32 { self.w * 3.6 + 6.0 }
    fn stroke(&self) -> f32 { if self.tool == Tool::Marker { self.w * 3.0 + 6.0 } else { self.w } }

    fn span(&self) -> (f32, f32, f32, f32) {
        self.pts.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |r, p| (r.0.min(p.0), r.1.min(p.1), r.2.max(p.0), r.3.max(p.1)))
    }

    /// место фигуры на картинке вместе с толщиной
    fn bounds(&self) -> (f32, f32, f32, f32) {
        let r = self.span();
        let g = match self.tool {
            Tool::Hide => 0.0,
            Tool::Num => self.radius(),
            Tool::Text => {
                let f = self.font();
                return (r.0, r.1, r.0 + caret_positions(F::Bold, f, &self.text).last().copied().unwrap_or(0.0) + f * 0.8, r.1 + f * 1.5);
            }
            Tool::Arrow => self.head() * 0.6,
            _ => self.stroke() / 2.0,
        };
        (r.0 - g, r.1 - g, r.2 + g, r.3 + g)
    }

    /// то же целыми точками
    fn px(&self) -> Px { let r = self.bounds(); (r.0.floor() as i32, r.1.floor() as i32, r.2.ceil() as i32, r.3.ceil() as i32) }

    fn hit(&self, p: Pt, tol: f32) -> bool {
        let b = self.bounds();
        if p.0 < b.0 - tol || p.1 < b.1 - tol || p.0 > b.2 + tol || p.1 > b.3 + tol { return false; }
        match self.tool {
            Tool::Text | Tool::Num | Tool::Hide => true,
            // середина рамки пустая: под ней может лежать другая фигура
            Tool::Frame => { let (r, g) = (self.span(), self.w / 2.0 + tol); !(p.0 > r.0 + g && p.0 < r.2 - g && p.1 > r.1 + g && p.1 < r.3 - g) }
            _ => self.pts.windows(2).any(|s| to_line(p, s[0], s[1]) <= self.stroke() / 2.0 + tol),
        }
    }

    fn moved(&self, d: Pt) -> Shape { Shape { pts: self.pts.iter().map(|p| (p.0 + d.0, p.1 + d.1)).collect(), ..self.clone() } }
}

/// Нарисовать фигуру. Одна и та же функция для окна и для файла: отличается только перевод координат
fn paint(c: &mut Canvas, s: &Shape, m: Map) {
    let (w, b) = (s.stroke() * m.k, m.rect(s.bounds()));
    let pts: Vec<Pt> = s.pts.iter().map(|p| m.to(*p)).collect();
    match s.tool {
        Tool::Arrow => {
            let (Some(&a), Some(&z)) = (pts.first(), pts.last()) else { return };
            let len = dist(a, z);
            if len < 0.01 { return; }
            let (ux, uy) = ((z.0 - a.0) / len, (z.1 - a.1) / len);
            let h = (s.head() * m.k).min(len * 0.7);
            c.line(a.0, a.1, z.0 - ux * h * 0.8, z.1 - uy * h * 0.8, w, s.col);
            let mut pb = PathBuilder::new();
            pb.move_to(z.0, z.1);
            pb.line_to(z.0 - ux * h - uy * h * 0.55, z.1 - uy * h + ux * h * 0.55);
            pb.line_to(z.0 - ux * h + uy * h * 0.55, z.1 - uy * h - ux * h * 0.55);
            pb.close();
            if let Some(p) = pb.finish() { c.path_fill(&p, s.col); }
        }
        Tool::Frame => { let r = m.rect(s.span()); c.rrect_stroke(r.0, r.1, r.2, r.3, w * 1.5, w, s.col); }
        Tool::Line | Tool::Pen => c.polyline(&pts, w, s.col),
        Tool::Marker => c.polyline(&pts, w, s.col.a(110)),
        Tool::Text => {
            let f = s.font() * m.k;
            c.rrect(b.0, b.1, b.2, b.3, f * 0.35, s.col);
            c.rrect_stroke(b.0, b.1, b.2, b.3, f * 0.35, m.k, ink_on(s.col).a(60));
            c.text(F::Bold, f, b.0 + f * 0.4, b.1 + f * 1.1, ink_on(s.col), &s.text);
        }
        Tool::Num => {
            let r = s.radius() * m.k;
            c.circle(b.0 + r, b.1 + r, r, s.col);
            c.ring(b.0 + r, b.1 + r, r, m.k, ink_on(s.col).a(60));
            let f = r * if s.text.len() > 2 { 0.85 } else { 1.15 };
            c.text_center(F::Extra, f, b.0 + r, b.1 + r + f * 0.36, ink_on(s.col), &s.text);
        }
        Tool::Pick | Tool::Hide | Tool::Crop => {}
    }
}

/// Мозаика места r: клетки и их цвета. Клетка крупнее строки обычного текста, а цвет ещё и огрублён:
/// по соседним клеткам нельзя подобрать, какие буквы были под ними
fn cells(src: &Pixmap, r: Px) -> Vec<(Px, [u8; 4])> {
    let sw = src.width() as i32;
    let Some(r) = meet(r, (0, 0, sw, src.height() as i32)) else { return Vec::new() };
    let (w, h) = (r.2 - r.0, r.3 - r.1);
    let side = (w.min(h) / 4).clamp(24, 64);
    let (nx, ny) = ((w / side).max(1), (h / side).max(1));
    let mut v = Vec::with_capacity((nx * ny) as usize);
    for j in 0..ny { for i in 0..nx {
        let c = (r.0 + w * i / nx, r.1 + h * j / ny, r.0 + w * (i + 1) / nx, r.1 + h * (j + 1) / ny);
        let mut sum = [0u64; 4];
        for y in c.1..c.3 {
            for p in src.data()[((y * sw + c.0) * 4) as usize..((y * sw + c.2) * 4) as usize].chunks_exact(4) { for (s, p) in sum.iter_mut().zip(p) { *s += *p as u64; } }
        }
        let n = ((c.2 - c.0) * (c.3 - c.1)) as u64;
        let a = (sum[3] / n) as u8;
        let q = |s: u64| ((s / n) as u8 & 0xF0 | 8).min(a);
        v.push((c, [q(sum[0]), q(sum[1]), q(sum[2]), a]));
    } }
    v
}

// ------------------------------------------------------------------ работа: фигуры, отмена, готовый холст

#[derive(Clone)]
struct Doc { shapes: Vec<Rc<Shape>>, crop: Px, ver: u64 }

struct Work {
    base: Pixmap,
    /// картинка со всеми готовыми фигурами в полном размере
    done: Canvas,
    now: Doc,
    past: Vec<Doc>,
    next: Vec<Doc>,
    count: u64,
    /// что на готовом холсте изменилось с прошлого показа
    stale: Option<Px>,
}

impl Work {
    fn new(base: Pixmap) -> Self {
        let all = (0, 0, base.width() as i32, base.height() as i32);
        let mut done = Canvas::new(1, 1, 1.0);
        done.pm = base.clone();
        Work { base, done, now: Doc { shapes: Vec::new(), crop: all, ver: 0 }, past: Vec::new(), next: Vec::new(), count: 0, stale: Some(all) }
    }
    fn all(&self) -> Px { (0, 0, self.base.width() as i32, self.base.height() as i32) }

    fn put(&mut self, s: &Shape) {
        if s.tool != Tool::Hide { paint(&mut self.done, s, Map::ONE); return; }
        let w = self.done.pm.width() as i32;
        // точки заменяются, а не закрашиваются сверху: под полупрозрачным осталось бы прежнее
        for (c, v) in cells(&self.done.pm, s.px()) {
            for y in c.1..c.3 { for p in self.done.pm.data_mut()[((y * w + c.0) * 4) as usize..((y * w + c.2) * 4) as usize].chunks_exact_mut(4) { p.copy_from_slice(&v); } }
        }
    }

    /// собрать готовый холст заново; без фигуры skip, пока её двигают
    fn rebuild(&mut self, skip: Option<usize>) {
        self.done.pm.data_mut().copy_from_slice(self.base.data());
        for (i, s) in self.now.shapes.clone().iter().enumerate() { if Some(i) != skip { self.put(s); } }
        self.stale = Some(self.all());
    }

    fn step(&mut self, f: impl FnOnce(&mut Doc)) {
        self.past.push(self.now.clone());
        self.next.clear();
        f(&mut self.now);
        self.count += 1;
        self.now.ver = self.count;
    }
    fn add(&mut self, s: Shape) {
        self.put(&s);
        let b = s.px();
        self.stale = Some(self.stale.map_or(b, |a| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))));
        self.step(|d| d.shapes.push(Rc::new(s)));
    }
    fn change(&mut self, f: impl FnOnce(&mut Doc)) { self.step(f); self.rebuild(None); }
    fn undo(&mut self) -> bool {
        let Some(d) = self.past.pop() else { return false };
        self.next.push(std::mem::replace(&mut self.now, d));
        self.rebuild(None);
        true
    }
    fn redo(&mut self) -> bool {
        let Some(d) = self.next.pop() else { return false };
        self.past.push(std::mem::replace(&mut self.now, d));
        self.rebuild(None);
        true
    }

    fn next_num(&self) -> u32 { self.now.shapes.iter().filter(|s| s.tool == Tool::Num).filter_map(|s| s.text.parse::<u32>().ok()).max().unwrap_or(0) + 1 }

    /// итог в полном размере
    fn out(&self) -> Option<Pixmap> { let c = self.now.crop; self.done.pm.clone_rect(IntRect::from_xywh(c.0, c.1, (c.2 - c.0) as u32, (c.3 - c.1) as u32)?) }
}

// ------------------------------------------------------------------ показ в другом масштабе

/// какие точки картинки и с какими долями видны в каждой точке экрана от a до b
fn spans(a: i32, b: i32, at: f32, k: f32, lo: i32, hi: i32) -> Vec<(usize, Vec<f32>)> {
    let (at, k, end) = (at as f64, k as f64, hi as f64);
    (a..b).map(|x| {
        let p = ((x as f64 - at) / k).min(end - 0.001).max(lo as f64);
        let q = ((x as f64 + 1.0 - at) / k).min(end).max(p + 0.001);
        let n = (q.ceil() as usize).min(hi as usize).max(p as usize + 1);
        (p as usize, (p as usize..n).map(|i| ((q.min(i as f64 + 1.0) - p.max(i as f64)) / (q - p)) as f32).collect())
    }).collect()
}

/// Картинка в масштабе k, её начало — в точке at холста; пишется только место r. Усреднение по площади: мелкий текст
/// не рассыпается, а увеличенные точки остаются чёткими. lim — видимая часть картинки, back — подложка под прозрачным
fn stretch(dst: &mut Pixmap, src: &Pixmap, at: Pt, k: f32, lim: Px, r: Px, back: f32, op: f32) {
    let (dw, sw) = (dst.width() as usize, src.width() as usize);
    let (Some(r), Some(lim)) = (meet(r, (0, 0, dw as i32, dst.height() as i32)), meet(lim, (0, 0, sw as i32, src.height() as i32))) else { return };
    let (xs, ys) = (spans(r.0, r.2, at.0, k, lim.0, lim.2), spans(r.1, r.3, at.1, k, lim.1, lim.3));
    let from = xs[0].0;
    let to = xs.last().map_or(from, |l| l.0 + l.1.len());
    let bytes = src.data();
    // большой кадр делят четыре потока: при сдвиге и приближении он целиком новый
    let band = if ys.len() * xs.len() > 200_000 { ys.len().div_ceil(4) } else { ys.len() };
    let rows = &mut dst.data_mut()[r.1 as usize * dw * 4..r.3 as usize * dw * 4];
    let draw = |rows: &mut [u8], ys: &[(usize, Vec<f32>)]| {
        let mut acc = vec![0f32; (to - from) * 4];
        for (row, (j, wy)) in rows.chunks_exact_mut(dw * 4).zip(ys) {
            acc.fill(0.0);
            for (n, w) in wy.iter().enumerate() {
                for (a, v) in acc.iter_mut().zip(&bytes[((j + n) * sw + from) * 4..]) { *a += *v as f32 * w; }
            }
            for (o, (i, wx)) in row[r.0 as usize * 4..r.2 as usize * 4].chunks_exact_mut(4).zip(&xs) {
                // четыре цвета сразу: на весь экран таких точек три миллиона
                let v = unsafe {
                    let mut p = _mm_setzero_ps();
                    for (a, w) in acc[(i - from) * 4..].chunks_exact(4).zip(wx) { p = _mm_add_ps(p, _mm_mul_ps(_mm_loadu_ps(a.as_ptr()), _mm_set1_ps(*w))); }
                    let under = _mm_mul_ps(_mm_sub_ps(_mm_set1_ps(255.0), _mm_shuffle_ps(p, p, 0xFF)), _mm_set1_ps(back));
                    let n = _mm_cvtps_epi32(_mm_mul_ps(_mm_add_ps(p, under), _mm_set1_ps(op)));
                    let n = _mm_packs_epi32(n, n);
                    _mm_cvtsi128_si32(_mm_packus_epi16(n, n))
                };
                o.copy_from_slice(&v.to_le_bytes());
            }
        }
    };
    std::thread::scope(|sc| {
        let mut parts = rows.chunks_mut(band * dw * 4).zip(ys.chunks(band));
        let own = parts.next();
        let draw = &draw;
        for (rows, ys) in parts { sc.spawn(move || draw(rows, ys)); }
        if let Some((rows, ys)) = own { draw(rows, ys); }
    });
}

// ------------------------------------------------------------------ файлы

/// подходит ли выбранное для рисования: одна картинка png, jpg или bmp
pub fn fits(v: &[PathBuf]) -> bool {
    v.len() == 1 && v[0].extension().is_some_and(|e| ["png", "jpg", "jpeg", "bmp"].iter().any(|x| e.eq_ignore_ascii_case(x))) && v[0].is_file()
}

/// открыть картинку в отдельном окне с обычными правами
pub fn open_file(p: &Path) { spawn_mimi(&["--draw", &p.to_string_lossy()]); }

/// больше Mimi не открывает: картинка лежит в памяти несколько раз
const AREA_MAX: u64 = 64_000_000;
const SIDE_MAX: u32 = 16_384;

fn load(path: &Path) -> Result<Pixmap, String> {
    const BIG: &str = "Картинка слишком большая: можно открыть до 64 мегапикселей.";
    const BAD: &str = "Картинка повреждена, прочитать её не получилось.";
    let gone = |_| "Файла больше нет, или к нему нет доступа.".to_string();
    if std::fs::metadata(path).map_err(gone)?.len() > 300 << 20 { return Err(BIG.into()); }
    let b = std::fs::read(path).map_err(gone)?;
    match decode(&b) {
        Ok(Some(pm)) => Ok(pm),
        Ok(None) => Err(BIG.into()),
        Err(e) if e.code() == windows::Win32::Foundation::E_NOTIMPL => Err("Это не картинка PNG, JPG или BMP.".into()),
        Err(e) => { log(&format!("draw: {e}")); Err(BAD.into()) }
    }
}

/// None — слишком большая
fn decode(b: &[u8]) -> windows::core::Result<Option<Pixmap>> {
    use windows::Graphics::Imaging::*;
    use windows::Storage::Streams::*;
    // CoInitializeEx здесь не звать: поток закончится, COM закроется вместе с ним, а windows-rs помнит адреса своих фабрик.
    // Без него она сама включает COM на всю жизнь процесса. Распаковщик выбираем по содержимому, а не по имени; другим форматам, которые знает Windows, сюда хода нет
    let id = if b.starts_with(b"\x89PNG") { BitmapDecoder::PngDecoderId()? } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) { BitmapDecoder::JpegDecoderId()? }
        else if b.starts_with(b"BM") { BitmapDecoder::BmpDecoderId()? } else { return Err(windows::Win32::Foundation::E_NOTIMPL.into()) };
    let st = InMemoryRandomAccessStream::new()?;
    let w = DataWriter::CreateDataWriter(&st)?;
    w.WriteBytes(b)?;
    w.StoreAsync()?.get()?;
    w.FlushAsync()?.get()?;
    st.Seek(0)?;
    let dec = BitmapDecoder::CreateWithIdAsync(id, &st)?.get()?;
    let (w, h) = (dec.OrientedPixelWidth()?, dec.OrientedPixelHeight()?);
    if w > SIDE_MAX || h > SIDE_MAX || w as u64 * h as u64 > AREA_MAX { return Ok(None); }
    let px = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Premultiplied, &BitmapTransform::new()?, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::ColorManageToSRgb)?.get()?.DetachPixelData()?;
    let pm = tiny_skia::IntSize::from_wh(w, h).and_then(|s| Pixmap::from_vec(px.to_vec(), s));
    pm.map(Some).ok_or_else(|| windows::Win32::Foundation::E_FAIL.into())
}

/// записать рядом и подменить: если место кончится на середине, прежний файл останется целым
fn write(path: &Path, pm: &Pixmap) -> bool {
    let Ok(b) = pm.encode_png() else { return false };
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{:08x}.tmp", rand_u32()));
    let ok = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = &ok { log(&format!("draw: save: {e}")); let _ = std::fs::remove_file(&tmp); }
    ok.is_ok()
}

/// свободное имя рядом с чужой картинкой
fn beside(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    (1..).map(|n| path.with_file_name(if n == 1 { format!("{stem} — правка.png") } else { format!("{stem} — правка {n}.png") })).find(|p| !p.exists()).unwrap_or_default()
}

/// запись и буфер обмена идут в стороне от окна; процесс дождётся их, даже если окно уже закрыли
static JOBS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());
fn aside(f: impl FnOnce() + Send + 'static) { JOBS.lock().unwrap_or_else(|e| e.into_inner()).push(std::thread::spawn(f)); }
fn run_windows() {
    host::run();
    let v = std::mem::take(&mut *JOBS.lock().unwrap_or_else(|e| e.into_inner()));
    for j in v { let _ = j.join(); }
}

// ------------------------------------------------------------------ окно

/// Картинка, с которой работают: файл и можно ли писать поверх него
#[derive(Clone)]
struct Source { path: PathBuf, ours: bool, unsaved: bool }

impl Source {
    fn new(path: PathBuf) -> Self { let ours = crate::shell::snip::is_shot(&path); Source { path, ours, unsaved: false } }
    fn name(&self) -> String { self.path.file_name().unwrap_or_default().to_string_lossy().into_owned() }
}

enum Reply { Open(Result<Pixmap, String>), Saved(PathBuf, u64, bool), Copied(bool) }

enum Drag {
    /// мышь и середина в начале
    Pan(Pt, Pt),
    Draw(Shape),
    Crop(Pt, Pt),
    /// номер фигуры, откуда потянули, сдвиг, сдвинута ли уже
    Move(usize, Pt, Pt, bool),
}

pub struct Editor {
    hwnd: HWND,
    src: Source,
    work: Option<Work>,
    err: Option<String>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    tool: Tool,
    /// цвет и отдельно цвет маркера
    col: [usize; 2],
    thick: usize,
    zoom: Option<f32>,
    mid: Pt,
    drag: Option<Drag>,
    sel: Option<usize>,
    typing: Option<(Pt, TextEdit)>,
    /// показанная часть картинки: масштаб, начало, обрезка, место в окне
    view: Option<((u32, i32, i32, Px, Px), Pixmap)>,
    saved: u64,
    busy: bool,
    ask: bool,
    closing: bool,
    /// закрыть без сохранения
    sure: bool,
    note: Option<String>,
    theme_msg: u32,
}

pub fn run(args: &[String]) {
    host::init_process();
    let Some(p) = args.first().filter(|a| !a.is_empty()) else { return };
    open(None, Source::new(PathBuf::from(p)));
    run_windows();
}

/// новое окно; без готовой картинки файл читается в стороне
fn open(pm: Option<Pixmap>, src: Source) {
    let (title, path, read) = (src.name(), src.path.clone(), pm.is_none());
    let mut e = blank(src);
    let tx = e.tx.clone();
    if let Some(pm) = pm { let _ = tx.send(Reply::Open(Ok(pm))); e.take(); }
    let h = host::create(Spec::app("MimiDraw", &title, 1240.0, 820.0), Box::new(e));
    if h.is_null() { return; }
    with_e(h, |e| e.hwnd = h);
    if read { let h = h as isize; aside(move || { let _ = tx.send(Reply::Open(load(&path))); post(h); }); }
}

fn blank(src: Source) -> Editor {
    let (tx, rx) = channel();
    let saved = if src.unsaved { u64::MAX } else { 0 };
    Editor { hwnd: std::ptr::null_mut(), src, work: None, err: None, tx, rx, tool: Tool::Arrow, col: [0, 1], thick: 1, zoom: None, mid: (0.0, 0.0), drag: None, sel: None, typing: None,
        view: None, saved, busy: false, ask: false, closing: false, sure: false, note: None, theme_msg: theme_msg() }
}

fn post(h: isize) { unsafe { PostMessageW(h as HWND, MSG, 0, 0); } }
fn with_e<R>(h: HWND, f: impl FnOnce(&mut Editor) -> R) -> Option<R> { host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Editor) })) }

impl Editor {
    fn dirty(&self) -> bool { self.work.as_ref().is_some_and(|w| w.now.ver != self.saved) }
    fn say(&mut self, t: &str) { self.note = Some(t.into()); host::set_timer(self.hwnd, 2, 2800); }
    /// толщины и размеры — под размер картинки: на фото в 4000 точек линия в 3 точки не видна
    fn unit(&self) -> f32 { self.work.as_ref().map_or(1.0, |w| (w.base.width().max(w.base.height()) as f32 / 1920.0).max(1.0)) }
    fn shape(&self, tool: Tool, pts: Vec<Pt>, text: String) -> Shape { Shape { tool, pts, text, col: COLORS[self.col[(tool == Tool::Marker) as usize]], w: THICK[self.thick] * self.unit() } }

    fn take(&mut self) {
        while let Ok(r) = self.rx.try_recv() {
            match r {
                Reply::Open(Ok(pm)) => self.work = Some(Work::new(pm)),
                Reply::Open(Err(e)) => self.err = Some(e),
                Reply::Copied(ok) => self.say(if ok { "Скопировано" } else { "Буфер обмена занят другой программой, попробуйте ещё раз" }),
                Reply::Saved(path, ver, ok) => {
                    self.busy = false;
                    if !ok { self.closing = false; self.say("Не получилось сохранить. Проверьте место на диске или выберите другую папку"); continue; }
                    self.saved = ver;
                    self.say(&if path == self.src.path { "Сохранено".into() } else { format!("Сохранено в файл «{}»", path.file_name().unwrap_or_default().to_string_lossy()) });
                    self.src = Source { path, ours: true, unsaved: false };
                    let (h, t, close) = (self.hwnd, wide(&self.src.name()), self.closing);
                    host::later(move || unsafe { SetWindowTextW(h, t.as_ptr()); if close { PostMessageW(h, WM_CLOSE, 0, 0); } });
                }
            }
        }
    }

    fn end_text(&mut self) {
        let Some((at, te)) = self.typing.take() else { return };
        if te.text.trim().is_empty() { return; }
        let s = self.shape(Tool::Text, vec![at], te.text.trim().into());
        if let Some(w) = &mut self.work { w.add(s); }
    }

    /// to — куда выбрали; иначе свой снимок пишется поверх, а чужая картинка — копией рядом
    fn save(&mut self, to: Option<PathBuf>) {
        self.end_text();
        if self.busy || (to.is_none() && !self.dirty()) { return; }
        let to = to.unwrap_or_else(|| if self.src.ours { self.src.path.clone() } else { beside(&self.src.path) });
        let Some((pm, ver)) = self.work.as_ref().and_then(|w| Some((w.out()?, w.now.ver))) else { return };
        self.busy = true;
        let (tx, h) = (self.tx.clone(), self.hwnd as isize);
        aside(move || { let ok = write(&to, &pm); let _ = tx.send(Reply::Saved(to, ver, ok)); post(h); });
    }

    fn save_as(&mut self) {
        self.end_text();
        let (h, name) = (self.hwnd, if self.src.ours { self.src.path.clone() } else { beside(&self.src.path) });
        host::later(move || {
            let Some(mut p) = crate::dialogs::save_file(h, "Сохранить как", "Картинка PNG", "png", &name.file_name().unwrap_or_default().to_string_lossy()) else { return };
            // внутри всегда PNG; имя с другим концом меняем на свободное, о замене такого файла Windows не спрашивала
            if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) { p = beside(&p); }
            with_e(h, |e| e.save(Some(p)));
            host::redraw(h);
        });
    }

    fn copy(&mut self) {
        self.end_text();
        let Some(pm) = self.work.as_ref().and_then(|w| w.out()) else { return };
        let (tx, h) = (self.tx.clone(), self.hwnd as isize);
        aside(move || { let _ = tx.send(Reply::Copied(crate::shell::snip::copy_image(&pm))); post(h); });
    }

    fn pin(&mut self) {
        self.end_text();
        let Some(pm) = self.work.as_ref().and_then(|w| w.out()) else { return };
        let src = Source { unsaved: self.dirty(), ..self.src.clone() };
        host::later(move || pin(pm, src));
        self.say("Закреплено поверх окон");
    }

    fn undo(&mut self, back: bool) {
        self.sel = None;
        if let Some(w) = &mut self.work { let crop = w.now.crop; if back { w.undo(); } else { w.redo(); } if w.now.crop != crop { self.zoom = None; } }
    }

    fn delete(&mut self) { if let (Some(i), Some(w)) = (self.sel.take(), &mut self.work) { if i < w.now.shapes.len() { w.change(|d| { d.shapes.remove(i); }); } } }

    // ------------------------------------------------------------ мышь на картинке

    /// продолжить то, что начато нажатием; кнопку отпустили — закончить
    fn drag_on(&mut self, ui: &mut Ui, m: Map) {
        let Some(mut d) = self.drag.take() else { return };
        let Some(w) = self.work.as_mut() else { return };
        let (mouse, held) = ((ui.inp.mx, ui.inp.my), ui.inp.down);
        let q = inside(m.from(mouse), w.now.crop);
        match &mut d {
            Drag::Pan(from, mid) => { self.mid = (mid.0 - (mouse.0 - from.0) / m.k, mid.1 - (mouse.1 - from.1) / m.k); }
            Drag::Draw(s) => {
                let free = matches!(s.tool, Tool::Pen | Tool::Marker) && !(s.tool == Tool::Marker && ui.inp.shift);
                if !free { s.pts = vec![s.pts[0], q]; }
                else if s.pts.last().is_some_and(|l| dist(*l, q) * m.k >= 1.0) { s.pts.push(q); }
                let r = s.span();
                let (rw, rh) = ((r.2 - r.0) * m.k, (r.3 - r.1) * m.k);
                // случайный щелчок ничего не оставляет
                let real = if matches!(s.tool, Tool::Frame | Tool::Hide) { rw >= 4.0 && rh >= 4.0 } else { rw.max(rh) >= 4.0 };
                if !held && real { let s = s.clone(); w.add(s); }
            }
            Drag::Crop(a, b) => {
                *b = q;
                let r = crop_px(*a, *b);
                if !held && r.2 - r.0 >= 8 && r.3 - r.1 >= 8 { if let Some(r) = meet(r, w.now.crop) { w.change(|d| d.crop = r); self.zoom = None; } }
            }
            Drag::Move(i, from, by, on) => {
                let p = m.from(mouse);
                *by = (p.0 - from.0, p.1 - from.1);
                if !*on && dist(p, *from) * m.k > 3.0 { *on = true; w.rebuild(Some(*i)); }
                if !held && *on { let (i, by) = (*i, *by); w.change(|d| if let Some(s) = d.shapes.get_mut(i) { *s = Rc::new(s.moved(by)); }); }
            }
        }
        if held { self.drag = Some(d); }
    }

    fn press(&mut self, ui: &mut Ui, m: Map) {
        if self.typing.is_some() { self.end_text(); return; }
        let mouse = (ui.inp.mx, ui.inp.my);
        let Some(w) = self.work.as_mut() else { return };
        let q = inside(m.from(mouse), w.now.crop);
        self.sel = None;
        if unsafe { GetKeyState(VK_SPACE as i32) } < 0 { self.drag = Some(Drag::Pan(mouse, self.mid)); return; }
        match self.tool {
            Tool::Pick => {
                let p = m.from(mouse);
                self.sel = w.now.shapes.iter().rposition(|s| s.hit(p, 5.0 / m.k));
                self.drag = Some(match self.sel { Some(i) => Drag::Move(i, p, (0.0, 0.0), false), None => Drag::Pan(mouse, self.mid) });
            }
            Tool::Text => {
                let f = self.shape(Tool::Text, vec![q], String::new()).font();
                self.typing = Some(((q.0, q.1 - f * 0.75), TextEdit::default()));
                ui.inp.focus = TEXT_FID;
            }
            Tool::Num => { let n = w.next_num().to_string(); let s = self.shape(Tool::Num, vec![q], n); if let Some(w) = &mut self.work { w.add(s); } }
            Tool::Crop => self.drag = Some(Drag::Crop(q, q)),
            t => self.drag = Some(Drag::Draw(self.shape(t, vec![q, q], String::new()))),
        }
    }

    // ------------------------------------------------------------ рисование

    fn picture(&mut self, ui: &mut Ui, m: Map, area: (f32, f32, f32, f32)) {
        let Some(w) = self.work.as_mut() else { return };
        let (p, s, crop) = (ui.p, ui.c.s, w.now.crop);
        let (at, k) = (((m.x * s).round() as i32, (m.y * s).round() as i32), m.k * s);
        let to = |a: i32, v: i32| (a as f32 + v as f32 * k).round() as i32;
        let shown = (to(at.0, crop.0), to(at.1, crop.1), to(at.0, crop.2).max(to(at.0, crop.0) + 1), to(at.1, crop.3).max(to(at.1, crop.1) + 1));
        let Some(r) = meet(shown, ((area.0 * s) as i32, (area.1 * s) as i32, ((area.0 + area.2) * s) as i32, ((area.1 + area.3) * s) as i32)).and_then(|r| meet(r, (0, 0, ui.c.pw() as i32, ui.c.ph() as i32))) else { return };
        let (vw, vh) = (r.2 - r.0, r.3 - r.1);
        let key = (k.to_bits(), at.0, at.1, crop, r);
        let mut part = w.stale.take().map(|c| (to(at.0, c.0) - r.0 - 1, to(at.1, c.1) - r.1 - 1, to(at.0, c.2) - r.0 + 1, to(at.1, c.3) - r.1 + 1));
        if self.view.as_ref().is_none_or(|v| v.0 != key) {
            let old = self.view.take().map(|v| v.1).filter(|v| v.width() == vw as u32 && v.height() == vh as u32);
            let Some(pm) = old.or_else(|| Pixmap::new(vw as u32, vh as u32)) else { return };
            self.view = Some((key, pm));
            part = Some((0, 0, vw, vh));
        }
        let Some((_, v)) = self.view.as_mut() else { return };
        if let Some(part) = part { stretch(v, &w.done.pm, ((at.0 - r.0) as f32, (at.1 - r.1) as f32), k, crop, part, 1.0, 1.0); }
        let (cw, row) = (ui.c.pw() as usize * 4, vw as usize * 4);
        for (y, line) in v.data().chunks_exact(row).enumerate() { let o = (r.1 as usize + y) * cw + r.0 as usize * 4; ui.c.pm.data_mut()[o..o + row].copy_from_slice(line); }

        // то, что сейчас тянут, и отметка выбранного
        let live = match &self.drag {
            Some(Drag::Draw(s)) => Some(s.clone()),
            Some(Drag::Move(i, _, by, true)) => w.now.shapes.get(*i).map(|s| s.moved(*by)),
            _ => self.typing.as_ref().filter(|t| !t.1.text.is_empty()).map(|t| (t.0, t.1.text.clone())).map(|(at, t)| self.shape(Tool::Text, vec![at], t)),
        };
        let Some(w) = self.work.as_ref() else { return };
        if let Some(l) = &live {
            if l.tool == Tool::Hide {
                for (c, v) in cells(&w.done.pm, l.px()) {
                    let (a, b) = ((to(at.0, c.0), to(at.1, c.1)), (to(at.0, c.2), to(at.1, c.3)));
                    ui.c.rect(a.0 as f32 / s, a.1 as f32 / s, (b.0 - a.0) as f32 / s, (b.1 - a.1) as f32 / s, Rgba(v[0], v[1], v[2], 255));
                }
            } else { paint(ui.c, l, m); }
        }
        if let Some(Drag::Crop(a, b)) = &self.drag {
            let c = crop_px(*a, *b);
            let f = m.rect((c.0 as f32, c.1 as f32, c.2 as f32, c.3 as f32));
            ui.c.fill_except(f.0, f.1, f.2, f.3, 0.0, Rgba(20, 14, 12, 130));
            ui.c.rrect_stroke(f.0, f.1, f.2, f.3, 0.0, 1.5, p.accent);
        }
        if let Some(sh) = self.sel.and_then(|i| w.now.shapes.get(i)) {
            let f = m.rect(live.as_ref().unwrap_or(sh).bounds());
            ui.c.rrect_stroke(f.0 - 5.0, f.1 - 5.0, f.2 + 10.0, f.3 + 10.0, 8.0, 3.5, Rgba(255, 255, 255, 200));
            ui.c.rrect_stroke(f.0 - 5.0, f.1 - 5.0, f.2 + 10.0, f.3 + 10.0, 8.0, 1.5, p.accent);
        }
        // за край картинки не выходит ничего
        let (x0, y0, x1, y1) = (r.0 as f32 / s, r.1 as f32 / s, r.2 as f32 / s, r.3 as f32 / s);
        if live.is_some() || self.drag.is_some() || self.sel.is_some() {
            for (x, y, w, h) in [(0.0, 0.0, ui.w, y0), (0.0, y1, ui.w, ui.h - y1), (0.0, y0, x0, y1 - y0), (x1, y0, ui.w - x1, y1 - y0)] { ui.c.rect(x, y, w, h, p.bg); }
        }
        ui.c.rrect_stroke(x0 - 0.5, y0 - 0.5, x1 - x0 + 1.0, y1 - y0 + 1.0, 0.0, 1.0, p.off);
    }

    /// полоса инструментов слева; возвращает подсказку того, над чем мышь
    fn tools(&mut self, ui: &mut Ui) -> &'static str {
        let p = ui.p;
        let mut hint = TOOLS.iter().find(|t| t.0 == self.tool).map_or("", |t| t.2);
        ui.c.rrect(12.0, 56.0, 52.0, TOOLS.len() as f32 * 42.0 + 10.0, 18.0, p.surface);
        for (i, (t, ic, h)) in TOOLS.iter().enumerate() {
            let (x, y, on) = (18.0, 62.0 + i as f32 * 42.0, *t == self.tool);
            if on { ui.c.rrect(x, y, 40.0, 40.0, 13.0, p.accent); } else if ui.hover(x, y, 40.0, 40.0) { ui.c.rrect(x, y, 40.0, 40.0, 13.0, p.hover); }
            icon(ui.c, *ic, x + 9.0, y + 9.0, 22.0, if on { p.on_accent } else { p.ink });
            if ui.hover(x, y, 40.0, 40.0) { hint = h; ui.cursor(Cursor::Hand); }
            if ui.clicked(x, y, 40.0, 40.0) { self.end_text(); self.sel = None; self.tool = *t; }
        }
        hint
    }

    /// верхняя строка: отмена, цвет, толщина, что сделать с готовым
    fn top(&mut self, ui: &mut Ui) -> Option<&'static str> {
        let p = ui.p;
        let mut hint = None;
        let Some((past, next)) = self.work.as_ref().map(|w| (!w.past.is_empty(), !w.next.is_empty())) else { return None };
        let mut btn = |ui: &mut Ui, x: f32, ic: Ic, on: bool, t: &'static str| {
            if ui.hover(x, 6.0, 36.0, 36.0) { hint = Some(t); if on { ui.cursor(Cursor::Hand); } }
            icon_button(ui, x, 6.0, 36.0, ic, if on { p.ink } else { p.faint }) && on
        };
        ui.nodrag(12.0, 2.0, 446.0, 44.0);
        if btn(ui, 14.0, Ic::Undo, past, "Отменить последнее, Ctrl+Z") { self.undo(true); }
        if btn(ui, 52.0, Ic::Redo, next, "Вернуть отменённое, Ctrl+Y") { self.undo(false); }
        if btn(ui, 90.0, Ic::Trash, self.sel.is_some(), "Удалить выбранное, Delete") { self.delete(); }
        let rx = ui.w - 126.0 - 14.0 - 116.0;
        ui.nodrag(rx - 120.0, 2.0, 240.0, 44.0);
        if btn(ui, rx - 118.0, Ic::Pin, true, "Закрепить поверх окон: картинка останется на виду") { self.pin(); }
        if btn(ui, rx - 80.0, Ic::Copy, true, "Скопировать, Ctrl+C") { self.copy(); }
        if btn(ui, rx - 42.0, Ic::Download, true, "Сохранить как, Ctrl+Shift+S") { self.save_as(); }
        let dirty = self.dirty();
        if ui.hover(rx, 6.0, 116.0, 36.0) && dirty { hint = Some(if self.src.ours { "Сохранить поверх снимка, Ctrl+S" } else { "Сохранить копией рядом, Ctrl+S. Сама картинка не изменится" }); }
        if button(ui, rx, 6.0, 116.0, 36.0, if self.busy { "Сохраняю…" } else if dirty { "Сохранить" } else { "Сохранено" }, if dirty { Btn::Primary } else { Btn::Soft }) { self.save(None); }

        let which = (self.tool == Tool::Marker) as usize;
        for (i, c) in COLORS.iter().enumerate() {
            let (cx, cy) = (156.0 + i as f32 * 30.0, 24.0);
            if self.col[which] == i { ui.c.ring(cx, cy, 12.5, 2.0, p.accent); }
            ui.c.circle(cx, cy, 9.0, *c);
            ui.c.ring(cx, cy, 9.0, 1.0, p.faint.a(120));
            if ui.hover(cx - 15.0, cy - 15.0, 30.0, 30.0) { ui.cursor(Cursor::Hand); }
            if ui.clicked(cx - 15.0, cy - 15.0, 30.0, 30.0) { self.col[which] = i; }
        }
        for (i, r) in [2.5, 4.5, 7.0].into_iter().enumerate() {
            let x = 346.0 + i as f32 * 36.0;
            let hov = ui.hover(x, 7.0, 34.0, 34.0);
            if self.thick == i { ui.c.rrect(x, 7.0, 34.0, 34.0, 11.0, p.sel); } else if hov { ui.c.rrect(x, 7.0, 34.0, 34.0, 11.0, p.hover); }
            ui.c.circle(x + 17.0, 24.0, r, if self.thick == i { p.accent } else { p.ink });
            if hov { ui.cursor(Cursor::Hand); hint = Some("Толщина линий, размер текста и номеров"); }
            if ui.clicked(x, 7.0, 34.0, 34.0) { self.thick = i; }
        }
        hint
    }

    fn text_field(&mut self, ui: &mut Ui, m: Map, area: (f32, f32, f32, f32)) {
        let Some((at, _)) = &self.typing else { return };
        let a = m.to((at.0, at.1 + self.shape(Tool::Text, vec![], String::new()).font() * 1.5));
        let (x, y) = (a.0.min(area.0 + area.2 - 290.0).max(area.0), (a.1 + 10.0).min(area.1 + area.3 - 54.0).max(area.1));
        ui.c.shadow(x, y, 280.0, 44.0, 14.0, 10.0, ui.p.shadow, 80);
        ui.c.rrect(x, y, 280.0, 44.0, 14.0, ui.p.card);
        let Some((_, te)) = &mut self.typing else { return };
        let r = edit(ui, TEXT_FID, te, x + 2.0, y + 2.0, 276.0, 40.0, "Напишите и нажмите Enter", None);
        if r.submit { self.end_text(); ui.animate(); } else if r.cancel { self.typing = None; ui.animate(); }
    }

    fn ask_close(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let (w, h) = (470.0, 184.0);
        let (x, y) = modal(ui, w, h);
        ui.c.text(F::Extra, 19.0, x + 26.0, y + 44.0, p.ink, "Сохранить то, что нарисовано?");
        ui.c.text_fit(F::Medium, 14.0, x + 26.0, y + 74.0, w - 52.0, p.muted, if self.src.ours { "Снимок в папке обновится." } else { "Правки лягут копией рядом, сама картинка не изменится." });
        let (hw, by) = (self.hwnd, y + h - 62.0);
        if button(ui, x + 26.0, by, 140.0, 40.0, "Не сохранять", Btn::Outline) { self.sure = true; self.ask = false; host::later(move || unsafe { PostMessageW(hw, WM_CLOSE, 0, 0); }); }
        if button(ui, x + w - 262.0, by, 108.0, 40.0, "Отмена", Btn::Soft) || ui.key(VK_ESCAPE) { self.ask = false; }
        if button(ui, x + w - 146.0, by, 120.0, 40.0, "Сохранить", Btn::Primary) || ui.key(VK_RETURN) { self.ask = false; self.closing = true; self.save(None); }
        end_modal(ui);
    }

    fn keys(&mut self, ui: &mut Ui) {
        // клавиши поля с текстом разбирает оно само
        if ui.key_mod(0x53, true, false) { self.save(None); }
        if ui.key_mod(0x53, true, true) { self.save_as(); }
        if self.typing.is_some() { return; }
        if ui.key(VK_ESCAPE) {
            if self.drag.take().is_some() { if let Some(w) = &mut self.work { w.rebuild(None); } } else { let h = self.hwnd; host::later(move || unsafe { PostMessageW(h, WM_CLOSE, 0, 0); }); }
        }
        if self.drag.is_some() { return; }
        if ui.key_mod(0x5A, true, false) { self.undo(true); }
        if ui.key_mod(0x59, true, false) || ui.key_mod(0x5A, true, true) { self.undo(false); }
        if ui.key_mod(0x43, true, false) { self.copy(); }
        if ui.key(VK_DELETE) { self.delete(); }
    }
}

fn inside(p: Pt, r: Px) -> Pt { (p.0.min(r.2 as f32).max(r.0 as f32), p.1.min(r.3 as f32).max(r.1 as f32)) }
fn crop_px(a: Pt, b: Pt) -> Px { (a.0.min(b.0).round() as i32, a.1.min(b.1).round() as i32, a.0.max(b.0).round() as i32, a.1.max(b.1).round() as i32) }

impl View for Editor {
    fn frame(&mut self, ui: &mut Ui) {
        self.take();
        let (p, s) = (ui.p, ui.c.s);
        let area = (76.0, 56.0, (ui.w - 88.0).max(1.0), (ui.h - 96.0).max(1.0));
        let Some(crop) = self.work.as_ref().map(|w| w.now.crop) else {
            chrome(ui, 0.0);
            let cx = ui.w / 2.0;
            match &self.err {
                None => ui.c.text_center(F::Semi, 15.0, cx, ui.h / 2.0, p.muted, "Открываю картинку…"),
                Some(e) => {
                    ui.c.text_center(F::Extra, 21.0, cx, ui.h / 2.0 - 34.0, p.ink, "Картинка не открылась");
                    ui.c.text_center(F::Medium, 14.5, cx, ui.h / 2.0 - 6.0, p.muted, e);
                    if button(ui, cx - 60.0, ui.h / 2.0 + 20.0, 120.0, 40.0, "Закрыть", Btn::Soft) { let h = self.hwnd; host::later(move || unsafe { PostMessageW(h, WM_CLOSE, 0, 0); }); }
                }
            }
            self.keys(ui);
            return;
        };
        let (mut m, mid) = place(area, crop, s, self.zoom, self.mid);
        self.mid = mid;
        if self.drag.is_some() { self.drag_on(ui, m); }
        let over = !self.ask && ui.hover(area.0, area.1, area.2, area.3);
        if over && ui.inp.wheel != 0.0 {
            let d = std::mem::take(&mut ui.inp.wheel);
            if ui.inp.ctrl {
                let (q, fit, was) = (m.from((ui.inp.mx, ui.inp.my)), fit_k(area, crop, s), m.k * s);
                let k = zoom_step(was, d).clamp(fit, 16.0);
                self.mid = (q.0 + (area.0 + area.2 / 2.0 - ui.inp.mx) * s / k, q.1 + (area.1 + area.3 / 2.0 - ui.inp.my) * s / k);
                self.zoom = (k > fit * 1.001).then_some(k);
            } else if ui.inp.shift { self.mid.0 -= d * 96.0 / m.k; } else { self.mid.1 -= d * 96.0 / m.k; }
        }
        let crop = self.work.as_ref().map_or(crop, |w| w.now.crop);
        (m, self.mid) = place(area, crop, s, self.zoom, self.mid);
        self.picture(ui, m, area);
        if over {
            ui.cursor(match self.tool {
                Tool::Pick if self.work.as_ref().is_some_and(|w| w.now.shapes.iter().any(|x| x.hit(m.from((ui.inp.mx, ui.inp.my)), 5.0 / m.k))) => Cursor::Move,
                Tool::Pick => Cursor::Arrow,
                Tool::Text => Cursor::IBeam,
                _ => Cursor::Cross,
            });
        }
        chrome(ui, 0.0);
        let hint = self.tools(ui);
        let hint = self.top(ui).unwrap_or(hint);
        self.text_field(ui, m, area);
        let size = format!("{} × {}, {:.0} %", crop.2 - crop.0, crop.3 - crop.1, m.k * s * 100.0);
        let (sw, y) = (ui.c.text_width(F::Semi, 13.0, &size), ui.h - 14.0);
        ui.c.text_fit(F::Medium, 13.0, area.0, y, ui.w - sw - area.0 - 40.0, p.muted, hint);
        ui.c.text_right(F::Semi, 13.0, ui.w - 14.0, y, p.muted, &size);
        let zx = ui.w - 14.0 - sw;
        if ui.hover(zx, ui.h - 34.0, sw, 30.0) { ui.cursor(Cursor::Hand); }
        // щелчок по масштабу: вписать или точка в точку
        if ui.clicked(zx, ui.h - 34.0, sw, 30.0) { self.zoom = if self.zoom.is_some() { None } else { Some(1.0) }; }
        if let Some(t) = &self.note {
            let tw = ui.c.text_width(F::Semi, 14.0, t) + 40.0;
            let (tx, ty) = (area.0 + (area.2 - tw) / 2.0, ui.h - 96.0);
            ui.c.shadow(tx, ty, tw, 42.0, 21.0, 10.0, p.shadow, 60);
            ui.c.rrect(tx, ty, tw, 42.0, 21.0, p.voice);
            ui.c.text(F::Semi, 14.0, tx + 20.0, ty + 26.5, p.on_voice, t);
        }
        if self.ask { self.ask_close(ui); } else {
            if over && ui.inp.pressed && !ui.inp.used && self.drag.is_none() { self.press(ui, m); }
            self.keys(ui);
        }
        // картинка нарисована раньше, чем разобраны щелчки и клавиши: показать их итог
        if ui.inp.pressed || ui.inp.used || !ui.inp.keys.is_empty() || self.work.as_ref().is_some_and(|w| w.stale.is_some()) { ui.animate(); }
    }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool { if id == 2 { host::kill_timer(hwnd, 2); self.note = None; } id == 2 }

    fn message(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg == self.theme_msg && msg != 0 { host::set_dark(theme_dark()); }
        if msg == MSG || msg == self.theme_msg && msg != 0 { host::redraw(hwnd); return Some(0); }
        None
    }

    fn closing(&mut self, hwnd: HWND) -> bool {
        self.end_text();
        if self.busy { self.closing = true; return false; }
        if self.sure || !self.dirty() { return true; }
        self.ask = true;
        host::redraw(hwnd);
        false
    }

    fn min_size(&self) -> (f32, f32) { (880.0, 560.0) }
}

/// следующий масштаб колесом; мимо «точка в точку» не проскакивает
fn zoom_step(k: f32, d: f32) -> f32 {
    let n = k * 1.2f32.powf(d);
    if (k - 1.0) * (n - 1.0) < 0.0 { 1.0 } else { n }
}

// ------------------------------------------------------------------ картинка поверх окон

pub fn run_pin(args: &[String]) {
    host::init_process();
    let Some(p) = args.first().filter(|a| !a.is_empty()) else { return };
    let src = Source::new(PathBuf::from(p));
    // в своём потоке: в главном COM однопоточный, и ожидание распаковщика не кончилось бы никогда
    let path = src.path.clone();
    match std::thread::spawn(move || load(&path)).join().unwrap_or_else(|_| Err("Не получилось прочитать картинку".into())) {
        Ok(pm) => pin(pm, src),
        Err(e) => { notify("Картинка не закрепилась", &e, "", None); return; }
    }
    run_windows();
}

struct Pin { pm: Pixmap, src: Source, k: f32, op: f32 }

/// показать картинку поверх окон, не отнимая фокус
fn pin(pm: Pixmap, src: Source) {
    let (wa, _) = work_area();
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let k = ((wa.2 - wa.0) as f32 * 0.5 / w).min((wa.3 - wa.1) as f32 * 0.5 / h).min(1.0);
    // следующие встают ступенькой, чтобы не закрыть предыдущую
    let (cls, mut n, mut o) = (wide("MimiPin"), 0, std::ptr::null_mut());
    loop { o = unsafe { FindWindowExW(std::ptr::null_mut(), o, cls.as_ptr(), std::ptr::null()) }; if o.is_null() || n >= 12 { break; } n += 1; }
    let mut sp = Spec::layered("MimiPin");
    sp.noactivate = false;
    (sp.w, sp.h) = pin_size(&pm, k);
    (sp.x, sp.y) = (wa.2 - sp.w - 24 - n * 30, wa.1 + 24 + n * 30);
    let hw = host::create(sp, Box::new(Pin { pm, src, k, op: 1.0 }));
    if !hw.is_null() { host::show(hw, false); }
}

fn pin_size(pm: &Pixmap, k: f32) -> (i32, i32) { (((pm.width() as f32 * k).round() as i32).max(1), ((pm.height() as f32 * k).round() as i32).max(1)) }
fn destroy(h: HWND) { host::later(move || unsafe { DestroyWindow(h); }); }

impl Pin {
    fn copy(&self) { let pm = self.pm.clone(); aside(move || { crate::shell::snip::copy_image(&pm); }); }
}

impl View for Pin {
    fn frame(&mut self, ui: &mut Ui) {
        let all = (0, 0, self.pm.width() as i32, self.pm.height() as i32);
        let to = (0, 0, ui.c.pw() as i32, ui.c.ph() as i32);
        stretch(&mut ui.c.pm, &self.pm, (0.0, 0.0), to.2 as f32 / all.2 as f32, all, to, 0.0, self.op);
        ui.c.rrect_stroke(0.5, 0.5, ui.w - 1.0, ui.h - 1.0, 0.0, 1.0, ui.p.accent.a((255.0 * self.op) as u8));
    }

    /// вся картинка — «заголовок»: двигает её сама Windows, поэтому на перетаскивание кадры не тратятся
    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_NCHITTEST => return Some(HTCAPTION as LRESULT),
            WM_NCLBUTTONDBLCLK => destroy(hwnd),
            WM_KEYDOWN if wp == VK_ESCAPE as usize => destroy(hwnd),
            WM_KEYDOWN if wp == 0x43 && unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => self.copy(),
            WM_NCRBUTTONDOWN => {}
            WM_NCRBUTTONUP => { let at = xy(lp); host::later(move || pin_menu(hwnd, at)); }
            WM_MOUSEWHEEL => {
                let d = (wp >> 16) as u16 as i16 as f32 / 120.0;
                // 8 — нажат Ctrl
                if wp & 8 != 0 { self.op = (self.op + d * 0.1).clamp(0.2, 1.0); host::redraw(hwnd); return Some(0); }
                let (w, h, scr) = (self.pm.width() as f32, self.pm.height() as f32, monitor_rect(hwnd, false));
                let hi = ((scr.right - scr.left) as f32 / w).min((scr.bottom - scr.top) as f32 / h).min(8.0);
                self.k = zoom_step(self.k, d * 0.6).min(hi).max((48.0 / w.max(h)).min(hi));
                let ((nw, nh), (cx, cy)) = (pin_size(&self.pm, self.k), xy(lp));
                // точка под курсором остаётся на месте
                host::later(move || unsafe {
                    let mut r: RECT = std::mem::zeroed();
                    GetWindowRect(hwnd, &mut r);
                    let at = |c: i32, a: i32, b: i32, n: i32| c - ((c - a) as f32 / (b - a).max(1) as f32 * n as f32).round() as i32;
                    SetWindowPos(hwnd, std::ptr::null_mut(), at(cx, r.left, r.right, nw), at(cy, r.top, r.bottom, nh), nw, nh, SWP_NOZORDER | SWP_NOACTIVATE);
                });
            }
            _ => return None,
        }
        Some(0)
    }

    fn dismiss(&mut self, hwnd: HWND) { destroy(hwnd); }
}

fn xy(lp: LPARAM) -> (i32, i32) { (lp as u16 as i16 as i32, (lp >> 16) as u16 as i16 as i32) }

/// меню картинки — отдельное окошко: сама она бывает меньше меню
struct PinMenu { m: Menu, pin: HWND }

fn pin_menu(pin: HWND, at: (i32, i32)) {
    let mut m = Menu::default();
    m.show(14.0, 10.0, vec![MenuItem::new("Скопировать", Some(Ic::Copy)).hint("Ctrl+C"), MenuItem::new("Править", Some(Ic::Pencil)), MenuItem::new("Закрыть", Some(Ic::Close)).hint("Esc")], 1);
    let mut sp = Spec::layered("MimiPinMenu");
    sp.noactivate = false;
    let s = host::scale_at(pin, at.0, at.1);
    (sp.w, sp.h) = ((260.0 * s) as i32, (156.0 * s) as i32);
    let r = monitor_rect(pin, true);
    (sp.x, sp.y) = ((at.0 - (14.0 * s) as i32).min(r.right - sp.w).max(r.left), (at.1 - (10.0 * s) as i32).min(r.bottom - sp.h).max(r.top));
    let h = host::create(sp, Box::new(PinMenu { m, pin }));
    if !h.is_null() { host::show(h, true); }
}

impl View for PinMenu {
    fn frame(&mut self, ui: &mut Ui) {
        if !self.m.open { return; }
        let (pick, pin) = (menu(ui, &mut self.m), self.pin);
        if self.m.open { return; }
        destroy(ui.hwnd);
        if let Some(i) = pick { host::later(move || pin_act(pin, i)); }
    }
    fn activated(&mut self, hwnd: HWND, active: bool) { if !active { destroy(hwnd); } }
    fn dismiss(&mut self, hwnd: HWND) { destroy(hwnd); }
}

fn pin_act(h: HWND, i: usize) {
    let edit = host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Pin) };
        if i == 0 { p.copy(); }
        (i == 1).then(|| (p.pm.clone(), p.src.clone()))
    }).flatten();
    if let Some((pm, src)) = edit { open(Some(pm), src); }
    if i > 0 { destroy(h); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white(w: u32, h: u32) -> Pixmap { let mut p = Pixmap::new(w, h).unwrap(); p.fill(tiny_skia::Color::WHITE); p }
    fn px(p: &Pixmap, x: u32, y: u32) -> [u8; 4] { let i = ((y * p.width() + x) * 4) as usize; p.data()[i..i + 4].try_into().unwrap() }
    fn sh(tool: Tool, pts: &[Pt]) -> Shape { Shape { tool, pts: pts.to_vec(), text: "7".into(), col: COLORS[0], w: 6.0 } }
    fn tmp(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("mimi_draw_{}_{n}", std::process::id())); std::fs::create_dir_all(&d).unwrap(); d }

    #[test]
    fn undo_and_redo() {
        let mut w = Work::new(white(200, 100));
        let clean = w.done.pm.clone();
        assert!(!w.undo() && !w.redo());
        w.add(sh(Tool::Line, &[(10.0, 50.0), (190.0, 50.0)]));
        let one = w.done.pm.clone();
        w.add(sh(Tool::Num, &[(100.0, 50.0)]));
        assert_eq!(w.next_num(), 8);
        let two = w.done.pm.clone();
        assert!(clean != one && one != two);
        w.undo();
        assert!(w.done.pm == one && w.now.ver == 1);
        w.undo();
        assert!(w.done.pm == clean && w.now.ver == 0);
        w.redo();
        w.redo();
        assert!(w.done.pm == two && w.now.ver == 2 && !w.redo());
        // новая правка после отмены стирает отменённое, а сохранённый вид ни с чем не путается
        w.undo();
        w.add(sh(Tool::Frame, &[(5.0, 5.0), (60.0, 60.0)]));
        assert!(!w.redo() && w.now.ver == 3);
        // удалить и вернуть
        w.change(|d| { d.shapes.remove(0); });
        w.change(|d| { d.shapes.clear(); });
        assert!(w.done.pm == clean);
        w.undo();
        w.undo();
        assert_eq!(w.now.shapes.len(), 2);
    }

    #[test]
    fn hits_shapes() {
        let l = sh(Tool::Line, &[(10.0, 10.0), (110.0, 110.0)]);
        assert!(l.hit((60.0, 60.0), 0.0) && l.hit((60.0, 63.0), 0.0) && !l.hit((60.0, 80.0), 2.0) && !l.hit((130.0, 130.0), 2.0));
        let f = sh(Tool::Frame, &[(110.0, 110.0), (10.0, 10.0)]);
        assert!(f.hit((10.0, 60.0), 0.0) && f.hit((60.0, 111.0), 0.0) && !f.hit((60.0, 60.0), 5.0));
        let h = sh(Tool::Hide, &[(10.0, 10.0), (110.0, 110.0)]);
        assert!(h.hit((60.0, 60.0), 0.0) && !h.hit((120.0, 60.0), 2.0));
        assert!(h.moved((50.0, 0.0)).hit((150.0, 60.0), 0.0));
        let t = sh(Tool::Text, &[(10.0, 10.0)]);
        assert!(t.hit((20.0, 30.0), 0.0) && !t.hit((9.0, 80.0), 2.0));
    }

    #[test]
    fn coordinates_survive_zoom() {
        let (area, crop) = ((76.0, 56.0, 1000.0, 600.0), (100, 50, 2660, 1490));
        for s in [1.0, 1.25, 2.0] { for zoom in [None, Some(1.0), Some(3.3)] {
            let (m, mid) = place(area, crop, s, zoom, (900.0, 700.0));
            for p in [(100.0, 50.0), (1234.5, 678.9)] { let b = m.from(m.to(p)); assert!(dist(b, p) < 0.01, "{b:?} {p:?}"); }
            let c = m.to(mid);
            assert!((c.0 - 576.0).abs() < 1.0 && (c.1 - 356.0).abs() < 1.0, "{c:?}");
            if zoom.is_none() { let (a, b) = (m.to((100.0, 50.0)), m.to((2660.0, 1490.0))); assert!(a.0 >= 75.0 && a.1 >= 55.0 && b.0 <= 1077.0 && b.1 <= 657.0); }
        } }
        // маленькая не растягивается, а за край не уехать
        assert_eq!(fit_k(area, (0, 0, 100, 50), 1.0), 1.0);
        let (m, _) = place(area, crop, 1.0, Some(1.0), (-9000.0, 9000.0));
        assert!((m.to((100.0, 0.0)).0 - 76.0).abs() < 1.0 && (m.to((0.0, 1490.0)).1 - 656.0).abs() < 1.0);
        assert_eq!((zoom_step(0.95, 1.0), zoom_step(1.05, -1.0)), (1.0, 1.0));
    }

    /// мозаику в сохранённом файле не разобрать: в клетке один цвет, а разные мелкие надписи дают почти одно и то же
    #[test]
    fn hidden_stays_hidden() {
        let d = tmp("hide");
        let save = |t: &str, n: &str| {
            let mut c = Canvas::new(300, 120, 1.0);
            c.clear(Rgba::rgb(255, 255, 255));
            c.text(F::Medium, 15.0, 42.0, 62.0, Rgba::rgb(20, 20, 20), t);
            let was = c.pm.clone();
            let mut w = Work::new(c.pm);
            w.add(sh(Tool::Hide, &[(230.4, 40.2), (30.0, 70.0)]));
            assert!(write(&d.join(n), &w.out().unwrap()));
            let got = load(&d.join(n)).unwrap();
            assert_eq!((got.width(), got.height()), (300, 120));
            for y in 0..120 { for x in 0..300 { if !(30..231).contains(&x) || !(40..70).contains(&y) { assert_eq!(px(&got, x, y), px(&was, x, y)); } } }
            got
        };
        let (a, b) = (save("4276 1609 8532 0174", "a.png"), save("5813 9940 2267 3385", "b.png"));
        let v = cells(&a, (30, 40, 231, 70));
        assert!(v.len() <= 8 && v.iter().all(|c| c.0 .2 - c.0 .0 >= 24 && c.0 .3 - c.0 .1 >= 24), "{v:?}");
        for (c, _) in &v { for y in c.1..c.3 { for x in c.0..c.2 { assert_eq!(px(&a, x as u32, y as u32), px(&a, c.0 as u32, c.1 as u32)); } } }
        for (x, y) in a.data().chunks(4).zip(b.data().chunks(4)).skip(40 * 300).take(30 * 300) { assert!(x[0].abs_diff(y[0]) <= 16); }
        // под полупрозрачным тоже ничего не остаётся
        let mut p = Pixmap::new(60, 60).unwrap();
        for (i, q) in p.data_mut().chunks_exact_mut(4).enumerate() { if i % 3 == 0 { q.copy_from_slice(&[90, 0, 0, 128]); } }
        let mut w = Work::new(p);
        w.add(sh(Tool::Hide, &[(0.0, 0.0), (60.0, 60.0)]));
        assert!(w.done.pm.data().chunks(4).all(|q| q == &w.done.pm.data()[..4] && q[0] <= q[3]));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn crop_and_full_size() {
        let mut w = Work::new(white(2560, 1440));
        w.add(sh(Tool::Line, &[(1000.0, 700.0), (1400.0, 700.0)]));
        let o = w.out().unwrap();
        assert_eq!((o.width(), o.height()), (2560, 1440));
        assert_eq!((px(&o, 1200, 700), px(&o, 1200, 720)), ([226, 56, 56, 255], [255; 4]));
        w.change(|d| d.crop = (1100, 600, 1300, 750));
        let o = w.out().unwrap();
        assert_eq!((o.width(), o.height(), px(&o, 100, 100), px(&o, 100, 0)), (200, 150, [226, 56, 56, 255], [255; 4]));
        w.undo();
        assert_eq!(w.out().unwrap().width(), 2560);
    }

    /// точка в точку — та же картинка; частями — то же, что целиком
    #[test]
    fn view_is_true() {
        let mut p = Pixmap::new(90, 70).unwrap();
        for (i, b) in p.data_mut().chunks_exact_mut(4).enumerate() { b.copy_from_slice(&[(i % 251) as u8, (i % 83) as u8, (i % 7 * 30) as u8, 255]); }
        let all = (0, 0, 90, 70);
        let mut o = Pixmap::new(90, 70).unwrap();
        stretch(&mut o, &p, (0.0, 0.0), 1.0, all, all, 1.0, 1.0);
        assert!(o == p);
        for k in [0.31, 0.77, 2.6] {
            let (mut a, mut b) = (Pixmap::new(60, 50).unwrap(), Pixmap::new(60, 50).unwrap());
            stretch(&mut a, &p, (-7.0, 3.0), k, all, (0, 0, 60, 50), 1.0, 1.0);
            for r in [(0, 0, 23, 50), (23, 0, 60, 11), (23, 11, 60, 50)] { stretch(&mut b, &p, (-7.0, 3.0), k, all, r, 1.0, 1.0); }
            assert!(a == b, "{k}");
        }
        let mut c = Pixmap::new(10, 10).unwrap();
        stretch(&mut c, &white(37, 37), (0.0, 0.0), 10.0 / 37.0, (0, 0, 37, 37), (0, 0, 10, 10), 0.0, 0.5);
        assert!(c.data().iter().all(|b| (127..=128).contains(b)));
    }

    #[test]
    fn reads_and_refuses() {
        let d = tmp("load");
        let at = |n: &str, b: &[u8]| { let p = d.join(n); std::fs::write(&p, b).unwrap(); p };
        let png = white(20, 10).encode_png().unwrap();
        assert!(load(&at("a.png", &png)).unwrap() == white(20, 10));
        // BMP 2×1, 24 бита: синяя и красная точки; имя файла значения не имеет
        let mut bmp = b"BM\x3e\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x02\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
        bmp.resize(54, 0);
        bmp.extend_from_slice(&[255, 0, 0, 0, 0, 255, 0, 0]);
        let b = load(&at("b.png", &bmp)).unwrap();
        assert_eq!((px(&b, 0, 0), px(&b, 1, 0)), ([0, 0, 255, 255], [255, 0, 0, 255]));
        assert!(load(&d.join("нет.png")).unwrap_err().contains("нет доступа"));
        assert!(load(&at("c.png", b"GIF89a")).unwrap_err().contains("PNG, JPG"));
        assert!(load(&at("d.png", b"")).unwrap_err().contains("PNG, JPG"));
        assert!(load(&at("e.png", &png[..30])).unwrap_err().contains("повреждена"));
        assert!(load(&at("f.jpg", &[0xFF, 0xD8, 0xFF, 0xE0, 0, 1])).unwrap_err().contains("повреждена"));
        // заголовок обещает 60000×60000, а данных нет
        let mut big = bmp.clone();
        big[18..26].copy_from_slice(&[0x60, 0xEA, 0, 0, 0x60, 0xEA, 0, 0]);
        assert!(load(&at("g.bmp", &big)).is_err());
        // чужая картинка: правки ложатся рядом, свободное имя
        let p = at("фото.jpg", b"x");
        assert_eq!(beside(&p), d.join("фото — правка.png"));
        at("фото — правка.png", b"x");
        assert_eq!(beside(&p), d.join("фото — правка 2.png"));
        assert!(fits(&[p.clone()]) && !fits(&[p.clone(), p]) && !fits(&[d.clone()]));
        // записать некуда: честный отказ, лишнего файла не остаётся
        assert!(!write(&d, &white(4, 4)));
        assert_eq!(std::fs::read_dir(d.parent().unwrap()).unwrap().flatten().filter(|e| e.path().to_string_lossy().starts_with(&*d.to_string_lossy())).count(), 1);
        let _ = std::fs::remove_dir_all(d);
    }

    /// цена на экране 2560×1440: MIMI_COST=1 cargo test --release draw_cost -- --nocapture
    #[test]
    fn draw_cost() {
        if std::env::var("MIMI_COST").is_err() { return; }
        let mut e = sample();
        println!("кадр без перемен {:.1?} мс", host::cost(&mut e, 2048.0, 1152.0, 1.25, 20));
        e.drag = Some(Drag::Move(0, (0.0, 0.0), (5.0, 5.0), true));
        let t = std::time::Instant::now();
        let w = e.work.as_mut().unwrap();
        w.rebuild(None);
        println!("собрать холст {:.1?}", t.elapsed());
        let (src, mut v) = (&w.done.pm, Pixmap::new(2450, 1320).unwrap());
        let t = std::time::Instant::now();
        stretch(&mut v, src, (0.0, 0.0), 0.92, w.now.crop, (0, 0, 2450, 1320), 1.0, 1.0);
        println!("весь показ {:.1?}", t.elapsed());
        let t = std::time::Instant::now();
        stretch(&mut v, src, (0.0, 0.0), 0.92, w.now.crop, (300, 300, 700, 500), 1.0, 1.0);
        println!("показ одной фигуры {:.1?}", t.elapsed());
        let t = std::time::Instant::now();
        std::hint::black_box(cells(src, (0, 0, 2560, 1440)));
        println!("мозаика на весь снимок {:.1?}", t.elapsed());
    }

    /// выдуманный снимок со всеми инструментами
    fn sample() -> Editor {
        let mut c = Canvas::new(2560, 1440, 1.0);
        c.clear(Rgba::rgb(238, 240, 244));
        c.rrect(200.0, 140.0, 2160.0, 1160.0, 24.0, Rgba::rgb(255, 255, 255));
        c.text(F::Extra, 54.0, 280.0, 260.0, Rgba::rgb(30, 30, 36), "Настройки учётной записи");
        for (i, t) in ["Имя: Мими Котова", "Почта: mimi@example.com", "Телефон: +7 900 000-00-00", "Подписка: до 14 марта", "Язык: русский", "Уведомления: включены"].iter().enumerate() {
            c.text(F::Semi, 34.0, 280.0, 400.0 + i as f32 * 110.0, Rgba::rgb(60, 60, 70), t);
            c.rect(280.0, 440.0 + i as f32 * 110.0, 1900.0, 2.0, Rgba::rgb(226, 228, 234));
        }
        c.rrect(1800.0, 1120.0, 420.0, 100.0, 24.0, Rgba::rgb(38, 112, 232));
        c.text(F::Bold, 38.0, 1905.0, 1184.0, Rgba::rgb(255, 255, 255), "Сохранить");
        let mut e = blank(Source { path: PathBuf::from("Снимок 2026-12-27 120000.png"), ours: true, unsaved: false });
        let mut w = Work::new(c.pm);
        let s = |tool, pts: &[Pt], text: &str, c: usize, t: usize| Shape { tool, pts: pts.to_vec(), text: text.into(), col: COLORS[c], w: THICK[t] * 1.33 };
        w.add(s(Tool::Arrow, &[(1300.0, 900.0), (1770.0, 1150.0)], "", 0, 1));
        w.add(s(Tool::Frame, &[(1780.0, 1100.0), (2240.0, 1240.0)], "", 0, 1));
        w.add(s(Tool::Text, &[(900.0, 850.0)], "Нажмите сюда", 0, 1));
        w.add(s(Tool::Hide, &[(390.0, 470.0), (760.0, 660.0)], "", 0, 0));
        w.add(s(Tool::Marker, &[(280.0, 720.0), (700.0, 720.0)], "", 1, 1));
        for (i, c) in [2, 3, 5].into_iter().enumerate() { w.add(s(Tool::Num, &[(240.0, 390.0 + i as f32 * 110.0)], &(i + 1).to_string(), c, 1)); }
        w.add(s(Tool::Pen, &(0..80).map(|i| (1300.0 + i as f32 * 8.0, 500.0 + (i as f32 / 6.0).sin() * 60.0)).collect::<Vec<_>>(), "", 4, 0));
        w.add(s(Tool::Line, &[(280.0, 1010.0), (680.0, 1010.0)], "", 3, 2));
        e.work = Some(w);
        e
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn draw_shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let mut e = sample();
        e.work.as_ref().unwrap().out().unwrap().save_png(format!("{dir}/draw_out.png")).unwrap();
        for dark in [false, true] {
            host::set_dark(dark);
            let n = if dark { "dark" } else { "light" };
            let shot = |v: &mut dyn View, t: &str, w: f32, h: f32| host::snapshot(v, w, h, 1.25, &format!("{dir}/draw_{t}_{n}.png"), false, None);
            (e.tool, e.sel) = (Tool::Pick, Some(2));
            shot(&mut e, "main", 1240.0, 820.0);
            (e.tool, e.sel, e.zoom, e.mid) = (Tool::Marker, None, Some(2.0), (560.0, 520.0));
            e.note = Some("Скопировано".into());
            shot(&mut e, "zoom", 880.0, 560.0);
            (e.tool, e.zoom, e.note) = (Tool::Text, None, None);
            e.typing = Some(((1300.0, 620.0), TextEdit::new("Моя подпись")));
            shot(&mut e, "text", 1000.0, 660.0);
            (e.typing, e.tool, e.ask) = (None, Tool::Hide, true);
            shot(&mut e, "ask", 1000.0, 660.0);
            e.ask = false;
            let mut bad = blank(Source { path: PathBuf::from("x.png"), ours: false, unsaved: false });
            bad.err = Some("Картинка повреждена, прочитать её не получилось.".into());
            shot(&mut bad, "bad", 880.0, 560.0);
            let mut m = Menu::default();
            m.show(14.0, 10.0, vec![MenuItem::new("Скопировать", Some(Ic::Copy)).hint("Ctrl+C"), MenuItem::new("Править", Some(Ic::Pencil)), MenuItem::new("Закрыть", Some(Ic::Close)).hint("Esc")], 1);
            host::snapshot(&mut PinMenu { m, pin: std::ptr::null_mut() }, 260.0, 156.0, 1.25, &format!("{dir}/draw_menu_{n}.png"), true, None);
            let pm = e.work.as_ref().unwrap().out().unwrap();
            host::snapshot(&mut Pin { pm, src: e.src.clone(), k: 0.3, op: 0.7 }, 614.4, 345.6, 1.25, &format!("{dir}/draw_pin_{n}.png"), true, None);
        }
        host::set_dark(true);
    }
}
