//! Mimi Guard. Правило одно: незнакомая программа — гость. Гость работает как обычно, но если он открывает чужие пароли,
//! приманку или прописывается в автозапуск, его процессы замораживаются, и решает человек.
//!
//! Кто открыл файл, сообщает Windows (ETW, Microsoft-Windows-Kernel-File): событие приходит после открытия, запретить его нельзя.
//! Настройки, разрешения и список автозапуска лежат в HKLM: обычная программа не может разрешить себя сама.
//! Своё ядро и драйверы не нужны; работает в оболочке, у которой высшие права.

use crate::util::*;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::Win32::System::Threading::*;

#[cfg(not(test))]
const REG: &str = r"SOFTWARE\MimiOS\Guard";
#[cfg(test)]
const REG: &str = r"SOFTWARE\MimiOS\GuardTest";
const KFILE: GUID = GUID::from_u128(0xedd08927_9cc4_4e65_b970_c2560fb5c289);
const NAME: &str = "MimiGuard";

// ------------------------------------------------------------------ что считается чужим

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Loot { Decoy, Browser, Discord, Telegram, Steam, Wallet }

impl Loot {
    pub fn what(self) -> &'static str {
        match self {
            Loot::Decoy => "открывает поддельный профиль браузера. Обычным программам он не нужен, так ищут пароли",
            Loot::Browser => "открывает сохранённые пароли и входы браузера",
            Loot::Discord => "открывает данные входа Discord",
            Loot::Telegram => "открывает данные входа Telegram",
            Loot::Steam => "открывает данные входа Steam",
            Loot::Wallet => "открывает файлы криптокошелька",
        }
    }
}

/// несуществующие у пользователя браузеры, которые обычно перебирают стилеры
const DECOYS: [&str; 3] = [r"Amigo\User Data", r"CentBrowser\User Data", r"Orbitum\User Data"];

/// настоящие браузеры по папкам. Просто «User Data» мало: такую же папку заводят себе игры на NW.js
const BROWSERS: [&str; 11] = [r"\google\chrome\user data\", r"\google\chrome beta\user data\", r"\google\chrome sxs\user data\", r"\microsoft\edge\user data\", r"\bravesoftware\brave-browser\user data\",
    r"\yandex\yandexbrowser\user data\", r"\vivaldi\user data\", r"\chromium\user data\", r"\opera software\", r"\epic privacy browser\user data\", r"\arc\user data\"];

/// путь к файлу (любой вид, хоть \Device\HarddiskVolume3\…) → чьи это секреты
pub fn loot(path: &str) -> Option<Loot> {
    let p = path.to_lowercase();
    let name = p.rsplit('\\').next().unwrap_or("");
    if DECOYS.iter().any(|d| p.contains(&format!(r"\appdata\local\{}\", d.to_lowercase()))) && !name.is_empty() && name.contains(' ') { return Some(Loot::Decoy); }
    let roam = p.contains(r"\appdata\");
    if roam {
        let chromium = matches!(name, "login data" | "login data for account" | "cookies" | "web data" | "local state");
        if chromium && BROWSERS.iter().any(|b| p.contains(b)) { return Some(Loot::Browser); }
        if matches!(name, "logins.json" | "key4.db" | "cookies.sqlite") && p.contains(r"\profiles\") && [r"\mozilla\firefox\", r"\thunderbird\", r"\librewolf\", r"\waterfox\"].iter().any(|b| p.contains(b)) { return Some(Loot::Browser); }
        if p.contains(r"\appdata\roaming\discord") && (name == "local state" || p.contains(r"\local storage\leveldb\") && (name.ends_with(".ldb") || name.ends_with(".log"))) { return Some(Loot::Discord); }
        if p.contains(r"\exodus\exodus.wallet\") || p.contains(r"\electrum\wallets\") || p.contains(r"\ethereum\keystore\") { return Some(Loot::Wallet); }
    }
    if p.contains(r"\tdata\") && matches!(name, "key_data" | "key_datas" | "key_data0" | "key_data1") { return Some(Loot::Telegram); }
    if p.contains(r"\steam\") && (p.ends_with(r"\config\config.vdf") || name.starts_with("ssfn")) { return Some(Loot::Steam); }
    None
}

// ------------------------------------------------------------------ кому верим

/// подписаны или лежат в Windows, но выполняют чужие команды: сами по себе доверия не дают
const HANDS: [&str; 22] = ["powershell.exe", "powershell_ise.exe", "pwsh.exe", "cmd.exe", "wscript.exe", "cscript.exe", "mshta.exe", "rundll32.exe", "regsvr32.exe", "msbuild.exe",
    "installutil.exe", "regasm.exe", "regsvcs.exe", "python.exe", "pythonw.exe", "node.exe", "java.exe", "javaw.exe", "autohotkey.exe", "esentutl.exe", "robocopy.exe", "xcopy.exe"];

fn hands(exe: &str) -> bool { let n = exe.rsplit('\\').next().unwrap_or("").to_lowercase(); HANDS.contains(&n.as_str()) }

/// файл самой Windows: из её папки, кроме мест, куда может писать кто угодно
fn of_windows(exe: &str) -> bool {
    let (e, w) = (exe.to_lowercase().replace('/', "\\"), windir().to_string_lossy().to_lowercase());
    let Some(r) = e.strip_prefix(&format!("{w}\\")) else { return false };
    !e.contains(r"\..\") && ![r"temp\", r"tasks\", r"tracing\", r"system32\tasks\", r"system32\spool\", r"debug\"].iter().any(|d| r.starts_with(d))
}

/// действительная подпись издателя. Отзыв сертификата не проверяется: для этого нужен интернет
pub fn signed(exe: &str) -> bool {
    use windows_sys::Win32::Security::WinTrust::*;
    let f = wide(exe);
    unsafe {
        let mut fi: WINTRUST_FILE_INFO = std::mem::zeroed();
        fi.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
        fi.pcwszFilePath = f.as_ptr();
        let mut d: WINTRUST_DATA = std::mem::zeroed();
        d.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
        d.dwUIChoice = WTD_UI_NONE;
        d.fdwRevocationChecks = WTD_REVOKE_NONE;
        d.dwUnionChoice = WTD_CHOICE_FILE;
        d.Anonymous.pFile = &mut fi;
        d.dwStateAction = WTD_STATEACTION_VERIFY;
        d.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
        let mut g = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let none = -1isize as HWND;
        let r = WinVerifyTrust(none, &mut g, &mut d as *mut _ as _);
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(none, &mut g, &mut d as *mut _ as _);
        r == 0
    }
}

pub fn sha256(file: &Path) -> Option<String> {
    use std::io::Read;
    use windows_sys::Win32::Security::Cryptography::*;
    let mut f = std::fs::File::open(file).ok()?;
    unsafe {
        let mut h = std::ptr::null_mut();
        if BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) != 0 { return None; }
        let mut buf = vec![0u8; 1 << 18];
        let mut ok = true;
        loop {
            match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => if BCryptHashData(h, buf.as_ptr(), n as u32, 0) != 0 { ok = false; break; },
                Err(_) => { ok = false; break; }
            }
        }
        let mut out = [0u8; 32];
        ok &= BCryptFinishHash(h, out.as_mut_ptr(), 32, 0) == 0;
        BCryptDestroyHash(h);
        ok.then(|| out.iter().map(|b| format!("{b:02x}")).collect())
    }
}

/// разрешённые человеком: отпечаток|путь
pub fn allowed() -> Vec<(String, String)> {
    reg_multi(HKLM, REG, "Allowed").iter().filter_map(|l| l.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))).collect()
}

fn save_allowed(v: &[(String, String)]) { reg_set_multi(HKLM, REG, "Allowed", &v.iter().map(|(a, b)| format!("{a}|{b}")).collect::<Vec<_>>()); }

pub fn allow(exe: &str) {
    let Some(h) = sha256(Path::new(exe)) else { return };
    let mut v = allowed();
    // новая версия той же программы заменяет прежнюю
    v.retain(|a| !a.1.eq_ignore_ascii_case(exe));
    v.push((h, exe.to_string()));
    save_allowed(&v);
}

pub fn forget(hash: &str) { let mut v = allowed(); v.retain(|a| a.0 != hash); save_allowed(&v); }

type Stamp = (u64, Option<std::time::SystemTime>);
fn stamp(exe: &str) -> Stamp { std::fs::metadata(exe).map(|m| (m.len(), m.modified().ok())).unwrap_or((0, None)) }

/// подпись и отпечаток считаются один раз, пока файл не изменился
static SEEN: Mutex<Option<HashMap<String, (Stamp, bool, Option<String>)>>> = Mutex::new(None);

fn seen(exe: &str) -> Option<(bool, Option<String>)> {
    let (s, a, b) = SEEN.lock().ok()?.as_ref()?.get(&exe.to_lowercase()).cloned()?;
    (s == stamp(exe)).then_some((a, b))
}

fn look(exe: &str) -> (bool, Option<String>) {
    if let Some(r) = seen(exe) { return r; }
    let st = stamp(exe);
    let sg = signed(exe);
    // отпечаток нужен только программам без подписи и тем, что выполняют чужие команды
    let h = if sg { None } else { sha256(Path::new(exe)) };
    if let Ok(mut g) = SEEN.lock() { g.get_or_insert_with(HashMap::new).insert(exe.to_lowercase(), (st, sg, h.clone())); }
    (sg, h)
}

/// знакомая программа: часть Windows, с подписью издателя или разрешённая
pub fn trusted(exe: &str) -> bool {
    if exe.is_empty() { return false; }
    if hands(exe) { return false; }
    if of_windows(exe) { return true; }
    let (sg, h) = look(exe);
    sg || h.is_some_and(|h| allowed().iter().any(|a| a.0 == h))
}

// ------------------------------------------------------------------ заморозка

#[link(name = "ntdll")]
extern "system" { fn NtSuspendProcess(h: HANDLE) -> i32; fn NtResumeProcess(h: HANDLE) -> i32; }

fn born(h: HANDLE) -> u64 {
    unsafe {
        let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) == 0 { return 0; }
        (c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64
    }
}

/// процесс, отличимый от нового с тем же номером
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pid { pub id: u32, pub born: u64 }

fn with_proc<R>(p: Pid, f: impl FnOnce(HANDLE) -> R) -> Option<R> {
    unsafe {
        let h = OpenProcess(PROCESS_SUSPEND_RESUME | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, p.id);
        if h.is_null() { return None; }
        let r = (born(h) == p.born).then(|| f(h));
        CloseHandle(h);
        r
    }
}

fn pid(id: u32) -> Option<Pid> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if h.is_null() { return None; }
        let b = born(h);
        CloseHandle(h);
        (b != 0).then_some(Pid { id, born: b })
    }
}

/// системные процессы и сама Mimi неприкосновенны: остановишь — встанет вся Windows
fn may_freeze(id: u32, exe: &str) -> bool { id > 4 && id != std::process::id() && !exe.is_empty() && (hands(exe) || !of_windows(exe)) }

fn freeze(p: Pid) -> bool { with_proc(p, |h| unsafe { NtSuspendProcess(h) } >= 0).unwrap_or(false) }
fn thaw(p: Pid) { with_proc(p, |h| unsafe { NtResumeProcess(h); }); }
fn finish(p: Pid) { with_proc(p, |h| unsafe { TerminateProcess(h, 1); WaitForSingleObject(h, 3000); }); }

/// все процессы: номер, родитель, путь
fn all() -> Vec<(u32, u32, String)> { super::procs::Sampler::new().sample().into_iter().map(|p| (p.pid, p.ppid, p.path)).collect() }

/// процессы этого же файла и всё, что они запустили
fn family(root: Option<u32>, exe: &str) -> Vec<Pid> {
    let v = all();
    // powershell и подобные — общие: берём только сам процесс, а не всех однофамильцев
    let mut ids: Vec<u32> = v.iter().filter(|p| Some(p.0) == root || (!hands(exe) && !exe.is_empty() && p.2.eq_ignore_ascii_case(exe))).map(|p| p.0).collect();
    let mut i = 0;
    while i < ids.len() {
        let par = ids[i];
        let pb = pid(par).map(|p| p.born).unwrap_or(u64::MAX);
        // номер родителя мог достаться новому процессу: ребёнок не бывает старше родителя
        for p in v.iter().filter(|p| p.1 == par) { if !ids.contains(&p.0) && pid(p.0).is_some_and(|c| c.born >= pb) { ids.push(p.0); } }
        i += 1;
    }
    ids.iter().filter(|i| v.iter().any(|p| p.0 == **i && may_freeze(p.0, &p.2))).filter_map(|i| pid(*i)).collect()
}

// ------------------------------------------------------------------ автозапуск

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Place { UserRun, UserOnce, Run, Run32, Once, Folder, Service, Task }

impl Place {
    fn key(self) -> Option<(windows_sys::Win32::System::Registry::HKEY, &'static str)> {
        const R: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
        const O: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
        Some(match self { Place::UserRun => (HKCU, R), Place::UserOnce => (HKCU, O), Place::Run => (HKLM, R), Place::Once => (HKLM, O), Place::Run32 => (HKLM, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run"), _ => return None })
    }
    pub fn what(self) -> &'static str {
        match self {
            Place::Service => "добавляет себя в службы Windows, чтобы запускаться вместе с компьютером",
            Place::Task => "добавляет себя в планировщик заданий, чтобы запускаться без спроса",
            _ => "добавляет себя в автозагрузку",
        }
    }
}

type Starts = BTreeMap<(Place, String), String>;

fn folders() -> [PathBuf; 2] {
    let t = r"Microsoft\Windows\Start Menu\Programs\Startup";
    [PathBuf::from(env("APPDATA")).join(t), PathBuf::from(env("ProgramData")).join(t)]
}

fn tasks_dir() -> PathBuf { windir().join(r"System32\Tasks") }

/// команда из файла задания; задания без программы (обработчики Windows) не нужны
fn task_cmd(b: &[u8]) -> Option<String> {
    let s = if b.starts_with(&[0xFF, 0xFE]) { String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(b).into_owned() };
    let tag = |t: &str| s.split_once(&format!("<{t}>")).and_then(|x| x.1.split_once(&format!("</{t}>"))).map(|x| x.0.trim().replace("&quot;", "\"").replace("&amp;", "&"));
    let c = tag("Command")?;
    Some(format!("\"{}\" {}", c.trim_matches('"'), tag("Arguments").unwrap_or_default()).trim().to_string())
}

/// prev — прошлый список: если запись сейчас не читается, она остаётся прежней, а не «пропадает»
fn starts(prev: &Starts) -> Starts {
    let mut m = Starts::new();
    for pl in [Place::UserRun, Place::UserOnce, Place::Run, Place::Run32, Place::Once] {
        let (root, path) = pl.key().unwrap();
        for (n, c) in reg_values(root, path) { m.insert((pl, n), c); }
    }
    for d in folders() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            let low = p.to_string_lossy().to_lowercase();
            if low.ends_with("desktop.ini") { continue; }
            let c = if low.ends_with(".lnk") { crate::shell::apps::lnk_target(&p).map(|t| t.0).unwrap_or_default() } else { p.to_string_lossy().into_owned() };
            m.insert((Place::Folder, p.to_string_lossy().into_owned()), c);
        }
    }
    const S: &str = r"SYSTEM\CurrentControlSet\Services";
    for n in reg_subkeys(HKLM, S) {
        let k = format!(r"{S}\{n}");
        // только обычные программы: драйверы без подписи Windows не загрузит сама
        if reg_dword(HKLM, &k, "Type").unwrap_or(0) & 0x30 == 0 { continue; }
        if let Some(c) = reg_text(HKLM, &k, "ImagePath") { m.insert((Place::Service, n), c); }
    }
    let root = tasks_dir();
    let mut todo = vec![root.clone()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { todo.push(p); continue; }
            let k = (Place::Task, p.strip_prefix(&root).unwrap_or(&p).to_string_lossy().into_owned());
            let c = match std::fs::read(&p) { Ok(b) => task_cmd(&b), Err(_) => prev.get(&k).cloned() };
            if let Some(c) = c { m.insert(k, c); }
        }
    }
    m
}

/// полный путь к программе из команды автозапуска
fn target(cmd: &str) -> String {
    let c = cmd.trim().trim_start_matches(r"\??\");
    let mut e = super::startup::exe_of(c).trim_matches('"').to_string();
    if e.to_lowercase().starts_with(r"\systemroot\") { e = format!(r"{}\{}", windir().display(), &e[12..]); }
    if e.to_lowercase().starts_with(r"system32\") { e = windir().join(&e).to_string_lossy().into_owned(); }
    if !e.contains('\\') {
        for d in [windir().join("System32"), windir(), windir().join(r"System32\WindowsPowerShell\v1.0")] {
            for n in [e.clone(), format!("{e}.exe")] { let p = d.join(&n); if p.is_file() { return p.to_string_lossy().into_owned(); } }
        }
    }
    e
}

const SEP: char = '\u{1}';
fn known() -> Option<Starts> {
    const P: [Place; 8] = [Place::UserRun, Place::UserOnce, Place::Run, Place::Run32, Place::Once, Place::Folder, Place::Service, Place::Task];
    let v = reg_multi(HKLM, REG, "Starts");
    (!v.is_empty()).then(|| v.iter().filter_map(|l| { let mut i = l.splitn(3, SEP); let p = i.next()?; Some(((*P.iter().find(|x| format!("{x:?}") == p)?, i.next()?.to_string()), i.next()?.to_string())) }).collect())
}
fn remember(m: &Starts) { reg_set_multi(HKLM, REG, "Starts", &m.iter().map(|(k, c)| format!("{:?}{SEP}{}{SEP}{c}", k.0, k.1)).collect::<Vec<_>>()); }

/// вернуть как было: новую запись убрать, изменённую — восстановить. То, что было до Guard, не удаляется никогда
fn undo(k: &(Place, String), was: Option<&String>) -> bool {
    match k.0 {
        Place::Folder => was.is_some() || take(&k.1).is_ok(),
        // служба может быть заморожена и на «стоп» не ответит, поэтому только удаляем запись
        Place::Service => match was {
            Some(c) => reg_set_text(HKLM, &format!(r"SYSTEM\CurrentControlSet\Services\{}", k.1), "ImagePath", c, true),
            None => run_capture("sc.exe", &["delete", &k.1]).is_some_and(|r| r.0 == 0),
        },
        Place::Task => {
            let t = format!(r"\{}", k.1);
            // прежнего текста задания уже нет: выключаем, чтобы человек мог поправить его сам
            let a: &[&str] = if was.is_some() { &["/change", "/disable", "/tn", &t] } else { &["/delete", "/f", "/tn", &t] };
            run_capture("schtasks.exe", a).is_some_and(|r| r.0 == 0)
        }
        p => { let (root, path) = p.key().unwrap(); match was { Some(c) => reg_set_text(root, path, &k.1, c, c.contains('%')), None => reg_delete_value(root, path, &k.1) } }
    }
}

// ------------------------------------------------------------------ карантин

fn vault() -> PathBuf { PathBuf::from(env("ProgramData")).join(if cfg!(test) { r"MimiOS\QuarantineTest" } else { r"MimiOS\Quarantine" }) }

/// в карантине: имя файла, откуда взят
pub fn jailed() -> Vec<(String, String)> {
    reg_multi(HKLM, REG, "Quarantine").iter().filter_map(|l| l.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))).collect()
}
fn save_jailed(v: &[(String, String)]) { reg_set_multi(HKLM, REG, "Quarantine", &v.iter().map(|(a, b)| format!("{a}|{b}")).collect::<Vec<_>>()); }

fn carry(a: &Path, b: &Path) -> std::io::Result<()> {
    if std::fs::rename(a, b).is_ok() { return Ok(()); }
    std::fs::copy(a, b)?;
    std::fs::remove_file(a).inspect_err(|_| { let _ = std::fs::remove_file(b); })
}

/// где файл или папка лежат на самом деле, если по дороге есть ссылки
fn real(p: &Path) -> Option<String> { std::fs::canonicalize(p).ok().map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string()) }

/// у Guard высшие права, у вируса — нет: по подставленной ссылке он не должен дотянуться до чужих папок
fn straight(p: &Path) -> bool {
    let Some(r) = real(p) else { return false };
    let (r, a) = (r.to_lowercase(), p.to_string_lossy().to_lowercase());
    [windir().to_string_lossy().into_owned(), env("ProgramFiles"), env("ProgramFiles(x86)"), env("ProgramData")].iter().filter(|d| !d.is_empty()).all(|d| { let d = format!(r"{}\", d.to_lowercase()); !format!(r"{r}\").starts_with(&d) || a.starts_with(&d) && r == a })
}

/// папка карантина, куда пишет только администратор
fn open_vault() -> std::io::Result<PathBuf> {
    let d = vault();
    std::fs::create_dir_all(&d)?;
    let bad = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    if !straight(&d) { return Err(bad()); }
    let s = d.to_string_lossy().into_owned();
    for a in [vec![s.as_str(), "/setowner", "*S-1-5-32-544", "/q"], vec![s.as_str(), "/inheritance:r", "/grant:r", "*S-1-5-32-544:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F", "/q"]] {
        if run_capture("icacls.exe", &a).is_none_or(|r| r.0 != 0) { return Err(bad()); }
    }
    Ok(d)
}

/// убрать файл в карантин: с чужим расширением он не запускается
fn take(file: &str) -> std::io::Result<()> {
    let f = Path::new(file);
    if !std::fs::symlink_metadata(f)?.is_file() || !straight(f) { return Err(std::io::ErrorKind::PermissionDenied.into()); }
    let d = open_vault()?;
    let name = format!("{:08x}{:08x}.locked", rand_u32(), rand_u32());
    carry(Path::new(file), &d.join(&name))?;
    let mut v = jailed();
    v.push((name, file.to_string()));
    save_jailed(&v);
    Ok(())
}

pub fn give_back(name: &str) -> Result<(), String> {
    let mut v = jailed();
    let Some(i) = v.iter().position(|a| a.0 == name) else { return Err("Файла уже нет в карантине".into()) };
    let to = PathBuf::from(&v[i].1);
    if to.exists() { return Err("На прежнем месте уже есть другой файл".into()); }
    // папку могли подменить ссылкой, пока файл лежал в карантине
    let near = to.ancestors().skip(1).find(|d| d.exists());
    if !near.is_some_and(straight) { return Err("Прежняя папка изменилась, возвращать туда небезопасно".into()); }
    if let Some(d) = to.parent() { let _ = std::fs::create_dir_all(d); }
    carry(&vault().join(name), &to).map_err(|_| "Не получилось вернуть файл".to_string())?;
    v.remove(i);
    save_jailed(&v);
    Ok(())
}

// ------------------------------------------------------------------ случаи

#[derive(Clone, Debug, PartialEq)]
pub enum Why { Loot(Loot), Start { place: Place, name: String, was: Option<String>, now: String } }

#[derive(Clone, Debug)]
pub struct Case { pub id: u64, pub exe: String, pub why: Why, pub frozen: Vec<Pid> }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict { Allow, Undo, Kill, Jail }

impl Case {
    pub fn name(&self) -> String { self.exe.rsplit('\\').next().unwrap_or("").to_string() }
    pub fn text(&self) -> String { match &self.why { Why::Loot(l) => l.what().into(), Why::Start { place, .. } => place.what().into() } }
    /// powershell.exe и подобные — часть Windows, их файл трогать нельзя
    pub fn can_jail(&self) -> bool { 
        !hands(&self.exe) && !of_windows(&self.exe) && Path::new(&self.exe).is_file() && straight(Path::new(&self.exe))
    }
    pub fn autostart(&self) -> bool { matches!(self.why, Why::Start { .. }) }
    /// общая программа вроде powershell.exe: виновата не она, а тот, кто её запустил
    pub fn shared(&self) -> bool { hands(&self.exe) }
}

static CASES: Mutex<Vec<Case>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
/// процессы powershell и подобных, которым разрешили работать до закрытия
static PASS: Mutex<Vec<Pid>> = Mutex::new(Vec::new());
/// останавливаем прямо сейчас, вопроса ещё нет
static HOLD: Mutex<Vec<Pid>> = Mutex::new(Vec::new());

pub fn cases() -> Vec<Case> { CASES.lock().map(|c| c.clone()).unwrap_or_default() }

/// замороженные переживают перезапуск оболочки: новая оболочка их разморозит и начнёт следить заново
fn note_frozen() {
    let mut l: Vec<Pid> = CASES.lock().map(|c| c.iter().flat_map(|c| c.frozen.clone()).collect()).unwrap_or_default();
    if let Ok(h) = HOLD.lock() { l.extend(h.iter()); }
    let v: Vec<String> = l.iter().map(|p| format!("{}|{}", p.id, p.born)).collect();
    reg_set_multi(HKLM, REG, "Frozen", &v);
}

fn journal(s: &str) {
    let t = local_time();
    let mut v = reg_multi(HKLM, REG, "Journal");
    v.insert(0, format!("{:02}.{:02} {:02}:{:02}|{s}", t.wDay, t.wMonth, t.wHour, t.wMinute));
    v.truncate(40);
    reg_set_multi(HKLM, REG, "Journal", &v);
}
/// журнал: когда, что
pub fn log_lines() -> Vec<(String, String)> { reg_multi(HKLM, REG, "Journal").iter().filter_map(|l| l.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))).collect() }

/// заморозить и сразу записать это: упадёт оболочка — новая разморозит. Лишняя разморозка безвредна
fn hold(v: Vec<Pid>) -> Vec<Pid> {
    if v.is_empty() { return v; }
    if let Ok(mut h) = HOLD.lock() { h.extend(&v); }
    note_frozen();
    v.into_iter().filter(|p| freeze(*p)).collect()
}
fn unhold() { if let Ok(mut h) = HOLD.lock() { h.clear(); } note_frozen(); }

/// разморозить всё, что осталось от прошлой оболочки
fn thaw_left() {
    let v = reg_multi(HKLM, REG, "Frozen");
    if v.is_empty() { return; }
    for l in v { if let Some((a, b)) = l.split_once('|') { if let (Ok(id), Ok(born)) = (a.parse(), b.parse()) { thaw(Pid { id, born }); } } }
    reg_set_multi(HKLM, REG, "Frozen", &[]);
}

/// номер включения: выключили — начатая работа не должна ничего заморозить
static GEN: AtomicU64 = AtomicU64::new(0);
fn live(gen: u64) -> bool { GEN.load(Ordering::SeqCst) == gen }

fn open_case(gen: u64, exe: String, why: Why, frozen: Vec<Pid>) {
    let c = Case { id: NEXT.fetch_add(1, Ordering::SeqCst), exe, why, frozen };
    let s = format!("{} {}", c.name(), c.text());
    {
        let Ok(mut v) = CASES.lock() else { return };
        // Guard выключили, пока мы разбирались
        if !live(gen) { drop(v); c.frozen.iter().for_each(|p| thaw(*p)); unhold(); return; }
        // запись поменяли ещё раз, пока вопрос висит: помним самое первое значение
        let key = |w: &Why| match w { Why::Start { place, name, .. } => Some((*place, name.clone())), _ => None };
        if let Some(o) = v.iter_mut().find(|o| key(&o.why).is_some() && key(&o.why) == key(&c.why)) {
            o.exe = c.exe; o.why = c.why; o.frozen.extend(c.frozen);
        } else { v.push(c); }
    }
    unhold();
    journal(&s);
    wake();
}

/// решение человека. Ошибка — текст для него же
pub fn decide(id: u64, v: Verdict) -> Result<(), String> {
    let (c, more) = {
        let mut g = CASES.lock().map_err(|_| "Сбой Guard")?;
        let Some(i) = g.iter().position(|c| c.id == id) else { return Ok(()) };
        let c = g.remove(i);
        // решение о самой программе закрывает и остальные вопросы о ней
        let same = |o: &Case| v != Verdict::Undo && !hands(&c.exe) && o.exe.eq_ignore_ascii_case(&c.exe);
        let more: Vec<Case> = g.iter().filter(|o| same(o)).cloned().collect();
        g.retain(|o| !same(o));
        (c, more)
    };
    let mut r = Ok(());
    for c in std::iter::once(&c).chain(&more) {
        let Why::Start { place, name, was, now } = &c.why else { continue };
        let ok = v != Verdict::Allow && undo(&(*place, name.clone()), was.as_ref());
        if v != Verdict::Allow && !ok { r = Err("Не получилось убрать запись из автозапуска".into()); }
        // то, что осталось, считается решённым: иначе один и тот же вопрос вернётся сразу же
        let stays = !ok || *place == Place::Task && was.is_some();
        if stays { if let Ok(g) = SINK.lock() { if let Some(s) = g.as_ref() { let _ = s.send(Ev::Settled((*place, name.clone()), now.clone())); } } }
    }
    let frozen: Vec<Pid> = std::iter::once(&c).chain(&more).flat_map(|c| c.frozen.clone()).collect();
    match v {
        Verdict::Allow => {
            // powershell и подобным навсегда не разрешаем: завтра та же программа выполнит чужую команду
            if !hands(&c.exe) { allow(&c.exe); } else if let Ok(mut g) = PASS.lock() { g.extend(&frozen); }
            frozen.iter().for_each(|p| thaw(*p));
        }
        Verdict::Undo => frozen.iter().for_each(|p| thaw(*p)),
        Verdict::Kill | Verdict::Jail => {
            frozen.iter().for_each(|p| finish(*p));
            // за время вопроса программу могли запустить ещё раз
            if !hands(&c.exe) { family(None, &c.exe).into_iter().for_each(finish); }
            if v == Verdict::Jail && c.can_jail() && take(&c.exe).is_err() { r = Err("Программа остановлена, но её файл занят и остался на месте".into()); }
        }
    }
    journal(&format!("{}: {}{}", c.name(), match v { Verdict::Allow => "разрешено", Verdict::Undo => "автозапуск отменён", Verdict::Kill => "остановлено", Verdict::Jail => "в карантине" }, if r.is_err() { " (не полностью)" } else { "" }));
    note_frozen();
    // список автозапуска запоминается уже с этим решением
    if let Ok(g) = SINK.lock() { if let Some(s) = g.as_ref() { let _ = s.send(Ev::Starts); } }
    r
}

// ------------------------------------------------------------------ наблюдение

enum Ev { File(u32, u64, String), Settled((Place, String), String), Starts, Stop }

static RUNNING: AtomicBool = AtomicBool::new(false);
static SESSION: AtomicU64 = AtomicU64::new(0);
static SINK: Mutex<Option<Sender<Ev>>> = Mutex::new(None);
static WAKE: OnceLock<fn()> = OnceLock::new();

fn wake() { if let Some(f) = WAKE.get() { f(); } }

#[repr(C)]
struct Props { p: EVENT_TRACE_PROPERTIES, name: [u16; 64] }

fn props() -> Box<Props> {
    let mut b: Box<Props> = Box::new(unsafe { std::mem::zeroed() });
    b.p.Wnode.BufferSize = std::mem::size_of::<Props>() as u32;
    b.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    b.p.Wnode.ClientContext = 1;
    b.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    b.p.BufferSize = 64;
    b.p.MinimumBuffers = 8;
    b.p.MaximumBuffers = 64;
    b.p.FlushTimer = 1;
    b.p.LoggerNameOffset = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    b
}

/// событие «файл открыт» (12): Irp, FileObject, поток, параметры, атрибуты, доступ, имя
fn opened(b: &[u8]) -> Option<&[u16]> {
    let n = b.get(32..)?;
    if n.as_ptr() as usize % 2 != 0 { return None; }
    let w = unsafe { std::slice::from_raw_parts(n.as_ptr() as *const u16, n.len() / 2) };
    Some(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())])
}

/// дешёвый отсев без выделения памяти: файлов открываются тысячи в секунду
fn maybe(w: &[u16]) -> bool {
    let i = w.iter().rposition(|c| *c == b'\\' as u16).map(|i| i + 1).unwrap_or(0);
    let n = &w[i..];
    let is = |s: &str| n.len() == s.len() && n.iter().zip(s.bytes()).all(|(a, b)| *a < 128 && (*a as u8).to_ascii_lowercase() == b);
    let end = |s: &str| n.len() >= s.len() && n[n.len() - s.len()..].iter().zip(s.bytes()).all(|(a, b)| *a < 128 && (*a as u8).to_ascii_lowercase() == b);
    match n.len() {
        0 => false,
        7..=23 if ["login data", "login data for account", "cookies", "web data", "local state", "logins.json", "key4.db", "cookies.sqlite", "key_data", "key_datas", "key_data0", "key_data1", "config.vdf"].iter().any(|s| is(s)) => true,
        _ => {
            if end(".ldb") || end(".log") || n.len() > 4 && n[0] | 32 == b's' as u16 && n[1] | 32 == b's' as u16 && n[2] | 32 == b'f' as u16 { return true; }
            // кошельки: имена любые, поэтому по папке
            let find = |s: &str| w.windows(s.len()).any(|x| x.iter().zip(s.bytes()).all(|(a, b)| *a < 128 && (*a as u8).to_ascii_lowercase() == b));
            find("\\exodus.wallet\\") || find("\\electrum\\wallets\\") || find("\\ethereum\\keystore\\")
        }
    }
}

unsafe extern "system" fn on_event(r: *mut EVENT_RECORD) {
    let r = &*r;
    if r.EventHeader.EventDescriptor.Id != 12 || r.UserData.is_null() { return; }
    let id = r.EventHeader.ProcessId;
    if id <= 4 || id == std::process::id() { return; }
    let b = std::slice::from_raw_parts(r.UserData as *const u8, r.UserDataLength as usize);
    let Some(w) = opened(b) else { return };
    if !maybe(w) { return; }
    let p = String::from_utf16_lossy(w);
    if loot(&p).is_none() { return; }
    if let Ok(g) = SINK.lock() { if let Some(s) = g.as_ref() { let _ = s.send(Ev::File(id, r.EventHeader.TimeStamp as u64, p)); } }
}

fn trace_on() -> bool {
    let name = wide(NAME);
    unsafe {
        ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, name.as_ptr(), &mut props().p, EVENT_TRACE_CONTROL_STOP);
        let mut s = CONTROLTRACE_HANDLE { Value: 0 };
        if StartTraceW(&mut s, name.as_ptr(), &mut props().p) != 0 { return false; }
        // только событие 12, остальные Windows отбрасывает сама
        let f = [1u8, 0, 1, 0, 12, 0];
        let mut d = EVENT_FILTER_DESCRIPTOR { Ptr: f.as_ptr() as u64, Size: f.len() as u32, Type: EVENT_FILTER_TYPE_EVENT_ID };
        let mut p: ENABLE_TRACE_PARAMETERS = std::mem::zeroed();
        p.Version = 2;
        p.EnableFilterDesc = &mut d;
        p.FilterDescCount = 1;
        if EnableTraceEx2(s, &KFILE, EVENT_CONTROL_CODE_ENABLE_PROVIDER, 4, 0x80, 0, 0, &p) != 0 {
            ControlTraceW(s, std::ptr::null(), &mut props().p, EVENT_TRACE_CONTROL_STOP);
            return false;
        }
        SESSION.store(s.Value, Ordering::SeqCst);
    }
    std::thread::spawn(|| unsafe {
        let mut name = wide(NAME);
        let mut l: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
        l.LoggerName = name.as_mut_ptr();
        l.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        l.Anonymous2.EventRecordCallback = Some(on_event);
        let h = OpenTraceW(&mut l);
        if h.Value != u64::MAX { ProcessTrace(&h, 1, std::ptr::null(), std::ptr::null()); CloseTrace(h); }
    });
    // сама Windows отдаёт события раз в секунду — для заморозки это поздно
    let me = SESSION.load(Ordering::SeqCst);
    std::thread::spawn(move || while RUNNING.load(Ordering::Relaxed) && SESSION.load(Ordering::Relaxed) == me {
        std::thread::sleep(std::time::Duration::from_millis(40));
        unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: me }, std::ptr::null(), &mut props().p, EVENT_TRACE_CONTROL_FLUSH); }
    });
    true
}

// время события — обычное время Windows (без RAW_TIMESTAMP): по нему видно, тот ли ещё процесс с этим номером

/// ждать изменений автозапуска: реестр и папки сами сообщают о них
fn watch_starts(gen: u64, tx: Sender<Ev>) {
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Registry::*;
    std::thread::spawn(move || unsafe {
        let mut keys: Vec<(HKEY, i32, u32)> = Vec::new();
        for p in [Place::UserRun, Place::UserOnce, Place::Run, Place::Run32, Place::Once] {
            let (r, k) = p.key().unwrap();
            if let Some(h) = reg_open(r, k, false) { keys.push((h, 0, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET)); }
        }
        if let Some(h) = reg_open(HKLM, r"SYSTEM\CurrentControlSet\Services", false) { keys.push((h, 0, REG_NOTIFY_CHANGE_NAME)); }
        let mut hs: Vec<HANDLE> = Vec::new();
        for (k, sub, f) in &keys {
            let e = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            RegNotifyChangeKeyValue(*k, *sub, *f, e, 1);
            hs.push(e);
        }
        let nk = hs.len();
        for (d, sub) in [(folders()[0].clone(), 0), (folders()[1].clone(), 0), (tasks_dir(), 1)] {
            let h = FindFirstChangeNotificationW(wide(&d.to_string_lossy()).as_ptr(), sub, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE);
            if h != INVALID_HANDLE_VALUE { hs.push(h); }
        }
        while live(gen) {
            let r = WaitForMultipleObjects(hs.len() as u32, hs.as_ptr(), 0, 1000);
            if r == WAIT_TIMEOUT { continue; }
            if r == WAIT_FAILED { break; }
            let i = (r - WAIT_OBJECT_0) as usize;
            if i < nk { let (k, sub, f) = keys[i]; RegNotifyChangeKeyValue(k, sub, f, hs[i], 1); } else { FindNextChangeNotification(hs[i]); }
            if tx.send(Ev::Starts).is_err() { break; }
        }
        for (i, h) in hs.iter().enumerate() { if i < nk { CloseHandle(*h); } else { FindCloseChangeNotification(*h); } }
        for (k, ..) in keys { reg_close(k); }
    });
}

/// кто-то открыл чужие секреты
fn on_file(gen: u64, id: u32, at: u64, path: &str) {
    if !live(gen) { return; }
    let Some(l) = loot(path) else { return };
    let Some(exe) = super::procs::exe_path(id) else { return };
    if !may_freeze(id, &exe) { return; }
    let Some(p) = pid(id) else { return };
    // тот процесс уже закрылся, а номер достался другому
    if p.born > at { return; }
    if CASES.lock().map(|c| c.iter().any(|c| c.frozen.contains(&p))).unwrap_or(false) || PASS.lock().map(|g| g.contains(&p)).unwrap_or(false) { return; }
    // браузер читает свои пароли постоянно: знакомого не трогаем совсем
    if seen(&exe).is_some() && trusted(&exe) { return; }
    // сначала остановить, потом разбираться: проверка подписи занимает время
    let mut fr = hold(vec![p]);
    if fr.is_empty() || trusted(&exe) { fr.iter().for_each(|p| thaw(*p)); unhold(); return; }
    fr.extend(hold(family(Some(id), &exe).into_iter().filter(|q| *q != p).collect()));
    // программу уже спрашивали: добавить к тому же вопросу
    if let Ok(mut g) = CASES.lock() {
        if let Some(c) = g.iter_mut().find(|c| c.exe.eq_ignore_ascii_case(&exe) && !hands(&exe)) { c.frozen.extend(fr); drop(g); unhold(); return; }
    }
    open_case(gen, exe, Why::Loot(l), fr);
}

/// base — принятые записи: что было до Guard и что одобрено. Записи, о которых спрашиваем, туда не попадают, поэтому прежнее значение не теряется
fn on_starts(gen: u64, base: &mut Starts) {
    if !live(gen) { return; }
    let new = starts(base);
    let was_base = base.clone();
    let asked: Vec<(Place, String, String)> = cases().into_iter().filter_map(|c| match c.why { Why::Start { place, name, now, .. } => Some((place, name, now)), _ => None }).collect();
    base.retain(|k, _| new.contains_key(k) || asked.iter().any(|a| a.0 == k.0 && a.1 == k.1));
    for (k, c) in &new {
        if base.get(k) == Some(c) || asked.iter().any(|a| a.0 == k.0 && a.1 == k.1 && a.2 == *c) { continue; }
        // в папке автозагрузки значение — уже готовый путь
        let exe = if k.0 == Place::Folder { c.clone() } else { target(c) };
        if trusted(&exe) { base.insert(k.clone(), c.clone()); continue; }
        // powershell и подобные запущены у многих: чужих не трогаем
        let fr = if hands(&exe) { Vec::new() } else { hold(family(None, &exe)) };
        open_case(gen, exe, Why::Start { place: k.0, name: k.1.clone(), was: base.get(k).cloned(), now: c.clone() }, fr);
    }
    if *base != was_base || known().is_none() { save_base(gen, base); }
}

/// под тем же замком, под которым stop() стирает список
fn save_base(gen: u64, base: &Starts) { if let Ok(_g) = CASES.lock() { if live(gen) { remember(base); } } }

/// поддельные профили: появляются, только если такого браузера на компьютере нет
fn decoys(on: bool) {
    let root = PathBuf::from(env("LOCALAPPDATA"));
    for d in DECOYS {
        let (dir, mark) = (root.join(d), root.join(d).join(".mimi guard"));
        if on {
            if dir.exists() { continue; }
            if std::fs::create_dir_all(dir.join("Default")).is_err() { continue; }
            let _ = std::fs::write(&mark, "Приманка Mimi Guard. Удалится сама, если выключить Guard.");
            let mut db = b"SQLite format 3\0".to_vec();
            db.resize(4096, 0);
            let _ = std::fs::write(dir.join(r"Default\Login Data"), &db);
            let _ = std::fs::write(dir.join("Local State"), "{}");
        } else if mark.is_file() {
            // только своё: папку настоящего браузера не трогаем
            for f in [r"Default\Login Data", "Local State", ".mimi guard"] { let _ = std::fs::remove_file(dir.join(f)); }
            for f in [dir.join("Default"), dir.clone()] { let _ = std::fs::remove_dir(f); }
            if let Some(p) = dir.parent() { let _ = std::fs::remove_dir(p); }
        }
    }
}

// ------------------------------------------------------------------ включение

pub fn enabled() -> bool { reg_dword(HKLM, REG, "On") == Some(1) }
/// нужны права администратора (Mimi Settings получает их от оболочки)
pub fn set_enabled(on: bool) -> bool { reg_set_dword(HKLM, REG, "On", on as u32) }

/// привести работу в соответствие с настройкой. notify вызывается из другого потока, когда появился вопрос
pub fn sync(notify: fn()) {
    let _ = WAKE.set(notify);
    if enabled() { start(); return; }
    if RUNNING.load(Ordering::SeqCst) { stop(); } else if is_admin() { thaw_left(); }
}

fn start() -> bool {
    if !is_admin() || RUNNING.swap(true, Ordering::SeqCst) { return false; }
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    thaw_left();
    let (tx, rx) = channel();
    if let Ok(mut s) = SINK.lock() { *s = Some(tx.clone()); }
    decoys(true);
    if !trace_on() { log("guard: ETW не запустился"); }
    watch_starts(gen, tx);
    std::thread::spawn(move || {
        unsafe { windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), 2); }
        // в первый раз всё имеющееся считается своим; потом сравнивается и то, что появилось без Guard
        let mut base = known().unwrap_or_else(|| starts(&Starts::new()));
        on_starts(gen, &mut base);
        while let Ok(e) = rx.recv() {
            let mut again = false;
            let mut next = Some(e);
            // запись появляется в несколько шагов; заодно не читаем всё на каждое изменение
            let mut end = None;
            while let Some(e) = next {
                if !live(gen) { return; }
                match e {
                    Ev::File(id, at, p) => on_file(gen, id, at, &p),
                    Ev::Settled(k, c) => { base.insert(k, c); save_base(gen, &base); }
                    Ev::Starts => { again = true; end.get_or_insert_with(|| std::time::Instant::now() + std::time::Duration::from_millis(150)); }
                    Ev::Stop => return,
                }
                next = end.and_then(|t: std::time::Instant| rx.recv_timeout(t.saturating_duration_since(std::time::Instant::now())).ok());
            }
            if again { on_starts(gen, &mut base); }
        }
    });
    true
}

pub fn stop() {
    if !RUNNING.swap(false, Ordering::SeqCst) { return; }
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, wide(NAME).as_ptr(), &mut props().p, EVENT_TRACE_CONTROL_STOP); }
    if let Ok(mut s) = SINK.lock() { if let Some(s) = s.take() { let _ = s.send(Ev::Stop); } }
    if let Ok(mut c) = CASES.lock() {
        GEN.fetch_add(1, Ordering::SeqCst);
        for c in c.drain(..) { c.frozen.iter().for_each(|p| thaw(*p)); }
        // включат снова — отсчёт с нового списка
        reg_delete_value(HKLM, REG, "Starts");
    }
    note_frozen();
    decoys(false);
    wake();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn knows_the_loot() {
        let u = r"\Device\HarddiskVolume3\Users\Я\AppData";
        for (p, l) in [
            (r"\Local\Google\Chrome\User Data\Default\Login Data", Some(Loot::Browser)), (r"\Local\Microsoft\Edge\User Data\Profile 1\Network\Cookies", Some(Loot::Browser)),
            (r"\Roaming\Opera Software\Opera GX Stable\Login Data", Some(Loot::Browser)), (r"\Roaming\Mozilla\Firefox\Profiles\a.default\key4.db", Some(Loot::Browser)),
            (r"\Local\Amigo\User Data\Default\Login Data", Some(Loot::Decoy)), (r"\Roaming\discord\Local Storage\leveldb\000005.ldb", Some(Loot::Discord)),
            (r"\Roaming\Telegram Desktop\tdata\key_datas", Some(Loot::Telegram)), (r"\Roaming\Exodus\exodus.wallet\seed.seco", Some(Loot::Wallet)),
            (r"\Local\Amigo\User Data", None), (r"\Local\Amigo\User Data\Default", None), (r"\Local\MyGame\Cookies", None), (r"\Local\MyGame\User Data\Default\Login Data", None), (r"\Roaming\game\debug.log", None), (r"\Local\Google\Chrome\User Data\Default\History", None),
        ] {
            let p = format!("{u}{p}");
            assert_eq!(loot(&p), l, "{p}");
            // быстрый отсев не должен терять то, что узнаёт точная проверка
            if l.is_some() { assert!(maybe(&p.encode_utf16().collect::<Vec<_>>()), "{p}"); }
        }
        assert_eq!(loot(r"C:\Program Files (x86)\Steam\config\config.vdf"), Some(Loot::Steam));
        assert!(!maybe(&r"C:\Windows\System32\kernel32.dll".encode_utf16().collect::<Vec<_>>()));
    }

    #[test]
    fn who_is_trusted() {
        let w = windir().to_string_lossy().into_owned();
        assert!(of_windows(&format!(r"{w}\explorer.exe")) && !of_windows(&format!(r"{w}\Temp\a.exe")) && !of_windows(&format!(r"{w}2\a.exe")) && !of_windows(&format!(r"{w}\..\a.exe")));
        assert!(!trusted(&format!(r"{w}\System32\cmd.exe")), "cmd выполняет чужие команды");
        let a = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"assets\conpty\OpenConsole.exe");
        assert!(signed(&a.to_string_lossy()));
        let me = std::env::current_exe().unwrap();
        assert!(!signed(&me.to_string_lossy()));
        // испорченный подписанный файл доверия не получает
        let bad = std::env::temp_dir().join("mimi_guard_bad.exe");
        let mut b = std::fs::read(&a).unwrap();
        let n = b.len() / 3; b[n] ^= 1;
        std::fs::write(&bad, b).unwrap();
        assert!(!signed(&bad.to_string_lossy()));
        std::fs::write(&bad, "abc").unwrap();
        assert_eq!(sha256(&bad).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(bad);
        assert!(!may_freeze(std::process::id(), r"C:\a.exe") && !may_freeze(4, "x") && !may_freeze(500, &format!(r"{w}\System32\lsass.exe")) && may_freeze(500, r"C:\a.exe"));
    }

    #[test]
    fn reads_commands() {
        let x = "<Task><Actions><Exec><Command>\"C:\\a b\\c.exe\"</Command><Arguments>-x &quot;1&quot;</Arguments></Exec></Actions></Task>";
        let mut b = vec![0xFF, 0xFE];
        b.extend(x.encode_utf16().flat_map(|c| c.to_le_bytes()));
        assert_eq!(task_cmd(&b).unwrap(), r#""C:\a b\c.exe" -x "1""#);
        assert_eq!(target(&task_cmd(&b).unwrap()), r"C:\a b\c.exe");
        assert!(task_cmd(b"<Task><ComHandler/></Task>").is_none());
        assert!(target(r"system32\svchost.exe -k netsvcs").to_lowercase().ends_with(r"windows\system32\svchost.exe"));
        assert!(target("powershell -enc AAA").to_lowercase().ends_with(r"v1.0\powershell.exe"));
        // событие: 32 байта полей, дальше имя
        let mut e = vec![0u8; 32];
        e.extend("ab\0".encode_utf16().flat_map(|c| c.to_le_bytes()));
        assert_eq!(opened(&e).unwrap(), &[97, 98]);
        assert!(opened(&e[..20]).is_none());
    }

    /// учебный «вирус»: ничего не крадёт. Открывает приманку, прописывается в автозагрузку и отмечает, что жив
    #[test]
    #[ignore = "запускается из live"]
    fn victim() {
        let Ok(t) = std::env::var("GUARD_VICTIM") else { return };
        std::thread::sleep(Duration::from_millis(800));
        let me = std::env::current_exe().unwrap();
        if t == "run" { reg_set_str(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Run", "MimiGuardTest", &format!("\"{}\"", me.display())); }
        else if t == "decoy" { let _ = std::fs::read(PathBuf::from(env("LOCALAPPDATA")).join(DECOYS[0]).join(r"Default\Login Data")); }
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(20) { let _ = std::fs::write(me.with_extension("tick"), t0.elapsed().as_millis().to_string()); std::thread::sleep(Duration::from_millis(2)); }
    }

    /// весь путь на настоящей Windows; нужны права администратора. Чужие программы не трогает: события других процессов отбрасываются
    #[test]
    #[ignore = "нужны права администратора"]
    fn live() {
        assert!(is_admin(), "нет прав администратора");
        let dir = std::env::temp_dir().join("mimi_guard_live");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("guard_victim.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let tick = || std::fs::read_to_string(exe.with_extension("tick")).unwrap_or_default();
        let run = |t: &str| { use std::os::windows::process::CommandExt; std::process::Command::new(&exe).args(["--ignored", "--exact", "sys::guard::tests::victim"]).env("GUARD_VICTIM", t).creation_flags(0x0800_0000).spawn().unwrap() };
        let still = || { std::thread::sleep(Duration::from_millis(100)); let a = tick(); std::thread::sleep(Duration::from_millis(400)); a == tick() };

        RUNNING.store(true, Ordering::SeqCst);
        let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = channel();
        *SINK.lock().unwrap() = Some(tx.clone());
        decoys(true);
        assert!(trace_on());
        watch_starts(gen, tx);
        let mut old = starts(&Starts::new());
        println!("записей автозапуска: {}", old.len());

        // 1. приманка
        let mut ch = run("decoy");
        let end = Instant::now() + Duration::from_secs(6);
        while cases().is_empty() && Instant::now() < end { if let Ok(Ev::File(id, at, p)) = rx.recv_timeout(Duration::from_millis(100)) { if id == ch.id() { on_file(gen, id, 1, &p); assert!(cases().is_empty(), "чужое время события"); on_file(gen, id, at, &p); } } }
        assert_eq!(cases().len(), 1, "приманка не сработала");
        println!("заморожен через {} мс после чтения приманки", tick());
        assert!(still(), "программа продолжает работать");
        assert_eq!(cases()[0].why, Why::Loot(Loot::Decoy));
        decide(cases()[0].id, Verdict::Kill).unwrap();
        assert!(!ch.wait().unwrap().success());
        assert!(exe.is_file());

        // 2. автозагрузка: заморозить, отменить запись, программа живёт дальше; потом карантин и возврат
        let _ = std::fs::remove_file(exe.with_extension("tick"));
        let mut ch = run("run");
        let ask = |old: &mut Starts| { let end = Instant::now() + Duration::from_secs(6); while cases().is_empty() && Instant::now() < end { if let Ok(Ev::Starts) = rx.recv_timeout(Duration::from_millis(100)) { on_starts(gen, old); } } };
        ask(&mut old);
        assert_eq!(cases().len(), 1, "автозагрузка не замечена");
        println!("заморожен через {} мс после записи в автозагрузку", tick());
        assert!(still());
        const R: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
        decide(cases()[0].id, Verdict::Undo).unwrap();
        assert!(reg_str(HKCU, R, "MimiGuardTest").is_none());
        assert!(!still(), "не разморозился");
        on_starts(gen, &mut old);
        assert!(cases().is_empty(), "вопрос вернулся после отмены");
        // прежняя запись была: два изменения подряд, отмена возвращает самое первое значение и больше не спрашивает
        let first = r"%windir%\explorer.exe";
        reg_set_text(HKCU, R, "MimiGuardTest", first, true);
        on_starts(gen, &mut old);
        assert!(cases().is_empty());
        for tail in ["", " -2"] { reg_set_str(HKCU, R, "MimiGuardTest", &format!("\"{}\"{tail}", exe.display())); on_starts(gen, &mut old); }
        assert_eq!(cases().len(), 1);
        decide(cases()[0].id, Verdict::Undo).unwrap();
        assert_eq!(reg_text(HKCU, R, "MimiGuardTest").as_deref(), Some(first));
        assert!(!still(), "не разморозился после двух изменений");
        on_starts(gen, &mut old);
        assert!(cases().is_empty(), "вопрос вернулся после восстановления");
        reg_delete_value(HKCU, R, "MimiGuardTest");
        on_starts(gen, &mut old);
        remember(&old);
        assert_eq!(known().unwrap(), old, "список автозапуска читается не так, как записан");
        // то же со службой: изменённая возвращается, новая удаляется
        const S: &str = r"SYSTEM\CurrentControlSet\Services\MimiGuardTest";
        let img = || reg_text(HKLM, S, "ImagePath");
        assert_eq!(run_capture("sc.exe", &["create", "MimiGuardTest", "start=", "disabled", "binPath=", first]).unwrap().0, 0);
        on_starts(gen, &mut old);
        assert!(cases().is_empty());
        reg_set_text(HKLM, S, "ImagePath", &exe.to_string_lossy(), true);
        on_starts(gen, &mut old);
        decide(cases()[0].id, Verdict::Undo).unwrap();
        assert_eq!(img().as_deref(), Some(first), "служба не восстановлена");
        on_starts(gen, &mut old);
        assert!(cases().is_empty());
        old.remove(&(Place::Service, "MimiGuardTest".into()));
        reg_set_text(HKLM, S, "ImagePath", &exe.to_string_lossy(), true);
        on_starts(gen, &mut old);
        decide(cases()[0].id, Verdict::Undo).unwrap();
        assert!(img().is_none(), "новая служба не удалена");
        on_starts(gen, &mut old);

        reg_set_str(HKCU, R, "MimiGuardTest", &exe.to_string_lossy());
        on_starts(gen, &mut old);
        decide(cases()[0].id, Verdict::Jail).unwrap();
        ch.wait().unwrap();
        assert!(!exe.is_file() && reg_str(HKCU, R, "MimiGuardTest").is_none());
        give_back(&jailed()[0].0).unwrap();
        assert!(exe.is_file() && jailed().is_empty());

        // 3. разрешённая программа больше вопросов не вызывает
        allow(&exe.to_string_lossy());
        assert!(trusted(&exe.to_string_lossy()));

        // 4. цена наблюдения
        let cpu = || unsafe { let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed(); GetProcessTimes(GetCurrentProcess(), &mut c, &mut x, &mut k, &mut u); (k.dwLowDateTime as u64 + u.dwLowDateTime as u64) / 10_000 };
        let a = cpu();
        std::thread::sleep(Duration::from_secs(5));
        println!("процессорного времени за 5 секунд: {} мс", cpu() - a);
        // выключили — начатая работа ничего не делает; потерянные замороженные размораживаются
        stop();
        on_starts(gen, &mut old);
        assert!(known().is_none() && cases().is_empty());
        let _ = std::fs::remove_file(exe.with_extension("tick"));
        let mut ch = run("idle");
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(hold(vec![pid(ch.id()).unwrap()]).len(), 1);
        assert!(still());
        thaw_left();
        assert!(!still(), "потерянный процесс остался замороженным");
        ch.kill().unwrap();
        ch.wait().unwrap();
        assert!(!PathBuf::from(env("LOCALAPPDATA")).join(DECOYS[0]).exists());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(vault());
        unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(HKLM, wide(REG).as_ptr()); }
    }
}
