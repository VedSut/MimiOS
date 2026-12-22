//! Игровая панель, Win+G: нагрузка, громкость, музыка и снимок экрана поверх игры.
//! Закреплённая сворачивается в строку в углу экрана и не ловит мышь.

use super::with;
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::sys::{audio, net, procs};
use crate::util::*;
use crate::widgets::*;
use std::cell::Cell;
use std::collections::VecDeque;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const W: f32 = 620.0;
const H: f32 = 268.0;
const SH: f32 = 18.0;
const MINI_W: f32 = 348.0;
const MINI_H: f32 = 40.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State { Off, Full, Mini }

struct Bar { state: State, cpu: procs::CpuTotal, cpu_now: f32, mem: (u64, u64), net: (f64, f64), prev: Option<(u64, u64, f64)>, hist: [VecDeque<f32>; 3], vol: f32, muted: bool, back: isize }

thread_local! { static WIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

fn win() -> HWND { WIN.with(|w| w.get()) }

fn with_b<R>(f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    let h = win();
    if h.is_null() { return None; }
    host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Bar) }))
}

/// Win+G: открыть, а если закреплена — раскрыть обратно, раскрытую — убрать
pub fn toggle() {
    if !flag("GamePanel", true) { return; }
    if win().is_null() {
        let mut sp = Spec::layered("MimiGame");
        sp.noactivate = false;
        let b = Bar { state: State::Off, cpu: procs::CpuTotal::new(), cpu_now: 0.0, mem: (0, 1), net: (0.0, 0.0), prev: None, hist: Default::default(), vol: 0.5, muted: false, back: 0 };
        let h = host::create(sp, Box::new(b));
        WIN.with(|w| w.set(h));
    }
    match with_b(|b| b.state) { Some(State::Full) => close(), _ => open() }
}

fn monitor_of_fg() -> RECT {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY), &mut mi);
        mi.rcMonitor
    }
}

fn click_through(on: bool) {
    unsafe {
        let h = win();
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let bits = (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
        SetWindowLongPtrW(h, GWL_EXSTYLE, if on { ex | bits } else { ex & !bits });
    }
}

fn open() {
    let h = win();
    let m = monitor_of_fg();
    let fg = unsafe { GetForegroundWindow() } as isize;
    with_b(|b| { b.state = State::Full; b.back = fg; b.sample(); if let Some((v, mu)) = audio::get() { b.vol = v; b.muted = mu; } });
    click_through(false);
    let s = host::dpi_scale(h);
    let (w, hh) = ((W * s) as i32, (H * s) as i32);
    unsafe { SetWindowPos(h, HWND_TOPMOST, m.left + (m.right - m.left - w) / 2, m.top + (12.0 * s) as i32, w, hh, SWP_NOACTIVATE); }
    host::set_timer(h, 1, 1000);
    // панель берёт фокус, чтобы игра отпустила мышь
    host::show(h, true);
}

fn close() {
    let h = win();
    let back = with_b(|b| { b.state = State::Off; b.prev = None; b.back }).unwrap_or(0);
    host::kill_timer(h, 1);
    host::hide(h);
    if back != 0 { unsafe { SetForegroundWindow(back as HWND); } }
}

fn pin() {
    let h = win();
    let back = with_b(|b| { b.state = State::Mini; b.back }).unwrap_or(0);
    let m = monitor_of_fg();
    let s = host::dpi_scale(h);
    host::hide(h);
    click_through(true);
    unsafe { SetWindowPos(h, HWND_TOPMOST, m.left + (12.0 * s) as i32, m.top + (12.0 * s) as i32, (MINI_W * s) as i32, (MINI_H * s) as i32, SWP_NOACTIVATE); }
    host::show(h, false);
    if back != 0 { unsafe { SetForegroundWindow(back as HWND); } }
}

fn shot() {
    let h = win();
    let was = with_b(|b| b.state).unwrap_or(State::Off);
    if was != State::Mini { close(); } else { host::hide(h); }
    // дать экрану перерисоваться без панели
    host::set_timer(with(|s| s.dock), 8, 180);
}

/// вызывает таймер дока: снять экран, когда панель уже исчезла
pub fn shot_now() { super::snip::full_now(); }

impl Bar {
    fn sample(&mut self) {
        self.cpu_now = self.cpu.sample();
        self.mem = procs::memory();
        let (rx, tx) = net::counters();
        let t = host::now();
        if let Some((a, b, pt)) = self.prev { let dt = (t - pt).max(0.3); self.net = (rx.saturating_sub(a) as f64 / dt, tx.saturating_sub(b) as f64 / dt); }
        self.prev = Some((rx, tx, t));
        let v = [self.cpu_now, self.mem.0 as f32 / self.mem.1.max(1) as f32 * 100.0, (self.net.0 + self.net.1) as f32];
        for (h, v) in self.hist.iter_mut().zip(v) { h.push_back(v); while h.len() > 40 { h.pop_front(); } }
    }
}

impl View for Bar {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(close); }

    fn frame(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        ui.p = p;
        let (bg, tray) = base.dock();
        let gb = |b: u64| format!("{:.1}", b as f64 / 1073741824.0).replace('.', ",");
        let mem_pc = self.mem.0 as f32 / self.mem.1.max(1) as f32 * 100.0;
        if self.state == State::Mini {
            ui.c.rrect(0.0, 0.0, ui.w, ui.h, 14.0, Rgba(bg.0, bg.1, bg.2, 215));
            let mut x = 16.0;
            for (k, v, w) in [("ЦП", format!("{:.0}%", self.cpu_now), 86.0), ("Память", format!("{mem_pc:.0}%"), 116.0), ("Сеть", crate::monitor::fmt_speed(self.net.0 + self.net.1), 130.0)] {
                ui.c.text(F::Semi, 13.5, x, 25.0, p.muted, k);
                let kw = ui.c.text_width(F::Semi, 13.5, k);
                ui.c.text(F::Extra, 14.0, x + kw + 7.0, 25.0, p.ink, &v);
                x += w;
            }
            return;
        }
        let (w, h) = (ui.w - SH * 2.0, ui.h - SH * 2.0);
        ui.c.shadow(SH, SH, w, h, 26.0, 16.0, Rgba::rgb(24, 12, 8), 130);
        ui.c.rrect(SH, SH, w, h, 26.0, bg);
        let (x, y) = (SH + 18.0, SH + 16.0);
        ui.c.image(&crate::art::get(crate::art::Pose::Head), x, y - 2.0, 34.0, 34.0, 1.0);
        ui.c.text(F::Extra, 17.0, x + 44.0, y + 21.0, p.ink, "Игровая панель");
        let mut bx = SH + w - 18.0;
        for (t, i) in [("Закрыть", 2), ("Закрепить", 1), ("Снимок экрана", 0)] {
            let bw = ui.c.text_width(F::Bold, 13.5, t) + 28.0;
            bx -= bw;
            if button(ui, bx, y - 2.0, bw, 36.0, t, if i == 0 { Btn::Primary } else { Btn::Soft }) { host::later(match i { 0 => shot, 1 => pin, _ => close }); }
            bx -= 8.0;
        }
        // три плитки
        let gap = 10.0;
        let tw = (w - 36.0 - gap * 2.0) / 3.0;
        let (ty, th) = (y + 48.0, 96.0);
        let sp = crate::monitor::fmt_speed(self.net.0 + self.net.1);
        let (sv, su) = sp.split_once(' ').unwrap_or((&sp, ""));
        let tiles = [("Процессор", format!("{:.0}", self.cpu_now), "%".to_string(), 100.0, p.glow), ("Память", gb(self.mem.0), format!("ГБ из {:.0}", self.mem.1 as f64 / 1073741824.0), 100.0, Rgba::rgb(222, 178, 152)), ("Сеть", sv.to_string(), su.to_string(), self.hist[2].iter().cloned().fold(65536.0, f32::max) * 1.15, Rgba::rgb(232, 184, 100))];
        for (i, (n, v, u, mx, col)) in tiles.iter().enumerate() {
            let tx = x + i as f32 * (tw + gap);
            ui.c.rrect(tx, ty, tw, th, 18.0, tray);
            let s: Vec<f32> = self.hist[i].iter().cloned().collect();
            if s.len() > 1 {
                let gh = 34.0;
                let pts: Vec<(f32, f32)> = s.iter().enumerate().map(|(k, v)| (tx + tw - (s.len() - 1 - k) as f32 * tw / 39.0, ty + th - 2.0 - (v / mx).clamp(0.0, 1.0) * (gh - 4.0))).collect();
                ui.c.push_clip(tx, ty + th - gh - 2.0, tw, gh + 2.0);
                ui.c.area(&pts, ty + th, tray.mix(*col, 0.22));
                ui.c.polyline(&pts, 2.0, *col);
                ui.c.pop_clip();
                ui.c.corners(tx, ty, tw, th, 18.0, Rgba(bg.0, bg.1, bg.2, 255));
            }
            ui.c.text(F::Semi, 13.0, tx + 16.0, ty + 24.0, p.muted, n);
            ui.c.text(F::Extra, 26.0, tx + 15.0, ty + 52.0, p.ink, v);
            let vw = ui.c.text_width(F::Extra, 26.0, v);
            ui.c.text(F::Bold, 13.5, tx + 21.0 + vw, ty + 52.0, p.muted, u);
        }
        // громкость и музыка
        let ry = ty + th + 14.0;
        let media = with(|s| s.media.clone());
        let vw = if media.is_some() { 190.0 } else { w - 36.0 - 100.0 };
        let ic = if self.muted || self.vol < 0.01 { Ic::Mute } else { Ic::Speaker(if self.vol < 0.34 { 0 } else if self.vol < 0.67 { 1 } else { 2 }) };
        if icon_button(ui, x - 4.0, ry, 36.0, ic, p.ink) { self.muted = !self.muted; audio::set_mute(self.muted); }
        if slider(ui, 0x6A3E, x + 44.0, ry + 6.0, vw, &mut self.vol) { audio::set(self.vol); self.muted = false; }
        ui.c.text(F::Bold, 13.5, x + 58.0 + vw, ry + 23.0, p.ink, &format!("{:.0}%", self.vol * 100.0));
        if let Some(m) = media {
            use super::media::{send, Cmd};
            let mx = SH + w - 18.0 - 108.0;
            for (i, (ic, c)) in [(Ic::PrevTrack, Cmd::Prev), (if m.playing { Ic::Pause } else { Ic::Play }, Cmd::Toggle), (Ic::NextTrack, Cmd::Next)].into_iter().enumerate() {
                if icon_button(ui, mx + i as f32 * 36.0, ry, 36.0, ic, p.ink) { send(c); }
            }
            let tx = x + 112.0 + vw;
            ui.c.text_fit(F::Bold, 13.5, tx, ry + 23.0, mx - tx - 10.0, p.ink, &m.title);
        }
        if ui.hover(SH, SH, w, 40.0) { ui.cursor(Cursor::Arrow); }
        if ui.key(VK_ESCAPE) { host::later(close); }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id != 1 { return false; }
        self.sample();
        if let Some((v, m)) = audio::get() { self.vol = v; self.muted = m; }
        true
    }

    fn message(&mut self, _hwnd: HWND, _msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> { None }
}
