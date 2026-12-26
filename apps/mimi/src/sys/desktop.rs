//! Рабочий стол Проводника для своего меню по правой кнопке: что под курсором, выделение,
//! размер значков, сортировка, команды над файлами. Всё через окно рабочего стола в explorer.exe.

use crate::util::*;
use windows::core::{Interface, GUID, PCWSTR, PWSTR, VARIANT};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::Shell::*;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// список значков рабочего стола (SysListView32 внутри SHELLDLL_DefView)
pub fn listview() -> Option<(HWND, HWND)> {
    unsafe {
        let find_in = |top: HWND| -> Option<(HWND, HWND)> {
            let dv = FindWindowExW(top, std::ptr::null_mut(), wide("SHELLDLL_DefView").as_ptr(), std::ptr::null());
            if dv.is_null() { return None; }
            let lv = FindWindowExW(dv, std::ptr::null_mut(), wide("SysListView32").as_ptr(), std::ptr::null());
            if lv.is_null() { None } else { Some((lv, dv)) }
        };
        let pm = FindWindowW(wide("Progman").as_ptr(), std::ptr::null());
        if !pm.is_null() { if let Some(r) = find_in(pm) { return Some(r); } }
        // при смене обоев слайд-шоу Проводник переносит значки в одно из окон WorkerW
        let mut w: HWND = std::ptr::null_mut();
        loop {
            w = FindWindowExW(std::ptr::null_mut(), w, wide("WorkerW").as_ptr(), std::ptr::null());
            if w.is_null() { return None; }
            if let Some(r) = find_in(w) { return Some(r); }
        }
    }
}

/// окно WorkerW, куда Проводник перенёс значки; None — они, как обычно, в Progman
fn raised() -> Option<HWND> {
    let top = unsafe { GetAncestor(listview()?.1, GA_ROOT) };
    crate::shell::hook::class_is(top, "WorkerW").then_some(top)
}

/// За каким окном встать, чтобы оказаться под всеми окнами, но над значками: под слоем значков окно не увидит мыши
pub fn bottom(me: HWND) -> HWND {
    let Some(mut h) = raised() else { return HWND_BOTTOM };
    unsafe {
        loop {
            h = GetWindow(h, GW_HWNDPREV);
            if h.is_null() { return HWND_TOP; }
            if h != me { return h; }
        }
    }
}

/// окно оказалось под слоем значков
pub fn sunk(me: HWND) -> bool {
    let Some(mut h) = raised() else { return false };
    unsafe { while !h.is_null() { h = GetWindow(h, GW_HWNDNEXT); if h == me { return true; } } }
    false
}

/// Слой между обычной картинкой и значками. Проводник создаёт его, когда готовится плавно сменить обои; просим о том же
pub fn wall_layer() -> Option<HWND> {
    unsafe {
        let pm = FindWindowW(wide("Progman").as_ptr(), std::ptr::null());
        if pm.is_null() { return None; }
        for l in [0, 1] { SendMessageTimeoutW(pm, 0x052C, 0xD, l, SMTO_ABORTIFHUNG, 1000, std::ptr::null_mut()); }
        let h = FindWindowExW(std::ptr::null_mut(), raised()?, wide("WorkerW").as_ptr(), std::ptr::null());
        (!h.is_null()).then_some(h)
    }
}

/// индекс значка под точкой экрана или -1 (пустое место)
pub fn hit(lv: HWND, sx: i32, sy: i32) -> i32 {
    use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
    use windows_sys::Win32::System::Memory::*;
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let mut pt = POINT { x: sx, y: sy };
        ScreenToClient(lv, &mut pt);
        let mut pid = 0u32;
        GetWindowThreadProcessId(lv, &mut pid);
        let hp = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, pid);
        if hp.is_null() { return -1; }
        // LVHITTESTINFO живёт в памяти explorer.exe: туда пишем точку, оттуда читаем ответ
        let mem = VirtualAllocEx(hp, std::ptr::null(), 64, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        let mut res = -1i32;
        if !mem.is_null() {
            let info: [i32; 6] = [pt.x, pt.y, 0, -1, 0, 0];
            if WriteProcessMemory(hp, mem, info.as_ptr() as _, 24, std::ptr::null_mut()) != 0 {
                let mut r: usize = usize::MAX;
                // LVM_HITTEST
                if SendMessageTimeoutW(lv, 0x1000 + 18, 0, mem as isize, SMTO_ABORTIFHUNG, 400, &mut r) != 0 { res = r as isize as i32; }
                let mut back = [0i32; 6];
                if res >= 0 && ReadProcessMemory(hp, mem, back.as_mut_ptr() as _, 24, std::ptr::null_mut()) != 0 && back[2] & 0x0E == 0 { res = -1; }
            }
            VirtualFreeEx(hp, mem, 0, MEM_RELEASE);
        }
        CloseHandle(hp);
        res
    }
}

pub struct Desk { pub view: IShellView, pub fv: IFolderView2 }

pub const SORT_NAME: u32 = 10;
pub const SORT_SIZE: u32 = 12;
pub const SORT_TYPE: u32 = 4;
pub const SORT_DATE: u32 = 14;
const FMTID_STORAGE: GUID = GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac);

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl { fn drop(&mut self) { if !self.0.is_null() { unsafe { CoTaskMemFree(Some(self.0 as _)); } } } }

fn pwstr(p: PWSTR) -> String {
    if p.is_null() { return String::new(); }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as _)); }
    s
}

impl Desk {
    /// окно рабочего стола Проводника; None — Проводник не запущен
    pub fn open() -> Option<Desk> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let sw: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
            let loc = VARIANT::from(CSIDL_DESKTOP as i32);
            let root = VARIANT::default();
            let mut hw = 0i32;
            let disp = sw.FindWindowSW(&loc, &root, SWC_DESKTOP, &mut hw, SWFO_NEEDDISPATCH).ok()?;
            let sp: IServiceProvider = disp.cast().ok()?;
            let br: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser).ok()?;
            let view = br.QueryActiveShellView().ok()?;
            let fv: IFolderView2 = view.cast().ok()?;
            Some(Desk { view, fv })
        }
    }

    /// путь для разбора: файл — полный путь, «Корзина» и «Этот компьютер» — ::{GUID}
    pub fn path_of(&self, index: i32) -> String {
        unsafe {
            let Ok(it) = self.fv.GetItem::<IShellItem>(index) else { return String::new() };
            it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).map(pwstr).unwrap_or_default()
        }
    }

    pub fn is_selected(&self, index: i32) -> bool {
        unsafe {
            let Ok(p) = self.fv.Item(index) else { return false };
            let p = Pidl(p);
            self.fv.GetSelectionState(p.0).map(|s| s & SVSI_SELECT.0 as u32 != 0).unwrap_or(false)
        }
    }

    pub fn select_only(&self, index: i32) {
        unsafe { let _ = self.fv.SelectItem(index, (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0) as u32); }
    }

    pub fn select_none(&self) { unsafe { let _ = self.view.SelectItem(std::ptr::null(), SVSI_DESELECTOTHERS.0 as u32); } }

    /// выбранные значки: пути для разбора
    pub fn selection(&self) -> Vec<String> {
        let mut v = Vec::new();
        unsafe {
            let Ok(arr) = self.fv.Items::<IShellItemArray>(SVGIO_SELECTION) else { return v };
            for i in 0..arr.GetCount().unwrap_or(0) {
                if let Ok(it) = arr.GetItemAt(i) {
                    if let Ok(n) = it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) { v.push(pwstr(n)); }
                }
            }
        }
        v
    }

    /// команда над выбранными значками, выполняет сам Проводник; None — команда по умолчанию («Открыть»)
    pub fn invoke(&self, verb: Option<&str>) -> bool {
        unsafe {
            let c = verb.map(|v| std::ffi::CString::new(v).unwrap_or_default());
            let p = c.as_ref().map(|c| windows::core::PCSTR(c.as_ptr() as *const u8)).unwrap_or(windows::core::PCSTR::null());
            self.fv.InvokeVerbOnSelection(p).is_ok()
        }
    }

    /// полное меню Windows для выбранных значков (в своём процессе, чтобы меню и его подменю работали как обычно)
    pub fn selection_menu(&self, owner: HWND) -> Option<IContextMenu> {
        unsafe {
            let arr = self.fv.Items::<IShellItemArray>(SVGIO_SELECTION).ok()?;
            let desk = SHGetDesktopFolder().ok()?;
            let mut kids = Vec::new();
            for i in 0..arr.GetCount().unwrap_or(0) {
                let Ok(it) = arr.GetItemAt(i) else { continue };
                let Ok(n) = it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) else { continue };
                let n = pwstr(n);
                if let Some(p) = child(&desk, &n) { kids.push(p); }
            }
            if kids.is_empty() { return None; }
            let raw: Vec<*const ITEMIDLIST> = kids.iter().map(|p| p.0 as *const _).collect();
            desk.GetUIObjectOf::<_, IContextMenu>(windows::Win32::Foundation::HWND(owner as _), &raw, None).ok()
        }
    }

    /// меню фона рабочего стола (Вставить, Создать…)
    pub fn background_menu(&self, owner: HWND) -> Option<IContextMenu> {
        unsafe { SHGetDesktopFolder().ok()?.CreateViewObject::<_, IContextMenu>(windows::Win32::Foundation::HWND(owner as _)).ok() }
    }

    pub fn icon_size(&self) -> i32 {
        let (mut m, mut s) = (FOLDERVIEWMODE(0), 0i32);
        unsafe { let _ = self.fv.GetViewModeAndIconSize(&mut m, &mut s); }
        s
    }
    pub fn set_icon_size(&self, px: i32) { unsafe { let _ = self.fv.SetViewModeAndIconSize(FVM_ICON, px); } }

    pub fn flag(&self, f: FOLDERFLAGS) -> bool { unsafe { self.fv.GetCurrentFolderFlags().map(|x| x & f.0 as u32 != 0).unwrap_or(false) } }
    pub fn set_flag(&self, f: FOLDERFLAGS, on: bool) { unsafe { let _ = self.fv.SetCurrentFolderFlags(f.0 as u32, if on { f.0 as u32 } else { 0 }); } }

    pub fn sort_key(&self) -> u32 {
        let mut c = [SORTCOLUMN::default()];
        unsafe { if self.fv.GetSortColumns(&mut c).is_err() { return 0; } }
        if c[0].propkey.fmtid == FMTID_STORAGE { c[0].propkey.pid } else { 0 }
    }
    pub fn sort(&self, pid: u32) {
        let c = SORTCOLUMN { propkey: PROPERTYKEY { fmtid: FMTID_STORAGE, pid }, direction: if pid == SORT_DATE || pid == SORT_SIZE { SORT_DESCENDING } else { SORT_ASCENDING } };
        unsafe { let _ = self.fv.SetSortColumns(&[c]); }
    }

    pub fn refresh(&self) { unsafe { let _ = self.view.Refresh(); } }

    /// начать переименование значка с этим именем (файл на рабочем столе); false — значка ещё нет
    pub fn edit_name(&self, name: &str) -> bool {
        unsafe {
            let Ok(desk) = SHGetDesktopFolder() else { return false };
            let Some(p) = child(&desk, name) else { return false };
            // строку правки получает только окно в фокусе
            if let Some((lv, _)) = listview() { focus_desktop(lv); }
            self.view.SelectItem(p.0, (SVSI_EDIT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0) as u32).is_ok()
        }
    }

    /// переименовать выбранный значок
    pub fn edit_index(&self, index: i32) {
        if let Some((lv, _)) = listview() { focus_desktop(lv); }
        unsafe { let _ = self.fv.SelectItem(index, (SVSI_EDIT.0 | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0) as u32); }
    }
}

/// дочерний идентификатор значка рабочего стола по имени разбора
fn child(desk: &IShellFolder, name: &str) -> Option<Pidl> {
    let w = wide(name);
    let mut p: *mut ITEMIDLIST = std::ptr::null_mut();
    unsafe { desk.ParseDisplayName(None, None, PCWSTR(w.as_ptr()), None, &mut p, std::ptr::null_mut()).ok()?; }
    if p.is_null() { None } else { Some(Pidl(p)) }
}

fn focus_desktop(lv: HWND) {
    unsafe {
        let top = GetAncestor(lv, GA_ROOT);
        crate::host::force_foreground(top);
        windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(lv);
    }
}

pub fn icons_visible() -> bool { listview().map(|(lv, _)| unsafe { IsWindowVisible(lv) != 0 }).unwrap_or(true) }

/// показать или спрятать все значки (та же команда, что «Вид → Отображать значки» в Проводнике)
pub fn toggle_icons() {
    if let Some((_, dv)) = listview() { unsafe { PostMessageW(dv, WM_COMMAND, 0x7402, 0); } }
}

/// в буфере есть файлы, которые можно вставить
pub fn can_paste() -> bool {
    use windows_sys::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
    unsafe { IsClipboardFormatAvailable(15) != 0 || IsClipboardFormatAvailable(RegisterClipboardFormatW(wide("Shell IDList Array").as_ptr())) != 0 }
}

/// свободное имя на рабочем столе: «Новая папка», «Новая папка (2)»…
pub fn free_name(base: &str, ext: &str) -> String {
    let d = user_dirs().desktop;
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{base}{ext}") } else { format!("{base} ({n}){ext}") };
        if !d.join(&name).exists() { return name; }
        n += 1;
    }
}

/// открыть файл, программу или адрес от имени Проводника, то есть с обычными правами
pub fn explorer_open(target: &str, args: Option<&str>, verb: Option<&str>, dir: Option<&str>) -> bool { explorer_open_as(target, args, verb, dir, 1) }

/// то же; show — каким открыть окно (SW_…)
pub fn explorer_open_as(target: &str, args: Option<&str>, verb: Option<&str>, dir: Option<&str>, show: i32) -> bool {
    let Some(d) = Desk::open() else { return false };
    let v = |s: Option<&str>| s.map(|s| VARIANT::from(s)).unwrap_or_default();
    unsafe {
        (|| -> windows::core::Result<()> {
            let bg: windows::Win32::System::Com::IDispatch = d.view.GetItemObject(SVGIO_BACKGROUND)?;
            let app: IShellDispatch2 = bg.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
            app.ShellExecute(&windows::core::BSTR::from(target), &v(args), &v(dir), &v(verb), &VARIANT::from(show))
        })().map_err(|e| log(&format!("explorer open: {e}"))).is_ok()
    }
}
