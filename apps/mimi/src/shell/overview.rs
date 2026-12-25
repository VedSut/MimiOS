//! Win+Tab: все окна разлетаются по экрану живыми картинками. Печатаете — остаются подходящие.
//! Снизу — рабочие столы: щелчок переходит, «+» создаёт, окно на стол можно перетащить.
//!
//! Два окна, как у Alt+Tab: слоистый фон с подписями и над ним обычное окно с картинками DWM,
//! обрезанное по их прямоугольникам и прозрачное для мыши.

use super::wins;
use crate::art::{self, Pose};
use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::sys::vdesk::{self, Desks, Do};
use crate::util::*;
use crate::widgets::{icon, Ic};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type R4 = (f32, f32, f32, f32);
const HEAD: f32 = 40.0;
const GAP: f32 = 30.0;
const FLY: f32 = 0.30;
/// полоса рабочих столов
const DESK_W: f32 = 176.0;
const DESK_H: f32 = 84.0;
const DESK_GAP: f32 = 12.0;
const PLUS_W: f32 = 84.0;
const DESK_BOTTOM: f32 = 36.0;

struct Item { win: isize, title: String, app: String, icon: Option<Rc<Img>>, mimi: Option<super::apps::MimiApp>, th: isize, min: bool, real: R4, from: R4, to: R4, cur: R4, on: bool }

#[derive(Clone, Copy, PartialEq)]
enum Phase { Off, Open, Close }

pub struct Overview {
    items: Vec<Item>,
    sel: usize,
    holder: HWND,
    phase: Phase,
    at: f64,
    /// картинки ещё летят на места: ими занимается entering, фон и подписи уже нарисованы
    flying: bool,
    q: String,
    go: Option<isize>,
    last_m: (f32, f32),
    /// что нарисовано: если ничего не поменялось, экран не перерисовываем
    sig: String,
    busy: bool,
    hand: bool,
    desks: Desks,
    /// нажатое окно и то, которое уже тащат
    press: Option<usize>,
    drag: Option<usize>,
}

thread_local! {
    static WND: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
}

struct Back { path: String, w: u32, h: u32, pm: tiny_skia::Pixmap }
/// размытые обои: готовятся заранее и в стороне
static BACK: Mutex<Option<Arc<Back>>> = Mutex::new(None);
static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// приготовить фон, если обои или размер экрана сменились
pub fn prepare(w: u32, h: u32) {
    use std::sync::atomic::Ordering::SeqCst;
    let file = crate::settings::current_wallpaper();
    let stamp = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    let path = format!("{file}|{stamp:?}");
    if BACK.lock().map(|b| b.as_ref().is_some_and(|b| b.path == path && b.w == w && b.h == h)).unwrap_or(true) || BUSY.swap(true, SeqCst) { return; }
    let hw = wnd() as isize;
    std::thread::spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let b = Arc::new(Back { path, w, h, pm: backdrop(&file, w, h) });
        if let Ok(mut g) = BACK.lock() { *g = Some(b); }
        BUSY.store(false, SeqCst);
        host::redraw(hw as HWND);
    });
}

fn back_ready() -> bool { BACK.lock().map(|b| b.is_some()).unwrap_or(false) }

fn wnd() -> HWND { WND.with(|c| c.get()) }

fn with_o<R>(f: impl FnOnce(&mut Overview) -> R) -> Option<R> {
    let h = wnd();
    if h.is_null() { return None; }
    host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Overview) }))
}

unsafe extern "system" fn holder_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg { WM_NCHITTEST => -1, WM_ERASEBKGND => 1, _ => DefWindowProcW(h, msg, wp, lp) }
}

pub fn create() {
    let mut sp = Spec::layered("MimiOverview");
    sp.noactivate = false;
    let h = host::create(sp, Box::new(Overview { items: Vec::new(), sel: 0, holder: std::ptr::null_mut(), phase: Phase::Off, at: 0.0, flying: false, q: String::new(), go: None, last_m: (-1.0, -1.0), sig: String::new(), busy: false, hand: false, desks: Desks::default(), press: None, drag: None }));
    WND.with(|c| c.set(h));
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide("MimiOverviewThumbs");
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(holder_proc);
        wc.hInstance = hinst;
        wc.lpszClassName = cls.as_ptr();
        RegisterClassExW(&wc);
        let holder = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT, cls.as_ptr(), cls.as_ptr(), WS_POPUP, 0, 0, 10, 10, h, std::ptr::null_mut(), hinst, std::ptr::null());
        with_o(|o| o.holder = holder);
    }
    prepare_primary();
}

pub fn prepare_primary() {
    if wnd().is_null() { return; }
    let m = primary_monitor();
    prepare((m.right - m.left) as u32, (m.bottom - m.top) as u32);
}

/// размытые и притушенные обои на весь экран
fn backdrop(path: &str, w: u32, h: u32) -> tiny_skia::Pixmap {
    let base = [40.0f32, 26.0, 22.0];
    let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(40, 26, 22, 255));
    if let Some(r) = crate::icons::shell_image(path, 256, true) {
        let (sw, sh) = (r.w as usize, r.h as usize);
        let mut px: Vec<[f32; 3]> = r.rgba.chunks_exact(4).map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]).collect();
        // три прохода усреднения почти неотличимы от гауссова размытия
        let rad = (sw / 28).max(2) as isize;
        for _ in 0..3 {
            for (n, m, step, line) in [(sw, sh, 1usize, sw), (sh, sw, sw, 1usize)] {
                for l in 0..m {
                    let src: Vec<[f32; 3]> = (0..n).map(|i| px[l * line + i * step]).collect();
                    let g = |i: isize| src[i.clamp(0, n as isize - 1) as usize];
                    let mut s = [0f32; 3];
                    for i in -rad..=rad { let v = g(i); for k in 0..3 { s[k] += v[k]; } }
                    for i in 0..n {
                        let d = (rad * 2 + 1) as f32;
                        px[l * line + i * step] = [s[0] / d, s[1] / d, s[2] / d];
                        let (a, b) = (g(i as isize + rad + 1), g(i as isize - rad));
                        for k in 0..3 { s[k] += a[k] - b[k]; }
                    }
                }
            }
        }
        // обои заполняют экран, лишнее обрезано
        let k = (sw as f32 / w as f32).min(sh as f32 / h as f32);
        let (ox, oy) = ((sw as f32 - w as f32 * k) / 2.0, (sh as f32 - h as f32 * k) / 2.0);
        let d = pm.data_mut();
        for y in 0..h as usize {
            let fy = (oy + y as f32 * k).clamp(0.0, sh as f32 - 1.001);
            let (y0, ty) = (fy as usize, fy.fract());
            for x in 0..w as usize {
                let fx = (ox + x as f32 * k).clamp(0.0, sw as f32 - 1.001);
                let (x0, tx) = (fx as usize, fx.fract());
                let (a, b) = (&px[y0 * sw + x0], &px[y0 * sw + (x0 + 1).min(sw - 1)]);
                let y1 = (y0 + 1).min(sh - 1);
                let (c, e) = (&px[y1 * sw + x0], &px[y1 * sw + (x0 + 1).min(sw - 1)]);
                let i = (y * w as usize + x) * 4;
                for n in 0..3 {
                    let v = (a[n] * (1.0 - tx) + b[n] * tx) * (1.0 - ty) + (c[n] * (1.0 - tx) + e[n] * tx) * ty;
                    d[i + n] = (v * 0.42 + base[n] * 0.58) as u8;
                }
            }
        }
    }
    pm
}

fn area() -> RECT {
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        mi.rcMonitor
    }
}

pub fn active() -> bool { with_o(|o| o.phase != Phase::Off).unwrap_or(false) }

pub fn toggle() {
    match with_o(|o| o.phase) {
        Some(Phase::Open) => { with_o(|o| o.leave(None)); }
        Some(Phase::Off) => open(),
        _ => {}
    }
}

fn open() {
    super::start::hide();
    super::popup::close();
    super::preview::hide();
    let h = wnd();
    let m = area();
    let (w, hh) = (m.right - m.left, m.bottom - m.top);
    prepare(w as u32, hh as u32);
    unsafe { SetWindowPos(h, HWND_TOPMOST, m.left, m.top, w, hh, SWP_NOACTIVATE | SWP_NOREDRAW); }
    let s = host::dpi_scale(h);
    let holder = with_o(|o| o.holder).unwrap_or(std::ptr::null_mut());
    unsafe { SetWindowPos(holder, HWND_TOPMOST, m.left, m.top, w, hh, SWP_NOACTIVATE); }
    let items = collect(holder, m, s);
    let desks = vdesk::fresh();
    ask_icons(&items, &desks);
    with_o(|o| {
        o.sel = if items.len() > 1 { 1 } else { 0 };
        o.items = items;
        o.desks = desks;
        (o.press, o.drag) = (None, None);
        o.phase = Phase::Open;
        o.at = host::now();
        o.flying = !host::reduced_motion();
        o.q.clear();
        o.go = None;
        o.last_m = (-1.0, -1.0);
        o.sig.clear();
        o.layout(w as f32 / s, hh as f32 / s);
        o.thumbs(s);
    });
    // фон проявляет сама Windows, картинки двигает entering: полный кадр нужен один
    host::show_enter(h, FLY, 0.0);
    unsafe { SetWindowPos(holder, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); }
    host::set_timer(h, 1, 300);
}

fn ask_icons(items: &[Item], desks: &Desks) {
    wins::ask_icons(items.iter().map(|i| i.win).chain(desks.all.iter().flat_map(|d| d.wins.iter().copied())).collect(), wnd());
}

/// окна текущего стола с живыми картинками; m — экран, на котором открыт обзор
fn collect(holder: HWND, m: RECT, s: f32) -> Vec<Item> {
    let mut list = wins::list();
    // картинки, созданные позже, лежат выше: верхнее окно регистрируем последним
    let mut items: Vec<Item> = Vec::new();
    for w in list.drain(..).rev() {
        let mut th = 0isize;
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            if DwmGetWindowAttribute(w.hwnd as HWND, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut RECT as _, 16) != 0 { GetWindowRect(w.hwnd as HWND, &mut r); }
            if !w.minimized && DwmRegisterThumbnail(holder, w.hwnd as HWND, &mut th) != 0 { th = 0; }
        }
        let real = if w.minimized { ((m.right - m.left) as f32 / s / 2.0 - 180.0, (m.bottom - m.top) as f32 / s, 360.0, 230.0) }
                   else { ((r.left - m.left) as f32 / s, (r.top - m.top) as f32 / s, ((r.right - r.left) as f32 / s).max(60.0), ((r.bottom - r.top) as f32 / s).max(40.0)) };
        let app = std::path::Path::new(&w.exe).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
        items.push(Item { win: w.hwnd, title: w.title.clone(), app, icon: wins::icon_now(w.hwnd), mimi: super::apps::MimiApp::from_class(&w.class), th, min: w.minimized, real, from: real, to: real, cur: real, on: true });
    }
    items.reverse();
    items
}

/// столы или окна на них изменились, пока обзор открыт
fn reload() {
    let h = wnd();
    let s = host::dpi_scale(h);
    let mut m: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(h, &mut m); }
    let Some(holder) = with_o(|o| {
        for it in &mut o.items { if it.th != 0 { unsafe { DwmUnregisterThumbnail(it.th); } it.th = 0; } }
        o.holder
    }) else { return };
    let items = collect(holder, m, s);
    let desks = vdesk::known();
    ask_icons(&items, &desks);
    with_o(|o| {
        o.items = items;
        o.desks = desks;
        (o.press, o.drag) = (None, None);
        o.sel = o.sel.min(o.items.len().saturating_sub(1));
        o.layout((m.right - m.left) as f32 / s, (m.bottom - m.top) as f32 / s);
        // новые места сразу, без полёта
        for it in &mut o.items { it.cur = it.to; it.from = it.to; }
        o.sig.clear();
        o.thumbs(s);
    });
    host::redraw(h);
}

/// Перейти на стол. Сначала прячем обзор: пока он на переднем плане, Windows отдала бы фокус окну старого стола и вернулась бы к нему
fn go_desk(id: vdesk::Id) {
    hide();
    unsafe { SetForegroundWindow(FindWindowW(wide("Progman").as_ptr(), std::ptr::null())); }
    vdesk::ask(Do::Go(id), wnd());
}

/// создать стол и сразу перейти на него: пункт меню рабочего стола
pub fn new_desk() { vdesk::ask(Do::New { go: true, win: None }, wnd()); }

fn hide() {
    let h = wnd();
    host::kill_timer(h, 1);
    let Some((holder, go)) = with_o(|o| {
        for it in &mut o.items { if it.th != 0 { unsafe { DwmUnregisterThumbnail(it.th); } it.th = 0; } }
        o.items.clear();
        o.phase = Phase::Off;
        (o.holder, o.go.take())
    }) else { return };
    if let Some(w) = go { wins::activate(w); }
    unsafe { ShowWindow(holder, SW_HIDE); }
    host::hide(h);
    host::later(|| { super::refresh_windows(); });
}

impl Overview {
    /// ряды с одинаковым масштабом: перебираем число рядов и берём то, где окна крупнее
    fn layout(&mut self, w: f32, h: f32) {
        let q = self.q.to_lowercase();
        let alt = super::search::swap_layout(&q);
        for it in &mut self.items {
            let t = format!("{} {}", it.title, it.app).to_lowercase();
            it.on = q.is_empty() || t.contains(&q) || t.contains(&alt);
        }
        let ids: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].on).collect();
        if ids.is_empty() { return; }
        let foot = if self.desks.all.is_empty() { 64.0 } else { DESK_H + DESK_BOTTOM + 28.0 };
        let (x0, y0, aw, ah) = (70.0, 128.0, w - 140.0, h - 128.0 - foot);
        let size = |i: usize| { let r = self.items[i].real; if self.items[i].min { (360.0, 230.0) } else { (r.2, r.3) } };
        let mut best = (0.0f32, 1usize);
        for rows in 1..=ids.len() {
            let per = ids.len().div_ceil(rows);
            let (mut mw, mut hs, mut cnt) = (0f32, 0f32, 0);
            for r in ids.chunks(per) {
                mw = mw.max(r.iter().map(|&i| size(i).0).sum::<f32>());
                hs += r.iter().map(|&i| size(i).1).fold(0.0, f32::max);
                cnt += 1;
            }
            let k = ((aw - GAP * (per as f32 - 1.0)) / mw).min((ah - (HEAD + GAP) * cnt as f32) / hs).min(0.82);
            if k > best.0 { best = (k, per); }
        }
        let (k, per) = (best.0.max(0.04), best.1);
        let rows: Vec<Vec<usize>> = ids.chunks(per).map(|r| r.to_vec()).collect();
        let hs: Vec<f32> = rows.iter().map(|r| r.iter().map(|&i| size(i).1).fold(0.0, f32::max) * k).collect();
        let total = hs.iter().sum::<f32>() + rows.len() as f32 * HEAD + (rows.len() as f32 - 1.0) * GAP;
        let mut y = y0 + ((ah - total) / 2.0).max(0.0);
        let mut to = Vec::new();
        for (r, rh) in rows.iter().zip(&hs) {
            let rw = r.iter().map(|&i| size(i).0 * k).sum::<f32>() + GAP * (r.len() as f32 - 1.0);
            let mut x = x0 + (aw - rw) / 2.0;
            for &i in r {
                let (a, b) = size(i);
                let (tw, th) = (a * k, b * k);
                to.push((i, (x, y + HEAD + (rh - th) / 2.0, tw, th)));
                x += tw + GAP;
            }
            y += rh + HEAD + GAP;
        }
        for (i, t) in to { let it = &mut self.items[i]; it.from = it.cur; it.to = t; }
        if !self.items[self.sel.min(self.items.len() - 1)].on { self.sel = ids[0]; }
    }

    fn leave(&mut self, go: Option<isize>) {
        if self.phase != Phase::Open { return; }
        self.phase = Phase::Close;
        self.at = host::now();
        self.flying = true;
        self.go = go;
        host::later(|| host::fade_out(wnd(), FLY));
        // выбранное окно летит поверх остальных: порядок картинок — порядок их создания
        if let Some(it) = go.and_then(|w| self.items.iter_mut().find(|i| i.win == w)) {
            if it.th != 0 { unsafe { DwmUnregisterThumbnail(it.th); let mut th = 0isize; it.th = if DwmRegisterThumbnail(self.holder, it.win as HWND, &mut th) == 0 { th } else { 0 }; } }
        }
        for it in &mut self.items { it.from = it.cur; it.to = it.real; }
    }

    /// положение картинок и вырез окна-держателя
    fn thumbs(&mut self, s: f32) {
        unsafe {
            let rgn = CreateRectRgn(0, 0, 0, 0);
            for it in &self.items {
                if it.th == 0 { continue; }
                let (x, y, w, h) = it.cur;
                let r = RECT { left: (x * s).round() as i32, top: (y * s).round() as i32, right: ((x + w) * s).round() as i32, bottom: ((y + h) * s).round() as i32 };
                let props = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
                    rcDestination: r, rcSource: RECT { left: 0, top: 0, right: 0, bottom: 0 }, opacity: 255, fVisible: it.on as i32, fSourceClientAreaOnly: 0 };
                DwmUpdateThumbnailProperties(it.th, &props);
                if !it.on { continue; }
                let d = (22.0 * s) as i32;
                let q = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, d, d);
                CombineRgn(rgn, rgn, q, RGN_OR);
                DeleteObject(q);
            }
            SetWindowRgn(self.holder, rgn, 1);
        }
    }

    /// места столов на полосе; последнее — «+», если есть куда добавлять
    fn strip(&self, w: f32, h: f32) -> Vec<R4> {
        let n = self.desks.all.len();
        if n == 0 { return Vec::new(); }
        let plus = if n < vdesk::MAX { PLUS_W + DESK_GAP } else { 0.0 };
        let dw = ((w - 80.0 - plus + DESK_GAP) / n as f32 - DESK_GAP).min(DESK_W);
        let y = h - DESK_BOTTOM - DESK_H;
        let mut x = (w - (n as f32 * (dw + DESK_GAP) - DESK_GAP + plus)) / 2.0;
        let mut v = Vec::new();
        for _ in 0..n { v.push((x, y, dw, DESK_H)); x += dw + DESK_GAP; }
        if plus > 0.0 { v.push((x, y, PLUS_W, DESK_H)); }
        v
    }

    /// уменьшенная картинка едет за мышью
    fn carry(&mut self, i: usize, mx: f32, my: f32) {
        let it = &mut self.items[i];
        let k = (220.0 / it.to.2.max(1.0)).min(150.0 / it.to.3.max(1.0)).min(1.0);
        let (w, h) = (it.to.2 * k, it.to.3 * k);
        it.cur = (mx - w / 2.0, my - h / 2.0, w, h);
    }

    /// картинка этого окна поверх остальных: порядок картинок — порядок их создания
    fn raise(&mut self, i: usize) {
        let it = &mut self.items[i];
        if it.th != 0 { unsafe { DwmUnregisterThumbnail(it.th); let mut th = 0isize; it.th = if DwmRegisterThumbnail(self.holder, it.win as HWND, &mut th) == 0 { th } else { 0 }; } }
    }

    /// полоса столов; over — стол под мышью
    fn draw_desks(&mut self, ui: &mut Ui, over: Option<usize>) {
        let p = ui.p.on_cocoa();
        let at = self.strip(ui.w, ui.h);
        let mine: Vec<isize> = self.items.iter().map(|i| i.win).collect();
        for (i, d) in self.desks.all.iter().enumerate() {
            let (x, y, w, h) = at[i];
            let (hov, cur) = (over == Some(i), i == self.desks.cur);
            if cur || (hov && self.drag.is_some()) { ui.c.rrect(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 21.0, p.accent); }
            ui.c.rrect(x, y, w, h, 18.0, if hov { p.side_in } else { p.side });
            let cross = hov && self.drag.is_none() && self.desks.all.len() > 1;
            ui.c.text_fit(F::Bold, 14.0, x + 14.0, y + 28.0, w - 28.0 - if cross { 22.0 } else { 0.0 }, p.ink, &d.name);
            let wins = if cur { &mine } else { &d.wins };
            if wins.is_empty() { ui.c.text_fit(F::Medium, 13.0, x + 14.0, y + 59.0, w - 28.0, p.muted, "Пусто"); }
            let room = (((w - 28.0 + 6.0) / 28.0) as usize).max(1);
            let show = if wins.len() > room { room - 1 } else { wins.len() };
            for (n, win) in wins.iter().take(show).enumerate() {
                let ix = x + 14.0 + n as f32 * 28.0;
                if let Some(m) = super::apps::MimiApp::from_class(&wins::class_name(*win)) { super::apps::mimi_tile(ui.c, m, ix, y + 43.0, 22.0); }
                else if let Some(img) = wins::icon_now(*win) { ui.c.image(&img, ix, y + 43.0, 22.0, 22.0, 1.0); }
                else { ui.c.rrect(ix, y + 43.0, 22.0, 22.0, 7.0, p.hover); }
            }
            if wins.len() > show { ui.c.text(F::Bold, 12.5, x + 14.0 + show as f32 * 28.0, y + 59.0, p.muted, &format!("+{}", wins.len() - show)); }
            if cross {
                let (cx, cy) = (x + w - 32.0, y + 10.0);
                ui.c.circle(cx + 12.0, cy + 12.0, 12.0, if ui.hover(cx, cy, 24.0, 24.0) { p.danger } else { p.hover });
                icon(ui.c, Ic::Close, cx + 6.0, cy + 6.0, 12.0, Rgba::rgb(255, 255, 255));
            }
        }
        if let Some(&(x, y, w, h)) = at.get(self.desks.all.len()) {
            let hov = over == Some(self.desks.all.len());
            if hov && self.drag.is_some() { ui.c.rrect(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 21.0, p.accent); }
            ui.c.rrect(x, y, w, h, 18.0, if hov { p.side_in } else { p.side.a(150) });
            icon(ui.c, Ic::Plus, x + w / 2.0 - 11.0, y + 18.0, 22.0, p.accent);
            ui.c.text_center(F::Semi, 12.5, x + w / 2.0, y + 62.0, p.ink, "Новый");
        }
    }

    fn near(&self, dx: f32, dy: f32) -> usize {
        let c = |r: R4| (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0);
        let Some(me) = self.items.get(self.sel) else { return 0 };
        let a = c(me.to);
        let mut best = (f32::MAX, self.sel);
        for (i, it) in self.items.iter().enumerate() {
            if i == self.sel || !it.on { continue; }
            let b = c(it.to);
            let (vx, vy) = (b.0 - a.0, b.1 - a.1);
            let along = vx * dx + vy * dy;
            if along < 12.0 { continue; }
            let cost = along + (vx * dy + vy * dx).abs() * 2.5;
            if cost < best.0 { best = (cost, i); }
        }
        best.1
    }
}

impl View for Overview {
    fn dismiss(&mut self, _hwnd: HWND) { self.leave(None); }

    fn entering(&mut self, k: f32) {
        for it in &mut self.items {
            let l = |a: f32, b: f32| a + (b - a) * k;
            it.cur = (l(it.from.0, it.to.0), l(it.from.1, it.to.1), l(it.from.2, it.to.2), l(it.from.3, it.to.3));
        }
        self.thumbs(host::dpi_scale(wnd()));
        if k >= 1.0 { self.flying = false; }
    }

    fn left(&mut self) { host::later(hide); }

    fn keeps(&self) -> bool { true }

    fn frame(&mut self, ui: &mut Ui) {
        if self.phase == Phase::Off { return; }
        let p = ui.p.on_cocoa();
        let s = ui.c.s;
        for it in &mut self.items { if it.icon.is_none() { it.icon = wins::icon_now(it.win); } }
        if !self.flying && self.phase == Phase::Open {
            let t = if host::reduced_motion() { 1.0 } else { ((ui.now - self.at) as f32 / FLY).clamp(0.0, 1.0) };
            let k = host::ease_out(t);
            for it in &mut self.items {
                let l = |a: f32, b: f32| a + (b - a) * k;
                it.cur = (l(it.from.0, it.to.0), l(it.from.1, it.to.1), l(it.from.2, it.to.2), l(it.from.3, it.to.3));
            }
            self.thumbs(s);
            if t < 1.0 { ui.animate(); }
        }
        // стол под мышью и окно, которое на него несут
        let strip = self.strip(ui.w, ui.h);
        let desk = strip.iter().position(|r| ui.inp.inside && ui.inside(r.0, r.1, r.2, r.3));
        let bin = desk.is_some_and(|i| i < self.desks.all.len() && ui.hover(strip[i].0 + strip[i].2 - 32.0, strip[i].1 + 10.0, 24.0, 24.0));
        if self.phase == Phase::Open && !self.flying && !strip.is_empty() {
            if ui.inp.pressed { self.press = self.items.iter().position(|it| it.on && ui.inside(it.cur.0, it.cur.1, it.cur.2, it.cur.3)); }
            if let (Some(i), None, true) = (self.press, self.drag, ui.inp.down) {
                if (ui.inp.mx - ui.inp.px).hypot(ui.inp.my - ui.inp.py) > 8.0 { self.drag = Some(i); self.sel = i; self.raise(i); }
            }
            if let Some(i) = self.drag { let (mx, my) = (ui.inp.mx, ui.inp.my); self.carry(i, mx, my); self.thumbs(s); }
        }
        // мышь просто едет по картинке: рисовать весь экран заново незачем
        let over = self.items.iter().position(|it| it.on && ui.hover(it.cur.0, it.cur.1 - HEAD, it.cur.2.max(120.0), it.cur.3 + HEAD));
        let cross = over.is_some_and(|i| { let r = self.items[i].cur; ui.hover(r.0 + r.2 - 26.0, r.1 - 35.0, 26.0, 26.0) });
        let sig = format!("{over:?} {cross} {desk:?} {bin} {:?} {} {} {} {} {} {}", self.drag, self.desks.all.iter().flat_map(|d| &d.wins).filter(|w| wins::icon_now(**w).is_some()).count(), self.sel, self.q, self.items.len(), self.items.iter().filter(|i| i.icon.is_some()).count(), back_ready());
        // у свёрнутого окна живой картинки нет: под мышью рисуем значок сами
        let flat = self.drag.filter(|&i| self.items[i].th == 0);
        let sig = if flat.is_some() { format!("{sig} {} {}", ui.inp.mx, ui.inp.my) } else { sig };
        let quiet = ui.inp.chars.is_empty() && ui.inp.keys.is_empty() && !ui.inp.pressed && !ui.inp.released && !ui.inp.rpressed;
        let same = sig == self.sig && quiet && !self.busy && !ui.out.fresh && !ui.out.animate;
        self.sig = sig;
        if same {
            ui.out.dirty = Some(Vec::new());
            self.last_m = (ui.inp.mx, ui.inp.my);
            if self.hand { ui.cursor(Cursor::Hand); }
            return;
        }
        self.hand = over.is_some() || desk.is_some() || self.drag.is_some();
        let back = BACK.lock().ok().and_then(|b| b.clone());
        match back { Some(b) if b.pm.data().len() == ui.c.pm.data().len() => ui.c.pm.data_mut().copy_from_slice(b.pm.data()), _ => ui.c.clear(Rgba::rgb(40, 26, 22)) }
        if self.phase == Phase::Close { return; }
        // поиск: просто печатают
        let mut dirty = false;
        for c in std::mem::take(&mut ui.inp.chars) { if !(c == ' ' && self.q.is_empty()) && self.q.chars().count() < 40 { self.q.push(c); dirty = true; } }
        if ui.key(VK_BACK) { self.q.pop(); dirty = true; }
        if ui.key(VK_ESCAPE) { if self.q.is_empty() { self.leave(None); ui.animate(); } else { self.q.clear(); dirty = true; } }
        for (vk, dx, dy) in [(VK_LEFT, -1.0, 0.0), (VK_RIGHT, 1.0, 0.0), (VK_UP, 0.0, -1.0), (VK_DOWN, 0.0, 1.0)] { if ui.key(vk) { self.sel = self.near(dx, dy); } }
        if ui.key(VK_TAB) {
            let n = self.items.len();
            for d in 1..=n { let i = (self.sel + d) % n; if self.items[i].on { self.sel = i; break; } }
        }
        let mut close = None;
        if ui.key(VK_DELETE) { close = Some(self.sel); }
        let mut go = None;
        if ui.key(VK_RETURN) && self.items.get(self.sel).map(|i| i.on).unwrap_or(false) { go = Some(self.sel); }
        // строка поиска
        let hint = if self.q.is_empty() { "Начните печатать, чтобы найти окно" } else { self.q.as_str() };
        let tw = ui.c.text_width(F::Bold, 17.0, hint);
        let bw = (tw + 84.0).max(320.0);
        let bx = (ui.w - bw) / 2.0;
        ui.c.rrect(bx, 44.0, bw, 52.0, 26.0, p.side.a(235));
        icon(ui.c, Ic::Search, bx + 22.0, 60.0, 20.0, p.accent);
        ui.c.text(F::Bold, 17.0, bx + 54.0, 76.0, if self.q.is_empty() { p.muted } else { p.ink }, hint);
        if !self.q.is_empty() { ui.c.rrect(bx + 57.0 + tw, 60.0, 2.5, 21.0, 1.2, p.accent); }
        // окна
        let moved = (ui.inp.mx, ui.inp.my) != self.last_m && self.last_m.0 >= 0.0;
        self.last_m = (ui.inp.mx, ui.inp.my);
        let mut any = false;
        for i in 0..self.items.len() {
            let it = &self.items[i];
            if !it.on { continue; }
            any = true;
            // эту картинку сейчас несут: на экране она под мышью
            if self.drag == Some(i) { continue; }
            let (x, y, w, h) = if self.flying { it.to } else { it.cur };
            let hov = ui.hover(x, y - HEAD, w.max(120.0), h + HEAD);
            if hov && moved { self.sel = i; }
            let on = i == self.sel;
            let a = ui.anim(0x0F1E ^ i as u64, if on { 1.0 } else { 0.0 }, 0.05);
            ui.c.shadow_around(x, y, w, h, 11.0, 22.0, Rgba::rgb(0, 0, 0), 110);
            if a > 0.01 { ui.c.rrect(x - 5.0, y - 5.0, w + 10.0, h + 10.0, 15.0, p.accent.a((255.0 * a) as u8)); }
            if it.th == 0 {
                ui.c.rrect(x, y, w, h, 11.0, p.side_in);
                if let Some(m) = it.mimi { super::apps::mimi_tile(ui.c, m, x + w / 2.0 - 26.0, y + h / 2.0 - 38.0, 52.0); } else if let Some(img) = &it.icon { ui.c.image(img, x + w / 2.0 - 26.0, y + h / 2.0 - 38.0, 52.0, 52.0, 1.0); }
                ui.c.text_center(F::Semi, 13.5, x + w / 2.0, y + h / 2.0 + 42.0, p.muted, "Свёрнуто");
            }
            // подпись над окном
            let mut tx = x + 2.0;
            if let Some(m) = it.mimi { super::apps::mimi_tile(ui.c, m, tx, y - 34.0, 24.0); tx += 31.0; } else if let Some(img) = &it.icon { ui.c.image(img, tx, y - 32.0, 20.0, 20.0, 1.0); tx += 28.0; }
            ui.c.text_fit(F::Bold, 14.0, tx, y - 16.5, (x + w - tx - 32.0).max(60.0), if on { p.ink } else { p.ink.mix(p.muted, 0.5) }, &it.title);
            if hov {
                ui.cursor(Cursor::Hand);
                let (cx, cy) = (x + w - 26.0, y - 35.0);
                let ch = ui.hover(cx, cy, 26.0, 26.0);
                ui.c.circle(cx + 13.0, cy + 13.0, 13.0, if ch { p.danger } else { p.side_in });
                icon(ui.c, Ic::Close, cx + 6.0, cy + 6.0, 14.0, Rgba::rgb(255, 255, 255));
                if ui.clicked(cx, cy, 26.0, 26.0) { close = Some(i); ui.inp.used = true; }
            }
            if close.is_none() && self.drag.is_none() && ui.clicked(x, y - HEAD, w, h + HEAD) { go = Some(i); }
        }
        if !any {
            let img = art::get(if self.items.is_empty() { Pose::Sit } else { Pose::Oops });
            let mh = 220.0;
            let mw = mh * img.w() as f32 / img.h() as f32;
            ui.c.image(&img, (ui.w - mw) / 2.0, ui.h / 2.0 - 170.0, mw, mh, 1.0);
            ui.c.text_center(F::Extra, 22.0, ui.w / 2.0, ui.h / 2.0 + 92.0, p.ink, if self.items.is_empty() { "Открытых окон нет" } else { "Такого окна нет" });
        }
        self.draw_desks(ui, desk);
        if let Some(i) = flat {
            let it = &self.items[i];
            let (x, y) = (ui.inp.mx - 26.0, ui.inp.my - 26.0);
            if let Some(m) = it.mimi { super::apps::mimi_tile(ui.c, m, x, y, 52.0); } else if let Some(img) = &it.icon { ui.c.image(img, x, y, 52.0, 52.0, 1.0); }
        }
        if self.hand { ui.cursor(Cursor::Hand); }
        let dragged = if ui.inp.released { self.press = None; self.drag.take() } else { None };
        if let Some(i) = dragged {
            let win = self.items[i].win;
            match desk {
                Some(d) if d == self.desks.all.len() => vdesk::ask(Do::New { go: false, win: Some(win) }, wnd()),
                Some(d) if d != self.desks.cur => vdesk::ask(Do::Move(win, self.desks.all[d].id), wnd()),
                // мимо: картинка возвращается на место
                _ => dirty = true,
            }
            ui.animate();
        } else if let Some(d) = desk.filter(|_| ui.inp.released && close.is_none()) {
            let r = strip[d];
            if d == self.desks.all.len() { if ui.clicked(r.0, r.1, r.2, r.3) { vdesk::ask(Do::New { go: false, win: None }, wnd()); } }
            else {
                let id = self.desks.all[d].id;
                if self.desks.all.len() > 1 && ui.clicked(r.0 + r.2 - 32.0, r.1 + 10.0, 24.0, 24.0) { vdesk::ask(Do::Remove(id), wnd()); }
                else if ui.clicked(r.0, r.1, r.2, r.3) { if d == self.desks.cur { self.leave(None); ui.animate(); } else { host::later(move || go_desk(id)); } }
            }
        } else if let Some(i) = close {
            if let Some(it) = self.items.get(i) { wins::close(it.win); }
        } else if let Some(i) = go {
            let w = self.items[i].win;
            self.leave(Some(w));
            ui.animate();
        } else if ui.inp.released && ui.inp.py > 110.0 && !self.items.iter().any(|it| it.on && ui.inside(it.cur.0 - 8.0, it.cur.1 - HEAD, it.cur.2 + 16.0, it.cur.3 + HEAD + 8.0)) {
            self.leave(None);
            ui.animate();
        }
        if dirty {
            let (w, h) = (ui.w, ui.h);
            self.layout(w, h);
            self.at = ui.now;
            ui.animate();
        }
        self.busy = ui.out.animate;
    }

    fn message(&mut self, _hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg != vdesk::MSG_DESKS { return None; }
        if self.phase == Phase::Open { host::later(reload); }
        else if wp == 1 {
            // после перехода фокус отдаём верхнему окну нового стола, а если его нет — самому столу
            host::later(|| {
                match wins::list().into_iter().find(|w| !w.minimized) { Some(w) => wins::activate(w.hwnd), None => unsafe { SetForegroundWindow(FindWindowW(wide("Progman").as_ptr(), std::ptr::null())); } }
                super::refresh_windows();
                host::redraw(super::with(|s| s.dock));
            });
        }
        Some(0)
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id != 1 || self.phase != Phase::Open || self.drag.is_some() { return false; }
        // стол сменили клавишами Windows (Win+Ctrl+стрелки): окна теперь другие
        if self.items.iter().any(|it| wins::away(it.win)) { vdesk::ask(Do::Look, wnd()); return false; }
        // закрытые окна уходят, остальные занимают их место
        let n = self.items.len();
        self.items.retain(|it| { let ok = unsafe { IsWindow(it.win as HWND) != 0 && IsWindowVisible(it.win as HWND) != 0 }; if !ok && it.th != 0 { unsafe { DwmUnregisterThumbnail(it.th); } } ok });
        if self.items.len() == n { return false; }
        // номера окон сдвинулись: нажатое окно уже не узнать
        self.press = None;
        self.sel = self.sel.min(self.items.len().saturating_sub(1));
        let (h, s) = (wnd(), host::dpi_scale(wnd()));
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(h, &mut r); }
        self.layout((r.right - r.left) as f32 / s, (r.bottom - r.top) as f32 / s);
        self.at = host::now();
        true
    }

    fn activated(&mut self, _hwnd: HWND, active: bool) {
        if !active && self.phase == Phase::Open && host::now() - self.at > 0.4 { self.leave(None); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_desks(n: usize) -> Overview {
        let all = (0..n).map(|i| vdesk::Desk { id: i as u128, name: format!("Стол {}", i + 1), wins: vec![0; i * 4] }).collect();
        Overview { items: Vec::new(), sel: 0, holder: std::ptr::null_mut(), phase: Phase::Open, at: 0.0, flying: false, q: String::new(), go: None, last_m: (-1.0, -1.0), sig: String::new(), busy: false, hand: false, desks: Desks { all, cur: 0 }, press: None, drag: None }
    }

    #[test]
    fn desks_fit() {
        for w in [1024.0, 1280.0, 2048.0] { for n in 1..=vdesk::MAX {
            let v = with_desks(n).strip(w, 720.0);
            assert_eq!(v.len(), n + (n < vdesk::MAX) as usize);
            assert!(v[0].0 >= 39.0 && v.last().map(|r| r.0 + r.2).unwrap() <= w - 39.0 && v[0].2 > 50.0, "{n} на {w}: {v:?}");
        } }
        // столов узнать не удалось: полосы нет
        assert!(with_desks(0).strip(1280.0, 720.0).is_empty());
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for n in [1, 3, 12] { host::snapshot(&mut with_desks(n), 1536.0, 864.0, 1.25, &format!("{dir}/overview{n}.png"), true, Some((1536.0 / 2.0 + 40.0, 864.0 - 70.0))); }
    }
}
