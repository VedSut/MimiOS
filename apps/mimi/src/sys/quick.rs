//! Быстрые настройки: радио (Wi-Fi, Bluetooth, режим полёта), яркость, ночной свет.
//!
//! Радио и яркость отвечают медленно (WinRT, DDC/CI, WMI), поэтому опрашиваются в фоновом потоке,
//! а интерфейс читает последний известный ответ.

use std::sync::Mutex;

#[derive(Clone, Copy, Default, Debug)]
pub struct Radios { pub wifi: Option<bool>, pub bt: Option<bool>, pub known: bool }

static RADIOS: Mutex<Radios> = Mutex::new(Radios { wifi: None, bt: None, known: false });
/// яркость 0..100 и способ: 1 — DDC/CI внешнего монитора, 2 — WMI (ноутбук)
static BRIGHT: Mutex<Option<(u32, u8)>> = Mutex::new(None);

pub fn radios() -> Radios { *RADIOS.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn brightness() -> Option<u32> { BRIGHT.lock().unwrap_or_else(|e| e.into_inner()).map(|b| b.0) }

fn post_redraw(h: isize) {
    if h != 0 { unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _, crate::host::WM_APP_REDRAW, 0, 0); } }
}

fn read_radios() -> Radios {
    use windows::Devices::Radios::*;
    let mut r = Radios { known: true, ..Default::default() };
    let _ = Radio::RequestAccessAsync().and_then(|a| a.get());
    if let Ok(list) = Radio::GetRadiosAsync().and_then(|a| a.get()) {
        for x in list {
            let on = x.State().map(|s| s == RadioState::On).unwrap_or(false);
            match x.Kind() {
                Ok(RadioKind::WiFi) => r.wifi = Some(on || r.wifi == Some(true)),
                Ok(RadioKind::Bluetooth) => r.bt = Some(on || r.bt == Some(true)),
                _ => {}
            }
        }
    }
    r
}

/// обновить состояние радио и яркости в фоне; по готовности перерисовать окно hwnd
pub fn refresh(hwnd: isize) {
    std::thread::spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let r = read_radios();
        *RADIOS.lock().unwrap_or_else(|e| e.into_inner()) = r;
        post_redraw(hwnd);
        let b = read_brightness();
        *BRIGHT.lock().unwrap_or_else(|e| e.into_inner()) = b;
        post_redraw(hwnd);
    });
}

/// включить/выключить радио: kind 0 — Wi-Fi, 1 — Bluetooth, 2 — все (режим полёта: on = false)
pub fn set_radio(kind: u8, on: bool, hwnd: isize) {
    {
        let mut r = RADIOS.lock().unwrap_or_else(|e| e.into_inner());
        if (kind == 0 || kind == 2) && r.wifi.is_some() { r.wifi = Some(on); }
        if (kind == 1 || kind == 2) && r.bt.is_some() { r.bt = Some(on); }
    }
    std::thread::spawn(move || {
        use windows::Devices::Radios::*;
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        if let Ok(list) = Radio::GetRadiosAsync().and_then(|a| a.get()) {
            for x in list {
                let k = x.Kind().unwrap_or(RadioKind::Other);
                let hit = match kind { 0 => k == RadioKind::WiFi, 1 => k == RadioKind::Bluetooth, _ => k == RadioKind::WiFi || k == RadioKind::Bluetooth };
                if hit { let _ = x.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|a| a.get()); }
            }
        }
        *RADIOS.lock().unwrap_or_else(|e| e.into_inner()) = read_radios();
        post_redraw(hwnd);
    });
}

fn ddc_monitors() -> Vec<windows_sys::Win32::Devices::Display::PHYSICAL_MONITOR> {
    use windows_sys::Win32::Devices::Display::*;
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    let mut mons: Vec<HMONITOR> = Vec::new();
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<HMONITOR>)).push(m); 1 }
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(cb), &mut mons as *mut _ as LPARAM); }
    let mut out = Vec::new();
    for m in mons {
        let mut n = 0u32;
        if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n) } == 0 || n == 0 { continue; }
        let mut v: Vec<PHYSICAL_MONITOR> = vec![unsafe { std::mem::zeroed() }; n as usize];
        if unsafe { GetPhysicalMonitorsFromHMONITOR(m, n, v.as_mut_ptr()) } != 0 { out.extend(v); }
    }
    out
}

pub fn clean_powershell(cmd: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    // оболочка работает с высшими правами, а среду и папку модулей может подменить любая программа человека:
    // среда своя, модули не загружаются вовсе
    let win = crate::util::windir();
    let sys = win.join("System32");
    let o = std::process::Command::new(sys.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", &format!("$PSModuleAutoLoadingPreference='None'; {cmd}")])
        .env_clear().env("SystemRoot", &win).env("windir", &win).env("SystemDrive", win.to_string_lossy().get(..2).unwrap_or("C:"))
        .env("PATH", &sys).env("PSModulePath", sys.join(r"WindowsPowerShell\v1.0\Modules")).env("TEMP", win.join("Temp")).env("TMP", win.join("Temp"))
        .current_dir(&sys).creation_flags(0x0800_0000).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn read_brightness() -> Option<(u32, u8)> {
    use windows_sys::Win32::Devices::Display::*;
    let mons = ddc_monitors();
    let mut res = None;
    for m in &mons {
        let (mut lo, mut cur, mut hi) = (0u32, 0u32, 0u32);
        if unsafe { GetMonitorBrightness(m.hPhysicalMonitor, &mut lo, &mut cur, &mut hi) } != 0 && hi > lo {
            res = Some((((cur - lo) * 100) / (hi - lo), 1u8));
            break;
        }
    }
    if !mons.is_empty() { unsafe { DestroyPhysicalMonitors(mons.len() as u32, mons.as_ptr()); } }
    if res.is_some() { return res; }
    // экран ноутбука
    let out = clean_powershell("foreach($o in [System.Management.ManagementObjectSearcher]::new('root\\wmi','SELECT * FROM WmiMonitorBrightness').Get()){[Console]::Write($o.CurrentBrightness);break}")?;
    out.trim().parse::<u32>().ok().map(|v| (v.min(100), 2u8))
}

/// задать яркость (вызывать при отпускании ползунка: DDC медленный)
pub fn set_brightness(v: u32) {
    let way = BRIGHT.lock().unwrap_or_else(|e| e.into_inner()).map(|b| b.1);
    if let Some(b) = BRIGHT.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { b.0 = v; }
    std::thread::spawn(move || {
        use windows_sys::Win32::Devices::Display::*;
        match way {
            Some(1) => {
                let mons = ddc_monitors();
                for m in &mons {
                    let (mut lo, mut cur, mut hi) = (0u32, 0u32, 0u32);
                    if unsafe { GetMonitorBrightness(m.hPhysicalMonitor, &mut lo, &mut cur, &mut hi) } != 0 && hi > lo {
                        unsafe { SetMonitorBrightness(m.hPhysicalMonitor, lo + (hi - lo) * v / 100); }
                    }
                }
                if !mons.is_empty() { unsafe { DestroyPhysicalMonitors(mons.len() as u32, mons.as_ptr()); } }
            }
            Some(2) => { let _ = clean_powershell(&format!("foreach($o in [System.Management.ManagementObjectSearcher]::new('root\\wmi','SELECT * FROM WmiMonitorBrightnessMethods').Get()){{[void]$o.InvokeMethod('WmiSetBrightness',[object[]]@([uint32]0,[byte]{v}))}}")); }
            _ => {}
        }
    });
}

// ------------------------------------------------------------------ ночной свет: гамма видеокарты

/// сила 0..1 → тёплые тона; 0 — как было
pub fn apply_night(k: f32) -> bool {
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::ColorSystem::SetDeviceGammaRamp;
    let k = k.clamp(0.0, 1.0);
    // примерно 6500 K → 3400 K при k = 1
    let (rm, gm, bm) = (1.0, 1.0 - 0.22 * k, 1.0 - 0.52 * k);
    let mut ramp = [[0u16; 256]; 3];
    for i in 0..256 {
        let v = i as f32 * 257.0;
        ramp[0][i] = (v * rm).min(65535.0) as u16;
        ramp[1][i] = (v * gm) as u16;
        ramp[2][i] = (v * bm) as u16;
    }
    let mut devs: Vec<[u16; 32]> = Vec::new();
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let mut mi: MONITORINFOEXW = std::mem::zeroed();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(m, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) != 0 { (*(lp as *mut Vec<[u16; 32]>)).push(mi.szDevice); }
        1
    }
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(cb), &mut devs as *mut _ as LPARAM); }
    let mut ok = false;
    for d in devs {
        unsafe {
            let dc = CreateDCW(d.as_ptr(), d.as_ptr(), std::ptr::null(), std::ptr::null());
            if dc.is_null() { continue; }
            ok |= SetDeviceGammaRamp(dc, ramp.as_ptr() as _) != 0;
            DeleteDC(dc);
        }
    }
    ok
}

/// включён ли ночной свет сейчас: вручную или по расписанию 21:00–07:00
pub fn night_wanted() -> bool {
    use crate::util::*;
    if flag("NightLight", false) { return true; }
    if flag("NightAuto", false) {
        let h = local_time().wHour;
        return h >= 21 || h < 7;
    }
    false
}

pub fn night_strength() -> f32 { crate::util::setting("NightStrength").and_then(|v| v.parse::<f32>().ok()).unwrap_or(60.0).clamp(10.0, 100.0) / 100.0 }

thread_local! { static NIGHT_ON: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) }; }

/// привести гамму к настройкам (раз в минуту и при смене экрана; force — применить заново)
pub fn sync_night(force: bool) {
    let want = if night_wanted() { night_strength() } else { 0.0 };
    let cur = NIGHT_ON.with(|n| n.get());
    if force || cur != Some(want) {
        if want > 0.0 || cur.unwrap_or(0.0) > 0.0 || force { apply_night(want); }
        NIGHT_ON.with(|n| n.set(Some(want)));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn powershell_is_clean() {
        std::env::set_var("COR_ENABLE_PROFILING", "1");
        let r = super::clean_powershell("[Console]::Write([Environment]::GetEnvironmentVariable('COR_ENABLE_PROFILING') + '|' + [System.Management.ManagementObjectSearcher]::new('SELECT * FROM Win32_OperatingSystem').Get().Count)");
        std::env::remove_var("COR_ENABLE_PROFILING");
        assert_eq!(r.as_deref(), Some("|1"));
    }

    /// только на ноутбуке с включённым своим экраном
    #[test]
    #[ignore]
    fn laptop_brightness() { println!("{:?}", super::read_brightness()); }
}
