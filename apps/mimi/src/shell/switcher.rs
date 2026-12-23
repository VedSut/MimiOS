//! Alt+Tab: свой переключатель окон с живыми миниатюрами.
//!
//! Устроен как превью дока: слоистая карточка, а над ней обычное окно-«держатель»
//! с миниатюрами DWM, обрезанное по их прямоугольникам и прозрачное для мыши.

use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::{icon, Ic};
use std::cell::Cell;
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const PAD: f32 = 24.0; // поле под тень
const IN: f32 = 14.0;
const TW: f32 = 232.0;
const BOX_W: f32 = 216.0;
const BOX_H: f32 = 132.0;
const HEAD: f32 = 30.0;
const TH: f32 = 8.0 + HEAD + BOX_H + 10.0;
const GAP: f32 = 8.0;

struct Item { win: isize, title: String, icon: Option<Rc<Img>>, th: isize, rect: (f32, f32, f32, f32), tile: (f32, f32), minimized: bool }

pub struct Switcher {
    items: Vec<Item>,
    sel: usize,
    holder: HWND,
    active: bool,
    shown: bool,
    cols: usize,
    last_m: (f32, f32),
}

thread_local! { static CARD: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

fn card() -> HWND { CARD.with(|c| c.get()) }

fn with_s<R>(f: impl FnOnce(&mut Switcher) -> R) -> Option<R> {
    let h = card();
    if h.is_null() { return None; }
    host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Switcher) }))
}

unsafe extern "system" fn holder_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => -1,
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
    let sp = Spec::layered("MimiSwitcher");
    let h = host::create(sp, Box::new(Switcher { items: Vec::new(), sel: 0, holder: std::ptr::null_mut(), active: false, shown: false, cols: 1, last_m: (-1.0, -1.0) }));
    CARD.with(|c| c.set(h));
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide("MimiSwitcherThumbs");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style: 0, lpfnWndProc: Some(holder_proc), cbClsExtra: 0, cbWndExtra: 0,
            hInstance: hinst, hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW), hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(), hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
        let holder = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, cls.as_ptr(), cls.as_ptr(), WS_POPUP,
                                     0, 0, 10, 10, h, std::ptr::null_mut(), hinst, std::ptr::null());
        with_s(|p| p.holder = holder);
    }
    h
}

/// Alt+Tab (dir = 1) или Alt+Shift+Tab (dir = -1)
pub fn step(dir: i32) {
    let h = card();
    if h.is_null() { return; }
    let started = with_s(|s| {
        if s.active {
            let n = s.items.len().max(1) as i32;
            s.sel = ((s.sel as i32 + dir).rem_euclid(n)) as usize;
            false
        } else { true }
    }).unwrap_or(false);
    if started {
        super::start::hide();
        super::popup::close();
        super::preview::hide();
        let list: Vec<super::wins::Win> = super::wins::list();
        let items: Vec<Item> = list.iter().map(|w| Item {
            win: w.hwnd, title: w.title.clone(), icon: super::wins::icon_now(w.hwnd),
            th: 0, rect: (0.0, 0.0, 0.0, 0.0), tile: (0.0, 0.0), minimized: w.minimized,
        }).collect();
        if items.is_empty() { return; }
        super::wins::ask_icons(items.iter().map(|i| i.win).collect(), h);
        let n = items.len();
        with_s(|s| {
            s.items = items;
            s.sel = if dir > 0 { 1 % n } else { n - 1 };
            s.active = true;
            s.shown = false;
            s.last_m = (-1.0, -1.0);
        });
        show();
    } else if with_s(|s| s.shown).unwrap_or(false) {
        host::redraw(h);
    }
}

pub fn end(cancel: bool) {
    let h = card();
    let Some((win, was_active)) = with_s(|s| {
        let w = s.items.get(s.sel).map(|i| i.win);
        let a = s.active;
        s.active = false;
        (w, a)
    }) else { return };
    hide();
    if was_active && !cancel { if let Some(w) = win { super::wins::activate(w); host::later(|| { super::refresh_windows(); }); } }
    let _ = h;
}

fn hide() {
    let h = card();
    let holder = with_s(|s| {
        for it in s.items.iter_mut() { if it.th != 0 { unsafe { DwmUnregisterThumbnail(it.th); } it.th = 0; } }
        s.shown = false;
        s.holder
    }).unwrap_or(std::ptr::null_mut());
    unsafe { ShowWindow(holder, SW_HIDE); }
    host::hide(h);
}

/// закрыть окно крестиком: плитка уходит сразу, остальные сдвигаются на её место, переключатель остаётся
fn close(win: isize) {
    let Some(left) = with_s(|s| {
        if !s.active { return None; }
        let i = s.items.iter().position(|it| it.win == win)?;
        for it in s.items.iter_mut() { if it.th != 0 { unsafe { DwmUnregisterThumbnail(it.th); } it.th = 0; } }
        s.items.remove(i);
        s.sel = after_close(s.sel, i, s.items.len());
        s.last_m = (-1.0, -1.0);
        Some(s.items.len())
    }).flatten() else { return };
    super::wins::close(win);
    if left == 0 { end(true); } else { show(); }
}

/// что выбрано после закрытия плитки gone: то же окно, а если закрыли его само — следующее
fn after_close(sel: usize, gone: usize, left: usize) -> usize {
    (if gone < sel { sel - 1 } else { sel }).min(left.saturating_sub(1))
}

fn show() {
    let h = card();
    let s = host::dpi_scale(h);
    // монитор под курсором
    let m = unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        mi.rcWork
    };
    let mw = (m.right - m.left) as f32 / s;
    let mh = (m.bottom - m.top) as f32 / s;
    let Some(holder) = with_s(|sw| {
        let n = sw.items.len();
        let max_cols = (((mw * 0.88) - IN * 2.0 + GAP) / (TW + GAP)).floor().max(1.0) as usize;
        let cols = n.min(max_cols).max(1);
        let max_rows = (((mh * 0.8) - IN * 2.0 + GAP) / (TH + GAP)).floor().max(1.0) as usize;
        sw.items.truncate(cols * max_rows);
        if sw.sel >= sw.items.len() { sw.sel = 0; }
        sw.cols = cols;
        let holder = sw.holder;
        for (i, it) in sw.items.iter_mut().enumerate() {
            let (cx, cy) = (PAD + IN + (i % cols) as f32 * (TW + GAP), PAD + IN + (i / cols) as f32 * (TH + GAP));
            it.tile = (cx, cy);
            let mut th: isize = 0;
            let ok = unsafe { DwmRegisterThumbnail(holder, it.win as HWND, &mut th) } == 0;
            let mut sz = SIZE { cx: 0, cy: 0 };
            if ok { unsafe { DwmQueryThumbnailSourceSize(th, &mut sz); } }
            let (tw, tt) = if sz.cx > 0 && sz.cy > 0 { let k = (BOX_W / sz.cx as f32).min(BOX_H / sz.cy as f32); (sz.cx as f32 * k, sz.cy as f32 * k) } else { (BOX_W, BOX_H) };
            let (bx, by) = (cx + (TW - BOX_W) / 2.0, cy + 8.0 + HEAD);
            it.rect = (bx + (BOX_W - tw) / 2.0, by + (BOX_H - tt) / 2.0, tw, tt);
            it.th = if ok && !it.minimized { th } else { if ok { unsafe { DwmUnregisterThumbnail(th); } } 0 };
        }
        sw.shown = true;
        holder
    }) else { return };
    let (n, cols) = with_s(|sw| (sw.items.len(), sw.cols)).unwrap_or((1, 1));
    let rows = n.div_ceil(cols);
    let cw = IN * 2.0 + cols as f32 * TW + (cols as f32 - 1.0) * GAP;
    let ch = IN * 2.0 + rows as f32 * TH + (rows as f32 - 1.0) * GAP;
    let (ww, wh) = (((cw + PAD * 2.0) * s) as i32, ((ch + PAD * 2.0) * s) as i32);
    let x = m.left + ((m.right - m.left) - ww) / 2;
    let y = m.top + ((m.bottom - m.top) - wh) / 2;
    unsafe {
        SetWindowPos(h, HWND_TOPMOST, x, y, ww, wh, SWP_NOACTIVATE);
        SetWindowPos(holder, HWND_TOPMOST, x, y, ww, wh, SWP_NOACTIVATE);
        let rgn = CreateRectRgn(0, 0, 0, 0);
        with_s(|sw| for it in &sw.items {
            if it.th == 0 { continue; }
            let (a, b, c, d) = it.rect;
            let r = CreateRectRgn((a * s).round() as i32, (b * s).round() as i32, ((a + c) * s).round() as i32, ((b + d) * s).round() as i32);
            CombineRgn(rgn, rgn, r, RGN_OR);
            DeleteObject(r);
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: RECT { left: (a * s).round() as i32, top: (b * s).round() as i32, right: ((a + c) * s).round() as i32, bottom: ((b + d) * s).round() as i32 },
                rcSource: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                opacity: 255, fVisible: 1, fSourceClientAreaOnly: 0,
            };
            DwmUpdateThumbnailProperties(it.th, &props);
        });
        SetWindowRgn(holder, rgn, 1);
    }
    // show рисует кадр сразу, не дожидаясь очереди
    host::show(h, false);
    unsafe { ShowWindow(holder, SW_SHOWNOACTIVATE); }
}

impl View for Switcher {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(hide); }

    fn frame(&mut self, ui: &mut Ui) {
        for it in &mut self.items { if it.icon.is_none() { it.icon = super::wins::icon_now(it.win); } }
        if !self.shown { return; }
        let p = ui.p;
        let (cx, cy, cw, ch) = (PAD, PAD, ui.w - PAD * 2.0, ui.h - PAD * 2.0);
        ui.c.shadow(cx, cy, cw, ch, 26.0, 22.0, p.shadow, if p.dark { 170 } else { 80 });
        ui.c.rrect(cx, cy, cw, ch, 26.0, p.glass);
        ui.c.rrect_stroke(cx + 0.5, cy + 0.5, cw - 1.0, ch - 1.0, 26.0, 1.0, if p.dark { Rgba(255, 255, 255, 22) } else { Rgba(74, 47, 40, 26) });
        let (mut commit, mut shut) = (None, None);
        let moved = (ui.inp.mx, ui.inp.my) != self.last_m && self.last_m.0 >= 0.0;
        self.last_m = (ui.inp.mx, ui.inp.my);
        for (i, it) in self.items.iter().enumerate() {
            let (tx, ty) = it.tile;
            let hov = ui.hover(tx, ty, TW, TH);
            if hov && moved { self.sel = i; }
            let on = i == self.sel;
            let k = ui.anim(0x5A17 ^ i as u64, if on { 1.0 } else { 0.0 }, 0.04);
            if k > 0.01 {
                ui.c.rrect(tx, ty, TW, TH, 14.0, p.sel.a((p.sel.3 as f32 * k) as u8));
                ui.c.rrect_stroke(tx + 1.0, ty + 1.0, TW - 2.0, TH - 2.0, 13.0, 2.0, p.accent.a((255.0 * k) as u8));
            }
            if hov { ui.cursor(Cursor::Hand); }
            let mut tl = tx + 12.0;
            if let Some(img) = &it.icon { ui.c.image(img, tl, ty + 11.0, 18.0, 18.0, 1.0); tl += 26.0; }
            ui.c.text_fit(F::Semi, 13.0, tl, ty + 25.0, tx + TW - 12.0 - if hov { 28.0 } else { 0.0 } - tl, if on { p.ink } else { p.muted }, &it.title);
            if it.th == 0 {
                // свёрнутое окно: DWM картинки не даёт — крупный значок
                let (bx, by) = (tx + (TW - BOX_W) / 2.0, ty + 8.0 + HEAD);
                ui.c.rrect(bx, by, BOX_W, BOX_H, 10.0, p.chip);
                if let Some(img) = &it.icon { ui.c.image(img, bx + BOX_W / 2.0 - 24.0, by + BOX_H / 2.0 - 30.0, 48.0, 48.0, 1.0); }
                ui.c.text_center(F::Medium, 12.0, bx + BOX_W / 2.0, by + BOX_H / 2.0 + 38.0, p.muted, if it.minimized { "Свёрнуто" } else { "Нет картинки" });
            }
            if hov {
                let (bx, by) = (tx + TW - 34.0, ty + 7.0);
                let bh = ui.hover(bx, by, 26.0, 26.0);
                ui.c.rrect(bx, by, 26.0, 26.0, 9.0, if bh { p.danger } else { p.chip });
                icon(ui.c, Ic::Close, bx + 6.0, by + 6.0, 14.0, if bh { Rgba::rgb(255, 255, 255) } else { p.ink });
                if ui.clicked(bx, by, 26.0, 26.0) { shut = Some(it.win); continue; }
            }
            if ui.clicked(tx, ty, TW, TH) { commit = Some(i); }
        }
        if let Some(w) = shut { host::later(move || close(w)); return; }
        if let Some(i) = commit { self.sel = i; host::later(|| end(false)); }
    }
}

#[cfg(test)]
mod tests {
    use super::after_close;

    #[test]
    fn selection_survives_closing() {
        assert_eq!(after_close(2, 0, 4), 1); // закрыли раньше выбранного
        assert_eq!(after_close(1, 3, 4), 1); // закрыли после
        assert_eq!(after_close(1, 1, 4), 1); // закрыли выбранное: выбрано следующее
        assert_eq!(after_close(4, 4, 4), 3); // последнее
        assert_eq!(after_close(0, 0, 0), 0);
    }
}
