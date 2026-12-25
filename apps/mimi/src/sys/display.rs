//! Экраны: режимы (разрешение и частота), смена с откатом.

use crate::util::*;
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mode { pub w: u32, pub h: u32, pub hz: u32 }

#[derive(Clone, Debug)]
pub struct Monitor { pub device: String, pub name: String, pub cur: Mode, pub modes: Vec<Mode>, pub primary: bool }

fn devmode() -> DEVMODEW {
    let mut d: DEVMODEW = unsafe { std::mem::zeroed() };
    d.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    d
}

pub fn monitors() -> Vec<Monitor> {
    let mut v = Vec::new();
    let mut i = 0;
    loop {
        let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut dd, 0) } == 0 { break; }
        i += 1;
        if dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP == 0 { continue; }
        let device = from_wide(&dd.DeviceName);
        let adapter = from_wide(&dd.DeviceString);
        // имя самого монитора
        let mut md: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        md.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let dw = wide(&device);
        let mon_name = if unsafe { EnumDisplayDevicesW(dw.as_ptr(), 0, &mut md, 0) } != 0 { from_wide(&md.DeviceString) } else { String::new() };
        let name = if mon_name.is_empty() || mon_name.contains("PnP") || mon_name.contains("Generic") { adapter } else { format!("{mon_name} ({adapter})") };
        let mut cur = devmode();
        unsafe { EnumDisplaySettingsW(dw.as_ptr(), ENUM_CURRENT_SETTINGS, &mut cur); }
        let curm = Mode { w: cur.dmPelsWidth, h: cur.dmPelsHeight, hz: cur.dmDisplayFrequency };
        let mut modes: Vec<Mode> = Vec::new();
        let mut k = 0;
        loop {
            let mut d = devmode();
            if unsafe { EnumDisplaySettingsW(dw.as_ptr(), k, &mut d) } == 0 { break; }
            k += 1;
            if d.dmBitsPerPel < 32 || d.dmPelsWidth < 800 { continue; }
            let m = Mode { w: d.dmPelsWidth, h: d.dmPelsHeight, hz: d.dmDisplayFrequency };
            if !modes.contains(&m) { modes.push(m); }
        }
        modes.sort_by(|a, b| (b.w * b.h).cmp(&(a.w * a.h)).then(b.w.cmp(&a.w)).then(b.hz.cmp(&a.hz)));
        v.push(Monitor { device, name, cur: curm, modes, primary: dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0 });
    }
    v
}

/// только то, что сейчас: без перебора всех режимов это быстро
pub fn rates() -> Vec<(String, Mode)> {
    let mut v = Vec::new();
    for i in 0..16 {
        let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut dd, 0) } == 0 { break; }
        if dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP == 0 { continue; }
        let mut d = devmode();
        if unsafe { EnumDisplaySettingsW(dd.DeviceName.as_ptr(), ENUM_CURRENT_SETTINGS, &mut d) } != 0 { v.push((from_wide(&dd.DeviceName), Mode { w: d.dmPelsWidth, h: d.dmPelsHeight, hz: d.dmDisplayFrequency })); }
    }
    v
}

/// true — режим применён
pub fn set_mode(device: &str, m: Mode) -> bool {
    let mut d = devmode();
    d.dmPelsWidth = m.w;
    d.dmPelsHeight = m.h;
    d.dmDisplayFrequency = m.hz;
    d.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    let dw = wide(device);
    unsafe { ChangeDisplaySettingsExW(dw.as_ptr(), &d, std::ptr::null_mut(), CDS_UPDATEREGISTRY, std::ptr::null()) == DISP_CHANGE_SUCCESSFUL }
}
