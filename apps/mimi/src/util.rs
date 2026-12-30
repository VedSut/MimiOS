//! Мелкие системные помощники: строки, реестр, запуск программ, пути, буфер обмена.

use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

pub fn from_wide(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() { return String::new(); }
    let mut n = 0;
    while *p.add(n) != 0 { n += 1; }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

// ------------------------------------------------------------------ реестр

pub const HKCU: HKEY = HKEY_CURRENT_USER;
pub const HKLM: HKEY = HKEY_LOCAL_MACHINE;

pub fn reg_open(root: HKEY, path: &str, write: bool) -> Option<HKEY> {
    unsafe {
        let mut k: HKEY = std::ptr::null_mut();
        let p = wide(path);
        let r = if write {
            RegCreateKeyExW(root, p.as_ptr(), 0, std::ptr::null(), 0, KEY_READ | KEY_WRITE, std::ptr::null(), &mut k, std::ptr::null_mut())
        } else {
            RegOpenKeyExW(root, p.as_ptr(), 0, KEY_READ, &mut k)
        };
        if r == 0 { Some(k) } else { None }
    }
}

pub fn reg_close(k: HKEY) { unsafe { RegCloseKey(k); } }

fn reg_raw(root: HKEY, path: &str, name: &str) -> Option<(u32, Vec<u8>)> {
    let k = reg_open(root, path, false)?;
    unsafe {
        let n = wide(name);
        let mut ty = 0u32;
        let mut size = 0u32;
        if RegQueryValueExW(k, n.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut size) != 0 {
            reg_close(k);
            return None;
        }
        let mut buf = vec![0u8; size as usize + 2];
        let r = RegQueryValueExW(k, n.as_ptr(), std::ptr::null(), &mut ty, buf.as_mut_ptr(), &mut size);
        reg_close(k);
        if r != 0 { return None; }
        buf.truncate(size as usize);
        Some((ty, buf))
    }
}

pub fn reg_str(root: HKEY, path: &str, name: &str) -> Option<String> {
    let (ty, b) = reg_raw(root, path, name)?;
    if ty != REG_SZ && ty != REG_EXPAND_SZ && ty != REG_MULTI_SZ { return None; }
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let s = from_wide(&w);
    Some(if ty == REG_EXPAND_SZ { expand_env(&s) } else { s })
}

/// строка как записана, без подстановки %переменных%
pub fn reg_text(root: HKEY, path: &str, name: &str) -> Option<String> {
    let (ty, b) = reg_raw(root, path, name)?;
    if ty != REG_SZ && ty != REG_EXPAND_SZ { return None; }
    Some(from_wide(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
}

pub fn reg_multi(root: HKEY, path: &str, name: &str) -> Vec<String> {
    let Some((_, b)) = reg_raw(root, path, name) else { return Vec::new() };
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    w.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

pub fn reg_dword(root: HKEY, path: &str, name: &str) -> Option<u32> {
    let (ty, b) = reg_raw(root, path, name)?;
    if ty == REG_DWORD && b.len() >= 4 { Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]])) } else { None }
}

pub fn reg_bin(root: HKEY, path: &str, name: &str) -> Option<Vec<u8>> { reg_raw(root, path, name).map(|r| r.1) }

pub fn reg_set_str(root: HKEY, path: &str, name: &str, v: &str) -> bool { reg_set_text(root, path, name, v, false) }

pub fn reg_set_text(root: HKEY, path: &str, name: &str, v: &str, expand: bool) -> bool {
    let Some(k) = reg_open(root, path, true) else { return false };
    unsafe {
        let n = wide(name);
        let d = wide(v);
        let r = RegSetValueExW(k, if name.is_empty() { std::ptr::null() } else { n.as_ptr() }, 0, if expand { REG_EXPAND_SZ } else { REG_SZ }, d.as_ptr() as _, (d.len() * 2) as u32);
        reg_close(k);
        r == 0
    }
}

pub fn reg_set_multi(root: HKEY, path: &str, name: &str, v: &[String]) -> bool {
    let Some(k) = reg_open(root, path, true) else { return false };
    let mut d: Vec<u16> = Vec::new();
    for s in v { d.extend(s.encode_utf16()); d.push(0); }
    d.push(0);
    unsafe {
        let n = wide(name);
        let r = RegSetValueExW(k, n.as_ptr(), 0, REG_MULTI_SZ, d.as_ptr() as _, (d.len() * 2) as u32);
        reg_close(k);
        r == 0
    }
}

pub fn reg_set_dword(root: HKEY, path: &str, name: &str, v: u32) -> bool {
    let Some(k) = reg_open(root, path, true) else { return false };
    unsafe {
        let n = wide(name);
        let r = RegSetValueExW(k, n.as_ptr(), 0, REG_DWORD, &v as *const u32 as _, 4);
        reg_close(k);
        r == 0
    }
}

pub fn reg_set_bin(root: HKEY, path: &str, name: &str, v: &[u8]) -> bool {
    let Some(k) = reg_open(root, path, true) else { return false };
    unsafe {
        let n = wide(name);
        let r = RegSetValueExW(k, n.as_ptr(), 0, REG_BINARY, v.as_ptr(), v.len() as u32);
        reg_close(k);
        r == 0
    }
}

pub fn reg_delete_value(root: HKEY, path: &str, name: &str) -> bool {
    let Some(k) = reg_open(root, path, true) else { return false };
    unsafe {
        let n = wide(name);
        let r = RegDeleteValueW(k, n.as_ptr());
        reg_close(k);
        r == 0
    }
}

/// значения ключа: (имя, строка)
pub fn reg_values(root: HKEY, path: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(k) = reg_open(root, path, false) else { return out };
    unsafe {
        let mut i = 0;
        let mut data = vec![0u8; 8192];
        let mut name = vec![0u16; 16384];
        loop {
            let mut nlen = name.len() as u32;
            let mut ty = 0u32;
            let mut dlen = data.len() as u32;
            let r = RegEnumValueW(k, i, name.as_mut_ptr(), &mut nlen, std::ptr::null(), &mut ty, data.as_mut_ptr(), &mut dlen);
            // длинное значение не должно прятать те, что идут за ним
            if r == ERROR_MORE_DATA && dlen as usize > data.len() { data.resize(dlen as usize + 2, 0); continue; }
            if r != 0 { break; }
            i += 1;
            if ty == REG_SZ || ty == REG_EXPAND_SZ {
                let w: Vec<u16> = data[..dlen as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                out.push((from_wide(&name[..nlen as usize]), from_wide(&w)));
            }
        }
        reg_close(k);
    }
    out
}

pub fn reg_subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(k) = reg_open(root, path, false) else { return out };
    unsafe {
        let mut i = 0;
        loop {
            let mut name = [0u16; 512];
            let mut nlen = name.len() as u32;
            let r = RegEnumKeyExW(k, i, name.as_mut_ptr(), &mut nlen, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            if r != 0 { break; }
            out.push(from_wide(&name[..nlen as usize]));
            i += 1;
        }
        reg_close(k);
    }
    out
}

// ------------------------------------------------------------------ настройки MimiOS (HKCU\Software\MimiOS)

pub const MIMI_KEY: &str = r"Software\MimiOS";

pub fn setting(name: &str) -> Option<String> { reg_str(HKCU, MIMI_KEY, name) }
pub fn set_setting(name: &str, v: &str) { reg_set_str(HKCU, MIMI_KEY, name, v); }
pub fn flag(name: &str, default: bool) -> bool {
    match setting(name).as_deref() { Some("1") => true, Some("0") => false, _ => default }
}
pub fn set_flag(name: &str, v: bool) { set_setting(name, if v { "1" } else { "0" }); }

pub fn theme_dark() -> bool {
    match setting("Theme").as_deref() {
        Some("light") => false,
        Some("dark") => true,
        _ => reg_dword(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme") != Some(1),
    }
}

/// сообщение, которым приложения MimiOS сообщают друг другу о смене темы
pub fn theme_msg() -> u32 {
    unsafe { RegisterWindowMessageW(wide("MimiOS.ThemeChanged").as_ptr()) }
}

pub fn broadcast_theme() {
    unsafe {
        let m = theme_msg();
        PostMessageW(HWND_BROADCAST, m, 0, 0);
    }
}

// ------------------------------------------------------------------ окружение и пути

pub fn expand_env(s: &str) -> String {
    unsafe {
        let w = wide(s);
        let mut buf = vec![0u16; 2048];
        let n = windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32);
        if n == 0 { return s.to_string(); }
        if n as usize > buf.len() {
            buf.resize(n as usize, 0);
            windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW(w.as_ptr(), buf.as_mut_ptr(), n);
        }
        from_wide(&buf)
    }
}

pub fn env(name: &str) -> String { std::env::var(name).unwrap_or_default() }

pub fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    unsafe {
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        if SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p) == 0 {
            let s = from_pwstr(p);
            windows_sys::Win32::System::Com::CoTaskMemFree(p as _);
            Some(PathBuf::from(s))
        } else { None }
    }
}

pub fn home() -> PathBuf { PathBuf::from(env("USERPROFILE")) }

pub struct UserDirs { pub desktop: PathBuf, pub downloads: PathBuf, pub documents: PathBuf, pub pictures: PathBuf, pub music: PathBuf, pub videos: PathBuf }

pub fn user_dirs() -> UserDirs {
    use windows_sys::Win32::UI::Shell::*;
    let h = home();
    UserDirs {
        desktop: known_folder(&FOLDERID_Desktop).unwrap_or(h.join("Desktop")),
        downloads: known_folder(&FOLDERID_Downloads).unwrap_or(h.join("Downloads")),
        documents: known_folder(&FOLDERID_Documents).unwrap_or(h.join("Documents")),
        pictures: known_folder(&FOLDERID_Pictures).unwrap_or(h.join("Pictures")),
        music: known_folder(&FOLDERID_Music).unwrap_or(h.join("Music")),
        videos: known_folder(&FOLDERID_Videos).unwrap_or(h.join("Videos")),
    }
}

/// папка Windows. Не из переменной среды: её может подменить любая программа пользователя, а по этому пути работают и процессы с правами системы
pub fn windir() -> PathBuf {
    let mut b = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW(b.as_mut_ptr(), 260) };
    if n == 0 || n >= 260 { PathBuf::from(r"C:\Windows") } else { PathBuf::from(from_wide(&b)) }
}

/// Переменные среды сейчас, а не на момент запуска: программы для разработчиков дописывают себя в PATH,
/// и видеть их надо сразу, без нового входа
pub fn fresh_env() {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    #[link(name = "userenv")] extern "system" { fn CreateEnvironmentBlock(e: *mut *mut u16, t: HANDLE, i: i32) -> i32; fn DestroyEnvironmentBlock(e: *const u16) -> i32; }
    unsafe {
        let mut t: HANDLE = std::ptr::null_mut();
        // TOKEN_DUPLICATE | TOKEN_QUERY
        if OpenProcessToken(GetCurrentProcess(), 0x000A, &mut t) == 0 { return; }
        let mut env: *mut u16 = std::ptr::null_mut();
        if CreateEnvironmentBlock(&mut env, t, 0) != 0 {
            let mut p = env;
            while *p != 0 {
                let n = (0..).take_while(|i| *p.add(*i) != 0).count();
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                // имена вида «=C:» служебные
                if let Some((k, v)) = s.split_once('=') { if !k.is_empty() { std::env::set_var(k, v); } }
                p = p.add(n + 1);
            }
            DestroyEnvironmentBlock(env);
        }
        CloseHandle(t);
    }
}

pub fn mimi_exe() -> PathBuf { std::env::current_exe().unwrap_or_else(|_| windir().join(r"MimiOS\Mimi.exe")) }

pub fn user_name() -> String {
    unsafe {
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        // отображаемое имя (если задано), иначе имя входа
        if windows_sys::Win32::Security::Authentication::Identity::GetUserNameExW(3, buf.as_mut_ptr(), &mut n) != 0 && n > 0 {
            let s = from_wide(&buf);
            if !s.is_empty() { return s; }
        }
    }
    env("USERNAME")
}

/// рабочая область основного монитора: (left, top, right, bottom), полный экран
pub fn work_area() -> ((i32, i32, i32, i32), (i32, i32)) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rc as *mut RECT as _, 0);
        ((rc.left, rc.top, rc.right, rc.bottom), (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)))
    }
}

pub fn monitor_rect(hwnd: HWND, work: bool) -> RECT {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let m = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(m, &mut mi);
        if work { mi.rcWork } else { mi.rcMonitor }
    }
}

pub fn primary_monitor() -> RECT {
    unsafe {
        RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }
    }
}

// ------------------------------------------------------------------ запуск

/// точно ли открывать нечего. Проводник о пропаже не сообщает, поэтому проверяем заранее; всё непонятное считаем существующим
fn missing(target: &str, dir: Option<&str>) -> bool {
    use windows_sys::Win32::Storage::FileSystem::SearchPathW;
    let t = target.trim().trim_matches('"');
    if t.is_empty() { return true; }
    let l = t.to_lowercase();
    if t.contains(['%', '*', '?']) && !l.contains("://") || t.starts_with("::") || l.starts_with("shell:") || l.starts_with("www.") { return false; }
    if let Some((s, _)) = t.split_once(':') {
        // «схема:адрес», а не буква диска
        if s.len() > 1 && !s.contains(['\\', '/', '.', ' ']) { return !reg_exists(s); }
    }
    if t.contains(['\\', '/']) {
        let p = Path::new(t);
        let p = match dir { Some(d) if p.is_relative() => Path::new(d).join(p), _ => p.to_path_buf() };
        return !p.exists() && !["exe", "com", "bat", "cmd", "lnk"].iter().any(|e| PathBuf::from(format!("{}.{e}", p.display())).exists());
    }
    if dir.is_some_and(|d| Path::new(d).join(t).exists()) { return false; }
    let n = wide(t);
    for e in ["", ".exe", ".com", ".bat", ".cmd", ".msc", ".cpl", ".lnk"] {
        let (e, mut b) = (wide(e), [0u16; 600]);
        if unsafe { SearchPathW(std::ptr::null(), n.as_ptr(), e.as_ptr(), 600, b.as_mut_ptr(), std::ptr::null_mut()) } != 0 { return false; }
    }
    // программы, которые записали себя в «App Paths»: chrome, winword и другие
    let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{t}{}", if l.ends_with(".exe") { "" } else { ".exe" });
    reg_str(HKCU, &key, "").is_none() && reg_str(HKLM, &key, "").is_none()
}

/// известна ли Windows такая схема адресов
fn reg_exists(scheme: &str) -> bool {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut k = std::ptr::null_mut();
        let ok = RegOpenKeyExW(HKEY_CLASSES_ROOT, wide(scheme).as_ptr(), 0, KEY_READ, &mut k) == 0;
        if ok { RegCloseKey(k); }
        ok
    }
}

/// открыть файл/ссылку/программу через оболочку; verb: None = по умолчанию
pub fn shell_open(target: &str, args: Option<&str>, verb: Option<&str>, dir: Option<&str>) -> bool {
    // оболочка работает с высшими правами, но программам их не передаёт: те запускает Проводник
    if verb != Some("runas") && is_admin() {
        if missing(target, dir) { unsafe { SetLastError(ERROR_FILE_NOT_FOUND); } return false; }
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX); }
        if crate::sys::desktop::explorer_open(target, args, verb, dir) { return true; }
        if target.to_lowercase().ends_with(".exe") {
            if let Some(h) = spawn_user(target, args.unwrap_or(""), dir, true) { unsafe { CloseHandle(h); } return true; }
        } else if crate::shell::focus::desk::gone() || crate::owndesk::here() {
            // документы и ссылки без Проводника открывает наш же помощник с обычными правами
            let line = ["--open", target, args.unwrap_or(""), verb.unwrap_or(""), dir.unwrap_or("")].iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ");
            if let Some(h) = spawn_user(&mimi_exe().to_string_lossy(), &line, None, true) { unsafe { CloseHandle(h); } return true; }
        }
        log(&format!("open without rights failed: {target}"));
        return false;
    }
    unsafe {
        let t = wide(target);
        let a = args.map(wide);
        let v = verb.map(wide);
        let d = dir.map(wide);
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        sei.lpVerb = v.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
        sei.lpFile = t.as_ptr();
        sei.lpParameters = a.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
        sei.lpDirectory = d.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
        sei.nShow = SW_SHOWNORMAL;
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
        ShellExecuteExW(&mut sei) != 0
    }
}

/// запустить с повышением прав и дождаться; Some(код выхода)
pub fn run_elevated_wait(exe: &str, args: &str) -> Option<u32> { elevated(exe, args, false) }

/// то же, но окно программы видно: у установщика есть свой мастер
pub fn run_elevated_visible(exe: &str, args: &str) -> Option<u32> { elevated(exe, args, true) }

/// ждать процесс; если у потока есть окна, они продолжают перерисовываться
unsafe fn wait_process(h: HANDLE) {
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if crate::host::window_count() == 0 { WaitForSingleObject(h, INFINITE); return; }
    let what = QS_PAINT | QS_TIMER | QS_SENDMESSAGE | QS_POSTMESSAGE;
    loop {
        if MsgWaitForMultipleObjects(1, &h, 0, INFINITE, what) == WAIT_OBJECT_0 { return; }
        let mut m: MSG = std::mem::zeroed();
        // ввод не трогаем: щелчки по ждущему окну не должны запустить второе такое же действие
        while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE | (what << 16)) != 0 {
            if m.message == WM_QUIT { PostQuitMessage(m.wParam as i32); return; }
            DispatchMessageW(&m);
        }
    }
}

fn elevated(exe: &str, args: &str, visible: bool) -> Option<u32> {
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let t = wide(exe);
        let a = wide(args);
        let v = wide("runas");
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        sei.lpVerb = v.as_ptr();
        sei.lpFile = t.as_ptr();
        sei.lpParameters = a.as_ptr();
        sei.nShow = if visible { SW_SHOWNORMAL } else { SW_HIDE as i32 };
        if ShellExecuteExW(&mut sei) == 0 || sei.hProcess.is_null() { return None; }
        wait_process(sei.hProcess);
        let mut code = 0u32;
        GetExitCodeProcess(sei.hProcess, &mut code);
        CloseHandle(sei.hProcess);
        Some(code)
    }
}

/// запустить программу без окна консоли и получить вывод
pub fn run_capture(exe: &str, args: &[&str]) -> Option<(i32, String)> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new(exe).args(args).creation_flags(0x0800_0000).output().ok()?;
    let mut s = decode_console(&o.stdout);
    s.push_str(&decode_console(&o.stderr));
    Some((o.status.code().unwrap_or(-1), s))
}

pub fn spawn_detached(exe: &Path, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    // новое окно должно получить фокус, даже если хоткей поймал наш хук, а не активное окно
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX); }
    std::process::Command::new(exe).args(args).creation_flags(0x0000_0008 | 0x0000_0200).spawn().is_ok()
}

/// запустить ещё одно приложение MimiOS. Настройки, магазин и монитор получают права оболочки и ничего не спрашивают;
/// Файлы и Терминал — обычные: из них запускают чужие программы и команды. Mimi Care тоже: она принимает файлы из сети.
/// Рисование на снимках, обрезка видео и живые обои разбирают чужие картинки и видео, поэтому и они без высших прав
pub fn spawn_mimi(args: &[&str]) -> bool {
    if matches!(args.first(), Some(&"--files" | &"--terminal" | &"--care" | &"--virustotal" | &"--draw" | &"--pin" | &"--clip" | &"--props" | &"--wall")) && is_admin() {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX); }
        let line = args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ");
        return match spawn_user(&mimi_exe().to_string_lossy(), &line, None, true) { Some(h) => { unsafe { CloseHandle(h); } true } None => false };
    }
    spawn_detached(&mimi_exe(), args)
}

/// параметр командной строки по правилам Windows
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) { return a.to_string(); }
    let mut o = String::from("\"");
    let mut back = 0;
    for c in a.chars() {
        match c {
            '\\' => { back += 1; continue; }
            '"' => { o.push_str(&"\\".repeat(back * 2 + 1)); }
            _ => o.push_str(&"\\".repeat(back)),
        }
        back = 0;
        o.push(c);
    }
    o.push_str(&"\\".repeat(back * 2));
    o.push('"');
    o
}

/// Проводник работает с более высокими правами, чем мы: такое бывает без UAC, если нас открыла программа,
/// которая сама себе права снизила (Firefox)
pub fn below_explorer() -> bool {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let pid = user_pid();
    if pid == 0 { return false; }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return false; }
        let lv = crate::link::spawn::who(h).map(|w| w.1);
        CloseHandle(h);
        // не показали права — значит, они выше наших
        lv.is_none_or(|l| crate::link::spawn::level() < l)
    }
}

/// Процесс этого человека с обычными правами: Проводник, а пока он закрыт на время игры — sihost, он есть всегда
fn user_pid() -> u32 {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetShellWindow(), &mut pid);
        if pid != 0 { return pid; }
        let mut mine = 0u32;
        ProcessIdToSessionId(windows_sys::Win32::System::Threading::GetCurrentProcessId(), &mut mine);
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return 0; }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let mut s = u32::MAX;
            // имя может взять кто угодно, поэтому сверяем и папку
            if from_wide(&e.szExeFile).eq_ignore_ascii_case("sihost.exe") && ProcessIdToSessionId(e.th32ProcessID, &mut s) != 0 && s == mine
                && crate::sys::procs::exe_path(e.th32ProcessID).is_some_and(|p| p.eq_ignore_ascii_case(&windir().join(r"System32\sihost.exe").to_string_lossy())) { pid = e.th32ProcessID; break; }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
        pid
    }
}

/// запустить с обычными правами из процесса с высшими: родителем становится Проводник, права берутся у него
pub fn spawn_user(exe: &str, args: &str, dir: Option<&str>, window: bool) -> Option<HANDLE> {
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let pid = user_pid();
        if pid == 0 { return None; }
        let parent = OpenProcess(PROCESS_CREATE_PROCESS, 0, pid);
        if parent.is_null() { return None; }
        let mut size = 0usize;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
        let mut buf = vec![0usize; size / std::mem::size_of::<usize>() + 1];
        let list = buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        let mut out = None;
        if InitializeProcThreadAttributeList(list, 1, 0, &mut size) != 0 {
            if UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize, &parent as *const HANDLE as _, std::mem::size_of::<HANDLE>(), std::ptr::null_mut(), std::ptr::null()) != 0 {
                let mut si: STARTUPINFOEXW = std::mem::zeroed();
                si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
                si.lpAttributeList = list;
                let mut cmd = wide(&format!("\"{exe}\" {args}"));
                let d = dir.map(wide);
                let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
                let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_NEW_PROCESS_GROUP | if window { 0 } else { CREATE_NO_WINDOW };
                if CreateProcessW(std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, flags, std::ptr::null(),
                                  d.as_ref().map(|d| d.as_ptr()).unwrap_or(std::ptr::null()), &si.StartupInfo, &mut pi) != 0 {
                    CloseHandle(pi.hThread);
                    out = Some(pi.hProcess);
                }
            }
            DeleteProcThreadAttributeList(list);
        }
        CloseHandle(parent);
        out
    }
}

/// COM на всё время работы. CoInitializeEx здесь не годится: поток закончится и закроет COM, а windows-rs помнит адреса своих фабрик
pub fn com() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe { let _ = windows::Win32::System::Com::CoIncrementMTAUsage(); });
}

// ------------------------------------------------------------------ буфер обмена

/// открыть буфер; другая программа могла занять его на миг, поэтому несколько попыток (до ~120 мс)
pub fn clipboard_open() -> bool {
    for i in 0..12 {
        if unsafe { windows_sys::Win32::System::DataExchange::OpenClipboard(std::ptr::null_mut()) } != 0 { return true; }
        if i < 11 { std::thread::sleep(std::time::Duration::from_millis(10)); }
    }
    false
}

pub fn clipboard_set_text(s: &str) { set_clipboard(s); }

/// есть ли в буфере картинка
pub fn clipboard_has_image() -> bool {
    use windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable;
    unsafe { [2, 8, 17].into_iter().any(|f| IsClipboardFormatAvailable(f) != 0) }
}

pub fn clipboard_text() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    unsafe {
        if !clipboard_open() { return None; }
        let h = GetClipboardData(13);
        let r = if h.is_null() { None } else {
            let p = GlobalLock(h) as *const u16;
            let s = from_pwstr(p);
            GlobalUnlock(h);
            Some(s)
        };
        CloseClipboard();
        r
    }
}

/// Забрать содержимое буфера себе: программу, которая его положила, сейчас остановят, и отдать его она уже не сможет.
/// Остаётся всё, что лежит там как память. false — забрать не вышло, буфер прежний
pub fn clipboard_adopt() -> bool {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    unsafe {
        if !clipboard_open() { return false; }
        let ids = |v: &[&str]| v.iter().map(|n| RegisterClipboardFormatW(wide(n).as_ptr())).collect::<Vec<_>>();
        // эти два ведут обратно в остановленную программу: вставка в любую другую повисла бы
        let own = ids(&["DataObject", "Ole Private Data"]);
        // «это пароль, не запоминать»: такая метка нужна, даже если внутри пусто
        let marks = ids(&["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"]);
        let (mut got, mut any, mut f) = (Vec::new(), false, 0);
        loop {
            f = EnumClipboardFormats(f);
            if f == 0 { break; }
            any = true;
            // за этими номерами не память, а рисунки; обычную картинку Windows сама сделает из DIB
            if matches!(f, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E | 0x200..=0x3FF) || own.contains(&f) { continue; }
            let h = GetClipboardData(f);
            let n = if h.is_null() { 0 } else { GlobalSize(h) };
            if n == 0 && !marks.contains(&f) { continue; }
            let c = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, if n == 0 { 4 } else { n });
            if c.is_null() { continue; }
            if n > 0 {
                let (from, to) = (GlobalLock(h) as *const u8, GlobalLock(c) as *mut u8);
                if !from.is_null() && !to.is_null() { std::ptr::copy_nonoverlapping(from, to, n); }
                GlobalUnlock(h);
                GlobalUnlock(c);
            }
            got.push((f, c));
        }
        let ok = !any || got.iter().any(|g| !marks.contains(&g.0));
        if ok { EmptyClipboard(); }
        for (f, c) in got { if !ok || SetClipboardData(f, c).is_null() { GlobalFree(c); } }
        CloseClipboard();
        ok
    }
}

/// файлы в буфер обмена (CF_HDROP + «Preferred DropEffect»: копировать или вырезать)
pub fn clipboard_set_files(paths: &[PathBuf], cut: bool) -> bool {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    unsafe {
        if !clipboard_open() { return false; }
        EmptyClipboard();
        let mut ok = false;
        let mut list: Vec<u16> = Vec::new();
        for p in paths { list.extend(p.to_string_lossy().encode_utf16()); list.push(0); }
        list.push(0);
        let head = std::mem::size_of::<DROPFILES>();
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, head + list.len() * 2);
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u8;
            let df = p as *mut DROPFILES;
            (*df).pFiles = head as u32;
            (*df).fWide = 1;
            std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, p.add(head), list.len() * 2);
            GlobalUnlock(h);
            ok = !SetClipboardData(15, h).is_null();
        }
        let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let h2 = GlobalAlloc(GMEM_MOVEABLE, 4);
        if !h2.is_null() {
            let p = GlobalLock(h2) as *mut u32;
            *p = if cut { 2 } else { 5 };
            GlobalUnlock(h2);
            SetClipboardData(fmt, h2);
        }
        CloseClipboard();
        ok
    }
}

/// файлы из буфера обмена и признак «вырезать»
pub fn clipboard_files() -> (Vec<PathBuf>, bool) {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    let mut out = Vec::new();
    let mut cut = false;
    unsafe {
        if !clipboard_open() { return (out, cut); }
        let h = GetClipboardData(15);
        if !h.is_null() {
            let hd = h as HDROP;
            let n = DragQueryFileW(hd, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
            for i in 0..n {
                let mut buf = vec![0u16; 1024];
                let l = DragQueryFileW(hd, i, buf.as_mut_ptr(), buf.len() as u32);
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..l as usize])));
            }
        }
        let fmt = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
        let h2 = GetClipboardData(fmt);
        if !h2.is_null() {
            let p = GlobalLock(h2) as *const u32;
            if !p.is_null() { cut = *p & 2 != 0 && *p & 1 == 0; }
            GlobalUnlock(h2);
        }
        CloseClipboard();
    }
    (out, cut)
}

// ------------------------------------------------------------------ форматирование

pub fn fmt_size(b: u64) -> String {
    let f = b as f64;
    if b < 1024 { format!("{b} Б") }
    else if f < 1024.0 * 1024.0 { format!("{:.0} КБ", f / 1024.0) }
    else if f < 1024.0 * 1024.0 * 1024.0 { format!("{:.1} МБ", f / 1048576.0).replace('.', ",") }
    else { format!("{:.1} ГБ", f / 1073741824.0).replace('.', ",") }
}

/// FILETIME (100 нс с 1601) -> «12.03.2026 14:05» по местному времени
pub fn fmt_filetime(ft: u64) -> String {
    use windows_sys::Win32::System::Time::*;
    unsafe {
        let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let mut lf: FILETIME = std::mem::zeroed();
        windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime(&f, &mut lf);
        let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
        FileTimeToSystemTime(&lf, &mut st);
        format!("{:02}.{:02}.{} {:02}:{:02}", st.wDay, st.wMonth, st.wYear, st.wHour, st.wMinute)
    }
}

pub fn local_time() -> windows_sys::Win32::Foundation::SYSTEMTIME {
    unsafe {
        let mut st = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st);
        st
    }
}

pub const MONTHS_GEN: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
pub const MONTHS: [&str; 12] = ["Январь", "Февраль", "Март", "Апрель", "Май", "Июнь", "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь"];
pub const WEEKDAYS: [&str; 7] = ["воскресенье", "понедельник", "вторник", "среда", "четверг", "пятница", "суббота"];

pub fn plural(n: usize, one: &str, few: &str, many: &str) -> String {
    let m10 = n % 10;
    let m100 = n % 100;
    let w = if m10 == 1 && m100 != 11 { one } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) { few } else { many };
    format!("{n} {w}")
}

pub fn log(s: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("mimi.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let st = local_time();
        let _ = writeln!(f, "[{:02}:{:02}:{:02}] {s}", st.wHour, st.wMinute, st.wSecond);
    }
}

pub fn is_admin() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

pub fn file_exists(p: &str) -> bool { Path::new(p).exists() }

/// случайное число от Windows: из таких собраны и ключ страницы «Телефон рядом», и пароль комнаты
pub fn rand_u32() -> u32 { u32::from_le_bytes(crate::link::crypt::random().expect("Windows не дала случайных чисел")) }

/// вывод консольных программ: UTF-8 или OEM-кодировка (cp866)
pub fn decode_console(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) { return s.to_string(); }
    unsafe {
        use windows_sys::Win32::Globalization::MultiByteToWideChar;
        let n = MultiByteToWideChar(1, 0, b.as_ptr(), b.len() as i32, std::ptr::null_mut(), 0);
        let mut w = vec![0u16; n.max(0) as usize];
        MultiByteToWideChar(1, 0, b.as_ptr(), b.len() as i32, w.as_mut_ptr(), n);
        String::from_utf16_lossy(&w)
    }
}

/// сообщение «настройки Mimi изменились» (оболочка перечитывает закрепления, питомца, звуки)
pub fn settings_msg() -> u32 { unsafe { windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(wide("MimiOS.SettingsChanged").as_ptr()) } }

pub fn broadcast_settings() {
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let mut r = 0usize;
        SendMessageTimeoutW(HWND_BROADCAST, settings_msg(), 0, 0, SMTO_ABORTIFHUNG, 300, &mut r);
    }
}

/// отладочный журнал: пишет в %TEMP%\mimi_dbg.log, только если рядом лежит mimi_dbg.on
pub fn dlog(s: &str) {
    use std::io::Write;
    let d = std::env::temp_dir();
    if !d.join("mimi_dbg.on").exists() { return; }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join("mimi_dbg.log")) {
        let _ = writeln!(f, "{:.3} {}", crate::host::now(), s);
    }
}

/// положить текст в буфер обмена
pub fn set_clipboard(s: &str) -> bool { set_clipboard_then(s, || ()) }

/// then выполняется, пока буфер ещё открыт нами и другие его тронуть не могут.
/// EmptyClipboard ждёт ответа от прежнего владельца: если он не отвечает, вызов повиснет
pub fn set_clipboard_then(s: &str, then: impl FnOnce()) -> bool {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    let w = wide(s);
    unsafe {
        if !clipboard_open() { return false; }
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        let mut ok = false;
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                GlobalUnlock(h);
                ok = !SetClipboardData(13, h as _).is_null(); // CF_UNICODETEXT
            }
        }
        then();
        CloseClipboard();
        ok
    }
}

/// уведомление MimiOS: в оболочке — сразу, из других процессов — доку через WM_COPYDATA
pub fn notify(title: &str, body: &str, action: &str, image: Option<&str>) {
    if crate::shell::try_with(|_| ()).is_some() {
        crate::shell::notify::push(title, body, action, image);
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let dock = FindWindowW(wide("MimiDock").as_ptr(), std::ptr::null());
        if dock.is_null() { return; }
        let s: Vec<u16> = format!("{title}\u{1}{body}\u{1}{action}\u{1}{}", image.unwrap_or("")).encode_utf16().collect();
        #[repr(C)] struct Cds { data: usize, len: u32, ptr: *const u16 }
        let c = Cds { data: crate::shell::notify::COPYDATA_NOTE, len: (s.len() * 2) as u32, ptr: s.as_ptr() };
        let mut r = 0usize;
        SendMessageTimeoutW(dock, WM_COPYDATA, 0, &c as *const Cds as isize, SMTO_ABORTIFHUNG, 2000, &mut r);
    }
}

/// команда оболочке (tour, timer, quick, night) из другого процесса Mimi
pub fn shell_cmd(cmd: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let dock = FindWindowW(wide("MimiDock").as_ptr(), std::ptr::null());
        if dock.is_null() { return false; }
        let s: Vec<u16> = cmd.encode_utf16().collect();
        #[repr(C)] struct Cds { data: usize, len: u32, ptr: *const u16 }
        let c = Cds { data: crate::shell::COPYDATA_CMD, len: (s.len() * 2) as u32, ptr: s.as_ptr() };
        let mut r = 0usize;
        SendMessageTimeoutW(dock, WM_COPYDATA, 0, &c as *const Cds as isize, SMTO_ABORTIFHUNG, 2000, &mut r) != 0
    }
}

#[cfg(test)]
mod quote_tests {
    #[test]
    fn arguments_survive() {
        for (a, q) in [("--files", "--files"), (r"C:\Мои файлы", r#""C:\Мои файлы""#), (r"D:\a b\", r#""D:\a b\\""#), ("", "\"\""), (r#"a"b"#, r#""a\"b""#)] {
            assert_eq!(super::quote_arg(a), q);
        }
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};

    /// буфер переходит к нам целиком: текст, свой вид данных и метка «это пароль», но без хвостов прежнего хозяина
    #[test]
    #[ignore = "меняет буфер обмена"]
    fn adopts_everything() {
        let id = |n: &str| unsafe { RegisterClipboardFormatW(wide(n).as_ptr()) };
        let (page, own, mark) = (id("HTML Format"), id("DataObject"), id("ExcludeClipboardContentFromMonitorProcessing"));
        let put = |f: u32, b: &[u8]| unsafe { let h = GlobalAlloc(GMEM_MOVEABLE, b.len()); std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(h) as *mut u8, b.len()); GlobalUnlock(h); SetClipboardData(f, h); };
        assert!(set_clipboard_then("привет", || { put(page, b"<b>1</b>"); put(own, b"12345678"); put(mark, b"0"); put(8, &[7; 5000]); }));
        assert!(clipboard_adopt());
        assert_eq!(clipboard_text().as_deref(), Some("привет"));
        assert!(clipboard_open());
        unsafe {
            let get = |f: u32| { let h = GetClipboardData(f); if h.is_null() { return Vec::new(); } let v = std::slice::from_raw_parts(GlobalLock(h) as *const u8, GlobalSize(h)).to_vec(); GlobalUnlock(h); v };
            let (a, b, c, d) = (get(page), get(own), get(mark), get(8));
            EmptyClipboard();
            CloseClipboard();
            assert!(a.starts_with(b"<b>1</b>") && b.is_empty() && !c.is_empty() && d.starts_with(&[7; 5000]));
        }
        assert!(clipboard_adopt(), "пустой буфер забирать нечего");
    }
}

#[cfg(test)]
mod missing_tests {
    #[test]
    fn typos_are_found() {
        let home = std::env::var("USERPROFILE").unwrap();
        for t in ["notepad", "notepad.exe", "services.msc", "ncpa.cpl", r"C:\Windows", r"C:\Windows\notepad", "https://ya.ru", "ms-settings:display", r"shell:AppsFolder\x!y", r"%windir%\x", "www.ya.ru"] { assert!(!super::missing(t, Some(&home)), "{t}"); }
        for t in ["notepda", "", r"C:\Windows\notepda.exe", "nosuchscheme:abc"] { assert!(super::missing(t, Some(&home)), "{t}"); }
    }
}
