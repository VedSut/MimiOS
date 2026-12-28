//! Каталог приложений: ярлыки меню «Пуск», встроенные программы, закреплённые, запуск и значки.

use crate::gfx::{Canvas, Rgba, F};
use crate::icons::Loader;
use crate::util::*;
use crate::widgets::{icon, Ic};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MimiApp { Files, Settings, Monitor, Store, Terminal, Care }

impl MimiApp {
    pub fn key(self) -> &'static str {
        match self { MimiApp::Files => "mimi:files", MimiApp::Settings => "mimi:settings", MimiApp::Monitor => "mimi:monitor", MimiApp::Store => "mimi:store", MimiApp::Terminal => "mimi:terminal", MimiApp::Care => "mimi:care" }
    }
    pub fn class(self) -> &'static str {
        match self { MimiApp::Files => "MimiFiles", MimiApp::Settings => "MimiSettings", MimiApp::Monitor => "MimiMonitor", MimiApp::Store => "MimiStore", MimiApp::Terminal => "MimiTerminal", MimiApp::Care => "MimiCare" }
    }
    pub fn arg(self) -> &'static str {
        match self { MimiApp::Files => "--files", MimiApp::Settings => "--settings", MimiApp::Monitor => "--monitor", MimiApp::Store => "--store", MimiApp::Terminal => "--terminal", MimiApp::Care => "--care" }
    }
    pub fn name(self) -> &'static str {
        match self { MimiApp::Files => "Mimi Files", MimiApp::Settings => "Mimi Settings", MimiApp::Monitor => "Mimi Monitor", MimiApp::Store => "Mimi Store", MimiApp::Terminal => "Mimi Terminal", MimiApp::Care => "Mimi Care" }
    }
    pub fn from_class(c: &str) -> Option<MimiApp> {
        [MimiApp::Files, MimiApp::Settings, MimiApp::Monitor, MimiApp::Store, MimiApp::Terminal, MimiApp::Care].into_iter().find(|m| m.class() == c)
    }
    pub fn from_key(k: &str) -> Option<MimiApp> {
        [MimiApp::Files, MimiApp::Settings, MimiApp::Monitor, MimiApp::Store, MimiApp::Terminal, MimiApp::Care].into_iter().find(|m| m.key() == k)
    }
}

#[derive(Clone, Debug)]
pub enum IconSrc { Shell(String), Mimi(MimiApp), Glyph(Ic), Builtin(&'static str) }

#[derive(Clone, Debug)]
pub enum Launch { Path(String), Exe(String, String), Mimi(MimiApp) }

#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    pub key: String,
    pub launch: Launch,
    pub icon: IconSrc,
    pub kw: String,
    pub system: bool,
    /// у ярлыка есть параметры запуска
    pub has_args: bool,
}

/// ключ приложения по пути exe
pub fn exe_key(p: &str) -> String { p.to_lowercase().replace('/', "\\") }

fn sys32(n: &str) -> String { windir().join("System32").join(n).to_string_lossy().to_string() }

pub(super) fn builtins() -> Vec<App> {
    let mut v = Vec::new();
    for m in [MimiApp::Files, MimiApp::Settings, MimiApp::Monitor, MimiApp::Store, MimiApp::Terminal, MimiApp::Care] {
        let kw = match m {
            MimiApp::Files => "файлы проводник explorer папки files менеджер",
            MimiApp::Settings => "параметры настройки settings панель управления",
            MimiApp::Monitor => "диспетчер задач процессы task manager монитор",
            MimiApp::Store => "магазин store программы установить скачать браузер игры",
            MimiApp::Terminal => "терминал консоль командная строка powershell cmd wt",
            MimiApp::Care => "забота уровень наряды неделя телефон место диск тормозит care",
        };
        v.push(App { name: m.name().into(), key: m.key().into(), launch: Launch::Mimi(m), icon: IconSrc::Mimi(m), kw: kw.into(), system: false, has_args: false });
    }
    let mut add = |name: &str, exe: String, args: &str, kw: &str| {
        if Path::new(&exe).exists() {
            v.push(App { name: name.into(), key: exe_key(&exe), launch: Launch::Exe(exe.clone(), args.into()), icon: IconSrc::Shell(exe), kw: kw.into(), system: true, has_args: false });
        }
    };
    add("Блокнот", sys32("notepad.exe"), "", "notepad текст");
    add("Paint", sys32("mspaint.exe"), "", "рисовать картинки");
    add("Командная строка", sys32("cmd.exe"), "", "cmd консоль терминал");
    add("PowerShell", sys32(r"WindowsPowerShell\v1.0\powershell.exe"), "", "терминал консоль ps");
    add("Панель управления", sys32("control.exe"), "", "control panel параметры");
    add("Редактор реестра", windir().join("regedit.exe").to_string_lossy().to_string(), "", "regedit реестр");
    add("Ножницы", sys32("SnippingTool.exe"), "", "скриншот снимок экрана");
    add("Экранная клавиатура", sys32("osk.exe"), "", "клавиатура osk");
    add("Подключение к удалённому рабочему столу", sys32("mstsc.exe"), "", "rdp удалённый");
    v
}

/// путь цели ярлыка .lnk
pub fn lnk_target(p: &Path) -> Option<(String, bool)> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    // без COM ярлык молча остаётся без цели, а зовут отсюда и простые фоновые потоки
    com();
    unsafe {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = sl.cast().ok()?;
        let w = wide(&p.to_string_lossy());
        pf.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        sl.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
        let s = from_wide(&buf);
        let mut args = [0u16; 512];
        let has_args = sl.GetArguments(&mut args).is_ok() && !from_wide(&args).trim().is_empty();
        if s.is_empty() { None } else { Some((expand_env(&s), has_args)) }
    }
}

fn scan(dir: &Path, depth: u32, out: &mut Vec<App>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 4 { scan(&p, depth + 1, out); }
            continue;
        }
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ext != "lnk" && ext != "url" && ext != "exe" { continue; }
        let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let ln = name.to_lowercase();
        if ln.contains("uninstall") || ln.contains("удалить") || ln.contains("удаление") || ln == "desktop" || ln.starts_with("readme") || ln.contains("справка") || ln.contains(" help") { continue; }
        let (target, has_args) = match if ext == "lnk" { lnk_target(&p) } else { None } { Some((t, a)) => (Some(t), a), None => (None, false) };
        if let Some(t) = &target {
            let tl = t.to_lowercase();
            if tl.ends_with(".txt") || tl.ends_with(".chm") || tl.ends_with(".pdf") || tl.ends_with(".html") || tl.ends_with(".htm") || tl.contains("unins") { continue; }
        }
        let key = target.as_deref().map(exe_key).unwrap_or_else(|| exe_key(&p.to_string_lossy()));
        let folder = p.parent().and_then(|f| f.file_name()).map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        let system = folder.contains("administrative") || folder.contains("администрир") || folder.contains("system tools") || folder.contains("служебные") || folder.contains("accessibility") || folder.contains("специальные");
        out.push(App {
            name,
            key,
            launch: Launch::Path(p.to_string_lossy().to_string()),
            icon: IconSrc::Shell(p.to_string_lossy().to_string()),
            kw: folder,
            system,
            has_args,
        });
    }
}

pub fn catalog() -> Vec<App> {
    let mut v = builtins();
    let mut found = Vec::new();
    let pd = PathBuf::from(env("ProgramData")).join(r"Microsoft\Windows\Start Menu\Programs");
    let ad = PathBuf::from(env("APPDATA")).join(r"Microsoft\Windows\Start Menu\Programs");
    scan(&pd, 0, &mut found);
    scan(&ad, 0, &mut found);
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    for mut a in found {
        if v.iter().any(|b| same(&b.name, &a.name)) { continue; }
        if v.iter().any(|b| b.key == a.key) {
            // та же программа с другими параметрами (веб-приложения браузера, консоли разработчика) —
            // отдельная запись, ключ — сам ярлык
            let Launch::Path(p) = &a.launch else { continue };
            if !a.has_args { continue; }
            a.key = exe_key(p);
        }
        v.push(a);
    }
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

/// командная строка и PowerShell открываются в Mimi Terminal
fn console(a: &App) -> Option<bool> {
    let Launch::Exe(e, args) = &a.launch else { return None };
    if !args.is_empty() { return None; }
    let e = e.to_lowercase();
    if e.ends_with("\\cmd.exe") { Some(true) } else if e.ends_with("\\powershell.exe") { Some(false) } else { None }
}

pub fn launch(a: &App) {
    if let Some(cmd) = console(a) { crate::term::open(if cmd { &["cmd"] } else { &[] }); return; }
    match &a.launch {
        Launch::Path(p) => { shell_open(p, None, None, None); }
        Launch::Exe(e, args) => { shell_open(e, if args.is_empty() { None } else { Some(args) }, None, Some(&home().to_string_lossy())); }
        Launch::Mimi(m) => { spawn_mimi(&[m.arg()]); }
    }
}

pub fn launch_admin(a: &App) {
    if let Some(cmd) = console(a) { crate::term::open_admin(cmd); return; }
    match &a.launch {
        Launch::Path(p) => { shell_open(p, None, Some("runas"), None); }
        Launch::Exe(e, args) => { shell_open(e, if args.is_empty() { None } else { Some(args) }, Some("runas"), None); }
        Launch::Mimi(m) => { shell_open(&mimi_exe().to_string_lossy(), Some(m.arg()), Some("runas"), None); }
    }
}

// ------------------------------------------------------------------ закреплённые

pub fn default_dock(apps: &[App]) -> Vec<String> {
    let mut v = vec!["mimi:files".to_string()];
    if let Some(ff) = apps.iter().find(|a| a.key.ends_with("firefox.exe")) { v.push(ff.key.clone()); }
    v.push("mimi:store".into());
    v.push("mimi:settings".into());
    v
}

pub fn default_start(apps: &[App]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let want = ["firefox.exe", "mimi:files", "mimi:settings", "mimi:store", "mimi:monitor", "notepad.exe", "7zfm.exe", "mimi:terminal", "mspaint.exe", "control.exe"];
    for w in want {
        if let Some(a) = apps.iter().find(|a| a.key.ends_with(w)) { if !v.contains(&a.key) { v.push(a.key.clone()); } }
    }
    v
}

pub fn load_pins(name: &str, apps: &[App], default: fn(&[App]) -> Vec<String>) -> Vec<String> {
    let v = reg_multi(HKCU, MIMI_KEY, name);
    if v.is_empty() && setting(&format!("{name}Set")).is_none() { default(apps) } else { v }
}

pub fn save_pins(name: &str, v: &[String]) {
    reg_set_multi(HKCU, MIMI_KEY, name, v);
    set_setting(&format!("{name}Set"), "1");
}

// ------------------------------------------------------------------ значки

/// значок приложения MimiOS: цветная плитка с символом
pub fn mimi_tile(c: &mut Canvas, m: MimiApp, x: f32, y: f32, s: f32) {
    let (bg, ic, fg) = match m {
        MimiApp::Files => (Rgba::rgb(241, 160, 186), Ic::Folder, Rgba::rgb(74, 47, 40)),
        MimiApp::Settings => (Rgba::rgb(247, 232, 224), Ic::Sliders, Rgba::rgb(74, 47, 40)),
        MimiApp::Monitor => (Rgba::rgb(203, 70, 115), Ic::Task, Rgba::rgb(255, 255, 255)),
        MimiApp::Store => (Rgba::rgb(240, 184, 96), Ic::Download, Rgba::rgb(74, 47, 40)),
        MimiApp::Terminal => (Rgba::rgb(150, 208, 186), Ic::Terminal, Rgba::rgb(74, 47, 40)),
        MimiApp::Care => (Rgba::rgb(186, 160, 226), Ic::Heart, Rgba::rgb(74, 47, 40)),
    };
    c.rrect(x + s * 0.06, y + s * 0.06, s * 0.88, s * 0.88, s * 0.26, bg);
    let is = s * 0.52;
    icon(c, ic, x + (s - is) / 2.0, y + (s - is) / 2.0, is, fg);
}

pub fn draw_icon(c: &mut Canvas, ld: &mut Loader, src: &IconSrc, name: &str, x: f32, y: f32, s: f32, p: &crate::gfx::Pal) {
    match src {
        IconSrc::Mimi(m) => mimi_tile(c, *m, x, y, s),
        IconSrc::Glyph(ic) => {
            c.rrect(x + s * 0.06, y + s * 0.06, s * 0.88, s * 0.88, s * 0.26, p.chip);
            let is = s * 0.55;
            icon(c, *ic, x + (s - is) / 2.0, y + (s - is) / 2.0, is, p.accent);
        }
        IconSrc::Builtin(n) => {
            if let Some(img) = crate::icons::builtin(n) { c.image(&img, x, y, s, s, 1.0); }
        }
        IconSrc::Shell(path) => {
            // не меньше 60 dp: в доке значок увеличивается под курсором, и картинка не должна подменяться на ходу
            let px = ((s.max(60.0) * c.s) as u32).next_power_of_two().clamp(32, 256);
            match ld.get(path, px, false) {
                Some(img) => {
                    // у программ разные поля вокруг рисунка: приводим видимую часть к размеру плиток Mimi
                    let (cx, cy, part) = ld.content(path, px);
                    let k = (0.88 / part).min(1.15);
                    let d = s * k;
                    c.image(&img, x + s / 2.0 - d * cx, y + s / 2.0 - d * cy, d, d, 1.0)
                }
                None => {
                    c.rrect(x + s * 0.1, y + s * 0.1, s * 0.8, s * 0.8, s * 0.24, p.chip);
                    let ch: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                    c.text_center(F::Extra, s * 0.4, x + s / 2.0, y + s * 0.64, p.accent, &ch);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// поток, в котором COM никто не готовил: ярлык там молча оставался без цели
    #[test]
    fn shortcuts_open_in_any_thread() {
        let menu = std::path::PathBuf::from(super::env("ProgramData")).join(r"Microsoft\Windows\Start Menu\Programs");
        let v = std::thread::spawn(move || { let mut v = Vec::new(); super::scan(&menu, 0, &mut v); v }).join().unwrap();
        assert!(v.iter().any(|a| a.key.ends_with(".exe")), "{v:?}");
    }
}
