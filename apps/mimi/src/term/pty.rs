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
            let hr = CreatePseudoConsole(COORD { X: cols as i16, Y: rows as i16 }, in_r, out_w, 0, &mut hpc);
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
            if ok == 0 { ClosePseudoConsole(hpc); CloseHandle(in_w); return None; }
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
        unsafe { ResizePseudoConsole(self.hpc as _, COORD { X: cols as i16, Y: rows as i16 }); }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // закрытие может ждать программу: не держим окно
        let (h, i) = (self.hpc, self.input);
        std::thread::spawn(move || unsafe { ClosePseudoConsole(h as _); CloseHandle(i as HANDLE); });
    }
}
