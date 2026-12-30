//! Обновления MimiOS из Mimi Store. Оболочка раз в день смотрит последний выпуск; ставит его системная задача
//! `MimiOS\Update` (`Mimi.exe --update-run`): скачивает пакет, проверяет подпись, заменяет файлы, при сбое возвращает прежние.
//! Пакет — zip: manifest.txt (version=, reboot=, run=, note=…), папка Windows с файлами и, если нужно, скрипт.

use crate::util::*;
use std::path::{Path, PathBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_REPO: &str = "VedSut/MimiOS";
/// открытый ключ: пакет, подписанный не нашим ключом, не ставится (подпись делает tools\mimibuild, шаг update)
const KEY: [u8; 32] = include!("update_key.in");
const TASK: &str = r"MimiOS\Update";
const SHELL_TASK: &str = r"MimiOS\Shell";
const REG: &str = r"SOFTWARE\MimiOS";
const PACK: &str = "MimiOS-update.zip";
const SIGN: &str = "MimiOS-update.sig";

/// адрес описания последнего выпуска. Меняется только администратором (HKLM), не программами пользователя
fn feed() -> String {
    reg_str(HKLM, REG, "UpdateFeed").filter(|s| s.starts_with("http")).unwrap_or_else(|| format!("https://api.github.com/repos/{DEFAULT_REPO}/releases/latest"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release { pub version: String, pub notes: String, pack: String, sign: String }

fn parse_ver(s: &str) -> Vec<u32> { s.trim().trim_start_matches(['v', 'V']).split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect() }

pub fn newer(a: &str, b: &str) -> bool {
    let (x, y) = (parse_ver(a), parse_ver(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q { return p > q; }
    }
    false
}

/// последний выпуск, если он новее этой сборки
pub fn check() -> Result<Option<Release>, String> {
    let json = crate::sys::http::get_text(&feed(), Some("application/vnd.github+json"))
        .map_err(|e| if e.ends_with("404") { "Выпуски MimiOS пока закрыты для всех".to_string() } else { e })?;
    release(&json)
}

fn release(json: &str) -> Result<Option<Release>, String> {
    use crate::sys::http::json_strings;
    let tag = json_strings(json, "tag_name").into_iter().next().ok_or("Выпусков пока нет")?;
    if !newer(&tag, VERSION) { return Ok(None); }
    let urls = json_strings(json, "browser_download_url");
    let find = |n: &str| urls.iter().find(|u| u.rsplit('/').next() == Some(n)).cloned().ok_or("В новом выпуске нет пакета обновления");
    Ok(Some(Release { version: tag.trim_start_matches(['v', 'V']).to_string(), pack: find(PACK)?, sign: find(SIGN)?, notes: json_strings(json, "body").into_iter().next().unwrap_or_default() }))
}

// ------------------------------------------------------------------ состояние, общее для задачи, магазина и оболочки

#[derive(Clone, Debug, PartialEq)]
pub enum State { Idle, Checking, Loading(u32), Installing, Done(String), Failed(String) }

fn beat() -> u32 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0) }

fn set_state(s: &str) { reg_set_dword(HKLM, REG, "UpdateBeat", beat()); reg_set_str(HKLM, REG, "UpdateState", s); }

pub fn state() -> State {
    let s = reg_str(HKLM, REG, "UpdateState").unwrap_or_default();
    let (k, v) = s.split_once(':').unwrap_or((&s, ""));
    // задачу могли оборвать (выключили компьютер): через пять минут тишины считаем, что её нет
    let alive = beat().saturating_sub(reg_dword(HKLM, REG, "UpdateBeat").unwrap_or(0)) < 300;
    match k {
        "check" if alive => State::Checking,
        "load" if alive => State::Loading(v.parse().unwrap_or(0)),
        "install" if alive => State::Installing,
        "done" => State::Done(v.to_string()),
        "fail" => State::Failed(v.to_string()),
        _ => State::Idle,
    }
}

pub fn needs_reboot() -> bool { reg_dword(HKLM, REG, "UpdateReboot") == Some(1) }

// ------------------------------------------------------------------ запуск

/// запустить установку. ask — можно ли показать запрос прав, если задачи ещё нет
pub fn start(ask: bool) -> bool {
    if run_capture("schtasks.exe", &["/run", "/tn", TASK]).map(|r| r.0 == 0).unwrap_or(false) { return true; }
    // система поставлена до появления автообновлений: задача создаётся один раз
    ask && run_elevated_wait(&mimi_exe().to_string_lossy(), "--admin update-setup") == Some(0)
        && run_capture("schtasks.exe", &["/run", "/tn", TASK]).map(|r| r.0 == 0).unwrap_or(false)
}

pub fn ready() -> bool { run_capture("schtasks.exe", &["/query", "/tn", TASK]).map(|r| r.0 == 0).unwrap_or(false) }

/// с правами администратора: задача без расписания. Запустить её может любой вошедший пользователь, но входных данных у неё нет
pub fn admin_setup() -> i32 {
    let exe = windir().join(r"MimiOS\Mimi.exe");
    let xml = format!(r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>MimiOS: установка обновлений</Description><SecurityDescriptor>D:(A;;FA;;;BA)(A;;FA;;;SY)(A;;GRGX;;;IU)</SecurityDescriptor></RegistrationInfo>
  <Triggers />
  <Principals><Principal id="A"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><AllowStartOnDemand>true</AllowStartOnDemand><ExecutionTimeLimit>PT2H</ExecutionTimeLimit></Settings>
  <Actions Context="A"><Exec><Command>{}</Command><Arguments>--update-run</Arguments></Exec></Actions>
</Task>"#, exe.display());
    let shell = shell_setup();
    let r = create_task(TASK, &xml);
    if r != 0 { r } else { shell }
}

/// задача, которая поднимает оболочку с высшими правами без запроса. Запустить её может любой вошедший,
/// но команда в ней одна: наша оболочка из папки Windows
pub fn shell_setup() -> i32 {
    let exe = windir().join(r"MimiOS\Mimi.exe");
    let xml = format!(r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>MimiOS: оболочка</Description><SecurityDescriptor>D:(A;;FA;;;BA)(A;;FA;;;SY)(A;;GRGX;;;IU)</SecurityDescriptor></RegistrationInfo>
  <Triggers />
  <Principals><Principal id="A"><GroupId>S-1-5-32-545</GroupId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><AllowStartOnDemand>true</AllowStartOnDemand><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority></Settings>
  <Actions Context="A"><Exec><Command>{}</Command><Arguments>--shell</Arguments></Exec></Actions>
</Task>"#, exe.display());
    create_task(SHELL_TASK, &xml)
}

/// есть ли у вошедшего права администратора, которые сейчас придержал контроль учётных записей
fn can_raise() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevationType, TokenElevationTypeLimited, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut t: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) == 0 { return false; }
        let (mut ty, mut n) = (0i32, 0u32);
        let ok = GetTokenInformation(t, TokenElevationType, &mut ty as *mut i32 as _, 4, &mut n) != 0;
        CloseHandle(t);
        ok && ty == TokenElevationTypeLimited
    }
}

/// true — оболочку уже подняла задача с высшими правами, этому процессу делать нечего
pub fn shell_raise() -> bool {
    use windows_sys::Win32::System::Threading::OpenMutexW;
    // у обычной учётной записи высших прав нет: задача подняла бы такую же оболочку, та — следующую, и так без конца
    if is_admin() || !can_raise() || !run_capture("schtasks.exe", &["/run", "/tn", SHELL_TASK]).map(|r| r.0 == 0).unwrap_or(false) { return false; }
    // задача могла не сработать: без оболочки человека не оставляем
    for _ in 0..80 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        unsafe {
            let m = OpenMutexW(0x0010_0000, 0, wide(r"Local\MimiOS.Shell").as_ptr()); // SYNCHRONIZE
            if !m.is_null() { windows_sys::Win32::Foundation::CloseHandle(m); return true; }
            if windows_sys::Win32::Foundation::GetLastError() == 5 { return true; } // есть, но чужой по правам
        }
    }
    log("shell task: no shell in 8 s");
    false
}

fn create_task(name: &str, xml: &str) -> i32 {
    let Some(dir) = work_dir() else { return 1 };
    let f = dir.join("task.xml");
    let bytes: Vec<u8> = std::iter::once(0xFEFFu16).chain(xml.encode_utf16()).flat_map(|u| u.to_le_bytes()).collect();
    if std::fs::write(&f, bytes).is_err() { return 1; }
    let r = run_capture("schtasks.exe", &["/create", "/tn", name, "/xml", &f.to_string_lossy(), "/f"]);
    let _ = std::fs::remove_file(&f);
    if let Some((c, t)) = &r { if *c != 0 { log(&format!("task {name}: {t}")); } }
    r.map(|r| r.0).unwrap_or(1)
}

/// рабочая папка: писать в неё могут только администраторы (права наследуются от Windows)
fn work_dir() -> Option<PathBuf> { let d = windir().join(r"MimiOS\update"); std::fs::create_dir_all(&d).ok()?; Some(d) }

/// обновление и возврат меняют одни и те же файлы: пока идёт одно, другое не начинается
fn lock() -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(work_dir()?.join("lock")).ok()
}

/// Mimi.exe меняется последним: пока он прежний, оборванную работу видно и её можно повторить
fn exe_last(p: &Path) -> bool { p.file_name().map(|n| n.eq_ignore_ascii_case("Mimi.exe")).unwrap_or(false) }

// ------------------------------------------------------------------ установка (системная задача)

fn has_shell_task() -> bool { run_capture("schtasks.exe", &["/query", "/tn", SHELL_TASK]).map(|r| r.0 == 0).unwrap_or(false) }

pub fn run_task() -> i32 {
    if !is_admin() { return 5; }
    let Some(_lock) = lock() else { return 5 };
    // Системы, обновлённые с версий без этой задачи, получают её при первой же проверке. Службы уведомлений Windows там
    // выключены, а без них не работает NVIDIA App: сценарий 1.4.2 их включал, но через него могли и перескочить
    if !has_shell_task() {
        for n in ["WpnService", "WpnUserService"] {
            let k = format!(r"SYSTEM\CurrentControlSet\Services\{n}");
            if reg_dword(HKLM, &k, "Start") == Some(4) { reg_set_dword(HKLM, &k, "Start", 2); }
        }
        shell_setup();
    }
    reg_delete_value(HKLM, REG, "UpdateReboot");
    match install() {
        Ok(Some(v)) => { set_state(&format!("done:{v}")); 0 }
        Ok(None) => { set_state("idle"); 0 }
        Err(e) => { log(&format!("update: {e}")); set_state(&format!("fail:{e}")); 1 }
    }
}

fn install() -> Result<Option<String>, String> {
    set_state("check");
    let dir = work_dir().ok_or("Нет доступа к папке MimiOS")?;
    let Some(rel) = check()? else { return Ok(None) };
    let (zip, new) = (dir.join("pack.zip"), dir.join("new"));
    let _ = std::fs::remove_dir_all(&new);
    let sign = crate::sys::http::get(&rel.sign, None)?;
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut last = 101;
    set_state("load:0");
    crate::sys::http::download(&rel.pack, &zip, |got, total| {
        let pct = total.filter(|t| *t > 0).map(|t| (got * 100 / t) as u32).unwrap_or(0);
        if pct != last { last = pct; set_state(&format!("load:{pct}")); }
    }, &stop)?;
    set_state("install");
    let r = verify(&zip, &sign).and_then(|_| unpack(&zip, &new)).map(|_| super::undo::before(&format!("Перед обновлением MimiOS до {}", rel.version))).and_then(|_| apply(&new, &windir(), &dir.join("old"), VERSION));
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_dir_all(&new);
    let m = r?;
    reg_delete_value(HKLM, REG, "UpdateSkip");
    if m.reboot { reg_set_dword(HKLM, REG, "UpdateReboot", 1); }
    Ok(Some(m.version))
}

fn verify(zip: &Path, sign: &[u8]) -> Result<(), String> {
    let data = std::fs::read(zip).map_err(|e| e.to_string())?;
    check_sign(&data, sign, &KEY)
}

fn check_sign(data: &[u8], sign: &[u8], key: &[u8; 32]) -> Result<(), String> {
    use ed25519_compact::{PublicKey, Signature};
    let bad = |_| "Подпись обновления не подошла, оно не установлено".to_string();
    PublicKey::new(*key).verify(data, &Signature::from_slice(sign).map_err(bad)?).map_err(bad)
}

fn unpack(zip: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let tar = windir().join(r"System32\tar.exe");
    match run_capture(&tar.to_string_lossy(), &["-xf", &zip.to_string_lossy(), "-C", &to.to_string_lossy()]) {
        Some((0, _)) => Ok(()),
        r => { log(&format!("update unpack: {r:?}")); Err("Пакет обновления не распаковался".into()) }
    }
}

#[derive(Debug, Default, PartialEq)]
struct Manifest { version: String, reboot: bool, run: String }

fn manifest(t: &str) -> Manifest {
    let get = |k: &str| t.lines().find_map(|l| l.trim_start_matches('\u{FEFF}').strip_prefix(k)?.strip_prefix('=')).unwrap_or("").trim().to_string();
    Manifest { version: get("version"), reboot: get("reboot") == "1", run: get("run") }
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? { let p = e?.path(); if p.is_dir() { files(&p, out)? } else { out.push(p) } }
    Ok(())
}

/// заменить файлы. Занятый файл нельзя перезаписать, но можно переименовать: прежние уезжают в old и возвращаются при любой ошибке
fn apply(new: &Path, win: &Path, old: &Path, current: &str) -> Result<Manifest, String> {
    let m = manifest(&std::fs::read_to_string(new.join("manifest.txt")).map_err(|_| "В пакете нет описания")?);
    // подпись верна и у старых пакетов: откатить систему ими нельзя
    if !newer(&m.version, current) { return Err("Пакет не новее установленной версии".into()); }
    let src = new.join("Windows");
    let mut list = Vec::new();
    if src.exists() { files(&src, &mut list).map_err(|e| format!("Пакет обновления не читается: {e}"))?; }
    // пустой пакет «поставился» бы и унёс с собой возврат к прошлой версии
    if list.is_empty() && m.run.is_empty() { return Err("В пакете обновления ничего нет".into()); }
    list.sort_by_key(|p| exe_last(p));
    // прежние файлы могут быть ещё запущены (служба экранов входа живёт до перезагрузки): каждому обновлению своя папка
    let all = old;
    let old = (0..).map(|i| old.join(format!("{}_{i}", beat()))).find(|p| !p.exists()).unwrap_or_default();
    std::fs::create_dir_all(&old).map_err(|e| e.to_string())?;
    let beside = |to: &Path| { let mut n = to.as_os_str().to_owned(); n.push(".new"); PathBuf::from(n) };
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let r = (|| -> Result<(), String> {
        let mut pairs = Vec::new();
        // сначала всё новое целиком ложится на диск рядом с прежним: если пропадёт питание, рабочие файлы не тронуты
        for f in &list {
            let rel = f.strip_prefix(&src).map_err(|e| e.to_string())?;
            let to = win.join(rel);
            let err = |e: std::io::Error| format!("Не записался файл {}: {e}", rel.display());
            if let Some(d) = to.parent() { std::fs::create_dir_all(d).map_err(err)?; }
            let tmp = beside(&to);
            pairs.push(to);
            std::fs::copy(f, &tmp).map_err(err)?;
            std::fs::OpenOptions::new().write(true).open(&tmp).and_then(|h| h.sync_all()).map_err(err)?;
        }
        // опись для «Вернуть прошлую версию», до замены. Что сделает скрипт, мы не знаем, поэтому после него возврата нет
        if m.run.is_empty() {
            let mut t = format!("from={}\nto={current}\nreboot={}\n", m.version, m.reboot as u8);
            for (i, to) in pairs.iter().enumerate() {
                if let Ok(rel) = to.strip_prefix(win) { t += &format!("{}={}\n", if to.exists() { i.to_string() } else { "new".into() }, rel.display()); }
            }
            let f = old.join(BACK);
            std::fs::write(&f, t).and_then(|_| std::fs::OpenOptions::new().write(true).open(&f)?.sync_all()).map_err(|e| format!("Не записалась опись: {e}"))?;
        }
        for (i, to) in pairs.iter().enumerate() {
            let err = |e: std::io::Error| format!("Не заменился файл {}: {e}", to.display());
            let keep = if to.exists() { let k = old.join(i.to_string()); std::fs::rename(to, &k).map_err(err)?; Some(k) } else { None };
            done.push((to.clone(), keep));
            std::fs::rename(beside(to), to).map_err(err)?;
        }
        if !m.run.is_empty() {
            let s = new.join(&m.run);
            match run_capture("cmd.exe", &["/d", "/c", &s.to_string_lossy()]) { Some((0, _)) => {} r => { log(&format!("update script: {r:?}")); return Err("Скрипт обновления не выполнился".into()); } }
        }
        Ok(())
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_file(old.join(BACK));
        for (i, (to, keep)) in done.iter().enumerate().rev() {
            // новый файл уже могли запустить: удалить его нельзя, отодвинуть можно
            let _ = std::fs::rename(to, old.join(format!("new{i}")));
            if let Some(k) = keep { if let Err(e) = std::fs::rename(k, to) { log(&format!("update rollback {}: {e}", to.display())); } }
        }
        for f in &list { if let Ok(rel) = f.strip_prefix(&src) { let _ = std::fs::remove_file(beside(&win.join(rel))); } }
        return Err(format!("{e}. Прежняя версия на месте"));
    }
    // папки прошлых обновлений больше не нужны; при неудаче они остаются, и возврат к прошлой версии тоже
    if let Ok(rd) = std::fs::read_dir(all) { for e in rd.flatten() { if e.path() != old { let _ = std::fs::remove_dir_all(e.path()); } } }
    Ok(m)
}

// ------------------------------------------------------------------ возврат к прошлой версии

const BACK: &str = "back.txt";

struct Back { dir: PathBuf, to: String, reboot: bool, files: Vec<(Option<String>, PathBuf)> }

/// опись, по которой можно уйти именно с версии current
fn back_list(old: &Path, current: &str) -> Option<Back> {
    for e in std::fs::read_dir(old).ok()?.flatten() {
        let Ok(t) = std::fs::read_to_string(e.path().join(BACK)) else { continue };
        let mut b = Back { dir: e.path(), to: String::new(), reboot: false, files: Vec::new() };
        let mut from = "";
        for (k, v) in t.lines().filter_map(|l| l.split_once('=')) {
            match k { "from" => from = v, "to" => b.to = v.into(), "reboot" => b.reboot = v == "1", "new" => b.files.push((None, v.into())), i => b.files.push((Some(i.into()), v.into())) }
        }
        let whole = b.files.iter().all(|(k, _)| k.as_ref().map(|k| b.dir.join(k).is_file()).unwrap_or(true));
        b.files.sort_by_key(|f| exe_last(&f.1));
        if from == current && !b.to.is_empty() && !b.files.is_empty() && whole { return Some(b); }
    }
    None
}

/// версия, к которой можно вернуться
pub fn previous() -> Option<String> { back_list(&windir().join(r"MimiOS\update\old"), VERSION).map(|b| b.to) }

/// от этой версии отказались: сама она больше не ставится
pub fn skipped(v: &str) -> bool { reg_str(HKLM, REG, "UpdateSkip").as_deref() == Some(v) }

/// в этой версии ещё нет цветов Firefox и шрифта Mimi: выключить их там было бы нечем
fn before_looks(v: &str) -> bool { newer("1.5.0", v) }

/// вернуть прошлую версию; спросит права администратора. Звать не из потока окна
pub fn go_back() -> Result<(), String> {
    let plain = previous().is_some_and(|v| before_looks(&v));
    let skin = |on: bool| {
        set_flag("SkinFirefox", on);
        // сбой не повод оставаться на версии, от которой отказались
        let code = crate::settings::packs::ask(&["skin"]);
        if code != 0 && code != crate::sys::apptheme::NO_PROFILE { log(&format!("update back, firefox: {code}")); }
    };
    // до замены файлов: потом Mimi.exe уже прежний и убирать цвета не умеет
    let firefox = plain && crate::sys::apptheme::on();
    if firefox { skin(false); }
    let r = match run_elevated_wait(&mimi_exe().to_string_lossy(), "--admin update-back") {
        Some(0) => { reg_delete_value(HKCU, MIMI_KEY, "RestartedFor"); Ok(()) }
        None => Err("Без разрешения вернуть не могу".into()),
        Some(5) => Err("Сейчас ставится обновление, попробуйте чуть позже".into()),
        Some(_) => Err("Не получилось, всё осталось как было".into()),
    };
    if firefox && r.is_err() { skin(true); }
    // шрифт для всех уже снят или остался, если возврат не вышел: окна — вслед за ним
    if plain { crate::sys::sysfont::sync(); }
    r
}

/// с правами администратора
pub fn admin_back() -> i32 {
    let Some(_lock) = lock() else { return 5 };
    let Some(b) = back_list(&windir().join(r"MimiOS\update\old"), VERSION) else { return 2 };
    let font = before_looks(&b.to) && crate::sys::sysfont::on();
    let font_back = || if font { crate::sys::sysfont::admin(true); };
    if font && crate::sys::sysfont::admin(false) != 0 { font_back(); return 1; }
    // отметка раньше файлов: оборвись работа на середине, отвергнутая версия сама не вернётся
    reg_set_str(HKLM, REG, "UpdateSkip", VERSION);
    if let Err(e) = restore(&b, &windir()) { log(&format!("update back: {e}")); reg_delete_value(HKLM, REG, "UpdateSkip"); font_back(); return 1; }
    set_state("idle");
    if b.reboot { reg_set_dword(HKLM, REG, "UpdateReboot", 1); } else { reg_delete_value(HKLM, REG, "UpdateReboot"); }
    0
}

/// прежние файлы копируются рядом и только потом встают на место: оборвать это можно в любой момент и начать снова
fn restore(b: &Back, win: &Path) -> Result<(), String> {
    let beside = |to: &Path| { let mut n = to.as_os_str().to_owned(); n.push(".new"); PathBuf::from(n) };
    let err = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let clean = || for (_, r) in &b.files { let _ = std::fs::remove_file(beside(&win.join(r))); };
    for (k, rel) in &b.files {
        let Some(k) = k else { continue };
        let tmp = beside(&win.join(rel));
        let r = std::fs::copy(b.dir.join(k), &tmp).and_then(|_| std::fs::OpenOptions::new().write(true).open(&tmp)?.sync_all());
        if let Err(e) = r { clean(); return Err(err(&tmp, e)); }
    }
    let stamp = beat();
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let r = (|| -> Result<(), String> {
        for (i, (k, rel)) in b.files.iter().enumerate() {
            let to = win.join(rel);
            let away = if to.exists() { let a = b.dir.join(format!("undone{stamp}_{i}")); std::fs::rename(&to, &a).map_err(|e| err(&to, e))?; Some(a) } else { None };
            done.push((to.clone(), away));
            if k.is_some() { std::fs::rename(beside(&to), &to).map_err(|e| err(&to, e))?; }
        }
        Ok(())
    })();
    if let Err(e) = r {
        for (i, (to, away)) in done.iter().enumerate().rev() {
            if to.exists() { let _ = std::fs::rename(to, b.dir.join(format!("failed{stamp}_{i}"))); }
            if let Some(a) = away { if let Err(e) = std::fs::rename(a, to) { log(&format!("update back {}: {e}", to.display())); } }
        }
        clean();
        return Err(e);
    }
    let _ = std::fs::remove_file(b.dir.join(BACK));
    Ok(())
}

/// Прежний Mimi.exe, отодвинутый при ручной замене: Mimi.old_ЧЧММСС.exe. Их никто не убирал, а каждый по 6 МБ.
/// Других имён не трогаем: то, что нужно для «Вернуть прошлую версию», лежит в update\old
fn leftover(name: &str) -> bool { name.strip_prefix("Mimi.old_").and_then(|n| n.strip_suffix(".exe")).is_some_and(|n| n.len() == 6 && n.bytes().all(|b| b.is_ascii_digit())) }

/// убрать их (от имени системы); запущенный файл Windows удалить не даст, он подождёт следующего раза
pub fn sweep(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.file_type().is_ok_and(|t| t.is_file()) && leftover(&e.file_name().to_string_lossy()) { let _ = std::fs::remove_file(e.path()); }
    }
}

/// обновление из версий до 1.2: им отдаётся один Mimi.exe
pub fn admin_replace(new: &str) -> i32 {
    let cur = windir().join(r"MimiOS\Mimi.exe");
    let old = windir().join(r"MimiOS\Mimi.old.exe");
    let _ = std::fs::remove_file(&old);
    if cur.exists() && std::fs::rename(&cur, &old).is_err() { return 1; }
    if std::fs::copy(new, &cur).is_err() { let _ = std::fs::rename(&old, &cur); return 1; }
    0
}

// ------------------------------------------------------------------ оболочка

/// при запуске: рассказать, что нового, если оболочка поднялась уже новой
pub fn hello() {
    let was = setting("LastVersion");
    if was.as_deref() == Some(VERSION) { return; }
    set_setting("LastVersion", VERSION);
    std::thread::spawn(|| {
        // цвета Firefox: у новой версии они могли измениться, а после сброса настроек их пора убрать
        for _ in 0..5 {
            // 1 — помощник не запустился: Проводник сразу после входа ещё не поднялся
            if crate::settings::packs::ask(&["skin"]) != 1 { break; }
            std::thread::sleep(std::time::Duration::from_secs(20));
        }
        if !has_shell_task() { start(false); }
    });
    if was.map(|w| newer(VERSION, &w)).unwrap_or(false) {
        notify(&format!("MimiOS обновилась до {VERSION}"), if needs_reboot() { "Чтобы всё заработало, перезагрузите компьютер." } else { "Что нового, видно в Mimi Store." }, "store:updates", None);
    }
}

/// раз в минуту: поставилась новая версия — перейти на неё, когда нет игры
pub fn tick(game: bool) {
    crate::replay::tick(game);
    if game { return; }
    let State::Done(v) = state() else { return };
    // один раз на версию: если новая не поднялась, не перезапускаться по кругу
    if newer(&v, VERSION) && setting("RestartedFor").as_deref() != Some(v.as_str()) { set_setting("RestartedFor", &v); spawn_mimi(&["--restart-shell"]); }
}

/// раз в день проверить выпуски (в фоне) и поставить новый, если это не выключено
pub fn background_check() {
    if !flag("AutoUpdateCheck", true) { return; }
    let today = { let t = local_time(); format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay) };
    if setting("UpdateCheckedOn").as_deref() == Some(today.as_str()) { return; }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(90));
        let Ok(r) = check() else { return };
        set_setting("UpdateCheckedOn", &today);
        let Some(rel) = r else { return };
        if skipped(&rel.version) { return; }
        if !start(false) { notify(&format!("Вышла MimiOS {}", rel.version), "Обновить можно в Mimi Store.", "store:updates", None); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("mimi_upd_{n}_{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    /// убираются только свои отодвинутые файлы
    #[test]
    fn sweeps_only_leftovers() {
        let d = dir("sweep");
        let gone = ["Mimi.old_141530.exe", "Mimi.old_000001.exe"];
        let stay = ["Mimi.exe", "Mimi.old.exe", "Mimi_1.2.0_original.exe", "Mimi.old_14153.exe", "Mimi.old_1415300.exe", "Mimi.old_14a530.exe", "Mimi.old_141530.exe.txt", "update"];
        for n in gone.iter().chain(&stay[..7]) { put(d.join(n), "x"); }
        put(d.join(r"update\old\1\back.txt"), "x");
        std::fs::create_dir_all(d.join("Mimi.old_222222.exe")).unwrap();
        sweep(&d);
        assert!(gone.iter().all(|n| !d.join(n).exists()));
        assert!(stay.iter().all(|n| d.join(n).exists()) && d.join(r"update\old\1\back.txt").exists() && d.join("Mimi.old_222222.exe").is_dir());
        let _ = std::fs::remove_dir_all(&d);
    }
    fn put(p: PathBuf, t: &str) { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, t).unwrap(); }

    #[test]
    fn replaces_and_rolls_back() {
        let d = dir("apply");
        let (new, win, old) = (d.join("new"), d.join("win"), d.join("old"));
        put(win.join("a.txt"), "old");
        put(new.join(r"Windows\a.txt"), "new");
        put(new.join(r"Windows\sub\b.txt"), "b");
        put(new.join("manifest.txt"), "version=9.0.0\r\nreboot=1\r\n");
        // сбой скрипта возвращает всё как было
        put(new.join("bad.cmd"), "@exit /b 3");
        put(new.join("manifest.txt"), "version=9.0.0\nrun=bad.cmd\n");
        assert!(apply(&new, &win, &old, "1.0.0").is_err());
        assert_eq!(std::fs::read_to_string(win.join("a.txt")).unwrap(), "old");
        assert!(!win.join(r"sub\b.txt").exists());
        put(new.join("manifest.txt"), "\u{FEFF}version=9.0.0\r\nreboot=1\r\n");
        assert!(apply(&new, &win, &old, "9.0.0").is_err()); // не новее
        let m = apply(&new, &win, &old, "1.0.0").unwrap();
        assert!(m.reboot && m.version == "9.0.0");
        assert_eq!(std::fs::read_to_string(win.join("a.txt")).unwrap(), "new");
        assert!(win.join(r"sub\b.txt").exists() && !win.join("a.txt.new").exists());
        // прежний файл ещё занят, а выходит следующее обновление
        let kept = std::fs::read_dir(&old).unwrap().flatten().map(|e| e.path()).find_map(|p| std::fs::read_dir(p).ok()?.flatten().find(|e| e.file_name() == "0")).unwrap().path();
        use std::os::windows::fs::OpenOptionsExt;
        let hold = std::fs::OpenOptions::new().read(true).share_mode(1).open(kept).unwrap();
        put(new.join("manifest.txt"), "version=9.1.0");
        put(new.join(r"Windows\a.txt"), "newer");
        apply(&new, &win, &old, "9.0.0").unwrap();
        assert_eq!(std::fs::read_to_string(win.join("a.txt")).unwrap(), "newer");
        drop(hold);
        // пустой пакет не ставится, и вернуться на прошлую версию по-прежнему можно
        put(d.join(r"empty\manifest.txt"), "version=9.2.0");
        assert!(apply(&d.join("empty"), &win, &old, "9.1.0").is_err() && back_list(&old, "9.1.0").is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn returns_previous() {
        let d = dir("back");
        let (new, win, old) = (d.join("new"), d.join("win"), d.join("old"));
        put(win.join("a.txt"), "old");
        put(new.join(r"Windows\a.txt"), "new");
        put(new.join(r"Windows\sub\b.txt"), "b");
        put(new.join("manifest.txt"), "version=9.0.0\nreboot=1\n");
        apply(&new, &win, &old, "1.0.0").unwrap();
        // уйти можно только с той версии, которую поставило это обновление
        assert!(back_list(&old, "1.0.0").is_none());
        let b = back_list(&old, "9.0.0").unwrap();
        assert!(b.to == "1.0.0" && b.reboot);
        assert!(before_looks(&b.to) && before_looks("1.4.2") && !before_looks("1.5.0") && !before_looks("1.6"));
        // файл держат: не вышло, но всё на месте
        use std::os::windows::fs::OpenOptionsExt;
        let hold = std::fs::OpenOptions::new().read(true).share_mode(1).open(win.join(r"sub\b.txt")).unwrap();
        assert!(restore(&b, &win).is_err());
        assert_eq!(std::fs::read_to_string(win.join("a.txt")).unwrap(), "new");
        drop(hold);
        restore(&back_list(&old, "9.0.0").unwrap(), &win).unwrap();
        assert_eq!(std::fs::read_to_string(win.join("a.txt")).unwrap(), "old");
        assert!(!win.join(r"sub\b.txt").exists() && !win.join("a.txt.new").exists());
        assert!(back_list(&old, "9.0.0").is_none());
        // неудачное обновление не отнимает возврат, а оборванный возврат можно повторить
        apply(&new, &win, &old, "1.0.0").unwrap();
        put(new.join("bad.cmd"), "@exit /b 3");
        put(new.join("manifest.txt"), "version=9.1.0\nrun=bad.cmd\n");
        assert!(apply(&new, &win, &old, "9.0.0").is_err());
        std::fs::remove_file(win.join(r"sub\b.txt")).unwrap();
        restore(&back_list(&old, "9.0.0").unwrap(), &win).unwrap();
        assert_eq!(std::fs::read_to_string(win.join("a.txt")).unwrap(), "old");
        // после скрипта возврата нет
        put(new.join("ok.cmd"), "@exit /b 0");
        put(new.join("manifest.txt"), "version=9.0.0\nrun=ok.cmd\n");
        apply(&new, &win, &old, "1.0.0").unwrap();
        assert!(back_list(&old, "9.0.0").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_our_signature() {
        use ed25519_compact::{KeyPair, Seed};
        let (a, b) = (KeyPair::from_seed(Seed::new([1; 32])), KeyPair::from_seed(Seed::new([2; 32])));
        let key: [u8; 32] = a.pk[..].try_into().unwrap();
        let s = a.sk.sign(b"pack", None);
        assert!(check_sign(b"pack", &s[..], &key).is_ok());
        assert!(check_sign(b"pacK", &s[..], &key).is_err());
        assert!(check_sign(b"pack", &b.sk.sign(b"pack", None)[..], &key).is_err());
        assert!(check_sign(b"pack", b"", &key).is_err());
    }

    #[test]
    fn finds_package() {
        let j = |v: &str, f: &str| format!(r#"{{"tag_name":"v{v}","assets":[{{"browser_download_url":"https://x/{f}"}},{{"browser_download_url":"https://x/MimiOS-update.sig"}}],"body":"Новое"}}"#);
        assert_eq!(release(&j("0.1.0", PACK)).unwrap(), None);
        assert_eq!(release(&j("99.0.0", PACK)).unwrap().unwrap().pack, "https://x/MimiOS-update.zip");
        assert!(release(&j("99.0.0", "Mimi.exe")).is_err());
    }
}
