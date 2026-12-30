//! Первый запуск системы: `Mimi.exe --first шаг`. Шаги зовут Windows (SetupComplete.cmd), установщик (steps.txt)
//! и задача при загрузке (keepoff). Код выхода 0 — получилось, 3010 — нужна перезагрузка.

use crate::settings::features::{enable_privilege, force_dword};
use crate::util::*;
use std::path::{Path, PathBuf};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER as HKCU, HKEY_LOCAL_MACHINE as HKLM};

const SVC: &str = r"SYSTEM\CurrentControlSet\Services";
const KEEP_TASK: &str = r"MimiOS\KeepUpdatesOff";
/// перезагрузка нужна, чтобы закончить установку: не ошибка
const REBOOT: i32 = 3010;

/// Visual C++ для старых и новых программ: файл и его ключи тихой установки
const VC: [(&str, &[&str]); 6] = [
    ("vc2005", &["/q"]), ("vc2008", &["/q"]), ("vc2010", &["/q", "/norestart"]), ("vc2012", QUIET), ("vc2013", QUIET), ("vc2022", QUIET),
];
const QUIET: &[&str] = &["/install", "/quiet", "/norestart"];

/// ненужные фоновые задачи Windows. Первая при выключенной синхронизации зависает и не даёт перезагрузиться
const TASKS: [&str; 27] = [
    r"International\Synchronize Language Settings",
    r"Application Experience\MareBackup",
    r"Application Experience\Microsoft Compatibility Appraiser",
    r"Application Experience\ProgramDataUpdater",
    r"Application Experience\StartupAppTask",
    r"Customer Experience Improvement Program\Consolidator",
    r"Customer Experience Improvement Program\UsbCeip",
    r"Autochk\Proxy",
    r"DiskDiagnostic\Microsoft-Windows-DiskDiagnosticDataCollector",
    r"Feedback\Siuf\DmClient",
    r"Feedback\Siuf\DmClientOnScenarioDownload",
    r"Flighting\FeatureConfig\ReconcileFeatures",
    r"Flighting\FeatureConfig\UsageDataFlushing",
    r"Flighting\FeatureConfig\UsageDataReporting",
    r"Flighting\OneSettings\RefreshCache",
    r"CloudRestore\Backup",
    r"AppListBackup\Backup",
    r"AppListBackup\BackupNonMaintenance",
    r"Maintenance\WinSAT",
    r"Device Information\Device",
    r"Device Information\Device User",
    r"Diagnosis\Scheduled",
    r"Diagnosis\RecommendedTroubleshootingScanner",
    r"Input\LocalUserSyncDataAvailable",
    r"Input\MouseSyncDataAvailable",
    r"Input\PenSyncDataAvailable",
    r"Input\TouchpadSyncDataAvailable",
];

pub fn run(args: &[String]) -> i32 {
    if !is_admin() { return 5; }
    match args.first().map(|s| s.as_str()).unwrap_or("") {
        "after-setup" => after_setup(),
        "vc" => vc(),
        "dx" => dx(),
        "power" => power(),
        "look" => look(),
        "clean" => clean(),
        "drivers" => crate::sys::newdrivers::run(&|s| note("firststeps.log", s)),
        "keepoff" => keepoff(),
        _ => 2,
    }
}

fn dir() -> PathBuf { windir().join(r"Setup\MimiOS") }
fn payload() -> PathBuf { dir().join("payload") }

/// строка в журнал рядом с установщиком: оба журнала попадают в его отчёт
fn note(file: &str, s: &str) {
    use std::io::Write;
    let t = local_time();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir().join(file)) {
        let _ = writeln!(f, "[{:02}.{:02}.{} {:02}:{:02}:{:02}] {s}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute, t.wSecond);
    }
}

/// выполнить программу и дождаться. line — параметры ровно так, как их увидит программа
fn go(exe: &Path, line: &str) -> i32 {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(exe).raw_arg(line).creation_flags(0x0800_0000).status().ok().and_then(|s| s.code()).unwrap_or(-1)
}

/// от SYSTEM сразу после установки Windows, до первого входа
fn after_setup() -> i32 {
    let say = |s: &str| note("setupcomplete.log", s);
    say("start");
    let p = payload();
    // /D у 7-Zip — последним и ровно в таком виде
    let to = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    for (f, line) in [("firefox", "/S /DesktopShortcut=true /PreventRebootRequired=true".to_string()), ("7zip", format!("/S /D=\"{to}\\7-Zip\""))] {
        let exe = p.join(format!("{f}.exe"));
        say(&format!("{f} {}", go(&exe, &line)));
        let _ = std::fs::remove_file(&exe);
    }
    run_capture("powercfg.exe", &["-h", "off"]);
    // задача, которая ставит обновления из Mimi Store
    say(&format!("update-setup {}", crate::sys::update::admin_setup()));
    for t in TASKS {
        let r = run_capture("schtasks.exe", &["/change", "/tn", &format!(r"\Microsoft\Windows\{t}"), "/disable"]);
        if t == TASKS[0] { say(&format!("sync-language-task {}", r.map_or(-1, |r| r.0))); }
    }
    say("done");
    0
}

fn vc() -> i32 {
    let mut bad = 0;
    for (name, args) in VC {
        for bits in ["x86", "x64"] {
            let c = go(&payload().join(format!("{name}_{bits}.exe")), &args.join(" "));
            note("firststeps.log", &format!("{name}_{bits} {c}"));
            // 1638 — уже стоит такая же или новее
            if !matches!(c, 0 | REBOOT | 1638) { bad = 1; }
        }
    }
    bad
}

fn dx() -> i32 {
    let t = std::env::temp_dir().join("mimios_dx");
    let _ = go(&payload().join("dx_jun2010.exe"), &format!("/Q /T:\"{}\"", t.display()));
    let c = go(&t.join("DXSETUP.exe"), "/silent");
    note("firststeps.log", &format!("directx {c}"));
    let _ = std::fs::remove_dir_all(&t);
    c
}

fn power() -> i32 {
    use crate::sys::schemes;
    let ok = schemes::switch(&schemes::PERF, false) || schemes::switch(&schemes::HIGH, false);
    run_capture("powercfg.exe", &["-h", "off"]);
    if ok { 0 } else { 1 }
}

/// оформление на случай, если профиль создался раньше, чем в него легли настройки; выбор человека применяется следом
fn look() -> i32 {
    crate::settings::set_wallpaper(&windir().join(r"Web\Wallpaper\Windows\img0.jpg").to_string_lossy());
    let p = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    let ok = [("AppsUseLightTheme", 0), ("SystemUsesLightTheme", 0), ("ColorPrevalence", 1)].iter().all(|(n, v)| reg_set_dword(HKCU, p, n, *v));
    if ok { 0 } else { 1 }
}

fn clean() -> i32 {
    // пароль автовхода больше не нужен: стираем его отовсюду
    let k = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
    reg_delete_value(HKLM, k, "DefaultPassword");
    let mut ok = reg_str(HKLM, k, "DefaultPassword").is_none();
    ok &= reg_set_str(HKLM, k, "AutoAdminLogon", "0");
    for f in ["unattend.xml", "unattend-original.xml"] {
        let f = windir().join("Panther").join(f);
        let _ = std::fs::remove_file(&f);
        ok &= !f.exists();
    }
    // этап настройки Windows сам переводит Центр обновления из «Отключена» во «Вручную»: возвращаем
    off("wuauserv");
    ok &= keep_task(true);
    let _ = std::fs::remove_dir_all(payload());
    if ok { 0 } else { 1 }
}

// ------------------------------------------------------------------ Центр обновления остаётся выключенным

fn off(s: &str) {
    enable_privilege("SeRestorePrivilege");
    enable_privilege("SeBackupPrivilege");
    let k = format!(r"{SVC}\{s}");
    if reg_dword(HKLM, &k, "Start").is_none() { return; }
    // диспетчер служб помнит прежний запуск до перезагрузки, а для защищённых служб отвечает отказом: тогда действует запись в реестре
    run_capture("sc.exe", &["config", s, "start=", "disabled"]);
    force_dword(&k, "Start", 4);
    run_capture("sc.exe", &["stop", s]);
}

/// что выключать при загрузке. Microsoft Store без wuauserv не работает: если он включён, эту службу не трогаем
fn kept_off(store: Option<u32>) -> &'static [&'static str] {
    if store == Some(4) { &["wuauserv", "UsoSvc", "WaaSMedicSvc"] } else { &["UsoSvc", "WaaSMedicSvc"] }
}

/// обслуживание Windows после установки компонентов включает Центр обновления обратно: при каждой загрузке выключаем
fn keepoff() -> i32 {
    for s in kept_off(reg_dword(HKLM, &format!(r"{SVC}\InstallService"), "Start")) { off(s); }
    0
}

/// задача при загрузке. В системах до 2.0.34 она зовёт keepoff.cmd, поэтому переключатель в Настройках ставит её заново
pub fn keep_task(on: bool) -> bool {
    let r = if on {
        let cmd = format!("{} --first keepoff", windir().join(r"MimiOS\Mimi.exe").display());
        run_capture("schtasks.exe", &["/create", "/tn", KEEP_TASK, "/tr", &cmd, "/sc", "onstart", "/ru", "SYSTEM", "/rl", "highest", "/f"])
    } else { run_capture("schtasks.exe", &["/delete", "/tn", KEEP_TASK, "/f"]) };
    let _ = std::fs::remove_file(windir().join(r"MimiOS\keepoff.cmd"));
    r.is_some_and(|r| r.0 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_keeps_its_service() {
        assert!(kept_off(Some(4)).contains(&"wuauserv"));
        for on in [Some(3), Some(2), None] { assert_eq!(kept_off(on), ["UsoSvc", "WaaSMedicSvc"]); }
    }

    /// каждый шаг из образа программе знаком: опечатка в steps.txt иначе видна только после установки с нуля
    #[test]
    fn steps_are_known() {
        let src = include_str!("first.rs");
        let steps = include_str!("../../../build/oem/Setup/MimiOS/steps.txt");
        let v: Vec<&str> = steps.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('|')).map(|x| x.1.trim()).collect();
        assert_eq!(v.last(), Some(&"clean"));
        for s in v.iter().chain(&["after-setup", "keepoff", "drivers"]) { assert!(src.contains(&format!("\"{s}\" => ")), "{s}"); }
        assert!(include_str!("../../../build/oem/Setup/Scripts/SetupComplete.cmd").contains("--first after-setup"));
    }
}
