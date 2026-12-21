//! MimiSetup — установщик MimiOS с помощницей Mimi.
//!   (без аргументов)   в WinPE: настоящая установка; в обычной Windows: демо без записи на диск
//!   --demo             демо-режим в окне
//!   --firstlogon       первый вход в установленную систему: программы, оформление, приветствие
//!   --shot <экран> <файл.png> [ширина высота]   отрисовать экран в PNG (для проверки вёрстки)
#![windows_subsystem = "windows"]

mod app;
mod audio;
mod gfx;
mod sys;

use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;

use app::{App, Mode, Screen};
use gfx::Canvas;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_MENU, VK_SHIFT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static CANVAS: RefCell<Option<Canvas>> = const { RefCell::new(None) };
    static BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static HWND_MAIN: RefCell<HWND> = const { RefCell::new(std::ptr::null_mut()) };
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 4 && args[1] == "--shot" {
        shot(&args[2], &args[3], args.get(4).and_then(|x| x.parse().ok()).unwrap_or(1280), args.get(5).and_then(|x| x.parse().ok()).unwrap_or(720));
        return;
    }
    let mode = if args.iter().any(|a| a == "--firstlogon") {
        Mode::FirstLogon
    } else if args.iter().any(|a| a == "--demo") || !sys::is_winpe() {
        Mode::Demo
    } else {
        Mode::Pe
    };
    run_window(mode);
}

fn shot(name: &str, out: &str, w: u32, h: u32) {
    let screen = match name {
        "welcome" => Screen::Welcome, "drivers" => Screen::Drivers, "disk" => Screen::Disk,
        "account" => Screen::Account, "apps" => Screen::Apps, "look" => Screen::Look, "confirm" => Screen::Confirm, "installing" => Screen::Installing,
        "done" => Screen::Done, "repair" => Screen::Repair, "error" => Screen::Error, "post" => Screen::Post, _ => Screen::PostDone,
    };
    let mode = if matches!(screen, Screen::Post | Screen::PostDone) { Mode::FirstLogon } else { Mode::Demo };
    audio::MUTE.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut a = App::new(mode);
    a.sound = false;
    audio::stop();
    a.debug_goto(screen);
    let mut c = Canvas::new(w, h);
    a.draw(&mut c);
    a.draw(&mut c);
    c.pm.save_png(out).expect("png");
}

fn wide(s: &str) -> Vec<u16> { sys::wide(s) }

/// Своя раскладка: в WinPE системное переключение не работает (нет ctfmon/языковой панели),
/// поэтому символ считается из скан-кода через ToUnicodeEx с выбранной раскладкой.
/// 0 = английская (по умолчанию, имена латиницей), 1 = русская. Alt+Shift или кнопка переключает.
static LAYOUT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static HKLS: std::sync::OnceLock<[usize; 2]> = std::sync::OnceLock::new();

fn hkls() -> [usize; 2] {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{LoadKeyboardLayoutW, KLF_NOTELLSHELL};
    *HKLS.get_or_init(|| unsafe {
        [LoadKeyboardLayoutW(wide("00000409").as_ptr(), KLF_NOTELLSHELL) as usize,
         LoadKeyboardLayoutW(wide("00000419").as_ptr(), KLF_NOTELLSHELL) as usize]
    })
}

pub fn next_layout() {
    use std::sync::atomic::Ordering;
    LAYOUT.fetch_xor(1, Ordering::Relaxed);
}

pub fn layout_name() -> &'static str {
    if LAYOUT.load(std::sync::atomic::Ordering::Relaxed) == 0 { "EN" } else { "RU" }
}

/// символ для нажатой клавиши в выбранной раскладке (None: не печатный или раскладка не загрузилась)
unsafe fn key_char(vk: u16, lp: LPARAM) -> Option<char> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, ToUnicodeEx};
    let hkl = hkls()[LAYOUT.load(std::sync::atomic::Ordering::Relaxed) as usize];
    if hkl == 0 { return None; }
    let mut st = [0u8; 256];
    GetKeyboardState(st.as_mut_ptr());
    if st[0x11] & 0x80 != 0 || st[0x12] & 0x80 != 0 { return None; } // Ctrl / Alt
    let scan = ((lp >> 16) & 0xFF) as u32;
    let mut buf = [0u16; 8];
    // флаг 4: не трогать состояние мёртвых клавиш ядра
    let n = ToUnicodeEx(vk as u32, scan, st.as_ptr(), buf.as_mut_ptr(), 8, 4, hkl as _);
    if n == 1 { char::from_u32(buf[0] as u32).filter(|c| !c.is_control()) } else { None }
}

fn run_window(mode: Mode) {
    unsafe {
        SetProcessDPIAware();
        hkls();
        audio::log(&format!("start mode={mode:?}"));
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("MimiSetupWnd");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let full = mode != Mode::Demo;
        let (style, ex, x, y, w, h) = if full {
            (WS_POPUP | WS_VISIBLE, if mode == Mode::FirstLogon { WS_EX_TOPMOST } else { 0 }, 0, 0, sw, sh)
        } else {
            let (w, h) = (1280 + 16, 720 + 39);
            (WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, (sw - w) / 2, (sh - h) / 2, w, h)
        };
        APP.with(|a| *a.borrow_mut() = Some(App::new(mode)));
        let title = wide("MimiOS");
        let hwnd = CreateWindowExW(ex, class.as_ptr(), title.as_ptr(), style, x, y, w, h,
                                   std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
        HWND_MAIN.with(|m| *m.borrow_mut() = hwnd);
        SetTimer(hwnd, 1, 33, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// вызвать f с приложением; None если оно занято (модальный диалог внутри обработчика)
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn lparam_xy(l: LPARAM) -> (i32, i32) {
    ((l & 0xFFFF) as u16 as i16 as i32, ((l >> 16) & 0xFFFF) as u16 as i16 as i32)
}

fn logical(x: i32, y: i32) -> (f32, f32) {
    CANVAS.with(|c| c.borrow().as_ref().map(|c| c.to_logical(x, y)).unwrap_or((x as f32, y as f32)))
}

unsafe fn after_input(hwnd: HWND) {
    if with_app(|a| a.quit).unwrap_or(false) {
        DestroyWindow(hwnd);
    } else {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            if with_app(|a| a.tick()).is_some() { after_input(hwnd); }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = lparam_xy(lp);
            let (lx, ly) = logical(x, y);
            with_app(|a| a.click(lx, ly));
            after_input(hwnd);
            0
        }
        WM_MOUSEWHEEL => {
            let d = ((wp >> 16) & 0xFFFF) as u16 as i16 as i32;
            with_app(|a| a.wheel(d));
            after_input(hwnd);
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let shift = GetKeyState(VK_SHIFT as i32) < 0;
            // Alt+Shift: смена раскладки (в WinPE системного переключателя нет)
            if wp as u16 == VK_SHIFT && GetKeyState(VK_MENU as i32) < 0 {
                next_layout();
                after_input(hwnd);
                return 0;
            }
            with_app(|a| a.key(wp as u16, shift));
            if msg == WM_KEYDOWN {
                match key_char(wp as u16, lp) {
                    Some(c) => { with_app(|a| a.char(c)); }
                    None if hkls()[0] == 0 => {} // раскладки не загрузились: символы придут в WM_CHAR
                    None => {}
                }
            }
            after_input(hwnd);
            if msg == WM_SYSKEYDOWN { DefWindowProcW(hwnd, msg, wp, lp) } else { 0 }
        }
        WM_CHAR => {
            // обычно символы считаются в WM_KEYDOWN; системные — только если своя раскладка недоступна
            if hkls()[0] == 0 {
                if let Some(c) = char::from_u32(wp as u32) {
                    if !c.is_control() { with_app(|a| a.char(c)); }
                }
                after_input(hwnd);
            }
            0
        }
        WM_PAINT => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = ((rc.right - rc.left).max(1) as u32, (rc.bottom - rc.top).max(1) as u32);
            let drawn = APP.with(|a| {
                let Ok(mut g) = a.try_borrow_mut() else { return false };
                let Some(app) = g.as_mut() else { return false };
                CANVAS.with(|c| {
                    let mut c = c.borrow_mut();
                    if c.as_ref().map(|c| c.width() != w || c.height() != h).unwrap_or(true) {
                        *c = Some(Canvas::new(w, h));
                    }
                    let c = c.as_mut().unwrap();
                    app.draw(c);
                    BUF.with(|b| c.to_bgra(&mut b.borrow_mut()));
                });
                true
            });
            if !drawn { return DefWindowProcW(hwnd, msg, wp, lp); }
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w as i32;
            bmi.bmiHeader.biHeight = -(h as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            BUF.with(|b| {
                let b = b.borrow();
                SetDIBitsToDevice(hdc, 0, 0, w, h, 0, 0, 0, h, b.as_ptr() as *const _, &bmi, DIB_RGB_COLORS);
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_CLOSE => {
            // в WinPE закрытие окна = выход в пустую среду; не даём закрыть по Alt+F4
            if with_app(|a| a.mode == Mode::Demo).unwrap_or(true) { DestroyWindow(hwnd); }
            0
        }
        WM_DESTROY => {
            audio::stop();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn open_cmd() {
    let _ = std::process::Command::new("cmd.exe").creation_flags(0x0000_0010).spawn();
}

/// выбор драйвера: пользователь выбирает любой .inf, берём всю его папку
pub fn pick_inf_folder() -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let hwnd = HWND_MAIN.with(|h| *h.borrow());
    let filter: Vec<u16> = "Драйверы (*.inf)\0*.inf\0Все файлы\0*.*\0\0".encode_utf16().collect();
    let title = wide("Выбери .inf любого драйвера из нужной папки");
    let mut file = vec![0u16; 1024];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 { return None; }
    let end = file.iter().position(|&c| c == 0).unwrap_or(0);
    let p = PathBuf::from(String::from_utf16_lossy(&file[..end]));
    p.parent().map(|d| d.to_path_buf())
}
