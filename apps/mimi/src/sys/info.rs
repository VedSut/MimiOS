//! Сведения о компьютере для Mimi Settings и Mimi Monitor.

use crate::util::*;

#[derive(Clone)]
pub struct Info { pub pc: String, pub product: String, pub version: String, pub build: String, pub cpu: String, pub cores: u32, pub threads: u32, pub ram: u64, pub gpus: Vec<String>, pub uptime_s: u64 }

pub fn computer_name() -> String {
    let mut b = [0u16; 256];
    let mut n = 256u32;
    unsafe { windows_sys::Win32::System::SystemInformation::GetComputerNameExW(windows_sys::Win32::System::SystemInformation::ComputerNamePhysicalDnsHostname, b.as_mut_ptr(), &mut n); }
    String::from_utf16_lossy(&b[..n as usize])
}

pub fn cpu_name() -> String {
    reg_str(HKLM, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

pub fn cores() -> (u32, u32) {
    use windows_sys::Win32::System::SystemInformation::*;
    let mut len = 0u32;
    unsafe { GetLogicalProcessorInformation(std::ptr::null_mut(), &mut len); }
    let n = len as usize / std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
    let mut buf: Vec<SYSTEM_LOGICAL_PROCESSOR_INFORMATION> = Vec::with_capacity(n);
    let mut threads = 0;
    let mut phys = 0;
    unsafe {
        if GetLogicalProcessorInformation(buf.as_mut_ptr(), &mut len) != 0 {
            buf.set_len(n);
            for i in &buf {
                if i.Relationship == RelationProcessorCore { phys += 1; threads += i.ProcessorMask.count_ones(); }
            }
        }
    }
    (phys, threads)
}

pub fn gpus() -> Vec<String> {
    use windows_sys::Win32::Graphics::Gdi::*;
    let mut v: Vec<String> = Vec::new();
    let mut i = 0;
    loop {
        let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut dd, 0) } == 0 { break; }
        i += 1;
        let s = from_wide(&dd.DeviceString);
        if !s.is_empty() && !v.contains(&s) && !s.contains("Basic Render") { v.push(s); }
    }
    v
}

pub fn get() -> Info {
    let cv = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let (cores, threads) = cores();
    Info {
        pc: computer_name(),
        product: "MimiOS 10 Lite".into(),
        version: reg_str(HKLM, cv, "DisplayVersion").unwrap_or_else(|| "22H2".into()),
        build: format!("{}.{}", reg_str(HKLM, cv, "CurrentBuild").unwrap_or_default(), reg_dword(HKLM, cv, "UBR").unwrap_or(0)),
        cpu: cpu_name(),
        cores,
        threads,
        ram: crate::sys::procs::memory().1,
        gpus: gpus(),
        uptime_s: unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000,
    }
}

pub fn fmt_uptime(s: u64) -> String {
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 { format!("{d} д {h} ч {m} мин") } else if h > 0 { format!("{h} ч {m} мин") } else { format!("{m} мин") }
}
