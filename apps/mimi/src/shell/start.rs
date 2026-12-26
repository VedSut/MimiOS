//! Пуск MimiOS и окно поиска (Alt+Пробел): приветствие, закреплённые, все приложения, результаты поиска.

use super::apps::{draw_icon, save_pins, App};
use super::search::{Act, Hit};
use super::with;
use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::Loader;
use crate::util::*;
use crate::widgets::*;
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Start, Search }

#[derive(PartialEq, Eq, Clone, Copy)]
enum Page { Home, All }

pub struct Start {
    mode: Mode,
    page: Page,
    q: TextEdit,
    hits: Vec<Hit>,
    sel: usize,
    ld: Loader,
    sc: Scroll,
    menu: Menu,
    menu_app: Option<String>,
    /// приложение под нажатой кнопкой мыши: потянули — переносим в док
    press: Option<super::drag::Item>,
    head: Rc<Img>,
    avatar: Option<Rc<Img>>,
    shown_at: f64,
    want_h: f32,
    /// недавние файлы для главной страницы Пуска (читаются при открытии)
    recent: Vec<crate::files::fs::Entry>,
}

const SW: f32 = 640.0;
const SH: f32 = 620.0;
const PAD: f32 = 22.0; // поле для тени

pub fn create() -> HWND {
    let mut sp = Spec::layered("MimiStart");
    sp.noactivate = false;
    host::create(sp, Box::new(blank()))
}

fn blank() -> Start {
    Start {
        mode: Mode::Start,
        page: Page::Home,
        q: TextEdit::default(),
        hits: Vec::new(),
        sel: 0,
        ld: Loader::new(std::ptr::null_mut()),
        sc: Scroll::default(),
        menu: Menu::default(),
        menu_app: None,
        press: None,
        head: Rc::new(Img::png(include_bytes!("../../assets/img/mimi_head.png"))),
        avatar: load_avatar(),
        shown_at: 0.0,
        want_h: 0.0,
        recent: Vec::new(),
    }
}

/// размеры и место окна в физических пикселях
fn geometry(h: HWND, mode: Mode, content_h: f32) -> (i32, i32, i32, i32) {
    let m = primary_monitor();
    let s = host::dpi_scale(h);
    let (w, hh) = match mode { Mode::Start => (SW + PAD * 2.0, SH + PAD * 2.0), Mode::Search => (680.0 + PAD * 2.0, content_h + PAD * 2.0) };
    let (pw, ph) = ((w * s) as i32, (hh * s) as i32);
    let x = m.left + (m.right - m.left - pw) / 2;
    let y = match mode {
        Mode::Start => m.bottom - super::dock::height() - (10.0 * s) as i32 - ph + (PAD * s) as i32,
        Mode::Search => m.top + ((m.bottom - m.top) as f32 * 0.2) as i32,
    };
    (x, y, pw, ph)
}

fn load_avatar() -> Option<Rc<Img>> {
    ["user-192.png", "user.png"].iter().map(|n| std::path::PathBuf::from(env("ProgramData")).join(r"Microsoft\User Account Pictures").join(n))
        .find(|p| p.exists()).and_then(|p| std::fs::read(p).ok()).and_then(|b| tiny_skia::Pixmap::decode_png(&b).ok()).map(|pm| Rc::new(Img::new(pm)))
}

/// аватар сменили в настройках
pub fn reload_avatar() {
    let h = with(|s| s.start);
    host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Start) }.avatar = load_avatar());
}

pub fn toggle(mode: Mode) {
    let h = with(|s| s.start);
    let vis = host::visible(h);
    let cur = host::with_view(h, |v| {
        let st = unsafe { &mut *(v as *mut dyn View as *mut Start) };
        st.mode
    });
    if vis && cur == Some(mode) { host::hide(h); host::redraw(with(|s| s.dock)); return; }
    super::reload_apps_if_changed();
    host::with_view(h, |v| {
        let st = unsafe { &mut *(v as *mut dyn View as *mut Start) };
        st.mode = mode;
        st.page = Page::Home;
        st.q.set("");
        st.hits.clear();
        st.sel = 0;
        st.sc.reset();
        st.menu.open = false;
        st.want_h = 72.0;
        with(|s| s.engine.freshen());
        if mode == Mode::Start { st.recent = crate::files::fs::recent(6); }
        // список файлов читается не мгновенно: отсчёт появления — после него
        st.shown_at = host::now();
    });
    let (x, y, w, hh) = geometry(h, mode, 72.0);
    host::place_entering(h, x, y, w, hh);
    // ~200 мс: Пуск поднимается от дока, поиск опускается сверху
    host::show_enter(h, 0.2, if mode == Mode::Start { 22.0 } else { -12.0 });
    super::force_foreground(h);
    host::redraw(with(|s| s.dock));
}

pub fn hide() {
    let h = with(|s| s.start);
    if host::visible(h) { host::hide(h); host::redraw(with(|s| s.dock)); }
}

fn greeting() -> String {
    let st = local_time();
    let part = match st.wHour { 5..=11 => "Доброе утро", 12..=16 => "Добрый день", 17..=22 => "Добрый вечер", _ => "Доброй ночи" };
    let name = user_name();
    let first = name.split_whitespace().next().unwrap_or(&name).to_string();
    format!("{part}, {first}!")
}

fn do_act(a: &Act, admin: bool) {
    match a {
        Act::App(i) => {
            let app = with(|s| s.apps.get(*i).cloned());
            if let Some(app) = app { if admin { super::apps::launch_admin(&app) } else { super::apps::launch(&app) } }
        }
        Act::Open(p) => {
            if p.is_dir() { spawn_mimi(&["--files", &p.to_string_lossy()]); } else { shell_open(&p.to_string_lossy(), None, if admin { Some("runas") } else { None }, None); }
        }
        Act::Cmd(c) => super::run_cmd(c),
        Act::Copy(s) => clipboard_set_text(s),
        Act::Web(q) => { shell_open(&super::search::web_url(q), None, None, None); }
    }
}

impl Start {
    fn launch_hit(&mut self, i: usize, admin: bool) {
        if let Some(h) = self.hits.get(i).cloned() {
            host::later(move || { hide(); do_act(&h.act, admin); });
        }
    }

    fn app_menu(&mut self, key: &str, x: f32, y: f32) {
        let (dock, start) = with(|s| (s.dock_pins.contains(&key.to_string()), s.start_pins.contains(&key.to_string())));
        self.menu_app = Some(key.to_string());
        self.menu.show(x, y, vec![
            MenuItem::new("Открыть", Some(Ic::External)),
            MenuItem::new("От имени администратора", Some(Ic::Shield)),
            MenuItem::new(if start { "Убрать из закреплённых" } else { "Закрепить в Пуске" }, Some(Ic::Pin)).sep(),
            MenuItem::new(if dock { "Убрать из дока" } else { "Добавить в док" }, Some(Ic::Pin)),
        ], 1);
    }

    fn app_menu_pick(&mut self, i: usize) {
        let Some(key) = self.menu_app.clone() else { return };
        let app = with(|s| s.apps.iter().find(|a| a.key == key).cloned());
        match i {
            0 => if let Some(a) = app { host::later(move || { hide(); super::apps::launch(&a); }); },
            1 => if let Some(a) = app { host::later(move || { hide(); super::apps::launch_admin(&a); }); },
            2 => with(|s| { if let Some(p) = s.start_pins.iter().position(|k| *k == key) { s.start_pins.remove(p); } else { s.start_pins.push(key.clone()); } save_pins("StartPins", &s.start_pins); }),
            3 => {
                with(|s| { if let Some(p) = s.dock_pins.iter().position(|k| *k == key) { s.dock_pins.remove(p); } else { s.dock_pins.push(key.clone()); } save_pins("DockPins", &s.dock_pins); });
                host::later(|| host::redraw(with(|s| s.dock)));
            }
            _ => {}
        }
    }

    fn search_box(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let r = edit(ui, 77, &mut self.q, x, y, w, h, "Поиск приложений, файлов, настроек и в интернете", Some(Ic::Search));
        if ui.inp.focus != 77 { ui.inp.focus = 77; }
        if r.changed {
            let q = self.q.text.clone();
            self.hits = with(|s| s.engine.query(&q, &s.apps, &s.wins));
            self.sel = 0;
            self.sc.reset();
        }
        if r.down && !self.hits.is_empty() { self.sel = (self.sel + 1) % self.hits.len(); }
        if r.up && !self.hits.is_empty() { self.sel = (self.sel + self.hits.len() - 1) % self.hits.len(); }
        if r.submit && !self.hits.is_empty() { let admin = ui.inp.ctrl && ui.inp.shift; self.launch_hit(self.sel, admin); }
        if r.cancel {
            if !self.q.text.is_empty() { self.q.set(""); self.hits.clear(); } else if self.page == Page::All { self.page = Page::Home; } else { host::later(hide); }
        }
    }

    /// список результатов; возвращает высоту
    fn results(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) -> f32 {
        let p = ui.p;
        let mut cy = 0.0;
        let mut rows: Vec<(f32, Option<usize>, Option<super::search::Section>)> = Vec::new();
        let mut last = None;
        for (i, hit) in self.hits.iter().enumerate() {
            if last != Some(hit.section) {
                rows.push((cy, None, Some(hit.section)));
                cy += 30.0;
                last = Some(hit.section);
            }
            rows.push((cy, Some(i), None));
            cy += 50.0;
        }
        let content = cy + 6.0;
        if let Some(r) = rows.iter().find(|r| r.1 == Some(self.sel)) { self.sc.reveal(r.0 - 30.0, r.0 + 56.0); }
        let off = scroll_begin(ui, 88, &mut self.sc, x, y, w, h);
        for (ry, idx, sec) in rows {
            let yy = y + ry - off;
            if yy > y + h || yy + 50.0 < y { continue; }
            if let Some(sec) = sec {
                label(ui.c, x + 10.0, yy + 21.0, sec.title(), p.muted);
                continue;
            }
            let i = idx.unwrap();
            let hit = self.hits[i].clone();
            let hov = ui.hover(x, yy, w - 8.0, 48.0);
            if hov && ui.inp.mx != 0.0 && (ui.inp.pressed || ui.inp.wheel == 0.0) && ui.inp.inside { /* наведение не меняет выбор клавиатуры */ }
            let selected = i == self.sel;
            if selected { ui.c.rrect(x, yy, w - 8.0, 48.0, 12.0, p.sel); } else if hov { ui.c.rrect(x, yy, w - 8.0, 48.0, 12.0, p.hover); }
            draw_icon(ui.c, &mut self.ld, &hit.icon, &hit.title, x + 10.0, yy + 8.0, 32.0, &p);
            ui.c.text_fit(F::Bold, 14.5, x + 54.0, yy + 22.0, w - 80.0, p.ink, &hit.title);
            ui.c.text_fit(F::Medium, 12.0, x + 54.0, yy + 39.0, w - 80.0, p.muted, &hit.sub);
            if selected { ui.c.text_right(F::Semi, 12.0, x + w - 20.0, yy + 29.0, p.faint, "Enter"); }
            if hov { ui.cursor(Cursor::Hand); }
            if ui.clicked(x, yy, w - 8.0, 48.0) { self.sel = i; self.launch_hit(i, false); }
            if ui.rclicked(x, yy, w - 8.0, 48.0) {
                if let Act::App(ai) = hit.act {
                    let key = with(|s| s.apps.get(ai).map(|a| a.key.clone())).unwrap_or_default();
                    let (mx, my) = (ui.inp.mx, ui.inp.my);
                    self.app_menu(&key, mx, my);
                } else if let Act::Open(pth) = &hit.act {
                    let pth = pth.clone();
                    self.menu_app = None;
                    self.menu.show(ui.inp.mx, ui.inp.my, vec![MenuItem::new("Открыть", Some(Ic::External)), MenuItem::new("Показать в папке", Some(Ic::Folder)), MenuItem::new("Копировать путь", Some(Ic::Copy))], 2);
                    FILE_MENU.with(|f| *f.borrow_mut() = Some(pth));
                }
            }
        }
        scroll_end(ui, 88, &mut self.sc, x, y, w, h, content);
        content
    }

    fn home(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        // приветствие от Mimi
        ui.c.rrect(x, y - 6.0, w, 66.0, 20.0, p.hero);
        ui.c.image(&self.head, x + 12.0, y + 2.0, 50.0, 50.0, 1.0);
        ui.c.text(F::Extra, 19.0, x + 76.0, y + 23.0, p.on_hero, &greeting());
        let st = local_time();
        ui.c.text(F::Semi, 13.5, x + 76.0, y + 44.0, p.on_hero.mix(p.hero, 0.18), &format!("Сегодня {}, {} {}. Чем займёмся?", WEEKDAYS[st.wDayOfWeek as usize % 7], st.wDay, MONTHS_GEN[(st.wMonth as usize).clamp(1, 12) - 1]));
        let gy = y + 82.0;
        ui.c.text(F::Extra, 15.0, x + 2.0, gy + 15.0, p.ink, "Закреплённое");
        let bw = ui.c.text_width(F::Bold, 13.0, "Все приложения") + 40.0;
        if ui.hover(x + w - bw, gy - 4.0, bw, 28.0) { ui.c.rrect(x + w - bw, gy - 4.0, bw, 28.0, 14.0, p.hover); ui.cursor(Cursor::Hand); }
        ui.c.text(F::Bold, 13.0, x + w - bw + 12.0, gy + 14.0, p.accent, "Все приложения");
        icon(ui.c, Ic::ChevRight, x + w - 26.0, gy + 0.0, 18.0, p.accent);
        if ui.clicked(x + w - bw, gy - 4.0, bw, 28.0) { self.page = Page::All; self.sc.reset(); }
        let (pins, apps): (Vec<String>, Vec<App>) = with(|s| (s.start_pins.clone(), s.apps.clone()));
        let cols = 6;
        let cw = w / cols as f32;
        let ch = 92.0;
        let top = gy + 30.0;
        let maxrows = ((h - (top - y)) / ch).floor() as usize;
        for (i, key) in pins.iter().enumerate().take(cols * maxrows.max(1)) {
            let Some(app) = apps.iter().find(|a| &a.key == key) else { continue };
            let cx = x + (i % cols) as f32 * cw;
            let cy = top + (i / cols) as f32 * ch;
            let hov = ui.hover(cx + 2.0, cy, cw - 4.0, ch - 6.0);
            if hov { ui.c.rrect(cx + 2.0, cy, cw - 4.0, ch - 6.0, 14.0, p.hover); ui.cursor(Cursor::Hand); }
            draw_icon(ui.c, &mut self.ld, &app.icon, &app.name, cx + (cw - 42.0) / 2.0, cy + 10.0, 42.0, &p);
            let lines = ui.c.wrap(F::Semi, 12.5, &app.name, cw - 10.0);
            for (li, l) in lines.iter().take(2).enumerate() {
                let l = if li == 1 && lines.len() > 2 { ui.c.ellipsize(F::Semi, 12.5, &format!("{l}…"), cw - 10.0) } else { ui.c.ellipsize(F::Semi, 12.5, l, cw - 10.0) };
                ui.c.text_center(F::Semi, 12.5, cx + cw / 2.0, cy + 68.0 + li as f32 * 15.0, p.ink, &l);
            }
            if hov && ui.inp.pressed { self.press = Some(super::drag::Item { key: app.key.clone(), name: app.name.clone(), icon: app.icon.clone() }); }
            if ui.clicked(cx + 2.0, cy, cw - 4.0, ch - 6.0) { let a = app.clone(); host::later(move || { hide(); super::apps::launch(&a); }); }
            if ui.rclicked(cx + 2.0, cy, cw - 4.0, ch - 6.0) { let (mx, my) = (ui.inp.mx, ui.inp.my); self.app_menu(&app.key, mx, my); }
        }
        if pins.is_empty() {
            ui.c.text(F::Medium, 13.5, x, top + 30.0, p.muted, "Закрепите приложения: правый щелчок по ним в списке «Все приложения».");
        }
        // недавние файлы — в оставшемся месте, два столбца
        let used_rows = pins.len().div_ceil(cols).clamp(1, maxrows.max(1));
        let ry0 = top + used_rows as f32 * ch + 14.0;
        let rh = 52.0;
        let fit = (((y + h) - (ry0 + 30.0)) / rh).floor().max(0.0) as usize * 2;
        if fit == 0 { return; }
        ui.c.text(F::Extra, 15.0, x + 2.0, ry0 + 15.0, p.ink, "Недавние файлы");
        if self.recent.is_empty() {
            ui.c.text(F::Medium, 13.5, x, ry0 + 48.0, p.faint, "Здесь появятся файлы, которые вы открывали.");
            return;
        }
        let colw = w / 2.0;
        for (i, e) in self.recent.clone().iter().take(fit).enumerate() {
            let fx = x - 8.0 + (i % 2) as f32 * colw;
            let fy = ry0 + 26.0 + (i / 2) as f32 * rh;
            let hov = ui.hover(fx, fy, colw - 4.0, rh - 4.0);
            if hov { ui.c.rrect(fx, fy, colw - 4.0, rh - 4.0, 12.0, p.hover); ui.cursor(Cursor::Hand); }
            let src = super::apps::IconSrc::Shell(e.path.to_string_lossy().to_string());
            draw_icon(ui.c, &mut self.ld, &src, &e.name, fx + 10.0, fy + 9.0, 30.0, &p);
            ui.c.text_fit(F::Semi, 13.5, fx + 50.0, fy + 21.0, colw - 64.0, p.ink, &e.name);
            let par = e.path.parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
            ui.c.text_fit(F::Medium, 12.0, fx + 50.0, fy + 38.0, colw - 64.0, p.muted, &par);
            if ui.clicked(fx, fy, colw - 4.0, rh - 4.0) {
                let (pth, dir) = (e.path.to_string_lossy().to_string(), e.path.parent().map(|d| d.to_string_lossy().to_string()));
                host::later(move || { hide(); shell_open(&pth, None, None, dir.as_deref()); });
            }
        }
    }

    fn all_apps(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        if icon_button(ui, x - 6.0, y - 4.0, 32.0, Ic::Back, p.ink) { self.page = Page::Home; }
        ui.c.text(F::Extra, 17.0, x + 34.0, y + 17.0, p.ink, "Все приложения");
        let apps: Vec<App> = with(|s| s.apps.clone());
        let ly = y + 36.0;
        let lh = h - 36.0;
        // строки: буква-заголовок + приложения
        let mut rows: Vec<(f32, Option<usize>, Option<String>)> = Vec::new();
        let mut cy = 0.0;
        let mut last = String::new();
        for (i, a) in apps.iter().enumerate() {
            let l: String = a.name.chars().next().map(|c| if c.is_alphabetic() { c.to_uppercase().collect() } else { "#".into() }).unwrap_or_default();
            if l != last { rows.push((cy, None, Some(l.clone()))); cy += 30.0; last = l; }
            rows.push((cy, Some(i), None));
            cy += 44.0;
        }
        let off = scroll_begin(ui, 99, &mut self.sc, x - 8.0, ly, w + 16.0, lh);
        for (ry, idx, letter) in rows {
            let yy = ly + ry - off;
            if yy > ly + lh || yy + 44.0 < ly { continue; }
            if let Some(l) = letter { ui.c.text(F::Extra, 13.0, x + 6.0, yy + 21.0, p.accent, &l); continue; }
            let a = &apps[idx.unwrap()];
            let hov = ui.hover(x - 4.0, yy, w, 42.0);
            if hov { ui.c.rrect(x - 4.0, yy, w, 42.0, 11.0, p.hover); ui.cursor(Cursor::Hand); }
            draw_icon(ui.c, &mut self.ld, &a.icon, &a.name, x + 4.0, yy + 6.0, 30.0, &p);
            ui.c.text_fit(F::Semi, 14.0, x + 46.0, yy + 26.0, w - 60.0, p.ink, &a.name);
            if hov && ui.inp.pressed { self.press = Some(super::drag::Item { key: a.key.clone(), name: a.name.clone(), icon: a.icon.clone() }); }
            if ui.clicked(x - 4.0, yy, w, 42.0) { let a = a.clone(); host::later(move || { hide(); super::apps::launch(&a); }); }
            if ui.rclicked(x - 4.0, yy, w, 42.0) { let (mx, my) = (ui.inp.mx, ui.inp.my); let k = a.key.clone(); self.app_menu(&k, mx, my); }
        }
        scroll_end(ui, 99, &mut self.sc, x - 8.0, ly, w + 16.0, lh, cy + 10.0);
    }

    fn bottom(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        ui.c.rect(x, y - 12.0, w, 1.0, p.line);
        // пользователь
        if let Some(av) = &self.avatar {
            ui.c.image_round(av, x, y + 4.0, 36.0, 36.0, 18.0);
        } else {
            ui.c.circle(x + 18.0, y + 22.0, 18.0, p.chip);
            icon(ui.c, Ic::User, x + 7.0, y + 11.0, 22.0, p.accent);
        }
        ui.c.text_fit(F::Bold, 14.5, x + 48.0, y + 27.5, 260.0, p.ink, &user_name());
        let mut bx = x + w - 44.0;
        if icon_button(ui, bx, y + 2.0, 40.0, Ic::Power, p.ink) {
            self.menu_app = None;
            self.menu.show(bx - 150.0, y - 190.0, vec![
                MenuItem::new("Сон", Some(Ic::Sleep)),
                MenuItem::new("Перезагрузка", Some(Ic::Restart)),
                MenuItem::new("Выключение", Some(Ic::Power)),
                MenuItem::new("Выйти из системы", Some(Ic::Logout)).sep(),
                MenuItem::new("Заблокировать", Some(Ic::Lock)).hint("Win+L"),
            ], 3);
        }
        bx -= 44.0;
        if icon_button(ui, bx, y + 2.0, 40.0, Ic::Gear, p.ink) { host::later(|| { hide(); spawn_mimi(&["--settings"]); }); }
        bx -= 44.0;
        if icon_button(ui, bx, y + 2.0, 40.0, Ic::Folder, p.ink) { host::later(|| { hide(); spawn_mimi(&["--files"]); }); }
        bx -= 44.0;
        if icon_button(ui, bx, y + 2.0, 40.0, Ic::Download, p.ink) {
            let d = user_dirs().downloads.to_string_lossy().to_string();
            host::later(move || { hide(); spawn_mimi(&["--files", &d]); });
        }
    }
}

thread_local! { static FILE_MENU: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) }; }

impl View for Start {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(hide); }

    fn frame(&mut self, ui: &mut Ui) {
        self.ld.set_hwnd(ui.hwnd);
        let p = ui.p;
        let (cx, cy, cw, ch) = (PAD, PAD, ui.w - PAD * 2.0, ui.h - PAD * 2.0);
        ui.c.shadow(cx, cy, cw, ch, 26.0, 20.0, p.shadow, if p.dark { 170 } else { 80 });
        ui.c.rrect(cx, cy, cw, ch, 26.0, p.glass);
        ui.c.rrect_stroke(cx + 0.5, cy + 0.5, cw - 1.0, ch - 1.0, 26.0, 1.0, if p.dark { Rgba(255, 255, 255, 20) } else { Rgba(74, 47, 40, 24) });
        if !ui.inp.down { self.press = None; }
        if super::drag::moved(ui) { if let Some(it) = self.press.take() { super::drag::begin(ui, it, false); } }
        let inner = 20.0;
        let (x, w) = (cx + inner, cw - inner * 2.0);
        match self.mode {
            Mode::Start => {
                self.search_box(ui, x, cy + inner, w, 48.0);
                let top = cy + inner + 66.0;
                let bottom_y = cy + ch - 62.0;
                if !self.q.text.is_empty() {
                    self.results(ui, x - 6.0, top - 6.0, w + 12.0, bottom_y - top - 6.0);
                } else if self.page == Page::All {
                    self.all_apps(ui, x, top, w, bottom_y - top - 10.0);
                } else {
                    self.home(ui, x, top, w, bottom_y - top - 10.0);
                }
                self.bottom(ui, x, bottom_y, w);
            }
            Mode::Search => {
                self.search_box(ui, x, cy + 12.0, w, 52.0);
                let mut need = 76.0;
                if !self.q.text.is_empty() {
                    let avail = 520.0;
                    let content = self.results(ui, x - 6.0, cy + 74.0, w + 12.0, (ch - 84.0).max(0.0));
                    need = 76.0 + content.min(avail) + 10.0;
                }
                if (need - self.want_h).abs() > 1.0 {
                    self.want_h = need;
                    let h = ui.hwnd;
                    host::later(move || {
                        let (x, y, w, hh) = geometry(h, Mode::Search, need);
                        host::place_entering(h, x, y, w, hh);
                    });
                }
            }
        }
        if let Some(i) = menu(ui, &mut self.menu) {
            match self.menu.tag {
                1 => self.app_menu_pick(i),
                2 => {
                    if let Some(pth) = FILE_MENU.with(|f| f.borrow().clone()) {
                        match i {
                            0 => { host::later(move || { hide(); do_act(&Act::Open(pth), false); }); }
                            1 => { let par = pth.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(); let sel = pth.to_string_lossy().to_string(); host::later(move || { hide(); spawn_mimi(&["--files", &par, "--select", &sel]); }); }
                            _ => clipboard_set_text(&pth.to_string_lossy()),
                        }
                    }
                }
                3 => {
                    use super::search::Cmd;
                    let c = [Cmd::Sleep, Cmd::Restart, Cmd::Shutdown, Cmd::Logoff, Cmd::Lock][i].clone();
                    host::later(move || { hide(); super::run_cmd(&c); });
                }
                _ => {}
            }
        }
        // щелчок мимо карточки закрывает
        if ui.inp.pressed && !ui.inside(cx, cy, cw, ch) { host::later(hide); }
        if ui.key(VK_ESCAPE) { host::later(hide); }
    }

    fn activated(&mut self, _hwnd: HWND, active: bool) {
        // потеря фокуса закрывает Пуск (кроме самого момента открытия)
        if !active && host::now() - self.shown_at > 0.3 {
            let at = self.shown_at;
            host::later(move || {
                let h = with(|s| s.start);
                if host::with_view(h, |v| unsafe { &*(v as *mut dyn View as *mut Start) }.shown_at == at).unwrap_or(false) { hide(); }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for (dark, th) in [(false, "light"), (true, "dark")] {
            host::set_dark(dark);
            super::super::fake(vec![]);
            for (n, q) in ["выключи компьютер через час", "сделай тише", "найди архивы за 1 день"].into_iter().enumerate() {
                let mut v = blank();
                v.mode = Mode::Search;
                v.q.set(q);
                v.hits = with(|s| s.engine.query(q, &s.apps, &s.wins));
                v.hits.retain(|h| h.section != super::super::search::Section::Files);
                host::snapshot(&mut v, 680.0 + PAD * 2.0, 290.0 + PAD * 2.0, 2.0, &format!("{dir}/say{n}_{th}.png"), true, None);
            }
        }
    }
}

// перечитать список приложений не чаще раза в 30 секунд (новые программы в меню «Пуск»)
thread_local! { static LAST_SCAN: std::cell::Cell<f64> = const { std::cell::Cell::new(-100.0) }; }

pub(super) fn should_rescan() -> bool {
    let n = host::now();
    LAST_SCAN.with(|l| if n - l.get() > 30.0 { l.set(n); true } else { false })
}
