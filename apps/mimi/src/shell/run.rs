//! «Выполнить» (Win+R): программа, папка, сайт или команда, с подсказками и историей.

use crate::art::{self, Pose};
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::Loader;
use crate::util::*;
use crate::widgets::*;
use std::cell::Cell;
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::*;

const W: f32 = 660.0;
const PAD: f32 = 30.0;
const ROW: f32 = 50.0;
const MAX: usize = 6;
const FID: u64 = 0x5275_6E21;

/// что умеет Windows по короткому имени
const KNOWN: &[(&str, &str, Ic)] = &[
    ("cmd", "Командная строка", Ic::Terminal), ("powershell", "PowerShell", Ic::Terminal), ("regedit", "Редактор реестра", Ic::Puzzle),
    ("msconfig", "Загрузка системы и службы при старте", Ic::Rocket), ("services.msc", "Службы Windows", Ic::Gear), ("devmgmt.msc", "Диспетчер устройств", Ic::Usb),
    ("diskmgmt.msc", "Управление дисками", Ic::Disk), ("control", "Панель управления", Ic::Sliders), ("ncpa.cpl", "Сетевые подключения", Ic::Net),
    ("appwiz.cpl", "Удаление программ и компоненты", Ic::Trash), ("sysdm.cpl", "Свойства системы и имя компьютера", Ic::Info), ("mmsys.cpl", "Устройства звука", Ic::Speaker(3)),
    ("main.cpl", "Свойства мыши", Ic::Desktop), ("powercfg.cpl", "Схемы питания", Ic::Power), ("inetcpl.cpl", "Свойства браузера и прокси", Ic::Globe),
    ("timedate.cpl", "Дата и время", Ic::Clock), ("desk.cpl", "Параметры экрана", Ic::Display), ("firewall.cpl", "Брандмауэр", Ic::Shield),
    ("taskmgr", "Mimi Monitor: процессы и нагрузка", Ic::Task), ("resmon", "Монитор ресурсов", Ic::Cpu), ("perfmon", "Счётчики производительности", Ic::Cpu),
    ("dxdiag", "Проверка DirectX и видеокарты", Ic::Display), ("msinfo32", "Подробные сведения о компьютере", Ic::Info), ("winver", "Версия Windows", Ic::Info),
    ("eventvwr.msc", "Журнал событий", Ic::List), ("taskschd.msc", "Планировщик заданий", Ic::Calendar), ("compmgmt.msc", "Управление компьютером", Ic::Gear),
    ("gpedit.msc", "Групповые политики", Ic::Shield), ("secpol.msc", "Политики безопасности", Ic::Lock), ("lusrmgr.msc", "Пользователи и группы", Ic::User),
    ("notepad", "Блокнот", Ic::Doc), ("mspaint", "Paint", Ic::Palette), ("calc", "Калькулятор", Ic::Calc), ("mstsc", "Удалённый рабочий стол", Ic::Desktop),
    ("cleanmgr", "Очистка диска", Ic::Trash), ("charmap", "Таблица символов", Ic::Keyboard), ("osk", "Экранная клавиатура", Ic::Keyboard), ("magnify", "Лупа", Ic::Search),
    ("optionalfeatures", "Компоненты Windows", Ic::Puzzle), ("%temp%", "Временные файлы", Ic::Folder), ("%appdata%", "Данные программ", Ic::Folder),
    ("shell:startup", "Папка автозагрузки", Ic::Rocket), ("ipconfig /all", "Адреса сети, в терминале", Ic::Net), ("ping 1.1.1.1", "Проверить интернет, в терминале", Ic::Globe),
    ("sfc /scannow", "Проверить файлы Windows, от администратора", Ic::Shield),
];

#[derive(Clone)]
enum Pic { Glyph(Ic), File(String) }

#[derive(Clone)]
struct Sug { run: String, title: String, sub: String, pic: Pic }

pub struct RunBox { q: TextEdit, typed: String, list: Vec<Sug>, sel: Option<usize>, admin: bool, err: Option<String>, shown_at: f64, h: f32, ld: Loader }

thread_local! { static WND: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

/// номер последнего запроса подсказок и готовый ответ
static ASK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ANSWER: Mutex<Option<(u64, Vec<Sug>)>> = Mutex::new(None);

/// подсказки ищутся в стороне: диск и реестр не задерживают буквы
fn ask(q: &str) {
    use std::sync::atomic::Ordering::SeqCst;
    let n = ASK.fetch_add(1, SeqCst) + 1;
    let (q, h, apps) = (q.to_string(), WND.with(|w| w.get()) as isize, app_paths());
    std::thread::spawn(move || {
        // печатают дальше — ответ уже не нужен
        std::thread::sleep(std::time::Duration::from_millis(15));
        if ASK.load(SeqCst) != n { return; }
        let v = suggest(&q, &apps);
        if ASK.load(SeqCst) != n { return; }
        if let Ok(mut a) = ANSWER.lock() { *a = Some((n, v)); }
        host::redraw(h as HWND);
    });
}

fn app_paths() -> Vec<(String, String)> {
    super::with(|s| s.apps.iter().filter_map(|a| if let super::apps::Launch::Path(p) = &a.launch { Some((a.name.clone(), p.clone())) } else { None }).collect())
}

/// имена программ из папок PATH: собираются один раз в стороне
fn path_exes() -> &'static Mutex<Vec<(String, String)>> {
    static P: OnceLock<Mutex<Vec<(String, String)>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(Vec::new()))
}

fn scan_path() {
    std::thread::spawn(|| {
        let mut v: Vec<(String, String)> = Vec::new();
        for d in env("PATH").split(';').filter(|d| !d.trim().is_empty()) {
            let Ok(rd) = std::fs::read_dir(expand_env(d.trim())) else { continue };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                let l = n.to_lowercase();
                if [".exe", ".cmd", ".bat"].iter().any(|x| l.ends_with(x)) && !v.iter().any(|x| x.0 == l) { v.push((l, e.path().to_string_lossy().to_string())); }
            }
        }
        if let Ok(mut g) = path_exes().lock() { *g = v; }
    });
}

pub fn create() {
    let mut sp = Spec::layered("MimiRun");
    sp.noactivate = false;
    let h = host::create(sp, Box::new(RunBox { q: TextEdit::default(), typed: String::new(), list: Vec::new(), sel: None, admin: false, err: None, shown_at: 0.0, h: 0.0, ld: Loader::new(std::ptr::null_mut()) }));
    WND.with(|w| w.set(h));
    scan_path();
}

fn with_r<R>(f: impl FnOnce(&mut RunBox) -> R) -> Option<R> { host::with_view(WND.with(|w| w.get()), |v| f(unsafe { &mut *(v as *mut dyn View as *mut RunBox) })) }

fn hide() { host::hide(WND.with(|w| w.get())); }

pub fn toggle() {
    let h = WND.with(|w| w.get());
    if host::visible(h) { hide(); return; }
    super::start::hide();
    super::popup::close();
    scan_path();
    let last = history().into_iter().next().unwrap_or_default();
    with_r(|r| {
        // как в Windows: последняя команда уже выделена, Enter повторит её
        r.q = TextEdit::new(&last);
        r.q.select_all();
        r.typed.clear();
        r.sel = None;
        r.admin = false;
        r.err = None;
        r.shown_at = host::now();
        r.h = 0.0;
        ASK.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        r.list = suggest("", &[]);
    });
    let s = host::dpi_scale(h);
    let m = primary_monitor();
    let (w, hh) = (((W + PAD * 2.0) * s) as i32, ((176.0 + ROW * MAX as f32 + 16.0 + PAD * 2.0) * s) as i32);
    host::place_entering(h, m.left + (m.right - m.left - w) / 2, m.top + ((m.bottom - m.top) as f32 * 0.2) as i32, w, hh);
    host::show_enter(h, 0.2, -16.0);
}

fn history() -> Vec<String> { reg_multi(HKCU, MIMI_KEY, "RunHistory") }

fn remember(t: &str) {
    let mut v = history();
    v.retain(|x| !x.eq_ignore_ascii_case(t));
    v.insert(0, t.to_string());
    v.truncate(24);
    reg_set_multi(HKCU, MIMI_KEY, "RunHistory", &v);
}

fn is_url(t: &str) -> bool {
    let l = t.to_lowercase();
    if l.starts_with("http://") || l.starts_with("https://") || l.starts_with("www.") { return true; }
    let host = l.split('/').next().unwrap_or("");
    !l.contains([' ', '\\']) && [".ru", ".com", ".org", ".net", ".io", ".dev", ".tv", ".gg", ".me", ".ua", ".by", ".kz", ".рф"].iter().any(|z| host.ends_with(z) && host.len() > z.len())
}

fn describe(t: &str) -> (String, Pic) {
    let l = t.to_lowercase();
    if let Some(k) = KNOWN.iter().find(|k| k.0 == l) { return (k.1.to_string(), Pic::Glyph(k.2)); }
    if is_url(t) { return ("Открыть сайт".into(), Pic::Glyph(Ic::Globe)); }
    let e = expand_env(t);
    let p = std::path::Path::new(&e);
    if p.is_dir() { return ("Папка".into(), Pic::Glyph(Ic::Folder)); }
    if p.is_file() { return (p.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(), Pic::File(e.clone())); }
    ("Запускали раньше".into(), Pic::Glyph(Ic::Clock))
}

fn suggest(q: &str, apps: &[(String, String)]) -> Vec<Sug> {
    let mut v: Vec<Sug> = Vec::new();
    let ql = q.trim().to_lowercase();
    let mut push = |s: Sug| if v.len() < MAX && !v.iter().any(|x| x.run.eq_ignore_ascii_case(&s.run)) { v.push(s) };
    let hist = history();
    if ql.is_empty() {
        for h in hist.iter().take(4) { let (sub, pic) = describe(h); push(Sug { run: h.clone(), title: h.clone(), sub, pic }); }
        for k in KNOWN { push(Sug { run: k.0.into(), title: k.0.into(), sub: k.1.into(), pic: Pic::Glyph(k.2) }); }
        return v;
    }
    // путь: содержимое папки
    if q.contains('\\') || q.contains(":/") {
        let e = expand_env(q.trim_matches('"')).replace('/', "\\");
        if let Some(i) = e.rfind('\\') {
            let (dir, tail) = (e[..=i].to_string(), e[i + 1..].to_lowercase());
            if let Ok(rd) = std::fs::read_dir(&dir) {
                let mut f: Vec<(bool, String)> = rd.flatten().map(|x| (x.path().is_dir(), x.file_name().to_string_lossy().to_string())).filter(|x| x.1.to_lowercase().starts_with(&tail)).collect();
                f.sort_by_key(|x| (!x.0, x.1.to_lowercase()));
                for (d, n) in f { let p = format!("{dir}{n}"); push(Sug { run: if d { format!("{p}\\") } else { p.clone() }, title: n, sub: if d { "Папка".into() } else { dir.clone() }, pic: if d { Pic::Glyph(Ic::Folder) } else { Pic::File(p) } }); }
            }
        }
        return v;
    }
    for h in hist.iter().filter(|h| h.to_lowercase().starts_with(&ql)).take(2) { let (sub, pic) = describe(h); push(Sug { run: h.clone(), title: h.clone(), sub, pic }); }
    if is_url(q.trim()) { push(Sug { run: q.trim().into(), title: q.trim().into(), sub: "Открыть сайт".into(), pic: Pic::Glyph(Ic::Globe) }); }
    let alt = super::search::swap_layout(&ql);
    let mut k: Vec<(i32, usize)> = KNOWN.iter().enumerate().map(|(i, k)| {
        let d = k.1.to_lowercase();
        let sc = |q: &str| super::search::score(k.0, q).max(super::search::score(&d, q) * 3 / 4);
        (sc(&ql).max(sc(&alt)), i)
    }).filter(|x| x.0 > 0).collect();
    k.sort_by_key(|x| (-x.0, x.1));
    for (_, i) in k.into_iter().take(4) { let k = &KNOWN[i]; push(Sug { run: k.0.into(), title: k.0.into(), sub: k.1.into(), pic: Pic::Glyph(k.2) }); }
    if let Ok(g) = path_exes().lock() {
        for (n, p) in g.iter().filter(|x| x.0.starts_with(&ql)).take(MAX) {
            let short = n.trim_end_matches(".exe").to_string();
            if KNOWN.iter().any(|k| k.0 == short) { continue; }
            push(Sug { run: short.clone(), title: short, sub: p.clone(), pic: Pic::File(p.clone()) });
        }
    }
    for (name, p) in apps.iter().filter(|a| super::search::score(&a.0.to_lowercase(), &ql) >= 70) { push(Sug { run: p.clone(), title: name.clone(), sub: "Программа из Пуска".into(), pic: Pic::File(p.clone()) }); }
    v
}

/// полный путь программы по имени
fn find_exe(n: &str) -> Option<String> {
    let l = n.to_lowercase();
    let p = std::path::Path::new(n);
    if p.is_file() { return Some(n.to_string()); }
    if l.contains('\\') { return None; }
    let g = path_exes().lock().ok()?;
    [l.clone(), format!("{l}.exe"), format!("{l}.cmd"), format!("{l}.bat")].iter().find_map(|w| g.iter().find(|x| x.0 == *w).map(|x| x.1.clone()))
}

/// консольная ли программа: такие открываем в Mimi Terminal, чтобы вывод не исчез вместе с окном
fn is_console(p: &str) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let l = p.to_lowercase();
    if l.ends_with(".cmd") || l.ends_with(".bat") { return true; }
    if !l.ends_with(".exe") { return false; }
    let r = (|| -> std::io::Result<u16> {
        let mut f = std::fs::File::open(p)?;
        let mut b = [0u8; 4];
        f.seek(SeekFrom::Start(0x3C))?;
        f.read_exact(&mut b)?;
        f.seek(SeekFrom::Start(u32::from_le_bytes(b) as u64 + 24 + 68))?;
        let mut s = [0u8; 2];
        f.read_exact(&mut s)?;
        Ok(u16::from_le_bytes(s))
    })();
    matches!(r, Ok(3))
}

/// запустить; false — такого нет
pub fn execute(text: &str, admin: bool) -> bool {
    let raw = text.trim();
    let t = expand_env(raw);
    let l = t.to_lowercase();
    match l.trim_end_matches(".exe") {
        "cmd" => return if admin { crate::term::open_admin(true) } else { crate::term::open(&["cmd"]) },
        "powershell" | "wt" | "terminal" => return if admin { crate::term::open_admin(false) } else { crate::term::open(&[]) },
        "taskmgr" => return spawn_mimi(&["--monitor"]),
        "explorer" => return spawn_mimi(&["--files"]),
        _ => {}
    }
    if l.starts_with("ms-settings:") { return spawn_mimi(&["--settings"]); }
    let verb = if admin { Some("runas") } else { None };
    let whole = t.trim_matches('"');
    let p = std::path::Path::new(whole);
    if p.is_dir() { return spawn_mimi(&["--files", whole]); }
    if is_url(whole) && !p.exists() { return shell_open(&if whole.contains("://") { whole.to_string() } else { format!("https://{whole}") }, None, None, None); }
    let (exe, args) = crate::monitor::split_cmd(&t);
    let full = find_exe(&exe);
    if let Some(f) = &full {
        if is_console(f) {
            if admin || l.starts_with("sfc") || l.starts_with("dism") {
                return shell_open(&mimi_exe().to_string_lossy(), Some(&format!("--terminal --run {t}")), Some("runas"), None);
            }
            return crate::term::open(&["--run", &t]);
        }
    }
    let dir = home().to_string_lossy().to_string();
    shell_open(&exe, args.as_deref(), verb, Some(&dir)) || shell_open(whole, None, verb, Some(&dir))
}

impl RunBox {
    fn go(&mut self, admin: bool) {
        let t = self.q.text.trim().to_string();
        if t.is_empty() { return; }
        // запрос прав показывает своё окно: наше к этому времени уже не мешает
        if execute(&t, admin) { remember(&t); host::later(hide); }
        else if unsafe { GetLastError() } == ERROR_CANCELLED { host::later(hide); }
        else { self.err = Some(format!("Не нашла «{t}». Проверьте, как написано.")); }
    }
}

impl View for RunBox {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(hide); }

    fn frame(&mut self, ui: &mut Ui) {
        self.ld.set_hwnd(ui.hwnd);
        if let Some((n, v)) = ANSWER.lock().ok().and_then(|mut a| a.take()) {
            if n == ASK.load(std::sync::atomic::Ordering::SeqCst) { self.list = v; self.sel = None; }
        }
        let base = ui.p;
        let p = base.on_cocoa();
        let (bg, tray) = base.dock();
        let want = 158.0 + if self.err.is_some() { 30.0 } else { self.list.len() as f32 * ROW + if self.list.is_empty() { 0.0 } else { 14.0 } };
        if self.h == 0.0 { self.h = want; }
        let h = if host::reduced_motion() { want } else { ui.anim(0x48, want, 0.05) };
        let (x, y, w) = (PAD, PAD, W);
        ui.c.shadow(x, y, w, h, 30.0, 26.0, Rgba::rgb(20, 10, 8), 150);
        ui.c.rrect(x, y, w, h, 30.0, bg);
        ui.c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 29.5, 1.0, Rgba(255, 236, 228, 30));
        ui.p = p;
        ui.p.surface = tray;
        ui.p.hover = tray;
        // шапка
        ui.c.image(&art::get(if self.err.is_some() { Pose::Oops } else { Pose::Head }), x + 22.0, y + 18.0, 44.0, 44.0, 1.0);
        ui.c.text(F::Extra, 20.0, x + 78.0, y + 47.0, p.ink, "Что запустить?");
        // права администратора
        let label = "От администратора";
        let tw = ui.c.text_width(F::Bold, 13.0, label) + 46.0;
        let (ax, ay) = (x + w - 22.0 - tw, y + 23.0);
        let hov = ui.hover(ax, ay, tw, 34.0);
        if hov { ui.cursor(Cursor::Hand); }
        ui.c.rrect(ax, ay, tw, 34.0, 13.0, if self.admin { p.accent } else { tray });
        let ink = if self.admin { p.on_accent } else if hov { p.ink } else { p.muted };
        icon(ui.c, Ic::Shield, ax + 12.0, ay + 9.0, 16.0, ink);
        ui.c.text(F::Bold, 13.0, ax + 34.0, ay + 22.0, ink, label);
        if ui.clicked(ax, ay, tw, 34.0) { self.admin = !self.admin; }
        // строка
        ui.inp.focus = FID;
        let (sh, ct) = (ui.inp.shift, ui.inp.ctrl);
        let r = edit(ui, FID, &mut self.q, x + 22.0, y + 78.0, w - 44.0, 56.0, "Программа, папка, сайт или команда", Some(Ic::ChevRight));
        if r.changed {
            self.typed = self.q.text.clone();
            self.sel = None;
            self.err = None;
            ask(&self.typed);
        }
        let n = self.list.len();
        let mut pick = None;
        if r.down && n > 0 { pick = Some(self.sel.map(|s| (s + 1) % n).unwrap_or(0)); }
        if r.up && n > 0 { pick = Some(self.sel.map(|s| (s + n - 1) % n).unwrap_or(n - 1)); }
        if r.tab && n > 0 {
            let i = self.sel.unwrap_or(0);
            self.q.set(&self.list[i].run.clone());
            self.typed = self.q.text.clone();
            self.sel = None;
            ask(&self.typed);
        }
        if let Some(i) = pick { self.sel = Some(i); self.err = None; self.q.set(&self.list[i].run.clone()); }
        if r.submit { let a = self.admin || (sh && ct); self.go(a); }
        if r.cancel { host::later(hide); }
        // подсказки
        let mut run = None;
        if let Some(e) = &self.err {
            ui.c.text_fit(F::Bold, 14.5, x + 28.0, y + 160.0, w - 56.0, Rgba::rgb(255, 170, 160), e);
        } else {
            ui.c.push_clip(x, y, w, h - 8.0);
            for (i, s) in self.list.iter().enumerate() {
                let ry = y + 146.0 + i as f32 * ROW;
                let on = self.sel == Some(i);
                let hv = ui.hover(x + 14.0, ry, w - 28.0, ROW - 4.0);
                if on { ui.c.rrect(x + 14.0, ry, w - 28.0, ROW - 4.0, 15.0, p.accent); } else if hv { ui.c.rrect(x + 14.0, ry, w - 28.0, ROW - 4.0, 15.0, tray); ui.cursor(Cursor::Hand); }
                let (ink, mu) = if on { (p.on_accent, p.on_accent.a(190)) } else { (p.ink, p.muted) };
                match &s.pic {
                    Pic::Glyph(ic) => { ui.c.rrect(x + 24.0, ry + 7.0, 32.0, 32.0, 11.0, if on { p.on_accent.a(30) } else { tray }); icon(ui.c, *ic, x + 31.0, ry + 14.0, 18.0, if on { ink } else { p.accent }); }
                    Pic::File(f) => match self.ld.get(f, 64, false) { Some(img) => ui.c.image(&img, x + 26.0, ry + 9.0, 28.0, 28.0, 1.0), None => icon(ui.c, Ic::Doc, x + 31.0, ry + 14.0, 18.0, mu) },
                }
                let tw = ui.c.text_fit(F::Bold, 15.0, x + 70.0, ry + 28.5, 250.0, ink, &s.title);
                ui.c.text_fit(F::Semi, 13.5, x + 70.0 + tw + 14.0, ry + 28.0, w - 70.0 - tw - 14.0 - 34.0, mu, &s.sub);
                if ui.clicked(x + 14.0, ry, w - 28.0, ROW - 4.0) { run = Some(s.run.clone()); }
            }
            ui.c.pop_clip();
        }
        if let Some(t) = run {
            // папка из подсказки раскрывается, остальное запускается
            self.q.set(&t);
            if t.ends_with('\\') && self.typed.contains('\\') { self.typed = t; self.sel = None; ask(&self.typed); ui.animate(); } else { let a = self.admin; self.go(a); }
        }
        if ui.inp.pressed && !ui.inside(x, y, w, h) { host::later(hide); }
        ui.p = base;
    }

    fn activated(&mut self, _hwnd: HWND, active: bool) { if !active && host::now() - self.shown_at > 0.3 { host::later(hide); } }
}
