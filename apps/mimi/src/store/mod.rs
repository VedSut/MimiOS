//! Mimi Store: программы в один щелчок. Каталог встроен; установщики качаются с сайтов
//! разработчиков (прямые ссылки, последние релизы GitHub или страница со списком файлов).

mod catalog;

use crate::art;
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::Loader;
use crate::util::*;
use crate::widgets::*;
use catalog::{Cat, Entry, Kind, Source, CATALOG};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, PartialEq, Debug)]
enum Job { Idle, Resolving, Downloading(u64, Option<u64>), Installing, Done, Failed(String) }

struct Shared { jobs: Vec<Job>, cancel: Vec<Arc<AtomicBool>> }

pub struct Store {
    hwnd: HWND,
    cat: Option<Cat>,
    q: TextEdit,
    sc: Scroll,
    ld: Loader,
    /// что из каталога уже стоит: путь к exe для значка и «Открыть» (может быть пустым)
    have: Vec<Option<String>>,
    sh: Arc<Mutex<Shared>>,
    shown_at: f64,
    theme_msg: u32,
}

const SIDE: f32 = 232.0;

/// установлена ли программа: (найдена, exe для значка и запуска)
fn detect(e: &Entry, inst: &[crate::settings::Installed]) -> Option<String> {
    for i in inst {
        let n = i.name.to_lowercase();
        // имя начинается с искомого и дальше не продолжается буквой («Git», но не «GitHub Desktop»)
        let hit = e.detect.iter().any(|d| {
            let d = d.to_lowercase();
            n.starts_with(&d) && !n[d.len()..].chars().next().map(|c| c.is_alphanumeric()).unwrap_or(false)
        });
        if hit {
            let exe = if i.icon.to_lowercase().ends_with(".exe") && file_exists(&i.icon) { i.icon.clone() } else { String::new() };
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

fn scan() -> Vec<Option<String>> {
    let inst = crate::settings::installed();
    CATALOG.iter().map(|e| detect(e, &inst)).collect()
}

pub fn run() {
    host::init_process();
    unsafe {
        let h = FindWindowW(wide("MimiStore").as_ptr(), std::ptr::null());
        if !h.is_null() {
            if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
            SetForegroundWindow(h);
            return;
        }
    }
    let n = CATALOG.len();
    let s = Store {
        hwnd: std::ptr::null_mut(), cat: None, q: TextEdit::default(), sc: Scroll::default(), ld: Loader::new(std::ptr::null_mut()),
        have: scan(), sh: Arc::new(Mutex::new(Shared { jobs: vec![Job::Idle; n], cancel: (0..n).map(|_| Arc::new(AtomicBool::new(false))).collect() })),
        shown_at: 0.0, theme_msg: theme_msg(),
    };
    let h = host::create(Spec::app("MimiStore", "Mimi Store", 1060.0, 720.0), Box::new(s));
    host::with_view(h, |v| {
        let s = unsafe { &mut *(v as *mut dyn View as *mut Store) };
        s.hwnd = h;
        s.ld.set_hwnd(h);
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
            let url = crate::sys::http::json_strings(&json, "browser_download_url").into_iter()
                .find(|u| glob(u.rsplit('/').next().unwrap_or(""), pat)).ok_or("В последнем выпуске нет установщика")?;
            let file = url.rsplit('/').next().unwrap_or("setup.exe").to_string();
            Ok((url, file))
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

/// скачать и поставить; progress получает этапы для карточки
fn install_entry(e: &Entry, progress: &dyn Fn(Job), cancel: &AtomicBool) -> Result<(), String> {
    progress(Job::Resolving);
    let (url, file) = resolve(&e.source)?;
    let dir = std::env::temp_dir().join("MimiStore");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(&file);
    let mut last = 0.0f64;
    let started = std::time::Instant::now();
    crate::sys::http::download(&url, &path, |got, total| {
        let t = started.elapsed().as_secs_f64();
        if t - last > 0.15 { last = t; progress(Job::Downloading(got, total)); }
    }, cancel)?;
    progress(Job::Installing);
    let p = path.to_string_lossy().to_string();
    let code = match e.kind {
        Kind::Msi => run_elevated_wait("msiexec.exe", &format!("/i \"{p}\" /qn /norestart")),
        Kind::Exe(args, admin) => if admin && !is_admin() { if args.is_empty() { run_elevated_visible(&p, args) } else { run_elevated_wait(&p, args) } } else { run_wait(&p, args) },
    };
    let _ = std::fs::remove_file(&path);
    match code {
        None => Err("Установку отменили".into()),
        // 3010 — нужна перезагрузка, но установлено
        Some(c) if c != 0 && c != 3010 && c != 1641 => Err(format!("Установщик завершился с кодом {c}")),
        _ => Ok(()),
    }
}

fn install_thread(i: usize, sh: Arc<Mutex<Shared>>, hwnd: isize) {
    let e = &CATALOG[i];
    let set = |j: Job| { if let Ok(mut s) = sh.lock() { s.jobs[i] = j; } host::redraw(hwnd as HWND); };
    let cancel = sh.lock().map(|s| s.cancel[i].clone()).unwrap();
    cancel.store(false, Ordering::Relaxed);
    match install_entry(e, &set, &cancel) {
        Ok(()) => {
            set(Job::Done);
            notify(&format!("{} установлен", e.name), "Можно открыть из Пуска или прямо из Mimi Store.", "store", None);
        }
        Err(er) => set(if er == "Отменено" { Job::Idle } else { Job::Failed(er) }),
    }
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
    match install_entry(e, &|_| {}, &stop) {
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

/// запустить и дождаться (без повышения прав)
fn run_wait(exe: &str, args: &str) -> Option<u32> {
    let mut cmd = std::process::Command::new(exe);
    if !args.is_empty() {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(args);
    }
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

fn tile(c: &mut crate::gfx::Canvas, e: &Entry, x: f32, y: f32, s: f32) {
    let (r, g, b) = e.color;
    c.rrect(x, y, s, s, s * 0.28, Rgba::rgb(r, g, b));
    let fg = if (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000 > 170 { Rgba::rgb(40, 30, 50) } else { Rgba::rgb(255, 255, 255) };
    c.text_center(F::Extra, s * 0.42, x + s / 2.0, y + s * 0.65, fg, e.mono);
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
        if r.changed { self.sc.reset(); }
        if r.cancel { self.q.set(""); ui.inp.focus = 0; }
        let cats: Vec<(Option<Cat>, &str, Ic)> = std::iter::once((None, "Все программы", Ic::Apps)).chain(Cat::ALL.iter().map(|c| (Some(*c), c.title(), c.icon()))).collect();
        let (sx, sw, ih, step, top) = (14.0, SIDE - 28.0, 42.0, 45.0, 118.0);
        let sel = cats.iter().position(|c| c.0 == self.cat).unwrap_or(0);
        let ty = ui.anim(0x57DE, sel as f32 * step, 0.06) + top;
        ui.c.rrect(sx, ty, sw, ih, 13.0, p.glow);
        for (i, (c, name, ic)) in cats.iter().enumerate() {
            let y = top + i as f32 * step;
            let on = *c == self.cat;
            let hov = ui.hover(sx, y, sw, ih);
            if hov && !on { ui.c.rrect(sx, y, sw, ih, 13.0, p.side_in); ui.cursor(Cursor::Hand); }
            icon(ui.c, *ic, sx + 14.0, y + 11.0, 20.0, if on { p.on_accent } else { p.muted });
            ui.c.text(if on { F::Extra } else { F::Bold }, 14.5, sx + 46.0, y + 26.5, if on { p.on_accent } else { p.ink }, name);
            if ui.clicked(sx, y, sw, ih) && !on { self.cat = *c; self.sc.reset(); self.shown_at = host::now(); }
        }
        // Mimi внизу
        let img = art::get(art::Pose::Happy);
        let mh = 150.0;
        let mw = mh * img.w() as f32 / img.h() as f32;
        if ui.h - mh - 16.0 > top + cats.len() as f32 * step + 20.0 {
            ui.c.image(&img, (SIDE - mw) / 2.0, ui.h - mh, mw, mh, 1.0);
        }
        ui.p = base;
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
        // значок: у установленной — настоящий, иначе цветная плитка с буквой
        let exe = have.clone().unwrap_or_default();
        let real = if !exe.is_empty() { self.ld.get(&exe, 64, false) } else { None };
        match real {
            Some(img) => { ui.c.rrect(x + 18.0, y + 18.0, 52.0, 52.0, 14.0, p.chip); ui.c.image(&img, x + 26.0, y + 26.0, 36.0, 36.0, 1.0); }
            None => tile(ui.c, e, x + 18.0, y + 18.0, 52.0),
        }
        ui.c.text_fit(F::Extra, 16.0, x + 84.0, y + 40.0, w - 100.0, p.ink, e.name);
        ui.c.text_fit(F::Semi, 12.5, x + 84.0, y + 60.0, w - 100.0, p.muted, e.cat.title());
        let lines = ui.c.wrap(F::Medium, 13.5, e.desc, w - 36.0);
        for (j, l) in lines.iter().take(2).enumerate() { ui.c.text(F::Medium, 13.5, x + 18.0, y + 96.0 + j as f32 * 19.0, p.muted, l); }
        let by = y + h - 54.0;
        let bw = w - 36.0;
        match &job {
            Job::Resolving | Job::Downloading(..) => {
                let (frac, label) = match job { Job::Downloading(g, Some(t)) if t > 0 => (g as f32 / t as f32, format!("Скачиваю… {} из {}", fmt_mb(g), fmt_mb(t))), Job::Downloading(g, _) => (0.0, format!("Скачиваю… {}", fmt_mb(g))), _ => (0.0, "Ищу последнюю версию…".into()) };
                ui.c.text_fit(F::Semi, 12.5, x + 18.0, by + 10.0, bw - 30.0, p.ink, &label);
                if frac > 0.0 { progress(ui.c, x + 18.0, by + 22.0, bw - 34.0, 8.0, frac, p.line, p.accent); }
                else {
                    // бегущая полоска, пока размер неизвестен
                    let t = (host::now() * 0.8).fract() as f32;
                    ui.c.rrect(x + 18.0, by + 22.0, bw - 34.0, 8.0, 4.0, p.line);
                    ui.c.push_clip(x + 18.0, by + 22.0, bw - 34.0, 8.0);
                    ui.c.rrect(x + 18.0 + (bw - 34.0) * (t * 1.4 - 0.4), by + 22.0, (bw - 34.0) * 0.4, 8.0, 4.0, p.accent);
                    ui.c.pop_clip();
                }
                if icon_button(ui, x + w - 46.0, by + 8.0, 30.0, Ic::Close, p.muted) { if let Ok(s) = self.sh.lock() { s.cancel[i].store(true, Ordering::Relaxed); } }
                ui.animate();
            }
            Job::Installing => {
                ui.c.text(F::Semi, 13.0, x + 18.0, by + 24.0, p.ink, if matches!(e.kind, Kind::Exe(a, _) if a.is_empty()) { "Открыт установщик программы" } else { "Устанавливаю…" });
                let t = host::now() as f32;
                for d in 0..3 { ui.c.circle(x + w - 60.0 + d as f32 * 12.0, by + 20.0, 3.5, p.accent.a((120.0 + 135.0 * ((t * 4.0 - d as f32 * 0.6).sin() * 0.5 + 0.5)) as u8)); }
                ui.animate();
            }
            _ => {
                if let Job::Failed(er) = &job { ui.c.text_fit(F::Semi, 12.0, x + 18.0, by - 6.0, bw, p.danger, er); }
                if have.is_some() {
                    let can_open = !exe.is_empty();
                    badge(ui.c, x + 18.0, by + 9.0, "Установлено", p.ok.a(40), p.ok);
                    if can_open && button(ui, x + w - 18.0 - 110.0, by + 2.0, 110.0, 36.0, "Открыть", Btn::Soft) { shell_open(&exe, None, None, None); }
                } else {
                    let label = if matches!(job, Job::Failed(_)) { "Ещё раз" } else { "Установить" };
                    if button(ui, x + w - 18.0 - 130.0, by + 2.0, 130.0, 36.0, label, Btn::Primary) {
                        let sh = self.sh.clone();
                        let hw = self.hwnd as isize;
                        std::thread::spawn(move || install_thread(i, sh, hw));
                    }
                    if !e.note.is_empty() { ui.c.text_fit(F::Medium, 12.0, x + 18.0, by + 24.0, bw - 150.0, p.faint, e.note); }
                }
            }
        }
    }
}

impl View for Store {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.clear(p.bg);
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
        let title = if !q.is_empty() { "Поиск".to_string() } else { self.cat.map(|c| c.title().to_string()).unwrap_or_else(|| "Все программы".into()) };
        let img = art::get(art::Pose::Hello);
        let mh = 138.0;
        let mw = mh * img.w() as f32 / img.h() as f32;
        ui.c.rrect(x, y + 14.0, w, 116.0, 26.0, p.hero);
        ui.c.text_fit(F::Extra, 30.0, x + 26.0, y + 72.0, w - mw - 80.0, p.on_hero, &title);
        ui.c.text_fit(F::Semi, 14.5, x + 26.0, y + 99.0, w - mw - 80.0, p.on_hero.mix(p.hero, 0.18), "Скачиваю с сайтов разработчиков и ставлю сама. Обычно это минута-две.");
        ui.c.image(&img, x + w - mw - 26.0, y + 130.0 - mh, mw, mh, 1.0);
        y += 150.0;
        let list: Vec<usize> = (0..CATALOG.len()).filter(|&i| {
            let e = &CATALOG[i];
            if !q.is_empty() { return format!("{} {} {}", e.name, e.desc, e.kw).to_lowercase().contains(&q) || crate::shell::search::score(&e.name.to_lowercase(), &q) > 0; }
            self.cat.map(|c| c == e.cat).unwrap_or(true)
        }).collect();
        if list.is_empty() {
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
            let chh = 196.0;
            for (n, &i) in list.iter().enumerate() {
                let tx = x + (n % cols) as f32 * (cwid + 16.0);
                let ty = y + (n / cols) as f32 * (chh + 16.0);
                if ty > ui.h + 20.0 || ty + chh < cy - 20.0 { continue; }
                // карточки проявляются по очереди
                self.card(ui, i, tx, ty, cwid, chh);
                let age = (host::now() - self.shown_at) as f32;
                let kk = host::ease_out(((age - 0.05 - n as f32 * 0.03) / 0.22).clamp(0.0, 1.0));
                if kk < 1.0 { ui.c.rect(tx - 2.0, ty - 4.0, cwid + 4.0, chh + 8.0, p.bg.a(((1.0 - kk) * 255.0) as u8)); ui.animate(); }
            }
            y += list.len().div_ceil(cols) as f32 * (chh + 16.0);
        }
        scroll_end(ui, 0x57C0, &mut self.sc, cx, cy, cw, ch, y + off - cy + 16.0);
        if ui.key_mod(0x46, true, false) { ui.inp.focus = 0x5704; }
        if ui.inp.focus == 0 && ui.key(VK_ESCAPE) { unsafe { PostMessageW(ui.hwnd, WM_CLOSE, 0, 0); } }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id != 1 { return false; }
        // после установки (и если поставили мимо магазина) обновить отметки
        let busy = self.sh.lock().map(|s| s.jobs.iter().any(|j| matches!(j, Job::Installing | Job::Done))).unwrap_or(false);
        if busy || host::now() - self.shown_at > 2.0 {
            let n = scan();
            if n != self.have {
                self.have = n;
                if let Ok(mut s) = self.sh.lock() { for (i, j) in s.jobs.iter_mut().enumerate() { if *j == Job::Done && self.have[i].is_some() { *j = Job::Idle; } } }
                return true;
            }
        }
        false
    }

    fn message(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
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
