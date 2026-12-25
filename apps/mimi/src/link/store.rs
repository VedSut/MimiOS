//! Привязанные телефоны. Ключи лежат в HKLM в разделе, который открывают только администраторы, и ещё раз зашифрованы DPAPI:
//! программа с обычными правами не должна суметь прикинуться телефоном и разрешить себя в Guard.

use super::crypt::{self, Key, Point};
use super::json::J;
use crate::util::*;
use windows_sys::Win32::System::Registry::*;

#[cfg(not(test))]
const ROOT: HKEY = HKLM;
#[cfg(test)]
const ROOT: HKEY = HKCU;
#[cfg(not(test))]
const REG: &str = r"SOFTWARE\MimiOS\Phone";
#[cfg(test)]
const REG: &str = r"SOFTWARE\MimiOS\PhoneTest";

/// sign — ключ, которым телефон подписывает «Разрешить» после отпечатка или PIN; None — на телефоне нет блокировки экрана
#[derive(Clone, PartialEq, Debug)]
pub struct Phone { pub id: String, pub name: String, pub key: Key, pub sign: Option<Point>, pub since: String }

fn keys() -> String { format!(r"{REG}\Keys") }

/// раздел только для администраторов и системы
fn lock() -> bool {
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::Foundation::LocalFree;
    let Some(k) = reg_open(ROOT, &keys(), true) else { return false };
    if cfg!(test) { reg_close(k); return true; }
    unsafe {
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let ok = Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW(wide("D:P(A;CI;KA;;;SY)(A;CI;KA;;;BA)").as_ptr(), 1, &mut sd, std::ptr::null_mut()) != 0
            && { let r = RegSetKeySecurity(k, DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, sd) == 0; LocalFree(sd as _); r };
        reg_close(k);
        ok
    }
}

pub fn load() -> Vec<Phone> {
    reg_multi(ROOT, &keys(), "Ids").iter().filter_map(|id| {
        let j = J::parse(std::str::from_utf8(&crypt::unprotect(&reg_bin(ROOT, &keys(), id)?)?).ok()?)?;
        Some(Phone { id: id.clone(), name: j.str("name").into(), key: crypt::unb64n(j.str("key"))?, sign: crypt::unb64n(j.str("sign")), since: j.str("since").into() })
    }).collect()
}

pub fn save(v: &[Phone]) -> bool {
    // сначала закрыть раздел от чужих глаз, потом класть в него ключи
    if !lock() { return false; }
    let was = reg_multi(ROOT, &keys(), "Ids");
    let mut ok = true;
    for p in v {
        let j = obj! { "name" => &p.name, "key" => crypt::b64(&p.key), "sign" => p.sign.map(|s| crypt::b64(&s)), "since" => &p.since };
        ok &= crypt::protect(j.to_string().as_bytes()).is_some_and(|d| reg_set_bin(ROOT, &keys(), &p.id, &d));
    }
    ok &= reg_set_multi(ROOT, &keys(), "Ids", &v.iter().map(|p| p.id.clone()).collect::<Vec<_>>());
    for id in was { if !v.iter().any(|p| p.id == id) { reg_delete_value(ROOT, &keys(), &id); } }
    // сколько телефонов, видно и без прав: это показывает Mimi Care
    reg_set_dword(ROOT, REG, "Count", v.len() as u32);
    ok
}

/// включена ли связь; по умолчанию нет
pub fn on() -> bool { reg_dword(ROOT, REG, "On") == Some(1) }
pub fn set_on(v: bool) -> bool { reg_set_dword(ROOT, REG, "On", v as u32) }
pub fn count() -> usize { reg_dword(ROOT, REG, "Count").unwrap_or(0) as usize }

/// что отправлять на телефон: «Notes» — уведомления Mimi, «Guard» — вопросы Guard
pub fn wants(what: &str) -> bool { reg_dword(ROOT, REG, what) != Some(0) }
pub fn set_wants(what: &str, v: bool) -> bool { reg_set_dword(ROOT, REG, what, v as u32) }

const RULE: &str = "MimiPhoneApp";

/// Порты для телефона: только эта программа и только своя подсеть. Выключили — правила в брандмауэре не остаётся
pub fn firewall(on: bool) {
    // отметка в реестре: у тех, кто связь не включал, netsh при каждом входе не запускается
    if !on && reg_dword(ROOT, REG, "Rule") != Some(1) { return; }
    let exe = windir().join(r"System32\netsh.exe").to_string_lossy().to_string();
    let name = format!("name={RULE}");
    run_capture(&exe, &["advfirewall", "firewall", "delete", "rule", &name]);
    if on {
        reg_set_dword(ROOT, REG, "Rule", 1);
        let prog = format!("program={}", mimi_exe().display());
        let ports = format!("localport={}-{}", super::server::PORT, super::server::PORT + super::server::PORTS - 1);
        for (proto, port) in [("protocol=TCP", ports.as_str()), ("protocol=UDP", &format!("localport={}", super::server::PORT))] {
            run_capture(&exe, &["advfirewall", "firewall", "add", "rule", &name, "dir=in", "action=allow", proto, port, "remoteip=localsubnet", "profile=any", &prog]);
        }
    } else { reg_set_dword(ROOT, REG, "Rule", 0); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phones_are_kept() {
        reg_delete_value(ROOT, &keys(), "Ids");
        let p = |n: &str| Phone { id: crypt::b64(&crypt::random::<16>().unwrap()), name: n.into(), key: crypt::random().unwrap(), sign: (n == "А").then(|| crypt::Pair::new().unwrap().open), since: "25.12.2026".into() };
        let v = [p("А"), p("Б")];
        assert!(!on() && load().is_empty());
        assert!(save(&v));
        assert_eq!(load(), v);
        assert_eq!(count(), 2);
        // в реестре ключ не лежит открыто
        let raw = reg_bin(ROOT, &keys(), &v[0].id).unwrap();
        assert!(!raw.windows(32).any(|w| w == v[0].key) && !String::from_utf8_lossy(&raw).contains(&crypt::b64(&v[0].key)));
        assert!(save(&v[1..]));
        assert_eq!(load(), v[1..]);
        assert!(reg_bin(ROOT, &keys(), &v[0].id).is_none());
        unsafe { RegDeleteTreeW(ROOT, wide(REG).as_ptr()); }
    }
}
