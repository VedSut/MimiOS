//! Процессы: список с загрузкой ЦП и памятью, путь к exe, завершение.

use crate::util::from_wide;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::ProcessStatus::*;
use windows_sys::Win32::System::Threading::*;

pub fn exe_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return None; }
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        if ok { Some(String::from_utf16_lossy(&buf[..n as usize])) } else { None }
    }
}

#[derive(Clone, Debug)]
pub struct Proc { pub pid: u32, pub ppid: u32, pub name: String, pub path: String, pub threads: u32, pub cpu: f32, pub mem: u64 }

pub struct Sampler {
    prev: HashMap<u32, (u64, std::time::Instant)>,
    paths: HashMap<u32, (String, String)>,
    ncpu: f32,
}

fn ft(f: FILETIME) -> u64 { ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64 }

impl Sampler {
    pub fn new() -> Self {
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f32;
        Sampler { prev: HashMap::new(), paths: HashMap::new(), ncpu: n }
    }

    pub fn sample(&mut self) -> Vec<Proc> {
        let mut out = Vec::new();
        let now = std::time::Instant::now();
        let mut seen = std::collections::HashSet::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE { return out; }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                let pid = e.th32ProcessID;
                let name = from_wide(&e.szExeFile);
                seen.insert(pid);
                let mut cpu = 0.0;
                let mut mem = 0u64;
                if pid != 0 {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    if !h.is_null() {
                        let (mut c, mut x, mut k, mut u) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
                        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) != 0 {
                            let t = ft(k) + ft(u);
                            if let Some((pt, pi)) = self.prev.get(&pid) {
                                let dt = now.duration_since(*pi).as_secs_f64() * 1e7;
                                if dt > 0.0 { cpu = ((t.saturating_sub(*pt)) as f64 / dt / self.ncpu as f64 * 100.0) as f32; }
                            }
                            self.prev.insert(pid, (t, now));
                        }
                        let mut pmc: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
                        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                        if GetProcessMemoryInfo(h, &mut pmc as *mut _ as _, pmc.cb) != 0 { mem = pmc.PrivateUsage as u64; }
                        CloseHandle(h);
                    }
                }
                let path = match self.paths.get(&pid) {
                    Some((n, p)) if *n == name => p.clone(),
                    _ => {
                        let p = exe_path(pid).unwrap_or_default();
                        self.paths.insert(pid, (name.clone(), p.clone()));
                        p
                    }
                };
                out.push(Proc { pid, ppid: e.th32ParentProcessID, name, path, threads: e.cntThreads, cpu: cpu.clamp(0.0, 100.0), mem });
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        self.prev.retain(|k, _| seen.contains(k));
        self.paths.retain(|k, _| seen.contains(k));
        out
    }
}

pub fn kill(pid: u32) -> Result<(), String> {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() { return Err("Нет прав на завершение этого процесса".into()); }
        let ok = TerminateProcess(h, 1) != 0;
        CloseHandle(h);
        if ok { Ok(()) } else { Err("Процесс не завершился".into()) }
    }
}

/// общая загрузка ЦП по GetSystemTimes
pub struct CpuTotal { prev: Option<(u64, u64)> }
impl CpuTotal {
    pub fn new() -> Self { CpuTotal { prev: None } }
    pub fn sample(&mut self) -> f32 {
        unsafe {
            let (mut i, mut k, mut u) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
            if GetSystemTimes(&mut i, &mut k, &mut u) == 0 { return 0.0; }
            let idle = ft(i);
            let total = ft(k) + ft(u);
            let r = match self.prev {
                Some((pi, pt)) => {
                    let dt = total.saturating_sub(pt) as f64;
                    let di = idle.saturating_sub(pi) as f64;
                    if dt > 0.0 { ((1.0 - di / dt) * 100.0) as f32 } else { 0.0 }
                }
                None => 0.0,
            };
            self.prev = Some((idle, total));
            r.clamp(0.0, 100.0)
        }
    }
}

/// (занято, всего) байт физической памяти
pub fn memory() -> (u64, u64) {
    unsafe {
        let mut m: windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of_val(&m) as u32;
        windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut m);
        (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys)
    }
}
