//! Окна MimiOS: обычные (своя рамка, тень DWM) и полупрозрачные слоистые (док, Пуск, питомец).
//! Интерфейс «немедленный»: на каждое событие вызывается View::frame, который и рисует, и обрабатывает ввод.

use crate::gfx::{Canvas, Pal};
use crate::util::wide;
use std::cell::RefCell;
use std::arch::x86_64::*;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const WM_APP_REDRAW: u32 = WM_APP + 1;
pub const WM_APP_THEME: u32 = WM_APP + 2;
pub const WM_APP_USER: u32 = WM_APP + 10;
/// следующий кадр монитора: приходит, только если окно его просило
const WM_APP_TICK: u32 = WM_APP + 3;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// таймер: пора отдать память спрятанного окна
const FREE: usize = 0xF4EE;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { App, Layered }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Cursor { #[default] Arrow, Hand, IBeam, SizeWE, SizeNS, Move, Wait, Cross }

#[derive(Clone, Copy, Debug)]
pub struct Key { pub vk: u16, pub ctrl: bool, pub shift: bool, pub alt: bool }

#[derive(Default)]
pub struct Input {
    pub mx: f32,
    pub my: f32,
    pub inside: bool,
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
    pub dbl: bool,
    pub rpressed: bool,
    pub rreleased: bool,
    pub px: f32,
    pub py: f32,
    pub wheel: f32,
    pub keys: Vec<Key>,
    pub chars: Vec<char>,
    pub focus: u64,
    pub active: u64,
    pub used: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub drag_start: Option<(f32, f32)>,
}

impl Input {
    fn clear_transient(&mut self) {
        self.pressed = false;
        self.released = false;
        self.dbl = false;
        self.rpressed = false;
        self.rreleased = false;
        self.wheel = 0.0;
        self.keys.clear();
        self.chars.clear();
        self.used = false;
    }
}

#[derive(Default)]
pub struct Out {
    pub cursor: Cursor,
    pub caption: Vec<(f32, f32, f32, f32)>,
    pub nodrag: Vec<(f32, f32, f32, f32)>,
    pub overlays: Vec<(f32, f32, f32, f32)>,
    pub animate: bool,
    pub tip: Option<String>,
    /// холст новый, прошлого кадра на нём нет
    pub fresh: bool,
    /// изменились только эти места, в пикселях (для окон, которые хранят прошлый кадр)
    pub dirty: Option<Vec<RECT>>,
}

pub struct Ui<'a> {
    pub c: &'a mut Canvas,
    pub p: Pal,
    pub hwnd: HWND,
    pub inp: &'a mut Input,
    pub out: &'a mut Out,
    prev_overlays: &'a [(f32, f32, f32, f32)],
    pub layer: u8,
    pub w: f32,
    pub h: f32,
    pub now: f64,
    pub maximized: bool,
    pub active: bool,
    anims: &'a mut Anims,
    pub dt: f32,
}

/// плавные значения интерфейса по ключу; значение, которое не запросили в кадре, забывается
#[derive(Default)]
pub struct Anims { map: HashMap<u64, (f32, u32)>, frame: u32 }

impl Anims {
    fn begin(&mut self) { self.frame = self.frame.wrapping_add(1); }
    fn end(&mut self) { let f = self.frame; self.map.retain(|_, v| v.1 == f); }
}

thread_local! { static REDUCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) }; }

/// в Windows выключены анимации интерфейса
pub fn reduced_motion() -> bool {
    REDUCED.with(|r| {
        if let Some(v) = r.get() { return v; }
        let mut on: i32 = 1;
        unsafe { SystemParametersInfoW(0x1042, 0, &mut on as *mut i32 as _, 0); }
        let v = on == 0;
        r.set(Some(v));
        v
    })
}

pub trait View {
    fn frame(&mut self, ui: &mut Ui);
    /// таймер, заведённый через set_timer; true = перерисовать (и при paced тоже)
    fn timer(&mut self, _hwnd: HWND, _id: usize) -> bool { false }
    /// true — timer(1) и перерисовка на каждый кадр монитора, пока идёт движение
    fn paced(&self) -> bool { false }
    /// сколько отдыхать между кадрами движения: медленному незачем 240 кадров в секунду
    fn rest(&self) -> Duration { Duration::ZERO }
    /// окно само помнит прошлый кадр: холст перед новым не чистить
    fn keeps(&self) -> bool { false }
    /// шаг появления или растворения, 0…1
    fn entering(&mut self, _k: f32) {}
    /// окно растворилось
    fn left(&mut self) {}
    /// свои сообщения окна; Some = обработано
    fn message(&mut self, _hwnd: HWND, _msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> { None }
    fn activated(&mut self, _hwnd: HWND, _active: bool) {}
    /// false = не закрывать (например, спросить сначала)
    fn closing(&mut self, _hwnd: HWND) -> bool { true }
    /// Alt+F4 в окне-слое оболочки: такие окна создаются один раз, их прячут, а не уничтожают
    fn dismiss(&mut self, hwnd: HWND) { later(move || hide(hwnd)); }
    fn destroyed(&mut self) {}
    /// перетаскивание файлов (Mimi Files): x, y в dp
    fn min_size(&self) -> (f32, f32) { (420.0, 300.0) }
}

/// Появление окна-слоя: содержимое нарисовано один раз, сдвиг и прозрачность меняет Windows.
/// Поэтому выезд идёт в частоте монитора, сколько бы ни стоил сам кадр.
#[derive(Clone, Copy)]
struct Enter { t0: Option<f64>, dur: f32, dy: f32, shift: i32, out: bool }

impl Enter {
    /// (сдвиг в точках экрана, непрозрачность, закончилось)
    fn at(&self, t: f64, s: f32) -> (i32, u8, bool) {
        let t = self.t0.map(|t0| ((t - t0) as f32 / self.dur).clamp(0.0, 1.0)).unwrap_or(0.0);
        let k = if self.out { 1.0 - ease_out(t) } else { ease_out(t) };
        (((1.0 - k) * self.dy * s).round() as i32, (k * 255.0).round().max(1.0) as u8, t >= 1.0)
    }
}

/// показать окно-слой с выездом на dy (в dp) за dur секунд
pub fn show_enter(hwnd: HWND, dur: f32, dy: f32) {
    if reduced_motion() || visible(hwnd) { show(hwnd, true); return; }
    if let Some(st) = state(hwnd) { if let Ok(mut g) = st.try_borrow_mut() { g.enter = Some(Enter { t0: None, dur, dy, shift: 0, out: false }); } }
    show(hwnd, true);
    // отсчёт — с готового кадра: чтение списков и значков анимацию не съедает
    if let Some(st) = state(hwnd) { if let Ok(mut g) = st.try_borrow_mut() { if let Some(e) = &mut g.enter { e.t0 = Some(now()); } } }
    want_tick(hwnd, Instant::now());
}

/// растворить окно-слой за dur секунд; в конце вызывается View::left
pub fn fade_out(hwnd: HWND, dur: f32) {
    let dur = if reduced_motion() { 0.001 } else { dur };
    if let Some(st) = state(hwnd) { if let Ok(mut g) = st.try_borrow_mut() { g.enter = Some(Enter { t0: Some(now()), dur, dy: 0.0, shift: 0, out: true }); } }
    want_tick(hwnd, Instant::now());
}

/// переставить окно-слой, даже если оно ещё выезжает
pub fn place_entering(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    let mut dy = 0;
    if let Some(st) = state(hwnd) { if let Ok(g) = st.try_borrow() { if let (Some(e), true) = (&g.enter, visible(hwnd)) { dy = e.shift; } } }
    unsafe { SetWindowPos(hwnd, HWND_TOPMOST, x, y + dy, w, h, SWP_NOACTIVATE); }
}

/// один шаг появления; true — кадр рисовать не нужно
fn enter_step(hwnd: HWND, g: &mut WinState) -> bool {
    let Some(e) = g.enter else { return false };
    if g.canvas.is_none() || g.dib.is_none() || !visible(hwnd) { return false; }
    let (shift, alpha, done) = e.at(now(), g.scale);
    let rc = window_rect(hwnd);
    let pos = POINT { x: rc.left, y: rc.top - e.shift + shift };
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
    unsafe { UpdateLayeredWindow(hwnd, std::ptr::null_mut(), &pos, std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), 0, &blend, ULW_ALPHA); }
    g.solid = false;
    let t = e.t0.map(|t0| ((now() - t0) as f32 / e.dur).clamp(0.0, 1.0)).unwrap_or(0.0);
    g.view.entering(ease_out(t));
    if done {
        g.enter = None;
        if e.out { g.view.left(); }
        return e.out;
    }
    g.enter = Some(Enter { shift, ..e });
    g.pending = true;
    want_tick(hwnd, Instant::now());
    true
}

struct WinState {
    view: Box<dyn View>,
    kind: Kind,
    canvas: Option<Canvas>,
    inp: Input,
    out: Out,
    scale: f32,
    buf: Vec<u8>,
    dib: Option<(HDC, HBITMAP, *mut u8, i32, i32)>,
    active: bool,
    tracking: bool,
    anims: Anims,
    last_frame: f64,
    pending: bool,
    /// на экране ровно то, что в buf или dib: можно обновлять только изменившееся
    solid: bool,
    /// углы кадра до скругления
    corners: Vec<u8>,
    /// появление окна-слоя, пока оно идёт
    enter: Option<Enter>,
    /// первая половина суррогатной пары из WM_CHAR
    high: u32,
}

thread_local! {
    static WINS: RefCell<HashMap<isize, Rc<RefCell<WinState>>>> = RefCell::new(HashMap::new());
    static LATER: RefCell<VecDeque<Box<dyn FnOnce()>>> = RefCell::new(VecDeque::new());
    static DEPTH: RefCell<u32> = const { RefCell::new(0) };
    static PAL: RefCell<Pal> = RefCell::new(crate::gfx::palette(true, crate::look::BRAND));
    static START: std::time::Instant = std::time::Instant::now();
}

pub fn now() -> f64 { START.with(|s| s.elapsed().as_secs_f64()) }

pub fn pal() -> Pal { PAL.with(|p| *p.borrow()) }

pub fn set_dark(dark: bool) {
    PAL.with(|p| *p.borrow_mut() = crate::look::palette(dark));
}

/// выполнить действие после выхода из обработчиков (когда ни одно окно не занято)
pub fn later(f: impl FnOnce() + 'static) {
    LATER.with(|l| l.borrow_mut().push_back(Box::new(f)));
}

fn drain_later() {
    loop {
        let f = LATER.with(|l| l.borrow_mut().pop_front());
        match f { Some(f) => f(), None => break }
    }
}

pub fn redraw(hwnd: HWND) {
    unsafe { PostMessageW(hwnd, WM_APP_REDRAW, 0, 0); }
}

pub fn redraw_all() {
    let hs: Vec<isize> = WINS.with(|w| w.borrow().keys().copied().collect());
    // спрятанное окно нарисует себя заново при показе, а до тех пор кадр только занял бы память
    for h in hs { if visible(h as HWND) { redraw(h as HWND); } }
}

pub fn set_timer(hwnd: HWND, id: usize, ms: u32) { unsafe { SetTimer(hwnd, id, ms, None); } }
pub fn kill_timer(hwnd: HWND, id: usize) { unsafe { KillTimer(hwnd, id); } }

// ------------------------------------------------------------------ кадры

/// окна, которые ждут кадр, и время, раньше которого он им не нужен
static WANT: Mutex<Vec<(isize, Instant)>> = Mutex::new(Vec::new());
/// событие «в WANT прибавилось»
static WAKE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// прислать окну один WM_APP_TICK в ближайший кадр монитора после at.
/// Таймеры Windows для этого не годятся: они не чаще 60 раз в секунду и ждут, пока не кончится ввод.
fn want_tick(hwnd: HWND, at: Instant) {
    use std::sync::atomic::Ordering::Relaxed;
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        WAKE.store(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) } as isize, Relaxed);
        std::thread::spawn(pacer);
    });
    {
        let mut w = WANT.lock().unwrap_or_else(|e| e.into_inner());
        match w.iter_mut().find(|x| x.0 == hwnd as isize) { Some(x) => x.1 = x.1.min(at), None => w.push((hwnd as isize, at)) }
    }
    unsafe { SetEvent(WAKE.load(Relaxed) as HANDLE); }
}

fn pacer() {
    use windows_sys::Win32::System::Threading::*;
    let mut short = 0;
    let wake = WAKE.load(std::sync::atomic::Ordering::Relaxed) as HANDLE;
    // точный таймер (Windows 10 1803 и новее): обычный округляет до 15,6 мс
    let timer = unsafe { CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), 2, 0x1F0003) };
    loop {
        let first = WANT.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|x| x.1).min();
        let Some(first) = first else { unsafe { WaitForSingleObject(wake, INFINITE); } continue };
        // до срока ещё не один кадр: спать, а не просыпаться на каждый
        let left = first.saturating_duration_since(Instant::now()).saturating_sub(Duration::from_micros(1500));
        if left > Duration::from_millis(1) && !timer.is_null() {
            let due = -(left.as_nanos() as i64 / 100);
            let woken = unsafe { SetWaitableTimer(timer, &due, 0, None, std::ptr::null(), 0) != 0 && WaitForMultipleObjects(2, [wake, timer].as_ptr(), 0, INFINITE) == WAIT_OBJECT_0 };
            if woken { continue; }
        }
        let t = Instant::now();
        let ok = unsafe { DwmFlush() } == 0;
        // экран погашен или DWM занят: ждать кадра не на чем
        short = if t.elapsed() < Duration::from_micros(300) { short + 1 } else { 0 };
        if !ok || short > 2 { std::thread::sleep(Duration::from_millis(8)); }
        let now = Instant::now();
        WANT.lock().unwrap_or_else(|e| e.into_inner()).retain(|&(h, at)| {
            if at > now { return true; }
            unsafe { PostMessageW(h as HWND, WM_APP_TICK, 0, 0); }
            false
        });
    }
}

pub fn window_count() -> usize { WINS.with(|w| w.borrow().len()) }

/// доступ к виду окна другого окна (через later, чтобы не было повторного заимствования)
pub fn with_view<R>(hwnd: HWND, f: impl FnOnce(&mut dyn View) -> R) -> Option<R> {
    let st = WINS.with(|w| w.borrow().get(&(hwnd as isize)).cloned())?;
    let mut g = st.try_borrow_mut().ok()?;
    Some(f(g.view.as_mut()))
}

thread_local! { static ZOOM: RefCell<HashMap<isize, f32>> = RefCell::new(HashMap::new()); }

/// свой масштаб окна поверх системного (размер дока)
pub fn set_zoom(hwnd: HWND, k: f32) {
    ZOOM.with(|z| z.borrow_mut().insert(hwnd as isize, k));
    if let Some(st) = state(hwnd) { if let Ok(mut g) = st.try_borrow_mut() { g.scale = dpi_scale(hwnd); } }
}

pub fn dpi_scale(hwnd: HWND) -> f32 {
    let d = unsafe { GetDpiForWindow(hwnd) };
    let z = ZOOM.with(|z| z.borrow().get(&(hwnd as isize)).copied().unwrap_or(1.0));
    (if d == 0 { 1.0 } else { d as f32 / 96.0 }) * z * hi_res(d)
}

/// масштаб, который окно получит на экране с этой точкой: размер нужен раньше, чем окно туда попадёт
pub fn scale_at(hwnd: HWND, x: i32, y: i32) -> f32 {
    let (mut d, mut dy) = (96u32, 96u32);
    unsafe { GetDpiForMonitor(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut d, &mut dy); }
    let z = ZOOM.with(|z| z.borrow().get(&(hwnd as isize)).copied().unwrap_or(1.0));
    d as f32 / 96.0 * z * hi_res(d)
}

/// На экране 2K и выше при масштабе Windows 100 % подписи выходят высотой в 8–9 точек и плохо читаются:
/// оболочка рисует себя на четверть крупнее. Масштаб Windows и другие программы не меняются.
pub fn hi_res(dpi: u32) -> f32 {
    if dpi <= 96 && unsafe { GetSystemMetrics(SM_CYSCREEN) } >= 1400 { 1.25 } else { 1.0 }
}

pub fn init_process() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    set_dark(crate::util::theme_dark());
}

pub struct Spec<'a> {
    pub class: &'a str,
    pub title: &'a str,
    pub kind: Kind,
    /// физические пиксели
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub topmost: bool,
    pub noactivate: bool,
    pub tool: bool,
    pub show: bool,
    pub icon: bool,
}

impl<'a> Spec<'a> {
    pub fn app(class: &'a str, title: &'a str, w_dp: f32, h_dp: f32) -> Self {
        // по центру основного монитора с учётом масштаба
        let d = unsafe { GetDpiForSystem() };
        let dpi = d as f32 / 96.0 * hi_res(d);
        let (sw, sh) = crate::util::work_area();
        let w = ((w_dp * dpi) as i32).min(sw.2 - sw.0 - 40);
        let h = ((h_dp * dpi) as i32).min(sw.3 - sw.1 - 40);
        let _ = sh;
        Spec { class, title, kind: Kind::App, x: sw.0 + (sw.2 - sw.0 - w) / 2, y: sw.1 + (sw.3 - sw.1 - h) / 2, w, h,
               topmost: false, noactivate: false, tool: false, show: true, icon: true }
    }
    pub fn layered(class: &'a str) -> Self {
        Spec { class, title: class, kind: Kind::Layered, x: 0, y: 0, w: 10, h: 10, topmost: true, noactivate: true,
               tool: true, show: false, icon: false }
    }
}

pub fn create(spec: Spec, view: Box<dyn View>) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide(spec.class);
        let icon = if spec.icon { LoadIconW(hinst, 1 as _) } else { std::ptr::null_mut() };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: icon,
        };
        RegisterClassExW(&wc);
        let (style, mut ex) = match spec.kind {
            Kind::App => (WS_OVERLAPPEDWINDOW, 0),
            Kind::Layered => (WS_POPUP, WS_EX_LAYERED),
        };
        if spec.topmost { ex |= WS_EX_TOPMOST; }
        if spec.noactivate { ex |= WS_EX_NOACTIVATE; }
        if spec.tool { ex |= WS_EX_TOOLWINDOW; }
        let title = wide(spec.title);
        let st = Rc::new(RefCell::new(WinState {
            view,
            kind: spec.kind,
            canvas: None,
            inp: Input::default(),
            out: Out::default(),
            scale: 1.0,
            buf: Vec::new(),
            dib: None,
            active: false,
            tracking: false,
            anims: Anims::default(),
            last_frame: 0.0,
            pending: false,
            solid: false,
            corners: Vec::new(),
            enter: None,
            high: 0,
        }));
        PENDING.with(|p| *p.borrow_mut() = Some(st.clone()));
        let hwnd = CreateWindowExW(ex, cls.as_ptr(), title.as_ptr(), style, spec.x, spec.y, spec.w, spec.h,
                                   std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
        PENDING.with(|p| *p.borrow_mut() = None);
        if hwnd.is_null() { return hwnd; }
        st.borrow_mut().scale = dpi_scale(hwnd);
        if crate::util::is_admin() {
            // Проводник и обычные программы шлют нам сообщения, а Windows не пускает их к окну с высшими правами
            for m in [WM_COPYDATA, WM_SETTINGCHANGE, WM_DROPFILES, 0x0049, crate::shell::APPBAR_MSG, crate::util::theme_msg(), crate::util::settings_msg(),
                      RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()), RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())] {
                ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, std::ptr::null_mut());
            }
        }
        if spec.kind == Kind::App {
            // тень рисует DWM; рамку внутрь не расширяем, иначе в скруглённых углах видна её полоска
            let on: i32 = 2;
            DwmSetWindowAttribute(hwnd, 2, &on as *const i32 as _, 4);
            // пустая область размытия включает прозрачность по точкам: ею скруглены углы
            let rgn = CreateRectRgn(0, 0, -1, -1);
            let bb = DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION, fEnable: 1, hRgnBlur: rgn, fTransitionOnMaximized: 0 };
            DwmEnableBlurBehindWindow(hwnd, &bb);
            DeleteObject(rgn);
            let dark: i32 = if pal().dark { 1 } else { 0 };
            DwmSetWindowAttribute(hwnd, 20, &dark as *const i32 as _, 4);
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        }
        if spec.show {
            ShowWindow(hwnd, if spec.noactivate { SW_SHOWNOACTIVATE } else { SW_SHOW });
            if !spec.noactivate && spec.kind == Kind::App { force_foreground(hwnd); }
            render(hwnd);
        }
        hwnd
    }
}

thread_local! {
    static PENDING: RefCell<Option<Rc<RefCell<WinState>>>> = const { RefCell::new(None) };
}

/// главный цикл сообщений
pub fn run() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            drain_later();
        }
    }
}

pub fn quit_if_empty() {
    if window_count() == 0 { unsafe { PostQuitMessage(0) } }
}

fn state(hwnd: HWND) -> Option<Rc<RefCell<WinState>>> {
    WINS.with(|w| w.borrow().get(&(hwnd as isize)).cloned())
}

/// перерисовать окно сейчас (кадр + вывод на экран)
pub fn render(hwnd: HWND) {
    let Some(st) = state(hwnd) else { return };
    let Ok(mut g) = st.try_borrow_mut() else { return };
    frame_and_present(hwnd, &mut g);
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        (rc.right - rc.left, rc.bottom - rc.top)
    }
}

fn window_rect(hwnd: HWND) -> RECT {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut rc);
        rc
    }
}

fn frame_and_present(hwnd: HWND, g: &mut WinState) {
    let began = Instant::now();
    // окно уже растворяется: последний кадр менять незачем
    if g.enter.is_some_and(|e| e.out) { return; }
    g.pending = false;
    let (w, h) = if g.kind == Kind::Layered {
        let rc = window_rect(hwnd);
        (rc.right - rc.left, rc.bottom - rc.top)
    } else {
        client_size(hwnd)
    };
    if w <= 0 || h <= 0 { return; }
    let s = g.scale;
    let need_new = g.canvas.as_ref().map(|c| c.pw() != w as u32 || c.ph() != h as u32 || c.s != s).unwrap_or(true);
    if need_new { g.solid = false; g.canvas = Some(Canvas::new(w as u32, h as u32, s)); }
    // кадр спрятанному окну (overview готовит фон заранее): без таймера память осталась бы занятой до следующего показа
    if need_new && g.kind == Kind::Layered && !visible(hwnd) { set_timer(hwnd, FREE, 20_000); }
    let p = pal();
    let maximized = unsafe { IsZoomed(hwnd) } != 0;
    let t = now();
    let dt = if g.last_frame == 0.0 { 0.016 } else { ((t - g.last_frame) as f32).clamp(0.0, 0.1) };
    g.last_frame = t;
    let WinState { view, canvas, inp, out, active, kind, anims, .. } = g;
    let c = canvas.as_mut().unwrap();
    out.fresh = need_new;
    out.dirty = None;
    if !need_new && view.keeps() {} else if *kind == Kind::Layered { c.clear(crate::gfx::Rgba(0, 0, 0, 0)); } else { c.clear(p.bg); }
    let prev = std::mem::take(&mut out.overlays);
    out.caption.clear();
    out.nodrag.clear();
    out.animate = false;
    out.tip = None;
    out.cursor = Cursor::Arrow;
    {
        let cw = c.w();
        let ch = c.h();
        anims.begin();
        let mut ui = Ui { c, p, hwnd, inp, out, prev_overlays: &prev, layer: 0, w: cw, h: ch, now: t, maximized, active: *active, anims, dt };
        view.frame(&mut ui);
        anims.end();
    }
    g.inp.clear_transient();
    present(hwnd, g);
    if g.out.animate || (g.view.paced() && visible(hwnd)) {
        g.pending = true;
        // тяжёлому кадру — передышка, чтобы ввод не ждал; невидимому окну частые кадры ни к чему
        let rest = if visible(hwnd) { began.elapsed().mul_f32(0.3) } else { Duration::from_millis(30) };
        let mut at = Instant::now() + rest;
        if !g.out.animate { at = at.max(began + g.view.rest()); }
        want_tick(hwnd, at);
    }
    apply_cursor(g.out.cursor, g.inp.inside);
}

/// ждёт ли окно ещё одно такое сообщение (его wParam)
fn queued(hwnd: HWND, msg: u32) -> Option<usize> {
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        (PeekMessageW(&mut m, hwnd, msg, msg, PM_NOREMOVE) != 0).then_some(m.wParam)
    }
}

/// перерисовать в ближайший кадр: сколько бы движений мыши ни пришло, рисуем один раз
fn schedule(hwnd: HWND, g: &mut WinState) {
    if !g.pending { g.pending = true; want_tick(hwnd, Instant::now()); }
}

fn apply_cursor(c: Cursor, inside: bool) {
    if !inside { return; }
    unsafe {
        let id = match c {
            Cursor::Arrow => IDC_ARROW,
            Cursor::Hand => IDC_HAND,
            Cursor::IBeam => IDC_IBEAM,
            Cursor::SizeWE => IDC_SIZEWE,
            Cursor::SizeNS => IDC_SIZENS,
            Cursor::Move => IDC_SIZEALL,
            Cursor::Wait => IDC_WAIT,
            Cursor::Cross => IDC_CROSS,
        };
        SetCursor(LoadCursorW(std::ptr::null_mut(), id));
    }
}

fn present(hwnd: HWND, g: &mut WinState) {
    let Some(c) = g.canvas.as_ref() else { return };
    let (w, h) = (c.pw() as i32, c.ph() as i32);
    let d = c.pm.data();
    unsafe {
        match g.kind {
            Kind::App => {
                if g.buf.len() != d.len() { g.buf.resize(d.len(), 0); g.solid = false; }
                // сравнивать с прошлым кадром можно только до скругления: вернуть углы на место
                let r = if IsZoomed(hwnd) == 0 { WIN_R * g.scale } else { 0.0 };
                let n = (WIN_R * g.scale).ceil() as usize;
                if !g.solid { g.corners.clear(); }
                if !g.corners.is_empty() { corners(&mut g.buf, w as usize, h as usize, n, &mut g.corners, true); }
                let had = !g.corners.is_empty();
                let ch = to_bgra(&mut g.buf, d, w as usize, 0xFF00_0000);
                g.corners.clear();
                if r > 0.0 { corners(&mut g.buf, w as usize, h as usize, n, &mut g.corners, false); round_corners(&mut g.buf, w as usize, h as usize, r); }
                // развернули или вернули размер: углы другие
                let whole = !g.solid || had != !g.corners.is_empty();
                g.solid = true;
                let Some(rc) = (if whole { Some(RECT { left: 0, top: 0, right: w, bottom: h }) } else { ch }) else { return };
                let hdc = GetDC(hwnd);
                blit(hdc, &g.buf, w, &rc);
                ReleaseDC(hwnd, hdc);
            }
            Kind::Layered => {
                let screen = GetDC(std::ptr::null_mut());
                let ok = matches!(g.dib, Some((_, _, _, dw, dh)) if dw == w && dh == h);
                if !ok {
                    if let Some((dc, bmp, _, _, _)) = g.dib.take() {
                        DeleteObject(bmp);
                        DeleteDC(dc);
                    }
                    let dc = CreateCompatibleDC(screen);
                    let mut bi: BITMAPINFO = std::mem::zeroed();
                    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                    bi.bmiHeader.biWidth = w;
                    bi.bmiHeader.biHeight = -h;
                    bi.bmiHeader.biPlanes = 1;
                    bi.bmiHeader.biBitCount = 32;
                    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
                    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                    // не хватило памяти: пропускаем кадр, иначе запись по нулевому адресу уронит оболочку
                    if bits.is_null() { DeleteDC(dc); ReleaseDC(std::ptr::null_mut(), screen); return; }
                    SelectObject(dc, bmp);
                    g.dib = Some((dc, bmp, bits as *mut u8, w, h));
                }
                let (dc, _, bits, _, _) = g.dib.unwrap();
                if let (Some(rs), true, None) = (g.out.dirty.take(), ok, &g.enter) {
                    present_parts(hwnd, dc, std::slice::from_raw_parts_mut(bits, d.len()), d, (w, h), &rs);
                    ReleaseDC(std::ptr::null_mut(), screen);
                    return;
                }
                let ch = to_bgra(std::slice::from_raw_parts_mut(bits, d.len()), d, w as usize, 0);
                // на экране уже прошлый кадр целиком: отправить только изменившееся, а если всё так же — ничего
                if ok && g.solid && g.enter.is_none() {
                    if let Some(rc) = ch { push_part(hwnd, dc, (w, h), &rc); }
                    ReleaseDC(std::ptr::null_mut(), screen);
                    return;
                }
                g.solid = g.enter.is_none();
                let rc = window_rect(hwnd);
                let (shift, alpha) = match &mut g.enter {
                    Some(e) => { let (sh, a, _) = e.at(now(), g.scale); let d = sh - e.shift; e.shift = sh; (d, a) }
                    None => (0, 255),
                };
                let pos = POINT { x: rc.left, y: rc.top + shift };
                let size = SIZE { cx: w, cy: h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
                UpdateLayeredWindow(hwnd, screen, &pos, &size, dc, &src, 0, &blend, ULW_ALPHA);
                ReleaseDC(std::ptr::null_mut(), screen);
            }
        }
    }
}

/// обновить только изменившиеся места окна-слоя: на большом экране полный кадр стоит десятки миллисекунд
unsafe fn present_parts(hwnd: HWND, dc: HDC, dst: &mut [u8], d: &[u8], (w, h): (i32, i32), rs: &[RECT]) {
    for (n, r) in rs.iter().enumerate() {
        // место внутри другого уже уйдёт вместе с ним
        let within = |o: &RECT| o.left <= r.left && o.top <= r.top && o.right >= r.right && o.bottom >= r.bottom;
        if rs.iter().enumerate().any(|(k, o)| k != n && within(o) && (k < n || !(o.left == r.left && o.top == r.top && o.right == r.right && o.bottom == r.bottom))) { continue; }
        let r = RECT { left: r.left.clamp(0, w), top: r.top.clamp(0, h), right: r.right.clamp(0, w), bottom: r.bottom.clamp(0, h) };
        if r.right <= r.left || r.bottom <= r.top { continue; }
        for y in r.top..r.bottom {
            let (a, b) = (((y * w + r.left) * 4) as usize, ((y * w + r.right) * 4) as usize);
            for (o, i) in dst[a..b].chunks_exact_mut(4).zip(d[a..b].chunks_exact(4)) {
                o[0] = i[2];
                o[1] = i[1];
                o[2] = i[0];
                o[3] = i[3];
            }
        }
        push_part(hwnd, dc, (w, h), &r);
    }
}

/// отправить на экран кусок готового кадра окна-слоя
unsafe fn push_part(hwnd: HWND, dc: HDC, (w, h): (i32, i32), r: &RECT) {
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let (src, size) = (POINT { x: 0, y: 0 }, SIZE { cx: w, cy: h });
    let mut u: UPDATELAYEREDWINDOWINFO = std::mem::zeroed();
    u.cbSize = std::mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32;
    u.psize = &size;
    u.hdcSrc = dc;
    u.pptSrc = &src;
    u.pblend = &blend;
    u.dwFlags = ULW_ALPHA;
    u.prcDirty = r;
    UpdateLayeredWindowIndirect(hwnd, &u);
}

/// Перевести холст (RGBA) в цвета Windows (BGRA) и заодно узнать, где кадр отличается от прошлого.
/// Отправлять на экран одинаковое — самая дорогая часть кадра: его копируют Windows, DWM и видеокарта.
fn to_bgra(dst: &mut [u8], src: &[u8], w: usize, alpha: u32) -> Option<RECT> {
    const N: usize = 16;
    let row = w * 4;
    let mut r: Option<(usize, usize, usize, usize)> = None;
    for (y, (o, i)) in dst.chunks_exact_mut(row).zip(src.chunks_exact(row)).enumerate() {
        for (x, (o, i)) in o.chunks_mut(N * 4).zip(i.chunks(N * 4)).enumerate() {
            let mut same = true;
            if o.len() == N * 4 {
                // по четыре точки сразу: окно во весь экран — это 15 МБ на кадр
                unsafe {
                    let (ag, b, al) = (_mm_set1_epi32(0xFF00_FF00u32 as i32), _mm_set1_epi32(0xFF), _mm_set1_epi32(alpha as i32));
                    let mut d = _mm_setzero_si128();
                    for k in 0..4 {
                        let (p, q) = (o.as_mut_ptr().add(k * 16) as *mut __m128i, i.as_ptr().add(k * 16) as *const __m128i);
                        let v = _mm_loadu_si128(q);
                        let rb = _mm_or_si128(_mm_and_si128(_mm_srli_epi32(v, 16), b), _mm_slli_epi32(_mm_and_si128(v, b), 16));
                        let v = _mm_or_si128(_mm_or_si128(_mm_and_si128(v, ag), rb), al);
                        d = _mm_or_si128(d, _mm_xor_si128(v, _mm_loadu_si128(p)));
                        _mm_storeu_si128(p, v);
                    }
                    same = _mm_movemask_epi8(_mm_cmpeq_epi8(d, _mm_setzero_si128())) == 0xFFFF;
                }
            } else {
                for (o, i) in o.chunks_exact_mut(4).zip(i.chunks_exact(4)) {
                    let v = [i[2], i[1], i[0], i[3] | (alpha >> 24) as u8];
                    if o != v { same = false; o.copy_from_slice(&v); }
                }
            }
            if !same {
                let b = r.get_or_insert((x, y, x, y));
                *b = (b.0.min(x), b.1, b.2.max(x), y);
            }
        }
    }
    r.map(|(a, b, c, d)| RECT { left: (a * N) as i32, top: b as i32, right: ((c + 1) * N).min(w) as i32, bottom: d as i32 + 1 })
}

/// запомнить углы кадра (n на n точек) или вернуть их на место
fn corners(buf: &mut [u8], w: usize, h: usize, n: usize, keep: &mut Vec<u8>, back: bool) {
    if w < n * 2 || h < n * 2 { return; }
    let mut at = 0;
    for y in (0..n).chain(h - n..h) { for x in [0, w - n] {
        let p = &mut buf[(y * w + x) * 4..][..n * 4];
        if back { if let Some(k) = keep.get(at..at + n * 4) { p.copy_from_slice(k); } at += n * 4; } else { keep.extend_from_slice(p); }
    } }
}

/// радиус углов окон приложений
pub const WIN_R: f32 = 16.0;

/// сделать углы кадра прозрачными со сглаженной кромкой (цвета уже умножаются на прозрачность)
fn round_corners(buf: &mut [u8], w: usize, h: usize, r: f32) {
    let n = r.ceil() as usize;
    if w < n * 2 || h < n * 2 { return; }
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (r - x as f32 - 0.5, r - y as f32 - 0.5);
            let k = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            if k >= 1.0 { break; }
            for (px, py) in [(x, y), (w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] {
                for v in &mut buf[(py * w + px) * 4..][..4] { *v = (*v as f32 * k) as u8; }
            }
        }
    }
}

/// вывести кусок r кадра шириной w
unsafe fn blit(hdc: HDC, buf: &[u8], w: i32, r: &RECT) {
    let h = r.bottom - r.top;
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    SetDIBitsToDevice(hdc, r.left, r.top, (r.right - r.left) as u32, h as u32, r.left, 0, 0, h as u32, buf[(r.top * w * 4) as usize..].as_ptr() as _, &bi, DIB_RGB_COLORS);
}

/// переместить/изменить слоистое окно (физические пиксели) и перерисовать
pub fn place(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

pub fn show(hwnd: HWND, activate: bool) {
    // окно-слой помнит кадр с прошлого раза: без нового кадра оно сначала мелькнуло бы готовым, а потом появилось ещё раз
    let fresh = !visible(hwnd);
    if fresh { render(hwnd); }
    unsafe {
        ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
    }
    if activate { force_foreground(hwnd); }
    if !fresh { render(hwnd); }
    else if with_view(hwnd, |v| v.paced()) == Some(true) { want_tick(hwnd, Instant::now()); }
}

/// вывести своё окно на передний план, даже если система бережёт фокус чужого
pub fn force_foreground(h: HWND) {
    unsafe {
        if SetForegroundWindow(h) != 0 && GetForegroundWindow() == h { return; }
        let fg = GetForegroundWindow();
        let ft = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let me = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        // общий ввод с программой, которая не отвечает, остановил бы и нас
        let mut r = 0usize;
        if ft != 0 && ft != me && SendMessageTimeoutW(fg, WM_NULL, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, 50, &mut r) != 0 {
            windows_sys::Win32::System::Threading::AttachThreadInput(me, ft, 1);
            SetForegroundWindow(h);
            BringWindowToTop(h);
            SetFocus(h);
            windows_sys::Win32::System::Threading::AttachThreadInput(me, ft, 0);
        }
        if GetForegroundWindow() != h {
            let mut inp: [INPUT; 2] = std::mem::zeroed();
            inp[0].r#type = INPUT_KEYBOARD;
            inp[0].Anonymous.ki.wVk = VK_MENU;
            inp[1].r#type = INPUT_KEYBOARD;
            inp[1].Anonymous.ki.wVk = VK_MENU;
            inp[1].Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(2, inp.as_ptr(), std::mem::size_of::<INPUT>() as i32);
            SetForegroundWindow(h);
        }
    }
}

pub fn hide(hwnd: HWND) { unsafe { ShowWindow(hwnd, SW_HIDE); } }

pub fn visible(hwnd: HWND) -> bool { unsafe { IsWindowVisible(hwnd) != 0 } }

fn lp_xy(lp: LPARAM) -> (i32, i32) {
    ((lp & 0xFFFF) as u16 as i16 as i32, ((lp >> 16) & 0xFFFF) as u16 as i16 as i32)
}

fn mods(inp: &mut Input) {
    unsafe {
        inp.ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        inp.shift = GetKeyState(VK_SHIFT as i32) < 0;
        inp.alt = GetKeyState(VK_MENU as i32) < 0;
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        if let Some(st) = PENDING.with(|p| p.borrow_mut().take()) {
            WINS.with(|w| w.borrow_mut().insert(hwnd as isize, st));
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let Some(st) = state(hwnd) else { return DefWindowProcW(hwnd, msg, wp, lp) };
    DEPTH.with(|d| *d.borrow_mut() += 1);
    let r = handle(hwnd, &st, msg, wp, lp);
    let depth = DEPTH.with(|d| { let mut d = d.borrow_mut(); *d -= 1; *d });
    if depth == 0 { drain_later(); }
    r
}

unsafe fn handle(hwnd: HWND, st: &Rc<RefCell<WinState>>, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Ok(mut g) = st.try_borrow_mut() else {
        // окно занято (открыто меню Windows): кадр не теряем
        if msg == WM_APP_TICK { want_tick(hwnd, Instant::now() + Duration::from_millis(16)); return 0; }
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    if msg == WM_DISPLAYCHANGE || msg == WM_DWMCOMPOSITIONCHANGED { g.solid = false; g.scale = dpi_scale(hwnd); if visible(hwnd) { redraw(hwnd); } }
    // Win+Tab, снимок экрана и рамка раскладок — картинки во весь экран: спрятанными держать их в памяти незачем
    if msg == WM_SHOWWINDOW && g.kind == Kind::Layered { if wp == 0 { SetTimer(hwnd, FREE, 20_000, None); } else { KillTimer(hwnd, FREE); } }
    if msg == WM_TIMER && wp == FREE {
        KillTimer(hwnd, FREE);
        if !visible(hwnd) {
            (g.canvas, g.solid) = (None, false);
            if let Some((dc, bmp, _, _, _)) = g.dib.take() { DeleteDC(dc); DeleteObject(bmp); }
        }
        return 0;
    }
    if let Some(r) = g.view.message(hwnd, msg, wp, lp) { return r; }
    let kind = g.kind;
    match msg {
        WM_NCCALCSIZE if kind == Kind::App && wp != 0 => {
            let p = &mut *(lp as *mut NCCALCSIZE_PARAMS);
            if IsZoomed(hwnd) != 0 {
                let dpi = GetDpiForWindow(hwnd);
                let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                p.rgrc[0].left += fx;
                p.rgrc[0].right -= fx;
                p.rgrc[0].top += fy;
                p.rgrc[0].bottom -= fy;
            }
            0
        }
        WM_NCHITTEST if kind == Kind::App => {
            let (sx, sy) = lp_xy(lp);
            let mut pt = POINT { x: sx, y: sy };
            ScreenToClient(hwnd, &mut pt);
            let (w, h) = client_size(hwnd);
            let s = g.scale;
            let b = (6.0 * s) as i32;
            if IsZoomed(hwnd) == 0 {
                let l = pt.x < b;
                let r = pt.x >= w - b;
                let t = pt.y < b;
                let bt = pt.y >= h - b;
                let code = match (l, r, t, bt) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                };
                if code != HTCLIENT { return code as LRESULT; }
            }
            let (x, y) = (pt.x as f32 / s, pt.y as f32 / s);
            let inr = |r: &(f32, f32, f32, f32)| x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3;
            if g.out.caption.iter().any(inr) && !g.out.nodrag.iter().any(inr) {
                return HTCAPTION as LRESULT;
            }
            HTCLIENT as LRESULT
        }
        WM_NCACTIVATE if kind == Kind::App => {
            // без перерисовки системной рамки
            DefWindowProcW(hwnd, msg, wp, -1)
        }
        // док, питомец и прочие «неактивируемые» окна: щелчок не должен отнимать фокус
        // у открытого попапа или Пуска (иначе нажатие кнопки мыши теряется)
        WM_MOUSEACTIVATE if (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE) != 0 => 3, // MA_NOACTIVATE
        WM_ACTIVATE => {
            let active = (wp & 0xFFFF) != 0;
            g.active = active;
            g.view.activated(hwnd, active);
            frame_and_present(hwnd, &mut g);
            0
        }
        WM_GETMINMAXINFO => {
            let mi = &mut *(lp as *mut MINMAXINFO);
            let (mw, mh) = g.view.min_size();
            let s = g.scale;
            mi.ptMinTrackSize.x = (mw * s) as i32;
            mi.ptMinTrackSize.y = (mh * s) as i32;
            0
        }
        WM_DPICHANGED => {
            g.scale = dpi_scale(hwnd);
            if kind == Kind::App {
                let r = &*(lp as *const RECT);
                drop(g);
                SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                render(hwnd);
            } else {
                frame_and_present(hwnd, &mut g);
            }
            0
        }
        WM_SIZE => {
            if kind == Kind::App { frame_and_present(hwnd, &mut g); }
            0
        }
        WM_WINDOWPOSCHANGED if kind == Kind::Layered => {
            let wpos = &*(lp as *const WINDOWPOS);
            if wpos.flags & SWP_NOSIZE == 0 { frame_and_present(hwnd, &mut g); }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if kind == Kind::App {
                let (w, h) = client_size(hwnd);
                let ok = g.canvas.as_ref().map(|c| c.pw() == w as u32 && c.ph() == h as u32).unwrap_or(false) && !g.buf.is_empty();
                if ok {
                    let c = g.canvas.as_ref().unwrap();
                    let (cw, ch) = (c.pw() as i32, c.ph() as i32);
                    blit(hdc, &g.buf, cw, &RECT { left: 0, top: 0, right: cw, bottom: ch });
                    EndPaint(hwnd, &ps);
                } else {
                    EndPaint(hwnd, &ps);
                    frame_and_present(hwnd, &mut g);
                }
            } else {
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            if wp == 0xB11C {
                // мигание курсора в поле ввода: кадр сам заведёт таймер снова, если поле в фокусе. Спрятанному окну мигать незачем
                KillTimer(hwnd, wp);
                if visible(hwnd) { frame_and_present(hwnd, &mut g); }
            } else if g.view.timer(hwnd, wp) {
                frame_and_present(hwnd, &mut g);
            }
            0
        }
        // щелчки и клавиши важнее анимации: кадр подождёт, пока они не обработаны
        WM_APP_TICK if (GetQueueStatus(QS_MOUSEBUTTON | QS_KEY) >> 16) & (QS_MOUSEBUTTON | QS_KEY) != 0 && now() - g.last_frame < 0.12 => {
            want_tick(hwnd, Instant::now());
            0
        }
        WM_APP_TICK => {
            if enter_step(hwnd, &mut g) { return 0; }
            // спрятанному окну движение ни к чему: кадры возобновит show
            if g.view.paced() && !visible(hwnd) { g.pending = false; return 0; }
            if g.view.paced() && !g.view.timer(hwnd, 1) {
                // окно только подвинулось или стоит: рисовать нечего
                g.pending = g.view.paced();
                if g.pending { want_tick(hwnd, Instant::now()); }
                return 0;
            }
            frame_and_present(hwnd, &mut g);
            0
        }
        // догрузился значок, а окно ещё выезжает: полный кадр нарисуем, когда доедет
        WM_APP_REDRAW if g.enter.is_some_and(|e| e.t0.is_some()) && visible(hwnd) => 0,
        WM_APP_REDRAW => {
            frame_and_present(hwnd, &mut g);
            0
        }
        WM_APP_THEME => {
            if kind == Kind::App {
                let dark: i32 = if pal().dark { 1 } else { 0 };
                DwmSetWindowAttribute(hwnd, 20, &dark as *const i32 as _, 4);
            }
            frame_and_present(hwnd, &mut g);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = lp_xy(lp);
            let s = g.scale;
            g.inp.mx = x as f32 / s;
            g.inp.my = y as f32 / s;
            g.inp.inside = true;
            // кнопку отпустили, пока окно было занято: не считать её нажатой вечно
            if g.inp.down && wp & 1 == 0 {
                g.inp.down = false;
                g.inp.active = 0;
                ReleaseCapture();
            }
            if !g.tracking {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
                g.tracking = true;
            }
            mods(&mut g.inp);
            schedule(hwnd, &mut g);
            0
        }
        WM_MOUSELEAVE => {
            g.tracking = false;
            if !g.inp.down {
                g.inp.inside = false;
                g.inp.mx = -1000.0;
                g.inp.my = -1000.0;
            }
            frame_and_present(hwnd, &mut g);
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = lp_xy(lp);
            let s = g.scale;
            g.inp.mx = x as f32 / s;
            g.inp.my = y as f32 / s;
            g.inp.inside = true;
            g.inp.down = true;
            g.inp.pressed = true;
            g.inp.dbl = msg == WM_LBUTTONDBLCLK;
            g.inp.px = g.inp.mx;
            g.inp.py = g.inp.my;
            mods(&mut g.inp);
            SetCapture(hwnd);
            frame_and_present(hwnd, &mut g);
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = lp_xy(lp);
            let s = g.scale;
            g.inp.mx = x as f32 / s;
            g.inp.my = y as f32 / s;
            g.inp.down = false;
            g.inp.released = true;
            mods(&mut g.inp);
            ReleaseCapture();
            frame_and_present(hwnd, &mut g);
            g.inp.active = 0;
            0
        }
        WM_RBUTTONDOWN => {
            let (x, y) = lp_xy(lp);
            let s = g.scale;
            g.inp.mx = x as f32 / s;
            g.inp.my = y as f32 / s;
            g.inp.rpressed = true;
            mods(&mut g.inp);
            frame_and_present(hwnd, &mut g);
            0
        }
        WM_RBUTTONUP => {
            let (x, y) = lp_xy(lp);
            let s = g.scale;
            g.inp.mx = x as f32 / s;
            g.inp.my = y as f32 / s;
            g.inp.rreleased = true;
            mods(&mut g.inp);
            frame_and_present(hwnd, &mut g);
            0
        }
        WM_MOUSEWHEEL => {
            let d = ((wp >> 16) & 0xFFFF) as u16 as i16 as f32 / 120.0;
            // координаты колеса экранные
            let (sx, sy) = lp_xy(lp);
            let mut pt = POINT { x: sx, y: sy };
            ScreenToClient(hwnd, &mut pt);
            let s = g.scale;
            g.inp.mx = pt.x as f32 / s;
            g.inp.my = pt.y as f32 / s;
            g.inp.wheel += d;
            mods(&mut g.inp);
            schedule(hwnd, &mut g);
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            // буква придёт следом отдельным сообщением: рисуем один раз, вместе с ней
            let text = msg == WM_KEYDOWN && matches!(wp, 0x20 | 0x30..=0x5A | 0x60..=0x6F | 0xBA..=0xE7) && queued(hwnd, WM_CHAR).is_some_and(|c| c >= 32 && c != 127);
            // управляющая клавиша после непоказанных букв: сначала буквы, иначе порядок собьётся
            if !text && !g.inp.chars.is_empty() { frame_and_present(hwnd, &mut g); }
            mods(&mut g.inp);
            let k = Key { vk: wp as u16, ctrl: g.inp.ctrl, shift: g.inp.shift, alt: g.inp.alt };
            g.inp.keys.push(k);
            if text { return 0; }
            frame_and_present(hwnd, &mut g);
            if msg == WM_SYSKEYDOWN { drop(g); return DefWindowProcW(hwnd, msg, wp, lp); }
            0
        }
        WM_CHAR => {
            // эмодзи и редкие знаки приходят двумя половинами UTF-16
            let u = wp as u32;
            if (0xD800..0xDC00).contains(&u) { g.high = u; return 0; }
            let u = if (0xDC00..0xE000).contains(&u) && g.high != 0 { 0x10000 + ((g.high - 0xD800) << 10) + (u - 0xDC00) } else { u };
            g.high = 0;
            if let Some(c) = char::from_u32(u) {
                if !c.is_control() {
                    g.inp.chars.push(c);
                    // печатают быстрее, чем рисуется окно: догоняем одним кадром
                    if queued(hwnd, WM_KEYDOWN).is_none() || now() - g.last_frame > 0.05 { frame_and_present(hwnd, &mut g); }
                }
            }
            0
        }
        WM_SETCURSOR => {
            if (lp & 0xFFFF) as u32 == HTCLIENT {
                apply_cursor(g.out.cursor, true);
                return 1;
            }
            drop(g);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CLOSE => {
            if kind == Kind::Layered { g.view.dismiss(hwnd); return 0; }
            if g.view.closing(hwnd) {
                drop(g);
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            g.view.destroyed();
            if let Some((dc, bmp, _, _, _)) = g.dib.take() {
                DeleteObject(bmp);
                DeleteDC(dc);
            }
            drop(g);
            WINS.with(|w| w.borrow_mut().remove(&(hwnd as isize)));
            later(quit_if_empty);
            0
        }
        _ => {
            drop(g);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}

// ------------------------------------------------------------------ Ui: проверки попаданий

impl<'a> Ui<'a> {
    pub fn inside(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let (mx, my) = (self.inp.mx, self.inp.my);
        mx >= x && my >= y && mx < x + w && my < y + h
    }

    fn blocked(&self) -> bool {
        let (mx, my) = (self.inp.mx, self.inp.my);
        // строка, уехавшая под край списка, не видна и щелчков не ловит
        if self.c.hides(mx, my) { return true; }
        if self.layer > 0 { return false; }
        self.prev_overlays.iter().any(|r| mx >= r.0 && my >= r.1 && mx < r.0 + r.2 && my < r.1 + r.3)
    }

    /// мышь над прямоугольником (с учётом всплывающих слоёв)
    pub fn hover(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.inp.inside && self.inside(x, y, w, h) && !self.blocked() && (self.inp.active == 0 || !self.inp.down)
    }

    /// нажатие отпущено над прямоугольником, где оно и началось
    pub fn clicked(&mut self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if self.inp.used || !self.inp.released || self.blocked() { return false; }
        let (px, py) = (self.inp.px, self.inp.py);
        let ok = self.inside(x, y, w, h) && px >= x && py >= y && px < x + w && py < y + h && self.inp.active == 0;
        if ok { self.inp.used = true; }
        ok
    }

    /// нажатие кнопки мыши началось здесь (для перетаскивания и выбора по нажатию)
    pub fn pressed_in(&mut self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if self.inp.used || !self.inp.pressed || self.blocked() { return false; }
        let ok = self.inside(x, y, w, h);
        if ok { self.inp.used = true; }
        ok
    }

    pub fn dbl_in(&mut self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.inp.dbl && !self.blocked() && self.inside(x, y, w, h)
    }

    pub fn rclicked(&mut self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if !self.inp.rreleased || self.blocked() || self.inp.used { return false; }
        let ok = self.inside(x, y, w, h);
        if ok { self.inp.used = true; }
        ok
    }

    /// всплывающий слой: всё под ним не получает мышь в следующем кадре
    pub fn overlay(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.out.overlays.push((x, y, w, h));
    }

    pub fn caption(&mut self, x: f32, y: f32, w: f32, h: f32) { self.out.caption.push((x, y, w, h)); }
    pub fn nodrag(&mut self, x: f32, y: f32, w: f32, h: f32) { self.out.nodrag.push((x, y, w, h)); }
    pub fn cursor(&mut self, c: Cursor) { self.out.cursor = c; }
    pub fn animate(&mut self) { self.out.animate = true; }

    /// плавно ведёт значение к target; tau — постоянная времени в секундах (≈ треть длительности).
    /// Новое значение (элемент только появился) начинается с from.
    pub fn anim_from(&mut self, key: u64, from: f32, target: f32, tau: f32) -> f32 {
        let f = self.anims.frame;
        if reduced_motion() { self.anims.map.insert(key, (target, f)); return target; }
        let e = self.anims.map.entry(key).or_insert((from, f));
        e.1 = f;
        let k = 1.0 - (-self.dt / tau.max(0.001)).exp();
        e.0 += (target - e.0) * k;
        if (target - e.0).abs() < 0.002 { e.0 = target; } else { self.out.animate = true; }
        e.0
    }

    /// то же, но новое значение сразу равно target (анимируются только изменения)
    pub fn anim(&mut self, key: u64, target: f32, tau: f32) -> f32 { self.anim_from(key, target, target, tau) }

    /// время с первого кадра, в котором ключ появился (для разовых появлений)
    pub fn appear(&mut self, key: u64, dur: f32) -> f32 {
        let f = self.anims.frame;
        if reduced_motion() { self.anims.map.insert(key, (dur, f)); return 1.0; }
        let dt = self.dt;
        let e = self.anims.map.entry(key).or_insert((0.0, f));
        if e.1 != f { e.0 += dt; e.1 = f; }
        let t = (e.0 / dur).clamp(0.0, 1.0);
        if t < 1.0 { self.out.animate = true; }
        ease_out(t)
    }

    pub fn key(&mut self, vk: u16) -> bool {
        if let Some(i) = self.inp.keys.iter().position(|k| k.vk == vk && !k.ctrl && !k.alt) {
            self.inp.keys.remove(i);
            true
        } else { false }
    }

    pub fn key_mod(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        if let Some(i) = self.inp.keys.iter().position(|k| k.vk == vk && k.ctrl == ctrl && k.shift == shift && !k.alt) {
            self.inp.keys.remove(i);
            true
        } else { false }
    }

    pub fn key_alt(&mut self, vk: u16) -> bool {
        if let Some(i) = self.inp.keys.iter().position(|k| k.vk == vk && k.alt) {
            self.inp.keys.remove(i);
            true
        } else { false }
    }
}

/// отрисовать вид в PNG без окна (для проверки вёрстки при разработке)
pub fn snapshot(view: &mut dyn View, w_dp: f32, h_dp: f32, scale: f32, path: &str, layered: bool, mouse: Option<(f32, f32)>) {
    let mut c = Canvas::new((w_dp * scale) as u32, (h_dp * scale) as u32, scale);
    let p = pal();
    c.clear(if layered { crate::gfx::Rgba(0, 0, 0, 0) } else { p.bg });
    let mut inp = Input::default();
    if let Some((x, y)) = mouse { inp.mx = x; inp.my = y; inp.inside = true; } else { inp.mx = -1000.0; inp.my = -1000.0; }
    let mut out = Out::default();
    let prev: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut anims = Anims::default();
    for _ in 0..2 {
        anims.begin();
        if layered { c.clear(crate::gfx::Rgba(0, 0, 0, 0)); } else { c.clear(p.bg); }
        let (cw, ch) = (c.w(), c.h());
        let mut ui = Ui { c: &mut c, p, hwnd: std::ptr::null_mut(), inp: &mut inp, out: &mut out, prev_overlays: &prev, layer: 0, w: cw, h: ch, now: now(), maximized: false, active: true, anims: &mut anims, dt: 1.0 };
        view.frame(&mut ui);
    }
    let _ = c.pm.save_png(path);
}

/// цена кадра в мс без окна: рисование вида, очистка холста, перевод в BGRA (для замеров при разработке)
#[cfg(test)]
pub fn cost(view: &mut dyn View, w_dp: f32, h_dp: f32, scale: f32, n: u32) -> (f64, f64, f64) {
    let mut c = Canvas::new((w_dp * scale) as u32, (h_dp * scale) as u32, scale);
    let mut dst = vec![0u8; c.pm.data().len()];
    let (mut inp, mut out, mut anims) = (Input { mx: -1000.0, my: -1000.0, ..Default::default() }, Out::default(), Anims::default());
    let mut t = [Duration::ZERO; 3];
    for _ in 0..n {
        let a = Instant::now();
        c.clear(pal().bg);
        t[1] += a.elapsed();
        let a = Instant::now();
        anims.begin();
        let (w, h) = (c.w(), c.h());
        view.frame(&mut Ui { c: &mut c, p: pal(), hwnd: std::ptr::null_mut(), inp: &mut inp, out: &mut out, prev_overlays: &[], layer: 0, w, h, now: now(), maximized: false, active: true, anims: &mut anims, dt: 0.016 });
        t[0] += a.elapsed();
        let a = Instant::now();
        let cw = c.pw() as usize;
        std::hint::black_box(to_bgra(&mut dst, c.pm.data(), cw, 0));
        t[2] += a.elapsed();
        std::hint::black_box(&dst);
    }
    let ms = |d: Duration| d.as_secs_f64() * 1000.0 / n as f64;
    (ms(t[0]), ms(t[1]), ms(t[2]))
}

/// кривая замедления к концу (появление)
pub fn ease_out(t: f32) -> f32 { let u = 1.0 - t.clamp(0.0, 1.0); 1.0 - u * u * u }

#[cfg(test)]
mod tests {
    use super::*;

    /// на экран уходит ровно изменившееся место, а одинаковый кадр — никуда
    #[test]
    fn only_changes() {
        let (w, h) = (70usize, 9usize);
        let mut src: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 251) as u8).collect();
        let mut dst = vec![0u8; src.len()];
        let r = to_bgra(&mut dst, &src, w, 0).unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 70, 9));
        for (o, i) in dst.chunks(4).zip(src.chunks(4)) { assert_eq!(o, [i[2], i[1], i[0], i[3]]); }
        assert!(to_bgra(&mut dst, &src, w, 0).is_none());
        src[(4 * w + 20) * 4] ^= 1;
        let r = to_bgra(&mut dst, &src, w, 0).unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), (16, 4, 32, 5));
        src[(6 * w + 69) * 4 + 1] ^= 1;
        let r = to_bgra(&mut dst, &src, w, 0).unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), (64, 6, 70, 7));
        to_bgra(&mut dst, &src, w, 0xFF00_0000);
        assert!(dst.chunks(4).all(|p| p[3] == 255));
    }

    /// скруглённые углы не мешают увидеть, что кадр прежний
    #[test]
    fn corners_come_back() {
        let (w, h) = (80usize, 60usize);
        let was: Vec<u8> = (0..w * h * 4).map(|i| (i % 253) as u8).collect();
        let (mut b, mut keep) = (was.clone(), Vec::new());
        corners(&mut b, w, h, 16, &mut keep, false);
        round_corners(&mut b, w, h, 16.0);
        assert_ne!(b, was);
        corners(&mut b, w, h, 16, &mut keep, true);
        assert_eq!(b, was);
    }
}
