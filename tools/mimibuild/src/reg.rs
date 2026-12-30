//! Реестр офлайн-образа. Ключи вида HKLM\zSOFT\… Запись в защищённые ключи (владелец TrustedInstaller):
//! привилегия SeRestorePrivilege и открытие с REG_OPTION_BACKUP_RESTORE обходят ACL, права ключа при этом не меняются.
//! В проверках вместо RegLoadKey — RegLoadAppKey: такой куст виден только своему процессу и прав не требует.

use crate::util::wide;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
use windows_sys::Win32::Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, TOKEN_PRIVILEGES};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

#[derive(Clone, Debug, PartialEq)]
pub enum V { Dword(u32), Sz(String), Exp(String), Bin(Vec<u8>) }

impl V {
    fn raw(&self) -> (u32, Vec<u8>) {
        let text = |s: &str| wide(s).into_iter().flat_map(u16::to_le_bytes).collect();
        match self {
            V::Dword(n) => (REG_DWORD, n.to_le_bytes().into()),
            V::Sz(s) => (REG_SZ, text(s)),
            V::Exp(s) => (REG_EXPAND_SZ, text(s)),
            V::Bin(b) => (REG_BINARY, b.clone()),
        }
    }
    pub fn show(&self) -> String {
        match self {
            V::Dword(n) => format!("dword:{n}"),
            V::Sz(s) => format!("sz:{s}"),
            V::Exp(s) => format!("exp:{s}"),
            V::Bin(b) => format!("bin:{}", crate::hex(b)),
        }
    }
}

/// закрывается сам: с открытым ключом куст не отключить
struct Key(HKEY);
impl Drop for Key { fn drop(&mut self) { unsafe { RegCloseKey(self.0); } } }

fn ok(r: u32) -> Result<(), u32> { if r == 0 { Ok(()) } else { Err(r) } }

#[cfg(test)]
thread_local! { static HIVES: std::cell::RefCell<Vec<(String, HKEY)>> = Default::default(); }

/// от какого ключа считать и остаток пути
#[cfg(not(test))]
fn root(key: &str) -> (HKEY, Vec<u16>) { (HKEY_LOCAL_MACHINE, wide(key.strip_prefix(r"HKLM\").expect(key))) }
#[cfg(test)]
fn root(key: &str) -> (HKEY, Vec<u16>) {
    let (hive, rest) = key.strip_prefix(r"HKLM\").expect(key).split_once('\\').unwrap_or((&key[5..], ""));
    (HIVES.with_borrow(|h| h.iter().find(|x| x.0 == hive).unwrap_or_else(|| panic!("куст {hive} не подключён")).1), wide(rest))
}

fn open(key: &str, access: u32) -> Result<Key, u32> {
    let (h, sub) = root(key);
    let mut k = null_mut();
    ok(unsafe { RegOpenKeyExW(h, sub.as_ptr(), 0, access, &mut k) })?;
    Ok(Key(k))
}

fn privilege(name: &str) -> bool {
    unsafe {
        let mut t = null_mut();
        if OpenProcessToken(GetCurrentProcess(), 0x28, &mut t) == 0 { return false; }
        let mut p: TOKEN_PRIVILEGES = std::mem::zeroed();
        p.PrivilegeCount = 1;
        p.Privileges[0].Attributes = 2;
        // AdjustTokenPrivileges отвечает «успех» и тогда, когда привилегии нет: смотреть GetLastError
        let ok = LookupPrivilegeValueW(null(), wide(name).as_ptr(), &mut p.Privileges[0].Luid) != 0 && AdjustTokenPrivileges(t, 0, &p, 0, null_mut(), null_mut()) != 0 && GetLastError() == 0;
        CloseHandle(t);
        ok
    }
}
/// без привилегий не подключить кусты: узнать об этом до подключения образа. План показывается и без них
pub fn privileges(plan: bool) -> Result<(), String> {
    if plan || cfg!(test) || privilege("SeRestorePrivilege") && privilege("SeBackupPrivilege") { Ok(()) } else { Err("SeRestorePrivilege недоступна: нужен запуск от администратора".into()) }
}

#[cfg(not(test))]
pub fn load(name: &str, file: &str) -> Result<(), u32> {
    ok(unsafe { RegLoadKeyW(HKEY_LOCAL_MACHINE, wide(name).as_ptr(), wide(file).as_ptr()) })?;
    if exists(&format!(r"HKLM\{name}")) { Ok(()) } else { let _ = unload(name); Err(2) }
}
/// куст бывает занят ещё мгновение после закрытия ключей (его успевает открыть и антивирус): несколько попыток
#[cfg(not(test))]
pub fn unload(name: &str) -> Result<(), u32> {
    let mut r = Ok(());
    for i in 0..20 {
        if i > 0 { std::thread::sleep(std::time::Duration::from_millis(500)); }
        r = ok(unsafe { RegUnLoadKeyW(HKEY_LOCAL_MACHINE, wide(name).as_ptr()) });
        if r.is_ok() { break; }
    }
    r
}
#[cfg(test)]
pub fn load(name: &str, file: &str) -> Result<(), u32> {
    let mut k = null_mut();
    ok(unsafe { RegLoadAppKeyW(wide(file).as_ptr(), &mut k, KEY_ALL_ACCESS, 0, 0) })?;
    HIVES.with_borrow_mut(|h| h.push((name.into(), k)));
    Ok(())
}
#[cfg(test)]
pub fn unload(name: &str) -> Result<(), u32> {
    HIVES.with_borrow_mut(|h| { let i = h.iter().position(|x| x.0 == name).unwrap(); ok(unsafe { RegCloseKey(h.remove(i).1) }) })
}

/// name "" — значение по умолчанию
pub fn set(key: &str, name: &str, v: &V) -> Result<(), u32> { let (t, b) = v.raw(); set_raw(key, name, t, &b) }

fn set_raw(key: &str, name: &str, kind: u32, data: &[u8]) -> Result<(), u32> {
    let k = create(key)?;
    ok(unsafe { RegSetValueExW(k.0, wide(name).as_ptr(), 0, kind, data.as_ptr(), data.len() as u32) })
}

fn create(key: &str) -> Result<Key, u32> {
    let (h, sub) = root(key);
    let mut k = null_mut();
    let how = if cfg!(test) { REG_OPTION_NON_VOLATILE } else { REG_OPTION_BACKUP_RESTORE };
    ok(unsafe { RegCreateKeyExW(h, sub.as_ptr(), 0, null(), how, KEY_WRITE, null(), &mut k, null_mut()) })?;
    Ok(Key(k))
}

pub fn exists(key: &str) -> bool { open(key, KEY_READ).is_ok() }

pub fn delete_key(key: &str) -> Result<(), u32> { let (h, sub) = root(key); ok(unsafe { RegDeleteTreeW(h, sub.as_ptr()) }) }

pub fn delete_value(key: &str, name: &str) -> Result<(), u32> { ok(unsafe { RegDeleteValueW(open(key, KEY_SET_VALUE)?.0, wide(name).as_ptr()) }) }

fn value(k: &Key, name: &[u16]) -> Option<(u32, Vec<u8>)> {
    let (mut t, mut n) = (0, 0);
    unsafe {
        if RegQueryValueExW(k.0, name.as_ptr(), null(), &mut t, null_mut(), &mut n) != 0 { return None; }
        let mut b = vec![0u8; n as usize];
        if RegQueryValueExW(k.0, name.as_ptr(), null(), &mut t, b.as_mut_ptr(), &mut n) != 0 { return None; }
        b.truncate(n as usize);
        Some((t, b))
    }
}

fn text(b: &[u8]) -> String { String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) }

pub fn get_dword(key: &str, name: &str) -> Option<u32> {
    match value(&open(key, KEY_READ).ok()?, &wide(name))? { (REG_DWORD, b) => Some(u32::from_le_bytes(b.try_into().ok()?)), _ => None }
}
/// строка без нулей и пробелов по краям; пустая — всё равно что нет
pub fn get_sz(key: &str, name: &str) -> Option<String> {
    match value(&open(key, KEY_READ).ok()?, &wide(name))? { (REG_SZ | REG_EXPAND_SZ, b) => Some(text(&b).trim_matches(['\0', ' ']).to_string()).filter(|s| !s.is_empty()), _ => None }
}

fn names(k: &Key, next: impl Fn(HKEY, u32, *mut u16, *mut u32) -> u32) -> Vec<String> {
    let (mut v, mut b) = (Vec::new(), vec![0u16; 16384]);
    loop {
        let mut n = b.len() as u32;
        if next(k.0, v.len() as u32, b.as_mut_ptr(), &mut n) != 0 { return v; }
        v.push(String::from_utf16_lossy(&b[..n as usize]));
    }
}

/// все значения ключа и вложенных ключей: f(путь без HKLM\, имя, «вид:данные»). Ответ — сколько ключей не открылось
pub fn walk(key: &str, f: &mut dyn FnMut(&str, &str, String)) -> Result<u32, u32> {
    let k = open(key, KEY_READ)?;
    for n in names(&k, |h, i, b, l| unsafe { RegEnumValueW(h, i, b, l, null(), null_mut(), null_mut(), null_mut()) }) {
        if let Some((t, b)) = value(&k, &wide(&n)) { f(&key[5..], &n, show(t, &b)); }
    }
    let mut denied = 0;
    for n in names(&k, |h, i, b, l| unsafe { RegEnumKeyExW(h, i, b, l, null(), null_mut(), null_mut(), null_mut()) }) {
        match walk(&format!(r"{key}\{n}"), f) { Ok(d) => denied += d, Err(ERROR_ACCESS_DENIED) => denied += 1, Err(_) => {} }
    }
    Ok(denied)
}

fn show(t: u32, b: &[u8]) -> String {
    match t {
        REG_DWORD if b.len() == 4 => format!("dword:{}", u32::from_le_bytes(b.try_into().unwrap())),
        REG_QWORD if b.len() == 8 => format!("other:{}", i64::from_le_bytes(b.try_into().unwrap())),
        REG_SZ => format!("sz:{}", text(b).trim_matches('\0')),
        REG_EXPAND_SZ => format!("exp:{}", text(b).trim_matches('\0')),
        REG_MULTI_SZ => format!("multi:{}", text(b).trim_end_matches('\0').replace('\0', "|")),
        _ => format!("bin:{}", b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join("-")),
    }
}

/// разбор .reg (regedit 5.00): ключ и, если есть, имя, вид и данные значения
#[allow(clippy::type_complexity)]
pub fn parse(t: &str) -> Result<Vec<(String, Option<(String, u32, Vec<u8>)>)>, String> {
    let t = t.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut it = t.lines();
    if it.next() != Some("Windows Registry Editor Version 5.00") { return Err("это не файл .reg".into()); }
    let (mut v, mut key) = (Vec::new(), String::new());
    while let Some(l) = it.next() {
        let mut l = l.trim().to_string();
        while l.ends_with('\\') { l.pop(); l += it.next().unwrap_or("").trim(); }
        if l.is_empty() || l.starts_with(';') { continue; }
        if let Some(k) = l.strip_prefix(r"[HKEY_LOCAL_MACHINE\").and_then(|k| k.strip_suffix(']')) { key = format!(r"HKLM\{k}"); v.push((key.clone(), None)); continue; }
        v.push((key.clone(), Some(one(&l).filter(|_| !key.is_empty()).ok_or(format!("непонятная строка .reg: {l}"))?)));
    }
    Ok(v)
}
fn one(l: &str) -> Option<(String, u32, Vec<u8>)> {
    let (name, d) = match l.strip_prefix("@=") { Some(d) => (String::new(), d), None => { let (n, d) = quoted(l)?; (n, d.strip_prefix('=')?) } };
    let hex = |s: &str| s.split(',').filter(|x| !x.is_empty()).map(|x| u8::from_str_radix(x.trim(), 16).ok()).collect::<Option<Vec<u8>>>();
    let (t, b) = if d.starts_with('"') { let (s, rest) = quoted(d)?; if !rest.is_empty() { return None; } V::Sz(s).raw() }
        else if let Some(n) = d.strip_prefix("dword:") { V::Dword(u32::from_str_radix(n, 16).ok()?).raw() }
        else if let Some(h) = d.strip_prefix("hex:") { (REG_BINARY, hex(h)?) }
        else { let (t, h) = d.strip_prefix("hex(")?.split_once("):")?; (u32::from_str_radix(t, 16).ok()?, hex(h)?) };
    Some((name, t, b))
}
/// строка в кавычках и то, что после неё
fn quoted(s: &str) -> Option<(String, &str)> {
    let (mut o, mut esc) = (String::new(), false);
    for (i, c) in s.strip_prefix('"')?.char_indices() {
        match c { _ if esc => { o.push(c); esc = false; } '\\' => esc = true, '"' => return Some((o, &s[i + 2..])), c => o.push(c) }
    }
    None
}

impl crate::act::Ctx {
    pub fn import(&self, file: &str) -> Result<(), String> {
        let b = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
        for (key, v) in parse(&text(&b)).map_err(|e| format!("{file}: {e}"))? {
            if self.plan { println!("  set    {key}{}", v.map_or(String::new(), |(n, t, b)| format!(" [{n}] = {}", show(t, &b)))); continue; }
            let r = match &v { None => create(&key).map(|_| ()), Some((n, t, b)) => set_raw(&key, n, *t, b) };
            r.map_err(|e| format!("reg FAIL {e}: {key}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// настоящая запись в свой куст-файл: виды, байты, чтение и удаление
    #[test]
    fn writes_and_reads() {
        let f = std::env::temp_dir().join(format!("mimibuild-{}.hiv", std::process::id()));
        load("zT", &f.to_string_lossy()).unwrap();
        for (n, v) in [("d", V::Dword(0xFF926AE8)), ("s", V::Sz("Открыть".into())), ("", V::Exp("%A%\\b".into())), ("b", V::Bin(vec![1, 0xAB]))] { set(r"HKLM\zT\a\b", n, &v).unwrap(); }
        let k = open(r"HKLM\zT\a\b", KEY_READ).unwrap();
        assert_eq!(value(&k, &wide("d")), Some((4, vec![0xE8, 0x6A, 0x92, 0xFF])));
        assert_eq!(value(&k, &wide("")), Some((2, wide("%A%\\b").into_iter().flat_map(u16::to_le_bytes).collect())));
        drop(k);
        let mut got = Vec::new();
        walk(r"HKLM\zT", &mut |p, n, v| got.push(format!("{p}|{n}={v}"))).unwrap();
        got.sort();
        assert_eq!(got, [r"zT\a\b|=exp:%A%\b", r"zT\a\b|b=bin:01-AB", r"zT\a\b|d=dword:4287785704", r"zT\a\b|s=sz:Открыть"]);
        delete_value(r"HKLM\zT\a\b", "d").unwrap();
        assert_eq!((get_dword(r"HKLM\zT\a\b", "d"), get_sz(r"HKLM\zT\a\b", "s")), (None, Some("Открыть".into())));
        delete_key(r"HKLM\zT\a").unwrap();
        assert!(!exists(r"HKLM\zT\a\b") && !exists(r"HKLM\zT\a"));
        unload("zT").unwrap();
        for e in ["", ".LOG1", ".LOG2"] { let _ = std::fs::remove_file(format!("{}{e}", f.display())); }
    }

    #[test]
    fn reads_reg_file() {
        let v = parse("\u{feff}Windows Registry Editor Version 5.00\r\n\r\n[HKEY_LOCAL_MACHINE\\p\\a]\r\n@=\"x\\\\y \\\"z\\\"\"\r\n\"m\"=dword:00800800\r\n\"h\"=hex(2):25,00,\\\r\n  00,00\r\n\r\n[HKEY_LOCAL_MACHINE\\p\\b]\r\n").unwrap();
        assert_eq!(v[1], (r"HKLM\p\a".into(), Some((String::new(), 1, V::Sz("x\\y \"z\"".into()).raw().1))));
        assert_eq!(v[2].1, Some(("m".into(), 4, vec![0, 8, 0x80, 0])));
        assert_eq!(v[3].1, Some(("h".into(), 2, vec![0x25, 0, 0, 0])));
        assert_eq!(v[4], (r"HKLM\p\b".into(), None));
        assert!(parse("Windows Registry Editor Version 5.00\n[HKEY_LOCAL_MACHINE\\p]\n\"a\"=oops").is_err());
        assert!(parse(&text(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/pe_audio.reg")).unwrap())).unwrap().len() > 30);
    }
}
