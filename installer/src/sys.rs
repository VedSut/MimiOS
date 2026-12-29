//! Работа с системой: диски, драйверы, разметка, применение образа, загрузчик, unattend.

use std::ffi::c_void;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const IOCTL_DISK_GET_LENGTH_INFO: u32 = 0x0007_405C;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 0x002D_1080;
const FILE_DEVICE_DISK: u32 = 7;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------- окружение

pub fn is_winpe() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let mut k: HKEY = std::ptr::null_mut();
    let p = wide("SYSTEM\\CurrentControlSet\\Control\\MiniNT");
    let r = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, p.as_ptr(), 0, KEY_READ, &mut k) };
    if r == 0 {
        unsafe { RegCloseKey(k) };
        true
    } else {
        false
    }
}

/// подразделы ключа HKLM
pub fn reg_keys(path: &str) -> Vec<String> {
    use windows_sys::Win32::System::Registry::*;
    let mut v = Vec::new();
    unsafe {
        let mut k: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(path).as_ptr(), 0, KEY_READ, &mut k) != 0 { return v; }
        for i in 0.. {
            let mut b = [0u16; 256];
            let mut n = b.len() as u32;
            if RegEnumKeyExW(k, i, b.as_mut_ptr(), &mut n, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 { break; }
            v.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        RegCloseKey(k);
    }
    v
}

/// список строк из значения HKLM
pub fn reg_multi(path: &str, name: &str) -> Vec<String> {
    use windows_sys::Win32::System::Registry::*;
    let mut b = vec![0u16; 8192];
    let mut n = (b.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(path).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_MULTI_SZ, std::ptr::null_mut(), b.as_mut_ptr() as _, &mut n) };
    if r != 0 { return Vec::new(); }
    b[..n as usize / 2].split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

pub fn is_uefi() -> bool {
    use windows_sys::Win32::System::SystemInformation::{GetFirmwareType, FIRMWARE_TYPE};
    let mut t: FIRMWARE_TYPE = 0;
    unsafe { GetFirmwareType(&mut t) };
    t == 2
}

pub fn drive_letters() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26).filter(|i| mask & (1 << i) != 0).map(|i| (b'A' + i as u8) as char).collect()
}

pub fn removable(l: char) -> bool { unsafe { GetDriveTypeW(wide(&format!("{l}:\\")).as_ptr()) == 2 } }

fn free_letter(prefer: &[char], taken: &[char]) -> char {
    let used = drive_letters();
    for &c in prefer.iter().chain(['T', 'U', 'V', 'R', 'Q', 'P', 'O', 'N', 'M'].iter()) {
        if !used.contains(&c) && !taken.contains(&c) && c != 'X' {
            return c;
        }
    }
    'Z'
}

/// установочный носитель: буква, где лежит sources\install.esd|wim
pub fn find_media() -> Option<(char, PathBuf)> {
    for l in drive_letters() {
        if l == 'X' { continue; }
        for name in ["install.esd", "install.wim", "install.swm"] {
            let p = PathBuf::from(format!("{l}:\\sources\\{name}"));
            if p.exists() && Path::new(&format!("{l}:\\mimios.tag")).exists() {
                return Some((l, p));
            }
        }
    }
    None
}

// ---------------------------------------------------------------- диски

#[derive(Clone, Debug)]
pub struct Disk {
    pub num: u32,
    pub model: String,
    pub size: u64,
    pub bus: &'static str,
    pub is_media: bool,
    pub style: crate::parts::Style,
    pub parts: Vec<crate::parts::Part>,
    /// расширенные разделы MBR (сами логические диски лежат в parts)
    pub ext: Vec<(u64, u64)>,
    /// область, где могут лежать разделы
    pub area: (u64, u64),
    /// метка диска: GUID у GPT, подпись у MBR
    pub id: [u8; 16],
}

#[repr(C)]
struct StoragePropertyQuery { property_id: u32, query_type: u32, extra: [u8; 4] }

#[repr(C)]
struct StorageDeviceNumber { device_type: u32, device_number: u32, partition_number: u32 }

pub fn open_dev(path: &str) -> Option<*mut c_void> {
    let p = wide(path);
    let h = unsafe {
        CreateFileW(p.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(),
                    OPEN_EXISTING, 0, std::ptr::null_mut())
    };
    if h == INVALID_HANDLE_VALUE || h.is_null() { None } else { Some(h) }
}

pub fn ioctl(h: *mut c_void, code: u32, inp: &[u8], out: &mut [u8]) -> Option<u32> {
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(h, code, inp.as_ptr() as *const c_void, inp.len() as u32,
                        out.as_mut_ptr() as *mut c_void, out.len() as u32, &mut ret, std::ptr::null_mut())
    };
    if ok != 0 { Some(ret) } else { None }
}

fn bus_name(t: u32) -> &'static str {
    match t {
        1 => "SCSI", 3 => "ATA", 7 => "USB", 8 => "RAID", 10 => "SAS", 11 => "SATA",
        12 => "SD", 13 => "MMC", 14 => "Virtual", 17 => "NVMe", _ => "",
    }
}

fn cstr_at(buf: &[u8], off: u32) -> String {
    if off == 0 || off as usize >= buf.len() { return String::new(); }
    let s = &buf[off as usize..];
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..end]).trim().to_string()
}

fn media_disk_number() -> Option<u32> {
    let (l, _) = find_media()?;
    let h = open_dev(&format!("\\\\.\\{l}:"))?;
    let mut out = [0u8; 12];
    let r = ioctl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut out);
    unsafe { CloseHandle(h) };
    r?;
    let dn: StorageDeviceNumber = unsafe { std::ptr::read_unaligned(out.as_ptr() as *const _) };
    if dn.device_type == FILE_DEVICE_DISK { Some(dn.device_number) } else { None }
}

pub fn list_disks() -> Vec<Disk> {
    let media = media_disk_number();
    let mut v = Vec::new();
    for n in 0..32u32 {
        let Some(h) = open_dev(&format!("\\\\.\\PhysicalDrive{n}")) else { continue };
        let mut len = [0u8; 8];
        let size = ioctl(h, IOCTL_DISK_GET_LENGTH_INFO, &[], &mut len).map(|_| u64::from_le_bytes(len)).unwrap_or(0);
        let q = StoragePropertyQuery { property_id: 0, query_type: 0, extra: [0; 4] };
        let qb = unsafe { std::slice::from_raw_parts(&q as *const _ as *const u8, std::mem::size_of::<StoragePropertyQuery>()) };
        let mut buf = vec![0u8; 1024];
        let (mut model, mut bus) = (String::new(), "");
        if ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, qb, &mut buf).is_some() {
            // STORAGE_DEVICE_DESCRIPTOR: VendorIdOffset @12, ProductIdOffset @16, BusType @28
            let rd = |o: usize| u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
            let vendor = cstr_at(&buf, rd(12));
            let product = cstr_at(&buf, rd(16));
            model = if vendor.is_empty() || product.starts_with(&vendor) { product } else { format!("{vendor} {product}") };
            bus = bus_name(rd(28));
        }
        unsafe { CloseHandle(h) };
        if size < 8 * 1024 * 1024 * 1024 { continue; } // меньше 8 ГБ: картридеры и прочее
        if model.is_empty() { model = "Диск".into(); }
        v.push(Disk { num: n, model, size, bus, is_media: Some(n) == media, style: Default::default(), parts: Vec::new(), ext: Vec::new(), area: (0, 0), id: [0; 16] });
    }
    crate::parts::fill(&mut v);
    v
}

pub fn gib(b: u64) -> String {
    let g = b as f64 / (1024.0 * 1024.0 * 1024.0);
    if g >= 1000.0 { format!("{:.1} ТБ", g / 1024.0) } else { format!("{:.0} ГБ", g) }
}

// ---------------------------------------------------------------- драйверы

#[derive(Clone, Debug, PartialEq)]
pub enum LoadState { No, Loading, Loaded, Failed, Skipped }

#[derive(Clone, Debug)]
pub struct Driver {
    pub inf: PathBuf,
    pub name: String,
    pub class: String,
    pub checked: bool,
    pub load: LoadState,
    /// файлы, которые перечислены в .inf, но которых нет рядом: такой драйвер DISM не примет
    pub missing: Vec<String>,
}

pub fn inf_text(p: &Path) -> String {
    let Ok(bytes) = std::fs::read(p) else { return String::new() };
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

fn inf_class(p: &Path) -> String {
    let text = inf_text(p);
    for line in text.lines().take(400) {
        let l = line.trim();
        let lower = l.to_ascii_lowercase();
        if lower.starts_with("class") && !lower.starts_with("classguid") {
            if let Some((_, v)) = l.split_once('=') {
                return v.split(';').next().unwrap_or("").trim().trim_matches('"').to_string();
            }
        }
    }
    String::new()
}

/// имена всех файлов папки и вложенных в неё, строчными буквами
fn file_names(dir: &Path, depth: u32, out: &mut HashSet<String>) {
    if depth > 8 { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() { file_names(&p, depth + 1, out); } else { out.insert(e.file_name().to_string_lossy().to_lowercase()); }
    }
}

/// сжатый вид имени: «имя.sys» → «имя.sy_», «a.h» → «a.h_»
pub fn packed_name(low: &str) -> String {
    let mut s = low.to_string();
    if low.rsplit_once('.').is_some_and(|(_, ext)| ext.chars().count() >= 3) { s.pop(); }
    s.push('_');
    s
}

/// чего из списка [SourceDisksFiles] нет среди файлов драйвера (сжатый вид «имя.sy_» тоже считается)
fn missing_files(inf: &str, have: &HashSet<String>) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut on = false;
    for line in inf.lines() {
        let l = line.split(';').next().unwrap_or("").trim();
        if let Some(s) = l.strip_prefix('[') {
            let s = s.split(']').next().unwrap_or("").trim().to_ascii_lowercase();
            on = s == "sourcedisksfiles" || s == "sourcedisksfiles.amd64";
            continue;
        }
        if !on { continue; }
        let Some((name, _)) = l.split_once('=') else { continue };
        let name = name.trim().trim_matches('"').trim();
        if name.is_empty() || name.contains('%') { continue; }
        let low = name.to_lowercase();
        if !have.contains(&low) && !have.contains(&packed_name(&low)) && !v.iter().any(|x| x.eq_ignore_ascii_case(name)) { v.push(name.to_string()); }
    }
    v
}

/// «нет файла X» или «нет файлов: X и ещё N»
pub fn missing_text(m: &[String]) -> String {
    match m {
        [] => String::new(),
        [a] => format!("нет файла {a}"),
        [a, rest @ ..] => format!("нет файлов: {a} и ещё {}", rest.len()),
    }
}

fn scan_dir(dir: &Path, depth: u32, out: &mut Vec<Driver>) {
    if depth > 8 || out.len() > 3000 { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut have: Option<HashSet<String>> = None;
    for e in rd.flatten() {
        let p = e.path();
        // временные файлы «Найти экраны»
        if e.file_name().to_string_lossy().starts_with("mimi_pe") { continue; }
        if p.is_dir() {
            scan_dir(&p, depth + 1, out);
        } else if p.extension().map(|x| x.eq_ignore_ascii_case("inf")).unwrap_or(false) {
            let parent = p.parent().and_then(|x| x.file_name()).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let file = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let class = inf_class(&p);
            let have = have.get_or_insert_with(|| { let mut h = HashSet::new(); file_names(dir, 0, &mut h); h });
            let missing = missing_files(&inf_text(&p), have);
            out.push(Driver { name: format!("{parent} / {file}"), inf: p, class, checked: true, load: LoadState::No, missing });
        }
    }
}

/// драйверы из папок Drivers на всех дисках и вшитые в установщик
pub fn scan_driver_roots() -> Vec<Driver> {
    let mut roots: Vec<PathBuf> = vec![PathBuf::from("X:\\MimiOS\\Drivers")];
    for l in drive_letters() {
        if l == 'X' { continue; }
        let dt = unsafe { GetDriveTypeW(wide(&format!("{l}:\\")).as_ptr()) };
        if dt < 2 { continue; }
        roots.push(PathBuf::from(format!("{l}:\\Drivers")));
        roots.push(PathBuf::from(format!("{l}:\\MimiOS\\Drivers")));
    }
    let mut v = Vec::new();
    for r in roots.iter().filter(|r| r.is_dir()) {
        scan_dir(r, 0, &mut v);
    }
    v
}

pub fn scan_folder(dir: &Path) -> Vec<Driver> {
    let mut v = Vec::new();
    scan_dir(dir, 0, &mut v);
    v
}

/// в среду установки грузим только то, что нужно для дисков, сети и ввода
pub fn should_load_in_pe(class: &str) -> bool {
    matches!(class.to_ascii_lowercase().as_str(), "scsiadapter" | "hdc" | "net" | "usb" | "hidclass" | "keyboard" | "mouse")
}

pub fn drvload(inf: &Path) -> bool {
    run_quiet("drvload.exe", &[inf.to_string_lossy().as_ref()]).map(|(c, _)| c == 0).unwrap_or(false)
}

/// drvload со своей временной папкой и с полным ответом
pub fn drvload_in(inf: &Path, tmp: Option<&Path>) -> std::io::Result<(i32, String)> {
    let mut c = Command::new("drvload.exe");
    c.arg(inf).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
    if let Some(t) = tmp { c.env("TEMP", t).env("TMP", t); }
    let o = c.output()?;
    Ok((o.status.code().unwrap_or(-1), format!("{}{}", decode(&o.stdout), decode(&o.stderr))))
}

// ---------------------------------------------------------------- процессы

/// вывод консольных программ: UTF-8, а если это не он — кодировка OEM (diskpart и DISM пишут по-русски в cp866)
fn decode(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) { return s.to_string(); }
    #[link(name = "kernel32")] extern "system" { fn MultiByteToWideChar(cp: u32, fl: u32, s: *const u8, n: i32, w: *mut u16, wn: i32) -> i32; }
    unsafe {
        let n = MultiByteToWideChar(1, 0, b.as_ptr(), b.len() as i32, std::ptr::null_mut(), 0).max(0);
        let mut w = vec![0u16; n as usize];
        MultiByteToWideChar(1, 0, b.as_ptr(), b.len() as i32, w.as_mut_ptr(), n);
        String::from_utf16_lossy(&w)
    }
}

pub fn run_quiet(exe: &str, args: &[&str]) -> std::io::Result<(i32, String)> {
    let out = Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).output()?;
    let mut s = decode(&out.stdout);
    s.push_str(&decode(&out.stderr));
    Ok((out.status.code().unwrap_or(-1), s))
}

/// процесс с разбором процента из вывода (DISM пишет "[==== 45.0% ====]")
fn run_progress(exe: &str, args: &[String], mut on_pct: impl FnMut(f32)) -> std::io::Result<(i32, String)> {
    let mut child = Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut so = child.stdout.take().unwrap();
    let mut all = Vec::new();
    let mut buf = [0u8; 512];
    let mut tail = String::new();
    loop {
        let n = so.read(&mut buf)?;
        if n == 0 { break; }
        all.extend_from_slice(&buf[..n]);
        tail.push_str(&String::from_utf8_lossy(&buf[..n]));
        if let Some(i) = tail.rfind('%') {
            let head = &tail[..i];
            let start = head.rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).map(|j| j + 1).unwrap_or(0);
            if let Ok(p) = head[start..].replace(',', ".").parse::<f32>() { on_pct(p.clamp(0.0, 100.0)); }
            tail = tail[i + 1..].to_string();
        }
        if tail.len() > 4096 { tail.clear(); }
    }
    let mut err = Vec::new();
    if let Some(mut e) = child.stderr.take() { let _ = e.read_to_end(&mut err); }
    let code = child.wait()?.code().unwrap_or(-1);
    let mut s = decode(&all);
    s.push_str(&decode(&err));
    Ok((code, s))
}

// ---------------------------------------------------------------- установка

#[derive(Default, Clone)]
pub struct Progress {
    pub pct: f32,
    pub step: usize,
    pub label: String,
    pub done: bool,
    pub error: Option<String>,
    pub log: String,
    /// драйверы, которые не попали в систему: об этом говорит последний экран
    pub failed: Vec<String>,
    /// когда установка закончится, если дальше пойдёт так же
    pub ends: Option<Instant>,
    /// скорость чтения флешки, МБ/с
    pub speed: f32,
    /// первый вход: нужен ответ с экрана Wi-Fi; ответ получен
    pub ask_net: bool,
    pub net_done: bool,
    /// новые драйверы просят перезагрузку
    pub reboot: bool,
}

/// сколько секунд осталось распаковывать: по первым процентам судить рано
fn left(pct: f32, spent: f32) -> Option<f32> { (pct >= 2.0 && spent >= 5.0).then(|| spent * (100.0 - pct) / pct) }
/// примерно столько занимают один драйвер и всё после распаковки, секунды
const DRIVER_S: f32 = 8.0;
const TAIL_S: f32 = 25.0;

/// «меньше минуты», «около 5 минут»
pub fn minutes(s: u64) -> String {
    let m = s.div_ceil(60);
    match m { 0 | 1 => "меньше минуты".into(), _ if m % 10 == 1 && m % 100 != 11 => format!("около {m} минуты"), _ => format!("около {m} минут") }
}

pub type Shared = Arc<Mutex<Progress>>;

pub struct Plan {
    pub target: crate::parts::Target,
    /// диск, каким он был на экране подтверждения
    pub disk: Disk,
    pub user: String,
    pub pass: String,
    pub pc: String,
    pub drivers: Vec<PathBuf>,
    pub demo: bool,
    /// выбор программ и оформления для первого входа (choices.txt)
    pub choices: String,
}

pub const STEPS: [&str; 5] = ["Готовлю диск", "Распаковываю систему", "Добавляю драйверы", "Настраиваю загрузку", "Последние штрихи"];

fn set(p: &Shared, step: usize, pct: f32, label: &str) {
    let mut g = p.lock().unwrap();
    g.step = step;
    g.pct = pct;
    g.label = label.to_string();
}

fn log(p: &Shared, s: &str) {
    p.lock().unwrap().log.push_str(s);
    p.lock().unwrap().log.push('\n');
}

pub fn install(plan: Plan, p: Shared) {
    let r = if plan.demo { install_demo(&p) } else { install_real(&plan, &p) };
    let mut g = p.lock().unwrap();
    match r {
        Ok(()) => { g.pct = 100.0; g.done = true; }
        Err(e) => { g.error = Some(e); }
    }
}

fn install_demo(p: &Shared) -> Result<(), String> {
    {
        let mut g = p.lock().unwrap();
        (g.ends, g.speed) = (Some(Instant::now() + Duration::from_secs(9)), 34.0);
    }
    for (i, s) in STEPS.iter().enumerate() {
        let n = if i == 1 { 60 } else { 12 };
        for k in 0..n {
            let base = [0.0, 5.0, 85.0, 92.0, 97.0][i];
            let span = [5.0, 80.0, 7.0, 5.0, 3.0][i];
            set(p, i, base + span * k as f32 / n as f32, s);
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    }
    Ok(())
}

fn install_real(plan: &Plan, p: &Shared) -> Result<(), String> {
    let uefi = is_uefi();
    let (media, image) = find_media().ok_or("Не нашла установочный носитель (sources\\install.esd). Флешка на месте?")?;
    let w = free_letter(&['W'], &[]);
    let s = free_letter(&['S'], &[w]);
    log(p, &format!("uefi={uefi} target={:?} image={} W={w} S={s}", plan.target, image.display()));

    // 1. разметка
    set(p, 0, 1.0, STEPS[0]);
    let drivers = keep_drivers(plan)?;
    let (out, boot) = crate::parts::prepare(&plan.target, &plan.disk, uefi, w, s)?;
    log(p, &out);

    // 2. образ
    set(p, 1, 5.0, STEPS[1]);
    let mut args = vec!["/English".into(), "/Apply-Image".into(), format!("/ImageFile:{}", image.display()), "/Index:1".into(), format!("/ApplyDir:{w}:\\")];
    // образ больше 4 ГБ на FAT32 лежит частями: install.swm, install2.swm…
    if image.extension().is_some_and(|e| e == "swm") { args.push(format!("/SWMFile:{}", image.with_file_name("install*.swm").display())); }
    let bytes = image_size(&image) as f32;
    let (pc, t) = (p.clone(), Instant::now());
    let after = drivers.len() as f32 * DRIVER_S + TAIL_S;
    let (code, out) = run_progress("dism.exe", &args, |x| {
        set(&pc, 1, 5.0 + 0.8 * x, STEPS[1]);
        let spent = t.elapsed().as_secs_f32();
        if let Some(s) = left(x, spent) {
            let mut g = pc.lock().unwrap();
            g.ends = Some(Instant::now() + Duration::from_secs_f32(s + after));
            g.speed = bytes * x / 100.0 / spent / 1e6;
        }
    }).map_err(|e| e.to_string())?;
    p.lock().unwrap().ends = Some(Instant::now() + Duration::from_secs_f32(after));
    log(p, &out);
    if code != 0 {
        return Err(format!("DISM не смог распаковать образ (код {code}).\n{}", last_lines(&out, 6)));
    }

    // 3. драйверы
    set(p, 2, 85.0, STEPS[2]);
    let n = drivers.len().max(1);
    let mut again: Vec<Again> = Vec::new();
    let t = Instant::now();
    for (i, inf) in drivers.iter().enumerate() {
        if i > 0 { p.lock().unwrap().ends = Some(Instant::now() + t.elapsed() / i as u32 * (drivers.len() - i) as u32 + Duration::from_secs_f32(TAIL_S)); }
        set(p, 2, 85.0 + 7.0 * i as f32 / n as f32, &format!("{} ({}/{})", STEPS[2], i + 1, drivers.len()));
        let r = run_quiet("dism.exe", &["/English", &format!("/Image:{w}:\\"), "/Add-Driver", &format!("/Driver:{}", inf.display()), "/ForceUnsigned"]);
        let (code, text) = match r { Ok((c, o)) => (c, last_lines(&o, 3)), Err(e) => (-1, e.to_string()) };
        log(p, &format!("driver {} -> {code}\n{text}", inf.display()));
        // 3010: драйвер принят, нужна перезагрузка
        if code != 0 && code != 3010 {
            let mut have = HashSet::new();
            if let Some(d) = inf.parent() { file_names(d, 0, &mut have); }
            let why = missing_text(&missing_files(&inf_text(inf), &have));
            // имя папки берём с исходного места: перенесённые в память лежат в папках с номерами
            let dir = plan.drivers.get(i).unwrap_or(inf).parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            // файлы на месте, но не встал: ещё одна попытка будет при первом входе, уже в самой системе
            if why.is_empty() { again.push(Again { inf: inf.clone(), name: dir, code }); continue; }
            log(p, &format!("driver failed: {dir}: {why}"));
            p.lock().unwrap().failed.push(format!("{dir}: {why}"));
        }
    }
    if !again.is_empty() {
        let to = PathBuf::from(format!("{w}:\\Windows\\Setup\\MimiOS\\drivers"));
        let (list, lost) = save_again(&again, &to, |need| need + (8 << 30) < free_space(w));
        log(p, &format!("drivers again at first logon:\n{list}"));
        for a in lost {
            log(p, &format!("driver failed: {}: код {}", a.name, a.code));
            p.lock().unwrap().failed.push(format!("{}: код {}", a.name, a.code));
        }
    }

    // 4. загрузчик
    set(p, 3, 92.0, STEPS[3]);
    let win = format!("{w}:\\Windows");
    let (code, out) = if uefi {
        run_quiet("bcdboot.exe", &[&win, "/s", &format!("{s}:"), "/f", "UEFI", "/l", "ru-RU"])
    } else {
        run_quiet("bcdboot.exe", &[&win, "/s", &format!("{boot}:"), "/f", "BIOS", "/l", "ru-RU"])
    }.map_err(|e| e.to_string())?;
    log(p, &out);
    if code != 0 {
        return Err(format!("Не получилось записать загрузчик (код {code}).\n{}", last_lines(&out, 4)));
    }
    if !uefi {
        // код загрузки диска: там мог остаться загрузчик другой системы
        let bs = format!("{media}:\\boot\\bootsect.exe");
        match run_quiet(&bs, &["/nt60", &format!("{boot}:"), "/mbr", "/force"]) {
            Ok((0, o)) => log(p, &o),
            r => { log(p, &format!("bootsect: {r:?}")); return Err("Не получилось записать код загрузки на диск".into()); }
        }
    }
    // логотип загрузки MimiOS (HackBGRT): только UEFI и только при выключенной Secure Boot
    if uefi {
        if secure_boot() { log(p, "bootlogo: Secure Boot on, skipped"); } else { bootlogo(s, p); }
    }

    // 5. ответы для первого запуска
    set(p, 4, 97.0, STEPS[4]);
    let panther = PathBuf::from(format!("{w}:\\Windows\\Panther"));
    let _ = std::fs::create_dir_all(&panther);
    std::fs::write(panther.join("unattend.xml"), unattend(&plan.user, &plan.pass, &plan.pc)).map_err(|e| e.to_string())?;
    let logdir = PathBuf::from(format!("{w}:\\Windows\\Setup\\MimiOS"));
    let _ = std::fs::create_dir_all(&logdir);
    if let Ok(t) = std::fs::read_to_string(crate::slim::LOG) { log(p, &t); }
    // журналы среды установки живут в памяти и пропали бы после перезагрузки
    for (from, to) in [("X:\\Windows\\INF\\setupapi.dev.log", "pe_setupapi.log"), ("X:\\Windows\\Logs\\DISM\\dism.log", "pe_dism.log")] {
        let _ = std::fs::copy(from, logdir.join(to));
    }
    // первый вход выполняет этот же установщик: в образе может лежать прежняя версия
    if let Ok(me) = std::env::current_exe() {
        if let Err(e) = std::fs::copy(&me, logdir.join("MimiSetup.exe")) { log(p, &format!("MimiSetup copy: {e}")); }
    }
    let _ = std::fs::write(logdir.join("install.log"), p.lock().unwrap().log.clone());
    let _ = std::fs::write(logdir.join("choices.txt"), &plan.choices);
    Ok(())
}

/// вес образа; у разбитого — всех частей
fn image_size(image: &Path) -> u64 {
    let split = image.extension().is_some_and(|e| e == "swm");
    if !split { return image.metadata().map(|m| m.len()).unwrap_or(0); }
    let Some(rd) = image.parent().and_then(|d| std::fs::read_dir(d).ok()) else { return 0 };
    rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("swm"))).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()
}

/// драйвер, который DISM не принял, хотя все файлы на месте
struct Again { inf: PathBuf, name: String, code: i32 }

/// список для первого входа: строки «путь к .inf внутри drivers|название»
const AGAIN_LIST: &str = "list.txt";

/// сложить непринятые драйверы в папку to: каждую папку-источник один раз. Возвращает список и то, что не поместилось
fn save_again<'a>(v: &'a [Again], to: &Path, fits: impl Fn(u64) -> bool) -> (String, Vec<&'a Again>) {
    let (mut list, mut lost) = (String::new(), Vec::new());
    // папка внутри другой папки из списка скопируется вместе с ней
    let mut roots: Vec<&Path> = v.iter().filter_map(|a| a.inf.parent()).collect();
    roots.sort();
    roots.dedup();
    let all = roots.clone();
    roots.retain(|r| !all.iter().any(|o| o != r && r.starts_with(o)));
    for (i, root) in roots.iter().enumerate() {
        let dir = to.join(i.to_string());
        let ok = fits(dir_size(root)) && copy_dir(root, &dir).is_ok();
        if !ok { let _ = std::fs::remove_dir_all(&dir); }
        for a in v {
            let Ok(rel) = a.inf.strip_prefix(root) else { continue };
            if ok { list.push_str(&format!("{i}\\{}|{}\n", rel.display(), a.name)); } else { lost.push(a); }
        }
    }
    if !list.is_empty() && std::fs::write(to.join(AGAIN_LIST), &list).is_err() {
        let _ = std::fs::remove_dir_all(to);
        return (String::new(), v.iter().collect());
    }
    (list, lost)
}

/// коды pnputil: 0 — встал, 3010 и 1641 — встал и ждёт перезагрузки, 259 — принят системой,
/// но подходящего устройства сейчас нет или у него уже есть драйвер не хуже
fn pnputil_ok(code: i32) -> bool { matches!(code, 0 | 259 | 1641 | 3010) }

/// вторая попытка при первом входе: ставятся только драйверы из списка. Папки, где всё встало, удаляются.
/// Возвращает журнал и названия с причиной для последнего экрана
fn install_again(dir: &Path, mut run: impl FnMut(&Path) -> (i32, String)) -> (String, Vec<String>) {
    let list = std::fs::read_to_string(dir.join(AGAIN_LIST)).unwrap_or_default();
    let (mut out, mut failed) = (String::new(), Vec::new());
    let (mut seen, mut bad) = (Vec::new(), HashSet::new());
    for (rel, name) in list.lines().filter_map(|l| l.split_once('|')) {
        let root = rel.split('\\').next().unwrap_or("").to_string();
        if !seen.contains(&root) { seen.push(root.clone()); }
        let (code, text) = run(&dir.join(rel));
        out.push_str(&format!("{rel} ({name}) -> {code}\n{text}\n"));
        if !pnputil_ok(code) { bad.insert(root); failed.push(format!("{name}: код {code}")); }
    }
    for r in seen.iter().filter(|r| !r.is_empty() && !bad.contains(*r)) { let _ = std::fs::remove_dir_all(dir.join(r)); }
    if failed.is_empty() { let _ = std::fs::remove_dir_all(dir); }
    (out, failed)
}

/// Secure Boot включена (в WinPE это видно в реестре)
fn secure_boot() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let key: Vec<u16> = "SYSTEM\\CurrentControlSet\\Control\\SecureBoot\\State\0".encode_utf16().collect();
    let name: Vec<u16> = "UEFISecureBootEnabled\0".encode_utf16().collect();
    let mut v: u32 = 0;
    let mut n: u32 = 4;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut c_void, &mut n) };
    r == 0 && v == 1
}

/// HackBGRT вместо загрузчика Windows: он показывает логотип MimiOS и запускает оригинальный bootmgfw.efi
fn bootlogo(esp: char, p: &Shared) {
    let src = PathBuf::from("X:\\MimiOS\\HackBGRT");
    if !src.join("loader.efi").exists() { log(p, "bootlogo: no files"); return; }
    let dir = PathBuf::from(format!("{esp}:\\EFI\\HackBGRT"));
    let ms = PathBuf::from(format!("{esp}:\\EFI\\Microsoft\\Boot\\bootmgfw.efi"));
    // копия от прошлой установки не годится: загрузчик только что записан заново
    let mut kept = false;
    let r = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        for f in ["loader.efi", "config.txt", "splash.bmp"] { std::fs::copy(src.join(f), dir.join(f))?; }
        std::fs::copy(&ms, dir.join("bootmgfw-original.efi"))?;
        kept = true;
        std::fs::copy(src.join("loader.efi"), &ms)?;
        Ok(())
    })();
    match r {
        Ok(()) => log(p, "bootlogo: installed"),
        Err(e) => {
            // загрузчик Windows должен остаться рабочим в любом случае
            let orig = dir.join("bootmgfw-original.efi");
            if kept { let _ = std::fs::copy(&orig, &ms); }
            log(p, &format!("bootlogo: failed {e}"));
        }
    }
}

pub fn last_lines(s: &str, n: usize) -> String {
    let v: Vec<&str> = s.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.contains('%')).collect();
    v[v.len().saturating_sub(n)..].join("\n")
}

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}

/// пароль в unattend: base64(UTF-16LE(пароль + "Password"))
fn pw(pass: &str) -> String {
    let s = format!("{pass}Password");
    let bytes: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    b64(&bytes)
}

pub fn unattend(user: &str, pass: &str, pc: &str) -> String {
    let (u, c) = (xml_esc(user), xml_esc(pc));
    let pwd = pw(pass);
    let sh = r#"processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS""#;
    format!(r#"<?xml version="1.0" encoding="utf-8"?>
<unattend xmlns="urn:schemas-microsoft-com:unattend" xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State">
  <settings pass="specialize">
    <component name="Microsoft-Windows-Shell-Setup" {sh}>
      <ComputerName>{c}</ComputerName>
      <RegisteredOwner>{u}</RegisteredOwner>
      <RegisteredOrganization>MimiOS</RegisteredOrganization>
      <TimeZone>FLE Standard Time</TimeZone>
    </component>
  </settings>
  <settings pass="oobeSystem">
    <component name="Microsoft-Windows-International-Core" {sh}>
      <InputLocale>0419:00000419;0409:00000409</InputLocale>
      <SystemLocale>ru-RU</SystemLocale>
      <UILanguage>ru-RU</UILanguage>
      <UserLocale>ru-RU</UserLocale>
    </component>
    <component name="Microsoft-Windows-Shell-Setup" {sh}>
      <OOBE>
        <HideEULAPage>true</HideEULAPage>
        <HideOEMRegistrationScreen>true</HideOEMRegistrationScreen>
        <HideOnlineAccountScreens>true</HideOnlineAccountScreens>
        <HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>
        <HideLocalAccountScreen>true</HideLocalAccountScreen>
        <NetworkLocation>Home</NetworkLocation>
        <ProtectYourPC>3</ProtectYourPC>
        <SkipMachineOOBE>true</SkipMachineOOBE>
        <SkipUserOOBE>true</SkipUserOOBE>
      </OOBE>
      <UserAccounts>
        <LocalAccounts>
          <LocalAccount wcm:action="add">
            <Name>{u}</Name>
            <DisplayName>{u}</DisplayName>
            <Group>Администраторы</Group>
            <Password><Value>{pwd}</Value><PlainText>false</PlainText></Password>
          </LocalAccount>
        </LocalAccounts>
      </UserAccounts>
      <AutoLogon>
        <Enabled>true</Enabled>
        <Username>{u}</Username>
        <Password><Value>{pwd}</Value><PlainText>false</PlainText></Password>
        <LogonCount>1</LogonCount>
      </AutoLogon>
      <FirstLogonCommands>
        <SynchronousCommand wcm:action="add">
          <Order>1</Order>
          <CommandLine>C:\Windows\Setup\MimiOS\MimiSetup.exe --firstlogon</CommandLine>
          <Description>MimiOS first logon</Description>
        </SynchronousCommand>
      </FirstLogonCommands>
    </component>
  </settings>
</unattend>
"#)
}

pub fn valid_user(u: &str) -> Result<(), &'static str> {
    let t = u.trim();
    if t.is_empty() { return Err("Напиши имя пользователя"); }
    if t.chars().count() > 20 { return Err("Имя длиннее 20 символов"); }
    if t.chars().any(|c| "/\\[]:;|=,+*?<>\"@".contains(c)) { return Err("В имени есть запрещённые символы"); }
    if t.ends_with('.') { return Err("Имя не может заканчиваться точкой"); }
    let l = t.to_lowercase();
    if ["administrator", "администратор", "guest", "гость", "system", "defaultaccount"].contains(&l.as_str()) {
        return Err("Это имя занято системой, придумай другое");
    }
    Ok(())
}

pub fn valid_pc(c: &str) -> Result<(), &'static str> {
    if c.is_empty() || c.len() > 15 { return Err("Имя компьютера: от 1 до 15 символов"); }
    if !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-') || c.chars().all(|ch| ch.is_ascii_digit()) {
        return Err("Имя компьютера: латиница, цифры и дефис");
    }
    Ok(())
}

// ---------------------------------------------------------------- первый вход

/// настоящий первый вход, а не показ
pub fn real_post(dir: &Path) -> bool { dir.join("steps.txt").exists() }

pub struct PostStep { pub label: String, pub cmd: String }

/// шаг, который выполняет сам установщик, а не cmd
const DRIVERS_STEP: &str = ":drivers";
const WIFI_STEP: &str = ":wifi";
const UPDATE_STEP: &str = ":update";
const DEVICES_STEP: &str = ":devices";

pub fn post_steps(dir: &Path) -> Vec<PostStep> {
    let Ok(t) = std::fs::read_to_string(dir.join("steps.txt")) else { return Vec::new() };
    let mut v: Vec<PostStep> = t.lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('|').map(|(a, b)| PostStep { label: a.trim().into(), cmd: b.trim().into() }))
        .collect();
    let step = |label: &str, cmd: &str| PostStep { label: label.into(), cmd: cmd.into() };
    let choices = std::fs::read_to_string(dir.join("choices.txt")).unwrap_or_default();
    // выбор из установщика: оформление и программы, перед уборкой (она последняя)
    let mut extra = choice_steps(&choices);
    if chosen(&choices, "on").split(',').any(|f| f == "drivers") { extra.push(step("Проверяю устройства", DEVICES_STEP)); }
    let at = v.iter().position(|s| s.cmd.to_lowercase().contains("cleanup")).unwrap_or(v.len());
    v.splice(at..at, extra);
    // сначала сеть, потом свежая Mimi: ею и ставится всё остальное
    let mut first = vec![step("Ищу интернет", WIFI_STEP), step("Обновляю Mimi", UPDATE_STEP)];
    // драйверы, которые не принял DISM: в работающей системе они часто встают. Среди них бывает и Wi-Fi
    if dir.join("drivers").join(AGAIN_LIST).is_file() { first.insert(0, step("Ставлю драйверы", DRIVERS_STEP)); }
    v.splice(0..0, first);
    v
}

/// строка из choices.txt
fn chosen(t: &str, k: &str) -> String { t.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("").trim().to_string() }

pub fn online() -> bool { crate::net::adapters().iter().any(|a| a.up && a.gateway && !a.ipv4.is_empty() && !a.ipv4.starts_with("169.254.")) }

/// подождать, пока появится интернет
fn wait_online(secs: u32) -> bool { (0..=secs).any(|i| { if i > 0 { std::thread::sleep(Duration::from_secs(1)); } online() }) }

/// спросить про Wi-Fi, если интернета нет, а адаптер есть. Ждёт ответа человека
fn ask_wifi(p: &Shared) -> &'static str {
    // адаптер и служба после загрузки просыпаются не сразу
    if (0..10).any(|_| { let ready = online() || crate::net::has_wifi(); if !ready { std::thread::sleep(Duration::from_secs(1)); } ready }) && !wait_online(3) {
        p.lock().unwrap().ask_net = true;
        while !p.lock().unwrap().net_done { std::thread::sleep(Duration::from_millis(200)); }
    }
    if online() { "online" } else { "offline" }
}

/// выполнить программу, но не дольше secs
fn run_for(mut c: Command, secs: u64) -> String {
    let t = Instant::now();
    let Ok(mut ch) = c.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return "не запустилась".into() };
    loop {
        match ch.try_wait() {
            Ok(Some(s)) => return s.code().unwrap_or(-1).to_string(),
            Ok(None) if t.elapsed().as_secs() < secs => std::thread::sleep(Duration::from_millis(300)),
            _ => { let _ = ch.kill(); return "время вышло".into(); }
        }
    }
}

/// найти драйверы для устройств, у которых их нет, и назвать те, что так и остались без драйвера
fn find_drivers(dir: &Path, p: &Shared) -> String {
    let lost = || crate::devices::list().into_iter().filter(|d| matches!(d.problem, 1 | 18 | 28)).collect::<Vec<_>>();
    let mut out = String::from("все устройства с драйверами");
    if !lost().is_empty() && online() {
        p.lock().unwrap().label = "Ищу драйверы в каталоге Microsoft".into();
        let mut c = Command::new("powershell.exe");
        let ps = dir.join("drivers.ps1");
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(&ps);
        out = match std::fs::write(&ps, include_bytes!("../assets/drivers.ps1")) { Ok(()) => run_for(c, 20 * 60), Err(e) => e.to_string() };
        if out == "3010" { p.lock().unwrap().reboot = true; }
    }
    for d in lost() { p.lock().unwrap().failed.push(format!("{}: {}", d.name, crate::devices::search_id(&d.hwid))); }
    out
}

/// шаги по choices.txt: Mimi.exe ждём через start /wait (иначе cmd не ждёт оконную программу)
pub fn choice_steps(t: &str) -> Vec<PostStep> {
    let get = |k: &str| chosen(t, k);
    let mimi = "start \"\" /wait \"%WINDIR%\\MimiOS\\Mimi.exe\"";
    let mut v = Vec::new();
    if t.trim().is_empty() { return v; }
    v.push(PostStep {
        label: "Применяю выбранное оформление".into(),
        cmd: format!("{mimi} --apply-look theme={} wall=\"{}\" avatar={} rotate={} pack={} on={}", get("theme"), get("wall"), get("avatar"), get("rotate"), get("pack"), get("on")),
    });
    for name in get("apps").split(',').map(str::trim).filter(|s| !s.is_empty()) {
        v.push(PostStep { label: format!("Ставлю {name}"), cmd: format!("{mimi} --store-install \"{name}\" --first") });
    }
    v
}

pub fn run_post(steps: Vec<PostStep>, dir: PathBuf, demo: bool, p: Shared) {
    let n = steps.len().max(1);
    let mut logtxt = String::new();
    for (i, s) in steps.iter().enumerate() {
        set(&p, i, 100.0 * i as f32 / n as f32, &s.label);
        if demo {
            std::thread::sleep(std::time::Duration::from_millis(900));
            continue;
        }
        if s.cmd == DRIVERS_STEP {
            let (out, failed) = install_again(&dir.join("drivers"), |inf| {
                run_quiet("pnputil.exe", &["/add-driver", &inf.to_string_lossy(), "/install"]).unwrap_or_else(|e| (-1, e.to_string()))
            });
            logtxt.push_str(&format!("[{i}] {}\n{out}\n", s.label));
            let _ = std::fs::write(dir.join("firstlogon.log"), &logtxt);
            p.lock().unwrap().failed = failed;
            continue;
        }
        let own = match s.cmd.as_str() {
            WIFI_STEP => Some(ask_wifi(&p).to_string()),
            // после подключения адрес приходит через несколько секунд
            UPDATE_STEP => Some(if wait_online(10) {
                let mut c = Command::new(format!("{}\\MimiOS\\Mimi.exe", std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())));
                c.arg("--update-run");
                run_for(c, 10 * 60)
            } else { "нет интернета".into() }),
            DEVICES_STEP => Some(find_drivers(&dir, &p)),
            _ => None,
        };
        if let Some(o) = own {
            logtxt.push_str(&format!("[{i}] {} -> {o}\n", s.label));
            let _ = std::fs::write(dir.join("firstlogon.log"), &logtxt);
            continue;
        }
        let r = Command::new("cmd.exe").raw_arg(format!("/d /c \"{}\"", s.cmd)).current_dir(&dir)
            .creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).output();
        match r {
            Ok(o) => logtxt.push_str(&format!("[{}] {} -> {:?}\n{}{}\n", i, s.label, o.status.code(),
                                              decode(&o.stdout), decode(&o.stderr))),
            Err(e) => logtxt.push_str(&format!("[{}] {} -> error {e}\n", i, s.label)),
        }
        let _ = std::fs::write(dir.join("firstlogon.log"), &logtxt);
    }
    let mut g = p.lock().unwrap();
    g.pct = 100.0;
    g.done = true;
}

// ---------------------------------------------------------------- починка установленной системы

#[derive(Clone, Debug)]
pub struct Installed { pub letter: char, pub users: Vec<String>, pub shell_on: bool }

#[derive(Clone, Default)]
pub struct RepairState { pub busy: Option<String>, pub msg: String, pub ok: bool, pub refresh: bool }
pub type RepairShared = Arc<Mutex<RepairState>>;

#[derive(Clone, Copy)]
pub enum RepairJob { Shell(bool), Reset, Rescue, Boot, Report }

const RUN_KEY: &str = r"HKLM\mSOFT\Microsoft\Windows\CurrentVersion\Run";
const IFEO_TM: &str = r"HKLM\mSOFT\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";

fn user_dirs(letter: char) -> Vec<(String, PathBuf)> {
    let skip = ["default", "default user", "public", "all users", "defaultuser0"];
    let Ok(rd) = std::fs::read_dir(format!("{letter}:\\Users")) else { return Vec::new() };
    let mut v: Vec<(String, PathBuf)> = rd.flatten()
        .filter(|e| e.path().join("NTUSER.DAT").exists())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .filter(|(n, _)| !skip.contains(&n.to_lowercase().as_str()))
        .collect();
    v.sort();
    v
}

/// с загруженным кустом SOFTWARE установленной системы
fn with_soft<T>(letter: char, f: impl FnOnce() -> T) -> Result<T, String> {
    let hive = format!("{letter}:\\Windows\\System32\\config\\SOFTWARE");
    let (c, out) = run_quiet("reg.exe", &["load", r"HKLM\mSOFT", &hive]).map_err(|e| e.to_string())?;
    if c != 0 { return Err(format!("Реестр системы не открылся: {}", out.trim())); }
    let r = f();
    let _ = run_quiet("reg.exe", &["unload", r"HKLM\mSOFT"]);
    Ok(r)
}

/// найти установленную MimiOS (в установщике с флешки). Не в WinPE — показать как будет, ничего не трогая
pub fn find_installed(real: bool) -> Option<Installed> {
    // проверка вне WinPE: MIMI_REPAIR_DRIVE=R — копия системы на подставном диске
    let only = std::env::var("MIMI_REPAIR_DRIVE").ok().and_then(|v| v.chars().next()).map(|c| c.to_ascii_uppercase());
    if !real && only.is_none() { return Some(Installed { letter: 'C', users: vec!["Mimi".into()], shell_on: true }); }
    for l in drive_letters() {
        if l == 'X' || only.is_some_and(|o| o != l) { continue; }
        if Path::new(&format!("{l}:\\Windows\\MimiOS\\Mimi.exe")).exists() {
            let shell_on = with_soft(l, || run_quiet("reg.exe", &["query", RUN_KEY, "/v", "MimiShell"]).map(|r| r.0 == 0).unwrap_or(false)).unwrap_or(true);
            return Some(Installed { letter: l, users: user_dirs(l).into_iter().map(|u| u.0).collect(), shell_on });
        }
    }
    None
}

/// драйверы с раздела, который сейчас сотрётся, переносятся в память; остальные ставятся со своего места
fn keep_drivers(plan: &Plan) -> Result<Vec<PathBuf>, String> {
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut out = Vec::new();
    for inf in &plan.drivers {
        let (Some(dir), Some(name)) = (inf.parent(), inf.file_name()) else { continue };
        if !crate::parts::on_target(dir, &plan.target, &plan.disk) { out.push(inf.clone()); continue; }
        if !moved.iter().any(|m| m.0 == dir) {
            let to = PathBuf::from(format!("X:\\MimiOS\\kept\\{}", moved.len()));
            if dir_size(dir) + (64 << 20) > crate::parts::free_space("X:\\") {
                return Err("Папка Drivers лежит на разделе, который будет стёрт, и слишком большая, чтобы её сохранить. Перенеси её на флешку или сними галочки с драйверов. Диск не изменён".into());
            }
            copy_dir(dir, &to).map_err(|e| format!("Не получилось сохранить драйверы: {e}. Диск не изменён"))?;
            moved.push((dir.to_path_buf(), to));
        }
        if let Some(m) = moved.iter().find(|m| m.0 == dir) { out.push(m.1.join(name)); }
    }
    Ok(out)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_name().to_string_lossy().starts_with("mimi_pe") { continue; }
        let t = e.file_type()?;
        if t.is_dir() { copy_dir(&e.path(), &to.join(e.file_name()))?; } else if t.is_file() { std::fs::copy(e.path(), to.join(e.file_name()))?; }
    }
    Ok(())
}

pub fn dir_size(p: &Path) -> u64 { tally(p).1 }

/// сколько в папке файлов и байт
fn tally(p: &Path) -> (u64, u64) {
    let Ok(rd) = std::fs::read_dir(p) else { return (0, 0) };
    rd.flatten().map(|e| {
        let ft = e.file_type();
        match ft {
            Ok(t) if t.is_symlink() => (0, 0),
            Ok(t) if t.is_dir() => tally(&e.path()),
            _ => (1, e.metadata().map(|m| m.len()).unwrap_or(0)),
        }
    }).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
}

fn human(b: u64) -> String {
    let m = b as f64 / (1024.0 * 1024.0);
    if m < 1024.0 { format!("{:.0} МБ", m.max(1.0)) } else { format!("{:.1} ГБ", m / 1024.0) }
}

fn free_space(letter: char) -> u64 {
    let mut free: u64 = 0;
    let root = wide(&format!("{letter}:\\"));
    unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(root.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()); }
    free
}

pub fn repair(inst: Installed, job: RepairJob, real: bool, st: RepairShared) {
    let label = match job {
        RepairJob::Shell(true) => "Включаю оболочку…", RepairJob::Shell(false) => "Выключаю оболочку…",
        RepairJob::Reset => "Сбрасываю настройки…", RepairJob::Rescue => "Считаю файлы…",
        RepairJob::Boot => "Чиню загрузчик…", RepairJob::Report => "Собираю отчёт…",
    };
    *st.lock().unwrap() = RepairState { busy: Some(label.into()), msg: String::new(), ok: false, refresh: false };
    std::thread::spawn(move || {
        let r = if real { repair_real(&inst, job, &st) } else { std::thread::sleep(std::time::Duration::from_millis(900)); Ok("Готово (пробный режим)".into()) };
        let mut g = st.lock().unwrap();
        g.busy = None;
        g.refresh = true;
        match r { Ok(m) => { g.msg = m; g.ok = true; } Err(e) => { g.msg = e; g.ok = false; } }
    });
}

fn repair_real(inst: &Installed, job: RepairJob, st: &RepairShared) -> Result<String, String> {
    let l = inst.letter;
    match job {
        RepairJob::Boot => fix_boot(l),
        RepairJob::Report => {
            let t = crate::report::text("Отчёт с экрана «Починка»", STEPS.len(), "", &list_disks(), &[]);
            crate::report::save_anywhere(&t, &crate::report::system_logs(l)).map(|d| format!("Отчёт лежит в {}", d.display()))
        }
        RepairJob::Shell(on) => {
            let ok = with_soft(l, || {
                if on {
                    let a = run_quiet("reg.exe", &["add", RUN_KEY, "/v", "MimiShell", "/t", "REG_EXPAND_SZ", "/d", r#""%SystemRoot%\MimiOS\Mimi.exe" --shell"#, "/f"]);
                    let _ = run_quiet("reg.exe", &["add", IFEO_TM, "/v", "Debugger", "/t", "REG_SZ", "/d", r#""C:\Windows\MimiOS\Mimi.exe" --monitor"#, "/f"]);
                    a.map(|r| r.0 == 0).unwrap_or(false)
                } else {
                    let a = run_quiet("reg.exe", &["delete", RUN_KEY, "/v", "MimiShell", "/f"]);
                    // диспетчер задач — обычный, на случай если и Mimi Monitor не открывается
                    let _ = run_quiet("reg.exe", &["delete", IFEO_TM, "/v", "Debugger", "/f"]);
                    a.map(|r| r.0 == 0).unwrap_or(false)
                }
            })?;
            if !ok { return Err("Не получилось изменить автозапуск".into()); }
            Ok(if on { "Оболочка Mimi снова включена".into() } else { "Готово: после перезагрузки будет обычная панель задач".into() })
        }
        RepairJob::Reset => {
            let users = user_dirs(l);
            let mut n = 0;
            for (name, dir) in &users {
                let hive = dir.join("NTUSER.DAT").to_string_lossy().to_string();
                if run_quiet("reg.exe", &["load", r"HKLM\mUSER", &hive]).map(|r| r.0 == 0).unwrap_or(false) {
                    let _ = run_quiet("reg.exe", &["delete", r"HKLM\mUSER\Software\MimiOS", "/f"]);
                    let _ = run_quiet("reg.exe", &["unload", r"HKLM\mUSER"]);
                    n += 1;
                } else {
                    st.lock().unwrap().busy = Some(format!("Пропускаю {name}: профиль занят"));
                }
            }
            if n == 0 { return Err("Ни один профиль не открылся".into()); }
            Ok(format!("Настройки сброшены: {n} из {}", users.len()))
        }
        RepairJob::Rescue => {
            let Some((media, _)) = find_media() else { return Err("Флешка MimiOS не найдена".into()) };
            rescue(&user_dirs(l), Path::new(&format!("{media}:\\")), free_space(media), st)
        }
    }
}

/// личные файлы — на флешку. Каждый раз в новую папку: прежняя копия может оказаться единственной целой
fn rescue(users: &[(String, PathBuf)], to: &Path, free: u64, st: &RepairShared) -> Result<String, String> {
    let list: Vec<(String, PathBuf)> = users.iter().flat_map(|(n, d)| ["Desktop", "Documents", "Pictures", "Downloads", "Music", "Videos"].map(|f| (format!("{n}\\{f}"), d.join(f)))).filter(|x| x.1.exists()).collect();
    let (files, total) = list.iter().map(|x| tally(&x.1)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    if files == 0 { return Err("Ничего не скопировано: личных файлов не нашлось или диск не читается".into()); }
    if total + 64 * 1024 * 1024 > free {
        return Err(format!("На флешке мало места: нужно {}, свободно {}", human(total), human(free)));
    }
    let root = (1..).map(|i| to.join(if i == 1 { "MimiRescue".into() } else { format!("MimiRescue {i}") })).find(|p| !p.exists()).unwrap();
    let mut failed = 0;
    for (name, src) in &list {
        st.lock().unwrap().busy = Some(format!("Копирую {name}…"));
        // /XJ: без петель вроде «Мои рисунки»; коды robocopy до 8 — успех
        let c = run_quiet("robocopy.exe", &[&src.to_string_lossy(), &root.join(name).to_string_lossy(), "/E", "/XJ", "/R:0", "/W:0", "/NP", "/NFL", "/NDL", "/NJH", "/NJS"]).map(|r| r.0).unwrap_or(16);
        if c >= 8 { failed += 1; }
    }
    // считаем то, что правда лежит на флешке
    let (got, size) = tally(&root);
    let m = format!("Скопировано файлов: {got} ({}), папка {}", human(size), root.display());
    if failed > 0 || got < files { Err(format!("{m}. Всего файлов было {files}, папок с ошибками: {failed}")) } else { Ok(m) }
}

/// записать загрузчик заново. Повреждённый список систем (BCD) мешает bcdboot: откладываем его и пробуем ещё раз
fn write_boot(win: &str, to: char, fw: &str) -> Result<(), String> {
    let run = || run_quiet("bcdboot.exe", &[win, "/s", &format!("{to}:"), "/f", fw, "/l", "ru-RU"]).unwrap_or_else(|e| (-1, e.to_string()));
    let (code, _) = run();
    if code == 0 { return Ok(()); }
    let bcd = PathBuf::from(format!("{to}:\\{}\\BCD", if fw == "UEFI" { "EFI\\Microsoft\\Boot" } else { "Boot" }));
    let old = bcd.with_extension("bad");
    let _ = std::fs::remove_file(&old);
    let moved = std::fs::rename(&bcd, &old).is_ok();
    let (code, out) = run();
    if code == 0 { return Ok(()); }
    if moved { let _ = std::fs::rename(&old, &bcd); }
    Err(format!("Не получилось записать загрузчик (код {code}). {}", last_lines(&out, 1)))
}

/// починить загрузчик установленной системы, не трогая её файлы
fn fix_boot(l: char) -> Result<String, String> {
    let disks = list_disks();
    let (n, part) = crate::parts::place_of(l).ok_or("Не получилось узнать, на каком диске система")?;
    let d = disks.iter().find(|d| d.num == n).ok_or("Диск с системой не найден")?;
    let (win, s) = (format!("{l}:\\Windows"), free_letter(&['S'], &[]));
    use crate::parts::{letter, Kind, Style};
    if d.style == Style::Gpt {
        if !is_uefi() { return Err("Запусти флешку в режиме UEFI: система ставилась под него".into()); }
        // загрузчик бывает и на соседнем диске, но свой важнее
        let (ed, e) = std::iter::once(d).chain(disks.iter().filter(|x| x.num != n && !x.is_media))
            .find_map(|x| x.parts.iter().find(|p| p.kind == Kind::Efi).map(|p| (x, p))).ok_or("На диске нет раздела загрузчика (EFI)")?;
        letter(ed, e, s, true)?;
        let r = write_boot(&win, s, "UEFI");
        if r.is_ok() && !secure_boot() { bootlogo(s, &Default::default()); }
        let _ = letter(ed, e, s, false);
        r?;
    } else {
        if is_uefi() { return Err("Запусти флешку в обычном режиме (BIOS, Legacy): система ставилась под него".into()); }
        let own = d.parts.iter().find(|p| p.active && !p.logical && p.num != part);
        let b = if let Some(a) = own { letter(d, a, s, true)?; s } else { l };
        let r = write_boot(&win, b, "BIOS").and_then(|_| {
            let (m, _) = find_media().ok_or("Флешка MimiOS не найдена")?;
            match run_quiet(&format!("{m}:\\boot\\bootsect.exe"), &["/nt60", &format!("{b}:"), "/mbr", "/force"]) { Ok((0, _)) => Ok(()), _ => Err("Не получилось записать код загрузки на диск".to_string()) }
        });
        if let Some(a) = own { let _ = letter(d, a, s, false); }
        r?;
    }
    Ok("Загрузчик записан заново. Перезагрузись без флешки".into())
}

/// размер с точностью, которой хватает и для служебных разделов
pub fn size(b: u64) -> String { if b < 1 << 30 { format!("{} МБ", b >> 20) } else { gib(b) } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rescue_keeps_the_first_copy() {
        let d = std::env::temp_dir().join(format!("mimi_rescue_{}", std::process::id()));
        let (docs, usb) = (d.join(r"Аня\Documents"), d.join("usb"));
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(&usb).unwrap();
        let go = || rescue(&[("Аня".into(), d.join("Аня"))], &usb, u64::MAX, &Default::default());
        // копировать нечего — это не успех, и пустая папка на флешке не нужна
        assert!(go().is_err() && !usb.join("MimiRescue").exists());
        std::fs::write(docs.join("отчёт.txt"), "первый").unwrap();
        assert!(go().unwrap().starts_with("Скопировано файлов: 1 "));
        std::fs::write(docs.join("отчёт.txt"), "второй").unwrap();
        assert!(go().unwrap().ends_with("MimiRescue 2"));
        let read = |n: &str| std::fs::read_to_string(usb.join(n).join(r"Аня\Documents\отчёт.txt")).unwrap();
        assert_eq!((read("MimiRescue"), read("MimiRescue 2")), ("первый".into(), "второй".into()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn time_left() {
        assert_eq!(left(1.0, 60.0), None);
        assert_eq!(left(50.0, 2.0), None);
        assert_eq!(left(25.0, 60.0), Some(180.0));
        assert_eq!([30, 61, 21 * 60].map(minutes), ["меньше минуты", "около 2 минут", "около 21 минуты"]);
    }

    #[test]
    fn first_logon_order() {
        let d = std::env::temp_dir().join(format!("mimi_post_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("steps.txt"), "# x\nVC|post\\vc.cmd\nУборка|post\\cleanup.cmd\n").unwrap();
        std::fs::write(d.join("choices.txt"), "apps=VLC\ntheme=dark\non=guard,drivers\npack=ready1\n").unwrap();
        let v = post_steps(&d);
        let c: Vec<&str> = v.iter().map(|s| s.cmd.as_str()).collect();
        assert_eq!((c[0], c[1], c[2]), (WIFI_STEP, UPDATE_STEP, "post\\vc.cmd"));
        assert!(c[3].ends_with("pack=ready1 on=guard,drivers") && c[4].contains("--store-install \"VLC\""));
        assert_eq!((c[5], c[6], c.len()), (DEVICES_STEP, "post\\cleanup.cmd", 7));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn driver_files() {
        let have: HashSet<String> = ["nvlddmkm.sys", "nvapi64.dl_", "a.h_"].iter().map(|s| s.to_string()).collect();
        let inf = "[SourceDisksFiles]\r\nNvLddmkm.sys = 1 ; ядро\r\nnvapi64.dll=1\r\na.h = 1\r\nNvTelemetry64.dll = 1\r\n\
                   [SourceDisksFiles.x86]\r\nold32.sys = 1\r\n[SourceDisksFiles.amd64]\r\n\"nvtelemetry64.dll\" = 1\r\nb.dll = 1,,\r\n[Other]\r\nc.dll = 1\r\n";
        assert_eq!(missing_files(inf, &have), ["NvTelemetry64.dll", "b.dll"]);
        assert_eq!(missing_text(&["a.dll".into(), "b.dll".into()]), "нет файлов: a.dll и ещё 1");
        assert_eq!(missing_text(&[]), "");
    }

    #[test]
    fn second_try_takes_only_the_rejected() {
        let d = std::env::temp_dir().join(format!("mimi_again_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in ["src/LAN/a.inf", "src/LAN/b.inf", "src/LAN/off.inf", "src/LAN/sub/c.inf", "src/WiFi/w.inf", "src/Big/x.inf"] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![b'x'; if f.contains("Big") { 5000 } else { 10 }]).unwrap();
        }
        let v: Vec<Again> = ["LAN/a.inf", "LAN/b.inf", "LAN/sub/c.inf", "WiFi/w.inf", "Big/x.inf"].iter()
            .map(|f| Again { inf: d.join("src").join(f.replace('/', "\\")), name: f.to_string(), code: 5 }).collect();
        let to = d.join("drivers");
        let (list, lost) = save_again(&v, &to, |n| n < 1000);
        assert_eq!(lost.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Big/x.inf"]);
        assert_eq!(list.lines().count(), 4);
        // две папки и список: одинаковые папки не повторяются
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 3);

        let mut ran = Vec::new();
        let (_, failed) = install_again(&to, |inf| {
            assert!(inf.is_file(), "{}", inf.display());
            let n = inf.file_name().unwrap().to_string_lossy().to_string();
            ran.push(n.clone());
            (match n.as_str() { "w.inf" => 1, "a.inf" => 259, "b.inf" => 3010, _ => 0 }, String::new())
        });
        ran.sort();
        assert_eq!(ran, ["a.inf", "b.inf", "c.inf", "w.inf"]);
        assert_eq!(failed, ["WiFi/w.inf: код 1"]);
        // осталась только папка невставшего и список
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 2);
        assert!(install_again(&to, |_| (0, String::new())).1.is_empty() && !to.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
