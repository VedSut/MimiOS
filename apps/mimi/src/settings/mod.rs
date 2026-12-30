//! Mimi Settings — настройки MimiOS вместо «Параметров». Старые Параметры остаются в разделе «Дополнительно».

pub mod features;
pub mod persona;
pub(crate) mod autoruns;
mod focus;
mod games;
mod guard;
pub(crate) mod lanos;
mod live;
mod pages2;
mod power;
mod profiles;
mod undo;
pub mod packs;
pub mod sysopts;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use crate::art;
use crate::gfx::F;
use crate::look;
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::Loader;
use crate::sys::{audio, display, info, net, startup};
use crate::util::*;
use crate::widgets::*;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page { Look, Display, Sound, Games, Network, Apps, Startup, Power, Input, Time, Privacy, Guard, Features, Mimi, System, Drivers, Advanced }

/// подстраница внутри раздела
#[derive(Clone, PartialEq, Debug)]
enum Sub { None, App(String), Wifi(String), Adapter(String), Zone, Packs, /** правка схемы питания */ Scheme, /** снимки системы */ Undo, /** всё, что запускается само */ Autoruns, /** профиль игры; пустое имя — все игры */ Profile(String) }

/// какой выпадающий список сейчас открыт
#[derive(Clone, Copy)]
enum MenuFor { Modes, Timeout(windows_sys::core::GUID, windows_sys::core::GUID, bool), Button(windows_sys::core::GUID), Wheel, Evening, Morning, Pack(usize), Knob(usize), /** схема в профиле: true — после игры */ Plan(bool), Autorun }

const PAGES: &[(Page, &str, Ic, &str)] = &[
    (Page::Look, "Оформление", Ic::Palette, "look"),
    (Page::Display, "Экран", Ic::Display, "display"),
    (Page::Sound, "Звук", Ic::Speaker(2), "sound"),
    (Page::Games, "Игры", Ic::Gamepad, "games"),
    (Page::Network, "Сеть и Wi-Fi", Ic::Wifi(4), "network"),
    (Page::Apps, "Приложения", Ic::Apps, "apps"),
    (Page::Startup, "Автозагрузка", Ic::Rocket, "startup"),
    (Page::Power, "Электропитание", Ic::Power, "power"),
    (Page::Input, "Мышь и клавиатура", Ic::Keyboard, "input"),
    (Page::Time, "Дата и время", Ic::Clock, "time"),
    (Page::Privacy, "Конфиденциальность", Ic::Shield, "privacy"),
    (Page::Guard, "Защита", Ic::Lock, "guard"),
    (Page::Features, "Функции Windows", Ic::Puzzle, "features"),
    (Page::Mimi, "Mimi", Ic::Paw, "mimi"),
    (Page::System, "Система", Ic::Info, "system"),
    (Page::Drivers, "Устройства и драйверы", Ic::Cpu, "drivers"),
    (Page::Advanced, "Дополнительно", Ic::Sliders, "advanced"),
];

#[derive(Clone)]
pub(crate) struct Installed { pub name: String, pub publisher: String, pub version: String, pub size_kb: u64, pub date: String, pub icon: String, pub uninstall: String }

enum Modal { None, KeepMode { device: String, old: display::Mode, at: f64 }, Text(String, String), Uninstall(Installed), PackName, PackDelete(String, String), Undo(crate::sys::undo::Point, Vec<String>), Autorun(crate::sys::autoruns::Entry) }

pub struct Settings {
    hwnd: HWND,
    page: Page,
    sc: Scroll,
    ld: Loader,
    // оформление
    wall: String,
    walls: Vec<PathBuf>,
    walls_all: bool,
    dock_size: f32,
    who: (String, String),
    lock_cur: String,
    avatar_img: Option<std::rc::Rc<crate::gfx::Img>>,
    packs: Vec<packs::Card>,
    pack_name: TextEdit,
    /// есть ли прежний вид, к которому можно вернуться
    pack_undo: bool,
    // экран
    mons: Vec<display::Monitor>,
    // звук
    vol: f32,
    muted: bool,
    devs: Vec<audio::Device>,
    // сеть
    adapters: Vec<net::Adapter>,
    wifi: Vec<net::WifiNet>,
    has_wifi: bool,
    pw: TextEdit,
    pw_for: Option<String>,
    net_msg: String,
    // приложения
    apps: Vec<Installed>,
    apps_q: TextEdit,
    // автозагрузка
    starts: Vec<startup::Item>,
    // функции
    feat: Vec<(Option<bool>, bool)>,
    busy: bool,
    // система
    info: Option<info::Info>,
    pc_name: TextEdit,
    usb_drivers: Vec<PathBuf>,
    devices: Vec<crate::sys::devices::Device>,
    dev_open: Vec<crate::sys::devices::Group>,
    modal: Modal,
    menu: Menu,
    menu_modes: Vec<(String, display::Mode)>,
    toast: Option<(String, f64)>,
    theme_msg: u32,
    // подстраницы, поиск, новые разделы
    sub: Sub,
    go_back: bool,
    search: TextEdit,
    side_sc: Scroll,
    reveal_flash: bool,
    shown_at: f64,
    menu_for: MenuFor,
    menu_vals: Vec<u32>,
    schemes: Vec<sysopts::Scheme>,
    zones: Vec<sysopts::Zone>,
    zone_q: TextEdit,
    zone_cur: String,
    in_speed: f32,
    in_dbl: f32,
    in_delay: f32,
    in_rate: f32,
    kbd_test: TextEdit,
    vt_key: TextEdit,
    dbl_test: bool,
    voice_vol: f32,
    load_at: f64,
    mbps: f32,
    guard: guard::Data,
    focus: focus::Data,
    scheme: power::Data,
    prof: profiles::Data,
    undo: undo::Data,
    auto: autoruns::Data,
    /// разделы, данные которых уже есть
    ready: Vec<Page>,
}

fn blank(page: Page) -> Settings {
    Settings {
        hwnd: std::ptr::null_mut(), page, sc: Scroll::default(), ld: Loader::new(std::ptr::null_mut()), wall: String::new(), walls: Vec::new(), walls_all: false, dock_size: (crate::shell::dock::zoom() - 0.8) / 0.5, who: (user_name(), env("COMPUTERNAME")), mons: Vec::new(),
        vol: 0.5, muted: false, devs: Vec::new(), adapters: Vec::new(), wifi: Vec::new(), has_wifi: false, pw: TextEdit { password: true, ..Default::default() },
        pw_for: None, net_msg: String::new(), apps: Vec::new(), apps_q: TextEdit::default(), starts: Vec::new(), feat: Vec::new(), busy: false, info: None,
        pc_name: TextEdit::default(), usb_drivers: Vec::new(), lock_cur: String::new(), avatar_img: None, devices: Vec::new(), dev_open: Vec::new(), modal: Modal::None, menu: Menu::default(), menu_modes: Vec::new(), toast: None, theme_msg: theme_msg(),
        sub: Sub::None, go_back: false, search: TextEdit::default(), side_sc: Scroll::default(), reveal_flash: false, shown_at: 0.0,
        menu_for: MenuFor::Modes, menu_vals: Vec::new(), schemes: Vec::new(), zones: Vec::new(), zone_q: TextEdit::default(), zone_cur: String::new(),
        in_speed: 0.5, in_dbl: 0.5, in_delay: 0.5, in_rate: 0.5, kbd_test: TextEdit::default(), vt_key: TextEdit { password: true, ..Default::default() }, dbl_test: false, voice_vol: 1.0, load_at: -10.0, mbps: games::bar(crate::replay::cfg().mbps), guard: Default::default(), focus: Default::default(), scheme: Default::default(), prof: Default::default(), undo: Default::default(), auto: Default::default(), ready: Vec::new(), packs: Vec::new(), pack_name: TextEdit::default(), pack_undo: false,
    }
}

pub fn run(args: &[String]) {
    host::init_process();
    let page = args.first().and_then(|a| PAGES.iter().find(|p| p.3 == a.to_lowercase()).map(|p| p.0)).unwrap_or(Page::Look);
    // уже открыто — показать существующее окно
    unsafe {
        let h = FindWindowW(wide("MimiSettings").as_ptr(), std::ptr::null());
        if !h.is_null() {
            if let Some(a) = args.first() {
                let atom = wide(a);
                let mut cds = windows_sys::Win32::System::DataExchange::COPYDATASTRUCT { dwData: 0x5E7, cbData: (atom.len() * 2) as u32, lpData: atom.as_ptr() as _ };
                SendMessageW(h, WM_COPYDATA, 0, &mut cds as *mut _ as isize);
            }
            if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
            SetForegroundWindow(h);
            return;
        }
    }
    let s = blank(page);
    let h = host::create(Spec::app("MimiSettings", "Mimi Settings", 1100.0, 760.0), Box::new(s));
    host::with_view(h, |v| {
        let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) };
        s.hwnd = h;
        s.ld.set_hwnd(h);
        s.reload_persona();
        if args.first().is_some_and(|a| a.eq_ignore_ascii_case("undo")) { s.load(Page::System); s.open_undo(); } else { s.load(s.page); }
    });
    host::set_timer(h, 1, 2500);
    host::render(h);
    host::run();
}

// ------------------------------------------------------------------ действия

pub fn apply_theme(dark: bool) {
    let style = windir().join(format!(r"Resources\Themes\MimiOS\mimios_{}.msstyles", if dark { "dark" } else { "light" }));
    unsafe {
        use windows_sys::Win32::System::LibraryLoader::*;
        if style.exists() {
            let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
            if !lib.is_null() {
                if let Some(f) = GetProcAddress(lib, 65 as *const u8) {
                    let f: unsafe extern "system" fn(*const u16, *const u16, *const u16, i32) -> i32 = std::mem::transmute(f);
                    let (a, b, c) = (wide(&style.to_string_lossy()), wide("NormalColor"), wide("NormalSize"));
                    f(a.as_ptr(), b.as_ptr(), c.as_ptr(), 0);
                }
            }
        }
    }
    let pz = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    reg_set_dword(HKCU, pz, "AppsUseLightTheme", if dark { 0 } else { 1 });
    reg_set_dword(HKCU, pz, "SystemUsesLightTheme", if dark { 0 } else { 1 });
    reg_set_str(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Themes", "CurrentTheme", &windir().join(format!(r"resources\Themes\mimios_{}.theme", if dark { "dark" } else { "light" })).to_string_lossy());
    set_setting("Theme", if dark { "dark" } else { "light" });
    crate::look::windows_accent();
    crate::look::tell_windows();
    crate::sys::sysfont::sync();
    broadcast_theme();
}

pub fn current_wallpaper() -> String {
    let mut b = [0u16; 520];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, 520, b.as_mut_ptr() as _, 0); }
    from_wide(&b)
}

const WALL_KEY: &str = r"Control Panel\Desktop";
/// расположение обоев: во весь экран, без повторов
const WALL_FILL: [(&str, &str); 2] = [("WallpaperStyle", "10"), ("TileWallpaper", "0")];

pub fn set_wallpaper(p: &str) {
    for (n, v) in WALL_FILL { reg_set_str(HKCU, WALL_KEY, n, v); }
    show_wallpaper(p);
}

/// показать картинку так, как записано в реестре; пустая строка — просто цвет без картинки
fn show_wallpaper(p: &str) {
    let w = wide(p);
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, w.as_ptr() as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE); }
}

pub(crate) fn wallpapers() -> Vec<PathBuf> {
    let mut v = Vec::new();
    let img = |p: &PathBuf| p.extension().map(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "bmp" | "webp")).unwrap_or(false);
    let scan = |d: PathBuf, depth: u32, v: &mut Vec<PathBuf>| {
        fn walk(d: &std::path::Path, depth: u32, v: &mut Vec<PathBuf>, img: &dyn Fn(&PathBuf) -> bool) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() { if depth > 0 { walk(&p, depth - 1, v, img); } } else if img(&p) && v.len() < 40 { v.push(p); }
            }
        }
        walk(&d, depth, v, &img);
    };
    scan(windir().join(r"MimiOS\wallpapers"), 0, &mut v);
    scan(windir().join(r"Web\Wallpaper"), 1, &mut v);
    scan(user_dirs().pictures, 0, &mut v);
    v
}

pub(crate) fn installed() -> Vec<Installed> {
    let mut v: Vec<Installed> = Vec::new();
    for (root, path) in [(HKLM, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"), (HKLM, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"), (HKCU, r"Software\Microsoft\Windows\CurrentVersion\Uninstall")] {
        for k in reg_subkeys(root, path) {
            let kp = format!(r"{path}\{k}");
            let Some(name) = reg_str(root, &kp, "DisplayName") else { continue };
            if name.trim().is_empty() || reg_dword(root, &kp, "SystemComponent") == Some(1) || reg_str(root, &kp, "ParentKeyName").is_some() { continue; }
            let un = reg_str(root, &kp, "UninstallString").unwrap_or_default();
            if un.is_empty() { continue; }
            if v.iter().any(|x| x.name == name) { continue; }
            let date = reg_str(root, &kp, "InstallDate").filter(|d| d.len() == 8 && d.is_ascii()).map(|d| format!("{}.{}.{}", &d[6..8], &d[4..6], &d[0..4])).unwrap_or_default();
            let icon = reg_str(root, &kp, "DisplayIcon").map(|s| s.split(',').next().unwrap_or("").trim_matches('"').to_string()).unwrap_or_default();
            v.push(Installed {
                name, publisher: reg_str(root, &kp, "Publisher").unwrap_or_default(), version: reg_str(root, &kp, "DisplayVersion").unwrap_or_default(),
                size_kb: reg_dword(root, &kp, "EstimatedSize").unwrap_or(0) as u64, date, icon, uninstall: un,
            });
        }
    }
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

fn run_uninstall(s: &str) {
    let s = s.trim();
    let (exe, args) = if let Some(r) = s.strip_prefix('"') {
        let mut it = r.splitn(2, '"');
        (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").trim().to_string())
    } else if let Some(i) = s.to_ascii_lowercase().find(".exe") {
        (s[..i + 4].to_string(), s[i + 4..].trim().to_string())
    } else { (s.to_string(), String::new()) };
    let args = if exe.to_lowercase().ends_with("msiexec.exe") { args.replace("/I{", "/X{").replace("/i{", "/X{") } else { args };
    shell_open(&exe, if args.is_empty() { None } else { Some(&args) }, None, None);
}

/// классические окна Windows в разделе «Дополнительно»
const ADVANCED: &[(&str, &[(&str, &str, &str)])] = &[
    ("Windows", &[
        ("Параметры Windows", "Старое окно настроек целиком", "ms-settings:"),
        ("Панель управления", "Все классические апплеты", "control.exe"),
        ("Учётные записи", "Пользователи и пароли", "netplwiz"),
        ("Свойства системы", "Переменные среды, восстановление, быстродействие", "sysdm.cpl"),
    ]),
    ("Устройства", &[
        ("Bluetooth", "Сопряжение и подключённые устройства", "ms-settings:bluetooth"),
        ("Мышь", "Скорость указателя и кнопки", "main.cpl"),
        ("Электропитание", "Схема питания и кнопка питания", "powercfg.cpl"),
        ("Управление дисками", "Разделы и буквы дисков", "diskmgmt.msc"),
    ]),
    ("Время и язык", &[
        ("Языки и раскладки", "Клавиатура и регион", "ms-settings:regionlanguage"),
        ("Дата и время", "Часовой пояс и синхронизация", "timedate.cpl"),
    ]),
    ("Для опытных", &[
        ("Службы", "Запуск и остановка служб", "services.msc"),
        ("Брандмауэр", "Правила входящих и исходящих", "wf.msc"),
        ("Планировщик заданий", "Задачи по расписанию", "taskschd.msc"),
        ("Просмотр событий", "Журналы системы и программ", "eventvwr.msc"),
        ("Редактор реестра", "Осторожно: изменения сразу в силе", "regedit.exe"),
    ]),
];

/// ширина боковой панели
const SIDE: f32 = 260.0;
/// высота строки с пояснением и без
const ROW: f32 = 68.0;
const ROW1: f32 = 54.0;

/// что Mimi говорит на каждой странице
fn tip(page: Page) -> &'static str {
    match page {
        Page::Look => "Вечером тёмная тема бережёт глаза.",
        Page::Display => "Не понравится режим — через 15 секунд верну прежний.",
        Page::Sound => "Колёсико над значком звука в доке тоже меняет громкость.",
        Page::Games => "Классный момент? Win+Alt+G, и он уже в видео.",
        Page::Network => "Пароль от Wi-Fi я запомню, второй раз вводить не нужно.",
        Page::Apps => "Удаление запускает установщик самой программы.",
        Page::Startup => "Чем меньше здесь программ, тем быстрее вход.",
        Page::Power => "Ноутбук дольше живёт на «Экономии энергии».",
        Page::Input => "Не успеваете дважды щёлкнуть? Сдвиньте ползунок влево.",
        Page::Time => "Часы отстают? Нажмите «Синхронизировать».",
        Page::Privacy => "Выключенное здесь — меньше рекламы и слежки.",
        Page::Guard => "Спрошу, прежде чем пустить чужую программу к паролям.",
        Page::Features => "Что-то пропало? Скорее всего, оно выключено здесь.",
        Page::Mimi => "Это про меня! Можно сделать потише или спрятать.",
        Page::System => "Имя компьютера видно другим в сети.",
        Page::Drivers => "Драйверы с флешки ставятся в один щелчок.",
        Page::Advanced => "Здесь классические окна Windows, на всякий случай.",
    }
}

fn file_name(p: &str) -> String { std::path::Path::new(p).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string()) }

type Apply = Box<dyn FnOnce(&mut Settings) + Send>;
static LOAD_GEN: AtomicU64 = AtomicU64::new(0);
static LOADED: Mutex<Vec<(Page, Apply)>> = Mutex::new(Vec::new());

/// Перечитать то, что меняется само, пока раздел открыт. Wi-Fi и список программ отвечают десятки миллисекунд,
/// поэтому тоже не в потоке окна; прошлый ответ ещё не пришёл — не спрашивать
fn refresh(hwnd: HWND, page: Page, read: impl FnOnce() -> Option<Apply> + Send + 'static) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) { return; }
    let h = hwnd as isize;
    std::thread::spawn(move || {
        let f = read();
        BUSY.store(false, Ordering::SeqCst);
        let Some(f) = f else { return };
        if let Ok(mut l) = LOADED.lock() { l.push((page, f)); }
        host::redraw(h as HWND);
    });
}

/// прочитать всё, что нужно разделу; работает не в потоке окна
fn fetch(page: Page, need_zones: bool) -> Apply {
    match page {
        Page::Look => { let (w, l, k, a, u) = (current_wallpaper(), wallpapers(), persona::lock_path(), packs::all(), packs::before().is_some()); Box::new(move |s| { s.wall = w; s.walls = l; s.lock_cur = k; s.packs = a; s.pack_undo = u; }) }
        Page::Display => { let m = display::monitors(); Box::new(move |s| s.mons = m) }
        Page::Sound => { let (d, (v, m)) = (audio::devices(), audio::get().unwrap_or((0.0, true))); Box::new(move |s| { s.devs = d; s.vol = v; s.muted = m; }) }
        Page::Network => {
            let (a, has) = (net::adapters(), net::has_wifi());
            let w = if has { net::wifi_scan(); net::wifi_list() } else { Vec::new() };
            Box::new(move |s| { s.adapters = a; s.has_wifi = has; s.wifi = w; })
        }
        Page::Apps => { let a = installed(); Box::new(move |s| s.apps = a) }
        Page::Startup => { let a = startup::list(); Box::new(move |s| s.starts = a) }
        Page::Power => { crate::sys::schemes::ensure(); let a = sysopts::schemes(); Box::new(move |s| s.schemes = a) }
        Page::Input => {
            let (a, b, c, d) = (sysopts::mouse_speed() as f32, sysopts::dbl_click_ms() as f32, sysopts::kbd_delay() as f32, sysopts::kbd_speed() as f32);
            Box::new(move |s| { s.in_speed = (a - 1.0) / 19.0; s.in_dbl = ((900.0 - b) / 700.0).clamp(0.0, 1.0); s.in_delay = (3.0 - c) / 3.0; s.in_rate = d / 31.0; })
        }
        Page::Time => {
            let (c, z) = (sysopts::current_zone(), need_zones.then(sysopts::zones));
            Box::new(move |s| { s.zone_cur = c; if let Some(z) = z { s.zones = z; } })
        }
        Page::Mimi => { let v = crate::sounds::volume() as f32 / 100.0; Box::new(move |s| s.voice_vol = v) }
        Page::Games => { crate::sys::schemes::ensure(); let (d, a, p) = (focus::Data::read(), sysopts::schemes(), profiles::Data::read()); Box::new(move |s| { s.focus = d; s.schemes = a; s.prof = p; }) }
        Page::Guard => { let d = guard::Data::read(); Box::new(move |s| s.guard = d) }
        Page::Features => { let v: Vec<_> = features::ALL.iter().map(|f| { let s = features::state(f); (s, s.unwrap_or(false)) }).collect(); Box::new(move |s| s.feat = v) }
        Page::System => { let (i, d) = (info::get(), crate::sys::devices::list()); Box::new(move |s| { s.pc_name.set(&i.pc); s.info = Some(i); s.devices = d; }) }
        Page::Drivers => {
            let u: Vec<PathBuf> = crate::files::fs::drives().into_iter().filter(|d| d.kind == 2).map(|d| d.root.join("Drivers")).filter(|p| p.is_dir()).collect();
            let d = crate::sys::devices::list();
            Box::new(move |s| { s.usb_drivers = u; s.devices = d; })
        }
        _ => Box::new(|_| {}),
    }
}

impl Settings {
    fn load(&mut self, page: Page) {
        self.page = page;
        self.sub = Sub::None;
        self.shown_at = host::now();
        self.sc.reset();
        self.menu.open = false;
        let t = wide(&format!("{} — Mimi Settings", PAGES.iter().find(|p| p.0 == page).map(|p| p.1).unwrap_or("")));
        unsafe { SetWindowTextW(self.hwnd, t.as_ptr()); }
        // данные раздела читаются в стороне, чтобы окно сразу отвечало на щелчки. Если разделы листают быстро,
        // ждём, на каком остановятся, и читаем только его
        let quick = host::now() - self.load_at < 0.4;
        self.load_at = host::now();
        let gen = LOAD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        let (h, zones) = (self.hwnd as isize, self.zones.is_empty());
        std::thread::spawn(move || {
            if quick { std::thread::sleep(std::time::Duration::from_millis(140)); }
            if LOAD_GEN.load(Ordering::SeqCst) != gen { return; }
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            let f = fetch(page, zones);
            if let Ok(mut l) = LOADED.lock() { l.push((page, f)); }
            unsafe { PostMessageW(h as HWND, host::WM_APP_REDRAW, 0, 0); }
        });
    }

    /// принять прочитанное
    fn take_loaded(&mut self) {
        let l = LOADED.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
        for (page, f) in l {
            f(self);
            if !self.ready.contains(&page) { self.ready.push(page); }
        }
    }

    fn toast(&mut self, s: impl Into<String>) { self.toast = Some((s.into(), host::now())); }

    /// открыть подстраницу раздела
    fn open_sub(&mut self, s: Sub) {
        self.sub = s;
        self.shown_at = host::now();
        self.sc.reset();
        self.menu.open = false;
    }

    // -------------------------------------------------------------- страницы

    fn page_look(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Оформление", "Обои, цвет и всё, что видно каждый день.");
        y = self.packs_row(ui, x, y, w);
        let by = y - 4.0;
        y = group_title(ui, x, y, "Обои");
        if button(ui, x + w - 140.0, by, 140.0, 36.0, "Свой файл…", Btn::Soft) {
            let h = self.hwnd;
            host::later(move || {
                if let Some(f) = crate::dialogs::pick_file(h, "Обои рабочего стола", "Изображения", "*.jpg;*.jpeg;*.png;*.bmp;*.webp") {
                    set_wallpaper(&f.to_string_lossy());
                    host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.wall = current_wallpaper(); });
                    host::redraw(h);
                }
            });
        }
        y += 10.0;
        // выбранные обои первыми, под ними остальные; лишние ряды прячутся за «Показать все»
        let gap = 12.0;
        let cols = ((w + gap) / 212.0).floor().max(2.0) as usize;
        let tw = (w - (cols - 1) as f32 * gap) / cols as f32;
        let th = (tw * 9.0 / 16.0).round();
        let mut walls = self.walls.clone();
        if !walls.iter().any(|q| q.to_string_lossy().eq_ignore_ascii_case(&self.wall)) && file_exists(&self.wall) { walls.insert(0, PathBuf::from(&self.wall)); }
        let total = walls.len();
        if !self.walls_all {
            if let Some(i) = walls.iter().position(|q| q.to_string_lossy().eq_ignore_ascii_case(&self.wall)) { if i >= cols * 2 { let q = walls.remove(i); walls.insert(0, q); } }
            walls.truncate(cols * 2);
        }
        for (i, wp) in walls.iter().enumerate() {
            let tx = x + (i % cols) as f32 * (tw + gap);
            let ty = y + (i / cols) as f32 * (th + gap);
            if ty > ui.h + 50.0 || ty + th < -50.0 { continue; }
            let on = wp.to_string_lossy().eq_ignore_ascii_case(&self.wall);
            let hov = ui.hover(tx, ty, tw, th);
            let px = ((tw * ui.c.s) as u32).next_power_of_two().clamp(256, 512);
            match self.ld.get(&wp.to_string_lossy(), px, true) {
                Some(img) => ui.c.image_round(&img, tx, ty, tw, th, 16.0),
                None => ui.c.rrect(tx, ty, tw, th, 16.0, p.press),
            }
            if on {
                ui.c.rrect_stroke(tx - 4.0, ty - 4.0, tw + 8.0, th + 8.0, 20.0, 3.0, p.accent);
            } else if hov {
                ui.c.rrect_stroke(tx - 3.0, ty - 3.0, tw + 6.0, th + 6.0, 19.0, 2.0, p.faint);
                ui.cursor(Cursor::Hand);
            }
            if ui.clicked(tx, ty, tw, th) && !on { set_wallpaper(&wp.to_string_lossy()); self.wall = current_wallpaper(); }
        }
        y += walls.len().div_ceil(cols) as f32 * (th + gap);
        if total > cols * 2 {
            let t = if self.walls_all { "Свернуть".to_string() } else { format!("Показать все: {total}") };
            let bw = ui.c.text_width(F::Bold, 13.5, &t) + 36.0;
            if button(ui, x, y + 2.0, bw, 36.0, &t, Btn::Soft) { self.walls_all = !self.walls_all; }
            y += 42.0;
        }
        y += 24.0;

        // цвет и тема
        y = group_title(ui, x, y, "Цвет и тема");
        let auto_color = look::from_wallpaper();
        let mode = look::mode();
        let rows = 2 + !auto_color as usize + (mode == look::Mode::Auto) as usize;
        group(ui, x, y, w, ROW * rows as f32);
        let mut ry = y;
        row_text(ui, x, ry, w, ROW, "Цвет подбирать по обоям", "Кнопки, графики и отметки меняются вместе с картинкой", 90.0);
        if toggle(ui, x + w - 64.0, ry + 22.0, auto_color) {
            if auto_color { look::set_custom(look::accent()); } else { look::set_from_wallpaper(); }
            host::set_dark(theme_dark());
        }
        ry += ROW;
        if !auto_color {
            hairline(ui, x, ry, w);
            let cur = look::accent();
            let n = look::SWATCHES.len() as f32;
            let name = look::SWATCHES.iter().find(|s| s.1 == cur).map(|s| s.0).unwrap_or("Взят с обоев");
            row_text(ui, x, ry, w, ROW, "Свой цвет", name, n * 44.0 + 10.0);
            for (i, (_, c)) in look::SWATCHES.iter().enumerate() {
                let cx = x + w - 20.0 - (n - i as f32) * 44.0 + 24.0;
                let cy = ry + ROW / 2.0;
                let on = *c == cur;
                let hov = ui.hover(cx - 20.0, cy - 20.0, 40.0, 40.0);
                if on || hov { ui.c.ring(cx, cy, 18.0, 2.5, if on { p.ink } else { p.off }); }
                ui.c.circle(cx, cy, 13.0, look::tone(*c, if p.dark { 0.74 } else { 0.575 }, 0.08, if p.dark { 0.14 } else { 0.17 }));
                if hov { ui.cursor(Cursor::Hand); }
                if ui.clicked(cx - 20.0, cy - 20.0, 40.0, 40.0) && !on { look::set_custom(*c); host::set_dark(theme_dark()); }
            }
            ry += ROW;
        }
        hairline(ui, x, ry, w);
        let segs = ["По времени суток", "Светлая", "Тёмная"];
        let sw = segs.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        let cur = match mode { look::Mode::Auto => 0, look::Mode::Light => 1, look::Mode::Dark => 2 };
        row_text(ui, x, ry, w, ROW, "Тема", ["Днём светлая, вечером тёмная", "Светлая весь день", "Тёмная весь день"][cur], sw + 20.0);
        if let Some(i) = segmented(ui, x + w - 20.0 - sw, ry + 16.0, &segs, cur) {
            look::set_mode([look::Mode::Auto, look::Mode::Light, look::Mode::Dark][i]);
            host::set_dark(theme_dark());
            host::later(host::redraw_all);
        }
        ry += ROW;
        if mode == look::Mode::Auto {
            hairline(ui, x, ry, w);
            let (e, m) = look::hours();
            row_text(ui, x, ry, w, ROW, "Когда темнеет и светлеет", "Переключится сама, даже если окна открыты", 270.0);
            for (k, (t, x0)) in [(format!("{e}:00"), x + w - 256.0), (format!("{m}:00"), x + w - 122.0)].into_iter().enumerate() {
                icon(ui.c, if k == 0 { Ic::Moon } else { Ic::Sun }, x0 - 24.0, ry + 25.0, 18.0, p.muted);
                if select(ui, x0, ry + 15.0, 92.0, &t) {
                    self.menu_for = if k == 0 { MenuFor::Evening } else { MenuFor::Morning };
                    let from = if k == 0 { 15 } else { 4 };
                    let items = (from..from + 9).map(|h| MenuItem::new(&format!("{h}:00"), None)).collect();
                    self.menu.show(x0, ry + 57.0, items, 40 + k);
                }
            }
            ry += ROW;
        }
        y = ry + 28.0;
        y = self.skin_group(ui, x, y, w);

        // док и окна
        y = group_title(ui, x, y, "Док и окна");
        group(ui, x, y, w, ROW * 5.0);
        let sw = (w * 0.34).min(240.0);
        row_text(ui, x, y, w, ROW, "Размер дока", "Высота панели и значков", sw + 80.0);
        let was = ui.inp.active == 0x7D0C;
        slider(ui, 0x7D0C, x + w - sw - 76.0, y + 22.0, sw, &mut self.dock_size);
        let pct = ((80.0 + self.dock_size * 50.0) / 5.0).round() * 5.0;
        if was && ui.inp.released { set_setting("DockSize", &format!("{pct:.0}")); broadcast_settings(); }
        ui.c.text_right(F::Bold, 14.0, x + w - 20.0, y + 39.0, p.ink, &format!("{pct:.0}%"));
        for (i, (t, d, key)) in [
            ("Плеер в доке", "Что играет, пауза и следующая песня", "DockMedia"),
            ("Заряд устройств в доке", "Кольца у часов: сколько осталось у мыши, клавиатуры и наушников", "DockPeriph"),
            ("Раскладки у края экрана", "Поднесите окно к краю, и Mimi предложит, куда его поставить", "SnapLayouts"),
            ("Прятать док под развёрнутым окном", "Окно занимает весь экран, а док выезжает у нижнего края", "DockHide"),
        ].iter().enumerate() {
            let ry = y + ROW * (i + 1) as f32;
            hairline(ui, x, ry, w);
            row_text(ui, x, ry, w, ROW, t, d, 90.0);
            let on = flag(key, true);
            if toggle(ui, x + w - 64.0, ry + 22.0, on) {
                set_flag(key, !on);
                if *key == "SnapLayouts" { crate::shell::snap::native(on); }
                broadcast_settings();
            }
        }
        y += ROW * 5.0 + 28.0;
        y = self.font_group(ui, x, y, w);
        y = self.live_group(ui, x, y, w, &crate::wall::cfg());
        y = self.rotate_group(ui, x, y, w);
        self.persona_group(ui, x, y, w)
    }

    /// шрифт Mimi в заголовках, меню и сообщениях Windows
    fn font_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y = group_title(ui, x, y, "Шрифт");
        group(ui, x, y, w, ROW);
        row_text(ui, x, y, w, ROW, "Шрифт Mimi в окнах Windows", "Заголовки, меню, сообщения, подписи значков. Сайты и «Параметры» не изменятся", 90.0);
        let on = crate::sys::sysfont::on();
        if toggle(ui, x + w - 64.0, y + 22.0, on) {
            let h = self.hwnd;
            host::later(move || {
                let r = crate::sys::sysfont::switch(!on);
                host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.toast(match r { Err(e) => e, Ok(()) if on => "Шрифт Windows вернулся. Выйдите и войдите снова.", Ok(()) => "Готово. Выйдите из Windows и войдите снова." }); });
                host::redraw(h);
            });
        }
        y + ROW + 28.0
    }

    /// смена обоев по расписанию
    fn rotate_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y = group_title(ui, x, y, "Смена обоев");
        let on = flag("WallRotate", false);
        let rows = if on { 3.0 } else { 1.0 };
        group(ui, x, y, w, ROW * rows);
        row_text(ui, x, y, w, ROW, "Менять обои сами", "Новая картинка каждый день или каждый час", 90.0);
        if toggle(ui, x + w - 64.0, y + 22.0, on) {
            set_flag("WallRotate", !on);
            crate::shell::mark_rotated();
            broadcast_settings();
        }
        if on {
            let mut ry = y + ROW;
            hairline(ui, x, ry, w);
            row_text(ui, x, ry, w, ROW, "Как часто", "Отсчёт идёт от включения", 300.0);
            let hourly = setting("WallRotateEvery").as_deref() == Some("hour");
            let segs = ["Раз в день", "Раз в час"];
            let sw = segs.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
            if let Some(i) = segmented(ui, x + w - 20.0 - sw, ry + (ROW - 38.0) / 2.0, &segs, if hourly { 1 } else { 0 }) {
                set_setting("WallRotateEvery", if i == 1 { "hour" } else { "day" });
                crate::shell::mark_rotated();
            }
            ry += ROW;
            hairline(ui, x, ry, w);
            let dir = setting("WallRotateDir").unwrap_or_default();
            let n = crate::shell::rotation_set().len();
            let desc = if dir.is_empty() { format!("Подборка MimiOS: {n} картинок") } else { format!("{dir} · {n} картинок") };
            row_text(ui, x, ry, w, ROW, "Откуда брать", &desc, 330.0);
            if !dir.is_empty() && button(ui, x + w - 290.0, ry + 15.0, 140.0, 38.0, "Подборка", Btn::Outline) {
                set_setting("WallRotateDir", "");
            }
            if button(ui, x + w - 140.0, ry + 15.0, 120.0, 38.0, "Папка…", Btn::Outline) {
                let h = self.hwnd;
                host::later(move || {
                    if let Some(d) = crate::dialogs::pick_folder(h, "Папка с обоями") {
                        set_setting("WallRotateDir", &d.to_string_lossy());
                        host::redraw(h);
                    }
                });
            }
        }
        y + ROW * rows + 28.0
    }

    fn reload_persona(&mut self) {
        self.lock_cur = persona::lock_path();
        self.avatar_img = std::fs::read(persona::pics_dir().join("user-192.png")).ok()
            .and_then(|b| tiny_skia::Pixmap::decode_png(&b).ok()).map(|pm| std::rc::Rc::new(crate::gfx::Img::new(pm)));
    }

    /// экран блокировки, аватар и курсоры
    fn persona_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y = group_title(ui, x, y, "Экран блокировки, аватар и курсор");
        let rh = 96.0;
        group(ui, x, y, w, rh * 2.0 + ROW);
        // экран блокировки: превью 16:9
        let (pw, ph) = (112.0, 63.0);
        match self.ld.get(&self.lock_cur, 256, true) {
            Some(img) => ui.c.image_round(&img, x + 20.0, y + (rh - ph) / 2.0, pw, ph, 13.0),
            None => ui.c.rrect(x + 20.0, y + (rh - ph) / 2.0, pw, ph, 13.0, p.press),
        }
        let lock_kind = if self.lock_cur.eq_ignore_ascii_case(persona::LOCK_DEFAULT) { 0 } else if setting("LockChoice").as_deref() == Some("wallpaper") { 1 } else { 2 };
        let segs = ["Mimi", "Как обои", "Своя…"];
        let segw = segs.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        ui.c.text(F::Semi, 15.0, x + 150.0, y + 42.0, p.ink, "Экран блокировки");
        ui.c.text_fit(F::Medium, 13.0, x + 150.0, y + 62.0, w - 170.0 - segw - 20.0, p.muted, "Картинка до входа и при блокировке");
        if let Some(i) = segmented(ui, x + w - 20.0 - segw, y + (rh - 38.0) / 2.0, &segs, lock_kind) {
            let h = self.hwnd;
            host::later(move || {
                let arg = match i {
                    0 => Some("default".to_string()),
                    1 => Some(current_wallpaper()).filter(|w| !w.is_empty()),
                    _ => crate::dialogs::pick_file(h, "Картинка экрана блокировки", "Изображения", "*.jpg;*.jpeg;*.png;*.bmp").map(|p| p.to_string_lossy().to_string()),
                };
                let Some(arg) = arg else { return };
                let ok = persona::apply_lock(&arg);
                if ok { set_setting("LockChoice", ["mimi", "wallpaper", "custom"][i]); }
                host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.reload_persona(); s.toast(if ok { "Экран блокировки обновлён." } else { "Не получилось: нужно разрешение администратора." }); });
                host::redraw(h);
            });
        }
        hairline(ui, x, y + rh, w);
        // аватар: круг
        let ay = y + rh;
        let r = 30.0;
        let (acx, acy) = (x + 20.0 + pw / 2.0, ay + rh / 2.0);
        if let Some(img) = self.avatar_img.clone() { ui.c.image_round(&img, acx - r, acy - r, r * 2.0, r * 2.0, r); } else { ui.c.circle(acx, acy, r, p.press); }
        let av_kind = match setting("AvatarChoice").as_deref() { Some("mimi") => 1, Some("custom") => 2, _ => 0 };
        let segs = ["Astolfo", "Mimi", "Своя…"];
        let segw = segs.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        ui.c.text(F::Semi, 15.0, x + 150.0, ay + 42.0, p.ink, "Аватар");
        ui.c.text_fit(F::Medium, 13.0, x + 150.0, ay + 62.0, w - 170.0 - segw - 20.0, p.muted, "На экране входа и в Пуске");
        if let Some(i) = segmented(ui, x + w - 20.0 - segw, ay + (rh - 38.0) / 2.0, &segs, av_kind) {
            let h = self.hwnd;
            host::later(move || {
                let res: Result<String, String> = match i {
                    0 => Ok("default".into()),
                    1 => persona::prepare_avatar(None).map(|d| d.to_string_lossy().to_string()),
                    _ => match crate::dialogs::pick_file(h, "Картинка для аватара", "Изображения", "*.jpg;*.jpeg;*.png;*.bmp") {
                        Some(f) => persona::prepare_avatar(Some(&f)).map(|d| d.to_string_lossy().to_string()),
                        None => return,
                    },
                };
                let msg = match res {
                    Ok(arg) => if persona::apply_avatar(&arg) { set_setting("AvatarChoice", ["astolfo", "mimi", "custom"][i]); broadcast_settings(); "Аватар обновлён." .to_string() } else { "Не получилось: нужно разрешение администратора.".into() },
                    Err(e) => e,
                };
                host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.reload_persona(); s.toast(msg); });
                host::redraw(h);
            });
        }
        hairline(ui, x, y + rh * 2.0, w);
        let cy = y + rh * 2.0;
        row_text(ui, x, cy, w, ROW, "Курсоры-лапки", "Указатель с лапкой, рука-лапка, косточка вместо часиков", 90.0);
        let on = crate::sys::cursors::active();
        if toggle(ui, x + w - 64.0, cy + 22.0, on) {
            if crate::sys::cursors::apply(!on) { self.toast(if on { "Обычные курсоры Windows." } else { "Лапки на месте!" }); } else { self.toast("Курсоры не найдены в системе."); }
        }
        y + rh * 2.0 + ROW + 24.0
    }

    fn page_display(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y += self.title(ui, x, y, w, "Экран", "Разрешение и частота обновления. Если картинка пропадёт, через 15 секунд всё вернётся само.");
        for mi in 0..self.mons.len() {
            let m = self.mons[mi].clone();
            y = group_title(ui, x, y, &if m.primary && self.mons.len() > 1 { format!("{} (основной)", m.name) } else { m.name.clone() });
            group(ui, x, y, w, ROW1 * 2.0);
            row_text(ui, x, y, w, ROW1, "Разрешение", "", 240.0);
            if select(ui, x + w - 236.0, y + 8.0, 216.0, &format!("{} × {}", m.cur.w, m.cur.h)) {
                let mut res: Vec<(u32, u32)> = Vec::new();
                for md in &m.modes { if !res.contains(&(md.w, md.h)) { res.push((md.w, md.h)); } }
                res.sort_by(|a, b| (b.0 * b.1).cmp(&(a.0 * a.1)));
                self.menu_modes = res.iter().map(|(rw, rh)| {
                    let hz = m.modes.iter().filter(|md| md.w == *rw && md.h == *rh).map(|md| md.hz).max().unwrap_or(60);
                    (m.device.clone(), display::Mode { w: *rw, h: *rh, hz })
                }).collect();
                let items = res.iter().map(|(rw, rh)| {
                    let it = MenuItem::new(&format!("{rw} × {rh}"), if *rw == m.cur.w && *rh == m.cur.h { Some(Ic::Check) } else { None });
                    if *rw == m.modes.iter().map(|md| md.w).max().unwrap_or(0) && *rh == m.modes.iter().filter(|md| md.w == *rw).map(|md| md.h).max().unwrap_or(0) { it.hint("наибольшее") } else { it }
                }).collect();
                self.menu_for = MenuFor::Modes;
                self.menu.show(x + w - 236.0, y + 50.0, items, 1);
            }
            hairline(ui, x, y + ROW1, w);
            row_text(ui, x, y + ROW1, w, ROW1, "Частота обновления", "", 240.0);
            if select(ui, x + w - 236.0, y + ROW1 + 8.0, 216.0, &format!("{} Гц", m.cur.hz)) {
                let mut rates: Vec<u32> = m.modes.iter().filter(|md| md.w == m.cur.w && md.h == m.cur.h).map(|md| md.hz).collect();
                rates.sort_unstable_by(|a, b| b.cmp(a));
                rates.dedup();
                self.menu_modes = rates.iter().map(|hz| (m.device.clone(), display::Mode { w: m.cur.w, h: m.cur.h, hz: *hz })).collect();
                let items = rates.iter().map(|hz| MenuItem::new(&format!("{hz} Гц"), if *hz == m.cur.hz { Some(Ic::Check) } else { None })).collect();
                self.menu_for = MenuFor::Modes;
                self.menu.show(x + w - 236.0, y + ROW1 + 50.0, items, 1);
            }
            y += ROW1 * 2.0 + 28.0;
        }
        y = group_title(ui, x, y, "Ещё");
        group(ui, x, y, w, ROW);
        if link_row(ui, x, y, w, ROW, "Масштаб, ночной свет и несколько экранов", "Откроется окно Параметров Windows", true) { shell_open("ms-settings:display", None, None, None); }
        y + ROW + 24.0
    }

    fn page_sound(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Звук", "Громкость и устройство, через которое играет звук.");
        y = group_title(ui, x, y, "Громкость");
        group(ui, x, y, w, 64.0);
        if icon_button(ui, x + 12.0, y + 14.0, 36.0, if self.muted { Ic::Mute } else { Ic::Speaker(if self.vol < 0.34 { 0 } else if self.vol < 0.67 { 1 } else { 2 }) }, if self.muted { p.muted } else { p.ink }) {
            self.muted = !self.muted;
            audio::set_mute(self.muted);
        }
        if slider(ui, 0x5011D, x + 60.0, y + 20.0, w - 140.0, &mut self.vol) { audio::set(self.vol); self.muted = false; }
        ui.c.text_right(F::Bold, 15.0, x + w - 20.0, y + 38.0, if self.muted { p.muted } else { p.ink }, &if self.muted { "Выкл.".to_string() } else { format!("{}%", (self.vol * 100.0).round()) });
        y += 64.0 + 28.0;

        y = group_title(ui, x, y, "Устройство вывода");
        let devs = self.devs.clone();
        let gh = (devs.len().max(1) as f32) * ROW1;
        group(ui, x, y, w, gh);
        for (i, d) in devs.iter().enumerate() {
            let ry = y + i as f32 * ROW1;
            if i > 0 { hairline(ui, x, ry, w); }
            let hov = ui.hover(x, ry, w, ROW1);
            if hov && !d.default { ui.c.rrect(x + 6.0, ry + 6.0, w - 12.0, ROW1 - 12.0, 14.0, p.hover); ui.cursor(Cursor::Hand); }
            radio_mark(ui, x + 20.0, ry + 17.0, d.default);
            ui.c.text_fit(if d.default { F::Bold } else { F::Semi }, 15.0, x + 52.0, ry + 32.5, w - 80.0, p.ink, &d.name);
            if !d.default && ui.clicked(x, ry, w, ROW1) { audio::set_default(&d.id); self.devs = audio::devices(); }
        }
        if devs.is_empty() { row_text(ui, x, y, w, ROW1, "Устройств вывода нет — проверьте драйвер звука", "", 0.0); }
        y += gh + 28.0;
        y = group_title(ui, x, y, "Ещё");
        group(ui, x, y, w, ROW);
        if link_row(ui, x, y, w, ROW, "Микрофоны и классическая панель звука", "Запись, форматы, эффекты", true) { shell_open("mmsys.cpl", None, None, None); }
        y + ROW + 24.0
    }

    fn page_network(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Сеть и Wi-Fi", "Подключения и беспроводные сети.");
        y = group_title(ui, x, y, "Подключения");
        let ads = self.adapters.clone();
        let gh = ads.len().max(1) as f32 * ROW;
        group(ui, x, y, w, gh);
        for (i, a) in ads.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x, ry, w); }
            let mut det = vec![a.desc.clone()];
            if !a.ipv4.is_empty() { det.push(format!("IP {}", a.ipv4)); }
            if a.speed > 0 { det.push(format!("{} Мбит/с", a.speed / 1_000_000)); }
            let hov = ui.hover(x, ry, w, ROW);
            let k = ui.anim(idn("ad_row", i), if hov { 1.0 } else { 0.0 }, 0.04);
            if k > 0.01 { ui.c.rrect(x + 6.0, ry + 6.0, w - 12.0, ROW - 12.0, 16.0, p.hover.a((p.hover.3 as f32 * k) as u8)); }
            if hov { ui.cursor(Cursor::Hand); }
            row_text(ui, x, ry, w, ROW, &a.name, &det.join(", "), 220.0);
            let (st, col) = if a.up { (if a.gateway { "В интернете" } else { "Подключено" }, p.ok) } else { ("Не подключено", p.muted) };
            ui.c.text_right(F::Bold, 14.0, x + w - 46.0, ry + ROW / 2.0 + 5.0, col, st);
            icon(ui.c, Ic::ChevRight, x + w - 38.0 + 3.0 * k, ry + (ROW - 18.0) / 2.0, 18.0, p.faint.mix(p.ink, k));
            if ui.clicked(x, ry, w, ROW) { self.open_sub(Sub::Adapter(a.name.clone())); }
        }
        if ads.is_empty() { row_text(ui, x, y, w, ROW, "Сетевых адаптеров нет", "Похоже, не установлен драйвер сети", 0.0); }
        y += gh + 28.0;

        if self.has_wifi {
            y = group_title(ui, x, y, "Сети Wi-Fi");
            if icon_button(ui, x + w - 36.0, y - 34.0, 32.0, Ic::Refresh, p.muted) { net::wifi_scan(); self.wifi = net::wifi_list(); }
            if !self.net_msg.is_empty() { ui.c.text_right(F::Semi, 13.0, x + w - 44.0, y - 13.0, p.accent, &self.net_msg); }
            let extra = if self.pw_for.is_some() { 56.0 } else { 0.0 };
            let gh = self.wifi.len().max(1) as f32 * ROW + extra;
            group(ui, x, y, w, gh);
            let mut ry = y;
            for (i, nw) in self.wifi.clone().iter().enumerate() {
                let open = self.pw_for.as_deref() == Some(&nw.ssid);
                if i > 0 { hairline(ui, x, ry, w); }
                let bars = match nw.signal { 0..=20 => 1, 21..=45 => 2, 46..=70 => 3, _ => 4 };
                icon(ui.c, Ic::Wifi(bars), x + 18.0, ry + 22.0, 24.0, if nw.connected { p.accent } else { p.ink });
                if nw.secured { icon(ui.c, Ic::Lock, x + 34.0, ry + 36.0, 12.0, p.muted); }
                let st = if nw.connected { "Подключено" } else if !nw.profile.is_empty() { "Сохранена" } else if nw.secured { "С паролем" } else { "Открытая сеть" };
                row_text(ui, x + 40.0, ry, w - 40.0, ROW, &nw.ssid, st, 260.0);
                let mut bx = x + w - 140.0;
                if nw.connected {
                    if button(ui, bx, ry + 16.0, 120.0, 36.0, "Отключить", Btn::Outline) { net::wifi_disconnect(); self.net_msg = "Отключено".into(); }
                } else if !open && button(ui, bx, ry + 16.0, 120.0, 36.0, "Подключить", Btn::Primary) {
                    if nw.secured && nw.profile.is_empty() { self.pw_for = Some(nw.ssid.clone()); self.pw.set(""); ui.inp.focus = 0x9A55; }
                    else { self.net_msg = match net::wifi_connect(nw, None) { Ok(()) => "Подключаюсь…".into(), Err(e) => e }; }
                }
                if !nw.profile.is_empty() && !open {
                    bx -= 108.0;
                    if button(ui, bx, ry + 16.0, 100.0, 36.0, "Забыть", Btn::Ghost) { net::wifi_forget(&nw.profile); self.wifi = net::wifi_list(); }
                }
                if !open && ui.clicked(x, ry, w - 260.0, ROW) { self.open_sub(Sub::Wifi(nw.ssid.clone())); }
                if open {
                    let r = edit(ui, 0x9A55, &mut self.pw, x + 20.0, ry + ROW - 4.0, w - 300.0, 40.0, "Пароль сети", Some(Ic::Lock));
                    if (button(ui, x + w - 270.0, ry + ROW - 4.0, 120.0, 40.0, "Подключить", Btn::Primary) || r.submit) && !self.pw.text.is_empty() {
                        self.net_msg = match net::wifi_connect(nw, Some(&self.pw.text)) { Ok(()) => "Подключаюсь…".into(), Err(e) => e };
                        self.pw_for = None;
                    }
                    if button(ui, x + w - 140.0, ry + ROW - 4.0, 120.0, 40.0, "Отмена", Btn::Ghost) || r.cancel { self.pw_for = None; }
                    ry += 56.0;
                }
                ry += ROW;
            }
            if self.wifi.is_empty() { row_text(ui, x, y, w, ROW, "Ищу сети…", "", 0.0); ui.animate_slow(); }
            y += gh + 28.0;
        }
        y = group_title(ui, x, y, "Ещё");
        group(ui, x, y, w, ROW);
        if link_row(ui, x, y, w, ROW, "Сетевые адаптеры", "Классическое окно: адреса, DNS, общий доступ", true) { shell_open("ncpa.cpl", None, None, None); }
        y + ROW + 24.0
    }

    fn page_apps(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Приложения", &format!("Установлено программ: {}.", self.apps.len()));
        edit(ui, 0xA995, &mut self.apps_q, x, y, w.min(360.0), 40.0, "Найти программу", Some(Ic::Search));
        if button(ui, x + w - 220.0, y + 1.0, 220.0, 38.0, "Программы по умолчанию", Btn::Ghost) { shell_open("ms-settings:defaultapps", None, None, None); }
        y += 56.0;
        let q = self.apps_q.text.to_lowercase();
        let list: Vec<Installed> = self.apps.iter().filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.publisher.to_lowercase().contains(&q)).cloned().collect();
        let gh = list.len().max(1) as f32 * ROW;
        group(ui, x, y, w, gh);
        for (i, a) in list.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if ry > ui.h + 100.0 || ry + ROW < -100.0 { continue; }
            if i > 0 { hairline(ui, x + 44.0, ry, w - 44.0); }
            let hov = ui.hover(x, ry, w, ROW);
            let k = ui.anim(idn("app_row", i), if hov { 1.0 } else { 0.0 }, 0.04);
            if k > 0.01 { ui.c.rrect(x + 6.0, ry + 6.0, w - 12.0, ROW - 12.0, 16.0, p.hover.a((p.hover.3 as f32 * k) as u8)); }
            if hov { ui.cursor(Cursor::Hand); }
            let ic = if !a.icon.is_empty() && file_exists(&a.icon) { crate::shell::apps::IconSrc::Shell(a.icon.clone()) } else { crate::shell::apps::IconSrc::Glyph(Ic::Apps) };
            crate::shell::apps::draw_icon(ui.c, &mut self.ld, &ic, &a.name, x + 18.0, ry + 18.0, 32.0, &p);
            let mut sub = a.publisher.clone();
            if !a.version.is_empty() { if !sub.is_empty() { sub.push_str(", "); } sub.push_str(&format!("версия {}", a.version)); }
            row_text(ui, x + 44.0, ry, w - 44.0, ROW, &a.name, &sub, 250.0);
            if a.size_kb > 0 { ui.c.text_right(F::Medium, 13.0, x + w - 132.0, ry + ROW / 2.0 + 5.0, p.muted, &fmt_size(a.size_kb * 1024)); }
            if button(ui, x + w - 116.0, ry + 16.0, 96.0, 36.0, "Удалить", Btn::Outline) { self.modal = Modal::Uninstall(a.clone()); }
            if ui.clicked(x, ry, w, ROW) { self.open_sub(Sub::App(a.name.clone())); }
        }
        if list.is_empty() { row_text(ui, x, y, w, ROW, "Ничего не нашлось", "Попробуйте часть названия или издателя", 0.0); }
        y + gh + 24.0
    }

    fn page_startup(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Автозагрузка", "Что запускается вместе с системой.");
        let gh = self.starts.len().max(1) as f32 * ROW;
        group(ui, x, y, w, gh);
        for (i, it) in self.starts.clone().iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x + 44.0, ry, w - 44.0); }
            let locked = it.name == "MimiShell";
            let ic = if !locked && it.exe.to_lowercase().ends_with(".exe") && file_exists(&it.exe) { crate::shell::apps::IconSrc::Shell(it.exe.clone()) } else { crate::shell::apps::IconSrc::Glyph(Ic::Rocket) };
            crate::shell::apps::draw_icon(ui.c, &mut self.ld, &ic, &it.name, x + 18.0, ry + 18.0, 32.0, &p);
            let title = if locked { "Оболочка MimiOS".to_string() } else { it.name.clone() };
            let src = match it.src { startup::Src::UserRun | startup::Src::UserFolder => "Для этого пользователя", _ => "Для всех пользователей" };
            row_text(ui, x + 44.0, ry, w - 44.0, ROW, &title, if locked { "Док, Пуск и Mimi" } else { src }, 120.0);
            if locked { ui.c.text_right(F::Semi, 13.5, x + w - 20.0, ry + ROW / 2.0 + 5.0, p.muted, "Всегда"); continue; }
            if toggle(ui, x + w - 64.0, ry + 22.0, it.enabled) {
                let item = it.clone();
                let h = self.hwnd;
                host::later(move || {
                    let ok = startup::set_enabled(&item, !item.enabled);
                    host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.starts = startup::list(); if !ok { s.toast("Не получилось: нужны права администратора."); } });
                    host::redraw(h);
                });
            }
        }
        if self.starts.is_empty() { row_text(ui, x, y, w, ROW, "В автозагрузке пусто", "", 0.0); }
        y += gh + 28.0;
        group(ui, x, y, w, ROW);
        if link_row(ui, x, y, w, ROW, "Расширенный просмотр", "Службы, драйверы, задания и скрытые места, с издателем каждой записи", false) { self.open_autoruns(); }
        y + ROW + 24.0
    }

    fn page_features(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Функции Windows", "MimiOS выключила то, что обычно не нужно. Понадобилось — включите здесь. Применение просит права администратора.");
        let changed: Vec<(usize, bool)> = self.feat.iter().enumerate().filter(|(_, f)| f.0.is_some() && f.0 != Some(f.1)).map(|(i, f)| (i, f.1)).collect();
        if !changed.is_empty() || self.busy {
            // полоса изменений — цветом реплик Mimi, чтобы её нельзя было пропустить
            let t = host::ease_out(ui.appear(0xFEA7, 0.18));
            ui.c.rrect(x, y + (1.0 - t) * 8.0, w, 60.0, 14.0, p.voice.a((255.0 * t) as u8));
            let msg = if self.busy { "Применяю…".to_string() } else { format!("Изменено: {}. Часть заработает после перезагрузки.", changed.len()) };
            ui.c.text_fit(F::Semi, 14.5, x + 20.0, y + 36.0, w - 320.0, p.on_voice, &msg);
            if !self.busy {
                if button(ui, x + w - 140.0, y + 11.0, 124.0, 38.0, "Применить", Btn::Primary) {
                    self.busy = true;
                    let args: Vec<String> = changed.iter().map(|(i, on)| format!("{}={}", features::ALL[*i].id, if *on { "on" } else { "off" })).collect();
                    let h = self.hwnd;
                    host::later(move || {
                        let r = run_elevated_wait(&mimi_exe().to_string_lossy(), &format!("--admin features {}", args.join(" ")));
                        host::with_view(h, |v| {
                            let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) };
                            s.busy = false;
                            s.load(Page::Features);
                            s.toast(match r { Some(0) => "Готово.", Some(3) => "Microsoft Store не скачался. Проверьте интернет и включите его ещё раз.", _ => "Не применилось: нет прав администратора." });
                        });
                        host::redraw(h);
                    });
                }
                let hov = ui.hover(x + w - 264.0, y + 11.0, 116.0, 38.0);
                ui.c.text_center(F::Bold, 14.0, x + w - 206.0, y + 35.0, if hov { p.on_voice } else { p.on_voice.a(190) }, "Отменить");
                if hov { ui.cursor(Cursor::Hand); }
                if ui.clicked(x + w - 264.0, y + 11.0, 116.0, 38.0) { for f in &mut self.feat { f.1 = f.0.unwrap_or(false); } }
            }
            y += 76.0;
        }
        let n = features::ALL.len();
        let gh = n as f32 * ROW;
        group(ui, x, y, w, gh);
        for (i, f) in features::ALL.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if ry > ui.h + 100.0 || ry + ROW < -100.0 { continue; }
            if i > 0 { hairline(ui, x, ry, w); }
            row_text(ui, x, ry, w, ROW, f.title, f.desc, 140.0);
            let Some(&(st, want)) = self.feat.get(i) else { continue };
            match st {
                None => { ui.c.text_right(F::Semi, 13.0, x + w - 20.0, ry + ROW / 2.0 + 5.0, p.faint, "Нет в системе"); }
                Some(_) => {
                    if st != Some(want) { ui.c.text_right(F::Semi, 12.5, x + w - 76.0, ry + ROW / 2.0 + 5.0, p.muted, "изменено"); }
                    if toggle(ui, x + w - 64.0, ry + 22.0, want) && !self.busy { self.feat[i].1 = !want; }
                }
            }
        }
        y + gh + 24.0
    }

    fn page_system(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Система", "Сведения о компьютере, его имя и драйверы.");
        let Some(inf) = self.info.clone() else { return y };
        y = group_title(ui, x, y, "Этот компьютер");
        let rows = [
            ("Система", format!("{} {}, сборка {}", inf.product, inf.version, inf.build)),
            ("Процессор", inf.cpu.clone()),
            ("Ядра", format!("{}, {}", plural(inf.cores as usize, "ядро", "ядра", "ядер"), plural(inf.threads as usize, "поток", "потока", "потоков"))),
            ("Память", fmt_size(inf.ram)),
            ("Видеокарта", inf.gpus.join(", ")),
            ("Работает без перерыва", info::fmt_uptime(inf.uptime_s)),
        ];
        let kh = 46.0;
        let gh = ROW + rows.len() as f32 * kh + 10.0;
        group(ui, x, y, w, gh);
        row_text(ui, x, y, w, ROW, "Имя компьютера", "", 380.0);
        let ew = 220.0;
        let changed = self.pc_name.text.trim() != inf.pc;
        let ex = if changed { x + w - 20.0 - ew - 142.0 } else { x + w - 20.0 - ew };
        let r = edit(ui, 0x9C, &mut self.pc_name, ex, y + 14.0, ew, 40.0, "", None);
        if changed && (button(ui, x + w - 152.0, y + 15.0, 132.0, 38.0, "Переименовать", Btn::Primary) || r.submit) {
            let n = self.pc_name.text.trim().to_string();
            if n.is_empty() || n.len() > 15 || n.chars().any(|c| !(c.is_ascii_alphanumeric() || c == '-')) {
                self.toast("Имя: до 15 латинских букв, цифр и дефисов.");
            } else {
                let h = self.hwnd;
                host::later(move || {
                    let r = run_elevated_wait(&mimi_exe().to_string_lossy(), &format!("--admin rename {n}"));
                    host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.toast(if r == Some(0) { "Новое имя появится после перезагрузки." } else { "Не получилось переименовать." }); });
                    host::redraw(h);
                });
            }
        }
        let mut ry = y + ROW;
        for (k, v) in rows.iter() {
            hairline(ui, x, ry, w);
            ui.c.text(F::Medium, 14.0, x + 20.0, ry + 28.0, p.muted, k);
            ui.c.text_fit(F::Semi, 14.5, x + 220.0, ry + 28.0, w - 240.0, p.ink, v);
            ry += kh;
        }
        y += gh + 28.0;

        y = self.update_group(ui, x, y, w);

        y = group_title(ui, x, y, "Если что-то сломалось");
        group(ui, x, y, w, ROW);
        if link_row(ui, x, y, w, ROW, "Вернуть как было", "Система помнит себя перед каждой установкой и обновлением", false) { self.open_undo(); }
        y += ROW + 28.0;

        y = group_title(ui, x, y, "Оборудование");
        group(ui, x, y, w, ROW);
        let (bad, _) = crate::sys::devices::summary(&self.devices);
        let d = if bad > 0 { format!("{} без драйвера или с ошибкой", plural(bad, "устройство", "устройства", "устройств")) } else { "Что подключено и какие стоят драйверы".to_string() };
        if link_row(ui, x, y, w, ROW, "Устройства и драйверы", &d, false) { self.load(Page::Drivers); }
        y + ROW + 24.0
    }

    fn update_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y = group_title(ui, x, y, "Обновления");
        group(ui, x, y, w, ROW);
        let d = if flag("AutoUpdateCheck", true) { "Новые версии ставятся сами, подробности в Mimi Store" } else { "Автообновление выключено, обновить можно в Mimi Store" };
        if link_row(ui, x, y, w, ROW, &format!("MimiOS {}", crate::sys::update::VERSION), d, false) { spawn_mimi(&["--store", "updates"]); }
        y + ROW + 28.0
    }

    fn page_advanced(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y += self.title(ui, x, y, w, "Дополнительно", "Классические окна Windows для тонкой настройки.");
        let groups = ADVANCED;
        for (g, items) in groups {
            y = group_title(ui, x, y, g);
            group(ui, x, y, w, items.len() as f32 * ROW);
            for (i, (t, d, cmd)) in items.iter().enumerate() {
                let ry = y + i as f32 * ROW;
                if i > 0 { hairline(ui, x, ry, w); }
                if link_row(ui, x, ry, w, ROW, t, d, true) { shell_open(cmd, None, None, None); }
            }
            y += items.len() as f32 * ROW + 28.0;
        }
        y
    }

    fn modal_ui(&mut self, ui: &mut Ui) {
        let p = ui.p;
        match &self.modal {
            Modal::None => {}
            Modal::PackName => self.pack_name_modal(ui),
            Modal::Autorun(e) => { let e = e.clone(); self.autorun_modal(ui, e) }
            Modal::Undo(q, apps) => { let (q, apps) = (q.clone(), apps.clone()); self.undo_modal(ui, q, apps) }
            Modal::PackDelete(id, name) => { let (id, name) = (id.clone(), name.clone()); self.pack_delete_modal(ui, id, name) }
            Modal::KeepMode { device, old, at } => {
                let left = 15.0 - (host::now() - at);
                let (device, old) = (device.clone(), *old);
                if left <= 0.0 { display::set_mode(&device, old); self.mons = display::monitors(); self.modal = Modal::None; return; }
                let (x, y) = modal(ui, 440.0, 190.0);
                ui.c.text(F::Extra, 19.0, x + 24.0, y + 44.0, p.ink, "Оставить это разрешение?");
                ui.c.text(F::Medium, 14.0, x + 24.0, y + 72.0, p.muted, &format!("Иначе через {} с вернётся прежнее.", left.ceil()));
                // полоска обратного отсчёта
                ui.c.rrect(x + 24.0, y + 92.0, 392.0, 4.0, 2.0, p.line);
                ui.c.rrect(x + 24.0, y + 92.0, (392.0 * (left / 15.0) as f32).max(4.0), 4.0, 2.0, p.accent);
                if button(ui, x + 440.0 - 144.0, y + 126.0, 120.0, 40.0, "Оставить", Btn::Primary) { self.modal = Modal::None; }
                if button(ui, x + 440.0 - 274.0, y + 126.0, 120.0, 40.0, "Вернуть", Btn::Ghost) || ui.key(VK_ESCAPE) {
                    display::set_mode(&device, old);
                    self.mons = display::monitors();
                    self.modal = Modal::None;
                }
                ui.animate();
                end_modal(ui);
            }
            Modal::Text(t, body) => {
                let (t, body) = (t.clone(), body.clone());
                let (x, y) = modal(ui, 620.0, 440.0);
                ui.c.text(F::Extra, 19.0, x + 24.0, y + 42.0, p.ink, &t);
                ui.c.rrect(x + 20.0, y + 60.0, 580.0, 300.0, 10.0, p.bg);
                ui.c.push_clip(x + 20.0, y + 60.0, 580.0, 300.0);
                let mut ly = y + 82.0;
                for l in body.lines().rev().take(15).collect::<Vec<_>>().into_iter().rev() {
                    ui.c.text_fit(F::Medium, 13.0, x + 34.0, ly, 552.0, p.ink, l);
                    ly += 19.0;
                }
                ui.c.pop_clip();
                if button(ui, x + 620.0 - 144.0, y + 380.0, 120.0, 40.0, "Готово", Btn::Primary) || ui.key(VK_ESCAPE) || ui.key(VK_RETURN) { self.modal = Modal::None; }
                end_modal(ui);
            }
            Modal::Uninstall(a) => {
                let a = a.clone();
                let (x, y) = modal(ui, 460.0, 190.0);
                ui.c.text(F::Extra, 19.0, x + 24.0, y + 44.0, p.ink, "Удалить программу?");
                ui.c.text_fit(F::Semi, 15.0, x + 24.0, y + 74.0, 412.0, p.ink, &a.name);
                ui.c.text(F::Medium, 13.5, x + 24.0, y + 96.0, p.muted, "Откроется её собственный установщик.");
                if button(ui, x + 460.0 - 134.0, y + 126.0, 110.0, 40.0, "Удалить", Btn::Danger) { run_uninstall(&a.uninstall); self.modal = Modal::None; }
                if button(ui, x + 460.0 - 254.0, y + 126.0, 110.0, 40.0, "Отмена", Btn::Ghost) || ui.key(VK_ESCAPE) { self.modal = Modal::None; }
                end_modal(ui);
            }
        }
    }
}

fn scan_hardware(h: HWND) {
    let r = run_elevated_wait(&mimi_exe().to_string_lossy(), "--admin scan");
    host::with_view(h, |v| {
        let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) };
        s.devices = crate::sys::devices::list();
        s.toast(match r { Some(0) => "Оборудование проверено.", None => "Нужно разрешение администратора.", _ => "Проверка не удалась." });
    });
    host::redraw(h);
}

fn install_drivers(h: HWND, dir: PathBuf) {
    let out = std::env::temp_dir().join("mimi_drivers.txt");
    let _ = std::fs::remove_file(&out);
    let args = format!("--admin drivers \"{}\" \"{}\"", dir.to_string_lossy(), out.to_string_lossy());
    let r = run_elevated_wait(&mimi_exe().to_string_lossy(), &args);
    let text = std::fs::read_to_string(&out).unwrap_or_else(|_| if r.is_none() { "Установка отменена.".into() } else { "pnputil ничего не сообщил.".into() });
    host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.modal = Modal::Text("Установка драйверов".into(), text); s.devices = crate::sys::devices::list(); });
    host::redraw(h);
}

pub fn restart_shell() {
    unsafe {
        let d = FindWindowW(wide("MimiDock").as_ptr(), std::ptr::null());
        if !d.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(d, &mut pid);
            let _ = crate::sys::procs::kill(pid);
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
    }
    spawn_mimi(&["--shell"]);
}

fn radio_mark(ui: &mut Ui, x: f32, y: f32, on: bool) {
    let p = ui.p;
    if on {
        ui.c.circle(x + 10.0, y + 10.0, 10.0, p.accent);
        ui.c.circle(x + 10.0, y + 10.0, 4.0, p.on_accent);
    } else {
        ui.c.ring(x + 10.0, y + 10.0, 9.0, 1.5, p.faint);
    }
}

impl Settings {
    /// боковая панель: название, поиск, разделы со скользящей подложкой
    fn sidebar(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        ui.p = p;
        ui.c.rect(0.0, 0.0, SIDE, ui.h, p.side);
        ui.caption(0.0, 0.0, SIDE, 74.0);
        match self.avatar_img.clone() {
            Some(img) => ui.c.image_round(&img, 20.0, 20.0, 46.0, 46.0, 23.0),
            None => ui.c.image(&art::get(art::Pose::Head), 20.0, 20.0, 46.0, 46.0, 1.0),
        }
        ui.c.text_fit(F::Extra, 16.5, 78.0, 40.0, SIDE - 92.0, p.ink, &self.who.0);
        ui.c.text_fit(F::Semi, 13.0, 78.0, 59.0, SIDE - 92.0, p.muted, &self.who.1);
        let r = edit(ui, 0x5EA4, &mut self.search, 14.0, 84.0, SIDE - 28.0, 42.0, "Найти настройку", Some(Ic::Search));
        // Esc в пустом поиске — назад с подстраницы
        if r.cancel { if self.search.text.is_empty() && self.sub != Sub::None { self.go_back = true; } self.search.set(""); ui.inp.focus = 0; }
        if r.changed { self.sc.reset(); }
        let (sx, sw, ih, step) = (14.0, SIDE - 28.0, 42.0, 45.0);
        let top = 136.0;
        let off = scroll_begin(ui, 0x51DD, &mut self.side_sc, 0.0, top, SIDE, ui.h - top);
        let y0 = top + 4.0 - off;
        let searching = !self.search.text.trim().is_empty();
        let sel = PAGES.iter().position(|pg| pg.0 == self.page).unwrap_or(0);
        // подложка выбранного раздела едет к нему (~200 мс); во время поиска её нет
        let ty = ui.anim(0x51DE, sel as f32 * step, 0.06) + y0;
        if !searching { ui.c.rrect(sx, ty, sw, ih, 13.0, p.glow); }
        let mut pick = None;
        for (i, (pg, name, ic, _)) in PAGES.iter().enumerate() {
            let y = y0 + i as f32 * step;
            let on = self.page == *pg && !searching;
            let hov = ui.hover(sx, y, sw, ih) && ui.inside(0.0, top, SIDE, ui.h - top);
            let k = ui.anim(idn("nav_hov", i), if hov && !on { 1.0 } else { 0.0 }, 0.04);
            if k > 0.01 { ui.c.rrect(sx, y, sw, ih, 13.0, p.side_in.a((255.0 * k) as u8)); }
            if hov && !on { ui.cursor(Cursor::Hand); }
            icon(ui.c, *ic, sx + 14.0, y + 11.0, 20.0, if on { p.on_accent } else { p.muted });
            ui.c.text(if on { F::Extra } else { F::Bold }, 14.5, sx + 46.0, y + 26.5, if on { p.on_accent } else { p.ink }, name);
            if ui.clicked(sx, y, sw, ih) && (!on || self.sub != Sub::None) { pick = Some(*pg); }
        }
        scroll_end(ui, 0x51DD, &mut self.side_sc, 0.0, top, SIDE, ui.h - top, PAGES.len() as f32 * step + 16.0);
        // стрелки вверх/вниз по разделам, когда фокус не в поле ввода
        if ui.inp.focus == 0 && matches!(self.modal, Modal::None) && !self.menu.open {
            if ui.key_mod(VK_DOWN, false, false) && sel + 1 < PAGES.len() { pick = Some(PAGES[sel + 1].0); }
            if ui.key_mod(VK_UP, false, false) && sel > 0 { pick = Some(PAGES[sel - 1].0); }
        }
        // Ctrl+F — в поиск
        if ui.key_mod(0x46, true, false) { ui.inp.focus = 0x5EA4; }
        if let Some(pg) = pick {
            if searching { self.search.set(""); ui.inp.focus = 0; }
            self.load(pg);
            // выбранный раздел должен быть виден в списке
            let ny = sel_y(PAGES.iter().position(|e| e.0 == pg).unwrap_or(0), step);
            self.side_sc.reveal(ny, ny + ih + 8.0);
        }
        ui.p = base;
    }
}

fn sel_y(i: usize, step: f32) -> f32 { i as f32 * step }

impl View for Settings {
    fn frame(&mut self, ui: &mut Ui) {
        self.take_loaded();
        let p = ui.p;
        chrome(ui, SIDE);
        self.sidebar(ui);
        // страница: появляется с небольшим подъёмом (~200 мс) при каждой смене раздела
        let (cx, cy, cw, ch) = (SIDE, 48.0, ui.w - SIDE, ui.h - 48.0);
        let off = scroll_begin(ui, 0xC0, &mut self.sc, cx, cy, cw, ch);
        let w = (cw - 64.0).min(760.0);
        let x = cx + 24.0 + ((cw - 48.0 - w) / 2.0).min(40.0).max(0.0);
        let searching = !self.search.text.trim().is_empty();
        let view_key = if searching { 0x5EA4 } else { self.page as u64 ^ match &self.sub { Sub::None => 0, Sub::App(s) | Sub::Wifi(s) | Sub::Adapter(s) => crate::shell::preview::fnv(s), Sub::Profile(s) => crate::shell::preview::fnv(s) ^ 80, Sub::Zone => 77, Sub::Packs => 78, Sub::Scheme => 79, Sub::Undo => 81, Sub::Autoruns => 82 } };
        let t = host::ease_out(ui.appear(0x9A6E ^ view_key, 0.2));
        let top = cy + 4.0 - off + (1.0 - t) * 12.0;
        groups_begin();
        let sub = self.sub.clone();
        let end = if searching { self.page_search(ui, x, top, w) } else if !self.ready.contains(&self.page) {
            // первый раз раздел читается; короткое ожидание не показываем
            if host::now() - self.load_at > 0.35 { ui.c.text(F::Semi, 15.0, x, top + 60.0, p.muted, "Смотрю, что тут есть…"); } else { ui.animate(); }
            top + 80.0
        } else {
            match (&sub, self.page) {
                (Sub::App(n), _) => self.page_app(ui, x, top, w, n),
                (Sub::Wifi(n), _) => self.page_wifi(ui, x, top, w, n),
                (Sub::Adapter(n), _) => self.page_adapter(ui, x, top, w, n),
                (Sub::Zone, _) => self.page_zone(ui, x, top, w),
                (Sub::Packs, _) => self.page_packs(ui, x, top, w),
                (Sub::Undo, _) => self.page_undo(ui, x, top, w),
                (Sub::Autoruns, _) => self.page_autoruns(ui, x, top, w),
                (Sub::Scheme, _) => self.page_scheme(ui, x, top, w),
                (Sub::Profile(n), _) => self.page_profile(ui, x, top, w, n),
                (_, Page::Look) => self.page_look(ui, x, top, w),
                (_, Page::Display) => self.page_display(ui, x, top, w),
                (_, Page::Sound) => self.page_sound(ui, x, top, w),
                (_, Page::Games) => self.page_games(ui, x, top, w),
                (_, Page::Network) => self.page_network(ui, x, top, w),
                (_, Page::Apps) => self.page_apps(ui, x, top, w),
                (_, Page::Startup) => self.page_startup(ui, x, top, w),
                (_, Page::Power) => self.page_power(ui, x, top, w),
                (_, Page::Input) => self.page_input(ui, x, top, w),
                (_, Page::Time) => self.page_time(ui, x, top, w),
                (_, Page::Privacy) => self.page_privacy(ui, x, top, w),
                (_, Page::Guard) => self.page_guard(ui, x, top, w),
                (_, Page::Features) => self.page_features(ui, x, top, w),
                (_, Page::Mimi) => self.page_mimi(ui, x, top, w),
                (_, Page::System) => self.page_system(ui, x, top, w),
                (_, Page::Drivers) => self.page_drivers(ui, x, top, w),
                (_, Page::Advanced) => self.page_advanced(ui, x, top, w),
            }
        };
        // группы проявляются по очереди сверху вниз (~40 мс между соседними)
        let age = (host::now() - self.shown_at) as f32;
        if age < 1.0 && !host::reduced_motion() {
            for (gx, gy, gw, gh, i) in groups_drawn() {
                let k = host::ease_out(((age - 0.02 - i as f32 * 0.045) / 0.24).clamp(0.0, 1.0));
                if k < 1.0 { ui.c.rect(gx, gy, gw, gh, p.bg.a(((1.0 - k) * 255.0) as u8)); ui.animate(); }
            }
        }
        if t < 1.0 { ui.c.rect(cx, cy, cw, ch, p.bg.a(((1.0 - t) * 200.0) as u8)); }
        scroll_end(ui, 0xC0, &mut self.sc, cx, cy, cw, ch, end - top + 16.0);
        // переход из поиска: прокрутить к найденной строке
        if self.reveal_flash {
            if let Some(fy) = flash_y() {
                self.reveal_flash = false;
                let doc = fy + off - cy;
                if fy < cy + 20.0 || fy > cy + ch - 120.0 { self.sc.target = (doc - ch / 3.0).max(0.0); ui.animate(); }
            }
        }
        if self.go_back { self.go_back = false; self.sub = Sub::None; self.shown_at = host::now(); self.sc.reset(); }
        // выпадающие списки страницы «Экран»
        if let Some(i) = menu(ui, &mut self.menu) {
            match self.menu_for {
                MenuFor::Timeout(sub, set, bat) => { if let Some(t) = sysopts::TIMEOUTS.get(i) { sysopts::write(&sub, &set, bat, t.0); } }
                MenuFor::Button(set) => { sysopts::write(&sysopts::SUB_BUTTONS, &set, false, i as u32); if sysopts::has_battery() { sysopts::write(&sysopts::SUB_BUTTONS, &set, true, i as u32); } }
                MenuFor::Wheel => { if let Some(v) = self.menu_vals.get(i) { sysopts::set_wheel_lines(*v); } }
                MenuFor::Evening => { set_setting("ThemeEvening", &format!("{}", i + 15)); look::set_mode(look::Mode::Auto); }
                MenuFor::Morning => { set_setting("ThemeMorning", &format!("{}", i + 4)); look::set_mode(look::Mode::Auto); }
                MenuFor::Pack(k) => self.pack_menu(k, i),
                MenuFor::Knob(k) => self.knob_menu(k, i),
                MenuFor::Plan(rest) => self.plan_menu(rest, i),
                MenuFor::Autorun => self.autorun_menu(i),
                MenuFor::Modes => {}
            }
            if !matches!(self.menu_for, MenuFor::Modes) { self.menu_for = MenuFor::Modes; } else
            if let Some((dev, nm)) = self.menu_modes.get(i).cloned() {
                let old = self.mons.iter().find(|m| m.device == dev).map(|m| m.cur);
                if old.map(|o| o.w != nm.w || o.h != nm.h || o.hz != nm.hz).unwrap_or(false) {
                    if display::set_mode(&dev, nm) {
                        self.modal = Modal::KeepMode { device: dev, old: old.unwrap(), at: host::now() };
                        self.mons = display::monitors();
                    } else { self.toast("Этот режим монитор не принял."); }
                }
            }
        }
        if let Some((tx_, at)) = self.toast.clone() {
            let age = host::now() - at;
            if age > 3.5 { self.toast = None; } else {
                let k = host::ease_out(((age / 0.18) as f32).min(1.0)) * host::ease_out((((3.5 - age) / 0.25) as f32).min(1.0));
                let tw = ui.c.text_width(F::Semi, 14.0, &tx_) + 40.0;
                let (tx, ty) = (cx + (cw - tw) / 2.0, ui.h - 64.0 + (1.0 - k) * 10.0);
                ui.c.shadow(tx, ty, tw, 42.0, 21.0, 10.0, p.shadow, (60.0 * k) as u8);
                ui.c.rrect(tx, ty, tw, 42.0, 21.0, p.voice.a((255.0 * k) as u8));
                ui.c.text(F::Semi, 14.0, tx + 20.0, ty + 26.5, p.on_voice.a((255.0 * k) as u8), &tx_);
                ui.animate();
            }
        }
        self.modal_ui(ui);
        let esc = matches!(self.modal, Modal::None) && !self.menu.open && ui.inp.focus == 0 && ui.key(VK_ESCAPE);
        if esc && !self.search.text.is_empty() { self.search.set(""); }
        else if (esc || ui.key_mod(VK_BACK, false, false) && ui.inp.focus == 0) && self.sub != Sub::None { self.go_back = true; ui.animate(); }
        else if ui.key_mod(0x57, true, false) || esc { unsafe { PostMessageW(ui.hwnd, WM_CLOSE, 0, 0); } }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id == 5 { host::kill_timer(self.hwnd, 5); return self.page == Page::Games; }
        if id != 1 { return false; }
        match self.page {
            Page::Games => true,
            // обои меняют и с рабочего стола, и по расписанию: отметка «сейчас» идёт за ними
            Page::Look => { let w = current_wallpaper(); let ch = w != self.wall; self.wall = w; ch }
            // раздел ещё не прочитан: ответ обновления не должен его подменить
            _ if !self.ready.contains(&self.page) => false,
            Page::Guard => { let d = guard::Data::read(); let ch = d != self.guard; self.guard = d; ch }
            Page::Network => {
                let wifi = self.has_wifi;
                refresh(self.hwnd, Page::Network, move || {
                    let (a, w) = (net::adapters(), if wifi { net::wifi_list() } else { Vec::new() });
                    Some(Box::new(move |s: &mut Settings| { s.adapters = a; s.wifi = w; }))
                });
                false
            }
            Page::Sound => { if let Some((v, m)) = audio::get() { if (v - self.vol).abs() > 0.01 || m != self.muted { self.vol = v; self.muted = m; return true; } } false }
            Page::Apps => {
                let was = self.apps.len();
                refresh(self.hwnd, Page::Apps, move || { let n = installed(); if n.len() == was { return None; } Some(Box::new(move |s: &mut Settings| s.apps = n)) });
                false
            }
            _ => false,
        }
    }

    fn message(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if msg == self.theme_msg && msg != 0 { host::set_dark(theme_dark()); host::later(move || host::redraw(hwnd)); return Some(0); }
        if msg == WM_COPYDATA {
            let cds = unsafe { &*(lp as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT) };
            if cds.dwData == 0x5E7 {
                let s = unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) };
                let a = from_wide(s).to_lowercase();
                if a == "undo" { self.open_undo(); host::later(move || host::redraw(hwnd)); }
                else if let Some(pg) = PAGES.iter().find(|p| p.3 == a) { self.load(pg.0); host::later(move || host::redraw(hwnd)); }
                return Some(1);
            }
        }
        None
    }

    fn closing(&mut self, _hwnd: HWND) -> bool {
        // закрыли, не подтвердив разрешение, — вернуть прежнее
        if let Modal::KeepMode { device, old, .. } = &self.modal { display::set_mode(device, *old); }
        true
    }

    fn min_size(&self) -> (f32, f32) { (820.0, 520.0) }
}

#[cfg(test)]
mod load_tests {
    use super::*;

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let mut s = blank(Page::Games);
        s.who = ("Mimi".into(), "MIMIOS".into());
        s.ready.push(Page::Games);
        s.load_at = host::now();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        host::snapshot(&mut s, 1100.0, 1700.0, 1.0, &format!("{dir}/games.png"), false, None);
        for (dark, th) in [(false, "light"), (true, "dark")] {
            host::set_dark(dark);
            for (pg, name) in [(Page::Look, "look"), (Page::Mimi, "mimi")] {
                s.page = pg;
                s.ready.push(pg);
                host::snapshot(&mut s, 1100.0, 2000.0, 1.0, &format!("{dir}/{name}_{th}.png"), false, None);
            }
        }
        s.page = Page::Guard;
        s.ready.push(Page::Guard);
        s.guard = guard::Data::sample();
        host::snapshot(&mut s, 1100.0, 1000.0, 1.0, &format!("{dir}/guard.png"), false, None);
    }
    #[test]
    #[ignore = "меряет время на этом компьютере"]
    fn how_long() {
        let mut s = blank(Page::System);
        s.ready = PAGES.iter().map(|p| p.0).collect();
        let t = std::time::Instant::now();
        host::snapshot(&mut s, 2048.0, 1080.0, 1.25, &std::env::temp_dir().join("mimi_frame.png").to_string_lossy(), false, None);
        println!("два кадра во весь экран 2K и запись картинки: {} мс", t.elapsed().as_millis());
        for (p, name, _, _) in PAGES { let t = std::time::Instant::now(); let _ = fetch(*p, true); println!("{name}: {} мс", t.elapsed().as_millis()); }
    }
}
