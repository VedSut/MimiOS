//! Видеокарта: загрузка, температура, частота, память, питание. У NVIDIA — из её драйвера (NVML),
//! у остальных — счётчики Windows, там есть только загрузка и память.

use std::cell::RefCell;
use std::collections::HashMap;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Performance::*;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Gpu { pub load: Option<f32>, pub temp: Option<u32>, pub mhz: Option<u32>, pub watts: Option<f32>, pub used: Option<u64>, pub total: Option<u64>,
    /// почему карта держит частоту ниже (биты NVML): 0x08, 0x20, 0x40 — защита от перегрева
    pub limits: Option<u64> }

type Dev = *mut core::ffi::c_void;
#[repr(C)] struct Util { gpu: u32, mem: u32 }
#[repr(C)] struct Mem { total: u64, free: u64, used: u64 }

struct Nvml {
    dev: Dev,
    util: unsafe extern "C" fn(Dev, *mut Util) -> i32,
    temp: unsafe extern "C" fn(Dev, u32, *mut u32) -> i32,
    clock: unsafe extern "C" fn(Dev, u32, *mut u32) -> i32,
    power: unsafe extern "C" fn(Dev, *mut u32) -> i32,
    mem: unsafe extern "C" fn(Dev, *mut Mem) -> i32,
    limits: Option<unsafe extern "C" fn(Dev, *mut u64) -> i32>,
}

struct Pdh { q: isize, load: isize, mem: isize }

enum Src { Nv(Nvml), Pdh(Pdh), None }

thread_local! { static SRC: RefCell<Option<Src>> = const { RefCell::new(None) }; }

fn nvml() -> Option<Nvml> {
    unsafe {
        let m = LoadLibraryExW(crate::util::wide("nvml.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if m.is_null() { return None; }
        macro_rules! f { ($n:literal) => { std::mem::transmute(GetProcAddress(m, concat!($n, "\0").as_ptr())?) } }
        let init: unsafe extern "C" fn() -> i32 = f!("nvmlInit_v2");
        let get: unsafe extern "C" fn(u32, *mut Dev) -> i32 = f!("nvmlDeviceGetHandleByIndex_v2");
        if init() != 0 { return None; }
        let mut dev: Dev = std::ptr::null_mut();
        if get(0, &mut dev) != 0 || dev.is_null() { return None; }
        Some(Nvml { dev, util: f!("nvmlDeviceGetUtilizationRates"), temp: f!("nvmlDeviceGetTemperature"), clock: f!("nvmlDeviceGetClockInfo"), power: f!("nvmlDeviceGetPowerUsage"), mem: f!("nvmlDeviceGetMemoryInfo"),
            limits: GetProcAddress(m, b"nvmlDeviceGetCurrentClocksThrottleReasons\0".as_ptr()).map(|p| std::mem::transmute(p)) })
    }
}

fn pdh() -> Option<Pdh> {
    unsafe {
        let mut q: isize = 0;
        if PdhOpenQueryW(std::ptr::null(), 0, &mut q as *mut _ as _) != 0 { return None; }
        let add = |path: &str| { let mut c: isize = 0; if PdhAddEnglishCounterW(q as _, crate::util::wide(path).as_ptr(), 0, &mut c as *mut _ as _) == 0 { c } else { 0 } };
        let (load, mem) = (add(r"\GPU Engine(*engtype_3D)\Utilization Percentage"), add(r"\GPU Adapter Memory(*)\Dedicated Usage"));
        if load == 0 && mem == 0 { PdhCloseQuery(q as _); return None; }
        PdhCollectQueryData(q as _);
        Some(Pdh { q, load, mem })
    }
}

fn sum(c: isize) -> Option<f64> { each(c, |_, v| v).map(|v| v.iter().sum()) }

/// все строки счётчика: f получает имя строки и значение
fn each<T>(c: isize, f: impl Fn(&str, f64) -> T) -> Option<Vec<T>> {
    if c == 0 { return None; }
    unsafe {
        let (mut size, mut n) = (0u32, 0u32);
        PdhGetFormattedCounterArrayW(c as _, PDH_FMT_DOUBLE, &mut size, &mut n, std::ptr::null_mut());
        if size == 0 { return None; }
        let mut b = vec![0u64; size as usize / 8 + 1];
        if PdhGetFormattedCounterArrayW(c as _, PDH_FMT_DOUBLE, &mut size, &mut n, b.as_mut_ptr() as _) != 0 { return None; }
        let items = std::slice::from_raw_parts(b.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, n as usize);
        Some(items.iter().filter(|i| i.FmtValue.CStatus == 0).map(|i| f(&windows::core::PCWSTR(i.szName).to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue)).collect())
    }
}

thread_local! { static ENGINES: RefCell<Option<Engines>> = const { RefCell::new(None) }; }

/// luid — карта, о которой говорит sample(): на ноутбуке их две, и чужую нагрузку подмешивать нельзя
struct Engines { q: isize, c: isize, luid: Option<String> }

fn nvidia_luid() -> Option<String> {
    use windows::Win32::Graphics::Dxgi::*;
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        (0..).map_while(|i| f.EnumAdapters1(i).ok()).filter_map(|a| a.GetDesc1().ok()).find(|d| d.VendorId == 0x10DE)
            .map(|d| format!("luid_0x{:08x}_0x{:08x}", d.AdapterLuid.HighPart, d.AdapterLuid.LowPart))
    }
}

/// загрузка видеокарты по процессам: у каждого берётся самый занятый узел карты, как в диспетчере Windows.
/// Звать после sample() и из того же потока
pub fn by_pid() -> HashMap<u32, f32> {
    ENGINES.with(|e| {
        let mut e = e.borrow_mut();
        let e = e.get_or_insert_with(|| unsafe {
            let (mut q, mut c): (isize, isize) = (0, 0);
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q as *mut _ as _) == 0 { PdhAddEnglishCounterW(q as _, crate::util::wide(r"\GPU Engine(*)\Utilization Percentage").as_ptr(), 0, &mut c as *mut _ as _); }
            let nv = SRC.with(|s| matches!(&*s.borrow(), Some(Src::Nv(_))));
            Engines { q, c, luid: if nv { nvidia_luid() } else { None } }
        });
        if e.c == 0 { return HashMap::new(); }
        unsafe { PdhCollectQueryData(e.q as _); }
        busiest(each(e.c, |n, v| (n.to_lowercase(), v)).unwrap_or_default(), e.luid.as_deref())
    })
}

/// «pid_1234_luid_0x00000000_0x0000d1b2_phys_0_eng_0_engtype_3d» → процесс и его самый занятый узел.
/// Считаются те же узлы, что и в общей загрузке, иначе программы дали бы больше самой карты
fn busiest(rows: Vec<(String, f64)>, luid: Option<&str>) -> HashMap<u32, f32> {
    let mut out: HashMap<u32, f32> = HashMap::new();
    for (n, v) in rows {
        // NVIDIA не считает кодировщик и декодер видео, счётчик Windows — всё, кроме 3D
        if !luid.map_or(n.contains("engtype_3d"), |l| n.contains(l) && !n.contains("engtype_video")) { continue; }
        let Some(pid) = n.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|p| p.parse().ok()) else { continue };
        let e = out.entry(pid).or_default();
        *e = e.max(v.clamp(0.0, 100.0) as f32);
    }
    out
}

pub fn sample() -> Gpu {
    SRC.with(|s| {
        let mut s = s.borrow_mut();
        match s.get_or_insert_with(|| nvml().map(Src::Nv).or_else(|| pdh().map(Src::Pdh)).unwrap_or(Src::None)) {
            Src::Nv(n) => unsafe {
                let mut g = Gpu::default();
                let mut u = Util { gpu: 0, mem: 0 };
                if (n.util)(n.dev, &mut u) == 0 { g.load = Some(u.gpu as f32); }
                let mut v = 0u32;
                if (n.temp)(n.dev, 0, &mut v) == 0 { g.temp = Some(v); }
                if (n.clock)(n.dev, 0, &mut v) == 0 { g.mhz = Some(v); }
                if (n.power)(n.dev, &mut v) == 0 { g.watts = Some(v as f32 / 1000.0); }
                let mut m = Mem { total: 0, free: 0, used: 0 };
                if (n.mem)(n.dev, &mut m) == 0 { g.used = Some(m.used); g.total = Some(m.total); }
                if let Some(f) = n.limits { let mut v = 0u64; if f(n.dev, &mut v) == 0 { g.limits = Some(v); } }
                g
            },
            Src::Pdh(p) => {
                unsafe { PdhCollectQueryData(p.q as _); }
                Gpu { load: sum(p.load).map(|v| v.min(100.0) as f32), used: sum(p.mem).map(|v| v as u64), ..Default::default() }
            }
            Src::None => Gpu::default(),
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn picks_busiest_engine_of_the_right_card() {
        let n = |pid: u32, card: &str, eng: u32| format!("pid_{pid}_luid_0x00000000_0x{card}_phys_0_eng_{eng}_engtype_3d");
        let rows = vec![(n(7, "0000aaaa", 0), 40.0), (n(7, "0000aaaa", 1), 12.0), (n(7, "0000bbbb", 0), 90.0), (n(9, "0000bbbb", 0), 5.0), (n(9, "0000bbbb", 8).replace("_3d", "_videoencode"), 70.0), (n(9, "0000bbbb", 3).replace("_3d", "_copy"), 30.0), ("_total".into(), 99.0)];
        assert_eq!(super::busiest(rows.clone(), Some("luid_0x00000000_0x0000aaaa")), [(7, 40.0)].into());
        assert_eq!(super::busiest(rows, None), [(7, 90.0), (9, 5.0)].into());
    }

    #[test]
    #[ignore = "смотрит на настоящую видеокарту"]
    fn real_programs() {
        super::sample();
        super::by_pid();
        std::thread::sleep(std::time::Duration::from_secs(1));
        let t = std::time::Instant::now();
        let m = super::by_pid();
        println!("карта {:?}, {:?} за {:?}", super::sample().load, m.iter().filter(|e| *e.1 > 0.1).collect::<Vec<_>>(), t.elapsed());
        assert!(!m.is_empty());
    }

    #[test]
    #[ignore = "смотрит на настоящую видеокарту"]
    fn real_card() { let g = super::sample(); println!("{g:?}"); assert!(g.load.is_some()); }
}
