//! Питание: батарея, выключение, перезагрузка, сон, выход, блокировка.

use windows_sys::Win32::System::Power::*;

/// Some((процент, заряжается)) — если батарея есть
pub fn battery() -> Option<(u8, bool)> {
    unsafe {
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        if GetSystemPowerStatus(&mut s) == 0 { return None; }
        if s.BatteryFlag == 128 || s.BatteryFlag == 255 || s.BatteryLifePercent == 255 { return None; }
        Some((s.BatteryLifePercent.min(100), s.ACLineStatus == 1))
    }
}

fn shutdown_exe(args: &[&str]) {
    let exe = crate::util::windir().join(r"System32\shutdown.exe");
    let _ = crate::util::run_capture(&exe.to_string_lossy(), args);
}

pub fn shutdown() { shutdown_exe(&["/s", "/t", "0"]); }
pub fn restart() { shutdown_exe(&["/r", "/t", "0"]); }
pub fn logoff() { unsafe { windows_sys::Win32::System::Shutdown::ExitWindowsEx(windows_sys::Win32::System::Shutdown::EWX_LOGOFF, 0); } }
pub fn lock() { unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation(); } }
pub fn sleep() { unsafe { SetSuspendState(0, 0, 0); } }
