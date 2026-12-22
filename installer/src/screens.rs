//! Экраны компьютера: список, перенос установщика, разрешение, основной экран.

use crate::sys::wide;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Mon { pub dev: String, pub name: String, pub x: i32, pub y: i32, pub w: i32, pub h: i32, pub primary: bool, pub modes: Vec<(u32, u32)> }

/// что сделать с экранами: выполняется окном, когда приложение уже не занято вводом
#[derive(Clone, Debug)]
pub enum Cmd { MoveTo(String), Mode(String, u32, u32), Find }

fn text(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]) }

unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    let out = &mut *(lp as *mut Vec<Mon>);
    let mut mi: MONITORINFOEXW = std::mem::zeroed();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO) != 0 {
        let r = mi.monitorInfo.rcMonitor;
        let mut dd: DISPLAY_DEVICEW = std::mem::zeroed();
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let name = if EnumDisplayDevicesW(mi.szDevice.as_ptr(), 0, &mut dd, 0) != 0 { text(&dd.DeviceString) } else { String::new() };
        // «универсальный монитор» ничего не говорит человеку
        let low = name.to_lowercase();
        let name = if low.contains("pnp") || low.contains("generic") || low.contains("универсальн") { String::new() } else { name };
        out.push(Mon { dev: text(&mi.szDevice), name, x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, primary: mi.monitorInfo.dwFlags & 1 != 0, modes: Vec::new() });
    }
    1
}

/// подключённые и включённые экраны слева направо
pub fn list() -> Vec<Mon> {
    let mut v: Vec<Mon> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as LPARAM); }
    v.sort_by_key(|m| (m.x, m.y));
    for m in &mut v { m.modes = modes(&m.dev, (m.w as u32, m.h as u32)); }
    v
}

fn modes(dev: &str, cur: (u32, u32)) -> Vec<(u32, u32)> {
    let d = wide(dev);
    let mut v = vec![cur];
    let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
    dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    let mut i = 0;
    while unsafe { EnumDisplaySettingsW(d.as_ptr(), i, &mut dm) } != 0 {
        i += 1;
        let m = (dm.dmPelsWidth, dm.dmPelsHeight);
        if m.0 >= 1024 && m.1 >= 720 && dm.dmBitsPerPel >= 32 && !v.contains(&m) { v.push(m); }
    }
    v.sort_by(|a, b| (b.0 * b.1).cmp(&(a.0 * a.1)));
    // восемь самых больших; текущее разрешение остаётся в списке всегда
    if v.len() > 8 {
        let keep = v.iter().position(|m| *m == cur).unwrap_or(0);
        v.truncate(if keep < 8 { 8 } else { 7 });
        if keep >= 8 { v.push(cur); }
    }
    v
}

/// сменить разрешение; keep — запомнить в системе. false — экран его не принял
pub fn set_mode(dev: &str, w: u32, h: u32, keep: bool) -> bool {
    let d = wide(dev);
    let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
    dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    dm.dmPelsWidth = w;
    dm.dmPelsHeight = h;
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
    unsafe {
        if ChangeDisplaySettingsExW(d.as_ptr(), &dm, std::ptr::null_mut(), CDS_TEST, std::ptr::null()) != DISP_CHANGE_SUCCESSFUL { return false; }
        ChangeDisplaySettingsExW(d.as_ptr(), &dm, std::ptr::null_mut(), if keep { CDS_UPDATEREGISTRY } else { 0 }, std::ptr::null()) == DISP_CHANGE_SUCCESSFUL
    }
}

/// сделать экран основным: рабочий стол и док появятся на нём
pub fn set_primary(dev: &str) {
    let all = list();
    let Some(t) = all.iter().find(|m| m.dev == dev) else { return };
    if t.primary { return; }
    unsafe {
        for m in &all {
            let d = wide(&m.dev);
            let mut dm: DEVMODEW = std::mem::zeroed();
            dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(d.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) == 0 { continue; }
            dm.Anonymous1.Anonymous2.dmPosition.x = m.x - t.x;
            dm.Anonymous1.Anonymous2.dmPosition.y = m.y - t.y;
            dm.dmFields = DM_POSITION;
            let f = CDS_UPDATEREGISTRY | CDS_NORESET | if m.dev == dev { CDS_SET_PRIMARY } else { 0 };
            ChangeDisplaySettingsExW(d.as_ptr(), &dm, std::ptr::null_mut(), f, std::ptr::null());
        }
        ChangeDisplaySettingsExW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null());
    }
}

/// включить все подключённые экраны рядом друг с другом (не копией)
pub fn extend() {
    use windows_sys::Win32::Devices::Display::*;
    unsafe { SetDisplayConfig(0, std::ptr::null(), 0, std::ptr::null(), SDC_APPLY | SDC_TOPOLOGY_EXTEND); }
}

/// устройство экрана, на котором сейчас окно
pub fn of_window(h: HWND) -> String {
    let mut mi: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi as *mut _ as *mut MONITORINFO); }
    text(&mi.szDevice)
}

/// перенести окно на экран: на весь экран или по центру в прежнем размере
pub fn place(h: HWND, m: &Mon, full: bool) {
    unsafe {
        if full {
            SetWindowPos(h, std::ptr::null_mut(), m.x, m.y, m.w, m.h, SWP_NOZORDER | SWP_SHOWWINDOW);
        } else {
            if IsZoomed(h) != 0 { ShowWindow(h, SW_RESTORE); }
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            let (w, hh) = ((r.right - r.left).min(m.w), (r.bottom - r.top).min(m.h));
            SetWindowPos(h, std::ptr::null_mut(), m.x + (m.w - w) / 2, m.y + (m.h - hh) / 2, w, hh, SWP_NOZORDER);
        }
        SetForegroundWindow(h);
    }
}
