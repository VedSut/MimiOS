//! Всплывающие окна дока: меню приложения, значки программ, сеть и Wi-Fi, звук, календарь, батарея.

use super::with;
use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::sys::{audio, mixer, net};
use crate::util::*;
use crate::widgets::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug)]
pub enum Kind { AppMenu { key: String, wins: Vec<isize>, pinned: bool }, Tray, Net, Vol, Power, Calendar, Quick, Timer, Periph(String) }

pub struct Popup {
    kind: Kind,
    tray: Vec<super::tray::TrayIcon>,
    tray_img: Vec<Option<Img>>,
    wifi: Vec<net::WifiNet>,
    has_wifi: bool,
    devices: Vec<audio::Device>,
    pw: TextEdit,
    pw_for: Option<String>,
    msg: String,
    cal: (i32, i32),
    shown_at: f64,
    vol: f32,
    muted: bool,
    titles: Vec<String>,
    schemes: Vec<crate::settings::sysopts::Scheme>,
    bright: f32,
    timer_text: TextEdit,
    /// громкость программ, пока открыто окно звука
    mixer: Option<mixer::Mixer>,
    sc: Scroll,
    ld: crate::icons::Loader,
    /// под сколько программ подогнана высота окна
    fit: usize,
}

const PAD: f32 = 16.0;

pub fn create() -> HWND {
    let mut sp = Spec::layered("MimiPopup");
    sp.noactivate = false;
    host::create(sp, Box::new(blank(Kind::Calendar)))
}

fn blank(kind: Kind) -> Popup {
    let st = local_time();
    Popup {
        kind, tray: Vec::new(), tray_img: Vec::new(), wifi: Vec::new(), has_wifi: false, devices: Vec::new(),
        pw: TextEdit { password: true, ..Default::default() }, pw_for: None, msg: String::new(), cal: (st.wYear as i32, st.wMonth as i32),
        shown_at: 0.0, vol: 0.5, muted: false, titles: Vec::new(), schemes: Vec::new(), bright: 0.5, timer_text: TextEdit::default(),
        mixer: None, sc: Scroll::default(), ld: crate::icons::Loader::new(std::ptr::null_mut()), fit: 0,
    }
}

/// высота строки программы в окне звука
const APP_H: f32 = 52.0;
/// сколько добавляют к окну звука программы: больше пяти — прокрутка
fn apps_h(n: usize) -> f32 { if n == 0 { 0.0 } else { 4.0 + n.min(5) as f32 * APP_H } }

/// программ со звуком стало больше или меньше: низ окна на месте, двигается верх
fn refit(n: usize) {
    let h = with(|s| s.popup);
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(h, &mut rc); }
    let s = host::dpi_scale(h);
    let devs = host::with_view(h, |v| unsafe { &*(v as *mut dyn View as *mut Popup) }.devices.len()).unwrap_or(0);
    // на низком экране список короче и прокручивается
    let ph = (((size(&Kind::Vol, devs).1 + apps_h(n) + PAD * 2.0) * s) as i32).min(rc.bottom - primary_monitor().top);
    host::place(h, rc.left, rc.bottom - ph, rc.right - rc.left, ph);
    host::redraw(h);
}

fn size(k: &Kind, n: usize) -> (f32, f32) {
    match k {
        // только окна и «Закрыть»: см. app_menu
        Kind::AppMenu { key, wins, .. } if key.starts_with("win:") => (300.0, 16.0 + (wins.len().min(8) as f32) * 42.0 + 12.0 + 40.0),
        Kind::AppMenu { wins, .. } => (300.0, 16.0 + (wins.len().min(8) as f32) * 42.0 + if wins.is_empty() { 0.0 } else { 12.0 } + 3.0 * 40.0 + if wins.is_empty() { 0.0 } else { 40.0 }),
        Kind::Tray => (316.0, 64.0 + (((n.max(1) + 5) / 6) as f32) * 50.0),
        // без Wi-Fi — только карточка подключения и кнопка; с Wi-Fi — по числу сетей
        Kind::Net => (380.0, if n == 0 { 196.0 } else { (176.0 + n as f32 * 52.0).min(520.0) }),
        Kind::Vol => (360.0, 150.0 + n as f32 * 44.0 + 50.0),
        Kind::Power => (300.0, 150.0),
        Kind::Calendar => (330.0, 420.0 + if n == 0 { 0.0 } else { 52.0 + n as f32 * 62.0 }),
        Kind::Quick => (384.0, 16.0 + 74.0 * 2.0 + 8.0 + 14.0 + 44.0 + if n & 1 != 0 { 44.0 } else { 0.0 } + 10.0 + 56.0 + 10.0 + 44.0),
        Kind::Timer => (360.0, 196.0 + n as f32 * 52.0),
        Kind::Periph(_) => (336.0, 180.0 + if n > 1 { 15.0 + (n.min(8) - 1) as f32 * 50.0 } else { 0.0 }),
    }
}


pub fn open(kind: Kind, ax: i32, ay: i32) {
    let h = with(|s| s.popup);
    if host::visible(h) {
        let same = host::with_view(h, |v| {
            let p = unsafe { &*(v as *mut dyn View as *mut Popup) };
            // щелчок по соседнему кольцу показывает другое устройство, а не закрывает окно
            if let (Kind::Periph(a), Kind::Periph(b)) = (&p.kind, &kind) { return a == b; }
            std::mem::discriminant(&p.kind) == std::mem::discriminant(&kind)
        }).unwrap_or(false);
        close();
        if same { return; }
    }
    super::start::hide();
    let mut n = 0;
    host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Popup) };
        p.kind = kind.clone();
        p.msg.clear();
        p.pw_for = None;
        p.pw.set("");
        p.shown_at = host::now();
        match &kind {
            Kind::Tray => {
                p.tray = super::tray::list();
                p.tray_img = p.tray.iter_mut().map(|t| t.icon.take().and_then(crate::icons::raw_to_img)).collect();
                n = p.tray.len();
            }
            Kind::Net => {
                p.has_wifi = net::has_wifi();
                if p.has_wifi { net::wifi_scan(); p.wifi = net::wifi_list(); }
                n = if p.has_wifi { p.wifi.len().max(3) } else { 0 };
            }
            Kind::Vol => {
                p.devices = audio::devices();
                n = p.devices.len();
                let (v, m) = audio::get().unwrap_or((0.0, true));
                p.vol = v;
                p.muted = m;
                p.fit = 0;
                p.sc.reset();
                p.mixer = Some(mixer::Mixer::open(h as isize));
            }
            Kind::Calendar => {
                let st = local_time();
                p.cal = (st.wYear as i32, st.wMonth as i32);
                n = super::notify::history().len().min(4);
                super::notify::mark_read();
            }
            Kind::Quick => {
                crate::sys::quick::refresh(h as isize);
                p.schemes = crate::settings::sysopts::schemes();
                let (v, m) = audio::get().unwrap_or((0.0, true));
                p.vol = v;
                p.muted = m;
                p.bright = crate::sys::quick::brightness().map(|b| b as f32 / 100.0).unwrap_or(0.5);
                n = if crate::sys::quick::brightness().is_some() { 1 } else { 0 };
            }
            Kind::Timer => { p.timer_text.set(""); n = super::remind::list().len(); }
            Kind::Periph(_) => { n = with(|s| s.periph.len()); crate::sys::periph::ask(); }
            Kind::AppMenu { wins, .. } => { p.titles = wins.iter().map(|&w| super::wins::title(w)).collect(); }
            Kind::Power => {}
        }
    });
    let (w, hh) = size(&kind, n);
    let s = host::dpi_scale(h);
    let (pw, ph) = (((w + PAD * 2.0) * s) as i32, ((hh + PAD * 2.0) * s) as i32);
    let m = primary_monitor();
    let x = (ax - pw / 2).min(m.right - pw - 4).max(m.left + 4);
    let y = ay - ph + (PAD * s) as i32 - (6.0 * s) as i32;
    unsafe { SetWindowPos(h, HWND_TOPMOST, x, y, pw, ph, SWP_NOACTIVATE); }
    host::show(h, true);
    super::force_foreground(h);
    if matches!(kind, Kind::Net) { host::set_timer(h, 7, 2500); } else { host::kill_timer(h, 7); }
}

/// открыть посередине над доком (из поиска, экскурсии)
pub fn open_over_dock(kind: Kind) {
    let d = with(|s| s.dock);
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(d, &mut rc); }
    open(kind, (rc.left + rc.right) / 2, rc.bottom - super::dock::height());
}

pub fn close() {
    let h = with(|s| s.popup);
    host::hide(h);
    host::kill_timer(h, 7);
    // вместе с окном кончается и опрос программ
    host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Popup) }.mixer = None);
}

fn days_in(y: i32, m: i32) -> i32 {
    match m { 1 | 3 | 5 | 7 | 8 | 10 | 12 => 31, 4 | 6 | 9 | 11 => 30, _ => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 } }
}

/// день недели 1-го числа (0 = понедельник)
fn first_wd(y: i32, m: i32) -> i32 {
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let yy = if m < 3 { y - 1 } else { y };
    let d = (yy + yy / 4 - yy / 100 + yy / 400 + t[(m - 1) as usize] + 1) % 7; // 0 = воскресенье
    (d + 6) % 7
}

impl Popup {
    fn app_menu(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        let Kind::AppMenu { key, wins, pinned } = self.kind.clone() else { return };
        let mut cy = y + 8.0;
        for (i, &wh) in wins.iter().take(8).enumerate() {
            let t = self.titles.get(i).cloned().unwrap_or_default();
            if row_button(ui, x + 8.0, cy, w - 16.0, 40.0, Some(Ic::Desktop), &t, false) {
                host::later(move || { close(); super::wins::activate(wh); });
            }
            cy += 42.0;
        }
        if !wins.is_empty() { ui.c.rect(x + 16.0, cy + 5.0, w - 32.0, 1.0, p.line); cy += 12.0; }
        // окна без своего ярлыка («Правка снимков») запускать и закреплять нечем
        if !key.starts_with("win:") {
        let app = with(|s| s.apps.iter().find(|a| a.key == key).cloned());
        let name = app.as_ref().map(|a| a.name.clone()).unwrap_or_else(|| "Новое окно".into());
        if row_button(ui, x + 8.0, cy, w - 16.0, 40.0, Some(Ic::Plus), &format!("Открыть: {name}"), false) {
            let k = key.clone();
            host::later(move || { close(); match app { Some(a) => super::apps::launch(&a), None => { shell_open(&k, None, None, None); } } });
        }
        cy += 40.0;
        if row_button(ui, x + 8.0, cy, w - 16.0, 40.0, Some(Ic::Pin), if pinned { "Убрать из дока" } else { "Закрепить в доке" }, false) {
            let k = key.clone();
            host::later(move || {
                close();
                with(|s| { if let Some(i) = s.dock_pins.iter().position(|x| *x == k) { s.dock_pins.remove(i); } else { s.dock_pins.push(k.clone()); } super::apps::save_pins("DockPins", &s.dock_pins); });
                host::redraw(with(|s| s.dock));
            });
        }
        cy += 40.0;
        }
        if !wins.is_empty() {
            let label = if wins.len() > 1 { "Закрыть все окна" } else { "Закрыть окно" };
            if row_button(ui, x + 8.0, cy, w - 16.0, 40.0, Some(Ic::Close), label, false) {
                let ws = wins.clone();
                host::later(move || { close(); for w in ws { super::wins::close(w); } });
            }
        }
    }

    fn tray(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        ui.c.text(F::Extra, 15.0, x + 16.0, y + 30.0, p.ink, "Значки программ");
        if self.tray.is_empty() {
            ui.c.text(F::Medium, 13.0, x + 16.0, y + 62.0, p.muted, "Сейчас здесь пусто.");
            return;
        }
        let mut tip = None;
        for (i, t) in self.tray.iter().enumerate() {
            let cx = x + 12.0 + (i % 6) as f32 * 48.0;
            let cy = y + 48.0 + (i / 6) as f32 * 50.0;
            let hov = ui.hover(cx, cy, 44.0, 44.0);
            if hov { ui.c.rrect(cx, cy, 44.0, 44.0, 12.0, p.hover); ui.cursor(Cursor::Hand); tip = Some(t.tip.clone()); }
            if let Some(Some(img)) = self.tray_img.get(i) {
                // значки рисовали под 16 точек: близкие по размеру показываем как есть, без растяжения
                let own = img.w().max(img.h()) as f32 / ui.c.s;
                let k = if (13.0..=20.0).contains(&own) { own } else { 17.0 } / img.w().max(img.h()) as f32;
                let (iw, ih) = (img.w() as f32 * k, img.h() as f32 * k);
                ui.c.image(img, cx + (44.0 - iw) / 2.0, cy + (44.0 - ih) / 2.0, iw, ih, 1.0);
            } else { icon(ui.c, Ic::Apps, cx + 13.0, cy + 13.0, 18.0, p.muted); }
            if ui.clicked(cx, cy, 44.0, 44.0) { super::tray::click(t, false); host::later(close); }
            if ui.rclicked(cx, cy, 44.0, 44.0) { super::tray::click(t, true); host::later(close); }
        }
        if let Some(t) = tip {
            let t = t.lines().next().unwrap_or("").to_string();
            ui.c.text_fit(F::Semi, 12.5, x + 140.0, y + 30.0, w - 156.0, p.muted, &t);
        }
    }

    fn net(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        let st = with(|s| s.net.clone());
        let (ic, t1, t2) = match st.link {
            net::Link::Wifi(b) => (Ic::Wifi(b), st.name.clone(), "Подключено по Wi-Fi".to_string()),
            net::Link::Ethernet => (Ic::Ethernet, "Кабель".into(), "Подключено к интернету".into()),
            net::Link::None => (Ic::NoNet, "Нет подключения".into(), if self.has_wifi { "Выберите сеть ниже".into() } else { "Проверьте кабель".into() }),
        };
        ui.c.rrect(x + 16.0, y + 16.0, 44.0, 44.0, 14.0, p.chip);
        icon(ui.c, ic, x + 26.0, y + 26.0, 24.0, p.accent);
        ui.c.text_fit(F::Extra, 16.0, x + 72.0, y + 36.0, w - 90.0, p.ink, &t1);
        ui.c.text(F::Medium, 12.5, x + 72.0, y + 54.0, p.muted, &t2);
        let mut cy = y + 78.0;
        if !self.has_wifi {
            ui.c.text(F::Medium, 13.0, x + 16.0, cy + 20.0, p.muted, "Wi-Fi адаптера нет.");
        } else {
            label(ui.c, x + 16.0, cy + 14.0, "Сети Wi-Fi", p.muted);
            cy += 24.0;
            let list = self.wifi.clone();
            let bottom = y + h - 56.0;
            for n in list.iter() {
                if cy + 48.0 > bottom { break; }
                let open_pw = self.pw_for.as_deref() == Some(&n.ssid);
                let rh = if open_pw { 112.0 } else { 48.0 };
                let hov = ui.hover(x + 8.0, cy, w - 16.0, 48.0);
                if n.connected || open_pw { ui.c.rrect(x + 8.0, cy, w - 16.0, rh, 12.0, p.sel); } else if hov { ui.c.rrect(x + 8.0, cy, w - 16.0, 48.0, 12.0, p.hover); }
                let bars = match n.signal { 0..=20 => 1, 21..=45 => 2, 46..=70 => 3, _ => 4 };
                icon(ui.c, Ic::Wifi(bars), x + 18.0, cy + 12.0, 24.0, p.ink);
                if n.secured { icon(ui.c, Ic::Lock, x + 34.0, cy + 26.0, 12.0, p.muted); }
                ui.c.text_fit(F::Bold, 14.0, x + 54.0, cy + 22.0, w - 170.0, p.ink, &n.ssid);
                ui.c.text(F::Medium, 12.0, x + 54.0, cy + 38.0, p.muted, if n.connected { "Подключено" } else if !n.profile.is_empty() { "Сохранена" } else if n.secured { "Защищённая" } else { "Открытая" });
                if n.connected {
                    if button(ui, x + w - 124.0, cy + 9.0, 104.0, 30.0, "Отключить", Btn::Soft) { net::wifi_disconnect(); self.msg = "Отключаюсь…".into(); }
                } else if !open_pw {
                    if hov { ui.cursor(Cursor::Hand); }
                    if ui.clicked(x + 8.0, cy, w - 16.0, 48.0) {
                        if n.secured && n.profile.is_empty() { self.pw_for = Some(n.ssid.clone()); self.pw.set(""); ui.inp.focus = 501; }
                        else { self.msg = match net::wifi_connect(n, None) { Ok(()) => format!("Подключаюсь к {}…", n.ssid), Err(e) => e }; }
                    }
                } else {
                    let r = edit(ui, 501, &mut self.pw, x + 18.0, cy + 54.0, w - 150.0, 40.0, "Пароль сети", Some(Ic::Lock));
                    let go = button(ui, x + w - 124.0, cy + 54.0, 104.0, 40.0, "Подключить", Btn::Primary) || r.submit;
                    if go && !self.pw.text.is_empty() {
                        self.msg = match net::wifi_connect(n, Some(&self.pw.text)) { Ok(()) => format!("Подключаюсь к {}…", n.ssid), Err(e) => e };
                        self.pw_for = None;
                    }
                    if r.cancel { self.pw_for = None; }
                }
                cy += rh + 4.0;
            }
            if list.is_empty() { ui.c.text(F::Medium, 13.0, x + 16.0, cy + 18.0, p.muted, "Ищу сети…"); }
        }
        if !self.msg.is_empty() { ui.c.text_fit(F::Semi, 12.5, x + 16.0, y + h - 66.0, w - 32.0, p.accent, &self.msg); }
        if button(ui, x + 12.0, y + h - 50.0, w - 24.0, 38.0, "Настройки сети", Btn::Soft) { host::later(|| { close(); spawn_mimi(&["--settings", "network"]); }); }
    }

    fn vol(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        ui.c.text(F::Extra, 15.0, x + 16.0, y + 30.0, p.ink, "Звук");
        ui.c.text_right(F::Bold, 14.0, x + w - 16.0, y + 30.0, p.muted, &format!("{}%", (self.vol * 100.0).round()));
        if icon_button(ui, x + 10.0, y + 46.0, 36.0, if self.muted || self.vol < 0.01 { Ic::Mute } else { Ic::Speaker(2) }, p.ink) {
            self.muted = !self.muted;
            audio::set_mute(self.muted);
            host::later(|| { super::refresh_status(); host::redraw(with(|s| s.dock)); });
        }
        if slider(ui, 601, x + 58.0, y + 52.0, w - 80.0, &mut self.vol) {
            audio::set(self.vol);
            self.muted = false;
            with(|s| s.vol = Some((self.vol, false)));
            host::later(|| host::redraw(with(|s| s.dock)));
        }
        let mut cy = y + 98.0;
        label(ui.c, x + 16.0, cy + 10.0, "Вывод звука", p.muted);
        cy += 20.0;
        let devs: Vec<(String, String, bool)> = self.devices.iter().map(|d| (d.id.clone(), d.name.clone(), d.default)).collect();
        for (id, name, def) in devs {
            let hov = ui.hover(x + 8.0, cy, w - 16.0, 40.0);
            if def { ui.c.rrect(x + 8.0, cy, w - 16.0, 40.0, 11.0, p.sel); } else if hov { ui.c.rrect(x + 8.0, cy, w - 16.0, 40.0, 11.0, p.hover); ui.cursor(Cursor::Hand); }
            icon(ui.c, Ic::Speaker(1), x + 18.0, cy + 10.0, 20.0, if def { p.accent } else { p.muted });
            ui.c.text_fit(F::Semi, 13.5, x + 48.0, cy + 25.0, w - 90.0, p.ink, &name);
            if def { icon(ui.c, Ic::Check, x + w - 40.0, cy + 10.0, 20.0, p.accent); }
            if !def && ui.clicked(x + 8.0, cy, w - 16.0, 40.0) {
                audio::set_default(&id);
                self.devices = audio::devices();
            }
            cy += 44.0;
        }
        self.vol_apps(ui, x, cy, w, y + h - 56.0);
        if button(ui, x + 12.0, y + h - 50.0, w - 24.0, 38.0, "Настройки звука", Btn::Soft) { host::later(|| { close(); spawn_mimi(&["--settings", "sound"]); }); }
    }

    /// программы, у которых сейчас есть звук: от cy до bottom
    fn vol_apps(&mut self, ui: &mut Ui, x: f32, cy: f32, w: f32, bottom: f32) {
        use super::apps::{draw_icon, exe_key, IconSrc};
        let p = ui.p;
        let Some(m) = &mut self.mixer else { return };
        // пока тянут ползунок, новости подождут
        if ui.inp.active == 0 && m.pump() {
            with(|s| for a in &mut m.list { if let Some(c) = s.apps.iter().find(|c| c.key == a.key && !c.has_args) { a.name = c.name.clone(); } });
            m.list.sort_by_key(|a| (a.key == mixer::SYSTEM, a.name.to_lowercase()));
        }
        if ui.inp.released { ui.animate(); }
        let n = m.list.len();
        if n != self.fit { self.fit = n; host::later(move || refit(n)); }
        let (top, lh) = (cy + 24.0, bottom - cy - 24.0);
        // окно ещё не подросло под список
        if n == 0 || lh < APP_H { return; }
        label(ui.c, x + 16.0, cy + 14.0, "Программы", p.muted);
        let off = scroll_begin(ui, 602, &mut self.sc, x, top, w - 2.0, lh);
        self.ld.set_hwnd(ui.hwnd);
        // строка, наполовину ушедшая под край, не ловит щелчки за пределами списка
        let (used, seen) = (ui.inp.used, ui.inside(x, top, w, lh));
        if !seen { ui.inp.used = true; }
        let own = exe_key(&mimi_exe().to_string_lossy());
        for (i, a) in m.list.clone().into_iter().enumerate() {
            let ry = top + i as f32 * APP_H - off;
            if ry + APP_H <= top || ry >= top + lh { continue; }
            let src = if a.key == mixer::SYSTEM { IconSrc::Glyph(Ic::Bell) } else if a.key == own { IconSrc::Glyph(Ic::Paw) } else { IconSrc::Shell(a.path.clone()) };
            draw_icon(ui.c, &mut self.ld, &src, &a.name, x + 14.0, ry + 11.0, 30.0, &p);
            let mut v = a.vol;
            ui.c.text_right(F::Bold, 12.5, x + w - 62.0, ry + 19.0, p.muted, &format!("{}%", (v * 100.0).round()));
            ui.c.text_fit(F::Semi, 13.5, x + 56.0, ry + 19.0, w - 56.0 - 108.0, p.ink, &a.name);
            if slider(ui, id(&a.key), x + 66.0, ry + 24.0, w - 66.0 - 72.0, &mut v) { m.set(&a.key, mixer::Set::Vol(v)); }
            let quiet = a.muted || v < 0.005;
            if icon_button(ui, x + w - 50.0, ry + 10.0, 34.0, if quiet { Ic::Mute } else { Ic::Speaker(2) }, if quiet { p.accent } else { p.ink }) { m.set(&a.key, mixer::Set::Mute(!a.muted)); ui.animate(); }
        }
        ui.inp.used = used || (seen && ui.inp.used);
        scroll_end(ui, 602, &mut self.sc, x, top, w - 2.0, lh, n as f32 * APP_H);
    }

    fn calendar(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        let st = local_time();
        ui.c.text(F::Extra, 34.0, x + 18.0, y + 52.0, p.ink, &format!("{:02}:{:02}", st.wHour, st.wMinute));
        ui.c.text(F::Semi, 13.5, x + 20.0, y + 76.0, p.muted, &format!("{}, {} {} {}", WEEKDAYS[st.wDayOfWeek as usize % 7], st.wDay, MONTHS_GEN[(st.wMonth as usize).clamp(1, 12) - 1], st.wYear));
        let (yy, mm) = self.cal;
        let top = y + 100.0;
        ui.c.text(F::Extra, 15.0, x + 20.0, top + 22.0, p.ink, &format!("{} {}", MONTHS[(mm - 1) as usize], yy));
        if icon_button(ui, x + w - 84.0, top + 2.0, 32.0, Ic::ChevLeft, p.ink) { self.cal = if mm == 1 { (yy - 1, 12) } else { (yy, mm - 1) }; }
        if icon_button(ui, x + w - 48.0, top + 2.0, 32.0, Ic::ChevRight, p.ink) { self.cal = if mm == 12 { (yy + 1, 1) } else { (yy, mm + 1) }; }
        let cw = (w - 24.0) / 7.0;
        for (i, d) in ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"].iter().enumerate() {
            ui.c.text_center(F::Bold, 11.5, x + 12.0 + cw * (i as f32 + 0.5), top + 56.0, if i >= 5 { p.pink } else { p.muted }, d);
        }
        let fw = first_wd(yy, mm);
        let dn = days_in(yy, mm);
        for d in 1..=dn {
            let idx = fw + d - 1;
            let cx = x + 12.0 + cw * ((idx % 7) as f32 + 0.5);
            let cy = top + 84.0 + (idx / 7) as f32 * 38.0;
            let today = yy == st.wYear as i32 && mm == st.wMonth as i32 && d == st.wDay as i32;
            if today { ui.c.circle(cx, cy - 5.0, 16.0, p.accent); }
            ui.c.text_center(F::Bold, 13.5, cx, cy, if today { p.on_accent } else if idx % 7 >= 5 { p.pink } else { p.ink }, &d.to_string());
        }
        // история уведомлений (последние 4)
        let notes = super::notify::history();
        if notes.is_empty() { return; }
        let mut cy = y + 420.0;
        ui.c.rect(x + 16.0, cy, w - 32.0, 1.0, p.line);
        ui.c.text(F::Extra, 15.0, x + 20.0, cy + 32.0, p.ink, "Уведомления");
        if button(ui, x + w - 104.0, cy + 12.0, 88.0, 30.0, "Очистить", Btn::Ghost) {
            host::later(|| { super::notify::clear(); close(); host::redraw(with(|s| s.dock)); });
        }
        cy += 52.0;
        let mut act: Option<(u64, String, bool)> = None;
        for n in notes.iter().take(4) {
            let hov = ui.hover(x + 8.0, cy, w - 16.0, 56.0);
            ui.c.rrect(x + 8.0, cy, w - 16.0, 56.0, 14.0, if hov { p.hover } else { p.chip });
            ui.c.text_fit(F::Bold, 13.5, x + 20.0, cy + 24.0, w - 110.0, p.ink, &n.title);
            ui.c.text_right(F::Semi, 11.5, x + w - 22.0, cy + 24.0, p.faint, &n.time);
            ui.c.text_fit(F::Medium, 12.5, x + 20.0, cy + 43.0, w - 60.0, p.muted, &n.body);
            if hov {
                ui.cursor(Cursor::Hand);
                let (bx, by) = (x + w - 42.0, cy + 30.0);
                if ui.hover(bx, by, 22.0, 22.0) { ui.c.rrect(bx, by, 22.0, 22.0, 7.0, p.line); }
                icon(ui.c, Ic::Close, bx + 5.0, by + 5.0, 12.0, p.muted);
                if ui.clicked(bx, by, 22.0, 22.0) { act = Some((n.id, String::new(), true)); ui.inp.used = true; }
            }
            if ui.clicked(x + 8.0, cy, w - 16.0, 56.0) { act = Some((n.id, n.action.clone(), false)); }
            cy += 62.0;
        }
        if let Some((id, a, only_remove)) = act {
            host::later(move || {
                super::notify::remove(id);
                if only_remove {
                    // заново открыть календарь, чтобы окно сжалось под оставшиеся карточки
                    let h = with(|s| s.popup);
                    let mut rc: RECT = unsafe { std::mem::zeroed() };
                    unsafe { GetWindowRect(h, &mut rc); }
                    let k = host::dpi_scale(h);
                    close();
                    open(Kind::Calendar, (rc.left + rc.right) / 2, rc.bottom - ((PAD - 6.0) * k) as i32);
                } else { close(); super::notify::run_action(&a); }
            });
        }
    }


    fn tile(ui: &mut Ui, x: f32, y: f32, w: f32, ic: Ic, t: &str, sub: &str, on: Option<bool>) -> bool {
        let p = ui.p;
        let hov = ui.hover(x, y, w, 74.0) && on.is_some();
        let bg = match on { Some(true) => p.accent, Some(false) => if hov { p.hover } else { p.chip }, None => p.chip.a(120) };
        ui.c.rrect(x, y, w, 74.0, 16.0, bg);
        let fg = if on == Some(true) { p.on_accent } else if on.is_none() { p.faint } else { p.ink };
        icon(ui.c, ic, x + 12.0, y + 12.0, 20.0, fg);
        ui.c.text_fit(F::Bold, 13.0, x + 12.0, y + 50.0, w - 20.0, fg, t);
        ui.c.text_fit(F::Medium, 11.0, x + 12.0, y + 65.0, w - 20.0, if on == Some(true) { p.on_accent.a(200) } else { p.muted }, sub);
        if hov { ui.cursor(Cursor::Hand); }
        on.is_some() && ui.clicked(x, y, w, 74.0)
    }

    fn quick(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        let r = crate::sys::quick::radios();
        let tw = (w - 32.0 - 16.0) / 3.0;
        let (c0, c1, c2) = (x + 16.0, x + 24.0 + tw, x + 32.0 + tw * 2.0);
        let (r0, r1) = (y + 16.0, y + 98.0);
        let hw = ui.hwnd as isize;
        let net = with(|s| s.net.clone());
        if let Some(on) = r.wifi {
            let sub = if !on { "Выключен".to_string() } else if let net::Link::Wifi(_) = net.link { net.name.clone() } else { "Не подключён".into() };
            if Self::tile(ui, c0, r0, tw, Ic::Wifi(3), "Wi-Fi", &sub, Some(on)) { crate::sys::quick::set_radio(0, !on, hw); }
        } else {
            let sub = match net.link { net::Link::Ethernet => "Кабель", net::Link::None => "Нет сети", _ => "Подключено" };
            if Self::tile(ui, c0, r0, tw, Ic::Ethernet, "Сеть", sub, Some(net.link != net::Link::None)) { let (ax, ay) = (0, 0); let _ = (ax, ay); host::later(|| { close(); spawn_mimi(&["--settings", "network"]); }); }
        }
        match r.bt {
            Some(on) => { if Self::tile(ui, c1, r0, tw, Ic::Bluetooth, "Bluetooth", if on { "Включён" } else { "Выключен" }, Some(on)) { crate::sys::quick::set_radio(1, !on, hw); } }
            None => { Self::tile(ui, c1, r0, tw, Ic::Bluetooth, "Bluetooth", if r.known { "Нет адаптера" } else { "Проверяю…" }, None); }
        }
        let any = r.wifi.is_some() || r.bt.is_some();
        let plane = any && r.wifi != Some(true) && r.bt != Some(true);
        if Self::tile(ui, c2, r0, tw, Ic::Globe, "Режим полёта", if plane { "Радио выключено" } else { "Выключен" }, if any { Some(plane) } else { None }) { crate::sys::quick::set_radio(2, plane, hw); }
        let night = flag("NightLight", false);
        if Self::tile(ui, c0, r1, tw, Ic::Moon, "Ночной свет", if night { "Тёплые тона" } else if flag("NightAuto", false) { "С 21:00" } else { "Выключен" }, Some(night)) {
            set_flag("NightLight", !night);
            crate::sys::quick::sync_night(true);
        }
        let dnd = flag("DND", false);
        if Self::tile(ui, c1, r1, tw, Ic::Bell, "Не беспокоить", if dnd { "Тишина" } else { "Выключено" }, Some(dnd)) { set_flag("DND", !dnd); }
        let cur = self.schemes.iter().position(|s| s.active);
        let name = cur.map(|i| self.schemes[i].name.clone()).unwrap_or_else(|| "Питание".into());
        if Self::tile(ui, c2, r1, tw, Ic::Power, "Питание", &name, if self.schemes.len() > 1 { Some(false) } else { None }) {
            let next = cur.map(|i| (i + 1) % self.schemes.len()).unwrap_or(0);
            if crate::settings::sysopts::set_scheme(&self.schemes[next].guid) { for (i, s) in self.schemes.iter_mut().enumerate() { s.active = i == next; } }
        }
        let mut cy = y + 186.0;
        if icon_button(ui, x + 12.0, cy + 4.0, 36.0, if self.muted || self.vol < 0.01 { Ic::Mute } else { Ic::Speaker(2) }, p.ink) {
            self.muted = !self.muted;
            audio::set_mute(self.muted);
        }
        if slider(ui, 611, x + 58.0, cy + 10.0, w - 110.0, &mut self.vol) { audio::set(self.vol); self.muted = false; }
        if icon_button(ui, x + w - 46.0, cy + 4.0, 36.0, Ic::ChevRight, p.muted) {
            let (sx, sy) = { let mut rc: RECT = unsafe { std::mem::zeroed() }; unsafe { GetWindowRect(ui.hwnd, &mut rc); } ((rc.left + rc.right) / 2, rc.bottom) };
            host::later(move || { close(); open(Kind::Vol, sx, sy); });
        }
        cy += 44.0;
        if crate::sys::quick::brightness().is_some() {
            icon(ui.c, Ic::Sun, x + 20.0, cy + 12.0, 20.0, p.ink);
            let before = self.bright;
            slider(ui, 612, x + 58.0, cy + 10.0, w - 110.0, &mut self.bright);
            if (before - self.bright).abs() > 0.001 && !ui.inp.down { crate::sys::quick::set_brightness((self.bright * 100.0) as u32); }
            if ui.inp.released && ui.inp.active == 612 { crate::sys::quick::set_brightness((self.bright * 100.0) as u32); }
            cy += 44.0;
        }
        cy += 10.0;
        ui.c.rrect(x + 12.0, cy, w - 24.0, 56.0, 14.0, p.chip);
        icon(ui.c, Ic::Clock, x + 26.0, cy + 17.0, 22.0, p.accent);
        match super::remind::nearest() {
            Some((left, _, _)) => {
                ui.c.text(F::Extra, 16.0, x + 58.0, cy + 26.0, p.ink, &super::remind::fmt_left(left));
                ui.c.text(F::Medium, 12.0, x + 58.0, cy + 44.0, p.muted, "до ближайшего напоминания");
            }
            None => {
                ui.c.text(F::Bold, 14.0, x + 58.0, cy + 26.0, p.ink, "Таймер и помидор");
                ui.c.text(F::Medium, 12.0, x + 58.0, cy + 44.0, p.muted, "Mimi напомнит о деле или перерыве");
            }
        }
        if button(ui, x + w - 108.0, cy + 11.0, 90.0, 34.0, "Открыть", Btn::Soft) {
            let (sx, sy) = { let mut rc: RECT = unsafe { std::mem::zeroed() }; unsafe { GetWindowRect(ui.hwnd, &mut rc); } ((rc.left + rc.right) / 2, rc.bottom) };
            host::later(move || { close(); open(Kind::Timer, sx, sy); });
        }
        let fy = y + h - 48.0;
        if let Some((pc, ch)) = with(|s| s.batt) {
            icon(ui.c, Ic::Battery(pc, ch), x + 18.0, fy + 10.0, 22.0, p.ink);
            ui.c.text(F::Bold, 13.0, x + 48.0, fy + 26.0, p.ink, &format!("{pc}%"));
        }
        if icon_button(ui, x + w - 48.0, fy + 2.0, 36.0, Ic::Gear, p.ink) { host::later(|| { close(); spawn_mimi(&["--settings"]); }); }
    }

    fn timer(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        ui.c.text(F::Extra, 15.0, x + 16.0, y + 30.0, p.ink, "Таймер и напоминания");
        let r = edit(ui, 621, &mut self.timer_text, x + 14.0, y + 44.0, w - 28.0, 40.0, "О чём напомнить (необязательно)", Some(Ic::Pencil));
        let presets: [(&str, i64); 5] = [("5 мин", 300), ("10 мин", 600), ("15 мин", 900), ("30 мин", 1800), ("1 час", 3600)];
        let bw = (w - 28.0 - 4.0 * 6.0) / 5.0;
        for (i, (t, secs)) in presets.iter().enumerate() {
            if button(ui, x + 14.0 + i as f32 * (bw + 6.0), y + 94.0, bw, 34.0, t, Btn::Soft) || (i == 0 && r.submit) {
                let txt = self.timer_text.text.clone();
                let secs = *secs;
                host::later(move || { super::remind::add_timer(secs, &txt); close(); });
            }
        }
        if button(ui, x + 14.0, y + 136.0, w - 28.0, 36.0, "Помидор: 25 минут работы, 5 отдыха", Btn::Primary) { host::later(|| { super::remind::pomodoro(); close(); }); }
        let mut cy = y + 186.0;
        let now = super::remind::now_unix();
        for rm in super::remind::list() {
            let label = match rm.kind { super::remind::Kind::Work(n) => format!("Помидор {n}: работа"), super::remind::Kind::Break(_) => "Перерыв".into(), _ => if rm.text.is_empty() { "Таймер".into() } else { rm.text.clone() } };
            ui.c.rrect(x + 8.0, cy, w - 16.0, 46.0, 12.0, p.chip);
            ui.c.text(F::Extra, 14.0, x + 20.0, cy + 29.0, p.accent, &super::remind::fmt_left((rm.end - now).max(0)));
            ui.c.text_fit(F::Semi, 13.0, x + 92.0, cy + 29.0, w - 150.0, p.ink, &label);
            if icon_button(ui, x + w - 48.0, cy + 7.0, 32.0, Ic::Close, p.muted) { let id = rm.id; host::later(move || super::remind::cancel(id)); }
            cy += 52.0;
        }
        // на экране только секунды: чаще двух раз в секунду рисовать нечего
        ui.animate_slow();
    }

    /// заряд мыши, клавиатуры, наушников: выбранное крупно, остальные строками ниже
    fn periph(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, id: &str) {
        let p = ui.p;
        let list = with(|s| s.periph.clone());
        let Some(d) = list.iter().find(|d| d.id == id) else {
            ui.c.text(F::Extra, 15.0, x + 20.0, y + 36.0, p.ink, "Устройство отключилось");
            ui.c.text(F::Medium, 13.0, x + 20.0, y + 58.0, p.muted, "Когда вернётся, заряд снова появится в доке.");
            return;
        };
        let tint = |d: &crate::sys::periph::Dev| if d.low() { p.danger } else { p.ink };
        let f = ui.anim(0x9E21, d.frac(), 0.09);
        charge_ring(ui.c, x + 58.0, y + 60.0, 36.0, 3.0, f, super::dock::periph_icon(d.kind), 34.0, tint(d), d.plugged().then_some(p.glass.a(255)));
        let tx = x + 112.0;
        ui.c.text_fit(F::Bold, 14.0, tx, y + 36.0, x + w - 16.0 - tx, p.muted, &d.name);
        let t = d.level_text();
        let big = if ui.c.text_width(F::Extra, 34.0, &t) < x + w - 16.0 - tx { 34.0 } else { 26.0 };
        ui.c.text_fit(F::Extra, big, tx - 1.0, y + 72.0, x + w - 16.0 - tx, tint(d), &t);
        ui.c.text(F::Medium, 12.0, tx, y + 92.0, p.faint.mix(p.muted, 0.6), &d.when_text(super::remind::now_unix()));
        let (a, b) = d.left_text();
        ui.c.rrect(x + 12.0, y + 116.0, w - 24.0, 52.0, 14.0, p.chip);
        icon(ui.c, if d.plugged() { Ic::Bolt } else { Ic::Clock }, x + 26.0, y + 132.0, 20.0, p.accent);
        if b.is_empty() { ui.c.text_fit(F::Bold, 14.0, x + 58.0, y + 147.0, w - 84.0, p.ink, &a); } else {
            ui.c.text_fit(F::Bold, 14.0, x + 58.0, y + 138.0, w - 84.0, p.ink, &a);
            ui.c.text_fit(F::Medium, 12.0, x + 58.0, y + 156.0, w - 84.0, p.muted, &b);
        }
        let mut cy = y + 180.0;
        // устройство могло добавиться, пока окно открыто: лишняя строка не помещается
        if list.len() < 2 || cy + 60.0 > y + h { return; }
        ui.c.rect(x + 16.0, cy, w - 32.0, 1.0, p.line);
        cy += 7.0;
        for o in list.iter().filter(|o| o.id != id) {
            if cy + 48.0 > y + h { break; }
            if ui.hover(x + 8.0, cy, w - 16.0, 48.0) { ui.c.rrect(x + 8.0, cy, w - 16.0, 48.0, 12.0, p.hover); ui.cursor(Cursor::Hand); }
            charge_ring(ui.c, x + 34.0, cy + 24.0, 14.5, 1.8, o.frac(), super::dock::periph_icon(o.kind), 16.0, tint(o), o.plugged().then_some(p.glass.a(255)));
            let lt = o.level_text();
            let lw = ui.c.text_width(F::Extra, 14.0, &lt);
            ui.c.text_fit(F::Semi, 14.0, x + 62.0, cy + 29.0, w - 62.0 - 34.0 - lw, p.ink, &o.name);
            ui.c.text_right(F::Extra, 14.0, x + w - 22.0, cy + 29.0, tint(o), &lt);
            if ui.clicked(x + 8.0, cy, w - 16.0, 48.0) { self.kind = Kind::Periph(o.id.clone()); ui.animate(); }
            cy += 50.0;
        }
    }

    fn power(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        let (pc, ch) = crate::sys::power::battery().unwrap_or((0, false));
        ui.c.text(F::Extra, 28.0, x + 18.0, y + 48.0, p.ink, &format!("{pc}%"));
        ui.c.text(F::Semi, 13.0, x + 20.0, y + 70.0, p.muted, if ch { "Заряжается" } else { "От батареи" });
        progress(ui.c, x + 18.0, y + 86.0, w - 36.0, 10.0, pc as f32 / 100.0, p.line, if pc < 20 && !ch { p.danger } else { p.ok });
        if button(ui, x + 12.0, y + 106.0, w - 24.0, 34.0, "Электропитание", Btn::Soft) { host::later(|| { close(); shell_open("powercfg.cpl", None, None, None); }); }
    }
}

impl View for Popup {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(close); }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let (x, y, w, h) = (PAD, PAD, ui.w - PAD * 2.0, ui.h - PAD * 2.0);
        ui.c.shadow(x, y, w, h, 20.0, 14.0, p.shadow, if p.dark { 160 } else { 70 });
        ui.c.rrect(x, y, w, h, 20.0, p.glass);
        ui.c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 20.0, 1.0, if p.dark { Rgba(255, 255, 255, 20) } else { Rgba(74, 47, 40, 24) });
        match self.kind.clone() {
            Kind::AppMenu { .. } => self.app_menu(ui, x, y, w),
            Kind::Tray => self.tray(ui, x, y, w),
            Kind::Net => self.net(ui, x, y, w, h),
            Kind::Vol => self.vol(ui, x, y, w, h),
            Kind::Calendar => self.calendar(ui, x, y, w),
            Kind::Power => self.power(ui, x, y, w),
            Kind::Quick => self.quick(ui, x, y, w, h),
            Kind::Timer => self.timer(ui, x, y, w),
            Kind::Periph(id) => self.periph(ui, x, y, w, h, &id),
        }
        if ui.key(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE) { host::later(close); }
        if ui.inp.pressed && !ui.inside(x, y, w, h) { host::later(close); }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id == 7 && matches!(self.kind, Kind::Net) {
            if self.has_wifi { self.wifi = net::wifi_list(); }
            super::refresh_status();
            if self.msg.starts_with("Подключаюсь") || self.msg.starts_with("Отключаюсь") {
                if with(|s| s.net.link != net::Link::None) || self.msg.starts_with("Отключаюсь") { self.msg.clear(); }
            }
            host::later(|| host::redraw(with(|s| s.dock)));
            return true;
        }
        false
    }

    fn activated(&mut self, _hwnd: HWND, active: bool) {
        // закрыть, только если за это время не открыли другой попап (щелчок по соседнему значку дока)
        if !active && host::now() - self.shown_at > 0.3 {
            let at = self.shown_at;
            host::later(move || {
                let h = with(|s| s.popup);
                if host::with_view(h, |v| unsafe { &*(v as *mut dyn View as *mut Popup) }.shown_at == at).unwrap_or(false) { close(); }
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
        use crate::sys::periph::{self, Level, Power};
        let all = periph::sample();
        let mut one = all[1].clone();
        one.left = None;
        let mut charging = all[2].clone();
        charging.power = Power::Charging;
        let mut asleep = all[0].clone();
        (asleep.level, asleep.asleep, asleep.at) = (Level::About(55), true, asleep.at - 1500);
        for (dark, th) in [(false, "light"), (true, "dark")] {
            host::set_dark(dark);
            for (name, v, id) in [("1", vec![one.clone()], "m"), ("1c", vec![charging.clone()], "h"), ("1s", vec![asleep.clone()], "k"), ("4", all.clone(), "k"), ("4low", all.clone(), "h"), ("4pad", all.clone(), "g"), ("gone", vec![], "g")] {
                let kind = Kind::Periph(id.into());
                let (w, h) = size(&kind, v.len());
                super::super::fake(v);
                let mut p = blank(kind);
                host::snapshot(&mut p, w + PAD * 2.0, h + PAD * 2.0, 2.0, &format!("{dir}/charge{name}_{th}.png"), true, None);
            }
            super::super::fake(vec![]);
            for n in [1, 3, 7] {
                let list = [(r"C:\Windows\explorer.exe", "Проводник"), (r"C:\Windows\notepad.exe", "Программа с очень длинным названием, которое не помещается"), (r"C:\x\discord.exe", "Discord"), (r"C:\x\cs2.exe", "Counter-Strike 2"), (r"C:\x\a.exe", "Firefox"), (r"C:\x\b.exe", "Spotify"), (mixer::SYSTEM, "Звуки Windows")];
                let app = |(i, (path, name)): (usize, (&str, &str))| mixer::App { key: path.to_lowercase(), path: path.into(), name: name.into(), vol: [1.0, 0.35, 0.6, 0.0][i % 4], muted: i % 3 == 1 };
                let mut p = blank(Kind::Vol);
                p.fit = n;
                p.devices = ["Динамики (Realtek)", "Наушники (USB)"].iter().enumerate().map(|(i, d)| audio::Device { id: i.to_string(), name: d.to_string(), default: i == 0 }).collect();
                p.mixer = Some(mixer::Mixer::fake(list.into_iter().enumerate().skip(7 - n).map(app).collect()));
                let (w, h) = size(&Kind::Vol, 2);
                host::snapshot(&mut p, w + PAD * 2.0, h + apps_h(n) + PAD * 2.0, 2.0, &format!("{dir}/vol{n}_{th}.png"), true, None);
            }
        }
    }
}
