//! Рабочий стол Windows (explorer.exe) на время жёсткого режима: закрыть, вернуть, не потерять при сбое.
//! Док, Пуск и поиск у Mimi свои, поэтому без Проводника пропадают только значки на столе.

use crate::util::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// запись переживает сбой оболочки: новая вернёт рабочий стол первым делом
const FLAG: &str = "FocusDeskOff";
static GONE: AtomicBool = AtomicBool::new(false);

/// рабочий стол закрыт нами
pub fn gone() -> bool { GONE.load(Ordering::SeqCst) }

fn shell_pid() -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), &mut pid); }
    pid
}

fn wait(secs: u32, ok: impl Fn() -> bool) -> bool {
    for _ in 0..secs * 10 { if ok() { return true; } std::thread::sleep(Duration::from_millis(100)); }
    ok()
}

/// закрыть на время игры. Не из потока окна: ждёт до нескольких секунд
pub fn off() -> bool {
    set_flag(FLAG, true);
    GONE.store(true, Ordering::SeqCst);
    let ok = shell_pid() != 0 && close_explorer();
    if !ok { forget(); }
    ok
}

/// закрыть Проводник; true — рабочего стола больше нет. Чужой рабочий стол не трогаем
pub fn close_explorer() -> bool {
    let pid = shell_pid();
    if pid == 0 { return true; }
    let is_explorer = || crate::sys::procs::exe_path(pid).is_some_and(|e| e.eq_ignore_ascii_case(&windir().join("explorer.exe").to_string_lossy()));
    if !is_explorer() { return false; }
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        if h.is_null() { return false; }
        // так же Проводник закрывает его собственное меню «Выход из проводника»: Windows не поднимет его снова сама
        let tray = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if !tray.is_null() { PostMessageW(tray, 0x5B4, 0, 0); }
        // код 1 — «закрыли нарочно»: при нуле и при сбое Windows запустила бы его заново
        if WaitForSingleObject(h, 6000) != WAIT_OBJECT_0 { TerminateProcess(h, 1); WaitForSingleObject(h, 3000); }
        CloseHandle(h);
    }
    shell_pid() == 0
}

fn forget() { GONE.store(false, Ordering::SeqCst); reg_delete_value(HKCU, MIMI_KEY, FLAG); }

/// вернуть и дождаться, пока он сможет открывать программы
pub fn on() -> bool {
    if shell_pid() == 0 {
        let exe = windir().join("explorer.exe").to_string_lossy().to_string();
        // с обычными правами: от нашего имени он получил бы высшие, а с ним и всё, что он открывает
        let started = if is_admin() { spawn_user(&exe, "", None, true).map(|h| unsafe { CloseHandle(h) }).is_some() } else { spawn_detached(std::path::Path::new(&exe), &[]) };
        if !started { log("focus: explorer did not start"); }
        if !wait(20, || shell_pid() != 0) { return false; }
    }
    forget();
    wait(10, || crate::sys::desktop::Desk::open().is_some())
}

/// оболочка упала посреди игры
pub fn repair() { if flag(FLAG, false) { on(); } }
