//! Уведомления MimiOS: карточки справа над доком и история (в календаре у часов).
//!
//! Другие процессы Mimi (Store, Settings) шлют уведомление доку через WM_COPYDATA, см. `util::notify`.
//! В режиме «Не беспокоить» и пока открыта игра карточки не всплывают, а сразу уходят в историю.

use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const COPYDATA_NOTE: usize = 0x4E4F_5445; // "NOTE"

#[derive(Clone)]
pub struct Note {
    pub id: u64,
    pub title: String,
    pub body: String,
    /// что сделать по щелчку: files:путь, open:путь, settings:страница, store, url:адрес, draw:картинка (на карточке есть и «Закрепить»), color:#код (вместо головы — образец)
    pub action: String,
    pub image: Option<String>,
    pub time: String,
}

const W: f32 = 372.0;
const PAD: f32 = 16.0;
const LIFE: f64 = 6.5;

struct Shown { note: Note, born: f64, dying: Option<f64>, h: f32, life: f64 }

pub struct Toasts {
    shown: Vec<Shown>,
    imgs: std::collections::HashMap<u64, Rc<Img>>,
    hover: bool,
    paused_at: Option<f64>,
}

thread_local! {
    static WIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static HISTORY: RefCell<Vec<Note>> = const { RefCell::new(Vec::new()) };
    static UNREAD: Cell<usize> = const { Cell::new(0) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

pub fn create() -> HWND {
    let sp = Spec::layered("MimiToasts");
    let h = host::create(sp, Box::new(Toasts { shown: Vec::new(), imgs: Default::default(), hover: false, paused_at: None }));
    WIN.with(|w| w.set(h));
    h
}

fn with_t<R>(f: impl FnOnce(&mut Toasts) -> R) -> Option<R> {
    let h = WIN.with(|w| w.get());
    if h.is_null() { return None; }
    host::with_view(h, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Toasts) }))
}

/// не показывать карточки: «Не беспокоить» или игра на весь экран
pub fn quiet() -> bool {
    flag("DND", false) || (flag("GameQuiet", true) && super::try_with(|s| s.fullscreen).unwrap_or(false))
}

pub fn history() -> Vec<Note> { HISTORY.with(|h| h.borrow().clone()) }
pub fn unread() -> usize { UNREAD.with(|u| u.get()) }
pub fn mark_read() { UNREAD.with(|u| u.set(0)); }
pub fn clear() { HISTORY.with(|h| h.borrow_mut().clear()); UNREAD.with(|u| u.set(0)); }
pub fn remove(id: u64) { HISTORY.with(|h| h.borrow_mut().retain(|n| n.id != id)); }

/// показать уведомление здесь и на телефоне (поток оболочки)
pub fn push(title: &str, body: &str, action: &str, image: Option<&str>) {
    super::phone::note(title, body);
    here(title, body, action, image);
}

/// только на компьютере: ответ на то, что человек сам сейчас здесь сделал
pub fn here(title: &str, body: &str, action: &str, image: Option<&str>) { card(title, body, action, image, quiet(), LIFE); }

/// показать и в игре, и в режиме «Не беспокоить»: о том, что вот-вот случится с компьютером. secs — сколько висит
pub fn urgent(title: &str, body: &str, action: &str, secs: f64) { card(title, body, action, None, false, secs); }

/// убрать карточки, которые больше ни о чём
pub fn dismiss(action: &str) {
    HISTORY.with(|h| h.borrow_mut().retain(|n| n.action != action));
    with_t(|t| for s in &mut t.shown { if s.note.action == action && s.dying.is_none() { s.dying = Some(host::now()); } });
}

fn card(title: &str, body: &str, action: &str, image: Option<&str>, silent: bool, life: f64) {
    let st = local_time();
    let id = NEXT.with(|n| { let v = n.get(); n.set(v + 1); v });
    let note = Note { id, title: title.into(), body: body.into(), action: action.into(), image: image.map(|s| s.to_string()), time: format!("{:02}:{:02}", st.wHour, st.wMinute) };
    HISTORY.with(|h| { let mut h = h.borrow_mut(); h.insert(0, note.clone()); h.truncate(30); });
    UNREAD.with(|u| u.set(u.get() + 1));
    let dock = super::try_with(|s| s.dock).unwrap_or(std::ptr::null_mut());
    if !dock.is_null() { host::redraw(dock); }
    if silent { return; }
    if flag("Voice", true) && flag("NoteSound", true) { crate::sounds::play("notify"); }
    let now = host::now();
    with_t(|t| {
        if let Some(path) = &note.image {
            if let Some(img) = thumb(path, 112) { t.imgs.insert(note.id, Rc::new(img)); }
        }
        t.shown.push(Shown { note, born: now, dying: None, h: 0.0, life });
        // не больше трёх сразу
        let alive = t.shown.iter().filter(|s| s.dying.is_none()).count();
        if alive > 3 { if let Some(s) = t.shown.iter_mut().find(|s| s.dying.is_none() && s.life <= LIFE) { s.dying = Some(now); } }
    });
    relayout();
}

/// уменьшенная копия картинки с диска (для снимков экрана)
pub fn thumb(path: &str, max_px: u32) -> Option<Img> {
    use tiny_skia::{Pixmap, PixmapPaint, Transform};
    let src = Pixmap::load_png(path).ok()?;
    let k = (max_px as f32 / src.width().max(src.height()) as f32).min(1.0);
    let (w, h) = (((src.width() as f32 * k).round() as u32).max(1), ((src.height() as f32 * k).round() as u32).max(1));
    let mut dst = Pixmap::new(w, h)?;
    let p = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
    dst.draw_pixmap(0, 0, src.as_ref(), &p, Transform::from_scale(k, k), None);
    Some(Img::new(dst))
}

fn card_h(n: &Note, has_img: bool) -> f32 {
    let body_lines: f32 = if n.body.is_empty() { 0.0 } else if n.body.chars().count() > 44 { 2.0 } else { 1.0 };
    (44.0 + body_lines * 18.0 + 14.0).max(if has_img { 92.0 } else { 74.0 })
}

/// размер и место окна под текущие карточки
fn relayout() {
    let h = WIN.with(|w| w.get());
    if h.is_null() { return; }
    let total = with_t(|t| {
        let mut sum = 0.0;
        for s in t.shown.iter_mut() { s.h = card_h(&s.note, t.imgs.contains_key(&s.note.id)); sum += s.h + 10.0; }
        sum
    }).unwrap_or(0.0);
    if total <= 0.0 { host::hide(h); host::kill_timer(h, 1); return; }
    let s = host::dpi_scale(h);
    let (wa, _) = work_area();
    let (ww, wh) = (((W + PAD * 2.0) * s) as i32, ((total + PAD * 2.0) * s) as i32);
    unsafe { SetWindowPos(h, HWND_TOPMOST, wa.2 - ww + (PAD * s) as i32 - (10.0 * s) as i32, wa.3 - wh + (PAD * s) as i32 - (6.0 * s) as i32, ww, wh, SWP_NOACTIVATE); }
    if !host::visible(h) { host::show(h, false); }
    host::set_timer(h, 1, 33);
    host::redraw(h);
}

pub fn run_action(a: &str) {
    let (k, v) = a.split_once(':').unwrap_or((a, ""));
    match k {
        "files" => { spawn_mimi(&["--files", v]); }
        "clip" => { spawn_mimi(&["--clip", v]); }
        "open" => { shell_open(v, None, None, None); }
        "settings" => { spawn_mimi(&["--settings", v]); }
        "care" => { spawn_mimi(&["--care", v]); }
        "focus" => super::focus::bring_back(),
        "color" => super::pick::copy(v),
        super::remind::KEEP_ON => super::say::run(&super::say::Say::KeepOn),
        "store" => { spawn_mimi(&["--store", v]); }
        "url" => { shell_open(v, None, None, None); }
        "draw" => { spawn_mimi(&["--draw", v]); }
        "pin" => { spawn_mimi(&["--pin", v]); }
        _ => {}
    }
}

impl View for Toasts {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let now = host::now();
        self.hover = ui.inside(0.0, 0.0, ui.w, ui.h) && ui.inp.mx > PAD;
        let mut y = ui.h - PAD;
        let mut act: Option<(u64, bool)> = None;
        let mut pin: Option<String> = None;
        // снизу вверх: новые ближе к доку
        for s in self.shown.iter().rev() {
            let age = (now - s.born) as f32;
            let a_in = host::ease_out((age / 0.28).min(1.0));
            let a_out = s.dying.map(|d| 1.0 - ((now - d) as f32 / 0.2).min(1.0)).unwrap_or(1.0);
            let a = a_in * a_out;
            let x = PAD + (1.0 - a_in) * 46.0;
            let top = y - s.h;
            let al = |c: Rgba| c.a((c.3 as f32 * a) as u8);
            ui.c.shadow(x, top, W, s.h, 24.0, 14.0, p.shadow, ((if p.dark { 150.0 } else { 60.0 }) * a) as u8);
            ui.c.rrect(x, top, W, s.h, 24.0, al(p.glass));
            ui.c.rrect_stroke(x + 0.5, top + 0.5, W - 1.0, s.h - 1.0, 24.0, 1.0, if p.dark { Rgba(255, 255, 255, (20.0 * a) as u8) } else { Rgba(74, 47, 40, (24.0 * a) as u8) });
            let hov = ui.hover(x, top, W, s.h);
            // слева — картинка (снимок) или голова Mimi
            let tx;
            if let Some(img) = self.imgs.get(&s.note.id) {
                let (iw, ih) = (img.w() as f32, img.h() as f32);
                let k = (88.0 / iw).min((s.h - 24.0) / ih);
                ui.c.image(img, x + 14.0, top + (s.h - ih * k) / 2.0, iw * k, ih * k, a);
                tx = x + 14.0 + iw * k + 14.0;
            } else if let Some(c) = s.note.action.strip_prefix("color:").and_then(super::pick::parse) {
                // образец цвета из пипетки
                ui.c.circle(x + 36.0, top + 37.0, 21.0, al(p.line));
                ui.c.circle(x + 36.0, top + 37.0, 20.0, al(c));
                tx = x + 70.0;
            } else {
                let head = crate::art::get(crate::art::Pose::Head);
                ui.c.circle(x + 36.0, top + 37.0, 21.0, al(p.chip));
                let hk = 38.0 / head.h() as f32;
                ui.c.image(&head, x + 36.0 - head.w() as f32 * hk / 2.0, top + 18.0, head.w() as f32 * hk, 38.0, a);
                tx = x + 70.0;
            }
            let tw = x + W - 16.0 - tx - if hov { 26.0 } else { 0.0 };
            ui.c.text_fit(F::Extra, 14.5, tx, top + 30.0, tw, al(p.ink), &s.note.title);
            let shot = s.note.action.strip_prefix("draw:");
            let bw = x + W - 16.0 - tx - if shot.is_some() { 26.0 } else { 0.0 };
            let lines = ui.c.wrap(F::Medium, 13.0, &s.note.body, bw);
            for (i, l) in lines.iter().take(2).enumerate() {
                let l = if i == 1 && lines.len() > 2 { ui.c.ellipsize(F::Medium, 13.0, &(l.clone() + " …"), bw) } else { l.clone() };
                ui.c.text(F::Medium, 13.0, tx, top + 50.0 + i as f32 * 18.0, al(p.muted), &l);
            }
            if let Some(path) = shot {
                // снимок можно сразу оставить на виду
                let (bx, by) = (x + W - 40.0, top + s.h - 40.0);
                if ui.hover(bx, by, 30.0, 30.0) { ui.c.rrect(bx, by, 30.0, 30.0, 10.0, p.hover); }
                icon(ui.c, Ic::Pin, bx + 6.0, by + 6.0, 18.0, al(p.accent));
                if ui.clicked(bx, by, 30.0, 30.0) { act = Some((s.note.id, true)); pin = Some(format!("pin:{path}")); }
            }
            if hov {
                ui.cursor(Cursor::Hand);
                let (bx, by) = (x + W - 34.0, top + 10.0);
                let bh = ui.hover(bx, by, 24.0, 24.0);
                if bh { ui.c.rrect(bx, by, 24.0, 24.0, 8.0, p.hover); }
                icon(ui.c, Ic::Close, bx + 5.0, by + 5.0, 14.0, p.muted);
                if ui.clicked(bx, by, 24.0, 24.0) { act = Some((s.note.id, true)); ui.inp.used = true; }
            }
            if ui.clicked(x, top, W, s.h) { act = Some((s.note.id, false)); }
            y = top - 10.0;
        }
        if let Some(a) = pin { host::later(move || run_action(&a)); }
        if let Some((id, close)) = act {
            if let Some(s) = self.shown.iter_mut().find(|s| s.note.id == id) {
                s.dying = Some(now);
                if !close { let a = s.note.action.clone(); host::later(move || run_action(&a)); }
            }
        }
        // пока мышь над карточками — время не идёт
        if self.hover { if self.paused_at.is_none() { self.paused_at = Some(now); } }
        else if let Some(at) = self.paused_at.take() { let d = now - at; for s in self.shown.iter_mut() { s.born += d; } }
    }

    fn paced(&self) -> bool { let now = host::now(); self.shown.iter().any(|s| now - s.born < 0.35 || s.dying.is_some()) }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool {
        if id != 1 { return false; }
        let now = host::now();
        let mut changed = false;
        if self.paused_at.is_none() {
            for s in self.shown.iter_mut() { if s.dying.is_none() && now - s.born > s.life { s.dying = Some(now); } }
        }
        let before = self.shown.len();
        self.shown.retain(|s| s.dying.map(|d| now - d < 0.22).unwrap_or(true));
        if self.shown.len() != before {
            changed = true;
            let ids: Vec<u64> = self.shown.iter().map(|s| s.note.id).collect();
            self.imgs.retain(|k, _| ids.contains(k));
        }
        if changed { host::later(relayout); }
        // анимация нужна только в начале и в конце жизни карточки
        let busy = self.paced();
        host::set_timer(hwnd, 1, 250);
        busy || changed || self.hover
    }
}

/// разобрать WM_COPYDATA от других процессов Mimi
pub fn from_copydata(lp: LPARAM) -> bool {
    #[repr(C)] struct Cds { data: usize, len: u32, ptr: *const u16 }
    let c = unsafe { &*(lp as *const Cds) };
    if c.data != COPYDATA_NOTE || c.ptr.is_null() { return false; }
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(c.ptr, c.len as usize / 2) });
    let mut it = s.split('\u{1}');
    let (t, b, a, i) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
    let (t, b, a, i) = (t.to_string(), b.to_string(), a.to_string(), i.to_string());
    host::later(move || push(&t, &b, &a, if i.is_empty() { None } else { Some(&i) }));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// карточка снимка с «Закрепить»: MIMI_SHOTS=папка
    #[test]
    fn note_shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let note = |id, body: &str, action: &str| Shown { note: Note { id, title: "Снимок готов".into(), body: body.into(), action: action.into(), image: None, time: String::new() }, born: host::now() - 3.0, dying: None, h: 0.0, life: LIFE };
        let mut pm = tiny_skia::Pixmap::new(112, 63).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(120, 160, 200, 255));
        let mut t = Toasts { shown: vec![note(1, "Сохранён, но буфер был занят. Нажмите, чтобы дорисовать.", "draw:x"), note(2, "Скопирован и сохранён. Нажмите, чтобы дорисовать.", "draw:x")], imgs: [(1, Rc::new(Img::new(pm.clone()))), (2, Rc::new(Img::new(pm)))].into(), hover: false, paused_at: None };
        for s in &mut t.shown { s.h = card_h(&s.note, true); }
        for dark in [false, true] {
            host::set_dark(dark);
            host::snapshot(&mut t, W + PAD * 2.0, 240.0, 1.25, &format!("{dir}/note_{}.png", if dark { "dark" } else { "light" }), true, Some((W - 6.0, 200.0)));
        }
    }
}
