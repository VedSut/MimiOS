//! Кто подключён и сколько у него заряда. Устройства только читаем: ни одной команды, которая что-то меняет.
//!
//! Незнакомым устройствам ничего не шлём. Стандартный заряд HID и Bluetooth известен Windows и без команд,
//! а свои команды получает только тот, у кого совпали номера, раздел и размер отчётов.
//! Всё это медленно (устройство может спать), поэтому работает в отдельном потоке.

use super::proto::{self, *};
use crate::util::wide;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;
use windows_sys::Win32::Devices::Properties::DEVPROPKEY;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::Win32::System::IO::*;

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Read(Reading),
    /// приёмник на месте, но устройство не ответило: спит или выключено
    Silent,
    /// устройство само сообщило, что выключено
    Off,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Found { pub id: String, pub name: String, pub kind: Kind, pub state: State }

const DEV: GUID = GUID { data1: 0x8c7ed206, data2: 0x3f8a, data3: 0x4827, data4: [0xb3, 0xab, 0xae, 0x9e, 0x1f, 0xae, 0xfc, 0x6c] };
const BT_BATTERY: GUID = GUID { data1: 0x104ea319, data2: 0x6ee2, data3: 0x4701, data4: [0xbd, 0x47, 0x8d, 0xdb, 0xf4, 0x25, 0xbb, 0xe5] };
const BT_STATE: GUID = GUID { data1: 0x83da6326, data2: 0x97a6, data3: 0x4088, data4: [0x94, 0x53, 0xa1, 0x92, 0x3f, 0x57, 0x3b, 0x29] };
const BT_CLASS: GUID = GUID { data1: 0x2bd67d8b, data2: 0x8beb, data3: 0x48d5, data4: [0x87, 0xe0, 0x6c, 0xda, 0x34, 0x28, 0x04, 0x0a] };

fn prop(set: HDEVINFO, di: &SP_DEVINFO_DATA, fmtid: GUID, pid: u32) -> Option<(u32, Vec<u8>)> {
    let key = DEVPROPKEY { fmtid, pid };
    let (mut ty, mut need, mut buf) = (0u32, 0u32, [0u8; 512]);
    if unsafe { SetupDiGetDevicePropertyW(set, di, &key, &mut ty, buf.as_mut_ptr(), buf.len() as u32, &mut need, 0) } == 0 { return None; }
    Some((ty, buf[..(need as usize).min(buf.len())].to_vec()))
}

/// одно устройство показывается системе десятком узлов; общий у них только этот номер
fn container(set: HDEVINFO, di: &SP_DEVINFO_DATA) -> Vec<u8> { prop(set, di, DEV, 2).map(|p| p.1).filter(|b| b.len() == 16).unwrap_or_default() }

fn hash(b: &[u8]) -> String {
    let h = b.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    format!("{h:016x}")
}

fn text(w: &[u16]) -> String { String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())]).trim().to_string() }

// ------------------------------------------------------------------ устройства HID

#[derive(Clone, Copy)]
struct Gauge0 { report: HIDP_REPORT_TYPE, page: u16, usage: u16, link: u16, id: u8, min: i32, max: i32 }

#[derive(Clone)]
struct Coll { path: String, vid: u16, pid: u16, page: u16, usage: u16, inp: u16, out: u16, feat: u16, iface: Option<u8>, group: String, container: Vec<u8>, gauge: Option<Gauge0> }

/// номер интерфейса и общая часть пути: у приёмника несколько каналов, и все они — одно устройство
fn split_path(p: &str) -> (Option<u8>, String) {
    let iface = p.find("&mi_").and_then(|i| p.get(i + 4..i + 6)).and_then(|s| u8::from_str_radix(s, 16).ok());
    let mut parts: Vec<&str> = p.split('#').collect();
    let name = parts.get(1).copied().unwrap_or("");
    let group = match name.find("&col") {
        Some(i) => { if let Some(inst) = parts.get_mut(2) { *inst = inst.rsplit_once('&').map(|x| x.0).unwrap_or(inst); } format!("{}#{}", &name[..i], parts.get(2).copied().unwrap_or("")) }
        None => format!("{name}#{}", parts.get(2).copied().unwrap_or("")),
    };
    (iface, group)
}

struct Handle(HANDLE);
impl Drop for Handle { fn drop(&mut self) { unsafe { CloseHandle(self.0); } } }

/// io = false — без права читать и писать: так Windows разрешает открыть и мышь, и клавиатуру
fn open(path: &str, io: bool) -> Option<Handle> {
    let h = unsafe { CreateFileW(wide(path).as_ptr(), if io { GENERIC_READ | GENERIC_WRITE } else { 0 }, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, if io { FILE_FLAG_OVERLAPPED } else { 0 }, std::ptr::null_mut()) };
    (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(Handle(h))
}

struct Parsed(PHIDP_PREPARSED_DATA);
impl Drop for Parsed { fn drop(&mut self) { unsafe { HidD_FreePreparsedData(self.0); } } }
fn parsed(h: &Handle) -> Option<Parsed> { let mut p: PHIDP_PREPARSED_DATA = 0; (unsafe { HidD_GetPreparsedData(h.0, &mut p) } != 0 && p != 0).then_some(Parsed(p)) }

/// есть ли в описании устройства стандартная величина заряда
fn find_gauge(pp: &Parsed, caps: &HIDP_CAPS) -> Option<Gauge0> {
    // перья, экраны и датчики заявляют заряд пера, которого нет, а источники бесперебойного питания — не периферия
    if matches!(caps.UsagePage, 0x0D | 0x20 | 0x84 | 0x85) { return None; }
    let mut best: Option<Gauge0> = None;
    for (report, n) in [(HidP_Feature, caps.NumberFeatureValueCaps), (HidP_Input, caps.NumberInputValueCaps)] {
        if n == 0 { continue; }
        let mut v: Vec<HIDP_VALUE_CAPS> = vec![unsafe { std::mem::zeroed() }; n as usize];
        let mut len = n;
        if unsafe { HidP_GetValueCaps(report, v.as_mut_ptr(), &mut len, pp.0) } != HIDP_STATUS_SUCCESS { continue; }
        for c in v.iter().take(len as usize) {
            let (lo, hi) = unsafe { if c.IsRange != 0 { (c.Anonymous.Range.UsageMin, c.Anonymous.Range.UsageMax) } else { (c.Anonymous.NotRange.Usage, c.Anonymous.NotRange.Usage) } };
            let Some(&usage) = (match c.UsagePage { 0x06 => &[0x20u16][..], 0x85 => &[0x64, 0x65, 0x66][..], _ => &[][..] }).iter().find(|u| (lo..=hi).contains(*u)) else { continue };
            if best.is_none() { best = Some(Gauge0 { report, page: c.UsagePage, usage, link: c.LinkCollection, id: c.ReportID, min: c.LogicalMin, max: c.LogicalMax }); }
        }
    }
    best
}

fn describe(path: &str, container: Vec<u8>) -> Option<Coll> {
    let h = open(path, false)?;
    let mut a = HIDD_ATTRIBUTES { Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32, VendorID: 0, ProductID: 0, VersionNumber: 0 };
    if unsafe { HidD_GetAttributes(h.0, &mut a) } == 0 { return None; }
    let pp = parsed(&h)?;
    let mut c: HIDP_CAPS = unsafe { std::mem::zeroed() };
    if unsafe { HidP_GetCaps(pp.0, &mut c) } != HIDP_STATUS_SUCCESS { return None; }
    let (iface, group) = split_path(path);
    let gauge = find_gauge(&pp, &c);
    Some(Coll { path: path.into(), vid: a.VendorID, pid: a.ProductID, page: c.UsagePage, usage: c.Usage, inp: c.InputReportByteLength, out: c.OutputReportByteLength, feat: c.FeatureReportByteLength, iface, group, container, gauge })
}

fn product(path: &str) -> String {
    let Some(h) = open(path, false) else { return String::new() };
    let mut b = [0u16; 127];
    if unsafe { HidD_GetProductString(h.0, b.as_mut_ptr() as _, (b.len() * 2) as u32) } == 0 { return String::new(); }
    text(&b)
}

/// спросить стандартную величину. Чтение отчёта Windows отдаёт сама, свою команду мы не шлём
fn read_gauge(c: &Coll, g: &Gauge0) -> Option<Reading> {
    let h = open(&c.path, false)?;
    let pp = parsed(&h)?;
    let mut b = vec![0u8; (if g.report == HidP_Feature { c.feat } else { c.inp }) as usize];
    *b.first_mut()? = g.id;
    let n = b.len() as u32;
    if unsafe { if g.report == HidP_Feature { HidD_GetFeature(h.0, b.as_mut_ptr() as _, n) } else { HidD_GetInputReport(h.0, b.as_mut_ptr() as _, n) } } == 0 { return None; }
    let mut v = 0u32;
    if unsafe { HidP_GetUsageValue(g.report, g.page, g.link, g.usage, &mut v, pp.0, b.as_ptr(), n) } != HIDP_STATUS_SUCCESS { return None; }
    // «заряжается» и «заряжено» — отметки той же страницы
    let (mut on, mut cnt) = ([0u16; 32], 32u32);
    let ok = unsafe { HidP_GetUsages(g.report, 0x85, 0, on.as_mut_ptr(), &mut cnt, pp.0, b.as_mut_ptr(), n) } == HIDP_STATUS_SUCCESS;
    let has = |u: u16| ok && on[..(cnt as usize).min(32)].contains(&u);
    Some(Reading { level: Some(Level::Percent(hid_percent(v, g.min, g.max)?)), power: if has(0x46) { Power::Full } else if has(0x44) { Power::Charging } else { Power::Battery } })
}

/// открытый канал: запросы и ответы с тайм-аутом, чтобы спящее устройство не держало поток
struct Wire { h: Handle, ev: Handle, inp: usize, out: usize }

impl Wire {
    fn open(c: &Coll) -> Option<Wire> {
        let h = open(&c.path, true)?;
        let ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if ev.is_null() { return None; }
        Some(Wire { h, ev: Handle(ev), inp: c.inp as usize, out: c.out as usize })
    }

    /// дождаться операции; не успела — отменить и дождаться отмены: буфер нужен Windows до самого конца
    fn done(&self, ov: &OVERLAPPED, ok: BOOL, ms: u32) -> Option<usize> {
        let mut n = 0u32;
        unsafe {
            if ok == 0 {
                if GetLastError() != ERROR_IO_PENDING { return None; }
                if WaitForSingleObject(self.ev.0, ms) != WAIT_OBJECT_0 { CancelIoEx(self.h.0, ov); }
            }
            (GetOverlappedResult(self.h.0, ov, &mut n, 1) != 0).then_some(n as usize)
        }
    }

    fn send(&self, data: &[u8]) -> bool {
        // отчёт обязан быть ровно той длины, что заявило устройство
        if data.len() > self.out { return false; }
        let mut b = data.to_vec();
        b.resize(self.out, 0);
        unsafe { HidD_FlushQueue(self.h.0); }
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = self.ev.0;
        let ok = unsafe { WriteFile(self.h.0, b.as_ptr(), b.len() as u32, std::ptr::null_mut(), &mut ov) };
        self.done(&ov, ok, 300).is_some()
    }

    fn read(&self, ms: u32) -> Option<Vec<u8>> {
        let mut b = vec![0u8; self.inp];
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = self.ev.0;
        let ok = unsafe { ReadFile(self.h.0, b.as_mut_ptr(), b.len() as u32, std::ptr::null_mut(), &mut ov) };
        let n = self.done(&ov, ok, ms)?;
        b.truncate(n);
        Some(b)
    }

    /// спросить и ждать своего ответа, пропуская чужие сообщения
    fn ask<T>(&self, req: &[u8], ms: u64, mut take: impl FnMut(&[u8]) -> Option<T>) -> Option<T> {
        if !self.send(req) { return None; }
        let end = Instant::now() + Duration::from_millis(ms);
        while let Some(left) = end.checked_duration_since(Instant::now()).filter(|d| d.as_millis() > 0) {
            if let Some(t) = take(&self.read(left.as_millis() as u32)?) { return Some(t); }
        }
        None
    }
}

fn list_hid(known: &mut HashMap<String, Coll>) -> Vec<Coll> {
    let mut out = Vec::new();
    unsafe {
        let mut g: GUID = std::mem::zeroed();
        HidD_GetHidGuid(&mut g);
        let set = SetupDiGetClassDevsW(&g, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if set == -1 || set == 0 { return out; }
        for i in 0..1024 {
            let mut it: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            it.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &g, i, &mut it) == 0 { break; }
            let mut di: SP_DEVINFO_DATA = std::mem::zeroed();
            di.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            // структура переменной длины: u32 с размером заголовка, за ним путь
            let mut buf = [0u32; 512];
            buf[0] = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &it, buf.as_mut_ptr() as _, (buf.len() * 4) as u32, std::ptr::null_mut(), &mut di) == 0 { continue; }
            let w = std::slice::from_raw_parts((buf.as_ptr() as *const u16).add(2), buf.len() * 2 - 2);
            let path = text(w).to_lowercase();
            let c = match known.remove(&path) { Some(c) => Some(c), None => describe(&path, container(set, &di)) };
            if let Some(c) = c { out.push(c); }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    // описание устройства не меняется: в следующий раз открывать его незачем
    *known = out.iter().map(|c| (c.path.clone(), c.clone())).collect();
    out
}

/// мышь это или клавиатура, по каналам того же устройства
fn kind_of(all: &[Coll], cont: &[u8]) -> Kind {
    let has = |p: u16, u: &[u16]| all.iter().any(|c| c.container == cont && !cont.is_empty() && c.page == p && u.contains(&c.usage));
    if has(1, &[4, 5]) { Kind::Gamepad } else if has(0x0B, &[1, 5]) { Kind::Headset } else if has(1, &[2]) { Kind::Mouse } else if has(1, &[6]) { Kind::Keyboard } else { Kind::Other }
}

// ------------------------------------------------------------------ Bluetooth

#[derive(Default)]
struct Bt { name: String, percent: Option<u8>, connected: bool, class: Option<u32>, audio: bool }

/// заряд Bluetooth-устройств Windows узнаёт сама и кладёт в свойство; радио мы не трогаем
fn bluetooth(hid: &[Coll]) -> (Vec<(Vec<u8>, Found)>, bool) {
    let mut all: HashMap<Vec<u8>, Bt> = HashMap::new();
    for en in ["BTHENUM", "BTHLE", "BTHLEDEVICE"] {
        unsafe {
            let set = SetupDiGetClassDevsW(std::ptr::null(), wide(en).as_ptr(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES);
            if set == -1 || set == 0 { continue; }
            for i in 0..1024 {
                let mut di: SP_DEVINFO_DATA = std::mem::zeroed();
                di.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
                if SetupDiEnumDeviceInfo(set, i, &mut di) == 0 { break; }
                let cont = container(set, &di);
                if cont.is_empty() { continue; }
                let mut b = [0u16; 300];
                SetupDiGetDeviceInstanceIdW(set, &di, b.as_mut_ptr(), b.len() as u32, std::ptr::null_mut());
                let inst = text(&b).to_uppercase();
                let e = all.entry(cont).or_default();
                if let Some(v) = prop(set, &di, BT_BATTERY, 2).and_then(|(t, v)| bt_percent(t, &v)) { e.percent = Some(v); }
                if prop(set, &di, BT_STATE, 15).is_some_and(|p| p.1.first().is_some_and(|&v| v != 0)) { e.connected = true; }
                if let Some(v) = prop(set, &di, BT_CLASS, 10).and_then(|p| p.1.get(..4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))) { e.class = Some(v); }
                // службы «наушники» и «громкая связь»
                if ["{0000110B", "{0000111E", "{00001108"].iter().any(|s| inst.contains(s)) { e.audio = true; }
                if inst.contains("\\DEV_") {
                    let mut n = [0u16; 256];
                    if SetupDiGetDeviceRegistryPropertyW(set, &di, SPDRP_FRIENDLYNAME, std::ptr::null_mut(), n.as_mut_ptr() as _, (n.len() * 2) as u32, std::ptr::null_mut()) != 0 { e.name = text(&n); }
                }
            }
            SetupDiDestroyDeviceInfoList(set);
        }
    }
    let any = !all.is_empty();
    let v = all.into_iter().filter_map(|(cont, b)| {
        let v = b.percent.filter(|_| b.connected)?;
        let by_class = match b.class { Some(c) if c != 0 => bt_kind(c)?, _ => Kind::Other };
        let kind = if by_class != Kind::Other { by_class } else { match kind_of(hid, &cont) { Kind::Other if b.audio => Kind::Headset, k => k } };
        let f = Found { id: format!("bt:{}", hash(&cont)), name: b.name, kind, state: State::Read(Reading { level: Some(Level::Percent(v)), power: Power::Battery }) };
        Some((cont, f))
    }).collect();
    (v, any)
}

// ------------------------------------------------------------------ приёмники, чьи команды известны

#[derive(Clone, Copy, PartialEq, Debug)]
enum Talk { Atk, Blk, Sonix }

struct Known { vid: u16, pid: u16, iface: Option<u8>, page: u16, usage: u16, inp: u16, out: u16, talk: Talk, name: &'static str, kind: Kind }

/// совпасть должно всё сразу: под одним номером продают разные устройства
const KNOWN: [Known; 5] = [
    Known { vid: 0x373B, pid: 0x133F, iface: None, page: 0xFF05, usage: 1, inp: 64, out: 64, talk: Talk::Atk, name: "Мышь ATK", kind: Kind::Mouse },
    Known { vid: 0x373B, pid: 0x1216, iface: None, page: 0xFF05, usage: 1, inp: 64, out: 64, talk: Talk::Atk, name: "Мышь ATK", kind: Kind::Mouse },
    Known { vid: 0x291D, pid: 0x385D, iface: None, page: 0xFF90, usage: 1, inp: 0, out: 0, talk: Talk::Blk, name: "Наушники MCHOSE", kind: Kind::Headset },
    Known { vid: 0x05AC, pid: 0x024F, iface: Some(3), page: 0xFF60, usage: 0x61, inp: 33, out: 33, talk: Talk::Sonix, name: "Клавиатура", kind: Kind::Keyboard },
    Known { vid: 0x0C45, pid: 0xFDFD, iface: Some(3), page: 0xFF60, usage: 0x61, inp: 33, out: 33, talk: Talk::Sonix, name: "Клавиатура", kind: Kind::Keyboard },
];

impl Known {
    fn fits(&self, c: &Coll) -> bool {
        let len = |want: u16, got: u16| if want == 0 { (8..=65).contains(&got) } else { want == got };
        self.vid == c.vid && self.pid == c.pid && self.page == c.page && self.usage == c.usage && (self.iface.is_none() || self.iface == c.iface) && len(self.inp, c.inp) && len(self.out, c.out)
    }
}

/// приёмники часто зовутся «2.4G Dongle»: такое имя человеку ничего не скажет
fn good_name(s: &str) -> bool {
    let l = s.to_lowercase();
    s.chars().count() > 2 && !["dongle", "receiver", "2.4g", "wireless mouse", "wireless keyboard", "usb device", "hid device", "gaming mouse"].iter().any(|b| l.contains(b))
}

/// клавиатура этого приёмника, включённая кабелем (AULA F75 Max): по радио она молчит, но точно заряжается
fn on_cable(k: &Known, all: &[Coll]) -> bool { k.talk == Talk::Sonix && all.iter().any(|c| (c.vid, c.pid) == (0x0C45, 0x800A)) }

fn talk(k: &Known, c: &Coll) -> State {
    let Some(w) = Wire::open(c) else { return State::Silent };
    let one = |level: Option<u8>, power| Reading { level: level.map(Level::Percent), power };
    match k.talk {
        Talk::Atk => {
            let Some(Ok(v @ 0..=100)) = w.ask(&atk_req(7), 600, |r| atk_reply(7, r)) else { return State::Silent };
            let on = matches!(w.ask(&atk_req(15), 400, |r| atk_reply(15, r)), Some(Ok(1)));
            State::Read(one(Some(v), if !on { Power::Battery } else if v == 100 { Power::Full } else { Power::Charging }))
        }
        // приёмник наушников изредка пропускает вопрос: спросить ещё раз
        Talk::Blk => match (0..2).find_map(|_| w.ask(&[0x55, 0x65, 0x01], 700, blk_reply)) { Some(Ok(r)) => State::Read(r), Some(Err(())) => State::Off, None => State::Silent },
        // задремавшая клавиатура первый вопрос пропускает
        Talk::Sonix => match (0..2).find_map(|_| w.ask(&sonix_req(), 500, sonix_reply)) { Some(v) => State::Read(one(Some(v), Power::Battery)), None => State::Silent },
    }
}

// ------------------------------------------------------------------ Razer

/// беспроводные мыши Razer: номер и метка запроса, у разных лет она разная
const RAZER: [(u16, u8); 31] = [
    (0x0072, 0x3F), (0x007D, 0x3F), (0x007B, 0xFF), (0x0062, 0x1F), (0x006F, 0x1F), (0x0077, 0x1F), (0x0088, 0x1F), (0x0090, 0x1F), (0x0094, 0x1F),
    (0x009A, 0x1F), (0x009F, 0x1F), (0x00A6, 0x1F), (0x00A8, 0x1F), (0x00AB, 0x1F), (0x00B0, 0x1F), (0x00B3, 0x1F), (0x00B4, 0x1F), (0x00B7, 0x1F),
    (0x00BF, 0x1F), (0x00C1, 0x1F), (0x00C3, 0x1F), (0x00C5, 0x1F), (0x00C8, 0x1F), (0x00CD, 0x1F), (0x00D1, 0x1F), (0x00D4, 0x1F), (0x00DF, 0x1F),
    (0x00D7, 0x1F), (0x00DB, 0x1F), (0x00E0, 0x1F), (0x00E6, 0x1F),
];

fn razer(c: &Coll, tid: u8) -> State {
    let Some(h) = open(&c.path, false) else { return State::Silent };
    let ask = |cmd: u8| -> Option<u8> {
        let q = razer_req(tid, cmd);
        if unsafe { HidD_SetFeature(h.0, q.as_ptr() as _, 91) } == 0 { return None; }
        for _ in 0..4 {
            // приёмник сначала сам спрашивает мышь по радио
            std::thread::sleep(Duration::from_millis(70));
            let mut b = [0u8; 91];
            if unsafe { HidD_GetFeature(h.0, b.as_mut_ptr() as _, 91) } == 0 { return None; }
            if let Some(v) = razer_reply(cmd, &b)? { return Some(v); }
        }
        None
    };
    // ноль приходит, когда мышь спит
    let Some(v) = ask(0x80).filter(|&v| v > 0) else { return State::Silent };
    let level = Some(Level::Percent(((v as u32 * 100 + 127) / 255).clamp(1, 100) as u8));
    State::Read(Reading { level, power: match ask(0x84) { Some(1) if v == 255 => Power::Full, Some(1) => Power::Charging, _ => Power::Battery } })
}

// ------------------------------------------------------------------ Logitech

/// что уже узнали про устройство за приёмником: имя и способ второй раз не спрашиваем
#[derive(Clone)]
struct Logi { id: String, name: String, kind: Kind, gauge: proto::Gauge }

/// каналы HID++: длинный обязателен, в короткий приёмник пишет ошибки
fn hpp_long(c: &Coll) -> bool { c.vid == 0x046D && matches!(c.page, 0xFF00 | 0xFF43) && c.inp == 20 && c.out == 20 }

fn logitech(long: &Coll, all: &[Coll], known: &mut HashMap<String, Logi>) -> Vec<Found> {
    let mut out = Vec::new();
    let Some(l) = Wire::open(long) else { return out };
    let s = all.iter().find(|c| c.group == long.group && c.page == long.page && c.inp == 7).and_then(Wire::open);
    let mut ask = |q: &[u8; 20]| -> Answer {
        if let Some(s) = &s { unsafe { HidD_FlushQueue(s.h.0); } }
        if !l.send(q) { return Answer::Silent; }
        let end = Instant::now() + Duration::from_millis(400);
        while Instant::now() < end {
            if let Some(a) = l.read(if s.is_some() { 25 } else { 200 }).and_then(|r| hpp_match(q, &r)) { return a; }
            if let Some(a) = s.as_ref().and_then(|s| s.read(5)).and_then(|r| hpp_match(q, &r)) { return a; }
        }
        Answer::Silent
    };
    // 0xFF — само устройство на проводе или со своим приёмником; общий приёмник отвечает на это ошибкой
    let slots: Vec<u8> = match hpp_ping(&mut ask, 0xFF) { Answer::Ok(_) => vec![0xFF], Answer::Err(_) => (1..=6).collect(), Answer::Silent => vec![] };
    for slot in slots {
        let key = format!("{}#{slot}", long.path);
        if slot != 0xFF && !matches!(hpp_ping(&mut ask, slot), Answer::Ok(_)) {
            if let Some(k) = known.get(&key) { out.push(Found { id: k.id.clone(), name: k.name.clone(), kind: k.kind, state: State::Silent }); }
            continue;
        }
        if !known.contains_key(&key) {
            let Some(gauge) = hpp_gauge(&mut ask, slot) else { continue };
            let (name, kind) = hpp_name(&mut ask, slot).unwrap_or((String::new(), Kind::Other));
            // по имени, а не по приёмнику: на проводе и по радио это одна и та же мышь
            known.insert(key.clone(), Logi { id: format!("logi:{}", hash(if name.is_empty() { key.as_bytes() } else { name.as_bytes() })), name, kind, gauge });
        }
        let Some(k) = known.get(&key) else { continue };
        let state = hpp_battery(&mut ask, slot, k.gauge).map(State::Read).unwrap_or(State::Silent);
        out.push(Found { id: k.id.clone(), name: k.name.clone(), kind: k.kind, state });
    }
    out
}

// ------------------------------------------------------------------ геймпады

type PadBattery = unsafe extern "system" fn(u32, u8, *mut [u8; 2]) -> u32;

fn pad_fn() -> Option<PadBattery> {
    use windows_sys::Win32::System::LibraryLoader::*;
    unsafe {
        let m = LoadLibraryExW(wide("xinput1_4.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if m.is_null() { return None; }
        GetProcAddress(m, c"XInputGetBatteryInformation".as_ptr() as _).map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, PadBattery>(f))
    }
}

/// вид питания и уровень: провод и «неизвестно» не показываем
fn pad_level(b: [u8; 2]) -> Option<Reading> {
    if !matches!(b[0], 2 | 3) { return None; }
    let level = match b[1] { 0 => Rough::Critical, 1 => Rough::Low, 2 => Rough::Mid, 3 => Rough::High, _ => return None };
    Some(Reading { level: Some(Level::Rough(level)), power: Power::Battery })
}

// ------------------------------------------------------------------ всё вместе

#[derive(Default)]
pub struct Scanner { colls: HashMap<String, Coll>, logi: HashMap<String, Logi>, pad: Option<Option<PadBattery>> }

impl Scanner {
    /// подключили или отключили что-то: за приёмником может оказаться другое устройство
    pub fn forget(&mut self) { self.logi.clear(); }

    /// найденное и есть ли вообще кого спрашивать
    pub fn scan(&mut self) -> (Vec<Found>, bool) {
        let hid = list_hid(&mut self.colls);
        let (bt, mut any) = bluetooth(&hid);
        // о ком Windows уже рассказала, того самого не спрашиваем
        let told: Vec<Vec<u8>> = bt.iter().map(|b| b.0.clone()).collect();
        let mut out: Vec<Found> = bt.into_iter().map(|b| b.1).collect();
        let mut done: Vec<Vec<u8>> = told.clone();
        for c in hid.iter().filter(|c| !told.contains(&c.container)) {
            let base = format!("{:04x}:{:04x}", c.vid, c.pid);
            if let Some(k) = KNOWN.iter().find(|k| k.fits(c)) {
                let p = product(&c.path);
                out.push(Found { id: base, name: if good_name(&p) { p } else { k.name.into() }, kind: k.kind, state: if on_cable(k, &hid) { State::Read(Reading { level: None, power: Power::Charging }) } else { talk(k, c) } });
            } else if hpp_long(c) {
                let v = logitech(c, &hid, &mut self.logi);
                any = true;
                if v.is_empty() { continue; }
                out.extend(v);
            } else if let Some(r) = RAZER.iter().find(|r| c.vid == 0x1532 && c.pid == r.0 && c.feat == 91 && c.page == 1 && c.usage == 2) {
                let p = product(&c.path);
                out.push(Found { id: base, name: if good_name(&p) { p } else { "Мышь Razer".into() }, kind: Kind::Mouse, state: razer(c, r.1) });
            } else { continue; }
            done.push(c.container.clone());
        }
        // стандартный заряд HID — у всех остальных
        for c in &hid {
            let Some(g) = &c.gauge else { continue };
            if done.contains(&c.container) && !c.container.is_empty() { continue; }
            any = true;
            let Some(r) = read_gauge(c, g) else { continue };
            let kind = match (c.page, c.usage) { (1, 2) => Kind::Mouse, (1, 6) => Kind::Keyboard, (1, 4 | 5) => Kind::Gamepad, _ => kind_of(&hid, &c.container) };
            let p = product(&c.path);
            out.push(Found { id: format!("hid:{:04x}:{:04x}", c.vid, c.pid), name: if good_name(&p) { p } else { String::new() }, kind, state: State::Read(r) });
            done.push(c.container.clone());
        }
        // геймпады Xbox; те, чей процент уже известен по Bluetooth, второй раз не показываем
        if hid.iter().any(|c| c.path.contains("&ig_")) {
            any = true;
            if let Some(f) = *self.pad.get_or_insert_with(pad_fn) {
                let skip = out.iter().filter(|d| d.kind == Kind::Gamepad).count();
                let pads: Vec<(u32, Reading)> = (0..4).filter_map(|i| { let mut b = [0u8; 2]; (unsafe { f(i, 0, &mut b) } == 0).then_some(())?; pad_level(b).map(|r| (i, r)) }).collect();
                for (i, r) in pads.into_iter().skip(skip) { out.push(Found { id: format!("pad:{i}"), name: if i == 0 { "Геймпад".into() } else { format!("Геймпад {}", i + 1) }, kind: Kind::Gamepad, state: State::Read(r) }); }
            }
        }
        any |= !out.is_empty();
        // два одинаковых устройства: у каждого своя история
        for i in 1..out.len() { let n = out[..i].iter().filter(|d| d.id == out[i].id).count(); if n > 0 { out[i].id = format!("{}#{}", out[i].id, n + 1); } }
        (out, any)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let a = split_path(r"\\?\hid#vid_046d&pid_c539&mi_02&col01#8&1a2b&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}");
        let b = split_path(r"\\?\hid#vid_046d&pid_c539&mi_02&col02#8&1a2b&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}");
        assert_eq!(a, b);
        assert_eq!(a.0, Some(2));
        assert_eq!(split_path(r"\\?\hid#vid_046d&pid_0ab5#7&3&0&0000#{x}"), (None, "vid_046d&pid_0ab5#7&3&0&0000".into()));
        assert_eq!(split_path("").0, None);
        assert_eq!(split_path("&mi_").0, None);
    }

    #[test]
    fn strangers_are_left_alone() {
        let c = |vid, pid, iface, page, usage, len| Coll { path: String::new(), vid, pid, page, usage, inp: len, out: len, feat: 0, iface, group: String::new(), container: vec![], gauge: None };
        let ask = |c: Coll| KNOWN.iter().find(|k| k.fits(&c)).map(|k| k.talk);
        assert_eq!(ask(c(0x373B, 0x133F, Some(2), 0xFF05, 1, 64)), Some(Talk::Atk));
        assert_eq!(ask(c(0x05AC, 0x024F, Some(3), 0xFF60, 0x61, 33)), Some(Talk::Sonix));
        // тот же номер, но другой канал, интерфейс или размер отчёта
        assert_eq!(ask(c(0x05AC, 0x024F, Some(1), 0xFF60, 0x61, 33)), None);
        assert_eq!(ask(c(0x05AC, 0x024F, Some(3), 0xFF60, 0x61, 65)), None);
        assert_eq!(ask(c(0x373B, 0x133F, Some(2), 0xFFB1, 1, 64)), None);
        assert_eq!(ask(c(0x1234, 0x133F, Some(2), 0xFF05, 1, 64)), None);
        let cable = [c(0x0C45, 0x800A, Some(0), 1, 6, 9)];
        assert_eq!(KNOWN.map(|k| on_cable(&k, &cable)), [false, false, false, true, true]);
        assert!(!on_cable(&KNOWN[3], &[]));
        assert!(!hpp_long(&c(0x373B, 1, None, 0xFF00, 2, 20)));
        assert!(hpp_long(&c(0x046D, 0xC539, None, 0xFF00, 2, 20)));
    }

    #[test]
    fn names_and_pads() {
        for n in ["2.4G Dongle", "Wireless mouse -1k dongle", "USB Receiver", ""] { assert!(!good_name(n), "{n}"); }
        assert!(good_name("MCHOSE V9 PRO"));
        assert_eq!(pad_level([1, 3]), None);
        assert_eq!(pad_level([0xFF, 3]), None);
        assert_eq!(pad_level([2, 1]).and_then(|r| r.level), Some(Level::Rough(Rough::Low)));
    }

    /// сырые ответы знакомых приёмников: понять, спит устройство или кадр не тот
    #[test]
    #[ignore = "спрашивает настоящие устройства"]
    fn raw() {
        for c in list_hid(&mut HashMap::new()) {
            let Some(k) = KNOWN.iter().find(|k| k.fits(&c)) else { continue };
            let Some(w) = Wire::open(&c) else { println!("{:?}: не открылся", k.talk); continue };
            let qs = match k.talk { Talk::Atk => vec![atk_req(7).to_vec(), atk_req(15).to_vec()], Talk::Blk => vec![vec![0x55, 0x65, 1]], Talk::Sonix => vec![sonix_req().to_vec()] };
            for q in qs.iter().chain(&qs) {
                let t = Instant::now();
                println!("{:?} отправлено: {}", k.talk, w.send(q));
                while t.elapsed().as_millis() < 900 { if let Some(r) = w.read(300) { println!("  {:>4} мс {:02x?}", t.elapsed().as_millis(), &r[..r.len().min(33)]); } }
            }
        }
    }

    /// что подключено к этому компьютеру: только чтение, без окон
    #[test]
    #[ignore = "спрашивает настоящие устройства"]
    fn live() {
        let mut s = Scanner::default();
        for i in 0..2 {
            let t = Instant::now();
            let (v, any) = s.scan();
            println!("проход {i}: {} мс, каналов HID {}, есть кого спрашивать: {any}", t.elapsed().as_millis(), s.colls.len());
            for d in v { println!("  {:?} «{}» [{}] {:?}", d.kind, d.name, d.id, d.state); }
        }
        for c in s.colls.values().filter(|c| c.gauge.is_some()) { println!("  стандартный заряд HID: {:04x}:{:04x} {:x}/{:x}", c.vid, c.pid, c.page, c.usage); }
    }
}
