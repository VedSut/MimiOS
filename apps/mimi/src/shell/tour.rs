//! Экскурсия при первом входе: Mimi по шагам показывает док, Пуск и поиск, быстрые настройки,
//! часы с уведомлениями, горячие клавиши, себя и Mimi Store.
//!
//! Окно на весь экран: затемнение с «окошком» над тем, о чём речь. Сквозь окошко щелчки проходят
//! к доку, так что показанное можно сразу попробовать. Запустить снова: поиск «экскурсия».

use super::with;
use crate::art::Pose;
use crate::gfx::{Rgba, F};
use crate::host::{self, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
enum Spot { None, Dock(&'static str), Pet }

struct Step { spot: Spot, pose: Pose, title: &'static str, body: &'static str, keys: &'static [(&'static str, &'static str)] }

const STEPS: &[Step] = &[
    Step { spot: Spot::None, pose: Pose::Hello, title: "Привет! Я Mimi",
        body: "Это MimiOS: лёгкая Windows, в которой я помогаю. Давай покажу, что тут где. Это займёт минуту.", keys: &[] },
    Step { spot: Spot::Dock("apps"), pose: Pose::Happy, title: "Док",
        body: "Здесь закреплённые и открытые программы. Правая кнопка по значку: закрепить, открыть ещё одно окно, закрыть. Заиграет музыка — рядом появится плеер.", keys: &[] },
    Step { spot: Spot::Dock("start"), pose: Pose::Work, title: "Пуск и поиск",
        body: "Нажми Win или Alt+Пробел и просто пиши: программы, файлы, настройки. Считаю примеры и ставлю таймеры: «таймер 10», «напомни через час позвонить».", keys: &[] },
    Step { spot: Spot::Dock("status"), pose: Pose::Happy, title: "Быстрые настройки",
        body: "Значки сети и звука открывают Wi-Fi, Bluetooth, громкость, ночной свет и «Не беспокоить».", keys: &[] },
    Step { spot: Spot::Dock("clock"), pose: Pose::Sit, title: "Часы и уведомления",
        body: "Щелчок по часам: календарь и всё, о чём я напоминала. Пропущенное, пока ты играл, тоже там.", keys: &[] },
    Step { spot: Spot::None, pose: Pose::Work, title: "Горячие клавиши", body: "", keys: &[
        ("Win", "поиск и Пуск"), ("Alt+Tab", "переключить окна"), ("Win+Tab", "окна и рабочие столы"),
        ("Win+R", "запустить что угодно"), ("Win+V", "история буфера обмена"),
        ("Win+Shift+S", "снимок экрана"), ("Win+G", "панель поверх игры"), ("Win+E", "Mimi Files"),
    ] },
    Step { spot: Spot::None, pose: Pose::Sit, title: "Окна по местам",
        body: "Перетащи окно к краю экрана: я предложу половины, трети и четверти. Отпустишь у самого края — окно займёт половину.", keys: &[] },
    Step { spot: Spot::Pet, pose: Pose::Happy, title: "А это снова я",
        body: "Я живу на рабочем столе. Щёлкни меня, перетащи или нажми правой кнопкой: там таймер, настройки и «уйти поспать».", keys: &[] },
    Step { spot: Spot::None, pose: Pose::Hello, title: "Программы и настройки",
        body: "Браузеры, мессенджеры и игры ставятся в один щелчок из Mimi Store. Всё, что я выключила ради скорости, включается обратно в Mimi Settings.", keys: &[] },
];

pub struct Tour { step: usize, entered: f64, voiced: usize }

thread_local! { static WIN: std::cell::Cell<HWND> = const { std::cell::Cell::new(std::ptr::null_mut()) }; }

thread_local! { static CALM: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }

/// раз в секунду из дока: при первом входе показать экскурсию, когда экран первой настройки
/// закрыт и прошло 8 спокойных секунд (успело прозвучать приветствие)
pub fn tick() {
    if CALM.with(|c| c.get()) == u32::MAX { return; }
    if flag("TourDone", false) { CALM.with(|c| c.set(u32::MAX)); return; }
    let busy = unsafe { !FindWindowW(wide("MimiSetupWnd").as_ptr(), std::ptr::null()).is_null() } || with(|s| s.fullscreen);
    let n = if busy { 0 } else { CALM.with(|c| c.get()) + 1 };
    CALM.with(|c| c.set(n));
    if n >= 8 { CALM.with(|c| c.set(u32::MAX)); start(); }
}

/// окно экскурсии, если открыто (питомец держится под ним)
pub fn window() -> Option<HWND> { let h = WIN.with(|w| w.get()); if h.is_null() { None } else { Some(h) } }

pub fn start() {
    let old = WIN.with(|w| w.get());
    if !old.is_null() { return; }
    super::start::hide();
    super::popup::close();
    let mut sp = Spec::layered("MimiTour");
    sp.noactivate = false;
    let h = host::create(sp, Box::new(Tour { step: 0, entered: host::now(), voiced: usize::MAX }));
    WIN.with(|w| w.set(h));
    let m = primary_monitor();
    unsafe { SetWindowPos(h, HWND_TOPMOST, m.left, m.top, m.right - m.left, m.bottom - m.top, SWP_NOACTIVATE); }
    host::show(h, true);
    host::force_foreground(h);
}

fn finish() {
    set_flag("TourDone", true);
    let h = WIN.with(|w| w.replace(std::ptr::null_mut()));
    if !h.is_null() { unsafe { DestroyWindow(h); } }
    if flag("PhoneFirst", false) { set_flag("PhoneFirst", false); super::phone::open(); }
}

/// прямоугольник подсветки в dp окна экскурсии
fn spot_rect(sp: Spot, hwnd: HWND) -> Option<(f32, f32, f32, f32)> {
    let rc = match sp {
        Spot::None => return None,
        Spot::Dock(w) => super::dock::spot(w)?,
        Spot::Pet => {
            let p = with(|s| s.pet);
            if p.is_null() || !host::visible(p) { return None; }
            let mut r: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(p, &mut r); }
            // окно питомца выше самой Mimi (место под реплику): подсвечиваем нижние две трети
            r.bottom -= (r.bottom - r.top) * 18 / 100;
            r.top += (r.bottom - r.top) / 3;
            r
        }
    };
    let s = host::dpi_scale(hwnd);
    let mut me: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(hwnd, &mut me); }
    let pad = 8.0;
    Some(((rc.left - me.left) as f32 / s - pad, (rc.top - me.top) as f32 / s - pad, (rc.right - rc.left) as f32 / s + pad * 2.0, (rc.bottom - rc.top) as f32 / s + pad * 2.0))
}

impl Tour {
    fn go(&mut self, to: usize) {
        if to >= STEPS.len() { host::later(finish); return; }
        self.step = to;
        self.entered = host::now();
    }
}

impl View for Tour {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let st = &STEPS[self.step];
        if self.voiced != self.step {
            self.voiced = self.step;
            crate::sounds::play(&format!("tour_{}", self.step + 1));
        }
        let fade = ui.appear(0x7041_0000, 0.3);
        let target = spot_rect(st.spot, ui.hwnd);
        // окошко плавно переезжает от шага к шагу; без цели — схлопывается в центр
        let (tx, ty, tw, th) = target.unwrap_or((ui.w / 2.0, ui.h / 2.0, 0.0, 0.0));
        let hx = ui.anim_from(0x7041_0001, tx, tx, 0.08);
        let hy = ui.anim_from(0x7041_0002, ty, ty, 0.08);
        let hw = ui.anim_from(0x7041_0003, tw, tw, 0.08);
        let hh = ui.anim_from(0x7041_0004, th, th, 0.08);
        let dim = Rgba(36, 20, 16, ((if p.dark { 150.0 } else { 118.0 }) * fade) as u8);
        if hw > 2.0 && hh > 2.0 {
            ui.c.fill_except(hx, hy, hw, hh, 22.0, dim);
            ui.c.rrect_stroke(hx - 3.0, hy - 3.0, hw + 6.0, hh + 6.0, 25.0, 3.0, p.accent.a((230.0 * fade) as u8));
        } else {
            ui.c.rect(0.0, 0.0, ui.w, ui.h, dim);
        }

        // карточка: над подсветкой или по центру
        let cw = 470.0;
        let rows = st.keys.len() as f32;
        let body_lines = ui.c.wrap(F::Medium, 14.5, st.body, cw - 196.0);
        let ch = (if st.keys.is_empty() { 96.0 + body_lines.len() as f32 * 21.0 } else { 70.0 + rows * 34.0 } + 74.0).max(214.0);
        let (cx, cy) = match target {
            Some((x, y, w, _)) => ((x + w / 2.0 - cw / 2.0).clamp(24.0, ui.w - cw - 24.0), (y - ch - 26.0).max(24.0)),
            None => ((ui.w - cw) / 2.0, (ui.h - ch) / 2.0 - 40.0),
        };
        let t = ((host::now() - self.entered) as f32 / 0.32).clamp(0.0, 1.0);
        let k = host::ease_out(t) * fade;
        if t < 1.0 { ui.animate(); }
        let cy = cy + (1.0 - k) * 18.0;
        ui.c.shadow(cx, cy, cw, ch, 24.0, 20.0, p.shadow, (if p.dark { 170.0 } else { 90.0 } * k) as u8);
        ui.c.rrect(cx, cy, cw, ch, 24.0, p.card.a((255.0 * k) as u8));
        // Mimi слева, «выглядывает» из карточки
        let art_h = 168.0;
        let img = crate::art::get(st.pose);
        let aw = art_h * img.w() as f32 / img.h() as f32;
        ui.c.rrect(cx + 16.0, cy + 16.0, 150.0, ch - 32.0, 18.0, p.chip.a((255.0 * k) as u8));
        ui.c.image(&img, cx + 16.0 + (150.0 - aw.min(150.0)) / 2.0, cy + ch - 16.0 - art_h * (aw.min(150.0) / aw), aw.min(150.0), art_h * (aw.min(150.0) / aw), k);
        let x = cx + 186.0;
        let tw = cw - 186.0 - 22.0;
        // точки шагов вверху
        let mut dx = x;
        for i in 0..STEPS.len() {
            let on = i == self.step;
            let dw = if on { 20.0 } else { 8.0 };
            ui.c.rrect(dx, cy + 26.0, dw, 8.0, 4.0, if on { p.accent } else if i < self.step { p.accent.a(110) } else { p.line });
            dx += dw + 6.0;
        }
        ui.c.text_fit(F::Extra, 20.0, x, cy + 62.0, tw, p.ink, st.title);
        let mut ly = cy + 90.0;
        if st.keys.is_empty() {
            for l in &body_lines { ui.c.text(F::Medium, 14.5, x, ly, p.muted, l); ly += 21.0; }
        } else {
            ly -= 10.0;
            for (key, what) in st.keys {
                badge(ui.c, x, ly, key, p.chip, p.ink);
                ui.c.text_fit(F::Medium, 13.5, x + 126.0, ly + 17.0, tw - 126.0, p.muted, what);
                ly += 34.0;
            }
        }
        let n = STEPS.len();
        let last = self.step + 1 == n;
        let by = cy + ch - 52.0;
        let mut next = button(ui, cx + cw - 22.0 - 112.0, by, 112.0, 40.0, if last { "Готово" } else { "Дальше" }, Btn::Primary);
        let mut skip = false;
        let mut back = false;
        if last {
            if button(ui, cx + cw - 22.0 - 112.0 - 8.0 - 128.0, by, 128.0, 40.0, "Mimi Store", Btn::Soft) {
                host::later(|| { spawn_mimi(&["--store"]); });
                next = true;
            }
        } else if self.step == 0 {
            skip = button(ui, cx + cw - 22.0 - 112.0 - 8.0 - 112.0, by, 112.0, 40.0, "Пропустить", Btn::Ghost);
        } else {
            back = button(ui, cx + cw - 22.0 - 112.0 - 8.0 - 86.0, by, 86.0, 40.0, "Назад", Btn::Ghost);
        }
        if ui.key(VK_RETURN) || ui.key(VK_RIGHT) || ui.key(VK_SPACE) { next = true; }
        if ui.key(VK_LEFT) && self.step > 0 { back = true; }
        if ui.key(VK_ESCAPE) { skip = true; }
        if skip { host::later(finish); }
        else if next { let s = self.step + 1; self.go(s); ui.animate(); }
        else if back { let s = self.step - 1; self.go(s); ui.animate(); }
        // пока подсвечен док, следить за ним (значки могут сдвинуться)
        if target.is_some() { host::set_timer(ui.hwnd, 1, 250); }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool { id == 1 }

    fn dismiss(&mut self, _hwnd: HWND) { host::later(finish); }
}
