//! Раскладки у края экрана: тащите окно к краю, рядом появляется карточка с половинами, третями и четвертями.
//! Отпустили над частью раскладки — окно встало туда. Отпустили у самого края — половина экрана, у верхнего — весь экран.

use crate::gfx::F;
use crate::host::{self, Spec, Ui, View};
use crate::util::*;
use std::cell::{Cell, RefCell};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Accessibility::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// часть раскладки в долях рабочей области: x, y, ширина, высота
type Part = (f32, f32, f32, f32);
const T: f32 = 1.0 / 3.0;
const LAYOUTS: &[&[Part]] = &[
    &[(0.0, 0.0, 0.5, 1.0), (0.5, 0.0, 0.5, 1.0)],
    &[(0.0, 0.0, 2.0 * T, 1.0), (2.0 * T, 0.0, T, 1.0)],
    &[(0.0, 0.0, T, 1.0), (T, 0.0, T, 1.0), (2.0 * T, 0.0, T, 1.0)],
    &[(0.0, 0.0, 0.5, 0.5), (0.5, 0.0, 0.5, 0.5), (0.0, 0.5, 0.5, 0.5), (0.5, 0.5, 0.5, 0.5)],
];
/// «раскладка» самого края: 0 — весь экран, 1 — левая половина, 2 — правая
const EDGE: usize = 99;
const CW: f32 = 112.0;
const CH: f32 = 70.0;
const GAP: f32 = 14.0;
const PAD: f32 = 18.0;
const HEAD: f32 = 42.0;
const SH: f32 = 18.0;

#[derive(Clone, Copy, PartialEq)]
enum Edge { Top, Left, Right }

#[derive(Clone, Copy)]
struct Drag { hwnd: isize, start: (i32, i32), from: RECT, edge: Option<Edge>, work: RECT, hot: Option<(usize, usize)> }

thread_local! {
    static CARD: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static GHOST: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

struct CardView;
struct GhostView;

pub fn create() {
    if flag("SnapLayouts", true) { native(false); }
    let c = host::create(Spec::layered("MimiSnap"), Box::new(CardView));
    let g = host::create(Spec::layered("MimiSnapGhost"), Box::new(GhostView));
    CARD.with(|w| w.set(c));
    GHOST.with(|w| w.set(g));
    unsafe {
        // оба окна прозрачны для мыши: курсор занят перетаскиванием
        for h in [c, g] { SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_TRANSPARENT as isize); }
        SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, std::ptr::null_mut(), Some(on_move), 0, 0, WINEVENT_OUTOFCONTEXT);
    }
}

unsafe extern "system" fn on_move(_h: HWINEVENTHOOK, ev: u32, hwnd: HWND, obj: i32, _child: i32, _t: u32, _ms: u32) {
    if obj != OBJID_WINDOW || hwnd.is_null() { return; }
    let h = hwnd as isize;
    if ev == EVENT_SYSTEM_MOVESIZESTART { host::later(move || begin(h)); } else { host::later(move || end(h)); }
    // цикл сообщений выполнит отложенное только после сообщения: будим его
    host::redraw(CARD.with(|c| c.get()));
}

fn begin(h: isize) {
    if !flag("SnapLayouts", true) || super::with(|s| s.fullscreen) { return; }
    unsafe {
        let hw = h as HWND;
        let st = GetWindowLongPtrW(hw, GWL_STYLE) as u32;
        // только обычные окна, у которых можно менять размер
        if st & WS_THICKFRAME == 0 || st & WS_CHILD != 0 { return; }
        let mut p: POINT = std::mem::zeroed();
        GetCursorPos(&mut p);
        let mut rc: RECT = std::mem::zeroed();
        GetWindowRect(hw, &mut rc);
        DRAG.with(|d| *d.borrow_mut() = Some(Drag { hwnd: h, start: (p.x, p.y), from: rc, edge: None, work: rc, hot: None }));
    }
    host::set_timer(CARD.with(|c| c.get()), 1, 30);
}

fn work_at(p: POINT) -> RECT {
    unsafe {
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    }
}

fn card_size() -> (f32, f32) { (PAD * 2.0 + LAYOUTS.len() as f32 * (CW + GAP) - GAP + SH * 2.0, HEAD + CH + PAD + SH * 2.0) }

/// где часть раскладки на карточке (dp от левого верхнего угла окна карточки)
fn cell(l: usize, p: usize) -> (f32, f32, f32, f32) {
    let (px, py, pw, ph) = LAYOUTS[l][p];
    let (x, y) = (SH + PAD + l as f32 * (CW + GAP), SH + HEAD);
    let g = 2.0;
    (x + px * CW + g / 2.0, y + py * CH + g / 2.0, pw * CW - g, ph * CH - g)
}

/// место окна на экране с одинаковыми промежутками между соседями
fn target(work: &RECT, l: usize, p: usize, s: f32) -> RECT {
    if l == EDGE && p == 0 { return *work; }
    let (px, py, pw, ph) = if l == EDGE { LAYOUTS[0][p - 1] } else { LAYOUTS[l][p] };
    let g = 8.0 * s;
    let (w, h) = ((work.right - work.left) as f32 - g, (work.bottom - work.top) as f32 - g);
    let (x, y) = (work.left as f32 + g / 2.0 + px * w, work.top as f32 + g / 2.0 + py * h);
    RECT { left: (x + g / 2.0).round() as i32, top: (y + g / 2.0).round() as i32, right: (x + pw * w - g / 2.0).round() as i32, bottom: (y + ph * h - g / 2.0).round() as i32 }
}

fn tick() {
    let Some(mut d) = DRAG.with(|d| *d.borrow()) else { stop(); return };
    unsafe {
        // программа закрылась посреди переноса: конца события не будет, карточка осталась бы на экране навсегда
        if IsWindow(d.hwnd as HWND) == 0 { stop(); return; }
        let btn = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        // клавиатурное перемещение или потерянное событие конца
        if GetAsyncKeyState(btn as i32) >= 0 { return; }
        let mut p: POINT = std::mem::zeroed();
        GetCursorPos(&mut p);
        // изменение размера за край окна тоже приходит сюда: там размер меняется, а нам нужен перенос
        let mut rc: RECT = std::mem::zeroed();
        GetWindowRect(d.hwnd as HWND, &mut rc);
        if d.edge.is_none() && (rc.right - rc.left != d.from.right - d.from.left || rc.bottom - rc.top != d.from.bottom - d.from.top) && rc.left == d.from.left && rc.top == d.from.top { stop(); return; }
        if (p.x - d.start.0).abs() + (p.y - d.start.1).abs() < 20 { return; }
        let card = CARD.with(|c| c.get());
        let ghost = GHOST.with(|c| c.get());
        let s = host::dpi_scale(card);
        let (cw, ch) = card_size();
        let (pw, ph) = ((cw * s) as i32, (ch * s) as i32);
        let near = (6.0 * s) as i32;
        if d.edge.is_none() {
            let w = work_at(p);
            let e = if p.y <= w.top + near { Some(Edge::Top) } else if p.x <= w.left + near { Some(Edge::Left) } else if p.x >= w.right - near - 1 { Some(Edge::Right) } else { None };
            if let Some(e) = e {
                d.edge = Some(e);
                d.work = w;
                let off = (22.0 * s) as i32;
                let (x, y) = match e {
                    Edge::Top => ((p.x - pw / 2).clamp(w.left, (w.right - pw).max(w.left)), w.top + off),
                    Edge::Left => (w.left + off, (p.y - ph / 2).clamp(w.top, (w.bottom - ph).max(w.top))),
                    Edge::Right => (w.right - pw - off, (p.y - ph / 2).clamp(w.top, (w.bottom - ph).max(w.top))),
                };
                DRAG.with(|x| *x.borrow_mut() = Some(d));
                SetWindowPos(card, HWND_TOPMOST, x, y, pw, ph, SWP_NOACTIVATE);
                host::show(card, false);
            }
        } else {
            let mut cr: RECT = std::mem::zeroed();
            GetWindowRect(card, &mut cr);
            // ушли далеко от карточки — спрятать, у края появится снова
            let m = (110.0 * s) as i32;
            if p.x < cr.left - m || p.x > cr.right + m || p.y < cr.top - m || p.y > cr.bottom + m {
                d.edge = None;
                d.hot = None;
                DRAG.with(|x| *x.borrow_mut() = Some(d));
                host::hide(card);
                host::hide(ghost);
                return;
            }
            let (mx, my) = ((p.x - cr.left) as f32 / s, (p.y - cr.top) as f32 / s);
            let mut hot = None;
            for (l, parts) in LAYOUTS.iter().enumerate() {
                for i in 0..parts.len() { let (x, y, w, h) = cell(l, i); if mx >= x - 1.0 && mx < x + w + 1.0 && my >= y - 1.0 && my < y + h + 1.0 { hot = Some((l, i)); } }
            }
            // у самого края: привычные половины и весь экран (если этим уже не занимается сама Windows)
            if hot.is_none() && !windows_snaps() {
                let w = d.work;
                hot = if p.y <= w.top + near { Some((EDGE, 0)) } else if p.x <= w.left + near { Some((EDGE, 1)) } else if p.x >= w.right - near - 1 { Some((EDGE, 2)) } else { None };
            }
            if hot != d.hot {
                d.hot = hot;
                DRAG.with(|x| *x.borrow_mut() = Some(d));
                match hot {
                    Some((l, i)) => {
                        let t = target(&d.work, l, i, s);
                        // под карточкой, но поверх окон
                        SetWindowPos(ghost, card, t.left, t.top, t.right - t.left, t.bottom - t.top, SWP_NOACTIVATE);
                        host::show(ghost, false);
                    }
                    None => host::hide(ghost),
                }
                host::render(card);
            }
        }
    }
}

/// Пока раскладки включены, половины у края ставим сами: иначе рядом с нашей рамкой появлялась бы рамка Windows.
/// В реестр не пишем: без оболочки Windows ведёт себя как обычно.
pub fn native(on: bool) {
    unsafe { SystemParametersInfoW(SPI_SETDOCKMOVING, 0, on as usize as _, 0); }
}

fn windows_snaps() -> bool {
    let (mut a, mut b) = (0i32, 0i32);
    unsafe {
        SystemParametersInfoW(SPI_GETWINARRANGING, 0, &mut a as *mut i32 as _, 0);
        SystemParametersInfoW(SPI_GETDOCKMOVING, 0, &mut b as *mut i32 as _, 0);
    }
    a != 0 && b != 0
}

fn stop() {
    let card = CARD.with(|c| c.get());
    host::kill_timer(card, 1);
    host::hide(card);
    host::hide(GHOST.with(|c| c.get()));
    DRAG.with(|d| *d.borrow_mut() = None);
}

fn end(h: isize) {
    let d = DRAG.with(|d| *d.borrow());
    let Some(d) = d else { return };
    let s = host::dpi_scale(CARD.with(|c| c.get()));
    stop();
    if d.hwnd != h { return; }
    let Some((l, i)) = d.hot else { return };
    if (l, i) == (EDGE, 0) {
        unsafe { if GetWindowLongPtrW(h as HWND, GWL_STYLE) as u32 & WS_MAXIMIZEBOX != 0 { ShowWindowAsync(h as HWND, SW_MAXIMIZE); } }
        return;
    }
    place(h, target(&d.work, l, i, s));
}

/// поставить окно так, чтобы видимая часть заняла прямоугольник (у окон Windows есть невидимые поля)
fn place(h: isize, r: RECT) {
    unsafe {
        let hw = h as HWND;
        if IsZoomed(hw) != 0 {
            // без ожидания: замороженная программа не ответит, и встала бы вся оболочка. Живой хватает нескольких миллисекунд
            ShowWindowAsync(hw, SW_RESTORE);
            for _ in 0..20 { if IsZoomed(hw) == 0 { break; } std::thread::sleep(std::time::Duration::from_millis(10)); }
        }
        for _ in 0..2 {
            let (mut wr, mut vr): (RECT, RECT) = (std::mem::zeroed(), std::mem::zeroed());
            GetWindowRect(hw, &mut wr);
            if DwmGetWindowAttribute(hw, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut vr as *mut RECT as _, std::mem::size_of::<RECT>() as u32) != 0 { vr = wr; }
            let (l, t, rr, b) = (vr.left - wr.left, vr.top - wr.top, wr.right - vr.right, wr.bottom - vr.bottom);
            SetWindowPos(hw, std::ptr::null_mut(), r.left - l, r.top - t, r.right - r.left + l + rr, r.bottom - r.top + t + b, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }
}

impl View for CardView {
    fn dismiss(&mut self, _hwnd: HWND) {}
    fn frame(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        let (bg, tray) = base.dock();
        let (w, h) = (ui.w - SH * 2.0, ui.h - SH * 2.0);
        ui.c.shadow(SH, SH, w, h, 24.0, 16.0, crate::gfx::Rgba::rgb(24, 12, 8), 120);
        ui.c.rrect(SH, SH, w, h, 24.0, bg);
        ui.c.image(&crate::art::get(crate::art::Pose::Head), SH + PAD - 2.0, SH + 8.0, 28.0, 28.0, 1.0);
        ui.c.text(F::Extra, 14.5, SH + PAD + 34.0, SH + 27.5, p.ink, "Куда поставить окно?");
        let hot = DRAG.with(|d| d.borrow().as_ref().and_then(|d| d.hot));
        for (l, parts) in LAYOUTS.iter().enumerate() {
            for i in 0..parts.len() {
                let (x, y, w, h) = cell(l, i);
                ui.c.rrect(x, y, w, h, 7.0, if hot == Some((l, i)) { p.glow } else { tray });
            }
        }
    }
    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool { if id == 1 { host::later(tick); } false }
}

impl View for GhostView {
    fn dismiss(&mut self, _hwnd: HWND) {}
    fn frame(&mut self, ui: &mut Ui) {
        let g = ui.p.glow;
        ui.c.rrect(1.0, 1.0, ui.w - 2.0, ui.h - 2.0, host::WIN_R, g.a(70));
        ui.c.rrect_stroke(2.0, 2.0, ui.w - 4.0, ui.h - 4.0, host::WIN_R - 1.0, 3.0, g.a(230));
    }
}
