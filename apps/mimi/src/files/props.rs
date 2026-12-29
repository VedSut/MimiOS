//! Окно «Свойства» программы: чья она, какой версии, подписана ли, сколько занимает и где лежит.
//! У ярлыка ещё и его настройки: что и с какими параметрами запускать, рабочая папка, клавиши, вид окна, значок.
//! Разбирает чужие файлы, поэтому идёт отдельным процессом без прав администратора (`--props файл`).

use crate::gfx::F;
use crate::host::{self, Spec, Ui, View};
use crate::icons::Loader;
use crate::util::*;
use crate::widgets::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_DELETE, VK_ESCAPE, VK_TAB};

fn is_exe(p: &Path) -> bool { p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && p.is_file() }

/// программа, на которую ведёт ярлык, или она сама
fn program(p: &Path) -> Option<PathBuf> {
    if is_exe(p) { return Some(p.to_path_buf()); }
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) { return None; }
    crate::shell::apps::lnk_target(p).map(|t| PathBuf::from(t.0)).filter(|t| is_exe(t))
}

pub fn fits(p: &Path) -> bool { program(p).is_some() }

// ------------------------------------------------------------------ ярлык

/// настройки ярлыка; key — как в HOTKEYF: младший байт — клавиша, старший — Shift 1, Ctrl 2, Alt 4
#[derive(Clone, Default, PartialEq, Debug)]
struct Lnk { target: String, args: String, dir: String, note: String, icon: String, icon_no: i32, key: u16, show: i32, admin: bool }

type Com = (windows::Win32::UI::Shell::IShellLinkW, windows::Win32::System::Com::IPersistFile);

fn open_link(p: &Path) -> windows::core::Result<Com> {
    use windows::core::Interface;
    use windows::Win32::System::Com::*;
    com();
    unsafe {
        let l: windows::Win32::UI::Shell::IShellLinkW = CoCreateInstance(&windows::Win32::UI::Shell::ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let f: IPersistFile = l.cast()?;
        f.Load(&windows::core::HSTRING::from(p.as_os_str()), STGM_READ)?;
        Ok((l, f))
    }
}

fn read_link(p: &Path) -> windows::core::Result<Lnk> { fields(&open_link(p)?.0) }

fn fields(l: &windows::Win32::UI::Shell::IShellLinkW) -> windows::core::Result<Lnk> {
    use windows::core::Interface;
    use windows::Win32::UI::Shell::*;
    // длиннее строк в ярлыке не бывает: обрезанная при сохранении потеряла бы конец
    let mut b = vec![0u16; 1 << 16];
    let mut n = Lnk::default();
    unsafe {
        l.GetPath(&mut b, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        n.target = from_wide(&b);
        b.fill(0); l.GetArguments(&mut b)?; n.args = from_wide(&b);
        b.fill(0); l.GetWorkingDirectory(&mut b)?; n.dir = from_wide(&b);
        b.fill(0); l.GetDescription(&mut b)?; n.note = from_wide(&b);
        b.fill(0); l.GetIconLocation(&mut b, &mut n.icon_no)?; n.icon = from_wide(&b);
        n.key = l.GetHotkey()?;
        n.show = l.GetShowCmd()?.0;
        n.admin = l.cast::<IShellLinkDataList>()?.GetFlags()? & SLDF_RUNAS_USER.0 as u32 != 0;
    }
    Ok(n)
}

/// меняется только то, что поменял человек: остальное в ярлыке остаётся, как сделал установщик программы
fn write_link(p: &Path, new: &Lnk) -> windows::core::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::UI::Shell::*;
    let (l, f) = open_link(p)?;
    let old = fields(&l)?;
    unsafe {
        if new.target != old.target { l.SetPath(&HSTRING::from(&new.target))?; }
        if new.args != old.args { l.SetArguments(&HSTRING::from(&new.args))?; }
        if new.dir != old.dir { l.SetWorkingDirectory(&HSTRING::from(&new.dir))?; }
        if new.note != old.note { l.SetDescription(&HSTRING::from(&new.note))?; }
        if (&new.icon, new.icon_no) != (&old.icon, old.icon_no) { l.SetIconLocation(&HSTRING::from(&new.icon), new.icon_no)?; }
        if new.key != old.key { l.SetHotkey(new.key)?; }
        if new.show != old.show { l.SetShowCmd(windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD(new.show))?; }
        if new.admin != old.admin {
            let d: IShellLinkDataList = l.cast()?;
            let bit = SLDF_RUNAS_USER.0 as u32;
            d.SetFlags(if new.admin { d.GetFlags()? | bit } else { d.GetFlags()? & !bit })?;
        }
        let w = HSTRING::from(p.as_os_str());
        f.Save(&w, true)?;
        SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(w.as_ptr() as _), None);
    }
    Ok(())
}

/// Mimi.exe --admin shortcut …: ярлык лежит там, где без прав писать нельзя, например на общем рабочем столе
pub fn admin_save(a: &[String]) -> i32 {
    let [p, target, args, dir, note, icon, no, key, show, admin] = a else { return 2 };
    let (Ok(icon_no), Ok(key), Ok(show)) = (no.parse(), key.parse(), show.parse()) else { return 2 };
    let p = Path::new(p);
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) { return 2; }
    let n = Lnk { target: target.clone(), args: args.clone(), dir: dir.clone(), note: note.clone(), icon: icon.clone(), icon_no, key, show, admin: admin == "1" };
    if write_link(p, &n).is_ok() { 0 } else { 1 }
}

fn admin_line(p: &Path, n: &Lnk) -> String {
    let (p, no, key, show) = (p.to_string_lossy(), n.icon_no.to_string(), n.key.to_string(), n.show.to_string());
    ["--admin", "shortcut", &p, &n.target, &n.args, &n.dir, &n.note, &n.icon, &no, &key, &show, if n.admin { "1" } else { "0" }].iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ")
}

/// Пока окно открыто, ярлык могли поменять в другом: те правки остаются, наши ложатся рядом. None — поменяли одно и то же
fn merge(old: &Lnk, new: &Lnk, now: Lnk) -> Option<Lnk> {
    fn one<T: PartialEq + Clone>(old: &T, new: &T, now: T) -> Option<T> { if new == old || *new == now { Some(now) } else if now == *old { Some(new.clone()) } else { None } }
    let (icon, icon_no) = one(&(old.icon.clone(), old.icon_no), &(new.icon.clone(), new.icon_no), (now.icon, now.icon_no))?;
    Some(Lnk { target: one(&old.target, &new.target, now.target)?, args: one(&old.args, &new.args, now.args)?, dir: one(&old.dir, &new.dir, now.dir)?, note: one(&old.note, &new.note, now.note)?, icon, icon_no,
        key: one(&old.key, &new.key, now.key)?, show: one(&old.show, &new.show, now.show)?, admin: one(&old.admin, &new.admin, now.admin)? })
}

/// old — каким ярлык был, когда открыли окно
fn save_link(p: &Path, old: &Lnk, new: &Lnk) -> Result<(), &'static str> {
    let now = read_link(p).map_err(|_| "Ярлык не читается")?;
    let n = &merge(old, new, now).ok_or("Ярлык уже поменяли в другом окне, откройте свойства заново")?;
    let (target, dir) = (expand_env(&n.target), expand_env(&n.dir));
    if !Path::new(&target).exists() { return Err("Такой программы нет, проверьте путь"); }
    // окно показывает сведения о программе: о документе или папке ему сказать нечего
    if !is_exe(Path::new(&target)) { return Err("Здесь нужна программа, файл .exe"); }
    if !dir.is_empty() && !Path::new(&dir).is_dir() { return Err("Такой рабочей папки нет"); }
    match write_link(p, n) {
        Ok(()) => Ok(()),
        // E_ACCESSDENIED
        Err(e) if e.code().0 as u32 == 0x8007_0005 && !is_admin() => match run_elevated_wait(&mimi_exe().to_string_lossy(), &admin_line(p, n)) { Some(0) => Ok(()), None => Err("Без прав администратора этот ярлык не изменить"), _ => Err("Ярлык не сохранился") },
        Err(_) => Err("Ярлык не сохранился"),
    }
}

fn key_name(k: u16) -> String {
    let (vk, m) = (k & 0xFF, k >> 8);
    let name = match vk { 0 => return "Нет".into(), 0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(), 0x70..=0x87 => format!("F{}", vk - 0x6F), _ => format!("клавиша {vk}") };
    [(2, "Ctrl + "), (1, "Shift + "), (4, "Alt + ")].iter().filter(|x| m & x.0 != 0).map(|x| x.1).collect::<String>() + &name
}

/// буквам и цифрам нужны хотя бы два из Ctrl, Alt и Shift, как в Windows: иначе ярлык отнял бы Ctrl+C у всех программ
fn hotkey(k: &host::Key) -> Option<u16> {
    let m = k.shift as u16 | (k.ctrl as u16) << 1 | (k.alt as u16) << 2;
    match k.vk { 0x70..=0x7B => Some(m << 8 | k.vk), 0x30..=0x39 | 0x41..=0x5A => Some((if m.count_ones() < 2 { 6 } else { m }) << 8 | k.vk), _ => None }
}

fn plain(s: &str) -> String { s.trim().trim_matches('"').to_string() }

/// вкладка «Ярлык»: поля ввода поверх того, что лежит в файле
struct Sheet { file: PathBuf, old: Lnk, new: Lnk, text: [TextEdit; 4], menu: Menu }

const SHOWS: [(i32, &str); 3] = [(1, "Обычного размера"), (7, "Свёрнутое"), (3, "На весь экран")];

impl Sheet {
    fn new(file: &Path) -> Option<Self> {
        let old = read_link(file).ok()?;
        // начало пути важнее конца
        let te = |s: &str| TextEdit { text: s.into(), ..Default::default() };
        Some(Sheet { file: file.to_path_buf(), text: [te(&old.target), te(&old.args), te(&old.dir), te(&old.note)], new: old.clone(), old, menu: Menu::default() })
    }

    fn now(&self) -> Lnk {
        let t = |i: usize| self.text[i].text.trim().to_string();
        Lnk { target: plain(&self.text[0].text), args: t(1), dir: plain(&self.text[2].text), note: t(3), ..self.new.clone() }
    }

    fn changed(&self) -> bool { self.now() != self.old }
}

// ------------------------------------------------------------------ окно

/// то, что читается из файла не мгновенно; sign: None — подписи нет
struct Facts { title: Option<String>, version: Option<String>, company: Option<String>, sign: Option<String> }

fn facts(p: &Path) -> Facts {
    let s = p.to_string_lossy();
    let v = |k| crate::monitor::version_text(&s, k);
    Facts { title: v("FileDescription"), version: v("ProductVersion").or_else(|| v("FileVersion")), company: v("CompanyName"), sign: crate::sys::guard::signer(&s).map(|x| x.name) }
}

struct Props { path: PathBuf, link: Option<PathBuf>, size: u64, made: u64, changed: u64, facts: Arc<Mutex<Option<Facts>>>, icons: Loader, toast: Option<(String, f64)>, sheet: Option<Sheet>, tab: usize }

const ROW: f32 = 46.0;

impl Props {
    fn new(asked: &Path) -> Option<Self> {
        use std::os::windows::fs::MetadataExt;
        let path = program(asked)?;
        let m = path.metadata().ok()?;
        Some(Props { link: (path != asked).then(|| asked.to_path_buf()), size: m.len(), made: m.creation_time(), changed: m.last_write_time(), path, facts: Default::default(), icons: Loader::new(std::ptr::null_mut()), toast: None, sheet: if asked.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) { Sheet::new(asked) } else { None }, tab: 0 })
    }

    fn height(&self) -> f32 { if self.sheet.is_some() { 632.0 } else { 590.0 } }

    /// подпись большой программы проверяется секунды
    fn look(&mut self, h: HWND) {
        self.icons.set_hwnd(h);
        let (path, found, at) = (self.path.clone(), self.facts.clone(), h as isize);
        std::thread::spawn(move || { let f = facts(&path); if let Ok(mut g) = found.lock() { *g = Some(f); } host::redraw(at as HWND); });
    }

    fn say(&mut self, t: &str) { self.toast = Some((t.into(), host::now())); }
}

fn file_name(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into_owned() }

pub fn run(args: &[String]) {
    host::init_process();
    let Some(v) = args.first().and_then(|a| Props::new(Path::new(a))) else { notify("Программа не нашлась", "Возможно, её переместили или удалили.", "", None); return };
    let h = host::create(Spec::app("MimiProps", &format!("{} — свойства", file_name(v.link.as_ref().unwrap_or(&v.path))), 560.0, v.height()), Box::new(v));
    on(h, |v| v.look(h));
    host::render(h);
    host::run();
}

fn on(h: HWND, f: impl FnOnce(&mut Props)) { host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Props) })); host::redraw(h); }

/// вне кадра: запрос прав и окна выбора ждут человека
fn save(h: HWND) {
    let mut job = None;
    on(h, |v| job = v.sheet.as_ref().filter(|s| s.changed()).map(|s| (s.file.clone(), s.old.clone(), s.now())));
    let Some((file, old, new)) = job else { return };
    let r = save_link(&file, &old, &new);
    on(h, |v| {
        if let Err(e) = r { v.say(e); return; }
        // ярлык могли направить на другую программу
        match Props::new(&file) { Some(p) => { *v = Props { tab: v.tab, ..p }; v.look(h); } None => if let Some(s) = &mut v.sheet { s.old = new; } }
        v.say("Сохранено");
    });
}

fn pick(h: HWND, field: usize) {
    let got = if field == 0 { crate::dialogs::pick_file(h, "Что запускать", "Программы", "*.exe") } else { crate::dialogs::pick_folder(h, "Рабочая папка") };
    let Some(p) = got else { return };
    on(h, |v| if let Some(s) = &mut v.sheet { s.text[field] = TextEdit { text: p.to_string_lossy().into_owned(), ..Default::default() }; });
}

fn pick_icon(h: HWND) {
    let mut from = (String::new(), 0);
    on(h, |v| if let Some(s) = &v.sheet { from = (if s.new.icon.is_empty() { s.now().target } else { s.new.icon.clone() }, s.new.icon_no); });
    let mut b = vec![0u16; 1024];
    for (d, c) in b.iter_mut().zip(from.0.encode_utf16().take(1023)) { *d = c; }
    let mut no = from.1;
    if unsafe { windows::Win32::UI::Shell::PickIconDlg(windows::Win32::Foundation::HWND(h as _), &mut b, Some(&mut no)) } == 0 { return; }
    on(h, |v| { if let Some(s) = &mut v.sheet { s.new.icon = from_wide(&b); s.new.icon_no = no; } v.say("Значок сменится после «Сохранить»"); });
}

/// поля вкладки «Ярлык»; true — нажали Enter
fn sheet(ui: &mut Ui, s: &mut Sheet, x: f32, y: f32, w: f32) -> bool {
    const H: f32 = 52.0;
    let p = ui.p;
    let (h, fx, fw) = (ui.hwnd, x + 146.0, w - 162.0);
    let ids = [id("lnk-target"), id("lnk-args"), id("lnk-dir"), id("lnk-note")];
    let mut enter = false;
    group(ui, x, y, w, H * 7.0);
    let (keys, show) = (id("lnk-key"), SHOWS.iter().find(|x| x.0 == s.new.show).map_or(SHOWS[0].1, |x| x.1));
    for (row, name) in ["Программа", "Параметры", "Рабочая папка", "Комментарий", "Клавиши", "Окно", "От имени администратора"].iter().enumerate() {
        let ry = y + H * row as f32;
        if row > 0 { hairline(ui, x, ry, w); }
        ui.c.text(F::Medium, 14.0, x + 20.0, ry + 31.0, p.muted, name);
        let fy = ry + 7.0;
        match row {
            0..=3 => {
                let pick_it = row == 0 || row == 2;
                let r = edit(ui, ids[row], &mut s.text[row], fx, fy, if pick_it { fw - 44.0 } else { fw }, 38.0, if row == 1 { "например, -windowed" } else { "" }, None);
                if r.submit { enter = true; }
                if r.cancel { ui.inp.focus = 0; }
                if r.tab { let i = (row + if ui.inp.shift { 3 } else { 1 }) % 4; ui.inp.focus = ids[i]; s.text[i].select_all(); ui.animate(); }
                if pick_it && icon_button(ui, fx + fw - 36.0, fy + 1.0, 36.0, Ic::Folder, p.accent) { host::later(move || pick(h, row)); }
            }
            4 => {
                let hov = ui.hover(fx, fy, fw, 38.0);
                if hov { ui.cursor(crate::host::Cursor::Hand); }
                if ui.clicked(fx, fy, fw, 38.0) { ui.inp.focus = keys; ui.animate(); }
                let on = ui.inp.focus == keys;
                if on {
                    ui.inp.chars.clear();
                    for k in std::mem::take(&mut ui.inp.keys) {
                        if k.vk == VK_BACK || k.vk == VK_DELETE { s.new.key = 0; } else if k.vk == VK_ESCAPE || k.vk == VK_TAB { ui.inp.focus = 0; } else if let Some(v) = hotkey(&k) { s.new.key = v; }
                        ui.animate();
                    }
                }
                ui.c.rrect(fx, fy, fw, 38.0, 12.0, if on { p.card } else if hov { p.press } else { p.hover });
                if on { ui.c.rrect_stroke(fx + 0.75, fy + 0.75, fw - 1.5, 36.5, 12.0, 1.5, p.accent); }
                let t = if on && s.new.key == 0 { "Нажмите клавиши".to_string() } else { key_name(s.new.key) };
                ui.c.text(F::Semi, 14.5, fx + 14.0, fy + 24.0, if s.new.key == 0 { p.faint } else { p.ink }, &t);
                if on && s.new.key != 0 { ui.c.text_right(F::Medium, 12.5, fx + fw - 14.0, fy + 24.0, p.faint, "Backspace — убрать"); }
            }
            5 => if select(ui, fx, fy, fw, show) { s.menu.show(fx, fy + 42.0, SHOWS.iter().map(|x| MenuItem::new(x.1, None)).collect(), 1); },
            _ => if toggle(ui, x + w - 64.0, ry + 14.0, s.new.admin) { s.new.admin = !s.new.admin; ui.animate(); },
        }
    }
    enter
}

impl View for Props {
    fn min_size(&self) -> (f32, f32) { (520.0, self.height()) }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.rect(0.0, 0.0, ui.w, ui.h, p.bg);
        let path = self.path.to_string_lossy().into_owned();
        let (x, w) = (24.0, ui.w - 48.0);
        let face = self.link.as_ref().map_or(path.clone(), |l| l.to_string_lossy().into_owned());
        // нет крупного значка — Windows рисует мелкий посреди рамки, тогда берём мелкий без неё
        let px = if self.icons.get(&face, 96, false).is_some() && self.icons.content(&face, 96).2 < 0.6 { 48 } else { 96 };
        if let Some(i) = self.icons.get(&face, px, false) { ui.c.image(&i, x + 4.0, 52.0, 56.0, 56.0, 1.0); }
        let g = self.facts.clone();
        let Ok(g) = g.lock() else { return };
        let f = g.as_ref();
        let name = file_name(&self.path);
        let title = match &self.link { Some(l) => l.file_stem().unwrap_or_default().to_string_lossy().into_owned(), None => f.and_then(|f| f.title.clone()).unwrap_or_else(|| name.clone()) };
        ui.c.text_fit(F::Extra, 20.0, x + 76.0, 78.0, w - 80.0, p.ink, &title);
        ui.c.text_fit(F::Medium, 13.5, x + 76.0, 100.0, w - 80.0, p.muted, &if self.link.is_some() { format!("Ярлык на {name}") } else { name });

        // пока файл читается, на месте ответа троеточие
        let ask = |v: Option<&Option<String>>| match v { None => "…".to_string(), Some(None) => "не указано".into(), Some(Some(s)) => s.clone() };
        let sign = match f { None => "…".into(), Some(Facts { sign: Some(s), .. }) => format!("есть, {s}"), _ => "нет".to_string() };
        let rows = [("Версия", ask(f.map(|f| &f.version))), ("Издатель", ask(f.map(|f| &f.company))), ("Цифровая подпись", sign), ("Размер файла", fmt_size(self.size)), ("Создан", fmt_filetime(self.made)), ("Изменён", fmt_filetime(self.changed))];
        let (by, h) = (ui.h - 64.0, ui.hwnd);
        let mut y = 128.0;
        if self.sheet.is_some() {
            if let Some(i) = segmented(ui, x, y, &["Ярлык", "О программе"], self.tab) { self.tab = i; ui.inp.focus = 0; ui.animate(); }
            y += 50.0;
        }
        if let (0, Some(s)) = (self.tab, &mut self.sheet) {
            let enter = sheet(ui, s, x, y, w);
            let changed = s.changed();
            if (button(ui, x, by, 140.0, 42.0, "Сохранить", if changed { Btn::Primary } else { Btn::Soft }) || enter || ui.key_mod(0x53, true, false)) && changed { host::later(move || save(h)); }
            if button(ui, x + 150.0, by, 170.0, 42.0, "Сменить значок", Btn::Soft) { host::later(move || pick_icon(h)); }
        } else {
        group(ui, x, y, w, ROW * rows.len() as f32);
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = y + ROW * i as f32;
            if i > 0 { hairline(ui, x, ry, w); }
            ui.c.text(F::Medium, 14.0, x + 20.0, ry + 28.0, p.muted, k);
            let room = w - 200.0;
            let t = ui.c.ellipsize(F::Semi, 14.0, v, room);
            let bad = i == 2 && f.is_some_and(|f| f.sign.is_none());
            ui.c.text_right(F::Semi, 14.0, x + w - 20.0, ry + 28.0, if bad { p.warn } else { p.ink }, &t);
        }

        let y = y + ROW * rows.len() as f32 + 14.0;
        group(ui, x, y, w, 72.0);
        ui.c.text(F::Medium, 13.0, x + 20.0, y + 28.0, p.muted, "Где лежит");
        ui.c.text_fit(F::Semi, 14.0, x + 20.0, y + 51.0, w - 80.0, p.ink, &path);
        if icon_button(ui, x + w - 52.0, y + 18.0, 36.0, Ic::Copy, p.accent) { clipboard_set_text(&path); self.toast = Some(("Путь скопирован".into(), ui.now)); }

        if button(ui, x, by, 150.0, 42.0, "Открыть папку", Btn::Primary) { spawn_mimi(&["--files", &path, "--select", &path]); }
        if button(ui, x + 160.0, by, 130.0, 42.0, "VirusTotal", Btn::Soft) { crate::sys::virustotal::check(&[&self.path]); self.toast = Some(("Проверяю, отчёт откроется в браузере".into(), ui.now)); }
        }
        // совместимость и права доступа остаются у Windows
        if button(ui, x + w - 170.0, by, 170.0, 42.0, "Окно Windows", Btn::Ghost) { let l = self.link.clone().unwrap_or_else(|| self.path.clone()); host::later(move || super::fs::windows_properties(&[l])); }
        chrome(ui, 0.0);
        if let Some(s) = &mut self.sheet { if let Some(i) = menu(ui, &mut s.menu) { s.new.show = SHOWS[i].0; } }
        if ui.key(VK_ESCAPE) { host::later(move || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(h); }); }
        if let Some((t, at)) = self.toast.clone() {
            if ui.now - at > 3.0 { self.toast = None; } else {
                let tw = ui.c.text_width(F::Semi, 14.0, &t) + 40.0;
                ui.c.rrect((ui.w - tw) / 2.0, by - 54.0, tw, 42.0, 21.0, p.voice);
                ui.c.text(F::Semi, 14.0, (ui.w - tw) / 2.0 + 20.0, by - 27.5, p.on_voice, &t);
                ui.animate();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_program() {
        let exe = windir().join("explorer.exe");
        assert!(fits(&exe) && !fits(&windir().join("win.ini")) && !fits(&windir()) && !fits(Path::new(r"C:\нет.exe")));
        let f = facts(&exe);
        assert!(f.version.is_some_and(|v| v.starts_with("10.")) && f.company.is_some_and(|c| c.contains("Microsoft")) && f.sign.is_some());
        // Mimi.exe своей подписи не имеет, как и эта программа с тестами
        assert!(facts(&std::env::current_exe().unwrap()).sign.is_none());
    }

    #[test]
    fn shortcut_survives() {
        let dir = std::env::temp_dir().join(format!("mimi_lnk_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Игра.lnk");
        let exe = windir().join("explorer.exe").to_string_lossy().into_owned();
        // новый ярлык, как его сделал бы установщик
        com();
        unsafe {
            use windows::core::{Interface, HSTRING};
            use windows::Win32::System::Com::*;
            let l: windows::Win32::UI::Shell::IShellLinkW = CoCreateInstance(&windows::Win32::UI::Shell::ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            l.SetPath(&HSTRING::from(&exe)).unwrap();
            l.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(file.as_os_str()), true).unwrap();
        }
        assert!(fits(&file));
        let old = read_link(&file).unwrap();
        assert!(old.target.eq_ignore_ascii_case(&exe) && old.args.is_empty() && old.key == 0 && !old.admin, "{old:?}");
        let new = Lnk { args: r#"-windowed "D:Мои игры\""#.into(), dir: windir().to_string_lossy().into_owned(), note: "Проверка".into(), icon: exe.clone(), icon_no: 1, key: 0x647, show: 3, admin: true, ..old.clone() };
        save_link(&file, &old, &new).unwrap();
        assert_eq!(read_link(&file).unwrap(), new);
        assert_eq!((key_name(new.key).as_str(), key_name(0x75).as_str(), key_name(0).as_str()), ("Ctrl + Alt + G", "F6", "Нет"));
        // та же правка через --admin: параметры доходят такими же
        let line: Vec<u16> = wide(&format!("x {}", admin_line(&file, &old)));
        let args: Vec<String> = unsafe { let mut n = 0; let a = windows_sys::Win32::UI::Shell::CommandLineToArgvW(line.as_ptr(), &mut n); (3..n as usize).map(|i| from_pwstr(*a.add(i))).collect() };
        assert_eq!(admin_save(&args), 0);
        assert_eq!(read_link(&file).unwrap(), old);
        for bad in [Lnk { target: r"C:нет.exe".into(), ..old.clone() }, Lnk { target: windir().join("win.ini").to_string_lossy().into_owned(), ..old.clone() }, Lnk { dir: exe.clone(), ..old.clone() }] { assert!(save_link(&file, &old, &bad).is_err()); }
        assert_eq!(read_link(&file).unwrap(), old);
        // длинные параметры не теряют конец
        let long = Lnk { args: "a".repeat(5000) + "END", ..old.clone() };
        save_link(&file, &old, &long).unwrap();
        assert_eq!(read_link(&file).unwrap().args, long.args);
        // второе окно открыто со старым содержимым: чужая правка остаётся, а спорная не затирается
        save_link(&file, &old, &Lnk { note: "Второе".into(), ..old.clone() }).unwrap();
        assert_eq!(read_link(&file).unwrap(), Lnk { note: "Второе".into(), ..long.clone() });
        assert!(save_link(&file, &old, &Lnk { args: "-другое".into(), ..old.clone() }).is_err());
        write_link(&file, &old).unwrap();
        assert_eq!(admin_save(&[]), 2);
        let k = |vk, ctrl, alt| hotkey(&host::Key { vk, ctrl, shift: false, alt });
        assert_eq!((k(0x43, true, false), k(0x43, true, true), k(0x75, false, false), k(0x11, true, false)), (Some(0x643), Some(0x643), Some(0x75), None));
        let mut s = Sheet::new(&file).unwrap();
        assert!(!s.changed());
        s.text[0].set(&format!("\"{exe}\""));
        assert_eq!(s.now().target, exe);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// настоящий ярлык для глаз: MIMI_SHOTS=папка MIMI_LNK=файл
    #[test]
    fn sheet_shot() {
        let (Ok(dir), Ok(f)) = (std::env::var("MIMI_SHOTS"), std::env::var("MIMI_LNK")) else { return };
        for dark in [false, true] {
            host::set_dark(dark);
            for tab in [0, 1] {
                let mut v = Props::new(Path::new(&f)).unwrap();
                v.tab = tab;
                *v.facts.lock().unwrap() = Some(facts(&v.path));
                for px in [96, 48] { let _ = v.icons.get(&f, px, false); }
                std::thread::sleep(std::time::Duration::from_millis(600));
                let h = v.height();
                host::snapshot(&mut v, 560.0, h, 1.5, &format!("{dir}/lnk_{tab}_{}.png", if dark { "dark" } else { "light" }), false, None);
            }
        }
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn props_shot() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for (n, exe) in [("sys", windir().join("explorer.exe")), ("own", std::env::current_exe().unwrap())] {
            for dark in [false, true] {
                host::set_dark(dark);
                let mut v = Props::new(&exe).unwrap();
                *v.facts.lock().unwrap() = Some(facts(&exe));
                let _ = v.icons.get(&exe.to_string_lossy(), 96, false);
                std::thread::sleep(std::time::Duration::from_millis(600));
                host::snapshot(&mut v, 560.0, 590.0, 1.5, &format!("{dir}/props_{n}_{}.png", if dark { "dark" } else { "light" }), false, None);
            }
        }
    }
}
