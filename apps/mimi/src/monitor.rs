//! Mimi Monitor — диспетчер задач MimiOS (Ctrl+Shift+Esc).

use crate::art::{self, Pose};
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::Loader;
use crate::shell::apps::{draw_icon, IconSrc};
use crate::sys::{net, procs, startup};
use crate::util::*;
use crate::widgets::*;
use std::collections::{HashMap, HashSet, VecDeque};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab { Over, Procs, Startup }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Col { Name, Cpu, Mem }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Graph { Cpu, Mem, Disk, Net }

#[derive(Clone)]
struct Row { key: String, name: String, path: String, pids: Vec<u32>, cpu: f32, mem: u64, app: bool, wins: Vec<isize> }

struct Pdh { q: isize, time: isize, read: isize, write: isize }

impl Pdh {
    fn new() -> Option<Pdh> {
        use windows_sys::Win32::System::Performance::*;
        unsafe {
            let mut q = 0isize;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 { return None; }
            let add = |path: &str| { let mut c = 0isize; PdhAddEnglishCounterW(q, wide(path).as_ptr(), 0, &mut c); c };
            let p = Pdh { q, time: add(r"\PhysicalDisk(_Total)\% Disk Time"), read: add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"), write: add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec") };
            PdhCollectQueryData(q);
            Some(p)
        }
    }
    fn sample(&self) -> (f32, f64, f64) {
        use windows_sys::Win32::System::Performance::*;
        unsafe {
            PdhCollectQueryData(self.q);
            let get = |c: isize| {
                let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
                if PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut v) == 0 { v.Anonymous.doubleValue } else { 0.0 }
            };
            ((get(self.time) as f32).clamp(0.0, 100.0), get(self.read), get(self.write))
        }
    }
}

enum Modal { None, Run(TextEdit, bool) }

pub struct Monitor {
    tab: Tab,
    sampler: procs::Sampler,
    cpu_total: procs::CpuTotal,
    rows: Vec<Row>,
    nprocs: usize,
    nthreads: u32,
    sort: Col,
    sel: Option<String>,
    sc: Scroll,
    ld: Loader,
    menu: Menu,
    menu_row: Option<Row>,
    hist: HashMap<u8, VecDeque<f32>>,
    /// открытая подробно плитка обзора
    graph: Option<Graph>,
    pdh: Option<Pdh>,
    disk: (f32, f64, f64),
    net_prev: Option<(u64, u64, f64)>,
    net_speed: (f64, f64),
    mem: (u64, u64),
    cpu: f32,
    names: HashMap<String, String>,
    starts: Vec<startup::Item>,
    modal: Modal,
    toast: Option<(String, f64)>,
    filter: TextEdit,
    cpu_name: String,
    theme_msg: u32,
}

pub fn run() {
    host::init_process();
    unsafe {
        let h = FindWindowW(wide("MimiMonitor").as_ptr(), std::ptr::null());
        if !h.is_null() { if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); } SetForegroundWindow(h); return; }
    }
    let mut m = Monitor {
        tab: Tab::Over, sampler: procs::Sampler::new(), cpu_total: procs::CpuTotal::new(), rows: Vec::new(), nprocs: 0, nthreads: 0, sort: Col::Cpu, sel: None,
        sc: Scroll::default(), ld: Loader::new(std::ptr::null_mut()), menu: Menu::default(), menu_row: None, hist: HashMap::new(), graph: None, pdh: Pdh::new(),
        disk: (0.0, 0.0, 0.0), net_prev: None, net_speed: (0.0, 0.0), mem: (0, 0), cpu: 0.0, names: HashMap::new(), starts: Vec::new(), modal: Modal::None, toast: None,
        filter: TextEdit::default(), cpu_name: crate::sys::info::cpu_name(), theme_msg: theme_msg(),
    };
    m.sample();
    let h = host::create(Spec::app("MimiMonitor", "Mimi Monitor", 1000.0, 740.0), Box::new(m));
    host::with_view(h, |v| { let m = unsafe { &mut *(v as *mut dyn View as *mut Monitor) }; m.ld.set_hwnd(h); });
    host::set_timer(h, 1, 1000);
    host::render(h);
    host::run();
}

/// «Описание файла» из ресурсов версии exe
pub(crate) fn file_description(path: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::*;
    unsafe {
        let w = wide(path);
        let n = GetFileVersionInfoSizeW(w.as_ptr(), std::ptr::null_mut());
        if n == 0 { return None; }
        let mut buf = vec![0u8; n as usize];
        if GetFileVersionInfoW(w.as_ptr(), 0, n, buf.as_mut_ptr() as _) == 0 { return None; }
        let mut tr: *mut u16 = std::ptr::null_mut();
        let mut len = 0u32;
        let (lang, cp) = if VerQueryValueW(buf.as_ptr() as _, wide(r"\VarFileInfo\Translation").as_ptr(), &mut tr as *mut _ as _, &mut len) != 0 && len >= 4 { (*tr, *tr.add(1)) } else { (0x0409, 0x04B0) };
        let key = format!(r"\StringFileInfo\{lang:04x}{cp:04x}\FileDescription");
        let mut p: *mut u16 = std::ptr::null_mut();
        if VerQueryValueW(buf.as_ptr() as _, wide(&key).as_ptr(), &mut p as *mut _ as _, &mut len) == 0 || len == 0 { return None; }
        let raw = std::slice::from_raw_parts(p, len as usize); let raw = &raw[..raw.iter().position(|&c| c == 0).unwrap_or(raw.len())]; let s = String::from_utf16_lossy(raw).trim_end_matches('\0').trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }
}

/// значок строки: у окон MimiOS свои плитки, а не общий значок Mimi.exe
fn row_icon(r: &Row) -> IconSrc {
    use crate::shell::apps::MimiApp;
    if r.key.contains("mimi.exe#") {
        return match r.name.as_str() { "Mimi Files" => IconSrc::Mimi(MimiApp::Files), "Mimi Settings" => IconSrc::Mimi(MimiApp::Settings), "Mimi Monitor" => IconSrc::Mimi(MimiApp::Monitor), "Mimi Store" => IconSrc::Mimi(MimiApp::Store), "Mimi Care" => IconSrc::Mimi(MimiApp::Care), _ => IconSrc::Glyph(Ic::Paw) };
    }
    if r.path.is_empty() || r.path.to_lowercase().contains(r"\windows\system32\") && !r.app { IconSrc::Glyph(Ic::Cpu) } else { IconSrc::Shell(r.path.clone()) }
}

fn shell_pid() -> u32 {
    let mut pid = 0u32;
    unsafe {
        let d = FindWindowW(wide("MimiDock").as_ptr(), std::ptr::null());
        if !d.is_null() { GetWindowThreadProcessId(d, &mut pid); }
    }
    pid
}

/// чем занят этот процесс Mimi.exe: оболочка или одно из приложений
fn mimi_name(pid: u32) -> String {
    if pid == shell_pid() { return "Оболочка MimiOS".into(); }
    for (cls, name) in [("MimiFiles", "Mimi Files"), ("MimiSettings", "Mimi Settings"), ("MimiMonitor", "Mimi Monitor"), ("MimiStore", "Mimi Store"), ("MimiCare", "Mimi Care")] {
        let c = wide(cls);
        let mut h: HWND = std::ptr::null_mut();
        loop {
            h = unsafe { FindWindowExW(std::ptr::null_mut(), h, c.as_ptr(), std::ptr::null()) };
            if h.is_null() { break; }
            let mut p = 0u32;
            unsafe { GetWindowThreadProcessId(h, &mut p); }
            if p == pid { return name.into(); }
        }
    }
    "MimiOS".into()
}

/// «"C:\\Program Files\\x.exe" -a» → программа и её параметры
pub(crate) fn split_cmd(t: &str) -> (String, Option<String>) {
    let t = t.trim();
    let (a, b) = if let Some(r) = t.strip_prefix('"') { r.split_once('"').unwrap_or((r, "")) }
        else if std::path::Path::new(t).exists() { (t, "") }
        else { t.split_once(' ').unwrap_or((t, "")) };
    (a.to_string(), if b.trim().is_empty() { None } else { Some(b.trim().to_string()) })
}

const CRITICAL: &[&str] = &["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "svchost.exe", "dwm.exe", "fontdrvhost.exe", "memory compression", "system idle process", "[system process]"];

pub fn fmt_speed(b: f64) -> String {
    if b < 1024.0 { format!("{:.0} Б/с", b) } else if b < 1024.0 * 1024.0 { format!("{:.0} КБ/с", b / 1024.0) } else { format!("{:.1} МБ/с", b / 1048576.0).replace('.', ",") }
}

impl Monitor {
    fn push(&mut self, k: u8, v: f32) {
        let h = self.hist.entry(k).or_default();
        h.push_back(v);
        while h.len() > 60 { h.pop_front(); }
    }

    fn sample(&mut self) {
        let list = self.sampler.sample();
        self.cpu = self.cpu_total.sample();
        self.mem = procs::memory();
        if let Some(p) = &self.pdh { self.disk = p.sample(); }
        let (rx, tx) = net::counters();
        let t = host::now();
        if let Some((prx, ptx, pt)) = self.net_prev {
            // повторный замер сразу после прошлого (сняли задачу) дал бы ложный ноль
            let dt = t - pt;
            if dt > 0.3 { self.net_speed = (rx.saturating_sub(prx) as f64 / dt, tx.saturating_sub(ptx) as f64 / dt); self.net_prev = Some((rx, tx, t)); }
        } else { self.net_prev = Some((rx, tx, t)); }
        let (c, m, d, n) = (self.cpu, self.mem.0 as f32 / self.mem.1.max(1) as f32 * 100.0, self.disk.0, (self.net_speed.0 + self.net_speed.1) as f32);
        self.push(0, c); self.push(1, m); self.push(2, d); self.push(3, n);
        // окна приложений
        let mut app_wins: HashMap<u32, Vec<isize>> = HashMap::new();
        let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
        unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<HWND>)).push(h); 1 }
        let mut hs: Vec<HWND> = Vec::new();
        unsafe { EnumWindows(Some(cb), &mut hs as *mut _ as LPARAM); }
        for h in hs {
            if crate::shell::wins::is_task_window(h, me) {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(h, &mut pid); }
                app_wins.entry(pid).or_default().push(h as isize);
            }
        }
        let mut groups: HashMap<String, Row> = HashMap::new();
        self.nprocs = list.len();
        self.nthreads = list.iter().map(|p| p.threads).sum();
        for p in list {
            if p.pid == 0 { continue; }
            // окна MimiOS — один и тот же Mimi.exe: у каждого своя строка, чтобы не снять вместе с ним оболочку
            let mimi = p.name.eq_ignore_ascii_case("mimi.exe");
            let key = if mimi { format!("{}#{}", p.path.to_lowercase(), p.pid) } else if p.path.is_empty() { p.name.to_lowercase() } else { p.path.to_lowercase() };
            let r = groups.entry(key.clone()).or_insert_with(|| Row { key: key.clone(), name: String::new(), path: p.path.clone(), pids: Vec::new(), cpu: 0.0, mem: 0, app: false, wins: Vec::new() });
            r.pids.push(p.pid);
            r.cpu += p.cpu;
            r.mem += p.mem;
            if r.name.is_empty() { r.name = p.name.clone(); }
            if let Some(w) = app_wins.get(&p.pid) { r.app = true; r.wins.extend(w); }
        }
        let mut rows: Vec<Row> = groups.into_values().collect();
        for r in &mut rows {
            let disp = if r.path.is_empty() { None } else {
                if !self.names.contains_key(&r.key) { let d = file_description(&r.path).unwrap_or_default(); self.names.insert(r.key.clone(), d); }
                self.names.get(&r.key).filter(|s| !s.is_empty()).cloned()
            };
            let base = disp.unwrap_or_else(|| r.name.trim_end_matches(".exe").to_string());
            r.name = if r.pids.len() > 1 { format!("{base} ({})", r.pids.len()) } else { base };
            if r.key.contains("mimi.exe#") { r.name = mimi_name(r.pids[0]); }
        }
        self.rows = rows;
        self.sort_rows();
    }

    fn sort_rows(&mut self) {
        match self.sort {
            Col::Name => self.rows.sort_by_key(|a| a.name.to_lowercase()),
            Col::Cpu => self.rows.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal).then(b.mem.cmp(&a.mem))),
            Col::Mem => self.rows.sort_by(|a, b| b.mem.cmp(&a.mem)),
        }
    }

    fn end_task(&mut self, r: &Row) {
        if r.key.contains("mimi.exe#") {
            if r.pids.contains(&shell_pid()) { crate::settings::restart_shell(); self.toast = Some(("Оболочка перезапущена.".into(), host::now())); return; }
            if r.pids.contains(&unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() }) { std::process::exit(0); }
        }
        let exe = std::path::Path::new(&r.path).file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_else(|| r.name.to_lowercase());
        if CRITICAL.contains(&exe.as_str()) { self.toast = Some(("Это важный системный процесс — его лучше не трогать.".into(), host::now())); return; }
        let mut fail = 0;
        for &pid in &r.pids { if procs::kill(pid).is_err() { fail += 1; } }
        if fail > 0 { self.toast = Some(("Часть процессов не завершилась: нужны права администратора.".into(), host::now())); }
        self.sample();
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.image(&art::get(Pose::Head), 20.0, 13.0, 38.0, 38.0, 1.0);
        ui.c.text(F::Extra, 18.0, 68.0, 38.5, p.ink, "Монитор");
        let mut x = 176.0;
        for (t, n) in [(Tab::Over, "Обзор"), (Tab::Procs, "Процессы"), (Tab::Startup, "Автозагрузка")] {
            let w = ui.c.text_width(F::Bold, 14.5, n) + 34.0;
            ui.nodrag(x, 12.0, w, 40.0);
            let on = self.tab == t;
            let hov = ui.hover(x, 12.0, w, 40.0);
            if on { ui.c.rrect(x, 12.0, w, 40.0, 13.0, p.nav); } else if hov { ui.c.rrect(x, 12.0, w, 40.0, 13.0, p.press); ui.cursor(Cursor::Hand); }
            ui.c.text_center(F::Bold, 14.5, x + w / 2.0, 37.0, if on { p.on_nav } else if hov { p.ink } else { p.muted }, n);
            if ui.clicked(x, 12.0, w, 40.0) && (!on || self.graph.is_some()) {
                self.tab = t;
                self.graph = None;
                self.sc.reset();
                if t == Tab::Startup { self.starts = startup::list(); }
            }
            x += w + 6.0;
        }
    }

    /// плитка обзора: название, крупное число, график по нижнему краю. true — щёлкнули
    #[allow(clippy::too_many_arguments)]
    fn tile(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, g: Graph, big: bool) -> bool {
        let p = ui.p;
        let (name, num, unit, note) = self.tile_text(g);
        let col = g.color(&p);
        ui.c.rrect(x, y, w, h, 22.0, p.surface);
        let s = self.graph_series(g);
        let gh = if big { h * 0.42 } else { h * 0.36 };
        let mx = if g == Graph::Net { s.iter().cloned().fold(65536.0, f32::max) * 1.15 } else { 100.0 };
        plot(ui, x, y + h - gh, w, gh, &s, mx, col, p.surface);
        // скруглить нижние углы графика
        ui.c.corners(x, y, w, h, 22.0, p.bg);
        let hov = ui.hover(x, y, w, h);
        if hov { ui.c.rrect_stroke(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 21.0, 2.0, p.off); ui.cursor(Cursor::Hand); }
        ui.c.text(F::Semi, 14.5, x + 20.0, y + 32.0, p.muted, name);
        let (fs, ny) = if big { (72.0, y + 100.0) } else { (30.0, y + 68.0) };
        ui.c.text(F::Extra, fs, x + 19.0, ny, p.ink, &num);
        let nw = ui.c.text_width(F::Extra, fs, &num);
        ui.c.text(F::Bold, if big { 30.0 } else { 14.5 }, x + 19.0 + nw + if big { 8.0 } else { 6.0 }, ny, p.muted, &unit);
        if big {
            for (i, l) in ui.c.wrap(F::Medium, 13.5, &note, w - 40.0).iter().take(2).enumerate() { ui.c.text(F::Medium, 13.5, x + 20.0, y + 130.0 + i as f32 * 19.0, p.muted, l); }
        } else if g == Graph::Net {
            for (i, (k, v)) in [("Приём", self.net_speed.0), ("Отправка", self.net_speed.1)].into_iter().enumerate() {
                let ry = y + 32.0 + i as f32 * 22.0;
                ui.c.text_right(F::Bold, 13.5, x + w - 20.0, ry, p.ink, &fmt_speed(v));
                ui.c.text_right(F::Medium, 13.5, x + w - 108.0, ry, p.muted, k);
            }
        }
        ui.clicked(x, y, w, h)
    }

    fn tile_text(&self, g: Graph) -> (&'static str, String, String, String) {
        let one = |v: f64| format!("{v:.1}").replace('.', ",");
        match g {
            Graph::Cpu => ("Процессор", format!("{:.0}", self.cpu), "%".into(), self.cpu_name.clone()),
            Graph::Mem => { let gb = 1073741824.0; ("Память", one(self.mem.0 as f64 / gb), format!("ГБ из {:.0}", self.mem.1 as f64 / gb), "Физическая память".into()) }
            Graph::Disk => ("Диск", format!("{:.0}", self.disk.0), "%".into(), "Активность всех дисков".into()),
            Graph::Net => {
                let t = fmt_speed(self.net_speed.0 + self.net_speed.1);
                let (a, b) = t.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((t.clone(), String::new()));
                ("Сеть", a, b, "Все сетевые адаптеры".into())
            }
        }
    }

    fn overview(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        if let Some(g) = self.graph { self.detail(ui, x, y, w, h, g); return; }
        let gap = 12.0;
        let th = (h * 0.46).clamp(230.0, 330.0);
        let lw = ((w - gap) * 0.42).round();
        let (rx, rw) = (x + lw + gap, w - lw - gap);
        let half = (th - gap) / 2.0;
        let sw = (rw - gap) / 2.0;
        let mut open = None;
        for (g, tx, ty, tw, h, big) in [(Graph::Cpu, x, y, lw, th, true), (Graph::Mem, rx, y, sw, half, false), (Graph::Disk, rx + sw + gap, y, sw, half, false), (Graph::Net, rx, y + half + gap, rw, half, false)] {
            if self.tile(ui, tx, ty, tw, h, g, big) { open = Some(g); }
        }
        if open.is_some() { self.graph = open; ui.inp.used = true; return; }
        // самые прожорливые
        let ly = y + th + 24.0;
        ui.c.text(F::Extra, 17.0, x + 14.0, ly + 14.0, p.ink, "Что нагружает сейчас");
        ui.c.text_right(F::Medium, 13.5, x + w - 14.0, ly + 13.0, p.muted, &plural(self.nprocs, "процесс", "процесса", "процессов"));
        let rh = 52.0;
        let top = ly + 28.0;
        let n = (((y + h - top) / rh).floor() as usize).max(1);
        let mut rows = self.rows.clone();
        rows.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)));
        rows.truncate(n);
        let peak = rows.first().map(|r| r.cpu).unwrap_or(0.0).max(20.0);
        for (i, r) in rows.iter().enumerate() {
            let ry = top + i as f32 * rh;
            let hot = i == 0 && r.cpu >= 10.0;
            let hov = ui.hover(x, ry, w, rh - 2.0) && !self.menu.open;
            if hot { ui.c.rrect(x, ry, w, rh - 2.0, 16.0, p.sel); } else if hov { ui.c.rrect(x, ry, w, rh - 2.0, 16.0, p.press.a(150)); }
            let cy = ry + (rh - 2.0) / 2.0;
            let ic = row_icon(r);
            draw_icon(ui.c, &mut self.ld, &ic, &r.name, x + 14.0, cy - 14.0, 28.0, &p);
            ui.c.text_fit(F::Bold, 15.0, x + 56.0, cy + 5.5, w - 440.0, p.ink, &r.name);
            let on = if r.cpu < 0.5 { 0 } else { ((r.cpu / peak * 10.0).round() as usize).clamp(1, 10) };
            let mx = x + w - 322.0;
            for k in 0..10 { ui.c.rrect(mx + k as f32 * 12.0, cy - 8.0, 9.0, 16.0, 3.0, if k < on { p.accent } else { p.off }); }
            ui.c.text_right(F::Extra, 15.0, x + w - 144.0, cy + 5.5, p.ink, &format!("{:.0}%", r.cpu));
            ui.c.text_right(F::Semi, 14.5, x + w - 50.0, cy + 5.5, p.muted, &fmt_size(r.mem));
            // закрыть программу прямо отсюда
            if hov && icon_button(ui, x + w - 42.0, cy - 16.0, 32.0, Ic::Close, p.muted) { let r = r.clone(); self.end_task(&r); return; }
            if ui.rclicked(x, ry, w, rh - 2.0) { let r = r.clone(); self.row_menu(ui, &r); }
            if ui.dbl_in(x, ry, w - 46.0, rh - 2.0) { if let Some(&wh) = r.wins.first() { crate::shell::wins::activate(wh); } }
        }
    }

    fn row_menu(&mut self, ui: &mut Ui, r: &Row) {
        self.menu_row = Some(r.clone());
        let mut it = Vec::new();
        if r.app { it.push(MenuItem::new("Переключиться", Some(Ic::External))); }
        it.push(MenuItem::new("Снять задачу", Some(Ic::Close)).danger());
        it.push(MenuItem::new("Открыть расположение файла", Some(Ic::Folder)).off(r.path.is_empty()).sep());
        it.push(MenuItem::new("Найти в интернете", Some(Ic::Globe)));
        it.push(MenuItem::new("Проверить на VirusTotal", Some(Ic::VirusTotal)).off(!crate::sys::virustotal::fits(&[&r.path])));
        it.push(MenuItem::new("Свойства", Some(Ic::Info)).off(r.path.is_empty()));
        self.menu.show(ui.inp.mx, ui.inp.my, it, 1);
    }

    fn procs_tab(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        // панель
        edit(ui, 0xF17, &mut self.filter, x, y, 280.0, 40.0, "Найти процесс", Some(Ic::Search));
        let sel_row = self.sel.as_ref().and_then(|k| self.rows.iter().find(|r| &r.key == k)).cloned();
        if button(ui, x + w - 150.0, y + 1.0, 150.0, 38.0, "Снять задачу", if sel_row.is_some() { Btn::Danger } else { Btn::Soft }) {
            if let Some(r) = sel_row { self.end_task(&r); }
        }
        if button(ui, x + w - 328.0, y + 1.0, 168.0, 38.0, "Запустить задачу", Btn::Soft) { self.modal = Modal::Run(TextEdit::default(), false); }
        if icon_button(ui, x + w - 376.0, y + 1.0, 38.0, Ic::Dots, p.muted) {
            self.menu_row = None;
            self.menu.show(x + w - 376.0, y + 44.0, vec![MenuItem::new("Перезапустить оболочку", Some(Ic::Refresh))], 2);
        }
        let ly = y + 54.0;
        let lh = h - 54.0;
        ui.c.rrect(x, ly, w, lh, 22.0, p.surface);
        // заголовки
        let cols = [(Col::Name, "Имя", x + 56.0), (Col::Cpu, "ЦП", x + w - 220.0), (Col::Mem, "Память", x + w - 40.0)];
        for (c, n, cx) in cols {
            let on = self.sort == c;
            let lab = format!("{n}{}", if on { " ↓" } else { "" });
            let tw = ui.c.text_width(F::Bold, 13.5, &lab);
            let bx = if c == Col::Name { cx - 8.0 } else { cx - tw - 8.0 };
            if ui.hover(bx, ly + 8.0, tw + 16.0, 28.0) { ui.c.rrect(bx, ly + 8.0, tw + 16.0, 28.0, 8.0, p.hover); ui.cursor(Cursor::Hand); }
            if c == Col::Name { ui.c.text(F::Bold, 13.5, cx, ly + 27.0, if on { p.accent } else { p.muted }, &lab); } else { ui.c.text_right(F::Bold, 13.5, cx, ly + 27.0, if on { p.accent } else { p.muted }, &lab); }
            if ui.clicked(bx, ly + 8.0, tw + 16.0, 28.0) { self.sort = c; self.sort_rows(); }
        }
        ui.c.rect(x + 16.0, ly + 42.0, w - 32.0, 1.0, p.line);
        let q = self.filter.text.to_lowercase();
        let rows: Vec<Row> = self.rows.iter().filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q) || r.path.to_lowercase().contains(&q)).cloned().collect();
        let apps: Vec<&Row> = rows.iter().filter(|r| r.app).collect();
        let bg: Vec<&Row> = rows.iter().filter(|r| !r.app).collect();
        let mut items: Vec<(Option<&str>, Option<&Row>)> = Vec::new();
        if !apps.is_empty() { items.push((Some("Приложения"), None)); for r in &apps { items.push((None, Some(r))); } }
        if !bg.is_empty() { items.push((Some("Фоновые процессы"), None)); for r in &bg { items.push((None, Some(r))); } }
        let (sx, sy, sw, sh) = (x + 6.0, ly + 46.0, w - 12.0, lh - 52.0);
        let off = scroll_begin(ui, 0x9C5, &mut self.sc, sx, sy, sw, sh);
        let mut cy = sy - off;
        let mut content = 0.0;
        let mut menu_at = None;
        for (hdr, r) in items {
            let rh = if hdr.is_some() { 36.0 } else { 44.0 };
            if cy + rh >= sy && cy <= sy + sh {
                if let Some(t) = hdr { ui.c.text(F::Extra, 14.0, x + 18.0, cy + 25.0, p.muted, t); }
                if let Some(r) = r {
                    let selected = self.sel.as_ref() == Some(&r.key);
                    let hov = ui.hover(sx, cy, sw - 12.0, rh - 2.0);
                    if selected { ui.c.rrect(sx, cy, sw - 12.0, rh - 2.0, 13.0, p.sel); } else if hov { ui.c.rrect(sx, cy, sw - 12.0, rh - 2.0, 13.0, p.hover); }
                    let ic = row_icon(r);
                    draw_icon(ui.c, &mut self.ld, &ic, &r.name, x + 18.0, cy + 9.0, 24.0, &p);
                    ui.c.text_fit(F::Semi, 14.5, x + 56.0, cy + 26.0, w - 360.0, p.ink, &r.name);
                    let heat = (r.cpu / 50.0).clamp(0.0, 1.0);
                    if r.cpu >= 1.0 { ui.c.rrect(x + w - 290.0, cy + 8.0, 78.0, 26.0, 9.0, p.accent.a((30.0 + heat * 110.0) as u8)); }
                    ui.c.text_right(F::Bold, 14.0, x + w - 220.0, cy + 26.0, p.ink, &format!("{:.1}%", r.cpu).replace('.', ","));
                    ui.c.text_right(F::Bold, 14.0, x + w - 40.0, cy + 26.0, p.ink, &fmt_size(r.mem));
                    if ui.clicked(sx, cy, sw - 12.0, rh - 2.0) { self.sel = Some(r.key.clone()); }
                    if ui.dbl_in(sx, cy, sw - 12.0, rh - 2.0) && r.app { if let Some(&wh) = r.wins.first() { crate::shell::wins::activate(wh); } }
                    if ui.rclicked(sx, cy, sw - 12.0, rh - 2.0) {
                        self.sel = Some(r.key.clone());
                        let r = r.clone();
                        menu_at = Some(r);
                    }
                }
            }
            cy += rh;
            content += rh;
        }
        scroll_end(ui, 0x9C5, &mut self.sc, sx, sy, sw, sh, content + 8.0);
        if let Some(r) = menu_at { self.row_menu(ui, &r); }
        if ui.key(VK_DELETE) && ui.inp.focus == 0 { if let Some(r) = self.sel.as_ref().and_then(|k| self.rows.iter().find(|r| &r.key == k)).cloned() { self.end_task(&r); } }
    }

    fn graph_series(&self, g: Graph) -> Vec<f32> { self.hist.get(&(g as u8)).map(|h| h.iter().copied().collect()).unwrap_or_default() }

    /// одна плитка на весь экран: большой график и подробности
    fn detail(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, g: Graph) {
        let p = ui.p;
        ui.c.rrect(x, y, w, h, 22.0, p.surface);
        let col = g.color(&p);
        let (name, num, unit, note) = self.tile_text(g);
        if icon_button(ui, x + 16.0, y + 18.0, 40.0, Ic::Back, p.ink) || ui.key(VK_ESCAPE) || ui.key(VK_BACK) { self.graph = None; return; }
        ui.c.text(F::Extra, 24.0, x + 68.0, y + 40.0, p.ink, name);
        ui.c.text_fit(F::Medium, 13.5, x + 68.0, y + 62.0, w * 0.55, p.muted, &note);
        let uw = ui.c.text_width(F::Bold, 18.0, &unit);
        ui.c.text_right(F::Bold, 18.0, x + w - 26.0, y + 54.0, p.muted, &unit);
        ui.c.text_right(F::Extra, 44.0, x + w - 34.0 - uw, y + 54.0, p.ink, &num);
        let (bx, by, bw, bh) = (x + 22.0, y + 88.0, w - 44.0, h - 206.0);
        ui.c.rrect(bx, by, bw, bh, 16.0, p.bg);
        for k in 1..4 { ui.c.rect(bx, by + bh * k as f32 / 4.0, bw, 1.0, p.line); }
        let s = self.graph_series(g);
        let mx = if g == Graph::Net { s.iter().cloned().fold(65536.0, f32::max) * 1.15 } else { 100.0 };
        plot(ui, bx, by, bw, bh, &s, mx, col, p.bg);
        ui.c.corners(bx, by, bw, bh, 16.0, p.surface);
        ui.c.text(F::Medium, 12.5, bx + 2.0, by + bh + 20.0, p.muted, "минуту назад");
        ui.c.text_right(F::Medium, 12.5, bx + bw - 2.0, by + bh + 20.0, p.muted, "сейчас");
        // подробности
        let det: Vec<(&str, String)> = match g {
            Graph::Cpu => vec![("Загрузка", format!("{:.0}%", self.cpu)), ("Процессы", self.nprocs.to_string()), ("Потоки", self.nthreads.to_string()), ("Работает", crate::sys::info::fmt_uptime(unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000))],
            Graph::Mem => vec![("Занято", fmt_size(self.mem.0)), ("Свободно", fmt_size(self.mem.1 - self.mem.0)), ("Всего", fmt_size(self.mem.1)), ("Загрузка", format!("{:.0}%", self.mem.0 as f64 / self.mem.1.max(1) as f64 * 100.0))],
            Graph::Disk => vec![("Активность", format!("{:.0}%", self.disk.0)), ("Чтение", fmt_speed(self.disk.1)), ("Запись", fmt_speed(self.disk.2))],
            Graph::Net => vec![("Приём", fmt_speed(self.net_speed.0)), ("Отправка", fmt_speed(self.net_speed.1))],
        };
        let dy = by + bh + 38.0;
        let cw = bw / 4.0;
        for (i, (k, v)) in det.iter().enumerate() {
            ui.c.text(F::Semi, 13.5, bx + 2.0 + i as f32 * cw, dy + 20.0, p.muted, k);
            ui.c.text(F::Extra, 19.0, bx + 2.0 + i as f32 * cw, dy + 46.0, p.ink, v);
        }
    }

    fn startup_tab(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        ui.c.rrect(x, y, w, h, 22.0, p.surface);
        let off = scroll_begin(ui, 0x57A, &mut self.sc, x + 6.0, y + 6.0, w - 12.0, h - 12.0);
        let mut cy = y + 10.0 - off;
        for it in self.starts.clone() {
            let locked = it.name == "MimiShell";
            let ic = if !locked && file_exists(&it.exe) && it.exe.to_lowercase().ends_with(".exe") { IconSrc::Shell(it.exe.clone()) } else { IconSrc::Glyph(Ic::Rocket) };
            draw_icon(ui.c, &mut self.ld, &ic, &it.name, x + 20.0, cy + 12.0, 32.0, &p);
            ui.c.text_fit(F::Bold, 15.0, x + 66.0, cy + 26.0, w - 200.0, p.ink, if locked { "Оболочка MimiOS" } else { &it.name });
            ui.c.text_fit(F::Medium, 13.0, x + 66.0, cy + 46.0, w - 200.0, p.muted, &it.cmd);
            if locked { badge(ui.c, x + w - 110.0, cy + 18.0, "всегда", p.chip, p.accent); }
            else if toggle(ui, x + w - 74.0, cy + 18.0, it.enabled) {
                let ok = startup::set_enabled(&it, !it.enabled);
                if !ok { self.toast = Some(("Нужны права администратора.".into(), host::now())); }
                self.starts = startup::list();
            }
            cy += 58.0;
        }
        if self.starts.is_empty() { ui.c.text(F::Medium, 13.5, x + 22.0, y + 40.0, p.muted, "В автозагрузке пусто."); }
        scroll_end(ui, 0x57A, &mut self.sc, x + 6.0, y + 6.0, w - 12.0, h - 12.0, self.starts.len() as f32 * 58.0 + 16.0);
    }
}

impl Graph {
    fn color(self, p: &crate::gfx::Pal) -> Rgba { match self { Graph::Cpu => p.accent, Graph::Mem => p.g_mem, Graph::Disk => p.g_disk, Graph::Net => p.g_net } }
}

/// график за минуту: плотная заливка и линия, правый край — сейчас
#[allow(clippy::too_many_arguments)]
fn plot(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, s: &[f32], mx: f32, col: Rgba, bg: Rgba) {
    if s.len() < 2 { return; }
    let pts: Vec<(f32, f32)> = s.iter().enumerate().map(|(i, v)| (x + w - (s.len() - 1 - i) as f32 * w / 59.0, y + h - 2.0 - (v / mx).clamp(0.0, 1.0) * (h - 5.0))).collect();
    ui.c.push_clip(x, y - 2.0, w, h + 2.0);
    ui.c.area(&pts, y + h, bg.mix(col, 0.16));
    ui.c.polyline(&pts, 2.0, col);
    ui.c.pop_clip();
}

impl View for Monitor {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.clear(p.bg);
        chrome(ui, 0.0);
        self.tabs(ui);
        let (x, y, w, h) = (20.0, 66.0, ui.w - 40.0, ui.h - 66.0 - 20.0);
        match self.tab {
            Tab::Over => self.overview(ui, x, y, w, h),
            Tab::Procs => self.procs_tab(ui, x, y, w, h),
            Tab::Startup => self.startup_tab(ui, x, y, w, h),
        }
        if let Some(i) = menu(ui, &mut self.menu) {
            if self.menu_row.is_none() { crate::settings::restart_shell(); }
            if let Some(r) = self.menu_row.clone() {
                let label = self.menu.items.get(i).map(|m| m.label.clone()).unwrap_or_default();
                match label.as_str() {
                    "Переключиться" => if let Some(&wh) = r.wins.first() { crate::shell::wins::activate(wh); },
                    "Снять задачу" => self.end_task(&r),
                    "Открыть расположение файла" => { spawn_mimi(&["--files", &r.path, "--select", &r.path]); }
                    "Найти в интернете" => { let n = std::path::Path::new(&r.path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(r.name.clone()); shell_open(&crate::shell::search::web_url(&n), None, None, None); }
                    "Проверить на VirusTotal" => crate::sys::virustotal::check(&[&r.path]),
                    "Свойства" => crate::files::fs::properties(&[std::path::PathBuf::from(&r.path)]),
                    _ => {}
                }
            }
        }
        if let Modal::Run(te, admin) = &mut self.modal {
            let (mx, my) = modal(ui, 480.0, 230.0);
            ui.c.text(F::Extra, 18.0, mx + 24.0, my + 42.0, p.ink, "Запустить задачу");
            ui.c.text(F::Medium, 13.0, mx + 24.0, my + 64.0, p.muted, "Программа, папка, документ или адрес в интернете.");
            let r = edit(ui, 0x2A9, te, mx + 24.0, my + 80.0, 432.0, 42.0, "Например: notepad", Some(Ic::Terminal));
            if ui.inp.focus != 0x2A9 && !r.focused { ui.inp.focus = 0x2A9; }
            if checkbox(ui, mx + 24.0, my + 136.0, *admin, "От имени администратора") { *admin = !*admin; }
            let go = button(ui, mx + 480.0 - 140.0, my + 172.0, 120.0, 40.0, "Запустить", Btn::Primary) || r.submit;
            let cancel = button(ui, mx + 480.0 - 270.0, my + 172.0, 120.0, 40.0, "Отмена", Btn::Soft) || r.cancel;
            if go && !te.text.trim().is_empty() {
                let t = expand_env(te.text.trim());
                let (exe, args) = split_cmd(&t);
                if !shell_open(&exe, args.as_deref(), if *admin { Some("runas") } else { None }, None) { self.toast = Some((format!("Не получилось запустить «{exe}»."), host::now())); }
                self.modal = Modal::None;
            } else if cancel { self.modal = Modal::None; }
            end_modal(ui);
        }
        if let Some((t, at)) = self.toast.clone() {
            let age = host::now() - at;
            if age > 3.5 { self.toast = None; } else {
                let k = host::ease_out(((age / 0.18) as f32).min(1.0)) * host::ease_out((((3.5 - age) / 0.25) as f32).min(1.0));
                let tw = ui.c.text_width(F::Semi, 14.0, &t) + 40.0;
                let (tx, ty) = ((ui.w - tw) / 2.0, ui.h - 104.0 + (1.0 - k) * 10.0);
                ui.c.rrect(tx, ty, tw, 42.0, 21.0, p.voice.a((255.0 * k) as u8));
                ui.c.text(F::Semi, 14.0, tx + 20.0, ty + 26.5, p.on_voice.a((255.0 * k) as u8), &t);
                ui.animate();
            }
        }
        if ui.key_mod(0x57, true, false) { unsafe { PostMessageW(ui.hwnd, WM_CLOSE, 0, 0); } }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool {
        if id == 1 { self.sample(); return true; }
        false
    }

    fn message(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg == self.theme_msg && msg != 0 { host::set_dark(theme_dark()); host::later(move || host::redraw(hwnd)); return Some(0); }
        None
    }

    fn min_size(&self) -> (f32, f32) { (800.0, 560.0) }
}

#[allow(dead_code)]
fn _unused(_: HashSet<u8>) {}
