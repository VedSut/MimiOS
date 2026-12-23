//! Перенос значков в док мышью: из Пуска, с рабочего стола и из папок; перестановка внутри дока;
//! вытащили значок из дока наружу — он открепляется.
//!
//! Свои переносы (Пуск, док) ведёт окошко-значок под курсором: по таймеру следит за мышью и само завершает перенос.
//! Файлы и ярлыки приходят через обычное перетаскивание Windows (`IDropTarget`).

use super::apps::{draw_icon, exe_key, lnk_target, save_pins, IconSrc};
use super::{dock, with};
use crate::gfx::{Rgba, F};
use crate::host::{self, Spec, Ui, View};
use crate::icons::Loader;
use crate::util::*;
use std::cell::{Cell, RefCell};
use std::path::Path;
use windows::core::implement;
use windows::Win32::Foundation::{POINT as WPOINT, POINTL};
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDropTargetHelper};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug)]
pub struct Item { pub key: String, pub name: String, pub icon: IconSrc }

struct State { item: Item, from_dock: bool, over: bool, x: i32 }

thread_local! {
    static CUR: RefCell<Option<State>> = const { RefCell::new(None) };
    static GHOST: Cell<isize> = const { Cell::new(0) };
    /// место, которое док сейчас освободил под значок
    static SLOT: Cell<usize> = const { Cell::new(0) };
}

/// порог, после которого нажатие становится переносом
pub fn moved(ui: &Ui) -> bool { ui.inp.down && ui.inp.active == 0 && (ui.inp.mx - ui.inp.px).hypot(ui.inp.my - ui.inp.py) > 7.0 }

/// что показать доку: переносимое приложение и, если курсор над доком, экранный x
pub fn state() -> Option<(Item, Option<i32>)> {
    CUR.with(|c| c.borrow().as_ref().filter(|s| s.over || s.from_dock).map(|s| (s.item.clone(), s.over.then_some(s.x))))
}
pub fn set_slot(i: usize) { SLOT.with(|s| s.set(i)); }

fn redraw_dock() { host::redraw(with(|s| s.dock)); }

/// начать перенос; `ui` перестаёт считать это нажатие щелчком
pub fn begin(ui: &mut Ui, item: Item, from_dock: bool) {
    ui.inp.active = 0xD7A6;
    host::later(move || {
        super::preview::hide();
        CUR.with(|c| *c.borrow_mut() = Some(State { item, from_dock, over: from_dock, x: 0 }));
        let mut h = GHOST.with(|g| g.get()) as HWND;
        if h.is_null() {
            h = host::create(Spec::layered("MimiDrag"), Box::new(Ghost { ld: Loader::new(std::ptr::null_mut()), off: false }));
            GHOST.with(|g| g.set(h as isize));
        }
        follow(h);
        host::show(h, false);
        host::set_timer(h, 1, 15);
    });
}

const GW: f32 = 170.0;
const GH: f32 = 104.0;

fn over_dock(p: &POINT) -> bool {
    let Some((l, t, r)) = dock::pill_screen() else { return false };
    (p.x as f32) > l - 40.0 && (p.x as f32) < r + 40.0 && (p.y as f32) > t - 24.0
}

/// значок под курсор; true — курсор далеко от дока
fn follow(h: HWND) -> bool {
    unsafe {
        let mut p: POINT = std::mem::zeroed();
        GetCursorPos(&mut p);
        let s = host::dpi_scale(h);
        let (w, hh) = ((GW * s) as i32, (GH * s) as i32);
        SetWindowPos(h, HWND_TOPMOST, p.x - w / 2, p.y - (34.0 * s) as i32, w, hh, SWP_NOACTIVATE);
        let over = over_dock(&p);
        CUR.with(|c| if let Some(c) = c.borrow_mut().as_mut() { c.over = over; c.x = p.x; });
        redraw_dock();
        !over && dock::pill_screen().map(|(_, t, _)| (p.y as f32) < t - 60.0 * s).unwrap_or(false)
    }
}

fn pin(key: String) {
    let i = SLOT.with(|s| s.get());
    with(|s| {
        s.dock_pins.retain(|k| *k != key);
        let i = i.min(s.dock_pins.len());
        s.dock_pins.insert(i, key);
        save_pins("DockPins", &s.dock_pins);
    });
}

struct Ghost { ld: Loader, off: bool }

impl View for Ghost {
    fn dismiss(&mut self, _: HWND) {}

    fn frame(&mut self, ui: &mut Ui) {
        self.ld.set_hwnd(ui.hwnd);
        let p = ui.p;
        let Some((item, removing)) = CUR.with(|c| c.borrow().as_ref().map(|s| (s.item.clone(), s.from_dock && self.off))) else { return };
        let cx = ui.w / 2.0;
        ui.c.shadow(cx - 24.0, 12.0, 48.0, 48.0, 16.0, 12.0, Rgba::rgb(24, 12, 8), 90);
        draw_icon(ui.c, &mut self.ld, &item.icon, &item.name, cx - 27.0, 7.0, 54.0, &p);
        if removing {
            let t = "Убрать из дока";
            let w = ui.c.text_width(F::Bold, 13.0, t) + 24.0;
            ui.c.rrect(cx - w / 2.0, 68.0, w, 30.0, 11.0, p.card);
            ui.c.text_center(F::Bold, 13.0, cx, 87.5, p.ink, t);
        }
    }

    fn paced(&self) -> bool { CUR.with(|c| c.borrow().is_some()) }

    fn timer(&mut self, hwnd: HWND, _: usize) -> bool {
        let (down, esc) = unsafe {
            let b = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
            (GetAsyncKeyState(b as i32) < 0, GetAsyncKeyState(VK_ESCAPE as i32) < 0)
        };
        let off = follow(hwnd);
        let ch = off != self.off;
        self.off = off;
        if down && !esc { return ch; }
        host::kill_timer(hwnd, 1);
        host::later(move || {
            host::hide(hwnd);
            if let Some(s) = CUR.with(|c| c.borrow_mut().take()) {
                if esc { /* отменили */ }
                else if s.over { pin(s.item.key); }
                else if s.from_dock && off { with(|x| { x.dock_pins.retain(|k| *k != s.item.key); save_pins("DockPins", &x.dock_pins); }); }
            }
            redraw_dock();
        });
        false
    }
}

// ------------------------------------------------------------------ файлы и ярлыки

/// что закрепить для файла: программа, ярлык, папка; остальное док не берёт
fn from_file(p: &Path) -> Option<Item> {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let own = exe_key(&p.to_string_lossy());
    let key = match ext.as_str() {
        // ярлык без параметров — сама программа: её окна соберутся под этим значком
        "lnk" => match lnk_target(p) { Some((t, false)) if t.to_lowercase().ends_with(".exe") => exe_key(&t), _ => own },
        "exe" | "url" | "bat" | "cmd" | "appref-ms" => own,
        _ if p.is_dir() => own,
        _ => return None,
    };
    let app = with(|s| s.apps.iter().find(|a| a.key == key).cloned());
    Some(match app {
        Some(a) => Item { key, name: a.name, icon: a.icon },
        None => Item { name: p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), icon: IconSrc::Shell(key.clone()), key },
    })
}

#[implement(IDropTarget)]
struct Target { hwnd: isize, item: RefCell<Option<Item>>, helper: Option<IDropTargetHelper> }

impl Target {
    /// раздвинуть док под курсором и ответить источнику: ярлык, файл остаётся на месте
    fn at(&self, pt: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
        let it = self.item.borrow().clone();
        let e = if allowed.0 & DROPEFFECT_LINK.0 != 0 { DROPEFFECT_LINK } else if allowed.0 & DROPEFFECT_COPY.0 != 0 { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        let over = it.is_some() && e != DROPEFFECT_NONE && over_dock(&POINT { x: pt.x, y: pt.y });
        CUR.with(|c| *c.borrow_mut() = if over { it.map(|item| State { item, from_dock: false, over: true, x: pt.x }) } else { None });
        redraw_dock();
        if over { e } else { DROPEFFECT_NONE }
    }
    fn wnd(&self) -> windows::Win32::Foundation::HWND { windows::Win32::Foundation::HWND(self.hwnd as _) }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = d.map(crate::files::native::files_of).unwrap_or_default();
        *self.item.borrow_mut() = if files.len() == 1 { from_file(&files[0]) } else { None };
        unsafe {
            *eff = self.at(pt, *eff);
            if let (Some(h), Some(d)) = (&self.helper, d) { let _ = h.DragEnter(self.wnd(), d, &WPOINT { x: pt.x, y: pt.y }, *eff); }
        }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe {
            *eff = self.at(pt, *eff);
            if let Some(h) = &self.helper { let _ = h.DragOver(&WPOINT { x: pt.x, y: pt.y }, *eff); }
        }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        *self.item.borrow_mut() = None;
        CUR.with(|c| *c.borrow_mut() = None);
        if let Some(h) = &self.helper { unsafe { let _ = h.DragLeave(); } }
        redraw_dock();
        Ok(())
    }
    fn Drop(&self, d: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe {
            *eff = self.at(pt, *eff);
            if let (Some(h), Some(d)) = (&self.helper, d) { let _ = h.Drop(d, &WPOINT { x: pt.x, y: pt.y }, *eff); }
        }
        *self.item.borrow_mut() = None;
        if let Some(s) = CUR.with(|c| c.borrow_mut().take()) { pin(s.item.key); }
        redraw_dock();
        Ok(())
    }
}

/// док принимает файлы и ярлыки
pub fn register(hwnd: HWND) {
    unsafe {
        // оболочке с высшими правами Проводник через IDropTarget файлы не отдаёт, а простым сообщением — отдаёт
        if is_admin() { windows_sys::Win32::UI::Shell::DragAcceptFiles(hwnd, 1); return; }
        let _ = OleInitialize(None);
        let helper: Option<IDropTargetHelper> = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let t: IDropTarget = Target { hwnd: hwnd as isize, item: RefCell::new(None), helper }.into();
        if let Err(e) = RegisterDragDrop(windows::Win32::Foundation::HWND(hwnd as _), &t) { log(&format!("dock drop: {e}")); }
    }
}

/// WM_DROPFILES: файл бросили на док
pub fn dropped(hd: WPARAM) {
    use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW};
    let hd = hd as windows_sys::Win32::UI::Shell::HDROP;
    let mut p: POINT = unsafe { std::mem::zeroed() };
    let file = unsafe {
        GetCursorPos(&mut p);
        let n = DragQueryFileW(hd, u32::MAX, std::ptr::null_mut(), 0);
        let mut b = vec![0u16; DragQueryFileW(hd, 0, std::ptr::null_mut(), 0) as usize + 1];
        DragQueryFileW(hd, 0, b.as_mut_ptr(), b.len() as u32);
        DragFinish(hd);
        (n == 1).then(|| from_wide(&b))
    };
    let Some(item) = file.and_then(|f| from_file(Path::new(&f))).filter(|_| over_dock(&p)) else { return };
    let key = item.key.clone();
    CUR.with(|c| *c.borrow_mut() = Some(State { item, from_dock: false, over: true, x: p.x }));
    // кадр дока сам посчитает место под курсором
    host::render(with(|s| s.dock));
    CUR.with(|c| *c.borrow_mut() = None);
    pin(key);
    redraw_dock();
}
