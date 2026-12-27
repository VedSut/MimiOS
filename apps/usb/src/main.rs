//! MimiUSB — «MimiOS на флешку»: скачать образ, проверить, записать загрузочную флешку.
//!   --demo             все экраны без настоящих действий
//!   --shot <экран> <файл.png> [ширина высота]   нарисовать экран в PNG без окна
//!   --allow-disk N     разрешить ещё и диск N, если он не больше 64 ГБ и не системный (для проверки в виртуалке)
#![windows_subsystem = "windows"]

mod app;
mod disk;
#[path = "../../../installer/src/gfx.rs"]
#[allow(dead_code)]
mod gfx;
#[path = "../../mimi/src/sys/http.rs"]
#[allow(dead_code)]
mod http;
mod iso;
mod net;
#[path = "../../mimi/src/puppet.rs"]
#[allow(dead_code)]
mod puppet;
mod util;
mod write;

use app::App;
use gfx::Canvas;
use std::cell::RefCell;
use util::{unwide, wide};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetKeyState, VK_SHIFT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static CANVAS: RefCell<Option<Canvas>> = const { RefCell::new(None) };
    static BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 4 && args[1] == "--shot" {
        let n = |i: usize, d| args.get(i).and_then(|x| x.parse().ok()).unwrap_or(d);
        let mut a = App::new(true, None);
        a.shot(&args[2]);
        let mut c = Canvas::new(n(4, 1280), n(5, 720));
        a.draw(&mut c);
        a.draw(&mut c);
        c.pm.save_png(&args[3]).expect("png");
        return;
    }
    let allow = args.iter().position(|a| a == "--allow-disk").and_then(|i| args.get(i + 1)).and_then(|n| n.parse().ok());
    window(App::new(args.iter().any(|a| a == "--demo"), allow));
}

fn window(app: App) {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 { SetProcessDPIAware(); }
        let (class, title) = (wide("MimiUSBWnd"), wide(if app.demo { "MimiOS на флешку (пример)" } else { "MimiOS на флешку" }));
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = Some(wndproc);
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        // 1280×720 с учётом масштаба, но не больше экрана без панели задач
        let mut area: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut _ as _, 0);
        let dpi = GetDpiForSystem();
        let (aw, ah) = ((area.right - area.left) as f32, (area.bottom - area.top) as f32);
        let mut edge = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        AdjustWindowRectExForDpi(&mut edge, WS_OVERLAPPEDWINDOW, 0, 0, dpi);
        let (ew, eh) = ((edge.right - edge.left) as f32, (edge.bottom - edge.top) as f32);
        let k = (dpi as f32 / 96.0).min((aw - ew) / 1280.0).min((ah - eh) / 720.0);
        let (w, h) = (1280.0 * k + ew, 720.0 * k + eh);
        APP.with(|a| *a.borrow_mut() = Some(app));
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, area.left + ((aw - w) / 2.0) as i32, area.top + ((ah - h) / 2.0) as i32, w as i32, h as i32,
                                   std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        SetTimer(hwnd, 1, 33, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// None, если приложение занято: внутри обработчика открыто окно выбора файла
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> { APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f))) }

fn logical(x: i32, y: i32) -> (f32, f32) { CANVAS.with(|c| c.borrow().as_ref().map(|c| c.to_logical(x, y)).unwrap_or((x as f32, y as f32))) }

unsafe fn after_input(hwnd: HWND) {
    if with_app(|a| a.quit).unwrap_or(false) { DestroyWindow(hwnd); } else { InvalidateRect(hwnd, std::ptr::null(), 0); }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            let mut p = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut p) != 0 && ScreenToClient(hwnd, &mut p) != 0 { let m = logical(p.x, p.y); with_app(|a| a.mouse = m); }
            if with_app(|a| a.tick()).is_some() && IsIconic(hwnd) == 0 { after_input(hwnd); }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = logical((lp & 0xFFFF) as i16 as i32, (lp >> 16 & 0xFFFF) as i16 as i32);
            with_app(|a| a.click(x, y));
            after_input(hwnd);
            0
        }
        WM_MOUSEWHEEL => { with_app(|a| a.wheel((wp >> 16 & 0xFFFF) as i16 as i32)); after_input(hwnd); 0 }
        WM_KEYDOWN => {
            // удержание Enter, пробела и Esc не должно пролистывать экраны: за ними стирание флешки
            if lp & (1 << 30) == 0 || !matches!(wp, 0x0D | 0x20 | 0x1B) {
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                with_app(|a| a.key(wp as u16, shift));
                after_input(hwnd);
            }
            0
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            0
        }
        WM_PAINT => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = (rc.right.max(1) as u32, rc.bottom.max(1) as u32);
            let drawn = with_app(|a| CANVAS.with(|c| {
                let mut c = c.borrow_mut();
                if c.as_ref().is_none_or(|c| (c.width(), c.height()) != (w, h)) { *c = Some(Canvas::new(w, h)); }
                let c = c.as_mut().unwrap();
                a.draw(c);
                BUF.with(|b| c.to_bgra(&mut b.borrow_mut()));
            }));
            if drawn.is_none() { return DefWindowProcW(hwnd, msg, wp, lp); }
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            (bmi.bmiHeader.biWidth, bmi.bmiHeader.biHeight, bmi.bmiHeader.biPlanes, bmi.bmiHeader.biBitCount) = (w as i32, -(h as i32), 1, 32);
            BUF.with(|b| SetDIBitsToDevice(dc, 0, 0, w, h, 0, 0, 0, h, b.borrow().as_ptr() as _, &bmi, DIB_RGB_COLORS));
            EndPaint(hwnd, &ps);
            0
        }
        WM_CLOSE => { if with_app(|a| a.may_close()).unwrap_or(false) { DestroyWindow(hwnd); } 0 }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// окно «Открыть» для образа
fn pick_iso() -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let (filter, title) = (wide("Образ диска (*.iso)\0*.iso\0"), wide("Выбери образ MimiOS"));
    let mut file = vec![0u16; 4096];
    let mut o: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    o.hwndOwner = unsafe { GetActiveWindow() };
    o.lpstrFilter = filter.as_ptr();
    o.lpstrFile = file.as_mut_ptr();
    o.nMaxFile = file.len() as u32;
    o.lpstrTitle = title.as_ptr();
    o.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER | OFN_HIDEREADONLY;
    (unsafe { GetOpenFileNameW(&mut o) } != 0).then(|| unwide(&file).into())
}
