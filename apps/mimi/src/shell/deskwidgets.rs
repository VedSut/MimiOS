//! Виджеты на рабочем столе: часы с датой, погода и заметки-список. Окно лежит под всеми окнами
//! (владелец — Progman, поэтому «Свернуть всё» его не прячет), справа сверху основного монитора.

use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const W: f32 = 300.0;
const PAD: f32 = 18.0;
const GAP: f32 = 12.0;
const NOTES_MAX: usize = 6;

#[derive(Clone, Default)]
pub struct Weather { temp: String, feels: String, text: String, place: String, sym: String }

struct Note { text: String, done: bool }

struct Widgets {
    /// погода и «идёт запрос» (пишет поток загрузки)
    weather: Arc<Mutex<(Option<Weather>, bool)>>,
    notes: Vec<Note>,
    add: TextEdit,
    hover_card: bool,
    height: f32,
    /// сейчас поверх рабочего стола (после Win+D), а не под всеми окнами
    over: bool,
}

thread_local! { static WIN: std::cell::Cell<HWND> = const { std::cell::Cell::new(std::ptr::null_mut()) }; }

fn load_notes() -> Vec<Note> {
    setting("Notes").unwrap_or_default().lines().filter(|l| l.len() > 2)
        .map(|l| Note { done: l.starts_with("1|"), text: l[2..].to_string() }).collect()
}

fn save_notes(v: &[Note]) {
    let s: Vec<String> = v.iter().map(|n| format!("{}|{}", if n.done { 1 } else { 0 }, n.text.replace('\n', " "))).collect();
    set_setting("Notes", &s.join("\n"));
}

/// включить или убрать по настройке (зовётся при старте оболочки и после изменения настроек)
pub fn sync() {
    let want = flag("Widgets", true);
    let h = WIN.with(|w| w.get());
    if want && h.is_null() { create(); }
    else if !want && !h.is_null() {
        unsafe { DestroyWindow(h); }
        WIN.with(|w| w.set(std::ptr::null_mut()));
    } else if want { place(h); host::redraw(h); }
}

/// Проводник запустился заново: владелец окна исчез, а с ним могло исчезнуть и само окно
pub fn again() {
    let h = WIN.with(|w| w.get());
    if !h.is_null() {
        if unsafe { IsWindow(h) } != 0 { unsafe { DestroyWindow(h); } }
        WIN.with(|w| w.set(std::ptr::null_mut()));
    }
    sync();
}

fn create() {
    let mut sp = Spec::layered("MimiWidgets");
    sp.topmost = false;
    sp.noactivate = false;
    let view = Widgets { weather: Arc::new(Mutex::new((None, false))), notes: load_notes(), add: TextEdit::default(), hover_card: false, height: 200.0, over: false };
    let h = host::create(sp, Box::new(view));
    if h.is_null() { return; }
    WIN.with(|w| w.set(h));
    unsafe {
        // владелец — рабочий стол: окно остаётся на месте при Win+D
        let progman = FindWindowW(wide("Progman").as_ptr(), std::ptr::null());
        if !progman.is_null() { SetWindowLongPtrW(h, GWLP_HWNDPARENT, progman as isize); }
    }
    place(h);
    host::set_timer(h, 1, 15_000);
    host::set_timer(h, 2, 30 * 60_000);
    host::set_timer(h, 3, 400);
    host::show(h, false);
    unsafe { SetWindowPos(h, crate::sys::desktop::bottom(h), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    fetch(h);
}

/// справа сверху рабочей области основного монитора
fn place(h: HWND) {
    let s = host::dpi_scale(h);
    let (wa, _) = work_area();
    let hh = host::with_view(h, |v| unsafe { &*(v as *mut dyn View as *mut Widgets) }.height).unwrap_or(400.0);
    let (w, hpx) = (((W + PAD * 2.0) * s) as i32, ((hh + PAD * 2.0) * s) as i32);
    let to = spot(wa, s, w, hpx);
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(h, &mut r); }
    if (r.left, r.top, r.right, r.bottom) != to { host::place(h, to.0, to.1, to.2 - to.0, to.3 - to.1); }
}

/// правый верхний угол рабочей области; на низком экране колонка обрезается снизу, но не уезжает
fn spot(wa: (i32, i32, i32, i32), s: f32, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let m = (8.0 * s) as i32;
    let (x, y) = ((wa.2 - w - m).max(wa.0), wa.1 + m);
    (x, y, x + w, y + h)
}

const MSG_REFETCH: u32 = WM_APP + 60;

fn fetch(h: HWND) {
    let Some(slot) = host::with_view(h, |v| unsafe { &*(v as *mut dyn View as *mut Widgets) }.weather.clone()) else { return };
    slot.lock().unwrap().1 = true;
    let hw = h as isize;
    std::thread::spawn(move || {
        if let Some(w) = load() { slot.lock().unwrap().0 = Some(w); }
        let fail = { let mut g = slot.lock().unwrap(); g.1 = false; g.0.is_none() };
        // без интернета при входе — ещё раз через минуту, а не через полчаса
        if fail { unsafe { PostMessageW(hw as HWND, MSG_REFETCH, 0, 0); } }
        host::redraw(hw as HWND);
    });
}

/// Спросить погоду; ждёт сеть, поэтому не из потока окна. О ней узнают и живые обои
pub fn load() -> Option<Weather> {
    crate::wall::asked();
    // wttr.in сам определяет город; метрические единицы, подписи по-русски
    let t = crate::sys::http::get_text("https://wttr.in/?format=%t|%f|%C|%l|%x&lang=ru&m", None).ok()?;
    let f: Vec<&str> = t.trim().split('|').collect();
    if f.len() < 5 || t.contains('<') { return None; }
    let clean = |s: &str| s.trim().trim_start_matches('+').replace("°C", "°").replace("-0°", "0°");
    let place = f[3].split(',').next().unwrap_or("").trim().to_string();
    let w = Weather { temp: clean(f[0]), feels: clean(f[1]), text: f[2].trim().to_string(), place, sym: f[4].trim().to_string() };
    crate::wall::outside(kind(&w.text, &w.sym));
    Some(w)
}

/// состояние по тексту (русскому или английскому, если перевода нет) и по символу wttr
fn kind(text: &str, sym: &str) -> u8 {
    let t = text.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|k| t.contains(k));
    if has(&["гроз", "thunder"]) || sym.contains('!') { 6 }
    else if has(&["снег", "snow", "sleet", "blizzard", "ice", "лед", "крупа"]) || sym.contains('*') { 5 }
    else if has(&["дожд", "ливен", "морос", "rain", "drizzle", "shower"]) || sym.contains('/') { 4 }
    else if has(&["туман", "дымка", "fog", "mist", "haze"]) || sym.contains('=') { 3 }
    else if has(&["переменн", "partly"]) || sym == "m" { 1 }
    else if has(&["облачн", "пасмурн", "cloud", "overcast"]) || sym.contains("mm") { 2 }
    else { 0 }
}

fn weather_icon(k: u8, night: bool) -> Ic {
    match k {
        6 => Ic::Storm, 5 => Ic::Snow, 4 => Ic::Rain, 3 => Ic::Fog, 2 => Ic::Cloud,
        1 => if night { Ic::Cloud } else { Ic::PartSun },
        _ => if night { Ic::Moon } else { Ic::Sun },
    }
}

/// wttr переводит не все состояния: английское заменяем своим
fn russian(text: &str, k: u8) -> String {
    if text.chars().any(|c| ('а'..='я').contains(&c.to_ascii_lowercase()) || ('А'..='Я').contains(&c)) { return text.to_string(); }
    let t = text.to_lowercase();
    let light = t.contains("light") || t.contains("patchy") || t.contains("nearby");
    match k {
        6 => "Гроза", 5 => if light { "Небольшой снег" } else { "Снег" },
        4 => if light { "Небольшой дождь" } else { "Дождь" }, 3 => "Туман",
        2 => "Облачно", 1 => "Переменная облачность", _ => "Ясно",
    }.to_string()
}

fn card(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
    let p = ui.p;
    ui.c.shadow(x, y, w, h, 24.0, 12.0, p.shadow, if p.dark { 110 } else { 50 });
    ui.c.rrect(x, y, w, h, 24.0, p.glass);
    if p.dark { ui.c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 24.0, 1.0, Rgba(255, 236, 228, 22)); }
}

impl Widgets {
    fn clock(&mut self, ui: &mut Ui, x: f32, y: f32) -> f32 {
        let p = ui.p;
        let st = local_time();
        let h = 112.0;
        // часы — цветная карточка, остальные спокойные
        ui.c.shadow(x, y, W, h, 24.0, 12.0, p.shadow, if p.dark { 110 } else { 50 });
        ui.c.rrect(x, y, W, h, 24.0, p.hero);
        ui.c.text(F::Extra, 48.0, x + 20.0, y + 63.0, p.on_hero, &format!("{:02}:{:02}", st.wHour, st.wMinute));
        let wd = WEEKDAYS[st.wDayOfWeek as usize % 7];
        let day = format!("{}{}, {} {}", wd.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(), wd.chars().skip(1).collect::<String>(), st.wDay, MONTHS_GEN[(st.wMonth as usize).clamp(1, 12) - 1]);
        ui.c.text(F::Semi, 14.0, x + 22.0, y + 90.0, p.on_hero.mix(p.hero, 0.15), &day);
        // ближайший таймер или напоминание
        if let Some(r) = super::remind::list().into_iter().next() {
            let left = r.end - super::remind::now_unix();
            if left > 0 {
                let t = super::remind::fmt_left(left);
                let tw = ui.c.text_width(F::Bold, 13.0, &t) + 38.0;
                let bx = x + W - 18.0 - tw;
                ui.c.rrect(bx, y + 22.0, tw, 30.0, 13.0, p.surface);
                icon(ui.c, Ic::Clock, bx + 9.0, y + 29.0, 16.0, p.accent);
                ui.c.text(F::Bold, 13.0, bx + 29.0, y + 42.0, p.accent, &t);
            }
        }
        h
    }

    fn weather(&mut self, ui: &mut Ui, x: f32, y: f32) -> f32 {
        let p = ui.p;
        let (w, loading) = self.weather.lock().unwrap().clone();
        let Some(w) = w else {
            if loading { return 0.0; }
            // нет сети или сервис не ответил: маленькая карточка с повтором
            let h = 58.0;
            card(ui, x, y, W, h);
            icon(ui.c, Ic::Cloud, x + 20.0, y + 17.0, 24.0, p.faint);
            ui.c.text(F::Semi, 14.0, x + 56.0, y + 34.0, p.muted, "Погода появится с интернетом");
            if ui.hover(x, y, W, h) { ui.cursor(Cursor::Hand); }
            if ui.clicked(x, y, W, h) { let hw = ui.hwnd; host::later(move || fetch(hw)); }
            return h + GAP;
        };
        let h = 104.0;
        card(ui, x, y, W, h);
        let hour = local_time().wHour;
        let k = kind(&w.text, &w.sym);
        let ic = weather_icon(k, !(7..20).contains(&hour));
        let text = russian(&w.text, k);
        ui.c.circle(x + 50.0, y + 52.0, 30.0, p.chip);
        icon(ui.c, ic, x + 32.0, y + 34.0, 36.0, p.accent);
        ui.c.text(F::Extra, 34.0, x + 96.0, y + 52.0, p.ink, &w.temp);
        let tw = ui.c.text_width(F::Extra, 34.0, &w.temp);
        if !w.feels.is_empty() && w.feels != w.temp {
            ui.c.text(F::Medium, 12.5, x + 102.0 + tw, y + 50.0, p.muted, &format!("ощущается {}", w.feels));
        }
        let cond = ui.c.ellipsize(F::Semi, 14.0, &text, W - 116.0);
        ui.c.text(F::Semi, 14.0, x + 98.0, y + 74.0, p.muted, &cond);
        if !w.place.is_empty() {
            let pl = ui.c.ellipsize(F::Medium, 12.5, &w.place, W - 116.0);
            ui.c.text(F::Medium, 12.5, x + 98.0, y + 92.0, p.muted, &pl);
        }
        h + GAP
    }

    fn notes(&mut self, ui: &mut Ui, x: f32, y: f32) -> f32 {
        let p = ui.p;
        let row = 34.0;
        let can_add = self.notes.len() < NOTES_MAX;
        let h = 52.0 + self.notes.len() as f32 * row + if can_add { 46.0 } else { 8.0 };
        card(ui, x, y, W, h);
        ui.c.text(F::Extra, 15.0, x + 20.0, y + 32.0, p.ink, "Заметки");
        if self.notes.iter().any(|n| n.done) {
            let t = "Убрать готовое";
            let tw = ui.c.text_width(F::Semi, 12.5, t);
            let (bx, by) = (x + W - 16.0 - tw - 16.0, y + 14.0);
            let hov = ui.hover(bx, by, tw + 16.0, 26.0);
            if hov { ui.c.rrect(bx, by, tw + 16.0, 26.0, 13.0, p.hover); ui.cursor(Cursor::Hand); }
            ui.c.text(F::Semi, 12.5, bx + 8.0, by + 18.0, p.muted, t);
            if ui.clicked(bx, by, tw + 16.0, 26.0) { self.notes.retain(|n| !n.done); save_notes(&self.notes); }
        }
        let mut ry = y + 46.0;
        let mut remove = None;
        let mut toggled = false;
        for (i, n) in self.notes.iter_mut().enumerate() {
            let hov = ui.hover(x + 8.0, ry, W - 16.0, row);
            if hov { ui.c.rrect(x + 8.0, ry, W - 16.0, row, 10.0, p.hover); }
            let (cx, cy) = (x + 20.0, ry + 8.0);
            if n.done {
                ui.c.rrect(cx, cy, 18.0, 18.0, 6.0, p.accent);
                icon(ui.c, Ic::Check, cx + 2.0, cy + 2.0, 14.0, p.on_accent);
            } else {
                ui.c.rrect_stroke(cx + 0.75, cy + 0.75, 16.5, 16.5, 5.5, 1.5, p.faint);
            }
            let t = ui.c.ellipsize(F::Semi, 14.0, &n.text, W - 92.0);
            let col = if n.done { p.faint } else { p.ink };
            ui.c.text(F::Semi, 14.0, x + 48.0, ry + 22.0, col, &t);
            if n.done {
                let tw = ui.c.text_width(F::Semi, 14.0, &t);
                ui.c.rect(x + 48.0, ry + 17.0, tw, 1.2, p.faint);
            }
            if hov {
                let bx = x + W - 42.0;
                let over = ui.hover(bx, ry + 3.0, 28.0, 28.0);
                icon(ui.c, Ic::Close, bx + 6.0, ry + 9.0, 16.0, if over { p.danger } else { p.faint });
                ui.cursor(Cursor::Hand);
                if ui.clicked(bx, ry + 3.0, 28.0, 28.0) { remove = Some(i); }
                else if ui.clicked(x + 8.0, ry, W - 16.0, row) { n.done = !n.done; toggled = true; }
            }
            ry += row;
        }
        if let Some(i) = remove { self.notes.remove(i); save_notes(&self.notes); }
        if toggled { save_notes(&self.notes); }
        if can_add {
            let r = edit(ui, id("widget-note"), &mut self.add, x + 12.0, ry + 4.0, W - 24.0, 36.0, "Новая заметка", Some(Ic::Plus));
            if r.submit && !self.add.text.trim().is_empty() {
                self.notes.push(Note { text: self.add.text.trim().to_string(), done: false });
                self.add.set("");
                save_notes(&self.notes);
            }
            if r.cancel { self.add.set(""); ui.inp.focus = 0; }
        }
        h + GAP
    }
}

impl View for Widgets {
    fn dismiss(&mut self, _hwnd: HWND) {  }

    fn frame(&mut self, ui: &mut Ui) {
        let (x, mut y) = (PAD, PAD);
        y += self.clock(ui, x, y) + GAP;
        y += self.weather(ui, x, y);
        y += self.notes(ui, x, y);
        // спрятать: кнопка у первой карточки, видна при наведении на колонку
        self.hover_card = ui.hover(x, PAD, W, y - PAD);
        if self.hover_card {
            let p = ui.p;
            let (bx, by) = (x + W - 38.0, PAD + 76.0);
            let over = ui.hover(bx, by, 26.0, 26.0);
            if over { ui.c.circle(bx + 13.0, by + 13.0, 13.0, p.hover); ui.cursor(Cursor::Hand); }
            icon(ui.c, Ic::Hide, bx + 4.0, by + 4.0, 18.0, if over { p.ink } else { p.faint });
            if ui.clicked(bx, by, 26.0, 26.0) {
                host::later(|| {
                    set_flag("Widgets", false);
                    sync();
                    super::notify::here("Виджеты спрятаны", "Вернуть их можно в Mimi Settings, раздел «Возможности оболочки».", "", None);
                });
            }
        }
        let h = y - GAP - PAD;
        if (h - self.height).abs() > 0.5 {
            self.height = h;
            let hw = ui.hwnd;
            host::later(move || place(hw));
        }
    }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool {
        if id == 3 {
            // сменили разрешение, масштаб или основной монитор: Windows сообщает об этом раньше, чем считает новую рабочую область
            host::later(move || place(hwnd));
            // Win+D поднимает рабочий стол над всеми окнами: тогда встаём над ним, а с первым же
            // другим окном на переднем плане снова уходим вниз
            let fg = unsafe { GetForegroundWindow() };
            let desk = !fg.is_null() && (super::hook::class_is(fg, "WorkerW") || super::hook::class_is(fg, "Progman"));
            let want = desk || fg == hwnd;
            // слой значков мог подняться над виджетами: Проводник переносит его, когда меняются или оживают обои
            if want != self.over || (!want && crate::sys::desktop::sunk(hwnd)) {
                self.over = want;
                unsafe {
                    if want {
                        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    } else {
                        SetWindowPos(hwnd, crate::sys::desktop::bottom(hwnd), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    }
                }
            }
            return false;
        }
        if id == 4 { host::kill_timer(hwnd, 4); }
        if id == 2 || id == 4 { host::later(move || fetch(hwnd)); }
        true
    }

    fn message(&mut self, _hwnd: HWND, msg: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        // таймер один на все неудачи: иначе без сети каждые полчаса добавлялась бы ещё одна вечная цепочка запросов
        if msg == MSG_REFETCH { host::set_timer(_hwnd, 4, 60_000); return Some(0); }
        if matches!(msg, WM_DISPLAYCHANGE | WM_DPICHANGED) { host::later(move || place(_hwnd)); return None; }
        // всегда под окнами: при щелчке система поднимает окно — опускаем обратно
        if msg == WM_WINDOWPOSCHANGING {
            let wp = unsafe { &mut *(lp as *mut WINDOWPOS) };
            if wp.flags & SWP_NOZORDER == 0 && !self.over { wp.hwndInsertAfter = crate::sys::desktop::bottom(_hwnd); }
        }
        None
    }

    fn activated(&mut self, hwnd: HWND, active: bool) {
        if !active { host::redraw(hwnd); }
    }
}
