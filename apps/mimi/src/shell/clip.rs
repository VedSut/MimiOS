//! Win+V: история буфера обмена — текст и картинки, закреплённое переживает перезагрузку.
//!
//! Док слушает WM_CLIPBOARDUPDATE. Пароли из менеджеров паролей (формат
//! ExcludeClipboardContentFromMonitorProcessing) в историю не попадают.

use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;
const MAX: usize = 25;
const MAX_BYTES: usize = 160 << 20;
/// закреплённое лежит в реестре: текст больше этого остаётся закреплённым только до перезагрузки
const PIN_BYTES: usize = 2 << 20;
const W: f32 = 380.0;
const H: f32 = 470.0;
const PAD: f32 = 16.0;

#[derive(Clone)]
enum Data { Text(Rc<str>), Image { dib: Rc<Vec<u8>>, thumb: Rc<Img>, size: (i32, i32) } }

#[derive(Clone)]
struct Clip { id: u64, data: Data, pinned: bool }

thread_local! {
    static CLIPS: RefCell<Vec<Clip>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static WIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static SKIP: Cell<bool> = const { Cell::new(false) };
}

fn next_id() -> u64 { NEXT.with(|n| { let v = n.get(); n.set(v + 1); v }) }

pub struct ClipView { sel: usize, sc: Scroll, prev: isize, shown_at: f64 }

pub fn create(dock: HWND) -> HWND {
    unsafe { AddClipboardFormatListener(dock); }
    // закреплённые записи с прошлого раза
    let pins = reg_multi(HKCU, MIMI_KEY, "ClipPins");
    CLIPS.with(|c| {
        let mut c = c.borrow_mut();
        for t in pins { c.push(Clip { id: next_id(), data: Data::Text(t.into()), pinned: true }); }
    });
    let mut sp = Spec::layered("MimiClip");
    sp.noactivate = false;
    let h = host::create(sp, Box::new(ClipView { sel: 0, sc: Scroll::default(), prev: 0, shown_at: 0.0 }));
    WIN.with(|w| w.set(h));
    h
}

fn save_pins() {
    let v: Vec<String> = CLIPS.with(|c| c.borrow().iter().filter(|c| c.pinned).filter_map(|c| match &c.data { Data::Text(t) if t.len() <= PIN_BYTES => Some(t.to_string()), _ => None }).collect());
    reg_set_multi(HKCU, MIMI_KEY, "ClipPins", &v);
}

fn fmt_id(name: &str) -> u32 { unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) } }

/// содержимое буфера поменялось
pub fn on_update() {
    if !flag("ClipHistory", true) { return; }
    if SKIP.with(|s| s.replace(false)) { return; }
    unsafe {
        if IsClipboardFormatAvailable(fmt_id("ExcludeClipboardContentFromMonitorProcessing")) != 0 || IsClipboardFormatAvailable(fmt_id("Clipboard Viewer Ignore")) != 0 { return; }
    }
    let data = if let Some(t) = clipboard_text() {
        if t.trim().is_empty() { return; }
        Data::Text(t.into())
    } else if let Some(dib) = read_dib() {
        let Some((thumb, size)) = dib_thumb(&dib, 300) else { return };
        Data::Image { dib: Rc::new(dib), thumb: Rc::new(thumb), size }
    } else { return };
    CLIPS.with(|c| remember(&mut c.borrow_mut(), data));
}

fn remember(c: &mut Vec<Clip>, data: Data) {
    let pinned = match &data {
        Data::Text(t) => c.iter().position(|x| matches!(&x.data, Data::Text(y) if y == t)),
        Data::Image { dib, .. } => c.iter().position(|x| matches!(&x.data, Data::Image { dib: d, .. } if d.len() == dib.len() && **d == **dib)),
    }.map(|i| c.remove(i).pinned).unwrap_or(false);
    c.insert(0, Clip { id: next_id(), data, pinned });
    // лишнее незакреплённое — в конец и прочь
    while c.iter().filter(|x| !x.pinned).count() > MAX {
        if let Some(i) = c.iter().rposition(|x| !x.pinned) { c.remove(i); } else { break; }
    }
    // всё хранится целиком (снимок 4K — 33 МБ): общий предел, старое крупное уходит первым, последнее остаётся
    let size = |x: &Clip| match &x.data { Data::Text(t) => t.len(), Data::Image { dib, .. } => dib.len() };
    while c.iter().map(size).sum::<usize>() > MAX_BYTES {
        match c.iter().rposition(|x| !x.pinned && size(x) > 1 << 20) { Some(i) if i > 0 => { c.remove(i); } _ => break }
    }
}

fn read_dib() -> Option<Vec<u8>> {
    unsafe {
        if IsClipboardFormatAvailable(CF_DIB) == 0 { return None; }
        if !clipboard_open() { return None; }
        let h = GetClipboardData(CF_DIB);
        let mut out = None;
        if !h.is_null() {
            let n = GlobalSize(h as _);
            let p = GlobalLock(h as _) as *const u8;
            if !p.is_null() && n > 40 && n < 64 * 1024 * 1024 { out = Some(std::slice::from_raw_parts(p, n).to_vec()); }
            GlobalUnlock(h as _);
        }
        CloseClipboard();
        out
    }
}

/// уменьшенная копия DIB (24/32 бит)
fn dib_thumb(d: &[u8], max_w: u32) -> Option<(Img, (i32, i32))> {
    let rd = |o: usize| -> Option<u32> { Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) };
    let hs: u32 = rd(0)?;
    let w = rd(4).map(|v: u32| v as i32)?;
    let h = rd(8).map(|v: u32| v as i32)?;
    let bpp = u16::from_le_bytes(d.get(14..16)?.try_into().ok()?) as usize;
    let comp: u32 = rd(16)?;
    if w <= 0 || h == 0 || !(bpp == 24 || bpp == 32) { return None; }
    let mut off = hs as usize;
    if comp == 3 && hs == 40 { off += 12; }
    let (aw, ah) = (w as usize, h.unsigned_abs() as usize);
    let stride = (aw * bpp / 8 + 3) & !3;
    if d.len() < off + stride * ah { return None; }
    let k = (max_w as f32 / aw as f32).min(1.0);
    let (tw, th) = (((aw as f32 * k) as u32).max(1), ((ah as f32 * k) as u32).max(1));
    let mut pm = tiny_skia::Pixmap::new(tw, th)?;
    let px = pm.data_mut();
    // все ли альфы нулевые (тогда 32-битная картинка на деле непрозрачная)
    let alpha_zero = bpp == 32 && (0..ah).step_by((ah / 16).max(1)).all(|y| (0..aw).step_by((aw / 16).max(1)).all(|x| d[off + y * stride + x * 4 + 3] == 0));
    for ty in 0..th as usize {
        let sy = ((ty as f32 / k) as usize).min(ah - 1);
        let row = if h > 0 { ah - 1 - sy } else { sy };
        for tx in 0..tw as usize {
            let sx = ((tx as f32 / k) as usize).min(aw - 1);
            let i = off + row * stride + sx * bpp / 8;
            let (b, g, r) = (d[i], d[i + 1], d[i + 2]);
            let a = if bpp == 32 && !alpha_zero { d[i + 3] } else { 255 };
            let o = (ty * tw as usize + tx) * 4;
            let pm_ = |c: u8| ((c as u32 * a as u32) / 255) as u8;
            px[o] = pm_(r); px[o + 1] = pm_(g); px[o + 2] = pm_(b); px[o + 3] = a;
        }
    }
    Some((Img::new(pm), (aw as i32, ah as i32)))
}

fn put(c: &Clip) {
    SKIP.with(|s| s.set(true));
    match &c.data {
        Data::Text(t) => { if !set_clipboard(t) { SKIP.with(|s| s.set(false)); } }
        Data::Image { dib, .. } => unsafe {
            if !clipboard_open() { SKIP.with(|s| s.set(false)); return; }
            EmptyClipboard();
            let g = GlobalAlloc(GMEM_MOVEABLE, dib.len());
            let p = GlobalLock(g) as *mut u8;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(dib.as_ptr(), p, dib.len());
                GlobalUnlock(g);
                SetClipboardData(CF_DIB, g as _);
            }
            CloseClipboard();
        },
    }
}

/// где открыть: у каретки ввода, если её видно, иначе у курсора
pub(super) fn anchor() -> (i32, i32) {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let mut gi: GUITHREADINFO = std::mem::zeroed();
        gi.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut gi) != 0 && !gi.hwndCaret.is_null() {
            let mut pt = POINT { x: gi.rcCaret.left, y: gi.rcCaret.bottom };
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(gi.hwndCaret, &mut pt);
            if pt.x != 0 || pt.y != 0 { return (pt.x, pt.y + 6); }
        }
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        (pt.x, pt.y)
    }
}

pub fn toggle() {
    let h = WIN.with(|w| w.get());
    if h.is_null() { return; }
    if host::visible(h) { host::hide(h); return; }
    super::start::hide();
    super::popup::close();
    let prev = unsafe { GetForegroundWindow() } as isize;
    let (ax, ay) = anchor();
    host::with_view(h, |v| {
        let cv = unsafe { &mut *(v as *mut dyn View as *mut ClipView) };
        cv.sel = 0;
        cv.sc.reset();
        cv.prev = prev;
        cv.shown_at = host::now();
    });
    let s = host::dpi_scale(h);
    let (pw, ph) = (((W + PAD * 2.0) * s) as i32, ((H + PAD * 2.0) * s) as i32);
    let (wa, _) = work_area();
    let x = (ax - (PAD * s) as i32).min(wa.2 - pw).max(wa.0);
    let y = if ay + ph > wa.3 { (ay - ph - (30.0 * s) as i32).max(wa.1) } else { ay - (PAD * s) as i32 };
    unsafe { SetWindowPos(h, HWND_TOPMOST, x, y, pw, ph, SWP_NOACTIVATE); }
    host::show(h, true);
    super::force_foreground(h);
}

fn close() { let h = WIN.with(|w| w.get()); host::hide(h); }

fn paste(c: Clip, prev: isize) {
    put(&c);
    close();
    unsafe {
        if prev != 0 { super::force_foreground(prev as HWND); }
        std::thread::sleep(std::time::Duration::from_millis(70));
        let mut inp: [INPUT; 4] = std::mem::zeroed();
        for (i, (vk, up)) in [(VK_CONTROL, false), (0x56u16, false), (0x56u16, true), (VK_CONTROL, true)].iter().enumerate() {
            inp[i].r#type = INPUT_KEYBOARD;
            inp[i].Anonymous.ki.wVk = *vk;
            inp[i].Anonymous.ki.dwFlags = if *up { KEYEVENTF_KEYUP } else { 0 };
        }
        SendInput(4, inp.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

fn card_h(c: &Clip) -> f32 { match &c.data { Data::Text(t) => if t.chars().nth(80).is_some() || t.contains('\n') { 82.0 } else { 58.0 }, Data::Image { .. } => 112.0 } }

impl View for ClipView {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(close); }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let (x, y, w, h) = (PAD, PAD, ui.w - PAD * 2.0, ui.h - PAD * 2.0);
        let a = ui.appear(0xC11B, 0.16);
        let y = y + (1.0 - a) * 8.0;
        ui.c.shadow(x, y, w, h, 24.0, 14.0, p.shadow, if p.dark { 160 } else { 70 });
        ui.c.rrect(x, y, w, h, 24.0, p.glass);
        ui.c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 24.0, 1.0, if p.dark { Rgba(255, 255, 255, 20) } else { Rgba(74, 47, 40, 24) });
        ui.c.text(F::Extra, 15.0, x + 18.0, y + 32.0, p.ink, "Буфер обмена");
        let clips: Vec<Clip> = CLIPS.with(|c| c.borrow().clone());
        if clips.iter().any(|c| !c.pinned) {
            let tw = ui.c.text_width(F::Bold, 12.5, "Очистить") + 20.0;
            let (bx, by) = (x + w - tw - 12.0, y + 14.0);
            let hv = ui.hover(bx, by, tw, 28.0);
            if hv { ui.c.rrect(bx, by, tw, 28.0, 9.0, p.hover); ui.cursor(Cursor::Hand); }
            ui.c.text(F::Bold, 12.5, bx + 10.0, by + 18.5, p.accent, "Очистить");
            if ui.clicked(bx, by, tw, 28.0) { CLIPS.with(|c| c.borrow_mut().retain(|c| c.pinned)); }
        }
        if clips.is_empty() {
            crate::art::draw(ui.c, crate::art::Pose::Sit, x + w / 2.0 - 60.0, y + h / 2.0 + 40.0, 130.0);
            ui.c.text_center(F::Bold, 14.0, x + w / 2.0, y + h / 2.0 + 72.0, p.ink, "Здесь пока пусто");
            ui.c.text_center(F::Medium, 12.5, x + w / 2.0, y + h / 2.0 + 94.0, p.muted, "Скопируйте что-нибудь, и оно появится тут.");
            if ui.key(VK_ESCAPE) { host::later(close); }
            return;
        }
        if self.sel >= clips.len() { self.sel = clips.len() - 1; }
        // клавиатура
        let mut go: Option<usize> = None;
        let mut del: Option<u64> = None;
        let mut kb = false;
        if ui.key(VK_DOWN) { self.sel = (self.sel + 1).min(clips.len() - 1); kb = true; }
        if ui.key(VK_UP) { self.sel = self.sel.saturating_sub(1); kb = true; }
        if ui.key(VK_RETURN) { go = Some(self.sel); }
        if ui.key(VK_DELETE) { del = Some(clips[self.sel].id); }
        if ui.key(VK_ESCAPE) { host::later(close); }
        let (lx, ly, lw, lh) = (x + 8.0, y + 50.0, w - 16.0, h - 58.0);
        let off = scroll_begin(ui, 0xC11C, &mut self.sc, lx, ly, lw, lh);
        let mut cy = ly + 2.0 - off;
        let top0 = cy;
        let mut pin: Option<u64> = None;
        // щелчок по шапке не должен доставаться строкам, уехавшим под неё
        if ui.inp.released && !ui.inside(lx, ly, lw, lh) { ui.inp.used = true; }
        for (i, c) in clips.iter().enumerate() {
            let ch = card_h(c);
            // строк вне списка не видно, а перенос длинного текста по словам дорог
            if cy + ch < ly || cy > ly + lh {
                if i == self.sel && kb { self.sc.reveal(cy - top0, cy - top0 + ch); }
                cy += ch + 8.0;
                continue;
            }
            let on = i == self.sel;
            let hov = ui.hover(lx + 4.0, cy, lw - 8.0, ch);
            if hov { ui.cursor(Cursor::Hand); }
            ui.c.rrect(lx + 4.0, cy, lw - 8.0, ch, 14.0, if on { p.sel } else if hov { p.hover } else { p.card });
            if on { ui.c.rrect_stroke(lx + 4.5, cy + 0.5, lw - 9.0, ch - 1.0, 14.0, 1.5, p.accent.a(150)); }
            let tx = lx + 18.0;
            let tw = lw - 36.0 - 60.0;
            match &c.data {
                Data::Text(t) => {
                    // видно три строки: тысячи знаков им хватает с запасом
                    let flat: String = t.chars().take(1000).map(|c| if c == '\r' || c == '\t' { ' ' } else { c }).collect();
                    let mut lines: Vec<String> = Vec::new();
                    for para in flat.split('\n') {
                        for l in ui.c.wrap(F::Medium, 13.5, para.trim_end(), tw) { lines.push(l); }
                        if lines.len() >= 3 { break; }
                    }
                    let nl = if ch > 60.0 { 3 } else { 1 };
                    for (k, l) in lines.iter().take(nl).enumerate() {
                        let l = if k == nl - 1 && lines.len() > nl { ui.c.ellipsize(F::Medium, 13.5, &(l.clone() + " …"), tw) } else { ui.c.ellipsize(F::Medium, 13.5, l, tw) };
                        ui.c.text(F::Medium, 13.5, tx, cy + 24.0 + k as f32 * 19.0, p.ink, &l);
                    }
                    if ch <= 60.0 { ui.c.text(F::Semi, 11.5, tx, cy + 44.0, p.muted, &plural(t.chars().count(), "символ", "символа", "символов")); }
                }
                Data::Image { thumb, size, .. } => {
                    let k = (86.0 / thumb.h() as f32).min(tw / thumb.w() as f32);
                    ui.c.image(thumb, tx, cy + 13.0, thumb.w() as f32 * k, thumb.h() as f32 * k, 1.0);
                    ui.c.text(F::Semi, 11.5, tx + thumb.w() as f32 * k + 12.0, cy + 30.0, p.muted, &format!("{} × {}", size.0, size.1));
                }
            }
            // справа: закрепить и удалить
            let (bx, by) = (lx + lw - 70.0, cy + 10.0);
            if hov || c.pinned || on {
                let ph = ui.hover(bx, by, 26.0, 26.0);
                if ph { ui.c.rrect(bx, by, 26.0, 26.0, 8.0, p.hover); }
                icon(ui.c, Ic::Pin, bx + 5.0, by + 5.0, 16.0, if c.pinned { p.accent } else { p.muted });
                if ui.clicked(bx, by, 26.0, 26.0) { pin = Some(c.id); ui.inp.used = true; }
            }
            if hov || on {
                let dh = ui.hover(bx + 30.0, by, 26.0, 26.0);
                if dh { ui.c.rrect(bx + 30.0, by, 26.0, 26.0, 8.0, p.hover); }
                icon(ui.c, Ic::Trash, bx + 35.0, by + 5.0, 16.0, if dh { p.danger } else { p.muted });
                if ui.clicked(bx + 30.0, by, 26.0, 26.0) { del = Some(c.id); ui.inp.used = true; }
            }
            if ui.clicked(lx + 4.0, cy, lw - 8.0, ch) { go = Some(i); }
            if on && kb { self.sc.reveal(cy - top0, cy - top0 + ch); }
            cy += ch + 8.0;
        }
        scroll_end(ui, 0xC11C, &mut self.sc, lx, ly, lw, lh, cy - top0);
        if let Some(id) = pin {
            let big = CLIPS.with(|c| c.borrow_mut().iter_mut().find(|x| x.id == id).is_some_and(|x| { x.pinned = !x.pinned; x.pinned && matches!(&x.data, Data::Text(t) if t.len() > PIN_BYTES) }));
            save_pins();
            if big { host::later(|| super::notify::here("Закреплено до перезагрузки", "Текст слишком большой, чтобы хранить его дольше.", "", None)); }
        }
        if let Some(id) = del {
            let was_pinned = CLIPS.with(|c| { let mut c = c.borrow_mut(); let p = c.iter().any(|x| x.id == id && x.pinned); c.retain(|x| x.id != id); p });
            if was_pinned { save_pins(); }
        }
        if let Some(i) = go {
            let c = clips[i].clone();
            let prev = self.prev;
            host::later(move || paste(c, prev));
        }
        if ui.inp.pressed && !ui.inside(x, y, w, h) { host::later(close); }
    }

    fn activated(&mut self, hwnd: HWND, active: bool) {
        if !active && host::now() - self.shown_at > 0.3 { let _ = hwnd; host::later(close); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_stays_whole() {
        let mut c = Vec::new();
        let long = "x".repeat(20_000) + "END";
        // общее начало, разный конец: это две записи
        for t in [long.clone(), "x".repeat(20_000) + "ДРУГОЙ", long.clone()] { remember(&mut c, Data::Text(t.into())); }
        assert!(c.len() == 2 && matches!(&c[0].data, Data::Text(t) if **t == *long));
        // общий предел: уходит старое крупное, мелкое, закреплённое и последнее остаются
        c[1].pinned = true;
        for k in ["а", "б", "в"] { remember(&mut c, Data::Text(k.repeat(MAX_BYTES / 4).into())); }
        assert_eq!(c.iter().map(|x| if let Data::Text(t) = &x.data { t.len() } else { 0 }).collect::<Vec<_>>(), [MAX_BYTES / 2, 20_003, 20_012]);
    }
}
