//! Первый вход: драйверы из каталога Microsoft только для тех устройств, у которых драйвера нет.
//! Центр обновления в MimiOS выключен: включается на это время и возвращается, как было, даже если поиск завис.

use crate::settings::features::{enable_privilege, force_dword};
use crate::util::*;
use std::time::Duration;
use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::*;
use windows::Win32::System::UpdateAgent::*;
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE as HKLM;

const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
const LOCKS: [&str; 2] = ["DoNotConnectToWindowsUpdateInternetLocations", "ExcludeWUDriversInQualityUpdate"];
const SVCS: [&str; 2] = ["wuauserv", "DoSvc"];
/// дольше не ждём: установщик рассчитывает на это же время с запасом (installer/src/sys.rs, find_drivers)
const LIMIT: Duration = Duration::from_secs(20 * 60);

fn start_of(s: &str) -> Option<u32> { reg_dword(HKLM, &format!(r"SYSTEM\CurrentControlSet\Services\{s}"), "Start") }
fn set_start(s: &str, v: u32) {
    let how = match v { 2 => "auto", 3 => "demand", _ => "disabled" };
    run_capture("sc.exe", &["config", s, "start=", how]);
    force_dword(&format!(r"SYSTEM\CurrentControlSet\Services\{s}"), "Start", v);
}

/// Центр обновления открыт, пока это живо
struct Open { locks: Vec<(&'static str, u32)>, svcs: Vec<(&'static str, u32)> }
impl Open {
    fn new() -> Open {
        enable_privilege("SeRestorePrivilege");
        enable_privilege("SeBackupPrivilege");
        let o = Open {
            locks: LOCKS.iter().filter_map(|n| Some((*n, reg_dword(HKLM, POLICY, n)?))).collect(),
            svcs: SVCS.iter().filter_map(|s| Some((*s, start_of(s)?))).collect(),
        };
        for (n, _) in &o.locks { reg_set_dword(HKLM, POLICY, n, 0); }
        for (s, _) in &o.svcs { set_start(s, 3); }
        run_capture("sc.exe", &["start", "wuauserv"]);
        o
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        for (n, v) in &self.locks { reg_set_dword(HKLM, POLICY, n, *v); }
        for (s, v) in &self.svcs {
            set_start(s, *v);
            if *v == 4 { run_capture("sc.exe", &["stop", s]); }
        }
    }
}

/// 0 — всё, 3010 — нужна перезагрузка, 1 — ошибка
pub fn run(say: &dyn Fn(&str)) -> i32 {
    let ids = super::devices::lacking();
    say(&format!("без драйвера: {}", ids.join("; ")));
    if ids.is_empty() { return 0; }
    let _open = Open::new();
    let (tx, rx) = std::sync::mpsc::channel();
    let words = tx.clone();
    // зависший поиск остаётся в своём потоке, а настройки возвращаются по времени
    std::thread::spawn(move || { let r = install(&ids, &|s| { let _ = words.send(Err(s)); }); let _ = tx.send(Ok(r)); });
    let end = std::time::Instant::now() + LIMIT;
    loop {
        match rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            Ok(Err(s)) => say(&s),
            Ok(Ok(Ok(reboot))) => return if reboot { 3010 } else { 0 },
            Ok(Ok(Err(e))) => { say(&format!("ошибка: {e}")); return 1; }
            Err(_) => { say("время вышло"); return 1; }
        }
    }
}

fn install(ids: &[String], say: &dyn Fn(String)) -> windows::core::Result<bool> {
    unsafe {
        com();
        let session: IUpdateSession = CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER)?;
        let search = session.CreateUpdateSearcher()?;
        search.SetServerSelection(ssWindowsUpdate)?;
        let all = search.Search(&BSTR::from("IsInstalled=0 and Type='Driver' and IsHidden=0"))?.Updates()?;
        let found: IUpdateCollection = CoCreateInstance(&UpdateCollection, None, CLSCTX_INPROC_SERVER)?;
        for i in 0..all.Count()? {
            let u = all.get_Item(i)?;
            let id = u.cast::<IWindowsDriverUpdate>()?.DriverHardwareID()?.to_string();
            let mine = ids.iter().any(|x| x.eq_ignore_ascii_case(&id));
            say(format!("{} [{id}] -> {}", u.Title()?, if mine { "ставлю" } else { "не нужен" }));
            if !mine { continue; }
            if u.EulaAccepted()? == VARIANT_BOOL(0) { u.AcceptEula()?; }
            found.Add(&u)?;
        }
        if found.Count()? == 0 { return Ok(false); }
        let load = session.CreateUpdateDownloader()?;
        load.SetUpdates(&found)?;
        say(format!("скачано: {}", load.Download()?.ResultCode()?.0));
        let setup = session.CreateUpdateInstaller()?;
        setup.SetUpdates(&found)?;
        let r = setup.Install()?;
        let reboot = r.RebootRequired()? != VARIANT_BOOL(0);
        say(format!("установлено: {}, перезагрузка: {}", r.ResultCode()?.0, if reboot { "нужна" } else { "не нужна" }));
        Ok(reboot)
    }
}
