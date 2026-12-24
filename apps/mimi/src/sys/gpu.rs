//! Видеокарта: загрузка, температура, частота, память, питание. У NVIDIA — из её драйвера (NVML),
//! у остальных — счётчики Windows, там есть только загрузка и память.

use std::cell::RefCell;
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

fn sum(c: isize) -> Option<f64> {
    if c == 0 { return None; }
    unsafe {
        let (mut size, mut n) = (0u32, 0u32);
        PdhGetFormattedCounterArrayW(c as _, PDH_FMT_DOUBLE, &mut size, &mut n, std::ptr::null_mut());
        if size == 0 { return None; }
        let mut b = vec![0u64; size as usize / 8 + 1];
        if PdhGetFormattedCounterArrayW(c as _, PDH_FMT_DOUBLE, &mut size, &mut n, b.as_mut_ptr() as _) != 0 { return None; }
        let items = std::slice::from_raw_parts(b.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, n as usize);
        Some(items.iter().filter(|i| i.FmtValue.CStatus == 0).map(|i| i.FmtValue.Anonymous.doubleValue).sum())
    }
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
    #[ignore = "смотрит на настоящую видеокарту"]
    fn real_card() { let g = super::sample(); println!("{g:?}"); assert!(g.load.is_some()); }
}
