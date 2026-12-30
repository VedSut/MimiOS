//! WMI: спросить Windows и вызвать действие без PowerShell.

use crate::util::wide;
use windows::core::{BSTR, PCWSTR, VARIANT};
use windows::Win32::System::Com::*;
use windows::Win32::System::Wmi::*;

pub type Res<T> = windows::core::Result<T>;

pub struct Wmi(IWbemServices);
impl Wmi {
    pub fn open(space: &str) -> Res<Wmi> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let l: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let s = l.ConnectServer(&BSTR::from(space), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
            // 10 — вход Windows, 0 — без отдельной проверки прав
            CoSetProxyBlanket(&s, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            Ok(Wmi(s))
        }
    }
    pub fn rows(&self, q: &str) -> Res<Vec<IWbemClassObject>> {
        unsafe {
            let e = self.0.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
            CoSetProxyBlanket(&e, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            let mut v = Vec::new();
            loop {
                let (mut o, mut n) = ([None], 0u32);
                e.Next(30_000, &mut o, &mut n).ok()?;
                match o[0].take() { Some(x) if n == 1 && v.len() < 500 => v.push(x), _ => return Ok(v) }
            }
        }
    }
    /// вызвать действие класса; ответ — его код (0 — получилось)
    pub fn call(&self, class: &str, method: &str, args: &[(&str, VARIANT)]) -> Res<u32> {
        let out = self.call_on(class, class, method, args)?.ok_or_else(fail)?;
        Ok(num(&out, "ReturnValue").unwrap_or(u32::MAX))
    }
    /// то же для одного предмета класса: path — его __PATH. Действие без ответа возвращает None
    pub fn call_on(&self, path: &str, class: &str, method: &str, args: &[(&str, VARIANT)]) -> Res<Option<IWbemClassObject>> {
        unsafe {
            let mut c = None;
            self.0.GetObject(&BSTR::from(class), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, Some(&mut c), None)?;
            let c: IWbemClassObject = c.ok_or_else(fail)?;
            let mut inp = None;
            c.GetMethod(PCWSTR(wide(method).as_ptr()), 0, &mut inp, std::ptr::null_mut())?;
            let inst = match inp { Some(i) => { let i = i.SpawnInstance(0)?; for (n, v) in args { i.Put(PCWSTR(wide(n).as_ptr()), 0, v, 0)?; } Some(i) } None => None };
            let mut out = None;
            self.0.ExecMethod(&BSTR::from(path), &BSTR::from(method), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, inst.as_ref(), Some(&mut out), None)?;
            Ok(out)
        }
    }
}
fn fail() -> windows::core::Error { windows::Win32::Foundation::E_FAIL.into() }
pub fn get(o: &IWbemClassObject, n: &str) -> Option<VARIANT> { let mut v = VARIANT::default(); unsafe { o.Get(PCWSTR(wide(n).as_ptr()), 0, &mut v, None, None).ok()?; } Some(v) }
pub fn num(o: &IWbemClassObject, n: &str) -> Option<u32> { get(o, n).and_then(|v| i32::try_from(&v).ok()).map(|v| v as u32) }
pub fn text(o: &IWbemClassObject, n: &str) -> Option<String> { get(o, n).and_then(|v| BSTR::try_from(&v).ok()).map(|s| s.to_string()) }
