//! Быстрый просмотр: пробел открывает выбранный файл прямо в окне Mimi Files, стрелки листают соседние.
//! Картинку, текст и страницы PDF готовит отдельный поток, видео и звук играет `video::Player`.

use super::fs::{self, Entry};
use crate::gfx::{Img, F};
use crate::host::{self, Ui};
use crate::icons::Loader;
use crate::term::font;
use crate::util::*;
use crate::video::{self, Player};
use crate::widgets::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

pub const MSG_VIDEO: u32 = host::WM_APP_USER + 40;
/// кадры видео
pub const TIMER: usize = 7;
/// больше на экране не видно, а памяти уходит много
const MAX_PX: u32 = 2560;
const MAX_TEXT: usize = 512 * 1024;
const TOP: f32 = 60.0;
const PLAY_H: f32 = 64.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Image, Media, Pdf, Text, Other }

enum Ready { Image(Img, (u32, u32)), Text(Vec<String>, bool), Page(Img, u32, u32), Folder(usize, u64, bool), Nothing }

pub struct Peek {
    pub path: PathBuf,
    e: Entry,
    kind: Kind,
    got: Arc<Mutex<Option<Ready>>>,
    show: Option<Ready>,
    /// номера страниц для потока, который держит PDF; пропал — поток закончит
    pages: Option<Sender<u32>>,
    asked: u32,
    video: Option<Player>,
    broken: bool,
    sc: Scroll,
    /// текст, разбитый по ширине окна: (знаков в строке, строки)
    wrapped: Option<(usize, Vec<(usize, usize, usize)>)>,
    vol: f32,
}

/// что сделать окну
#[derive(PartialEq, Debug)]
pub enum Do { Stay, Close, Open, Step(isize) }

fn kind_of(e: &Entry) -> Kind {
    if e.dir { return Kind::Other; }
    let x = e.ext.as_str();
    if fs::is_image(x) { Kind::Image }
    else if fs::is_video(x) || matches!(x, "mp3" | "wav" | "flac" | "m4a" | "aac" | "wma") { Kind::Media }
    else if x == "pdf" { Kind::Pdf }
    // остальное пробуем как текст: двоичное распознаётся по содержимому
    else if matches!(x, "exe" | "msi" | "dll" | "zip" | "7z" | "rar" | "iso" | "lnk" | "docx" | "xlsx" | "pptx") { Kind::Other }
    else { Kind::Text }
}

impl Peek {
    pub fn open(e: &Entry, hwnd: HWND) -> Peek {
        let kind = kind_of(e);
        let got = Arc::new(Mutex::new(None));
        let mut p = Peek { path: e.path.clone(), e: e.clone(), kind, got: got.clone(), show: None, pages: None, asked: 0, video: None, broken: false, sc: Scroll::default(), wrapped: None,
            vol: setting("PeekVolume").and_then(|s| s.parse().ok()).unwrap_or(0.6) };
        let (path, dir, h) = (e.path.clone(), e.dir, hwnd as usize);
        let done = move |r: Ready| { *got.lock().unwrap_or_else(|e| e.into_inner()) = Some(r); host::redraw(h as HWND); };
        match kind {
            Kind::Media => {
                p.video = Player::open(&path.to_string_lossy(), hwnd, MSG_VIDEO);
                p.broken = p.video.is_none();
                if let Some(v) = &p.video { v.volume(p.vol); v.play(); host::set_timer(hwnd, TIMER, 10); }
            }
            Kind::Image => { std::thread::spawn(move || done(picture(&path, MAX_PX).map_or(Ready::Nothing, |(i, s)| Ready::Image(i, s)))); }
            Kind::Text => { std::thread::spawn(move || done(text(&path).map_or(Ready::Nothing, |(l, cut)| Ready::Text(l, cut)))); }
            Kind::Pdf => {
                let (tx, rx) = channel();
                let _ = tx.send(0);
                p.pages = Some(tx);
                std::thread::spawn(move || {
                    let Ok(doc) = pdf(&path) else { return done(Ready::Nothing) };
                    let n = doc.PageCount().unwrap_or(0);
                    while let Ok(mut i) = rx.recv() {
                        // пролистали дальше, пока рисовалась прошлая страница
                        while let Ok(j) = rx.try_recv() { i = j; }
                        done(pdf_page(&doc, i).map_or(Ready::Nothing, |img| Ready::Page(img, i, n)));
                    }
                });
            }
            Kind::Other if dir => { std::thread::spawn(move || { let (n, size, all) = weigh(&path); done(Ready::Folder(n, size, all)); }); }
            Kind::Other => {}
        }
        p
    }

    /// READY, ENDED, FAILED, SEEKED от проигрывателя
    pub fn video_said(&mut self, what: usize) { if what == video::FAILED { self.broken = true; self.video = None; } }

    /// таймер кадров: true — рисовать
    pub fn tick(&mut self, hwnd: HWND) -> bool {
        let Some(v) = &mut self.video else { host::kill_timer(hwnd, TIMER); return false };
        let Some((w, h)) = v.size() else { return v.playing() };
        let mut r = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut r); }
        let s = host::dpi_scale(hwnd);
        let (w, h) = video::fit(w as f32, h as f32, r.right as f32 - 48.0 * s, r.bottom as f32 - (TOP + PLAY_H + 24.0) * s);
        v.frame(w.max(2.0) as u32, h.max(2.0) as u32)
    }

    pub fn frame(&mut self, ui: &mut Ui, ld: &mut Loader) -> Do {
        let p = ui.p;
        let mut act = Do::Stay;
        if let Some(r) = self.got.lock().unwrap_or_else(|e| e.into_inner()).take() { self.show = Some(r); self.wrapped = None; }
        let (x, y, w, mut h) = (12.0, TOP, ui.w - 24.0, ui.h - TOP - 12.0);
        // шапка
        ui.nodrag(16.0, 10.0, 38.0, 38.0);
        if icon_button(ui, 16.0, 11.0, 36.0, Ic::Back, p.ink) { act = Do::Close; }
        let right = ui.w - 42.0 * 3.0 - 18.0;
        let bw = 104.0;
        ui.nodrag(right - bw, 10.0, bw, 38.0);
        if button(ui, right - bw, 11.0, bw, 36.0, "Открыть", Btn::Primary) { act = Do::Open; }
        let title = self.e.name.clone();
        ui.c.text_fit(F::Bold, 15.5, 64.0, 28.0, right - bw - 80.0, p.ink, &title);
        ui.c.text_fit(F::Semi, 12.5, 64.0, 46.0, right - bw - 80.0, p.muted, &self.about());
        ui.c.rrect(x, y, w, h, 22.0, p.surface);
        if self.video.is_some() { h -= PLAY_H; self.player(ui, x, y + h, w); }

        match (&self.show, self.kind) {
            (Some(Ready::Image(i, _)), _) => {
                let (iw, ih) = (i.w() as f32 / ui.c.s, i.h() as f32 / ui.c.s);
                // маленькую картинку не растягивать
                let (dw, dh) = if iw <= w - 24.0 && ih <= h - 24.0 { (iw, ih) } else { video::fit(iw, ih, w - 24.0, h - 24.0) };
                ui.c.image_round(i, x + (w - dw) / 2.0, y + (h - dh) / 2.0, dw, dh, 12.0_f32.min(dw / 4.0).min(dh / 4.0));
            }
            (Some(Ready::Page(i, n, all)), _) => {
                let (n, all) = (*n, *all);
                let (dw, dh) = video::fit(i.w() as f32, i.h() as f32, w - 48.0, h - 60.0);
                let (px, py) = (x + (w - dw) / 2.0, y + 12.0);
                ui.c.shadow(px, py, dw, dh, 4.0, 10.0, p.shadow, 60);
                ui.c.image(i, px, py, dw, dh, 1.0);
                ui.c.text_center(F::Semi, 13.0, x + w / 2.0, y + h - 16.0, p.muted, &format!("Страница {} из {all}", n + 1));
                let dn = ui.key(VK_NEXT) || ui.key(VK_DOWN) || ui.inp.wheel < 0.0;
                let up = ui.key(VK_PRIOR) || ui.key(VK_UP) || ui.inp.wheel > 0.0;
                let want = if dn { (self.asked + 1).min(all.saturating_sub(1)) } else if up { self.asked.saturating_sub(1) } else { self.asked };
                if want != self.asked { self.asked = want; if let Some(t) = &self.pages { let _ = t.send(want); } }
            }
            (Some(Ready::Text(..)), _) => self.page(ui, x, y, w, h),
            (None, Kind::Image | Kind::Text | Kind::Pdf) => ui.c.text_center(F::Semi, 14.0, x + w / 2.0, y + h / 2.0, p.muted, "Открываю…"),
            _ => match self.video.as_ref().filter(|v| v.size().is_some()) {
                Some(v) => {
                    if let Some(i) = v.img() {
                        let (iw, ih) = (i.w() as f32 / ui.c.s, i.h() as f32 / ui.c.s);
                        // пока окно тянут, кадр прежнего размера
                        let (dw, dh) = if iw <= w && ih <= h { (iw, ih) } else { video::fit(iw, ih, w, h) };
                        ui.c.image(i, x + (w - dw) / 2.0, y + (h - dh) / 2.0, dw, dh, 1.0);
                    }
                    if ui.clicked(x, y, w, h) { self.toggle(); }
                }
                None => self.card(ui, ld, x, y, w, h),
            },
        }

        if ui.key(VK_SPACE) || ui.key(VK_ESCAPE) || ui.key(VK_BACK) { act = Do::Close; }
        else if ui.key(VK_RETURN) { act = Do::Open; }
        else if ui.key(VK_LEFT) || ui.key(VK_UP) { act = Do::Step(-1); }
        else if ui.key(VK_RIGHT) || ui.key(VK_DOWN) { act = Do::Step(1); }
        ui.inp.chars.clear();
        act
    }

    fn about(&self) -> String {
        let mut v = vec![self.e.kind()];
        if let Some(Ready::Image(_, (w, h))) = &self.show { v.push(format!("{w} × {h}")); }
        if let Some((w, h)) = self.video.as_ref().and_then(|v| v.size()) { v.push(format!("{w} × {h}")); }
        if let Some(Ready::Folder(n, size, all)) = &self.show {
            v.push(plural(*n, "файл", "файла", "файлов"));
            v.push(format!("{}{}", if *all { "" } else { "больше " }, fmt_size(*size)));
        } else if !self.e.dir { v.push(fmt_size(self.e.size)); }
        if let Some(Ready::Text(_, true)) = &self.show { v.push("показано начало".into()); }
        v.join(" · ")
    }

    /// значок и слова, когда показать содержимое нельзя
    fn card(&self, ui: &mut Ui, ld: &mut Loader, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        let s = 112.0;
        let (ix, iy) = (x + (w - s) / 2.0, y + h / 2.0 - s);
        let known = crate::icons::builtin(if self.e.dir { "folder" } else { crate::icons::builtin_for_ext(&self.e.ext) });
        let own = matches!(self.e.ext.as_str(), "exe" | "lnk" | "msi").then(|| ld.get(&self.path.to_string_lossy(), (s * ui.c.s) as u32, false)).flatten();
        if let Some(i) = own.or(known) { ui.c.image(&i, ix, iy, s, s, 1.0); }
        let t = if self.broken { "Windows не умеет играть этот файл" } else if self.video.is_some() || self.e.dir { "" } else { "Посмотреть внутрь можно только в программе" };
        ui.c.text_center(F::Bold, 16.0, x + w / 2.0, y + h / 2.0 + 34.0, p.ink, &ui.c.ellipsize(F::Bold, 16.0, &self.e.name, w - 60.0));
        ui.c.text_center(F::Semi, 13.5, x + w / 2.0, y + h / 2.0 + 58.0, p.muted, t);
    }

    fn toggle(&self) {
        let Some(v) = &self.video else { return };
        if v.playing() { v.pause(); } else { if v.duration() > 0.0 && v.time() >= v.duration() - 0.05 { v.seek(0.0); } v.play(); }
    }

    fn player(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        let Some(v) = &self.video else { return };
        let (t, d, on) = (v.time(), v.duration(), v.playing());
        if icon_button(ui, x + 16.0, y + 12.0, 40.0, if on { Ic::Pause } else { Ic::Play }, p.ink) { self.toggle(); }
        let Some(v) = &self.video else { return };
        ui.c.text(F::Semi, 13.0, x + 68.0, y + 37.0, p.muted, &clock(t));
        let bar = (w - 68.0 - 50.0 - 60.0 - 190.0).max(60.0);
        let mut k = if d > 0.0 { (t / d) as f32 } else { 0.0 };
        if slider(ui, id("peek-time"), x + 118.0, y + 20.0, bar, &mut k) && d > 0.0 { v.seek(k as f64 * d); }
        ui.c.text(F::Semi, 13.0, x + 130.0 + bar, y + 37.0, p.muted, &clock(d));
        icon(ui.c, if self.vol < 0.01 { Ic::Mute } else { Ic::Speaker(2) }, x + w - 160.0, y + 22.0, 20.0, p.muted);
        if slider(ui, id("peek-vol"), x + w - 132.0, y + 20.0, 112.0, &mut self.vol) { v.volume(self.vol); set_setting("PeekVolume", &format!("{:.2}", self.vol)); }
        // у звука кадров нет: полоса идёт сама
        if on && v.size().is_none() { ui.animate_slow(); }
    }

    fn page(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let Some(Ready::Text(lines, _)) = &self.show else { return };
        let p = ui.p;
        let px = (14.0 * ui.c.s).round();
        let (cw, ch) = font::cell(px);
        let row = (ch as f32 * 1.35).round();
        let cols = (((w - 48.0) * ui.c.s) as i32 / cw).max(8) as usize;
        if self.wrapped.as_ref().is_none_or(|v| v.0 != cols) { self.wrapped = Some((cols, wrap(lines, cols))); }
        let Some((_, rows)) = &self.wrapped else { return };
        for (vk, d) in [(VK_DOWN, 60.0), (VK_UP, -60.0), (VK_NEXT, h * 0.9), (VK_PRIOR, -h * 0.9), (VK_HOME, f32::MIN), (VK_END, f32::MAX)] {
            if ui.key(vk) { self.sc.target = (self.sc.target + d).clamp(0.0, self.sc.max()); ui.animate(); }
        }
        let rh = row / ui.c.s;
        let off = scroll_begin(ui, id("peek"), &mut self.sc, x, y + 8.0, w, h - 16.0);
        let (from, n) = ((off / rh).max(0.0) as usize, (h / rh) as usize + 2);
        for (i, (line, a, b)) in rows.iter().enumerate().skip(from).take(n) {
            let yy = ((y + 20.0 - off + i as f32 * rh) * ui.c.s).round() as i32;
            let xx = ((x + 24.0) * ui.c.s).round() as i32;
            for (k, c) in lines[*line][*a..*b].chars().enumerate() { if c > ' ' { font::draw(ui.c, c, false, px, xx + k as i32 * cw, yy, false, p.ink); } }
        }
        let content = rows.len() as f32 * rh + 24.0;
        scroll_end(ui, id("peek"), &mut self.sc, x, y + 8.0, w, h - 16.0, content);
    }
}

fn clock(t: f64) -> String {
    let t = t.max(0.0) as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

/// Разбить строки по cols знаков, по возможности на пробеле: (строка, начало, конец) в байтах
fn wrap(lines: &[String], cols: usize) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for (n, l) in lines.iter().enumerate() {
        let mut a = 0;
        loop {
            let rest = &l[a..];
            let Some((cut, _)) = rest.char_indices().nth(cols) else { out.push((n, a, l.len())); break };
            let end = rest[..cut].rfind(' ').map(|i| i + 1).filter(|i| *i > cut / 2).unwrap_or(cut);
            out.push((n, a, a + end));
            a += end;
        }
    }
    out
}

/// содержимое папки: файлов, байт, успели ли всё посчитать за две секунды
fn weigh(dir: &Path) -> (usize, u64, bool) {
    let t = std::time::Instant::now();
    let (mut n, mut size, mut stack) = (0, 0, vec![dir.to_path_buf()]);
    while let Some(d) = stack.pop() {
        if t.elapsed().as_secs() >= 2 { return (n, size, false); }
        for e in fs::list(&d).unwrap_or_default() { if e.dir { if e.attr & 0x400 == 0 { stack.push(e.path); } } else { n += 1; size += e.size; } }
    }
    (n, size, true)
}

/// строки текста и «это только начало»; None — файл двоичный
fn text(path: &Path) -> Option<(Vec<String>, bool)> {
    use std::io::Read;
    let mut b = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_TEXT as u64 + 1).read_to_end(&mut b).ok()?;
    let cut = b.len() > MAX_TEXT;
    b.truncate(MAX_TEXT);
    let s = decode(&b, cut)?;
    Some((s.lines().map(|l| l.replace('\t', "    ").chars().filter(|c| !c.is_control()).collect()).collect(), cut))
}

fn decode(b: &[u8], cut: bool) -> Option<String> {
    let wide = |b: &[u8], le: bool| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect::<Vec<_>>());
    match b {
        [0xEF, 0xBB, 0xBF, r @ ..] => return Some(String::from_utf8_lossy(r).into_owned()),
        [0xFF, 0xFE, r @ ..] => return Some(wide(r, true)),
        [0xFE, 0xFF, r @ ..] => return Some(wide(r, false)),
        _ => {}
    }
    if b.contains(&0) { return None; }
    match std::str::from_utf8(b) {
        Ok(s) => Some(s.to_string()),
        // знак разрезан там, где мы перестали читать
        Err(e) if cut && e.valid_up_to() + 4 > b.len() => Some(String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned()),
        Err(_) => Some(ansi(b)),
    }
}

/// старая русская кодировка Windows
fn ansi(b: &[u8]) -> String {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;
    let mut w = vec![0u16; b.len()];
    let n = unsafe { MultiByteToWideChar(1251, 0, b.as_ptr(), b.len() as i32, w.as_mut_ptr(), w.len() as i32) };
    String::from_utf16_lossy(&w[..n.max(0) as usize])
}

/// COM на всё время работы. CoInitializeEx здесь не годится: поток закончится и закроет COM, а windows-rs помнит адреса своих фабрик
fn com() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe { let _ = windows::Win32::System::Com::CoIncrementMTAUsage(); });
}

/// Картинка с диска не больше max точек по длинной стороне, повёрнутая как снимали; второе — настоящий размер
fn picture(path: &Path, max: u32) -> Option<(Img, (u32, u32))> {
    use windows::core::{w, Interface, PCWSTR, PROPVARIANT};
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        com();
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let name = wide(&path.to_string_lossy());
        let d = f.CreateDecoderFromFilename(PCWSTR(name.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = d.GetFrame(0).ok()?;
        let turn = fr.GetMetadataQueryReader().ok().and_then(|q| {
            let mut v = PROPVARIANT::default();
            q.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut v).ok()?;
            u16::try_from(&v).ok()
        });
        let (mut w, mut h) = (0, 0);
        fr.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 { return None; }
        let k = (max as f64 / w.max(h) as f64).min(1.0);
        let (sw, sh) = (((w as f64 * k) as u32).max(1), ((h as f64 * k) as u32).max(1));
        let sc = f.CreateBitmapScaler().ok()?;
        sc.Initialize(&fr, sw, sh, WICBitmapInterpolationModeFant).ok()?;
        let conv = f.CreateFormatConverter().ok()?;
        conv.Initialize(&sc, &GUID_WICPixelFormat32bppPRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let how = match turn { Some(2) => WICBitmapTransformFlipHorizontal, Some(3) => WICBitmapTransformRotate180, Some(4) => WICBitmapTransformFlipVertical,
            Some(5) => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0), Some(6) => WICBitmapTransformRotate90,
            Some(7) => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0), Some(8) => WICBitmapTransformRotate270, _ => WICBitmapTransformRotate0 };
        // повороту нужен готовый рисунок: по строкам из файла он читался бы заново для каждого столбца
        let whole = f.CreateBitmapFromSource(&conv, WICBitmapCacheOnLoad).ok()?;
        let rot = f.CreateBitmapFlipRotator().ok()?;
        rot.Initialize(&whole, how).ok()?;
        let src: IWICBitmapSource = rot.cast().ok()?;
        let (mut rw, mut rh) = (0, 0);
        src.GetSize(&mut rw, &mut rh).ok()?;
        let mut pm = tiny_skia::Pixmap::new(rw, rh)?;
        src.CopyPixels(std::ptr::null(), rw * 4, pm.data_mut()).ok()?;
        Some((Img::new(pm), if (rw > rh) == (sw > sh) { (w, h) } else { (h, w) }))
    }
}

fn pdf(path: &Path) -> windows::core::Result<windows::Data::Pdf::PdfDocument> {
    use windows::Storage::StorageFile;
    com();
    let f = StorageFile::GetFileFromPathAsync(&windows::core::HSTRING::from(path.to_string_lossy().as_ref()))?.get()?;
    windows::Data::Pdf::PdfDocument::LoadFromFileAsync(&f)?.get()
}

fn pdf_page(doc: &windows::Data::Pdf::PdfDocument, i: u32) -> Option<Img> {
    use windows::Data::Pdf::PdfPageRenderOptions;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    let draw = || -> windows::core::Result<Vec<u8>> {
        let page = doc.GetPage(i)?;
        let size = page.Size()?;
        let k = (1800.0 / size.Width.max(size.Height).max(1.0)).min(4.0);
        let o = PdfPageRenderOptions::new()?;
        o.SetDestinationWidth((size.Width * k) as u32)?;
        o.SetDestinationHeight((size.Height * k) as u32)?;
        let s = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&s, &o)?.get()?;
        let n = s.Size()? as u32;
        let r = DataReader::CreateDataReader(&s.GetInputStreamAt(0)?)?;
        r.LoadAsync(n)?.get()?;
        let mut b = vec![0u8; n as usize];
        r.ReadBytes(&mut b)?;
        Ok(b)
    };
    let b = draw().map_err(|e| log(&format!("pdf: {e}"))).ok()?;
    tiny_skia::Pixmap::decode_png(&b).ok().map(Img::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_any_text() {
        assert_eq!(decode("привет".as_bytes(), false).unwrap(), "привет");
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'a'], false).unwrap(), "a");
        assert_eq!(decode(&[0xFF, 0xFE, 0x3F, 0x04], false).unwrap(), "п");
        assert_eq!(decode(&[0xEF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2], false).unwrap(), "привет");
        assert!(decode(b"MZ\0\0", false).is_none());
        let b = "аб".as_bytes();
        assert_eq!(decode(&b[..3], true).unwrap(), "а");
    }

    #[test]
    fn wraps_by_words() {
        let l = vec!["раз два три".to_string(), String::new(), "абвгдежз".to_string()];
        let parts: Vec<&str> = wrap(&l, 5).iter().map(|&(n, a, b)| &l[n][a..b]).collect();
        assert_eq!(parts, ["раз ", "два ", "три", "", "абвгд", "ежз"]);
    }

    #[test]
    fn time() { assert_eq!((clock(65.9), clock(3725.0)), ("1:05".into(), "1:02:05".into())); }

    #[test]
    fn counts_a_folder() {
        let d = std::env::temp_dir().join(format!("mimi_peek_{}", std::process::id()));
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::write(d.join("1.txt"), "12345").unwrap();
        std::fs::write(d.join("a").join("2.txt"), "123").unwrap();
        assert_eq!(weigh(&d), (2, 8, true));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// самый маленький PDF: одна пустая страница
    #[test]
    fn opens_a_pdf() {
        let p = std::env::temp_dir().join(format!("mimi_peek_{}.pdf", std::process::id()));
        let mut b = String::from("%PDF-1.4\n");
        let mut at = Vec::new();
        for o in ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R 3 0 R]/Count 2>>", "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>"] {
            at.push(b.len());
            b += &format!("{} 0 obj{o}endobj\n", at.len());
        }
        let x = b.len();
        b += "xref\n0 4\n0000000000 65535 f \n";
        for a in at { b += &format!("{a:010} 00000 n \n"); }
        b += &format!("trailer<</Size 4/Root 1 0 R>>\nstartxref\n{x}\n%%EOF");
        std::fs::write(&p, b).unwrap();
        let look = || { let path = p.clone(); std::thread::spawn(move || { let d = pdf(&path).unwrap(); let i = pdf_page(&d, 1).unwrap(); (d.PageCount().unwrap(), i.w(), i.h()) }).join().unwrap() };
        // каждый файл открывает свой поток
        look();
        look();
        let (n, w, h) = look();
        let _ = std::fs::remove_file(&p);
        assert_eq!(n, 2);
        assert!((w as f32 / h as f32 - 2.0).abs() < 0.02, "{w}×{h}");
    }

    #[test]
    fn shot() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        struct V(Peek, Loader);
        impl host::View for V { fn frame(&mut self, ui: &mut Ui) { ui.c.clear(ui.p.bg); chrome(ui, 0.0); self.0.frame(ui, &mut self.1); } }
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        for (name, f, dark) in [("image", "../../docs/lock.jpg", true), ("text", "src/main.rs", true), ("folder", "assets", false), ("other", "assets/conpty/conpty.dll", false), ("small", "assets/icons/folder.png", false)] {
            host::set_dark(dark);
            let e = Entry::from_path(&root.join(f)).unwrap();
            let pk = Peek::open(&e, std::ptr::null_mut());
            for _ in 0..200 { if pk.kind == Kind::Other && !e.dir || pk.got.lock().unwrap().is_some() { break; } std::thread::sleep(std::time::Duration::from_millis(20)); }
            host::snapshot(&mut V(pk, Loader::new(std::ptr::null_mut())), 1000.0, 680.0, 1.25, &format!("{dir}/peek_{name}.png"), false, None);
        }
    }
}
