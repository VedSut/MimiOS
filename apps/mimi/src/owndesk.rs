//! Рабочий стол без Проводника: `Mimi.exe --desk`, отдельный процесс с обычными правами.
//!
//! Держит окно рабочего стола под теми же именами, что у Проводника (Progman, Shell_TrayWnd), поэтому своё меню, виджеты,
//! док и значки программ работают с ним как раньше. Сами значки рисует готовое окно Windows (IShellView). Всё, что открыто
//! отсюда, получает обычные права. Оболочка следит за процессом: упал несколько раз — возвращает Проводник.

use crate::shell::focus::desk;
use crate::util::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::core::{implement, Interface, GUID, PCWSTR};
use windows::Win32::Foundation::{BOOL, E_NOINTERFACE, E_NOTIMPL, S_FALSE, HWND as WHWND, LPARAM as WLP, LRESULT as WLR, POINTL, RECT as WRECT, WPARAM as WWP};
use windows::Win32::System::Com::{IDataObject, IServiceProvider, IServiceProvider_Impl, IStream, STREAM_SEEK_SET};
use windows::Win32::System::Ole::{IDropTarget, IDropTarget_Impl, DROPEFFECT, DROPEFFECT_NONE, IOleWindow_Impl, OleInitialize, RegisterDragDrop, RevokeDragDrop, OLEMENUGROUPWIDTHS};
use windows::Win32::UI::Controls::TBBUTTON as WTB;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{HMENU as WHMENU, MSG as WMSG};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const TITLE: &str = "MimiDesk";
/// ссылка на окно значков для оболочки: её пишет этот процесс при запуске
const LINK: &str = "DeskView";
/// Проводник запускает автозагрузку не сразу. Уберём его раньше — часть программ не откроется.
/// shortcut: ждём время, а не конец автозагрузки; понадобится точнее — запускать её самим по sys/startup.rs
const SETTLE: f64 = 60.0;

#[link(name = "user32")] extern "system" { fn SetShellWindow(h: HWND) -> i32; }

fn window() -> HWND { unsafe { FindWindowW(wide("Progman").as_ptr(), wide(TITLE).as_ptr()) } }

/// рабочий стол сейчас наш
pub fn here() -> bool { !window().is_null() }

// ------------------------------------------------------------------ сторона оболочки

static BUSY: AtomicBool = AtomicBool::new(false);

/// привести рабочий стол к настройке: при старте оболочки и после её изменения
pub fn sync() {
    if !flag("OwnDesk", false) && !here() || BUSY.swap(true, Ordering::SeqCst) { return; }
    std::thread::spawn(|| {
        com();
        if flag("OwnDesk", false) { keep(); } else { leave(); }
        BUSY.store(false, Ordering::SeqCst);
        // пока меняли, могли передумать
        if flag("OwnDesk", false) != here() && setting("OwnDeskFail").is_none() { shell_cmd("settings"); }
    });
}

/// сменить Проводник и следить, пока настройка включена
fn keep() {
    reg_delete_value(HKCU, MIMI_KEY, "OwnDeskFail");
    settle();
    let mut falls = 0;
    while flag("OwnDesk", false) {
        // жёсткий режим игры сам закрывает и возвращает рабочий стол: не мешаем
        if desk::gone() { std::thread::sleep(Duration::from_secs(2)); continue; }
        if !here() {
            if falls >= 3 || !desk::close_explorer() { return give_up(); }
            let at = std::time::Instant::now();
            let Some(p) = start() else { return give_up() };
            // свой же док узнаёт об этом от нас: у оболочки права выше, и сообщение рабочего стола до неё может не дойти
            unsafe { PostMessageW(FindWindowW(wide("MimiDock").as_ptr(), std::ptr::null()), RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), 0, 0); }
            // настройку могут выключить, пока он работает
            while flag("OwnDesk", false) && unsafe { WaitForSingleObject(p, 1000) } != WAIT_OBJECT_0 {}
            let mut code = 0;
            unsafe { GetExitCodeProcess(p, &mut code); CloseHandle(p); }
            // работал долго — сбой случайный, счёт заново
            falls = if at.elapsed() > Duration::from_secs(120) { 1 } else { falls + 1 };
            if !flag("OwnDesk", false) { break; }
            log(&format!("own desk: closed ({code:x}), starting again"));
            // после сбоя Windows сама запускает Проводник. Не дождаться — и рабочих столов стало бы два
            if code != 1 { for _ in 0..150 { if explorer_age().is_some() { break; } std::thread::sleep(Duration::from_millis(100)); } settle(); }
        } else { std::thread::sleep(Duration::from_secs(2)); }
    }
    leave();
}

/// дать Проводнику доработать запуск
fn settle() { while flag("OwnDesk", false) && !here() && explorer_age().is_some_and(|a| a < SETTLE) { std::thread::sleep(Duration::from_secs(1)); } }

/// запустить с обычными правами и дождаться окна
fn start() -> Option<HANDLE> {
    let exe = mimi_exe().to_string_lossy().to_string();
    let p = if is_admin() { spawn_user(&exe, "--desk", None, false)? } else {
        use std::os::windows::io::IntoRawHandle;
        std::process::Command::new(&exe).arg("--desk").spawn().ok()?.into_raw_handle() as HANDLE
    };
    for _ in 0..100 {
        if here() { return Some(p); }
        if unsafe { WaitForSingleObject(p, 100) } == WAIT_OBJECT_0 { break; }
    }
    unsafe { TerminateProcess(p, 1); CloseHandle(p); }
    None
}

fn give_up() {
    log("own desk: failed, Explorer is back");
    set_flag("OwnDesk", false);
    set_setting("OwnDeskFail", "1");
    leave();
    shell_cmd("say:Свой рабочий стол не удержался. Вернула Проводник.");
}

fn leave() {
    let h = window();
    if !h.is_null() {
        unsafe { PostMessageW(h, WM_CLOSE, 0, 0); }
        for _ in 0..50 { if !here() { break; } std::thread::sleep(Duration::from_millis(100)); }
    }
    desk::on();
}

/// сколько секунд работает Проводник
fn explorer_age() -> Option<f64> {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetShellWindow(), &mut pid);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if pid == 0 || h.is_null() { return None; }
        let mut t: [FILETIME; 5] = std::mem::zeroed();
        let ok = GetProcessTimes(h, &mut t[0], &mut t[1], &mut t[2], &mut t[3]) != 0;
        CloseHandle(h);
        windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut t[4]);
        let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        ok.then(|| n(&t[4]).saturating_sub(n(&t[0])) as f64 / 1e7)
    }
}

/// окно значков нашего рабочего стола из другого процесса
pub fn view() -> Option<IShellView> {
    if !here() { return None; }
    let b = reg_bin(HKCU, MIMI_KEY, LINK)?;
    unsafe { windows::Win32::System::Com::Marshal::CoUnmarshalInterface::<_, IShellView>(&SHCreateMemStream(Some(&b))?).ok() }
}

// ------------------------------------------------------------------ сам рабочий стол

/// хозяин окна значков: Windows спрашивает у него, где оно живёт и как открывать папки
#[implement(IShellBrowser, IServiceProvider, ICommDlgBrowser)]
struct Browser { main: isize }

impl IOleWindow_Impl for Browser_Impl {
    fn GetWindow(&self) -> windows::core::Result<WHWND> { Ok(WHWND(self.main as _)) }
    fn ContextSensitiveHelp(&self, _: BOOL) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
}
impl IShellBrowser_Impl for Browser_Impl {
    fn InsertMenusSB(&self, _: WHMENU, _: *mut OLEMENUGROUPWIDTHS) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
    fn SetMenuSB(&self, _: WHMENU, _: isize, _: WHWND) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
    fn RemoveMenusSB(&self, _: WHMENU) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
    fn SetStatusTextSB(&self, _: &PCWSTR) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
    fn EnableModelessSB(&self, _: BOOL) -> windows::core::Result<()> { Ok(()) }
    fn TranslateAcceleratorSB(&self, _: *const WMSG, _: u16) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
    fn BrowseObject(&self, pidl: *const ITEMIDLIST, _: u32) -> windows::core::Result<()> {
        let path = name_of(pidl)?;
        if std::path::Path::new(&path).is_dir() { spawn_mimi(&["--files", &path]); } else { shell_open(&path, None, None, None); }
        Ok(())
    }
    /// место значков: отдельно от Проводника, чтобы не испортить его раскладку
    fn GetViewStateStream(&self, mode: u32) -> windows::core::Result<IStream> {
        let (k, n) = (wide(&format!(r"{MIMI_KEY}\Desk")), wide("View"));
        unsafe { SHOpenRegStream2W(windows::Win32::System::Registry::HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), mode) }.ok_or_else(|| E_NOTIMPL.into())
    }
    fn GetControlWindow(&self, _: u32) -> windows::core::Result<WHWND> { Err(E_NOTIMPL.into()) }
    fn SendControlMsg(&self, _: u32, _: u32, _: WWP, _: WLP, _: *mut WLR) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
    fn QueryActiveShellView(&self) -> windows::core::Result<IShellView> { VIEW.with(|v| v.borrow().clone()).ok_or_else(|| E_NOINTERFACE.into()) }
    fn OnViewWindowActive(&self, _: Option<&IShellView>) -> windows::core::Result<()> { Ok(()) }
    fn SetToolbarItems(&self, _: *const WTB, _: u32, _: u32) -> windows::core::Result<()> { Ok(()) }
}
impl ICommDlgBrowser_Impl for Browser_Impl {
    fn OnDefaultCommand(&self, _: Option<&IShellView>) -> windows::core::Result<()> { Err(S_FALSE.into()) }
    fn OnStateChange(&self, _: Option<&IShellView>, _: u32) -> windows::core::Result<()> { Ok(()) }
    /// какие значки показывать: «Библиотеки», «Панель управления» и прочее Проводник прячет, а окно значков само — нет
    fn IncludeObject(&self, _: Option<&IShellView>, pidl: *const ITEMIDLIST) -> windows::core::Result<()> {
        let hidden = |id: &str| reg_dword(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel", id);
        if name_of(pidl).is_ok_and(|n| !shown(&n, hidden)) { Err(S_FALSE.into()) } else { Ok(()) }
    }
}
/// полное имя; на рабочем столе путь от корня и относительный совпадают
fn name_of(pidl: *const ITEMIDLIST) -> windows::core::Result<String> {
    unsafe {
        let p = SHGetNameFromIDList(pidl, SIGDN_DESKTOPABSOLUTEPARSING)?;
        let s = p.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        Ok(s)
    }
}
/// файлы видны всегда, системные значки — как в «Параметрах значков рабочего стола»: без отметки видна только Корзина
fn shown(name: &str, hidden: impl Fn(&str) -> Option<u32>) -> bool {
    // у личной папки имя — обычный путь
    let me = crate::util::env("USERPROFILE");
    let id = if !me.is_empty() && name.eq_ignore_ascii_case(&me) { "{59031a47-3f72-44a7-89c5-5595fe6b30ee}" } else if let Some(id) = name.strip_prefix("::") { id } else { return true };
    match hidden(id) { Some(v) => v == 0, None => id.eq_ignore_ascii_case("{645FF040-5081-101B-9F08-00AA002F954E}") }
}
impl IServiceProvider_Impl for Browser_Impl {
    fn QueryService(&self, service: *const GUID, riid: *const GUID, out: *mut *mut core::ffi::c_void) -> windows::core::Result<()> {
        unsafe {
            *out = std::ptr::null_mut();
            if *service != SID_STopLevelBrowser && *service != IShellBrowser::IID { return Err(E_NOINTERFACE.into()); }
            BROWSER.with(|b| b.borrow().clone()).ok_or_else(|| windows::core::Error::from(E_NOINTERFACE))?.query(riid, out).ok()
        }
    }
}

thread_local! {
    static VIEW: std::cell::RefCell<Option<IShellView>> = const { std::cell::RefCell::new(None) };
    static BROWSER: std::cell::RefCell<Option<IShellBrowser>> = const { std::cell::RefCell::new(None) };
    static ICONS: std::cell::Cell<HWND> = const { std::cell::Cell::new(std::ptr::null_mut()) };
    static TRAY: std::cell::RefCell<Tray> = const { std::cell::RefCell::new(Tray { rows: Vec::new() }) };
    /// обои по мониторам: место в окне и готовая картинка
    static WALL: std::cell::RefCell<Vec<(RECT, HDC, HBITMAP)>> = const { std::cell::RefCell::new(Vec::new()) };
    static BAR: std::cell::Cell<HWND> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

/// все мониторы вместе
fn whole() -> (i32, i32, i32, i32) {
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) }
}

unsafe fn class(name: &str, f: unsafe extern "system" fn(HWND, u32, usize, isize) -> isize) {
    let n = wide(name);
    let mut wc: WNDCLASSW = std::mem::zeroed();
    // двойной щелчок нужен значкам, а не нам; курсор — обычная стрелка
    wc.lpfnWndProc = Some(f);
    wc.lpszClassName = n.as_ptr();
    wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
    RegisterClassW(&wc);
}
unsafe fn make(class: &str, title: &str, ex: u32, style: u32, r: (i32, i32, i32, i32), parent: HWND) -> HWND {
    CreateWindowExW(ex, wide(class).as_ptr(), wide(title).as_ptr(), style, r.0, r.1, r.2, r.3, parent, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
}

pub fn run() {
    // рабочий стол уже чей-то: второй только помешал бы
    if unsafe { !GetShellWindow().is_null() } { return; }
    if let Err(e) = unsafe { desktop() } { log(&format!("own desk: {e}")); }
    // код 1 — «закрыли нарочно»: при нуле Windows сама запустила бы Проводник, а второй, наш, открыл бы папку
    std::process::exit(1);
}

unsafe fn desktop() -> windows::core::Result<()> {
    windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    OleInitialize(None)?;
    InitCommonControls();
    class("Progman", desk_proc);
    class("Shell_TrayWnd", tray_proc);
    for n in ["TrayNotifyWnd", "SysPager"] { class(n, DefWindowProcW); }
    let main = make("Progman", TITLE, WS_EX_TOOLWINDOW, WS_POPUP | WS_CLIPCHILDREN, whole(), std::ptr::null_mut());
    if main.is_null() { return Err(windows::core::Error::from_win32()); }

    load_wall();

    let browser: IShellBrowser = Browser { main: main as isize }.into();
    BROWSER.with(|b| *b.borrow_mut() = Some(browser.clone()));
    let view: IShellView = SHGetDesktopFolder()?.CreateViewObject(WHWND(main as _))?;
    VIEW.with(|v| *v.borrow_mut() = Some(view.clone()));
    let set = FOLDERSETTINGS { ViewMode: FVM_ICON.0 as u32, fFlags: (FWF_DESKTOP.0 | FWF_TRANSPARENT.0 | FWF_NOCLIENTEDGE.0 | FWF_NOSCROLL.0 | FWF_SNAPTOGRID.0) as u32 };
    let (_, _, w, h) = whole();
    let icons = view.CreateViewWindow(None::<&IShellView>, &set, &browser, &WRECT { left: 0, top: 0, right: w, bottom: h })?;
    ICONS.with(|i| i.set(icons.0 as _));
    view.UIActivate(SVUIA_ACTIVATE_NOFOCUS.0 as u32)?;
    // перетаскивание принимает окно рабочего стола: само окно значков у Windows на это не подписано
    let drop: IDropTarget = Drop { inner: view.cast()? }.into();
    RegisterDragDrop(WHWND(main as _), &drop)?;
    SetWindowSubclass(icons.0 as _, Some(view_proc), 1, 0);
    SetTimer(main, 1, 700, None);
    // подписи без подложки, видны на любых обоях
    let list = FindWindowExW(icons.0 as _, std::ptr::null_mut(), wide("SysListView32").as_ptr(), std::ptr::null());
    for m in [LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR] { SendMessageW(list, m, 0, 0xFFFF_FFFFu32 as isize); }
    SendMessageW(list, LVM_SETTEXTCOLOR, 0, 0x00FF_FFFF);
    publish(&view)?;

    let tray = make("Shell_TrayWnd", "", WS_EX_TOOLWINDOW, WS_POPUP, (0, 0, 0, 0), std::ptr::null_mut());
    let pager = make("SysPager", "", 0, WS_CHILD, (0, 0, 0, 0), make("TrayNotifyWnd", "", 0, WS_CHILD, (0, 0, 0, 0), tray));
    BAR.with(|b| b.set(make("ToolbarWindow32", "", 0, WS_CHILD | TBSTYLE_LIST, (0, 0, 0, 0), pager)));
    SendMessageW(BAR.with(|b| b.get()), TB_BUTTONSTRUCTSIZE, std::mem::size_of::<TBBUTTON>(), 0);
    // программы с пониженными правами тоже показывают значки
    ChangeWindowMessageFilterEx(tray, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
    SetTimer(tray, 1, 5000, None);

    ShowWindow(main, SW_SHOWNOACTIVATE);
    if SetShellWindow(main) == 0 { return Err(windows::core::Error::from_win32()); }
    // программы заново показывают значки, а док — занимает своё место
    SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), 0, 0);

    let mut m: MSG = std::mem::zeroed();
    while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
        // Del, F2, Enter и прочее понимает само окно значков, когда оно в фокусе
        if (WM_KEYFIRST..=WM_KEYLAST).contains(&m.message) && IsChild(main, m.hwnd) != 0 && view.TranslateAccelerator(&m as *const MSG as *const WMSG).0 == 0 { continue; }
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
    Ok(())
}

/// отдать оболочке ссылку на окно значков
unsafe fn publish(v: &IShellView) -> windows::core::Result<()> {
    let st = SHCreateMemStream(None).ok_or_else(|| windows::core::Error::from(E_NOTIMPL))?;
    // 0 — этот же компьютер, 1 — ссылку можно развернуть много раз
    windows::Win32::System::Com::Marshal::CoMarshalInterface(&st, &IShellView::IID, v, 0, None, 1)?;
    st.Seek(0, STREAM_SEEK_SET, None)?;
    let (mut b, mut n) = (vec![0u8; 4096], 0u32);
    st.Read(b.as_mut_ptr() as _, b.len() as u32, Some(&mut n)).ok()?;
    b.truncate(n as usize);
    reg_set_bin(HKCU, MIMI_KEY, LINK, &b);
    Ok(())
}

fn save() { if let Some(v) = VIEW.with(|v| v.borrow().clone()) { let _ = unsafe { v.SaveViewState() }; } }

/// Подготовить обои. Windows сама их без Проводника не рисует
unsafe fn load_wall() {
    for (_, dc, b) in WALL.with(|w| w.take()) { DeleteDC(dc); DeleteObject(b); }
    let (path, o) = (crate::settings::current_wallpaper(), whole());
    if path.is_empty() { return; }
    for m in crate::shell::snip::monitors() {
        let (w, h) = (m.right - m.left, m.bottom - m.top);
        let pic = match crate::wall::sky::picture(&path, w as u32, h as u32) { Ok(p) => p, Err(e) => { log(&format!("own desk wallpaper: {e}")); return; } };
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        let (dc, mut bits) = (CreateCompatibleDC(std::ptr::null_mut()), std::ptr::null_mut());
        let b = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if bits.is_null() { DeleteDC(dc); return; }
        SelectObject(dc, b);
        let _ = pic.CopyPixels(std::ptr::null(), w as u32 * 4, std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize));
        WALL.with(|v| v.borrow_mut().push((RECT { left: m.left - o.0, top: m.top - o.1, right: m.right - o.0, bottom: m.bottom - o.1 }, dc, b)));
    }
}

unsafe extern "system" fn desk_proc(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_ERASEBKGND => {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(h, &mut r);
            FillRect(wp as _, &r, (COLOR_BACKGROUND + 1) as usize as HBRUSH);
            WALL.with(|v| for (r, dc, _) in v.borrow().iter() { BitBlt(wp as _, r.left, r.top, r.right - r.left, r.bottom - r.top, *dc, 0, 0, SRCCOPY); });
            return 1;
        }
        WM_DISPLAYCHANGE => { SEEN.with(|s| s.take()); load_wall(); let r = whole(); SetWindowPos(h, std::ptr::null_mut(), r.0, r.1, r.2, r.3, SWP_NOZORDER | SWP_NOACTIVATE); }
        WM_SIZE => { SetWindowPos(ICONS.with(|i| i.get()), std::ptr::null_mut(), 0, 0, (lp & 0xFFFF) as i32, (lp >> 16 & 0xFFFF) as i32, SWP_NOZORDER | SWP_NOACTIVATE); }
        WM_SETTINGCHANGE => {
            if wp == SPI_SETDESKWALLPAPER as usize { load_wall(); RedrawWindow(h, std::ptr::null(), std::ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN); }
            let i = ICONS.with(|i| i.get());
            if !i.is_null() { SendMessageW(i, msg, wp, lp); }
        }
        WM_TIMER => { tick(); return 0; }
        WM_SETFOCUS => { SetFocus(ICONS.with(|i| i.get())); return 0; }
        WM_WINDOWPOSCHANGING => { let p = &mut *(lp as *mut WINDOWPOS); if p.flags & SWP_NOZORDER == 0 { p.hwndInsertAfter = HWND_BOTTOM; } }
        WM_ENDSESSION if wp != 0 => save(),
        WM_CLOSE => { save(); let _ = RevokeDragDrop(WHWND(h as _)); DestroyWindow(h); return 0; }
        WM_DESTROY => { reg_delete_value(HKCU, MIMI_KEY, LINK); PostQuitMessage(0); return 0; }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

// ------------------------------------------------------------------ места значков
// Свои места значков Windows разрешает только Проводнику: перенос, запоминание и возврат — наши.

type Spot = (i32, i32);

thread_local! {
    /// откуда тянут значок этого стола: Windows ведёт перетаскивание прямо внутри LVN_BEGINDRAG
    static DRAG: std::cell::Cell<Option<Spot>> = const { std::cell::Cell::new(None) };
    /// что было на столе в прошлый раз и сколько раз подряд число значков не менялось
    static SEEN: std::cell::RefCell<(Vec<Spot>, u32)> = const { std::cell::RefCell::new((Vec::new(), 0)) };
}

fn list() -> HWND { unsafe { FindWindowExW(ICONS.with(|i| i.get()), std::ptr::null_mut(), wide("SysListView32").as_ptr(), std::ptr::null()) } }
fn ask_list(m: u32, w: usize, l: isize) -> isize { unsafe { SendMessageW(list(), m, w, l) } }
fn spots() -> Vec<Spot> {
    (0..ask_list(LVM_GETITEMCOUNT, 0, 0).max(0) as usize).map(|i| { let mut p = POINT { x: 0, y: 0 }; ask_list(LVM_GETITEMPOSITION, i, &mut p as *mut POINT as isize); (p.x, p.y) }).collect()
}
fn put(i: usize, p: Spot) { let p = POINT { x: p.0, y: p.1 }; ask_list(LVM_SETITEMPOSITION32, i, &p as *const POINT as isize); }
/// клетка сетки и рабочие области экранов в точках окна значков; первой — та, где точка `at`
fn grid(at: Spot) -> (Spot, Vec<[i32; 4]>) {
    let (n, o) = (ask_list(LVM_GETITEMSPACING, 0, 0), whole());
    let first = unsafe { MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut v: Vec<_> = crate::shell::snip::monitors().iter().map(|r| unsafe {
        let h = MonitorFromRect(r, MONITOR_DEFAULTTOPRIMARY);
        let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        GetMonitorInfoW(h, &mut m);
        (h != first, [m.rcWork.left - o.0, m.rcWork.top - o.1, m.rcWork.right - o.0, m.rcWork.bottom - o.1])
    }).collect();
    v.sort_by_key(|x| x.0);
    (((n & 0xFFFF).max(1) as i32, (n >> 16 & 0xFFFF).max(1) as i32), v.into_iter().map(|x| x.1).collect())
}
/// клетки, которые целиком на экране: первая и сколько их
fn cells(cell: Spot, a: [i32; 4]) -> (Spot, Spot) {
    let from = (-(-a[0]).div_euclid(cell.0), -(-a[1]).div_euclid(cell.1));
    (from, ((a[2].div_euclid(cell.0) - from.0).max(1), (a[3].div_euclid(cell.1) - from.1).max(1)))
}
fn names(n: usize) -> Vec<String> {
    let Some(v) = VIEW.with(|v| v.borrow().clone()).and_then(|v| v.cast::<IFolderView>().ok()) else { return Vec::new() };
    (0..n as i32).map(|i| unsafe {
        let Ok(p) = v.Item(i) else { return String::new() };
        let s = name_of(p).unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(p as _));
        s
    }).collect()
}

/// Где стоять значкам: у знакомых прежнее место, остальные там, где есть, а если занято или это не первый экран — в свободной клетке первого
fn arrange(saved: &std::collections::HashMap<String, Spot>, now: &[(String, Spot)], cell: Spot, areas: &[[i32; 4]]) -> Vec<Spot> {
    let at = |p: Spot| (p.0.div_euclid(cell.0), p.1.div_euclid(cell.1));
    let inside = |p: Spot, a: &[i32; 4]| p.0 >= a[0] && p.1 >= a[1] && p.0 < a[2] && p.1 < a[3];
    let known: Vec<Option<Spot>> = now.iter().map(|(n, _)| saved.get(n).copied().filter(|p| areas.iter().any(|a| inside(*p, a)))).collect();
    let mut taken: std::collections::HashSet<Spot> = known.iter().flatten().map(|p| at(*p)).collect();
    let Some(first) = areas.first() else { return now.iter().map(|x| x.1).collect() };
    let (from, n) = cells(cell, *first);
    now.iter().zip(known).map(|((_, p), k)| k.unwrap_or_else(|| {
        if inside(*p, first) && taken.insert(at(*p)) { return *p; }
        let free = (0..n.0 * n.1).map(|i| (from.0 + i / n.1, from.1 + i % n.1)).find(|c| !taken.contains(c));
        free.map(|c| { taken.insert(c); (c.0 * cell.0, c.1 * cell.1) }).unwrap_or(*p)
    })).collect()
}

/// места хранятся от угла главного экрана: он не сдвигается, когда другой экран отключают
fn read_spots() -> std::collections::HashMap<String, Spot> {
    reg_str(HKCU, &format!(r"{MIMI_KEY}\Desk"), "Spots").unwrap_or_default().lines()
        .filter_map(|l| { let mut p = l.splitn(3, '|'); Some(((p.next()?.parse().ok()?, p.next()?.parse().ok()?), p.next()?.to_string())) }).map(|(p, n): (Spot, _)| (n, (p.0 - whole().0, p.1 - whole().1))).collect()
}

/// Следить за местами. Поменялось число значков — вернуть знакомые на места; поменялись только места или имена — запомнить
fn tick() {
    let now = spots();
    let (same, still, moved) = SEEN.with(|s| {
        let mut s = s.borrow_mut();
        let same = s.0.len() == now.len();
        let moved = s.0 != now;
        s.1 = if same { s.1 + 1 } else { 0 };
        s.0 = now.clone();
        (same, s.1, moved)
    });
    // список после запуска и обновления заполняется не сразу. Имена читаются реже: переименование мест не меняет
    if now.is_empty() || !same || still > 1 && !moved && still % 10 != 0 { return; }
    let who = names(now.len());
    let auto = VIEW.with(|v| v.borrow().clone()).and_then(|v| v.cast::<IFolderView2>().ok()).and_then(|v| unsafe { v.GetCurrentFolderFlags().ok() }).is_some_and(|f| f & FWF_AUTOARRANGE.0 as u32 != 0);
    if still == 1 && !auto {
        let (cell, areas) = grid((0, 0));
        let was: Vec<(String, Spot)> = who.iter().cloned().zip(now.iter().copied()).collect();
        for (i, p) in arrange(&read_spots(), &was, cell, &areas).into_iter().enumerate() { if p != now[i] { put(i, p); } }
        SEEN.with(|s| s.borrow_mut().0 = spots());
    }
    let mut all = read_spots();
    // значок мог ещё не появиться в списке: его место не забываем, пока цел сам файл
    all.retain(|n, _| !who.contains(n) && (n.starts_with("::") || file_exists(n)));
    all.extend(who.into_iter().zip(spots()));
    let mut t: Vec<String> = all.iter().map(|(n, p)| format!("{}|{}|{n}", p.0 + whole().0, p.1 + whole().1)).collect();
    t.sort();
    let (key, t) = (format!(r"{MIMI_KEY}\Desk"), t.join("\n"));
    if reg_str(HKCU, &key, "Spots").as_deref() != Some(&t) { reg_set_str(HKCU, &key, "Spots", &t); }
}

unsafe extern "system" fn view_proc(h: HWND, msg: u32, wp: usize, lp: isize, _: usize, _: usize) -> isize {
    if msg != WM_NOTIFY || !matches!((*(lp as *const NMHDR)).code, LVN_BEGINDRAG | LVN_BEGINRDRAG) { return DefSubclassProc(h, msg, wp, lp); }
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    // щелчок был в точке ptAction, мышь успела уйти дальше
    let n = &*(lp as *const NMLISTVIEW);
    let mut from = n.ptAction;
    ClientToScreen(n.hdr.hwndFrom, &mut from);
    if from.x == 0 && from.y == 0 { from = p; }
    DRAG.with(|d| d.set(Some((from.x, from.y))));
    let r = DefSubclassProc(h, msg, wp, lp);
    DRAG.with(|d| d.set(None));
    r
}

/// Приёмник перетаскивания: свои значки переставляет, остальное отдаёт Windows
#[implement(IDropTarget)]
struct Drop { inner: IDropTarget }
impl IDropTarget_Impl for Drop_Impl {
    fn DragEnter(&self, d: Option<&IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> { unsafe { self.inner.DragEnter(d, k, *p, e) } }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> { unsafe { self.inner.DragOver(k, *p, e) } }
    fn DragLeave(&self) -> windows::core::Result<()> { unsafe { self.inner.DragLeave() } }
    fn Drop(&self, d: Option<&IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
        let from = DRAG.with(|d| d.get());
        // Ctrl, Shift, Alt и правая кнопка — копия, перенос, ярлык и меню: их делает Windows
        let plain = k.0 & (0x0002 | 0x0004 | 0x0008 | 0x0020) == 0;
        if let (Some(from), true) = (from, plain && over(p.x, p.y)) {
            unsafe {
                self.inner.DragLeave()?;
                // «ничего не сделано»: иначе Windows удалила бы «перенесённые» файлы
                *e = DROPEFFECT_NONE;
            }
            shift((p.x, p.y), p.x - from.0, p.y - from.1);
            return Ok(());
        }
        unsafe { self.inner.Drop(d, k, *p, e) }
    }
}

/// под мышью пусто или сам перетаскиваемый значок
fn over(x: i32, y: i32) -> bool {
    let mut h: LVHITTESTINFO = unsafe { std::mem::zeroed() };
    h.pt = POINT { x, y };
    unsafe { ScreenToClient(list(), &mut h.pt); }
    let i = ask_list(LVM_HITTEST, 0, &mut h as *mut LVHITTESTINFO as isize);
    i < 0 || ask_list(LVM_GETITEMSTATE, i as usize, LVIS_SELECTED as isize) != 0
}

/// переставить выбранные значки; занятая клетка не перекрывается
fn shift(to: Spot, dx: i32, dy: i32) {
    let now = spots();
    let on: Vec<bool> = (0..now.len()).map(|i| ask_list(LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) != 0).collect();
    let (cell, areas) = grid(to);
    let Some((from, n)) = areas.first().map(|a| cells(cell, *a)) else { return };
    let stay = (0..now.len()).filter(|i| !on[*i]).map(|i| (i.to_string(), now[i])).collect();
    // половина клетки: значок встаёт туда, где видна его большая часть
    let snap = |p: i32, cell: i32, from: i32, n: i32| (p + cell / 2).div_euclid(cell).clamp(from, from + n - 1) * cell;
    let want: Vec<(String, Spot)> = (0..now.len()).map(|i| (i.to_string(), (snap(now[i].0 + dx, cell.0, from.0, n.0), snap(now[i].1 + dy, cell.1, from.1, n.1)))).collect();
    for (i, p) in arrange(&stay, &want, cell, &areas).into_iter().enumerate() { if on[i] { put(i, p); } }
}

// ------------------------------------------------------------------ значки программ

/// Кнопка области уведомлений в том виде, в каком её читает shell/tray.rs (и чужие программы) у Проводника
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Row { owner: isize, uid: u32, msg: u32, state: u32, version: u32, icon: isize, spare: isize }

#[derive(Clone, PartialEq, Debug, Default)]
struct Cell { row: Row, guid: [u8; 16], tip: Vec<u16> }

struct Tray { rows: Vec<Box<Cell>> }

/// просьба программы (Shell_NotifyIcon): в ней 32-битная запись NOTIFYICONDATA, даже от 64-битных программ
#[derive(Debug, Default)]
struct Ask { what: u32, flags: u32, cell: Cell, info: String, title: String }

fn ask(b: &[u8]) -> Option<Ask> {
    let u = |i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    if u(0)? != 0x3475_3423 { return None; }
    // дальше запись самой программы; старые короче, недостающее — нули
    let mut n = [0u8; 956];
    let size = (u(8)? as usize).min(n.len()).min(b.len() - 8);
    n[..size].copy_from_slice(&b[8..8 + size]);
    let u = |i: usize| u32::from_le_bytes([n[i], n[i + 1], n[i + 2], n[i + 3]]);
    let text = |i: usize, len: usize| -> Vec<u16> { n[i..i + len * 2].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect() };
    let handle = |i: usize| u(i) as i32 as isize;
    let (state, mask) = (u(280), u(284));
    Some(Ask {
        what: u32::from_le_bytes([b[4], b[5], b[6], b[7]]), flags: u(12),
        cell: Cell { row: Row { owner: handle(4), uid: u(8), msg: u(16), state: state & mask, version: u(800), icon: handle(20), spare: mask as isize }, guid: n[936..952].try_into().ok()?, tip: text(24, if size < 280 { 64 } else { 128 }) },
        info: String::from_utf16_lossy(&text(288, 256)), title: String::from_utf16_lossy(&text(804, 64)),
    })
}

impl Tray {
    /// исполнить просьбу; значок программы копируем: она вправе удалить свой сразу после ответа
    fn take(&mut self, a: &Ask, copy: impl Fn(isize) -> isize, free: impl Fn(isize)) -> bool {
        let g = a.flags & 0x20 != 0;
        let at = self.rows.iter().position(|c| if g { c.guid == a.cell.guid } else { c.row.owner == a.cell.row.owner && c.row.uid == a.cell.row.uid });
        let i = match (a.what, at) {
            (0, None) => {
                self.rows.push(Box::new(Cell { row: Row { owner: a.cell.row.owner, uid: a.cell.row.uid, ..Default::default() }, guid: if g { a.cell.guid } else { [0; 16] }, tip: Vec::new() }));
                self.rows.len() - 1
            }
            (1, Some(i)) => i,
            (2, Some(i)) => { let c = self.rows.remove(i); if c.row.icon != 0 { free(c.row.icon); } return true; }
            (3, Some(_)) => return true,
            (4, Some(i)) => { self.rows[i].row.version = a.cell.row.version; return true; }
            _ => return false,
        };
        let c = &mut self.rows[i];
        if a.flags & 1 != 0 { c.row.msg = a.cell.row.msg; }
        if a.flags & 2 != 0 { let old = std::mem::replace(&mut c.row.icon, if a.cell.row.icon != 0 { copy(a.cell.row.icon) } else { 0 }); if old != 0 { free(old); } }
        if a.flags & 4 != 0 { c.tip = a.cell.tip.clone(); }
        if a.flags & 8 != 0 { let mask = a.cell.row.spare as u32; c.row.state = c.row.state & !mask | a.cell.row.state; }
        true
    }
}

/// переложить список в панель, которую читает док
fn show_tray(t: &Tray) {
    let bar = BAR.with(|b| b.get());
    unsafe {
        while SendMessageW(bar, TB_DELETEBUTTON, 0, 0) != 0 {}
        for (i, c) in t.rows.iter().enumerate() {
            let tip: Vec<u16> = c.tip.iter().copied().chain([0]).collect();
            let mut b: TBBUTTON = std::mem::zeroed();
            b.idCommand = i as i32;
            // 1 — скрыт самой программой
            b.fsState = (TBSTATE_ENABLED | if c.row.state & 1 != 0 { TBSTATE_HIDDEN } else { 0 }) as u8;
            b.dwData = &c.row as *const Row as usize;
            b.iString = tip.as_ptr() as isize;
            SendMessageW(bar, TB_ADDBUTTONSW, 1, &b as *const TBBUTTON as isize);
        }
    }
}

unsafe extern "system" fn tray_proc(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_COPYDATA => {
            let d = &*(lp as *const COPYDATASTRUCT);
            // 1 — значок; 0 и 3 — место панели задач и значка на экране, у нас их нет
            if d.dwData != 1 || d.lpData.is_null() { return 0; }
            let Some(a) = ask(std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize)) else { return 0 };
            let ok = TRAY.with(|t| {
                let mut t = t.borrow_mut();
                let ok = t.take(&a, |i| CopyIcon(i as _) as isize, |i| { DestroyIcon(i as _); });
                if ok { show_tray(&t); }
                ok
            });
            if ok && a.what < 2 && a.flags & 0x10 != 0 && !a.info.is_empty() { std::thread::spawn(move || notify(&a.title, &a.info, "", None)); }
            return ok as isize;
        }
        // программа закрылась и не убрала значок
        WM_TIMER => TRAY.with(|t| {
            let mut t = t.borrow_mut();
            let n = t.rows.len();
            t.rows.retain(|c| { let live = IsWindow(c.row.owner as HWND) != 0; if !live && c.row.icon != 0 { DestroyIcon(c.row.icon as _); } live });
            if t.rows.len() != n { show_tray(&t); }
        }),
        // панель задач всегда спрятана: док показывает значки сам
        WM_WINDOWPOSCHANGING => { let p = &mut *(lp as *mut WINDOWPOS); p.flags &= !SWP_SHOWWINDOW; }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(what: u32, uid: u32, flags: u32, icon: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |i: usize, v: u32| b[i..i + 4].copy_from_slice(&v.to_le_bytes());
        for (i, v) in [(0, 0x3475_3423), (4, what), (8, 956), (12, 0x10204), (16, uid), (20, flags), (24, 0x8001), (28, icon)] { put(i, v); }
        for (i, c) in tip.encode_utf16().enumerate() { b[32 + i * 2..34 + i * 2].copy_from_slice(&c.to_le_bytes()); }
        b
    }

    #[test]
    fn tray_icons() {
        assert_eq!((std::mem::size_of::<Row>(), std::mem::offset_of!(Row, msg), std::mem::offset_of!(Row, icon)), (40, 12, 24));
        let freed = std::cell::RefCell::new(Vec::new());
        let mut t = Tray { rows: Vec::new() };
        let mut go = |b: Vec<u8>| { let ok = t.take(&ask(&b).unwrap(), |i| i + 100, |i| freed.borrow_mut().push(i)); (ok, t.rows.iter().map(|c| (c.row.uid, c.row.icon, String::from_utf16_lossy(&c.tip))).collect::<Vec<_>>()) };
        // менять и удалять нечего; дважды один и тот же не добавляется
        assert!(!go(packet(1, 7, 7, 5, "a")).0 && !go(packet(2, 7, 0, 0, "")).0);
        assert_eq!(go(packet(0, 7, 7, 5, "Дискорд")), (true, vec![(7, 105, "Дискорд".into())]));
        assert!(!go(packet(0, 7, 7, 5, "x")).0);
        // меняется только то, что отмечено
        assert_eq!(go(packet(1, 7, 2, 6, "не менять")).1, [(7, 106, "Дискорд".into())]);
        assert_eq!(go(packet(1, 7, 4, 9, "Звонок")).1, [(7, 106, "Звонок".into())]);
        go(packet(0, 8, 7, 1, "b"));
        assert_eq!(go(packet(2, 7, 0, 0, "")).1, [(8, 101, "b".into())]);
        assert_eq!(*freed.borrow(), [105, 106]);
    }

    #[test]
    fn system_icons() {
        let bin = "::{645FF040-5081-101B-9F08-00AA002F954E}";
        let pc = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
        assert!(shown(r"C:\Users\a\Desktop\b.lnk", |_| Some(1)) && shown(bin, |_| None) && !shown(pc, |_| None));
        let me = crate::util::env("USERPROFILE");
        assert!(!shown(&me, |_| None) && shown(&me, |_| Some(0)));
        assert!(!shown(bin, |_| Some(1)) && shown(pc, |_| Some(0)));
    }

    #[test]
    fn icons_keep_their_places() {
        let (cell, area) = ((75, 98), [[0, 0, 300, 300]]);
        let item = |n: &str, p| (n.to_string(), p);
        let saved = [("a".to_string(), (150, 98)), ("far".to_string(), (4000, 0))].into();
        // знакомый — на место; невидимое место не годится; новый не встаёт поверх знакомого
        let v = arrange(&saved, &[item("a", (0, 0)), item("far", (0, 98)), item("new", (152, 100))], cell, &area);
        assert_eq!(v, [(150, 98), (0, 98), (0, 0)]);
        // места кончились: остаётся где был
        let full: Vec<_> = (0..13).map(|i| item(&i.to_string(), (0, 0))).collect();
        assert_eq!(arrange(&Default::default(), &full, cell, &area)[12], (0, 0));
        // второй экран слева и ниже: знакомый остаётся на нём, новый оттуда переезжает на главный, в целую клетку
        let two = [[1000, 0, 1400, 300], [0, 100, 1000, 300]];
        let saved = [("a".to_string(), (80, 120))].into();
        assert_eq!(arrange(&saved, &[item("a", (0, 0)), item("new", (0, 0))], cell, &two), [(80, 120), (1050, 0)]);
    }

    #[test]
    fn broken_packets() {
        for n in [0, 4, 11] { assert!(ask(&packet(0, 1, 7, 1, "a")[..n]).is_none()); }
        assert!(ask(&[1u8; 964]).is_none());
        // запись заявила больше, чем прислала
        let mut b = packet(0, 1, 7, 1, "a");
        b.truncate(60);
        assert_eq!(ask(&b).unwrap().cell.row.uid, 1);
    }
}
