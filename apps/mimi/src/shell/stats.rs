//! Показатели поверх игры: FPS, видеокарта, процессор, память. Win+Alt+F показывает и прячет.
//! Здесь же короткая карточка вверху экрана: «Откат сохранён» видно и в игре, где обычные уведомления молчат, и знак идущей записи.

use super::with;
use crate::gfx::{Canvas, Rgba, F};
use crate::host::{self, Spec, Ui, View};
use crate::sys::{fps, gpu, procs};
use crate::util::*;
use std::cell::Cell;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// (ключ в настройках, подпись в настройках, включён ли сразу)
pub const ITEMS: [(&str, &str, bool); 10] = [
    ("StatFps", "FPS", true), ("StatLow", "1 % низких", true), ("StatMs", "Время кадра", false),
    ("StatGpu", "Видеокарта", true), ("StatTemp", "Температура", true), ("StatMhz", "Частота", false), ("StatWatt", "Питание", false), ("StatVram", "Видеопамять", false),
    ("StatCpu", "Процессор", true), ("StatRam", "Память", true),
];

#[derive(Clone, Copy, Default)]
pub struct Now { pub fps: Option<fps::Stat>, pub gpu: gpu::Gpu, pub cpu: f32, pub mem: (u64, u64) }

/// замеры для панели и для показателей поверх игры
pub struct Meter { cpu: procs::CpuTotal, pub now: Now }

impl Meter {
    pub fn new() -> Self { Meter { cpu: procs::CpuTotal::new(), now: Now::default() } }
    pub fn sample(&mut self) {
        fps::flush();
        self.now = Now { fps: game().and_then(|(_, pid)| fps::of(pid)), gpu: gpu::sample(), cpu: self.cpu.sample(), mem: procs::memory() };
    }
}

thread_local! {
    static WIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static FLASH: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static REC: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static GAME: Cell<(isize, u32)> = const { Cell::new((0, 0)) };
    static PANEL: Cell<bool> = const { Cell::new(false) };
}

/// окно на переднем плане; пока открыта сама панель — то, что было до неё
pub fn game() -> Option<(isize, u32)> {
    unsafe {
        let h = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid != 0 && pid != GetCurrentProcessId() { GAME.with(|g| g.set((h as isize, pid))); }
    }
    let g = GAME.with(|g| g.get());
    (g.1 != 0 && unsafe { IsWindow(g.0 as HWND) } != 0).then_some(g)
}

/// кадры считаются, только когда их кому-то показывают
fn count_frames() { if PANEL.with(|p| p.get()) || on() { fps::start(); } else { fps::stop(); } }
pub fn panel_open(open: bool) { PANEL.with(|p| p.set(open)); count_frames(); }

pub fn on() -> bool { flag("GameStats", false) }
pub fn toggle() { set_flag("GameStats", !on()); sync(); }

struct Stats { m: Meter, items: Vec<(&'static str, String, bool)>, row: bool }
struct Flash { title: String, body: String, ok: bool, born: f64 }

fn through(h: HWND) { unsafe { SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_TRANSPARENT as isize); } }

pub fn create() {
    let h = host::create(Spec::layered("MimiStats"), Box::new(Stats { m: Meter::new(), items: Vec::new(), row: false }));
    let f = host::create(Spec::layered("MimiFlash"), Box::new(Flash { title: String::new(), body: String::new(), ok: true, born: 0.0 }));
    let r = host::create(Spec::layered("MimiRec"), Box::new(Rec { secs: 0, lost: 0 }));
    for h in [h, f, r] { through(h); }
    // знак записи нужен человеку, а не видео
    unsafe { SetWindowDisplayAffinity(r, WDA_EXCLUDEFROMCAPTURE); }
    REC.with(|w| w.set(r));
    WIN.with(|w| w.set(h));
    FLASH.with(|w| w.set(f));
    sync();
    // оболочку перезапустили посреди записи
    if crate::replay::recording().is_some() { recording(true); }
}

pub fn sync() {
    let h = WIN.with(|w| w.get());
    if h.is_null() { return; }
    count_frames();
    if on() {
        // в откат цифры не попадают; для обычных снимков экрана остаются видны
        unsafe { SetWindowDisplayAffinity(h, if flag("Replay", false) { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }); }
        host::set_timer(h, 1, 1000);
        tick();
    } else { host::kill_timer(h, 1); host::hide(h); }
}

fn dec(v: f32) -> String { format!("{v:.1}").replace('.', ",") }
pub fn gb(b: u64) -> String { dec(b as f32 / 1073741824.0) }

fn items(n: &Now) -> Vec<(&'static str, String, bool)> {
    let or = |v: Option<String>| v.unwrap_or_else(|| "—".into());
    let g = &n.gpu;
    let mut v = Vec::new();
    for (key, _, def) in ITEMS {
        if !flag(key, def) { continue; }
        v.push(match key {
            "StatFps" => ("FPS", or(n.fps.map(|f| format!("{:.0}", f.fps))), true),
            "StatLow" => ("1 %", or(n.fps.map(|f| format!("{:.0}", f.low))), false),
            "StatMs" => ("Кадр", or(n.fps.map(|f| format!("{} мс", dec(f.ms)))), false),
            "StatGpu" => ("ГП", or(g.load.map(|v| format!("{v:.0}%"))), false),
            "StatTemp" => ("Темп.", or(g.temp.map(|v| format!("{v}°"))), false),
            "StatMhz" => ("Частота", or(g.mhz.map(|v| format!("{v} МГц"))), false),
            "StatWatt" => ("Питание", or(g.watts.map(|v| format!("{v:.0} Вт"))), false),
            "StatVram" => ("Видео", or(g.used.map(|v| format!("{} ГБ", gb(v)))), false),
            "StatCpu" => ("ЦП", format!("{:.0}%", n.cpu), false),
            _ => ("ОЗУ", format!("{} ГБ", gb(n.mem.0)), false),
        });
    }
    v
}

const FS: f32 = 14.0;
const RH: f32 = 23.0;

/// размер карточки в логических точках
fn measure(it: &[(&'static str, String, bool)], row: bool) -> (f32, f32) {
    let c = Canvas::new(1, 1, 1.0);
    let w = |i: &(&'static str, String, bool)| c.text_width(F::Semi, FS, i.0) + 7.0 + c.text_width(F::Extra, FS, &i.1);
    if row { (it.iter().map(|i| w(i) + 18.0).sum::<f32>() + 14.0, 36.0) }
    else { (it.iter().map(|i| w(i)).fold(96.0, f32::max) + 44.0, it.len() as f32 * RH + 16.0) }
}

fn tick() {
    let h = WIN.with(|w| w.get());
    let row = setting("StatView").as_deref() == Some("row");
    let Some((n, it)) = host::with_view(h, |v| {
        let s = unsafe { &mut *(v as *mut dyn View as *mut Stats) };
        s.m.sample();
        s.items = items(&s.m.now);
        s.row = row;
        (s.m.now, s.items.clone())
    }) else { return };
    let only = flag("StatGameOnly", false);
    if it.is_empty() || (only && n.fps.is_none() && !with(|s| s.fullscreen)) { host::hide(h); return; }
    let m = primary_monitor();
    let s = host::dpi_scale(h);
    let (w, hh) = measure(&it, row);
    let (w, hh) = ((w * s).ceil() as i32, (hh * s).ceil() as i32);
    let gap = (12.0 * s) as i32;
    let corner = setting("StatCorner").unwrap_or_default();
    let x = if corner.ends_with('r') { m.right - w - gap } else { m.left + gap };
    let y = if corner.starts_with('b') { m.bottom - hh - gap } else { m.top + gap };
    unsafe { SetWindowPos(h, HWND_TOPMOST, x, y, w, hh, SWP_NOACTIVATE); }
    if !host::visible(h) { host::show(h, false); }
    host::redraw(h);
}

impl View for Stats {
    fn dismiss(&mut self, _hwnd: HWND) {}
    fn frame(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        let (bg, _) = base.dock();
        ui.c.rrect(0.0, 0.0, ui.w, ui.h, 14.0, Rgba(bg.0, bg.1, bg.2, 215));
        let (mut x, mut y) = (16.0, 24.0);
        for (k, v, main) in &self.items {
            ui.c.text(F::Semi, FS, x, y, p.muted, k);
            let kw = ui.c.text_width(F::Semi, FS, k);
            let col = if *main { p.glow } else { p.ink };
            if self.row {
                ui.c.text(F::Extra, FS, x + kw + 7.0, y - 0.5, col, v);
                x += kw + 7.0 + ui.c.text_width(F::Extra, FS, v) + 18.0;
            } else {
                ui.c.text_right(F::Extra, FS, ui.w - 16.0, y, col, v);
                y += RH;
            }
        }
    }
    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool { if id == 1 { host::later(|| if on() { tick() }); } false }
}

// ------------------------------------------------------------------ знак записи

const RW: f32 = 104.0;
const RH2: f32 = 36.0;

/// lost — сколько секунд подряд процесс записи не отвечает
struct Rec { secs: u32, lost: u32 }

/// показать или убрать знак записи
pub fn recording(on: bool) {
    let h = REC.with(|w| w.get());
    if h.is_null() { return; }
    if !on { host::kill_timer(h, 1); host::hide(h); return; }
    host::with_view(h, |v| { let r = unsafe { &mut *(v as *mut dyn View as *mut Rec) }; *r = Rec { secs: 0, lost: 0 }; });
    let (m, s) = (primary_monitor(), host::dpi_scale(h));
    let (w, hh, gap) = ((RW * s) as i32, (RH2 * s) as i32, (12.0 * s) as i32);
    // показатели в том же углу: уходим в другой
    let left = crate::shell::stats::on() && setting("StatCorner").as_deref() == Some("tr");
    unsafe { SetWindowPos(h, HWND_TOPMOST, if left { m.left + gap } else { m.right - w - gap }, m.top + gap, w, hh, SWP_NOACTIVATE); }
    host::show(h, false);
    host::set_timer(h, 1, 1000);
}

impl View for Rec {
    fn dismiss(&mut self, _hwnd: HWND) {}
    fn frame(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let bg = base.dock().0;
        ui.c.rrect(0.0, 0.0, ui.w, ui.h, 14.0, Rgba(bg.0, bg.1, bg.2, 215));
        ui.c.circle(22.0, ui.h / 2.0, 6.0, Rgba::rgb(235, 87, 87));
        ui.c.text(F::Extra, 14.0, 38.0, 23.0, base.on_cocoa().ink, &crate::clipcut::clock(self.secs as f64));
    }
    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id != 1 { return false; }
        let was = self.secs;
        match crate::replay::recording() { Some(s) => { self.secs = s.max(was); self.lost = 0; } None => self.lost += 1 }
        if self.lost == 3 {
            host::later(|| {
                recording(false);
                if !crate::replay::alive() { flash("Запись прервалась", "Что успело записаться, лежит в папке с видео", false); crate::replay::sync(); }
            });
        }
        self.secs != was
    }
}

// ------------------------------------------------------------------ карточка вверху экрана

const FW: f32 = 380.0;
const FH: f32 = 68.0;
const FP: f32 = 20.0;
const SHOWN: f64 = 3.2;

pub fn flash(title: &str, body: &str, ok: bool) {
    let h = FLASH.with(|w| w.get());
    if h.is_null() { return; }
    host::with_view(h, |v| { let f = unsafe { &mut *(v as *mut dyn View as *mut Flash) }; *f = Flash { title: title.into(), body: body.into(), ok, born: host::now() }; });
    let (m, s) = (primary_monitor(), host::dpi_scale(h));
    let (w, hh) = (((FW + FP * 2.0) * s) as i32, ((FH + FP * 2.0) * s) as i32);
    unsafe {
        SetWindowDisplayAffinity(h, if flag("Replay", false) || host::visible(REC.with(|w| w.get())) { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE });
        SetWindowPos(h, HWND_TOPMOST, m.left + (m.right - m.left - w) / 2, m.top, w, hh, SWP_NOACTIVATE);
    }
    host::show(h, false);
    host::set_timer(h, 2, (SHOWN * 1000.0) as u32 + 60);
}

impl View for Flash {
    fn dismiss(&mut self, _hwnd: HWND) {}
    fn frame(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        let (bg, tray) = base.dock();
        let t = host::now() - self.born;
        let k = host::ease_out(((t / 0.25) as f32).min(1.0)) * host::ease_out((((SHOWN - t) / 0.25) as f32).clamp(0.0, 1.0));
        let (x, y) = (FP, FP - (1.0 - k) * (FH + FP * 2.0));
        ui.c.shadow(x, y, FW, FH, 24.0, 14.0, Rgba::rgb(20, 10, 8), 120);
        ui.c.rrect(x, y, FW, FH, 24.0, bg);
        ui.c.rrect(x + 14.0, y + 14.0, 40.0, 40.0, 14.0, tray);
        crate::widgets::icon(ui.c, if self.ok { crate::widgets::Ic::Video } else { crate::widgets::Ic::Info }, x + 24.0, y + 24.0, 20.0, if self.ok { p.glow } else { p.warn });
        ui.c.text_fit(F::Extra, 15.0, x + 68.0, y + 30.0, FW - 84.0, p.ink, &self.title);
        ui.c.text_fit(F::Semi, 13.0, x + 68.0, y + 49.0, FW - 84.0, p.muted, &self.body);
        if t < 0.3 || (t > SHOWN - 0.3 && t < SHOWN) { ui.animate(); }
        else if t < SHOWN { host::set_timer(ui.hwnd, 3, ((SHOWN - 0.29 - t).max(0.0) * 1000.0) as u32 + 1); }
    }
    fn timer(&mut self, hwnd: HWND, id: usize) -> bool {
        host::kill_timer(hwnd, id);
        if id == 2 && host::now() - self.born >= SHOWN { host::hide(hwnd); return false; }
        id == 3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_fits_its_text() {
        let it = vec![("FPS", "144".to_string(), true), ("ГП", "98%".to_string(), false), ("ОЗУ", "15,9 ГБ".to_string(), false)];
        let (rw, rh) = measure(&it, true);
        let (cw, ch) = measure(&it, false);
        assert!(rw > cw && rh < ch);
        assert_eq!(gb(3 * 1073741824 / 2), "1,5");
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let it = vec![("FPS", "144".to_string(), true), ("1 %", "98".to_string(), false), ("ГП", "97%".to_string(), false), ("ГП", "71°".to_string(), false), ("ЦП", "38%".to_string(), false), ("ОЗУ", "11,2 ГБ".to_string(), false)];
        for row in [true, false] {
            let (w, h) = measure(&it, row);
            host::snapshot(&mut Stats { m: Meter::new(), items: it.clone(), row }, w, h, 1.25, &format!("{dir}/stats_{row}.png"), true, None);
        }
        host::snapshot(&mut Rec { secs: 83, lost: 0 }, RW, RH2, 1.25, &format!("{dir}/rec.png"), true, None);
        host::snapshot(&mut Flash { title: "Откат сохранён".into(), body: "Игра 2026-12-23 03-10-22.mp4".into(), ok: true, born: host::now() - 1.0 }, FW + FP * 2.0, FH + FP * 2.0, 1.25, &format!("{dir}/flash.png"), true, None);
    }
}
