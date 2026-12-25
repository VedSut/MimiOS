//! Всё, что запускается само: вход, службы, драйверы, задания, расширения Проводника. Выключенное можно вернуть.
//! Записи реестра при выключении уходят в подключ `AutorunsDisabled`, прежний запуск службы — в её значение с тем же именем:
//! так же делает Autoruns из Sysinternals, и обе программы видят выключенное друг другом.

use super::guard::{self, Signer};
use super::startup;
use crate::util::*;
use std::collections::HashMap;
use std::sync::Mutex;
use windows_sys::Win32::System::Registry::HKEY;

const OFF: &str = "AutorunsDisabled";
const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
const BLOCKED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cat { Logon, Service, Driver, Task, Other }

#[derive(Clone, Debug)]
enum Kind {
    /// Run и папки автозагрузки: их выключает сама Windows
    Approved(startup::Item),
    /// значение реестра; back — что должно стоять вместо него
    Value { user: bool, path: String, name: String, back: Option<&'static str> },
    /// служба или драйвер и их нынешний запуск
    Service(u32),
    Task,
    Shell,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Sign { Missing, None, By(String), /** файла у записи нет */ Unknown }

#[derive(Clone, Debug)]
pub struct Entry { pub cat: Cat, pub name: String, pub place: &'static str, pub cmd: String, pub exe: String, pub on: bool, pub sign: Sign, /** почему выключить нельзя */ pub lock: Option<&'static str>, pub windows: bool, id: String, kind: Kind }

fn hive(r: HKEY) -> &'static str { if r == HKLM { "HKLM" } else { "HKCU" } }

/// программа из команды; у rundll32 важна не она сама, а библиотека
fn program(cmd: &str) -> String {
    let e = guard::target(cmd);
    if !e.to_lowercase().ends_with(r"\rundll32.exe") { return e; }
    let low = cmd.to_ascii_lowercase();
    let rest = low.find("rundll32").map(|i| cmd[i + 8..].trim_start_matches(".exe").trim_start_matches(".EXE").trim_start_matches('"').trim()).unwrap_or("");
    let dll = if let Some(q) = rest.strip_prefix('"') { q.split('"').next() } else { rest.split(',').next() }.unwrap_or("").trim();
    if dll.is_empty() { e } else { guard::target(&format!("\"{}\"", expand_env(dll))) }
}

/// файл драйвера или библиотека службы: путь без параметров, кавычек может не быть
fn file(path: &str) -> String { guard::target(&format!("\"{}\"", path.trim().trim_matches('"').trim_start_matches(r"\??\"))) }

/// «@файл.dll,-123» — подпись лежит в самом файле
fn indirect(s: &str) -> Option<String> {
    if !s.starts_with('@') { return Some(s.to_string()).filter(|s| !s.trim().is_empty()); }
    let mut b = [0u16; 512];
    let r = unsafe { windows_sys::Win32::UI::Shell::SHLoadIndirectString(wide(s).as_ptr(), b.as_mut_ptr(), b.len() as u32, std::ptr::null()) };
    (r == 0).then(|| from_wide(&b)).filter(|s| !s.trim().is_empty())
}

fn entry(cat: Cat, name: String, place: &'static str, cmd: String, exe: String, on: bool, id: String, kind: Kind) -> Entry {
    Entry { cat, name, place, cmd, exe, on, sign: Sign::Unknown, lock: None, windows: false, id, kind }
}

/// значения одного ключа: и действующие, и выключенные
fn values(v: &mut Vec<Entry>, cat: Cat, place: &'static str, root: HKEY, path: &str, only: Option<(&str, Option<&'static str>)>, title: Option<&str>) {
    let mut seen: Vec<String> = Vec::new();
    for on in [true, false] {
        let key = if on { path.to_string() } else { format!(r"{path}\{OFF}") };
        for (n, c) in reg_values(root, &key) {
            if n.is_empty() || c.trim().is_empty() || only.is_some_and(|o| !o.0.eq_ignore_ascii_case(&n)) { continue; }
            let back = only.and_then(|o| o.1);
            // программа прописалась снова: важна действующая запись
            if !on && back.is_none() && seen.contains(&n.to_lowercase()) { continue; }
            seen.push(n.to_lowercase());
            let mut e = entry(cat, title.unwrap_or(&n).to_string(), place, c.clone(), if place == EXT { String::new() } else { program(&c) }, on, format!(r"{}\{key}\{n}", hive(root)), Kind::Value { user: root == HKCU, path: path.into(), name: n, back });
            if on && back.is_some_and(|b| b.eq_ignore_ascii_case(c.trim())) { e.lock = Some("Нужно Windows"); }
            v.push(e);
        }
    }
}

const EXT: &str = "Расширение, навязанное браузеру";

/// список без подписей: читается быстро
fn scan() -> Vec<Entry> {
    let mut v = Vec::new();
    for it in startup::list() {
        let place = match it.src { startup::Src::UserRun => "Автозагрузка, для вас", startup::Src::UserFolder => "Папка автозагрузки, для вас", startup::Src::CommonFolder => "Папка автозагрузки, для всех", _ => "Автозагрузка, для всех" };
        let exe = if it.file.is_some() { it.exe.clone() } else { program(&it.cmd) };
        v.push(entry(Cat::Logon, it.name.clone(), place, it.cmd.clone(), exe, it.enabled, format!("{}:{}", it.src.id(), startup::value_name(&it)), Kind::Approved(it)));
    }
    const CV: &str = r"Software\Microsoft\Windows\CurrentVersion";
    for (r, k) in [(HKCU, format!(r"{CV}\RunOnce")), (HKLM, format!(r"{CV}\RunOnce")), (HKLM, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce".into())] { values(&mut v, Cat::Logon, "Один раз при входе", r, &k, None, None); }
    for r in [HKCU, HKLM] { values(&mut v, Cat::Logon, "Скрытая автозагрузка через политики", r, &format!(r"{CV}\Policies\Explorer\Run"), None, None); }
    for (r, k, n, back) in guard::values() { values(&mut v, Cat::Other, "Встроено во вход в Windows", r, k, Some((n, back)), None); }
    for (r, k) in [HKLM, HKCU].into_iter().flat_map(|r| guard::FORCED.map(|k| (r, k))) { values(&mut v, Cat::Other, EXT, r, k, None, Some("Расширение браузера")); }
    // одно и то же значение у каждого подключа
    const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    for (k, n, place) in [(format!(r"{NT}\Image File Execution Options"), "Debugger", "Запускается вместо программы"), (format!(r"{NT}\SilentProcessExit"), "MonitorProcess", "Запускается, когда закрывают программу"),
        (r"SOFTWARE\Microsoft\Active Setup\Installed Components".into(), "StubPath", "При первом входе пользователя"), (r"SOFTWARE\WOW6432Node\Microsoft\Active Setup\Installed Components".into(), "StubPath", "При первом входе пользователя")] {
        for s in reg_subkeys(HKLM, &k) {
            let p = format!(r"{k}\{s}");
            let title = if n == "StubPath" { reg_str(HKLM, &p, "").filter(|t| !t.is_empty()).unwrap_or(s) } else { s };
            values(&mut v, if n == "StubPath" { Cat::Logon } else { Cat::Other }, place, HKLM, &p, Some((n, None)), Some(&title));
        }
    }
    services(&mut v);
    tasks(&mut v);
    shell(&mut v);
    v.sort_by_cached_key(|e| e.name.to_lowercase());
    v
}

fn services(v: &mut Vec<Entry>) {
    for n in reg_subkeys(HKLM, SERVICES) {
        let k = format!(r"{SERVICES}\{n}");
        let (Some(ty), Some(start)) = (reg_dword(HKLM, &k, "Type"), reg_dword(HKLM, &k, "Start")) else { continue };
        // 0x80 — копия службы для вошедшего человека: Windows создаёт её заново из образца
        if ty & 0x80 != 0 { continue; }
        let driver = ty & 0x30 == 0;
        let off = start == 4 && reg_dword(HKLM, &k, OFF).is_some();
        if start > 2 && !off { continue; }
        let path = reg_text(HKLM, &k, "ImagePath").unwrap_or_default();
        let dll = || reg_str(HKLM, &format!(r"{k}\Parameters"), "ServiceDll").or_else(|| reg_str(HKLM, &k, "ServiceDll"));
        let exe = if driver { file(&if path.is_empty() { format!(r"System32\drivers\{n}.sys") } else { path.clone() }) } else {
            let e = guard::target(&path);
            if e.to_lowercase().ends_with(r"\svchost.exe") { dll().map(|d| file(&d)).unwrap_or(e) } else { e }
        };
        let name = reg_text(HKLM, &k, "DisplayName").and_then(|d| indirect(&d)).unwrap_or_else(|| n.clone());
        let (cat, place) = if driver { (Cat::Driver, "Драйвер") } else { (Cat::Service, "Служба") };
        let mut e = entry(cat, name, place, if path.is_empty() { exe.clone() } else { path }, exe, !off, n, Kind::Service(start));
        if driver && start == 0 { e.lock = Some("Нужен при запуске"); }
        // служба из приложения Магазина: менять её Windows разрешает только своему установщику, администратору отказывает
        if !off && is_admin() && reg_str(HKLM, &k, "PackageFullName").is_some() && !with_service(&e.id, |_| true) {
            (e.place, e.lock) = ("Служба приложения: Windows не даёт её выключить", Some("Часть приложения"));
        }
        v.push(e);
    }
}

/// задание выключено, если так сказано в его настройках: у расписания есть своё «включено»
fn task_on(xml: &str) -> bool { !xml.split_once("<Settings>").and_then(|x| x.1.split_once("</Settings>")).is_some_and(|x| x.0.contains("<Enabled>false</Enabled>")) }

fn tasks(v: &mut Vec<Entry>) {
    let root = guard::tasks_dir();
    for p in guard::task_files() {
        let Ok(b) = std::fs::read(&p) else { continue };
        let xml = guard::task_text(&b);
        let Some(cmd) = guard::task_cmd(&b) else { continue };
        let id = format!(r"\{}", p.strip_prefix(&root).unwrap_or(&p).to_string_lossy());
        let mut e = entry(Cat::Task, id.rsplit('\\').next().unwrap_or(&id).to_string(), "Задание", cmd.clone(), program(&cmd), task_on(&xml), id, Kind::Task);
        if e.id.to_lowercase().starts_with(r"\mimios\") { e.lock = Some("Часть MimiOS"); }
        v.push(e);
    }
}

fn shell(v: &mut Vec<Entry>) {
    let mut seen: Vec<String> = Vec::new();
    for root in [HKLM, HKCU] {
        for on in ["*", "AllFilesystemObjects", "Directory", r"Directory\Background", "Folder", "Drive", "DesktopBackground"] {
            let k = format!(r"SOFTWARE\Classes\{on}\shellex\ContextMenuHandlers");
            for n in reg_subkeys(root, &k) {
                let d = reg_str(root, &format!(r"{k}\{n}"), "").unwrap_or_default();
                let Some(id) = [d, n.clone()].into_iter().map(|s| s.trim().to_uppercase()).find(|s| s.starts_with('{') && s.ends_with('}')) else { continue };
                if seen.contains(&id) { continue; }
                let class = |s: &str| [HKCU, HKLM].into_iter().find_map(|r| reg_str(r, &format!(r"SOFTWARE\Classes\CLSID\{id}{s}"), "")).filter(|s| !s.is_empty());
                let Some(dll) = class(r"\InprocServer32") else { continue };
                seen.push(id.clone());
                let name = if n.starts_with('{') { class("").unwrap_or(n) } else { n };
                let blocked = reg_bin(HKLM, BLOCKED, &id).is_some();
                v.push(entry(Cat::Other, name, "Меню правой кнопки", dll.clone(), file(&dll), !blocked, id, Kind::Shell));
            }
        }
    }
}

impl Entry {
    /// узнать издателя и решить, можно ли это выключать
    fn judge(&mut self, who: Option<&Signer>, there: bool) {
        self.sign = match who {
            // «/UserInstall» и подобное — не путь
            _ if !self.exe.contains(':') => Sign::Unknown,
            _ if !there => Sign::Missing,
            Some(s) => Sign::By(s.name.clone()),
            None => Sign::None,
        };
        // powershell и cmd подписаны, но выполняют чужое: частью Windows такую запись не считаем
        self.windows = who.is_some_and(|s| s.windows()) && !guard::hands(&self.exe);
        if there && guard::ours(&self.exe) { (self.sign, self.lock) = (Sign::By("MimiOS".into()), Some("Часть MimiOS")); }
        // без своих служб и драйверов Windows может не загрузиться
        if self.windows && matches!(self.cat, Cat::Service | Cat::Driver) && self.on { self.lock.get_or_insert("Нужно Windows"); }
    }

    fn user(&self) -> bool { matches!(self.kind, Kind::Value { user: true, .. }) || matches!(&self.kind, Kind::Approved(i) if !i.src.machine()) }
}

/// весь список с издателями; подписи проверяются в несколько потоков, поэтому звать не из потока окна
pub fn list() -> Vec<Entry> {
    let mut v = scan();
    let mut files: Vec<String> = v.iter().filter(|e| e.exe.contains(':')).map(|e| e.exe.to_lowercase()).collect();
    files.sort();
    files.dedup();
    let part = files.len().div_ceil(4).max(1);
    let known: HashMap<String, (bool, Option<Signer>)> = std::thread::scope(|s| {
        let t: Vec<_> = files.chunks(part).map(|c| s.spawn(move || c.iter().map(|f| (f.clone(), look(f))).collect::<Vec<_>>())).collect();
        t.into_iter().filter_map(|t| t.join().ok()).flatten().collect()
    });
    for e in &mut v {
        let k = known.get(&e.exe.to_lowercase());
        e.judge(k.and_then(|k| k.1.as_ref()), k.is_some_and(|k| k.0));
    }
    v
}

/// есть ли файл и чья на нём подпись. Проверка читает файл целиком, поэтому ответ помнится, пока файл не изменился
fn look(f: &str) -> (bool, Option<Signer>) {
    static SEEN: Mutex<Option<HashMap<String, (guard::Stamp, Option<Signer>)>>> = Mutex::new(None);
    if !std::path::Path::new(f).is_file() { return (false, None); }
    let (k, st) = (f.to_lowercase(), guard::stamp(f));
    if let Some(s) = SEEN.lock().ok().and_then(|g| g.as_ref()?.get(&k).filter(|s| s.0 == st).cloned()) { return (true, s.1); }
    let who = guard::signer(f);
    if let Ok(mut g) = SEEN.lock() { g.get_or_insert_with(HashMap::new).insert(k, (st, who.clone())); }
    (true, who)
}

/// выключить или вернуть. Общим записям нужны права администратора
pub fn set(e: &Entry, on: bool) -> bool {
    if e.user() || is_admin() { return change(&e.id, on); }
    run_elevated_wait(&mimi_exe().to_string_lossy(), &format!("--admin autorun {} {}", quote_arg(&e.id), if on { "on" } else { "off" })) == Some(0)
}

/// запись ищется заново: список на экране мог устареть
pub fn change(id: &str, on: bool) -> bool {
    let Some(mut e) = scan().into_iter().find(|e| e.id == id) else { return false };
    if e.on == on { return true; }
    let (there, who) = look(&e.exe);
    e.judge(who.as_ref(), there);
    if e.lock.is_some() { return false; }
    let ok = match &e.kind {
        Kind::Approved(it) => if it.src.machine() { startup::admin_approve(it.src, &startup::value_name(it), on) } else { startup::set_enabled(it, on) },
        Kind::Value { user, path, name, back } => flip(if *user { HKCU } else { HKLM }, path, name, *back, on),
        Kind::Service(start) => {
            let k = format!(r"{SERVICES}\{}", e.id);
            if on { reg_dword(HKLM, &k, OFF).is_some_and(|was| start_type(&e.id, was) && reg_delete_value(HKLM, &k, OFF)) }
            else { reg_set_dword(HKLM, &k, OFF, *start) && (start_type(&e.id, 4) || { reg_delete_value(HKLM, &k, OFF); false }) }
        }
        Kind::Task => run_capture("schtasks.exe", &["/change", if on { "/enable" } else { "/disable" }, "/tn", &e.id]).is_some_and(|r| r.0 == 0),
        Kind::Shell => if on { reg_delete_value(HKLM, BLOCKED, &e.id) } else { reg_set_str(HKLM, BLOCKED, &e.id, &e.name) },
    };
    log(&format!("autoruns: {} {} -> {ok}", if on { "on" } else { "off" }, e.id));
    ok
}

/// перенести значение в подключ выключенных или обратно. Сначала пишем новое место, потом убираем старое: при сбое запись не пропадёт
fn flip(root: HKEY, path: &str, name: &str, back: Option<&str>, on: bool) -> bool {
    let off = format!(r"{path}\{OFF}");
    let (from, to) = if on { (off.as_str(), path) } else { (path, off.as_str()) };
    let Some(c) = reg_text(root, from, name) else { return false };
    if !reg_set_text(root, to, name, &c, c.contains('%')) { return false; }
    match back { Some(b) if !on => reg_set_text(root, path, name, b, false), _ => reg_delete_value(root, from, name) }
}

/// через диспетчер служб: правку прямо в реестре он до перезагрузки не увидит
fn start_type(name: &str, start: u32) -> bool {
    use windows_sys::Win32::System::Services::*;
    let nul = std::ptr::null;
    with_service(name, |s| unsafe { ChangeServiceConfigW(s, SERVICE_NO_CHANGE, start, SERVICE_NO_CHANGE, nul(), nul(), std::ptr::null_mut(), nul(), nul(), nul(), nul()) != 0 })
}

/// служба, открытая с правом менять её запуск; false — такого права не дали
fn with_service(name: &str, f: impl FnOnce(windows_sys::Win32::System::Services::SC_HANDLE) -> bool) -> bool {
    use windows_sys::Win32::System::Services::*;
    let nul = std::ptr::null;
    unsafe {
        let m = OpenSCManagerW(nul(), nul(), SC_MANAGER_CONNECT);
        if m.is_null() { return false; }
        let s = OpenServiceW(m, wide(name).as_ptr(), SERVICE_CHANGE_CONFIG);
        let ok = !s.is_null() && f(s);
        if !s.is_null() { CloseServiceHandle(s); }
        CloseServiceHandle(m);
        ok
    }
}

/// для картинок и проверок окна
#[cfg(test)]
pub fn sample(cat: Cat, name: &str, place: &'static str, exe: &str, sign: Sign, on: bool, lock: Option<&'static str>) -> Entry {
    Entry { sign, lock, ..entry(cat, name.into(), place, exe.into(), exe.into(), on, name.into(), Kind::Task) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let w = windir().to_string_lossy().to_lowercase();
        assert_eq!(program(r#"rundll32.exe "C:\My App\a.dll",Start /x"#).to_lowercase(), r"c:\my app\a.dll");
        assert_eq!(program(r"%windir%\system32\rundll32.exe C:\a\b.dll,Start").to_lowercase(), r"c:\a\b.dll");
        assert_eq!(program(r#""C:\İя\rundll32.exe" C:\a\b.dll,Start"#).to_lowercase(), r"c:\a\b.dll");
        assert_eq!(program(r#""C:\Program Files\X\x.exe" -min"#), r"C:\Program Files\X\x.exe");
        assert_eq!(file(r"\??\C:\Program Files\X\x.sys"), r"C:\Program Files\X\x.sys");
        assert_eq!(file(r"\SystemRoot\System32\drivers\x.sys").to_lowercase(), format!(r"{w}\system32\drivers\x.sys"));
        assert_eq!(file(r"System32\drivers\x.sys").to_lowercase(), format!(r"{w}\system32\drivers\x.sys"));
    }

    #[test]
    fn task_state() {
        let t = |trigger: &str, set: &str| format!("<Triggers><LogonTrigger><Enabled>{trigger}</Enabled></LogonTrigger></Triggers><Settings><Enabled>{set}</Enabled></Settings>");
        assert!(task_on(&t("false", "true")) && !task_on(&t("true", "false")) && task_on("<Settings></Settings>"));
    }

    /// выключить и вернуть: запись цела, место по умолчанию не пустеет
    #[test]
    fn off_and_back() {
        let k = format!(r"Software\MimiOS\Test\autoruns{}", std::process::id());
        reg_set_text(HKCU, &k, "App", r"%windir%\a.exe -x", true);
        reg_set_str(HKCU, &k, "Shell", "bad.exe");
        let read = |on: bool, n| reg_text(HKCU, &if on { k.clone() } else { format!(r"{k}\{OFF}") }, n);
        assert!(flip(HKCU, &k, "App", None, false));
        assert_eq!((read(true, "App"), read(false, "App").as_deref()), (None, Some(r"%windir%\a.exe -x")));
        let mut v = Vec::new();
        values(&mut v, Cat::Logon, "", HKCU, &k, None, None);
        assert_eq!(v.iter().filter(|e| e.name == "App" && !e.on).count(), 1);
        assert!(flip(HKCU, &k, "App", None, true));
        assert_eq!((read(true, "App").as_deref(), read(false, "App")), (Some(r"%windir%\a.exe -x"), None));
        assert!(flip(HKCU, &k, "Shell", Some("explorer.exe"), false));
        assert_eq!((read(true, "Shell").as_deref(), read(false, "Shell").as_deref()), (Some("explorer.exe"), Some("bad.exe")));
        assert!(!flip(HKCU, &k, "Nothing", None, false));
        let _ = run_capture("reg.exe", &["delete", &format!(r"HKCU\{k}"), "/f"]);
    }

    /// только читает: что видно на этом компьютере
    #[test]
    #[ignore]
    fn look_around() {
        let t = std::time::Instant::now();
        let n = scan().len();
        let a = t.elapsed();
        let v = list();
        println!("{n} за {a:?}, с подписями за {:?}", t.elapsed() - a);
        for e in &v { println!("{:?} {} {:?} win={} {:?} | {} | {} | {}", e.cat, if e.on { "+" } else { "-" }, e.sign, e.windows, e.lock, e.name, e.place, e.exe); }
        let t = std::time::Instant::now();
        list();
        println!("второй раз за {:?}", t.elapsed());
        let mut ids: Vec<_> = v.iter().map(|e| &e.id).collect();
        ids.sort();
        let all = ids.len();
        ids.dedup();
        assert_eq!(all, ids.len(), "у двух записей одно имя");
    }
}
