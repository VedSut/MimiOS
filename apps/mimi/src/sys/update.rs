//! Mimi Update: новые версии Mimi.exe из выпусков GitHub (репозиторий — настройка UpdateRepo).

use crate::util::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// репозиторий по умолчанию (owner/repo); пусто — пока не задан в настройках
const DEFAULT_REPO: &str = "VedSut/MimiOS";

pub fn repo() -> String { setting("UpdateRepo").filter(|s| s.contains('/')).unwrap_or_else(|| DEFAULT_REPO.to_string()) }

#[derive(Clone, Debug)]
pub struct Release { pub version: String, pub url: String, pub notes: String }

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
    let r = repo();
    if r.is_empty() { return Err("Источник обновлений не задан".into()); }
    let json = crate::sys::http::get_text(&format!("https://api.github.com/repos/{r}/releases/latest"), Some("application/vnd.github+json"))?;
    let tag = crate::sys::http::json_strings(&json, "tag_name").into_iter().next().ok_or("В репозитории нет выпусков")?;
    if !newer(&tag, VERSION) { return Ok(None); }
    let url = crate::sys::http::json_strings(&json, "browser_download_url").into_iter()
        .find(|u| u.rsplit('/').next().map(|n| n.eq_ignore_ascii_case("Mimi.exe")).unwrap_or(false))
        .ok_or("В выпуске нет Mimi.exe")?;
    let notes = crate::sys::http::json_strings(&json, "body").into_iter().next().unwrap_or_default();
    Ok(Some(Release { version: tag.trim_start_matches(['v', 'V']).to_string(), url, notes }))
}

/// скачать и поставить (UAC), затем перезапустить оболочку
pub fn install(rel: &Release) -> Result<(), String> {
    let tmp = std::env::temp_dir().join("Mimi_update.exe");
    let stop = std::sync::atomic::AtomicBool::new(false);
    crate::sys::http::download(&rel.url, &tmp, |_, _| {}, &stop)?;
    // скачанный файл должен быть программой Windows
    let head = std::fs::read(&tmp).map(|b| b.get(..2) == Some(b"MZ")).unwrap_or(false);
    if !head { return Err("Скачался не тот файл".into()); }
    match run_elevated_wait(&mimi_exe().to_string_lossy(), &format!("--admin update \"{}\"", tmp.to_string_lossy())) {
        Some(0) => {}
        None => return Err("Нужно разрешение администратора".into()),
        Some(c) => return Err(format!("Не получилось заменить файл (код {c})")),
    }
    let _ = std::fs::remove_file(&tmp);
    crate::settings::restart_shell();
    Ok(())
}

/// с правами администратора: заменить Mimi.exe (работающий файл можно переименовать, но не перезаписать)
pub fn admin_replace(new: &str) -> i32 {
    let cur = windir().join(r"MimiOS\Mimi.exe");
    let old = windir().join(r"MimiOS\Mimi.old.exe");
    let _ = std::fs::remove_file(&old);
    if cur.exists() && std::fs::rename(&cur, &old).is_err() { return 1; }
    if std::fs::copy(new, &cur).is_err() { let _ = std::fs::rename(&old, &cur); return 1; }
    0
}

/// оболочка: убрать прежнюю версию и раз в день проверить выпуски (в фоне)
pub fn background_check() {
    let _ = std::fs::remove_file(windir().join(r"MimiOS\Mimi.old.exe"));
    if repo().is_empty() || !flag("AutoUpdateCheck", true) { return; }
    let today = { let t = local_time(); format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay) };
    if setting("UpdateCheckedOn").as_deref() == Some(today.as_str()) { return; }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(90));
        if let Ok(r) = check() {
            set_setting("UpdateCheckedOn", &today);
            if let Some(rel) = r {
                notify(&format!("Вышла MimiOS {}", rel.version), "Обновление ставится за минуту: Mimi Settings → Система.", "settings:system", None);
            }
        }
    });
}
