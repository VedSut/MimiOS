//! Какие флешки можно стереть. Всё сомнительное — нельзя.

use crate::util::*;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::DeviceIoControl;

/// «8 ГБ» на упаковке — это обычно 7,2–7,5 ГБ для Windows. Хватит ли места образу, проверяется отдельно
const MIN: u64 = 7_000_000_000;
const MAX: u64 = 256 * GB;
/// предел для --allow-disk
const MAX_ALLOWED: u64 = 64 * GB;

#[derive(Clone, Debug, PartialEq)]
pub struct Vol { pub letter: char, pub label: String, pub used: u64, pub total: u64 }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Stick { pub num: u32, pub model: String, pub serial: String, pub size: u64, pub usb: bool, pub removable: bool, pub vols: Vec<Vol> }

impl Stick {
    /// тот же самый диск. Файлы на нём могли измениться, это не важно
    pub fn same(&self, o: &Stick) -> bool {
        (self.num, &self.model, &self.serial, self.size, self.usb, self.removable) == (o.num, &o.model, &o.serial, o.size, o.usb, o.removable)
    }
    pub fn used(&self) -> u64 { self.vols.iter().map(|v| v.used).sum() }
    pub fn letters(&self) -> String { self.vols.iter().map(|v| format!("{}:", v.letter)).collect::<Vec<_>>().join(" ") }
}

/// диски, которые трогать нельзя, и почему
#[derive(Default)]
pub struct Rules { pub busy: Vec<(u32, &'static str)>, /** известно, на каком диске Windows */ pub sure: bool, /** --allow-disk */ pub allow: Option<u32> }

#[derive(Debug, PartialEq)]
pub enum No { /** не флешка: о таком диске молчим */ Hidden, Why(&'static str) }

/// можно ли стереть этот диск
pub fn check(d: &Stick, r: &Rules) -> Result<(), No> {
    let allowed = r.allow == Some(d.num) && d.size <= MAX_ALLOWED;
    if !(d.usb && d.removable || allowed) || !r.sure { return Err(No::Hidden); }
    if let Some(b) = r.busy.iter().find(|b| b.0 == d.num) { return Err(No::Why(b.1)); }
    if d.size < MIN { return Err(No::Why("меньше 8 ГБ")); }
    if d.size > MAX { return Err(No::Why("больше 256 ГБ")); }
    Ok(())
}

// ---------------------------------------------------------------- Windows

/// устройство без прав на чтение и запись: только спросить о нём
fn device(path: &str) -> Option<File> { std::fs::OpenOptions::new().access_mode(0).share_mode(7).open(path).ok() }

fn ask(f: &File, code: u32, inp: &[u8], out: &mut [u8]) -> std::io::Result<u32> {
    let mut n = 0;
    let ok = unsafe { DeviceIoControl(f.as_raw_handle() as _, code, inp.as_ptr() as _, inp.len() as u32, out.as_mut_ptr() as _, out.len() as u32, &mut n, std::ptr::null_mut()) };
    if ok != 0 { Ok(n) } else { Err(std::io::Error::last_os_error()) }
}

/// диск с этим номером. Пока файл открыт, Windows не отдаст номер другому диску
pub fn probe(num: u32) -> Option<(File, Stick)> {
    let f = device(&format!(r"\\.\PhysicalDrive{num}"))?;
    let mut g = [0u8; 256];
    ask(&f, 0x0007_00A0, &[], &mut g).ok()?; // IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: размер в байте 24
    let size = u64::from_le_bytes(g[24..32].try_into().unwrap());
    let mut b = [0u8; 2048];
    ask(&f, 0x002D_1400, &[0; 12], &mut b).ok()?; // IOCTL_STORAGE_QUERY_PROPERTY: STORAGE_DEVICE_DESCRIPTOR
    let at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
    let text = |o: usize| match at(o) {
        0 => String::new(),
        i => b.get(i..).map(|s| String::from_utf8_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]).split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default(),
    };
    let model = format!("{} {}", text(12), text(16)).trim().to_string();
    Some((f, Stick { num, model: if model.is_empty() { "Флешка".into() } else { model }, serial: text(24), size, usb: at(28) == 7, removable: b[10] != 0, vols: Vec::new() }))
}

pub fn read_only(f: &File) -> bool { ask(f, 0x0007_0024, &[], &mut []).err().and_then(|e| e.raw_os_error()) == Some(19) } // IOCTL_DISK_IS_WRITABLE

/// физические диски, на которых лежит том
fn disks_of_volume(dev: &str) -> Vec<u32> {
    let mut b = [0u8; 8 + 24 * 32];
    let Some(f) = device(dev) else { return Vec::new() };
    if ask(&f, 0x0056_0000, &[], &mut b).is_err() { return Vec::new(); } // IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS
    let n = u32::from_le_bytes(b[..4].try_into().unwrap()).min(32) as usize;
    (0..n).map(|i| u32::from_le_bytes(b[8 + i * 24..12 + i * 24].try_into().unwrap())).collect()
}

/// физические диски, на которых лежит файл (том может быть и без буквы, в папке)
fn disks_of(p: &Path) -> Vec<u32> {
    let full = p.canonicalize().unwrap_or_else(|_| p.into()).to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let (mut root, mut vol) = ([0u16; 512], [0u16; 64]);
    unsafe {
        if GetVolumePathNameW(wide(&full).as_ptr(), root.as_mut_ptr(), 512) == 0 || GetVolumeNameForVolumeMountPointW(root.as_ptr(), vol.as_mut_ptr(), 64) == 0 { return Vec::new(); }
    }
    disks_of_volume(unwide(&vol).trim_end_matches('\\'))
}

fn system_dir(f: unsafe extern "system" fn(*mut u16, u32) -> u32) -> PathBuf {
    let mut b = [0u16; 300];
    unsafe { f(b.as_mut_ptr(), 300) };
    unwide(&b).into()
}
/// System32
pub fn system32() -> PathBuf { system_dir(windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW) }

fn reg(path: &str, name: &str) -> Vec<String> {
    use windows_sys::Win32::System::Registry::*;
    let mut b = vec![0u16; 4096];
    let mut n = 8192u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(path).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_MULTI_SZ | RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr() as _, &mut n) };
    if r != 0 { return Vec::new(); }
    b[..n as usize / 2].split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

pub fn rules(iso: &Path, allow: Option<u32>) -> Rules {
    let system = disks_of(&system_dir(windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW));
    let mut r = Rules { sure: !system.is_empty(), busy: Vec::new(), allow };
    let mut add = |v: Vec<u32>, why| r.busy.extend(v.into_iter().map(|n| (n, why)));
    add(system, "на ней эта Windows");
    // раздел загрузчика бывает не на том диске, где Windows
    for p in reg(r"SYSTEM\Setup", "SystemPartition") { add(disks_of_volume(&format!(r"\\?\GLOBALROOT{p}")), "с неё загружается эта Windows"); }
    for p in reg(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management", "ExistingPageFiles") { add(disks_of(Path::new(p.trim_start_matches(r"\??\"))), "на ней файл подкачки"); }
    add(disks_of(iso), "на ней лежит сам образ");
    if let Ok(e) = std::env::current_exe() { add(disks_of(&e), "с неё запущена эта программа"); }
    r
}

/// все диски компьютера с буквами. Засыпающий диск отвечает долго: не звать из потока окна
pub fn list() -> Vec<Stick> {
    // «Вставьте диск в устройство» вместо ответа не нужно
    unsafe { windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(1); }
    let mut v: Vec<Stick> = (0..64).filter_map(probe).map(|p| p.1).collect();
    let mask = unsafe { GetLogicalDrives() };
    for letter in (0..26u8).filter(|i| mask >> i & 1 != 0).map(|i| (b'A' + i) as char) {
        for n in disks_of_volume(&format!(r"\\.\{letter}:")) {
            if let Some(d) = v.iter_mut().find(|d| d.num == n) { d.vols.push(volume(letter)); }
        }
    }
    v
}

fn volume(letter: char) -> Vol {
    let root = wide(&format!("{letter}:\\"));
    let (mut label, mut total, mut free) = ([0u16; 64], 0u64, 0u64);
    unsafe {
        GetVolumeInformationW(root.as_ptr(), label.as_mut_ptr(), 64, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0);
        GetDiskFreeSpaceExW(root.as_ptr(), std::ptr::null_mut(), &mut total, &mut free);
    }
    Vol { letter, label: unwide(&label), used: total.saturating_sub(free), total }
}

/// буква тома, который целиком лежит на этом диске
pub fn letter_of(num: u32) -> Option<char> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask >> i & 1 != 0).map(|i| (b'A' + i) as char).find(|l| disks_of_volume(&format!(r"\\.\{l}:")) == [num])
}

/// куда можно скачать образ: рядом с программой, в «Загрузки», во временную папку. Только встроенные диски и не FAT32
pub fn folders() -> Vec<(PathBuf, u64)> {
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};
    let near = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from));
    let downloads = unsafe {
        let mut p = std::ptr::null_mut();
        let r = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut p);
        let s = (r == 0).then(|| { let n = (0..).take_while(|i| *p.add(*i) != 0).count(); PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(p, n))) });
        windows_sys::Win32::System::Com::CoTaskMemFree(p as _);
        s
    };
    let fits = |d: PathBuf| {
        let (mut root, mut fs, mut free) = ([0u16; 512], [0u16; 32], 0u64);
        unsafe {
            if GetVolumePathNameW(wide(&d.to_string_lossy()).as_ptr(), root.as_mut_ptr(), 512) == 0 || GetDriveTypeW(root.as_ptr()) != 3 { return None; }
            GetVolumeInformationW(root.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 32);
            GetDiskFreeSpaceExW(root.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut());
        }
        (d.is_dir() && !unwide(&fs).starts_with("FAT")).then_some((d, free))
    };
    [near, downloads, Some(std::env::temp_dir())].into_iter().flatten().filter_map(fits).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn stick(num: u32, gb: u64) -> Stick {
        Stick { num, model: "Kingston DataTraveler".into(), serial: "A1".into(), size: gb * GB, usb: true, removable: true, vols: vec![Vol { letter: 'E', label: "ДАННЫЕ".into(), used: 12 * GB, total: gb * GB }] }
    }

    #[test]
    fn only_sticks() {
        let r = Rules { busy: vec![(0, "система"), (4, "образ")], sure: true, allow: None };
        assert_eq!(check(&stick(1, 29), &r), Ok(()));
        // «8 ГБ» из магазина и границы
        assert_eq!(check(&Stick { size: 7_750_000_000, ..stick(1, 0) }, &r), Ok(()));
        assert_eq!(check(&stick(1, 256), &r), Ok(()));
        assert_eq!(check(&stick(1, 4), &r), Err(No::Why("меньше 8 ГБ")));
        assert_eq!(check(&stick(1, 257), &r), Err(No::Why("больше 256 ГБ")));
        // внешний диск USB, карта в картридере SATA, встроенный диск — молча мимо
        assert_eq!(check(&Stick { removable: false, ..stick(1, 100) }, &r), Err(No::Hidden));
        assert_eq!(check(&Stick { usb: false, ..stick(1, 100) }, &r), Err(No::Hidden));
        assert_eq!(check(&Stick { usb: false, removable: false, ..stick(1, 100) }, &r), Err(No::Hidden));
        // Windows To Go и флешка с образом
        assert_eq!(check(&stick(0, 100), &r), Err(No::Why("система")));
        assert_eq!(check(&stick(4, 29), &r), Err(No::Why("образ")));
        // не поняли, где Windows, — нельзя ничего
        assert_eq!(check(&stick(1, 29), &Rules::default()), Err(No::Hidden));
    }

    #[test]
    fn allow_disk() {
        let r = Rules { busy: vec![(0, "система")], sure: true, allow: Some(2) };
        let inner = |n, gb| Stick { usb: false, removable: false, ..stick(n, gb) };
        assert_eq!(check(&inner(2, 32), &r), Ok(()));
        assert_eq!(check(&inner(2, 64), &r), Ok(()));
        assert_eq!(check(&inner(2, 65), &r), Err(No::Hidden));
        assert_eq!(check(&inner(1, 32), &r), Err(No::Hidden));
        assert_eq!(check(&stick(1, 32), &r), Ok(()));
        // системный диск не открывает даже ключ
        assert_eq!(check(&inner(0, 32), &Rules { allow: Some(0), ..r }), Err(No::Why("система")));
        assert_eq!(check(&inner(2, 32), &Rules { sure: false, allow: Some(2), busy: vec![] }), Err(No::Hidden));
    }

    #[test]
    fn same_disk() {
        let a = stick(1, 29);
        assert!(a.same(&Stick { vols: vec![], ..a.clone() }));
        for b in [Stick { num: 2, ..a.clone() }, Stick { model: "SanDisk".into(), ..a.clone() }, Stick { serial: "B2".into(), ..a.clone() }, Stick { size: a.size + 512, ..a.clone() }, Stick { usb: false, ..a.clone() }, Stick { removable: false, ..a.clone() }] {
            assert!(!a.same(&b), "{b:?}");
        }
    }

    /// этот компьютер, только чтение: диск Windows виден, занят и стереть его нельзя
    #[test]
    fn this_pc() {
        let r = rules(&std::env::current_exe().unwrap(), None);
        let all = list();
        println!("{all:#?}\n{:?}\n{:?}", r.busy, folders());
        assert!(r.sure);
        let win = r.busy[0].0;
        assert!(check(all.iter().find(|d| d.num == win).unwrap(), &r).is_err());
        assert!(check(all.iter().find(|d| d.num == win).unwrap(), &Rules { allow: Some(win), ..r }).is_err());
    }
}
