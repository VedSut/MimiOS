//! Оболочка MimiOS: док снизу по центру, свой Пуск и поиск, всплывающие окна дока, питомец.
//! Панель задач Windows скрыта, рабочий стол остаётся за проводником.

pub mod apps;
pub mod clip;
pub mod dock;
pub mod drag;
pub mod focus;
pub mod emoji;
pub mod foreign;
pub mod stats;
pub mod hook;
pub mod gamebar;
pub mod clips;
pub mod guard;
pub mod media;
pub mod notify;
pub mod osd;
pub mod overview;
pub mod phone;
pub mod pick;
pub mod popup;
pub mod preview;
pub mod remind;
pub mod run;
pub mod say;
pub mod search;
pub mod snap;
pub mod snip;
pub mod start;
pub mod switcher;
pub mod tour;
pub mod deskmenu;
pub mod deskwidgets;
pub mod tray;
pub mod wins;

use crate::host;
use crate::sys::net;
use crate::util::*;
use std::cell::RefCell;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct Shell {
    pub apps: Vec<apps::App>,
    pub dock_pins: Vec<String>,
    pub start_pins: Vec<String>,
    pub wins: Vec<wins::Win>,
    pub fg: isize,
    pub flash: Vec<isize>,
    pub vol: Option<(f32, bool)>,
    pub net: net::Status,
    pub batt: Option<(u8, bool)>,
    pub lang: String,
    pub engine: search::Engine,
    pub dock: HWND,
    pub start: HWND,
    pub popup: HWND,
    pub pet: HWND,
    pub fullscreen: bool,
    pub has_tray: bool,
    /// часы в доке: секунды, дата
    pub clock: (bool, bool),
    /// что сейчас играет
    pub media: Option<media::Now>,
    /// заряд мыши, клавиатуры, наушников
    pub periph: Vec<crate::sys::periph::Dev>,
}

thread_local! { static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) }; }

/// доступ к состоянию оболочки (короткий: не вызывать отрисовку других окон изнутри)
pub fn with<R>(f: impl FnOnce(&mut Shell) -> R) -> R {
    SHELL.with(|s| f(s.borrow_mut().as_mut().expect("shell")))
}

/// оболочка без окон: для картинок дока и всплывающих окон в тестах
#[cfg(test)]
pub fn fake(periph: Vec<crate::sys::periph::Dev>) {
    let none = std::ptr::null_mut();
    SHELL.with(|s| *s.borrow_mut() = Some(Shell {
        apps: apps::builtins(), dock_pins: ["files", "settings", "store", "care"].map(|k| format!("mimi:{k}")).to_vec(), start_pins: Vec::new(), wins: Vec::new(), fg: 0, flash: Vec::new(), vol: Some((0.6, false)),
        net: net::Status { link: net::Link::Wifi(3), name: "Дом".into() }, batt: Some((80, false)), lang: "RU".into(), engine: search::Engine::new(),
        dock: none, start: none, popup: none, pet: none, fullscreen: false, has_tray: true, clock: (false, true), media: None, periph,
    }));
}

pub fn try_with<R>(f: impl FnOnce(&mut Shell) -> R) -> Option<R> {
    SHELL.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

// ------------------------------------------------------------------ панель задач Windows

fn taskbars() -> Vec<HWND> {
    let mut v = Vec::new();
    unsafe {
        let t = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if !t.is_null() { v.push(t); }
        let mut prev: HWND = std::ptr::null_mut();
        loop {
            let s = FindWindowExW(std::ptr::null_mut(), prev, wide("Shell_SecondaryTrayWnd").as_ptr(), std::ptr::null());
            if s.is_null() { break; }
            v.push(s);
            prev = s;
        }
    }
    v
}

pub fn hide_taskbar() {
    unsafe {
        for t in taskbars() {
            if IsWindowVisible(t) != 0 {
                let mut abd: APPBARDATA = std::mem::zeroed();
                abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
                abd.hWnd = t;
                abd.lParam = ABS_AUTOHIDE as isize;
                SHAppBarMessage(ABM_SETSTATE, &mut abd);
                ShowWindow(t, SW_HIDE);
            }
        }
    }
}

pub fn restore_taskbar() {
    unsafe {
        for t in taskbars() {
            let mut abd: APPBARDATA = std::mem::zeroed();
            abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
            abd.hWnd = t;
            abd.lParam = ABS_ALWAYSONTOP as isize;
            SHAppBarMessage(ABM_SETSTATE, &mut abd);
            ShowWindow(t, SW_SHOW);
        }
    }
}

// ------------------------------------------------------------------ панель приложения (резерв места под док)

pub const APPBAR_MSG: u32 = WM_APP + 30;

pub fn appbar_register(h: HWND, reserve_px: i32) {
    unsafe {
        let mut abd: APPBARDATA = std::mem::zeroed();
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        abd.hWnd = h;
        abd.uCallbackMessage = APPBAR_MSG;
        SHAppBarMessage(ABM_NEW, &mut abd);
    }
    appbar_pos(h, reserve_px);
}

pub fn appbar_pos(h: HWND, reserve_px: i32) {
    unsafe {
        let m = primary_monitor();
        // место под док раздаёт Проводник; без него говорим Windows сами
        if crate::owndesk::here() {
            let mut r = RECT { bottom: m.bottom - reserve_px, ..m };
            SystemParametersInfoW(SPI_SETWORKAREA, 0, &mut r as *mut RECT as _, SPIF_SENDCHANGE);
            return;
        }
        let mut abd: APPBARDATA = std::mem::zeroed();
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        abd.hWnd = h;
        abd.uEdge = ABE_BOTTOM;
        abd.rc = RECT { left: m.left, top: m.bottom - reserve_px, right: m.right, bottom: m.bottom };
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        abd.rc.top = abd.rc.bottom - reserve_px;
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }
}

pub fn appbar_remove(h: HWND) {
    unsafe {
        let mut abd: APPBARDATA = std::mem::zeroed();
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        abd.hWnd = h;
        SHAppBarMessage(ABM_REMOVE, &mut abd);
    }
}

// ------------------------------------------------------------------ передний план

pub fn force_foreground(h: HWND) { host::force_foreground(h) }

// ------------------------------------------------------------------ состояние

pub fn refresh_status() -> bool { status_from(crate::sys::audio::get(), Some(net::status())) }

/// то же раз в две секунды из дока: сеть спрашиваем, когда в ней что-то менялось, и раз в 10 секунд (сила Wi-Fi)
pub fn poll_status() -> bool {
    thread_local! { static AT: std::cell::Cell<(f64, f64)> = const { std::cell::Cell::new((0.0, 0.0)) }; }
    let now = host::now();
    let (mut last, mut until) = AT.with(|a| a.get());
    // адрес и шлюз приходят чуть позже самого подключения: ещё немного следим внимательно
    if net::changed() { until = now + 10.0; }
    // в игре на весь экран дока не видно
    let slow = with(|s| s.fullscreen);
    if slow && now - last < 10.0 { AT.with(|a| a.set((last, until))); return false; }
    let ask = now < until || now - last >= 10.0;
    if ask { last = now; }
    AT.with(|a| a.set((last, until)));
    status_from(crate::sys::audio::poll(), ask.then(net::status))
}

fn status_from(vol: Option<(f32, bool)>, netst: Option<net::Status>) -> bool {
    let batt = crate::sys::power::battery();
    let mut lang = current_lang();
    with(|s| {
        let netst = netst.unwrap_or_else(|| s.net.clone());
        // окно консоли раскладку не сообщает: показываем прежнюю
        if lang == "00" { lang = if s.lang.is_empty() { "EN".into() } else { s.lang.clone() }; }
        let changed = s.vol.map(|v| ((v.0 * 100.0) as i32, v.1)) != vol.map(|v| ((v.0 * 100.0) as i32, v.1))
            || s.net.link != netst.link || s.batt != batt || s.lang != lang;
        s.vol = vol;
        s.net = netst;
        s.batt = batt;
        s.lang = lang;
        changed
    })
}

pub fn current_lang() -> String {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let hkl = GetKeyboardLayout(tid) as usize & 0xFFFF;
        match hkl {
            0x0409 | 0x0809 => "EN".into(),
            0x0419 => "RU".into(),
            0x0422 => "UK".into(),
            0x0423 => "BE".into(),
            0x043F => "KZ".into(),
            0x0407 => "DE".into(),
            x => format!("{:02X}", x & 0xFF),
        }
    }
}

pub fn next_lang() {
    unsafe {
        let fg = GetForegroundWindow();
        PostMessageW(fg, WM_INPUTLANGCHANGEREQUEST, 0, 1); // HKL_NEXT
    }
}

pub fn refresh_windows() -> bool {
    let list = wins::list();
    let fg = wins::foreground_root();
    with(|s| {
        let changed = list.len() != s.wins.len() || list.iter().zip(s.wins.iter()).any(|(a, b)| a.hwnd != b.hwnd || a.title != b.title || a.minimized != b.minimized) || s.fg != fg;
        s.flash.retain(|h| list.iter().any(|w| w.hwnd == *h) && *h != fg);
        s.wins = list;
        s.fg = fg;
        changed
    })
}

/// пришли новые данные о заряде мыши, клавиатуры, наушников
pub fn periph_news() {
    let v = crate::sys::periph::devices();
    let (dock, pop) = with(|s| { s.periph = v; (s.dock, s.popup) });
    host::redraw(dock);
    if host::visible(pop) { host::redraw(pop); }
    for (t, b) in crate::sys::periph::take_notes() { notify::push(&t, &b, "", None); }
}

pub fn reload_apps() {
    let a = apps::catalog();
    with(|s| {
        s.dock_pins = apps::load_pins("DockPins", &a, apps::default_dock);
        s.start_pins = apps::load_pins("StartPins", &a, apps::default_start);
        s.apps = a;
    });
}

/// Mimi Settings что-то поменяла: закрепления, питомец
pub fn on_settings_changed() {
    crate::room::asked();
    reload_apps();
    crate::sys::quick::sync_night(false);
    start::reload_avatar();
    with(|s| s.clock = (flag("DockSeconds", false), flag("DockDate", true)));
    media::refresh();
    crate::sys::periph::ask();
    dock::load_flags();
    dock::resize();
    hook::load_flags();
    stats::sync();
    crate::replay::sync();
    crate::pet::dress();
    guard::sync();
    phone::sync();
    deskwidgets::sync();
    crate::wall::sync();
    crate::owndesk::sync();
    let pet = with(|s| s.pet);
    let want = flag("Pet", true);
    if want && pet.is_null() {
        let h = crate::pet::create();
        with(|s| s.pet = h);
    } else if !want && !pet.is_null() {
        unsafe { DestroyWindow(pet); }
        with(|s| s.pet = std::ptr::null_mut());
    }
    host::redraw(with(|s| s.dock));
}

// ------------------------------------------------------------------ смена обоев

fn rotate_stamp() -> String {
    let t = local_time();
    if setting("WallRotateEvery").as_deref() == Some("hour") { format!("{}-{}-{} {}", t.wYear, t.wMonth, t.wDay, t.wHour) }
    else { format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay) }
}

/// отсчёт заново: следующая смена — в следующий день или час
pub fn mark_rotated() { set_setting("WallRotatedOn", &rotate_stamp()); }

/// картинки для смены: своя папка или подборка MimiOS (Astolfo)
pub fn rotation_set() -> Vec<std::path::PathBuf> {
    let img = |p: &std::path::Path| p.extension().map(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "bmp")).unwrap_or(false);
    let list = |d: std::path::PathBuf| -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_file() && img(p)).collect()).unwrap_or_default();
        v.sort();
        v
    };
    let dir = setting("WallRotateDir").unwrap_or_default();
    if !dir.is_empty() {
        let v = list(std::path::PathBuf::from(&dir));
        if !v.is_empty() { return v; }
    }
    // img0.jpg — та же картинка, что astolfo_1: берём её, только если подборки нет
    let v = list(windir().join(r"Web\Wallpaper\MimiOS"));
    if !v.is_empty() { return v; }
    vec![windir().join(r"Web\Wallpaper\Windows\img0.jpg")].into_iter().filter(|p| p.exists()).collect()
}

/// следующие обои из набора (меню рабочего стола, смена по расписанию)
pub fn next_wallpaper() {
    let v = rotation_set();
    if v.is_empty() { return; }
    let cur = crate::settings::current_wallpaper().to_lowercase();
    let i = v.iter().position(|p| p.to_string_lossy().to_lowercase() == cur).map(|i| (i + 1) % v.len()).unwrap_or(0);
    crate::settings::set_wallpaper(&v[i].to_string_lossy());
}

/// раз в минуту из дока: пора ли сменить обои
pub fn wall_tick() {
    if !flag("WallRotate", false) { return; }
    let st = rotate_stamp();
    if setting("WallRotatedOn").as_deref() == Some(st.as_str()) { return; }
    // в игре на весь экран обои не трогаем (смена перерисовывает рабочий стол): сменим сразу после неё
    if with(|s| s.fullscreen) { return; }
    set_setting("WallRotatedOn", &st);
    std::thread::spawn(next_wallpaper);
}

pub const COPYDATA_CMD: usize = 0x434D_4421; // "CMD!"

/// команда оболочке из другого процесса Mimi (`util::shell_cmd`)
pub fn from_cmd_copydata(lp: LPARAM) -> bool {
    #[repr(C)] struct Cds { data: usize, len: u32, ptr: *const u16 }
    let c = unsafe { &*(lp as *const Cds) };
    if c.data != COPYDATA_CMD || c.ptr.is_null() { return false; }
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(c.ptr, c.len as usize / 2) });
    host::later(move || match s.as_str() {
        "tour" => tour::start(),
        "start" => start::toggle(start::Mode::Start),
        "climb" => crate::pet::climb(),
        "timer" => popup::open_over_dock(popup::Kind::Timer),
        "quick" => popup::open_over_dock(popup::Kind::Quick),
        "phone-on" => { std::thread::spawn(|| crate::care::phone::firewall(true)); }
        "phone-off" => { std::thread::spawn(|| crate::care::phone::firewall(false)); }
        "phone" => phone::open(),
        c if c.starts_with("phone-give:") => phone::give(&c[11..]),
        "night" => crate::sys::quick::sync_night(true),
        c if c.starts_with("files:") => {
            let (dir, sel) = c[6..].split_once('|').unwrap_or((&c[6..], ""));
            let mut a = vec!["--files", crate::files::RELAYED, dir];
            if !sel.is_empty() { a.extend(["--select", sel]); }
            spawn_mimi(&a);
        }
        c if c.starts_with("say:") => say::answer(&c[4..]),
        c if c.starts_with("wall:") => crate::wall::said(&c[5..]),
        c if c.starts_with("replay:") => gamebar::replay_said(&c[7..]),
        _ => {}
    });
    true
}

pub fn reload_apps_if_changed() {
    if start::should_rescan() { reload_apps(); }
}

pub fn run_cmd(c: &search::Cmd) {
    use search::Cmd;
    match c {
        Cmd::Shutdown => crate::sys::power::shutdown(),
        Cmd::Restart => crate::sys::power::restart(),
        Cmd::Sleep => crate::sys::power::sleep(),
        Cmd::Logoff => crate::sys::power::logoff(),
        Cmd::Lock => crate::sys::power::lock(),
        Cmd::EmptyBin => unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), 0); },
        Cmd::Run(e, a) => { shell_open(e, if a.is_empty() { None } else { Some(a) }, None, None); }
        Cmd::Settings(p) => { spawn_mimi(&["--settings", p]); }
        Cmd::Url(u) => { shell_open(u, None, None, None); }
        Cmd::Timer(0, _) => popup::open_over_dock(popup::Kind::Timer),
        Cmd::Timer(secs, text) => remind::add_timer(*secs, text),
        Cmd::Pomodoro => remind::pomodoro(),
        Cmd::Store => { spawn_mimi(&["--store"]); }
        Cmd::Tour => tour::start(),
        Cmd::Pick => pick::start(),
        Cmd::Say(s) => say::run(s),
        Cmd::Care(t) => { spawn_mimi(&["--care", t]); }
    }
}

/// главная функция режима оболочки
/// оболочка упала: поднять новую. Три сбоя подряд, каждый в первую минуту, — остаётся панель задач Windows
fn rise() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let now = windows_sys::Win32::System::SystemInformation::GetTickCount64();
        let was = std::env::var("MIMI_CRASH").unwrap_or_default();
        let mut p = was.split(':').map(|v| v.parse::<u64>().unwrap_or(0));
        let (n, at) = (p.next().unwrap_or(0), p.next().unwrap_or(0));
        let n = if n > 0 && now.saturating_sub(at) < 60_000 { n + 1 } else { 1 };
        if n > 3 {
            // новая версия не держится: открыть страницу, где её можно вернуть
            if crate::sys::update::previous().is_some() { spawn_mimi(&["--store", "updates"]); }
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg("--shell").env("MIMI_CRASH", format!("{n}:{now}")).spawn();
        }
    });
}

type Fault = unsafe extern "system" fn(*const *const i32) -> i32;
#[link(name = "kernel32")] extern "system" { fn SetUnhandledExceptionFilter(f: Option<Fault>) -> Option<Fault>; }

/// Откуда пришли к ошибке: адреса внутри Mimi.exe, найденные на стеке. По ним и файлу .pdb видно место в коде
unsafe fn trail(ctx: *const u8) -> String {
    use windows_sys::Win32::System::{LibraryLoader::GetModuleHandleW, Memory::*};
    if ctx.is_null() { return String::new(); }
    // CONTEXT для x64: Rsp лежит на 0x98, Rip на 0xF8
    let (sp, ip) = (*(ctx.add(0x98) as *const usize), *(ctx.add(0xF8) as *const usize));
    let base = GetModuleHandleW(std::ptr::null()) as usize;
    let size = *((base + *((base + 0x3C) as *const u32) as usize + 0x50) as *const u32) as usize;
    let mut m: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
    if VirtualQuery(sp as _, &mut m, std::mem::size_of_val(&m)) == 0 || m.State != MEM_COMMIT { return String::new(); }
    let end = m.BaseAddress as usize + m.RegionSize;
    let on_stack = (sp & !7..end).step_by(8).take(400).map(|a| *(a as *const usize));
    std::iter::once(ip).chain(on_stack).filter(|a| (base + 0x1000..base + size).contains(a)).take(14).map(|a| format!(" {:x}", a - base)).collect()
}

/// первое поле EXCEPTION_POINTERS — запись об ошибке, она начинается с кода
unsafe extern "system" fn fault(e: *const *const i32) -> i32 {
    let code = **e;
    log(&format!("fault: {code:08x}{}", trail(*(e as *const *const u8).add(1))));
    restore_taskbar();
    rise();
    0
}

pub fn run() {
    if crate::sys::update::shell_raise() { return; }
    // одна оболочка на сеанс
    unsafe {
        // после сбоя прошлая оболочка ещё закрывается: даём ей до пяти секунд
        let mut left = if std::env::var("MIMI_CRASH").is_ok() { 25 } else { 0 };
        loop {
            let m = windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, wide("Local\\MimiOS.Shell").as_ptr());
            if m.is_null() || GetLastError() != ERROR_ALREADY_EXISTS { break; }
            if left == 0 { return; }
            left -= 1;
            CloseHandle(m);
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    host::init_process();
    // если оболочка упадёт, панель задач должна вернуться
    std::panic::set_hook(Box::new(|i| { log(&format!("panic: {i}")); restore_taskbar(); rise(); }));
    unsafe { SetUnhandledExceptionFilter(Some(fault)); }
    let a = apps::catalog();
    let sh = Shell {
        dock_pins: apps::load_pins("DockPins", &a, apps::default_dock),
        start_pins: apps::load_pins("StartPins", &a, apps::default_start),
        apps: a,
        wins: Vec::new(),
        fg: 0,
        flash: Vec::new(),
        vol: None,
        net: net::Status { link: net::Link::None, name: String::new() },
        batt: None,
        lang: String::new(),
        engine: search::Engine::new(),
        dock: std::ptr::null_mut(),
        start: std::ptr::null_mut(),
        popup: std::ptr::null_mut(),
        pet: std::ptr::null_mut(),
        fullscreen: false,
        has_tray: false,
        clock: (flag("DockSeconds", false), flag("DockDate", true)),
        media: None,
        periph: Vec::new(),
    };
    SHELL.with(|s| *s.borrow_mut() = Some(sh));
    hide_taskbar();
    // при входе Windows показывает свою панель ещё раз, уже после нас: первые секунды следим чаще, чем раз в секунду
    std::thread::spawn(|| for _ in 0..500 { std::thread::sleep(std::time::Duration::from_millis(30)); hide_taskbar(); });
    let dock = dock::create();
    let start = start::create();
    let popup = popup::create();
    preview::create();
    notify::create();
    switcher::create();
    snip::create();
    pick::create();
    snap::create();
    foreign::create();
    overview::create();
    run::create();
    osd::create();
    stats::create();
    guard::create();
    phone::create();
    clip::create(dock);
    emoji::create();
    with(|s| { s.dock = dock; s.start = start; s.popup = popup; });
    refresh_windows();
    refresh_status();
    hook::install(dock);
    media::start(dock);
    crate::sys::periph::start(dock as isize);
    crate::sys::zone::start();
    // цвета заголовков и консоли: один раз для этой версии оформления
    if setting("WindowsLook").as_deref() != Some("3") { set_setting("WindowsLook", "3"); std::thread::spawn(|| { crate::look::windows_accent(); crate::look::tell_windows(); }); }
    std::thread::spawn(crate::sys::sysfont::sync);
    crate::look::wallpaper_changed();
    crate::look::tick();
    #[link(name = "wtsapi32")] extern "system" { fn WTSRegisterSessionNotification(h: HWND, flags: u32) -> i32; }
    unsafe { WTSRegisterSessionNotification(dock, 0); }
    if flag("Pet", true) {
        let pet = crate::pet::create();
        with(|s| s.pet = pet);
    }
    crate::replay::sync();
    guard::sync();
    std::thread::spawn(crate::sys::virustotal::register);
    crate::sys::update::hello();
    crate::sys::undo::hello();
    crate::room::tidy();
    crate::sys::update::background_check();
    deskwidgets::sync();
    crate::wall::sync();
    crate::owndesk::sync();
    // программы, которые не встали при первом входе (не было интернета)
    if setting("StorePending").map(|s| !s.trim().is_empty()).unwrap_or(false) {
        std::thread::spawn(|| { std::thread::sleep(std::time::Duration::from_secs(120)); spawn_mimi(&["--store-pending"]); });
    }
    // приветствие при входе (один раз за сеанс)
    if flag("Voice", true) { crate::sounds::play_once_per_session("logon"); }
    host::render(dock);
    host::run();
    restore_taskbar();
}

#[cfg(test)]
mod tests {
    /// цена опросов дока: cargo test --release polls -- --ignored --nocapture
    #[test]
    #[ignore]
    fn polls() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let t = |n: &str, k: u32, f: &mut dyn FnMut()| { f(); let a = std::time::Instant::now(); for _ in 0..k { f(); } println!("{n}: {:.3} мс", a.elapsed().as_secs_f64() * 1000.0 / k as f64); };
        t("настройка из реестра", 200, &mut || { crate::util::flag("PetDance", true); });
        t("громкость", 50, &mut || { crate::sys::audio::get(); });
        t("громкость, как в доке", 50, &mut || { crate::sys::audio::poll(); });
        t("уровень звука", 50, &mut || { crate::sys::audio::peak(); });
        t("сеть", 50, &mut || { crate::sys::net::status(); });
        t("окна", 50, &mut || { super::wins::list(); });
        t("трей", 50, &mut || { super::tray::any(); });
        t("загрузка ЦП", 50, &mut || { crate::sys::procs::CpuTotal::new().sample(); });
    }
}
