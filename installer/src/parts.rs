//! Разделы дисков: чтение разметки, удаление, форматирование, создание и подготовка места под систему.
//! Перед каждой записью диск перечитывается и раздел сверяется по началу и размеру: номера могли сдвинуться.

use std::collections::HashMap;
use std::path::Path;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Storage::FileSystem::*;

use crate::sys::{gib, ioctl, list_disks, open_dev, run_quiet, wide, Disk};

const MIB: u64 = 1 << 20;
const IOCTL_LAYOUT: u32 = 0x0007_0050;
/// меньше этого система не поместится
pub const MIN_SYSTEM: u64 = 25 << 30;
const ESP_MB: u64 = 260;
const MSR_MB: u64 = 16;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Data, Efi, Msr, Recovery, Other }

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Style { #[default] Unknown, Raw, Mbr, Gpt }

#[derive(Clone, Debug)]
pub struct Part {
    pub num: u32,
    pub start: u64,
    pub len: u64,
    pub kind: Kind,
    /// логический диск внутри расширенного раздела MBR
    pub logical: bool,
    /// буква, под которой раздел виден в установленной Windows (в среде установки буквы другие)
    pub letter: Option<char>,
    pub label: String,
    pub fs: String,
    pub free: Option<u64>,
    pub windows: bool,
    /// раздел MBR, с которого загружается BIOS
    pub active: bool,
    id: [u8; 16],
}

impl Part {
    pub fn title(&self) -> String {
        let base = match self.kind {
            Kind::Efi => "Загрузчик (EFI)".to_string(),
            Kind::Msr => "Служебный раздел Microsoft".to_string(),
            Kind::Recovery => "Восстановление Windows".to_string(),
            Kind::Other => if self.label.is_empty() { "Раздел другой системы".into() } else { self.label.clone() },
            Kind::Data => if self.label.is_empty() { format!("Раздел {}", self.num) } else { self.label.clone() },
        };
        match self.letter { Some(l) => format!("{l}:  {base}"), None => base }
    }
}

/// что выбрано для установки
#[derive(Clone, Debug)]
pub enum Target { Part { disk: u32, start: u64, len: u64 }, Free { disk: u32, start: u64, len: u64 } }

#[derive(Clone, Debug)]
pub enum Op {
    Format { disk: u32, start: u64, len: u64 },
    Delete { disk: u32, start: u64, len: u64 },
    /// mb = 0: всё свободное место
    Create { disk: u32, start: u64, len: u64, mb: u64 },
    Clean { disk: u32 },
}

// ---------------------------------------------------------------- чтение

fn u32at(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }
fn u64at(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) }
fn utf16(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]) }

fn guid(first: u32) -> impl Fn(&[u8]) -> bool { move |t: &[u8]| u32at(t, 0) == first }

/// разметка из DRIVE_LAYOUT_INFORMATION_EX: вид, разделы, расширенные разделы, доступная область
fn parse_layout(b: &[u8], size: u64) -> (Style, Vec<Part>, Vec<(u64, u64)>, (u64, u64)) {
    let style = match u32at(b, 0) { 0 => Style::Mbr, 1 => Style::Gpt, 2 => Style::Raw, _ => Style::Unknown };
    let area = match style {
        Style::Gpt => (u64at(b, 24), u64at(b, 24) + u64at(b, 32)),
        // MBR не видит дальше 2 ТБ
        _ => (MIB, size.min(2 << 40)),
    };
    let (mut v, mut ext) = (Vec::new(), Vec::new());
    let count = u32at(b, 4) as usize;
    for i in 0..count {
        let o = 48 + i * 144;
        if o + 144 > b.len() { break; }
        let e = &b[o..o + 144];
        let (start, len, num) = (u64at(e, 8), u64at(e, 16), u32at(e, 24));
        if len == 0 { continue; }
        let mut id = [0u8; 16];
        let (kind, label) = if style == Style::Gpt {
            let t = &e[32..48];
            id.copy_from_slice(&e[48..64]);
            let name: Vec<u16> = e[72..144].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let k = if guid(0xC12A7328)(t) { Kind::Efi } else if guid(0xE3C9E316)(t) { Kind::Msr } else if guid(0xDE94BBA4)(t) { Kind::Recovery }
                    else if guid(0xEBD0A0A2)(t) { Kind::Data } else { Kind::Other };
            (k, if k == Kind::Other { utf16(&name) } else { String::new() })
        } else {
            match e[32] {
                0 => continue,
                0x05 | 0x0F | 0x85 => { ext.push((start, len)); continue; }
                0x27 => (Kind::Recovery, String::new()),
                0xEF => (Kind::Efi, String::new()),
                0x01 | 0x04 | 0x06 | 0x07 | 0x0B | 0x0C | 0x0E => (Kind::Data, String::new()),
                _ => (Kind::Other, String::new()),
            }
        };
        if num == 0 { continue; }
        v.push(Part { num, start, len, kind, logical: style == Style::Mbr && i >= 4, letter: None, label, fs: String::new(), free: None, windows: false, active: style == Style::Mbr && e[33] != 0, id });
    }
    v.sort_by_key(|p| p.start);
    (style, v, ext, area)
}

/// дополнить диски разделами и томами
pub fn fill(disks: &mut [Disk]) {
    let mut sigs = HashMap::new();
    for d in disks.iter_mut() {
        let Some(h) = open_dev(&format!("\\\\.\\PhysicalDrive{}", d.num)) else { continue };
        let mut buf = vec![0u8; 48 + 144 * 256];
        let ok = ioctl(h, IOCTL_LAYOUT, &[], &mut buf);
        unsafe { CloseHandle(h); }
        if ok.is_none() { continue; }
        (d.style, d.parts, d.ext, d.area) = parse_layout(&buf, d.size);
        match d.style {
            Style::Gpt => d.id.copy_from_slice(&buf[8..24]),
            Style::Mbr => d.id[..4].copy_from_slice(&buf[8..12]),
            _ => {}
        }
        if d.style == Style::Mbr { sigs.insert(d.num, u32at(&buf, 8)); }
    }
    let mut letters: Vec<(char, Vec<u8>)> = Vec::new();
    for v in volumes() {
        let Some(p) = disks.iter_mut().find(|d| d.num == v.disk).and_then(|d| d.parts.iter_mut().find(|p| p.num == v.part)) else { continue };
        if !v.label.is_empty() { p.label = v.label; }
        p.fs = v.fs;
        p.free = v.free;
        p.windows = Path::new(&format!("{}Windows\\System32\\ntoskrnl.exe", v.path)).exists();
        if crate::sys::is_winpe() {
            if p.windows { letters.extend(hive_letters(&format!("{}Windows\\System32\\config\\SYSTEM", v.path))); }
        } else { p.letter = v.letter; }
    }
    for d in disks.iter_mut() {
        let sig = sigs.get(&d.num).copied();
        for p in d.parts.iter_mut().filter(|p| p.letter.is_none()) {
            p.letter = letters.iter().find(|(_, data)| match sig {
                None => data.len() == 24 && data.starts_with(b"DMIO:ID:") && data[8..] == p.id,
                Some(s) => data.len() == 12 && u32at(data, 0) == s && u64at(data, 4) == p.start,
            }).map(|x| x.0);
        }
    }
}

struct Vol { path: String, disk: u32, part: u32, letter: Option<char>, label: String, fs: String, free: Option<u64> }

fn volumes() -> Vec<Vol> {
    let mut out = Vec::new();
    unsafe {
        let mut name = [0u16; 64];
        let h = FindFirstVolumeW(name.as_mut_ptr(), 64);
        if h.is_null() || h as isize == -1 { return out; }
        loop {
            let path = utf16(&name);
            if let Some(dev) = open_dev(path.trim_end_matches('\\')) {
                let mut b = [0u8; 12];
                let r = ioctl(dev, 0x002D_1080, &[], &mut b);
                CloseHandle(dev);
                if r.is_some() && u32at(&b, 0) == 7 {
                    let root = wide(&path);
                    let (mut label, mut fs) = ([0u16; 64], [0u16; 32]);
                    GetVolumeInformationW(root.as_ptr(), label.as_mut_ptr(), 64, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 32);
                    let mut free = 0u64;
                    let has = GetDiskFreeSpaceExW(root.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), &mut free) != 0;
                    let mut names = [0u16; 512];
                    let mut n = 0u32;
                    GetVolumePathNamesForVolumeNameW(root.as_ptr(), names.as_mut_ptr(), 512, &mut n);
                    let letter = char::from_u32(names[0] as u32).filter(|c| c.is_ascii_uppercase() && names[1] == b':' as u16);
                    out.push(Vol { disk: u32at(&b, 4), part: u32at(&b, 8), letter, label: utf16(&label), fs: utf16(&fs), free: has.then_some(free), path });
                }
            }
            if FindNextVolumeW(h, name.as_mut_ptr(), 64) == 0 { break; }
        }
        FindVolumeClose(h);
    }
    out
}

/// буквы дисков установленной Windows: значения \DosDevices\X: из файла реестра SYSTEM.
/// Файл только читается: подключать чужой реестр ради букв незачем.
fn hive_letters(path: &str) -> Vec<(char, Vec<u8>)> { std::fs::read(path).map(|b| letters_in(&b)).unwrap_or_default() }

fn letters_in(b: &[u8]) -> Vec<(char, Vec<u8>)> {
    const PAT: &[u8] = b"\\DosDevices\\";
    let mut out = Vec::new();
    let mut i = 24;
    while i + PAT.len() + 2 <= b.len() {
        let Some(k) = b[i..].iter().position(|c| *c == b'\\') else { break };
        i += k;
        // ячейка: размер (отрицательный — занята), "vk", длина имени, длина и место данных, тип, флаги, имя
        if i + PAT.len() + 2 <= b.len() && b[i..].starts_with(PAT) && b[i + PAT.len() + 1] == b':'
            && &b[i - 20..i - 18] == b"vk" && u32at(b, i - 24) as i32 <= 0 && b[i - 18] == 14 {
            let letter = b[i + PAT.len()] as char;
            let (n, at) = (u32at(b, i - 16) as usize, u32at(b, i - 12) as usize + 0x1000 + 4);
            if letter.is_ascii_uppercase() && n <= 64 && at + n <= b.len() { out.push((letter, b[at..at + n].to_vec())); }
        }
        i += 1;
    }
    out
}

/// свободные места диска, выровненные по мегабайту
pub fn gaps(d: &Disk) -> Vec<(u64, u64)> {
    if d.style == Style::Unknown { return Vec::new(); }
    let mut used: Vec<(u64, u64)> = d.parts.iter().filter(|p| !p.logical).map(|p| (p.start, p.start + p.len)).chain(d.ext.iter().map(|e| (e.0, e.0 + e.1))).collect();
    used.sort();
    let (mut at, end) = d.area;
    used.push((end, end));
    let mut v = Vec::new();
    for (s, e) in used {
        let a = at.div_ceil(MIB) * MIB;
        let z = s.min(end) / MIB * MIB;
        if z > a && z - a >= 100 * MIB { v.push((a, z - a)); }
        at = at.max(e);
    }
    v
}

/// почему сюда нельзя ставить систему
pub fn blocker(d: &Disk, t: &Target, uefi: bool) -> Option<String> {
    let empty = d.parts.is_empty() && d.ext.is_empty();
    if d.is_media { return Some("Это установочная флешка".into()); }
    if !empty && uefi && d.style != Style::Gpt { return Some("Диск размечен по-старому (MBR). Нужна «Очистка диска»".into()); }
    if !empty && !uefi && d.style != Style::Mbr { return Some("Компьютер загружен в режиме BIOS, а диск размечен под UEFI".into()); }
    let len = match t {
        Target::Free { len, .. } => *len,
        Target::Part { start, len, .. } => {
            let p = d.parts.iter().find(|p| p.start == *start)?;
            if p.kind != Kind::Data { return Some("Это служебный раздел, выбери другой".into()); }
            if p.logical { return Some("Это логический раздел, система с него не загрузится".into()); }
            *len
        }
    };
    if len < MIN_SYSTEM { return Some(format!("Для системы нужно хотя бы {}", gib(MIN_SYSTEM))); }
    None
}

// ---------------------------------------------------------------- запись

fn dp(script: &str) -> Result<String, String> {
    let f = std::env::temp_dir().join("mimios_diskpart.txt");
    std::fs::write(&f, format!("{script}\nexit\n")).map_err(|e| e.to_string())?;
    let (code, out) = run_quiet("diskpart.exe", &["/s", f.to_string_lossy().as_ref()]).map_err(|e| e.to_string())?;
    if code != 0 { return Err(format!("Диск не принял изменения (diskpart, код {code}).\n{}", crate::sys::last_lines(&out, 5))); }
    Ok(out)
}

/// тот же диск, что был на экране, с текущей разметкой. Номера дисков сдвигаются при подключении других, поэтому сверяются размер и метка диска
fn same(was: &Disk) -> Result<Disk, String> {
    list_disks().into_iter().find(|d| d.num == was.num && d.size == was.size && d.id == was.id && !d.is_media).ok_or("Диски изменились. Нажми «Обновить»".into())
}

fn fresh(was: &Disk) -> Result<Disk, String> {
    let d = same(was)?;
    if d.style == Style::Unknown { return Err("Не получилось прочитать разметку диска".into()); }
    Ok(d)
}

/// номер раздела для diskpart: раздел на месте, и diskpart под этим номером видит именно его
fn select(d: &Disk, start: u64, len: u64) -> Result<Part, String> {
    let p = d.parts.iter().find(|p| p.start == start && p.len == len).cloned().ok_or("Разметка диска изменилась. Нажми «Обновить»")?;
    let out = dp(&format!("select disk {}\nselect partition {}\ndetail partition", d.num, p.num))?;
    if !out.split(|c: char| !c.is_ascii_digit()).any(|t| t.parse::<u64>() == Ok(start)) { return Err("Диск ответил про другой раздел, ничего не изменено".into()); }
    Ok(p)
}

fn free_at(d: &Disk, start: u64, len: u64) -> Result<(), String> {
    if gaps(d).iter().any(|g| *g == (start, len)) { Ok(()) } else { Err("Свободное место изменилось. Нажми «Обновить»".into()) }
}

/// пустому диску — разметка под этот компьютер
fn init(d: &Disk, uefi: bool) -> String {
    let good = if uefi { Style::Gpt } else { Style::Mbr };
    if d.parts.is_empty() && d.ext.is_empty() && d.style != good { format!("clean\nconvert {}\n", if uefi { "gpt" } else { "mbr" }) } else { String::new() }
}

/// was — диск, каким его видел человек, когда выбирал действие
pub fn run(op: &Op, was: &Disk, uefi: bool) -> Result<(), String> {
    match op {
        Op::Format { disk, start, len } => {
            let d = fresh(was)?;
            let p = select(&d, *start, *len)?;
            if p.kind != Kind::Data { return Err("Служебные разделы не форматируются".into()); }
            let label: String = p.label.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).take(32).collect();
            dp(&format!("select disk {disk}\nselect partition {}\nformat quick fs=ntfs label=\"{}\" override", p.num, label.trim()))?;
        }
        Op::Delete { disk, start, len } => {
            let d = fresh(was)?;
            let p = select(&d, *start, *len)?;
            dp(&format!("select disk {disk}\nselect partition {}\ndelete partition override", p.num))?;
        }
        Op::Create { disk, start, len, mb } => {
            let d = fresh(was)?;
            free_at(&d, *start, *len)?;
            let size = if *mb == 0 || mb * MIB >= *len { String::new() } else { format!(" size={mb}") };
            dp(&format!("select disk {disk}\n{}create partition primary offset={}{size}\nformat quick fs=ntfs", init(&d, uefi), start / 1024))?;
        }
        Op::Clean { .. } => {
            let d = same(was)?;
            dp(&format!("select disk {}\nclean\nconvert {}", d.num, if uefi { "gpt" } else { "mbr" }))?;
        }
    }
    // Windows не сразу показывает новые тома
    std::thread::sleep(std::time::Duration::from_millis(1200));
    Ok(())
}

/// подготовить место под систему: раздел системы получает букву w, загрузчик UEFI — букву s.
/// Остальные разделы диска не меняются. Возвращает журнал и букву раздела, куда писать загрузчик.
pub fn prepare(t: &Target, was: &Disk, uefi: bool, w: char, s: char) -> Result<(String, char), String> {
    let (disk, start, len, is_part) = match t { Target::Part { disk, start, len } => (*disk, *start, *len, true), Target::Free { disk, start, len } => (*disk, *start, *len, false) };
    let d = fresh(was)?;
    if let Some(b) = blocker(&d, t, uefi) { return Err(b); }
    let mut log = String::new();
    let mut boot = if uefi { s } else { w };
    let num = if is_part { Some(select(&d, start, len)?.num) } else { free_at(&d, start, len)?; None };
    let sel = format!("select disk {disk}\n");
    let system = format!("format quick fs=ntfs label=\"MimiOS\" override\nassign letter={w}\n");
    let kb = start / 1024;
    let script = if uefi {
        match d.parts.iter().find(|p| p.kind == Kind::Efi) {
            Some(e) => {
                // загрузчик уже есть: проверяем его раньше, чем что-то стирать
                let e = select(&d, e.start, e.len)?;
                log += &dp(&format!("{sel}select partition {}\nassign letter={s}", e.num))?;
                std::thread::sleep(std::time::Duration::from_millis(500));
                let root = format!("{s}:\\");
                if !Path::new(&root).exists() { return Err("Раздел загрузчика (EFI) не открывается. Диск не изменён".into()); }
                // загрузчик Windows там уже есть — его файлы только заменятся
                let need = if Path::new(&format!("{root}EFI\\Microsoft\\Boot\\bootmgfw.efi")).exists() { 15 } else { 40 };
                if free_space(&root) < need * MIB { return Err("На разделе загрузчика (EFI) нет места. Диск не изменён".into()); }
                match num {
                    Some(n) => format!("{sel}select partition {n}\n{system}"),
                    None => format!("{sel}create partition primary offset={kb}\n{system}"),
                }
            }
            // загрузчика нет: он встаёт в начало того же места
            None => {
                let del = num.map(|n| format!("select partition {n}\ndelete partition override\n")).unwrap_or_default();
                // служебный раздел Microsoft на диске нужен один
                let msr = if d.parts.iter().any(|p| p.kind == Kind::Msr) { 0 } else { MSR_MB };
                let msr_line = if msr > 0 { format!("create partition msr size={msr} offset={}\n", kb + ESP_MB * 1024) } else { String::new() };
                let size = if is_part { format!(" size={}", len / MIB - ESP_MB - msr - 1) } else { String::new() };
                format!("{sel}{}{del}create partition efi size={ESP_MB} offset={kb}\nformat quick fs=fat32 label=\"System\"\nassign letter={s}\n\
                         {msr_line}create partition primary offset={}{size}\n{system}", init(&d, uefi), kb + (ESP_MB + msr) * 1024)
            }
        }
    } else {
        // BIOS загружается с активного раздела. Если это раздел другой Windows, новая запись добавляется к её загрузчику, и обе остаются в меню
        if let Some(a) = d.parts.iter().find(|p| p.active && !p.logical && matches!(p.kind, Kind::Data | Kind::Recovery) && !(is_part && p.start == start)) {
            let a = select(&d, a.start, a.len)?;
            log += &dp(&format!("{sel}select partition {}\nassign letter={s}", a.num))?;
            std::thread::sleep(std::time::Duration::from_millis(500));
            let root = format!("{s}:\\");
            if Path::new(&format!("{root}bootmgr")).exists() && free_space(&root) >= 15 * MIB { boot = s; }
        }
        let active = if boot == w { "active\n" } else { "" };
        match num {
            Some(n) => format!("{sel}select partition {n}\n{system}{active}"),
            None => format!("{sel}{}create partition primary offset={kb}\n{system}{active}", init(&d, uefi)),
        }
    };
    log += &dp(&script)?;
    for _ in 0..20 {
        if Path::new(&format!("{w}:\\")).exists() { return Ok((log, boot)); }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Err("Раздел готов, но система его не видит. Перезагрузись с флешки и попробуй ещё раз".into())
}

/// лежит ли папка на разделе, который займёт система
pub fn on_target(dir: &Path, t: &Target, disk: &Disk) -> bool {
    let Target::Part { start, .. } = t else { return false };
    let Some((d, n)) = dir.to_string_lossy().chars().next().and_then(place_of) else { return false };
    d == disk.num && disk.parts.iter().any(|p| p.num == n && p.start == *start)
}

/// диск и раздел, на которых лежит том с этой буквой
pub fn place_of(l: char) -> Option<(u32, u32)> {
    let h = open_dev(&format!("\\\\.\\{l}:"))?;
    let mut b = [0u8; 12];
    let r = ioctl(h, 0x002D_1080, &[], &mut b);
    unsafe { CloseHandle(h); }
    (r.is_some() && u32at(&b, 0) == 7).then(|| (u32at(&b, 4), u32at(&b, 8)))
}

/// дать букву служебному разделу или забрать её
pub fn letter(d: &Disk, p: &Part, l: char, on: bool) -> Result<(), String> {
    let p = select(d, p.start, p.len)?;
    dp(&format!("select disk {}\nselect partition {}\n{} letter={l}", d.num, p.num, if on { "assign" } else { "remove" }))?;
    if on { std::thread::sleep(std::time::Duration::from_millis(500)); }
    Ok(())
}

// ---------------------------------------------------------------- показ без настоящих дисков

pub fn sample() -> Vec<Disk> {
    let g = 1u64 << 30;
    let p = |num, start: u64, len: u64, kind, letter, label: &str, free: u64, windows| Part {
        num, start, len, kind, logical: false, letter, label: label.into(), fs: "NTFS".into(), free: Some(free), windows, active: false, id: [0; 16] };
    let a = MIB;
    let b = a + 100 * MIB;
    let c = b + 16 * MIB;
    vec![
        Disk { num: 0, model: "Samsung SSD 980".into(), size: 953 * g, bus: "NVMe", is_media: false, style: Style::Gpt, ext: Vec::new(), area: (MIB, 953 * g), id: [0; 16], parts: vec![
            p(1, a, 100 * MIB, Kind::Efi, None, "", 70 * MIB, false),
            p(2, b, 16 * MIB, Kind::Msr, None, "", 0, false),
            p(3, c, 200 * g, Kind::Data, Some('C'), "System", 60 * g, true),
            p(4, c + 200 * g, 700 * g, Kind::Data, Some('D'), "Игры", 258 * g, false),
        ] },
        Disk { num: 1, model: "WDC WD10EZEX".into(), size: 931 * g, bus: "SATA", is_media: false, style: Style::Raw, ext: Vec::new(), area: (MIB, 931 * g), id: [0; 16], parts: Vec::new() },
        Disk { num: 2, model: "MimiOS USB".into(), size: 29 * g, bus: "USB", is_media: true, style: Style::Mbr, ext: Vec::new(), area: (MIB, 29 * g), id: [0; 16], parts: Vec::new() },
    ]
}

/// то же действие над образцом
pub fn pretend(disks: &mut [Disk], op: &Op) {
    let num = match op { Op::Format { disk, .. } | Op::Delete { disk, .. } | Op::Create { disk, .. } | Op::Clean { disk } => *disk };
    let Some(d) = disks.iter_mut().find(|d| d.num == num) else { return };
    match op {
        Op::Format { start, .. } => if let Some(p) = d.parts.iter_mut().find(|p| p.start == *start) { p.free = Some(p.len); p.windows = false; },
        Op::Delete { start, .. } => d.parts.retain(|p| p.start != *start),
        Op::Create { start, len, mb, .. } => {
            d.style = Style::Gpt;
            let l = if *mb == 0 { *len } else { (mb * MIB).min(*len) };
            let num = d.parts.iter().map(|p| p.num).max().unwrap_or(0) + 1;
            d.parts.push(Part { num, start: *start, len: l, kind: Kind::Data, logical: false, letter: None, label: String::new(), fs: "NTFS".into(), free: Some(l), windows: false, active: false, id: [0; 16] });
            d.parts.sort_by_key(|p| p.start);
        }
        Op::Clean { .. } => d.parts.clear(),
    }
}

/// для окна драйверов: сколько места под файлы в среде установки
pub fn free_space(root: &str) -> u64 {
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(wide(root).as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), &mut free); }
    free
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_places() {
        let mut d = sample();
        assert_eq!(gaps(&d[0]).len(), 1); // хвост после D:
        let c = d[0].parts[2].clone();
        pretend(&mut d, &Op::Delete { disk: 0, start: c.start, len: c.len });
        assert_eq!(gaps(&d[0])[0], (c.start, c.len)); // место C: и ни байта от D:
        pretend(&mut d, &Op::Create { disk: 0, start: c.start, len: c.len, mb: 50 * 1024 });
        assert_eq!(gaps(&d[0])[0], (c.start + (50 << 30), 150 << 30));
        assert!(blocker(&d[2], &Target::Free { disk: 2, start: MIB, len: 28 << 30 }, true).is_some());
    }

    #[test]
    fn service_parts_are_blocked() {
        let d = sample();
        let t = |i: usize| Target::Part { disk: 0, start: d[0].parts[i].start, len: d[0].parts[i].len };
        assert!(blocker(&d[0], &t(0), true).is_some());
        assert!(blocker(&d[0], &t(2), true).is_none());
        assert!(blocker(&d[0], &t(2), false).is_some()); // BIOS и диск GPT
    }

    #[test]
    fn active_part() {
        // MBR с двумя разделами; активность приходит как BOOLEAN, а не как байт 0x80 с диска
        let mut b = vec![0u8; 48 + 144 * 4];
        b[4] = 4;
        for (i, on) in [(0usize, 1u8), (1, 0)] {
            let o = 48 + i * 144;
            b[o + 8..o + 16].copy_from_slice(&(MIB + ((i as u64) << 35)).to_le_bytes());
            b[o + 16..o + 24].copy_from_slice(&(1u64 << 35).to_le_bytes());
            b[o + 24] = i as u8 + 1;
            b[o + 32] = 7;
            b[o + 33] = on;
        }
        let (st, v, _, _) = parse_layout(&b, 80 << 30);
        assert_eq!((st, v.len(), v[0].active, v[1].active), (Style::Mbr, 2, true, false));
    }

    #[test]
    fn letters_from_hive() {
        // ячейка vk с данными DMIO:ID: + guid, как в файле реестра
        let mut b = vec![0u8; 0x1000 + 0x200];
        let data = 0x1000 + 0x100;
        b[data + 4..data + 12].copy_from_slice(b"DMIO:ID:");
        b[data + 12..data + 28].copy_from_slice(&[7; 16]);
        let c = 0x1000 + 0x20;
        b[c..c + 4].copy_from_slice(&(-40i32).to_le_bytes());
        b[c + 4..c + 6].copy_from_slice(b"vk");
        b[c + 6] = 14;
        b[c + 8..c + 12].copy_from_slice(&24u32.to_le_bytes());
        b[c + 12..c + 16].copy_from_slice(&0x100u32.to_le_bytes());
        b[c + 24..c + 38].copy_from_slice(b"\\DosDevices\\D:");
        let v = letters_in(&b);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].0, v[0].1.len(), &v[0].1[8..]), ('D', 24, &[7u8; 16][..]));
    }
}
