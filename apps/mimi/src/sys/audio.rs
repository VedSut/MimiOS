//! Громкость и устройства вывода звука (Core Audio).

use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

const PKEY_FRIENDLY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

pub(super) fn enumerator() -> Option<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() }
}

fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let dev = enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

/// (громкость 0..1, выключен ли звук); None — нет устройства вывода
pub fn get() -> Option<(f32, bool)> {
    unsafe {
        let ep = endpoint()?;
        let v = ep.GetMasterVolumeLevelScalar().ok()?;
        let m = ep.GetMute().ok()?.as_bool();
        Some((v, m))
    }
}

thread_local! { static KEPT: std::cell::RefCell<Option<(IAudioEndpointVolume, f64)>> = const { std::cell::RefCell::new(None) }; }

/// то же для частых опросов: интерфейс живёт 10 секунд, а не создаётся каждый раз (это треть цены опроса дока)
pub fn poll() -> Option<(f32, bool)> {
    let now = crate::host::now();
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if k.as_ref().is_none_or(|x| now - x.1 > 10.0) { *k = endpoint().map(|e| (e, now)); }
        let v = k.as_ref().and_then(|x| unsafe { Some((x.0.GetMasterVolumeLevelScalar().ok()?, x.0.GetMute().ok()?.as_bool())) });
        // устройство вытащили: в следующий раз спросить заново
        if v.is_none() { *k = None; }
        v
    })
}

pub fn set(v: f32) {
    unsafe {
        if let Some(ep) = endpoint() {
            let _ = ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
            if v > 0.0 { let _ = ep.SetMute(false, std::ptr::null()); }
        }
    }
}

pub fn set_mute(m: bool) {
    unsafe {
        if let Some(ep) = endpoint() { let _ = ep.SetMute(m, std::ptr::null()); }
    }
}

#[derive(Clone, Debug)]
pub struct Device { pub id: String, pub name: String, pub default: bool }

pub fn devices() -> Vec<Device> {
    let mut out = Vec::new();
    unsafe {
        let Some(en) = enumerator() else { return out };
        let def = en.GetDefaultAudioEndpoint(eRender, eConsole).ok().and_then(|d| d.GetId().ok()).map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default();
        let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return out };
        let n = col.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(d) = col.Item(i) else { continue };
            let id = d.GetId().ok().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default();
            let name = d.OpenPropertyStore(STGM_READ).ok().and_then(|ps| ps.GetValue(&PKEY_FRIENDLY).ok()).map(|v| v.to_string()).unwrap_or_else(|| "Устройство".into());
            out.push(Device { default: id == def, id, name });
        }
    }
    out
}

/// сделать устройство основным (недокументированный IPolicyConfig, как в панели «Звук»)
pub fn set_default(id: &str) -> bool {
    const CLSID_POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_POLICY: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    unsafe {
        let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
        let r = CoCreateInstance::<Option<&windows::core::IUnknown>, windows::core::IUnknown>(&CLSID_POLICY, None, CLSCTX_ALL);
        let Ok(unk) = r else { return false };
        if unk.query(&IID_POLICY, &mut p).is_err() || p.is_null() { return false; }
        // vtable: IUnknown(3) + 10 методов, SetDefaultEndpoint — 14-й элемент (индекс 13)
        let vt = *(p as *const *const usize);
        let f: extern "system" fn(*mut core::ffi::c_void, PCWSTR, u32) -> windows::core::HRESULT = std::mem::transmute(*vt.add(13));
        let w = crate::util::wide(id);
        let mut ok = true;
        for role in [0u32, 1, 2] { ok &= f(p, PCWSTR(w.as_ptr()), role).is_ok(); }
        let rel: extern "system" fn(*mut core::ffi::c_void) -> u32 = std::mem::transmute(*vt.add(2));
        rel(p);
        ok
    }
}

thread_local! { static METER: std::cell::RefCell<Option<(IAudioMeterInformation, f64)>> = const { std::cell::RefCell::new(None) }; }

/// пиковый уровень того, что сейчас играет (0..1); интерфейс обновляется раз в 10 с — вдруг сменили устройство
pub fn peak() -> f32 {
    let now = crate::host::now();
    METER.with(|m| {
        let mut m = m.borrow_mut();
        if m.as_ref().map(|x| now - x.1 > 10.0).unwrap_or(true) {
            *m = unsafe {
                enumerator().and_then(|e| e.GetDefaultAudioEndpoint(eRender, eConsole).ok())
                    .and_then(|d| d.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok())
            }.map(|i| (i, now));
        }
        m.as_ref().and_then(|x| unsafe { x.0.GetPeakValue().ok() }).unwrap_or(0.0)
    })
}
