//! Проверка компьютера до того, как что-то стёрто: диски, память, питание, сеть.
//! Ничего не меняет и не запрещает, только предупреждает.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::CloseHandle;

use crate::sys::{self, Disk, Driver};

const IOCTL_STORAGE_PREDICT_FAILURE: u32 = 0x002D_1100;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
/// карты, драйверы которых уже есть в образе (tools\net_ids.py)
const NET_IDS: &str = include_str!("../assets/net_ids.txt");

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level { Good, Note, Warn }

#[derive(Clone, Debug)]
pub struct Item { pub level: Level, pub title: String, pub text: String }

#[derive(Clone, Debug, Default)]
pub struct Report { pub items: Vec<Item>, /// номера дисков, которые сами сообщают о скором отказе
    pub bad: Vec<u32> }

impl Report { pub fn warns(&self) -> usize { self.items.iter().filter(|i| i.level == Level::Warn).count() } }

fn item(level: Level, title: &str, text: impl Into<String>) -> Item { Item { level, title: title.into(), text: text.into() } }

pub fn run(drivers: &[Driver]) -> Report {
    let disks: Vec<(Disk, Health)> = sys::list_disks().into_iter().filter(|d| !d.is_media).map(|d| { let h = health(d.num); (d, h) }).collect();
    let bad = disks.iter().filter(|d| d.1 == Health::Failing).map(|d| d.0.num).collect();
    let texts: Vec<String> = drivers.iter().filter(|d| d.checked && d.class.eq_ignore_ascii_case("net")).map(|d| sys::inf_text(&d.inf).to_uppercase()).collect();
    Report { items: vec![disk_item(&disks), memory_item(memory()), power_item(power()), net_item(&adapters(), &|a| in_image(a) || in_infs(a, &texts))], bad }
}

/// примерный отчёт для показа и --shot
pub fn sample() -> Report {
    Report { items: vec![
        item(Level::Good, "Диски", "Исправны, на отказ не жалуются"),
        memory_item(8 << 30),
        power_item(Power { battery: true, plugged: false, pct: Some(34) }),
        net_item(&[Adapter { wifi: true, ids: vec![] }], &|_| false),
    ], bad: vec![] }
}

// ------------------------------------------------------------------ диски

#[derive(Clone, Copy, PartialEq, Debug)]
enum Health { Good, Worn, Failing, Unknown }

fn health(n: u32) -> Health {
    let Some(h) = sys::open_dev(&format!("\\\\.\\PhysicalDrive{n}")) else { return Health::Unknown };
    let r = nvme(h).unwrap_or_else(|| predict(h));
    unsafe { CloseHandle(h) };
    r
}

/// общий для SATA и SAS вопрос «ждёшь ли ты отказа»
fn predict(h: *mut c_void) -> Health {
    let mut out = [0u8; 516];
    match sys::ioctl(h, IOCTL_STORAGE_PREDICT_FAILURE, &[], &mut out) {
        Some(_) if out[..4] != [0; 4] => Health::Failing,
        Some(_) => Health::Good,
        None => Health::Unknown,
    }
}

/// журнал здоровья NVMe
fn nvme(h: *mut c_void) -> Option<Health> {
    // STORAGE_PROPERTY_QUERY (8 байт) и сразу за ним STORAGE_PROTOCOL_SPECIFIC_DATA (40 байт)
    let mut b = vec![0u8; 8 + 40 + 512];
    let q: [u32; 12] = [50, 0, 3, 2, 2, 0, 40, 512, 0, 0, 0, 0]; // свойство устройства, NVMe, страница журнала 02
    for (i, v) in q.iter().enumerate() { b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes()); }
    let inp = b.clone();
    let got = sys::ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, &inp, &mut b)? as usize;
    let off = 8 + u32::from_le_bytes(b[24..28].try_into().ok()?) as usize;
    let len = u32::from_le_bytes(b[28..32].try_into().ok()?);
    if len < 512 || got < off + 6 { return None; }
    nvme_log(b.get(off..off + 6)?)
}

/// первые байты журнала: предупреждения, температура (2), запас, порог запаса, износ
fn nvme_log(l: &[u8]) -> Option<Health> {
    // пустой журнал: устройство притворяется NVMe, но ничего не сообщает
    if l.iter().all(|b| *b == 0) { return None; }
    // запас кончился, ошибки носителя, только чтение; перегрев (бит 1) не поломка
    Some(if l[0] & 0b1101 != 0 { Health::Failing } else if l[5] >= 100 { Health::Worn } else { Health::Good })
}

fn disk_item(d: &[(Disk, Health)]) -> Item {
    let name = |d: &Disk| format!("диск {} ({}, {})", d.num, d.model.chars().take(26).collect::<String>(), sys::size(d.size));
    if d.is_empty() { return item(Level::Warn, "Дисков не вижу", "Нужен драйвер контроллера: RAID, Intel RST или NVMe. Добавь его на прошлом шаге"); }
    if let Some((d, _)) = d.iter().find(|d| d.1 == Health::Failing) {
        return item(Level::Warn, "Диск скоро откажет", format!("Об этом сообщает сам {}. Скопируй с него важное и ставь на другой", name(d)));
    }
    if let Some((d, _)) = d.iter().find(|d| d.1 == Health::Worn) {
        return item(Level::Warn, "Диск выработал ресурс", format!("Это {}. Он ещё работает, но важные файлы держи и в другом месте", name(d)));
    }
    if d.iter().all(|d| d.1 == Health::Unknown) { return item(Level::Note, "Диски", "О своём здоровье не сообщают, это бывает и у исправных"); }
    item(Level::Good, "Диски", "Исправны, на отказ не жалуются")
}

// ------------------------------------------------------------------ память и питание

fn memory() -> u64 {
    use windows_sys::Win32::System::SystemInformation::*;
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) == 0 { 0 } else { m.ullTotalPhys }
    }
}

fn memory_item(b: u64) -> Item {
    // часть памяти забирает видеоядро, поэтому пороги чуть ниже круглых чисел
    let mb = b >> 20;
    let gb = format!("{} ГБ", ((mb as f64 / 1024.0).round() as u64).max(1));
    match mb {
        0 => item(Level::Note, "Память", "Не получилось узнать, сколько её"),
        1..=1700 => item(Level::Warn, "Памяти мало", format!("Здесь {gb}. Система встанет, но браузер и игры будут тормозить")),
        1701..=3400 => item(Level::Note, "Память", format!("{gb}. Хватит для простых дел, для игр маловато")),
        _ => item(Level::Good, "Память", format!("{gb}, этого хватит")),
    }
}

struct Power { battery: bool, plugged: bool, pct: Option<u8> }

fn power() -> Power {
    use windows_sys::Win32::System::Power::*;
    unsafe {
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        if GetSystemPowerStatus(&mut s) == 0 { return Power { battery: false, plugged: false, pct: None }; }
        // 128: батареи нет, 255: неизвестно
        Power { battery: s.BatteryFlag & 128 == 0, plugged: s.ACLineStatus == 1, pct: (s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent) }
    }
}

fn power_item(p: Power) -> Item {
    let pct = p.pct.map(|n| format!("{n} %")).unwrap_or_else(|| "неизвестно сколько".into());
    match (p.battery, p.plugged) {
        (false, _) => item(Level::Good, "Питание", "Батареи не вижу. Если это ноутбук, подключи зарядку"),
        (true, true) => item(Level::Good, "Питание", format!("Зарядка подключена, в батарее {pct}")),
        (true, false) if p.pct.unwrap_or(0) >= 60 => item(Level::Note, "Питание", format!("В батарее {pct}. С зарядкой было бы надёжнее")),
        (true, false) => item(Level::Warn, "Подключи зарядку", format!("В батарее {pct}. Если компьютер выключится посреди установки, начинать придётся заново")),
    }
}

// ------------------------------------------------------------------ сеть

struct Adapter { wifi: bool, ids: Vec<String> }

/// сетевые карты на шине PCI: и те, для которых сейчас нет драйвера
fn adapters() -> Vec<Adapter> {
    let mut v = Vec::new();
    let root = r"SYSTEM\CurrentControlSet\Enum\PCI";
    for dev in sys::reg_keys(root) {
        for inst in sys::reg_keys(&format!("{root}\\{dev}")) {
            let k = format!("{root}\\{dev}\\{inst}");
            let ids: Vec<String> = ["HardwareID", "CompatibleIDs"].iter().flat_map(|n| sys::reg_multi(&k, n)).map(|s| s.to_uppercase()).collect();
            // класс 0280 у Wi‑Fi, 0200 у проводных
            let has = |c: &str| ids.iter().any(|i| i.contains(c));
            let wifi = has("&CC_0280");
            if wifi || has("&CC_0200") { v.push(Adapter { wifi, ids }); }
        }
    }
    v
}

fn in_image(a: &Adapter) -> bool {
    a.ids.iter().filter_map(|i| i.strip_prefix("PCI\\")).any(|i| NET_IDS.lines().any(|l| l == i))
}

/// текст .inf большими буквами: совпадать должен номер целиком, а не его начало
fn in_infs(a: &Adapter, texts: &[String]) -> bool {
    a.ids.iter().filter(|i| i.contains("&DEV_")).any(|i| texts.iter().any(|t| t.match_indices(i.as_str()).any(|(p, _)| {
        !t[p + i.len()..].starts_with(|c: char| c == '&' || c.is_ascii_alphanumeric())
    })))
}

fn net_item(a: &[Adapter], ok: &dyn Fn(&Adapter) -> bool) -> Item {
    let (wifi, wire): (Vec<&Adapter>, Vec<&Adapter>) = a.iter().partition(|a| a.wifi);
    let (wifi_ok, wire_ok) = (wifi.iter().any(|a| ok(a)), wire.iter().any(|a| ok(a)));
    match (wifi.is_empty(), wifi_ok, wire_ok) {
        (_, true, true) => item(Level::Good, "Интернет", "Wi‑Fi и сеть по кабелю заработают сразу"),
        (_, true, _) => item(Level::Good, "Интернет", "Wi‑Fi заработает сразу"),
        (false, _, true) => item(Level::Warn, "Для Wi‑Fi нет драйвера", "Добавь его на прошлом шаге или подключи кабель, по нему интернет будет"),
        (false, _, false) => item(Level::Warn, "Для Wi‑Fi нет драйвера", "Скачай его на сайте ноутбука или платы и добавь на прошлом шаге, иначе не будет интернета"),
        (true, _, true) => item(Level::Good, "Интернет", "Сеть по кабелю заработает сразу"),
        (true, _, false) if !wire.is_empty() => item(Level::Warn, "Для сетевой карты нет драйвера", "Скачай его на сайте платы и добавь на прошлом шаге, иначе не будет интернета"),
        _ => item(Level::Note, "Интернет", "Встроенных сетевых карт не вижу. Про USB-адаптеры заранее сказать не могу"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(ids: &[&str], wifi: bool) -> Adapter { Adapter { wifi, ids: ids.iter().map(|s| s.to_string()).collect() } }

    #[test]
    fn network_drivers() {
        // Intel E1000 из VirtualBox есть в образе
        let e = card(&[r"PCI\VEN_8086&DEV_100E&SUBSYS_001E8086&REV_02", r"PCI\VEN_8086&DEV_100E"], false);
        assert!(in_image(&e));
        let w = card(&[r"PCI\VEN_FFFF&DEV_1234&SUBSYS_00011028", r"PCI\VEN_FFFF&DEV_1234"], true);
        assert!(!in_image(&w));
        // .inf только для другой сборки той же карты не подходит
        assert!(!in_infs(&w, &[r"%A% = B, PCI\VEN_FFFF&DEV_1234&SUBSYS_00021028".into()]));
        assert!(in_infs(&w, &["%A% = B, PCI\\VEN_FFFF&DEV_1234\r\n".into()]));
        assert_eq!(net_item(&[card(&[], true), card(&[], false)], &|a| !a.wifi).level, Level::Warn);
        assert_eq!(net_item(&[e], &in_image).level, Level::Good);
        assert_eq!(net_item(&[], &|_| true).level, Level::Note);
    }

    #[test]
    fn health_and_power() {
        assert_eq!(nvme_log(&[0, 44, 1, 100, 10, 3]), Some(Health::Good));
        assert_eq!(nvme_log(&[2, 90, 1, 100, 10, 3]), Some(Health::Good));
        assert_eq!(nvme_log(&[4, 44, 1, 100, 10, 3]), Some(Health::Failing));
        assert_eq!(nvme_log(&[0, 44, 1, 100, 10, 104]), Some(Health::Worn));
        assert_eq!(nvme_log(&[0; 6]), None);
        assert_eq!(power_item(Power { battery: true, plugged: false, pct: Some(20) }).level, Level::Warn);
        assert_eq!(power_item(Power { battery: true, plugged: true, pct: Some(20) }).level, Level::Good);
        assert_eq!(memory_item(8000 << 20).level, Level::Good);
        assert_eq!(memory_item(1000 << 20).level, Level::Warn);
    }
}
