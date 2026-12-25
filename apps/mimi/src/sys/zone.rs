//! Часовой пояс по месту. Место определяет по адресу в интернете wttr.in, тот же сервис, что и у виджета погоды.

use crate::settings::sysopts::{current_zone, set_zone};
use crate::util::{flag, from_wide, log, wide};
use windows_sys::Win32::{Globalization::ucal_getWindowsTimeZoneID, NetworkManagement::IpHelper::*};

pub const FLAG: &str = "AutoZone";

/// Europe/Kyiv → FLE Standard Time. None — такого пояса Windows не знает, или вместо него пришёл текст ошибки
fn windows_id(iana: &str) -> Option<String> {
    let iana = match iana.trim() {
        // новое имя появилось позже, чем справочник этой Windows
        "Europe/Kyiv" => "Europe/Kiev",
        // Казахстан с 2024 года живёт по UTC+5, справочник помнит UTC+6
        "Asia/Almaty" | "Asia/Qostanay" => return Some("Qyzylorda Standard Time".into()),
        s => s,
    };
    let (mut out, mut st) = ([0u16; 128], 0);
    let n = unsafe { ucal_getWindowsTimeZoneID(wide(iana).as_ptr(), -1, out.as_mut_ptr(), out.len() as i32, &mut st) };
    (st <= 0 && n > 0).then(|| from_wide(&out))
}

/// интернет идёт через VPN: место было бы чужим
fn through_vpn() -> bool {
    unsafe {
        let mut row: MIB_IF_ROW2 = std::mem::zeroed();
        // 53 — виртуальный адаптер (WireGuard, Wintun), 131 — туннель
        GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &mut row.InterfaceIndex) == 0 && GetIfEntry2(&mut row) == 0 && matches!(row.Type, 53 | 131)
    }
}

/// узнать пояс и поставить его. Ошибка — словами для человека
pub fn apply() -> Result<(), String> {
    if through_vpn() { return Err("Включён VPN: место определится неверно.".into()); }
    let id = crate::sys::http::get_text("https://wttr.in/?format=%Z", None).ok().and_then(|s| windows_id(&s)).ok_or("Не получилось узнать место. Проверьте интернет.")?;
    // пока шёл ответ, человек мог выбрать пояс сам
    if !flag(FLAG, true) { return Ok(()); }
    let was = current_zone();
    if was == id { return Ok(()); }
    let ok = set_zone(&id);
    log(&format!("zone: {was} -> {id}: {ok}"));
    ok.then_some(()).ok_or_else(|| "Не получилось сменить пояс.".into())
}

/// один раз за вход; пока нет интернета — повторять
pub fn start() {
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(20));
        if !flag(FLAG, true) || apply().is_ok() { return; }
        std::thread::sleep(std::time::Duration::from_secs(100));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// настоящий ответ сервера; пояс меняет, только если он чужой
    #[test]
    #[ignore = "ходит в интернет и ставит часовой пояс этого компьютера"]
    fn live() { println!("{} vpn {} -> {:?} -> {}", current_zone(), through_vpn(), apply(), current_zone()); }

    #[test]
    fn names() {
        for (a, b) in [("Europe/Kyiv\n", "FLE Standard Time"), ("Europe/Moscow", "Russian Standard Time"), ("Asia/Almaty", "Qyzylorda Standard Time"), ("Europe/Warsaw", "Central European Standard Time")] {
            assert_eq!(windows_id(a).as_deref(), Some(b));
        }
        for bad in ["", "location not found: upstream error", "Nonsense/X"] { assert_eq!(windows_id(bad), None, "{bad}"); }
    }
}
