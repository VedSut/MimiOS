//! Сколько передаёт по сети каждая программа. Windows сообщает о каждой отправке и приёме (ETW),
//! общих счётчиков по программам у неё нет. Нужны права администратора.

use super::fps::{enable, props};
use crate::util::wide;
use std::collections::HashMap;
use std::sync::Mutex;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Diagnostics::Etw::*;

const KERNEL_NETWORK: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
const NAME: &str = "MimiNet";
/// отправка и приём: TCP, UDP, оба и для IPv6
const IDS: [u16; 8] = [10, 11, 26, 27, 42, 43, 58, 59];

static BYTES: Mutex<Option<HashMap<u32, u64>>> = Mutex::new(None);

/// (процесс, байты) из события; разговор программ внутри компьютера сетью не считается
fn parse(id: u16, d: &[u8]) -> Option<(u32, u32)> {
    let n = |at: usize| Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?));
    let (pid, size) = (n(0)?, n(4)?);
    let local = match id {
        10 | 11 | 42 | 43 => *d.get(8)? == 127,
        26 | 27 | 58 | 59 => { let a = d.get(8..24)?; a[..15].iter().all(|b| *b == 0) && a[15] == 1 }
        _ => return None,
    };
    (!local).then_some((pid, size))
}

unsafe extern "system" fn on_event(r: *mut EVENT_RECORD) {
    let r = &*r;
    if r.UserData.is_null() { return; }
    let d = std::slice::from_raw_parts(r.UserData as *const u8, r.UserDataLength as usize);
    if let (Some((pid, n)), Ok(mut b)) = (parse(r.EventHeader.EventDescriptor.Id, d), BYTES.lock()) {
        if let Some(b) = b.as_mut() { *b.entry(pid).or_default() += n as u64; }
    }
}

fn control(what: EVENT_TRACE_CONTROL) { unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, wide(NAME).as_ptr(), &mut props().p, what); } }

/// убрать счёт, оставшийся от прошлого запуска: оборванный, он идёт до перезагрузки
pub fn clean() { control(EVENT_TRACE_CONTROL_STOP); }

/// начать считать; false — нет прав
pub fn start() -> bool {
    if BYTES.lock().is_ok_and(|b| b.is_some()) { return true; }
    clean();
    unsafe {
        let mut s = CONTROLTRACE_HANDLE { Value: 0 };
        if StartTraceW(&mut s, wide(NAME).as_ptr(), &mut props().p) != 0 { return false; }
        if !enable(s, &KERNEL_NETWORK, 0, &IDS) { control(EVENT_TRACE_CONTROL_STOP); return false; }
    }
    if let Ok(mut b) = BYTES.lock() { *b = Some(HashMap::new()); }
    std::thread::spawn(|| unsafe {
        let mut name = wide(NAME);
        let mut l: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
        l.LoggerName = name.as_mut_ptr();
        l.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        l.Anonymous2.EventRecordCallback = Some(on_event);
        let h = OpenTraceW(&mut l);
        if h.Value != u64::MAX {
            ProcessTrace(&h, 1, std::ptr::null(), std::ptr::null());
            CloseTrace(h);
        }
    });
    true
}

pub fn stop() {
    if BYTES.lock().is_ok_and(|mut b| b.take().is_some()) { control(EVENT_TRACE_CONTROL_STOP); }
}

/// байты по процессам с прошлого вызова (последние доли секунды придут в следующий); None — счёт не идёт
pub fn take() -> Option<HashMap<u32, u64>> {
    if BYTES.lock().ok()?.is_none() { return None; }
    control(EVENT_TRACE_CONTROL_FLUSH);
    BYTES.lock().ok()?.as_mut().map(std::mem::take)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_events() {
        let ev = |addr: &[u8]| [&7u32.to_le_bytes()[..], &1500u32.to_le_bytes(), addr].concat();
        assert_eq!(parse(11, &ev(&[142, 250, 1, 1])), Some((7, 1500)));
        assert_eq!(parse(11, &ev(&[127, 0, 0, 1])), None);
        let mut a = [0u8; 16];
        a[15] = 1;
        assert_eq!(parse(27, &ev(&a)), None);
        a[0] = 0x20;
        assert_eq!(parse(59, &ev(&a)), Some((7, 1500)));
        assert_eq!(parse(12, &ev(&[1, 1, 1, 1])), None);
        assert_eq!(parse(26, &ev(&[1, 1, 1, 1])), None);
    }

    /// настоящий обмен с роутером или интернетом; нужны права администратора
    #[test]
    #[ignore]
    fn real_traffic() {
        assert!(start(), "нет прав администратора");
        std::thread::sleep(std::time::Duration::from_millis(300));
        use std::io::{Read, Write};
        let mut c = std::net::TcpStream::connect("1.1.1.1:80").unwrap();
        c.write_all(b"GET / HTTP/1.0\r\nHost: 1.1.1.1\r\n\r\n").unwrap();
        let mut got = Vec::new();
        let _ = c.read_to_end(&mut got);
        // события приходят чуть позже, чем их просят
        let (mut me, mut b) = (0, HashMap::new());
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(700));
            b = take().unwrap();
            me += b.get(&std::process::id()).copied().unwrap_or(0);
        }
        stop();
        println!("получено {} байт, насчитано {me}; всего {b:?}", got.len());
        assert!(me as usize >= got.len() && me as usize <= got.len() + 2000);
    }
}
