//! Своё меню по правой кнопке на рабочем столе: на пустом месте (вид, сортировка, создать, обои, Mimi)
//! и на значках (открыть, вырезать, копировать, переименовать, удалить, свойства). «Меню Windows» и
//! Shift+правая кнопка открывают обычное меню Проводника.

use super::with;
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::sys::desktop::{self, Desk};
use crate::util::*;
use crate::widgets::*;
use windows::Win32::UI::Shell::{FWF_AUTOARRANGE, FWF_SNAPTOGRID};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    None, Refresh, Paste, PasteLink, Snip, Quick, Timer, Pet, NextWall, Look, Display, Windows,
    NewDesk, Icons(i32), AutoArrange, Grid, ShowIcons, Sort(u32), NewFolder, NewText,
    Open, OpenWith, Cut, Copy, Rename, Delete, Link, Props, VirusTotal, Room, Wallpaper, EmptyBin,
}

struct Item { label: String, icon: Option<Ic>, act: Act, sub: Vec<Item>, check: Option<bool>, on: bool, sep: bool, hint: &'static str, bold: bool }

impl Item {
    fn new(label: &str, icon: Option<Ic>, act: Act) -> Item { Item { label: label.into(), icon, act, sub: Vec::new(), check: None, on: true, sep: false, hint: "", bold: false } }
    fn sub(label: &str, icon: Ic, sub: Vec<Item>) -> Item { Item { sub, ..Item::new(label, Some(icon), Act::None) } }
    fn check(label: &str, on: bool, act: Act) -> Item { Item { check: Some(on), ..Item::new(label, None, act) } }
    fn sep(mut self) -> Item { self.sep = true; self }
    fn hint(mut self, h: &'static str) -> Item { self.hint = h; self }
    fn off(mut self, off: bool) -> Item { self.on = !off; self }
    fn bold(mut self) -> Item { self.bold = true; self }
}

struct Tool { icon: Ic, label: &'static str, act: Act, on: bool }

struct DeskMenu {
    tools: Vec<Tool>,
    items: Vec<Item>,
    header: String,
    /// точка щелчка на экране
    at: (i32, i32),
    /// значок под курсором и выбранные пути (пусто — щелчок по фону)
    index: i32,
    files: Vec<String>,
    main: (f32, f32),
    flip: bool,
    open_sub: Option<usize>,
    hot: Option<usize>,
    sub_hot: Option<usize>,
    in_sub: bool,
    shown_at: f64,
}

thread_local! { static WIN: std::cell::Cell<HWND> = const { std::cell::Cell::new(std::ptr::null_mut()) }; }

const PAD: f32 = 16.0;
const GAP: f32 = 4.0;
const MAIN_W: f32 = 268.0;
const SUB_W: f32 = 236.0;
const ROW: f32 = 34.0;
const SEPH: f32 = 9.0;
const VP: f32 = 6.0;
const TOOLS_H: f32 = 62.0;
const HEAD_H: f32 = 30.0;

fn rows_h(items: &[Item]) -> f32 { items.iter().map(|i| ROW + if i.sep { SEPH } else { 0.0 }).sum() }

impl DeskMenu {
    fn top_h(&self) -> f32 {
        VP + if self.header.is_empty() { 0.0 } else { HEAD_H } + if self.tools.is_empty() { 0.0 } else { TOOLS_H + SEPH }
    }
    fn main_h(&self) -> f32 { self.top_h() + rows_h(&self.items) + VP }
    /// верх строки i внутри главной карточки
    fn row_y(&self, i: usize) -> f32 {
        let mut y = self.top_h();
        for (k, it) in self.items.iter().enumerate() {
            if it.sep { y += SEPH; }
            if k == i { return y; }
            y += ROW;
        }
        y
    }
    fn has_sub(&self) -> bool { self.items.iter().any(|i| !i.sub.is_empty()) }
}

fn win() -> HWND {
    let h = WIN.with(|w| w.get());
    if !h.is_null() { return h; }
    let mut sp = Spec::layered("MimiDeskMenu");
    sp.noactivate = false;
    let h = host::create(sp, Box::new(DeskMenu {
        tools: Vec::new(), items: Vec::new(), header: String::new(), at: (0, 0), index: -1, files: Vec::new(),
        main: (PAD, PAD), flip: false, open_sub: None, hot: None, sub_hot: None, in_sub: false, shown_at: 0.0,
    }));
    WIN.with(|w| w.set(h));
    h
}

fn is_image(p: &str) -> bool {
    let l = p.to_lowercase();
    [".jpg", ".jpeg", ".png", ".bmp", ".webp"].iter().any(|e| l.ends_with(e))
}

/// правый щелчок по рабочему столу в точке экрана
pub fn open(x: i32, y: i32) {
    let Some(desk) = Desk::open() else { return };
    let lv = desktop::listview();
    let index = lv.map(|(lv, _)| desktop::hit(lv, x, y)).unwrap_or(-1);
    if index >= 0 {
        if !desk.is_selected(index) { desk.select_only(index); }
    } else {
        desk.select_none();
    }
    let files = if index >= 0 { desk.selection() } else { Vec::new() };
    super::start::hide();
    super::popup::close();

    let (tools, items, header) = if files.is_empty() { background(&desk) } else { for_files(&files) };
    let h = win();
    let s = host::scale_at(h, x, y);
    host::with_view(h, |v| {
        let m = unsafe { &mut *(v as *mut dyn View as *mut DeskMenu) };
        m.tools = tools;
        m.items = items;
        m.header = header;
        m.at = (x, y);
        m.index = index;
        m.files = files;
        m.open_sub = None;
        m.hot = None;
        m.sub_hot = None;
        m.in_sub = false;
        m.shown_at = host::now();
        let sub = if m.has_sub() { SUB_W + GAP } else { 0.0 };
        let sub_h = m.items.iter().map(|i| if i.sub.is_empty() { 0.0 } else { rows_h(&i.sub) + VP * 2.0 }).fold(0.0f32, f32::max);
        let mh = m.main_h();
        let (ww, wh) = (PAD * 2.0 + MAIN_W + sub, PAD * 2.0 + mh.max(sub_h));
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut mi); }
        let wa = mi.rcWork;
        let px = |d: f32| (d * s).round() as i32;
        // главная карточка у курсора; подменю справа, а у правого края — слева
        let left = x.min(wa.right - px(MAIN_W) - 4);
        m.flip = left + px(MAIN_W + sub) > wa.right - 4;
        let wx = if m.flip { left - px(PAD + sub) } else { left - px(PAD) };
        let mut top = y;
        if top + px(mh) > wa.bottom - 4 { top = (y - px(mh)).max(wa.top + 4); }
        let wy = (top - px(PAD)).min(wa.bottom + px(PAD) - px(wh)).max(wa.top - px(PAD));
        m.main = (if m.flip { PAD + sub } else { PAD }, (top - wy) as f32 / s);
        unsafe { SetWindowPos(h, HWND_TOPMOST, wx, wy, px(ww), px(wh), SWP_NOACTIVATE); }
    });
    host::show(h, true);
    host::force_foreground(h);
}

fn background(desk: &Desk) -> (Vec<Tool>, Vec<Item>, String) {
    let size = desk.icon_size();
    let sort = desk.sort_key();
    let pet = with(|s| !s.pet.is_null());
    let tools = vec![
        Tool { icon: Ic::Refresh, label: "Обновить", act: Act::Refresh, on: true },
        Tool { icon: Ic::Paste, label: "Вставить", act: Act::Paste, on: desktop::can_paste() },
        Tool { icon: Ic::Image, label: "Снимок", act: Act::Snip, on: true },
        Tool { icon: Ic::Sliders, label: "Настройки", act: Act::Quick, on: true },
    ];
    let view = vec![
        Item::check("Крупные значки", size >= 72, Act::Icons(96)),
        Item::check("Обычные значки", (40..72).contains(&size), Act::Icons(48)),
        Item::check("Мелкие значки", size < 40, Act::Icons(32)),
        Item::check("Упорядочить автоматически", desk.flag(FWF_AUTOARRANGE), Act::AutoArrange).sep(),
        Item::check("Выровнять по сетке", desk.flag(FWF_SNAPTOGRID), Act::Grid),
        Item::check("Показывать значки", desktop::icons_visible(), Act::ShowIcons).sep(),
    ];
    let by = vec![
        Item::check("Имя", sort == desktop::SORT_NAME, Act::Sort(desktop::SORT_NAME)),
        Item::check("Размер", sort == desktop::SORT_SIZE, Act::Sort(desktop::SORT_SIZE)),
        Item::check("Тип", sort == desktop::SORT_TYPE, Act::Sort(desktop::SORT_TYPE)),
        Item::check("Дата изменения", sort == desktop::SORT_DATE, Act::Sort(desktop::SORT_DATE)),
    ];
    let new = vec![
        Item::new("Папку", Some(Ic::Folder), Act::NewFolder),
        Item::new("Текстовый документ", Some(Ic::Doc), Act::NewText),
        Item::new("Ярлык на вставленное", Some(Ic::External), Act::PasteLink).off(!desktop::can_paste()),
    ];
    let walls = super::rotation_set().len();
    let items = vec![
        Item::sub("Вид", Ic::Grid, view),
        Item::sub("Сортировка", Ic::Sort, by),
        Item::sub("Создать", Ic::Plus, new),
        Item::new("Новый рабочий стол", Some(Ic::Apps), Act::NewDesk).hint("Win+Tab"),
        Item::new("Следующие обои", Some(Ic::Image), Act::NextWall).off(walls < 2).sep(),
        Item::new("Оформление", Some(Ic::Palette), Act::Look),
        Item::new("Экран", Some(Ic::Display), Act::Display),
        Item::new(if pet { "Спрятать Mimi" } else { "Позвать Mimi" }, Some(Ic::Paw), Act::Pet).sep(),
        Item::new("Таймер", Some(Ic::Clock), Act::Timer),
        Item::new("Меню Windows", Some(Ic::Dots), Act::Windows).hint("Shift+ПКМ").sep(),
    ];
    (tools, items, String::new())
}

fn for_files(files: &[String]) -> (Vec<Tool>, Vec<Item>, String) {
    let one = files.len() == 1;
    let virt = files.iter().all(|f| f.starts_with("::"));
    let bin = one && files[0].to_uppercase().contains("645FF040-5081-101B-9F08-00AA002F954E");
    let name = |p: &str| -> String {
        if p.starts_with("::") { return String::new(); }
        std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    };
    let header = if one { name(&files[0]) } else { format!("Выбрано: {}", files.len()) };
    let mut tools = Vec::new();
    let mut items = Vec::new();
    if virt {
        items.push(Item::new("Открыть", Some(Ic::External), Act::Open).bold());
        if bin { items.push(Item::new("Очистить корзину", Some(Ic::Trash), Act::EmptyBin).off(bin_empty())); }
    } else {
        tools = vec![
            Tool { icon: Ic::Cut, label: "Вырезать", act: Act::Cut, on: true },
            Tool { icon: Ic::Copy, label: "Копировать", act: Act::Copy, on: true },
            Tool { icon: Ic::Pencil, label: "Имя", act: Act::Rename, on: one },
            Tool { icon: Ic::Trash, label: "Удалить", act: Act::Delete, on: true },
        ];
        let open_ic = if one && std::path::Path::new(&files[0]).is_dir() { Ic::Folder } else { Ic::External };
        items.push(Item::new("Открыть", Some(open_ic), Act::Open).bold());
        let dir = one && std::path::Path::new(&files[0]).is_dir();
        if one && !dir { items.push(Item::new("Открыть с помощью…", Some(Ic::Apps), Act::OpenWith)); }
        if one && is_image(&files[0]) { items.push(Item::new("Сделать обоями", Some(Ic::Image), Act::Wallpaper)); }
        if crate::room::fits(files) { items.push(Item::new("Открыть в комнате Mimi", Some(Ic::Lock), Act::Room)); }
        if crate::sys::virustotal::fits(files) { items.push(Item::new("Проверить на VirusTotal", Some(Ic::VirusTotal), Act::VirusTotal)); }
        items.push(Item::new("Создать ярлык", Some(Ic::Pin), Act::Link));
    }
    items.push(Item::new("Свойства", Some(Ic::Info), Act::Props).sep());
    items.push(Item::new("Меню Windows", Some(Ic::Dots), Act::Windows).hint("Shift+ПКМ"));
    (tools, items, header)
}

fn bin_empty() -> bool {
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut q: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    q.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
    unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut q) == 0 && q.i64NumItems == 0 }
}

fn close() {
    let h = WIN.with(|w| w.get());
    if !h.is_null() { host::hide(h); }
}

/// выполнить пункт после того, как меню спряталось
fn run(act: Act, index: i32, files: Vec<String>, at: (i32, i32)) {
    close();
    host::later(move || {
        let h = WIN.with(|w| w.get());
        let desk = || Desk::open();
        match act {
            Act::None => {}
            Act::Refresh => { if let Some(d) = desk() { d.refresh(); } }
            Act::Paste | Act::PasteLink => {
                if let Some(cm) = desk().and_then(|d| d.background_menu(h)) {
                    let verb = if act == Act::Paste { "paste" } else { "pastelink" };
                    crate::files::native::invoke_verb(h, &cm, verb, at.0, at.1);
                }
            }
            Act::Snip => { host::later(super::snip::start); }
            Act::Quick => super::popup::open_over_dock(super::popup::Kind::Quick),
            Act::Timer => super::popup::open_over_dock(super::popup::Kind::Timer),
            Act::Pet => { set_flag("Pet", !flag("Pet", true)); super::on_settings_changed(); }
            Act::NextWall => { std::thread::spawn(super::next_wallpaper); super::mark_rotated(); }
            Act::Look => { spawn_mimi(&["--settings", "look"]); }
            Act::Display => { spawn_mimi(&["--settings", "display"]); }
            Act::Windows => {
                let Some(d) = desk() else { return };
                let cm = if files.is_empty() { d.background_menu(h) } else { d.selection_menu(h) };
                if let Some(cm) = cm {
                    // владелец меню — наше скрытое окно: так подменю «Отправить», «Создать» получают сообщения
                    host::force_foreground(h);
                    crate::files::native::track(h, &cm, at.0, at.1, false, false);
                }
            }
            Act::NewDesk => super::overview::new_desk(),
            Act::Icons(px) => { if let Some(d) = desk() { d.set_icon_size(px); } }
            Act::AutoArrange => { if let Some(d) = desk() { let on = d.flag(FWF_AUTOARRANGE); d.set_flag(FWF_AUTOARRANGE, !on); } }
            Act::Grid => { if let Some(d) = desk() { let on = d.flag(FWF_SNAPTOGRID); d.set_flag(FWF_SNAPTOGRID, !on); } }
            Act::ShowIcons => desktop::toggle_icons(),
            Act::Sort(k) => { if let Some(d) = desk() { d.sort(k); } }
            Act::NewFolder | Act::NewText => {
                use crate::files::fs;
                let d = user_dirs().desktop;
                let p = if act == Act::NewFolder { fs::claim(&d, "Новая папка", "", |p| std::fs::create_dir(p)) } else { fs::claim(&d, "Новый текстовый документ", ".txt", fs::new_file) };
                if let Some(n) = p.ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())) { rename_when_shown(n, 0); }
            }
            Act::Rename => { if let Some(d) = desk() { d.edit_index(index); } }
            Act::Open => { if let Some(d) = desk() { d.invoke(None); } }
            Act::OpenWith => { if let Some(d) = desk() { d.invoke(Some("openas")); } }
            Act::Cut => { if let Some(d) = desk() { d.invoke(Some("cut")); } }
            Act::Copy => { if let Some(d) = desk() { d.invoke(Some("copy")); } }
            Act::Delete => { if let Some(d) = desk() { d.invoke(Some("delete")); } }
            Act::Link => { if let Some(d) = desk() { d.invoke(Some("link")); } }
            Act::Room => crate::room::ask(&files[0]),
            Act::VirusTotal => crate::sys::virustotal::check(&files),
            Act::Props if files.len() == 1 && crate::files::props::fits(std::path::Path::new(&files[0])) => crate::files::fs::properties(&[(&files[0]).into()]),
            Act::Props => { if let Some(d) = desk() { d.invoke(Some("properties")); } }
            Act::EmptyBin => { if let Some(d) = desk() { d.invoke(Some("empty")); } }
            Act::Wallpaper => { if let Some(f) = files.first() { crate::settings::set_wallpaper(f); } }
        }
    });
}

/// новый значок появляется на рабочем столе не сразу: ждём его и включаем переименование
fn rename_when_shown(name: String, tries: u32) {
    let done = Desk::open().map(|d| d.edit_name(&name)).unwrap_or(true);
    if !done && tries < 20 {
        // повтор — таймером дока: состояние оболочки живёт только в её потоке
        RENAME.with(|r| *r.borrow_mut() = Some((name, tries + 1)));
        host::set_timer(with(|s| s.dock), 7, 100);
    }
}

thread_local! { static RENAME: std::cell::RefCell<Option<(String, u32)>> = const { std::cell::RefCell::new(None) }; }

/// из таймера дока
pub fn rename_tick() {
    if let Some((n, t)) = RENAME.with(|r| r.borrow_mut().take()) { rename_when_shown(n, t); }
}

impl DeskMenu {
    fn draw_rows(&mut self, ui: &mut Ui, sub: Option<usize>, x: f32, y0: f32, w: f32) -> Option<(usize, bool)> {
        let p = ui.p;
        let items: &Vec<Item> = match sub { Some(i) => &self.items[i].sub, None => &self.items };
        let mut y = y0;
        let mut res = None;
        let hot = if sub.is_some() { self.sub_hot } else { self.hot };
        // сначала — над каким пунктом мышь, чтобы подсветка не отставала на кадр
        let mut new_hot = hot;
        {
            let mut yy = y0;
            for (i, it) in items.iter().enumerate() {
                if it.sep { yy += SEPH; }
                if it.on && ui.hover(x + 6.0, yy, w - 12.0, ROW) { new_hot = Some(i); }
                yy += ROW;
            }
        }
        for (i, it) in items.iter().enumerate() {
            if it.sep {
                ui.c.rect(x + 12.0, y + 4.0, w - 24.0, 1.0, p.line);
                y += SEPH;
            }
            let hov = ui.hover(x + 6.0, y, w - 12.0, ROW);
            let lit = it.on && (new_hot == Some(i) || (sub.is_none() && self.open_sub == Some(i)));
            if lit { ui.c.rrect(x + 6.0, y + 1.0, w - 12.0, ROW - 2.0, 9.0, p.hover); }
            let col = if it.on { p.ink } else { p.faint };
            match (it.check, it.icon) {
                (Some(true), _) => icon(ui.c, Ic::Check, x + 17.0, y + 8.0, 18.0, p.accent),
                (Some(false), _) => {}
                (None, Some(ic)) => icon(ui.c, ic, x + 16.0, y + 7.0, 20.0, if it.on { p.muted } else { p.faint }),
                _ => {}
            }
            ui.c.text(if it.bold { F::Bold } else { F::Semi }, 14.0, x + 46.0, y + 22.0, col, &it.label);
            if !it.sub.is_empty() { icon(ui.c, Ic::ChevRight, x + w - 30.0, y + 9.0, 16.0, p.muted); }
            else if !it.hint.is_empty() { ui.c.text_right(F::Medium, 12.0, x + w - 16.0, y + 22.0, p.faint, it.hint); }
            if hov && it.on { ui.cursor(Cursor::Hand); }
            if it.on && ui.clicked(x + 6.0, y, w - 12.0, ROW) { res = Some((i, true)); }
            else if hov && it.on && sub.is_none() && !it.sub.is_empty() { res = Some((i, false)); }
            y += ROW;
        }
        if sub.is_some() { self.sub_hot = new_hot; } else { self.hot = new_hot; }
        res
    }

    fn sub_rect(&self, i: usize) -> (f32, f32, f32, f32, f32) {
        let (mx, my) = self.main;
        let h = rows_h(&self.items[i].sub) + VP * 2.0;
        let x = if self.flip { mx - GAP - SUB_W } else { mx + MAIN_W + GAP };
        (x, my + self.row_y(i) - VP, SUB_W, h, 0.0)
    }

    fn activate(&mut self, sub: Option<usize>, i: usize) {
        let it = match sub { Some(s) => &self.items[s].sub[i], None => &self.items[i] };
        if !it.on { return; }
        if sub.is_none() && !it.sub.is_empty() {
            self.open_sub = Some(i);
            self.in_sub = true;
            self.sub_hot = self.items[i].sub.iter().position(|x| x.on);
            return;
        }
        run(it.act, self.index, self.files.clone(), self.at);
    }

    fn keys(&mut self, ui: &mut Ui) {
        let step = |items: &[Item], cur: Option<usize>, d: isize| -> Option<usize> {
            let n = items.len() as isize;
            if n == 0 { return None; }
            let mut i = cur.map(|c| c as isize).unwrap_or(if d > 0 { -1 } else { n });
            for _ in 0..n {
                i = (i + d).rem_euclid(n);
                if items[i as usize].on { return Some(i as usize); }
            }
            cur
        };
        for k in std::mem::take(&mut ui.inp.keys) {
            let in_sub = self.in_sub && self.open_sub.is_some();
            match k.vk {
                VK_DOWN | VK_UP => {
                    let d = if k.vk == VK_DOWN { 1 } else { -1 };
                    if in_sub { let s = self.open_sub.unwrap_or(0); self.sub_hot = step(&self.items[s].sub, self.sub_hot, d); }
                    else { self.hot = step(&self.items, self.hot, d); self.open_sub = None; }
                }
                VK_RIGHT => { if !in_sub { if let Some(i) = self.hot { if !self.items[i].sub.is_empty() { self.activate(None, i); } } } }
                VK_LEFT => { if in_sub { self.in_sub = false; self.open_sub = None; self.sub_hot = None; } }
                VK_RETURN | VK_SPACE => {
                    if in_sub { if let (Some(s), Some(i)) = (self.open_sub, self.sub_hot) { self.activate(Some(s), i); } }
                    else if let Some(i) = self.hot { self.activate(None, i); }
                }
                VK_ESCAPE => { if in_sub { self.in_sub = false; self.open_sub = None; } else { host::later(close); } }
                _ => {}
            }
        }
    }
}

fn card(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
    let p = ui.p;
    ui.c.shadow(x, y, w, h, 14.0, 14.0, p.shadow, if p.dark { 150 } else { 64 });
    ui.c.rrect(x, y, w, h, 14.0, p.glass);
    ui.c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 14.0, 1.0, if p.dark { Rgba(255, 255, 255, 20) } else { Rgba(74, 47, 40, 24) });
}

impl View for DeskMenu {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(close); }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        self.keys(ui);
        let (mx, my) = self.main;
        let mh = self.main_h();
        card(ui, mx, my, MAIN_W, mh);
        let mut y = my + VP;
        if !self.header.is_empty() {
            let t = ui.c.ellipsize(F::Semi, 12.5, &self.header, MAIN_W - 32.0);
            ui.c.text(F::Semi, 12.5, mx + 16.0, y + 20.0, p.faint, &t);
            y += HEAD_H;
        }
        if !self.tools.is_empty() {
            let n = self.tools.len() as f32;
            let cw = (MAIN_W - 12.0) / n;
            let mut hit = None;
            for (i, t) in self.tools.iter().enumerate() {
                let cx = mx + 6.0 + i as f32 * cw;
                let hov = t.on && ui.hover(cx + 2.0, y, cw - 4.0, TOOLS_H - 4.0);
                if hov { ui.c.rrect(cx + 2.0, y, cw - 4.0, TOOLS_H - 4.0, 10.0, p.hover); ui.cursor(Cursor::Hand); }
                let col = if t.on { p.ink } else { p.faint };
                icon(ui.c, t.icon, cx + cw / 2.0 - 11.0, y + 9.0, 22.0, col);
                ui.c.text_center(F::Medium, 11.5, cx + cw / 2.0, y + 48.0, if t.on { p.muted } else { p.faint }, t.label);
                if t.on && ui.clicked(cx + 2.0, y, cw - 4.0, TOOLS_H - 4.0) { hit = Some(t.act); }
            }
            if let Some(a) = hit { run(a, self.index, self.files.clone(), self.at); }
            y += TOOLS_H;
            ui.c.rect(mx + 12.0, y + 4.0, MAIN_W - 24.0, 1.0, p.line);
        }
        if let Some((i, click)) = self.draw_rows(ui, None, mx, my + self.top_h(), MAIN_W) {
            if click { self.activate(None, i); }
            else if self.open_sub != Some(i) { self.open_sub = Some(i); self.in_sub = false; self.sub_hot = None; }
        } else if let Some(h) = self.hot {
            // навели на обычный пункт — подменю закрывается
            if self.items[h].sub.is_empty() && ui.hover(mx, my, MAIN_W, mh) { self.open_sub = None; }
        }
        if let Some(s) = self.open_sub {
            let (sx, sy, sw, sh, _) = self.sub_rect(s);
            let sy = sy.min(ui.h - PAD - sh).max(PAD);
            card(ui, sx, sy, sw, sh);
            if let Some((i, true)) = self.draw_rows(ui, Some(s), sx, sy + VP, sw) { self.activate(Some(s), i); }
            if ui.inp.pressed && !ui.inside(mx, my, MAIN_W, mh) && !ui.inside(sx, sy, sw, sh) { host::later(close); }
        } else if ui.inp.pressed && !ui.inside(mx, my, MAIN_W, mh) {
            host::later(close);
        }
        let t = host::ease_out(ui.appear(0xDE5C ^ (self.shown_at * 1000.0) as u64, 0.13));
        if t < 1.0 { ui.c.fade_shift(t.max(0.02), (1.0 - t) * -6.0); ui.animate(); }
    }

    fn message(&mut self, _hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        crate::files::native::menu_message(msg, wp, lp)
    }

    fn activated(&mut self, _hwnd: HWND, active: bool) {
        if !active && host::now() - self.shown_at > 0.2 { host::later(close); }
    }
}
