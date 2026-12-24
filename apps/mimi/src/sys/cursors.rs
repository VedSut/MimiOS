//! Курсоры-лапки: схема «MimiOS» в HKCU\Control Panel\Cursors (файлы — %WINDIR%\Cursors\MimiOS).

use crate::util::*;
use std::path::{Path, PathBuf};

pub const KEY: &str = r"Control Panel\Cursors";
const ROLES: [(&str, &str); 4] = [("Arrow", "arrow.cur"), ("Hand", "link.cur"), ("Wait", "busy.ani"), ("AppStarting", "working.ani")];

fn dir() -> PathBuf {
    let sys = windir().join(r"Cursors\MimiOS");
    if sys.is_dir() { return sys; }
    // тест в ВМ: рядом с Mimi.exe
    mimi_exe().parent().map(|d| d.join("cursors")).unwrap_or(sys)
}

pub fn active() -> bool { reg_str(HKCU, KEY, "").as_deref() == Some("MimiOS") }

/// что записать в реестр: роль курсора и файл; пустое имя — название схемы
pub fn values(on: bool, d: &Path) -> Vec<(&'static str, String)> {
    let mut v: Vec<_> = ROLES.iter().map(|(role, file)| (*role, if on { d.join(file).to_string_lossy().to_string() } else { String::new() })).collect();
    v.push(("", if on { "MimiOS".into() } else { String::new() }));
    v
}

/// включить лапки или вернуть курсоры Windows; false — файлов нет
pub fn apply(on: bool) -> bool {
    let d = dir();
    if on && !d.join("arrow.cur").exists() { return false; }
    for (role, v) in values(on, &d) { reg_set_str(HKCU, KEY, role, &v); }
    reload();
    true
}

/// перечитать курсоры из реестра
pub fn reload() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, std::ptr::null_mut(), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE); }
}
