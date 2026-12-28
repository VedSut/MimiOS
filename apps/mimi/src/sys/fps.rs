//! Сколько кадров в секунду показывает игра. Windows сама сообщает о каждом показанном кадре (ETW),
//! в игру ничего не внедряется. Нужны права администратора: у оболочки они есть.

use crate::util::wide;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
const D3D9: GUID = GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9);
const DXGKRNL: GUID = GUID::from_u128(0x802ec45a_1e99_4b83_9920_87c98277ba9d);
const NAME: &str = "MimiFps";
/// сколько секунд кадров помнить
const KEEP: f64 = 10.0;

#[derive(Default)]
struct Proc { api: VecDeque<f64>, kernel: VecDeque<f64> }

static FRAMES: Mutex<Option<HashMap<u32, Proc>>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
static SESSION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Stat { pub fps: f32, pub low: f32, pub ms: f32 }

fn freq() -> f64 { let mut f = 0i64; unsafe { QueryPerformanceFrequency(&mut f); } f.max(1) as f64 }
fn clock() -> f64 { let mut t = 0i64; unsafe { QueryPerformanceCounter(&mut t); } t as f64 / freq() }

#[repr(C)]
pub(super) struct Props { pub(super) p: EVENT_TRACE_PROPERTIES, name: [u16; 64] }

pub(super) fn props() -> Box<Props> {
    let mut b: Box<Props> = Box::new(unsafe { std::mem::zeroed() });
    b.p.Wnode.BufferSize = std::mem::size_of::<Props>() as u32;
    b.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    b.p.Wnode.ClientContext = 1; // время — счётчик QPC
    b.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    b.p.BufferSize = 64;
    b.p.MinimumBuffers = 4;
    b.p.MaximumBuffers = 32;
    b.p.FlushTimer = 1;
    b.p.LoggerNameOffset = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    b
}

unsafe extern "system" fn on_event(r: *mut EVENT_RECORD) {
    let r = &*r;
    let h = &r.EventHeader;
    let g = h.ProviderId.data1;
    let kernel = g == DXGKRNL.data1;
    // пробный показ (DXGI_PRESENT_TEST) кадром не считается
    if !kernel && r.UserDataLength >= 12 && !r.UserData.is_null() {
        let flags = std::ptr::read_unaligned((r.UserData as *const u8).add(8) as *const u32);
        if g == DXGI.data1 && flags & 1 != 0 { return; }
    }
    let t = h.TimeStamp as f64 / freq();
    if let Ok(mut f) = FRAMES.lock() {
        let p = f.get_or_insert_with(HashMap::new).entry(h.ProcessId).or_default();
        let q = if kernel { &mut p.kernel } else { &mut p.api };
        q.push_back(t);
        while q.front().is_some_and(|a| t - a > KEEP) { q.pop_front(); }
    }
}

pub(super) fn enable(s: CONTROLTRACE_HANDLE, g: &GUID, key: u64, ids: &[u16]) -> bool {
    // пропускать только нужные события, остальных у видеоядра тысячи в секунду
    let mut f = vec![1u8, 0];
    f.extend((ids.len() as u16).to_le_bytes());
    for i in ids { f.extend(i.to_le_bytes()); }
    let mut d = EVENT_FILTER_DESCRIPTOR { Ptr: f.as_ptr() as u64, Size: f.len() as u32, Type: EVENT_FILTER_TYPE_EVENT_ID };
    let mut p: ENABLE_TRACE_PARAMETERS = unsafe { std::mem::zeroed() };
    p.Version = 2;
    p.EnableFilterDesc = &mut d;
    p.FilterDescCount = 1;
    unsafe { EnableTraceEx2(s, g, EVENT_CONTROL_CODE_ENABLE_PROVIDER, 5, key, 0, 0, &p) == 0 }
}

/// начать считать кадры; false — нет прав
pub fn start() -> bool {
    if RUNNING.swap(true, Ordering::SeqCst) { return true; }
    let name = wide(NAME);
    let ok = unsafe {
        // остаток прошлого запуска
        ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, name.as_ptr(), &mut props().p, EVENT_TRACE_CONTROL_STOP);
        let mut s = CONTROLTRACE_HANDLE { Value: 0 };
        let mut p = props();
        if StartTraceW(&mut s, name.as_ptr(), &mut p.p) != 0 { false } else {
            SESSION.store(s.Value, Ordering::SeqCst);
            enable(s, &DXGI, 0, &[42]);
            enable(s, &D3D9, 0, &[1]);
            enable(s, &DXGKRNL, 0x800_0000, &[184]);
            true
        }
    };
    if !ok { RUNNING.store(false, Ordering::SeqCst); return false; }
    std::thread::spawn(|| unsafe {
        let mut name = wide(NAME);
        let mut l: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
        l.LoggerName = name.as_mut_ptr();
        l.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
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
    if !RUNNING.swap(false, Ordering::SeqCst) { return; }
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, wide(NAME).as_ptr(), &mut props().p, EVENT_TRACE_CONTROL_STOP); }
    if let Ok(mut f) = FRAMES.lock() { *f = None; }
}

/// попросить Windows отдать накопленное, чтобы число было свежим
pub fn flush() {
    if !RUNNING.load(Ordering::Relaxed) { return; }
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: SESSION.load(Ordering::Relaxed) }, std::ptr::null(), &mut props().p, EVENT_TRACE_CONTROL_FLUSH); }
}

fn measure(q: &VecDeque<f64>, now: f64) -> Option<Stat> {
    let last = *q.back()?;
    if now - last > 2.5 { return None; }
    let sec: Vec<f64> = q.iter().copied().filter(|t| last - t <= 1.0).collect();
    if sec.len() < 3 { return None; }
    let span = last - sec[0];
    if span <= 0.0 { return None; }
    let fps = (sec.len() - 1) as f64 / span;
    // «1 % худших»: насколько медленны самые долгие кадры
    let mut dt: Vec<f64> = q.iter().zip(q.iter().skip(1)).map(|(a, b)| b - a).collect();
    dt.sort_by(|a, b| b.total_cmp(a));
    let n = (dt.len() / 100).max(1);
    let worst = dt[..n].iter().sum::<f64>() / n as f64;
    Some(Stat { fps: fps as f32, low: (1.0 / worst.max(1e-6)) as f32, ms: (1000.0 / fps) as f32 })
}

/// кадры программы; None — она ничего не рисует через видеокарту
pub fn of(pid: u32) -> Option<Stat> {
    let now = clock();
    let mut f = FRAMES.lock().ok()?;
    let m = f.as_mut()?;
    m.retain(|_, p| [&p.api, &p.kernel].iter().any(|q| q.back().is_some_and(|t| now - t < KEEP)));
    let p = m.get(&pid)?;
    measure(&p.api, now).or_else(|| measure(&p.kernel, now))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_frames() {
        // ровные 100 кадров в секунду и один провал на 50 мс
        let mut q: VecDeque<f64> = (0..=500).map(|i| i as f64 / 100.0).collect();
        let s = measure(&q, 5.1).unwrap();
        assert!((s.fps - 100.0).abs() < 0.5 && (s.low - 100.0).abs() < 0.5 && (s.ms - 10.0).abs() < 0.1, "{s:?}");
        for t in q.iter_mut().skip(300) { *t += 0.04; }
        let s = measure(&q, 5.2).unwrap();
        assert!((s.fps - 100.0).abs() < 0.5 && s.low < 60.0, "{s:?}");
        // игра закрыта или стоит на паузе
        assert!(measure(&q, 9.0).is_none());
    }

    /// настоящее окно с видеокартой; нужны права администратора
    #[test]
    #[ignore]
    fn real_window() {
        use windows::core::w;
        use windows::Win32::Foundation::*;
        use windows::Win32::Graphics::Direct3D::*;
        use windows::Win32::Graphics::Direct3D11::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::Win32::Graphics::Dxgi::*;
        use windows::Win32::UI::WindowsAndMessaging::*;
        assert!(start(), "нет прав администратора");
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), w!("fps"), WS_POPUP, 40, 40, 160, 90, None, None, None, None).unwrap();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let mut d: DXGI_SWAP_CHAIN_DESC = std::mem::zeroed();
            d.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
            d.SampleDesc.Count = 1;
            d.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
            d.BufferCount = 2;
            d.OutputWindow = hwnd;
            d.Windowed = BOOL(1);
            d.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
            let mut sc = None;
            D3D11CreateDeviceAndSwapChain(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0), None, D3D11_SDK_VERSION, Some(&d), Some(&mut sc), None, None, None).unwrap();
            let sc = sc.unwrap();
            let (t, mut n) = (std::time::Instant::now(), 0);
            while t.elapsed().as_secs_f64() < 4.0 {
                let _ = sc.Present(0, DXGI_PRESENT(0));
                n += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let real = n as f64 / t.elapsed().as_secs_f64();
            flush();
            std::thread::sleep(std::time::Duration::from_millis(200));
            let s = of(std::process::id());
            println!("показано {real:.1} в секунду, насчитано {s:?}");
            stop();
            assert!((s.expect("кадры не пришли").fps as f64 - real).abs() < real * 0.1);
        }
    }
}
