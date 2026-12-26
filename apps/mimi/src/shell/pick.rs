//! Пипетка: Win+Shift+C. Экран замирает, у курсора лупа и код цвета; щелчок копирует код.

use super::snip::{capture, compose, monitors};
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use std::cell::Cell;
use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// точек экрана в лупе по стороне (нечётное: у середины есть своя точка)
const N: i32 = 11;
/// поле карточки вокруг лупы и подпись под ней
const EDGE: f32 = 8.0;
const FOOT: f32 = 38.0;
/// поле под тень
const HALO: f32 = 20.0;

pub struct Pick {
    shot: Option<Pixmap>,
    /// начало виртуального экрана
    origin: (i32, i32),
    monitors: Vec<RECT>,
    /// выбранная точка на снимке
    at: (i32, i32),
    /// где мышь была в прошлом кадре: точку меняет только её движение
    mouse: Option<(f32, f32)>,
    /// место лупы с прошлого кадра, в пикселях; None — рисовать всё
    was: Option<(i32, i32, i32, i32)>,
    shown_at: f64,
}

thread_local! { static WIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

fn blank() -> Pick { Pick { shot: None, origin: (0, 0), monitors: Vec::new(), at: (0, 0), mouse: None, was: None, shown_at: 0.0 } }

pub fn create() {
    let mut sp = Spec::layered("MimiPick");
    sp.noactivate = false;
    let h = host::create(sp, Box::new(blank()));
    WIN.with(|w| w.set(h));
}

fn with_p<R>(f: impl FnOnce(&mut Pick) -> R) -> Option<R> {
    let h = WIN.with(|w| w.get());
    if h.is_null() { return None; }
    host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Pick) }))
}

pub fn start() {
    let h = WIN.with(|w| w.get());
    if h.is_null() || host::visible(h) { return; }
    super::start::hide();
    super::popup::close();
    // пусть меню и подсказки успеют исчезнуть
    std::thread::sleep(std::time::Duration::from_millis(60));
    let Some((shot, origin)) = capture() else { return };
    let (w, hh) = (shot.width() as i32, shot.height() as i32);
    let mut c = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut c); }
    let at = ((c.x - origin.0).clamp(0, w - 1), (c.y - origin.1).clamp(0, hh - 1));
    with_p(|p| *p = Pick { shot: Some(shot), origin, monitors: monitors(), at, shown_at: host::now(), ..blank() });
    unsafe { SetWindowPos(h, HWND_TOPMOST, origin.0, origin.1, w, hh, SWP_NOACTIVATE); }
    host::show(h, true);
    super::force_foreground(h);
    host::render(h);
}

fn close() {
    host::hide(WIN.with(|w| w.get()));
    with_p(|p| p.shot = None);
}

fn color(pm: &Pixmap, x: i32, y: i32) -> Option<[u8; 3]> {
    if x < 0 || y < 0 || x >= pm.width() as i32 || y >= pm.height() as i32 { return None; }
    let i = (y as usize * pm.width() as usize + x as usize) * 4;
    pm.data().get(i..i + 3).map(|c| [c[0], c[1], c[2]])
}

fn code(c: [u8; 3]) -> String { format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]) }

/// цвет из кода «#RRGGBB»
pub fn parse(s: &str) -> Option<Rgba> {
    let v = u32::from_str_radix(s.strip_prefix('#').filter(|h| h.len() == 6)?, 16).ok()?;
    Some(Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// скопировать код и показать его вместе с образцом
pub fn copy(code: &str) {
    if set_clipboard(code) { super::notify::here(&format!("Цвет {code}"), "Код скопирован.", &format!("color:{code}"), None); }
    else { super::notify::here("Цвет не скопировался", "Буфер обмена занят другой программой. Попробуйте ещё раз.", "", None); }
}

/// Угол карточки размера w × h у точки at: справа снизу, а у края монитора m — с другой стороны
fn spot(at: (i32, i32), w: i32, h: i32, gap: i32, m: (i32, i32, i32, i32)) -> (i32, i32) {
    let side = |a: i32, size: i32, lo: i32, hi: i32| if a + gap + size <= hi { a + gap } else { (a - gap - size).max(lo) };
    (side(at.0, w, m.0, m.2), side(at.1, h, m.1, m.3))
}

impl View for Pick {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(close); }

    fn keeps(&self) -> bool { true }

    fn frame(&mut self, ui: &mut Ui) {
        let (p, s) = (ui.p, ui.c.s);
        let Some(shot) = &self.shot else { return };
        let (cw, ch) = (shot.width() as i32, shot.height() as i32);
        if ui.c.pm.width() as i32 != cw || ui.c.pm.height() as i32 != ch { return; }
        let m = (ui.inp.mx, ui.inp.my);
        if ui.inp.inside && self.mouse.is_some_and(|o| o != m) { self.at = (((m.0 * s).round() as i32).clamp(0, cw - 1), ((m.1 * s).round() as i32).clamp(0, ch - 1)); }
        self.mouse = Some(m);
        for (vk, dx, dy) in [(VK_LEFT, -1, 0), (VK_RIGHT, 1, 0), (VK_UP, 0, -1), (VK_DOWN, 0, 1)] {
            while ui.key(vk) {
                self.at = ((self.at.0 + dx).clamp(0, cw - 1), (self.at.1 + dy).clamp(0, ch - 1));
                // курсор едет следом, чтобы мышь продолжила с этого же места
                let (x, y) = (self.at.0 + self.origin.0, self.at.1 + self.origin.1);
                host::later(move || unsafe { SetCursorPos(x, y); });
            }
        }
        let at = self.at;
        let c = color(shot, at.0, at.1).unwrap_or_default();

        // лупа целым числом пикселей на точку: клетки ровные
        let cell = (12.0 * s).round() as i32;
        let side = N * cell;
        let (edge, foot, halo) = ((EDGE * s).round() as i32, (FOOT * s).round() as i32, (HALO * s).round() as i32);
        let (w, h) = (side + edge * 2, side + edge + foot);
        let mon = self.monitors.iter().map(|r| (r.left - self.origin.0, r.top - self.origin.1, r.right - self.origin.0, r.bottom - self.origin.1))
            .find(|r| at.0 >= r.0 && at.0 < r.2 && at.1 >= r.1 && at.1 < r.3).unwrap_or((0, 0, cw, ch));
        let (x, y) = spot(at, w, h, (22.0 * s) as i32, mon);
        let now = (x - halo, y - halo, x + w + halo, y + h + halo);

        // вернуть экран под прошлой лупой и нарисовать новую
        let whole = self.was.is_none() || ui.out.fresh;
        let parts = if whole { vec![(0, 0, cw, ch)] } else { self.was.into_iter().chain([now]).collect() };
        for r in &parts { compose(ui.c.pm.data_mut(), shot.data(), shot.data(), cw, ch, *r, None); }
        ui.out.dirty = (!whole).then(|| parts.iter().map(|r| RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 }).collect());
        self.was = Some(now);

        let dp = |v: i32| v as f32 / s;
        let (dx, dy, dw, dh) = (dp(x), dp(y), dp(w), dp(h));
        ui.c.shadow(dx, dy, dw, dh, 18.0, 16.0, Rgba::rgb(0, 0, 0), 110);
        ui.c.rrect(dx, dy, dw, dh, 18.0, p.card);
        let (lx, ly) = (x + edge, y + edge);
        let out = ui.c.pm.data_mut();
        for py in ly.max(0)..(ly + side).min(ch) {
            for px in lx.max(0)..(lx + side).min(cw) {
                // за краем экрана точек нет: остаётся карточка
                let Some(c) = color(shot, at.0 + (px - lx) / cell - N / 2, at.1 + (py - ly) / cell - N / 2) else { continue };
                let i = ((py * cw + px) * 4) as usize;
                out[i..i + 3].copy_from_slice(&c);
            }
        }
        ui.c.corners(dp(lx), dp(ly), dp(side), dp(side), 11.0, p.card);
        // середина: светлая рамка в тёмной видна на любом цвете
        let (mx, my, k) = (dp(lx + N / 2 * cell), dp(ly + N / 2 * cell), dp(cell));
        ui.c.rrect_stroke(mx - 2.0, my - 2.0, k + 4.0, k + 4.0, 4.0, 1.5, Rgba::rgb(20, 16, 30));
        ui.c.rrect_stroke(mx - 0.75, my - 0.75, k + 1.5, k + 1.5, 3.0, 1.5, Rgba::rgb(255, 255, 255));
        let by = dp(y + h - foot / 2);
        ui.c.circle(dx + 22.0, by, 9.5, p.line);
        ui.c.circle(dx + 22.0, by, 8.5, Rgba::rgb(c[0], c[1], c[2]));
        ui.c.text(F::Extra, 16.0, dx + 40.0, by + 5.8, p.ink, &code(c));

        ui.cursor(Cursor::Cross);
        if ui.inp.released { host::later(move || { close(); copy(&code(c)); }); }
        if ui.inp.rreleased || ui.key(VK_ESCAPE) { host::later(close); }
        if ui.key(VK_RETURN) { host::later(move || { close(); copy(&code(c)); }); }
    }

    fn activated(&mut self, _hwnd: HWND, active: bool) {
        if !active && host::now() - self.shown_at > 0.5 { host::later(close); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        assert_eq!(code([255, 0, 171]), "#FF00AB");
        assert_eq!(parse("#FF00AB"), Some(Rgba::rgb(255, 0, 171)));
        for s in ["", "#", "FF00AB", "#FF00A", "#я00A", "#GG0000"] { assert_eq!(parse(s), None, "{s}"); }
    }

    #[test]
    fn stays_on_its_monitor() {
        let m = (1920, 0, 3840, 1080);
        assert_eq!(spot((2000, 100), 200, 220, 20, m), (2020, 120));
        assert_eq!(spot((3839, 1079), 200, 220, 20, m), (3619, 839));
        // правый край левого монитора: на соседний не вылезает
        assert_eq!(spot((1919, 0), 200, 220, 20, (0, 0, 1920, 1080)).0, 1699);
    }

    fn sample() -> Pick {
        let mut pm = Pixmap::new(1000, 720).unwrap();
        for (i, px) in pm.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % 1000, i / 1000);
            px.copy_from_slice(&if (x / 3 + y / 3) % 2 == 0 { [(x / 4) as u8, (y / 3) as u8, 150, 255] } else { [240, (x / 5) as u8, (y / 4) as u8, 255] });
        }
        Pick { shot: Some(pm), monitors: vec![RECT { left: 0, top: 0, right: 1000, bottom: 720 }], ..blank() }
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for (dark, th) in [(false, "light"), (true, "dark")] {
            host::set_dark(dark);
            for (name, at) in [("mid", (300, 200)), ("corner", (998, 719))] {
                let mut p = sample();
                p.at = at;
                host::snapshot(&mut p, 500.0, 360.0, 2.0, &format!("{dir}/pick_{name}_{th}.png"), true, None);
            }
        }
    }
}
