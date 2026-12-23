//! Плашка громкости вместо серой панели Windows: клавиши громкости меняют звук здесь же.

use crate::gfx::{Rgba, F};
use crate::host::{self, Spec, Ui, View};
use crate::widgets::{icon, Ic};
use std::cell::Cell;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const W: f32 = 312.0;
const H: f32 = 64.0;
const PAD: f32 = 20.0;

pub struct Osd { vol: f32, mute: bool, at: f64, born: f64 }

thread_local! { static WND: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

pub fn create() {
    let h = host::create(Spec::layered("MimiOsd"), Box::new(Osd { vol: 0.0, mute: false, at: 0.0, born: 0.0 }));
    unsafe { SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_TRANSPARENT as isize); }
    WND.with(|w| w.set(h));
}

/// 0 — без звука, 1 — тише, 2 — громче
pub fn volume(what: usize) {
    use crate::sys::audio;
    let Some((v, m)) = audio::get() else { return };
    let (v, m) = match what {
        0 => { audio::set_mute(!m); (v, !m) }
        d => {
            let n = ((v * 50.0).round() + if d == 2 { 1.0 } else { -1.0 }).clamp(0.0, 50.0) / 50.0;
            audio::set(n);
            if m && d == 2 { audio::set_mute(false); }
            (n, m && d != 2)
        }
    };
    let h = WND.with(|w| w.get());
    let new = host::with_view(h, |o| {
        let o = unsafe { &mut *(o as *mut dyn View as *mut Osd) };
        let t = host::now();
        let fresh = t - o.at > 1.7;
        if fresh { o.born = t; }
        o.vol = v;
        o.mute = m;
        o.at = t;
        fresh
    }).unwrap_or(false);
    if new {
        let s = host::dpi_scale(h);
        let m = crate::util::primary_monitor();
        let (w, hh) = (((W + PAD * 2.0) * s) as i32, ((H + PAD * 2.0) * s) as i32);
        let up = super::dock::height() + (26.0 * s) as i32;
        unsafe { SetWindowPos(h, HWND_TOPMOST, m.left + (m.right - m.left - w) / 2, m.bottom - up - hh, w, hh, SWP_NOACTIVATE); }
        host::show(h, false);
    }
    host::set_timer(h, 1, 1520);
    host::redraw(h);
    host::later(|| { super::refresh_status(); host::redraw(super::with(|s| s.dock)); });
}

impl View for Osd {
    fn dismiss(&mut self, _hwnd: HWND) {}
    fn frame(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        let (bg, tray) = base.dock();
        let (x, y) = (PAD, PAD);
        ui.c.shadow(x, y, W, H, 26.0, 16.0, Rgba::rgb(20, 10, 8), 120);
        ui.c.rrect(x, y, W, H, 26.0, bg);
        let v = if self.mute { 0.0 } else { self.vol };
        let k = ui.anim(1, v, 0.05);
        icon(ui.c, if self.mute || self.vol < 0.005 { Ic::Mute } else { Ic::Speaker(if self.vol > 0.6 { 3 } else if self.vol > 0.25 { 2 } else { 1 }) }, x + 20.0, y + 21.0, 22.0, p.ink);
        // широкая дорожка: видно издалека
        let (bx, bw) = (x + 56.0, W - 56.0 - 66.0);
        ui.c.rrect(bx, y + 23.0, bw, 18.0, 9.0, tray);
        if k > 0.004 { ui.c.rrect(bx, y + 23.0, (bw * k).max(18.0), 18.0, 9.0, p.accent); }
        ui.c.text_right(F::Extra, 17.0, x + W - 20.0, y + 38.0, p.ink, &if self.mute { "нет".to_string() } else { format!("{:.0}", self.vol * 100.0) });
        let t = ((ui.now - self.born) / 0.16) as f32;
        let out = ((ui.now - self.at - 1.5) / 0.18) as f32;
        let a = if out > 0.0 { 1.0 - out } else { host::ease_out(t) }.clamp(0.0, 1.0);
        if a < 1.0 { ui.c.fade_shift(a.max(0.004), (1.0 - a) * 12.0); }
        if t < 1.0 || (out > 0.0 && out < 1.0) { ui.animate(); }
        if out >= 1.0 { let h = ui.hwnd; host::later(move || host::hide(h)); }
    }
    fn timer(&mut self, hwnd: HWND, id: usize) -> bool { if id == 1 { host::kill_timer(hwnd, 1); return true; } false }
}
