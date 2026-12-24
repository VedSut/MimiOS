//! Облегчённый драйвер видеокарты для среды установки. Полный драйвер NVIDIA занимает около 3 ГБ и в память WinPE
//! не помещается, а чтобы экран загорелся, нужны только драйвер ядра и прошивка (около 200 МБ).
//! Берём .inf, убираем из него всё остальное и загружаем. В установленную систему по-прежнему идёт полный драйвер.

use crate::sys;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub enum Fail { Broken, Big, Rejected }

/// без чего экран не загорится: драйвер ядра и прошивка видеокарты
fn needed(file: &str) -> bool {
    let f = file.to_ascii_lowercase();
    f.ends_with(".sys") || (f.ends_with(".bin") && (f.starts_with("gsp_") || f.starts_with("ucodes_")))
}

fn bare(l: &str) -> &str { l.split(';').next().unwrap_or("").trim() }

fn section(l: &str) -> Option<String> { bare(l).strip_prefix('[').map(|s| s.split(']').next().unwrap_or("").trim().to_ascii_lowercase()) }

fn pair(l: &str) -> Option<(String, &str)> { bare(l).split_once('=').map(|(k, v)| (k.trim().trim_matches('"').to_ascii_lowercase(), v.trim())) }

/// новый .inf и список файлов, которые он требует
pub fn slim(text: &str) -> (String, Vec<String>) {
    let mut copy: HashSet<String> = HashSet::new();
    let mut binary: HashMap<String, String> = HashMap::new();
    let mut cur = String::new();
    for l in text.lines() {
        if let Some(s) = section(l) { cur = s; continue; }
        let Some((k, v)) = pair(l) else { continue };
        if k == "copyfiles" { copy.extend(v.split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.starts_with('@'))); }
        if k == "servicebinary" { binary.insert(cur.clone(), v.trim_matches('"').rsplit(['\\', '/']).next().unwrap_or("").to_string()); }
    }
    let mut out = String::with_capacity(text.len());
    let mut files: Vec<String> = Vec::new();
    cur.clear();
    for l in text.lines() {
        let keep = if let Some(s) = section(l) { cur = s; true } else if bare(l).is_empty() { true } else if copy.contains(&cur) {
            // куда,откуда,,флаги: «откуда» пусто, если имя не меняется
            let mut f = bare(l).split(',').map(|x| x.trim().trim_matches('"'));
            let to = f.next().unwrap_or("");
            let from = f.next().filter(|x| !x.is_empty()).unwrap_or(to);
            let ok = needed(from);
            if ok && !files.iter().any(|x| x.eq_ignore_ascii_case(from)) { files.push(from.to_string()); }
            ok
        } else {
            match pair(l) {
                Some((k, _)) if cur.starts_with("sourcedisksfiles") => needed(&k),
                // подпись была на прежний .inf; nvlddmkm.sys подписан сам
                Some((k, _)) if k.starts_with("catalogfile") || k == "pnplockdown" || k == "copyinf" || k == "addsoftware" || k == "addcomponent" => false,
                Some((k, v)) if k == "copyfiles" && v.starts_with('@') => {
                    let f = v.trim_start_matches('@').trim();
                    let ok = needed(f);
                    if ok && !files.iter().any(|x| x.eq_ignore_ascii_case(f)) { files.push(f.to_string()); }
                    ok
                }
                Some((k, v)) if k == "addservice" => {
                    let s = v.split(',').nth(2).unwrap_or("").trim().to_ascii_lowercase();
                    binary.get(&s).map(|b| needed(b)).unwrap_or(true)
                }
                _ => true,
            }
        };
        if keep { out.push_str(l); out.push_str("\r\n"); }
    }
    (out, files)
}

/// где по словам .inf лежит каждый файл: строчное имя → папка относительно .inf.
/// [SourceDisksNames]: номер = описание,метка,,\папка; [SourceDisksFiles]: файл = номер,папка
fn places(text: &str) -> HashMap<String, PathBuf> {
    let clean = |s: Option<&str>| s.unwrap_or("").trim().trim_matches('"').trim_matches(['\\', '/']).to_string();
    let (mut disks, mut files): (HashMap<String, String>, Vec<(String, String, String)>) = Default::default();
    let mut cur = String::new();
    for l in text.lines() {
        if let Some(s) = section(l) { cur = s; continue; }
        let Some((k, v)) = pair(l) else { continue };
        let mut f = v.split(',');
        match cur.as_str() {
            "sourcedisksnames" | "sourcedisksnames.amd64" => { disks.insert(k, clean(f.nth(3))); }
            "sourcedisksfiles" | "sourcedisksfiles.amd64" => files.push((k, clean(f.next()).to_ascii_lowercase(), clean(f.next()))),
            _ => {}
        }
    }
    files.into_iter().map(|(name, disk, sub)| (name, Path::new(disks.get(&disk).map(String::as_str).unwrap_or("")).join(sub))).collect()
}

/// файлы драйвера и вложенных папок: строчное имя → путь
fn tree(dir: &Path, depth: u32, out: &mut HashMap<String, PathBuf>) {
    if depth > 8 { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with("mimi_pe") { continue; }
        // ближний к .inf файл важнее одноимённого в глубине
        if p.is_dir() { subs.push(p); } else { out.entry(e.file_name().to_string_lossy().to_lowercase()).or_insert(p); }
    }
    for s in subs { tree(&s, depth + 1, out); }
}

/// найти каждый файл: сначала там, где велит .inf, потом по всему дереву. Ошибка — список ненайденных
fn locate(dir: &Path, text: &str, files: &[String]) -> Result<Vec<PathBuf>, Vec<String>> {
    let (at, mut all) = (places(text), HashMap::new());
    tree(dir, 0, &mut all);
    let (mut found, mut lost) = (Vec::new(), Vec::new());
    for f in files {
        let low = f.to_lowercase();
        let packed = sys::packed_name(&low);
        let own = at.get(&low).map(|d| dir.join(d));
        let hit = own.iter().flat_map(|d| [d.join(&low), d.join(&packed)]).find(|p| p.is_file())
            .or_else(|| all.get(&low).or_else(|| all.get(&packed)).cloned());
        match hit { Some(p) => found.push(p), None => lost.push(f.clone()) }
    }
    if lost.is_empty() { Ok(found) } else { Err(lost) }
}

/// метка «драйвер загружается»: остаётся на носителе, только если компьютер завис или перезагрузился
fn mark_path(inf: &Path) -> PathBuf { inf.with_file_name("mimi_pe.try") }

pub fn hung(inf: &Path) -> bool { mark_path(inf).exists() }

pub fn mark(inf: &Path, on: bool) {
    let p = mark_path(inf);
    if !on { let _ = std::fs::remove_file(p); return; }
    if let Ok(f) = std::fs::File::create(p) { let _ = f.sync_all(); }
}

pub fn note(s: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(LOG) { let _ = writeln!(f, "{s}"); }
}

/// что вышло с драйвером видеокарты: попадает в install.log
pub const LOG: &str = "X:\\MimiOS\\video.log";

/// загрузить драйвер видеокарты в среду установки
pub fn load(inf: &Path) -> Result<(), Fail> {
    let Some(dir) = inf.parent() else { return Err(Fail::Broken) };
    let text = sys::inf_text(inf);
    let (body, files) = slim(&text);
    if files.is_empty() { note(&format!("{}: broken, no files", inf.display())); return Err(Fail::Broken); }
    let found = match locate(dir, &text, &files) {
        Ok(v) => v,
        Err(lost) => { note(&format!("{}: broken, lost {lost:?}", inf.display())); return Err(Fail::Broken); }
    };
    let size: u64 = found.iter().filter_map(|p| std::fs::metadata(p).ok().map(|m| if p.to_string_lossy().ends_with('_') { m.len() * 3 } else { m.len() })).sum(); // сжатый файл в памяти распакуется
    let spare = 64 << 20;
    let free = crate::parts::free_space("X:\\");
    // Windows копирует файлы дважды: во временную папку и в хранилище драйверов
    if size + spare > free { note(&format!("{}: big, need {size} free {free}", inf.display())); return Err(Fail::Big); }
    // .inf кладём рядом с файлами, чтобы не держать в памяти третью копию
    let own = dir.join("mimi_pe.inf");
    let bytes: Vec<u8> = std::iter::once(0xFEFFu16).chain(body.encode_utf16()).flat_map(|u| u.to_le_bytes()).collect();
    if let Err(e) = std::fs::write(&own, bytes) { note(&format!("{}: {e}", own.display())); return Err(Fail::Rejected); }
    // памяти хватает только на одну копию: временная папка будет на носителе с драйвером
    let tmp: Option<PathBuf> = (size * 2 + spare > free).then(|| dir.join("mimi_pe_tmp")).filter(|t| std::fs::create_dir_all(t).is_ok());
    let r = sys::drvload_in(&own, tmp.as_deref());
    let _ = std::fs::remove_file(&own);
    if let Some(t) = &tmp { let _ = std::fs::remove_dir_all(t); }
    note(&format!("{}: {} files, {size} bytes, free {free}, tmp {tmp:?} -> {r:?}", inf.display(), files.len()));
    if matches!(r, Ok((0, _))) { Ok(()) } else { Err(Fail::Rejected) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INF: &str = "[Version]\r\nClass = Display\r\nCatalogFile = NV_DISP.CAT\r\nPnpLockdown = 1\r\n\
        [SourceDisksFiles]\r\nnvlddmkm.sys = 1\r\nnvcuda.dll = 1\r\ngsp_tu10x.bin = 1\r\nnvoptix.bin = 1\r\n\
        [Sec]\r\nCopyFiles = drv, sys32\r\nCopyINF = nvpcf.inf\r\nAddReg = regs\r\n\
        [Sec.Services]\r\nAddService = nvlddmkm, 2, svc_a, log\r\nAddService = NVDisplay, 0x800, svc_b\r\n\
        [svc_a]\r\nServiceBinary = %13%\\nvlddmkm.sys\r\n[svc_b]\r\nServiceBinary = %13%\\c\\NVDisplay.exe\r\n\
        [drv]\r\nnvlddmkm.sys,,,\r\n[sys32]\r\nnvcuda.dll,nvcuda_loader64.dll,,0x4000\r\ngsp_tu10x.bin,,,\r\nnvoptix.bin,,,\r\n\
        [regs]\r\nHKR,,A,,\"x.dll\"\r\n";

    #[test]
    fn only_what_the_screen_needs() {
        let (t, files) = slim(INF);
        assert_eq!(files, ["nvlddmkm.sys", "gsp_tu10x.bin"]);
        for gone in ["CatalogFile", "PnpLockdown", "nvcuda", "nvoptix", "CopyINF", "AddService = NVDisplay"] { assert!(!t.contains(gone), "{gone}"); }
        for left in ["AddService = nvlddmkm", "CopyFiles = drv, sys32", "AddReg = regs", "HKR,,A,,\"x.dll\"", "[svc_b]"] { assert!(t.contains(left), "{left}"); }
    }

    /// у AMD файлы лежат в папке из [SourceDisksNames], у других — в папке из [SourceDisksFiles]
    #[test]
    fn files_in_folders() {
        let inf = "[SourceDisksNames]\r\n1 = %Disk%,,,\\B390182\r\n2 = %Disk%\r\n[SourceDisksFiles]\r\namdkmdag.sys = 1\r\nextra.sys = 2,sub ; x\r\nnear.sys = 2\r\nzip.sys = 1\r\n";
        let d = std::env::temp_dir().join(format!("mimi_slim_{}", std::process::id()));
        for (p, n) in [("B390182/amdkmdag.sys", 5), ("old/amdkmdag.sys", 9), ("sub/extra.sys", 1), ("near.sys", 1), ("B390182/zip.sy_", 1)] {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![0u8; n]).unwrap();
        }
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let r = locate(&d, inf, &names(&["AmdKmdag.sys", "extra.sys", "near.sys", "zip.sys"])).unwrap();
        assert_eq!(std::fs::metadata(&r[0]).unwrap().len(), 5);
        assert_eq!(r.len(), 4);
        assert_eq!(locate(&d, inf, &names(&["near.sys", "gone.sys"])).unwrap_err(), ["gone.sys"]);
        let _ = std::fs::remove_dir_all(&d);
        // пути в урезанном .inf остаются прежними
        let t = slim(inf).0;
        assert!(t.contains("1 = %Disk%,,,\\B390182") && t.contains("extra.sys = 2,sub"));
    }

    /// настоящий драйвер: MIMI_TEST_INF=путь cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_driver() {
        let inf = PathBuf::from(std::env::var("MIMI_TEST_INF").expect("MIMI_TEST_INF"));
        let text = sys::inf_text(&inf);
        let (t, files) = slim(&text);
        let size: u64 = locate(inf.parent().unwrap(), &text, &files).unwrap().iter().map(|p| std::fs::metadata(p).unwrap().len()).sum();
        println!("{} files, {} MB: {files:?}", files.len(), size >> 20);
        assert!(files.iter().any(|f| f.eq_ignore_ascii_case("nvlddmkm.sys")));
        assert!(size < 260 << 20);
        if let Ok(o) = std::env::var("MIMI_TEST_OUT") { std::fs::write(o, t).unwrap(); }
    }
}
