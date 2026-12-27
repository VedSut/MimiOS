//! Игровая панель, Win+G: FPS и нагрузка, громкость, музыка, последние видео, запись экрана, откаты и показатели поверх игры.

use super::{clips, focus, stats, with};
use crate::replay;
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::sys::{audio, net};
use crate::util::*;
use crate::widgets::*;
use std::cell::Cell;
use std::collections::VecDeque;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// вместе с тенью и при масштабе 150 % помещается на 1920×1080
const W: f32 = 920.0;
const H: f32 = 647.0;
const SH: f32 = 18.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State { Off, Full }

struct Bar { state: State, m: stats::Meter, net: (f64, f64), prev: Option<(u64, u64, f64)>, hist: [VecDeque<f32>; 5], vol: f32, muted: bool, back: isize, rec: replay::State, film: Option<u32>, focus: focus::View, shelf: clips::Shelf }

thread_local! { static WIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

fn win() -> HWND { WIN.with(|w| w.get()) }

fn with_b<R>(f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    let h = win();
    if h.is_null() { return None; }
    host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Bar) }))
}

/// Win+G: открыть или убрать
pub fn toggle() {
    if !flag("GamePanel", true) { return; }
    if win().is_null() {
        let mut sp = Spec::layered("MimiGame");
        sp.noactivate = false;
        let b = Bar { state: State::Off, m: stats::Meter::new(), net: (0.0, 0.0), prev: None, hist: Default::default(), vol: 0.5, muted: false, back: 0, rec: replay::State::Off, film: None, focus: Default::default(), shelf: Default::default() };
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

fn open() {
    let h = win();
    let m = monitor_of_fg();
    let fg = unsafe { GetForegroundWindow() } as isize;
    stats::game();
    with_b(|b| { b.state = State::Full; b.back = fg; b.sample(); b.rec = replay::state(); b.film = replay::recording(); b.shelf.page = 0; b.shelf.refresh(h); b.focus = focus::view(); if let Some((v, mu)) = audio::get() { b.vol = v; b.muted = mu; } });
    stats::panel_open(true);
    let s = host::dpi_scale(h);
    let (w, hh) = ((W * s) as i32, (H * s) as i32);
    unsafe { SetWindowPos(h, HWND_TOPMOST, m.left + (m.right - m.left - w) / 2, m.top + (12.0 * s) as i32, w, hh, SWP_NOACTIVATE); }
    host::set_timer(h, 2, 1000);
    // панель берёт фокус, чтобы игра отпустила мышь
    host::show(h, true);
}

fn close() {
    let h = win();
    let back = with_b(|b| { b.state = State::Off; b.prev = None; b.shelf.back(); b.back }).unwrap_or(0);
    host::kill_timer(h, 2);
    host::hide(h);
    stats::panel_open(false);
    if back != 0 { unsafe { SetForegroundWindow(back as HWND); } }
}

fn settings() { close(); spawn_mimi(&["--settings", "games"]); }

/// Win+Alt+G: сохранить последние минуты
pub fn save_replay() {
    let Some((h, _)) = stats::game() else { return };
    if !flag("Replay", false) { stats::flash("Откаты выключены", "Включить их можно здесь: Win+G", false); return; }
    if !replay::save(h) { replay::sync(); stats::flash("Запись ещё не началась", "Попробуй через пару секунд", false); }
}

/// Win+Alt+R: начать или закончить запись экрана
pub fn record() { replay::record(stats::game().map_or(0, |g| g.0)); }

/// в папке появилось новое видео
fn fresh() {
    let h = win();
    with_b(|b| if b.state == State::Full { b.shelf.refresh(h); });
}

/// ответ процесса записи: saved:путь, failed:почему, broken:, запись экрана — rec-on:, rec-saved:путь, rec-cut:почему|путь, rec-failed:почему
pub fn replay_said(s: &str) {
    let (k, v) = s.split_once(':').unwrap_or((s, ""));
    let name = |v: &str| std::path::Path::new(v).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if k.starts_with("rec-") {
        stats::recording(k == "rec-on");
        // пока запись шла, настройки откатов могли поменяться
        if k != "rec-on" { replay::sync(); }
    }
    match k {
        "saved" | "rec-saved" => {
            let t = if k == "saved" { "Откат сохранён" } else { "Запись сохранена" };
            crate::sys::diary::mark("clip");
            stats::flash(t, &name(v), true);
            super::notify::here(t, &name(v), &format!("clip:{v}"), None);
            fresh();
        }
        "rec-on" => stats::flash("Запись началась", "Закончить: Win+Alt+R", true),
        "rec-cut" => {
            let (why, path) = v.split_once('|').unwrap_or((v, ""));
            stats::flash("Запись остановилась и сохранена", why, false);
            super::notify::here("Запись остановилась и сохранена", &format!("{why} {}", name(path)), &format!("clip:{path}"), None);
            fresh();
        }
        "rec-failed" => stats::flash("Запись не получилась", v, false),
        "kept" => stats::flash("Видео не удалилось", "Его держит открытым другая программа", false),
        "failed" => stats::flash("Откат не сохранился", v, false),
        "broken" => super::notify::push("Откаты не записываются", "Видеокарта не смогла начать запись. Проверь, стоит ли её драйвер.", "settings:drivers", None),
        _ => {}
    }
}

fn shot() {
    close();
    // дать экрану перерисоваться без панели
    host::set_timer(with(|s| s.dock), 8, 180);
}

/// вызывает таймер дока: снять экран, когда панель уже исчезла
pub fn shot_now() { super::snip::full_now(); }

impl Bar {
    /// «Только игра»: включить на этот раз
    fn focus_tile(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, bg: Rgba) {
        let p = ui.p;
        let f = &self.focus;
        ui.c.rrect(x, y, w, h, 18.0, bg);
        ui.c.text(F::Bold, 14.5, x + 18.0, y + 31.0, p.ink, "Закрывать во время игры");
        use focus::profile::Level;
        const LEVELS: [Level; 3] = [Level::Off, Level::Soft, Level::Hard];
        let names = ["Ничего", "По списку", "Всё"];
        let sw = names.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        let empty = f.names.is_empty() && f.level == Level::Soft;
        let list = f.names.join(", ");
        let sub = match (f.level, f.playing) {
            _ if empty => "Список пуст: выбери программы".to_string(),
            (Level::Soft | Level::Hard, true) => format!("Закрыто: {}, приглушено: {}. После игры всё вернётся", f.closed, f.muted),
            (Level::Hard, _) => "Всё, кроме исключений, когда начнётся игра".into(),
            (Level::Soft, _) => format!("Когда начнётся игра: {list}"),
            // выключили посреди игры
            _ if f.closed > 0 => "Закрытые программы вернутся после игры".into(),
            _ => "Программы остаются открытыми".into(),
        };
        let right = sw + if empty { 126.0 } else { 18.0 };
        ui.c.text_fit(F::Semi, 12.5, x + 18.0, y + 51.0, w - right - 34.0, p.muted, &sub);
        if empty && button(ui, x + w - sw - 126.0, y + 18.0, 100.0, 36.0, "Выбрать", Btn::Primary) { host::later(settings); }
        if let Some(i) = segmented(ui, x + w - sw - 18.0, y + 18.0, &names, LEVELS.iter().position(|l| *l == f.level).unwrap_or(0)) { self.focus.level = LEVELS[i]; focus::set_once(LEVELS[i]); }
    }

    fn sample(&mut self) {
        self.m.sample();
        let (rx, tx) = net::counters();
        let t = host::now();
        if let Some((a, b, pt)) = self.prev { let dt = (t - pt).max(0.3); self.net = (rx.saturating_sub(a) as f64 / dt, tx.saturating_sub(b) as f64 / dt); }
        self.prev = Some((rx, tx, t));
        let n = self.m.now;
        let v = [n.fps.map_or(0.0, |f| f.fps), n.gpu.load.unwrap_or(0.0), n.cpu, n.mem.0 as f32 / n.mem.1.max(1) as f32 * 100.0, (self.net.0 + self.net.1) as f32];
        for (h, v) in self.hist.iter_mut().zip(v) { h.push_back(v); while h.len() > 40 { h.pop_front(); } }
    }
}

impl View for Bar {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(close); }

    fn frame(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let (bg, tray) = base.dock();
        // красный светлой темы рассчитан на белый текст, а на какао он тёмный
        let p = crate::gfx::Pal { danger: Rgba::rgb(240, 138, 128), bg: bg.a(255), ..base.on_cocoa() };
        ui.p = p;
        let n = self.m.now;
        let (w, h) = (ui.w - SH * 2.0, ui.h - SH * 2.0);
        ui.c.shadow(SH, SH, w, h, 26.0, 16.0, Rgba::rgb(24, 12, 8), 130);
        ui.c.rrect(SH, SH, w, h, 26.0, bg);
        let (x, y) = (SH + 18.0, SH + 16.0);
        if self.shelf.viewing() {
            if self.shelf.viewer(ui, x, y, w - 36.0, h - 34.0, tray) { host::later(close); }
            return;
        }
        ui.c.image(&crate::art::get(crate::art::Pose::Head), x, y - 2.0, 34.0, 34.0, 1.0);
        ui.c.text(F::Extra, 17.0, x + 44.0, y + 21.0, p.ink, "Игровая панель");
        let mut bx = SH + w - 18.0;
        for (t, i) in [("Закрыть", 2), ("Настроить", 1), ("Снимок экрана", 0)] {
            let bw = ui.c.text_width(F::Bold, 13.5, t) + 28.0;
            bx -= bw;
            if button(ui, bx, y - 2.0, bw, 36.0, t, if i == 0 { Btn::Primary } else { Btn::Soft }) { host::later(match i { 0 => shot, 1 => settings, _ => close }); }
            bx -= 8.0;
        }
        let gap = 10.0;
        let tw = (w - 36.0 - gap * 4.0) / 5.0;
        let (ty, th) = (y + 48.0, 112.0);
        let sp = crate::monitor::fmt_speed(self.net.0 + self.net.1);
        let (sv, su) = sp.split_once(' ').unwrap_or((&sp, ""));
        let peak = |h: &VecDeque<f32>, least: f32| h.iter().cloned().fold(least, f32::max) * 1.15;
        let g = n.gpu;
        let gsub = [g.temp.map(|t| format!("{t}°")), g.watts.map(|t| format!("{t:.0} Вт")), g.used.map(|t| format!("{} ГБ", stats::gb(t)))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let blue = Rgba::rgb(170, 190, 250);
        let tiles = [
            ("FPS", n.fps.map_or("—".into(), |f| format!("{:.0}", f.fps)), String::new(), n.fps.map_or("Игра не открыта".into(), |f| format!("1 % низких: {:.0}", f.low)), peak(&self.hist[0], 60.0), p.glow),
            ("Видеокарта", g.load.map_or("—".into(), |v| format!("{v:.0}")), "%".to_string(), gsub, 100.0, p.warn),
            ("Процессор", format!("{:.0}", n.cpu), "%".to_string(), String::new(), 100.0, p.glow),
            ("Память", stats::gb(n.mem.0), "ГБ".to_string(), format!("из {:.0} ГБ", n.mem.1 as f64 / 1073741824.0), 100.0, Rgba::rgb(222, 178, 140)),
            ("Сеть", sv.to_string(), su.to_string(), String::new(), peak(&self.hist[4], 100_000.0), blue),
        ];
        for (i, (n, v, u, sub, mx, col)) in tiles.iter().enumerate() {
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
            ui.c.text_fit(F::Semi, 12.5, tx + 16.0, ty + 71.0, tw - 24.0, p.muted, sub);
        }
        // громкость и музыка
        let ry = ty + th + 14.0;
        let media = super::try_with(|s| s.media.clone()).flatten();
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
        self.shelf.row(ui, x, ry + 47.0, w - 36.0, 192.0, tray);
        // запись, откаты и показатели поверх игры
        let (cy, ch) = (ry + 249.0, 72.0);
        let (fw, lw) = (270.0, 200.0);
        ui.c.rrect(x, cy, fw, ch, 18.0, tray);
        ui.c.text(F::Bold, 14.5, x + 18.0, cy + 31.0, p.ink, "Запись экрана");
        ui.c.text(F::Semi, 12.5, x + 18.0, cy + 51.0, p.muted, &self.film.map_or("Win+Alt+R".into(), |s| format!("Идёт {}", crate::clipcut::clock(s as f64))));
        if button(ui, x + fw - 122.0, cy + 18.0, 108.0, 36.0, if self.film.is_some() { "Закончить" } else { "Начать" }, if self.film.is_some() { Btn::Danger } else { Btn::Primary }) { host::later(|| { close(); record(); }); }
        let lx = x + w - 36.0 - lw;
        ui.c.rrect(lx, cy, lw, ch, 18.0, tray);
        ui.c.text(F::Bold, 14.5, lx + 18.0, cy + 31.0, p.ink, "Показатели");
        ui.c.text(F::Semi, 12.5, lx + 18.0, cy + 51.0, p.muted, "Win+Alt+F");
        if crate::widgets::toggle(ui, lx + lw - 62.0, cy + 24.0, stats::on()) { host::later(stats::toggle); }
        let (rx, rw) = (x + fw + gap, w - 36.0 - fw - lw - gap * 2.0);
        ui.c.rrect(rx, cy, rw, ch, 18.0, tray);
        let len = replay::TIMES.iter().find(|t| t.0 == replay::cfg().secs).map_or(String::new(), |t| t.1.to_string());
        let sub = match self.rec {
            replay::State::Off => "Последние минуты игры".into(),
            replay::State::Starting => "Включаю запись…".into(),
            replay::State::On => format!("{len} · Win+Alt+G"),
            replay::State::Waiting => "Жду, когда откроется игра".into(),
            replay::State::Failed => "Записать не получается".into(),
        };
        ui.c.text(F::Bold, 14.5, rx + 18.0, cy + 31.0, p.ink, "Откаты");
        ui.c.text_fit(F::Semi, 12.5, rx + 18.0, cy + 51.0, rw - 190.0, p.muted, &sub);
        if self.rec == replay::State::On && button(ui, rx + rw - 172.0, cy + 18.0, 100.0, 36.0, "Сохранить", Btn::Primary) { host::later(|| { close(); save_replay(); }); }
        let on = flag("Replay", false);
        if crate::widgets::toggle(ui, rx + rw - 62.0, cy + 24.0, on) {
            set_flag("Replay", !on);
            self.rec = if on { replay::State::Off } else { replay::State::Starting };
            host::later(|| { replay::sync(); stats::sync(); });
        }
        self.focus_tile(ui, x, cy + ch + gap, w - 36.0, ch, tray);
        if ui.hover(SH, SH, w, 40.0) { ui.cursor(Cursor::Arrow); }
        if ui.key(VK_ESCAPE) { host::later(close); }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id == 1 { return self.shelf.tick(); }
        if id != 2 || self.shelf.viewing() { return false; }
        self.sample();
        self.rec = replay::state();
        self.film = replay::recording();
        self.focus = focus::view();
        if let Some((v, m)) = audio::get() { self.vol = v; self.muted = m; }
        true
    }

    // пока идёт видео: кадры берутся в частоте монитора, рисуется только новый
    fn paced(&self) -> bool { self.shelf.moving() }
    fn rest(&self) -> std::time::Duration { std::time::Duration::from_millis(12) }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            clips::MSG_REEL => self.shelf.said(wp),
            clips::MSG_LOOK if lp == 1 => { if self.state == State::Full { self.shelf.refresh(hwnd); } }
            clips::MSG_LOOK => self.shelf.pump(),
            _ => return None,
        }
        host::redraw(hwnd);
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// картинка для глаз: MIMI_SHOTS=папка
    #[test]
    fn shot() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let mut b = Bar { state: State::Full, m: stats::Meter::new(), net: (1.2e6, 3e4), prev: None, hist: Default::default(), vol: 0.5, muted: false, back: 0, rec: replay::State::On, film: None, shelf: clips::Shelf::sample(12, false), focus: focus::View { level: focus::profile::Level::Soft, playing: true, names: vec!["Firefox".into(), "Discord".into()], closed: 1, muted: 1 } };
        b.m.now = stats::Now { fps: Some(crate::sys::fps::Stat { fps: 144.0, low: 98.0, ms: 6.9 }), gpu: crate::sys::gpu::Gpu { limits: None, load: Some(97.0), temp: Some(71), mhz: Some(1600), watts: Some(84.0), used: Some(5 << 30), total: Some(8 << 30) }, cpu: 38.0, mem: (11 << 30, 16 << 30) };
        for (i, h) in b.hist.iter_mut().enumerate() { for k in 0..40 { h.push_back([140.0, 95.0, 38.0, 70.0, 1e6][i] * (0.85 + 0.15 * (k as f32 * 0.7).sin())); } }
        for (dark, t) in [(true, "dark"), (false, "light")] {
            host::set_dark(dark);
            b.film = (!dark).then_some(83);
            for (n, s, mouse) in [("", clips::Shelf::sample(12, false), Some((SH + 60.0, 320.0))), ("_empty", clips::Shelf::sample(0, false), None), ("_view", clips::Shelf::sample(3, true), None)] {
                b.shelf = s;
                host::snapshot(&mut b, W, H, 1.25, &format!("{dir}/gamebar{n}_{t}.png"), true, mouse);
            }
            b.focus = focus::View::default();
        }
        println!("кадр просмотра: {:?} мс", host::cost(&mut b, W, H, 1.25, 20));
    }
}
