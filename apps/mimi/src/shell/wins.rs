//! Открытые окна для дока: перечисление, группировка по приложению, переключение.

use crate::util::from_wide;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug)]
pub struct Win { pub hwnd: isize, pub title: String, pub key: String, pub exe: String, pub minimized: bool, pub class: String }

fn class_of(h: HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetClassNameW(h, b.as_mut_ptr(), 256) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn title_of(h: HWND) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, b.as_mut_ptr(), 512) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// 0 — окно не спрятано
fn cloaked(h: HWND) -> u32 {
    let mut c: u32 = 0;
    if unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, &mut c as *mut u32 as _, 4) } == 0 { c } else { 0 }
}

pub fn is_task_window(h: HWND, own_pid: u32) -> bool { cloaked(h) == 0 && task_like(h, own_pid) }

/// такое же окно, но на другом рабочем столе: там их прячет сама Windows (DWM_CLOAKED_SHELL)
pub fn on_other_desk(h: HWND, own_pid: u32) -> bool { cloaked(h) & 2 != 0 && task_like(h, own_pid) }

fn task_like(h: HWND, own_pid: u32) -> bool {
    unsafe {
        if IsWindowVisible(h) == 0 { return false; }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let owner = GetWindow(h, GW_OWNER);
        if ex & WS_EX_APPWINDOW == 0 && (!owner.is_null() || ex & WS_EX_TOOLWINDOW != 0) { return false; }
        if ex & WS_EX_NOACTIVATE != 0 && ex & WS_EX_APPWINDOW == 0 { return false; }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == own_pid { return false; }
        let c = class_of(h);
        if matches!(c.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow" | "NotifyIconOverflowWindow") { return false; }
        !title_of(h).is_empty()
    }
}

/// окна, спрятанные на других рабочих столах
pub fn elsewhere() -> Vec<isize> {
    let own = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
    let mut hs: Vec<HWND> = Vec::new();
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<HWND>)).push(h); 1 }
    unsafe { EnumWindows(Some(cb), &mut hs as *mut Vec<HWND> as LPARAM); }
    hs.into_iter().filter(|&h| on_other_desk(h, own)).map(|h| h as isize).collect()
}

/// окно ушло на другой рабочий стол
pub fn away(h: isize) -> bool { cloaked(h as HWND) & 2 != 0 }

pub fn list() -> Vec<Win> {
    let own = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
    let mut hs: Vec<HWND> = Vec::new();
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        (*(lp as *mut Vec<HWND>)).push(h);
        1
    }
    unsafe { EnumWindows(Some(cb), &mut hs as *mut Vec<HWND> as LPARAM); }
    let mut out = Vec::new();
    for h in hs {
        if !is_task_window(h, own) { continue; }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, &mut pid); }
        let exe = crate::sys::procs::exe_path(pid).unwrap_or_default();
        let class = class_of(h);
        let key = if let Some(m) = super::apps::MimiApp::from_class(&class) {
            m.key().to_string()
        } else if matches!(class.as_str(), "MimiDraw" | "MimiClip" | "MimiProps") {
            // окна самой Mimi.exe, которые закрепить нельзя: без картинки, видео или программы они пустые
            format!("win:{class}")
        } else if exe.to_lowercase().ends_with("applicationframehost.exe") {
            format!("uwp:{}", title_of(h))
        } else {
            super::apps::exe_key(&exe)
        };
        out.push(Win { hwnd: h as isize, title: title_of(h), key, exe, minimized: unsafe { IsIconic(h) } != 0, class });
    }
    out
}

pub fn foreground_root() -> isize {
    unsafe {
        let f = GetForegroundWindow();
        if f.is_null() { return 0; }
        GetAncestor(f, GA_ROOTOWNER) as isize
    }
}

pub fn activate(h: isize) {
    let h = h as HWND;
    unsafe {
        // ответа окна не ждём: зависшая или замороженная программа не ответит, и вместе с ней встала бы вся оболочка.
        // Спрашивать IsHungAppWindow мало: первые пять секунд Windows ещё считает такое окно живым
        if IsIconic(h) != 0 { ShowWindowAsync(h, SW_RESTORE); }
        if SetForegroundWindow(h) == 0 {
            // обход блокировки переднего плана: короткое нажатие Alt
            let mut inp: [INPUT; 2] = std::mem::zeroed();
            inp[0].r#type = INPUT_KEYBOARD;
            inp[0].Anonymous.ki.wVk = VK_MENU;
            inp[1].r#type = INPUT_KEYBOARD;
            inp[1].Anonymous.ki.wVk = VK_MENU;
            inp[1].Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(2, inp.as_ptr(), std::mem::size_of::<INPUT>() as i32);
            SetForegroundWindow(h);
        }
        SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
    }
}

pub fn minimize(h: isize) { unsafe { ShowWindowAsync(h as HWND, SW_MINIMIZE); } }
pub fn close(h: isize) { unsafe { PostMessageW(h as HWND, WM_CLOSE, 0, 0); } }

/// значок окна (для приложений без exe, например UWP)
pub fn window_icon(h: isize) -> Option<crate::icons::Raw> {
    unsafe {
        let mut r: usize = 0;
        SendMessageTimeoutW(h as HWND, WM_GETICON, ICON_BIG as usize, 0, SMTO_ABORTIFHUNG, 100, &mut r);
        if r == 0 { r = GetClassLongPtrW(h as HWND, GCLP_HICON) as usize; }
        if r == 0 { return None; }
        crate::icons::hicon_to_raw(r as HICON)
    }
}

pub fn class_name(h: isize) -> String { class_of(h as HWND) }
pub fn title(h: isize) -> String { title_of(h as HWND) }
#[allow(dead_code)]
pub fn wtext(b: &[u16]) -> String { from_wide(b) }

// ------------------------------------------------------------------ значки для Alt+Tab и Win+Tab

use crate::gfx::Img;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

thread_local! { static ICONS: RefCell<HashMap<isize, Rc<Img>>> = RefCell::new(HashMap::new()); }
static FOUND: std::sync::Mutex<Vec<(isize, crate::icons::Raw)>> = std::sync::Mutex::new(Vec::new());

/// Значок даёт сама программа и может отвечать долго, поэтому спрашиваем в стороне: окно card их не ждёт
pub fn ask_icons(wins: Vec<isize>, card: HWND) {
    ICONS.with(|i| i.borrow_mut().retain(|k, _| wins.contains(k)));
    let h = card as isize;
    std::thread::spawn(move || {
        for w in wins { if let Some(r) = window_icon(w) { if let Ok(mut f) = FOUND.lock() { f.push((w, r)); } } }
        crate::host::redraw(h as HWND);
    });
}

/// значок, если он уже известен
pub fn icon_now(win: isize) -> Option<Rc<Img>> {
    if let Ok(mut f) = FOUND.lock() { for (w, r) in f.drain(..) { if let Some(img) = crate::icons::raw_to_img(r) { ICONS.with(|i| i.borrow_mut().insert(w, Rc::new(img))); } } }
    ICONS.with(|i| i.borrow().get(&win).cloned())
}
