//! Снимок экрана: Win+Shift+S и Print Screen.
//!
//! Экран замораживается, затемняется; выделяете область, окно или весь экран.
//! Снимок попадает в буфер обмена и в «Изображения\Снимки экрана», а уведомление показывает миниатюру.

use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use tiny_skia::{Pixmap, PixmapPaint, Transform};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
enum Mode { Region, Window, Full }

pub struct Snip {
    bright: Option<Pixmap>,
    dim: Option<Pixmap>,
    /// начало виртуального экрана
    origin: (i32, i32),
    mode: Mode,
    drag: Option<(f32, f32)>,
    wins: Vec<RECT>,
    monitors: Vec<RECT>,
    shown_at: f64,
    /// что на холсте с прошлого кадра: выделение и подпись (в пикселях) и вид панели; None — рисовать всё
    was: Option<Was>,
}

#[derive(Clone, PartialEq)]
struct Was { sel: Option<RECT4>, label: Option<RECT4>, bar: (Mode, Option<usize>, bool, i32) }
type RECT4 = (i32, i32, i32, i32);

fn meet(a: RECT4, b: RECT4) -> Option<RECT4> { let r = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3)); (r.2 > r.0 && r.3 > r.1).then_some(r) }
fn grow(r: RECT4, d: i32) -> RECT4 { (r.0 - d, r.1 - d, r.2 + d, r.3 + d) }

/// места, которые изменились между двумя выделениями; середина, общая для обоих, остаётся как есть
fn changed(a: Option<RECT4>, b: Option<RECT4>) -> Vec<RECT4> {
    const EDGE: i32 = 4;
    match (a, b) {
        (a, b) if a == b => Vec::new(),
        (Some(a), Some(b)) => match meet(grow(a, -EDGE), grow(b, -EDGE)) {
            Some(k) => {
                let u = grow((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)), EDGE);
                [(u.0, u.1, u.2, k.1), (u.0, k.3, u.2, u.3), (u.0, k.1, k.0, k.3), (k.2, k.1, u.2, k.3)].into_iter().filter(|r| r.2 > r.0 && r.3 > r.1).collect()
            }
            None => vec![grow(a, EDGE), grow(b, EDGE)],
        },
        (Some(a), None) | (None, Some(a)) => vec![grow(a, EDGE)],
        _ => Vec::new(),
    }
}

/// собрать кусок экрана заново: внутри выделения яркий, снаружи притушенный
pub(super) fn compose(out: &mut [u8], dim: &[u8], bright: &[u8], w: i32, h: i32, r: RECT4, sel: Option<RECT4>) {
    let Some(r) = meet(r, (0, 0, w, h)) else { return };
    let inn = sel.and_then(|s| meet(r, s));
    let at = |x: i32, y: i32| ((y * w + x) * 4) as usize;
    for y in r.1..r.3 {
        let (a, b) = (at(r.0, y), at(r.2, y));
        match inn.filter(|i| y >= i.1 && y < i.3) {
            Some(i) => {
                let (c, d) = (at(i.0, y), at(i.2, y));
                out[a..c].copy_from_slice(&dim[a..c]);
                out[c..d].copy_from_slice(&bright[c..d]);
                out[d..b].copy_from_slice(&dim[d..b]);
            }
            None => out[a..b].copy_from_slice(&dim[a..b]),
        }
    }
}

thread_local! { static WIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

pub fn create() -> HWND {
    let mut sp = Spec::layered("MimiSnip");
    sp.noactivate = false;
    let h = host::create(sp, Box::new(Snip { bright: None, dim: None, origin: (0, 0), mode: Mode::Region, drag: None, wins: Vec::new(), monitors: Vec::new(), shown_at: 0.0, was: None }));
    WIN.with(|w| w.set(h));
    h
}

fn with_s<R>(f: impl FnOnce(&mut Snip) -> R) -> Option<R> {
    let h = WIN.with(|w| w.get());
    if h.is_null() { return None; }
    host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Snip) }))
}

/// захват всего виртуального экрана
pub(super) fn capture() -> Option<(Pixmap, (i32, i32))> {
    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        if w <= 0 || h <= 0 { return None; }
        let mut pm = Pixmap::new(w as u32, h as u32)?;
        let sdc = GetDC(std::ptr::null_mut());
        let mdc = CreateCompatibleDC(sdc);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(mdc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if bits.is_null() { DeleteDC(mdc); ReleaseDC(std::ptr::null_mut(), sdc); return None; }
        let old = SelectObject(mdc, bmp);
        BitBlt(mdc, 0, 0, w, h, sdc, x, y, SRCCOPY | CAPTUREBLT);
        let src = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        let dst = pm.data_mut();
        for i in (0..src.len()).step_by(4) {
            dst[i] = src[i + 2];
            dst[i + 1] = src[i + 1];
            dst[i + 2] = src[i];
            dst[i + 3] = 255;
        }
        SelectObject(mdc, old);
        DeleteObject(bmp);
        DeleteDC(mdc);
        ReleaseDC(std::ptr::null_mut(), sdc);
        Some((pm, (x, y)))
    }
}

fn window_rects() -> Vec<RECT> {
    let own = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
    let mut hs: Vec<HWND> = Vec::new();
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<HWND>)).push(h); 1 }
    unsafe { EnumWindows(Some(cb), &mut hs as *mut Vec<HWND> as LPARAM); }
    hs.into_iter().filter(|&h| super::wins::is_task_window(h, own) && unsafe { IsIconic(h) } == 0).filter_map(|h| {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        let ok = unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut rc as *mut RECT as _, std::mem::size_of::<RECT>() as u32) } == 0;
        if !ok { unsafe { GetWindowRect(h, &mut rc); } }
        if rc.right - rc.left > 20 && rc.bottom - rc.top > 20 { Some(rc) } else { None }
    }).collect()
}

pub(crate) fn monitors() -> Vec<RECT> {
    let mut v: Vec<RECT> = Vec::new();
    unsafe extern "system" fn cb(_m: HMONITOR, _dc: HDC, rc: *mut RECT, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<RECT>)).push(*rc); 1 }
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(cb), &mut v as *mut Vec<RECT> as LPARAM); }
    v
}

pub fn start() {
    let h = WIN.with(|w| w.get());
    if h.is_null() || host::visible(h) { return; }
    super::start::hide();
    super::popup::close();
    // пусть меню и подсказки успеют исчезнуть
    std::thread::sleep(std::time::Duration::from_millis(60));
    let Some((bright, origin)) = capture() else { return };
    let mut dim = bright.clone();
    for px in dim.data_mut().chunks_exact_mut(4) {
        px[0] = (px[0] as u32 * 52 / 100) as u8;
        px[1] = (px[1] as u32 * 52 / 100) as u8;
        px[2] = (px[2] as u32 * 56 / 100) as u8;
    }
    let (w, hh) = (bright.width() as i32, bright.height() as i32);
    let wins = window_rects();
    let mons = monitors();
    let mode = match setting("SnipMode").as_deref() { Some("window") => Mode::Window, Some("full") => Mode::Full, _ => Mode::Region };
    with_s(|s| { s.bright = Some(bright); s.dim = Some(dim); s.origin = origin; s.drag = None; s.wins = wins; s.monitors = mons; s.mode = mode; s.shown_at = host::now(); s.was = None; });
    unsafe { SetWindowPos(h, HWND_TOPMOST, origin.0, origin.1, w, hh, SWP_NOACTIVATE); }
    host::show(h, true);
    super::force_foreground(h);
    host::render(h);
}

fn close() {
    let h = WIN.with(|w| w.get());
    host::hide(h);
    with_s(|s| { s.bright = None; s.dim = None; s.drag = None; });
}

/// снять сразу весь экран с активным окном, без выделения (кнопка игровой панели)
pub fn full_now() {
    let Some((b, origin)) = capture() else { return };
    let r = unsafe {
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY), &mut mi);
        mi.rcMonitor
    };
    with_s(|s| { s.bright = Some(b); s.origin = origin; });
    finish(r);
}

fn shots_dir() -> PathBuf { crate::util::user_dirs().pictures.join("Снимки экрана") }
fn shot_name(st: &SYSTEMTIME) -> String { format!("Снимок {:04}-{:02}-{:02} {:02}{:02}{:02}.png", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond) }

/// этот файл сделала сама MimiOS: его можно менять, не боясь испортить чужое
pub fn is_shot(p: &Path) -> bool { p.parent().is_some_and(|d| d == shots_dir()) && p.file_name().is_some_and(|n| shot_like(&n.to_string_lossy())) }
/// имя ровно как у `shot_name`: в той же папке лежат и снимки самой Windows
fn shot_like(n: &str) -> bool { n.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).eq("Снимок 0000-00-00 000000.png".chars()) }

/// вырезать, сохранить, скопировать, сообщить
fn finish(r: RECT) {
    let Some((crop, path)) = with_s(|s| {
        let b = s.bright.as_ref()?;
        let (x0, y0) = ((r.left - s.origin.0).max(0) as u32, (r.top - s.origin.1).max(0) as u32);
        let x1 = ((r.right - s.origin.0).max(0) as u32).min(b.width());
        let y1 = ((r.bottom - s.origin.1).max(0) as u32).min(b.height());
        if x1 <= x0 + 2 || y1 <= y0 + 2 { return None; }
        let mut c = Pixmap::new(x1 - x0, y1 - y0)?;
        c.draw_pixmap(-(x0 as i32), -(y0 as i32), b.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        let dir = shots_dir();
        let _ = std::fs::create_dir_all(&dir);
        Some((c, dir.join(shot_name(&local_time()))))
    }).flatten() else { close(); return };
    close();
    let saved = crop.save_png(&path).is_ok();
    let copied = copy_image(&crop);
    if !saved {
        super::notify::here(if copied { "Снимок только в буфере" } else { "Снимок не сохранился" }, "Не получилось записать файл в «Снимки экрана»: проверьте место на диске и доступ к папке.", "", None);
        return;
    }
    let p = path.to_string_lossy().to_string();
    crate::sounds::play_any("snip");
    super::notify::here("Снимок готов", if copied { "Скопирован и сохранён. Нажмите, чтобы дорисовать." } else { "Сохранён, но буфер был занят. Нажмите, чтобы дорисовать." }, &format!("draw:{p}"), Some(&p));
    crate::pet::remark(["Щёлк! Красиво получилось.", "Сохранила снимок!", "Щёлк!"][rand_u32() as usize % 3], false);
}

/// в буфер: DIB (32 бита, снизу вверх) и PNG — для программ, которые понимают прозрачность
pub fn copy_image(pm: &Pixmap) -> bool {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut dib = Vec::with_capacity(40 + w * h * 4);
    let hdr: [i32; 10] = [40, w as i32, h as i32, 0, 0, 0, 0, 0, 0, 0];
    for (i, v) in hdr.iter().enumerate() {
        match i {
            3 => { dib.extend_from_slice(&1u16.to_le_bytes()); dib.extend_from_slice(&32u16.to_le_bytes()); }
            5 => dib.extend_from_slice(&((w * h * 4) as u32).to_le_bytes()),
            _ => dib.extend_from_slice(&v.to_le_bytes()),
        }
    }
    dib.truncate(40);
    while dib.len() < 40 { dib.push(0); }
    let d = pm.data();
    for y in (0..h).rev() {
        for x in 0..w {
            let i = (y * w + x) * 4;
            dib.extend_from_slice(&[d[i + 2], d[i + 1], d[i], 255]);
        }
    }
    let png = pm.encode_png().unwrap_or_default();
    unsafe {
        if !clipboard_open() { return false; }
        EmptyClipboard();
        let put = |fmt: u32, bytes: &[u8]| {
            let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if g.is_null() { return; }
            let p = GlobalLock(g) as *mut u8;
            if p.is_null() { return; }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            GlobalUnlock(g);
            SetClipboardData(fmt, g as _);
        };
        put(8, &dib); // CF_DIB
        if !png.is_empty() { put(RegisterClipboardFormatW(wide("PNG").as_ptr()), &png); }
        CloseClipboard();
    }
    true
}

fn contains(r: &RECT, x: i32, y: i32) -> bool { x >= r.left && x < r.right && y >= r.top && y < r.bottom }

impl View for Snip {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(close); }

    fn keeps(&self) -> bool { true }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let s = ui.c.s;
        let (Some(dim), Some(bright)) = (self.dim.as_ref(), self.bright.as_ref()) else { return };
        let (cw, ch) = (dim.width() as i32, dim.height() as i32);
        if ui.c.pm.width() as i32 != cw || ui.c.pm.height() as i32 != ch { return; }
        // курсор в экранных пикселях
        let (sx, sy) = ((ui.inp.mx * s) as i32 + self.origin.0, (ui.inp.my * s) as i32 + self.origin.1);
        let to_dp = |r: &RECT, o: (i32, i32)| (((r.left - o.0) as f32) / s, ((r.top - o.1) as f32) / s, ((r.right - r.left) as f32) / s, ((r.bottom - r.top) as f32) / s);
        // что выделено сейчас
        let mut sel: Option<RECT> = None;
        match self.mode {
            Mode::Region => {
                if let Some((ax, ay)) = self.drag {
                    let (bx, by) = (ui.inp.mx, ui.inp.my);
                    let (l, t, r, b) = (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by));
                    sel = Some(RECT { left: (l * s) as i32 + self.origin.0, top: (t * s) as i32 + self.origin.1, right: (r * s) as i32 + self.origin.0, bottom: (b * s) as i32 + self.origin.1 });
                }
            }
            Mode::Window => { sel = self.wins.iter().find(|r| contains(r, sx, sy)).copied(); }
            Mode::Full => { sel = self.monitors.iter().find(|r| contains(r, sx, sy)).copied(); }
        }
        // панель режимов сверху по центру основного монитора
        let mon = self.monitors.iter().find(|r| r.left == 0 && r.top == 0).copied().unwrap_or(RECT { left: self.origin.0, top: self.origin.1, right: self.origin.0 + (ui.w * s) as i32, bottom: 0 });
        let (mx, _, mw, _) = to_dp(&mon, self.origin);
        let modes = [(Mode::Region, "Область", Ic::Grid), (Mode::Window, "Окно", Ic::Desktop), (Mode::Full, "Весь экран", Ic::Display)];
        let bw = 128.0;
        let pw = modes.len() as f32 * bw + 52.0 + 16.0;
        let (px, py) = (mx + (mw - pw) / 2.0, 22.0 - (1.0 - ui.appear(0x5419, 0.2)) * 14.0);
        let mut over_bar = ui.hover(px, py, pw, 52.0);
        let cx = px + pw - 52.0;
        let ch_x = ui.hover(cx, py + 8.0, 40.0, 36.0);
        // что изменилось с прошлого кадра: рисуем и отправляем на экран только это
        let now = sel.map(|r| (r.left - self.origin.0, r.top - self.origin.1, r.right - self.origin.0, r.bottom - self.origin.1)).filter(|r| r.2 > r.0 && r.3 > r.1);
        let label = sel.filter(|_| now.is_some()).map(|r| {
            let (x, y, _, h) = to_dp(&r, self.origin);
            let t = format!("{} × {}", r.right - r.left, r.bottom - r.top);
            let tw = ui.c.text_width(F::Bold, 12.5, &t) + 18.0;
            (t, x, if y > 34.0 { y - 32.0 } else { y + h + 6.0 }, tw)
        });
        let px4 = |x: f32, y: f32, w: f32, h: f32| ((x * s).floor() as i32 - 1, (y * s).floor() as i32 - 1, ((x + w) * s).ceil() as i32 + 1, ((y + h) * s).ceil() as i32 + 1);
        let hot = (0..modes.len()).find(|&i| ui.hover(px + 8.0 + i as f32 * bw, py + 8.0, bw - 4.0, 36.0));
        let is = Was { sel: now, label: label.as_ref().map(|l| px4(l.1, l.2, l.3, 26.0)), bar: (self.mode, hot, ch_x, (py * 100.0) as i32) };
        // место панели вместе с тенью и с её въездом сверху
        let bar = px4(px - 18.0, 0.0, pw + 36.0, 22.0 + 52.0 + 26.0);
        let mut parts = match self.was.as_ref().filter(|_| !ui.out.fresh) {
            None => vec![(0, 0, cw, ch)],
            Some(w) => {
                let mut v = changed(w.sel, is.sel);
                if w.label != is.label || w.sel != is.sel { v.extend(w.label); v.extend(is.label); }
                if w.bar != is.bar { v.push(bar); }
                v
            }
        };
        let bar_on = parts.iter().any(|r| meet(*r, bar).is_some());
        if bar_on && !parts.contains(&bar) { parts.push(bar); }
        // полупрозрачную подпись рисуем только на чистом месте
        let label_on = is.label.is_some_and(|l| parts.iter().any(|r| meet(*r, l).is_some()));
        if label_on { parts.extend(is.label); }
        for r in &parts { compose(ui.c.pm.data_mut(), dim.data(), bright.data(), cw, ch, *r, now); }
        if let (Some(r), false) = (now, parts.is_empty()) {
            let (o, i) = (grow(r, (2.0 * s).round() as i32), r);
            for (a, b, c, d) in [(o.0, o.1, o.2, i.1), (o.0, i.3, o.2, o.3), (o.0, i.1, i.0, i.3), (i.2, i.1, o.2, i.3)] { ui.c.rect(a as f32 / s, b as f32 / s, (c - a) as f32 / s, (d - b) as f32 / s, p.accent); }
        }
        if let (Some((t, x, y, w)), true) = (&label, label_on) {
            ui.c.rrect(*x, *y, *w, 26.0, 8.0, Rgba(20, 16, 30, 220));
            ui.c.text(F::Bold, 12.5, x + 9.0, y + 17.5, Rgba(255, 255, 255, 255), t);
        }
        ui.out.dirty = self.was.is_some().then(|| parts.iter().map(|r| RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 }).collect());
        if ui.out.fresh { ui.out.dirty = None; }
        self.was = Some(is);
        if bar_on {
            ui.c.shadow(px, py, pw, 52.0, 16.0, 14.0, Rgba(0, 0, 0, 255), 120);
            ui.c.rrect(px, py, pw, 52.0, 16.0, p.glass);
        }
        for (i, (m, t, ic)) in modes.iter().enumerate() {
            let bx = px + 8.0 + i as f32 * bw;
            let on = self.mode == *m;
            let hv = ui.hover(bx, py + 8.0, bw - 4.0, 36.0);
            if bar_on {
                if on { ui.c.rrect(bx, py + 8.0, bw - 4.0, 36.0, 11.0, p.accent); } else if hv { ui.c.rrect(bx, py + 8.0, bw - 4.0, 36.0, 11.0, p.hover); }
                icon(ui.c, *ic, bx + 12.0, py + 17.0, 18.0, if on { p.on_accent } else { p.ink });
                ui.c.text(F::Bold, 13.0, bx + 38.0, py + 31.0, if on { p.on_accent } else { p.ink }, t);
            }
            if hv { ui.cursor(Cursor::Hand); }
            if ui.clicked(bx, py + 8.0, bw - 4.0, 36.0) {
                self.mode = *m;
                set_setting("SnipMode", match m { Mode::Region => "region", Mode::Window => "window", Mode::Full => "full" });
                ui.inp.used = true;
                ui.animate();
            }
        }
        if ch_x { ui.cursor(Cursor::Hand); }
        if bar_on {
            if ch_x { ui.c.rrect(cx, py + 8.0, 40.0, 36.0, 11.0, p.hover); }
            icon(ui.c, Ic::Close, cx + 11.0, py + 17.0, 18.0, p.ink);
        }
        if ui.clicked(cx, py + 8.0, 40.0, 36.0) { host::later(close); return; }
        if self.drag.is_some() { over_bar = false; }
        if !over_bar { ui.cursor(if self.mode == Mode::Region { Cursor::Cross } else { Cursor::Hand }); }
        // мышь
        if ui.inp.pressed && !over_bar && !ui.inp.used {
            match self.mode {
                Mode::Region => { self.drag = Some((ui.inp.mx, ui.inp.my)); }
                _ => { if let Some(r) = sel { host::later(move || finish(r)); } }
            }
        }
        if self.mode == Mode::Region && self.drag.is_some() {
            if ui.inp.released {
                self.drag = None;
                ui.animate();
                if let Some(r) = sel { if r.right - r.left > 3 && r.bottom - r.top > 3 { host::later(move || finish(r)); } }
            }
        }
        if ui.inp.rpressed { host::later(close); }
        if ui.key(VK_ESCAPE) { host::later(close); }
        if ui.key(VK_RETURN) { let m = mon; host::later(move || finish(m)); }
    }

    fn activated(&mut self, _hwnd: HWND, active: bool) {
        if !active && host::now() - self.shown_at > 0.5 { host::later(close); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_its_own_files() {
        let st = SYSTEMTIME { wYear: 2026, wMonth: 12, wDayOfWeek: 0, wDay: 7, wHour: 9, wMinute: 5, wSecond: 1, wMilliseconds: 0 };
        assert!(shot_like(&shot_name(&st)) && is_shot(&shots_dir().join(shot_name(&st))));
        for n in ["Снимок экрана (1).png", "Снимок 2026-12-07 090501.jpg", "Снимок 2026-12-07 090501 (2).png", "фото.png"] { assert!(!shot_like(n), "{n}"); }
        assert!(!is_shot(&PathBuf::from(r"D:\Чужое").join(shot_name(&st))));
    }

    /// частями получается та же картинка, что и целиком
    #[test]
    fn parts_equal_whole() {
        let (w, h) = (160, 120);
        let n = (w * h * 4) as usize;
        let (dim, bright): (Vec<u8>, Vec<u8>) = ((0..n).map(|i| (i % 97) as u8).collect(), (0..n).map(|i| (100 + i % 89) as u8).collect());
        let steps = [None, Some((20, 20, 24, 25)), Some((20, 20, 90, 70)), Some((20, 20, 95, 64)), Some((5, 8, 20, 20)), Some((20, 3, 150, 20)), Some((100, 80, 140, 110)), None, Some((0, 0, 160, 120))];
        let mut out = dim.clone();
        let mut was = None;
        for sel in steps {
            for r in changed(was, sel) { compose(&mut out, &dim, &bright, w, h, r, sel); }
            let mut all = vec![0; n];
            compose(&mut all, &dim, &bright, w, h, (0, 0, w, h), sel);
            assert!(out == all, "{was:?} -> {sel:?}");
            was = sel;
        }
    }
}
