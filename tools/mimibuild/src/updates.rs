//! Обновления Windows в готовый образ (после stage1 и shell, до export). Запускать от SYSTEM через планировщик.
//! Берёт все .msu из папки обновлений, сверяет подпись и SHA-1 (он в имени файла из каталога Microsoft), ставит их
//! и возвращает на место то, что обновление включило или принесло заново. Снимки «до» и «после» — в папке state.

use crate::act::*;
use crate::image::{drop_task, hives, START_FILES};
use crate::reg::{self, V};
use crate::say;
use std::collections::BTreeMap;
use std::path::Path;

/// ключ без учёта больших букв -> ключ как есть, значение
type Part = BTreeMap<String, (String, String)>;
/// services, software, profile, tasks, build, files, appx, features, capabilities, packages
type State = Vec<(&'static str, Part)>;
/// значения реестра, которые обязаны остаться прежними
const KEPT: [&str; 3] = ["services", "software", "profile"];
const TREE: &str = r"zSOFT\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree";

pub struct Opts { pub wim: String, pub mount: String, pub updates: String, pub state: String, /** какой должна стать сборка 19045.x */ pub ubr: u32 }

fn part<'a>(s: &'a State, n: &str) -> &'a Part { &s.iter().find(|p| p.0 == n).unwrap().1 }
fn put(p: &mut Part, k: String, v: String) { p.insert(k.to_lowercase(), (k, v)); }
fn same(a: &str, b: &str) -> bool { a.to_lowercase() == b.to_lowercase() }

/// политики, автозапуск, тема и значки: всё, что меняют install, stage1 и shell
fn ours(path: &str) -> bool {
    let p = path.to_lowercase();
    let (up, last) = p.rsplit_once('\\').unwrap_or(("", &p));
    p.contains(r"\policies\") || p.ends_with(r"\policies")
        || up.ends_with(r"\currentversion") && ["run", "themes", "driversearching", "reservemanager", "personalizationcsp"].contains(&last)
        || p.ends_with(r"\explorer\shell icons")
        || up.ends_with(r"\image file execution options") && ["winlogon.exe", "taskmgr.exe"].contains(&last)
        || up.ends_with(r"\explorer\mycomputer\namespace")
        || up.ends_with(r"\currentversion\uninstall") && last.starts_with("microsoft edge")
}
/// это Windows меняет для себя при каждом обновлении: не наши настройки
fn windows_own(k: &str) -> bool { k.to_lowercase().contains(r"\uev\agent|") || ends(k, "UserConsoleVersion") || ends(k, "|HardReserveAdjustment") }

/// то, что удаляют install и stage1; остальное новое только показано в разнице
fn gone(f: &str) -> bool {
    let f = f.to_lowercase();
    ["microsoft.microsoftedgedevtoolsclient", "microsoft.windows.peopleexperiencehost", "microsoft.windows.sechealthui", "microsoft.windows.callingshellapp", "microsoft.windows.secureassessmentbrowser",
        "microsoft.windows.search", "microsoft.windows.cortana", "microsoft.xboxgamecallableui", "parentalcontrols", "microsoft.windows.narratorquickstart", "microsoft.bioenrollment"].iter().any(|a| f.contains(&format!(r"systemapps\{a}_")))
        || ["edge", "edgeupdate", "edgecore", "edgewebview", "temp"].iter().any(|a| f.ends_with(&format!(r"\microsoft\{a}")))
        || f.ends_with("microsoft edge.lnk") || f.ends_with("onedrivesetup.exe") || f.contains("windows defender") || f.contains("securityhealth") || f.ends_with(r"drivers\wd")
}
/// задачи, которые удаляет install. k — «путь|Id»
fn task_off(k: &str) -> bool {
    let k = k.to_lowercase();
    ["application experience", "customer experience improvement program", r"autochk\proxy", "feedback", "windows error reporting", "updateorchestrator", "windowsupdate", "waasmedic", "windows defender",
        "cloudexperiencehost", "maps", "xblgamesave", "installservice", "flighting", "pi", "microsoft-windows-diskdiagnosticdatacollector"].iter().any(|t| k.contains(&format!(r"\{t}\")) || k.contains(&format!(r"\{t}|")))
        || k.contains(r"\microsoftedgeupdate")
}

fn dump(root: &str, key: impl Fn(&str) -> bool, data: impl Fn(&str) -> bool, denied: &mut u32) -> Res<Part> {
    let mut r = Part::new();
    *denied += reg::walk(&format!(r"HKLM\{root}"), &mut |p, n, v| if key(p) || data(&v) { put(&mut r, format!("{p}|{n}"), v); }).map_err(|e| format!("нет ключа {root} ({e})"))?;
    Ok(r)
}

fn snapshot(c: &Ctx, o: &Opts, name: &str) -> Res<State> {
    say!(c, "{} == snapshot: {name}", time());
    let m = &o.mount;
    let image = format!("/Image:{m}");
    let mut denied = 0;
    let mut s: State = c.hives(&hives(m), || {
        if c.plan { println!(r"  читается состояние образа, оно пишется в {}\{name}\*.txt", o.state); return Ok(Vec::new()); }
        let services = r"zSYS\ControlSet001\Services";
        let mut svc = dump(services, |p| p.len() > services.len() && !p[services.len() + 1..].contains('\\'), |_| false, &mut denied)?;
        svc.retain(|k, _| k.ends_with("|start") || k.ends_with("|delayedautostart"));
        let mut soft = dump("zSOFT", ours, |v| v.to_lowercase().contains("mimi"), &mut denied)?;
        let mut profile = dump("zDEF", |_| true, |_| true, &mut denied)?;
        for p in [&mut soft, &mut profile] { p.retain(|k, _| !windows_own(k)); }
        let mut tasks = dump(TREE, |_| true, |_| true, &mut denied)?;
        tasks.retain(|k, _| k.ends_with("|id"));
        let cv = r"HKLM\zSOFT\Microsoft\Windows NT\CurrentVersion";
        let build = format!("{}.{}", reg::get_sz(cv, "CurrentBuild").unwrap_or_default(), reg::get_dword(cv, "UBR").map_or(String::new(), |n| n.to_string()));
        Ok(vec![("services", svc), ("software", soft), ("profile", profile), ("tasks", tasks), ("build", Part::from([("build".into(), ("build".into(), build))]))])
    })?;
    let mut lists = Vec::new();
    for (what, a) in [("/Get-ProvisionedAppxPackages", "DisplayName"), ("/Get-Features", "Feature Name"), ("/Get-Capabilities", "Capability Identity"), ("/Get-Packages", "Package Identity")] {
        lists.push(c.dism_list(&[&image, what], a, if a == "DisplayName" { "PackageName" } else { "State" })?);
    }
    if c.plan { return Ok(s); }
    let set = |v: Vec<(String, String)>| { let mut p = Part::new(); for (k, x) in v { put(&mut p, k, x); } p };
    let packages = set(lists.pop().unwrap());
    let capabilities = set(lists.pop().unwrap().into_iter().filter(|x| x.1 == "Installed").map(|x| (x.0, String::new())).collect());
    let features = set(lists.pop().unwrap());
    let appx = set(lists.pop().unwrap().into_iter().map(|x| (x.1, String::new())).collect());

    let mut paths = Vec::new();
    for d in [r"Windows\SystemApps", "Program Files", "Program Files (x86)", r"Program Files (x86)\Microsoft", r"ProgramData\Microsoft", r"ProgramData\Microsoft\Windows\Start Menu\Programs", r"Users\Public\Desktop"] {
        paths.extend(list(&format!(r"{m}\{d}")).into_iter().map(|n| format!(r"{d}\{n}")));
    }
    paths.extend(list(&format!(r"{m}\Windows\System32")).into_iter().filter(|n| starts(n, "SecurityHealth")).map(|n| format!(r"Windows\System32\{n}")));
    paths.extend([r"Windows\System32\OneDriveSetup.exe", r"Windows\SysWOW64\OneDriveSetup.exe", r"Windows\System32\drivers\wd"].iter().filter(|p| Path::new(&format!(r"{m}\{p}")).exists()).map(|p| p.to_string()));
    let files = set(paths.into_iter().map(|p| (p, String::new())).collect());

    s.extend([("files", files), ("appx", appx), ("features", features), ("capabilities", capabilities), ("packages", packages)]);
    c.mkdir(&format!(r"{}\{name}", o.state))?;
    for (n, p) in &s { c.write(&format!(r"{}\{name}\{n}.txt", o.state), &p.values().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join("\n"), Enc::Utf8Bom)?; }
    say!(c, "  build {}, services {}, tasks {}, packages {}, denied keys {denied}", part(&s, "build")["build"].1, part(&s, "services").len(), part(&s, "tasks").len(), part(&s, "packages").len());
    if ["services", "packages", "features"].iter().any(|n| part(&s, n).is_empty()) { return Err("снимок пустой".into()); }
    Ok(s)
}

fn diff(a: &State, b: &State) -> Vec<String> {
    let mut v = Vec::new();
    for (n, pa) in a {
        let pb = part(b, n);
        for (k, (name, x)) in pb {
            match pa.get(k) { None => v.push(format!("  [{n}] + {name} = {x}")), Some((_, y)) if !same(x, y) => v.push(format!("  [{n}] ~ {name} : {y} -> {x}")), _ => {} }
        }
        v.extend(pa.iter().filter(|x| !pb.contains_key(x.0)).map(|(_, (name, y))| format!("  [{n}] - {name} = {y}")));
    }
    v
}

/// значения «до», которых «после» нет или они другие
fn lost<'a>(before: &'a State, after: &'a State) -> impl Iterator<Item = &'a (String, String)> {
    KEPT.into_iter().flat_map(move |n| {
        let now = part(after, n);
        part(before, n).iter().filter(move |(k, (_, v))| {
            if now.get(*k).is_some_and(|x| same(&x.1, v)) { return false; }
            // службу убрала сама Microsoft (так ушла SgrmBroker): пустой ключ вместо неё не создаём
            n != "services" || now.contains_key(&format!("{}|start", k.split('|').next().unwrap()))
        }).map(|(_, x)| x)
    })
}
/// новое «после», от чего образ избавлен нарочно
fn back<'a>(before: &'a State, after: &'a State, n: &str, bad: fn(&str) -> bool) -> Vec<&'a (String, String)> {
    let was = part(before, n);
    part(after, n).iter().filter(|(k, (name, _))| !was.contains_key(*k) && bad(name)).map(|(_, x)| x).collect()
}

fn restore(c: &Ctx, o: &Opts, before: &State, after: &State) -> Res {
    let m = &o.mount;
    for (f, _) in back(before, after, "files", gone) { c.junk(&format!(r"{m}\{f}"))?; }
    // LockApp отключён именем .off (shell): обновлённые файлы переносятся туда же
    let la = format!(r"{m}\Windows\SystemApps\Microsoft.LockApp_cw5n1h2txyewy");
    let off = format!("{la}.off");
    if c.exists(&off) && c.exists(&la) {
        let n = c.quiet("robocopy.exe", &[&la, &off, "/E", "/COPYALL", "/B", "/R:0", "/W:0", "/NFL", "/NDL", "/NJH", "/NJS"])?;
        if n >= 8 { return Err(format!("robocopy LockApp -> {n}")); }
        c.junk(&la)?;
    }
    for (p, _) in back(before, after, "appx", |_| true) {
        let n = c.quiet("dism.exe", &["/English", &format!("/Image:{m}"), "/Remove-ProvisionedAppxPackage", &format!("/PackageName:{p}")])?;
        say!(c, "  - appx {p}{}", if n == 0 { String::new() } else { format!(": код {n}") });
    }
    c.hives(&hives(m), || {
        for (k, v) in lost(before, after) {
            let (path, name) = k.rsplit_once('|').unwrap();
            let v = match v.split_once(':').unwrap() {
                ("dword", x) => V::Dword(x.parse().map_err(|_| format!("не число: {k} = {v}"))?),
                ("sz", x) => V::Sz(x.into()),
                ("exp", x) => V::Exp(x.into()),
                (kind, _) => { say!(c, "  НЕ ВОЗВРАЩЕНО ({kind}): {k}"); continue; }
            };
            c.set(&format!(r"HKLM\{path}"), name, v);
            say!(c, "  = {k}");
        }
        for (k, v) in back(before, after, "tasks", task_off) {
            let path = &k[TREE.len() + 1..k.len() - "|Id".len()];
            drop_task(c, path, &[v.split_once(':').unwrap().1.to_string()]);
            c.junk(&format!(r"{m}\Windows\System32\Tasks\{path}"))?;
            say!(c, "  - task {path}");
        }
        Ok(())
    })
}

/// что после возврата всё ещё не так
fn wrong(before: &State, end: &State, ubr: u32) -> Vec<String> {
    let mut bad = Vec::new();
    let build = &part(end, "build")["build"].1;
    if *build != format!("19045.{ubr}") { bad.push(format!("сборка {build}")); }
    bad.extend(lost(before, end).chain(back(before, end, "files", gone)).chain(back(before, end, "tasks", task_off)).map(|x| x.0.clone()));
    bad
}

/// подпись файла действительна и поставила её Microsoft
fn by_microsoft(file: &str) -> bool {
    use windows_sys::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_ATTR_TYPE};
    use windows_sys::Win32::Security::WinTrust::*;
    let f = crate::util::wide(file);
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
        let mut g = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let none = -1isize as _;
        let mut ok = WinVerifyTrust(none, &mut g, &mut d as *mut _ as _) == 0;
        if ok {
            let mut b = [0u16; 256];
            let p = WTHelperProvDataFromStateData(d.hWVTStateData);
            let s = if p.is_null() { std::ptr::null_mut() } else { WTHelperGetProvSignerFromChain(p, 0, 0, 0) };
            // организация в сертификате издателя
            if !s.is_null() && (*s).csCertChain > 0 { CertGetNameStringW((*(*s).pasCertChain).pCert, CERT_NAME_ATTR_TYPE, 0, c"2.5.4.10".as_ptr() as _, b.as_mut_ptr(), b.len() as u32); }
            ok = crate::util::unwide(&b) == "Microsoft Corporation";
        }
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(none, &mut g, &mut d as *mut _ as _);
        ok
    }
}

/// kb5066791-x64_3210…: имя без хеша и сам хеш
fn msu_name(base: &str) -> (&str, &str) {
    match base.rsplit_once('_') { Some((n, h)) if h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()) => (n, h), _ => (base, "") }
}
/// сначала стек обслуживания (SSU), потом сама Windows, потом .NET
fn order(cab: &str) -> u8 { if starts(cab, "SSU-") { 0 } else if cab.to_lowercase().contains("ndp") { 2 } else { 1 } }

/// распаковать .msu и собрать .cab по порядку установки
fn packages(c: &Ctx, o: &Opts) -> Res<Vec<String>> {
    say!(c, "{} == packages", time());
    let mut cabs = Vec::new();
    for msu in files(&o.updates, |n| ends(n, ".msu")) {
        let p = format!(r"{}\{msu}", o.updates);
        if !by_microsoft(&p) { return Err(format!("подпись {msu}: не действительна или не Microsoft")); }
        let (name, hash) = msu_name(&msu[..msu.len() - 4]);
        if !crate::file_hash(&p, false)?.eq_ignore_ascii_case(hash) { return Err(format!("хеш {msu} не совпал")); }
        let x = format!(r"{}\x\{name}", o.updates);
        c.mkdir(&x)?;
        let n = c.quiet("expand.exe", &["-F:*", &p, &x])?;
        if n != 0 { return Err(format!("expand -> {n}")); }
        cabs.extend(files(&x, |n| ends(n, ".cab") && !n.eq_ignore_ascii_case("WSUSSCAN.cab")).into_iter().map(|n| format!(r"{x}\{n}")));
    }
    cabs.sort_by_key(|p| order(name(p)));
    if cabs.is_empty() { return Err(format!("в {} нет обновлений", o.updates)); }
    for p in &cabs { say!(c, "  {}", name(p)); }
    Ok(cabs)
}

pub fn run(c: &Ctx, o: &Opts) -> Res {
    let m = &o.mount;
    let image = format!("/Image:{m}");
    c.mkdir(&o.state)?;
    reg::privileges(c.plan)?;
    let log = format!(r"/LogPath:{}\dism.log", o.state);
    // 3010: готово, но нужна перезагрузка — для образа это успех
    let dism = |args: &[&str]| -> Res { match c.exec(None, "dism.exe", &[&["/English", &log], args].concat(), Show::Lines)?.0 { 0 | 3010 => Ok(()), n => Err(format!("dism {} -> {n}", args.join(" "))) } };
    let cabs = packages(c, o)?;

    if !list(m).is_empty() { return Err(format!("{m} не пуста")); }
    c.mkdir(m)?;
    say!(c, "{} == mount", time());
    dism(&["/Mount-Image", &format!("/ImageFile:{}", o.wim), "/Index:1", &format!("/MountDir:{m}")])?;
    let done = (|| -> Res {
        let before = snapshot(c, o, "before")?;
        for p in &cabs { say!(c, "{} == add {}", time(), name(p)); dism(&[&image, "/Add-Package", &format!("/PackagePath:{p}")])?; }
        say!(c, "{} == component cleanup", time());
        // отложенные операции (0x800f0806) остались в образе от install: старые версии уберёт сама Windows после установки
        if c.plan { println!("  второй запуск без /ResetBase — только если первый не удался"); }
        if dism(&[&image, "/Cleanup-Image", "/StartComponentCleanup", "/ResetBase"]).is_err() && dism(&[&image, "/Cleanup-Image", "/StartComponentCleanup"]).is_err() { say!(c, "  cleanup skipped (pending operations)"); }
        let after = snapshot(c, o, "after")?;
        if c.plan { println!("  по разнице снимков: убрать вернувшиеся файлы, программы и задачи, вернуть значения реестра"); }
        else {
            say!(c, "{} == diff: what the updates changed", time());
            for l in diff(&before, &after) { c.say(&l); }
            say!(c, "{} == restore", time());
            restore(c, o, &before, &after)?;
        }
        let end = snapshot(c, o, "final")?;
        if c.plan { println!("  проверка: сборка 19045.{}, прежние значения на месте, лишнего нет", o.ubr); return Ok(()); }
        say!(c, "{} == diff: final against before", time());
        for l in diff(&before, &end) { c.say(&l); }
        let mut bad = wrong(&before, &end, o.ubr);
        bad.extend(START_FILES.iter().filter(|f| !c.exists(&format!(r"{m}\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\{f}"))).map(|f| format!(r"StartMenuExperienceHost\{f}")));
        if !bad.is_empty() { return Err(format!("после обновления не так: {}", bad.join("; "))); }
        say!(c, "  pending.xml: {}", c.exists(&format!(r"{m}\Windows\WinSxS\pending.xml")));
        Ok(())
    })();
    say!(c, "{} == unmount, commit={}", time(), done.is_ok());
    let off = dism(&["/Unmount-Image", &format!("/MountDir:{m}"), if done.is_ok() { "/Commit" } else { "/Discard" }]);
    done.and(off)?;

    // экспорт выбрасывает из .wim старые файлы, на которые образ больше не ссылается
    say!(c, "{} == export", time());
    let new = format!("{}.new", o.wim);
    c.remove(&new)?;
    dism(&["/Export-Image", &format!("/SourceImageFile:{}", o.wim), "/SourceIndex:1", &format!("/DestinationImageFile:{new}"), "/Compress:max"])?;
    if c.plan { println!("  rename {new} -> {} (с заменой)", o.wim); return Ok(()); }
    std::fs::rename(&new, &o.wim).map_err(|e| format!("{new} не встал на место {}: {e}", o.wim))?;
    say!(c, "{} == done, wim {}", time(), size(&o.wim)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(parts: &[(&'static str, &[(&str, &str)])]) -> State {
        ["services", "software", "profile", "tasks", "build", "files", "appx"].into_iter().map(|n| {
            let mut p = Part::new();
            for (k, v) in parts.iter().filter(|x| x.0 == n).flat_map(|x| x.1) { put(&mut p, k.to_string(), v.to_string()); }
            (n, p)
        }).collect()
    }

    #[test]
    fn restores_only_ours() {
        let t = |x: &str| format!(r"{TREE}\Microsoft\Windows\{x}|Id");
        let (upd, clip) = (t(r"UpdateOrchestrator\Schedule Scan"), t(r"Clip\ClipESU"));
        let before = state(&[("services", &[(r"S\a|Start", "dword:4"), (r"S\Sgrm|Start", "dword:4"), (r"S\Sgrm|DelayedAutoStart", "dword:1"), (r"S\b|Start", "dword:3")]), ("software", &[(r"P|x", "sz:Off")]), ("build", &[("build", "19045.3803")])]);
        let after = state(&[("services", &[(r"S\A|Start", "dword:2"), (r"S\b|Start", "dword:3")]), ("software", &[(r"P|x", "sz:off"), (r"P|y", "sz:new")]), ("tasks", &[(&upd, "sz:{1}"), (&clip, "sz:{2}")]),
            ("files", &[(r"Program Files (x86)\Microsoft\Edge", ""), (r"Windows\SystemApps\New_1", "")]), ("build", &[("build", "19045.6456")])]);
        assert_eq!(lost(&before, &after).map(|x| x.0.as_str()).collect::<Vec<_>>(), [r"S\a|Start"]);
        assert_eq!(back(&before, &after, "tasks", task_off), [&(upd.clone(), "sz:{1}".to_string())]);
        assert_eq!(wrong(&before, &after, 6456), [r"S\a|Start".to_string(), r"Program Files (x86)\Microsoft\Edge".into(), upd]);
        assert_eq!(wrong(&before, &before, 6456), ["сборка 19045.3803"]);
        assert!(diff(&before, &after).contains(&r"  [services] ~ S\A|Start : dword:4 -> dword:2".to_string()));
    }

    #[test]
    fn cab_order() {
        let mut v = ["Windows10.0-KB5066135-x64-NDP48.cab", "Windows10.0-KB5066791-x64.cab", "SSU-19041.6449-x64.cab"];
        v.sort_by_key(|n| order(n));
        assert_eq!(v, ["SSU-19041.6449-x64.cab", "Windows10.0-KB5066791-x64.cab", "Windows10.0-KB5066135-x64-NDP48.cab"]);
        assert_eq!(msu_name("windows10.0-kb1-x64_3210d264091be5effb3253d05397c4daefba44c8"), ("windows10.0-kb1-x64", "3210d264091be5effb3253d05397c4daefba44c8"));
        assert_eq!(msu_name("windows10_x64"), ("windows10_x64", ""));
    }
}
