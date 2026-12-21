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
enum Tab { Procs, Perf, Startup }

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
    graph: Graph,
    pdh: Option<Pdh>,
    disk: (f32, f64, f64),
    net_prev: Option<(u64, u64)>,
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
        tab: Tab::Procs, sampler: procs::Sampler::new(), cpu_total: procs::CpuTotal::new(), rows: Vec::new(), nprocs: 0, nthreads: 0, sort: Col::Cpu, sel: None,
        sc: Scroll::default(), ld: Loader::new(std::ptr::null_mut()), menu: Menu::default(), menu_row: None, hist: HashMap::new(), graph: Graph::Cpu, pdh: Pdh::new(),
        disk: (0.0, 0.0, 0.0), net_prev: None, net_speed: (0.0, 0.0), mem: (0, 0), cpu: 0.0, names: HashMap::new(), starts: Vec::new(), modal: Modal::None, toast: None,
        filter: TextEdit::default(), cpu_name: crate::sys::info::cpu_name(), theme_msg: theme_msg(),
    };
    m.sample();
    let h = host::create(Spec::app("MimiMonitor", "Mimi Monitor", 980.0, 680.0), Box::new(m));
    host::with_view(h, |v| { let m = unsafe { &mut *(v as *mut dyn View as *mut Monitor) }; m.ld.set_hwnd(h); });
    host::set_timer(h, 1, 1000);
    host::render(h);
    host::run();
}

/// «Описание файла» из ресурсов версии exe
fn file_description(path: &str) -> Option<String> {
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

const CRITICAL: &[&str] = &["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "svchost.exe", "dwm.exe", "fontdrvhost.exe", "memory compression", "system idle process", "[system process]"];

fn fmt_speed(b: f64) -> String {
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
        if let Some((prx, ptx)) = self.net_prev { self.net_speed = (rx.saturating_sub(prx) as f64, tx.saturating_sub(ptx) as f64); }
        self.net_prev = Some((rx, tx));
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
            let key = if p.path.is_empty() { p.name.to_lowercase() } else { p.path.to_lowercase() };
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
            if r.path.to_lowercase().ends_with("mimi.exe") { r.name = "MimiOS".into(); }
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
        let exe = std::path::Path::new(&r.path).file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_else(|| r.name.to_lowercase());
        if CRITICAL.contains(&exe.as_str()) { self.toast = Some(("Это важный системный процесс — его лучше не трогать.".into(), host::now())); return; }
        let mut fail = 0;
        for &pid in &r.pids { if procs::kill(pid).is_err() { fail += 1; } }
        if fail > 0 { self.toast = Some(("Часть процессов не завершилась: нужны права администратора.".into(), host::now())); }
        self.sample();
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.image(&art::get(Pose::Head), 16.0, 8.0, 32.0, 32.0, 1.0);
        ui.c.text(F::Extra, 16.0, 56.0, 30.0, p.ink, "Mimi Monitor");
        let tx = 200.0;
        ui.nodrag(tx, 4.0, 420.0, 40.0);
        if let Some(i) = segmented(ui, tx, 6.0, &["Процессы", "Производительность", "Автозагрузка"], match self.tab { Tab::Procs => 0, Tab::Perf => 1, Tab::Startup => 2 }) {
            self.tab = [Tab::Procs, Tab::Perf, Tab::Startup][i];
            self.sc.reset();
            if self.tab == Tab::Startup { self.starts = startup::list(); }
        }
    }

    fn procs_tab(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        // панель
        edit(ui, 0xF17, &mut self.filter, x, y, 280.0, 40.0, "Найти процесс", Some(Ic::Search));
        let sel_row = self.sel.as_ref().and_then(|k| self.rows.iter().find(|r| &r.key == k)).cloned();
        if button(ui, x + w - 150.0, y + 1.0, 150.0, 38.0, "Снять задачу", if sel_row.is_some() { Btn::Danger } else { Btn::Soft }) {
            if let Some(r) = sel_row { self.end_task(&r); }
        }
        if button(ui, x + w - 330.0, y + 1.0, 170.0, 38.0, "Запустить задачу", Btn::Soft) { self.modal = Modal::Run(TextEdit::default(), false); }
        let ly = y + 54.0;
        let lh = h - 54.0;
        ui.c.rrect(x, ly, w, lh, 18.0, p.card);
        // заголовки
        let cols = [(Col::Name, "Имя", x + 56.0), (Col::Cpu, "ЦП", x + w - 220.0), (Col::Mem, "Память", x + w - 40.0)];
        for (c, n, cx) in cols {
            let on = self.sort == c;
            let lab = format!("{n}{}", if on { " ↓" } else { "" });
            let tw = ui.c.text_width(F::Bold, 12.5, &lab);
            let bx = if c == Col::Name { cx - 8.0 } else { cx - tw - 8.0 };
            if ui.hover(bx, ly + 8.0, tw + 16.0, 28.0) { ui.c.rrect(bx, ly + 8.0, tw + 16.0, 28.0, 8.0, p.hover); ui.cursor(Cursor::Hand); }
            if c == Col::Name { ui.c.text(F::Bold, 12.5, cx, ly + 27.0, if on { p.accent } else { p.muted }, &lab); } else { ui.c.text_right(F::Bold, 12.5, cx, ly + 27.0, if on { p.accent } else { p.muted }, &lab); }
            if ui.clicked(bx, ly + 8.0, tw + 16.0, 28.0) { self.sort = c; self.sort_rows(); }
        }
        let total_cpu = format!("{:.0}%", self.cpu);
        ui.c.text_right(F::Extra, 12.5, x + w - 220.0, ly + 12.0 + 30.0 + 12.0, p.faint, "");
        let _ = total_cpu;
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
        for (hdr, r) in items {
            let rh = if hdr.is_some() { 34.0 } else { 40.0 };
            if cy + rh >= sy && cy <= sy + sh {
                if let Some(t) = hdr { label(ui.c, x + 18.0, cy + 24.0, t, p.muted); }
                if let Some(r) = r {
                    let selected = self.sel.as_ref() == Some(&r.key);
                    let hov = ui.hover(sx, cy, sw - 12.0, rh - 2.0);
                    if selected { ui.c.rrect(sx, cy, sw - 12.0, rh - 2.0, 10.0, p.sel); } else if hov { ui.c.rrect(sx, cy, sw - 12.0, rh - 2.0, 10.0, p.hover); }
                    let ic = if r.path.is_empty() { IconSrc::Glyph(Ic::Cpu) } else { IconSrc::Shell(r.path.clone()) };
                    draw_icon(ui.c, &mut self.ld, &ic, &r.name, x + 18.0, cy + 8.0, 22.0, &p);
                    ui.c.text_fit(F::Semi, 13.5, x + 56.0, cy + 24.0, w - 360.0, p.ink, &r.name);
                    let heat = (r.cpu / 50.0).clamp(0.0, 1.0);
                    if r.cpu >= 1.0 { ui.c.rrect(x + w - 290.0, cy + 7.0, 78.0, 24.0, 8.0, p.warn.a((40.0 + heat * 120.0) as u8)); }
                    ui.c.text_right(F::Bold, 13.0, x + w - 220.0, cy + 24.0, p.ink, &format!("{:.1}%", r.cpu).replace('.', ","));
                    ui.c.text_right(F::Bold, 13.0, x + w - 40.0, cy + 24.0, p.ink, &fmt_size(r.mem));
                    if ui.clicked(sx, cy, sw - 12.0, rh - 2.0) { self.sel = Some(r.key.clone()); }
                    if ui.dbl_in(sx, cy, sw - 12.0, rh - 2.0) && r.app { if let Some(&wh) = r.wins.first() { crate::shell::wins::activate(wh); } }
                    if ui.rclicked(sx, cy, sw - 12.0, rh - 2.0) {
                        self.sel = Some(r.key.clone());
                        self.menu_row = Some(r.clone());
                        let mut it = Vec::new();
                        if r.app { it.push(MenuItem::new("Переключиться", Some(Ic::External))); }
                        it.push(MenuItem::new("Снять задачу", Some(Ic::Close)).danger());
                        it.push(MenuItem::new("Открыть расположение файла", Some(Ic::Folder)).off(r.path.is_empty()).sep());
                        it.push(MenuItem::new("Найти в интернете", Some(Ic::Globe)));
                        it.push(MenuItem::new("Свойства", Some(Ic::Info)).off(r.path.is_empty()));
                        self.menu.show(ui.inp.mx, ui.inp.my, it, 1);
                    }
                }
            }
            cy += rh;
            content += rh;
        }
        scroll_end(ui, 0x9C5, &mut self.sc, sx, sy, sw, sh, content + 8.0);
        if ui.key(VK_DELETE) && ui.inp.focus == 0 { if let Some(r) = self.sel.as_ref().and_then(|k| self.rows.iter().find(|r| &r.key == k)).cloned() { self.end_task(&r); } }
    }

    fn graph_series(&self, g: Graph) -> Vec<f32> { self.hist.get(&(g as u8)).map(|h| h.iter().copied().collect()).unwrap_or_default() }

    fn perf_tab(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        let gs = [
            (Graph::Cpu, "ЦП", format!("{:.0}%", self.cpu), p.accent),
            (Graph::Mem, "Память", format!("{} / {}", fmt_size(self.mem.0), fmt_size(self.mem.1)), p.pink),
            (Graph::Disk, "Диск", format!("{:.0}%", self.disk.0), p.ok),
            (Graph::Net, "Сеть", format!("↓ {}  ↑ {}", fmt_speed(self.net_speed.0), fmt_speed(self.net_speed.1)), p.warn),
        ];
        let lw = 250.0;
        for (i, (g, n, v, col)) in gs.iter().enumerate() {
            let ty = y + i as f32 * 92.0;
            let on = self.graph == *g;
            let hov = ui.hover(x, ty, lw, 84.0);
            ui.c.rrect(x, ty, lw, 84.0, 16.0, if on { p.sel } else if hov { p.hover } else { p.card });
            if hov { ui.cursor(Cursor::Hand); }
            ui.c.text(F::Extra, 14.5, x + 16.0, ty + 26.0, p.ink, n);
            ui.c.text_fit(F::Semi, 12.0, x + 16.0, ty + 46.0, lw - 32.0, p.muted, v);
            let s = self.graph_series(*g);
            let mx = if *g == Graph::Net { s.iter().cloned().fold(1024.0, f32::max) } else { 100.0 };
            spark(ui, x + 16.0, ty + 54.0, lw - 32.0, 22.0, &s, mx, *col);
            if ui.clicked(x, ty, lw, 84.0) { self.graph = *g; }
        }
        // большой график
        let (gx, gw) = (x + lw + 14.0, w - lw - 14.0);
        ui.c.rrect(gx, y, gw, h, 18.0, p.card);
        let (g, n, v, col) = gs.iter().find(|t| t.0 == self.graph).cloned().unwrap();
        ui.c.text(F::Extra, 22.0, gx + 22.0, y + 40.0, p.ink, n);
        ui.c.text_right(F::Bold, 15.0, gx + gw - 22.0, y + 40.0, col, &v);
        let sub = match g { Graph::Cpu => self.cpu_name.clone(), Graph::Mem => "Физическая память".into(), Graph::Disk => "Активность всех дисков".into(), Graph::Net => "Все сетевые адаптеры".into() };
        ui.c.text_fit(F::Medium, 13.0, gx + 22.0, y + 62.0, gw - 44.0, p.muted, &sub);
        let (bx, by, bw, bh) = (gx + 22.0, y + 80.0, gw - 44.0, h - 200.0);
        ui.c.rrect(bx, by, bw, bh, 12.0, p.chip);
        for k in 1..4 { ui.c.rect(bx, by + bh * k as f32 / 4.0, bw, 1.0, p.line); }
        let s = self.graph_series(g);
        let mx = if g == Graph::Net { s.iter().cloned().fold(1024.0, f32::max) * 1.2 } else { 100.0 };
        if s.len() >= 2 {
            let pts: Vec<(f32, f32)> = s.iter().enumerate().map(|(i, v)| (bx + bw - (s.len() - 1 - i) as f32 * bw / 59.0, by + bh - (v / mx).clamp(0.0, 1.0) * (bh - 4.0))).collect();
            ui.c.push_clip(bx, by, bw, bh);
            ui.c.area(&pts, by + bh, col.a(60));
            ui.c.polyline(&pts, 2.0, col);
            ui.c.pop_clip();
        }
        ui.c.text(F::Medium, 11.5, bx, by + bh + 18.0, p.faint, "60 секунд");
        ui.c.text_right(F::Medium, 11.5, bx + bw, by + bh + 18.0, p.faint, "сейчас");
        // подробности
        let det: Vec<(&str, String)> = match g {
            Graph::Cpu => vec![("Загрузка", format!("{:.0}%", self.cpu)), ("Процессы", self.nprocs.to_string()), ("Потоки", self.nthreads.to_string()), ("Работает", crate::sys::info::fmt_uptime(unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000))],
            Graph::Mem => vec![("Занято", fmt_size(self.mem.0)), ("Свободно", fmt_size(self.mem.1 - self.mem.0)), ("Всего", fmt_size(self.mem.1)), ("Загрузка", format!("{:.0}%", self.mem.0 as f64 / self.mem.1.max(1) as f64 * 100.0))],
            Graph::Disk => vec![("Активность", format!("{:.0}%", self.disk.0)), ("Чтение", fmt_speed(self.disk.1)), ("Запись", fmt_speed(self.disk.2))],
            Graph::Net => vec![("Приём", fmt_speed(self.net_speed.0)), ("Отправка", fmt_speed(self.net_speed.1))],
        };
        let dy = by + bh + 36.0;
        let cw = bw / 4.0;
        for (i, (k, v)) in det.iter().enumerate() {
            ui.c.text(F::Semi, 12.0, bx + i as f32 * cw, dy + 16.0, p.muted, k);
            ui.c.text(F::Extra, 17.0, bx + i as f32 * cw, dy + 42.0, p.ink, v);
        }
    }

    fn startup_tab(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        ui.c.rrect(x, y, w, h, 18.0, p.card);
        let off = scroll_begin(ui, 0x57A, &mut self.sc, x + 6.0, y + 6.0, w - 12.0, h - 12.0);
        let mut cy = y + 10.0 - off;
        for it in self.starts.clone() {
            let locked = it.name == "MimiShell";
            let ic = if file_exists(&it.exe) && it.exe.to_lowercase().ends_with(".exe") { IconSrc::Shell(it.exe.clone()) } else { IconSrc::Glyph(Ic::Rocket) };
            draw_icon(ui.c, &mut self.ld, &ic, &it.name, x + 20.0, cy + 12.0, 32.0, &p);
            ui.c.text_fit(F::Bold, 14.0, x + 66.0, cy + 27.0, w - 200.0, p.ink, if locked { "Оболочка MimiOS" } else { &it.name });
            ui.c.text_fit(F::Medium, 12.0, x + 66.0, cy + 45.0, w - 200.0, p.muted, &it.cmd);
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

fn spark(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, s: &[f32], mx: f32, col: Rgba) {
    if s.len() < 2 { return; }
    let pts: Vec<(f32, f32)> = s.iter().enumerate().map(|(i, v)| (x + w - (s.len() - 1 - i) as f32 * w / 59.0, y + h - (v / mx).clamp(0.0, 1.0) * h)).collect();
    ui.c.push_clip(x, y - 2.0, w, h + 4.0);
    ui.c.area(&pts, y + h, col.a(50));
    ui.c.polyline(&pts, 1.5, col);
    ui.c.pop_clip();
}

impl View for Monitor {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.clear(p.bg);
        chrome(ui, 0.0);
        self.tabs(ui);
        let (x, y, w, h) = (14.0, 56.0, ui.w - 28.0, ui.h - 56.0 - 50.0);
        match self.tab {
            Tab::Procs => self.procs_tab(ui, x, y, w, h),
            Tab::Perf => self.perf_tab(ui, x, y, w, h),
            Tab::Startup => self.startup_tab(ui, x, y, w, h),
        }
        // нижняя строка
        let by = ui.h - 44.0;
        // три показателя: число крупно, подпись рядом — без строки через точки
        let mut sx = x + 4.0;
        for (v, l) in [(self.nprocs.to_string(), "процессов"), (format!("{:.0}%", self.cpu), "ЦП"), (format!("{:.0}%", self.mem.0 as f64 / self.mem.1.max(1) as f64 * 100.0), "памяти")] {
            ui.c.text(F::Bold, 13.5, sx, by + 24.0, p.ink, &v);
            sx += ui.c.text_width(F::Bold, 13.5, &v) + 5.0;
            ui.c.text(F::Medium, 13.0, sx, by + 24.0, p.muted, l);
            sx += ui.c.text_width(F::Medium, 13.0, l) + 22.0;
        }
        if button(ui, x + w - 210.0, by + 2.0, 210.0, 36.0, "Перезапустить оболочку", Btn::Ghost) { crate::settings::restart_shell(); }
        if let Some(i) = menu(ui, &mut self.menu) {
            if let Some(r) = self.menu_row.clone() {
                let label = self.menu.items.get(i).map(|m| m.label.clone()).unwrap_or_default();
                match label.as_str() {
                    "Переключиться" => if let Some(&wh) = r.wins.first() { crate::shell::wins::activate(wh); },
                    "Снять задачу" => self.end_task(&r),
                    "Открыть расположение файла" => { spawn_mimi(&["--files", &r.path, "--select", &r.path]); }
                    "Найти в интернете" => { let n = std::path::Path::new(&r.path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(r.name.clone()); shell_open(&crate::shell::search::web_url(&n), None, None, None); }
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
                let (exe, args) = match t.split_once(' ') { Some((a, b)) if !std::path::Path::new(&t).exists() => (a.to_string(), Some(b.to_string())), _ => (t.clone(), None) };
                shell_open(&exe, args.as_deref(), if *admin { Some("runas") } else { None }, None);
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

    fn min_size(&self) -> (f32, f32) { (760.0, 480.0) }
}

#[allow(dead_code)]
fn _unused(_: HashSet<u8>) {}
