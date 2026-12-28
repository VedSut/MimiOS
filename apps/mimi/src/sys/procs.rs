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

/// завершить процесс; уже закрывшийся — не ошибка. Ошибка — причина для человека, с маленькой буквы
pub fn kill(pid: u32) -> Result<(), &'static str> {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return if GetLastError() == ERROR_INVALID_PARAMETER { Ok(()) } else { Err(if crate::util::is_admin() { "Windows защищает эту программу" } else { "нужны права администратора" }) }; }
        let (mut vital, mut code) = (0, 0);
        // без такого процесса Windows падает в синий экран; объявить себя таким может и вирус
        let r = if IsProcessCritical(h, &mut vital) != 0 && vital != 0 { Err("без этой программы Windows сразу упадёт") }
            else if TerminateProcess(h, 1) != 0 || GetExitCodeProcess(h, &mut code) != 0 && code != STILL_ACTIVE as u32 { Ok(()) }
            else { Err("Windows не даёт её закрыть") };
        CloseHandle(h);
        r
    }
}

/// сколько байт каждый процесс прочитал с диска и записал с самого запуска; None — нет прав администратора.
/// GetProcessIoCounters не годится: считает и обмен через каналы, у браузеров это лишние мегабайты
pub fn disk() -> Option<HashMap<u32, u64>> {
    #[link(name = "ntdll")] extern "system" { fn NtQuerySystemInformation(what: i32, out: *mut u8, len: u32, ret: *mut u32) -> i32; }
    let mut buf: Vec<u64> = vec![0; 128 * 1024];
    loop {
        let mut need = 0u32;
        let r = unsafe { NtQuerySystemInformation(148, buf.as_mut_ptr() as _, (buf.len() * 8) as u32, &mut need) };
        if r == 0 { return Some(parse(unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, (need as usize).min(buf.len() * 8)) })); }
        // 0xC0000004 — мало места: список успевает вырасти, поэтому с запасом
        if r as u32 != 0xC000_0004 || buf.len() > 8 << 20 { return None; }
        buf = vec![0; (need as usize / 8 + 16 * 1024).max(buf.len() * 2)];
    }
}

/// запись процесса (256 байт), за ней потоки (по 136) и счётчики: прочитано и записано
fn parse(b: &[u8]) -> HashMap<u32, u64> {
    let u4 = |at: usize| b.get(at..at + 4).map(|v| u32::from_le_bytes(v.try_into().unwrap()));
    let u8_ = |at: usize| b.get(at..at + 8).map(|v| u64::from_le_bytes(v.try_into().unwrap()));
    let mut disk = HashMap::new();
    let mut at = 0;
    while let (Some(next), Some(threads), Some(pid)) = (u4(at), u4(at + 4), u8_(at + 0x50)) {
        let ext = at + 256 + threads as usize * 136;
        if let (Some(r), Some(w)) = (u8_(ext), u8_(ext + 8)) { disk.insert(pid as u32, r.saturating_add(w)); }
        if next == 0 { break; }
        at += next as usize;
    }
    disk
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_system_list() {
        let rec = |next: u32, threads: u32, pid: u64, r: u64, w: u64| {
            let mut v = vec![0u8; 256 + threads as usize * 136 + 16];
            v[..4].copy_from_slice(&next.to_le_bytes());
            v[4..8].copy_from_slice(&threads.to_le_bytes());
            v[0x50..0x58].copy_from_slice(&pid.to_le_bytes());
            let e = v.len() - 16;
            v[e..e + 8].copy_from_slice(&r.to_le_bytes());
            v[e + 8..].copy_from_slice(&w.to_le_bytes());
            v
        };
        let b = [rec(256 + 272 + 16, 2, 8, 100, 5), rec(0, 1, 12, 7, 0)].concat();
        assert_eq!(parse(&b), HashMap::from([(8, 105), (12, 7)]));
        // оборванный ответ не роняет
        assert!(parse(&b[..300]).is_empty());
    }

    /// программа успела закрыться сама: это не ошибка, хотя номер ещё занят
    #[test]
    fn kill_after_the_end() {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("cmd").args(["/c", "exit"]).creation_flags(0x0800_0000).spawn().unwrap();
        c.wait().unwrap();
        assert_eq!(kill(c.id()), Ok(()));
    }

    /// настоящая запись файла; нужны права администратора
    #[test]
    #[ignore]
    fn real_disk() {
        use std::io::Write;
        let me = std::process::id();
        let a = disk().expect("нет прав администратора")[&me];
        let f = std::env::temp_dir().join("mimi_disk_test.bin");
        let mut h = std::fs::File::create(&f).unwrap();
        h.write_all(&vec![7u8; 20 << 20]).unwrap();
        h.sync_all().unwrap();
        let b = disk().unwrap()[&me];
        let _ = std::fs::remove_file(&f);
        println!("записано 20 МБ, насчитано {} КБ", (b - a) / 1024);
        assert!(b - a >= 20 << 20 && b - a < 40 << 20);
    }
}
