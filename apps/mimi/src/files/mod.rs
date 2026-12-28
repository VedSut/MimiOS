//! Mimi Files — файловый менеджер MimiOS вместо окон проводника.

pub mod fs;
pub mod native;
mod peek;
pub mod props;

use crate::art::{self, Pose};
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::Loader;
use crate::util::*;
use crate::widgets::*;
use fs::{BinItem, Drive, Entry};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Номер последнего изменения корзины этим окном: ответ, спрошенный раньше, уже не годится
static BIN_GEN: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, PartialEq, Debug)]
enum Loc { Home, Dir(PathBuf), Bin, Search { root: PathBuf, q: String } }

impl Loc {
    fn title(&self) -> String {
        match self {
            Loc::Home => "Главная".into(),
            Loc::Bin => "Корзина".into(),
            Loc::Search { q, .. } => format!("Поиск «{q}»"),
            Loc::Dir(p) => p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| {
                fs::drive_of(p).map(|d| d.title()).unwrap_or_else(|| p.to_string_lossy().to_string())
            }),
        }
    }
    fn dir(&self) -> Option<&Path> { match self { Loc::Dir(p) => Some(p), _ => None } }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort { Name, Date, Kind, Size }

enum Ctx { Items(Vec<PathBuf>), Blank, New, View, Side(PathBuf), Bin(Vec<usize>), BinBlank }

enum Confirm { Forever(Vec<PathBuf>), BinDelete(Vec<usize>), BinEmpty }

struct Job { results: Vec<Entry>, done: bool }

const TOP: f32 = 60.0;
const SIDE: f32 = 244.0;
const CARD_HEAD: f32 = 64.0;
const STATUS: f32 = 36.0;
const CELL_W: f32 = 118.0;
const CELL_H: f32 = 132.0;
const ROW_H: f32 = 38.0;
const LIST_HEAD: f32 = 34.0;
const SEARCH_FID: u64 = 0x5EA1;
const PATH_FID: u64 = 0x9A7;
const RENAME_FID: u64 = 0x2E4A;

pub struct Files {
    hwnd: HWND,
    /// когда сменилась папка: содержимое проявляется (~160 мс)
    nav_at: f64,
    loc: Loc,
    hist: Vec<Loc>,
    hi: usize,
    items: Vec<Entry>,
    raw: Vec<Entry>,
    bin: Vec<BinItem>,
    err: Option<String>,
    sel: Vec<bool>,
    anchor: usize,
    cur: usize,
    grid: bool,
    sort: Sort,
    desc: bool,
    hidden: bool,
    ld: Loader,
    sc: Scroll,
    sc_side: Scroll,
    path_edit: Option<TextEdit>,
    search: TextEdit,
    rename: Option<(PathBuf, TextEdit)>,
    menu: Menu,
    ctx: Ctx,
    toast: Option<(String, f64)>,
    confirm: Option<Confirm>,
    mtime: u64,
    drives: Vec<Drive>,
    drives_at: f64,
    pins: Vec<PathBuf>,
    drop: native::Shared,
    band: Option<(f32, f32)>,
    band_base: Vec<bool>,
    drag_from: Option<(f32, f32)>,
    defer_single: Option<usize>,
    typeahead: (String, f64),
    job: Option<(Arc<Mutex<Job>>, Arc<AtomicBool>)>,
    recent: Option<Vec<Entry>>,
    rects: Vec<(f32, f32, f32, f32)>,
    select_after: Option<PathBuf>,
    reveal: bool,
    theme_msg: u32,
    bin_full: bool,
    /// открыт быстрый просмотр
    peek: Option<peek::Peek>,
}

/// окно открыла оболочка по просьбе другого окна Mimi Files
pub const RELAYED: &str = "--relayed";

pub fn run(args: &[String]) {
    host::init_process();
    let mut start: Option<PathBuf> = None;
    let mut select: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a.eq_ignore_ascii_case("--select") { select = args.get(i + 1).map(PathBuf::from); i += 2; continue; }
        if !a.starts_with("--") && !a.is_empty() { start = Some(PathBuf::from(a.trim_matches('"'))); }
        i += 1;
    }
    // Из окна с меньшими правами Windows не даёт перетащить файл в окно с большими. Поэтому права у всех окон
    // одни, как у Проводника: откроет оболочка. RELAYED — уже открыла, второй раз не просим
    if !args.iter().any(|a| a == RELAYED) && below_explorer() {
        let full = |p: &Option<PathBuf>| p.as_ref().map(|p| if p.exists() { std::path::absolute(p).unwrap_or_else(|_| p.clone()) } else { p.clone() }.to_string_lossy().to_string()).unwrap_or_default();
        unsafe { AllowSetForegroundWindow(u32::MAX); }
        if shell_cmd(&format!("files:{}|{}", full(&start), full(&select))) { return; }
    }
    let loc = match start {
        Some(p) if p.to_string_lossy().contains("645FF040-5081-101B-9F08-00AA002F954E") => Loc::Bin,
        Some(p) if p.is_dir() => Loc::Dir(p),
        Some(p) if p.exists() => { select = Some(p.clone()); Loc::Dir(p.parent().map(|x| x.to_path_buf()).unwrap_or_else(home)) }
        _ => Loc::Home,
    };
    let w: f32 = setting("FilesW").and_then(|s| s.parse().ok()).unwrap_or(1120.0);
    let h: f32 = setting("FilesH").and_then(|s| s.parse().ok()).unwrap_or(720.0);
    let drop: native::Shared = Default::default();
    let f = Files {
        hwnd: std::ptr::null_mut(), loc: Loc::Home, hist: Vec::new(), hi: 0, items: Vec::new(), raw: Vec::new(), bin: Vec::new(), err: None,
        sel: Vec::new(), anchor: 0, cur: 0, grid: setting("FilesView").as_deref() != Some("list"),
        sort: match setting("FilesSort").as_deref() { Some("date") => Sort::Date, Some("kind") => Sort::Kind, Some("size") => Sort::Size, _ => Sort::Name },
        desc: flag("FilesDesc", false), hidden: flag("FilesHidden", false), ld: Loader::new(std::ptr::null_mut()), sc: Scroll::default(), sc_side: Scroll::default(),
        path_edit: None, search: TextEdit::default(), rename: None, menu: Menu::default(), ctx: Ctx::Blank, toast: None, confirm: None, mtime: 0, nav_at: 0.0,
        drives: fs::drives(), drives_at: host::now(), pins: reg_multi(HKCU, MIMI_KEY, "FilesPins").into_iter().map(PathBuf::from).collect(),
        drop: drop.clone(), band: None, band_base: Vec::new(), drag_from: None, defer_single: None, typeahead: (String::new(), 0.0), job: None, recent: None,
        rects: Vec::new(), select_after: select, reveal: false, theme_msg: theme_msg(), bin_full: !fs::bin_is_empty(), peek: None,
    };
    let hwnd = host::create(Spec::app("MimiFiles", "Mimi Files", w, h), Box::new(f));
    {
        let mut d = drop.borrow_mut();
        d.hwnd = hwnd as isize;
        d.scale = host::dpi_scale(hwnd);
    }
    native::register(hwnd, drop);
    host::with_view(hwnd, |v| {
        let f = unsafe { &mut *(v as *mut dyn View as *mut Files) };
        f.hwnd = hwnd;
        f.ld.set_hwnd(hwnd);
        f.go(loc, true);
    });
    host::set_timer(hwnd, 1, 1300);
    host::render(hwnd);
    host::run();
}

fn known_icon(p: &Path) -> &'static str {
    let d = user_dirs();
    if p == d.desktop { "folder_desktop" } else if p == d.downloads { "folder_downloads" } else if p == d.documents { "folder_documents" }
    else if p == d.pictures { "folder_pictures" } else if p == d.music { "folder_music" } else if p == d.videos { "folder_videos" }
    else if p == home() { "folder_user" } else { "folder" }
}

fn file_builtin(ext: &str) -> &'static str { crate::icons::builtin_for_ext(ext) }

impl Files {
    // ------------------------------------------------------------ навигация

    fn go(&mut self, loc: Loc, push: bool) {
        if loc != self.loc { self.nav_at = host::now(); }
        if let Some((_, c)) = self.job.take() { c.store(true, Ordering::Relaxed); }
        if push {
            self.hist.truncate(self.hi + if self.hist.is_empty() { 0 } else { 1 });
            self.hist.push(loc.clone());
            self.hi = self.hist.len() - 1;
        }
        let prev = self.loc.clone();
        self.loc = loc;
        self.path_edit = None;
        self.rename = None;
        self.band = None;
        self.sc.reset();
        if let Loc::Search { .. } = self.loc {} else { self.search.set(""); }
        // при возврате вверх выделить папку, из которой пришли
        if let (Loc::Dir(old), Loc::Dir(new)) = (&prev, &self.loc) {
            if old.parent() == Some(new.as_path()) && self.select_after.is_none() { self.select_after = Some(old.clone()); }
        }
        self.reload();
        let t = wide(&format!("{} — Mimi Files", self.loc.title()));
        unsafe { SetWindowTextW(self.hwnd, t.as_ptr()); }
        let d = self.loc.dir().map(|p| p.to_path_buf());
        self.drop.borrow_mut().cur_dir = d;
    }

    fn reload(&mut self) {
        let keep: Vec<PathBuf> = self.selected_paths();
        self.err = None;
        match self.loc.clone() {
            Loc::Home => { self.raw.clear(); self.recent = None; self.drives = fs::drives(); }
            Loc::Dir(p) => {
                match fs::list(&p) { Ok(v) => self.raw = v, Err(e) => { self.raw.clear(); self.err = Some(e); } }
                self.mtime = fs::dir_mtime(&p);
            }
            Loc::Bin => {
                self.bin = fs::bin_list();
                self.raw = self.bin.iter().map(|b| {
                    let name = b.orig.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    Entry { ext: fs::ext_of(&name, b.dir), name, path: b.rfile.clone(), dir: b.dir, size: b.size, mtime: b.deleted, attr: 0,
                            extra: b.orig.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default() }
                }).collect();
                self.bin_full = !self.bin.is_empty();
            }
            Loc::Search { root, q } => { self.raw.clear(); self.start_search(root, q); }
        }
        self.apply();
        // вернуть выделение
        let want: Vec<PathBuf> = match self.select_after.take() { Some(p) => { self.reveal = true; vec![p] } None => keep };
        for (i, e) in self.items.iter().enumerate() { if want.contains(&e.path) { self.sel[i] = true; self.cur = i; self.anchor = i; } }
    }

    fn apply(&mut self) {
        let mut v: Vec<Entry> = self.raw.iter().filter(|e| self.hidden || !e.hidden() || matches!(self.loc, Loc::Bin)).cloned().collect();
        let (sort, desc) = (self.sort, self.desc);
        v.sort_by(|a, b| {
            let dirs = b.dir.cmp(&a.dir);
            if dirs != std::cmp::Ordering::Equal { return dirs; }
            let o = match sort {
                Sort::Name => fs::natural_cmp(&a.name, &b.name),
                Sort::Date => a.mtime.cmp(&b.mtime).reverse(),
                Sort::Kind => a.kind().cmp(&b.kind()).then(fs::natural_cmp(&a.name, &b.name)),
                Sort::Size => a.size.cmp(&b.size).reverse().then(fs::natural_cmp(&a.name, &b.name)),
            };
            if desc { o.reverse() } else { o }
        });
        self.items = v;
        self.sel = vec![false; self.items.len()];
        self.cur = self.cur.min(self.items.len().saturating_sub(1));
    }

    fn start_search(&mut self, root: PathBuf, q: String) {
        let job = Arc::new(Mutex::new(Job { results: Vec::new(), done: false }));
        let cancel = Arc::new(AtomicBool::new(false));
        let (j2, c2, hw) = (job.clone(), cancel.clone(), self.hwnd as usize);
        let ql = q.to_lowercase();
        std::thread::spawn(move || {
            let mut stack = vec![root];
            let mut last = std::time::Instant::now();
            let mut batch = Vec::new();
            while let Some(d) = stack.pop() {
                if c2.load(Ordering::Relaxed) { return; }
                let Ok(list) = fs::list(&d) else { continue };
                for mut e in list {
                    if e.dir && e.attr & 0x400 == 0 { stack.push(e.path.clone()); }
                    if e.name.to_lowercase().contains(&ql) { e.extra = d.to_string_lossy().to_string(); batch.push(e); }
                }
                if !batch.is_empty() && last.elapsed().as_millis() > 150 {
                    let mut j = j2.lock().unwrap();
                    j.results.append(&mut batch);
                    if j.results.len() > 5000 { break; }
                    drop(j);
                    last = std::time::Instant::now();
                    unsafe { PostMessageW(hw as _, host::WM_APP_REDRAW, 0, 0); }
                }
            }
            let mut j = j2.lock().unwrap();
            j.results.append(&mut batch);
            j.done = true;
            unsafe { PostMessageW(hw as _, host::WM_APP_REDRAW, 0, 0); }
        });
        self.job = Some((job, cancel));
    }

    fn pump_search(&mut self) -> bool {
        let Some((job, _)) = &self.job else { return false };
        let mut j = job.lock().unwrap();
        if j.results.is_empty() { return !j.done; }
        let new: Vec<Entry> = std::mem::take(&mut j.results);
        let done = j.done;
        drop(j);
        let n0 = self.items.len();
        self.raw.extend(new.iter().cloned());
        self.items.extend(new.into_iter().filter(|e| self.hidden || !e.hidden()));
        self.sel.resize(self.items.len(), false);
        let _ = n0;
        !done
    }

    fn back(&mut self) { if self.hi > 0 { self.hi -= 1; let l = self.hist[self.hi].clone(); self.go(l, false); } }
    fn forward(&mut self) { if self.hi + 1 < self.hist.len() { self.hi += 1; let l = self.hist[self.hi].clone(); self.go(l, false); } }
    fn up(&mut self) {
        match &self.loc {
            Loc::Dir(p) => match p.parent() { Some(par) => self.go(Loc::Dir(par.to_path_buf()), true), None => self.go(Loc::Home, true) },
            Loc::Search { root, .. } => { let r = root.clone(); self.go(Loc::Dir(r), true) }
            Loc::Bin => self.go(Loc::Home, true),
            Loc::Home => {}
        }
    }

    // ------------------------------------------------------------ выделение и действия

    fn selected(&self) -> Vec<usize> { self.sel.iter().enumerate().filter(|(_, s)| **s).map(|(i, _)| i).collect() }
    fn selected_paths(&self) -> Vec<PathBuf> { self.selected().into_iter().filter_map(|i| self.items.get(i)).map(|e| e.path.clone()).collect() }
    fn select_only(&mut self, i: usize) { for s in &mut self.sel { *s = false; } if i < self.sel.len() { self.sel[i] = true; } self.cur = i; self.anchor = i; }

    fn toast(&mut self, s: impl Into<String>) { self.toast = Some((s.into(), host::now())); }

    fn open_entry(&mut self, i: usize, new_window: bool) {
        let Some(e) = self.items.get(i).cloned() else { return };
        if matches!(self.loc, Loc::Bin) { return; }
        if e.dir {
            if new_window { spawn_mimi(&["--files", &e.path.to_string_lossy()]); } else { self.go(Loc::Dir(e.path), true); }
            return;
        }
        if e.ext == "lnk" {
            if let Some(t) = crate::shell::apps::lnk_target(&e.path) {
                let tp = PathBuf::from(&t.0);
                if tp.is_dir() { self.go(Loc::Dir(tp), true); return; }
            }
        }
        let dir = e.path.parent().map(|p| p.to_string_lossy().to_string());
        open_away(e.path, dir);
    }

    /// быстрый просмотр: d — на сколько файлов сдвинуться
    fn look(&mut self, d: isize) {
        if matches!(self.loc, Loc::Bin | Loc::Home) || self.items.is_empty() { return; }
        let from = if self.sel.get(self.cur) == Some(&true) { Some(self.cur) } else { self.sel.iter().position(|s| *s) };
        let i = if let Some(c) = from { (c as isize + d).clamp(0, self.items.len() as isize - 1) as usize } else { 0 };
        if self.peek.as_ref().is_some_and(|p| p.path == self.items[i].path) { return; }
        self.select_only(i);
        self.reveal = true;
        // прошлое видео замолкает раньше, чем начнётся новое
        self.peek = None;
        self.peek = Some(peek::Peek::open(&self.items[i], self.hwnd));
    }

    fn open_selected(&mut self) {
        let s = self.selected();
        if s.len() == 1 { self.open_entry(s[0], false); return; }
        for i in s { if !self.items[i].dir { self.open_entry(i, false); } }
    }

    fn start_rename(&mut self) {
        if matches!(self.loc, Loc::Bin) { return; }
        let s = self.selected();
        let Some(&i) = s.first() else { return };
        let e = &self.items[i];
        let mut te = TextEdit::new(&e.name);
        // выделить имя без расширения
        let stem = if e.dir || !e.name.contains('.') { e.name.chars().count() } else { e.name.rfind('.').map(|b| e.name[..b].chars().count()).unwrap_or(0) };
        te.anchor = Some(0);
        te.caret = stem;
        self.rename = Some((e.path.clone(), te));
        self.reveal = true;
        self.cur = i;
    }

    fn commit_rename(&mut self) {
        let Some((p, te)) = self.rename.take() else { return };
        match fs::rename(&p, &te.text) {
            Ok(np) => { self.select_after = Some(np); self.reload(); }
            Err(e) => self.toast(e),
        }
    }

    fn new_folder(&mut self) {
        let Some(d) = self.loc.dir().map(|d| d.to_path_buf()) else { return };
        let p = fs::free_name(&d, "Новая папка", "");
        match std::fs::create_dir(&p) {
            Ok(()) => { self.select_after = Some(p); self.reload(); self.start_rename(); }
            Err(e) => self.toast(format!("Не получилось создать папку: {e}")),
        }
    }

    fn new_text(&mut self) {
        let Some(d) = self.loc.dir().map(|d| d.to_path_buf()) else { return };
        let p = fs::free_name(&d, "Новый текстовый документ", ".txt");
        match std::fs::write(&p, b"") {
            Ok(()) => { self.select_after = Some(p); self.reload(); self.start_rename(); }
            Err(e) => self.toast(format!("Не получилось создать файл: {e}")),
        }
    }

    fn copy(&mut self, cut: bool) {
        let p = self.selected_paths();
        if p.is_empty() || matches!(self.loc, Loc::Bin) { return; }
        if !clipboard_set_files(&p, cut) { self.toast("Буфер обмена занят другой программой. Попробуйте ещё раз."); return; }
        self.toast(format!("{} {}", if cut { "Вырезано:" } else { "Скопировано:" }, plural(p.len(), "объект", "объекта", "объектов")));
    }

    fn paste(&mut self) {
        let Some(d) = self.loc.dir().map(|d| d.to_path_buf()) else { return };
        let (files, cut) = clipboard_files();
        let h = self.hwnd;
        if files.is_empty() {
            host::later(move || {
                if !native::clip_inside().is_some_and(|o| native::hand_over(&o, &d)) { return; }
                host::with_view(h, |v| { let f = unsafe { &mut *(v as *mut dyn View as *mut Files) }; f.reload(); });
                host::redraw(h);
            });
            return;
        }
        host::later(move || {
            // буфер очищаем, только если файлы и правда переехали
            if cut { if fs::move_to(h, &files, &d) { clipboard_set_text(""); } } else { fs::copy_to(h, &files, &d); }
            host::with_view(h, |v| { let f = unsafe { &mut *(v as *mut dyn View as *mut Files) }; f.reload(); });
            host::redraw(h);
        });
    }

    fn delete(&mut self, forever: bool) {
        if matches!(self.loc, Loc::Bin) {
            let s = self.selected();
            if !s.is_empty() { self.confirm = Some(Confirm::BinDelete(s)); }
            return;
        }
        let p = self.selected_paths();
        if p.is_empty() { return; }
        if forever { self.confirm = Some(Confirm::Forever(p)); return; }
        let h = self.hwnd;
        host::later(move || {
            fs::recycle(h, &p);
            host::with_view(h, |v| { let f = unsafe { &mut *(v as *mut dyn View as *mut Files) }; BIN_GEN.fetch_add(1, Ordering::SeqCst); f.reload(); f.bin_full = !fs::bin_is_empty(); });
            crate::sounds::play_any("recycle");
            host::redraw(h);
        });
    }

    fn bin_restore(&mut self, idx: Vec<usize>) {
        let items: Vec<BinItem> = idx.iter().filter_map(|&i| self.items.get(i)).filter_map(|e| self.bin.iter().find(|b| b.rfile == e.path).cloned()).collect();
        let errs = fs::bin_restore(&items);
        if errs.is_empty() { self.toast(format!("Восстановлено: {}", plural(items.len(), "объект", "объекта", "объектов"))); } else { self.toast("Часть объектов не восстановилась."); }
        self.reload();
    }

    fn pin_toggle(&mut self, p: PathBuf) {
        if let Some(i) = self.pins.iter().position(|x| *x == p) { self.pins.remove(i); } else { self.pins.push(p); }
        let v: Vec<String> = self.pins.iter().map(|p| p.to_string_lossy().to_string()).collect();
        reg_set_multi(HKCU, MIMI_KEY, "FilesPins", &v);
    }

    fn set_sort(&mut self, s: Sort) {
        if self.sort == s { self.desc = !self.desc; } else { self.sort = s; self.desc = false; }
        set_setting("FilesSort", match s { Sort::Name => "name", Sort::Date => "date", Sort::Kind => "kind", Sort::Size => "size" });
        set_flag("FilesDesc", self.desc);
        let keep = self.selected_paths();
        self.apply();
        for (i, e) in self.items.iter().enumerate() { if keep.contains(&e.path) { self.sel[i] = true; } }
    }

    fn native_menu(&mut self, ui: &Ui, paths: Vec<PathBuf>) {
        let h = ui.hwnd;
        let mut pt = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut pt); }
        let ext = ui.inp.shift;
        host::later(move || {
            let r = native::context_menu(h, &paths, pt.x, pt.y, ext);
            host::with_view(h, |v| {
                let f = unsafe { &mut *(v as *mut dyn View as *mut Files) };
                match r.as_deref() {
                    Some("rename") => f.start_rename(),
                    Some(_) => f.reload(),
                    None => {}
                }
            });
            host::redraw(h);
        });
    }

    fn item_menu(&mut self, x: f32, y: f32) {
        let paths = self.selected_paths();
        if paths.is_empty() { return; }
        if matches!(self.loc, Loc::Bin) {
            self.ctx = Ctx::Bin(self.selected());
            self.menu.show(x, y, vec![MenuItem::new("Восстановить", Some(Ic::Undo)), MenuItem::new("Удалить навсегда", Some(Ic::Trash)).danger()], 1);
            return;
        }
        let one = paths.len() == 1;
        let dir = one && paths[0].is_dir();
        let exe = one && matches!(fs::ext_of(&paths[0].to_string_lossy(), false).as_str(), "exe" | "msi" | "bat" | "cmd");
        let pinned = one && self.pins.contains(&paths[0]);
        let mut items = vec![MenuItem::new("Открыть", Some(Ic::External))];
        if dir { items.push(MenuItem::new("Открыть в новом окне", Some(Ic::Plus))); items.push(MenuItem::new(if pinned { "Убрать из избранного" } else { "В избранное" }, Some(Ic::Star))); }
        else { items.push(MenuItem::new("Открыть с помощью…", Some(Ic::Apps)).off(!one)); }
        if one && !dir { items.push(MenuItem::new("Быстрый просмотр", Some(Ic::Eye)).hint("Пробел")); }
        if exe { items.push(MenuItem::new("От имени администратора", Some(Ic::Shield))); }
        if crate::room::fits(&paths) { items.push(MenuItem::new("Открыть в комнате Mimi", Some(Ic::Lock))); }
        if crate::draw::fits(&paths) { items.push(MenuItem::new("Дорисовать", Some(Ic::Pencil))); }
        if crate::sys::virustotal::fits(&paths) { items.push(MenuItem::new("Проверить на VirusTotal", Some(Ic::VirusTotal))); }
        if one && paths[0].extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) { items.push(MenuItem::new("Обрезать", Some(Ic::Video))); }
        items.push(MenuItem::new("Вырезать", Some(Ic::Cut)).sep().hint("Ctrl+X"));
        items.push(MenuItem::new("Копировать", Some(Ic::Copy)).hint("Ctrl+C"));
        items.push(MenuItem::new("Переименовать", Some(Ic::Pencil)).hint("F2").off(!one));
        items.push(MenuItem::new("Удалить", Some(Ic::Trash)).hint("Del").danger());
        items.push(MenuItem::new("Копировать путь", Some(Ic::Copy)).sep());
        if matches!(self.loc, Loc::Search { .. }) { items.push(MenuItem::new("Показать в папке", Some(Ic::Folder))); }
        items.push(MenuItem::new("Свойства", Some(Ic::Info)));
        items.push(MenuItem::new("Ещё…", Some(Ic::Dots)).sep());
        self.ctx = Ctx::Items(paths);
        self.menu.show(x, y, items, 2);
    }

    fn blank_menu(&mut self, x: f32, y: f32) {
        if matches!(self.loc, Loc::Bin) {
            self.ctx = Ctx::BinBlank;
            self.menu.show(x, y, vec![MenuItem::new("Очистить корзину", Some(Ic::Trash)).danger().off(self.items.is_empty()), MenuItem::new("Обновить", Some(Ic::Refresh)).hint("F5")], 3);
            return;
        }
        let can = self.loc.dir().is_some();
        let has = !clipboard_files().0.is_empty() || native::clip_inside().is_some();
        self.ctx = Ctx::Blank;
        self.menu.show(x, y, vec![
            MenuItem::new("Вставить", Some(Ic::Paste)).hint("Ctrl+V").off(!can || !has),
            MenuItem::new("Новая папка", Some(Ic::Folder)).sep().hint("Ctrl+Shift+N").off(!can),
            MenuItem::new("Текстовый документ", Some(Ic::Doc)).off(!can),
            MenuItem::new(if self.grid { "Вид: список" } else { "Вид: значки" }, Some(if self.grid { Ic::List } else { Ic::Grid })).sep(),
            MenuItem::new(if self.hidden { "Не показывать скрытые" } else { "Показывать скрытые" }, Some(if self.hidden { Ic::Hide } else { Ic::Eye })),
            MenuItem::new("Обновить", Some(Ic::Refresh)).hint("F5"),
            MenuItem::new("Терминал здесь", Some(Ic::Terminal)).sep().off(!can),
            MenuItem::new("Свойства папки", Some(Ic::Info)).off(!can),
        ], 4);
    }

    fn menu_pick(&mut self, ui: &mut Ui, i: usize) {
        let tag = self.menu.tag;
        let label = self.menu.items.get(i).map(|m| m.label.clone()).unwrap_or_default();
        match tag {
            1 => if let Ctx::Bin(idx) = &self.ctx {
                let idx = idx.clone();
                if i == 0 { self.bin_restore(idx); } else { self.confirm = Some(Confirm::BinDelete(idx)); }
            },
            2 => {
                let Ctx::Items(paths) = &self.ctx else { return };
                let paths = paths.clone();
                match label.as_str() {
                    "Открыть" => self.open_selected(),
                    "Открыть в новом окне" => { spawn_mimi(&["--files", &paths[0].to_string_lossy()]); }
                    "В избранное" | "Убрать из избранного" => self.pin_toggle(paths[0].clone()),
                    "Открыть с помощью…" => fs::open_with(&paths[0]),
                    "От имени администратора" => { shell_open(&paths[0].to_string_lossy(), None, Some("runas"), None); }
                    "Быстрый просмотр" => self.look(0),
                    "Обрезать" => { spawn_mimi(&["--clip", &paths[0].to_string_lossy()]); }
                    "Открыть в комнате Mimi" => crate::room::ask(&paths[0]),
                    "Дорисовать" => crate::draw::open_file(&paths[0]),
                    "Проверить на VirusTotal" => { crate::sys::virustotal::check(&paths); self.toast("Проверяю, отчёт откроется в браузере"); }
                    "Вырезать" => self.copy(true),
                    "Копировать" => self.copy(false),
                    "Переименовать" => self.start_rename(),
                    "Удалить" => self.delete(ui.inp.shift),
                    "Копировать путь" => { let s: Vec<String> = paths.iter().map(|p| format!("\"{}\"", p.to_string_lossy())).collect(); clipboard_set_text(&s.join(" ")); self.toast("Путь скопирован"); }
                    "Показать в папке" => { self.select_after = Some(paths[0].clone()); if let Some(par) = paths[0].parent() { self.go(Loc::Dir(par.to_path_buf()), true); } }
                    "Свойства" => fs::properties(&paths),
                    "Ещё…" => self.native_menu(ui, paths),
                    _ => {}
                }
            }
            3 => match i { 0 => self.confirm = Some(Confirm::BinEmpty), _ => self.reload() },
            4 => match i {
                0 => self.paste(),
                1 => self.new_folder(),
                2 => self.new_text(),
                3 => { self.grid = !self.grid; set_setting("FilesView", if self.grid { "grid" } else { "list" }); }
                4 => { self.hidden = !self.hidden; set_flag("FilesHidden", self.hidden); self.apply(); }
                5 => self.reload(),
                6 => if let Some(d) = self.loc.dir() { crate::term::open(&["--dir", &d.to_string_lossy()]); },
                _ => if let Some(d) = self.loc.dir() { fs::properties(&[d.to_path_buf()]); },
            },
            5 => if let Ctx::Side(p) = &self.ctx {
                let p = p.clone();
                match i { 0 => { spawn_mimi(&["--files", &p.to_string_lossy()]); } 1 => self.pin_toggle(p), _ => fs::properties(&[p]) }
            },
            6 => match i { 0 => self.new_folder(), _ => self.new_text() },
            7 => match i { 0 => self.set_sort(Sort::Name), 1 => self.set_sort(Sort::Date), 2 => self.set_sort(Sort::Kind), _ => self.set_sort(Sort::Size) },
            _ => {}
        }
    }

    // ------------------------------------------------------------ отрисовка частей

    fn toolbar(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let y = 10.0;
        let mut x = SIDE + 12.0;
        for (ic, en, k) in [(Ic::Back, self.hi > 0, 0), (Ic::Forward, self.hi + 1 < self.hist.len(), 1), (Ic::Up, !matches!(self.loc, Loc::Home), 2), (Ic::Refresh, true, 3)] {
            ui.nodrag(x, y, 38.0, 38.0);
            let col = if en { p.ink } else { p.faint };
            if icon_button(ui, x, y + 1.0, 36.0, ic, col) && en {
                match k { 0 => self.back(), 1 => self.forward(), 2 => self.up(), _ => { self.reload(); self.drives = fs::drives(); } }
            }
            x += 40.0;
        }
        x += 6.0;
        let sw = 210.0;
        let right = ui.w - 42.0 * 3.0 - 18.0;
        let pw = (right - sw - 10.0 - x).max(120.0);
        ui.nodrag(x, y, pw, 40.0);
        // строка пути: «крошки» или редактирование
        if let Some(te) = &mut self.path_edit {
            let r = edit(ui, PATH_FID, te, x, y, pw, 40.0, "Путь к папке", Some(Ic::Folder));
            if ui.inp.focus != PATH_FID && !r.focused { ui.inp.focus = PATH_FID; }
            if r.submit {
                let t = expand_env(te.text.trim().trim_matches('"'));
                let pth = PathBuf::from(&t);
                if pth.is_dir() { self.go(Loc::Dir(pth), true); }
                else if pth.exists() { shell_open(&t, None, None, None); self.path_edit = None; }
                else if t.contains(':') && !t.contains('\\') || t.starts_with("http") { shell_open(&t, None, None, None); self.path_edit = None; }
                else { self.toast("Такого пути нет."); }
            }
            if r.cancel { self.path_edit = None; ui.inp.focus = 0; }
        } else {
            let hov = ui.hover(x, y, pw, 40.0);
            ui.c.rrect(x, y, pw, 40.0, 13.0, if hov { p.press } else { p.surface });
            let segs: Vec<(String, Loc)> = match &self.loc {
                Loc::Home => vec![("Главная".into(), Loc::Home)],
                Loc::Bin => vec![("Главная".into(), Loc::Home), ("Корзина".into(), Loc::Bin)],
                Loc::Search { root, q } => {
                    let mut v: Vec<(String, Loc)> = Vec::new();
                    v.push((root.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| root.to_string_lossy().to_string()), Loc::Dir(root.clone())));
                    v.push((format!("Поиск «{q}»"), self.loc.clone()));
                    v
                }
                Loc::Dir(pth) => {
                    let mut v: Vec<(String, Loc)> = Vec::new();
                    let mut acc = PathBuf::new();
                    for c in pth.components() {
                        acc.push(c.as_os_str());
                        if let std::path::Component::RootDir = c { continue; }
                        let mut name = c.as_os_str().to_string_lossy().to_string();
                        if name.ends_with(':') { acc.push("\\"); }
                        if let std::path::Component::Prefix(_) = c { name = name.trim_end_matches('\\').to_string(); }
                        v.push((name, Loc::Dir(acc.clone())));
                    }
                    v
                }
            };
            icon(ui.c, match self.loc { Loc::Home => Ic::Home, Loc::Bin => Ic::Trash, Loc::Search { .. } => Ic::Search, _ => Ic::Folder }, x + 12.0, y + 11.0, 18.0, p.accent);
            // уместить с конца
            let avail = pw - 50.0;
            let widths: Vec<f32> = segs.iter().map(|s| ui.c.text_width(F::Semi, 13.5, &s.0).min(220.0) + 30.0).collect();
            let mut start = 0;
            while start + 1 < segs.len() && widths[start..].iter().sum::<f32>() > avail { start += 1; }
            let mut sx = x + 38.0;
            if start > 0 { ui.c.text(F::Semi, 13.5, sx, y + 25.0, p.muted, "…"); sx += 18.0; }
            let mut clicked_seg = false;
            for (i, (name, l)) in segs.iter().enumerate().skip(start) {
                let tw = ui.c.text_width(F::Semi, 13.5, name).min(220.0);
                let last = i + 1 == segs.len();
                let sh = ui.hover(sx - 6.0, y + 5.0, tw + 12.0, 30.0);
                if sh && !last { ui.c.rrect(sx - 6.0, y + 5.0, tw + 12.0, 30.0, 9.0, p.card); ui.cursor(Cursor::Hand); }
                ui.c.text_fit(if last { F::Bold } else { F::Semi }, 13.5, sx, y + 25.0, tw + 1.0, if last { p.ink } else { p.muted }, name);
                if !last && ui.clicked(sx - 6.0, y + 5.0, tw + 12.0, 30.0) { let l = l.clone(); self.go(l, true); clicked_seg = true; }
                sx += tw + 8.0;
                if !last { icon(ui.c, Ic::ChevRight, sx, y + 13.0, 14.0, p.faint); sx += 22.0; }
            }
            if !clicked_seg && ui.clicked(x, y, pw, 40.0) {
                let mut te = TextEdit::new(&self.loc.dir().map(|d| d.to_string_lossy().to_string()).unwrap_or_default());
                te.select_all();
                self.path_edit = Some(te);
                ui.inp.focus = PATH_FID;
            }
        }
        // поиск в папке
        let sx = right - sw;
        ui.nodrag(sx, y, sw, 40.0);
        let ph = match &self.loc { Loc::Home | Loc::Bin => "Поиск в папке пользователя".to_string(), _ => format!("Поиск: {}", self.loc.title()) };
        let r = edit(ui, SEARCH_FID, &mut self.search, sx, y, sw, 40.0, &ph, Some(Ic::Search));
        if r.submit && !self.search.text.trim().is_empty() {
            let root = match &self.loc { Loc::Dir(p) => p.clone(), Loc::Search { root, .. } => root.clone(), _ => home() };
            let q = self.search.text.trim().to_string();
            self.go(Loc::Search { root, q }, true);
        }
        if r.cancel {
            self.search.set("");
            if let Loc::Search { root, .. } = &self.loc { let r = root.clone(); self.go(Loc::Dir(r), true); }
            ui.inp.focus = 0;
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        ui.p = p;
        ui.c.rect(0.0, 0.0, SIDE, ui.h, p.side);
        ui.caption(0.0, 0.0, SIDE, 56.0);
        ui.c.image(&art::get(Pose::Head), 18.0, 13.0, 36.0, 36.0, 1.0);
        ui.c.text(F::Extra, 18.0, 64.0, 37.5, p.ink, "Файлы");
        let (x, y, w, h) = (12.0, TOP + 4.0, SIDE - 26.0, ui.h - TOP - 14.0);
        if host::now() - self.drives_at > 5.0 { self.drives = fs::drives(); self.drives_at = host::now(); }
        let d = user_dirs();
        let mut rows: Vec<(Option<&'static str>, String, Option<Loc>, f32, Option<usize>)> = Vec::new();
        rows.push((Some("this_pc"), "Главная".into(), Some(Loc::Home), 38.0, None));
        rows.push((Some("folder_user"), user_name(), Some(Loc::Dir(home())), 38.0, None));
        for (ic, n, pth) in [("folder_desktop", "Рабочий стол", &d.desktop), ("folder_downloads", "Загрузки", &d.downloads), ("folder_documents", "Документы", &d.documents),
                             ("folder_pictures", "Изображения", &d.pictures), ("folder_music", "Музыка", &d.music), ("folder_videos", "Видео", &d.videos)] {
            rows.push((Some(ic), n.into(), Some(Loc::Dir(pth.clone())), 38.0, None));
        }
        if !self.pins.is_empty() {
            rows.push((None, "Избранное".into(), None, 34.0, None));
            for pth in self.pins.clone() {
                let n = pth.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| pth.to_string_lossy().to_string());
                rows.push((Some("folder_favorite"), n, Some(Loc::Dir(pth)), 38.0, None));
            }
        }
        rows.push((None, "Диски".into(), None, 34.0, None));
        for (i, dr) in self.drives.iter().enumerate() { rows.push((Some(dr.icon()), dr.title(), Some(Loc::Dir(dr.root.clone())), 50.0, Some(i))); }
        rows.push((None, String::new(), None, 12.0, None));
        rows.push((Some(if self.bin_full { "recycle_full" } else { "recycle_empty" }), "Корзина".into(), Some(Loc::Bin), 38.0, None));
        let content: f32 = rows.iter().map(|r| r.3).sum::<f32>() + 8.0;
        let off = scroll_begin(ui, 0x51DE, &mut self.sc_side, x, y, w + 6.0, h);
        let mut cy = y - off;
        let drop_hover = self.drop.borrow().hover.clone();
        let mut targets = Vec::new();
        for (ic, name, loc, rh, drive) in rows {
            if loc.is_none() {
                if !name.is_empty() { label(ui.c, x + 12.0, cy + 24.0, &name, p.muted); }
                cy += rh;
                continue;
            }
            let loc = loc.unwrap();
            let active = self.loc == loc || matches!((&self.loc, &loc), (Loc::Search { root, .. }, Loc::Dir(d)) if root == d);
            let hov = ui.hover(x, cy, w, rh - 2.0);
            let dir_p = if let Loc::Dir(dp) = &loc { Some(dp.clone()) } else { None };
            let is_drop = dir_p.is_some() && drop_hover == dir_p;
            if active { ui.c.rrect(x, cy, w, rh - 2.0, 13.0, p.glow); } else if hov || is_drop { ui.c.rrect(x, cy, w, rh - 2.0, 13.0, p.side_in); }
            let ink = if active { p.on_accent } else { p.ink };
            if hov { ui.cursor(Cursor::Hand); }
            if let Some(img) = ic.and_then(crate::icons::builtin) { ui.c.image(&img, x + 10.0, cy + if drive.is_some() { 9.0 } else { 7.0 }, 22.0, 22.0, 1.0); }
            let ty = if drive.is_some() { cy + 22.0 } else { cy + 24.0 };
            ui.c.text_fit(if active { F::Extra } else { F::Bold }, 14.0, x + 42.0, ty, w - 52.0, ink, &name);
            if let Some(di) = drive {
                let dr = &self.drives[di];
                if dr.total > 0 && dr.kind != 5 {
                    let used = 1.0 - dr.free as f32 / dr.total as f32;
                    progress(ui.c, x + 42.0, cy + 31.0, w - 56.0, 5.0, used, if active { ink.a(50) } else { p.off }, if active { ink } else if used > 0.9 { Rgba::rgb(240, 128, 120) } else { p.glow });
                }
            }
            if let Some(dp) = &dir_p { targets.push((x, cy.max(y), w, rh - 2.0, dp.clone())); }
            if ui.clicked(x, cy, w, rh - 2.0) { self.go(loc.clone(), true); }
            if ui.rclicked(x, cy, w, rh - 2.0) {
                if let Some(dp) = dir_p {
                    let pinned = self.pins.contains(&dp);
                    self.ctx = Ctx::Side(dp);
                    self.menu.show(ui.inp.mx, ui.inp.my, vec![MenuItem::new("Открыть в новом окне", Some(Ic::Plus)), MenuItem::new(if pinned { "Убрать из избранного" } else { "В избранное" }, Some(Ic::Star)), MenuItem::new("Свойства", Some(Ic::Info))], 5);
                } else if loc == Loc::Bin {
                    self.ctx = Ctx::BinBlank;
                    self.menu.show(ui.inp.mx, ui.inp.my, vec![MenuItem::new("Очистить корзину", Some(Ic::Trash)).danger().off(!self.bin_full)], 3);
                }
            }
            cy += rh;
        }
        scroll_end(ui, 0x51DE, &mut self.sc_side, x, y, w + 6.0, h, content);
        self.drop.borrow_mut().targets.extend(targets.into_iter().filter(|t| t.1 < y + h));
        ui.p = base;
    }

    fn header(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        let title = self.loc.title();
        ui.c.text_fit(F::Extra, 21.0, x + 22.0, y + 38.0, w - 330.0, p.ink, &title);
        let mut bx = x + w - 16.0;
        if !matches!(self.loc, Loc::Home) {
            // вид
            bx -= 84.0;
            ui.c.rrect(bx, y + 16.0, 84.0, 36.0, 13.0, if p.dark { p.bg } else { p.hover });
            for (i, ic) in [Ic::Grid, Ic::List].iter().enumerate() {
                let ix = bx + 4.0 + i as f32 * 40.0;
                let on = (i == 0) == self.grid;
                if on { ui.c.rrect(ix, y + 20.0, 36.0, 28.0, 10.0, p.nav); }
                if ui.hover(ix, y + 20.0, 36.0, 28.0) { ui.cursor(Cursor::Hand); }
                icon(ui.c, *ic, ix + 9.0, y + 25.0, 18.0, if on { p.on_nav } else { p.muted });
                if ui.clicked(ix, y + 20.0, 36.0, 28.0) { self.grid = i == 0; set_setting("FilesView", if self.grid { "grid" } else { "list" }); }
            }
            // сортировка
            bx -= 44.0;
            if icon_button(ui, bx, y + 16.0, 36.0, Ic::Sort, p.ink) {
                let mark = |s: Sort| if self.sort == s { if self.desc { " ↓" } else { " ↑" } } else { "" };
                self.menu.show(bx - 150.0, y + 56.0, vec![
                    MenuItem::new(&format!("По имени{}", mark(Sort::Name)), Some(Ic::Sort)),
                    MenuItem::new(&format!("По дате{}", mark(Sort::Date)), Some(Ic::Calendar)),
                    MenuItem::new(&format!("По типу{}", mark(Sort::Kind)), Some(Ic::Doc)),
                    MenuItem::new(&format!("По размеру{}", mark(Sort::Size)), Some(Ic::Disk)),
                ], 7);
            }
        }
        if self.loc.dir().is_some() {
            bx -= 106.0;
            if button(ui, bx, y + 16.0, 98.0, 36.0, "Создать", Btn::Primary) {
                self.menu.show(bx, y + 56.0, vec![MenuItem::new("Папку", Some(Ic::Folder)).hint("Ctrl+Shift+N"), MenuItem::new("Текстовый документ", Some(Ic::Doc))], 6);
            }
            if self.items.iter().any(|_| false) {}
        }
        if matches!(self.loc, Loc::Bin) && !self.items.is_empty() {
            bx -= 168.0;
            if button(ui, bx, y + 16.0, 160.0, 36.0, "Очистить корзину", Btn::Danger) { self.confirm = Some(Confirm::BinEmpty); }
            let s = self.selected();
            if !s.is_empty() {
                bx -= 138.0;
                if button(ui, bx, y + 16.0, 130.0, 36.0, "Восстановить", Btn::Soft) { self.bin_restore(s); }
            }
        }
    }

    fn home_page(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        let off = scroll_begin(ui, 0x40E, &mut self.sc, x, y, w, h);
        let mut cy = y + 6.0 - off;
        let lx = x + 22.0;
        let iw = w - 44.0;
        label(ui.c, lx, cy + 14.0, "Папки", p.muted);
        cy += 26.0;
        let d = user_dirs();
        let folders = [("folder_desktop", "Рабочий стол", d.desktop.clone()), ("folder_downloads", "Загрузки", d.downloads.clone()), ("folder_documents", "Документы", d.documents.clone()),
                       ("folder_pictures", "Изображения", d.pictures.clone()), ("folder_music", "Музыка", d.music.clone()), ("folder_videos", "Видео", d.videos.clone())];
        let cols = ((iw + 12.0) / 172.0).floor().max(2.0) as usize;
        let cw = (iw - (cols - 1) as f32 * 12.0) / cols as f32;
        let mut targets = Vec::new();
        for (i, (ic, n, pth)) in folders.iter().enumerate() {
            let fx = lx + (i % cols) as f32 * (cw + 12.0);
            let fy = cy + (i / cols) as f32 * 74.0;
            let hov = ui.hover(fx, fy, cw, 64.0);
            let dropping = self.drop.borrow().hover.as_ref() == Some(pth);
            ui.c.rrect(fx, fy, cw, 64.0, 12.0, if hov || dropping { p.hover } else { p.bg });
            if hov { ui.cursor(Cursor::Hand); }
            if let Some(img) = crate::icons::builtin(ic) { ui.c.image(&img, fx + 12.0, fy + 12.0, 40.0, 40.0, 1.0); }
            ui.c.text_fit(F::Bold, 14.0, fx + 62.0, fy + 38.0, cw - 70.0, p.ink, n);
            targets.push((fx, fy, cw, 64.0, pth.clone()));
            if ui.clicked(fx, fy, cw, 64.0) { self.go(Loc::Dir(pth.clone()), true); }
        }
        cy += ((folders.len() + cols - 1) / cols) as f32 * 74.0 + 10.0;
        label(ui.c, lx, cy + 14.0, "Диски", p.muted);
        cy += 26.0;
        let dcols = ((iw + 12.0) / 270.0).floor().max(1.0) as usize;
        let dw = (iw - (dcols - 1) as f32 * 12.0) / dcols as f32;
        let drives = self.drives.clone();
        for (i, dr) in drives.iter().enumerate() {
            let fx = lx + (i % dcols) as f32 * (dw + 12.0);
            let fy = cy + (i / dcols) as f32 * 90.0;
            let hov = ui.hover(fx, fy, dw, 80.0);
            ui.c.rrect(fx, fy, dw, 80.0, 12.0, if hov { p.hover } else { p.bg });
            if hov { ui.cursor(Cursor::Hand); }
            if let Some(img) = crate::icons::builtin(dr.icon()) { ui.c.image(&img, fx + 12.0, fy + 16.0, 46.0, 46.0, 1.0); }
            ui.c.text_fit(F::Bold, 14.0, fx + 70.0, fy + 28.0, dw - 82.0, p.ink, &dr.title());
            if dr.total > 0 {
                let used = 1.0 - dr.free as f32 / dr.total as f32;
                progress(ui.c, fx + 70.0, fy + 40.0, dw - 86.0, 7.0, used, p.line, if used > 0.9 { p.danger } else { p.accent });
                ui.c.text(F::Medium, 12.0, fx + 70.0, fy + 66.0, p.muted, &format!("Свободно {} из {}", fmt_size(dr.free), fmt_size(dr.total)));
            }
            targets.push((fx, fy, dw, 80.0, dr.root.clone()));
            if ui.clicked(fx, fy, dw, 80.0) { self.go(Loc::Dir(dr.root.clone()), true); }
        }
        cy += ((drives.len() + dcols - 1) / dcols.max(1)) as f32 * 90.0 + 10.0;
        if self.recent.is_none() { self.recent = Some(fs::recent(10)); }
        let recent = self.recent.clone().unwrap_or_default();
        if !recent.is_empty() {
            label(ui.c, lx, cy + 14.0, "Недавние файлы", p.muted);
            cy += 24.0;
            for e in &recent {
                let hov = ui.hover(lx - 6.0, cy, iw + 12.0, 40.0);
                if hov { ui.c.rrect(lx - 6.0, cy, iw + 12.0, 40.0, 11.0, p.hover); ui.cursor(Cursor::Hand); }
                self.draw_file_icon(ui, e, lx + 2.0, cy + 6.0, 28.0, false);
                ui.c.text_fit(F::Semi, 13.5, lx + 42.0, cy + 25.0, iw * 0.45, p.ink, &e.name);
                let par = e.path.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                ui.c.text_fit(F::Medium, 12.5, lx + iw * 0.5, cy + 25.0, iw * 0.32, p.muted, &par);
                ui.c.text_right(F::Medium, 12.5, lx + iw - 4.0, cy + 25.0, p.muted, &fmt_filetime(e.mtime));
                if ui.clicked(lx - 6.0, cy, iw + 12.0, 40.0) {
                    let dir = e.path.parent().map(|x| x.to_string_lossy().to_string());
                    open_away(e.path.clone(), dir);
                }
                cy += 42.0;
            }
        }
        cy += 8.0;
        ui.c.text(F::Medium, 13.0, lx, cy + 18.0, p.faint, "Ctrl+L — ввести путь, F3 — поиск, Ctrl+Shift+N — новая папка");
        cy += 34.0;
        let content = cy + off - y + 16.0;
        scroll_end(ui, 0x40E, &mut self.sc, x, y, w, h, content);
        let mut d = self.drop.borrow_mut();
        d.targets.extend(targets.into_iter().filter(|t| t.1 + t.3 > y && t.1 < y + h));
    }

    fn draw_file_icon(&mut self, ui: &mut Ui, e: &Entry, x: f32, y: f32, s: f32, thumbs: bool) {
        if e.dir {
            let n = if matches!(self.loc, Loc::Bin) { "folder" } else { known_icon(&e.path) };
            if let Some(img) = crate::icons::builtin(n) { ui.c.image(&img, x, y, s, s, 1.0); }
            return;
        }
        let path = e.path.to_string_lossy().to_string();
        if thumbs && (fs::is_image(&e.ext) || fs::is_video(&e.ext)) && !matches!(self.loc, Loc::Bin) {
            let px = ((s * ui.c.s) as u32).next_power_of_two().clamp(64, 256);
            if let Some(img) = self.ld.get(&path, px, true) {
                let (iw, ih) = (img.w() as f32, img.h() as f32);
                let k = (s / iw).min(s / ih);
                let (dw, dh) = (iw * k, ih * k);
                let (dx, dy) = (x + (s - dw) / 2.0, y + (s - dh) / 2.0);
                ui.c.shadow(dx, dy, dw, dh, 6.0, 6.0, ui.p.shadow, 40);
                ui.c.push_clip(dx, dy, dw, dh);
                ui.c.image(&img, dx, dy, dw, dh, 1.0);
                ui.c.pop_clip();
                return;
            }
            if !self.ld.failed(&path, px, true) {
                if let Some(img) = crate::icons::builtin(file_builtin(&e.ext)) { ui.c.image(&img, x, y, s, s, 0.5); }
                return;
            }
        }
        // программы и ярлыки — свой значок; остальное — значок типа (системный, в стиле MimiOS)
        let own = matches!(e.ext.as_str(), "exe" | "lnk" | "url" | "ico" | "msi" | "cpl" | "scr");
        if own && !matches!(self.loc, Loc::Bin) {
            let px = ((s * ui.c.s) as u32).next_power_of_two().clamp(32, 256);
            if let Some(img) = self.ld.get(&path, px, false) { ui.c.image(&img, x, y, s, s, 1.0); return; }
        }
        if let Some(img) = crate::icons::builtin(file_builtin(&e.ext)) { ui.c.image(&img, x, y, s, s, 1.0); }
    }

    fn layout(&mut self, lw: f32) -> (usize, f32) {
        self.rects.clear();
        if self.grid {
            let cols = ((lw - 16.0) / CELL_W).floor().max(1.0) as usize;
            let cw = (lw - 16.0) / cols as f32;
            for i in 0..self.items.len() {
                self.rects.push((8.0 + (i % cols) as f32 * cw + (cw - CELL_W + 8.0) / 2.0, 8.0 + (i / cols) as f32 * CELL_H, CELL_W - 8.0, CELL_H - 6.0));
            }
            let rows = self.items.len().div_ceil(cols);
            (cols, 16.0 + rows as f32 * CELL_H)
        } else {
            for i in 0..self.items.len() { self.rects.push((8.0, LIST_HEAD + 4.0 + i as f32 * ROW_H, lw - 24.0, ROW_H - 2.0)); }
            (1, LIST_HEAD + 12.0 + self.items.len() as f32 * ROW_H)
        }
    }

    fn list_area(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        let searching = self.pump_search();
        if searching { ui.animate_slow(); }
        // пустые состояния и ошибки — с Mimi
        if let Some(e) = self.err.clone() {
            let mw = art::draw(ui.c, Pose::Oops, x + w / 2.0 - 160.0, y + h / 2.0 + 70.0, 180.0);
            ui.c.text(F::Extra, 17.0, x + w / 2.0 - 160.0 + mw + 10.0, y + h / 2.0 - 10.0, p.ink, "Ой!");
            ui.c.text(F::Medium, 13.5, x + w / 2.0 - 160.0 + mw + 10.0, y + h / 2.0 + 14.0, p.muted, &e);
            return;
        }
        if self.items.is_empty() && !searching {
            let (pose, t1, t2) = match &self.loc {
                Loc::Bin => (Pose::Happy, "Корзина пуста", "Чистота и порядок!"),
                Loc::Search { .. } => (Pose::Oops, "Ничего не нашлось", "Попробуйте другое слово."),
                _ => (Pose::Hello, "Здесь пусто", "Перетащите сюда файлы или создайте папку."),
            };
            let mw = art::draw(ui.c, pose, x + w / 2.0 - 170.0, y + h / 2.0 + 80.0, 190.0);
            ui.c.text(F::Extra, 17.0, x + w / 2.0 - 170.0 + mw + 12.0, y + h / 2.0 - 6.0, p.ink, t1);
            ui.c.text(F::Medium, 13.5, x + w / 2.0 - 170.0 + mw + 12.0, y + h / 2.0 + 18.0, p.muted, t2);
            if ui.rclicked(x, y, w, h) { let (mx, my) = (ui.inp.mx, ui.inp.my); self.blank_menu(mx, my); }
            return;
        }
        let (cols, content) = self.layout(w);
        // показать текущий элемент
        if self.reveal {
            self.reveal = false;
            if let Some(r) = self.rects.get(self.cur) {
                let top = if self.grid { 0.0 } else { LIST_HEAD };
                self.sc.view = h;
                self.sc.content = content;
                self.sc.reveal(r.1 - 8.0 - top, r.1 + r.3 + 8.0);
            }
        }
        let off = scroll_begin(ui, 0x7157, &mut self.sc, x, y, w, h);
        let is_bin = matches!(self.loc, Loc::Bin);
        let is_search = matches!(self.loc, Loc::Search { .. });
        // заголовок списка
        if !self.grid {
            let hy = y - off;
            let cols_x = [x + 16.0, x + w * 0.50, x + w * 0.70, x + w - 24.0];
            let names = if is_bin { ["Имя", "Удалён", "Откуда", "Размер"] } else if is_search { ["Имя", "Изменён", "Папка", "Размер"] } else { ["Имя", "Изменён", "Тип", "Размер"] };
            let sorts = [Sort::Name, Sort::Date, Sort::Kind, Sort::Size];
            for i in 0..4 {
                let (tx, tw) = if i == 3 { (cols_x[3] - 90.0, 90.0) } else { (cols_x[i] - 6.0, if i == 0 { w * 0.48 } else { w * 0.19 }) };
                let hov = ui.hover(tx, hy + 4.0, tw, 28.0);
                if hov { ui.c.rrect(tx, hy + 4.0, tw, 28.0, 8.0, p.hover); ui.cursor(Cursor::Hand); }
                let lab = format!("{}{}", names[i], if self.sort == sorts[i] { if self.desc { "  ↓" } else { "  ↑" } } else { "" });
                if i == 3 { ui.c.text_right(F::Bold, 12.0, cols_x[3], hy + 23.0, p.muted, &lab); } else { ui.c.text(F::Bold, 12.0, cols_x[i], hy + 23.0, p.muted, &lab); }
                if ui.clicked(tx, hy + 4.0, tw, 28.0) && !is_bin { self.set_sort(sorts[i]); }
            }
            ui.c.rect(x + 12.0, hy + LIST_HEAD, w - 32.0, 1.0, p.line);
        }
        let drop_hover = self.drop.borrow().hover.clone();
        let rename_path = self.rename.as_ref().map(|r| r.0.clone());
        let mut hovered_item = None;
        let mut targets = Vec::new();
        for i in 0..self.items.len() {
            let r = self.rects[i];
            let (ix, iy) = (x + r.0, y + r.1 - off);
            if iy + r.3 < y || iy > y + h { continue; }
            let e = self.items[i].clone();
            let selected = self.sel[i];
            let hov = ui.hover(ix, iy, r.2, r.3) && self.band.is_none();
            if hov { hovered_item = Some(i); }
            let dropping = e.dir && drop_hover.as_ref() == Some(&e.path);
            let bg = if dropping { Some(p.accent.a(60)) } else if selected { Some(p.sel) } else if hov { Some(p.hover) } else { None };
            if let Some(bg) = bg { ui.c.rrect(ix, iy, r.2, r.3, if self.grid { 14.0 } else { 10.0 }, bg); }
            if selected && i == self.cur && ui.active { ui.c.rrect_stroke(ix + 0.5, iy + 0.5, r.2 - 1.0, r.3 - 1.0, if self.grid { 14.0 } else { 10.0 }, 1.0, p.accent.a(120)); }
            let dim = if e.hidden() { 0.55 } else { 1.0 };
            let cut = false;
            let _ = cut;
            if self.grid {
                let s = 72.0;
                self.draw_file_icon(ui, &e, ix + (r.2 - s) / 2.0, iy + 10.0, s, true);
                if rename_path.as_ref() != Some(&e.path) {
                    let lines = ui.c.wrap(F::Semi, 12.5, &e.name, r.2 - 10.0);
                    for (li, l) in lines.iter().take(2).enumerate() {
                        let l = if li == 1 && lines.len() > 2 { ui.c.ellipsize(F::Semi, 12.5, &format!("{l}…"), r.2 - 10.0) } else { ui.c.ellipsize(F::Semi, 12.5, l, r.2 - 10.0) };
                        ui.c.text_center(F::Semi, 12.5, ix + r.2 / 2.0, iy + 100.0 + li as f32 * 15.0, if dim < 1.0 { p.muted } else { p.ink }, &l);
                    }
                }
            } else {
                self.draw_file_icon(ui, &e, ix + 8.0, iy + 7.0, 22.0, false);
                if rename_path.as_ref() != Some(&e.path) {
                    ui.c.text_fit(F::Semi, 13.5, ix + 40.0, iy + 23.5, w * 0.50 - 56.0, if dim < 1.0 { p.muted } else { p.ink }, &e.name);
                }
                ui.c.text_fit(F::Medium, 12.5, x + w * 0.50, iy + 23.5, w * 0.19, p.muted, &fmt_filetime(e.mtime));
                let third = if is_bin || is_search { e.extra.clone() } else { e.kind() };
                ui.c.text_fit(F::Medium, 12.5, x + w * 0.70, iy + 23.5, w * 0.30 - 140.0, p.muted, &third);
                if !e.dir { ui.c.text_right(F::Medium, 12.5, x + w - 24.0, iy + 23.5, p.muted, &fmt_size(e.size)); }
            }
            if e.dir && !is_bin { targets.push((ix, iy.max(y), r.2, r.3, e.path.clone())); }
        }
        // переименование поверх элемента
        if let Some((rp, _)) = self.rename.clone() {
            if let Some(i) = self.items.iter().position(|e| e.path == rp) {
                let r = self.rects[i];
                let (ix, iy) = (x + r.0, y + r.1 - off);
                let (ex, ey, ew) = if self.grid { (ix - 10.0, iy + 86.0, r.2 + 20.0) } else { (ix + 34.0, iy + 1.0, w * 0.5 - 40.0) };
                let te = &mut self.rename.as_mut().unwrap().1;
                let res = edit(ui, RENAME_FID, te, ex, ey, ew, 34.0, "", None);
                if ui.inp.focus != RENAME_FID && !res.focused { ui.inp.focus = RENAME_FID; }
                if res.submit { self.commit_rename(); ui.inp.focus = 0; }
                else if res.cancel { self.rename = None; ui.inp.focus = 0; }
                else if ui.inp.pressed && !ui.inside(ex, ey, ew, 34.0) {
                    // переименование пересортирует список: щёлкнутый файл ищем заново по пути, а не по старому номеру
                    let hit = hovered_item.map(|i| self.items[i].path.clone());
                    self.commit_rename();
                    hovered_item = hit.and_then(|h| self.items.iter().position(|e| e.path == h));
                }
            } else { self.rename = None; }
        }
        // мышь: выбор, рамка, перетаскивание
        let inside = ui.hover(x, y, w - 12.0, h);
        if ui.inp.pressed && !ui.inp.used && inside && self.rename.is_none() {
            ui.inp.used = true;
            let (ctrl, shift) = (ui.inp.ctrl, ui.inp.shift);
            match hovered_item {
                Some(i) => {
                    if shift { self.range_select(i, ctrl); }
                    else if ctrl { self.sel[i] = !self.sel[i]; self.cur = i; self.anchor = i; }
                    else if !self.sel[i] { self.select_only(i); }
                    else { self.defer_single = Some(i); self.cur = i; }
                    if self.sel[i] && !is_bin { self.drag_from = Some((ui.inp.mx, ui.inp.my)); }
                }
                None => {
                    if !ctrl { for s in &mut self.sel { *s = false; } }
                    self.band_base = self.sel.clone();
                    self.band = Some((ui.inp.mx - x, ui.inp.my - y + off));
                }
            }
        }
        if let Some((sx, sy)) = self.drag_from {
            if ui.inp.down {
                if (ui.inp.mx - sx).abs() + (ui.inp.my - sy).abs() > 8.0 {
                    self.drag_from = None;
                    self.defer_single = None;
                    let paths = self.selected_paths();
                    let h = ui.hwnd;
                    self.drop.borrow_mut().own = paths.clone();
                    host::later(move || {
                        native::drag_out(h, &paths);
                        // кнопка мыши отпущена внутри модального цикла перетаскивания
                        let mut pt = POINT { x: 0, y: 0 };
                        unsafe { GetCursorPos(&mut pt); windows_sys::Win32::Graphics::Gdi::ScreenToClient(h, &mut pt); PostMessageW(h, WM_LBUTTONUP, 0, ((pt.y as u32 as isize) << 16) | (pt.x as u16 as isize)); }
                        host::with_view(h, |v| { let f = unsafe { &mut *(v as *mut dyn View as *mut Files) }; f.reload(); });
                    });
                }
            } else { self.drag_from = None; }
        }
        if ui.inp.released {
            if let Some(i) = self.defer_single.take() { if hovered_item == Some(i) { self.select_only(i); } }
        }
        if let Some((bx0, by0)) = self.band {
            if ui.inp.down {
                let (bx1, by1) = (ui.inp.mx - x, ui.inp.my - y + off);
                let (rx, ry, rw, rh) = (bx0.min(bx1), by0.min(by1), (bx1 - bx0).abs(), (by1 - by0).abs());
                if rw + rh > 4.0 {
                    for (i, r) in self.rects.iter().enumerate() {
                        let hit = r.0 < rx + rw && r.0 + r.2 > rx && r.1 < ry + rh && r.1 + r.3 > ry;
                        if let Some(s) = self.sel.get_mut(i) { *s = self.band_base.get(i).copied().unwrap_or(false) ^ hit; }
                    }
                    ui.c.rrect(x + rx, y + ry - off, rw, rh, 6.0, p.accent.a(40));
                    ui.c.rrect_stroke(x + rx + 0.5, y + ry - off + 0.5, rw - 1.0, rh - 1.0, 6.0, 1.0, p.accent.a(160));
                    // автопрокрутка у краёв
                    if ui.inp.my > y + h - 20.0 { self.sc.target += 14.0; ui.animate(); }
                    if ui.inp.my < y + 20.0 { self.sc.target -= 14.0; ui.animate(); }
                }
            } else { self.band = None; }
        }
        if let Some(i) = hovered_item {
            if ui.dbl_in(x, y, w, h) && !ui.inp.ctrl && !ui.inp.shift { self.select_only(i); if is_bin { self.bin_restore(vec![i]); } else { self.open_entry(i, false); } }
        }
        if ui.rclicked(x, y, w, h) {
            let (mx, my) = (ui.inp.mx, ui.inp.my);
            match hovered_item {
                Some(i) => { if !self.sel[i] { self.select_only(i); } self.item_menu(mx, my); }
                None => { for s in &mut self.sel { *s = false; } self.blank_menu(mx, my); }
            }
        }
        // средняя кнопка недоступна; колесо с Ctrl — переключить вид
        scroll_end(ui, 0x7157, &mut self.sc, x, y, w, h, content);
        let _ = cols;
        self.drop.borrow_mut().targets.extend(targets);
    }

    fn range_select(&mut self, i: usize, add: bool) {
        if !add { for s in &mut self.sel { *s = false; } }
        let (a, b) = (self.anchor.min(i), self.anchor.max(i));
        for k in a..=b { if k < self.sel.len() { self.sel[k] = true; } }
        self.cur = i;
    }

    fn keys(&mut self, ui: &mut Ui) {
        if self.rename.is_some() || ui.inp.focus == PATH_FID || ui.inp.focus == RENAME_FID { return; }
        let in_search = ui.inp.focus == SEARCH_FID;
        // работают всегда
        if ui.key_mod(0x4C, true, false) || ui.key(VK_F4) || ui.key_alt(0x44) {
            let mut te = TextEdit::new(&self.loc.dir().map(|d| d.to_string_lossy().to_string()).unwrap_or_default());
            te.select_all();
            self.path_edit = Some(te);
            ui.inp.focus = PATH_FID;
            return;
        }
        if ui.key_mod(0x46, true, false) || ui.key(VK_F3) { ui.inp.focus = SEARCH_FID; self.search.select_all(); return; }
        if ui.key_alt(VK_LEFT) { self.back(); return; }
        if ui.key_alt(VK_RIGHT) { self.forward(); return; }
        if ui.key_alt(VK_UP) { self.up(); return; }
        if ui.key(VK_F5) { self.reload(); self.drives = fs::drives(); return; }
        if ui.key_mod(0x57, true, false) { unsafe { PostMessageW(ui.hwnd, WM_CLOSE, 0, 0); } return; }
        if ui.key_mod(0x4E, true, false) { spawn_mimi(&["--files", &self.loc.dir().map(|d| d.to_string_lossy().to_string()).unwrap_or_default()]); return; }
        if ui.key_mod(0x4E, true, true) { self.new_folder(); return; }
        if in_search { return; }
        let n = self.items.len();
        if ui.key(VK_BACK) { self.back(); return; }
        if ui.key_mod(0x41, true, false) { for s in &mut self.sel { *s = true; } return; }
        if ui.key_mod(0x43, true, false) { self.copy(false); return; }
        if ui.key_mod(0x58, true, false) { self.copy(true); return; }
        if ui.key_mod(0x56, true, false) { self.paste(); return; }
        if ui.key(VK_F2) { self.start_rename(); return; }
        if ui.key_mod(VK_DELETE, false, true) { self.delete(true); return; }
        if ui.key(VK_DELETE) { self.delete(false); return; }
        if ui.inp.keys.iter().any(|k| k.vk == VK_RETURN && k.alt) {
            if !matches!(self.loc, Loc::Bin | Loc::Home) { let v = self.selected_paths(); if !v.is_empty() { fs::properties(&v); } }
            return;
        }
        if ui.key(VK_RETURN) { if matches!(self.loc, Loc::Bin) { let s = self.selected(); if !s.is_empty() { self.bin_restore(s); } } else { self.open_selected(); } return; }
        if ui.key(VK_ESCAPE) {
            if matches!(self.loc, Loc::Search { .. }) { if let Loc::Search { root, .. } = self.loc.clone() { self.go(Loc::Dir(root), true); } }
            else { for s in &mut self.sel { *s = false; } }
            return;
        }
        if n == 0 { return; }
        let cols = if self.grid { self.rects.iter().take_while(|r| (r.1 - self.rects[0].1).abs() < 1.0).count().max(1) } else { 1 };
        let mv = |k: u16| -> Option<isize> {
            match k { VK_LEFT => Some(-1), VK_RIGHT => Some(1), VK_UP => Some(-(cols as isize)), VK_DOWN => Some(cols as isize), VK_PRIOR => Some(-(cols as isize) * 6), VK_NEXT => Some(cols as isize * 6), VK_HOME => Some(-100000), VK_END => Some(100000), _ => None }
        };
        let keys: Vec<host::Key> = ui.inp.keys.clone();
        for k in keys {
            if k.ctrl || k.alt { continue; }
            if let Some(d) = mv(k.vk) {
                if !self.grid && (k.vk == VK_LEFT || k.vk == VK_RIGHT) { continue; }
                ui.key(k.vk);
                let any = self.sel.iter().any(|s| *s);
                let ni = if !any { 0 } else { (self.cur as isize + d).clamp(0, n as isize - 1) as usize };
                if k.shift { self.range_select(ni, false); } else { self.select_only(ni); }
                self.reveal = true;
            }
        }
        // пробел внутри набираемого имени — часть имени
        if host::now() - self.typeahead.1 > 1.0 && ui.key(VK_SPACE) { ui.inp.chars.clear(); self.look(0); return; }
        // поиск по первым буквам
        let chars: Vec<char> = ui.inp.chars.drain(..).filter(|c| !c.is_control()).collect();
        if !chars.is_empty() {
            let now = host::now();
            if now - self.typeahead.1 > 1.0 { self.typeahead.0.clear(); }
            self.typeahead.1 = now;
            for c in chars { self.typeahead.0.extend(c.to_lowercase()); }
            let t = self.typeahead.0.clone();
            if let Some(i) = self.items.iter().position(|e| e.name.to_lowercase().starts_with(&t)) { self.select_only(i); self.reveal = true; }
        }
    }

    fn confirm_dialog(&mut self, ui: &mut Ui) {
        let Some(c) = &self.confirm else { return };
        let p = ui.p;
        let (t1, t2, ok) = match c {
            Confirm::Forever(v) => ("Удалить навсегда?".to_string(), format!("{} будут удалены без корзины. Вернуть не получится.", plural(v.len(), "объект", "объекта", "объектов")), "Удалить"),
            Confirm::BinDelete(v) => ("Удалить из корзины?".to_string(), format!("{} исчезнут насовсем.", plural(v.len(), "объект", "объекта", "объектов")), "Удалить"),
            Confirm::BinEmpty => ("Очистить корзину?".to_string(), "Все файлы в корзине будут удалены насовсем.".to_string(), "Очистить"),
        };
        let (x, y) = modal(ui, 440.0, 200.0);
        art::draw(ui.c, Pose::Oops, x + 18.0, y + 190.0, 120.0);
        ui.c.text(F::Extra, 18.0, x + 120.0, y + 44.0, p.ink, &t1);
        let lines = ui.c.wrap(F::Medium, 13.5, &t2, 296.0);
        for (i, l) in lines.iter().enumerate() { ui.c.text(F::Medium, 13.5, x + 120.0, y + 72.0 + i as f32 * 20.0, p.muted, l); }
        let mut close = false;
        if button(ui, x + 440.0 - 136.0, y + 140.0, 116.0, 40.0, ok, Btn::Danger) || ui.key(VK_RETURN) {
            match self.confirm.take().unwrap() {
                Confirm::Forever(v) => { fs::delete_forever(self.hwnd, &v); self.reload(); }
                Confirm::BinDelete(idx) => {
                    let items: Vec<BinItem> = idx.iter().filter_map(|&i| self.items.get(i)).filter_map(|e| self.bin.iter().find(|b| b.rfile == e.path).cloned()).collect();
                    fs::bin_delete(&items);
                    self.reload();
                }
                Confirm::BinEmpty => { fs::bin_empty(self.hwnd); BIN_GEN.fetch_add(1, Ordering::SeqCst); self.reload(); self.bin_full = false; }
            }
        }
        if button(ui, x + 440.0 - 262.0, y + 140.0, 116.0, 40.0, "Отмена", Btn::Soft) || ui.key(VK_ESCAPE) { close = true; }
        if close { self.confirm = None; }
        end_modal(ui);
    }

    fn status(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        ui.c.rect(x + 16.0, y, w - 32.0, 1.0, p.line);
        let s = self.selected();
        let left = if matches!(self.loc, Loc::Home) { String::new() } else if s.is_empty() {
            let searching = self.job.as_ref().map(|j| !j.0.lock().unwrap().done).unwrap_or(false);
            format!("{}{}", plural(self.items.len(), "элемент", "элемента", "элементов"), if searching { ", ищу…" } else { "" })
        } else {
            let size: u64 = s.iter().filter(|&&i| !self.items[i].dir).map(|&i| self.items[i].size).sum();
            format!("Выбрано {} из {}{}", s.len(), self.items.len(), if size > 0 { format!(", {}", fmt_size(size)) } else { String::new() })
        };
        ui.c.text(F::Semi, 12.5, x + 22.0, y + 23.0, p.muted, &left);
        if let Some(d) = self.loc.dir().and_then(|d| self.drives.iter().find(|dr| d.starts_with(&dr.root)).cloned()) {
            ui.c.text_right(F::Semi, 12.5, x + w - 22.0, y + 23.0, p.muted, &format!("{} свободно {}", d.root.to_string_lossy().trim_end_matches('\\'), fmt_size(d.free)));
        }
    }
}

fn archiver(path: &std::path::Path) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if !matches!(ext.as_str(), "7z" | "zip" | "rar" | "tar" | "gz" | "xz" | "bz2" | "cab") { return None; }
    let dir = ["Path64", "Path"].iter().find_map(|v| reg_str(HKLM, r"SOFTWARE\7-Zip", v)).unwrap_or_else(|| r"C:\Program Files\7-Zip".into());
    let z = PathBuf::from(dir).join("7zFM.exe");
    z.is_file().then(|| z.to_string_lossy().to_string())
}

/// открыть файл в стороне: пока Windows запускает программу, окно не ждёт и не теряет щелчки
fn open_away(path: PathBuf, dir: Option<String>) {
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        // у архивов в MimiOS свой значок, а программы к ним не привязано: открываем в 7-Zip, если он есть
        let done = shell_open(&path.to_string_lossy(), None, None, dir.as_deref())
            || archiver(&path).is_some_and(|z| shell_open(&z, Some(&quote_arg(&path.to_string_lossy())), None, dir.as_deref()));
        if !done { fs::open_with(&path); }
        windows::Win32::System::Ole::OleUninitialize();
    });
}

impl View for Files {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        // клавиши разбираются после того, как список нарисован: без второго кадра выделение и вопрос об удалении
        // ждали бы случайной перерисовки, до секунды
        if !ui.inp.keys.is_empty() || !ui.inp.chars.is_empty() { ui.animate(); }
        {
            let mut d = self.drop.borrow_mut();
            d.targets.clear();
            d.scale = ui.c.s;
            if d.changed { d.changed = false; drop(d); self.reload(); }
        }
        if let Some(pk) = &mut self.peek {
            chrome(ui, 0.0);
            match pk.frame(ui, &mut self.ld) {
                peek::Do::Stay => {}
                peek::Do::Step(d) => { self.look(d); ui.animate(); }
                act => {
                    let path = pk.path.clone();
                    self.peek = None;
                    if act == peek::Do::Open { if let Some(i) = self.items.iter().position(|e| e.path == path) { self.open_entry(i, false); } }
                    ui.animate();
                }
            }
            return;
        }
        chrome(ui, SIDE);
        self.toolbar(ui);
        self.sidebar(ui);
        let (cx, cy, cw, ch) = (SIDE + 12.0, TOP, ui.w - SIDE - 24.0, ui.h - TOP - 12.0);
        ui.c.rrect(cx, cy, cw, ch, 22.0, p.surface);
        if self.drop.borrow().over && self.drop.borrow().hover.is_none() && self.loc.dir().is_some() {
            ui.c.rrect_stroke(cx + 1.0, cy + 1.0, cw - 2.0, ch - 2.0, 21.0, 2.5, p.accent);
        }
        self.header(ui, cx, cy, cw);
        let (lx, ly, lw, lh) = (cx, cy + CARD_HEAD, cw, ch - CARD_HEAD - STATUS);
        if matches!(self.loc, Loc::Home) { self.home_page(ui, lx, ly - 8.0, lw, lh + 8.0); } else { self.list_area(ui, lx, ly, lw, lh); }
        let nt = ((host::now() - self.nav_at) / 0.16) as f32;
        if nt < 1.0 && !host::reduced_motion() {
            ui.c.rect(lx, ly - 8.0, lw, lh + 8.0, p.surface.a(((1.0 - host::ease_out(nt)) * 255.0) as u8));
            ui.animate();
        }
        self.status(ui, cx, cy + ch - STATUS, cw);
        // тост
        if let Some((t, at)) = self.toast.clone() {
            let age = host::now() - at;
            if age > 3.0 { self.toast = None; } else {
                let k = host::ease_out(((age / 0.18) as f32).min(1.0)) * host::ease_out((((3.0 - age) / 0.25) as f32).min(1.0));
                let tw = ui.c.text_width(F::Semi, 14.0, &t) + 40.0;
                let (tx, ty) = (cx + (cw - tw) / 2.0, cy + ch - STATUS - 56.0 + (1.0 - k) * 10.0);
                ui.c.shadow(tx, ty, tw, 42.0, 21.0, 10.0, p.shadow, (60.0 * k) as u8);
                ui.c.rrect(tx, ty, tw, 42.0, 21.0, p.voice.a((255.0 * k) as u8));
                ui.c.text(F::Semi, 14.0, tx + 20.0, ty + 26.5, p.on_voice.a((255.0 * k) as u8), &t);
                ui.animate();
            }
        }
        if let Some(i) = menu(ui, &mut self.menu) { self.menu_pick(ui, i); }
        self.confirm_dialog(ui);
        if self.confirm.is_none() && !self.menu.open { self.keys(ui); }
    }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool {
        if id == peek::TIMER {
            if self.peek.is_none() { host::kill_timer(hwnd, id); }
            return self.peek.as_mut().is_some_and(|p| p.tick(hwnd));
        }
        if id != 1 { return false; }
        if let Loc::Dir(d) = &self.loc {
            if self.rename.is_none() && fs::dir_mtime(d) != self.mtime { self.reload(); return true; }
        }
        if matches!(self.loc, Loc::Bin) { return false; }
        // Windows обходит корзины всех дисков, со спящим диском это секунды: спрашиваем в стороне, ответ берём в следующий раз
        static BUSY: AtomicBool = AtomicBool::new(false);
        static SAW: Mutex<Option<(u32, bool)>> = Mutex::new(None);
        let gen = BIN_GEN.load(Ordering::SeqCst);
        let saw = SAW.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|s| s.0 == gen).map(|s| s.1);
        if !BUSY.swap(true, Ordering::SeqCst) {
            std::thread::spawn(move || {
                let full = !fs::bin_is_empty();
                *SAW.lock().unwrap_or_else(|e| e.into_inner()) = Some((gen, full));
                BUSY.store(false, Ordering::SeqCst);
            });
        }
        if let Some(full) = saw.filter(|&f| f != self.bin_full) { self.bin_full = full; return true; }
        false
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = native::menu_message(msg, wp, lp) { return Some(r); }
        if msg == self.theme_msg && msg != 0 {
            host::set_dark(theme_dark());
            host::later(move || host::redraw(hwnd));
            return Some(0);
        }
        if msg == peek::MSG_VIDEO {
            if let Some(p) = &mut self.peek { p.video_said(wp); }
            host::later(move || host::redraw(hwnd));
            return Some(0);
        }
        if msg == WM_DEVICECHANGE { self.drives = fs::drives(); host::later(move || host::redraw(hwnd)); }
        if msg == WM_XBUTTONUP {
            let b = (wp >> 16) & 0xFFFF;
            if b == 1 { self.back(); } else { self.forward(); }
            host::later(move || host::redraw(hwnd));
            return Some(1);
        }
        None
    }

    fn closing(&mut self, hwnd: HWND) -> bool {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            if IsZoomed(hwnd) == 0 && IsIconic(hwnd) == 0 && GetWindowRect(hwnd, &mut r) != 0 {
                let s = host::dpi_scale(hwnd);
                set_setting("FilesW", &(((r.right - r.left) as f32 / s) as i32).to_string());
                set_setting("FilesH", &(((r.bottom - r.top) as f32 / s) as i32).to_string());
            }
        }
        native::revoke(hwnd);
        if let Some((_, c)) = &self.job { c.store(true, Ordering::Relaxed); }
        true
    }

    fn min_size(&self) -> (f32, f32) { (720.0, 440.0) }
}
