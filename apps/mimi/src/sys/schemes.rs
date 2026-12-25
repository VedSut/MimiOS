//! Схемы питания: две свои («Производительность» и «Экономия»), копии, правка, файлы .pow и переключение без потери герц.

use crate::settings::sysopts::{self as so, active_scheme};
use crate::sys::display;
use crate::util::*;
use std::sync::Mutex;
use std::time::Duration;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Power::*;

const fn g(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID { GUID { data1: d1, data2: d2, data3: d3, data4: d4 } }

/// её создаёт установка системы
pub const PERF: GUID = g(0x4d1d1d1d, 0x1111, 0x4aaa, [0x99, 0x99, 0, 0, 0xd0, 0xd0, 0xd0, 0xd0]);
pub const ECO: GUID = g(0x4d1d1d1d, 0x2222, 0x4aaa, [0x99, 0x99, 0, 0, 0xd0, 0xd0, 0xd0, 0xd0]);
const ULTIMATE: GUID = g(0xe9a42b02, 0xd5df, 0x448d, [0xaa, 0x00, 0x03, 0xf1, 0x47, 0x49, 0xeb, 0x61]);
const HIGH: GUID = g(0x8c5e7fda, 0xe8bf, 0x4a96, [0x9a, 0x85, 0xa6, 0xe2, 0x3a, 0x8c, 0x63, 0x5c]);
const BALANCED: GUID = g(0x381b4222, 0xf694, 0x41f0, [0x96, 0x85, 0xff, 0x5b, 0xb2, 0x60, 0xdf, 0x2e]);

const CPU: GUID = g(0x54533251, 0x82be, 0x4824, [0x96, 0xc1, 0x47, 0xb6, 0x0b, 0x74, 0x0d, 0x00]);
const CPU_MIN: GUID = g(0x893dee8e, 0x2bef, 0x41e0, [0x89, 0xc6, 0xb5, 0x5d, 0x09, 0x29, 0x96, 0x4c]);
const CPU_MAX: GUID = g(0xbc5038f7, 0x23e0, 0x4960, [0x96, 0xda, 0x33, 0xab, 0xaf, 0x59, 0x35, 0xec]);
const CPU_BOOST: GUID = g(0xbe337238, 0x0d82, 0x4146, [0xa9, 0x60, 0x4f, 0x37, 0x49, 0xd4, 0x70, 0xc7]);
const CPU_EPP: GUID = g(0x36687f9e, 0xe3a5, 0x4dbf, [0xb1, 0xdc, 0x15, 0xeb, 0x38, 0x1c, 0x68, 0x63]);
const CPU_COOL: GUID = g(0x94d3a615, 0xa899, 0x4ac5, [0xae, 0x2b, 0xe4, 0xd8, 0xf6, 0x34, 0x36, 0x7f]);
const PCI: GUID = g(0x501a4d13, 0x42af, 0x4429, [0x9f, 0xd1, 0xa8, 0x21, 0x8c, 0x26, 0x8e, 0x20]);
const PCI_ASPM: GUID = g(0xee12f906, 0xd277, 0x404b, [0xb6, 0xda, 0xe5, 0xfa, 0x1a, 0x57, 0x6d, 0xf5]);
const USB: GUID = g(0x2a737441, 0x1930, 0x4402, [0x8d, 0x77, 0xb2, 0xbe, 0xbb, 0xa3, 0x08, 0xa3]);
const USB_SLEEP: GUID = g(0x48e6b7a6, 0x50f5, 0x4782, [0xa5, 0xd4, 0x53, 0xbb, 0x8f, 0x07, 0xe2, 0x26]);
const DISK: GUID = g(0x0012ee47, 0x9041, 0x4b5d, [0x9b, 0x77, 0x53, 0x5f, 0xba, 0x8b, 0x14, 0x42]);
const DISK_IDLE: GUID = g(0x6738e2c4, 0xe8a5, 0x4a42, [0xb1, 0x6a, 0xe0, 0x40, 0xe7, 0x69, 0x75, 0x6e]);
const WIFI: GUID = g(0x19cbb8fa, 0x5279, 0x450e, [0x9f, 0xac, 0x8a, 0x3d, 0x5f, 0xed, 0xd0, 0xc1]);
const WIFI_MODE: GUID = g(0x12bbebe6, 0x58d6, 0x4636, [0x95, 0xbb, 0x32, 0x17, 0xef, 0x86, 0x7c, 0x1a]);
const BRIGHT: GUID = g(0xaded5e82, 0xb909, 0x4619, [0x99, 0x49, 0xf5, 0xd7, 0x1d, 0xac, 0x0b, 0xcb]);

pub enum Kind { /** 0…100 */ Percent(u32), Choice(&'static [(u32, &'static str)]), /** секунды, список как у сна */ Time }
pub struct Knob { pub sub: GUID, pub set: GUID, pub title: &'static str, pub desc: &'static str, pub kind: Kind }

pub const GROUPS: &[(&str, &[Knob])] = &[
    ("Процессор", &[
        Knob { sub: CPU, set: CPU_MAX, title: "Мощность, не больше", desc: "Ниже — тише и прохладнее, но медленнее", kind: Kind::Percent(5) },
        Knob { sub: CPU, set: CPU_MIN, title: "Мощность, не меньше", desc: "100 % — не сбавляет скорость даже без дела", kind: Kind::Percent(0) },
        Knob { sub: CPU, set: CPU_BOOST, title: "Турборежим", desc: "Короткий разгон сверх обычной частоты. Греет сильнее всего", kind: Kind::Choice(&[(0, "Выключен"), (1, "Обычный"), (2, "Полный")]) },
        Knob { sub: CPU, set: CPU_EPP, title: "Экономия важнее скорости", desc: "0 — только скорость, 100 — только экономия", kind: Kind::Percent(0) },
        Knob { sub: CPU, set: CPU_COOL, title: "Когда греется", desc: "Что делать сначала", kind: Kind::Choice(&[(1, "Включить вентилятор"), (0, "Сбавить скорость")]) },
    ]),
    ("Экран и сон", &[
        Knob { sub: so::SUB_VIDEO, set: BRIGHT, title: "Яркость экрана", desc: "Для экрана ноутбука", kind: Kind::Percent(0) },
        Knob { sub: so::SUB_VIDEO, set: so::VIDEO_IDLE, title: "Отключать экран", desc: "Экран погаснет, работа продолжится", kind: Kind::Time },
        Knob { sub: so::SUB_SLEEP, set: so::SLEEP_IDLE, title: "Переводить в сон", desc: "Всё останется открытым, потребление почти нулевое", kind: Kind::Time },
    ]),
    ("Связь и устройства", &[
        Knob { sub: WIFI, set: WIFI_MODE, title: "Wi-Fi", desc: "Экономия добавляет задержку в сетевых играх", kind: Kind::Choice(&[(0, "Без экономии"), (1, "Немного"), (2, "Средне"), (3, "Сильно")]) },
        Knob { sub: USB, set: USB_SLEEP, title: "USB засыпает без дела", desc: "Мышь и клавиатура могут просыпаться с задержкой", kind: Kind::Choice(&[(0, "Нет"), (1, "Да")]) },
        Knob { sub: PCI, set: PCI_ASPM, title: "Экономия видеокарты и SSD", desc: "Связь с ними отдыхает между делом", kind: Kind::Choice(&[(0, "Нет"), (1, "Немного"), (2, "Сильно")]) },
        Knob { sub: DISK, set: DISK_IDLE, title: "Останавливать жёсткий диск", desc: "На SSD не влияет", kind: Kind::Time },
    ]),
];

pub fn same(a: &GUID, b: &GUID) -> bool { a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4 }

pub fn text(g: &GUID) -> String {
    let d = &g.data4;
    format!("{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}", g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7])
}
pub fn parse(s: &str) -> Option<GUID> {
    let p: Vec<&str> = s.trim().split('-').collect();
    if p.iter().map(|x| x.len()).ne([8, 4, 4, 4, 12]) || !p.iter().all(|x| x.bytes().all(|b| b.is_ascii_hexdigit())) { return None; }
    let n = u64::from_str_radix(p[3], 16).ok()? << 48 | u64::from_str_radix(p[4], 16).ok()?;
    Some(GUID { data1: u32::from_str_radix(p[0], 16).ok()?, data2: u16::from_str_radix(p[1], 16).ok()?, data3: u16::from_str_radix(p[2], 16).ok()?, data4: n.to_be_bytes() })
}

pub fn active() -> Option<GUID> { active_scheme() }
/// свои две удалить нельзя: на них ссылаются профили игр
pub fn builtin(s: &GUID) -> bool { same(s, &PERF) || same(s, &ECO) }
pub fn name(s: &GUID) -> String { so::schemes().into_iter().find(|x| same(&x.guid, s)).map(|x| x.name).unwrap_or_default() }

/// (от сети, от батареи); None — на этом компьютере такого нет
pub fn read(s: &GUID, k: &Knob) -> Option<(u32, u32)> {
    unsafe {
        let (mut ac, mut dc) = (0u32, 0u32);
        if PowerReadACValueIndex(std::ptr::null_mut(), s, &k.sub, &k.set, &mut ac) != 0 { return None; }
        PowerReadDCValueIndex(std::ptr::null_mut(), s, &k.sub, &k.set, &mut dc);
        Some((ac, dc))
    }
}
fn put(s: &GUID, sub: &GUID, set: &GUID, battery: bool, v: u32) -> bool {
    unsafe { if battery { PowerWriteDCValueIndex(std::ptr::null_mut(), s, sub, set, v) == 0 } else { PowerWriteACValueIndex(std::ptr::null_mut(), s, sub, set, v) == 0 } }
}
pub fn write(s: &GUID, k: &Knob, battery: bool, v: u32) -> bool {
    let ok = put(s, &k.sub, &k.set, battery, v);
    // действующей схеме новое значение надо показать
    if ok && active().is_some_and(|a| same(&a, s)) { unsafe { PowerSetActiveScheme(std::ptr::null_mut(), s); } }
    ok
}

pub fn rename(s: &GUID, n: &str) -> bool { let w = wide(n); unsafe { PowerWriteFriendlyName(std::ptr::null_mut(), s, std::ptr::null(), std::ptr::null(), w.as_ptr() as *const u8, (w.len() * 2) as u32) == 0 } }

fn copy(from: &GUID, to: &GUID, n: &str) -> bool {
    let mut id = *to;
    let mut p: *mut GUID = &mut id;
    unsafe { PowerDuplicateScheme(std::ptr::null_mut(), from, &mut p) == 0 && rename(to, n) }
}

fn fresh() -> GUID {
    let mut d = [0u8; 16];
    for c in d.chunks_mut(4) { c.copy_from_slice(&rand_u32().to_le_bytes()); }
    // версия 4: чтобы случайно не совпасть с чужой
    GUID { data1: u32::from_le_bytes([d[0], d[1], d[2], d[3]]), data2: u16::from_le_bytes([d[4], d[5]]), data3: u16::from_le_bytes([d[6], d[7]]) & 0x0FFF | 0x4000, data4: [d[8] & 0x3F | 0x80, d[9], d[10], d[11], d[12], d[13], d[14], d[15]] }
}

/// имя, которого ещё нет: «Моя схема», «Моя схема 2»
fn free_name(base: &str) -> String {
    let all: Vec<String> = so::schemes().into_iter().map(|s| s.name).collect();
    (1..).map(|i| if i == 1 { base.to_string() } else { format!("{base} {i}") }).find(|n| !all.contains(n)).unwrap_or_else(|| base.to_string())
}

/// своя схема на основе другой
pub fn create(from: &GUID) -> Option<GUID> { let id = fresh(); copy(from, &id, &free_name("Моя схема")).then_some(id) }

pub fn delete(s: &GUID) -> bool {
    if builtin(s) { return false; }
    // действующую Windows не удаляет
    if active().is_some_and(|a| same(&a, s)) { unsafe { PowerSetActiveScheme(std::ptr::null_mut(), &PERF); } }
    unsafe { PowerDeleteScheme(std::ptr::null_mut(), s) == 0 }
}

/// вернуть своей схеме первоначальные значения
pub fn reset(s: &GUID) -> bool {
    if !builtin(s) { return false; }
    let on = active().is_some_and(|a| same(&a, s));
    // действующую Windows не удаляет: на миг включаем любую другую
    if on { if let Some(o) = so::schemes().into_iter().find(|x| !same(&x.guid, s)) { so::set_scheme(&o.guid); } }
    unsafe { PowerDeleteScheme(std::ptr::null_mut(), s); }
    ensure();
    if on { so::set_scheme(s); }
    so::schemes().iter().any(|x| same(&x.guid, s))
}

/// схема из файла .pow; свой номер, чтобы не затереть такую же
pub fn import(p: &std::path::Path) -> Result<GUID, String> {
    let n = p.metadata().map_err(|_| "Файл не открывается")?.len();
    if n == 0 || n > 8 << 20 { return Err("Это не файл схемы питания".into()); }
    let id = fresh();
    let r = run_capture("powercfg.exe", &["/import", &p.to_string_lossy(), &text(&id)]).ok_or("Windows не открыла powercfg")?;
    if so::schemes().iter().any(|s| same(&s.guid, &id)) { return Ok(id); }
    log(&format!("pow import: {} {}", r.0, r.1.trim()));
    Err(if is_admin() { "Windows не приняла этот файл: он повреждён или это не схема питания".into() } else { "Для этого нужны права администратора".into() })
}
pub fn export(s: &GUID, to: &std::path::Path) -> bool {
    let _ = std::fs::remove_file(to);
    run_capture("powercfg.exe", &["/export", &to.to_string_lossy(), &text(s)]).is_some_and(|r| r.0 == 0) && to.exists()
}

/// Обе свои схемы на месте. Созданное раньше не меняем: человек мог настроить его под себя
pub fn ensure() {
    let have = so::schemes();
    let has = |s: &GUID| have.iter().any(|x| same(&x.guid, s));
    if !has(&PERF) && [ULTIMATE, HIGH, BALANCED].iter().any(|f| copy(f, &PERF, "MimiOS Performance")) {
        for bat in [false, true] { for (k, v) in [(CPU_MAX, 100), (CPU_MIN, 100), (CPU_BOOST, 2), (CPU_EPP, 0), (CPU_COOL, 1)] { put(&PERF, &CPU, &k, bat, v); } }
    }
    if !has(&ECO) && [BALANCED, HIGH, PERF].iter().any(|f| copy(f, &ECO, "MimiOS Экономия")) {
        for bat in [false, true] {
            let pick = |ac: u32, dc: u32| if bat { dc } else { ac };
            for (sub, k, v) in [(CPU, CPU_MAX, pick(100, 85)), (CPU, CPU_MIN, 5), (CPU, CPU_BOOST, 0), (CPU, CPU_EPP, pick(75, 90)), (CPU, CPU_COOL, pick(1, 0)), (PCI, PCI_ASPM, pick(1, 2)), (USB, USB_SLEEP, 1), (WIFI, WIFI_MODE, pick(0, 2)), (DISK, DISK_IDLE, 600)] { put(&ECO, &sub, &k, bat, v); }
        }
    }
}

/// Включить схему. hold — следить, чтобы экран не потерял частоту: на ноутбуках драйвер вместе с экономией убавляет и герцы
pub fn switch(s: &GUID, hold: bool) -> bool {
    if builtin(s) { ensure(); }
    let was = display::rates();
    let ok = so::set_scheme(s);
    if ok && hold { keep_rate(was); }
    ok
}

/// чаще всего бывшая частота экранов: сменили питание — сверяемся с ней
static RATES: Mutex<Vec<(String, display::Mode)>> = Mutex::new(Vec::new());
/// раз в минуту из дока
pub fn note_rates() { if let Ok(mut r) = RATES.lock() { *r = display::rates(); } }
/// ноутбук включили в сеть или выключили из неё
pub fn source_changed() { let v = RATES.lock().map(|r| r.clone()).unwrap_or_default(); if !v.is_empty() { keep_rate(v); } }

/// Вернуть частоту, если за ближайшие секунды она упала. Разрешение и прибавку не трогаем: их меняет человек или игра
fn keep_rate(was: Vec<(String, display::Mode)>) {
    if !flag("KeepHz", true) { return; }
    std::thread::spawn(move || for pause in [1, 3, 6] {
        std::thread::sleep(Duration::from_secs(pause));
        for (dev, m) in lost(&was, &display::rates()) { log(&format!("display: {} -> {} Hz", m.hz, if display::set_mode(&dev, m) { "restored" } else { "refused" })); }
    });
}
fn lost(was: &[(String, display::Mode)], now: &[(String, display::Mode)]) -> Vec<(String, display::Mode)> {
    // 59 и 60, 239 и 240 — одно и то же
    was.iter().filter(|(d, m)| now.iter().any(|(e, n)| d == e && (n.w, n.h) == (m.w, m.h) && n.hz + 1 < m.hz)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// С правами администратора, в виртуалке: своя схема, файл .pow туда и обратно, смена и удаление
    #[test] #[ignore]
    fn file_there_and_back() {
        ensure();
        let was = active().unwrap();
        let mine = create(&ECO).unwrap();
        assert!(rename(&mine, "Проба") && name(&mine) == "Проба");
        let f = std::env::temp_dir().join("mimi проба.pow");
        let _ = std::fs::remove_file(&f);
        assert!(export(&mine, &f) && f.exists());
        let again = import(&f).unwrap();
        assert!(!same(&again, &mine));
        assert_eq!(name(&again), "Проба");
        assert!(switch(&again, true) && same(&active().unwrap(), &again));
        assert!(switch(&was, true) && delete(&again) && delete(&mine));
        assert!(name(&again).is_empty() && name(&mine).is_empty() && same(&active().unwrap(), &was));
        std::fs::remove_file(&f).unwrap();
        // чужой файл с тем же окончанием не принимаем
        std::fs::write(&f, b"not a scheme").unwrap();
        assert!(import(&f).is_err());
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn guids_as_text() {
        assert_eq!(text(&PERF), "4d1d1d1d-1111-4aaa-9999-0000d0d0d0d0");
        assert!(same(&parse(&text(&CPU_EPP)).unwrap(), &CPU_EPP));
        for s in ["", "4d1d1d1d-1111-4aaa-9999", "4d1d1d1d-1111-4aaa-9999-0000d0d0d0dz", "+d1d1d1d-1111-4aaa-9999-0000d0d0d0d0"] { assert!(parse(s).is_none(), "{s}"); }
        let (a, b) = (fresh(), fresh());
        assert!(!same(&a, &b) && a.data3 >> 12 == 4);
    }

    #[test]
    fn only_a_drop_is_restored() {
        let m = |hz| display::Mode { w: 2560, h: 1440, hz };
        let was = vec![("A".to_string(), m(240)), ("B".to_string(), m(60))];
        assert_eq!(lost(&was, &[("A".into(), m(60)), ("B".into(), m(59))]), vec![("A".to_string(), m(240))]);
        // другое разрешение выбрали нарочно, экран выключили
        assert!(lost(&was, &[("A".into(), display::Mode { w: 1920, h: 1080, hz: 60 })]).is_empty());
        assert!(lost(&was[1..], &[("B".into(), m(144))]).is_empty());
    }

    /// только чтение: какие параметры знает этот компьютер
    #[test]
    fn reads_this_pc() {
        let Some(a) = active() else { return };
        for (t, ks) in GROUPS { for k in *ks { println!("{t}: {} = {:?}", k.title, read(&a, k)); } }
        println!("{:?}", display::rates());
        assert!(GROUPS.iter().flat_map(|g| g.1).any(|k| read(&a, k).is_some()));
    }
}
