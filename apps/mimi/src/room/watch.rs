//! Что программа делала в комнате. Файлы и имена сайтов сообщает Windows (ETW), запущенные программы — задание, в котором они работают,
//! остальное видно после выхода: автозапуск и новые файлы.

use super::keep::{sid_text, Keep, USER};
use crate::sys::guard::{loot, Loot};
use crate::util::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows_sys::core::GUID;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Diagnostics::Etw::*;

const NAME: &str = "MimiRoom";
const KFILE: GUID = GUID::from_u128(0xedd08927_9cc4_4e65_b970_c2560fb5c289);
const DNS: GUID = GUID::from_u128(0x1c95126e_7eea_49a9_a3fe_a378b03ddb4d);

/// приманки в папке временного пользователя: обычной программе они не нужны
const BAIT: [&str; 7] = [
    r"AppData\Local\Google\Chrome\User Data\Default\Login Data", r"AppData\Local\Google\Chrome\User Data\Local State", r"AppData\Local\Microsoft\Edge\User Data\Default\Login Data",
    r"AppData\Roaming\discord\Local Storage\leveldb\000005.ldb", r"AppData\Roaming\Telegram Desktop\tdata\key_datas", r"AppData\Roaming\Exodus\exodus.wallet\seed.seco", r"AppData\Local\Google\Chrome\User Data\Default\Cookies",
];

#[derive(Default)]
struct Seen { sid: Vec<u8>, owner: String, /** устройство закрытого диска → буква */ disks: Vec<(String, String)>, loot: BTreeSet<&'static str>, home: bool, shut: BTreeSet<String>, sites: BTreeSet<String>, ours: HashMap<u32, bool> }
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq)]
pub struct New { pub path: PathBuf, pub size: u64, pub program: bool }

/// отчёт
#[derive(Clone, Default, Debug)]
pub struct Report {
    pub name: String, pub secs: u64, /** программа не запустилась: код Windows */ pub failed: Option<i32>,
    pub loot: Vec<String>, pub home: bool, pub shut: Vec<String>, pub sites: Vec<String>, pub net: bool,
    pub procs: Vec<String>, pub starts: Vec<String>, pub files: Vec<New>, /** созданное вне комнаты: уже убрано */ pub outside: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark { Bad, Odd, Calm }

impl Report {
    pub fn mark(&self) -> Mark {
        if !self.loot.is_empty() { Mark::Bad } else if !self.starts.is_empty() || !self.outside.is_empty() || !self.shut.is_empty() || self.home { Mark::Odd } else { Mark::Calm }
    }
}

fn what(l: Loot) -> &'static str {
    match l {
        Loot::Decoy | Loot::Browser => "пароли и входы браузера", Loot::Discord => "вход в Discord", Loot::Telegram => "вход в Telegram", Loot::Steam => "вход в Steam", Loot::Wallet => "криптокошельки",
        Loot::Chat => "переписку", Loot::Game => "вход в игровые аккаунты", Loot::Server => "пароли от серверов", Loot::Vpn => "ключи VPN", Loot::Vault => "менеджер паролей", Loot::Bait => "документы",
    }
}

// ------------------------------------------------------------------ события Windows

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

fn words(b: &[u8]) -> String { from_wide(&b.chunks_exact(2).take(1000).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) }

unsafe extern "system" fn on_event(r: *mut EVENT_RECORD) {
    let r = &*r;
    if r.UserData.is_null() { return; }
    let id = r.EventHeader.EventDescriptor.Id;
    let file = id == 12 && r.EventHeader.ProviderId.data1 == KFILE.data1;
    if !file && !(id == 3006 && r.EventHeader.ProviderId.data1 == DNS.data1) { return; }
    let Ok(mut g) = SEEN.lock() else { return };
    let Some(s) = g.as_mut() else { return };
    let pid = r.EventHeader.ProcessId;
    let ours = match s.ours.get(&pid) { Some(o) => *o, None => { let o = super::keep::owned(pid, &s.sid); if s.ours.len() > 4000 { s.ours.clear(); } s.ours.insert(pid, o); o } };
    if !ours { return; }
    let b = std::slice::from_raw_parts(r.UserData as *const u8, r.UserDataLength as usize);
    if file { if let Some(n) = b.get(32..) { note(s, &words(n)); } } else { let h = words(b); if s.sites.len() < 300 && site(&h) { s.sites.insert(h.to_lowercase()); } }
}

fn site(h: &str) -> bool { h.contains('.') && h.len() < 120 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)) && !h.ends_with(".arpa") && !h.ends_with(".local") }

/// программа открыла файл или попыталась
fn note(s: &mut Seen, path: &str) {
    if let Some(l) = loot(path) { s.loot.insert(what(l)); }
    let p = path.to_lowercase();
    if !s.owner.is_empty() && (p.contains(&format!(r"\users\{}\", s.owner)) || p.ends_with(&format!(r"\users\{}", s.owner))) { s.home = true; }
    if let Some(d) = s.disks.iter().find(|d| p.strip_prefix(&d.0).is_some_and(|r| r.starts_with('\\') || r.is_empty())) { s.shut.insert(d.1.clone()); }
}

/// «D:\» → «\device\harddiskvolume3»
fn device(root: &str) -> Option<String> {
    let mut b = [0u16; 300];
    let n = unsafe { windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW(wide(&root[..2]).as_ptr(), b.as_mut_ptr(), 300) };
    (n > 0).then(|| from_wide(&b).to_lowercase())
}

/// начать слушать; без этого комната работает, но отчёт будет беднее
pub fn listen(k: &Keep) -> bool {
    // при входе через UAC это тот же человек: оболочку поднимает его же учётная запись
    let owner = PathBuf::from(env("USERPROFILE")).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if let Ok(mut g) = SEEN.lock() { *g = Some(Seen { sid: k.sid.clone(), owner, disks: k.shut.iter().filter_map(|r| Some((device(r)?, r[..2].to_string()))).collect(), ..Default::default() }); }
    let name = wide(NAME);
    unsafe {
        ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, name.as_ptr(), &mut props().p, EVENT_TRACE_CONTROL_STOP);
        let mut s = CONTROLTRACE_HANDLE { Value: 0 };
        if StartTraceW(&mut s, name.as_ptr(), &mut props().p) != 0 { return false; }
        for (g, id, key) in [(KFILE, 12u16, 0x80u64), (DNS, 3006, 0)] {
            let i = id.to_le_bytes();
            let f = [1u8, 0, 1, 0, i[0], i[1]];
            let mut d = EVENT_FILTER_DESCRIPTOR { Ptr: f.as_ptr() as u64, Size: 6, Type: EVENT_FILTER_TYPE_EVENT_ID };
            let mut p: ENABLE_TRACE_PARAMETERS = std::mem::zeroed();
            (p.Version, p.EnableFilterDesc, p.FilterDescCount) = (2, &mut d, 1);
            let e = EnableTraceEx2(s, &g, EVENT_CONTROL_CODE_ENABLE_PROVIDER, 4, key, 0, 0, &p);
            if e != 0 { log(&format!("room: trace {id}: {e}")); }
        }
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
    true
}
fn hush() -> Seen {
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, wide(NAME).as_ptr(), &mut props().p, EVENT_TRACE_CONTROL_STOP); }
    // последние события приходят ещё мгновение после остановки
    std::thread::sleep(std::time::Duration::from_millis(400));
    SEEN.lock().ok().and_then(|mut g| g.take()).unwrap_or_default()
}

// ------------------------------------------------------------------ файлы

/// обойти папку, не заходя по ссылкам: программа могла подложить ссылку на чужие файлы
pub fn walk(d: &Path, depth: u32, out: &mut Vec<(PathBuf, u64, std::time::SystemTime)>) {
    use std::os::windows::fs::MetadataExt;
    if out.len() > 20_000 { return; }
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let Ok(m) = e.metadata() else { continue };
        // 0x400 — точка повторного разбора
        if m.file_attributes() & 0x400 != 0 { continue; }
        if m.is_dir() { if depth > 0 { walk(&e.path(), depth - 1, out); } } else { out.push((e.path(), m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH))); }
    }
}

pub struct Before { files: HashMap<PathBuf, (u64, std::time::SystemTime)>, at: std::time::SystemTime }

/// разложить приманки и запомнить, что в комнате было до программы
pub fn before(k: &Keep) -> Before {
    for b in BAIT {
        let p = k.home.join(b);
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
        let mut body = if b.ends_with("Data") || b.ends_with("Cookies") { b"SQLite format 3\0".to_vec() } else { b"{}".to_vec() };
        body.resize(4096, 0);
        let _ = std::fs::write(p, body);
    }
    let mut v = Vec::new();
    walk(&k.home, 14, &mut v);
    Before { files: v.into_iter().map(|f| (f.0, (f.1, f.2))).collect(), at: std::time::SystemTime::now() }
}

fn program(p: &Path) -> bool { p.extension().is_some_and(|e| ["exe", "dll", "msi", "scr", "com", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta", "jar", "lnk", "sys", "cpl"].iter().any(|x| e.eq_ignore_ascii_case(x))) }

/// то, что Windows заводит каждому пользователю сама
fn noise(rel: &str) -> bool {
    let r = rel.to_lowercase();
    r.starts_with("ntuser") || [r"appdata\local\microsoft\", r"appdata\locallow\microsoft\", r"appdata\roaming\microsoft\", r"appdata\local\packages\", r"appdata\local\connecteddevicesplatform\", r"appdata\local\d3dscache\", r"appdata\local\nvidia\"].iter().any(|n| r.starts_with(n) && !r.contains(r"\startup\")) || r.ends_with("desktop.ini")
}

fn fresh(k: &Keep, b: &Before) -> Vec<New> {
    let mut v = Vec::new();
    walk(&k.home, 14, &mut v);
    let mut out: Vec<New> = v.into_iter().filter(|f| b.files.get(&f.0) != Some(&(f.1, f.2)))
        .filter(|f| f.0.strip_prefix(&k.home).is_ok_and(|r| !noise(&r.to_string_lossy()))).map(|f| New { program: program(&f.0), path: f.0, size: f.1 }).collect();
    out.sort_by(|a, b| b.program.cmp(&a.program).then(a.path.cmp(&b.path)));
    out
}

fn owner_is(p: &Path, sid: &[u8]) -> bool {
    unsafe {
        let (w, mut b, mut n) = (wide(&p.to_string_lossy()), [0u64; 64], 0u32);
        if GetFileSecurityW(w.as_ptr(), OWNER_SECURITY_INFORMATION, b.as_mut_ptr() as _, 512, &mut n) == 0 { return false; }
        let (mut o, mut d) = (std::ptr::null_mut(), 0);
        GetSecurityDescriptorOwner(b.as_mut_ptr() as _, &mut o, &mut d) != 0 && !o.is_null() && EqualSid(o, sid.as_ptr() as _) != 0
    }
}

/// Места, куда Windows пускает писать любого. Созданное там временным пользователем убирается сразу
fn outside(k: &Keep) -> Vec<String> {
    fn go(d: &Path, depth: u32, sid: &[u8], out: &mut Vec<PathBuf>) {
        use std::os::windows::fs::MetadataExt;
        for e in std::fs::read_dir(d).into_iter().flatten().flatten().take(3000) {
            let p = e.path();
            if owner_is(&p, sid) { out.push(p); continue; }
            if depth > 0 && e.metadata().is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0) { go(&p, depth - 1, sid, out); }
        }
    }
    let root = PathBuf::from(&windir().to_string_lossy()[..3]);
    let mut v = Vec::new();
    for (d, n) in [(root.clone(), 0), (root.join("ProgramData"), 2), (root.join(r"Users\Public"), 2), (windir().join("Temp"), 1)] { go(&d, n, &k.sid, &mut v); }
    v.into_iter().filter(|p| *p != k.home).map(|p| {
        // remove_dir_all по ссылкам не ходит
        let _ = if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        p.to_string_lossy().to_string()
    }).collect()
}

fn starts(k: &Keep, b: &Before) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for p in [r"Software\Microsoft\Windows\CurrentVersion\Run", r"Software\Microsoft\Windows\CurrentVersion\RunOnce"] { v.extend(k.reg(p).into_iter().filter(|x| !x.1.to_lowercase().contains("onedrive")).map(|x| x.0)); }
    v.extend(k.reg(r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon").into_iter().filter(|x| ["shell", "userinit"].contains(&x.0.to_lowercase().as_str())).map(|x| format!("Winlogon: {}", x.0)));
    let mut f = Vec::new();
    walk(&k.home.join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup"), 0, &mut f);
    v.extend(f.iter().filter_map(|x| x.0.file_name()).map(|n| n.to_string_lossy().to_string()).filter(|n| n != "desktop.ini"));
    // задания планировщика: файл подписан автором
    let (mut t, dir, sid) = (Vec::new(), windir().join(r"System32\Tasks"), sid_text(&k.sid));
    walk(&dir, 4, &mut t);
    for x in t.into_iter().filter(|x| x.2 >= b.at) {
        let body = std::fs::read(&x.0).map(|b| words(b.get(2..).unwrap_or(&[]))).unwrap_or_default() + &std::fs::read_to_string(&x.0).unwrap_or_default();
        let Ok(rel) = x.0.strip_prefix(&dir) else { continue };
        if !body.contains(&sid) && !body.contains(&format!("\\{USER}")) && !owner_is(&x.0, &k.sid) { continue; }
        let n = format!(r"\{}", rel.to_string_lossy());
        run_capture("schtasks.exe", &["/delete", "/tn", &n, "/f"]);
        v.push(format!("задание {n}"));
    }
    v
}

/// Собрать отчёт. Программы уже остановлены, комната ещё цела
pub fn collect(k: &Keep, b: &Before, procs: &BTreeMap<String, u32>) -> Report {
    let s = hush();
    Report {
        loot: s.loot.iter().map(|x| x.to_string()).collect(), home: s.home, shut: s.shut.into_iter().collect(), sites: s.sites.into_iter().collect(),
        procs: procs.iter().map(|(p, n)| { let f = p.rsplit('\\').next().unwrap_or(p); if *n > 1 { format!("{f} ×{n}") } else { f.to_string() } }).collect(),
        starts: starts(k, b), files: fresh(k, b), outside: outside(k), ..Default::default()
    }
}

/// Забрать созданные документы. Программы остаются в комнате и исчезнут вместе с ней
pub fn take(home: &Path, v: &[New], to: &Path) -> usize {
    let mut n = 0;
    for f in v.iter().filter(|f| !f.program) {
        // со времени отчёта в комнате уже никто не работает, но ссылку на всякий случай не берём
        if !std::fs::symlink_metadata(&f.path).is_ok_and(|m| m.is_file()) { continue; }
        let Ok(rel) = f.path.strip_prefix(home) else { continue };
        let p = to.join(rel);
        if p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::read(&f.path).and_then(|b| std::fs::write(&p, b)).is_ok() {
            // пометка «из интернета»: Windows и Office откроют такой файл осторожно
            let _ = std::fs::write(format!("{}:Zone.Identifier", p.display()), "[ZoneTransfer]\r\nZoneId=3\r\n");
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_what_was_touched() {
        let mut s = Seen { owner: "user".into(), disks: vec![(r"\device\harddiskvolume3".into(), "D:".into())], ..Default::default() };
        note(&mut s, r"\Device\HarddiskVolume2\Windows\System32\user32.dll");
        assert!(s.loot.is_empty() && !s.home && s.shut.is_empty());
        for b in BAIT { let mut t = Seen::default(); note(&mut t, &format!(r"\Device\HarddiskVolume2\Users\MimiRoom\{b}")); assert_eq!(t.loot.len(), 1, "{b}"); assert!(!t.home); }
        note(&mut s, r"\Device\HarddiskVolume2\Users\User\Documents\a.docx");
        note(&mut s, r"\Device\HarddiskVolume3\Work");
        // похожий номер — другой диск
        note(&mut s, r"\Device\HarddiskVolume31\Work");
        assert!(s.home && s.shut.len() == 1);
        assert!(!s.owner.is_empty() && !{ let mut t = Seen { owner: "user".into(), ..Default::default() }; note(&mut t, r"\Device\HarddiskVolume2\Users\User2\x"); t.home });
    }

    #[test]
    fn sites_only() { assert!(site("api.telegram.org") && !site("localhost") && !site("1.0.0.127.in-addr.arpa") && !site("printer.local") && !site("a b.c")); }

    #[test]
    fn windows_noise() {
        assert!(noise(r"NTUSER.DAT") && noise(r"AppData\Local\Microsoft\Windows\x.db") && !noise(r"AppData\Local\Temp\a.exe"));
        assert!(!noise(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\a.lnk"));
    }

    #[test]
    fn verdict() {
        assert_eq!(Report::default().mark(), Mark::Calm);
        assert_eq!(Report { starts: vec!["a".into()], ..Default::default() }.mark(), Mark::Odd);
        assert_eq!(Report { loot: vec!["a".into()], starts: vec!["a".into()], ..Default::default() }.mark(), Mark::Bad);
    }

    #[test]
    fn takes_documents_only() {
        let d = std::env::temp_dir().join(format!("mimi_take_{}", std::process::id()));
        let (home, to) = (d.join("home"), d.join("to"));
        std::fs::create_dir_all(home.join("Desktop")).unwrap();
        let mk = |n: &str, program| { let p = home.join("Desktop").join(n); std::fs::write(&p, "x").unwrap(); New { path: p, size: 1, program } };
        let v = [mk("a.txt", false), mk("b.exe", true)];
        assert_eq!(take(&home, &v, &to), 1);
        assert!(to.join(r"Desktop\a.txt").is_file() && !to.join(r"Desktop\b.exe").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
