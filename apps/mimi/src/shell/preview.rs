//! Превью окон приложения над его значком в доке: живые миниатюры DWM.
//!
//! Карточка — слоистое окно (тень, заголовки, кнопка закрытия). Сами миниатюры DWM
//! в окно с UpdateLayeredWindow не выводит, поэтому они живут в обычном окне-«держателе»
//! поверх карточки. Его область обрезана ровно по миниатюрам, а мышь он пропускает
//! к карточке (HTTRANSPARENT работает между окнами одного потока).

use crate::gfx::F;
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use std::cell::Cell;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const PAD: f32 = 18.0; // поле под тень
const TILE_W: f32 = 212.0;
const BOX_W: f32 = 196.0;
const BOX_H: f32 = 122.0;
const HEAD: f32 = 32.0;
const GAP: f32 = 4.0;
const MAX: usize = 5;

#[derive(Clone, PartialEq, Debug)]
pub struct Target { pub key: String, pub wins: Vec<isize>, pub ax: i32, pub ay: i32 }

struct Thumb { win: isize, th: isize, title: String, rect: (f32, f32, f32, f32), minimized: bool }

pub struct Preview {
    target: Option<Target>,
    pending: Option<Target>,
    thumbs: Vec<Thumb>,
    holder: HWND,
    over_dock: bool,
    opacity: u8,
}

thread_local! { static CARD: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

fn card() -> HWND { CARD.with(|c| c.get()) }

fn with_p<R>(f: impl FnOnce(&mut Preview) -> R) -> Option<R> {
    host::with_view(card(), |v| f(unsafe { &mut *(v as *mut dyn View as *mut Preview) }))
}

unsafe extern "system" fn holder_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => -1, // HTTRANSPARENT: мышь достаётся карточке под держателем
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            let p = host::pal();
            let br = CreateSolidBrush((p.card.0 as u32) | ((p.card.1 as u32) << 8) | ((p.card.2 as u32) << 16));
            FillRect(dc, &ps.rcPaint, br);
            DeleteObject(br);
            EndPaint(h, &ps);
            0
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

pub fn create() -> HWND {
    let sp = Spec::layered("MimiPreview");
    let h = host::create(sp, Box::new(Preview { target: None, pending: None, thumbs: Vec::new(), holder: std::ptr::null_mut(), over_dock: false, opacity: 0 }));
    CARD.with(|c| c.set(h));
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide("MimiPreviewThumbs");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style: 0, lpfnWndProc: Some(holder_proc), cbClsExtra: 0, cbWndExtra: 0,
            hInstance: hinst, hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND), hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(), hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
        let holder = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, cls.as_ptr(), cls.as_ptr(), WS_POPUP,
                                     0, 0, 10, 10, h, std::ptr::null_mut(), hinst, std::ptr::null());
        with_p(|p| p.holder = holder);
    }
    h
}

/// док сообщает, над каким приложением мышь (None — ни над каким)
pub fn hover(t: Option<Target>) {
    let h = card();
    if h.is_null() { return; }
    let visible = host::visible(h);
    match t {
        Some(t) => {
            with_p(|p| { p.over_dock = true; p.pending = Some(t.clone()); });
            host::kill_timer(h, 1);
            if visible {
                // уже открыто — сразу переключиться на соседнее приложение
                if with_p(|p| p.target.as_ref().map(|x| x.key != t.key || x.wins != t.wins)).flatten().unwrap_or(true) { show(t); }
            } else {
                host::set_timer(h, 1, 420);
            }
        }
        None => {
            with_p(|p| { p.over_dock = false; p.pending = None; });
            host::kill_timer(h, 1);
        }
    }
}

pub fn hide() {
    let h = card();
    if h.is_null() { return; }
    // щелчок или перенос раньше, чем превью открылось: уже не открывать
    host::kill_timer(h, 1);
    if !host::visible(h) { return; }
    host::kill_timer(h, 2);
    let holder = with_p(|p| {
        for t in p.thumbs.drain(..) { unsafe { DwmUnregisterThumbnail(t.th); } }
        p.target = None;
        p.holder
    }).unwrap_or(std::ptr::null_mut());
    unsafe { ShowWindow(holder, SW_HIDE); }
    host::hide(h);
}

fn fit(sw: f32, sh: f32) -> (f32, f32) {
    if sw <= 0.0 || sh <= 0.0 { return (BOX_W, BOX_H); }
    let k = (BOX_W / sw).min(BOX_H / sh);
    (sw * k, sh * k)
}

fn show(t: Target) {
    let h = card();
    let s = host::dpi_scale(h);
    let fg = super::with(|st| st.fg);
    let holder = with_p(|p| p.holder).unwrap_or(std::ptr::null_mut());
    let wins: Vec<isize> = t.wins.iter().copied().take(MAX).collect();
    if wins.is_empty() { hide(); return; }
    let n = wins.len();
    let cw = 8.0 + n as f32 * TILE_W + (n as f32 - 1.0) * GAP + 8.0;
    let ch = 8.0 + HEAD + BOX_H + 10.0 + 8.0;
    let (ww, wh) = (((cw + PAD * 2.0) * s) as i32, ((ch + PAD * 2.0) * s) as i32);
    let m = primary_monitor();
    let x = (t.ax - ww / 2).min(m.right - ww - 4).max(m.left + 4); // не clamp: пять превью бывают шире экрана
    let y = t.ay - wh + (PAD * s) as i32 - (8.0 * s) as i32;
    with_p(|p| {
        for th in p.thumbs.drain(..) { unsafe { DwmUnregisterThumbnail(th.th); } }
        for (i, &w) in wins.iter().enumerate() {
            let mut th: isize = 0;
            let ok = unsafe { DwmRegisterThumbnail(holder, w as HWND, &mut th) } == 0;
            let mut sz = SIZE { cx: 0, cy: 0 };
            if ok { unsafe { DwmQueryThumbnailSourceSize(th, &mut sz); } }
            let (tw, tt) = fit(sz.cx as f32, sz.cy as f32);
            let bx = PAD + 8.0 + i as f32 * (TILE_W + GAP) + (TILE_W - BOX_W) / 2.0;
            let by = PAD + 8.0 + HEAD;
            let rect = (bx + (BOX_W - tw) / 2.0, by + (BOX_H - tt) / 2.0, tw, tt);
            let minimized = unsafe { IsIconic(w as HWND) } != 0;
            p.thumbs.push(Thumb { win: w, th: if ok { th } else { 0 }, title: super::wins::title(w), rect, minimized });
        }
        let _ = fg;
        p.target = Some(t.clone());
        p.opacity = 0;
    });
    unsafe {
        SetWindowPos(h, HWND_TOPMOST, x, y, ww, wh, SWP_NOACTIVATE);
        SetWindowPos(holder, HWND_TOPMOST, x, y, ww, wh, SWP_NOACTIVATE);
        // держатель виден только там, где миниатюры
        let rgn = CreateRectRgn(0, 0, 0, 0);
        with_p(|p| for t in &p.thumbs {
            if t.th == 0 { continue; }
            let (a, b, c, d) = t.rect;
            let r = CreateRectRgn((a * s).round() as i32, (b * s).round() as i32, ((a + c) * s).round() as i32, ((b + d) * s).round() as i32);
            CombineRgn(rgn, rgn, r, RGN_OR);
            DeleteObject(r);
        });
        SetWindowRgn(holder, rgn, 1);
    }
    update_thumbs(0);
    host::show(h, false);
    unsafe { ShowWindow(holder, SW_SHOWNOACTIVATE); }
    host::set_timer(h, 2, 200);
    host::redraw(h);
}

fn update_thumbs(opacity: u8) {
    let h = card();
    let s = host::dpi_scale(h);
    with_p(|p| {
        p.opacity = opacity;
        for t in &p.thumbs {
            if t.th == 0 { continue; }
            let (a, b, c, d) = t.rect;
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: RECT { left: (a * s).round() as i32, top: (b * s).round() as i32, right: ((a + c) * s).round() as i32, bottom: ((b + d) * s).round() as i32 },
                rcSource: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                opacity,
                fVisible: 1,
                fSourceClientAreaOnly: 0,
            };
            unsafe { DwmUpdateThumbnailProperties(t.th, &props); }
        }
    });
}

fn cursor_in(h: HWND) -> bool {
    let mut pt = POINT { x: 0, y: 0 };
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetCursorPos(&mut pt); GetWindowRect(h, &mut rc); }
    let s = host::dpi_scale(h);
    let m = (PAD * s) as i32 - (10.0 * s) as i32;
    // поле тени не считается; снизу — зазор до дока
    pt.x >= rc.left + m && pt.x < rc.right - m && pt.y >= rc.top + m && pt.y < rc.bottom
}

impl View for Preview {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(hide); }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let n = self.thumbs.len();
        if n == 0 { return; }
        let key = self.target.as_ref().map(|t| fnv(&t.key)).unwrap_or(0);
        let a = ui.appear(0x7E1E ^ key, 0.16);
        // миниатюры проявляются вместе с карточкой
        let op = (a * 255.0) as u8;
        if op != self.opacity { let o = op; host::later(move || update_thumbs(o)); }
        let (cx, cy) = (PAD, PAD + (1.0 - a) * 8.0);
        let cw = ui.w - PAD * 2.0;
        let ch = ui.h - PAD * 2.0;
        ui.c.shadow(cx, cy, cw, ch, 22.0, 16.0, p.shadow, ((if p.dark { 150.0 } else { 60.0 }) * a) as u8);
        ui.c.rrect(cx, cy, cw, ch, 22.0, p.card.a((255.0 * a) as u8));
        if p.dark { ui.c.rrect_stroke(cx + 0.5, cy + 0.5, cw - 1.0, ch - 1.0, 22.0, 1.0, crate::gfx::Rgba(255, 255, 255, (16.0 * a) as u8)); }
        let fg = super::with(|s| s.fg);
        let mut act: Option<(usize, bool)> = None;
        for (i, t) in self.thumbs.iter().enumerate() {
            let tx = cx + 8.0 + i as f32 * (TILE_W + GAP);
            let ty = cy + 8.0;
            let th = HEAD + BOX_H + 10.0;
            let hov = ui.hover(tx, ty, TILE_W, th);
            let hv = ui.anim(0x7E1F ^ (i as u64), if hov { 1.0 } else { 0.0 }, 0.05);
            if hv > 0.01 { ui.c.rrect(tx, ty, TILE_W, th, 12.0, p.hover.a((p.hover.3 as f32 * hv * a) as u8)); }
            if hov { ui.cursor(Cursor::Hand); }
            // заголовок: точка у активного окна, справа — закрыть
            let mut tl = tx + 10.0;
            if t.win == fg { ui.c.circle(tl + 3.0, ty + 16.0, 3.0, p.pink); tl += 12.0; }
            let close_w = if hov { 26.0 } else { 0.0 };
            let title = ellipsize(ui.c, F::Semi, 12.5, &t.title, tx + TILE_W - 10.0 - close_w - tl);
            ui.c.text(F::Semi, 12.5, tl, ty + 20.5, p.ink.a((255.0 * a) as u8), &title);
            if hov {
                let (bx, by) = (tx + TILE_W - 32.0, ty + 4.0);
                let bh = ui.hover(bx, by, 26.0, 24.0);
                if bh { ui.c.rrect(bx, by, 26.0, 24.0, 8.0, p.danger); }
                icon(ui.c, Ic::Close, bx + 6.0, by + 5.0, 14.0, if bh { crate::gfx::Rgba(255, 255, 255, 255) } else { p.muted });
                if ui.clicked(bx, by, 26.0, 24.0) { act = Some((i, true)); ui.inp.used = true; }
            }
            // место под миниатюру: у свёрнутых окон DWM может не дать картинку
            let (rx, ry, rw, rh) = t.rect;
            let ry = ry - PAD + cy;
            if t.th == 0 || t.minimized {
                ui.c.rrect(rx, ry, rw, rh, 6.0, p.line.a((p.line.3 as f32 * a) as u8));
            }
            if ui.clicked(tx, ty, TILE_W, th) { act = Some((i, false)); }
        }
        if let Some((i, close)) = act {
            let w = self.thumbs[i].win;
            if close {
                super::wins::close(w);
                // убрать плитку, как только окно закроется
                let t = self.target.clone();
                host::later(move || {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    super::refresh_windows();
                    if let Some(mut t) = t {
                        t.wins.retain(|&x| x != w && unsafe { IsWindow(x as HWND) } != 0);
                        if t.wins.is_empty() { hide(); } else { show(t); }
                    }
                    host::redraw(super::with(|s| s.dock));
                });
            } else {
                host::later(move || { hide(); super::wins::activate(w); super::refresh_windows(); });
            }
        }
    }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool {
        match id {
            1 => {
                host::kill_timer(hwnd, 1);
                if let Some(t) = self.pending.clone() { host::later(move || show(t)); }
                false
            }
            2 => {
                // закрыть, когда мышь ушла и с дока, и с карточки
                if !self.over_dock && !cursor_in(hwnd) { host::later(hide); }
                false
            }
            _ => false,
        }
    }
}

pub fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
    h
}

fn ellipsize(c: &mut crate::gfx::Canvas, f: F, size: f32, s: &str, max: f32) -> String {
    if c.text_width(f, size, s) <= max { return s.to_string(); }
    let mut out: String = s.to_string();
    while !out.is_empty() && c.text_width(f, size, &(out.clone() + "…")) > max { out.pop(); }
    out.trim_end().to_string() + "…"
}
