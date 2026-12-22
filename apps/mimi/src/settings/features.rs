//! Функции Windows, которые MimiOS выключила при сборке, сгруппированные по смыслу. Включаются обратно здесь.

use crate::util::*;

pub struct Feature { pub id: &'static str, pub title: &'static str, pub desc: &'static str, pub svcs: &'static [(&'static str, u32)] }

/// (служба, исходный тип запуска, если в services_default.txt её нет)
pub const ALL: &[Feature] = &[
    Feature { id: "greet", title: "Экраны входа и блокировки от Mimi", desc: "Приветствие, часы на блокировке, выход из системы и меню Ctrl+Alt+Del. Пароль по-прежнему спрашивает Windows.", svcs: &[(crate::greet::SERVICE, 2)] },
    Feature { id: "print", title: "Печать", desc: "Принтеры и очередь печати. Нужна, чтобы печатать или сохранять в PDF.", svcs: &[("Spooler", 2), ("PrintNotify", 3), ("PrintWorkflowUserSvc", 3)] },
    Feature { id: "scan", title: "Сканеры и камеры", desc: "Загрузка снимков со сканеров и фотоаппаратов.", svcs: &[("StiSvc", 3)] },
    Feature { id: "notify", title: "Уведомления Windows", desc: "Всплывающие уведомления программ и центр уведомлений.", svcs: &[("WpnService", 2), ("WpnUserService", 2)] },
    Feature { id: "update", title: "Обновления Windows", desc: "Автоматическая установка обновлений. После включения Windows может вернуть удалённые части.", svcs: &[("wuauserv", 3), ("UsoSvc", 2), ("WaaSMedicSvc", 3), ("DoSvc", 2)] },
    Feature { id: "search", title: "Индекс поиска Windows", desc: "Индексация файлов для поиска Windows. Поиску Mimi он не нужен.", svcs: &[("WSearch", 2)] },
    Feature { id: "rdp", title: "Удалённый рабочий стол", desc: "Подключение к этому компьютеру по RDP.", svcs: &[("TermService", 3), ("SessionEnv", 3), ("UmRdpService", 3)] },
    Feature { id: "share", title: "Общий доступ к файлам", desc: "Общие папки и видимость компьютера в локальной сети.", svcs: &[("LanmanServer", 2), ("FDResPub", 3), ("fdPHost", 3), ("SSDPSRV", 3), ("upnphost", 3), ("lmhosts", 3)] },
    Feature { id: "hotspot", title: "Мобильный хот-спот", desc: "Раздача интернета с этого компьютера.", svcs: &[("icssvc", 3), ("SharedAccess", 3)] },
    Feature { id: "touch", title: "Сенсорная клавиатура и эмодзи", desc: "Экранная клавиатура, рукописный ввод и панель эмодзи (Win+.).", svcs: &[("TabletInputService", 3)] },
    Feature { id: "xbox", title: "Xbox и Game Pass", desc: "Вход в Xbox, облачные сохранения и сетевая игра в играх Microsoft.", svcs: &[("XblAuthManager", 3), ("XblGameSave", 3), ("XboxNetApiSvc", 3)] },
    Feature { id: "sysmain", title: "Предзагрузка программ", desc: "SysMain: держит частые программы в памяти. Полезна на HDD.", svcs: &[("SysMain", 2)] },
    Feature { id: "autoplay", title: "Автозапуск носителей", desc: "Вопрос «Что сделать с этим диском?» при подключении флешки.", svcs: &[("ShellHWDetection", 2)] },
    Feature { id: "location", title: "Геолокация", desc: "Определение местоположения для программ и погоды.", svcs: &[("lfsvc", 3)] },
    Feature { id: "hello", title: "Windows Hello и отпечатки", desc: "Вход по ПИН-коду, лицу или отпечатку пальца.", svcs: &[("WbioSrvc", 3), ("NgcSvc", 3), ("NgcCtnrSvc", 3)] },
    Feature { id: "smartcard", title: "Смарт-карты", desc: "Вход и подпись с помощью смарт-карт и токенов.", svcs: &[("SCardSvr", 3), ("ScDeviceEnum", 3), ("SCPolicySvc", 3), ("CertPropSvc", 3)] },
    Feature { id: "sync", title: "Буфер обмена между устройствами", desc: "Журнал буфера обмена (Win+V) и связь с телефоном.", svcs: &[("cbdhsvc", 3), ("CDPSvc", 2), ("CDPUserSvc", 2)] },
    Feature { id: "airplane", title: "Режим «в самолёте»", desc: "Переключатель беспроводных модулей на ноутбуках.", svcs: &[("RmSvc", 3)] },
    Feature { id: "errors", title: "Отчёты об ошибках", desc: "Сбор отчётов о сбоях программ.", svcs: &[("WerSvc", 3)] },
    Feature { id: "hyperv", title: "Гостевые службы Hyper-V", desc: "Нужны, только если MimiOS запущена внутри Hyper-V.", svcs: &[("vmickvpexchange", 3), ("vmicguestinterface", 3), ("vmicshutdown", 3), ("vmicheartbeat", 3), ("vmicvmsession", 3), ("vmicrdv", 3), ("vmictimesync", 3), ("vmicvss", 3), ("HvHost", 3)] },
];

const SVC: &str = r"SYSTEM\CurrentControlSet\Services";

pub fn defaults() -> std::collections::HashMap<String, u32> {
    let mut m = std::collections::HashMap::new();
    if let Ok(t) = std::fs::read_to_string(windir().join(r"MimiOS\services_default.txt")) {
        for l in t.lines() {
            if let Some((k, v)) = l.trim().split_once('=') { if let Ok(n) = v.trim().parse() { m.insert(k.trim().to_lowercase(), n); } }
        }
    }
    m
}

/// включена ли функция (хотя бы одна служба не выключена; несуществующие не считаются)
pub fn state(f: &Feature) -> Option<bool> {
    let mut any = false;
    for (s, _) in f.svcs {
        if let Some(st) = reg_dword(HKLM, &format!(r"{SVC}\{s}"), "Start") {
            any = true;
            if st != 4 { return Some(true); }
        }
    }
    if any { Some(false) } else { None }
}

// ------------------------------------------------------------------ помощник администратора

/// включение привилегии (например, SeRestorePrivilege для защищённых ключей служб)
pub fn enable_privilege(name: &str) -> bool {
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let mut tok = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) == 0 { return false; }
        let mut tp: TOKEN_PRIVILEGES = std::mem::zeroed();
        tp.PrivilegeCount = 1;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        let n = wide(name);
        let ok = LookupPrivilegeValueW(std::ptr::null(), n.as_ptr(), &mut tp.Privileges[0].Luid) != 0
            && AdjustTokenPrivileges(tok, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut()) != 0;
        windows_sys::Win32::Foundation::CloseHandle(tok);
        ok
    }
}

/// запись DWORD в HKLM с правом восстановления (обходит запреты на ключах защищённых служб)
pub fn force_dword(path: &str, name: &str, v: u32) -> bool {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut k = std::ptr::null_mut();
        let p = wide(path);
        if RegCreateKeyExW(HKEY_LOCAL_MACHINE, p.as_ptr(), 0, std::ptr::null(), REG_OPTION_BACKUP_RESTORE, KEY_SET_VALUE | KEY_QUERY_VALUE, std::ptr::null(), &mut k, std::ptr::null_mut()) != 0 {
            return reg_set_dword(HKLM, path, name, v);
        }
        let n = wide(name);
        let r = RegSetValueExW(k, n.as_ptr(), 0, REG_DWORD, &v as *const u32 as *const u8, 4);
        RegCloseKey(k);
        r == 0
    }
}

fn svc_instances(base: &str) -> Vec<String> {
    let mut v = vec![base.to_string()];
    let pre = format!("{}_", base.to_lowercase());
    for k in reg_subkeys(HKLM, SVC) { if k.to_lowercase().starts_with(&pre) { v.push(k); } }
    v
}

pub fn admin_apply(id: &str, on: bool) {
    let Some(f) = ALL.iter().find(|f| f.id == id) else { return };
    enable_privilege("SeRestorePrivilege");
    enable_privilege("SeBackupPrivilege");
    let defs = defaults();
    for (s, fallback) in f.svcs {
        let start = if on { *defs.get(&s.to_lowercase()).unwrap_or(fallback) } else { 4 };
        let start = if on && start == 4 { *fallback } else { start };
        for inst in svc_instances(s) {
            let path = format!(r"{SVC}\{inst}");
            if reg_dword(HKLM, &path, "Start").is_none() { continue; }
            force_dword(&path, "Start", start);
            if on { if start == 2 { let _ = run_capture("sc.exe", &["start", &inst]); } } else { let _ = run_capture("sc.exe", &["stop", &inst]); }
        }
    }
    match id {
        "update" => {
            if on { let _ = run_capture("schtasks.exe", &["/delete", "/tn", r"MimiOS\KeepUpdatesOff", "/f"]); }
            else {
                let cmd = windir().join(r"MimiOS\keepoff.cmd").to_string_lossy().to_string();
                let _ = run_capture("schtasks.exe", &["/create", "/tn", r"MimiOS\KeepUpdatesOff", "/tr", &cmd, "/sc", "onstart", "/ru", "SYSTEM", "/rl", "highest", "/f"]);
            }
        }
        "rdp" => {
            reg_set_dword(HKLM, r"SYSTEM\CurrentControlSet\Control\Terminal Server", "fDenyTSConnections", if on { 0 } else { 1 });
            let _ = run_capture("netsh.exe", &["advfirewall", "firewall", "set", "rule", "group=@FirewallAPI.dll,-28752", "new", &format!("enable={}", if on { "yes" } else { "no" })]);
        }
        "share" => {
            let _ = run_capture("netsh.exe", &["advfirewall", "firewall", "set", "rule", "group=@FirewallAPI.dll,-28502", "new", &format!("enable={}", if on { "yes" } else { "no" })]);
        }
        "greet" => { crate::greet::admin_set(on); }
        _ => {}
    }
}
