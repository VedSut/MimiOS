//! Док снизу по центру: Пуск, закреплённые и открытые приложения, раскладка, трей, сеть, звук, батарея, часы.

use super::apps::{draw_icon, IconSrc, MimiApp};
use super::{preview::{self, fnv}, hook, popup, start, with};
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::Loader;
use crate::sys::{net::Link, periph};
use crate::util::*;
use crate::widgets::{icon, Ic};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const PILL_H: f32 = 68.0;
pub const MARGIN: f32 = 10.0;
pub const TIP_ZONE: f32 = 72.0;
/// на сколько dp растёт значок прямо под курсором
const MAG: f32 = 14.0;
pub const WIN_H: f32 = PILL_H + MARGIN + TIP_ZONE;
const ICON: f32 = 36.0;
const CELL: f32 = 52.0;
/// поля вокруг светлого ряда приложений
const PAD: f32 = 6.0;
const TRAY_R: f32 = 20.0;
/// плеер: обложка, название, три кнопки
const MEDIA_W: f32 = 268.0;

#[derive(Clone, Debug, PartialEq)]
enum Kind { Start, App(usize), Sep, Media, Lang, Tray, Net, Vol, Batt, Periph(usize), Clock }

#[derive(Clone)]
struct AppItem { key: String, name: String, icon: IconSrc, wins: Vec<isize>, pinned: bool, active: bool, flash: bool, drop: bool }

pub struct Dock {
    ld: Loader,
    shellhook: u32,
    taskbar_created: u32,
    theme_msg: u32,
    last_min: u16,
    pill: (f32, f32, f32, f32),
    anchors: Vec<(Kind, f32, f32)>,
    /// запущенные щелчком приложения: значок подпрыгивает, пока не появится окно
    launch: Vec<(String, f64)>,
    hovered: Option<(String, Vec<isize>)>,
    /// приложение, на котором нажали кнопку мыши: сдвинули — начинается перенос
    press: Option<super::drag::Item>,
}

pub fn create() -> HWND {
    let mut sp = Spec::layered("MimiDock");
    sp.title = "MimiOS Dock";
    let v = Dock { ld: Loader::new(std::ptr::null_mut()), shellhook: 0, taskbar_created: 0, theme_msg: theme_msg(), last_min: 99, pill: (0.0, 0.0, 0.0, 0.0), anchors: Vec::new(), press: None, launch: Vec::new(), hovered: None };
    let h = host::create(sp, Box::new(v));
    host::with_view(h, |_| ());
    unsafe {
        let sh = RegisterWindowMessageW(wide("SHELLHOOK").as_ptr());
        let tc = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        RegisterShellHookWindow(h);
        DOCK_MSGS.with(|m| *m.borrow_mut() = (sh, tc));
    }
    place(h);
    let s = host::dpi_scale(h);
    super::appbar_register(h, reserve(s));
    host::set_timer(h, 1, 2000);
    host::set_timer(h, 2, 1000);
    load_flags();
    host::set_timer(h, 9, 100);
    host::show(h, false);
    set_top(h, false);
    super::drag::register(h);
    h
}

/// игра закончилась: Mimi спросит, как оно, а после долгой предложит перерыв. Свёрнутая игра — ещё не конец
fn after_game() {
    let Some((false, min)) = super::focus::game_event() else { return };
    if min < 10 || !flag("PetReact", true) || super::try_with(|s| s.fullscreen).unwrap_or(false) { return; }
    let n = super::notify::unread();
    let news = if n > 0 { format!(" Пока вас не было: {}.", plural(n, "уведомление", "уведомления", "уведомлений")) } else { String::new() };
    if min >= 120 {
        crate::pet::play(crate::scene::Scene::Cocoa, 25.0, &format!("Мы играли {}. Сделаем перерыв?{news}", crate::sys::diary::fmt_min(min as u32)));
    } else {
        let lines = ["Как игра? Победили?", "С возвращением из игры!", "Ну что, выиграли?"];
        crate::pet::play(crate::scene::Scene::Cheer, 5.0, &format!("{}{news}", lines[rand_u32() as usize % lines.len()]));
    }
}

thread_local! { static DOCK_MSGS: std::cell::RefCell<(u32, u32)> = const { std::cell::RefCell::new((0, 0)) }; }

/// размер дока из настроек: 0,8…1,3
pub fn zoom() -> f32 { setting("DockSize").and_then(|s| s.parse::<f32>().ok()).map(|v| v / 100.0).unwrap_or(1.0).clamp(0.8, 1.3) }

/// док на больших экранах не увеличивается вместе с окнами: его размер задаёт ползунок в настройках
fn base_k(h: HWND) -> f32 { host::hi_res(unsafe { GetDpiForWindow(h) }) }

/// высота дока от низа экрана в точках экрана
pub fn height() -> i32 { let h = with(|s| s.dock); ((PILL_H + MARGIN) * host::dpi_scale(h)) as i32 }

// ------------------------------------------------------------------ док уступает место развёрнутому окну

#[derive(Clone, Copy, Default)]
struct Away {
    /// есть развёрнутое окно: место под доком отдано ему
    on: bool,
    /// док сейчас выехал поверх окна
    peek: bool,
    left_at: f64,
    /// Windows сообщила о программе на весь экран
    rude: bool,
    /// обычное окно лежит на доке
    covered: bool,
    /// док поднят над всеми окнами
    top: bool,
}

thread_local! { static AWAY: std::cell::Cell<Away> = const { std::cell::Cell::new(Away { on: false, peek: false, left_at: 0.0, rude: false, covered: false, top: false }) }; }

fn away() -> Away { AWAY.with(|a| a.get()) }

/// док спрятан за нижний край
pub fn hidden() -> bool { let a = away(); a.on && !a.peek }

/// сколько места внизу держать для дока
fn reserve(s: f32) -> i32 { if away().on { 0 } else { ((PILL_H + MARGIN + 6.0) * s) as i32 } }

/// обычное окно, развёрнутое кнопкой: на экране без полосы внизу Windows принимает его за игру
pub(crate) fn plain_max(h: HWND) -> bool { unsafe { IsZoomed(h) != 0 && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION } }

fn set_full(full: bool) {
    let was = with(|s| s.fullscreen);
    if was == full { return; }
    with(|s| s.fullscreen = full);
    let (d, pet) = with(|s| (s.dock, s.pet));
    if full { host::hide(d); if !pet.is_null() { host::hide(pet); } } else { host::show(d, false); if !pet.is_null() { host::show(pet, false); } }
}

fn check_full() {
    // свои окна на весь экран (экскурсия, снимок экрана) — не игра
    let fg = unsafe { GetForegroundWindow() };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, &mut pid); }
    let own = pid == unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
    set_full(away().rude && !own && !plain_max(fg) && (screen_filler(fg) || screen_filler(in_middle())));
}

/// Проводник говорит, когда программа заняла экран, но о конце сообщает не всегда: игру свернули или она сменила окно
/// на старте, а док остался бы спрятан. Поэтому сверяемся с тем, что на экране на самом деле
/// Shell_LightDismissOverlay — невидимая подложка системных окошек вроде Win+P
fn screen_filler(h: HWND) -> bool { !h.is_null() && !["WorkerW", "Progman", "Shell_LightDismissOverlay"].iter().any(|c| super::hook::class_is(h, c)) && super::focus::fills(h) }

/// окно посреди основного монитора: игра видна, даже когда щёлкнули по другому монитору
fn in_middle() -> HWND {
    let m = primary_monitor();
    unsafe { GetAncestor(WindowFromPoint(POINT { x: (m.left + m.right) / 2, y: (m.top + m.bottom) / 2 }), GA_ROOT) }
}

/// какие окна заходят на пилюлю дока
fn on_pill(hwnd: HWND) -> Vec<isize> {
    let Some((x, _, w, _)) = host::with_view(hwnd, |v| unsafe { &*(v as *mut dyn View as *mut Dock) }.pill) else { return Vec::new() };
    let (m, s) = (primary_monitor(), host::dpi_scale(hwnd));
    let (l, r) = (m.left + (x * s) as i32, m.left + ((x + w) * s) as i32);
    let (t, b) = (m.bottom - ((PILL_H + MARGIN) * s) as i32, m.bottom - (MARGIN * s) as i32);
    super::try_with(|s| s.wins.iter().filter(|w| !w.minimized).map(|w| w.hwnd).collect::<Vec<_>>()).unwrap_or_default().into_iter().filter(|&h| unsafe {
        let mut q: RECT = std::mem::zeroed();
        IsWindowVisible(h as HWND) != 0 && GetWindowRect(h as HWND, &mut q) != 0 && q.left < r && q.right > l && q.top < b && q.bottom > t
    }).collect()
}

/// Win+D поднял рабочий стол над окнами, а вместе с ними и над доком
fn desk_raised(dock: HWND, wins: &[(isize, bool)]) -> bool {
    let open: Vec<isize> = wins.iter().filter(|w| !w.1).map(|w| w.0).collect();
    unsafe {
        let mut h = GetTopWindow(std::ptr::null_mut());
        while !h.is_null() {
            if if open.is_empty() { h == dock } else { open.contains(&(h as isize)) } { return false; }
            if IsWindowVisible(h) != 0 && (super::hook::class_is(h, "WorkerW") || super::hook::class_is(h, "Progman")) { return true; }
            h = GetWindow(h, GW_HWNDNEXT);
        }
    }
    false
}

/// Док — обычное окно: другие ложатся поверх. Поднимается, когда к нему тянутся, потом уходит обратно под них.
fn set_top(hwnd: HWND, top: bool) {
    let mut after = if top { HWND_TOPMOST } else { HWND_NOTOPMOST };
    if !top {
        // место — сразу под самым нижним из окон, которые на нём лежат
        let over = on_pill(hwnd);
        if !over.is_empty() {
            let mut all: Vec<HWND> = Vec::new();
            unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<HWND>)).push(h); 1 }
            unsafe { EnumWindows(Some(cb), &mut all as *mut Vec<HWND> as LPARAM); }
            if let Some(h) = all.into_iter().rev().find(|h| over.contains(&(*h as isize))) { after = h; }
        }
        // сначала снять «поверх всех»: иначе док остался бы в том же верхнем слое
        unsafe { SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }
    if after != HWND_NOTOPMOST { unsafe { SetWindowPos(hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } }
}

/// десять раз в секунду: не развернули ли окно и не подвели ли мышь к нижнему краю
fn watch(hwnd: HWND) {
    let m = primary_monitor();
    let wins: Vec<(isize, bool)> = with(|s| s.wins.iter().map(|w| (w.hwnd, w.minimized)).collect());
    let on = flag_hide() && wins.iter().any(|(h, _)| {
        let h = *h as HWND;
        unsafe {
            if IsZoomed(h) == 0 || IsIconic(h) != 0 || IsWindowVisible(h) == 0 { return false; }
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            cx > m.left && cx < m.right && cy > m.top && cy < m.bottom
        }
    });
    let was = away();
    let mut a = was;
    a.on = on;
    a.covered = !on && !on_pill(hwnd).is_empty();
    let s = host::dpi_scale(hwnd);
    let mut p: POINT = unsafe { std::mem::zeroed() };
    unsafe { GetCursorPos(&mut p); }
    let below = |px: f32| p.x >= m.left && p.x < m.right && p.y < m.bottom && p.y as f32 >= m.bottom as f32 - px;
    let busy = with(|s| [s.start, s.popup].iter().any(|h| !h.is_null() && host::visible(*h))) || super::tour::window().is_some();
    let now = host::now();
    let desk = desk_raised(hwnd, &wins);
    if !on && !a.covered && !desk { a.peek = false; }
    else if busy || desk || below(if was.peek { (PILL_H + MARGIN + 18.0) * s } else { 2.0 }) { a.peek = true; a.left_at = now; }
    else if was.peek && now - was.left_at > 0.45 { a.peek = false; }
    // под развёрнутым окном док прячется сам и выезжает поверх него
    a.top = a.on || a.peek;
    AWAY.with(|c| c.set(a));
    if a.top != was.top { set_top(hwnd, a.top); }
    if a.on != was.on { super::appbar_pos(hwnd, reserve(s)); }
    if (a.on, a.peek) != (was.on, was.peek) { host::redraw(hwnd); }
    crate::wall::watch(with(|s| s.fullscreen), desk, &wins);
    // о программах на весь экран сообщает Проводник; пока он закрыт на время игры, смотрим сами
    if super::focus::desk::gone() || crate::owndesk::here() {
        let fg = unsafe { GetForegroundWindow() };
        let full = !fg.is_null() && super::focus::fills(fg);
        AWAY.with(|c| { let mut a = c.get(); a.rude = full; c.set(a); });
        check_full();
    } else if a.rude { check_full(); }
}

fn flag_hide() -> bool { HIDE_ON.load(std::sync::atomic::Ordering::Relaxed) }
static HIDE_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub fn load_flags() { HIDE_ON.store(flag("DockHide", true), std::sync::atomic::Ordering::Relaxed); }

pub fn place(h: HWND) {
    host::set_zoom(h, zoom() / base_k(h));
    let m = primary_monitor();
    let s = host::dpi_scale(h);
    let hh = (WIN_H * s) as i32;
    unsafe {
        SetWindowPos(h, std::ptr::null_mut(), m.left, m.bottom - hh, m.right - m.left, hh, SWP_NOACTIVATE | SWP_NOZORDER);
    }
}

/// размер в настройках поменялся: переставить док и полосу под ним
pub fn resize() {
    let h = with(|s| s.dock);
    let was = host::dpi_scale(h);
    host::set_zoom(h, zoom() / base_k(h));
    let s = host::dpi_scale(h);
    if (was - s).abs() < 0.001 { return; }
    place(h);
    super::appbar_pos(h, reserve(s));
}

/// пилюля дока на экране в пикселях: (левый край, верх, правый край); None — док скрыт
pub fn pill_screen() -> Option<(f32, f32, f32)> {
    let h = super::try_with(|s| s.dock)?;
    if h.is_null() || !host::visible(h) || hidden() || (away().covered && !away().peek) || super::try_with(|s| s.fullscreen).unwrap_or(false) { return None; }
    let s = host::dpi_scale(h);
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(h, &mut rc); }
    let (px, py, w, _) = host::with_view(h, |v| unsafe { &*(v as *mut dyn View as *mut Dock) }.pill)?;
    if w <= 0.0 { return None; }
    Some((rc.left as f32 + px * s, rc.top as f32 + py * s, rc.left as f32 + (px + w) * s))
}

/// экранные координаты верхней кромки дока над элементом (для всплывающих окон)
fn anchor_screen(h: HWND, x_dp: f32, pill_top: f32) -> (i32, i32) {
    let s = host::dpi_scale(h);
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(h, &mut rc); }
    (rc.left + (x_dp * s) as i32, rc.top + (pill_top * s) as i32)
}

/// где на экране часть дока (для экскурсии): "pill", "start", "apps", "status", "clock"
pub fn spot(which: &str) -> Option<RECT> {
    let h = with(|s| s.dock);
    if h.is_null() { return None; }
    let s = host::dpi_scale(h);
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(h, &mut rc); }
    host::with_view(h, |v| {
        let d = unsafe { &*(v as *mut dyn View as *mut Dock) };
        let (px, py, pw, ph) = d.pill;
        if pw <= 0.0 { return None; }
        let xs = |k: &dyn Fn(&Kind) -> bool| -> Option<(f32, f32)> {
            let v: Vec<f32> = d.anchors.iter().filter(|a| k(&a.0)).map(|a| a.1).collect();
            if v.is_empty() { None } else { Some((v.iter().cloned().fold(f32::MAX, f32::min), v.iter().cloned().fold(f32::MIN, f32::max))) }
        };
        let (x0, x1) = match which {
            "start" => xs(&|k| *k == Kind::Start).map(|(a, b)| (a - CELL / 2.0, b + CELL / 2.0))?,
            "apps" => xs(&|k| matches!(k, Kind::App(_))).map(|(a, b)| (a - CELL / 2.0, b + CELL / 2.0))?,
            "status" => xs(&|k| matches!(k, Kind::Lang | Kind::Tray | Kind::Net | Kind::Vol | Kind::Batt | Kind::Periph(_))).map(|(a, b)| (a - 20.0, b + 20.0))?,
            "clock" => xs(&|k| *k == Kind::Clock).map(|(a, b)| (a - 40.0, b + 40.0))?,
            _ => (px, px + pw),
        };
        Some(RECT { left: rc.left + (x0 * s) as i32, top: rc.top + (py * s) as i32, right: rc.left + (x1 * s) as i32, bottom: rc.top + ((py + ph) * s) as i32 })
    }).flatten()
}

impl Dock {
    fn items(&self) -> Vec<AppItem> {
        with(|s| {
            let mut out: Vec<AppItem> = Vec::new();
            for k in &s.dock_pins {
                let app = s.apps.iter().find(|a| &a.key == k);
                let name = app.map(|a| a.name.clone()).unwrap_or_else(|| title_case(&std::path::Path::new(k).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| k.clone())));
                let icon = app.map(|a| a.icon.clone()).unwrap_or(IconSrc::Shell(k.clone()));
                out.push(AppItem { key: k.clone(), name, icon, wins: Vec::new(), pinned: true, active: false, flash: false, drop: false });
            }
            for w in &s.wins {
                let idx = out.iter().position(|i| i.key == w.key);
                let i = match idx {
                    Some(i) => i,
                    None => {
                        let app = s.apps.iter().find(|a| a.key == w.key);
                        let name = app.map(|a| a.name.clone()).unwrap_or_else(|| {
                            let stem = std::path::Path::new(&w.exe).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                            match w.key.as_str() {
                                "win:MimiDraw" => "Правка снимков".into(),
                                "win:MimiClip" => "Обрезка видео".into(),
                                "win:MimiProps" => "Свойства".into(),
                                k => if k.starts_with("uwp:") || stem.is_empty() { w.title.clone() } else { title_case(&stem) }
                            }
                        });
                        let icon = if let Some(m) = MimiApp::from_key(&w.key) { IconSrc::Mimi(m) } else if w.key == "win:MimiDraw" { IconSrc::Glyph(Ic::Pencil) } else if w.key == "win:MimiClip" { IconSrc::Glyph(Ic::Cut) } else if w.key == "win:MimiProps" { IconSrc::Glyph(Ic::Info) } else if w.key.starts_with("uwp:") || w.exe.is_empty() { IconSrc::Glyph(Ic::Apps) } else { IconSrc::Shell(w.exe.clone()) };
                        out.push(AppItem { key: w.key.clone(), name, icon, wins: Vec::new(), pinned: false, active: false, flash: false, drop: false });
                        out.len() - 1
                    }
                };
                out[i].wins.push(w.hwnd);
                if w.hwnd == s.fg { out[i].active = true; }
                if s.flash.contains(&w.hwnd) { out[i].flash = true; }
            }
            out
        })
    }

    /// вставить место под переносимый значок: среди закреплённых, по положению курсора
    fn make_room(&self, ui: &Ui, items: &mut Vec<AppItem>, it: &super::drag::Item, old: Option<AppItem>, x: i32) {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(ui.hwnd, &mut rc); }
        let mx = (x - rc.left) as f32 / host::dpi_scale(ui.hwnd);
        let pins = items.iter().filter(|i| i.pinned).count();
        // левый край ряда не зависит от того, где стоит место: ширина дока одна и та же
        let a0 = self.anchors.iter().find(|a| a.0 == Kind::App(0)).map(|a| a.1 - CELL / 2.0).unwrap_or(ui.w / 2.0);
        let slot = (((mx - a0) / CELL).floor().max(0.0) as usize).min(pins);
        super::drag::set_slot(slot);
        let mut n = old.unwrap_or(AppItem { key: it.key.clone(), name: it.name.clone(), icon: it.icon.clone(), wins: Vec::new(), pinned: true, active: false, flash: false, drop: true });
        n.drop = true;
        items.insert(slot, n);
    }

    fn click_app(&self, it: &AppItem, shift: bool) {
        let fg = with(|s| s.fg);
        if it.wins.is_empty() || shift {
            let key = it.key.clone();
            host::later(move || {
                let app = with(|s| s.apps.iter().find(|a| a.key == key).cloned());
                match app {
                    Some(a) => super::apps::launch(&a),
                    None => { shell_open(&key, None, None, None); }
                }
            });
            return;
        }
        let wins = it.wins.clone();
        host::later(move || {
            if wins.len() == 1 {
                let w = wins[0];
                if w == fg && unsafe { IsIconic(w as HWND) } == 0 { super::wins::minimize(w); } else { super::wins::activate(w); }
            } else {
                // несколько окон: по кругу, начиная со следующего за активным
                let i = wins.iter().position(|&w| w == fg).map(|i| (i + 1) % wins.len()).unwrap_or(0);
                super::wins::activate(wins[i]);
            }
            super::refresh_windows();
        });
    }
}

/// что играет: обложка, название, «назад», «пауза», «дальше»
fn media_card(ui: &mut Ui, m: &super::media::Now, x: f32, py: f32, w: f32, bg: Rgba) {
    let p = ui.p;
    let cy = py + PILL_H / 2.0;
    ui.c.rrect(x, py + PAD, w, PILL_H - PAD * 2.0, TRAY_R, bg);
    let (cs, cx0) = (42.0, x + 7.0);
    match &m.cover {
        Some(img) => ui.c.image_round(img, cx0, cy - cs / 2.0, cs, cs, 13.0),
        None => {
            ui.c.rrect(cx0, cy - cs / 2.0, cs, cs, 13.0, p.glow);
            icon(ui.c, Ic::Music, cx0 + 10.0, cy - 11.0, 22.0, p.on_accent);
        }
    }
    let bw = 32.0;
    let bx = x + w - bw * 3.0 - 8.0;
    let (tx, tw) = (cx0 + cs + 10.0, bx - cx0 - cs - 14.0);
    if m.artist.is_empty() { ui.c.text_fit(F::Bold, 13.5, tx, cy + 5.0, tw, p.ink, &m.title); } else {
        ui.c.text_fit(F::Bold, 13.5, tx, cy - 2.0, tw, p.ink, &m.title);
        ui.c.text_fit(F::Semi, 12.0, tx, cy + 15.0, tw, p.muted, &m.artist);
    }
    if ui.hover(x, py + PAD, bx - x, PILL_H - PAD * 2.0) { ui.cursor(Cursor::Hand); }
    if ui.clicked(x, py + PAD, bx - x, PILL_H - PAD * 2.0) { let a = m.app.clone(); host::later(move || super::media::show_player(&a)); }
    use super::media::Cmd;
    for (i, (ic, cmd, on)) in [(Ic::PrevTrack, Cmd::Prev, m.can_prev), (if m.playing { Ic::Pause } else { Ic::Play }, Cmd::Toggle, true), (Ic::NextTrack, Cmd::Next, m.can_next)].into_iter().enumerate() {
        let b = bx + i as f32 * bw;
        let hov = on && ui.hover(b, cy - 18.0, bw, 36.0);
        if hov { ui.c.circle(b + bw / 2.0, cy, 16.0, p.side); ui.cursor(Cursor::Hand); }
        icon(ui.c, ic, b + (bw - 20.0) / 2.0, cy - 10.0, 20.0, if on { p.ink } else { p.faint });
        if on && ui.clicked(b, cy - 18.0, bw, 36.0) { super::media::send(cmd); }
    }
}

/// значок устройства для кольца заряда
pub fn periph_icon(k: periph::Kind) -> Ic {
    match k { periph::Kind::Keyboard => Ic::Keyboard, periph::Kind::Mouse => Ic::Mouse, periph::Kind::Headset => Ic::Headset, periph::Kind::Gamepad => Ic::Gamepad, periph::Kind::Other => Ic::Bluetooth }
}

/// мягкий красный для тёмного какао: красный светлой темы на нём не виден
const LOW: Rgba = Rgba::rgb(246, 116, 110);

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    match c.next() { Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() }
}

impl View for Dock {
    fn dismiss(&mut self, _hwnd: HWND) {  }

    fn frame(&mut self, ui: &mut Ui) {
        self.ld.set_hwnd(ui.hwnd);
        let base = ui.p;
        let p = base.on_cocoa();
        ui.p = p;
        let (dock_bg, tray_bg) = base.dock();
        let mut items = self.items();
        let drag = super::drag::state();
        if let Some((it, x)) = &drag {
            // переносимый значок: освободить ему место под курсором, а со старого убрать
            let old = items.iter().position(|i| i.key == it.key).map(|i| items.remove(i));
            if let Some(x) = x { self.make_room(ui, &mut items, it, old, *x); }
        }
        let (lang, vol, netst, batt, has_tray, media) = with(|s| (s.lang.clone(), s.vol, s.net.clone(), s.batt, s.has_tray, s.media.clone()));
        // раскладка элементов
        let mut kinds: Vec<(Kind, f32)> = vec![(Kind::Start, 60.0), (Kind::Sep, PAD + 4.0)];
        for i in 0..items.len() { kinds.push((Kind::App(i), CELL)); }
        kinds.push((Kind::Sep, PAD + 4.0));
        if media.is_some() { kinds.push((Kind::Media, MEDIA_W)); kinds.push((Kind::Sep, 4.0)); }
        kinds.push((Kind::Lang, 40.0));
        if has_tray { kinds.push((Kind::Tray, 36.0)); }
        kinds.push((Kind::Net, 36.0));
        kinds.push((Kind::Vol, 36.0));
        if batt.is_some() { kinds.push((Kind::Batt, 40.0)); }
        // больше четырёх колец док бы раздули: остальные видны по щелчку
        let rings = with(|s| periph::for_dock(&s.periph, 4));
        for i in 0..rings.len() { kinds.push((Kind::Periph(i), if i + 1 == rings.len() { 44.0 } else { 40.0 })); }
        kinds.push((Kind::Clock, if with(|s| s.clock.0) { 104.0 } else { 92.0 }));
        // увеличение под курсором (как в macOS) считается по базовой раскладке, чтобы ряд не дрожал
        let base_total: f32 = kinds.iter().map(|k| k.1).sum::<f32>() + 16.0;
        let near = drag.is_none() && ui.inp.inside && ui.inp.my > ui.h - MARGIN - PILL_H - 16.0;
        let mut bx = ((ui.w - base_total) / 2.0).round() + 8.0;
        let mut grow: Vec<f32> = Vec::with_capacity(kinds.len());
        for (k, w) in &kinds {
            let key = match k { Kind::Start => Some(1u64), Kind::App(i) => Some(fnv(&items[*i].key)), _ => None };
            let g = match key {
                Some(key) => {
                    let d = (ui.inp.mx - (bx + w / 2.0)) / (CELL * 1.3);
                    ui.anim(0xD0C0_0000 ^ key, if near { MAG * (-d * d).exp() } else { 0.0 }, 0.045)
                }
                None => 0.0,
            };
            grow.push(g);
            bx += w;
        }
        let total: f32 = kinds.iter().zip(&grow).map(|(k, g)| k.1 + g).sum::<f32>() + 16.0;
        let px = ((ui.w - total) / 2.0).round();
        let slide = ui.anim(0xD0C1, if hidden() { PILL_H + MARGIN + 34.0 } else { 0.0 }, 0.055);
        let py = ui.h - MARGIN - PILL_H + slide;
        self.pill = (px, py, total, PILL_H);
        ui.c.shadow(px, py, total, PILL_H, 26.0, 14.0, Rgba::rgb(24, 12, 8), 110);
        ui.c.rrect(px, py, total, PILL_H, 26.0, dock_bg);
        // на тёмных обоях тёмный док держит тонкая светлая кромка
        if base.dark { ui.c.rrect_stroke(px + 0.5, py + 0.5, total - 1.0, PILL_H - 1.0, 26.0, 1.0, Rgba(255, 236, 228, 24)); }
        // светлый ряд приложений: растёт вместе со значками
        {
            let mut ax = px + 8.0;
            let (mut a, mut b) = (f32::MAX, 0.0f32);
            for ((k, w), g) in kinds.iter().zip(&grow) {
                if matches!(k, Kind::App(_)) { a = a.min(ax); b = b.max(ax + w + g); }
                ax += w + g;
            }
            if b > a { ui.c.rrect(a - PAD + 2.0, py + PAD, b - a + PAD * 2.0 - 4.0, PILL_H - PAD * 2.0, TRAY_R, tray_bg); }
        }
        let mut x = px + 8.0;
        let mut tip: Option<(f32, f32, String)> = None;
        let mut hovered: Option<(String, Vec<isize>, f32)> = None;
        self.anchors.clear();
        let cy = py + PILL_H / 2.0;
        let now = ui.now;
        self.launch.retain(|(k, t)| now - t < 6.0 && !items.iter().any(|it| &it.key == k && !it.wins.is_empty()));
        for (n, (k, w)) in kinds.iter().enumerate() {
            let g = grow[n];
            let (ix, iw) = (x, *w + g);
            let hov = ui.hover(ix, py + 4.0, iw, PILL_H - 8.0);
            if hov && *k != Kind::Sep { ui.cursor(Cursor::Hand); }
            self.anchors.push((k.clone(), ix + iw / 2.0, py));
            match k {
                Kind::Sep => {}
                Kind::Media => { if let Some(m) = &media { media_card(ui, m, ix, py, iw, tray_bg); } }
                Kind::Start => {
                    let s = ICON + 8.0 + g;
                    let open = host::visible(with(|s| s.start));
                    if let Some(img) = crate::icons::builtin("mimios") { ui.c.image(&img, ix + (iw - s) / 2.0, cy + (ICON + 8.0) / 2.0 - s, s, s, 1.0); }
                    if open { ui.c.ring(ix + iw / 2.0, cy + (ICON + 8.0) / 2.0 - s / 2.0, s / 2.0 + 1.5, 2.5, p.glow); }
                    if hov { tip = Some((ix + iw / 2.0, cy + (ICON + 8.0) / 2.0 - s, "Пуск".into())); }
                    if ui.clicked(ix, py, iw, PILL_H) { host::later(|| start::toggle(start::Mode::Start)); }
                }
                Kind::App(i) => {
                    let it = &items[*i];
                    if it.drop { ui.c.rrect_stroke(ix + 2.5, py + PAD + 2.5, iw - 5.0, PILL_H - PAD * 2.0 - 5.0, 17.0, 2.0, p.glow); }
                    if hov && ui.inp.pressed && !it.key.starts_with("uwp:") && !it.key.starts_with("win:") { self.press = Some(super::drag::Item { key: it.key.clone(), name: it.name.clone(), icon: it.icon.clone() }); }
                    // открытое сейчас окно обведено, остальные запущенные отмечены точкой
                    if it.active { let up = g * 0.9; ui.c.rrect_stroke(ix + 2.5, py + PAD + 2.5 - up, iw - 5.0, PILL_H - PAD * 2.0 - 5.0 + up, 17.0, 2.5, p.glow); }
                    // запуск: значок подпрыгивает, пока не откроется окно
                    let bounce = match self.launch.iter().find(|(k, _)| k == &it.key) {
                        Some((_, t)) => { ui.animate(); let e = (now - t) as f32; (e * std::f32::consts::PI * 2.4).sin().abs() * 12.0 * (1.0 - e / 6.0).max(0.0) }
                        None => 0.0,
                    };
                    let s = ICON + g;
                    let top = cy + ICON / 2.0 - if it.active || it.wins.is_empty() { 0.0 } else { 2.0 } - s - bounce;
                    draw_icon(ui.c, &mut self.ld, &it.icon, &it.name, ix + (iw - s) / 2.0, top, s, &p);
                    if !it.wins.is_empty() && !it.active {
                        let dw = if it.wins.len() > 1 { 12.0 } else { 5.0 };
                        ui.c.rrect(ix + (iw - dw) / 2.0, py + PILL_H - PAD - 7.0, dw, 4.0, 2.0, if it.flash { p.warn } else { p.glow });
                    }
                    if it.flash { ui.c.circle(ix + iw - 10.0, py + PAD + 8.0, 5.0, p.warn); }
                    if hov {
                        // у запущенного приложения вместо подсказки — превью окон
                        if it.wins.is_empty() { tip = Some((ix + iw / 2.0, top, it.name.clone())); }
                        else { hovered = Some((it.key.clone(), it.wins.clone(), ix + iw / 2.0)); }
                    }
                    if ui.clicked(ix, py, iw, PILL_H) {
                        if it.wins.is_empty() && !self.launch.iter().any(|(k, _)| k == &it.key) { self.launch.push((it.key.clone(), now)); }
                        host::later(preview::hide);
                        self.click_app(it, ui.inp.shift);
                    }
                    if ui.rclicked(ix, py, iw, PILL_H) {
                        let (sx, sy) = anchor_screen(ui.hwnd, ix + iw / 2.0, py);
                        let key = it.key.clone();
                        let wins = it.wins.clone();
                        let pinned = it.pinned;
                        host::later(move || { preview::hide(); popup::open(popup::Kind::AppMenu { key, wins, pinned }, sx, sy) });
                    }
                }
                Kind::Lang => {
                    if hov { ui.c.rrect(ix + 1.0, cy - 20.0, iw - 2.0, 40.0, 13.0, tray_bg); }
                    ui.c.text_center(F::Extra, 14.0, ix + iw / 2.0, cy + 5.0, p.ink, &lang);
                    if hov { tip = Some((ix + iw / 2.0, py, "Раскладка: Alt+Shift".into())); }
                    if ui.clicked(ix, py, iw, PILL_H) {
                        host::later(|| { super::next_lang(); std::thread::sleep(std::time::Duration::from_millis(60)); super::refresh_status(); host::redraw(with(|s| s.dock)); });
                    }
                }
                Kind::Tray | Kind::Net | Kind::Vol | Kind::Batt => {
                    if hov { ui.c.rrect(ix - 1.0, cy - 20.0, iw + 2.0, 40.0, 13.0, tray_bg); }
                    let (ic, t) = match k {
                        Kind::Tray => (Ic::ChevUp, "Значки программ".to_string()),
                        Kind::Net => match netst.link {
                            Link::Wifi(b) => (Ic::Wifi(b), format!("Wi-Fi: {}", netst.name)),
                            Link::Ethernet => (Ic::Ethernet, "Подключено по кабелю".into()),
                            Link::None => (Ic::NoNet, "Нет подключения".into()),
                        },
                        Kind::Vol => match vol {
                            Some((v, m)) if m || v < 0.01 => (Ic::Mute, "Звук выключен".into()),
                            Some((v, _)) => (Ic::Speaker(if v < 0.34 { 0 } else if v < 0.67 { 1 } else { 2 }), format!("Громкость {}%", (v * 100.0).round())),
                            None => (Ic::Mute, "Нет устройства вывода".into()),
                        },
                        _ => {
                            let (pc, ch) = batt.unwrap_or((0, false));
                            (Ic::Battery(pc, ch), format!("Батарея {pc}%{}", if ch { ", заряжается" } else { "" }))
                        }
                    };
                    icon(ui.c, ic, ix + (iw - 22.0) / 2.0, cy - 11.0, 22.0, p.ink);
                    if hov { tip = Some((ix + iw / 2.0, py, t)); }
                    if *k == Kind::Vol && hov && ui.inp.wheel != 0.0 {
                        let d = ui.inp.wheel * 0.04;
                        ui.inp.wheel = 0.0;
                        let nv = (vol.map(|v| v.0).unwrap_or(0.5) + d).clamp(0.0, 1.0);
                        crate::sys::audio::set(nv);
                        with(|s| s.vol = Some((nv, false)));
                    }
                    if ui.clicked(ix, py, iw, PILL_H) {
                        let (sx, sy) = anchor_screen(ui.hwnd, ix + iw / 2.0, py);
                        let kind = match k { Kind::Tray => popup::Kind::Tray, _ => popup::Kind::Quick };
                        host::later(move || popup::open(kind, sx, sy));
                    }
                }
                Kind::Periph(i) => {
                    let d = &rings[*i];
                    if hov { ui.c.rrect(ix - 1.0, cy - 20.0, 42.0, 40.0, 13.0, tray_bg); }
                    let f = ui.anim(0xD0C2_0000 ^ fnv(&d.id), d.frac(), 0.18);
                    let col = if d.low() { LOW } else { Rgba::rgb(255, 255, 255) };
                    crate::widgets::charge_ring(ui.c, ix + 20.0, cy, 14.5, 1.6, f, periph_icon(d.kind), 16.5, col, d.plugged().then_some(if hov { tray_bg } else { dock_bg }));
                    if hov { tip = Some((ix + 20.0, py, d.tip())); }
                    if ui.clicked(ix, py, iw, PILL_H) {
                        let (sx, sy) = anchor_screen(ui.hwnd, ix + 20.0, py);
                        let id = d.id.clone();
                        host::later(move || popup::open(popup::Kind::Periph(id), sx, sy));
                    }
                }
                Kind::Clock => {
                    if hov { ui.c.rrect(ix + 2.0, py + PAD, iw - 2.0, PILL_H - PAD * 2.0, TRAY_R, tray_bg); }
                    let st = local_time();
                    let (secs, date) = with(|s| s.clock);
                    let tm = if secs { format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond) } else { format!("{:02}:{:02}", st.wHour, st.wMinute) };
                    if date {
                        ui.c.text_center(F::Extra, 18.0, ix + iw / 2.0, cy + 1.0, p.ink, &tm);
                        let wd = ["вс", "пн", "вт", "ср", "чт", "пт", "сб"][st.wDayOfWeek as usize % 7];
                        ui.c.text_center(F::Semi, 12.0, ix + iw / 2.0, cy + 18.0, p.muted, &format!("{wd}, {} {}", st.wDay, MONTHS_GEN[(st.wMonth as usize).clamp(1, 12) - 1].chars().take(3).collect::<String>()));
                    } else {
                        ui.c.text_center(F::Extra, 19.0, ix + iw / 2.0, cy + 7.0, p.ink, &tm);
                    }
                    if hov { tip = Some((ix + iw / 2.0, py, format!("{}, {} {} {}", WEEKDAYS[st.wDayOfWeek as usize % 7], st.wDay, MONTHS_GEN[(st.wMonth as usize).clamp(1, 12) - 1], st.wYear))); }
                    if ui.clicked(ix, py, iw, PILL_H) {
                        let (sx, sy) = anchor_screen(ui.hwnd, ix + iw / 2.0, py);
                        host::later(move || popup::open(popup::Kind::Calendar, sx, sy));
                    }
                }
            }
            x += iw;
        }
        if !ui.inp.down { self.press = None; }
        if super::drag::moved(ui) { if let Some(it) = self.press.take() { super::drag::begin(ui, it, true); } }
        if drag.is_some() { tip = None; hovered = None; }
        // подсказка над элементом
        // превью окон: открыть над приложением под курсором, закрыть, когда мышь ушла
        let hv = hovered.map(|(k, w, x)| (k, w, x));
        let now_key = hv.as_ref().map(|(k, w, _)| (k.clone(), w.clone()));
        if now_key != self.hovered {
            self.hovered = now_key;
            let t = hv.map(|(key, wins, x)| { let (ax, ay) = anchor_screen(ui.hwnd, x, py); preview::Target { key, wins, ax, ay } });
            host::later(move || preview::hover(t));
        }
        if let Some((tx, top, t)) = tip {
            let w = ui.c.text_width(F::Bold, 13.0, &t) + 22.0;
            let bx = (tx - w / 2.0).clamp(4.0, ui.w - w - 4.0);
            let by = top.min(py) - 38.0;
            ui.c.shadow(bx, by, w, 30.0, 11.0, 8.0, base.shadow, 70);
            ui.c.rrect(bx, by, w, 30.0, 11.0, base.card);
            ui.c.text(F::Bold, 13.0, bx + 11.0, by + 19.5, base.ink, &t);
        }
    }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool {
        match id {
            1 => {
                super::hide_taskbar();
                host::later(|| { super::focus::tick(); after_game(); crate::wall::tick(); });
                let a = super::poll_status();
                let b = super::refresh_windows();
                let t = super::tray::any();
                let c = with(|s| { let ch = s.has_tray != t; s.has_tray = t; ch });
                periph::game(with(|s| s.fullscreen) || super::focus::in_front());
                a || b || c
            }
            2 => {
                let st = local_time();
                let _ = hwnd;
                host::later(super::remind::tick);
                host::later(super::tour::tick);
                // с секундами часы рисуются каждый раз, но дела «раз в минуту» всё равно нужны
                let secs = with(|s| s.clock.0);
                if st.wMinute != self.last_min {
                    self.last_min = st.wMinute;
                    // ночной свет по расписанию: проверять раз в минуту
                    crate::sys::quick::sync_night(false);
                    super::wall_tick();
                    crate::look::tick();
                    std::thread::spawn(crate::sys::schemes::note_rates);
                    if st.wMinute == 0 { crate::sys::update::background_check(); }
                    let full = with(|s| s.fullscreen);
                    // и свёрнутую игру не прерываем: закрытое ради неё после перезапуска само не вернулось бы
                    crate::sys::update::tick(full || super::focus::playing());
                    crate::sys::undo::tick(full || super::focus::playing());
                    crate::store::tick(full || super::focus::playing());
                    host::later(move || crate::sys::diary::tick(full));
                    true
                } else { secs }
            }
            8 => { host::kill_timer(hwnd, 8); host::later(super::gamebar::shot_now); false }
            9 => { host::later(move || watch(hwnd)); false }
            7 => { host::kill_timer(hwnd, 7); host::later(super::deskmenu::rename_tick); false }
            _ => false,
        }
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (shellhook, tc) = DOCK_MSGS.with(|m| *m.borrow());
        self.shellhook = shellhook;
        self.taskbar_created = tc;
        match msg {
            hook::MSG_START => { host::later(|| start::toggle(start::Mode::Start)); Some(0) }
            hook::MSG_SEARCH => { host::later(|| start::toggle(start::Mode::Search)); Some(0) }
            hook::MSG_FILES => { host::later(|| { spawn_mimi(&["--files"]); }); Some(0) }
            hook::MSG_SETTINGS => { host::later(|| { spawn_mimi(&["--settings"]); }); Some(0) }
            hook::MSG_ALTTAB => { let d = if wp == 2 { -1 } else { 1 }; host::later(move || super::switcher::step(d)); Some(0) }
            hook::MSG_ALTTAB_END => { let c = wp == 1; host::later(move || super::switcher::end(c)); Some(0) }
            super::media::MSG_MEDIA => { super::media::refresh(); host::later(move || host::redraw(hwnd)); Some(0) }
            periph::MSG_PERIPH => { host::later(super::periph_news); Some(0) }
            WM_DEVICECHANGE => { periph::plugged(); None }
            hook::MSG_RUN => { host::later(super::run::toggle); Some(0) }
            hook::MSG_OVERVIEW => { host::later(super::overview::toggle); Some(0) }
            hook::MSG_VOLUME => { host::later(move || super::osd::volume(wp)); Some(0) }
            hook::MSG_GAME => { host::later(super::gamebar::toggle); Some(0) }
            hook::MSG_REPLAY => { host::later(super::gamebar::save_replay); Some(0) }
            hook::MSG_RECORD => { host::later(super::gamebar::record); Some(0) }
            hook::MSG_STATS => { host::later(super::stats::toggle); Some(0) }
            hook::MSG_CLIP => { host::later(super::clip::toggle); Some(0) }
            hook::MSG_EMOJI => { host::later(super::emoji::toggle); Some(0) }
            hook::MSG_SNIP => { host::later(super::snip::start); Some(0) }
            hook::MSG_PICK => { host::later(super::pick::start); Some(0) }
            hook::MSG_DESKMENU => { let (x, y) = (lp as u16 as i16 as i32, (lp >> 16) as u16 as i16 as i32); host::later(move || super::deskmenu::open(x, y)); Some(0) }
            0x031D => { crate::sys::guard::on_clip(); host::later(super::clip::on_update); Some(0) } // WM_CLIPBOARDUPDATE
            WM_DROPFILES => { host::later(move || super::drag::dropped(wp)); Some(0) }
            WM_COPYDATA => { if super::notify::from_copydata(lp) || super::from_cmd_copydata(lp) { Some(1) } else { None } }
            m if m == super::APPBAR_MSG => {
                match wp as u32 {
                    1 => { let s = host::dpi_scale(hwnd); host::later(move || super::appbar_pos(hwnd, reserve(s))); }
                    2 => {
                        AWAY.with(|c| { let mut a = c.get(); a.rude = lp != 0; c.set(a); });
                        host::later(check_full);
                    }
                    _ => {}
                }
                Some(0)
            }
            // куда сворачивать окно: к его значку в доке (иначе Windows ведёт анимацию к скрытой панели задач)
            m if m == shellhook && shellhook != 0 && (wp as u32 & 0x7FFF) == 5 && lp != 0 => {
                // окно оболочки получает прямоугольник в SHORT-ах (SRECT), а не RECT
                #[repr(C)] struct ShellHookInfo { hwnd: HWND, rc: [i16; 4] }
                let info = unsafe { &mut *(lp as *mut ShellHookInfo) };
                let items = self.items();
                let Some(i) = items.iter().position(|it| it.wins.contains(&(info.hwnd as isize))) else { return Some(0) };
                let Some((_, cx, top)) = self.anchors.iter().find(|a| a.0 == Kind::App(i)).cloned() else { return Some(0) };
                let s = host::dpi_scale(hwnd);
                let mut wr: RECT = unsafe { std::mem::zeroed() };
                unsafe { GetWindowRect(hwnd, &mut wr); }
                let (l, t) = (wr.left + ((cx - ICON / 2.0) * s) as i32, wr.top + ((top + (PILL_H - ICON) / 2.0) * s) as i32);
                info.rc = [l as i16, t as i16, (l + (ICON * s) as i32) as i16, (t + (ICON * s) as i32) as i16];
                Some(1)
            }
            m if m == shellhook && shellhook != 0 => {
                let code = wp as u32;
                if code == 0x8006 { with(|s| if !s.flash.contains(&(lp as isize)) { s.flash.push(lp as isize) }); } // HSHELL_FLASH
                if super::refresh_windows() || code == 0x8006 { host::redraw(hwnd); }
                Some(0)
            }
            m if m == tc && tc != 0 => {
                // Проводник запустился заново: он ничего не помнит ни о доке, ни о своей спрятанной панели
                host::later(move || {
                    super::hide_taskbar();
                    AWAY.with(|c| { let mut a = c.get(); a.rude = false; c.set(a); });
                    check_full();
                    super::appbar_register(hwnd, reserve(host::dpi_scale(hwnd)));
                    super::deskwidgets::again();
                });
                std::thread::spawn(|| for _ in 0..150 { std::thread::sleep(std::time::Duration::from_millis(30)); super::hide_taskbar(); });
                Some(0)
            }
            m if m == settings_msg() => { host::later(super::on_settings_changed); Some(0) }
            m if m == self.theme_msg => {
                host::set_dark(theme_dark());
                host::later(host::redraw_all);
                Some(0)
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                host::later(move || { place(hwnd); let s = host::dpi_scale(hwnd); super::appbar_pos(hwnd, reserve(s)); });
                None
            }
            WM_SETTINGCHANGE => {
                // программы, запущенные из дока и Пуска, получают наши переменные среды
                if lp != 0 && unsafe { from_pwstr(lp as *const u16) } == "Environment" { fresh_env(); }
                // смена темы Windows (например, из старых Параметров)
                host::later(|| { crate::look::wallpaper_changed(); host::set_dark(theme_dark()); host::redraw_all(); });
                None
            }
            WM_POWERBROADCAST if wp == 0xA => { std::thread::spawn(crate::sys::schemes::source_changed); None }
            // блокировка и вход: клавиши, отпущенные на экране блокировки, до нас не дошли
            0x02B1 => { hook::reset(); None } // WM_WTSSESSION_CHANGE
            WM_ENDSESSION if wp == 0 => None, // выключение отменили: оболочка остаётся
            WM_ENDSESSION | WM_DESTROY => { super::appbar_remove(hwnd); None }
            _ => None,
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
        use periph::{Level, Power};
        let all = periph::sample();
        let mut charging = all[1].clone();
        charging.power = Power::Charging;
        let mut wide = all.clone();
        wide[0].power = Power::Charging;
        wide[0].level = Level::Percent(15);
        // над кольцом мыши: подсказка и подложка
        for (dark, th) in [(false, "light"), (true, "dark")] {
            host::set_dark(dark);
            for (name, v, mouse) in [("0", vec![], None), ("1", vec![all[1].clone()], None), ("1c", vec![charging.clone()], None), ("4", all.clone(), None), ("4c", wide.clone(), Some(1))] {
                super::super::fake(v);
                let mut d = Dock { ld: Loader::new(std::ptr::null_mut()), shellhook: 0, taskbar_created: 0, theme_msg: 0, last_min: 99, pill: (0.0, 0.0, 0.0, 0.0), anchors: Vec::new(), launch: Vec::new(), hovered: None, press: None };
                let path = format!("{dir}/dock{name}_{th}.png");
                host::snapshot(&mut d, 860.0, WIN_H, 2.0, &path, true, None);
                if let Some(at) = mouse.and_then(|i| d.anchors.iter().find(|a| a.0 == Kind::Periph(i)).map(|a| (a.1, a.2 + PILL_H / 2.0))) { host::snapshot(&mut d, 860.0, WIN_H, 2.0, &path, true, Some(at)); }
            }
        }
    }
}
