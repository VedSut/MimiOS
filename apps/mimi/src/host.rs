//! Окна MimiOS: обычные (своя рамка, тень DWM) и полупрозрачные слоистые (док, Пуск, питомец).
//! Интерфейс «немедленный»: на каждое событие вызывается View::frame, который и рисует, и обрабатывает ввод.

use crate::gfx::{Canvas, Pal};
use crate::util::wide;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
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
const ANIM_TIMER: usize = 0xA11;
/// отложенная перерисовка после движения мыши: все движения за ~10 мс дают один кадр
const COALESCE_TIMER: usize = 0xD1;
const WM_MOUSELEAVE: u32 = 0x02A3;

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
    /// таймер, заведённый через set_timer; true = перерисовать
    fn timer(&mut self, _hwnd: HWND, _id: usize) -> bool { false }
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
    anim_on: bool,
    tracking: bool,
    anims: Anims,
    last_frame: f64,
    pending: bool,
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
    for h in hs { redraw(h as HWND); }
}

pub fn set_timer(hwnd: HWND, id: usize, ms: u32) { unsafe { SetTimer(hwnd, id, ms, None); } }
pub fn kill_timer(hwnd: HWND, id: usize) { unsafe { KillTimer(hwnd, id); } }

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
    (if d == 0 { 1.0 } else { d as f32 / 96.0 }) * z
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
        let dpi = unsafe { GetDpiForSystem() } as f32 / 96.0;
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
            anim_on: false,
            tracking: false,
            anims: Anims::default(),
            last_frame: 0.0,
            pending: false,
            high: 0,
        }));
        PENDING.with(|p| *p.borrow_mut() = Some(st.clone()));
        let hwnd = CreateWindowExW(ex, cls.as_ptr(), title.as_ptr(), style, spec.x, spec.y, spec.w, spec.h,
                                   std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
        PENDING.with(|p| *p.borrow_mut() = None);
        if hwnd.is_null() { return hwnd; }
        st.borrow_mut().scale = dpi_scale(hwnd);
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
    let (w, h) = if g.kind == Kind::Layered {
        let rc = window_rect(hwnd);
        (rc.right - rc.left, rc.bottom - rc.top)
    } else {
        client_size(hwnd)
    };
    if w <= 0 || h <= 0 { return; }
    let s = g.scale;
    let need_new = g.canvas.as_ref().map(|c| c.pw() != w as u32 || c.ph() != h as u32 || c.s != s).unwrap_or(true);
    if need_new { g.canvas = Some(Canvas::new(w as u32, h as u32, s)); }
    let p = pal();
    let maximized = unsafe { IsZoomed(hwnd) } != 0;
    if g.pending { g.pending = false; unsafe { KillTimer(hwnd, COALESCE_TIMER); } }
    let t = now();
    let dt = if g.last_frame == 0.0 { 0.016 } else { ((t - g.last_frame) as f32).clamp(0.0, 0.1) };
    g.last_frame = t;
    let WinState { view, canvas, inp, out, active, kind, anims, .. } = g;
    let c = canvas.as_mut().unwrap();
    if *kind == Kind::Layered { c.clear(crate::gfx::Rgba(0, 0, 0, 0)); } else { c.clear(p.bg); }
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
    let want = g.out.animate;
    if want != g.anim_on {
        g.anim_on = want;
        unsafe {
            if want { SetTimer(hwnd, ANIM_TIMER, 16, None); } else { KillTimer(hwnd, ANIM_TIMER); }
        }
    }
    apply_cursor(g.out.cursor, g.inp.inside);
}

/// перерисовать чуть позже: таймер идёт после ввода, так что пачка движений мыши даёт один кадр
fn schedule(hwnd: HWND, g: &mut WinState) {
    if g.anim_on { return; } // и так перерисуется по таймеру анимации
    if !g.pending { g.pending = true; unsafe { SetTimer(hwnd, COALESCE_TIMER, 8, None); } }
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
                g.buf.resize(d.len(), 0);
                for (o, i) in g.buf.chunks_exact_mut(4).zip(d.chunks_exact(4)) {
                    o[0] = i[2];
                    o[1] = i[1];
                    o[2] = i[0];
                    o[3] = 255;
                }
                if IsZoomed(hwnd) == 0 { round_corners(&mut g.buf, w as usize, h as usize, WIN_R * g.scale); }
                let hdc = GetDC(hwnd);
                blit(hdc, &g.buf, w, h);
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
                    SelectObject(dc, bmp);
                    g.dib = Some((dc, bmp, bits as *mut u8, w, h));
                }
                let (dc, _, bits, _, _) = g.dib.unwrap();
                let dst = std::slice::from_raw_parts_mut(bits, d.len());
                for (o, i) in dst.chunks_exact_mut(4).zip(d.chunks_exact(4)) {
                    o[0] = i[2];
                    o[1] = i[1];
                    o[2] = i[0];
                    o[3] = i[3];
                }
                let rc = window_rect(hwnd);
                let pos = POINT { x: rc.left, y: rc.top };
                let size = SIZE { cx: w, cy: h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                UpdateLayeredWindow(hwnd, screen, &pos, &size, dc, &src, 0, &blend, ULW_ALPHA);
                ReleaseDC(std::ptr::null_mut(), screen);
            }
        }
    }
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

unsafe fn blit(hdc: HDC, buf: &[u8], w: i32, h: i32) {
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    SetDIBitsToDevice(hdc, 0, 0, w as u32, h as u32, 0, 0, 0, h as u32, buf.as_ptr() as _, &bi, DIB_RGB_COLORS);
}

/// переместить/изменить слоистое окно (физические пиксели) и перерисовать
pub fn place(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

pub fn show(hwnd: HWND, activate: bool) {
    unsafe {
        ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
    }
    if activate { force_foreground(hwnd); }
    render(hwnd);
}

/// вывести своё окно на передний план, даже если система бережёт фокус чужого
pub fn force_foreground(h: HWND) {
    unsafe {
        if SetForegroundWindow(h) != 0 && GetForegroundWindow() == h { return; }
        let fg = GetForegroundWindow();
        let ft = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let me = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        if ft != 0 && ft != me {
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
    let Ok(mut g) = st.try_borrow_mut() else { return DefWindowProcW(hwnd, msg, wp, lp) };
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
            g.scale = (wp & 0xFFFF) as f32 / 96.0;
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
                    blit(hdc, &g.buf, cw, ch);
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
            if wp == ANIM_TIMER || wp == COALESCE_TIMER {
                frame_and_present(hwnd, &mut g);
            } else if wp == 0xB11C {
                // мигание курсора в поле ввода: кадр сам заведёт таймер снова, если поле в фокусе
                KillTimer(hwnd, wp);
                frame_and_present(hwnd, &mut g);
            } else if g.view.timer(hwnd, wp) {
                frame_and_present(hwnd, &mut g);
            }
            0
        }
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
            if !g.tracking {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
                g.tracking = true;
            }
            mods(&mut g.inp);
            if g.inp.down { frame_and_present(hwnd, &mut g); } else { schedule(hwnd, &mut g); }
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
            mods(&mut g.inp);
            let k = Key { vk: wp as u16, ctrl: g.inp.ctrl, shift: g.inp.shift, alt: g.inp.alt };
            g.inp.keys.push(k);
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
                    frame_and_present(hwnd, &mut g);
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
        if self.layer > 0 { return false; }
        let (mx, my) = (self.inp.mx, self.inp.my);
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
        if layered { c.clear(crate::gfx::Rgba(0, 0, 0, 0)); } else { c.clear(p.bg); }
        let (cw, ch) = (c.w(), c.h());
        let mut ui = Ui { c: &mut c, p, hwnd: std::ptr::null_mut(), inp: &mut inp, out: &mut out, prev_overlays: &prev, layer: 0, w: cw, h: ch, now: now(), maximized: false, active: true, anims: &mut anims, dt: 1.0 };
        view.frame(&mut ui);
    }
    let _ = c.pm.save_png(path);
}

/// кривая замедления к концу (появление)
pub fn ease_out(t: f32) -> f32 { let u = 1.0 - t.clamp(0.0, 1.0); 1.0 - u * u * u }
