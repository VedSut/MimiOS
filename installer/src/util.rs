//! То, чего ждут от `crate::util` общие с Mimi.exe модули (net.rs).
use std::sync::Mutex;

pub fn wide(s: &str) -> Vec<u16> { crate::sys::wide(s) }

pub fn from_wide(s: &[u16]) -> String { String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]) }

pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() { return String::new(); }
    let mut n = 0;
    while *p.add(n) != 0 { n += 1; }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// net.rs сообщает так о неподошедшем пароле: экран Wi-Fi заберёт это сам
pub static NEWS: Mutex<Option<String>> = Mutex::new(None);
pub fn notify(title: &str, _body: &str, _action: &str, _image: Option<&str>) { *NEWS.lock().unwrap() = Some(title.to_string()); }
