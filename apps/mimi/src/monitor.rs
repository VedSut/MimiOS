//! Mimi Monitor — диспетчер задач MimiOS (Ctrl+Shift+Esc).

use crate::art::{self, Pose};
use crate::gfx::{Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::Loader;
use crate::shell::apps::{draw_icon, IconSrc};
use crate::settings::autoruns as deep;
use crate::sys::{autoruns, gpu, guard, net, netuse, procs, startup};
use crate::util::*;
use crate::widgets::*;
use std::collections::{HashMap, VecDeque};
use std::sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc, Mutex};
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const SIDE: f32 = 252.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page { Res(Graph), Procs, Startup }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Col { Name, Cpu, Gpu, Disk, Mem }

impl Col {
    const ALL: [Col; 4] = [Col::Cpu, Col::Gpu, Col::Disk, Col::Mem];
    fn name(self) -> &'static str { match self { Col::Name => "Имя", Col::Cpu => "ЦП", Col::Gpu => "Видеокарта", Col::Disk => "Диск", Col::Mem => "Память" } }
    fn id(self) -> &'static str { match self { Col::Name => "name", Col::Cpu => "cpu", Col::Gpu => "gpu", Col::Disk => "disk", Col::Mem => "mem" } }

    /// порядок столбцов из настроек: лишнее отбрасывается, пропавшее встаёт в конец
    fn order(saved: &str) -> Vec<Col> {
        let mut v: Vec<Col> = Vec::new();
        for c in saved.split(',').filter_map(|s| Col::ALL.into_iter().find(|c| c.id() == s)).chain(Col::ALL) { if !v.contains(&c) { v.push(c); } }
        v
    }

    /// поставить столбец на место другого, остальные сдвинутся
    fn carry(v: &mut Vec<Col>, c: Col, to: Col) {
        if let (Some(a), Some(b)) = (v.iter().position(|x| *x == c), v.iter().position(|x| *x == to)) { v.remove(a); v.insert(b, c); }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Graph { Cpu, Gpu, Mem, Disk, Net }

/// disk и net — байт в секунду
#[derive(Clone, Default)]
struct Row { key: String, name: String, path: String, pids: Vec<u32>, cpu: f32, gpu: f32, mem: u64, disk: f64, net: f64, app: bool, wins: Vec<isize>, frozen: bool }

/// один замер, приходит из фонового потока
#[derive(Clone, Default)]
struct Snap { rows: Vec<Row>, nprocs: usize, nthreads: u32, cpu: f32, mem: (u64, u64), disk: (f32, f64, f64), net: (f64, f64), gpu: gpu::Gpu,
    /// удалось ли узнать диск и сеть по программам; Windows отказалась считать сеть
    disk_by: bool, net_by: bool, net_fail: bool }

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

enum Modal { None, Run(TextEdit, bool), Driver(autoruns::Entry) }

pub struct Monitor {
    page: Page,
    s: Snap,
    fresh: Arc<Mutex<Option<Snap>>>,
    /// открыта страница «Сеть»: только тогда считается сеть по программам
    want_net: Arc<AtomicBool>,
    again: Option<mpsc::Sender<()>>,
    sort: Col,
    sel: Option<String>,
    /// список на странице ресурса, как он показан: под мышью строки не меняются местами
    shown: Vec<Row>,
    sc: Scroll,
    ld: Loader,
    menu: Menu,
    menu_row: Option<Row>,
    hist: HashMap<u8, VecDeque<f32>>,
    starts: Vec<startup::Item>,
    /// расширенный просмотр автозагрузки
    deep: bool,
    auto: deep::Data,
    /// список и что сказать, из фонового потока
    auto_done: Arc<Mutex<Option<(Vec<autoruns::Entry>, String)>>>,
    auto_busy: bool,
    /// открыто меню записи автозагрузки, а не программы
    menu_auto: bool,
    cols: Vec<Col>,
    /// столбец, который тянут мышью, и сдвинулся ли он от нажатия
    drag: Option<(Col, bool)>,
    hwnd: usize,
    modal: Modal,
    toast: Option<(String, f64)>,
    filter: TextEdit,
    cpu_name: String,
    gpu_name: String,
    admin: bool,
    theme_msg: u32,
}

fn blank() -> Monitor {
    Monitor {
        page: Page::Res(Graph::Cpu), s: Snap::default(), fresh: Arc::default(), want_net: Arc::default(), again: None, sort: Col::Cpu, sel: None, shown: Vec::new(),
        sc: Scroll::default(), ld: Loader::new(std::ptr::null_mut()), menu: Menu::default(), menu_row: None, hist: HashMap::new(), starts: Vec::new(), deep: false, auto: Default::default(), auto_done: Arc::default(), auto_busy: false, menu_auto: false, cols: Col::order(""), drag: None, hwnd: 0, modal: Modal::None, toast: None,
        filter: TextEdit::default(), cpu_name: String::new(), gpu_name: String::new(), admin: is_admin(), theme_msg: theme_msg(),
    }
}

pub fn run() {
    host::init_process();
    // «--fresh» — тот же Монитор открывается заново с правами, а прежнее окно ещё закрывается
    if !std::env::args().any(|a| a == "--fresh") {
        unsafe {
            let h = FindWindowW(wide("MimiMonitor").as_ptr(), std::ptr::null());
            if !h.is_null() { if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); } SetForegroundWindow(h); return; }
        }
    }
    let mut m = blank();
    m.cpu_name = crate::sys::info::cpu_name();
    m.cols = Col::order(&setting("MonitorCols").unwrap_or_default());
    // нагрузка берётся у NVIDIA, если она есть, — и название должно быть её
    let cards = crate::sys::info::gpus();
    m.gpu_name = cards.iter().find(|n| n.contains("NVIDIA")).or(cards.first()).cloned().unwrap_or_default();
    let (tx, rx) = mpsc::channel();
    m.again = Some(tx);
    let (fresh, want_net) = (m.fresh.clone(), m.want_net.clone());
    let h = host::create(Spec::app("MimiMonitor", "Mimi Monitor", 1000.0, 740.0), Box::new(m));
    host::with_view(h, |v| { let m = unsafe { &mut *(v as *mut dyn View as *mut Monitor) }; m.ld.set_hwnd(h); m.hwnd = h as usize; });
    let hw = h as usize;
    std::thread::spawn(move || {
        netuse::clean();
        let mut p = Probe::new();
        // загрузка — разница двух замеров, поэтому второй почти сразу
        let mut wait = Duration::from_millis(300);
        loop {
            let s = p.take(want_net.load(Ordering::Relaxed));
            if let Ok(mut f) = fresh.lock() { *f = Some(s); }
            host::redraw(hw as HWND);
            match rx.recv_timeout(wait) { Err(mpsc::RecvTimeoutError::Disconnected) => return, _ => wait = Duration::from_secs(1) }
        }
    });
    host::render(h);
    host::run();
    netuse::stop();
}

/// «Описание файла» из ресурсов версии exe
pub(crate) fn file_description(path: &str) -> Option<String> { version_text(path, "FileDescription") }

/// строка из ресурсов версии exe: FileDescription, CompanyName, ProductVersion…
pub(crate) fn version_text(path: &str, what: &str) -> Option<String> {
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
        let key = format!(r"\StringFileInfo\{lang:04x}{cp:04x}\{what}");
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

/// всё, что нужно для замеров; живёт в фоновом потоке
struct Probe {
    sampler: procs::Sampler,
    cpu: procs::CpuTotal,
    pdh: Option<Pdh>,
    net_prev: Option<(u64, u64, f64)>,
    net_speed: (f64, f64),
    disk_prev: Option<(HashMap<u32, u64>, f64)>,
    /// когда забраны прошлые байты сети по программам
    net_at: Option<f64>,
    /// последние скорости диска и сети по программам
    disk_by: Option<HashMap<u32, f64>>,
    net_by: Option<HashMap<u32, f64>>,
    names: HashMap<String, String>,
}

impl Probe {
    fn new() -> Probe { Probe { sampler: procs::Sampler::new(), cpu: procs::CpuTotal::new(), pdh: Pdh::new(), net_prev: None, net_speed: (0.0, 0.0), disk_prev: None, net_at: None, disk_by: None, net_by: None, names: HashMap::new() } }

    fn take(&mut self, want_net: bool) -> Snap {
        let list = self.sampler.sample();
        let mut s = Snap { cpu: self.cpu.sample(), mem: procs::memory(), gpu: gpu::sample(), nprocs: list.len(), nthreads: list.iter().map(|p| p.threads).sum(), ..Default::default() };
        if let Some(p) = &self.pdh { s.disk = p.sample(); }
        let gpu_by = gpu::by_pid();
        let (rx, tx) = net::counters();
        let t = host::now();
        // повторный замер сразу после прошлого (сняли задачу) дал бы ложный ноль или скачок: скорости остаются прежними
        const SOON: f64 = 0.25;
        if let Some((prx, ptx, pt)) = self.net_prev {
            let dt = t - pt;
            if dt > SOON { self.net_speed = (rx.saturating_sub(prx) as f64 / dt, tx.saturating_sub(ptx) as f64 / dt); self.net_prev = Some((rx, tx, t)); }
        } else { self.net_prev = Some((rx, tx, t)); }
        s.net = self.net_speed;
        if self.disk_prev.as_ref().is_none_or(|p| t - p.1 > SOON) {
            if let Some(cur) = procs::disk() {
                if let Some((prev, at)) = &self.disk_prev { self.disk_by = Some(cur.iter().filter_map(|(pid, b)| Some((*pid, b.saturating_sub(*prev.get(pid)?) as f64 / (t - at)))).collect()); }
                self.disk_prev = Some((cur, t));
            }
        }
        if !want_net { netuse::stop(); (self.net_at, self.net_by) = (None, None); }
        else if !netuse::start() { s.net_fail = true; }
        else if self.net_at.is_none_or(|at| t - at > SOON) {
            if let (Some(b), Some(at)) = (netuse::take(), self.net_at) { self.net_by = Some(b.into_iter().map(|(pid, n)| (pid, n as f64 / (t - at))).collect()); }
            self.net_at = Some(t);
        }
        (s.disk_by, s.net_by) = (self.disk_by.is_some(), self.net_by.is_some());
        let speed = |by: &Option<HashMap<u32, f64>>, pid: u32| by.as_ref().and_then(|m| m.get(&pid)).copied().unwrap_or(0.0);
        let ice = guard::stopped();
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
        for p in list {
            if p.pid == 0 { continue; }
            // окна MimiOS — один и тот же Mimi.exe: у каждого своя строка, чтобы не снять вместе с ним оболочку
            let mimi = p.name.eq_ignore_ascii_case("mimi.exe");
            let key = if mimi { format!("{}#{}", p.path.to_lowercase(), p.pid) } else if p.path.is_empty() { p.name.to_lowercase() } else { p.path.to_lowercase() };
            let r = groups.entry(key.clone()).or_insert_with(|| Row { key: key.clone(), path: p.path.clone(), ..Default::default() });
            r.pids.push(p.pid);
            r.cpu += p.cpu;
            r.mem += p.mem;
            r.gpu = (r.gpu + gpu_by.get(&p.pid).copied().unwrap_or(0.0)).min(100.0);
            r.disk += speed(&self.disk_by, p.pid);
            r.net += speed(&self.net_by, p.pid);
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
            // хоть один: новую копию замороженной программы могли запустить позже, а вернуть надо и старую
            r.frozen = r.pids.iter().any(|p| ice.contains(p));
        }
        s.rows = rows;
        s
    }
}

impl Monitor {
    fn push(&mut self, g: Graph, v: f32) {
        let h = self.hist.entry(g as u8).or_default();
        h.push_back(v);
        while h.len() > 60 { h.pop_front(); }
    }

    /// работа с автозагрузкой в стороне от окна: проверка подписей идёт секунды
    fn auto_job(&mut self, work: impl FnOnce() -> (Vec<autoruns::Entry>, String) + Send + 'static) {
        if self.auto_busy { self.say("Ещё заканчиваю прошлое дело. Повторите через пару секунд."); return; }
        self.auto_busy = true;
        let (done, h) = (self.auto_done.clone(), self.hwnd);
        std::thread::spawn(move || {
            let r = work();
            if let Ok(mut d) = done.lock() { *d = Some(r); }
            host::redraw(h as HWND);
        });
    }

    fn take_auto(&mut self) {
        let Some((l, said)) = self.auto_done.lock().ok().and_then(|mut d| d.take()) else { return };
        self.auto_busy = false;
        self.auto.list = Some(l.into());
        if !said.is_empty() { self.say(&said); self.starts = startup::list(); }
    }

    /// забрать готовый замер
    fn take_fresh(&mut self) {
        let Some(s) = self.fresh.lock().ok().and_then(|mut f| f.take()) else { return };
        self.push(Graph::Cpu, s.cpu);
        self.push(Graph::Gpu, s.gpu.load.unwrap_or(0.0));
        self.push(Graph::Mem, s.mem.0 as f32 / s.mem.1.max(1) as f32 * 100.0);
        self.push(Graph::Disk, s.disk.0);
        self.push(Graph::Net, (s.net.0 + s.net.1) as f32);
        self.s = s;
        self.sort_rows();
    }

    fn sample_now(&self) { if let Some(a) = &self.again { let _ = a.send(()); } }

    fn go(&mut self, page: Page) {
        self.page = page;
        self.sc.reset();
        self.shown.clear();
        self.want_net.store(page == Page::Res(Graph::Net), Ordering::Relaxed);
        self.drag = None;
        if page == Page::Startup { self.starts = startup::list(); self.auto.list = None; }
        if page == Page::Res(Graph::Net) { self.sample_now(); }
    }

    fn sort_rows(&mut self) {
        let rows = &mut self.s.rows;
        match self.sort {
            Col::Name => rows.sort_by_key(|a| a.name.to_lowercase()),
            Col::Cpu => rows.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem))),
            Col::Gpu => rows.sort_by(|a, b| b.gpu.total_cmp(&a.gpu).then(b.mem.cmp(&a.mem))),
            Col::Disk => rows.sort_by(|a, b| b.disk.total_cmp(&a.disk).then(b.mem.cmp(&a.mem))),
            Col::Mem => rows.sort_by(|a, b| b.mem.cmp(&a.mem)),
        }
    }

    fn end_task(&mut self, r: &Row) {
        if r.key.contains("mimi.exe#") {
            if r.pids.contains(&shell_pid()) { crate::settings::restart_shell(); self.toast = Some(("Оболочка перезапущена.".into(), host::now())); return; }
            if r.pids.contains(&unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() }) { netuse::stop(); std::process::exit(0); }
        }
        let exe = std::path::Path::new(&r.path).file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_else(|| r.name.to_lowercase());
        if CRITICAL.contains(&exe.as_str()) { self.toast = Some(("Это важный системный процесс — его лучше не трогать.".into(), host::now())); return; }
        // last, а не any: закрыть надо все
        if let Some(why) = r.pids.iter().filter_map(|p| procs::kill(*p).err()).last() { self.say(&format!("Не закрылось: {why}.")); }
        self.sample_now();
    }

    fn say(&mut self, t: &str) { self.toast = Some((t.into(), host::now())); }

    /// заморозить программу или вернуть её к работе
    fn freeze(&mut self, r: &Row, on: bool) {
        if on && !r.may_freeze() { self.say("Это часть системы: без неё остановится весь компьютер."); return; }
        match if on { guard::pause(&r.path) } else { guard::resume(&r.path) } {
            Ok(()) => {
                // кнопка меняется сразу, не дожидаясь замера
                if let Some(o) = self.s.rows.iter_mut().find(|o| o.key == r.key) { o.frozen = on; }
                self.say(if on { "Заморожено. Разморозить можно во «Всех процессах»." } else { "Программа снова работает." });
            }
            Err(why) => self.say(why),
        }
        self.sample_now();
    }

    fn open(&mut self, r: &Row) {
        if r.frozen { self.say("Программа заморожена. Сначала разморозьте её."); return; }
        if let Some(&wh) = r.wins.first() { crate::shell::wins::activate(wh); }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let base = ui.p;
        let p = base.on_cocoa();
        ui.p = p;
        ui.c.rect(0.0, 0.0, SIDE, ui.h, p.side);
        ui.caption(0.0, 0.0, SIDE, 62.0);
        ui.c.image(&art::get(Pose::Head), 20.0, 13.0, 38.0, 38.0, 1.0);
        ui.c.text(F::Extra, 18.0, 68.0, 38.5, p.ink, "Монитор");
        let mut pages: Vec<Page> = [Graph::Cpu, Graph::Gpu, Graph::Mem, Graph::Disk, Graph::Net].into_iter().filter(|g| *g != Graph::Gpu || self.s.gpu.load.is_some()).map(Page::Res).collect();
        let (x, w, top, foot) = (12.0, SIDE - 24.0, 68.0, ui.h - 104.0);
        let step = ((foot - top) / pages.len() as f32).min(88.0);
        pages.extend([Page::Procs, Page::Startup]);
        let place = |i: usize, pg: Page| match pg {
            Page::Res(_) => (top + i as f32 * step, step - 6.0),
            Page::Procs => (foot + 4.0, 42.0),
            Page::Startup => (foot + 49.0, 42.0),
        };
        let mut pick = None;
        for (i, &pg) in pages.iter().enumerate() {
            let (y, h) = place(i, pg);
            let on = self.page == pg;
            let hov = ui.hover(x, y, w, h);
            let k = ui.anim(idn("mon_hov", i), if hov && !on { 1.0 } else { 0.0 }, 0.04);
            if on { ui.c.rrect(x, y, w, h, 16.0, p.glow); } else if k > 0.01 { ui.c.rrect(x, y, w, h, 16.0, p.side_in.a((255.0 * k) as u8)); }
            if hov && !on { ui.cursor(Cursor::Hand); }
            let (ink, dim) = if on { (p.on_accent, p.on_accent) } else { (p.ink, p.muted) };
            match pg {
                Page::Res(g) => {
                    let (name, num, unit) = self.reading(g);
                    let cy = y + h / 2.0;
                    ui.c.text(F::Semi, 14.5, x + 16.0, cy - 7.0, dim, name);
                    ui.c.text(F::Extra, 22.0, x + 16.0, cy + 20.0, ink, &num);
                    let nw = ui.c.text_width(F::Extra, 22.0, &num);
                    ui.c.text(F::Bold, 13.0, x + 21.0 + nw, cy + 20.0, dim, &unit);
                    let (s, mx) = self.series(g);
                    let bg = if on { p.glow } else { p.side.mix(p.side_in, k) };
                    plot(ui, x + w - 84.0, cy - 21.0, 70.0, 42.0, &s, mx, if on { p.on_accent } else { p.glow }, bg);
                }
                _ => {
                    let (ic, name) = if pg == Page::Procs { (Ic::Task, "Все процессы") } else { (Ic::Rocket, "Автозагрузка") };
                    icon(ui.c, ic, x + 14.0, y + 11.0, 20.0, dim);
                    ui.c.text(F::Bold, 14.5, x + 46.0, y + 26.5, ink, name);
                }
            }
            if ui.clicked(x, y, w, h) && !on { pick = Some(pg); }
        }
        // стрелки листают страницы, пока человек не пишет
        if ui.inp.focus == 0 && matches!(self.modal, Modal::None) && !self.menu.open {
            let at = pages.iter().position(|g| *g == self.page).unwrap_or(0);
            if ui.key_mod(VK_DOWN, false, false) && at + 1 < pages.len() { pick = Some(pages[at + 1]); }
            if ui.key_mod(VK_UP, false, false) && at > 0 { pick = Some(pages[at - 1]); }
        }
        if let Some(pg) = pick { self.go(pg); ui.inp.focus = 0; ui.animate(); }
        ui.p = base;
    }

    /// название, число и единица
    fn reading(&self, g: Graph) -> (&'static str, String, String) {
        let s = &self.s;
        match g {
            Graph::Cpu => ("Процессор", format!("{:.0}", s.cpu), "%".into()),
            Graph::Gpu => ("Видеокарта", format!("{:.0}", s.gpu.load.unwrap_or(0.0)), "%".into()),
            Graph::Mem => { let gb = 1073741824.0; ("Память", format!("{:.1}", s.mem.0 as f64 / gb).replace('.', ","), format!("ГБ из {:.0}", s.mem.1 as f64 / gb)) }
            Graph::Disk => ("Диск", format!("{:.0}", s.disk.0), "%".into()),
            Graph::Net => {
                let t = fmt_speed(s.net.0 + s.net.1);
                let (a, b) = t.split_once(' ').unwrap_or((&t, ""));
                ("Сеть", a.into(), b.into())
            }
        }
    }

    /// график за минуту и верх его шкалы
    fn series(&self, g: Graph) -> (Vec<f32>, f32) {
        let s: Vec<f32> = self.hist.get(&(g as u8)).map(|h| h.iter().copied().collect()).unwrap_or_default();
        let mx = if g == Graph::Net { s.iter().cloned().fold(65536.0, f32::max) * 1.15 } else { 100.0 };
        (s, mx)
    }

    fn facts(&self, g: Graph) -> Vec<(&'static str, String)> {
        let s = &self.s;
        match g {
            Graph::Cpu => vec![("Процессы", s.nprocs.to_string()), ("Потоки", s.nthreads.to_string()), ("Работает", crate::sys::info::fmt_uptime(unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000))],
            Graph::Gpu => {
                let gb = |b: u64| format!("{:.1}", b as f64 / 1073741824.0).replace('.', ",");
                let mut v = Vec::new();
                if let Some(t) = s.gpu.temp { v.push(("Температура", format!("{t}°"))); }
                if let Some(u) = s.gpu.used { v.push(("Своя память", match s.gpu.total { Some(t) => format!("{} из {:.0} ГБ", gb(u), t as f64 / 1073741824.0), None => format!("{} ГБ", gb(u)) })); }
                if let Some(m) = s.gpu.mhz { v.push(("Частота", format!("{m} МГц"))); }
                v
            }
            Graph::Mem => vec![("Занято", format!("{:.0}%", s.mem.0 as f64 / s.mem.1.max(1) as f64 * 100.0)), ("Свободно", fmt_size(s.mem.1 - s.mem.0))],
            Graph::Disk => vec![("Чтение", fmt_speed(s.disk.1)), ("Запись", fmt_speed(s.disk.2))],
            Graph::Net => vec![("Приём", fmt_speed(s.net.0)), ("Отправка", fmt_speed(s.net.1))],
        }
    }

    /// программы, которые занимают этот ресурс, самые прожорливые первыми
    fn eaters(&mut self, g: Graph, hold: bool) -> Vec<Row> {
        let mut rows: Vec<Row> = self.s.rows.iter().filter(|r| r.uses(g) >= g.least()).cloned().collect();
        rows.sort_by(|a, b| b.uses(g).total_cmp(&a.uses(g)).then(b.mem.cmp(&a.mem)));
        if hold {
            // место держит и та, что затихла или закрылась (тогда у неё нет процессов): иначе под мышь приедет другая и закроют её. Новые — в конец
            let mut v: Vec<Row> = self.shown.iter().map(|o| self.s.rows.iter().find(|r| r.key == o.key).cloned()
                .unwrap_or_else(|| Row { key: o.key.clone(), name: o.name.clone(), path: o.path.clone(), app: o.app, ..Default::default() })).collect();
            rows.retain(|r| !v.iter().any(|o| o.key == r.key));
            v.append(&mut rows);
            rows = v;
        }
        self.shown = rows.clone();
        rows
    }

    fn resource(&mut self, ui: &mut Ui, x: f32, w: f32, g: Graph) {
        let p = ui.p;
        let (name, num, unit) = self.reading(g);
        let note = match g { Graph::Cpu => self.cpu_name.clone(), Graph::Gpu => self.gpu_name.clone(), Graph::Mem => "Оперативная память".into(), Graph::Disk => "Все диски вместе".into(), Graph::Net => "Все подключения вместе".into() };
        ui.c.text(F::Extra, 24.0, x + 8.0, 44.0, p.ink, name);
        ui.c.text_fit(F::Medium, 14.0, x + 8.0, 67.0, w - 16.0, p.muted, &note);
        // график
        let y = 84.0;
        let h = ((ui.h - y - 20.0) * 0.5).clamp(230.0, 420.0);
        let col = g.color(&p);
        ui.c.rrect(x, y, w, h, 22.0, p.surface);
        let (gy, gh) = (y + 112.0, h - 112.0);
        for k in 0..3 { ui.c.rect(x, gy + gh * k as f32 / 4.0, w, 1.0, p.line); }
        let (s, mx) = self.series(g);
        plot(ui, x, gy, w, gh, &s, mx, col, p.surface);
        ui.c.corners(x, y, w, h, 22.0, p.bg);
        ui.c.text(F::Extra, 58.0, x + 22.0, y + 76.0, p.ink, &num);
        let nw = ui.c.text_width(F::Extra, 58.0, &num);
        ui.c.text(F::Bold, 24.0, x + 32.0 + nw, y + 76.0, p.muted, &unit);
        // подробности справа от числа: сколько поместится
        let left = x + 32.0 + nw + ui.c.text_width(F::Bold, 24.0, &unit) + 36.0;
        let facts = self.facts(g);
        let n = facts.len().min(((x + w - 12.0 - left) / 128.0).max(0.0) as usize);
        let cw = ((x + w - 12.0 - left) / n.max(1) as f32).min(156.0);
        for (i, (k, v)) in facts.iter().take(n).enumerate() {
            let fx = x + w - 12.0 - (n - i) as f32 * cw;
            ui.c.text(F::Semi, 13.5, fx, y + 42.0, p.muted, k);
            ui.c.text_fit(F::Extra, 18.0, fx, y + 68.0, cw - 10.0, p.ink, v);
        }
        // кто занимает
        let ly = y + h + 14.0;
        ui.c.text(F::Extra, 17.0, x + 14.0, ly + 20.0, p.ink, g.who());
        let (top, rh) = (ly + 36.0, 52.0);
        let known = match g { Graph::Disk => self.s.disk_by, Graph::Net => self.s.net_by, _ => true };
        // не hover: в кадре, где закрылось меню, он ещё молчит, и строки успели бы перепрыгнуть
        let hold = !self.shown.is_empty() && (self.menu.open || ui.inp.inside && ui.inside(x, top, w, ui.h - top));
        let rows = if known { self.eaters(g, hold) } else { Vec::new() };
        if rows.is_empty() {
            let rights = !known && !self.admin;
            let t = if rights { "Чтобы увидеть программы, Монитору нужны права администратора." } else if g == Graph::Net && self.s.net_fail { "Windows не даёт посчитать сеть по программам. Обычно помогает перезагрузка." } else if !known || self.s.rows.is_empty() { "Собираю данные…" } else { g.idle() };
            ui.c.text_fit(F::Medium, 14.5, x + 14.0, top + 20.0, w - 28.0, p.muted, t);
            if rights && button(ui, x + 14.0, top + 36.0, 190.0, 40.0, "Открыть с правами", Btn::Soft) && shell_open(&mimi_exe().to_string_lossy(), Some("--monitor --fresh"), Some("runas"), None) {
                netuse::stop();
                std::process::exit(0);
            }
            return;
        }
        let n = (((ui.h - 16.0 - top) / rh) as usize).max(1);
        let seen = rows.iter().take(n).map(|r| r.uses(g)).fold(0.0, f64::max);
        // пока мышь над списком, новая программа встаёт в конец и может не поместиться
        if let Some(r) = rows.iter().skip(n).max_by(|a, b| a.uses(g).total_cmp(&b.uses(g))).filter(|r| r.uses(g) > seen) {
            let t = ui.c.ellipsize(F::Semi, 14.0, &format!("Сейчас больше всех: {}, {}", r.name, g.show(r.uses(g))), w - 52.0 - ui.c.text_width(F::Extra, 17.0, g.who()));
            ui.c.text_right(F::Semi, 14.0, x + w - 14.0, ly + 20.0, p.muted, &t);
        }
        let peak = seen.max(g.full());
        for (i, r) in rows.iter().take(n).enumerate() {
            let (ry, bh) = (top + i as f32 * rh, rh - 2.0);
            let gone = r.pids.is_empty();
            let hov = !gone && ui.hover(x, ry, w, bh) && !self.menu.open;
            if hov { ui.c.rrect(x, ry, w, bh, 16.0, p.sel); }
            let cy = ry + bh / 2.0;
            draw_icon(ui.c, &mut self.ld, &row_icon(r), &r.name, x + 14.0, cy - 14.0, 28.0, &p);
            let bx = x + w * 0.41;
            ui.c.text_fit(F::Bold, 15.0, x + 56.0, cy + 5.5, bx - x - 72.0, if gone { p.muted } else { p.ink }, &r.name);
            if gone { ui.c.text_right(F::Semi, 14.0, x + w - 56.0, cy + 5.5, p.muted, "закрыта"); continue; }
            let bw = x + w - 160.0 - bx;
            let k = ui.anim(id(&r.key) ^ g as u64, (r.uses(g) / peak) as f32, 0.12);
            progress(ui.c, bx, cy - 5.0, bw, 10.0, k, p.off, col);
            ui.c.text_right(F::Extra, 15.0, x + w - 56.0, cy + 5.5, p.ink, &g.show(r.uses(g)));
            // закрыть программу прямо отсюда
            if hov && icon_button(ui, x + w - 44.0, cy - 16.0, 32.0, Ic::Close, p.muted) { self.end_task(r); return; }
            if ui.rclicked(x, ry, w, bh) { self.row_menu(ui, r); }
            if ui.dbl_in(x, ry, w - 48.0, bh) { self.open(r); }
        }
    }

    fn row_menu(&mut self, ui: &mut Ui, r: &Row) {
        self.menu_row = Some(r.clone());
        self.menu_auto = false;
        let it = self.row_items(r);
        self.menu.show(ui.inp.mx, ui.inp.my, it, 1);
    }

    fn row_items(&self, r: &Row) -> Vec<MenuItem> {
        let mut it = Vec::new();
        if r.app { it.push(MenuItem::new("Переключиться", Some(Ic::External)).off(r.frozen)); }
        it.push(if r.frozen { MenuItem::new("Разморозить", Some(Ic::Play)) } else { MenuItem::new("Заморозить", Some(Ic::Pause)).off(!r.may_freeze()) });
        it.push(MenuItem::new("Снять задачу", Some(Ic::Close)).danger());
        it.push(MenuItem::new("Открыть расположение файла", Some(Ic::Folder)).off(r.path.is_empty()).sep());
        it.push(MenuItem::new("Найти в интернете", Some(Ic::Globe)));
        it.push(MenuItem::new("Проверить на VirusTotal", Some(Ic::VirusTotal)).off(!crate::sys::virustotal::fits(&[&r.path])));
        it.push(MenuItem::new("Свойства", Some(Ic::Info)).off(r.path.is_empty()));
        it
    }

    fn procs_tab(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        let p = ui.p;
        // панель
        edit(ui, 0xF17, &mut self.filter, x, y, (w - 436.0).min(280.0), 40.0, "Найти процесс", Some(Ic::Search));
        let sel_row = self.sel.as_ref().and_then(|k| self.s.rows.iter().find(|r| &r.key == k)).cloned();
        if button(ui, x + w - 150.0, y + 1.0, 150.0, 38.0, "Снять задачу", if sel_row.is_some() { Btn::Danger } else { Btn::Soft }) {
            if let Some(r) = &sel_row { self.end_task(r); }
        }
        if let Some(r) = sel_row.filter(|r| r.may_freeze()) {
            if icon_button(ui, x + w - 420.0, y + 1.0, 38.0, if r.frozen { Ic::Play } else { Ic::Pause }, p.accent) { self.freeze(&r, !r.frozen); }
        }
        if button(ui, x + w - 328.0, y + 1.0, 168.0, 38.0, "Запустить задачу", Btn::Soft) { self.modal = Modal::Run(TextEdit::default(), false); }
        if icon_button(ui, x + w - 376.0, y + 1.0, 38.0, Ic::Dots, p.muted) {
            (self.menu_row, self.menu_auto) = (None, false);
            self.menu.show(x + w - 376.0, y + 44.0, vec![MenuItem::new("Перезапустить оболочку", Some(Ic::Refresh))], 2);
        }
        let ly = y + 54.0;
        let lh = h - 54.0;
        ui.c.rrect(x, ly, w, lh, 22.0, p.surface);
        // заголовки
        // в узком окне остаются главные столбцы
        let wide = w >= 660.0;
        let shown: Vec<Col> = self.cols.iter().copied().filter(|c| wide || matches!(c, Col::Cpu | Col::Mem)).collect();
        // правый край каждого столбца
        const STEP: f32 = 106.0;
        let edge = |i: usize| x + w - 40.0 - (shown.len() - 1 - i) as f32 * STEP;
        // столбец встаёт туда, куда его притянули, остальные раздвигаются
        const DRAG: u64 = 0xC015;
        if let Some((c, moved)) = self.drag {
            if ui.inp.active != DRAG { self.drag = None; }
            else if ui.inp.released {
                self.drag = None;
                if moved { set_setting("MonitorCols", &self.cols.iter().map(|c| c.id()).collect::<Vec<_>>().join(",")); } else { self.sort = c; self.sort_rows(); }
                ui.inp.used = true;
                ui.animate();
            } else if moved || (ui.inp.mx - ui.inp.px).abs() > 6.0 {
                self.drag = Some((c, true));
                let at = (0..shown.len()).min_by(|a, b| (edge(*a) - STEP / 2.0 - ui.inp.mx).abs().total_cmp(&(edge(*b) - STEP / 2.0 - ui.inp.mx).abs())).unwrap_or(0);
                if shown[at] != c { Col::carry(&mut self.cols, c, shown[at]); ui.animate(); }
                ui.cursor(Cursor::Hand);
            }
        }
        let mut cols = vec![(Col::Name, x + 56.0)];
        for (i, &c) in shown.iter().enumerate() { cols.push((c, ui.anim(id(c.id()) ^ DRAG, edge(i) - x - w, 0.05) + x + w)); }
        for &(c, cx) in &cols {
            let n = c.name();
            let on = self.sort == c;
            let lab = format!("{n}{}", if on { " ↓" } else { "" });
            let tw = ui.c.text_width(F::Bold, 13.5, &lab);
            let bx = if c == Col::Name { cx - 8.0 } else { cx - tw - 8.0 };
            let held = self.drag == Some((c, true));
            if held || ui.hover(bx, ly + 8.0, tw + 16.0, 28.0) { ui.c.rrect(bx, ly + 8.0, tw + 16.0, 28.0, 8.0, if held { p.sel } else { p.hover }); ui.cursor(Cursor::Hand); }
            if c == Col::Name { ui.c.text(F::Bold, 13.5, cx, ly + 27.0, if on { p.accent } else { p.muted }, &lab); } else { ui.c.text_right(F::Bold, 13.5, cx, ly + 27.0, if on { p.accent } else { p.muted }, &lab); }
            if c == Col::Name { if ui.clicked(bx, ly + 8.0, tw + 16.0, 28.0) { self.sort = c; self.sort_rows(); } }
            else if ui.pressed_in(bx, ly + 8.0, tw + 16.0, 28.0) { ui.inp.active = DRAG; self.drag = Some((c, false)); }
        }
        ui.c.rect(x + 16.0, ly + 42.0, w - 32.0, 1.0, p.line);
        let q = self.filter.text.to_lowercase();
        let rows: Vec<Row> = self.s.rows.iter().filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q) || r.path.to_lowercase().contains(&q)).cloned().collect();
        let apps: Vec<&Row> = rows.iter().filter(|r| r.app && !r.frozen).collect();
        let ice: Vec<&Row> = rows.iter().filter(|r| r.frozen).collect();
        let bg: Vec<&Row> = rows.iter().filter(|r| !r.app && !r.frozen).collect();
        let mut items: Vec<(Option<&str>, Option<&Row>)> = Vec::new();
        if !ice.is_empty() { items.push((Some("Замороженные"), None)); for r in &ice { items.push((None, Some(r))); } }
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
                    ui.c.text_fit(F::Semi, 14.5, x + 56.0, cy + 26.0, edge(0) - x - 136.0, p.ink, &r.name);
                    for &(c, cx) in &cols[1..] {
                        let (t, heat) = match c {
                            Col::Cpu => (format!("{:.1}%", r.cpu).replace('.', ","), if r.cpu >= 1.0 { r.cpu / 50.0 } else { 0.0 }),
                            Col::Gpu => (Graph::Gpu.show(r.gpu as f64), if r.gpu >= 1.0 { r.gpu / 70.0 } else { 0.0 }),
                            Col::Disk => (if self.s.disk_by { fmt_speed(r.disk) } else { "—".into() }, if r.disk >= 1048576.0 { (r.disk / 50e6) as f32 } else { 0.0 }),
                            _ => (fmt_size(r.mem), 0.0),
                        };
                        if heat > 0.0 { let tw = ui.c.text_width(F::Bold, 14.0, &t); ui.c.rrect(cx - tw - 9.0, cy + 8.0, tw + 18.0, 26.0, 9.0, p.accent.a((30.0 + heat.min(1.0) * 80.0) as u8)); }
                        ui.c.text_right(F::Bold, 14.0, cx, cy + 26.0, p.ink, &t);
                    }
                    if ui.clicked(sx, cy, sw - 12.0, rh - 2.0) { self.sel = Some(r.key.clone()); }
                    if ui.dbl_in(sx, cy, sw - 12.0, rh - 2.0) && r.app { self.open(r); }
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
        if ui.key(VK_DELETE) && ui.inp.focus == 0 { if let Some(r) = self.sel.as_ref().and_then(|k| self.s.rows.iter().find(|r| &r.key == k)).cloned() { self.end_task(&r); } }
    }

    /// та же страница, что в Настройках
    fn deep_page(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let (vx, vw, vh) = (SIDE, ui.w - SIDE, ui.h - y);
        let off = scroll_begin(ui, 0xA07, &mut self.sc, vx, y, vw, vh);
        groups_begin();
        let mut cy = y + 4.0 - off;
        for l in ui.c.wrap(F::Medium, 14.0, deep::ABOUT, w - 16.0) { cy += 20.0; ui.c.text(F::Medium, 14.0, x + 8.0, cy - 5.0, ui.p.muted, &l); }
        let (end, act) = self.auto.page(ui, &mut self.ld, x, cy + 14.0, w);
        scroll_end(ui, 0xA07, &mut self.sc, vx, y, vw, vh, end + off - y);
        match act {
            // просят в каждом кадре, пока списка нет
            Some(deep::Act::Load) => if !self.auto_busy { self.auto_job(|| (autoruns::list(), String::new())) },
            Some(deep::Act::Set(e)) => self.auto_job(move || deep::flip(&e)),
            Some(deep::Act::Ask(e)) => { self.modal = Modal::Driver(e); ui.animate(); }
            Some(deep::Act::Menu) => { self.menu_auto = true; self.menu.show(ui.inp.mx, ui.inp.my, self.auto.menu(), 3); ui.animate(); }
            None => {}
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

impl Row {
    /// своё и всё из папки Windows не замораживаем: встанет вся система
    fn may_freeze(&self) -> bool {
        let p = self.path.to_lowercase();
        !p.is_empty() && !p.starts_with(&format!(r"{}\", windir().to_string_lossy().to_lowercase())) && !self.pids.contains(&std::process::id()) && !p.ends_with(r"\mimi.exe")
    }
    fn uses(&self, g: Graph) -> f64 { match g { Graph::Cpu => self.cpu as f64, Graph::Gpu => self.gpu as f64, Graph::Mem => self.mem as f64, Graph::Disk => self.disk, Graph::Net => self.net } }
}

impl Graph {
    fn color(self, p: &crate::gfx::Pal) -> Rgba { match self { Graph::Cpu => p.accent, Graph::Gpu => p.g_gpu, Graph::Mem => p.g_mem, Graph::Disk => p.g_disk, Graph::Net => p.g_net } }
    fn who(self) -> &'static str { match self { Graph::Cpu => "Кто нагружает процессор", Graph::Gpu => "Кто занимает видеокарту", Graph::Mem => "Кто занимает память", Graph::Disk => "Кто обращается к диску", Graph::Net => "Кто пользуется сетью" } }
    fn idle(self) -> &'static str { match self { Graph::Cpu => "Процессор сейчас свободен.", Graph::Gpu => "Видеокарта сейчас свободна.", Graph::Mem => "", Graph::Disk => "Диск сейчас никто не трогает.", Graph::Net => "Сетью сейчас никто не пользуется." } }
    /// меньше этого программа в список не попадает
    fn least(self) -> f64 { match self { Graph::Cpu | Graph::Gpu => 0.5, _ => 1.0 } }
    /// от чего считается полная полоска, если все почти без дела
    fn full(self) -> f64 { match self { Graph::Cpu | Graph::Gpu => 20.0, Graph::Mem => 1.0, _ => 262144.0 } }
    fn show(self, v: f64) -> String { match self { Graph::Cpu | Graph::Gpu => format!("{v:.0}%"), Graph::Mem => fmt_size(v as u64), _ => fmt_speed(v) } }
}

/// график за минуту: плотная заливка и линия, правый край — сейчас
#[allow(clippy::too_many_arguments)]
fn plot(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, s: &[f32], mx: f32, col: Rgba, bg: Rgba) {
    if s.len() < 2 { return; }
    let mut pts: Vec<(f32, f32)> = s.iter().enumerate().map(|(i, v)| (x + w - (s.len() - 1 - i) as f32 * w / 59.0, y + h - 2.0 - (v / mx).clamp(0.0, 1.0) * (h - 5.0))).collect();
    ui.c.area(&pts, y + h, bg.mix(col, 0.16));
    // круглые концы линии не должны торчать за край. Не обрезкой: ей нужна маска во всё окно, а графиков шесть
    pts[0].0 += 1.0;
    pts[s.len() - 1].0 -= 1.0;
    ui.c.polyline(&pts, 2.0, col);
}

impl View for Monitor {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        self.take_fresh();
        self.take_auto();
        // щелчок мимо поля снимает с него ввод: Delete и стрелки снова относятся к списку. Само поле под мышью вернёт его себе
        if ui.inp.pressed { ui.inp.focus = 0; }
        chrome(ui, SIDE);
        self.sidebar(ui);
        let (x, y, w, h) = (SIDE + 20.0, 68.0, ui.w - SIDE - 40.0, ui.h - 68.0 - 20.0);
        match self.page {
            Page::Res(g) => self.resource(ui, x, w, g),
            Page::Procs => { ui.c.text(F::Extra, 24.0, x + 8.0, 44.0, p.ink, "Все процессы"); self.procs_tab(ui, x, y, w, h) }
            Page::Startup => { ui.c.text(F::Extra, 24.0, x + 8.0, 44.0, p.ink, "Автозагрузка"); 
                if let Some(i) = segmented(ui, x, y, &["Главное", "Расширенный просмотр"], self.deep as usize) {
                    self.deep = i == 1;
                    self.sc.reset();
                    (self.starts, self.auto.list) = (startup::list(), None);
                    ui.animate();
                }
                if self.deep { self.deep_page(ui, x, y + 48.0, w) } else { self.startup_tab(ui, x, y + 50.0, w, h - 50.0) }
            }
        }
        if let Some(i) = menu(ui, &mut self.menu) {
            if self.menu_auto { if let Some(t) = self.auto.pick(i) { self.say(t); } }
            else if self.menu_row.is_none() { crate::settings::restart_shell(); }
            else if let Some(r) = self.menu_row.clone() {
                let label = self.menu.items.get(i).map(|m| m.label.clone()).unwrap_or_default();
                // меню могло висеть долго, и номера процессов достались другим программам: берём нынешние
                let now = self.s.rows.iter().find(|o| o.key == r.key).cloned();
                match label.as_str() {
                    "Переключиться" | "Заморозить" | "Разморозить" | "Снять задачу" => match now {
                        None => self.say("Программа уже закрылась."),
                        Some(r) => match label.as_str() { "Переключиться" => self.open(&r), "Снять задачу" => self.end_task(&r), l => self.freeze(&r, l == "Заморозить") },
                    },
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
            if matches!(self.modal, Modal::None) { ui.inp.focus = 0; }
        }
        if let Modal::Driver(e) = &self.modal {
            let e = e.clone();
            if let Some(yes) = deep::ask(ui, &e) { self.modal = Modal::None; if yes { self.auto_job(move || deep::flip(&e)); } }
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

    fn message(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg == self.theme_msg && msg != 0 { host::set_dark(theme_dark()); host::later(move || host::redraw(hwnd)); return Some(0); }
        None
    }

    fn min_size(&self) -> (f32, f32) { (900.0, 600.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Snap {
        let gb = |v: f64| (v * 1073741824.0) as u64;
        let r = |name: &str, cpu, gpu, mem, disk: f64, net: f64, app| Row { key: name.to_lowercase(), name: name.into(), pids: vec![1], cpu, gpu, mem: gb(mem), disk: disk * 1048576.0, net: net * 1048576.0, app, ..Default::default() };
        Snap {
            rows: vec![r("Minecraft", 28.0, 64.0, 4.2, 1.2, 0.1, true), r("Google Chrome (24)", 12.0, 5.0, 3.2, 0.6, 2.1, true), r("Visual Studio Code (11)", 4.0, 0.0, 1.4, 0.3, 0.0, true), r("Discord (6)", 2.0, 1.0, 0.6, 0.0, 0.2, true),
                r("Steam", 1.0, 0.0, 0.5, 8.4, 0.0, false), r("Хост-процесс для служб Windows (61)", 3.0, 0.0, 0.8, 0.4, 0.0, false), r("Диспетчер окон рабочего стола", 1.0, 1.0, 0.2, 0.0, 0.0, false)],
            nprocs: 171, nthreads: 2380, cpu: 52.0, mem: (gb(13.4), gb(15.9)), disk: (9.0, 7.4e6, 3.5e6), net: (2.3e6, 2.0e5),
            gpu: gpu::Gpu { load: Some(71.0), temp: Some(68), mhz: Some(1560), used: Some(gb(5.1)), total: Some(gb(8.0)), ..Default::default() }, disk_by: true, net_by: true, net_fail: false,
        }
    }

    /// мышь над списком: строки стоят на местах, хотя нагрузка уже другая
    #[test]
    fn list_waits_for_the_mouse() {
        let mut m = blank();
        m.s = sample();
        let names = |v: Vec<Row>| v.into_iter().map(|r| r.key).collect::<Vec<_>>();
        let before = names(m.eaters(Graph::Gpu, false));
        assert_eq!(before[0], "minecraft");
        assert!(!before.contains(&"steam".to_string()), "без нагрузки в списке не место");
        m.s.rows[1].gpu = 99.0;
        assert_eq!(names(m.eaters(Graph::Gpu, true)), before);
        // первая затихла, вторая закрылась, появилась новая: прежние строки не сдвинулись, новая последняя
        m.s.rows[0].gpu = 0.0;
        m.s.rows.remove(1);
        m.s.rows.push(Row { key: "new".into(), gpu: 80.0, pids: vec![2], ..Default::default() });
        for _ in 0..2 {
            let v = m.eaters(Graph::Gpu, true);
            assert_eq!(v.iter().map(|r| r.pids.is_empty()).collect::<Vec<_>>()[..3], [false, true, false], "закрылась только вторая");
            let mut v = names(v);
            assert_eq!(v.pop().unwrap(), "new");
            assert_eq!(v, before);
        }
        assert_eq!(names(m.eaters(Graph::Gpu, false))[0], "new");
    }

    #[test]
    fn columns_move_and_survive() {
        use Col::*;
        let mut v = Col::order("mem,cpu,что-то,mem");
        assert_eq!(v, [Mem, Cpu, Gpu, Disk]);
        Col::carry(&mut v, Mem, Gpu);
        assert_eq!(v, [Cpu, Gpu, Mem, Disk]);
        Col::carry(&mut v, Disk, Cpu);
        assert_eq!(v, [Disk, Cpu, Gpu, Mem]);
        assert_eq!(Col::order(&v.iter().map(|c| c.id()).collect::<Vec<_>>().join(",")), v);
    }

    #[test]
    fn system_is_not_frozen() {
        let r = |p: &str| Row { path: p.into(), pids: vec![1], ..Default::default() };
        let win = windir().to_string_lossy().to_string();
        assert!(r(r"C:\Games\game.exe").may_freeze());
        assert!(!r(&format!(r"{win}\explorer.exe")).may_freeze() && !r(&format!(r"{win}\System32\dwm.exe")).may_freeze());
        assert!(!r("").may_freeze() && !r(r"D:\x\Mimi.exe").may_freeze());
    }

    /// настоящий замер: сколько стоит и сходится ли
    #[test]
    #[ignore = "смотрит на настоящий компьютер"]
    fn real_probe() {
        let mut p = Probe::new();
        p.take(true);
        std::thread::sleep(Duration::from_secs(1));
        let t = std::time::Instant::now();
        let s = p.take(true);
        netuse::stop();
        println!("замер {:?}; ЦП {:.0}%, карта {:?}, диск {:?}, сеть {:?}, диск и сеть по программам: {} {}", t.elapsed(), s.cpu, s.gpu.load, s.disk, s.net, s.disk_by, s.net_by);
        for g in [Graph::Cpu, Graph::Gpu, Graph::Mem, Graph::Disk, Graph::Net] {
            let mut v: Vec<&Row> = s.rows.iter().collect();
            v.sort_by(|a, b| b.uses(g).total_cmp(&a.uses(g)));
            println!("{g:?}: {}", v.iter().take(4).map(|r| format!("{} {}", r.name, g.show(r.uses(g)))).collect::<Vec<_>>().join(", "));
        }
        assert!(s.rows.len() > 5);
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for dark in [false, true] {
            host::set_dark(dark);
            let t = if dark { "dark" } else { "light" };
            let mut m = blank();
            (m.cpu_name, m.gpu_name) = ("Intel(R) Core(TM) i7-10750H CPU @ 2.60GHz".into(), "NVIDIA GeForce RTX 2070 with Max-Q Design".into());
            for i in 0..60 {
                let (mut s, k) = (sample(), (i as f32 * 0.35).sin() * 9.0 + (i as f32 * 1.3).cos() * 5.0);
                if i < 59 { s.cpu += k; s.gpu.load = Some(71.0 + k); s.disk.0 = (9.0 + k).max(0.0); s.net.0 *= 1.0 + k as f64 / 20.0; }
                *m.fresh.lock().unwrap() = Some(s);
                m.take_fresh();
            }
            let shot = |m: &mut Monitor, n: &str, w: f32, h: f32, at: Option<(f32, f32)>| host::snapshot(m, w, h, 1.0, &format!("{dir}/mon_{n}_{t}.png"), false, at);
            for (g, n) in [(Graph::Gpu, "gpu"), (Graph::Cpu, "cpu"), (Graph::Mem, "mem"), (Graph::Disk, "disk"), (Graph::Net, "net")] {
                m.page = Page::Res(g);
                m.shown.clear();
                shot(&mut m, n, 1000.0, 740.0, (g == Graph::Gpu).then_some((600.0, 480.0)));
            }
            // мышь над списком: одна закрылась, а новая, самая прожорливая, не поместилась
            let was = m.s.clone();
            m.page = Page::Res(Graph::Cpu);
            m.shown.clear();
            shot(&mut m, "hold", 1000.0, 740.0, None);
            m.s.rows.retain(|r| r.name != "Google Chrome (24)");
            m.s.rows.push(Row { key: "new".into(), name: "Blender".into(), pids: vec![2], cpu: 61.0, ..Default::default() });
            shot(&mut m, "hold", 1000.0, 740.0, Some((600.0, 480.0)));
            m.s = was;
            m.shown.clear();
            m.page = Page::Procs;
            for r in &mut m.s.rows { r.path = format!(r"C:\Apps\{}.exe", r.name); }
            (m.s.rows[2].frozen, m.s.rows[2].cpu) = (true, 0.0);
            m.sel = Some(m.s.rows[2].key.clone());
            shot(&mut m, "procs", 1000.0, 740.0, None);
            let r = m.s.rows[0].clone();
            m.menu_row = Some(r.clone());
            m.menu.show(500.0, 330.0, m.row_items(&r), 1);
            shot(&mut m, "menu", 1000.0, 740.0, None);
            m.menu.open = false;
            shot(&mut m, "procs_small", 900.0, 600.0, None);
            m.cols = Col::order("mem,disk,cpu,gpu");
            shot(&mut m, "procs_moved", 1000.0, 740.0, None);
            m.page = Page::Startup;
            m.deep = true;
            let by = |s: &str| autoruns::Sign::By(s.into());
            m.auto.list = Some(vec![
                autoruns::sample(autoruns::Cat::Logon, "Discord", "Автозагрузка, для вас", r"C:\Users\Mimi\AppData\Local\Discord\Update.exe", by("Discord Inc."), true, None),
                autoruns::sample(autoruns::Cat::Service, "MimiOS: экран приветствия", "Служба", r"C:\Windows\MimiOS\Mimi.exe", autoruns::Sign::None, true, Some("Часть MimiOS")),
                autoruns::sample(autoruns::Cat::Driver, "NVIDIA Virtual Audio", "Драйвер", r"C:\Windows\System32\drivers\nvvad64v.sys", by("Microsoft Windows Hardware Compatibility Publisher"), true, None),
                autoruns::sample(autoruns::Cat::Task, "OneTimeUpdater", "Задание", r"C:\ProgramData\upd\upd.exe", autoruns::Sign::None, false, None),
            ].into());
            shot(&mut m, "deep", 1000.0, 740.0, None);
            shot(&mut m, "deep_small", 900.0, 600.0, None);
            m.deep = false;
            shot(&mut m, "startup", 1000.0, 740.0, None);
            m.page = Page::Res(Graph::Mem);
            shot(&mut m, "small", 900.0, 600.0, None);
            shot(&mut m, "big", 1600.0, 1000.0, None);
            m.page = Page::Res(Graph::Net);
            (m.s.net_by, m.admin) = (false, false);
            m.shown.clear();
            shot(&mut m, "rights", 1000.0, 740.0, None);
        }
    }
}
