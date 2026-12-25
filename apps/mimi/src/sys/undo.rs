//! «Вернуть как было»: снимки системы. Хранит и возвращает их сама Windows (точки восстановления и теневые копии),
//! поэтому возврат идёт до входа, пока файлы никем не заняты. Mimi решает, когда снимать, и показывает это по-человечески.
//! Снимок касается диска с Windows: программы, драйверы, реестр. Документы, фото и другие диски не меняются.

use crate::util::*;
use windows::core::{BSTR, PCWSTR, VARIANT};
use windows::Win32::System::Com::*;
use windows::Win32::System::Wmi::*;
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE as HKLM;

const REG: &str = r"SOFTWARE\MimiOS";
const SR: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore";
/// чаще этого новые снимки не нужны: пачка установок подряд обходится одним
const GAP_MIN: u32 = 20;
/// столько диска, самое большее, займут снимки: старые Windows убирает сама
const SHARE: &str = "10%";

#[derive(Clone, Debug, PartialEq)]
pub struct Point { pub seq: u32, /** FILETIME */ pub at: u64, pub name: String, /** снимок, который Windows сделала перед прошлым возвратом */ pub back: bool }

/// делать ли снимки самим. В HKLM: читают и оболочка, и системная задача обновления
pub fn auto() -> bool { reg_dword(HKLM, REG, "UndoOff") != Some(1) }
pub fn set_auto(on: bool) -> bool { reg_set_dword(HKLM, REG, "UndoOff", !on as u32) }

// ------------------------------------------------------------------ WMI

type Res<T> = windows::core::Result<T>;

struct Wmi(IWbemServices);
impl Wmi {
    fn open(space: &str) -> Res<Wmi> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let l: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let s = l.ConnectServer(&BSTR::from(space), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
            // 10 — вход Windows, 0 — без отдельной проверки прав
            CoSetProxyBlanket(&s, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            Ok(Wmi(s))
        }
    }
    fn rows(&self, q: &str) -> Res<Vec<IWbemClassObject>> {
        unsafe {
            let e = self.0.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
            CoSetProxyBlanket(&e, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            let mut v = Vec::new();
            loop {
                let (mut o, mut n) = ([None], 0u32);
                e.Next(30_000, &mut o, &mut n).ok()?;
                match o[0].take() { Some(x) if n == 1 && v.len() < 500 => v.push(x), _ => return Ok(v) }
            }
        }
    }
    /// вызвать действие класса; ответ — его код (0 — получилось)
    fn call(&self, class: &str, method: &str, args: &[(&str, VARIANT)]) -> Res<u32> {
        unsafe {
            let mut c = None;
            self.0.GetObject(&BSTR::from(class), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, Some(&mut c), None)?;
            let fail = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
            let c: IWbemClassObject = c.ok_or_else(fail)?;
            let mut inp = None;
            c.GetMethod(PCWSTR(wide(method).as_ptr()), 0, &mut inp, std::ptr::null_mut())?;
            let inst = match inp { Some(i) => { let i = i.SpawnInstance(0)?; for (n, v) in args { i.Put(PCWSTR(wide(n).as_ptr()), 0, v, 0)?; } Some(i) } None => None };
            let mut out = None;
            self.0.ExecMethod(&BSTR::from(class), &BSTR::from(method), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, inst.as_ref(), Some(&mut out), None)?;
            Ok(get(&out.ok_or_else(fail)?, "ReturnValue").and_then(|v| i32::try_from(&v).ok()).unwrap_or(-1) as u32)
        }
    }
}
fn get(o: &IWbemClassObject, n: &str) -> Option<VARIANT> { let mut v = VARIANT::default(); unsafe { o.Get(PCWSTR(wide(n).as_ptr()), 0, &mut v, None, None).ok()?; } Some(v) }
fn num(o: &IWbemClassObject, n: &str) -> Option<u32> { get(o, n).and_then(|v| i32::try_from(&v).ok()).map(|v| v as u32) }
fn text(o: &IWbemClassObject, n: &str) -> Option<String> { get(o, n).and_then(|v| BSTR::try_from(&v).ok()).map(|s| s.to_string()) }

fn drive() -> String { let w = windir().to_string_lossy().to_string(); w[..w.char_indices().nth(2).map_or(w.len(), |c| c.0)].to_string() }

// ------------------------------------------------------------------ время

/// «20261224190512.000000-000» (по Гринвичу) → FILETIME
fn time(s: &str) -> Option<u64> {
    let n = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<u16>().ok());
    let st = windows_sys::Win32::Foundation::SYSTEMTIME { wYear: n(0, 4)?, wMonth: n(4, 6)?, wDayOfWeek: 0, wDay: n(6, 8)?, wHour: n(8, 10)?, wMinute: n(10, 12)?, wSecond: n(12, 14)?, wMilliseconds: 0 };
    let mut f: windows_sys::Win32::Foundation::FILETIME = unsafe { std::mem::zeroed() };
    (unsafe { windows_sys::Win32::System::Time::SystemTimeToFileTime(&st, &mut f) } != 0).then_some((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64)
}
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000).unwrap_or(0) }

/// «Сегодня, 14:05», «Вчера, 19:20», «21 декабря, 09:00»
pub fn when(at: u64) -> String { say_when(&fmt_filetime(at), &fmt_filetime(now()), &fmt_filetime(now().saturating_sub(864_000_000_000))) }
fn say_when(t: &str, today: &str, yesterday: &str) -> String {
    let (Some((d, h)), Some(td), Some(yd)) = (t.split_once(' '), today.split(' ').next(), yesterday.split(' ').next()) else { return t.into() };
    if d == td { return format!("Сегодня, {h}"); }
    if d == yd { return format!("Вчера, {h}"); }
    let p: Vec<usize> = d.split('.').filter_map(|x| x.parse().ok()).collect();
    match p[..] { [day, m @ 1..=12, y] => { let y = if td.ends_with(&y.to_string()) { String::new() } else { format!(" {y}") }; format!("{day} {}{y}, {h}", MONTHS_GEN[m - 1]) } _ => t.into() }
}

// ------------------------------------------------------------------ чтение

/// снимки от нового к старому. Нужны права администратора; может занять секунду
pub fn list() -> Vec<Point> {
    let Ok(rows) = Wmi::open(r"root\default").and_then(|w| w.rows("SELECT * FROM SystemRestore")) else { return Vec::new() };
    let mut v: Vec<Point> = rows.iter().filter_map(|o| {
        let kind = num(o, "RestorePointType")?;
        Some(Point { seq: num(o, "SequenceNumber")?, at: time(&text(o, "CreationTime")?)?, name: text(o, "Description").unwrap_or_default().trim().to_string(), back: kind == 6 })
    }).collect();
    v.sort_by(|a, b| b.seq.cmp(&a.seq));
    v
}

/// сколько места заняли снимки
pub fn used() -> u64 {
    let Ok(rows) = Wmi::open(r"root\cimv2").and_then(|w| w.rows("SELECT * FROM Win32_ShadowStorage")) else { return 0 };
    // 64-битные числа WMI отдаёт строкой
    rows.iter().filter_map(|o| text(o, "UsedSpace")?.parse::<u64>().ok()).sum()
}

/// Что поставлено или обновлено после снимка: возврат уберёт это или вернёт к прежней версии
pub fn changed(since: u64) -> Vec<String> {
    use windows_sys::Win32::System::Registry::*;
    let mut v: Vec<String> = Vec::new();
    let have = crate::settings::installed();
    for (root, path) in [(HKLM, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"), (HKLM, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"), (HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Uninstall")] {
        for k in reg_subkeys(root, path) {
            let kp = format!(r"{path}\{k}");
            let Some(n) = reg_str(root, &kp, "DisplayName") else { continue };
            if v.contains(&n) || !have.iter().any(|h| h.name == n) { continue; }
            let mut f: windows_sys::Win32::Foundation::FILETIME = unsafe { std::mem::zeroed() };
            unsafe {
                let mut h: HKEY = std::ptr::null_mut();
                if RegOpenKeyExW(root, wide(&kp).as_ptr(), 0, KEY_READ, &mut h) != 0 { continue; }
                let nil = std::ptr::null_mut::<u32>();
                let r = RegQueryInfoKeyW(h, std::ptr::null_mut(), nil, std::ptr::null(), nil, nil, nil, nil, nil, nil, nil, &mut f);
                RegCloseKey(h);
                if r != 0 { continue; }
            }
            if (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64 > since { v.push(n); }
        }
    }
    v.sort_by_key(|n| n.to_lowercase());
    v
}

// ------------------------------------------------------------------ снять

/// Снять систему сейчас. gap — не повторять, если такой же свежий снимок (в минутах) уже есть.
/// Windows иногда отвечает «готово», а копия через миг пропадает из-за её же сбоя, поэтому снимок проверяем и при пропаже делаем заново
fn make(name: &str, gap: u32) -> Result<(), String> {
    for _ in 0..2 {
        let start = now();
        shoot(name, gap)?;
        // со свежим снимком Windows нового не делает: годится и он
        let from = start.saturating_sub((gap as u64 * 60 + 5) * 10_000_000);
        std::thread::sleep(std::time::Duration::from_secs(3));
        for _ in 0..6 {
            if list().iter().any(|p| p.at >= from) { return Ok(()); }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        log("undo: the snapshot is gone, once more");
    }
    Err("Windows не сохранила снимок. Попробуй ещё раз чуть позже".into())
}

fn shoot(name: &str, gap: u32) -> Result<(), String> {
    if !is_admin() { return Err("Нужны права администратора".into()); }
    let e = |e: windows::core::Error| format!("Windows не сделала снимок: {}", e.message());
    let w = Wmi::open(r"root\default").map_err(e)?;
    let root = format!(r"{}\", drive());
    let r = w.call("SystemRestore", "Enable", &[("Drive", VARIANT::from(BSTR::from(root.as_str()))), ("WaitTillEnabled", VARIANT::from(true))]).map_err(e)?;
    // 1056 — уже включено
    if r != 0 && r != 1056 { return Err(format!("Windows не включила снимки (код {r})")); }
    // этим же значением Windows не даёт установщикам снимать систему чаще
    reg_set_dword(HKLM, SR, "SystemRestorePointCreationFrequency", gap);
    // 100 — начало изменений, 0 — установка программы
    let r = w.call("SystemRestore", "CreateRestorePoint", &[("Description", VARIANT::from(BSTR::from(name))), ("RestorePointType", VARIANT::from(0i32)), ("EventType", VARIANT::from(100i32))]);
    reg_set_dword(HKLM, SR, "SystemRestorePointCreationFrequency", GAP_MIN);
    let r = r.map_err(e)?;
    if r != 0 { return Err(if r == 112 { "На диске мало места для снимка".into() } else { format!("Windows не сделала снимок (код {r})") }); }
    if reg_dword(HKLM, REG, "UndoShare") != Some(1) {
        let d = drive();
        if run_capture("vssadmin.exe", &["resize", "shadowstorage", &format!("/for={d}"), &format!("/on={d}"), &format!("/maxsize={SHARE}")]).is_some_and(|r| r.0 == 0) { reg_set_dword(HKLM, REG, "UndoShare", 1); }
    }
    Ok(())
}

/// Перед установкой программы или обновлением. Не вышло — установке это не мешает.
/// Отдельным процессом: теневым копиям нужны особые привилегии, а оболочке и магазину они ни к чему
pub fn before(name: &str) {
    if !auto() || !is_admin() { return; }
    let c = run_capture(&mimi_exe().to_string_lossy(), &["--undo", "make", name]).map(|r| r.0);
    if c != Some(0) { log(&format!("undo: no snapshot before «{name}»: {c:?}")); }
}

/// раз в минуту из дока: снимок раз в день, если человек не играет
pub fn tick(busy: bool) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static UP: AtomicU32 = AtomicU32::new(0);
    // сразу после входа диск и так занят
    if UP.fetch_add(1, Ordering::Relaxed) < 10 || busy || !auto() || !is_admin() { return; }
    let t = local_time();
    let day = format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay);
    if setting("UndoDay").as_deref() == Some(&day) { return; }
    // от батареи подождём розетки, но не дольше полудня
    if t.wHour < 12 && super::power::battery().is_some_and(|b| !b.1) { return; }
    set_setting("UndoDay", &day);
    spawn_mimi(&["--undo", "make", "Раз в день"]);
}

// ------------------------------------------------------------------ вернуть

/// записка для оболочки после перезагрузки. Реестр возврат откатит вместе со всем, а файл .dat — нет
fn note() -> std::path::PathBuf { windir().join(r"MimiOS\update\undo.dat") }

fn back(seq: u32) -> Result<(), String> {
    if !is_admin() { return Err("Нужны права администратора".into()); }
    let p = list().into_iter().find(|p| p.seq == seq).ok_or("Этого снимка уже нет")?;
    for n in ["SeBackupPrivilege", "SeRestorePrivilege", "SeShutdownPrivilege", "SeSecurityPrivilege", "SeTakeOwnershipPrivilege"] { crate::settings::features::enable_privilege(n); }
    let e = |e: windows::core::Error| format!("Windows не начала возврат: {}", e.message());
    if let Some(d) = note().parent() { let _ = std::fs::create_dir_all(d); }
    let _ = std::fs::write(note(), format!("{}\t{}", super::update::VERSION, p.at));
    let r = Wmi::open(r"root\default").and_then(|w| w.call("SystemRestore", "Restore", &[("SequenceNumber", VARIANT::from(seq as i32))])).map_err(e);
    match r {
        Ok(0) => { super::power::restart(); Ok(()) }
        r => { let _ = std::fs::remove_file(note()); Err(match r { Ok(c) => format!("Windows не начала возврат (код {c})"), Err(e) => e }) }
    }
}

fn read_note(s: &str) -> Option<(String, u64)> { let (v, t) = s.trim().split_once('\t')?; (v.len() < 20).then_some(())?; Some((v.into(), t.parse().ok()?)) }

/// при запуске оболочки: чем кончился возврат
pub fn hello() {
    let Some((ver, at)) = std::fs::read_to_string(note()).ok().and_then(|s| read_note(&s)) else { return };
    let _ = std::fs::remove_file(note());
    std::thread::spawn(move || {
        // 1 — удался, 2 — прерван
        let ok = Wmi::open(r"root\default").and_then(|w| w.call("SystemRestore", "GetLastRestoreStatus", &[])).is_ok_and(|r| r == 1);
        if !ok { return notify("Вернуть систему не получилось", "Windows отменила возврат и оставила всё как есть. Можно попробовать другой снимок.", "settings:undo", None); }
        // обновление, от которого человек только что ушёл, само вернуться не должно
        if super::update::newer(&ver, super::update::VERSION) { reg_set_str(HKLM, REG, "UpdateSkip", &ver); }
        notify("Система как раньше", &format!("Возвращено состояние «{}». Передумать можно там же.", when(at)), "settings:undo", None);
    });
}

/// `--undo make "имя" [now]` и `--undo back номер`: код 0 — получилось, иначе ответ в выводе
pub fn run(args: &[String]) -> i32 {
    let r = match (args.first().map(|s| s.as_str()), args.get(1)) {
        (Some("make"), Some(n)) => {
            for p in ["SeBackupPrivilege", "SeRestorePrivilege"] { crate::settings::features::enable_privilege(p); }
            make(&n.chars().take(120).collect::<String>(), if args.get(2).is_some() { 0 } else { GAP_MIN })
        }
        (Some("back"), Some(n)) => n.parse().map_err(|_| "Нет такого снимка".to_string()).and_then(back),
        _ => Err("Неизвестная команда".into()),
    };
    match r { Ok(()) => 0, Err(e) => { log(&format!("undo: {e}")); println!("{e}"); 1 } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wmi_time() {
        // 1 января 1970 — известное число
        assert_eq!(time("19700101000000.000000-000"), Some(116_444_736_000_000_000));
        assert_eq!(time("2026"), None);
        assert_eq!(time("20261399000000.000000-000"), None);
        assert_eq!(time("мусор мусор мусор"), None);
    }

    #[test]
    fn human_time() {
        let (a, b) = ("25.12.2026 10:00", "24.12.2026 10:00");
        assert_eq!(say_when("25.12.2026 09:05", a, b), "Сегодня, 09:05");
        assert_eq!(say_when("24.12.2026 19:20", a, b), "Вчера, 19:20");
        assert_eq!(say_when("03.12.2026 19:20", a, b), "3 декабря, 19:20");
        assert_eq!(say_when("31.12.2025 23:59", a, b), "31 декабря 2025, 23:59");
    }

    #[test]
    fn note_survives() {
        assert_eq!(read_note("1.7.0\t133000000000000000\r\n"), Some(("1.7.0".into(), 133_000_000_000_000_000)));
        assert_eq!(read_note("чепуха"), None);
    }

    /// только чтение; без прав администратора снимков не видно, но и падать нельзя
    #[test]
    fn reads_this_pc() { println!("{:?} {}", list(), used()); println!("{}", changed(now() - 864_000_000_000 * 3).len()); }
}
