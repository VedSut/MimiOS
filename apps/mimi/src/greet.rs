//! Свои экраны поверх экранов Windows: блокировка, «Добро пожаловать», выход из системы и Ctrl+Alt+Del.
//!
//! `--greet-service` — служба (LocalSystem). Держит в сеансе за монитором процесс `--greet <сеанс>`, а при входе
//!   запускает ещё `--greet-desk`: та же картинка уже на рабочем столе, пока не появится док.
//! `--greet <сеанс>` живёт на экране входа, следит, что показывает Windows, и рисует свою картинку сверху.
//! `--do <действие>` — выбранное в меню Ctrl+Alt+Del, с правами пользователя.
//!
//! Правила, которые нельзя нарушать:
//! - Пароль спрашивает только Windows. Окна прозрачны для мыши и клавиатуры (кроме меню Ctrl+Alt+Del, где
//!   вводить нечего), нажатые клавиши не читаются: видно лишь, что ввод был.
//! - Запрос прав (UAC) не закрывается никогда.
//! - Что бы ни случилось, картинка уходит сама: по вводу, по времени или вместе с процессом — под ней обычный экран Windows.

use crate::gfx::{Canvas, Img, Rgba, F};
use crate::puppet::{Input, Kind, Life, Puppet};
use crate::util::{env, local_time, log, mimi_exe, wide, windir, MONTHS_GEN, WEEKDAYS};
use crate::widgets::{icon, Ic};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::StationsAndDesktops::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const SERVICE: &str = "MimiGreet";
/// фон без Mimi: из комплекта и сделанный из своей картинки экрана блокировки
pub fn back_default() -> std::path::PathBuf { windir().join(r"Web\Screen\mimios_welcome.png") }
pub fn back_user() -> std::path::PathBuf { windir().join(r"Web\Screen\mimios_welcome_user.png") }

// ------------------------------------------------------------------ служба

static STATUS: AtomicIsize = AtomicIsize::new(0);
/// сеанс, в котором уже здоровались: Windows сообщает о входе и второй раз
static SHOWN: AtomicIsize = AtomicIsize::new(-1);
/// сеанс -> его процесс
static KIDS: Mutex<Option<HashMap<u32, isize>>> = Mutex::new(None);

fn report(state: u32) {
    let st = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS, dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE } else { 0 },
        dwWin32ExitCode: 0, dwServiceSpecificExitCode: 0, dwCheckPoint: 0, dwWaitHint: 0,
    };
    unsafe { SetServiceStatus(STATUS.load(Ordering::Relaxed) as _, &st); }
}

unsafe extern "system" fn control(code: u32, ev: u32, data: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    match code {
        SERVICE_CONTROL_STOP => {
            if let Ok(k) = KIDS.lock() { for h in k.iter().flatten() { TerminateProcess(*h.1 as HANDLE, 0); } }
            report(SERVICE_STOPPED);
            std::process::exit(0);
        }
        SERVICE_CONTROL_SHUTDOWN => { report(SERVICE_STOPPED); std::process::exit(0); }
        SERVICE_CONTROL_SESSIONCHANGE if !data.is_null() => {
            let id = (*(data as *const WTSSESSION_NOTIFICATION)).dwSessionId;
            // запуск процессов — не в обработчике: его ждёт диспетчер служб
            if ev == WTS_SESSION_LOGON && SHOWN.swap(id as isize, Ordering::Relaxed) != id as isize {
                std::thread::spawn(move || if let Err(e) = spawn(id, "--greet-desk", true) { log(&format!("greet desk: {e}")); });
            }
            if matches!(ev, WTS_SESSION_LOGON | WTS_CONSOLE_CONNECT | WTS_SESSION_CREATE) { std::thread::spawn(move || ensure(id)); }
        }
        _ => {}
    }
    0
}

unsafe extern "system" fn service_main(_: u32, _: *mut windows_sys::core::PWSTR) {
    let name = wide(SERVICE);
    STATUS.store(RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(control), std::ptr::null()) as isize, Ordering::Relaxed);
    report(SERVICE_RUNNING);
    std::thread::spawn(|| ensure(WTSGetActiveConsoleSessionId()));
    // после перезагрузки прежние Mimi.exe уже никем не заняты; вход в систему уборкой не задерживаем
    std::thread::spawn(|| { std::thread::sleep(Duration::from_secs(180)); crate::sys::update::sweep(&windir().join("MimiOS")); });
}

pub fn service() {
    let mut name = wide(SERVICE);
    let table = [SERVICE_TABLE_ENTRYW { lpServiceName: name.as_mut_ptr(), lpServiceProc: Some(service_main) }, SERVICE_TABLE_ENTRYW { lpServiceName: std::ptr::null_mut(), lpServiceProc: None }];
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()); }
}

/// в сеансе должен жить один процесс с экранами; упал — поднять, но не бесконечно
fn ensure(session: u32) {
    if session == 0 || session == u32::MAX || session != unsafe { WTSGetActiveConsoleSessionId() } { return; }
    {
        let mut k = KIDS.lock().unwrap();
        let k = k.get_or_insert_with(HashMap::new);
        if k.contains_key(&session) { return; }
        k.insert(session, 0);
    }
    let mut left = 12;
    while left > 0 {
        left -= 1;
        let t0 = Instant::now();
        match spawn(session, &format!("--greet {session}"), false) {
            Ok(h) => unsafe {
                if let Some(k) = KIDS.lock().unwrap().as_mut() { k.insert(session, h); }
                WaitForSingleObject(h as HANDLE, INFINITE);
                if let Some(k) = KIDS.lock().unwrap().as_mut() { k.insert(session, 0); }
                CloseHandle(h as HANDLE);
                // сеанс закончился вместе с процессом
                if user_info(session, WTSConnectState).is_none() { break; }
                if t0.elapsed() > Duration::from_secs(600) { left = 6; }
            },
            // сеанс уже закрывается: поднимать в нём нечего
            Err(_) if user_info(session, WTSConnectState).is_none() => break,
            Err(e) => log(&format!("greet: {e}")),
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    if let Some(k) = KIDS.lock().unwrap().as_mut() { k.remove(&session); }
}

/// запустить себя в сеансе: на экране входа от имени системы или на рабочем столе от имени пользователя
fn spawn(session: u32, args: &str, as_user: bool) -> Result<isize, String> {
    unsafe {
        let err = |w: &str| format!("{w}: {}", GetLastError());
        let mut t: HANDLE = std::ptr::null_mut();
        if as_user {
            if WTSQueryUserToken(session, &mut t) == 0 { return Err(err("user token")); }
        } else {
            let mut me: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &mut me) == 0 { return Err(err("token")); }
            let ok = DuplicateTokenEx(me, TOKEN_ALL_ACCESS, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut t);
            CloseHandle(me);
            if ok == 0 { return Err(err("duplicate")); }
            if SetTokenInformation(t, TokenSessionId, &session as *const u32 as _, 4) == 0 { let e = err("session"); CloseHandle(t); return Err(e); }
        }
        let mut env: *mut core::ffi::c_void = std::ptr::null_mut();
        #[link(name = "userenv")] extern "system" { fn CreateEnvironmentBlock(e: *mut *mut core::ffi::c_void, t: HANDLE, i: BOOL) -> BOOL; fn DestroyEnvironmentBlock(e: *const core::ffi::c_void) -> BOOL; }
        if as_user { CreateEnvironmentBlock(&mut env, t, 0); }
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut desk = wide(if as_user { r"winsta0\default" } else { r"winsta0\winlogon" });
        si.lpDesktop = desk.as_mut_ptr();
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let exe = mimi_exe();
        let mut cmd = wide(&format!("\"{}\" {args}", exe.display()));
        let app = wide(&exe.to_string_lossy());
        let ok = CreateProcessAsUserW(t, app.as_ptr(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, CREATE_UNICODE_ENVIRONMENT, env, std::ptr::null(), &si, &mut pi);
        let e = err("start");
        CloseHandle(t);
        if !env.is_null() { DestroyEnvironmentBlock(env); }
        if ok == 0 { return Err(e); }
        CloseHandle(pi.hThread);
        Ok(pi.hProcess as isize)
    }
}

/// поставить или убрать службу (с правами администратора)
pub fn admin_set(on: bool) -> i32 {
    unsafe {
        let m = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CREATE_SERVICE | SC_MANAGER_CONNECT);
        if m.is_null() { return 5; }
        let name = wide(SERVICE);
        let mut s = OpenServiceW(m, name.as_ptr(), SERVICE_START | SERVICE_STOP | SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS);
        if s.is_null() && on {
            let bin = wide(&format!("\"{}\" --greet-service", windir().join(r"MimiOS\Mimi.exe").display()));
            let title = wide("MimiOS: экран приветствия");
            s = CreateServiceW(m, name.as_ptr(), title.as_ptr(), SERVICE_START | SERVICE_STOP | SERVICE_CHANGE_CONFIG, SERVICE_WIN32_OWN_PROCESS, SERVICE_AUTO_START,
                               SERVICE_ERROR_IGNORE, bin.as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null());
        }
        if s.is_null() { CloseServiceHandle(m); return if on { 1 } else { 0 }; }
        let mode = if on { SERVICE_AUTO_START } else { SERVICE_DISABLED };
        let ok = ChangeServiceConfigW(s, SERVICE_NO_CHANGE, mode, SERVICE_NO_CHANGE, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null());
        if on { StartServiceW(s, 0, std::ptr::null()); } else { let mut st: SERVICE_STATUS = std::mem::zeroed(); ControlService(s, SERVICE_CONTROL_STOP, &mut st); }
        CloseServiceHandle(s);
        CloseServiceHandle(m);
        curtain_parts(on);
        if ok != 0 { 0 } else { 1 }
    }
}

/// экран с часами рисует Mimi, поэтому собственный занавес Windows под ним лишний; при выключении всё возвращается
fn curtain_parts(on: bool) {
    let key = r"SOFTWARE\Policies\Microsoft\Windows\Personalization";
    if on { crate::util::reg_set_dword(crate::util::HKLM, key, "NoLockScreen", 1); } else { crate::util::reg_delete_value(crate::util::HKLM, key, "NoLockScreen"); }
    // синхронизация языков в MimiOS выключена, а её задача зависает и не даёт перезагрузиться
    if on { let _ = crate::util::run_capture("schtasks.exe", &["/change", "/tn", r"\Microsoft\Windows\International\Synchronize Language Settings", "/disable"]); }
    let dir = windir().join(r"SystemApps\Microsoft.LockApp_cw5n1h2txyewy");
    let off = windir().join(r"SystemApps\Microsoft.LockApp_cw5n1h2txyewy.off");
    let (from, to) = if on { (dir, off) } else { (off, dir) };
    if !from.exists() || to.exists() { return; }
    let p = from.to_string_lossy().to_string();
    let _ = crate::util::run_capture("takeown.exe", &["/f", &p, "/r", "/d", "Y"]);
    let _ = crate::util::run_capture("icacls.exe", &[&p, "/grant", "*S-1-5-32-544:F", "/t", "/c", "/q"]);
    let _ = crate::util::run_capture("taskkill.exe", &["/f", "/im", "LockApp.exe"]);
    if let Err(e) = std::fs::rename(&from, &to) { log(&format!("greet: lockapp {e}")); }
}

// ------------------------------------------------------------------ что сейчас на экране

fn user_info(session: u32, what: WTS_INFO_CLASS) -> Option<Vec<u8>> {
    unsafe {
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        let mut n = 0;
        if WTSQuerySessionInformationW(std::ptr::null_mut(), session, what, &mut p, &mut n) == 0 || p.is_null() { return None; }
        let v = std::slice::from_raw_parts(p as *const u8, n as usize).to_vec();
        WTSFreeMemory(p as _);
        Some(v)
    }
}

fn user_name(session: u32) -> String {
    let v: Vec<u16> = user_info(session, WTSUserName).unwrap_or_default().chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    crate::util::from_wide(&v)
}

/// имя рабочего стола, который сейчас видит человек
fn input_desktop() -> String {
    unsafe {
        let d = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if d.is_null() { return String::new(); }
        let mut b = [0u16; 64];
        let mut n = 0;
        GetUserObjectInformationW(d, UOI_NAME, b.as_mut_ptr() as _, 128, &mut n);
        CloseDesktop(d);
        crate::util::from_wide(&b).to_lowercase()
    }
}

/// какие из программ запущены в сеансе
fn running(session: u32, names: &[&str]) -> Vec<bool> {
    let mut out = vec![false; names.len()];
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s == INVALID_HANDLE_VALUE { return out; }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(s, &mut e);
        while ok != 0 {
            let n = crate::util::from_wide(&e.szExeFile);
            if let Some(i) = names.iter().position(|x| x.eq_ignore_ascii_case(&n)) {
                let mut sid = 0;
                if ProcessIdToSessionId(e.th32ProcessID, &mut sid) != 0 && sid == session { out[i] = true; }
            }
            ok = Process32NextW(s, &mut e);
        }
        CloseHandle(s);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Off,
    /// только фон: Windows ещё не сказала, блокировка это или Ctrl+Alt+Del
    Wait,
    Curtain, Hello, Bye, Menu,
}

/// пункты меню Ctrl+Alt+Del
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Do { Lock, Logoff, Monitor, Windows, Cancel, Sleep, Restart, Shutdown }

impl Do {
    const ALL: [Do; 8] = [Do::Lock, Do::Logoff, Do::Monitor, Do::Windows, Do::Cancel, Do::Sleep, Do::Restart, Do::Shutdown];
    fn arg(self) -> &'static str {
        match self { Do::Lock => "lock", Do::Logoff => "logoff", Do::Monitor => "monitor", Do::Sleep => "sleep", Do::Restart => "restart", Do::Shutdown => "shutdown", _ => "" }
    }
    /// место на экране 1080p: карточка по центру
    fn rect(self, w: f32) -> (f32, f32, f32, f32) {
        let x = w / 2.0 - MENU_W / 2.0 + 28.0;
        let row = |i: f32| (x, MENU_Y + 134.0 + i * 64.0, MENU_W - 56.0, 58.0);
        let sq = |i: f32| (w / 2.0 + MENU_W / 2.0 - 28.0 - 58.0 - i * 68.0, MENU_Y + 412.0, 58.0, 58.0);
        match self {
            Do::Lock => row(0.0), Do::Logoff => row(1.0), Do::Monitor => row(2.0), Do::Windows => row(3.0),
            Do::Cancel => (x, MENU_Y + 412.0, MENU_W - 56.0 - 68.0 * 3.0 - 10.0, 58.0),
            Do::Sleep => sq(2.0), Do::Restart => sq(1.0), Do::Shutdown => sq(0.0),
        }
    }
}
const MENU_W: f32 = 520.0;
const MENU_Y: f32 = 290.0;
const MENU_H: f32 = 498.0;

/// действие из меню, уже от имени пользователя и на его рабочем столе
pub fn perform(what: &str) {
    use crate::sys::power;
    match what {
        "lock" => power::lock(), "logoff" => power::logoff(), "sleep" => power::sleep(), "restart" => power::restart(), "shutdown" => power::shutdown(),
        "monitor" => { crate::util::spawn_mimi(&["--monitor"]); }
        _ => {}
    }
}

// ------------------------------------------------------------------ картинка

const INK: Rgba = Rgba(250, 240, 234, 255);
const SOFT: Rgba = Rgba(214, 192, 182, 255);
const DARK: Rgba = Rgba(51, 33, 28, 255);
const CARD: Rgba = Rgba(38, 27, 24, 240);
const TILE: Rgba = Rgba(62, 45, 40, 255);
const PINK: Rgba = Rgba(246, 170, 186, 255);

struct Scene {
    mode: Mode, main: bool, k: f32, name: String,
    back: Canvas, base: Canvas, frame: Canvas, buf: Vec<u8>,
    doll: Option<Puppet>, life: Life, t0: Instant, last: f32, minute: u16,
    sel: Option<Do>, down: Option<Do>, dirty: bool, rested: f32, calm: bool,
}

/// картинка на весь холст с обрезкой краёв
fn cover(dst: &mut Pixmap, src: &Pixmap) {
    let (dw, dh, sw, sh) = (dst.width() as f32, dst.height() as f32, src.width() as f32, src.height() as f32);
    let k = (dw / sw).max(dh / sh);
    let p = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
    dst.draw_pixmap(0, 0, src.as_ref(), &p, Transform::from_scale(k, k).post_translate((dw - sw * k) / 2.0, (dh - sh * k) / 2.0), None);
}

/// то же для непрозрачного фона на весь экран, но в десятки раз быстрее: целые числа и готовые строки
fn stretch(dst: &mut Pixmap, src: &Pixmap) {
    let (dw, dh, sw, sh) = (dst.width() as usize, dst.height() as usize, src.width() as usize, src.height() as usize);
    let k = (dw as f32 / sw as f32).max(dh as f32 / sh as f32);
    let pos = |i: usize, d: usize, s: usize| {
        let v = (((i as f32 + 0.5 - d as f32 / 2.0) / k + s as f32 / 2.0 - 0.5).max(0.0)).min(s as f32 - 1.0);
        let a = v as usize;
        (a, (a + 1).min(s - 1), ((v - a as f32) * 256.0) as u32)
    };
    let xs: Vec<(usize, usize, u32)> = (0..dw).map(|x| { let p = pos(x, dw, sw); (p.0 * 4, p.1 * 4, p.2) }).collect();
    let s = src.data();
    let line = |y: usize, out: &mut Vec<u16>| {
        let row = &s[y * sw * 4..(y + 1) * sw * 4];
        out.clear();
        for &(a, b, f) in &xs { for n in 0..3 { out.push(((row[a + n] as u32 * (256 - f) + row[b + n] as u32 * f) >> 1) as u16); } }
    };
    let (mut top, mut bot): ((usize, Vec<u16>), (usize, Vec<u16>)) = ((usize::MAX, Vec::new()), (usize::MAX, Vec::new()));
    for (y, row) in dst.data_mut().chunks_exact_mut(dw * 4).enumerate() {
        let (a, b, f) = pos(y, dh, sh);
        if top.0 != a { if bot.0 == a { std::mem::swap(&mut top, &mut bot); } else { line(a, &mut top.1); top.0 = a; } }
        if bot.0 != b { line(b, &mut bot.1); bot.0 = b; }
        for ((p, t), u) in row.chunks_exact_mut(4).zip(top.1.chunks_exact(3)).zip(bot.1.chunks_exact(3)) {
            for n in 0..3 { p[n] = ((t[n] as u32 * (256 - f) + u[n] as u32 * f) >> 15) as u8; }
            p[3] = 255;
        }
    }
}

fn avatar(c: &mut Canvas, cx: f32, cy: f32, r: f32) {
    c.circle(cx, cy, r + 5.0, PINK);
    let av = std::path::PathBuf::from(env("ProgramData")).join(r"Microsoft\User Account Pictures\user.png");
    let Ok(p) = Pixmap::load_png(av) else { return };
    let d = ((r * 2.0 * c.s) as u32).max(1);
    let (Some(mut sq), Some(mut m)) = (Pixmap::new(d, d), tiny_skia::Mask::new(d, d)) else { return };
    cover(&mut sq, &p);
    let h = d as f32 / 2.0;
    if let Some(o) = tiny_skia::PathBuilder::from_circle(h, h, h) { m.fill_path(&o, tiny_skia::FillRule::Winding, true, Transform::identity()); }
    sq.apply_mask(&m);
    c.image(&Img::new(sq), cx - r, cy - r, r * 2.0, r * 2.0, 1.0);
}

impl Scene {
    /// `old` — прежняя картинка того же окна: фон и Mimi берутся из неё
    fn new(mode: Mode, w: u32, h: u32, main: bool, name: &str, calm: bool, old: Option<Scene>) -> Scene {
        let k = h as f32 / 1080.0;
        let (back, doll) = match old { Some(o) => (Some(o.back), o.doll), None => (None, None) };
        let back = back.unwrap_or_else(|| {
            let mut back = Canvas::new(w, h, k);
            back.clear(Rgba(46, 33, 34, 255));
            if let Ok(b) = Pixmap::load_png(back_user()).or_else(|_| Pixmap::load_png(back_default())) { stretch(&mut back.pm, &b); }
            back
        });
        let mut doll = if doll.is_some() { doll } else if main { Puppet::new(Kind::Stand, include_bytes!("../assets/img/mimi_stand.png")).map(|p| p.with_hand(include_bytes!("../assets/img/mimi_stand_hand.png"))) } else { None };
        let mut s = Scene { mode, main, k, name: name.into(), back, base: Canvas::new(w, h, k), frame: Canvas::new(w, h, k), buf: Vec::new(), doll: None, life: Life::new(std::process::id()),
                            t0: Instant::now(), last: 0.0, minute: 99, sel: None, down: None, dirty: true, rested: 0.0, calm };
        if let Some(d) = &mut doll { d.prepare(s.tall() * k); }
        s.doll = doll;
        s.paint_base();
        s
    }

    /// рост Mimi: на экране блокировки она крупнее, остальные экраны держат её там же, где картинка Windows
    fn tall(&self) -> f32 { if self.mode == Mode::Curtain { 520.0 } else { 1080.0 * 0.34 } }

    fn phrase(&self) -> &'static str {
        match self.mode { Mode::Hello => "Сейчас всё открою", Mode::Bye => "Пока-пока!", Mode::Curtain => "Я посторожу", _ => "" }
    }

    fn title(&self) -> String {
        let part = match local_time().wHour { 5..=11 => "Доброе утро", 12..=16 => "Добрый день", 17..=22 => "Добрый вечер", _ => "Доброй ночи" };
        let t = if self.mode == Mode::Bye { "До встречи" } else { part };
        if self.name.is_empty() { t.to_string() } else { format!("{t}, {}!", self.name) }
    }

    /// неподвижная часть
    fn paint_base(&mut self) {
        self.base.pm.data_mut().copy_from_slice(self.back.pm.data());
        self.dirty = false;
        if !self.main { return; }
        let c = &mut self.base;
        let cx = c.w() / 2.0;
        match self.mode {
            Mode::Hello | Mode::Bye => {
                let title = self.title();
                let c = &mut self.base;
                let cw = (c.text_width(F::Extra, 40.0, &title) + 130.0).max(460.0);
                c.shadow(cx - cw / 2.0, 350.0, cw, 380.0, 44.0, 40.0, Rgba(20, 10, 12, 255), 110);
                c.rrect(cx - cw / 2.0, 350.0, cw, 380.0, 44.0, CARD);
                avatar(c, cx, 464.0, 77.0);
                c.text_center(F::Extra, 40.0, cx, 614.0, INK, &title);
            }
            Mode::Curtain => {
                let t = local_time();
                self.minute = t.wMinute;
                let clock = format!("{:02}:{:02}", t.wHour, t.wMinute);
                let mut day = WEEKDAYS[t.wDayOfWeek as usize % 7].to_string();
                if let Some(f) = day.chars().next() { day = f.to_uppercase().collect::<String>() + &day[f.len_utf8()..]; }
                let date = format!("{day}, {} {}", t.wDay, MONTHS_GEN[(t.wMonth as usize).clamp(1, 12) - 1]);
                for (d, col) in [(4.0, Rgba(24, 12, 16, 110)), (0.0, INK)] {
                    c.text(F::Extra, 190.0, 92.0, 880.0 + d, col, &clock);
                    c.text(F::Bold, 42.0, 102.0, 950.0 + d * 0.6, col, &date);
                }
            }
            Mode::Menu => {
                let (x, y) = (cx - MENU_W / 2.0, MENU_Y);
                c.shadow(x, y, MENU_W, MENU_H, 40.0, 40.0, Rgba(20, 10, 12, 255), 120);
                c.rrect(x, y, MENU_W, MENU_H, 40.0, CARD);
                avatar(c, x + 74.0, y + 70.0, 38.0);
                let nm = if self.name.is_empty() { "MimiOS" } else { &self.name };
                c.text(F::Extra, 28.0, x + 134.0, y + 66.0, INK, nm);
                c.text(F::Semi, 17.0, x + 134.0, y + 94.0, SOFT, "Что сделать?");
                let w = c.w();
                for a in Do::ALL {
                    let (rx, ry, rw, rh) = a.rect(w);
                    let on = self.sel == Some(a);
                    let (bg, fg) = if on { (PINK, DARK) } else { (TILE, INK) };
                    let press = if on && self.down == Some(a) { 1.5 } else { 0.0 };
                    c.rrect(rx + press, ry + press, rw - press * 2.0, rh - press * 2.0, 19.0, bg);
                    let (ic, t, sub) = match a {
                        Do::Lock => (Ic::Lock, "Заблокировать", ""), Do::Logoff => (Ic::Logout, "Выйти из системы", ""), Do::Monitor => (Ic::Task, "Mimi Monitor", ""),
                        Do::Windows => (Ic::Shield, "Сменить пароль", "в меню Windows"), Do::Cancel => (Ic::Back, "Вернуться", ""),
                        Do::Sleep => (Ic::Sleep, "", ""), Do::Restart => (Ic::Restart, "", ""), Do::Shutdown => (Ic::Power, "", ""),
                    };
                    if t.is_empty() { icon(c, ic, rx + 16.0, ry + 16.0, 26.0, fg); continue; }
                    icon(c, ic, rx + 18.0, ry + 17.0, 24.0, fg);
                    c.text(F::Bold, 19.0, rx + 58.0, ry + 36.0, fg, t);
                    if !sub.is_empty() { let tw = c.text_width(F::Semi, 15.0, sub); c.text(F::Semi, 15.0, rx + rw - tw - 20.0, ry + 35.0, if on { DARK } else { SOFT }, sub); }
                }
                // подпись кнопки питания под курсором
                let tip = match self.sel { Some(Do::Sleep) => "Сон", Some(Do::Restart) => "Перезагрузить", Some(Do::Shutdown) => "Выключить", _ => "" };
                if !tip.is_empty() {
                    let (rx, ry, rw, rh) = self.sel.unwrap().rect(w);
                    let tw = c.text_width(F::Bold, 16.0, tip) + 32.0;
                    let bx = rx + rw / 2.0 - tw / 2.0;
                    c.rrect(bx, ry + rh + 40.0, tw, 38.0, 15.0, INK);
                    c.text_center(F::Bold, 16.0, bx + tw / 2.0, ry + rh + 64.5, DARK, tip);
                }
            }
            Mode::Off | Mode::Wait => {}
        }
    }

    /// что меняется от кадра к кадру: точки в карточке и Mimi с облачком (в единицах 1080p)
    fn areas(&self) -> Vec<(f32, f32, f32, f32)> {
        let (w, h) = (self.base.w(), self.tall());
        let mut v = vec![(w - 330.0 - h * 0.62, 1080.0 - h - 90.0, 330.0 + h * 0.62, h + 90.0)];
        if matches!(self.mode, Mode::Hello | Mode::Bye) { v.push((w / 2.0 - 60.0, 640.0, 120.0, 60.0)); }
        v
    }

    fn draw(&mut self, mut whole: bool) -> Vec<(i32, i32, i32, i32)> {
        if self.mode == Mode::Curtain && self.main && local_time().wMinute != self.minute { self.dirty = true; }
        if self.dirty { self.paint_base(); whole = true; }
        let t = self.t0.elapsed().as_secs_f32();
        let dt = t - self.last;
        self.last = t;
        let (pw, ph) = (self.base.pw() as i32, self.base.ph() as i32);
        let k = self.k;
        let rects: Vec<_> = if whole { vec![(0, 0, pw, ph)] } else {
            self.areas().iter().map(|a| (((a.0 * k) as i32).max(0), ((a.1 * k) as i32).max(0), (((a.0 + a.2) * k) as i32).min(pw), (((a.1 + a.3) * k) as i32).min(ph))).collect()
        };
        for &(x0, y0, x1, y1) in &rects {
            for y in y0..y1 {
                let (a, b) = (((y * pw + x0) * 4) as usize, ((y * pw + x1) * 4) as usize);
                self.frame.pm.data_mut()[a..b].copy_from_slice(&self.base.pm.data()[a..b]);
            }
        }
        if !self.main || self.mode == Mode::Wait { return rects; }
        if matches!(self.mode, Mode::Hello | Mode::Bye) {
            let cx = self.base.w() / 2.0;
            for i in 0..3 {
                let up = ((t * 5.0 - i as f32 * 0.7).sin()).max(0.0);
                self.frame.circle(cx + (i as f32 - 1.0) * 26.0, 672.0 - up * 9.0, 6.5, PINK);
            }
        }
        let tall = self.tall();
        if let Some(d) = &self.doll {
            let says = if self.calm { "" } else { self.phrase() };
            if !says.is_empty() && t > 0.9 && t - dt <= 0.9 { self.life.wink(); }
            let u = tall / 500.0;
            let w = d.size().0 * u;
            let (fx, fy) = (self.base.w() - self.base.w() * 0.07 - w / 2.0, 1080.0 * 0.96);
            // смотрит на курсор, а при входе — на карточку
            let look = if matches!(self.mode, Mode::Curtain | Mode::Menu) {
                let mut p = POINT { x: 0, y: 0 };
                unsafe { GetCursorPos(&mut p); }
                let (dx, dy) = (p.x as f32 / k - fx, p.y as f32 / k - (fy - tall * 0.84));
                let l = dx.hypot(dy).max(1.0);
                let f = (l / 260.0).min(1.0);
                (dx / l * f, dy / l * f)
            } else { (-0.7, -0.1) };
            let asleep = self.mode == Mode::Curtain && self.rested > 45.0;
            let hi = matches!(self.mode, Mode::Hello | Mode::Bye);
            let m = self.life.step(dt.min(0.1), &Input { look: if asleep { None } else { Some(look) }, talk: !says.is_empty() && t < 1.6, joy: if hi { 1.0 } else { 0.35 }, wave: hi, asleep, ..Default::default() });
            let tf = Transform::from_translate(fx * k, fy * k).pre_scale(u * k, u * k).pre_translate(-d.size().0 / 2.0, -500.0);
            d.draw(&mut self.frame.pm, tf, &m, 1.0, None);
            let stay = if self.mode == Mode::Curtain { ((4.0 - t) / 0.25).clamp(0.0, 1.0) } else { 1.0 };
            let a = ((t - 0.25) / 0.2).clamp(0.0, 1.0) * stay;
            if a > 0.0 && !says.is_empty() {
                let tw = self.frame.text_width(F::Semi, 19.0, says);
                let al = |c: Rgba| Rgba(c.0, c.1, c.2, (c.3 as f32 * a) as u8);
                let (bx, by) = (fx - w * 0.5 - tw - 34.0, fy - tall + 34.0 - (1.0 - a) * 8.0);
                self.frame.rrect(bx, by, tw + 40.0, 46.0, 23.0, al(INK));
                self.frame.text(F::Semi, 19.0, bx + 20.0, by + 30.0, al(DARK), says);
            }
        }
        rects
    }

    fn blit(&mut self, dc: HDC, r: (i32, i32, i32, i32)) {
        let (w, h) = (r.2 - r.0, r.3 - r.1);
        if w <= 0 || h <= 0 { return; }
        let pw = self.frame.pw() as i32;
        self.buf.clear();
        for y in r.1..r.3 {
            let (a, b) = (((y * pw + r.0) * 4) as usize, ((y * pw + r.2) * 4) as usize);
            for p in self.frame.pm.data()[a..b].chunks_exact(4) { self.buf.extend_from_slice(&[p[2], p[1], p[0], 255]); }
        }
        unsafe {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..bi.bmiHeader };
            SetDIBitsToDevice(dc, r.0, r.1, w as u32, h as u32, 0, 0, 0, h as u32, self.buf.as_ptr() as _, &bi, DIB_RGB_COLORS);
        }
    }
}

// ------------------------------------------------------------------ окна и слежение

struct App {
    session: u32,
    /// окно на рабочем столе: ждём док
    desk: bool,
    mode: Mode,
    wins: Vec<(isize, Scene)>,
    since: Instant,
    /// экран Windows, поверх которого ничего не показывать, пока он не сменится
    skip: bool,
    logon: Option<Instant>,
    locked: bool,
    input: u32,
    pos: (i32, i32),
    /// когда появился экран входа
    seen: Option<Instant>,
    fade: Option<Instant>,
    slow: bool,
    /// окна остались от предыдущей картинки: проявлять их заново не нужно
    warm: bool,
    /// было прощание: если выключение отменят, оболочку нужно вернуть
    bye: bool,
    /// с какого момента рабочий стол готов или снова виден
    back: Option<Instant>,
    /// когда в последний раз смотрели, не мешает ли что-то выключению
    look: Instant,
}

thread_local! { static APP: RefCell<Option<App>> = const { RefCell::new(None) }; }
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> { APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f))) }

fn last_input() -> u32 {
    unsafe { let mut l = LASTINPUTINFO { cbSize: 8, dwTime: 0 }; GetLastInputInfo(&mut l); l.dwTime }
}
fn cursor() -> (i32, i32) { unsafe { let mut p = POINT { x: 0, y: 0 }; GetCursorPos(&mut p); (p.x, p.y) } }

unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<RECT>)).push(*r); 1 }

impl App {
    /// что показать прямо сейчас
    fn decide(&mut self) -> Mode {
        if self.desk {
            let dock = unsafe { let d = FindWindowW(wide("MimiDock").as_ptr(), std::ptr::null()); !d.is_null() && IsWindowVisible(d) != 0 };
            // панель Windows прячет оболочка: до этого момента рабочий стол не показываем
            let gone = unsafe { let b = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()); !b.is_null() && IsWindowVisible(b) == 0 };
            if !(dock && gone) { self.back = None; }
            let calm = dock && gone && self.back.get_or_insert_with(Instant::now).elapsed().as_secs_f32() > 0.7;
            let age = self.since.elapsed().as_secs_f32();
            return if self.mode == Mode::Hello && ((calm && age > 0.4) || age > 9.0) { Mode::Off } else { Mode::Hello };
        }
        if input_desktop() != "winlogon" { self.skip = false; self.seen = None; return Mode::Off; }
        let seen = *self.seen.get_or_insert_with(Instant::now);
        if unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0 { return if self.skip && self.mode != Mode::Menu { Mode::Off } else { Mode::Bye }; }
        if let Some(t) = self.logon { if t.elapsed() < Duration::from_secs(45) { return Mode::Hello; } self.logon = None; self.skip = true; }
        // вернулись к блокировке: человек отошёл, не введя пароль
        let idle = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(last_input());
        if self.skip {
            if self.locked && idle > 60_000 { self.skip = false; } else { return Mode::Off; }
        }
        if self.locked { return Mode::Curtain; }
        if self.mode == Mode::Menu { return Mode::Menu; }
        // человек вошёл, экран не заблокирован: это запрос прав, Ctrl+Alt+Del или блокировка, о которой ещё не сообщили
        let r = running(self.session, &["LogonUI.exe", "consent.exe", "CredentialUIBroker.exe"]);
        if r[1] || r[2] { self.skip = true; return Mode::Off; }
        if locked_now(self.session) == Some(true) { self.locked = true; return Mode::Curtain; }
        if !r[0] { return Mode::Off; }
        if seen.elapsed() < Duration::from_millis(420) { Mode::Wait } else { Mode::Menu }
    }

    fn open(&mut self, mode: Mode) {
        let name = if self.desk { env("USERNAME") } else { user_name(self.session) };
        // меню принимает ввод; занавес — только первое нажатие, чтобы оно не попало в поле пароля
        let takes = matches!(mode, Mode::Menu | Mode::Curtain);
        let ex = WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW | if takes { 0 } else { WS_EX_TRANSPARENT | WS_EX_NOACTIVATE };
        unsafe {
            let mut mons: Vec<RECT> = Vec::new();
            EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut mons as *mut _ as LPARAM);
            // окна уже стоят на тех же мониторах — сменить в них картинку, экран Windows не мелькнёт
            let fits = !self.wins.is_empty() && self.wins.len() == mons.len() && self.wins.iter().zip(&mons).all(|(w, r)| {
                let mut q: RECT = std::mem::zeroed();
                GetWindowRect(w.0 as HWND, &mut q);
                (q.left, q.top, q.right, q.bottom) == (r.left, r.top, r.right, r.bottom)
            });
            if !fits { self.close(); }
            let mut old: Vec<_> = self.wins.drain(..).collect();
            for r in mons {
                let main = r.left == 0 && r.top == 0;
                let (w, hh) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
                let (h, was) = if old.is_empty() { (std::ptr::null_mut(), None) } else { let o = old.remove(0); (o.0 as HWND, Some(o.1)) };
                let mut scene = Scene::new(mode, w as u32, hh as u32, main, &name, self.desk, was);
                let h = if h.is_null() {
                    let h = CreateWindowExW(ex, wide("MimiGreet").as_ptr(), wide(&scene.title()).as_ptr(), WS_POPUP, r.left, r.top, w, hh,
                                            std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
                    if h.is_null() { continue; }
                    SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA);
                    h
                } else { SetWindowLongPtrW(h, GWL_EXSTYLE, ex as isize); h };
                ShowWindow(h, if takes { SW_SHOW } else { SW_SHOWNOACTIVATE });
                let dc = GetDC(h);
                for a in scene.draw(true) { scene.blit(dc, a); }
                ReleaseDC(h, dc);
                scene.t0 = Instant::now();
                scene.last = 0.0;
                if takes && main { crate::host::force_foreground(h); }
                self.wins.push((h as isize, scene));
            }
            self.warm = fits;
        }
        self.mode = mode;
        self.since = Instant::now();
        self.input = last_input();
        self.pos = cursor();
        self.fade = None;
    }

    fn close(&mut self) {
        for (h, _) in self.wins.drain(..) { unsafe { DestroyWindow(h as HWND); } }
        self.mode = Mode::Off;
        self.fade = None;
    }

    /// выключение отменили: Windows успела закрыть оболочку, а рабочий стол остался
    fn revive(&mut self) {
        if self.mode == Mode::Bye { self.bye = true; self.back = None; return; }
        if !self.bye || self.desk { return; }
        if input_desktop() == "winlogon" { self.back = None; return; }
        let t = *self.back.get_or_insert_with(Instant::now);
        if t.elapsed() < Duration::from_millis(2500) { return; }
        (self.bye, self.back) = (false, None);
        let alive = unsafe {
            let m = OpenMutexW(0x0010_0000, 0, wide(r"Local\MimiOS.Shell").as_ptr()); // SYNCHRONIZE
            if !m.is_null() { CloseHandle(m); }
            !m.is_null()
        };
        if alive || !running(self.session, &["explorer.exe"])[0] { return; }
        let s = self.session;
        std::thread::spawn(move || if let Err(e) = spawn(s, "--shell", true) { log(&format!("greet shell: {e}")); });
    }

    fn tick(&mut self) {
        let want = self.decide();
        self.revive();
        if want != self.mode {
            if want == Mode::Off {
                // на рабочем столе картинка растворяется, на экране входа её уже не видно
                if self.desk && self.fade.is_none() { self.fade = Some(Instant::now()); }
                if !self.desk { self.close(); }
            } else { self.open(want); }
        }
        if self.wins.is_empty() { return; }
        let age = self.since.elapsed().as_secs_f32();
        if self.mode == Mode::Curtain || self.mode == Mode::Bye {
            // был ввод: клавиша или кнопка мыши (само движение мыши не считается). Что именно нажали, не узнаём
            let (i, p) = (last_input(), cursor());
            let click = unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) | GetAsyncKeyState(VK_RBUTTON as i32)) != 0 };
            // занавес узнаёт о вводе сам; сюда попадает, только если окно не получило фокус
            let focus = self.mode == Mode::Curtain && self.wins.iter().any(|w| w.0 == unsafe { GetForegroundWindow() } as isize);
            // экран входа Windows, появляясь, забирает фокус: вернуть его себе
            if self.mode == Mode::Curtain && !focus && self.fade.is_none() && age < 5.0 {
                if let Some(w) = self.wins.iter().find(|w| w.1.main) {
                    crate::host::force_foreground(w.0 as HWND);
                }
            }
            let hit = !focus && i != self.input && (p == self.pos || click);
            if i != self.input { for w in &mut self.wins { w.1.rested = 0.0; } } else { for w in &mut self.wins { w.1.rested += w.1.t0.elapsed().as_secs_f32() - w.1.last; } }
            (self.input, self.pos) = (i, p);
            let grace = if self.mode == Mode::Bye { 1.5 } else { 0.6 };
            // программы закрываются дольше пяти секунд: Windows уже спрашивает, что с ними делать, и вопрос нужно показать
            if self.mode == Mode::Bye && self.fade.is_none() && age > 6.0 && self.look.elapsed() > Duration::from_millis(500) {
                self.look = Instant::now();
                if running(self.session, &["explorer.exe"])[0] { self.skip = true; self.fade = Some(Instant::now()); }
            }
            if self.fade.is_none() && ((hit && age > grace) || (self.mode == Mode::Bye && age > 40.0)) { self.skip = true; self.fade = Some(Instant::now()); }
        }
        let out = self.fade.map(|f| f.elapsed().as_secs_f32() / 0.22).unwrap_or(0.0);
        if out >= 1.0 {
            if self.desk { std::process::exit(0); }
            let lift = self.mode == Mode::Curtain;
            self.close();
            // под нашим занавесом бывает и занавес Windows: Esc поднимает его, а пустому полю пароля не мешает
            if lift { give_back(); std::thread::spawn(|| { std::thread::sleep(Duration::from_millis(60)); if input_desktop() == "winlogon" { esc(); } }); }
            return;
        }
        let alpha = if (self.desk || self.warm) && self.fade.is_none() { 1.0 } else { (age / 0.12).min(1.0) * (1.0 - out) };
        self.slow = self.mode == Mode::Curtain && self.wins.iter().all(|w| w.1.rested > 47.0);
        for (h, s) in &mut self.wins {
            unsafe {
                SetLayeredWindowAttributes(*h as HWND, 0, (alpha * 255.0) as u8, LWA_ALPHA);
                // док и Mimi с рабочего стола появляются позже и встали бы поверх приветствия
                if self.desk { SetWindowPos(*h as HWND, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
                if s.main || s.dirty {
                    let dc = GetDC(*h as HWND);
                    for r in s.draw(false) { s.blit(dc, r); }
                    ReleaseDC(*h as HWND, dc);
                }
            }
        }
    }

    /// первое нажатие на занавесе: убрать его; true — нажатие использовано
    fn lift(&mut self) -> bool {
        if self.mode != Mode::Curtain { return false; }
        // клавиши, которыми экран заблокировали, ещё отпускаются
        if self.fade.is_none() && self.since.elapsed().as_secs_f32() > 0.35 { self.skip = true; self.fade = Some(Instant::now()); }
        true
    }

    fn act(&mut self, a: Do) {
        self.close();
        self.skip = true;
        if a == Do::Windows { give_back(); return; }
        let session = self.session;
        give_back();
        std::thread::spawn(move || {
            // закрыть меню Windows под нашим: Esc возвращает на рабочий стол
            for _ in 0..20 {
                if input_desktop() != "winlogon" { break; }
                esc();
                std::thread::sleep(Duration::from_millis(120));
            }
            if !a.arg().is_empty() { if let Err(e) = spawn(session, &format!("--do {}", a.arg()), true) { log(&format!("greet do: {e}")); } }
        });
    }
}

unsafe extern "system" fn below(h: HWND, lp: LPARAM) -> BOOL {
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(h, &mut r);
    if IsWindowVisible(h) == 0 || r.right - r.left < 400 || r.bottom - r.top < 300 { return 1; }
    *(lp as *mut HWND) = h;
    0
}
/// вернуть фокус окну Windows, которое было под нашим
fn give_back() {
    unsafe {
        let mut h: HWND = std::ptr::null_mut();
        EnumWindows(Some(below), &mut h as *mut _ as LPARAM);
        if !h.is_null() { SetForegroundWindow(h); }
    }
}

fn esc() {
    unsafe {
        let mut i: [INPUT; 2] = std::mem::zeroed();
        for (n, e) in i.iter_mut().enumerate() { e.r#type = INPUT_KEYBOARD; e.Anonymous.ki.wVk = VK_ESCAPE; e.Anonymous.ki.wScan = 1; if n == 1 { e.Anonymous.ki.dwFlags = KEYEVENTF_KEYUP; } }
        SendInput(2, i.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

/// заблокирован ли сеанс, по словам самой Windows
fn locked_now(session: u32) -> Option<bool> {
    let v = user_info(session, WTSSessionInfoEx)?;
    if v.len() < std::mem::size_of::<WTSINFOEXW>() { return None; }
    let x = unsafe { std::ptr::read_unaligned(v.as_ptr() as *const WTSINFOEXW) };
    match unsafe { x.Data.WTSInfoExLevel1.SessionFlags } { 0 => Some(true), 1 => Some(false), _ => None }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = ((lp & 0xFFFF) as u16 as i16 as f32, ((lp >> 16) & 0xFFFF) as u16 as i16 as f32);
    let at = |s: &Scene| { let (x, y) = (xy.0 / s.k, xy.1 / s.k); Do::ALL.into_iter().find(|a| { let r = a.rect(s.base.w()); x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3 }) };
    let scene = |f: &mut dyn FnMut(&mut Scene)| { with(|a| if let Some(w) = a.wins.iter_mut().find(|w| w.0 == h as isize) { f(&mut w.1) }); };
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            scene(&mut |s| for r in s.draw(true) { s.blit(dc, r); });
            EndPaint(h, &ps);
            0
        }
        // окно открылось под неподвижным курсором — это ещё не выбор
        WM_MOUSEMOVE if with(|a| a.pos == cursor()) == Some(true) => 0,
        WM_MOUSEMOVE => { scene(&mut |s| if s.mode == Mode::Menu { let n = at(s); if n.is_some() && n != s.sel { s.sel = n; s.dirty = true; } }); 0 }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_KEYDOWN | WM_SYSKEYDOWN if with(|a| a.lift()) == Some(true) => 0,
        WM_LBUTTONDOWN => { scene(&mut |s| if s.mode == Mode::Menu { s.down = at(s); s.dirty = true; }); 0 }
        WM_LBUTTONUP => {
            let mut go = None;
            scene(&mut |s| if s.mode == Mode::Menu { if s.down.is_some() && s.down == at(s) { go = s.down; } s.down = None; s.dirty = true; });
            if let Some(a) = go { with(|x| x.act(a)); }
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            let mut go = None;
            let back = GetKeyState(VK_SHIFT as i32) < 0;
            scene(&mut |s| if s.mode == Mode::Menu {
                let n = Do::ALL.len();
                let i = s.sel.and_then(|x| Do::ALL.iter().position(|a| *a == x));
                let step = |d: usize| Some(Do::ALL[i.map(|i| (i + d) % n).unwrap_or(if d == 1 { 0 } else { n - 1 })]);
                match vk {
                    VK_ESCAPE => go = Some(Do::Cancel),
                    VK_RETURN | VK_SPACE => go = s.sel,
                    VK_TAB if back => s.sel = step(n - 1),
                    VK_DOWN | VK_RIGHT | VK_TAB => s.sel = step(1),
                    VK_UP | VK_LEFT => s.sel = step(n - 1),
                    _ => {}
                }
                s.dirty = true;
            });
            if let Some(a) = go { with(|x| x.act(a)); }
            0
        }
        WM_WTSSESSION_CHANGE => {
            with(|a| match wp as u32 {
                WTS_SESSION_LOCK => { a.locked = true; a.skip = false; }
                WTS_SESSION_UNLOCK => { a.locked = false; a.skip = true; a.close(); }
                WTS_SESSION_LOGON => { a.locked = false; a.skip = false; a.logon = Some(Instant::now()); }
                _ => {}
            });
            0
        }
        // монитор подключили или сменилось разрешение: окна собрать заново
        WM_DISPLAYCHANGE => { with(|a| { let m = a.mode; if m != Mode::Off && a.wins.first().map(|w| w.0) == Some(h as isize) { a.open(m); } }); 0 }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

pub fn run(args: &[String], desk: bool) {
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let session = args.first().and_then(|a| a.parse().ok()).unwrap_or(0);
        let class = wide("MimiGreet");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        RegisterClassW(&wc);
        if !desk {
            let spy = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            if WTSRegisterSessionNotification(spy, NOTIFY_FOR_THIS_SESSION) == 0 { log(&format!("greet: session events {}", GetLastError())); }
        }
        // никто не вошёл — это экран входа: закрыть его так же, как блокировку
        let locked = !desk && (user_name(session).is_empty() || locked_now(session) == Some(true));
        APP.with(|a| *a.borrow_mut() = Some(App { session, desk, mode: Mode::Off, wins: Vec::new(), since: Instant::now(), skip: false, logon: None, locked, input: last_input(), pos: cursor(), seen: None, fade: None, slow: false, warm: false, bye: false, back: None, look: Instant::now() }));
        let mut m: MSG = std::mem::zeroed();
        loop {
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if m.message == WM_QUIT { return; }
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            let wait = with(|a| { a.tick(); if a.wins.is_empty() { 70 } else if a.slow { 110 } else { 30 } }).unwrap_or(30);
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, wait, QS_ALLINPUT);
        }
    }
}
