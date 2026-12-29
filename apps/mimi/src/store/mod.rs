//! Mimi Store: программы в один щелчок. Каталог встроен; установщики качаются с сайтов
//! разработчиков (прямые ссылки, последние релизы GitHub или страница со списком файлов).

mod catalog;
mod fresh;
pub use fresh::{check, tick};

use crate::art;
use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use catalog::{Cat, Entry, Fresh, Kind, Source, CATALOG};
use std::sync::atomic::{AtomicBool, Ordering};
use crate::sys::update as up;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, PartialEq, Debug)]
enum Job { Idle, Resolving, Downloading(u64, Option<u64>), Waiting, /** снимок системы перед установкой */ Saving, Installing, Done, Failed(String) }

impl Job { fn active(&self) -> bool { !matches!(self, Job::Idle | Job::Done | Job::Failed(_)) } }

/// по программам каталога: путь к exe установленной (может быть пустым) и «стоит, вышла» у устаревшей
type Seen = (Vec<Option<String>>, Vec<Option<(String, String)>>);

struct Shared {
    jobs: Vec<Job>, cancel: Vec<Arc<AtomicBool>>,
    /// спрашиваю разработчиков; у кого узнать не вышло
    asking: bool, lost: Vec<&'static str>,
    /// свежий взгляд на установленное из рабочего потока; looking — он ещё смотрит
    seen: Option<Seen>, looking: bool,
}

pub struct Store {
    hwnd: HWND,
    cat: Option<Cat>,
    q: TextEdit,
    sc: Scroll,
    icons: Vec<Option<Img>>,
    /// что из каталога уже стоит: путь к exe для «Открыть» (может быть пустым)
    have: Vec<Option<String>>,
    /// что из этого устарело: «стоит, вышла»
    old: Vec<Option<(String, String)>>,
    sh: Arc<Mutex<Shared>>,
    shown_at: f64,
    theme_msg: u32,
    /// открыта страница обновлений; page_msg — просьба открыть её из другого процесса
    updates: bool,
    page_msg: u32,
    /// ответ на «есть ли новее»: None — ещё спрашиваю
    news: Arc<Mutex<Option<Result<Option<up::Release>, String>>>>,
    asked: bool,
    /// версия, к которой можно вернуться, и чем кончилось возвращение (None внутри — ещё идёт)
    prev: Option<String>,
    back: Arc<Mutex<Option<Option<Result<String, String>>>>>,
}

const SIDE: f32 = 232.0;

/// имя начинается с искомого и дальше не продолжается буквой («Git», но не «GitHub Desktop»)
fn hit(e: &Entry, name: &str) -> bool {
    let n = name.to_lowercase();
    e.detect.iter().any(|d| {
        let Some(rest) = n.strip_prefix(&d.to_lowercase()) else { return false };
        // «Git LFS», «Git Extensions» — другие программы, сам он зовётся «Git» или «Git version 2…»
        !rest.starts_with(|c: char| c.is_alphanumeric()) && (e.name != "Git" || rest.is_empty() || rest.starts_with(" version"))
    })
}

/// установлена ли программа: (найдена, exe для значка и запуска)
fn detect(e: &Entry, inst: &[crate::settings::Installed]) -> Option<String> {
    for i in inst {
        if hit(e, &i.name) {
            let exe = if i.icon.to_lowercase().ends_with(".exe") && file_exists(&i.icon) { i.icon.clone() } else { e.exe.iter().map(|p| expand_env(p)).find(|p| file_exists(p)).unwrap_or_default() };
            return Some(exe);
        }
    }
    // запасной путь: известный exe
    for p in e.exe {
        let p = expand_env(p);
        if file_exists(&p) { return Some(p); }
    }
    None
}

fn scan() -> Seen {
    let inst = crate::settings::installed();
    CATALOG.iter().map(|e| (detect(e, &inst), fresh::outdated(e, &inst))).unzip()
}

fn blank((have, old): Seen) -> Store {
    let n = CATALOG.len();
    Store {
        hwnd: std::ptr::null_mut(), cat: None, q: TextEdit::default(), sc: Scroll::default(), icons: (0..n).map(|_| None).collect(), have, old,
        sh: Arc::new(Mutex::new(Shared { jobs: vec![Job::Idle; n], cancel: (0..n).map(|_| Arc::new(AtomicBool::new(false))).collect(), asking: false, lost: Vec::new(), seen: None, looking: false })),
        shown_at: 0.0, theme_msg: 0, updates: false, page_msg: 0, news: Arc::new(Mutex::new(None)), asked: false, prev: None, back: Default::default(),
    }
}

pub fn run(args: &[String]) {
    host::init_process();
    let updates = args.first().map(|a| a == "updates").unwrap_or(false);
    let page_msg = unsafe { RegisterWindowMessageW(wide("MimiOS.StoreUpdates").as_ptr()) };
    unsafe {
        let h = FindWindowW(wide("MimiStore").as_ptr(), std::ptr::null());
        if !h.is_null() {
            if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
            SetForegroundWindow(h);
            if updates { PostMessageW(h, page_msg, 0, 0); }
            return;
        }
    }
    let s = Store { theme_msg: theme_msg(), updates, page_msg, prev: up::previous(), ..blank(scan()) };
    let h = host::create(Spec::app("MimiStore", "Mimi Store", 1060.0, 720.0), Box::new(s));
    host::with_view(h, |v| {
        let s = unsafe { &mut *(v as *mut dyn View as *mut Store) };
        s.hwnd = h;
        s.shown_at = host::now();
    });
    host::set_timer(h, 1, 3000);
    host::run();
}

// ------------------------------------------------------------------ загрузка и установка

/// имя файла по «маске» с одной звёздочкой: vlc-*-win64.exe
fn glob(name: &str, pat: &str) -> bool {
    match pat.split_once('*') {
        Some((a, b)) => name.len() >= a.len() + b.len() && name.starts_with(a) && name.ends_with(b),
        None => name == pat,
    }
}

/// адрес установщика и имя файла
fn resolve(src: &Source) -> Result<(String, String), String> {
    match src {
        Source::Direct(url, file) => Ok((url.to_string(), file.to_string())),
        Source::GitHub(repo, pat) => {
            let json = crate::sys::http::get_text(&format!("https://api.github.com/repos/{repo}/releases/latest"), Some("application/vnd.github+json"))?;
            let url = asset(&json, pat).ok_or("В последнем выпуске нет установщика")?;
            let file = url.rsplit('/').next().unwrap_or("setup.exe").to_string();
            Ok((url, file))
        }
        Source::Page(page, pat) => {
            let html = crate::sys::http::get_text(page, None)?;
            let url = page_link(&html, page, pat).ok_or("На странице нет установщика")?;
            let file = url.rsplit('/').next().unwrap_or("setup.exe").to_string();
            Ok((url, file))
        }
        Source::Node => {
            let v = node_lts(&crate::sys::http::get_text("https://nodejs.org/dist/index.json", None)?).ok_or("Не нашла свежую версию Node.js")?;
            let file = format!("node-{v}-x64.msi");
            Ok((format!("https://nodejs.org/dist/{v}/{file}"), file))
        }
        Source::Listing(page, pat) => {
            let html = crate::sys::http::get_text(page, None)?;
            let mut best: Option<String> = None;
            for part in html.split("href=\"").skip(1) {
                let href = part.split('"').next().unwrap_or("");
                let name = href.rsplit('/').next().unwrap_or(href);
                if glob(name, pat) { best = Some(name.to_string()); }
            }
            let name = best.ok_or("На странице нет установщика")?;
            Ok((format!("{}{}", page.trim_end_matches('/').to_string() + "/", name), name))
        }
    }
}

/// Файл выпуска по маске. Подходят несколько — нужен с самым коротким именем: у qBittorrent рядом лежит особая сборка «_lt12»
fn asset(json: &str, pat: &str) -> Option<String> {
    crate::sys::http::json_strings(json, "browser_download_url").into_iter().filter(|u| glob(u.rsplit('/').next().unwrap_or(""), pat)).min_by_key(|u| u.len())
}

/// первая подходящая ссылка страницы, уже полным адресом
fn page_link(html: &str, page: &str, pat: &str) -> Option<String> {
    let href = html.split("href=\"").skip(1).filter_map(|p| p.split('"').next()).find(|h| glob(h.rsplit('/').next().unwrap_or(h), pat))?;
    if href.starts_with("https://") { return Some(href.to_string()); }
    let host = page.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    href.starts_with('/').then(|| format!("{host}{href}"))
}

/// список идёт от новых к старым; у версий с долгой поддержкой в поле lts стоит имя
fn node_lts(json: &str) -> Option<String> {
    let e = json.split("{\"version\":\"").skip(1).find(|e| e.contains("\"lts\":\"") && e.contains("win-x64-msi"))?;
    e.split('"').next().filter(|v| v.starts_with('v')).map(str::to_string)
}

/// тихие установки идут по одной: Windows Installer вторую сразу отклоняет
static TURN: Mutex<()> = Mutex::new(());

/// скачать и поставить (или обновить); progress получает этапы для карточки. saved — снимок системы уже есть или не нужен
fn install_entry(e: &Entry, progress: &dyn Fn(Job), cancel: &AtomicBool, saved: bool) -> Result<(), String> {
    progress(Job::Resolving);
    let (url, file) = resolve(&e.source)?;
    // установщик с высшими правами не должен лежать там, где его подменит обычная программа. Не в папке MimiOS: ей Guard верит
    let high = is_admin() && matches!(e.kind, Kind::Msi | Kind::Exe(_, true));
    let dir = if high { windir() } else { std::env::temp_dir() }.join("MimiStore");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(&file);
    let mut last = 0.0f64;
    let started = std::time::Instant::now();
    crate::sys::http::download(&url, &path, |got, total| {
        let t = started.elapsed().as_secs_f64();
        if t - last > 0.15 { last = t; progress(Job::Downloading(got, total)); }
    }, cancel)?;
    let _turn = if matches!(e.kind, Kind::Exe("", _)) { None } else {
        progress(Job::Waiting);
        Some(TURN.lock().unwrap_or_else(|e| e.into_inner()))
    };
    if cancel.load(Ordering::Relaxed) { let _ = std::fs::remove_file(&path); return Err("Отменено".into()); }
    if !saved && crate::sys::undo::auto() && is_admin() {
        static ONE: Mutex<()> = Mutex::new(());
        progress(Job::Saving);
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        crate::sys::undo::before(&format!("Перед установкой: {}", e.name));
    }
    // пока качалось, программу могли открыть
    if let Some(b) = fresh::busy(e) { let _ = std::fs::remove_file(&path); return Err(b); }
    progress(Job::Installing);
    let p = path.to_string_lossy().to_string();
    let code = match e.kind {
        Kind::Msi => run_elevated_wait(&windir().join(r"System32\msiexec.exe").to_string_lossy(), &format!("/i \"{p}\" /qn /norestart")),
        Kind::Exe(args, admin) => if admin && !is_admin() { if args.is_empty() { run_elevated_visible(&p, args) } else { run_elevated_wait(&p, args) } } else { run_wait(&p, args, admin) },
    };
    let _ = std::fs::remove_file(&path);
    match code {
        None => Err("Установку отменили".into()),
        // 3010 — нужна перезагрузка, но установлено
        Some(c) if c != 0 && c != 3010 && c != 1641 => Err(format!("Установщик завершился с кодом {c}")),
        _ => {
            if e.name == "Discord" { if let Some(d) = std::env::var_os("LOCALAPPDATA") { finish_discord(&std::path::Path::new(&d).join("Discord")); } }
            Ok(())
        }
    }
}

/// Тихая установка Discord не кладёт на место свою базу (`installer.db`): при запуске он считает, что не установлен,
/// и падает с «Attempt to install host that is currently running». Готовая база лежит в папке версии.
fn finish_discord(dir: &std::path::Path) {
    let db = dir.join("installer.db");
    if db.exists() { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let new = rd.flatten().filter(|x| x.file_name().to_string_lossy().starts_with("app-"))
        .map(|x| x.path().join("installer.db")).filter(|p| p.is_file())
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    if let Some(p) = new { if let Err(e) = std::fs::copy(&p, &db) { log(&format!("discord db: {e}")); } }
}

fn install_thread(i: usize, sh: Arc<Mutex<Shared>>, hwnd: isize) {
    let e = &CATALOG[i];
    let set = |j: Job| { if let Ok(mut s) = sh.lock() { s.jobs[i] = j; } host::redraw(hwnd as HWND); };
    let cancel = sh.lock().map(|s| s.cancel[i].clone()).unwrap();
    cancel.store(false, Ordering::Relaxed);
    match install_entry(e, &set, &cancel, false) {
        // свой мастер установки могли закрыть, а Visual Studio продолжает ставиться уже без нас
        Ok(()) if detect(e, &crate::settings::installed()).is_none() => set(if matches!(e.kind, Kind::Exe("", _)) { Job::Idle } else { Job::Failed("Установщик закончил, а программы нет".into()) }),
        Ok(()) => {
            set(Job::Done);
            notify(&format!("{} установлен", e.name), "Можно открыть из Пуска или прямо из Mimi Store.", "store", None);
        }
        Err(er) => set(if er == "Отменено" { Job::Idle } else { Job::Failed(er) }),
    }
}

/// Обновить программы: на всю пачку один снимок системы и одно уведомление
fn update_thread(list: Vec<usize>, sh: Arc<Mutex<Shared>>, hwnd: isize) {
    let set = |i: usize, j: Job| { if let Ok(mut s) = sh.lock() { s.jobs[i] = j; } host::redraw(hwnd as HWND); };
    let go: Vec<usize> = list.into_iter().filter(|&i| match fresh::busy(&CATALOG[i]) { Some(b) => { set(i, Job::Failed(b)); false } None => true }).collect();
    let saved = go.len() > 1;
    if saved && crate::sys::undo::auto() && is_admin() {
        for &i in &go { set(i, Job::Saving); }
        crate::sys::undo::before("Перед обновлением программ");
    }
    let one = |i: usize| {
        let e = &CATALOG[i];
        let Some(cancel) = sh.lock().ok().map(|s| s.cancel[i].clone()) else { return false };
        match install_entry(e, &|j| set(i, j), &cancel, saved) {
            Ok(()) if fresh::settled(e, &crate::settings::installed()) => { set(i, Job::Done); return true; }
            Ok(()) => set(i, Job::Failed("Установщик закончил, а версия прежняя".into())),
            Err(er) => set(i, if er == "Отменено" { Job::Idle } else { Job::Failed(er) }),
        }
        false
    };
    let done: Vec<&str> = std::thread::scope(|s| {
        let t: Vec<_> = go.iter().map(|&i| { let one = &one; (i, s.spawn(move || one(i))) }).collect();
        t.into_iter().filter_map(|(i, t)| t.join().unwrap_or(false).then_some(CATALOG[i].name)).collect()
    });
    let seen = scan();
    if let Ok(mut s) = sh.lock() { s.seen = Some(seen); }
    host::redraw(hwnd as HWND);
    if !done.is_empty() { notify(if done.len() == 1 { "Программа обновлена" } else { "Программы обновлены" }, &format!("{}: теперь последняя версия.", done.join(", ")), "store", None); }
}

fn pending() -> Vec<String> { setting("StorePending").unwrap_or_default().split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() }
fn set_pending(v: &[String]) { set_setting("StorePending", &v.join(",")); }

fn forget(name: &str) {
    let mut p = pending();
    p.retain(|x| !x.eq_ignore_ascii_case(name));
    set_pending(&p);
    reg_delete_value(HKCU, MIMI_KEY, &format!("StoreTries_{name}"));
}

/// `--store-install "Имя"`: без окна (первый вход после установки). Не вышло — запомнить на потом.
/// `first` — первый вход: экран настройки закрывает всё, поэтому программы со своим мастером ставятся позже.
pub fn install_cli(name: &str, first: bool) -> i32 {
    let Some(e) = CATALOG.iter().find(|e| e.name.eq_ignore_ascii_case(name.trim())) else { return 2 };
    if detect(e, &crate::settings::installed()).is_some() { forget(e.name); return 0; }
    if first && matches!(e.kind, Kind::Exe("", _)) {
        let mut p = pending();
        if !p.iter().any(|x| x.eq_ignore_ascii_case(e.name)) { p.push(e.name.to_string()); }
        set_pending(&p);
        return 0;
    }
    let stop = AtomicBool::new(false);
    // первый вход: снимать ещё нечего, а человек ждёт
    match install_entry(e, &|_| {}, &stop, first) {
        Ok(()) => { forget(e.name); 0 }
        Err(er) => {
            // нет сети — попробуем при следующем входе; отказ или три неудачи подряд — больше не навязываемся
            let key = format!("StoreTries_{}", e.name);
            let tries = setting(&key).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0) + 1;
            if !first && (er == "Установку отменили" || tries >= 3) {
                forget(e.name);
                notify(&format!("{} не установлен", e.name), "Поставить можно в любой момент из Mimi Store.", "store", None);
                return 1;
            }
            set_setting(&key, &tries.to_string());
            let mut p = pending();
            if !p.iter().any(|x| x.eq_ignore_ascii_case(e.name)) { p.push(e.name.to_string()); }
            set_pending(&p);
            1
        }
    }
}

/// `--store-pending`: доставить то, что не встало без интернета (оболочка зовёт после входа)
pub fn install_pending() -> i32 {
    let list = pending();
    if list.is_empty() { return 0; }
    let mut done = Vec::new();
    for n in &list {
        if install_cli(n, false) == 0 { done.push(n.clone()); }
    }
    if !done.is_empty() {
        let body = if done.len() == 1 { "Можно открыть из Пуска.".to_string() } else { format!("Готово: {}.", done.join(", ")) };
        let title = if done.len() == 1 { format!("{} установлен", done[0]) } else { "Программы установлены".to_string() };
        notify(&title, &body, "store", None);
    }
    if pending().is_empty() { 0 } else { 1 }
}

/// запустить и дождаться. admin = false — программе высшие права не нужны, даже если они есть у магазина:
/// иначе Discord и другие поставились бы от администратора
fn run_wait(exe: &str, args: &str, admin: bool) -> Option<u32> {
    use std::os::windows::process::CommandExt;
    if !admin && is_admin() {
        use windows_sys::Win32::System::Threading::*;
        if let Some(h) = spawn_user(exe, args, None, args.is_empty()) {
            let mut c = 0u32;
            unsafe {
                if WaitForSingleObject(h, if args.is_empty() { INFINITE } else { 20 * 60 * 1000 }) == WAIT_TIMEOUT { TerminateProcess(h, 1460); c = 1460; }
                else { GetExitCodeProcess(h, &mut c); }
                CloseHandle(h);
            }
            return Some(c);
        }
    }
    let mut cmd = std::process::Command::new(exe);
    // консольным установщикам (Rust) окно не нужно
    cmd.creation_flags(0x0800_0000);
    if !args.is_empty() { cmd.raw_arg(args); }
    // тихая установка, которая зависла, не должна держать первый вход вечно
    let limit = if args.is_empty() { None } else { Some(std::time::Duration::from_secs(20 * 60)) };
    let mut ch = cmd.spawn().ok()?;
    let t0 = std::time::Instant::now();
    loop {
        match ch.try_wait() {
            Ok(Some(s)) => return Some(s.code().unwrap_or(1) as u32),
            Ok(None) => {}
            Err(_) => return Some(1),
        }
        if limit.map(|l| t0.elapsed() > l).unwrap_or(false) { let _ = ch.kill(); return Some(1460); } // ERROR_TIMEOUT
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

fn fmt_mb(b: u64) -> String { format!("{:.1} МБ", b as f64 / 1048576.0) }

// ------------------------------------------------------------------ интерфейс

/// сколько программ (2 программы, 5 программ)
fn count(n: usize) -> String {
    let w = match (n % 10, n % 100) { (_, 11..=14) => "программ", (1, _) => "программа", (2..=4, _) => "программы", _ => "программ" };
    format!("{n} {w}")
}

impl Store {
    fn sidebar(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        ui.p = p;
        ui.c.rect(0.0, 0.0, SIDE, ui.h, p.side);
        ui.caption(0.0, 0.0, SIDE, 56.0);
        ui.c.image(&art::get(art::Pose::Head), 18.0, 13.0, 36.0, 36.0, 1.0);
        ui.c.text(F::Extra, 18.0, 64.0, 37.5, p.ink, "Магазин");
        let r = edit(ui, 0x5704, &mut self.q, 14.0, 62.0, SIDE - 28.0, 42.0, "Найти программу", Some(Ic::Search));
        if r.changed { self.sc.reset(); self.updates = false; }
        if r.cancel { self.q.set(""); ui.inp.focus = 0; }
        let cats: Vec<(Option<Cat>, &str, Ic)> = std::iter::once((None, "Все программы", Ic::Apps)).chain(Cat::ALL.iter().map(|c| (Some(*c), c.title(), c.icon()))).collect();
        let (sx, sw, ih, step, top) = (14.0, SIDE - 28.0, 42.0, 45.0, 118.0);
        let sel = if self.updates { cats.len() } else { cats.iter().position(|c| c.0 == self.cat).unwrap_or(0) };
        let ty = ui.anim(0x57DE, sel as f32 * step, 0.06) + top;
        ui.c.rrect(sx, ty, sw, ih, 13.0, p.glow);
        for (i, (c, name, ic)) in cats.iter().enumerate() {
            let y = top + i as f32 * step;
            let on = !self.updates && *c == self.cat;
            let hov = ui.hover(sx, y, sw, ih);
            if hov && !on { ui.c.rrect(sx, y, sw, ih, 13.0, p.side_in); ui.cursor(Cursor::Hand); }
            icon(ui.c, *ic, sx + 14.0, y + 11.0, 20.0, if on { p.on_accent } else { p.muted });
            ui.c.text(if on { F::Extra } else { F::Bold }, 14.5, sx + 46.0, y + 26.5, if on { p.on_accent } else { p.ink }, name);
            let n = CATALOG.iter().filter(|e| c.map(|c| c == e.cat).unwrap_or(true)).count().to_string();
            let nw = ui.c.text_width(F::Bold, 12.5, &n);
            ui.c.text(F::Bold, 12.5, sx + sw - 16.0 - nw, y + 26.0, if on { p.on_accent } else { p.faint }, &n);
            if ui.clicked(sx, y, sw, ih) && !on { self.cat = *c; self.updates = false; self.sc.reset(); self.shown_at = host::now(); }
        }
        {
            let y = top + cats.len() as f32 * step;
            let on = self.updates;
            if ui.hover(sx, y, sw, ih) && !on { ui.c.rrect(sx, y, sw, ih, 13.0, p.side_in); ui.cursor(Cursor::Hand); }
            icon(ui.c, Ic::Refresh, sx + 14.0, y + 11.0, 20.0, if on { p.on_accent } else { p.muted });
            ui.c.text(if on { F::Extra } else { F::Bold }, 14.5, sx + 46.0, y + 26.5, if on { p.on_accent } else { p.ink }, "Обновления");
            let n = self.old.iter().flatten().count() + self.news.lock().map(|n| matches!(&*n, Some(Ok(Some(_))))).unwrap_or(false) as usize;
            if n > 0 {
                let n = n.to_string();
                let nw = ui.c.text_width(F::Bold, 12.5, &n);
                let bw = (nw + 14.0).max(22.0);
                ui.c.rrect(sx + sw - 9.0 - bw, y + 10.0, bw, 22.0, 11.0, if on { p.on_accent } else { p.accent });
                ui.c.text(F::Bold, 12.5, sx + sw - 9.0 - (bw + nw) / 2.0, y + 25.5, if on { p.accent } else { p.on_accent }, &n);
            }
            if ui.clicked(sx, y, sw, ih) && !on { self.open_updates(); }
        }
        // Mimi внизу
        let img = art::get(art::Pose::Happy);
        let mh = 150.0;
        let mw = mh * img.w() as f32 / img.h() as f32;
        if ui.h - mh - 16.0 > top + (cats.len() + 1) as f32 * step + 20.0 {
            ui.c.image(&img, (SIDE - mw) / 2.0, ui.h - mh, mw, mh, 1.0);
        }
        ui.p = base;
    }

    fn open_updates(&mut self) { self.prev = up::previous(); self.updates = true; self.q.set(""); self.sc.reset(); self.shown_at = host::now(); }

    fn ask_news(&mut self) {
        self.asked = true;
        if let Ok(mut n) = self.news.lock() { *n = None; }
        let (cell, h) = (self.news.clone(), self.hwnd as isize);
        std::thread::spawn(move || { let r = up::check(); if let Ok(mut n) = cell.lock() { *n = Some(r); } host::redraw(h as HWND); });
    }

    /// спросить разработчиков; ответы моложе age секунд годятся и так
    fn ask_apps(&self, age: u64) {
        let Ok(mut s) = self.sh.lock() else { return };
        if std::mem::replace(&mut s.asking, true) { return; }
        let (sh, h) = (self.sh.clone(), self.hwnd as isize);
        std::thread::spawn(move || {
            let inst = crate::settings::installed();
            let (_, lost) = fresh::refresh(age, &inst);
            // человек сейчас всё увидит сам, уведомлять уже не о чем
            fresh::unseen(&inst);
            let seen = scan();
            if let Ok(mut s) = sh.lock() { s.asking = false; s.lost = lost; s.seen = Some(seen); }
            host::redraw(h as HWND);
        });
    }

    fn update(&self, list: Vec<usize>) {
        if let Ok(mut s) = self.sh.lock() { for &i in &list { s.jobs[i] = Job::Resolving; s.cancel[i].store(false, Ordering::Relaxed); } }
        let (sh, h) = (self.sh.clone(), self.hwnd as isize);
        std::thread::spawn(move || update_thread(list, sh, h));
    }

    /// раздел «Программы» на странице обновлений
    fn programs(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        let Ok((jobs, asking, lost)) = self.sh.lock().map(|s| (s.jobs.clone(), s.asking, s.lost.clone())) else { return y };
        // после неудачи строка остаётся, чтобы было видно почему
        let rows: Vec<usize> = (0..CATALOG.len()).filter(|&i| self.have[i].is_some() && (self.old[i].is_some() || jobs[i].active() || matches!(jobs[i], Job::Failed(_)))).collect();
        let can: Vec<usize> = rows.iter().copied().filter(|&i| self.old[i].is_some() && !jobs[i].active()).collect();
        const RH: f32 = 72.0;
        let h = 80.0 + rows.len() as f32 * RH + if rows.is_empty() { 0.0 } else { 6.0 };
        ui.c.rrect(x, y, w, h, 22.0, p.surface);
        let end = y + h + 16.0;
        let n = self.old.iter().flatten().count();
        let d = if asking { "Смотрю, что вышло нового…".to_string() } else if !lost.is_empty() { format!("Не получилось узнать о новых версиях: {}", lost.join(", ")) } else if n > 0 { format!("Можно обновить {}", plural(n, "программу", "программы", "программ")) } else { "Новых версий нет".into() };
        ui.c.text(F::Extra, 17.0, x + 26.0, y + 35.0, p.ink, "Программы");
        ui.c.text_fit(F::Semi, 14.0, x + 26.0, y + 58.0, w - 230.0, p.muted, &d);
        if can.len() > 1 {
            if button(ui, x + w - 166.0, y + 19.0, 140.0, 42.0, "Обновить все", Btn::Primary) { self.update(can); }
        } else if !asking && button(ui, x + w - 166.0, y + 19.0, 140.0, 42.0, "Проверить", Btn::Outline) { self.ask_apps(600); }
        y += 80.0;
        for i in rows {
            let e = &CATALOG[i];
            hairline(ui, x + 6.0, y, w - 12.0);
            self.tile(ui, i, x + 26.0, y + 14.0, 44.0);
            let busy = jobs[i].active();
            let (tx, tw) = (x + 86.0, if busy { w * 0.5 - 100.0 } else { w - 262.0 });
            ui.c.text_fit(F::Extra, 15.5, tx, y + 32.0, tw, p.ink, e.name);
            match (&jobs[i], &self.old[i]) {
                (Job::Failed(er), _) => { ui.c.text_fit(F::Semi, 13.5, tx, y + 53.0, tw, p.danger, er); }
                (_, Some((a, b))) => { ui.c.text_fit(F::Semi, 13.5, tx, y + 53.0, tw, p.muted, &format!("{a} → {b}")); }
                _ => {}
            }
            if busy { self.job_row(ui, i, &jobs[i], x + w * 0.5, y + 16.0, w * 0.5 - 20.0); }
            else if self.old[i].is_some() && button(ui, x + w - 136.0, y + 17.0, 110.0, 38.0, "Обновить", Btn::Soft) { self.update(vec![i]); }
            y += RH;
        }
        y = end;
        let own: Vec<&str> = CATALOG.iter().zip(&self.have).filter(|(e, h)| h.is_some() && matches!(e.fresh, Fresh::Own)).map(|(e, _)| e.name).collect();
        if !own.is_empty() {
            let lines = ui.c.wrap(F::Semi, 14.0, &own.join(", "), w - 52.0);
            let h = 60.0 + lines.len() as f32 * 20.0;
            ui.c.rrect(x, y, w, h, 22.0, p.surface);
            ui.c.text(F::Extra, 17.0, x + 26.0, y + 35.0, p.ink, "Обновляются сами");
            for (j, l) in lines.iter().enumerate() { ui.c.text(F::Semi, 14.0, x + 26.0, y + 58.0 + j as f32 * 20.0, p.muted, l); }
            y += h + 16.0;
        }
        y
    }

    /// значок программы. Подложка светлая и в тёмной теме: половина значков чёрная
    fn tile(&mut self, ui: &mut Ui, i: usize, x: f32, y: f32, s: f32) {
        ui.c.rrect(x, y, s, s, s * 0.3, if ui.p.dark { Rgba::rgb(247, 240, 238) } else { ui.p.bg });
        let img = self.icons[i].get_or_insert_with(|| Img::png(CATALOG[i].icon));
        let k = s * 38.0 / 54.0;
        ui.c.image(img, x + (s - k) / 2.0, y + (s - k) / 2.0, k, k, 1.0);
    }

    /// ход загрузки и установки; false — программа ничем не занята
    fn job_row(&mut self, ui: &mut Ui, i: usize, job: &Job, x: f32, y: f32, w: f32) -> bool {
        let p = ui.p;
        match job {
            Job::Resolving | Job::Downloading(..) => {
                let (frac, label) = match job { Job::Downloading(g, Some(t)) if *t > 0 => (*g as f32 / *t as f32, format!("Скачиваю… {} из {}", fmt_mb(*g), fmt_mb(*t))), Job::Downloading(g, _) => (0.0, format!("Скачиваю… {}", fmt_mb(*g))), _ => (0.0, "Ищу последнюю версию…".into()) };
                ui.c.text_fit(F::Semi, 12.5, x, y + 10.0, w - 30.0, p.ink, &label);
                if frac > 0.0 { progress(ui.c, x, y + 22.0, w - 34.0, 8.0, frac, p.line, p.accent); }
                else {
                    // бегущая полоска, пока размер неизвестен
                    let t = (host::now() * 0.8).fract() as f32;
                    ui.c.rrect(x, y + 22.0, w - 34.0, 8.0, 4.0, p.line);
                    ui.c.push_clip(x, y + 22.0, w - 34.0, 8.0);
                    ui.c.rrect(x + (w - 34.0) * (t * 1.4 - 0.4), y + 22.0, (w - 34.0) * 0.4, 8.0, 4.0, p.accent);
                    ui.c.pop_clip();
                }
                if icon_button(ui, x + w - 28.0, y + 8.0, 30.0, Ic::Close, p.muted) { if let Ok(s) = self.sh.lock() { s.cancel[i].store(true, Ordering::Relaxed); } }
                ui.animate();
            }
            Job::Saving => { ui.c.text(F::Semi, 13.0, x, y + 24.0, p.muted, "Запоминаю систему на всякий случай…"); }
            Job::Waiting => { ui.c.text(F::Semi, 13.0, x, y + 24.0, p.muted, "Скачано, ждёт своей очереди"); }
            Job::Installing => {
                ui.c.text(F::Semi, 13.0, x, y + 24.0, p.ink, if matches!(CATALOG[i].kind, Kind::Exe(a, _) if a.is_empty()) { "Открыт установщик программы" } else { "Устанавливаю…" });
                let t = host::now() as f32;
                for d in 0..3 { ui.c.circle(x + w - 42.0 + d as f32 * 12.0, y + 20.0, 3.5, p.accent.a((120.0 + 135.0 * ((t * 4.0 - d as f32 * 0.6).sin() * 0.5 + 0.5)) as u8)); }
                ui.animate();
            }
            _ => return false,
        }
        true
    }

    fn updates_page(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        let st = up::state();
        let news = self.news.lock().map(|n| n.clone()).unwrap_or(None);
        let busy = matches!(st, up::State::Checking | up::State::Loading(_) | up::State::Installing);
        let fresh = if let Some(Ok(Some(r))) = &news { Some(r.clone()) } else { None };
        let back = self.back.lock().map(|b| b.clone()).unwrap_or(None);
        if let Some(Some(Ok(v))) = &back {
            // это окно ещё от той версии, которую убрали
            ui.c.rrect(x, y, w, 100.0, 22.0, p.surface);
            ui.c.text_fit(F::Extra, 21.0, x + 26.0, y + 46.0, w - 52.0, p.ink, &format!("Вернула MimiOS {v}"));
            ui.c.text_fit(F::Semi, 14.0, x + 26.0, y + 72.0, w - 52.0, p.muted, if up::needs_reboot() { "Перезагрузите компьютер, чтобы всё встало на место" } else { "Она уже работает. Закройте и снова откройте Mimi Store" });
            return y + 116.0;
        }
        // версия и что с ней сейчас
        ui.c.rrect(x, y, w, 128.0, 22.0, p.surface);
        let (t, d) = match (&st, &news) {
            (up::State::Checking, _) => ("Готовлю обновление…".to_string(), "Можно пользоваться компьютером".to_string()),
            (up::State::Loading(n), _) => (format!("Скачиваю обновление, {n} %"), "Можно пользоваться компьютером".into()),
            (up::State::Installing, _) => ("Ставлю обновление…".into(), "Не выключайте компьютер".into()),
            (up::State::Done(v), _) if up::newer(v, up::VERSION) => (format!("MimiOS {v} установлена"), if setting("RestartedFor").as_deref() == Some(v.as_str()) { "Она уже работает. Закройте и снова откройте Mimi Store".into() } else { "Оболочка перезапустится через минуту".into() }),
            (_, Some(Ok(Some(r)))) => (format!("Вышла MimiOS {}", r.version), if let up::State::Failed(e) = &st { e.clone() } else if up::skipped(&r.version) { "Вы от неё отказались. Сама я её больше не поставлю".into() } else { format!("Сейчас стоит {}", up::VERSION) }),
            (_, Some(Ok(None))) => (format!("MimiOS {}", up::VERSION), "Это последняя версия".into()),
            (_, Some(Err(e))) => (format!("MimiOS {}", up::VERSION), e.clone()),
            (_, None) => (format!("MimiOS {}", up::VERSION), "Смотрю, есть ли новее…".into()),
        };
        let done = matches!(&st, up::State::Done(v) if up::newer(v, up::VERSION));
        ui.c.text_fit(F::Extra, 21.0, x + 26.0, y + 50.0, w - 230.0, p.ink, &t);
        let dc = if matches!((&st, &fresh), (up::State::Failed(_), Some(_))) { p.danger } else { p.muted };
        for (i, l) in ui.c.wrap(F::Semi, 14.0, &d, w - 230.0).iter().take(2).enumerate() { ui.c.text(F::Semi, 14.0, x + 26.0, y + 76.0 + i as f32 * 20.0, dc, l); }
        if busy {
            let f = match st { up::State::Loading(n) => n as f32 / 100.0 * 0.8, up::State::Installing => 0.9, _ => 0.02 };
            progress(ui.c, x + 26.0, y + 96.0, w - 52.0, 8.0, f, p.line, p.accent);
            ui.animate();
        } else if done {
            if setting("RestartedFor").as_deref() != Some(match &st { up::State::Done(v) => v.as_str(), _ => "" }) && button(ui, x + w - 196.0, y + 34.0, 170.0, 42.0, "Перейти сейчас", Btn::Primary) { spawn_mimi(&["--restart-shell"]); }
        } else if fresh.is_some() {
            if button(ui, x + w - 166.0, y + 34.0, 140.0, 42.0, "Обновить", Btn::Primary) {
                let h = self.hwnd as isize;
                std::thread::spawn(move || { up::start(true); host::redraw(h as HWND); });
            }
        } else if news.is_some() && button(ui, x + w - 166.0, y + 34.0, 140.0, 42.0, "Проверить", Btn::Outline) { self.ask_news(); }
        y += 144.0;
        y = self.programs(ui, x, y, w);
        ui.c.rrect(x, y, w, 148.0, 22.0, p.surface);
        for (i, (key, t, d)) in [("AutoUpdateCheck", "Обновлять MimiOS автоматически", "Раз в день, в фоне. Во время игры ничего не перезапускается."), ("AppsCheck", "Проверять обновления программ", "Раз в день, в фоне. Сами они не ставятся: придёт уведомление.")].into_iter().enumerate() {
            let y = y + i as f32 * 72.0;
            if i > 0 { hairline(ui, x + 6.0, y + 2.0, w - 12.0); }
            row_text(ui, x + 6.0, y + 2.0, w, 72.0, t, d, 110.0);
            let on = flag(key, true);
            if toggle(ui, x + w - 72.0, y + 26.0, on) { set_flag(key, !on); }
        }
        y += 164.0;
        if let Some(v) = self.prev.clone().filter(|_| !busy && !done) {
            ui.c.rrect(x, y, w, 76.0, 22.0, p.surface);
            let going = matches!(back, Some(None));
            let d = match &back { Some(Some(Err(e))) => e.clone(), Some(None) => "Возвращаю…".into(), _ => "Если новая не понравилась или что-то сломалось. Программы, файлы и настройки останутся.".to_string() };
            row_text(ui, x + 6.0, y + 2.0, w, 72.0, &format!("Вернуть MimiOS {v}"), &d, 150.0);
            if !going && button(ui, x + w - 136.0, y + 18.0, 110.0, 40.0, "Вернуть", Btn::Outline) {
                let (cell, h) = (self.back.clone(), self.hwnd as isize);
                if let Ok(mut b) = cell.lock() { *b = Some(None); }
                std::thread::spawn(move || {
                    let r = up::go_back().map(|_| v);
                    let ok = r.is_ok();
                    if let Ok(mut b) = cell.lock() { *b = Some(Some(r)); }
                    host::redraw(h as HWND);
                    if ok { spawn_mimi(&["--restart-shell"]); }
                });
            }
            y += 92.0;
        }
        if let Some(r) = fresh.filter(|r| !r.notes.trim().is_empty()) {
            let mut lines: Vec<(bool, String)> = Vec::new();
            for l in r.notes.lines().map(str::trim).filter(|l| !l.is_empty()).take(60) {
                let head = l.starts_with('#');
                let clean = l.trim_start_matches(['#', ' ']).replace("**", "").replace('`', "");
                let clean = clean.strip_prefix("- ").map(|s| format!("• {s}")).unwrap_or(clean);
                for s in ui.c.wrap(if head { F::Extra } else { F::Medium }, 14.5, &clean, w - 52.0) { lines.push((head, s)); }
            }
            let h = 62.0 + lines.len() as f32 * 22.0 + 14.0;
            ui.c.rrect(x, y, w, h, 22.0, p.surface);
            ui.c.text(F::Extra, 17.0, x + 26.0, y + 38.0, p.ink, "Что нового");
            for (i, (head, l)) in lines.iter().enumerate() { ui.c.text(if *head { F::Extra } else { F::Medium }, 14.5, x + 26.0, y + 66.0 + i as f32 * 22.0, if *head { p.ink } else { p.muted }, l); }
            y += h + 16.0;
        }
        y
    }

    fn card(&mut self, ui: &mut Ui, i: usize, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        let e = &CATALOG[i];
        let job = self.sh.lock().map(|s| s.jobs[i].clone()).unwrap_or(Job::Idle);
        let have = self.have[i].clone();
        let hov = ui.hover(x, y, w, h);
        let k = ui.anim(idn("st_card", i), if hov { 1.0 } else { 0.0 }, 0.05);
        if k > 0.01 { ui.c.shadow(x, y - k * 2.0, w, h, 22.0, 10.0, p.shadow, ((if p.dark { 90.0 } else { 34.0 }) * k) as u8); }
        ui.c.rrect(x, y - k * 2.0, w, h, 22.0, p.surface);
        let y = y - k * 2.0;
        let exe = have.clone().unwrap_or_default();
        self.tile(ui, i, x + 18.0, y + 18.0, 54.0);
        ui.c.text_fit(F::Extra, 16.0, x + 86.0, y + 35.0, w - 102.0, p.ink, e.name);
        let lines = ui.c.wrap(F::Medium, 13.0, e.desc, w - 102.0);
        for (j, l) in lines.iter().take(3).enumerate() { ui.c.text(F::Medium, 13.0, x + 86.0, y + 56.0 + j as f32 * 18.0, p.muted, l); }
        let by = y + h - 54.0;
        let bw = w - 36.0;
        if self.job_row(ui, i, &job, x + 18.0, by, bw) { return; }
        let failed = matches!(job, Job::Failed(_));
        if let Job::Failed(er) = &job {
            let l = ui.c.wrap(F::Semi, 12.0, er, bw - 146.0);
            for (j, l) in l.iter().take(2).enumerate() { ui.c.text_fit(F::Semi, 12.0, x + 18.0, by + if l.len() > 1 { 17.0 } else { 24.0 } + j as f32 * 15.0, bw - 146.0, p.danger, l); }
        }
        if let Some((a, b)) = self.old[i].clone() {
            if !failed { ui.c.text_fit(F::Semi, 13.0, x + 18.0, by + 24.0, bw - 128.0, p.muted, &format!("{a} → {b}")); }
            if button(ui, x + w - 18.0 - 118.0, by + 2.0, 118.0, 36.0, "Обновить", Btn::Primary) { self.update(vec![i]); }
        } else if have.is_some() {
            let can_open = !exe.is_empty() || !e.run.is_empty();
            if !failed { badge(ui.c, x + 18.0, by + 9.0, "Установлено", p.ok.a(40), p.ok); }
            if can_open && button(ui, x + w - 18.0 - 110.0, by + 2.0, 110.0, 36.0, if e.run.is_empty() { "Открыть" } else { "Терминал" }, Btn::Soft) {
                if e.run.is_empty() { shell_open(&exe, None, None, None); } else { spawn_mimi(&["--terminal", "--run", e.run]); }
            }
        } else {
            let label = if failed { "Ещё раз" } else { "Установить" };
            if button(ui, x + w - 18.0 - 130.0, by + 2.0, 130.0, 36.0, label, Btn::Primary) {
                let sh = self.sh.clone();
                let hw = self.hwnd as isize;
                std::thread::spawn(move || install_thread(i, sh, hw));
            }
            if !e.note.is_empty() && !failed { ui.c.text_fit(F::Medium, 12.0, x + 18.0, by + 24.0, bw - 150.0, p.faint, e.note); }
        }
    }
}

impl View for Store {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        chrome(ui, SIDE);
        self.sidebar(ui);
        let (cx, cy, cw, ch) = (SIDE, 48.0, ui.w - SIDE, ui.h - 48.0);
        let off = scroll_begin(ui, 0x57C0, &mut self.sc, cx, cy, cw, ch);
        let w = (cw - 56.0).min(980.0);
        let x = cx + (cw - w) / 2.0 - 8.0;
        let t = host::ease_out(((host::now() - self.shown_at) as f32 / 0.22).clamp(0.0, 1.0));
        if t < 1.0 { ui.animate(); }
        let mut y = cy + 8.0 - off + (1.0 - t) * 12.0;
        let q = self.q.text.trim().to_lowercase();
        if let Some((have, old)) = self.sh.lock().ok().and_then(|mut s| s.seen.take()) {
            self.have = have;
            self.old = old;
            if let Ok(mut s) = self.sh.lock() { for (i, j) in s.jobs.iter_mut().enumerate() { if *j == Job::Done && self.have[i].is_some() { *j = Job::Idle; } } }
        }
        if self.updates && !self.asked { self.ask_news(); self.ask_apps(3600); }
        let title = if self.updates { "Обновления".to_string() } else if !q.is_empty() { "Поиск".to_string() } else { self.cat.map(|c| c.title().to_string()).unwrap_or_else(|| "Все программы".into()) };
        let img = art::get(art::Pose::Hello);
        let mh = 138.0;
        let mw = mh * img.w() as f32 / img.h() as f32;
        ui.c.rrect(x, y + 14.0, w, 116.0, 26.0, p.hero);
        ui.c.text_fit(F::Extra, 30.0, x + 26.0, y + 72.0, w - mw - 80.0, p.on_hero, &title);
        ui.c.text_fit(F::Semi, 14.5, x + 26.0, y + 99.0, w - mw - 80.0, p.on_hero.mix(p.hero, 0.18), if self.updates { "Новые версии MimiOS и программ ставятся прямо здесь." } else { "Скачиваю с сайтов разработчиков и ставлю сама. Обычно это минута-две." });
        ui.c.image(&img, x + w - mw - 26.0, y + 130.0 - mh, mw, mh, 1.0);
        y += 150.0;
        let list: Vec<usize> = (0..CATALOG.len()).filter(|&i| {
            let e = &CATALOG[i];
            if !q.is_empty() { return format!("{} {} {}", e.name, e.desc, e.kw).to_lowercase().contains(&q) || crate::shell::search::score(&e.name.to_lowercase(), &q) > 0; }
            self.cat.map(|c| c == e.cat).unwrap_or(true)
        }).collect();
        if self.updates {
            y = self.updates_page(ui, x, y, w);
        } else if list.is_empty() {
            let img = art::get(art::Pose::Oops);
            let mh = 150.0;
            let mw = mh * img.w() as f32 / img.h() as f32;
            ui.c.image(&img, x + (w - mw) / 2.0, y + 20.0, mw, mh, 1.0);
            ui.c.text_center(F::Bold, 16.0, x + w / 2.0, y + mh + 54.0, p.ink, "Такой программы в каталоге нет");
            if button(ui, x + w / 2.0 - 120.0, y + mh + 74.0, 240.0, 40.0, "Поискать в интернете", Btn::Soft) {
                shell_open(&crate::shell::search::web_url(&format!("{} скачать", self.q.text.trim())), None, None, None);
            }
            y += mh + 130.0;
        } else {
            let cols = ((w + 16.0) / 300.0).floor().max(1.0) as usize;
            let cwid = (w - (cols - 1) as f32 * 16.0) / cols as f32;
            let chh = 160.0;
            // общий список разбит по разделам
            let split = q.is_empty() && self.cat.is_none();
            let (mut col, mut last) = (0, None);
            for (n, &i) in list.iter().enumerate() {
                let cat = CATALOG[i].cat;
                if split && last != Some(cat) {
                    if col > 0 { y += chh + 16.0; col = 0; }
                    if last.is_some() { y += 12.0; }
                    last = Some(cat);
                    ui.c.text(F::Extra, 18.0, x + 4.0, y + 22.0, p.ink, cat.title());
                    let k = count(CATALOG.iter().filter(|e| e.cat == cat).count());
                    let kw = ui.c.text_width(F::Semi, 13.0, &k);
                    ui.c.text(F::Semi, 13.0, x + w - kw - 4.0, y + 21.0, p.muted, &k);
                    y += 38.0;
                }
                let (tx, ty) = (x + col as f32 * (cwid + 16.0), y);
                col += 1;
                if col == cols { col = 0; y += chh + 16.0; }
                if ty > ui.h + 20.0 || ty + chh < cy - 20.0 { continue; }
                // карточки проявляются по очереди
                self.card(ui, i, tx, ty, cwid, chh);
                let age = (host::now() - self.shown_at) as f32;
                let kk = host::ease_out(((age - 0.05 - n.min(12) as f32 * 0.03) / 0.22).clamp(0.0, 1.0));
                if kk < 1.0 { ui.c.rect(tx - 2.0, ty - 4.0, cwid + 4.0, chh + 8.0, p.bg.a(((1.0 - kk) * 255.0) as u8)); ui.animate(); }
            }
            if col > 0 { y += chh + 16.0; }
        }
        scroll_end(ui, 0x57C0, &mut self.sc, cx, cy, cw, ch, y + off - cy + 16.0);
        if ui.key_mod(0x46, true, false) { ui.inp.focus = 0x5704; }
        if ui.inp.focus == 0 && ui.key(VK_ESCAPE) { unsafe { PostMessageW(ui.hwnd, WM_CLOSE, 0, 0); } }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id != 1 { return false; }
        // после установки (и если поставили мимо магазина) обновить отметки
        let busy = self.sh.lock().map(|s| s.jobs.iter().any(|j| matches!(j, Job::Waiting | Job::Saving | Job::Installing | Job::Done))).unwrap_or(false);
        if busy || host::now() - self.shown_at > 2.0 {
            // список программ читается десятки миллисекунд: в потоке окна прокрутка бы спотыкалась
            let looking = self.sh.lock().map(|mut s| std::mem::replace(&mut s.looking, true)).unwrap_or(true);
            if !looking {
                let (sh, h, was) = (self.sh.clone(), self.hwnd as isize, (self.have.clone(), self.old.clone()));
                std::thread::spawn(move || {
                    let now = scan();
                    let Ok(mut s) = sh.lock() else { return };
                    s.looking = false;
                    if now != was { s.seen = Some(now); drop(s); host::redraw(h as HWND); }
                });
            }
        }
        // ход обновления MimiOS
        self.updates
    }

    fn message(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg == self.page_msg && msg != 0 { self.open_updates(); self.ask_news(); self.ask_apps(3600); host::redraw(hwnd); return Some(0); }
        if msg == self.theme_msg && msg != 0 { host::set_dark(theme_dark()); host::later(move || host::redraw(hwnd)); return Some(0); }
        None
    }

    fn closing(&mut self, _hwnd: HWND) -> bool {
        // идёт загрузка — отменить; установщики, которые уже запущены, доработают сами
        if let Ok(s) = self.sh.lock() { for c in &s.cancel { c.store(true, Ordering::Relaxed); } }
        true
    }

    fn min_size(&self) -> (f32, f32) { (760.0, 520.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        let go = r#"<a href="/dl/go1.27.5.src.tar.gz"><a href="/dl/go1.27.5.windows-amd64.msi">"#;
        assert_eq!(page_link(go, "https://go.dev/dl/", "go*.windows-amd64.msi").unwrap(), "https://go.dev/dl/go1.27.5.windows-amd64.msi");
        assert_eq!(page_link(r#"<a href="http://x/python-3-amd64.exe">"#, "https://a.b/c/", "python-*-amd64.exe"), None);
        let j = r#"[{"version":"v27.1.0","files":["win-x64-msi"],"lts":false},{"version":"v26.15.1","files":["win-x64-msi"],"lts":"Name"}]"#;
        assert_eq!(node_lts(j).unwrap(), "v26.15.1");
        assert_eq!((count(1), count(12), count(23)), ("1 программа".into(), "12 программ".into(), "23 программы".into()));
    }

    #[test]
    fn picks_plain_build() {
        let j = r#"{"assets":[{"browser_download_url":"https://x/qbittorrent_5.3.2_lt12_x64_setup.exe"},{"browser_download_url": "https://x/qbittorrent_5.3.2_x64_setup.exe"}]}"#;
        assert_eq!(asset(j, "qbittorrent_*_x64_setup.exe").unwrap(), "https://x/qbittorrent_5.3.2_x64_setup.exe");
        assert_eq!(asset(j, "vlc-*.exe"), None);
    }

    /// цена кадра по вкладкам при окне во весь экран 2560×1440: frame_cost --ignored --nocapture
    #[test]
    #[ignore]
    fn frame_cost() {
        let mut s = blank((vec![Some("x.exe".into()); CATALOG.len()], vec![None; CATALOG.len()]));
        s.shown_at = -10.0;
        for cat in std::iter::once(None).chain(Cat::ALL.map(Some)) {
            s.cat = cat;
            s.sc.reset();
            host::cost(&mut s, 2048.0, 1152.0, 1.25, 2);
            println!("{cat:?}: {:.1?} мс (рисование, очистка, вывод)", host::cost(&mut s, 2048.0, 1152.0, 1.25, 20));
            let mut c = crate::gfx::Canvas::new(2560, 1440, 1.25);
            let t = std::time::Instant::now();
            for _ in 0..20 { c.shadow(400.0, 300.0, 315.0, 160.0, 22.0, 10.0, crate::gfx::Rgba::rgb(74, 47, 40), 34); }
            if cat.is_none() { println!("тень карточки: {:.2?}", t.elapsed() / 20); }
        }
        let t = std::time::Instant::now();
        scan();
        println!("поиск установленных: {:.1?}", t.elapsed());
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let at = |n: &str| CATALOG.iter().position(|e| e.name == n).unwrap();
        let mut s = blank((vec![None; CATALOG.len()], vec![None; CATALOG.len()]));
        s.asked = true;
        *s.news.lock().unwrap() = Some(Ok(None));
        for n in ["Firefox", "Steam", "Discord", "Telegram", "Spotify", "Google Chrome", "Epic Games", "Visual Studio Code", "VLC", "Python"] { s.have[at(n)] = Some("x.exe".into()); }
        for (n, a, b) in [("Notepad++", "8.9.8", "8.9.9.1"), ("Git", "2.55.0", "2.56.1.2"), ("OBS Studio", "32.1.0", "33.0.3"), ("qBittorrent", "5.3.1", "5.3.2"), ("Java", "25.0.5+9", "25.0.5.1+2")] { s.have[at(n)] = Some("x.exe".into()); s.old[at(n)] = Some((a.into(), b.into())); }
        let jobs = |s: &Store, v: &[(&str, Job)]| { let mut k = s.sh.lock().unwrap(); for (n, j) in v { k.jobs[at(n)] = j.clone(); } };
        for dark in [false, true] {
            host::set_dark(dark);
            let t = if dark { "dark" } else { "light" };
            jobs(&s, &[("Notepad++", Job::Failed("Закройте Notepad++, чтобы обновить".into())), ("Git", Job::Installing), ("OBS Studio", Job::Downloading(48 << 20, Some(150 << 20)))]);
            s.updates = true;
            host::snapshot(&mut s, 1060.0, 1080.0, 1.0, &format!("{dir}/store_updates_{t}.png"), false, None);
            s.updates = false;
            s.cat = Some(Cat::Work);
            host::snapshot(&mut s, 1060.0, 560.0, 1.0, &format!("{dir}/store_cards_{t}.png"), false, None);
            s.cat = Some(Cat::Media);
            host::snapshot(&mut s, 1060.0, 560.0, 1.0, &format!("{dir}/store_media_{t}.png"), false, None);
        }
        // ничего не устарело, а один сайт не ответил
        s.old = vec![None; CATALOG.len()];
        s.sh.lock().unwrap().jobs = vec![Job::Idle; CATALOG.len()];
        s.sh.lock().unwrap().lost = vec!["VLC"];
        s.updates = true;
        host::snapshot(&mut s, 760.0, 900.0, 1.0, &format!("{dir}/store_quiet.png"), false, None);
        host::set_dark(false);
    }

    /// все ссылки каталога живые: cargo test -- --ignored
    #[test]
    #[ignore]
    fn live_links() {
        for e in CATALOG { println!("{}: {:?}", e.name, resolve(&e.source)); assert!(resolve(&e.source).is_ok(), "{}", e.name); }
    }
}

#[cfg(test)]
mod discord_tests {
    #[test]
    fn database_goes_to_its_place() {
        let d = std::env::temp_dir().join(format!("mimi_discord_{}", std::process::id()));
        let app = d.join("app-1.0.1");
        std::fs::create_dir_all(&app).unwrap();
        super::finish_discord(&d);
        assert!(!d.join("installer.db").exists());
        std::fs::write(app.join("installer.db"), "ready").unwrap();
        super::finish_discord(&d);
        assert_eq!(std::fs::read_to_string(d.join("installer.db")).unwrap(), "ready");
        // рабочую базу не трогаем
        std::fs::write(d.join("installer.db"), "used").unwrap();
        super::finish_discord(&d);
        assert_eq!(std::fs::read_to_string(d.join("installer.db")).unwrap(), "used");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
