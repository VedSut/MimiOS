//! MimiSetup — установщик MimiOS с помощницей Mimi.
//!   (без аргументов)   в WinPE: настоящая установка; в обычной Windows: демо без записи на диск
//!   --demo             демо-режим в окне; с --full — во весь экран, с настоящей сменой экрана и разрешения
//!   --firstlogon       первый вход в установленную систему: программы, оформление, приветствие
//!   --shot <экран> <файл.png> [ширина высота]   отрисовать экран в PNG (для проверки вёрстки)
#![windows_subsystem = "windows"]

mod app;
mod check;
mod audio;
#[path = "../../apps/mimi/src/sys/devices.rs"]
#[allow(dead_code)]
mod devices;
mod gfx;
#[path = "../../apps/mimi/src/sys/net.rs"]
#[allow(dead_code)]
mod net;
mod parts;
#[path = "../../apps/mimi/src/puppet.rs"]
mod puppet;
#[path = "../../apps/mimi/src/care/qr.rs"]
mod qr;
mod report;
mod screens;
mod slim;
mod sys;
mod util;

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
    static SIDES: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    static MOVE_TO: RefCell<Option<String>> = const { RefCell::new(None) };
    static HWND_MAIN: RefCell<HWND> = const { RefCell::new(std::ptr::null_mut()) };
}

const MSG_MOVE: u32 = WM_APP + 1;
const MSG_SCREENS: u32 = WM_APP + 2;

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
        "welcome" => Screen::Welcome, "drivers" => Screen::Drivers, "check" => Screen::Check, "disk" => Screen::Disk,
        "account" => Screen::Account, "apps" => Screen::Apps, "look" => Screen::Look, "extras" => Screen::Extras, "wifi" | "wifibad" => Screen::Wifi, "confirm" => Screen::Confirm, "installing" => Screen::Installing,
        "done" | "donefail" => Screen::Done, "repair" => Screen::Repair, "error" => Screen::Error, "diskask" | "bye" => Screen::Disk, "post" => Screen::Post, _ => Screen::PostDone,
    };
    let mode = if matches!(screen, Screen::Post | Screen::PostDone | Screen::Wifi) { Mode::FirstLogon } else { Mode::Demo };
    audio::MUTE.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut a = App::new(mode);
    a.sound = false;
    audio::stop();
    a.debug_goto(screen);
    if name == "diskask" { a.debug_ask(); }
    if name == "bye" { a.debug_bye(); }
    if name == "wifibad" { a.debug_wifi_bad(); }
    if matches!(name, "donefail" | "postdonefail") { a.debug_failed(); }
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
        // у каждого экрана свой масштаб: без этого на втором мониторе окно было бы размытым
        use windows_sys::Win32::UI::HiDpi::*;
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 { SetProcessDPIAware(); }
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
        let side = wide("MimiSetupSide");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(side_proc), lpszClassName: side.as_ptr(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND), ..wc });
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let full = live(mode);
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
        screens_changed(hwnd);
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
        if let Some(c) = with_app(|a| a.screen_cmd.take()).flatten() { run_screen_cmd(hwnd, c); }
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

/// установщик управляет экранами по-настоящему (не демо в окне)
pub fn live(mode: Mode) -> bool { mode != Mode::Demo || std::env::args().any(|a| a == "--full") }

/// окна-подсказки на остальных экранах: щелчок по такому окну переносит установщик туда
fn side_windows(hwnd: HWND, mons: &[screens::Mon], cur: &str) {
    unsafe {
        for h in SIDES.with(|s| std::mem::take(&mut *s.borrow_mut())) { DestroyWindow(h); }
        if mons.len() < 2 || with_app(|a| !live(a.mode)).unwrap_or(true) { return; }
        let class = wide("MimiSetupSide");
        for m in mons.iter().filter(|m| m.dev != cur) {
            let t = wide(&m.dev);
            let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), t.as_ptr(), WS_POPUP | WS_VISIBLE, m.x, m.y, m.w, m.h,
                                    std::ptr::null_mut(), std::ptr::null_mut(), GetModuleHandleW(std::ptr::null()), std::ptr::null());
            SIDES.with(|s| s.borrow_mut().push(h));
        }
        SetForegroundWindow(hwnd);
    }
}

/// экраны добавились, пропали или сменили размер: окно остаётся во весь свой экран
fn screens_changed(hwnd: HWND) {
    let mons = screens::list();
    let mut cur = screens::of_window(hwnd);
    if !mons.iter().any(|m| m.dev == cur) { if let Some(m) = mons.first() { cur = m.dev.clone(); } }
    let full = with_app(|a| live(a.mode)).unwrap_or(false);
    if let Some(m) = mons.iter().find(|m| m.dev == cur) {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(hwnd, &mut rc); }
        if full && (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top) != (m.x, m.y, m.w, m.h) { screens::place(hwnd, m, true); }
    }
    side_windows(hwnd, &mons, &cur);
    with_app(|a| a.set_screens(mons, &cur));
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0); }
}

fn run_screen_cmd(hwnd: HWND, c: screens::Cmd) {
    use screens::Cmd;
    let mode = with_app(|a| a.mode).unwrap_or(Mode::Demo);
    match c {
        Cmd::MoveTo(dev) => {
            // при первом входе выбранный экран становится основным: на нём будут рабочий стол и док
            if mode == Mode::FirstLogon { screens::set_primary(&dev); }
            if let Some(m) = screens::list().iter().find(|m| m.dev == dev) { screens::place(hwnd, m, live(mode)); }
        }
        Cmd::Mode(dev, w, h) => {
            let ok = live(mode) && screens::set_mode(&dev, w, h, mode == Mode::FirstLogon);
            if !ok { with_app(|a| a.mode_failed()); }
        }
        Cmd::Find => screens::extend(),
    }
    screens_changed(hwnd);
}

/// перенести установщик на экран с этим устройством (щелчок по окну-подсказке)
fn move_here(dev: String) {
    let hwnd = HWND_MAIN.with(|m| *m.borrow());
    MOVE_TO.with(|m| *m.borrow_mut() = Some(dev));
    unsafe { PostMessageW(hwnd, MSG_MOVE, 0, 0); }
}

unsafe extern "system" fn side_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => 3, // MA_NOACTIVATE
        WM_LBUTTONUP => {
            let mut t = [0u16; 64];
            let n = GetWindowTextW(hwnd, t.as_mut_ptr(), 64) as usize;
            move_here(String::from_utf16_lossy(&t[..n]));
            0
        }
        WM_PAINT => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let mut c = Canvas::new(rc.right.max(1) as u32, rc.bottom.max(1) as u32);
            app::draw_side(&mut c);
            let mut b = Vec::new();
            c.to_bgra(&mut b);
            blit(hwnd, &b, c.width(), c.height());
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn blit(hwnd: HWND, b: &[u8], w: u32, h: u32) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w as i32;
    bmi.bmiHeader.biHeight = -(h as i32);
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    SetDIBitsToDevice(hdc, 0, 0, w, h, 0, 0, 0, h, b.as_ptr() as *const _, &bmi, DIB_RGB_COLORS);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        // смена экранов приходит посреди других вызовов: разбираем её, когда они закончатся
        WM_DISPLAYCHANGE => { PostMessageW(hwnd, MSG_SCREENS, 0, 0); 0 }
        WM_EXITSIZEMOVE => { PostMessageW(hwnd, MSG_SCREENS, 0, 0); 0 }
        MSG_SCREENS => { screens_changed(hwnd); 0 }
        MSG_MOVE => {
            if let Some(d) = MOVE_TO.with(|m| m.borrow_mut().take()) { run_screen_cmd(hwnd, screens::Cmd::MoveTo(d)); }
            0
        }
        WM_TIMER => {
            let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 { let m = logical(pt.x, pt.y); with_app(|a| a.mouse = m); }
            if with_app(|a| { a.tick(); a.due() }) == Some(true) { after_input(hwnd); }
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
            // удержание Enter, пробела и Esc не должно пролистывать экраны: за ними стирание диска
            let repeat = lp & (1 << 30) != 0;
            if repeat && matches!(wp as u16, 0x0D | 0x20 | 0x1B) {
                if wp as u16 == 0x20 { with_app(|a| a.char(' ')); after_input(hwnd); }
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
            BUF.with(|b| blit(hwnd, &b.borrow(), w, h));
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

#[cfg(test)]
mod tests {
    /// в WinPE нет wlanapi.dll: если она нужна для запуска, установщик там не откроется и компьютер уйдёт в перезагрузку
    #[test]
    fn starts_without_wifi_library() {
        let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let at = |o: usize| u32::from_le_bytes(exe[o..o + 4].try_into().unwrap()) as usize;
        let pe = at(60);
        let sections = pe + 24 + (at(pe + 20) & 0xFFFF);
        let file = |rva: usize| (0..at(pe + 6) & 0xFFFF).map(|i| sections + i * 40).find(|&s| (at(s + 12)..at(s + 12) + at(s + 16)).contains(&rva)).map(|s| rva - at(s + 12) + at(s + 20)).unwrap();
        let mut row = file(at(pe + 24 + 112 + 8));
        let mut dlls = Vec::new();
        while at(row + 12) != 0 {
            let name = file(at(row + 12));
            dlls.push(String::from_utf8_lossy(&exe[name..]).split('\0').next().unwrap().to_lowercase());
            row += 20;
        }
        assert!(dlls.contains(&"kernel32.dll".into()) && !dlls.contains(&"wlanapi.dll".into()), "{dlls:?}");
    }
}
