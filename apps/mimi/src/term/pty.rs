//! Псевдоконсоль Windows: запуск программы и обмен с ней.

use super::vt::Term;
use crate::util::wide;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;

type Create = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> i32;
type Resize = unsafe extern "system" fn(HPCON, COORD) -> i32;
type Close = unsafe extern "system" fn(HPCON);
#[derive(Clone, Copy)]
struct Api { create: Create, resize: Resize, close: Close }

/// Псевдоконсоль из папки MimiOS. Встроенная в Windows 10 молчит о полноэкранном режиме программ и съедает колесо мыши,
/// поэтому в таких программах не работала прокрутка. Нет файлов — берём встроенную.
fn api() -> Api {
    static A: std::sync::OnceLock<Api> = std::sync::OnceLock::new();
    *A.get_or_init(|| own_api().unwrap_or(Api { create: CreatePseudoConsole, resize: ResizePseudoConsole, close: ClosePseudoConsole }))
}

fn own_api() -> Option<Api> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW};
    #[cfg(not(test))] let dir = std::env::current_exe().ok()?.parent()?.join("conpty");
    #[cfg(test)] let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(r"assets\conpty");
    if !dir.join("OpenConsole.exe").is_file() { return None; }
    unsafe {
        let m = LoadLibraryExW(wide(&dir.join("conpty.dll").to_string_lossy()).as_ptr(), std::ptr::null_mut(), 0);
        if m.is_null() { return None; }
        Some(Api {
            create: std::mem::transmute::<_, Create>(GetProcAddress(m, c"ConptyCreatePseudoConsole".as_ptr() as _)?),
            resize: std::mem::transmute::<_, Resize>(GetProcAddress(m, c"ConptyResizePseudoConsole".as_ptr() as _)?),
            close: std::mem::transmute::<_, Close>(GetProcAddress(m, c"ConptyClosePseudoConsole".as_ptr() as _)?),
        })
    }
}

pub struct Pty { hpc: isize, input: isize, pub size: (usize, usize), pub term: Arc<Mutex<Term>>, pub dirty: Arc<AtomicBool>, pub dead: Arc<AtomicBool> }

fn write_all(h: isize, mut d: &[u8]) {
    while !d.is_empty() {
        let mut n = 0u32;
        if unsafe { WriteFile(h as HANDLE, d.as_ptr(), d.len() as u32, &mut n, std::ptr::null_mut()) } == 0 || n == 0 { return; }
        d = &d[n as usize..];
    }
}

impl Pty {
    pub fn spawn(cmd: &str, dir: &str, cols: usize, rows: usize, wake: impl Fn() + Send + Clone + 'static) -> Option<Pty> {
        unsafe {
            let (mut in_r, mut in_w, mut out_r, mut out_w): (HANDLE, HANDLE, HANDLE, HANDLE) = std::mem::zeroed();
            if CreatePipe(&mut in_r, &mut in_w, std::ptr::null(), 0) == 0 { return None; }
            if CreatePipe(&mut out_r, &mut out_w, std::ptr::null(), 0) == 0 { CloseHandle(in_r); CloseHandle(in_w); return None; }
            let mut hpc: HPCON = std::mem::zeroed();
            let hr = (api().create)(COORD { X: cols as i16, Y: rows as i16 }, in_r, out_w, 0, &mut hpc);
            CloseHandle(in_r);
            CloseHandle(out_w);
            if hr < 0 { CloseHandle(in_w); CloseHandle(out_r); return None; }
            let mut len = 0usize;
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut len);
            let mut list = vec![0usize; len / 8 + 1];
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            // без этого программа унаследовала бы вывод того, кто запустил терминал
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.lpAttributeList = list.as_mut_ptr() as _;
            InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &mut len);
            UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, hpc as _, std::mem::size_of::<HPCON>(), std::ptr::null_mut(), std::ptr::null());
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut c = wide(cmd);
            let d = wide(dir);
            let ok = CreateProcessW(std::ptr::null(), c.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, EXTENDED_STARTUPINFO_PRESENT, std::ptr::null(),
                                    if dir.is_empty() { std::ptr::null() } else { d.as_ptr() }, &si.StartupInfo, &mut pi);
            DeleteProcThreadAttributeList(si.lpAttributeList);
            let term = Arc::new(Mutex::new(Term::new(cols, rows)));
            let dirty = Arc::new(AtomicBool::new(false));
            let dead = Arc::new(AtomicBool::new(false));
            // читаем всегда, даже при неудаче: закрытие псевдоконсоли ждёт, пока вывод заберут
            let (t, dr, rd, wr, wk) = (term.clone(), dirty.clone(), out_r as isize, in_w as isize, wake.clone());
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 65536];
                loop {
                    let mut n = 0u32;
                    if ReadFile(rd as HANDLE, buf.as_mut_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()) == 0 || n == 0 { break; }
                    let reply = { let Ok(mut t) = t.lock() else { break }; t.feed(&buf[..n as usize]); std::mem::take(&mut t.reply) };
                    if !reply.is_empty() { write_all(wr, &reply); }
                    if !dr.swap(true, Ordering::AcqRel) { wk(); }
                }
                CloseHandle(rd as HANDLE);
            });
            if ok == 0 { (api().close)(hpc); CloseHandle(in_w); return None; }
            CloseHandle(pi.hThread);
            let (pr, dd) = (pi.hProcess as isize, dead.clone());
            std::thread::spawn(move || {
                WaitForSingleObject(pr as HANDLE, INFINITE);
                CloseHandle(pr as HANDLE);
                // последний вывод ещё в пути
                std::thread::sleep(std::time::Duration::from_millis(60));
                dd.store(true, Ordering::Release);
                wake();
            });
            Some(Pty { hpc: hpc as isize, input: in_w as isize, size: (cols, rows), term, dirty, dead })
        }
    }

    pub fn write(&self, d: &[u8]) { write_all(self.input, d); }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        if (cols, rows) == self.size || cols < 2 || rows < 1 { return; }
        self.size = (cols, rows);
        if let Ok(mut t) = self.term.lock() { t.resize(cols, rows); }
        unsafe { (api().resize)(self.hpc as _, COORD { X: cols as i16, Y: rows as i16 }); }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // закрытие может ждать программу: не держим окно
        let (h, i) = (self.hpc, self.input);
        std::thread::spawn(move || unsafe { (api().close)(h as _); CloseHandle(i as HANDLE); });
    }
}

#[cfg(test)]
mod probe {
    use super::*;

    /// что видно в терминале: PROBE=команда, PROBE_MS=ожидание, PROBE_KEYS=ввод, PROBE_SIZE=ширина,высота после ввода
    #[test]
    #[ignore]
    fn raw() {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let mut p = Pty::spawn(&var("PROBE"), "C:\\Users\\User", 100, 30, || {}).unwrap();
        let ms = |n| std::thread::sleep(std::time::Duration::from_millis(n));
        let show = |p: &Pty, what: &str| {
            let t = p.term.lock().unwrap();
            println!("== {what}: история {}, полный экран {}, мышь {}, курсор {},{}", t.back.len(), t.alt_on, t.mouse, t.x, t.y);
            for r in &t.scr { let l: String = r.iter().map(|c| c.ch).collect(); let dim = r.iter().filter(|c| c.at & super::super::vt::DIM != 0 && c.ch != ' ').count(); println!("|{}{}", l.trim_end(), if dim > 0 { format!("   [тусклых {dim}]") } else { String::new() }); }
        };
        ms(var("PROBE_MS").parse().unwrap_or(1500));
        show(&p, "начало");
        for k in var("PROBE_KEYS").split('~').filter(|k| !k.is_empty()) { p.write(k.replace("ESC", "\x1b").replace("CR", "\r").as_bytes()); ms(700); }
        show(&p, "после ввода");
        if let Some((w, h)) = var("PROBE_SIZE").split_once(',') {
            p.resize(w.parse().unwrap(), h.parse().unwrap());
            ms(700);
            p.write(b"echo hi\r");
            ms(1000);
            show(&p, "другой размер");
        }
        println!("RAW {}", String::from_utf8_lossy(&p.term.lock().unwrap().raw).escape_debug().to_string().chars().take(3000).collect::<String>());
    }
}
