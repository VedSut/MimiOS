//! Файловая часть Mimi Files: список папки, типы, операции через оболочку Windows, корзина, диски.

use crate::util::*;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::UI::Shell::*;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    pub mtime: u64,
    pub attr: u32,
    pub ext: String,
    /// для корзины и поиска: откуда
    pub extra: String,
}

impl Entry {
    pub fn hidden(&self) -> bool { self.attr & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 }
    pub fn kind(&self) -> String { kind_name(self.dir, &self.ext) }
    pub fn from_path(p: &Path) -> Option<Entry> {
        let md = std::fs::metadata(p).ok()?;
        let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string_lossy().to_string());
        Some(Entry { ext: ext_of(&name, md.is_dir()), name, path: p.to_path_buf(), dir: md.is_dir(), size: md.file_size(), mtime: md.last_write_time(), attr: md.file_attributes(), extra: String::new() })
    }
}

pub fn ext_of(name: &str, dir: bool) -> String {
    if dir { return String::new(); }
    match name.rfind('.') { Some(i) if i > 0 => name[i + 1..].to_lowercase(), _ => String::new() }
}

pub fn kind_name(dir: bool, ext: &str) -> String {
    if dir { return "Папка".into(); }
    let k = match ext {
        "txt" | "log" | "md" => "Текст",
        "ini" | "cfg" | "conf" | "toml" | "yaml" | "yml" | "json" | "xml" => "Настройки",
        "doc" | "docx" | "odt" | "rtf" => "Документ",
        "xls" | "xlsx" | "ods" | "csv" => "Таблица",
        "ppt" | "pptx" | "odp" => "Презентация",
        "pdf" => "PDF",
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico" | "tif" | "tiff" | "heic" | "svg" => "Изображение",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" => "Аудио",
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" => "Видео",
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "bz2" | "cab" | "zst" => "Архив",
        "exe" => "Программа",
        "msi" => "Установщик",
        "lnk" | "url" => "Ярлык",
        "bat" | "cmd" | "ps1" | "vbs" | "sh" => "Скрипт",
        "dll" | "sys" => "Системный файл",
        "iso" | "img" | "vhd" | "vhdx" => "Образ диска",
        "ttf" | "otf" | "woff" | "woff2" => "Шрифт",
        "rs" | "py" | "js" | "ts" | "c" | "cpp" | "h" | "cs" | "java" | "go" | "html" | "css" | "kt" | "lua" => "Код",
        "torrent" => "Торрент",
        "" => "Файл",
        _ => "",
    };
    if k.is_empty() { format!("Файл {}", ext.to_uppercase()) } else { k.into() }
}

pub fn is_image(ext: &str) -> bool { matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico" | "tif" | "tiff" | "heic") }
pub fn is_video(ext: &str) -> bool { matches!(ext, "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v") }

pub fn list(dir: &Path) -> Result<Vec<Entry>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| match e.raw_os_error() {
        Some(5) => "Нет доступа к этой папке.".to_string(),
        Some(2) | Some(3) => "Такой папки нет.".to_string(),
        Some(21) => "Устройство не готово.".to_string(),
        _ => format!("Не открылось: {e}"),
    })?;
    let mut v = Vec::new();
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().to_string();
        let attr = md.file_attributes();
        let dir = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
        v.push(Entry { ext: ext_of(&name, dir), name, path: e.path(), dir, size: md.file_size(), mtime: md.last_write_time(), attr, extra: String::new() });
    }
    Ok(v)
}

pub fn dir_mtime(dir: &Path) -> u64 { std::fs::metadata(dir).map(|m| m.last_write_time()).unwrap_or(0) }

/// естественное сравнение имён: «файл 2» раньше «файл 10»
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(|c| c.is_ascii_digit()) { na.push(c); ai.next(); }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(|c| c.is_ascii_digit()) { nb.push(c); bi.next(); }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta.len().cmp(&tb.len()).then(ta.cmp(tb));
                if o != std::cmp::Ordering::Equal { return o; }
            }
            (Some(x), Some(y)) => {
                if x != y { return x.cmp(&y); }
                ai.next();
                bi.next();
            }
        }
    }
}

// ------------------------------------------------------------------ операции

fn zz(paths: &[PathBuf]) -> Vec<u16> {
    let mut v = Vec::new();
    for p in paths { v.extend(p.as_os_str().to_string_lossy().encode_utf16()); v.push(0); }
    v.push(0);
    v
}

/// копирование, перемещение, удаление в корзину — с родными окнами прогресса и вопросами о замене
pub fn shell_op(hwnd: HWND, func: u32, from: &[PathBuf], to: Option<&Path>, flags: u32) -> bool {
    if from.is_empty() { return false; }
    let f = zz(from);
    let t = to.map(|t| zz(&[t.to_path_buf()]));
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.hwnd = hwnd;
    op.wFunc = func;
    op.pFrom = f.as_ptr();
    op.pTo = t.as_ref().map(|t| t.as_ptr()).unwrap_or(std::ptr::null());
    op.fFlags = flags as u16;
    let r = unsafe { SHFileOperationW(&mut op) };
    r == 0 && op.fAnyOperationsAborted == 0
}

pub fn copy_to(hwnd: HWND, from: &[PathBuf], dest: &Path) -> bool {
    let same = from.iter().all(|p| p.parent() == Some(dest));
    let mut fl = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR;
    if same { fl |= FOF_RENAMEONCOLLISION; }
    shell_op(hwnd, FO_COPY, from, Some(dest), fl)
}

pub fn move_to(hwnd: HWND, from: &[PathBuf], dest: &Path) -> bool {
    let from: Vec<PathBuf> = from.iter().filter(|p| p.parent() != Some(dest) && !dest.starts_with(p)).cloned().collect();
    if from.is_empty() { return false; }
    shell_op(hwnd, FO_MOVE, &from, Some(dest), FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)
}

pub fn recycle(hwnd: HWND, paths: &[PathBuf]) -> bool { shell_op(hwnd, FO_DELETE, paths, None, FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING) }
pub fn delete_forever(hwnd: HWND, paths: &[PathBuf]) -> bool { shell_op(hwnd, FO_DELETE, paths, None, FOF_NOCONFIRMATION) }

pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let n = new_name.trim();
    if n.is_empty() { return Err("Имя не может быть пустым.".into()); }
    if n.chars().any(|c| "\\/:*?\"<>|".contains(c)) { return Err("В имени нельзя использовать \\ / : * ? \" < > |".into()); }
    let to = path.with_file_name(n);
    if to == path { return Ok(to); }
    if to.exists() && to.to_string_lossy().to_lowercase() != path.to_string_lossy().to_lowercase() { return Err("Объект с таким именем уже есть.".into()); }
    std::fs::rename(path, &to).map(|_| to.clone()).map_err(|e| match e.raw_os_error() {
        Some(5) => "Нет доступа.".into(),
        Some(32) => "Файл открыт в другой программе.".into(),
        _ => format!("Не получилось переименовать: {e}"),
    })
}

fn numbered<'a>(dir: &'a Path, base: &'a str, ext: &'a str) -> impl Iterator<Item = PathBuf> + 'a {
    (1u32..).map(move |i| dir.join(if i == 1 { format!("{base}{ext}") } else { format!("{base} ({i}){ext}") }))
}

/// свободное имя: «Новая папка», «Новая папка (2)»… Пока по нему ничего не создано, его может занять другой: для новых файлов есть claim
pub fn free_name(dir: &Path, base: &str, ext: &str) -> PathBuf { numbered(dir, base, ext).find(|p| !p.exists()).unwrap_or_default() }

/// занять первое свободное имя. take создаёт там новое и отвечает AlreadyExists, если имя уже чьё-то
pub fn claim(dir: &Path, base: &str, ext: &str, mut take: impl FnMut(&Path) -> std::io::Result<()>) -> std::io::Result<PathBuf> {
    for p in numbered(dir, base, ext) {
        match take(&p) { Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {} r => return r.map(|_| p) }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

pub fn new_file(p: &Path) -> std::io::Result<()> { std::fs::File::create_new(p).map(drop) }

/// у программы своё окно, у всего остального — окно Windows
pub fn properties(paths: &[PathBuf]) {
    if let [p] = paths { if super::props::fits(p) { spawn_mimi(&["--props", &p.to_string_lossy()]); return; } }
    windows_properties(paths);
}

pub fn windows_properties(paths: &[PathBuf]) {
    if paths.len() > 1 && multi_properties(paths) { return; }
    if let Some(p) = paths.first() {
        let w = wide(&p.to_string_lossy());
        unsafe { SHObjectProperties(std::ptr::null_mut(), SHOP_FILEPATH as u32, w.as_ptr(), std::ptr::null()); }
    }
}

/// общие свойства нескольких файлов: суммарный размер и число, как в Проводнике
fn multi_properties(paths: &[PathBuf]) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let mut ids = Vec::new();
        for p in paths {
            let w = wide(&p.to_string_lossy());
            let id = ILCreateFromPathW(PCWSTR(w.as_ptr()));
            if !id.is_null() { ids.push(id as *const _); }
        }
        let r = SHCreateShellItemArrayFromIDLists(&ids).and_then(|a| a.BindToHandler::<_, IDataObject>(None, &BHID_DataObject)).and_then(|d| SHMultiFileProperties(&d, 0));
        for id in ids { ILFree(Some(id)); }
        r.is_ok()
    }
}

pub fn open_with(p: &Path) {
    let mut ei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    let f = wide(&p.to_string_lossy());
    let verb = wide("openas");
    ei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    ei.fMask = SEE_MASK_INVOKEIDLIST;
    ei.lpVerb = verb.as_ptr();
    ei.lpFile = f.as_ptr();
    ei.nShow = 1;
    unsafe { ShellExecuteExW(&mut ei); }
}

// ------------------------------------------------------------------ диски

#[derive(Clone, Debug)]
pub struct Drive { pub root: PathBuf, pub label: String, pub kind: u32, pub total: u64, pub free: u64, pub system: bool }

impl Drive {
    pub fn title(&self) -> String {
        let letter = self.root.to_string_lossy().trim_end_matches('\\').to_string();
        let l = if !self.label.is_empty() { self.label.clone() } else {
            match self.kind { 2 => "USB-накопитель".into(), 4 => "Сетевой диск".into(), 5 => "Дисковод".into(), _ => "Локальный диск".into() }
        };
        format!("{l} ({letter})")
    }
    pub fn icon(&self) -> &'static str {
        if self.system { "drive_system" } else { match self.kind { 2 => "drive_usb", 4 => "drive_net", 5 => "drive_disc", _ => "drive" } }
    }
}

pub fn drives() -> Vec<Drive> {
    let mut v = Vec::new();
    let sysroot = windir().to_string_lossy().chars().next().unwrap_or('C').to_ascii_uppercase();
    unsafe {
        let mask = GetLogicalDrives();
        let old = windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(0x0001); // без окон «вставьте диск»
        for i in 0..26u32 {
            if mask & (1 << i) == 0 { continue; }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let w = wide(&root);
            let kind = GetDriveTypeW(w.as_ptr());
            if kind <= 1 { continue; }
            let mut label = [0u16; 261];
            let ok = GetVolumeInformationW(w.as_ptr(), label.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0);
            if ok == 0 && kind == 5 { continue; } // пустой дисковод
            let (mut fa, mut tot, mut fr) = (0u64, 0u64, 0u64);
            GetDiskFreeSpaceExW(w.as_ptr(), &mut fa, &mut tot, &mut fr);
            v.push(Drive { root: PathBuf::from(&root), label: from_wide(&label), kind, total: tot, free: fa, system: letter == sysroot });
        }
        windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(old);
    }
    v
}

pub fn drive_of(p: &Path) -> Option<Drive> {
    let s = p.to_string_lossy();
    let root = s.get(..3)?.to_uppercase();
    drives().into_iter().find(|d| d.root.to_string_lossy().eq_ignore_ascii_case(&root))
}

// ------------------------------------------------------------------ корзина

#[derive(Clone, Debug)]
pub struct BinItem { pub orig: PathBuf, pub deleted: u64, pub size: u64, pub ifile: PathBuf, pub rfile: PathBuf, pub dir: bool }

pub fn user_sid() -> Option<String> {
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 { return None; }
        let mut buf = vec![0u8; 256];
        let mut n = 0u32;
        let ok = GetTokenInformation(tok, TokenUser, buf.as_mut_ptr() as _, 256, &mut n);
        CloseHandle(tok);
        if ok == 0 { return None; }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: windows_sys::core::PWSTR = std::ptr::null_mut();
        if windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW(tu.User.Sid, &mut s) == 0 { return None; }
        let r = from_pwstr(s);
        windows_sys::Win32::Foundation::LocalFree(s as _);
        Some(r)
    }
}

fn dir_size(p: &Path, budget: &mut u32) -> u64 {
    let mut t = 0;
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            if *budget == 0 { break; }
            *budget -= 1;
            if let Ok(m) = e.metadata() { if m.is_dir() { t += dir_size(&e.path(), budget); } else { t += m.file_size(); } }
        }
    }
    t
}

pub fn bin_list() -> Vec<BinItem> {
    let Some(sid) = user_sid() else { return Vec::new() };
    let mut v = Vec::new();
    for d in drives() {
        if d.kind != 3 && d.kind != 2 { continue; }
        let bin = d.root.join("$Recycle.Bin").join(&sid);
        let Ok(rd) = std::fs::read_dir(&bin) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if !n.starts_with("$I") { continue; }
            let Ok(b) = std::fs::read(e.path()) else { continue };
            if b.len() < 24 { continue; }
            let ver = u64::from_le_bytes(b[0..8].try_into().unwrap());
            let size = u64::from_le_bytes(b[8..16].try_into().unwrap());
            let when = u64::from_le_bytes(b[16..24].try_into().unwrap());
            let path_u16: Vec<u16> = if ver >= 2 && b.len() >= 28 {
                let n = u32::from_le_bytes(b[24..28].try_into().unwrap()) as usize;
                b[28..].chunks_exact(2).take(n).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            } else {
                b[24..].chunks_exact(2).take(260).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            };
            let orig = PathBuf::from(from_wide(&path_u16));
            let rfile = bin.join(format!("$R{}", &n[2..]));
            if !rfile.exists() { continue; }
            let dir = rfile.is_dir();
            v.push(BinItem { orig, deleted: when, size, ifile: e.path(), rfile, dir });
        }
    }
    v.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    v
}

pub fn bin_is_empty() -> bool {
    let mut info: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
    unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info); }
    info.i64NumItems == 0
}

pub fn bin_restore(items: &[BinItem]) -> Vec<String> {
    let mut errs = Vec::new();
    for it in items {
        let mut to = it.orig.clone();
        if to.exists() {
            let stem = to.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let ext = to.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
            to = free_name(to.parent().unwrap_or(Path::new("C:\\")), &format!("{stem} (восстановлено)"), &ext);
        }
        if let Some(par) = to.parent() { let _ = std::fs::create_dir_all(par); }
        let (a, b) = (wide(&it.rfile.to_string_lossy()), wide(&to.to_string_lossy()));
        let ok = unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_COPY_ALLOWED) } != 0;
        if ok { let _ = std::fs::remove_file(&it.ifile); } else { errs.push(it.orig.to_string_lossy().to_string()); }
    }
    unsafe { SHChangeNotify(SHCNE_UPDATEDIR as i32, SHCNF_PATHW, std::ptr::null(), std::ptr::null()); }
    errs
}

pub fn bin_delete(items: &[BinItem]) {
    for it in items {
        let r = if it.dir { std::fs::remove_dir_all(&it.rfile) } else { std::fs::remove_file(&it.rfile) };
        if r.is_ok() { let _ = std::fs::remove_file(&it.ifile); }
    }
}

pub fn bin_empty(hwnd: HWND) { unsafe { SHEmptyRecycleBinW(hwnd, std::ptr::null(), SHERB_NOCONFIRMATION); } }

#[allow(dead_code)]
pub fn bin_size_of(it: &BinItem) -> u64 { if it.dir { let mut b = 20000; dir_size(&it.rfile, &mut b) } else { it.size } }

// ------------------------------------------------------------------ недавние

pub fn recent(limit: usize) -> Vec<Entry> {
    let dir = PathBuf::from(env("APPDATA")).join(r"Microsoft\Windows\Recent");
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut links: Vec<(u64, PathBuf)> = rd.flatten().filter(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("lnk")).unwrap_or(false))
        .filter_map(|e| e.metadata().ok().map(|m| (m.last_write_time(), e.path()))).collect();
    links.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = Vec::new();
    for (_, l) in links {
        if out.len() >= limit { break; }
        if let Some(t) = crate::shell::apps::lnk_target(&l) {
            let p = PathBuf::from(t.0);
            if let Some(e) = Entry::from_path(&p) { if !e.dir { out.push(e); } }
        }
    }
    out
}
