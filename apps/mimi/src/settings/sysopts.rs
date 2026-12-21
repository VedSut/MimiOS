//! Системные параметры для новых разделов Настроек: электропитание, мышь и клавиатура,
//! часовой пояс, уведомления и конфиденциальность. Всё — для текущего пользователя, без прав администратора.

use crate::util::*;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// ------------------------------------------------------------------ электропитание

const fn g(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID { GUID { data1: d1, data2: d2, data3: d3, data4: d4 } }

pub const SUB_VIDEO: GUID = g(0x7516b95f, 0xf776, 0x4464, [0x8c, 0x53, 0x06, 0x16, 0x7f, 0x40, 0xcc, 0x99]);
pub const VIDEO_IDLE: GUID = g(0x3c0bc021, 0xc8a8, 0x4e07, [0xa9, 0x73, 0x6b, 0x14, 0xcb, 0xcb, 0x2b, 0x7e]);
pub const SUB_SLEEP: GUID = g(0x238c9fa8, 0x0aad, 0x41ed, [0x83, 0xf4, 0x97, 0xbe, 0x24, 0x2c, 0x8f, 0x20]);
pub const SLEEP_IDLE: GUID = g(0x29f6c1db, 0x86da, 0x48c5, [0x9f, 0xdb, 0xf2, 0xb6, 0x7b, 0x1f, 0x44, 0xda]);
pub const SUB_BUTTONS: GUID = g(0x4f971e89, 0xeebd, 0x4455, [0xa8, 0xde, 0x9e, 0x59, 0x04, 0x0e, 0x73, 0x47]);
pub const POWER_BUTTON: GUID = g(0x7648efa3, 0xdd9c, 0x4e3e, [0xb5, 0x66, 0x50, 0xf9, 0x29, 0x38, 0x62, 0x80]);
pub const LID_ACTION: GUID = g(0x5ca83367, 0x6e45, 0x459f, [0xa2, 0x7b, 0x47, 0x6b, 0x1d, 0x01, 0xc9, 0x36]);

#[derive(Clone)]
pub struct Scheme { pub guid: GUID, pub name: String, pub active: bool }

fn same(a: &GUID, b: &GUID) -> bool { a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4 }

pub fn active_scheme() -> Option<GUID> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(std::ptr::null_mut(), &mut p) != 0 || p.is_null() { return None; }
        let g = *p;
        windows_sys::Win32::Foundation::LocalFree(p as _);
        Some(g)
    }
}

pub fn schemes() -> Vec<Scheme> {
    let act = active_scheme();
    let mut out = Vec::new();
    unsafe {
        for i in 0..32u32 {
            let mut gd: GUID = std::mem::zeroed();
            let mut sz = std::mem::size_of::<GUID>() as u32;
            if PowerEnumerate(std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), ACCESS_SCHEME, i, &mut gd as *mut GUID as *mut u8, &mut sz) != 0 { break; }
            let mut n: u32 = 0;
            PowerReadFriendlyName(std::ptr::null_mut(), &gd, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), &mut n);
            let mut buf = vec![0u8; n.max(2) as usize];
            PowerReadFriendlyName(std::ptr::null_mut(), &gd, std::ptr::null(), std::ptr::null(), buf.as_mut_ptr(), &mut n);
            let w: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let name = from_wide(&w);
            out.push(Scheme { guid: gd, active: act.map(|a| same(&a, &gd)).unwrap_or(false), name });
        }
    }
    out
}

pub fn set_scheme(g: &GUID) -> bool { unsafe { PowerSetActiveScheme(std::ptr::null_mut(), g) == 0 } }

/// значение параметра активной схемы: (от сети, от батареи)
pub fn read(sub: &GUID, set: &GUID) -> Option<(u32, u32)> {
    let s = active_scheme()?;
    unsafe {
        let (mut ac, mut dc) = (0u32, 0u32);
        if PowerReadACValueIndex(std::ptr::null_mut(), &s, sub, set, &mut ac) != 0 { return None; }
        PowerReadDCValueIndex(std::ptr::null_mut(), &s, sub, set, &mut dc);
        Some((ac, dc))
    }
}

pub fn write(sub: &GUID, set: &GUID, battery: bool, v: u32) -> bool {
    let Some(s) = active_scheme() else { return false };
    unsafe {
        let r = if battery { PowerWriteDCValueIndex(std::ptr::null_mut(), &s, sub, set, v) } else { PowerWriteACValueIndex(std::ptr::null_mut(), &s, sub, set, v) };
        r == 0 && PowerSetActiveScheme(std::ptr::null_mut(), &s) == 0
    }
}

/// варианты «через сколько»: (секунды, подпись)
pub const TIMEOUTS: &[(u32, &str)] = &[
    (60, "1 минута"), (120, "2 минуты"), (180, "3 минуты"), (300, "5 минут"), (600, "10 минут"), (900, "15 минут"),
    (1200, "20 минут"), (1800, "30 минут"), (2700, "45 минут"), (3600, "1 час"), (7200, "2 часа"), (18000, "5 часов"), (0, "Никогда"),
];

pub fn timeout_label(s: u32) -> String {
    if let Some(t) = TIMEOUTS.iter().find(|t| t.0 == s) { return t.1.to_string(); }
    if s % 3600 == 0 { format!("{} ч", s / 3600) } else { format!("{} мин", s / 60) }
}

pub const BUTTON_ACTIONS: &[&str] = &["Ничего не делать", "Сон", "Гибернация", "Завершение работы"];

pub fn has_battery() -> bool {
    let mut ps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    unsafe { GetSystemPowerStatus(&mut ps) != 0 && ps.BatteryFlag != 128 && ps.BatteryFlag != 255 }
}

// ------------------------------------------------------------------ мышь и клавиатура

const SPIF: u32 = 0x1 | 0x2; // записать в профиль и разослать изменение

fn spi_get(action: u32) -> u32 {
    let mut v: u32 = 0;
    unsafe { SystemParametersInfoW(action, 0, &mut v as *mut u32 as _, 0); }
    v
}

/// скорость указателя 1..20
pub fn mouse_speed() -> u32 { spi_get(SPI_GETMOUSESPEED).clamp(1, 20) }
pub fn set_mouse_speed(v: u32) { unsafe { SystemParametersInfoW(SPI_SETMOUSESPEED, 0, v.clamp(1, 20) as usize as _, SPIF); } }

/// «повышенная точность» указателя (ускорение)
pub fn mouse_precision() -> bool {
    let mut a = [0i32; 3];
    unsafe { SystemParametersInfoW(SPI_GETMOUSE, 0, a.as_mut_ptr() as _, 0); }
    a[2] != 0
}
pub fn set_mouse_precision(on: bool) {
    let mut a: [i32; 3] = if on { [6, 10, 1] } else { [0, 0, 0] };
    unsafe { SystemParametersInfoW(SPI_SETMOUSE, 0, a.as_mut_ptr() as _, SPIF); }
}

pub fn buttons_swapped() -> bool { unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 } }
pub fn set_buttons_swapped(on: bool) {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SwapMouseButton(on as i32); }
    reg_set_str(HKCU, r"Control Panel\Mouse", "SwapMouseButtons", if on { "1" } else { "0" });
}

/// строк за щелчок колёсика; u32::MAX — «по экрану»
pub fn wheel_lines() -> u32 { spi_get(SPI_GETWHEELSCROLLLINES) }
pub fn set_wheel_lines(v: u32) { unsafe { SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, v, std::ptr::null_mut(), SPIF); } }

pub fn dbl_click_ms() -> u32 { unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } }
pub fn set_dbl_click_ms(v: u32) { unsafe { SystemParametersInfoW(SPI_SETDOUBLECLICKTIME, v, std::ptr::null_mut(), SPIF); } }

/// задержка повтора 0..3 и скорость 0..31
pub fn kbd_delay() -> u32 { spi_get(SPI_GETKEYBOARDDELAY).min(3) }
pub fn set_kbd_delay(v: u32) { unsafe { SystemParametersInfoW(SPI_SETKEYBOARDDELAY, v.min(3), std::ptr::null_mut(), SPIF); } }
pub fn kbd_speed() -> u32 { spi_get(SPI_GETKEYBOARDSPEED).min(31) }
pub fn set_kbd_speed(v: u32) { unsafe { SystemParametersInfoW(SPI_SETKEYBOARDSPEED, v.min(31), std::ptr::null_mut(), SPIF); } }

#[repr(C)]
struct StickyKeys { size: u32, flags: u32 }

/// окно «Залипание клавиш» по пяти нажатиям Shift
pub fn sticky_hotkey() -> bool {
    let mut s = StickyKeys { size: 8, flags: 0 };
    unsafe { SystemParametersInfoW(SPI_GETSTICKYKEYS, 8, &mut s as *mut StickyKeys as _, 0); }
    s.flags & 0x4 != 0
}
pub fn set_sticky_hotkey(on: bool) {
    let mut s = StickyKeys { size: 8, flags: 0 };
    unsafe {
        SystemParametersInfoW(SPI_GETSTICKYKEYS, 8, &mut s as *mut StickyKeys as _, 0);
        if on { s.flags |= 0x4; } else { s.flags &= !0x4; }
        SystemParametersInfoW(SPI_SETSTICKYKEYS, 8, &mut s as *mut StickyKeys as _, SPIF);
    }
}

// ------------------------------------------------------------------ время

#[derive(Clone, Debug)]
pub struct Zone { pub id: String, pub name: String }

/// часовые пояса из tzutil (названия на языке системы)
pub fn zones() -> Vec<Zone> {
    let out = run_capture("tzutil.exe", &["/l"]).map(|r| r.1).unwrap_or_default();
    let lines: Vec<&str> = out.lines().map(|l| l.trim()).collect();
    let mut v = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        if lines[i].starts_with('(') && !lines[i + 1].is_empty() {
            v.push(Zone { name: lines[i].to_string(), id: lines[i + 1].to_string() });
            i += 2;
        } else { i += 1; }
    }
    v
}

pub fn current_zone() -> String {
    unsafe {
        let mut z: windows_sys::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION = std::mem::zeroed();
        windows_sys::Win32::System::Time::GetDynamicTimeZoneInformation(&mut z);
        from_wide(&z.TimeZoneKeyName)
    }
}

pub fn set_zone(id: &str) -> bool { let _ = run_capture("tzutil.exe", &["/s", id]); current_zone() == id }

// ------------------------------------------------------------------ уведомления и конфиденциальность

pub struct Priv { pub title: &'static str, pub desc: &'static str, pub path: &'static str, pub name: &'static str, pub kind: PrivKind }

/// как хранится: DWORD 1/0 (или наоборот), строка Allow/Deny
pub enum PrivKind { On1, Off1, Allow }

pub const NOTIFY: &[Priv] = &[
    Priv { title: "Уведомления приложений", desc: "Всплывающие сообщения программ", path: r"Software\Microsoft\Windows\CurrentVersion\PushNotifications", name: "ToastEnabled", kind: PrivKind::On1 },
    Priv { title: "На экране блокировки", desc: "Показывать уведомления, пока компьютер заблокирован", path: r"Software\Microsoft\Windows\CurrentVersion\PushNotifications", name: "LockScreenToastEnabled", kind: PrivKind::On1 },
    Priv { title: "Советы Windows", desc: "Подсказки и предложения после обновлений", path: r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", name: "SubscribedContent-338389Enabled", kind: PrivKind::On1 },
];

pub const PRIVACY: &[Priv] = &[
    Priv { title: "Рекламный идентификатор", desc: "Программы смогут подбирать рекламу под вас", path: r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", name: "Enabled", kind: PrivKind::On1 },
    Priv { title: "Запоминать запущенные программы", desc: "Для списков недавних и частых", path: r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", name: "Start_TrackProgs", kind: PrivKind::On1 },
    Priv { title: "Учиться на том, что вы печатаете", desc: "Подсказки рукописного и обычного ввода", path: r"Software\Microsoft\InputPersonalization", name: "RestrictImplicitTextCollection", kind: PrivKind::Off1 },
];

pub const ACCESS: &[Priv] = &[
    Priv { title: "Камера", desc: "Приложения могут включать камеру", path: r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam", name: "Value", kind: PrivKind::Allow },
    Priv { title: "Микрофон", desc: "Приложения могут слушать микрофон", path: r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone", name: "Value", kind: PrivKind::Allow },
    Priv { title: "Местоположение", desc: "Приложения могут узнать, где вы", path: r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location", name: "Value", kind: PrivKind::Allow },
];

pub fn priv_get(p: &Priv) -> bool {
    match p.kind {
        PrivKind::On1 => reg_dword(HKCU, p.path, p.name).map(|v| v != 0).unwrap_or(true),
        PrivKind::Off1 => reg_dword(HKCU, p.path, p.name).map(|v| v == 0).unwrap_or(true),
        PrivKind::Allow => reg_str(HKCU, p.path, p.name).map(|v| !v.eq_ignore_ascii_case("Deny")).unwrap_or(true),
    }
}

pub fn priv_set(p: &Priv, on: bool) {
    match p.kind {
        PrivKind::On1 => { reg_set_dword(HKCU, p.path, p.name, on as u32); }
        PrivKind::Off1 => { reg_set_dword(HKCU, p.path, p.name, (!on) as u32); }
        PrivKind::Allow => { reg_set_str(HKCU, p.path, p.name, if on { "Allow" } else { "Deny" }); }
    }
}
