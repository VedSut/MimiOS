//! Связь с оболочкой Windows: полное контекстное меню («Ещё…») и перетаскивание файлов.

use crate::util::wide;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::core::{implement, Interface, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, POINTL, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn h(hwnd: windows_sys::Win32::Foundation::HWND) -> HWND { HWND(hwnd as _) }

struct Pidls { abs: Vec<*mut ITEMIDLIST> }
impl Drop for Pidls {
    fn drop(&mut self) { for p in &self.abs { unsafe { ILFree(Some(*p)); } } }
}

/// родительская папка и относительные идентификаторы для набора путей из одной папки
fn parent_and_children(paths: &[PathBuf]) -> Option<(IShellFolder, Vec<*const ITEMIDLIST>, Pidls)> {
    let mut pid = Pidls { abs: Vec::new() };
    for p in paths {
        let w = wide(&p.to_string_lossy());
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut pidl, 0, None).ok()?; }
        pid.abs.push(pidl);
    }
    let first = *pid.abs.first()?;
    let folder: IShellFolder = unsafe { SHBindToParent(first, None).ok()? };
    let kids: Vec<*const ITEMIDLIST> = pid.abs.iter().map(|&p| unsafe { ILFindLastID(p) as *const ITEMIDLIST }).collect();
    Some((folder, kids, pid))
}

thread_local! { static CM3: RefCell<Option<IContextMenu3>> = const { RefCell::new(None) }; }

/// пересылка сообщений меню (подменю «Отправить», «Открыть с помощью» рисуются самим расширением)
pub fn menu_message(msg: u32, wp: usize, lp: isize) -> Option<isize> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) { return None; }
    CM3.with(|c| {
        let c = c.borrow();
        let cm = c.as_ref()?;
        let mut r = LRESULT(0);
        unsafe { cm.HandleMenuMsg2(msg, WPARAM(wp), LPARAM(lp), Some(&mut r)).ok()?; }
        Some(r.0)
    })
}

/// Показывает родное меню для файлов. Возвращает выбранную команду, если её должно выполнить само приложение
/// (например, «rename» — переименование делает Mimi Files).
pub fn context_menu(hwnd: windows_sys::Win32::Foundation::HWND, paths: &[PathBuf], x: i32, y: i32, extended: bool) -> Option<String> {
    let (folder, kids, _keep) = parent_and_children(paths)?;
    let cm: IContextMenu = unsafe { folder.GetUIObjectOf(h(hwnd), &kids, None).ok()? };
    track(hwnd, &cm, x, y, extended, true)
}

/// Родное меню для готового IContextMenu (рабочий стол, фон папки). «rename» при `app_rename` не выполняется,
/// а возвращается приложению.
pub fn track(hwnd: windows_sys::Win32::Foundation::HWND, cm: &IContextMenu, x: i32, y: i32, extended: bool, app_rename: bool) -> Option<String> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let mut flags = CMF_NORMAL | CMF_EXPLORE | CMF_CANRENAME;
        if extended { flags |= CMF_EXTENDEDVERBS; }
        if cm.QueryContextMenu(menu, 0, 1, 0x7FFF, flags).is_err() { let _ = DestroyMenu(menu); return None; }
        CM3.with(|c| *c.borrow_mut() = cm.cast::<IContextMenu3>().ok());
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, h(hwnd), None);
        CM3.with(|c| *c.borrow_mut() = None);
        let mut result = None;
        if cmd.0 > 0 {
            let id = (cmd.0 - 1) as usize;
            let mut verb = [0u16; 128];
            let vs = if cm.GetCommandString(id, GCS_VERBW, None, windows::core::PSTR(verb.as_mut_ptr() as _), 128).is_ok() { crate::util::from_wide(&verb) } else { String::new() };
            if app_rename && vs.eq_ignore_ascii_case("rename") {
                result = Some("rename".into());
            } else {
                invoke_id(hwnd, cm, id, x, y);
                result = Some(vs);
            }
        }
        let _ = DestroyMenu(menu);
        result
    }
}

unsafe fn invoke_id(hwnd: windows_sys::Win32::Foundation::HWND, cm: &IContextMenu, id: usize, x: i32, y: i32) {
    let mut ci: CMINVOKECOMMANDINFOEX = std::mem::zeroed();
    ci.cbSize = std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32;
    ci.fMask = 0x4000 | 0x2000_0000; // CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE
    ci.hwnd = h(hwnd);
    ci.lpVerb = windows::core::PCSTR(id as *const u8);
    ci.lpVerbW = PCWSTR(id as *const u16);
    ci.nShow = SW_SHOWNORMAL.0;
    ci.ptInvoke = POINT { x, y };
    let _ = cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO);
}

/// Выполнить команду меню по имени («copy», «paste», «delete», «properties», «empty»…); пустое имя — команда
/// по умолчанию («Открыть»). false — такой команды нет.
pub fn invoke_verb(hwnd: windows_sys::Win32::Foundation::HWND, cm: &IContextMenu, verb: &str, x: i32, y: i32) -> bool {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return false };
        let flags = if verb.is_empty() { CMF_DEFAULTONLY } else { CMF_NORMAL | CMF_EXPLORE | CMF_CANRENAME };
        if cm.QueryContextMenu(menu, 0, 1, 0x7FFF, flags).is_err() { let _ = DestroyMenu(menu); return false; }
        // ищем пункт с этим именем: так команда идёт тем же путём, что и щелчок в меню
        let n = GetMenuItemCount(menu);
        let mut found = None;
        if verb.is_empty() {
            let d = GetMenuDefaultItem(menu, 0, GET_MENU_DEFAULT_ITEM_FLAGS(0));
            if d != u32::MAX && d > 0 { found = Some(d as usize - 1); }
        } else {
            for i in 0..n.max(0) {
                let id = GetMenuItemID(menu, i);
                if id == u32::MAX || id == 0 { continue; }
                let mut b = [0u16; 128];
                if cm.GetCommandString(id as usize - 1, GCS_VERBW, None, windows::core::PSTR(b.as_mut_ptr() as _), 128).is_ok()
                    && crate::util::from_wide(&b).eq_ignore_ascii_case(verb) { found = Some(id as usize - 1); break; }
            }
        }
        let ok = match found {
            Some(id) => { invoke_id(hwnd, cm, id, x, y); true }
            None if !verb.is_empty() => {
                // команды вроде «paste» и «properties» бывают вне видимого меню: зовём по имени
                let a = std::ffi::CString::new(verb).unwrap_or_default();
                let w = crate::util::wide(verb);
                let mut ci: CMINVOKECOMMANDINFOEX = std::mem::zeroed();
                ci.cbSize = std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32;
                ci.fMask = 0x4000 | 0x2000_0000;
                ci.hwnd = h(hwnd);
                ci.lpVerb = windows::core::PCSTR(a.as_ptr() as *const u8);
                ci.lpVerbW = PCWSTR(w.as_ptr());
                ci.nShow = SW_SHOWNORMAL.0;
                ci.ptInvoke = POINT { x, y };
                cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO).is_ok()
            }
            None => false,
        };
        let _ = DestroyMenu(menu);
        ok
    }
}

// ------------------------------------------------------------------ перетаскивание

#[derive(Default)]
pub struct DropState {
    pub hwnd: isize,
    pub scale: f32,
    /// папки под курсором: прямоугольники в dp и путь
    pub targets: Vec<(f32, f32, f32, f32, PathBuf)>,
    /// текущая папка (бросить в пустое место)
    pub cur_dir: Option<PathBuf>,
    pub hover: Option<PathBuf>,
    pub over: bool,
    pub files: Vec<PathBuf>,
    /// файлов на диске ещё нет: источник отдаёт их содержимым (папка внутри zip в Проводнике, вложение письма)
    pub inside: bool,
    pub effect: u32,
    /// после переноса папку нужно перечитать
    pub changed: bool,
    pub own: Vec<PathBuf>,
}

/// что сделать с брошенным, если источник разрешает не всё: 7-Zip, например, даёт только копировать
fn permitted(want: DROPEFFECT, allowed: DROPEFFECT) -> DROPEFFECT {
    if want == DROPEFFECT_NONE || allowed.0 & want.0 != 0 { return want; }
    for e in [DROPEFFECT_COPY, DROPEFFECT_MOVE] { if allowed.0 & e.0 != 0 { return e; } }
    DROPEFFECT_NONE
}

pub type Shared = Rc<RefCell<DropState>>;

#[implement(IDropTarget)]
struct Target { st: Shared, helper: Option<IDropTargetHelper> }

pub fn files_of(d: &IDataObject) -> Vec<PathBuf> {
    let fe = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    let mut out = Vec::new();
    unsafe {
        if let Ok(mut m) = d.GetData(&fe) {
            let hd = HDROP(m.u.hGlobal.0);
            let n = DragQueryFileW(hd, 0xFFFF_FFFF, None);
            for i in 0..n {
                let mut b = vec![0u16; 1024];
                let l = DragQueryFileW(hd, i, Some(&mut b)) as usize;
                out.push(PathBuf::from(String::from_utf16_lossy(&b[..l])));
            }
            ReleaseStgMedium(&mut m);
        }
    }
    out
}

/// в источнике есть содержимое файлов без путей
fn has_inside(d: &IDataObject) -> bool {
    let f = unsafe { windows::Win32::System::DataExchange::RegisterClipboardFormatW(PCWSTR(wide("FileGroupDescriptorW").as_ptr())) } as u16;
    let fe = FORMATETC { cfFormat: f, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    unsafe { d.QueryGetData(&fe).is_ok() }
}

/// Файлы без путей достаёт сама Windows: отдаём источник папке, как если бы его бросили в неё в Проводнике.
/// Прогресс и вопросы о замене — её же
pub fn hand_over(d: &IDataObject, dest: &Path) -> bool {
    let (at, copy) = (POINTL::default(), MODIFIERKEYS_FLAGS(0x8));
    let r = (|| unsafe {
        let it: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide(&dest.to_string_lossy()).as_ptr()), None)?;
        let t: IDropTarget = it.BindToHandler(None, &BHID_SFUIObject)?;
        let mut e = DROPEFFECT_COPY;
        t.DragEnter(d, MODIFIERKEYS_FLAGS(copy.0 | 1), at, &mut e)?;
        if e == DROPEFFECT_NONE { let _ = t.DragLeave(); return Ok(false); }
        e = DROPEFFECT_COPY;
        t.Drop(d, copy, at, &mut e)?;
        windows::core::Result::Ok(true)
    })();
    if let Err(e) = &r { crate::util::log(&format!("files from inside: {e}")); }
    r.unwrap_or(false)
}

/// то же в буфере обмена: Ctrl+C внутри zip
pub fn clip_inside() -> Option<IDataObject> { unsafe { OleGetClipboard().ok() }.filter(has_inside) }

impl Target {
    fn locate(&self, pt: &POINTL) -> Option<PathBuf> {
        let mut st = self.st.borrow_mut();
        let mut p = windows_sys::Win32::Foundation::POINT { x: pt.x, y: pt.y };
        unsafe { windows_sys::Win32::Graphics::Gdi::ScreenToClient(st.hwnd as _, &mut p); }
        let (x, y) = (p.x as f32 / st.scale, p.y as f32 / st.scale);
        let hit = st.targets.iter().find(|t| x >= t.0 && y >= t.1 && x < t.0 + t.2 && y < t.1 + t.3).map(|t| t.4.clone());
        // нельзя бросить папку саму в себя
        let hit = hit.filter(|h| !st.files.iter().any(|f| f == h));
        st.hover = hit.clone();
        hit.or_else(|| st.cur_dir.clone())
    }

    fn effect(&self, keys: MODIFIERKEYS_FLAGS, dest: &Option<PathBuf>) -> DROPEFFECT {
        let st = self.st.borrow();
        let Some(dest) = dest else { return DROPEFFECT_NONE };
        if st.files.is_empty() { return if st.inside { DROPEFFECT_COPY } else { DROPEFFECT_NONE }; }
        if st.files.iter().all(|f| f.parent() == Some(dest.as_path())) && st.hover.is_none() { return DROPEFFECT_NONE; }
        if keys.0 & 0x8 != 0 { return DROPEFFECT_COPY; } // Ctrl
        if keys.0 & 0x4 != 0 { return DROPEFFECT_MOVE; } // Shift
        let root = |p: &Path| p.to_string_lossy().chars().next().map(|c| c.to_ascii_uppercase());
        if st.files.iter().all(|f| root(f) == root(dest)) { DROPEFFECT_MOVE } else { DROPEFFECT_COPY }
    }

    fn redraw(&self) {
        let h = self.st.borrow().hwnd;
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _, crate::host::WM_APP_REDRAW, 0, 0); }
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, pdataobj: Option<&IDataObject>, grfkeystate: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = pdataobj.map(files_of).unwrap_or_default();
        let inside = files.is_empty() && pdataobj.is_some_and(has_inside);
        // папка подсвечивается, только если бросок и правда сработает
        { let mut st = self.st.borrow_mut(); st.over = inside || !files.is_empty(); st.files = files; st.inside = inside; }
        let dest = self.locate(pt);
        let e = permitted(self.effect(grfkeystate, &dest), unsafe { *pdweffect });
        unsafe {
            *pdweffect = e;
            if let (Some(hp), Some(d)) = (&self.helper, pdataobj) { let _ = hp.DragEnter(HWND(self.st.borrow().hwnd as _), d, &POINT { x: pt.x, y: pt.y }, e); }
        }
        self.redraw();
        Ok(())
    }

    fn DragOver(&self, grfkeystate: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let before = self.st.borrow().hover.clone();
        let dest = self.locate(pt);
        let e = permitted(self.effect(grfkeystate, &dest), unsafe { *pdweffect });
        unsafe {
            *pdweffect = e;
            if let Some(hp) = &self.helper { let _ = hp.DragOver(&POINT { x: pt.x, y: pt.y }, e); }
        }
        if before != self.st.borrow().hover { self.redraw(); }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        { let mut st = self.st.borrow_mut(); st.over = false; st.hover = None; st.files.clear(); st.inside = false; }
        if let Some(hp) = &self.helper { unsafe { let _ = hp.DragLeave(); } }
        self.redraw();
        Ok(())
    }

    fn Drop(&self, pdataobj: Option<&IDataObject>, grfkeystate: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        // архиватор распаковывает файлы только теперь: список мог измениться
        if let Some(f) = pdataobj.map(files_of).filter(|f| !f.is_empty()) { self.st.borrow_mut().files = f; }
        let dest = self.locate(pt);
        let e = permitted(self.effect(grfkeystate, &dest), unsafe { *pdweffect });
        unsafe {
            if let (Some(hp), Some(d)) = (&self.helper, pdataobj) { let _ = hp.Drop(d, &POINT { x: pt.x, y: pt.y }, e); }
            // перенос выполняем сами, источнику сообщаем «ничего», чтобы он не удалял исходники повторно
            *pdweffect = if e == DROPEFFECT_MOVE { DROPEFFECT_NONE } else { e };
        }
        let (files, inside, hwnd) = { let mut st = self.st.borrow_mut(); st.over = false; st.hover = None; (std::mem::take(&mut st.files), std::mem::take(&mut st.inside), st.hwnd) };
        if let (true, true, Some(d), Some(dest)) = (files.is_empty(), inside, pdataobj, &dest) {
            // источник жив, только пока мы не ответили
            if e == DROPEFFECT_NONE || !hand_over(d, dest) { unsafe { *pdweffect = DROPEFFECT_NONE; } }
            self.st.borrow_mut().changed = true;
            self.redraw();
            return Ok(());
        }
        if let (Some(dest), true) = (dest, e != DROPEFFECT_NONE) {
            let st = self.st.clone();
            // временные файлы архиватор удалит, как только мы ответим: их забираем, не откладывая
            let tmp = std::env::temp_dir();
            if files.iter().any(|f| f.starts_with(&tmp)) {
                if e == DROPEFFECT_MOVE { super::fs::move_to(hwnd as _, &files, &dest); } else { super::fs::copy_to(hwnd as _, &files, &dest); }
                st.borrow_mut().changed = true;
            } else { crate::host::later(move || {
                let ok = if e == DROPEFFECT_MOVE { super::fs::move_to(hwnd as _, &files, &dest) } else { super::fs::copy_to(hwnd as _, &files, &dest) };
                let _ = ok;
                st.borrow_mut().changed = true;
                crate::host::redraw(hwnd as _);
            }); }
        }
        self.redraw();
        Ok(())
    }
}

pub fn register(hwnd: windows_sys::Win32::Foundation::HWND, st: Shared) {
    unsafe {
        let _ = OleInitialize(None);
        let helper: Option<IDropTargetHelper> = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let t: IDropTarget = Target { st, helper }.into();
        let _ = RegisterDragDrop(h(hwnd), &t);
    }
}

pub fn revoke(hwnd: windows_sys::Win32::Foundation::HWND) { unsafe { let _ = RevokeDragDrop(h(hwnd)); } }

/// перетащить выбранные файлы из окна (в другую папку, на рабочий стол, в программу)
pub fn drag_out(hwnd: windows_sys::Win32::Foundation::HWND, paths: &[PathBuf]) -> u32 {
    let Some((folder, kids, _keep)) = parent_and_children(paths) else { return 0 };
    unsafe {
        let Ok(data) = folder.GetUIObjectOf::<_, IDataObject>(h(hwnd), &kids, None) else { return 0 };
        SHDoDragDrop(h(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK).map(|e| e.0).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// бросок из zip, открытого в Проводнике: путей у файлов нет, папку с содержимым достаёт Windows
    #[test]
    fn takes_files_out_of_zip() {
        let d = std::env::temp_dir().join(format!("mimi_zip_{}", std::process::id()));
        let (src, to) = (d.join("src"), d.join("to"));
        std::fs::create_dir_all(src.join("mods")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(src.join("mods").join("a.jar"), "мод").unwrap();
        std::fs::write(src.join("b.txt"), "текст").unwrap();
        let zip = d.join("t.zip");
        assert!(std::process::Command::new(r"C:\Windows\System32\tar.exe").arg("-a").arg("-cf").arg(&zip).arg("-C").arg(&src).args(["mods", "b.txt"]).status().unwrap().success());
        unsafe { OleInitialize(None).unwrap(); }
        let (folder, kids, _keep) = parent_and_children(&[zip.join("mods"), zip.join("b.txt")]).unwrap();
        let data: IDataObject = unsafe { folder.GetUIObjectOf(HWND::default(), &kids, None).unwrap() };
        assert!(files_of(&data).is_empty() && has_inside(&data));
        assert!(hand_over(&data, &to));
        // Windows копирует в своём потоке, а источник отвечает через наш
        let (a, b) = (to.join("mods").join("a.jar"), to.join("b.txt"));
        for _ in 0..200 {
            let mut m = MSG::default();
            unsafe { while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); } }
            if a.exists() && b.exists() { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!((std::fs::read_to_string(&a).unwrap().as_str(), std::fs::read_to_string(&b).unwrap().as_str()), ("мод", "текст"));
        // обычные файлы идут прежним путём
        let (folder, kids, _keep) = parent_and_children(&[src.join("b.txt")]).unwrap();
        let data: IDataObject = unsafe { folder.GetUIObjectOf(HWND::default(), &kids, None).unwrap() };
        assert_eq!(files_of(&data), [src.join("b.txt")]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn archiver_only_copies() {
        let both = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);
        assert_eq!(permitted(DROPEFFECT_MOVE, DROPEFFECT_COPY), DROPEFFECT_COPY);
        assert_eq!(permitted(DROPEFFECT_MOVE, both), DROPEFFECT_MOVE);
        assert_eq!(permitted(DROPEFFECT_NONE, both), DROPEFFECT_NONE);
        assert_eq!(permitted(DROPEFFECT_COPY, DROPEFFECT_LINK), DROPEFFECT_NONE);
    }
}
