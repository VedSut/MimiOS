//! Какие программы каталога устарели: что стоит, что последнее у разработчика и как это сравнить.
//! Ответы разработчиков лежат в настройках, поэтому магазин и проверка в фоне видят одно и то же, а сайты спрашиваются редко.

use super::catalog::{Entry, Fresh, Kind, Source, CATALOG};
use super::{hit, resolve};
use crate::settings::Installed;
use crate::util::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

/// Числа до «+» и номер сборки после. Непонятное — None: лучше промолчать, чем зря звать обновиться
fn parse(v: &str) -> Option<(Vec<u64>, Vec<u64>)> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    // Git: 2.48.1.windows.1 — это сама 2.48.1, а 2.48.1.windows.2 в списке программ зовётся 2.48.1.2
    let v = v.strip_suffix(".windows.1").unwrap_or(v).replace(".windows.", ".");
    let nums = |s: &str| {
        let mut n = s.split('.').map(|p| if p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None }).collect::<Option<Vec<u64>>>()?;
        while n.last() == Some(&0) { n.pop(); }
        Some(n)
    };
    match v.split_once('+') { Some((a, b)) => Some((nums(a)?, nums(b)?)), None => Some((nums(&v)?, Vec::new())) }
}

/// a точно новее b
fn newer(a: &str, b: &str) -> bool {
    let (Some(x), Some(y)) = (parse(a), parse(b)) else { return false };
    if x.0 != y.0 { return x.0 > y.0; }
    // номер сборки сравним, только если его назвали оба
    !x.1.is_empty() && !y.1.is_empty() && x.1 > y.1
}

/// Ветки, которые живут рядом: Python 3.14 не заменяет 3.12. Сколько первых чисел должно совпасть.
/// Их номер берём из имени: в DisplayVersion у Python стоит 3.14.1150.0, а у .NET и вовсе другое
fn line(e: &Entry) -> usize { match e.name { "Python" | ".NET SDK" => 2, "Java" => 1, _ => 0 } }

fn same_line(e: &Entry, a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (parse(a), parse(b)) else { return false };
    (0..line(e)).all(|i| a.0.get(i).unwrap_or(&0) == b.0.get(i).unwrap_or(&0))
}

/// Python пишет себя в личный список программ, даже когда поставлен для всех: такую копию выдаёт папка
fn python_for_all(e: &Entry, name: &str) -> bool {
    if e.name != "Python" { return false; }
    let Some((v, _)) = name.split(' ').find_map(|w| if w.contains('.') { parse(w) } else { None }) else { return false };
    file_exists(&expand_env(&format!(r"%ProgramFiles%\Python{}{}\python.exe", v[0], v.get(1).unwrap_or(&0))))
}

/// Номера установленных копий, которые наш установщик заменит. Поставленная только для себя, 32-битная
/// или из пакета другого вида осталась бы рядом с новой
fn versions(e: &Entry, inst: &[Installed]) -> Vec<String> {
    let mine: Vec<&Installed> = inst.iter().filter(|i| {
        let u = i.uninstall.to_lowercase();
        hit(e, &i.name) && (!u.contains(r"\appdata\") || python_for_all(e, &i.name)) && !u.contains("(x86)") && u.contains("msiexec") == matches!(e.kind, Kind::Msi)
    }).collect();
    // «Git» и «Git LFS»: точное имя важнее
    let exact = |i: &Installed| e.detect.iter().any(|d| d.eq_ignore_ascii_case(&i.name));
    let only = mine.iter().any(|i| exact(i));
    mine.into_iter().filter(|i| !only || exact(i)).filter_map(|i| {
        let v = if line(e) > 0 { i.name.split(' ').find(|w| w.contains('.') && parse(w).is_some())? } else { i.version.trim() };
        parse(v).map(|_| v.to_string())
    }).collect()
}

/// (стоит, вышла), если вышла новее
fn compare(e: &Entry, inst: &[Installed], latest: &str) -> Option<(String, String)> {
    let have = versions(e, inst).into_iter().filter(|v| same_line(e, v, latest)).reduce(|a, b| if newer(&b, &a) { b } else { a })?;
    newer(latest, &have).then(|| (have, latest.to_string()))
}

/// то, что в имени файла стоит на месте звёздочки
fn star<'a>(name: &'a str, pat: &str) -> Option<&'a str> { let (a, b) = pat.split_once('*')?; name.strip_prefix(a)?.strip_suffix(b) }

fn between<'a>(t: &'a str, from: &str, to: &str) -> Option<&'a str> { t.split_once(from)?.1.split(to).next() }

/// последняя версия у разработчика
pub fn latest(e: &Entry) -> Result<String, String> {
    use crate::sys::http::{get_text, json_strings};
    let v = match (&e.fresh, &e.source) {
        (Fresh::File(_), src) => {
            let pat = match src { Source::GitHub(_, p) | Source::Listing(_, p) | Source::Page(_, p) => p, _ => "node-*-x64.msi" };
            star(&resolve(src)?.1, pat).map(str::to_string)
        }
        (Fresh::Tag(_), Source::GitHub(repo, _)) => json_strings(&get_text(&format!("https://api.github.com/repos/{repo}/releases/latest"), Some("application/vnd.github+json"))?, "tag_name").into_iter().next(),
        (Fresh::Text(_, url, from, to), _) => between(&get_text(url, None)?, from, to).map(str::to_string),
        _ => None,
    };
    v.map(|v| v.trim().trim_start_matches(['v', 'V']).to_string()).filter(|v| parse(v).is_some()).ok_or("Не нашла номер последней версии".into())
}

// ------------------------------------------------------------------ память

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// последняя известная версия и когда о ней спрашивали
fn known(e: &Entry) -> Option<(String, u64)> { let s = setting(&format!("StoreVer_{}", e.name))?; let (v, t) = s.split_once('|')?; Some((v.into(), t.parse().ok()?)) }

/// (стоит, вышла), если программа устарела
pub fn outdated(e: &Entry, inst: &[Installed]) -> Option<(String, String)> {
    let r = compare(e, inst, &known(e)?.0)?;
    (setting(&format!("StoreSame_{}", e.name)).as_deref() != Some(r.1.as_str())).then_some(r)
}

/// после обновления: программа и правда новая. Если нет, об этой версии больше не напоминать
pub fn settled(e: &Entry, inst: &[Installed]) -> bool {
    let Some((_, new)) = outdated(e, inst) else { return true };
    set_setting(&format!("StoreSame_{}", e.name), &new);
    false
}

/// Спросить разработчиков о том, что установлено; ответы моложе age секунд годятся и так.
/// Все сразу: один молчащий сайт не держит остальных. Возвращает, сколько программ проверено и о ком узнать не вышло
pub fn refresh(age: u64, inst: &[Installed]) -> (usize, Vec<&'static str>) {
    let list: Vec<&Entry> = CATALOG.iter().filter(|e| !versions(e, inst).is_empty() && !matches!(e.fresh, Fresh::Own | Fresh::Unknown)).collect();
    let lost = Mutex::new(Vec::new());
    std::thread::scope(|s| for &e in &list {
        if known(e).is_some_and(|k| now().abs_diff(k.1) < age) { continue; }
        let lost = &lost;
        s.spawn(move || match latest(e) {
            Ok(v) => set_setting(&format!("StoreVer_{}", e.name), &format!("{v}|{}", now())),
            Err(er) => { log(&format!("store: {}: {er}", e.name)); lost.lock().unwrap_or_else(|e| e.into_inner()).push(e.name); }
        });
    });
    (list.len(), lost.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// Устаревшие, о которых человек ещё не знает; после вызова знает обо всех
pub fn unseen(inst: &[Installed]) -> Vec<&'static str> {
    let old: Vec<(&str, String)> = CATALOG.iter().filter_map(|e| outdated(e, inst).map(|o| (e.name, format!("{} {}", e.name, o.1)))).collect();
    let said = setting("StoreNoted").unwrap_or_default();
    let new = old.iter().any(|o| !said.split(", ").any(|s| s == o.1));
    set_setting("StoreNoted", &old.iter().map(|o| o.1.as_str()).collect::<Vec<_>>().join(", "));
    if new { old.into_iter().map(|o| o.0).collect() } else { Vec::new() }
}

// ------------------------------------------------------------------ в фоне

fn today() -> String { let t = local_time(); format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay) }

/// Раз в минуту из оболочки: через пять минут после входа и дальше каждый час, пока проверка за сегодня не удалась.
/// Отдельным процессом: чужие страницы в оболочке не разбираем
pub fn tick(game: bool) {
    static MIN: AtomicU32 = AtomicU32::new(0);
    if game || MIN.fetch_add(1, Ordering::Relaxed) % 60 != 5 { return; }
    if flag("AppsCheck", true) && setting("StoreCheckedOn").as_deref() != Some(today().as_str()) { spawn_mimi(&["--store-check"]); }
}

/// `--store-check`
pub fn check() -> i32 {
    let inst = crate::settings::installed();
    let (n, lost) = refresh(3600, &inst);
    if n > 0 && lost.len() == n { return 1; }
    set_setting("StoreCheckedOn", &today());
    let v = unseen(&inst);
    match v[..] {
        [] => {}
        [one] => notify(&format!("Вышла новая версия {one}"), "Обновить можно в Mimi Store.", "store:updates", None),
        _ => notify(&format!("Можно обновить {}", plural(v.len(), "программу", "программы", "программ")), &format!("{}. Всё в Mimi Store.", v.join(", ")), "store:updates", None),
    }
    0
}

// ------------------------------------------------------------------ запущена ли

/// Что закрыть перед обновлением. Проверяем всех: тихие установщики открытую программу либо закрывают без спроса, либо бросают дело на полпути
pub fn busy(e: &Entry) -> Option<String> {
    let (Fresh::File(d) | Fresh::Tag(d) | Fresh::Text(d, ..)) = e.fresh else { return None };
    let mut dirs = vec![expand_env(d).to_lowercase()];
    // поставлена не в обычную папку
    if let Some(p) = super::detect(e, &crate::settings::installed()).as_deref().and_then(|x| std::path::Path::new(x).parent()) { dirs.push(format!(r"{}\", p.display()).to_lowercase()); }
    let file = crate::shell::focus::list()?.into_iter().find(|p| crate::sys::procs::exe_path(p.0).is_some_and(|x| { let x = x.to_lowercase(); dirs.iter().any(|d| x.starts_with(d)) }))?.2;
    // у программ без окна человеку поможет имя процесса
    Some(format!("Закройте {}, чтобы обновить", if e.run.is_empty() { e.name } else { &file }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: &str) -> &'static Entry { CATALOG.iter().find(|e| e.name == n).unwrap() }
    fn app(name: &str, version: &str, uninstall: &str) -> Installed { Installed { name: name.into(), publisher: String::new(), version: version.into(), size_kb: 0, date: String::new(), icon: String::new(), uninstall: uninstall.into() } }

    #[test]
    fn versions_compare() {
        for (a, b) in [("1.10", "1.9"), ("v2.0", "1.99.9"), ("1.10.1", "1.10"), ("2.48.1.windows.2", "2.48.1"), ("25.0.5.1+2", "25.0.5+9"), ("25.0.5+10", "25.0.5+9"), ("8.9.9.1", "8.9.9")] {
            assert!(newer(a, b), "{a} > {b}");
            assert!(!newer(b, a), "{b} < {a}");
        }
        for (a, b) in [("24.09", "24.9"), ("v1.2", "1.2.0.0"), ("2.48.1.windows.1", "2.48.1"), ("2.48.1.windows.2", "2.48.1.2"), ("25.0.5+9", "25.0.5"), ("9.2.0", "9.2.0.106")] { assert!(!newer(a, b), "{a} = {b}"); }
        // сомнение — не новее
        for v in ["", "3.0-rc1", "5.3.2_lt12", "latest", "1..2", "99999999999999999999.1", "<html>"] { assert!(!newer(v, "0.1") && !newer("9.9", v), "{v}"); }
    }

    #[test]
    fn finds_old() {
        let old = |n: &str, i: &[Installed], l: &str| compare(entry(n), i, l).map(|o| o.0);
        let npp = r"C:\Program Files\Notepad++\uninstall.exe";
        assert_eq!(old("Notepad++", &[app("Notepad++ (64-bit x64)", "8.9.8", npp)], "8.9.9.1").as_deref(), Some("8.9.8"));
        assert_eq!(old("Notepad++", &[app("Notepad++ (64-bit x64)", "8.9.9.1", npp)], "8.9.9.1"), None);
        assert_eq!(old("Notepad++", &[app("Notepad++ (32-bit x86)", "8.9.8", r"C:\Program Files (x86)\Notepad++\uninstall.exe")], "8.9.9.1"), None);
        // Git LFS — не Git
        let git = [app("Git", "2.56.1", "\"C:\\Program Files\\Git\\unins000.exe\""), app("Git LFS version 3.7.1", "3.7.1", "\"C:\\Program Files\\Git LFS\\unins000.exe\"")];
        assert_eq!(old("Git", &git, "2.56.1.2").as_deref(), Some("2.56.1"));
        let me = CATALOG.iter().find(|e| e.name == "Git").unwrap();
        assert!(hit(me, "Git") && hit(me, "Git version 2.52.0") && !hit(me, "Git LFS version 3.7.1") && !hit(me, "Git Extensions 4.0"));
        // ветки Python живут рядом, личная копия — не наша
        let py = |n: &str, u: &str| app(&format!("Python {n} (64-bit)"), "3.14.1150.0", u);
        let all = r"C:\ProgramData\Package Cache\{1}\python-amd64.exe /uninstall";
        assert_eq!(old("Python", &[py("3.12.9", all), py("3.14.1", all)], "3.14.2").as_deref(), Some("3.14.1"));
        assert_eq!(old("Python", &[py("3.12.9", all)], "3.14.2"), None);
        assert_eq!(old("Python", &[py("3.98.1", r"C:\Users\a\AppData\Local\Package Cache\{1}\python-amd64.exe /uninstall")], "3.98.2"), None);
        assert_eq!(old("Java", &[app("Eclipse Temurin JDK with Hotspot 25.0.4+7 (x64)", "25.0.4.7", "MsiExec.exe /I{1}")], "25.0.5.1+2").as_deref(), Some("25.0.4+7"));
        assert_eq!(old(".NET SDK", &[app("Microsoft .NET SDK 10.0.105 (x64)", "10.1.5", all)], "10.0.405").as_deref(), Some("10.0.105"));
        // без номера в списке сравнивать нечего
        assert_eq!(old("VLC", &[app("VLC media player", "", r"C:\Program Files\VideoLAN\VLC\uninstall.exe")], "3.0.24"), None);
    }

    #[test]
    fn reads_answers() {
        assert_eq!(star("npp.8.9.9.1.Installer.x64.exe", "npp.*.Installer.x64.exe"), Some("8.9.9.1"));
        assert_eq!(star("go1.27.5.windows-amd64.msi", "go*.windows-amd64.msi"), Some("1.27.5"));
        assert_eq!(star("чужое.exe", "npp.*.exe"), None);
        let cut = |n: &str, t: &str| match entry(n).fresh { Fresh::Text(_, _, a, b) => between(t, a, b).map(str::to_string), _ => None };
        assert_eq!(cut(".NET SDK", "10.0.405\n").as_deref(), Some("10.0.405"));
        assert_eq!(cut("DBeaver", "<version>\n\t<name>DBeaver CE</name>\n\t<number>26.3.1</number>").as_deref(), Some("26.3.1"));
        assert_eq!(cut("Java", "\"link\": \"https://x/jdk-25.0.5.1%2B2/a.msi\"\n        \"release_name\": \"jdk-25.0.5.1+2\",").as_deref(), Some("25.0.5.1+2"));
        assert_eq!(cut("Java", "{}"), None);
    }

    /// последняя версия каждого источника и что из этого устарело здесь: cargo test latest_versions -- --ignored --nocapture
    #[test]
    #[ignore]
    fn latest_versions() {
        let (inst, mut bad) = (crate::settings::installed(), Vec::new());
        for e in CATALOG {
            if matches!(e.fresh, Fresh::Own | Fresh::Unknown) { println!("{}: {}", e.name, if matches!(e.fresh, Fresh::Own) { "обновляется сама" } else { "узнать негде" }); continue; }
            let l = latest(e);
            println!("{}: {l:?}, стоит {:?}, устарела {:?}", e.name, versions(e, &inst), l.as_ref().ok().and_then(|l| compare(e, &inst, l)));
            if l.is_err() { bad.push(e.name); }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
