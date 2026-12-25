//! Вопрос Mimi Guard: программа заморожена и ждёт, что решит человек. Само окно не закрывается и фокус не забирает.

use crate::gfx::{Rgba, F};
use crate::host::{self, Spec, Ui, View};
use crate::sys::guard::{self as g, Case, Place, Verdict, Why};
use crate::util::*;
use crate::widgets::*;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const W: f32 = 500.0;
const PAD: f32 = 28.0;
const MSG: u32 = WM_APP + 0x47;

static WND: AtomicIsize = AtomicIsize::new(0);
static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Ask { cases: Vec<Case>, busy: bool, born: f64 }

pub fn create() {
    let h = host::create(Spec::layered("MimiGuard"), Box::new(Ask { cases: Vec::new(), busy: false, born: 0.0 }));
    WND.store(h as isize, Ordering::SeqCst);
}

/// из любого потока: список вопросов изменился
pub fn poke() { unsafe { PostMessageW(WND.load(Ordering::SeqCst) as HWND, MSG, 0, 0); } }

/// вопрос важнее других окон Mimi: окно телефона, получив фокус, закрыло бы его собой
pub fn raise() {
    let h = WND.load(Ordering::SeqCst) as HWND;
    if host::visible(h) { unsafe { SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } }
}

/// читать настройку и включить или выключить наблюдение
pub fn sync() { g::sync(poke); }

fn height(c: &Case) -> f32 { if c.autostart() { 296.0 } else { 276.0 } }

fn refresh() {
    let h = WND.load(Ordering::SeqCst) as HWND;
    let list = g::cases();
    super::phone::guard_changed();
    let errs = ERRORS.lock().map(|mut e| std::mem::take(&mut *e)).unwrap_or_default();
    for e in errs { super::notify::push("Mimi Guard", &e, "settings:guard", None); }
    let Some(first) = list.first().cloned() else { host::with_view(h, |v| { let a = unsafe { &mut *(v as *mut dyn View as *mut Ask) }; a.cases.clear(); a.busy = false; }); host::hide(h); return };
    let new = host::with_view(h, |v| {
        let a = unsafe { &mut *(v as *mut dyn View as *mut Ask) };
        let new = a.cases.first().map(|c| c.id) != Some(first.id);
        a.cases = list;
        if new { a.busy = false; a.born = host::now(); }
        new
    }).unwrap_or(false);
    if !new { host::redraw(h); return; }
    if flag("PetReact", true) { crate::pet::play(crate::scene::Scene::Shield, 15.0, "Стой! А ты кто такой?"); }
    let s = host::dpi_scale(h);
    let m = primary_monitor();
    let (w, hh) = (((W + PAD * 2.0) * s) as i32, ((height(&first) + PAD * 2.0) * s) as i32);
    unsafe { SetWindowPos(h, HWND_TOPMOST, m.left + (m.right - m.left - w) / 2, m.top + ((m.bottom - m.top) as f32 * 0.16) as i32, w, hh, SWP_NOACTIVATE); }
    if !host::visible(h) { host::show(h, false); }
    host::redraw(h);
    if flag("Voice", true) { crate::sounds::play("notify"); }
}

impl View for Ask {
    // вопрос нельзя закрыть, не ответив: программа осталась бы замороженной навсегда
    fn dismiss(&mut self, _hwnd: HWND) {}

    fn message(&mut self, _hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg != MSG { return None; }
        host::later(refresh);
        Some(0)
    }

    fn frame(&mut self, ui: &mut Ui) {
        let Some(c) = self.cases.first().cloned() else { return };
        let p = ui.p;
        let (x, y, h) = (PAD, PAD, height(&c));
        ui.c.shadow(x, y, W, h, 26.0, 18.0, p.shadow, if p.dark { 150 } else { 70 });
        ui.c.rrect(x, y, W, h, 26.0, p.bg);
        ui.c.rrect_stroke(x + 0.5, y + 0.5, W - 1.0, h - 1.0, 26.0, 1.0, if p.dark { Rgba(255, 255, 255, 20) } else { Rgba(74, 47, 40, 24) });
        let head = crate::art::get(crate::art::Pose::Head);
        ui.c.circle(x + 46.0, y + 46.0, 24.0, p.chip);
        let k = 42.0 / head.h() as f32;
        ui.c.image(&head, x + 46.0 - head.w() as f32 * k / 2.0, y + 25.0, head.w() as f32 * k, 42.0, 1.0);
        let more = self.cases.len() - 1;
        let tail = if more > 0 { format!("Ещё {}", plural(more, "вопрос", "вопроса", "вопросов")) } else { String::new() };
        ui.c.text(F::Medium, 13.0, x + 84.0, y + 36.0, p.muted, if c.autostart() && c.frozen.is_empty() { "Mimi Guard" } else if c.frozen.is_empty() { "Mimi Guard: остановить не удалось" } else { "Mimi Guard: программа остановлена" });
        ui.c.text_right(F::Medium, 13.0, x + W - 24.0, y + 36.0, p.muted, &tail);
        ui.c.text_fit(F::Extra, 19.0, x + 84.0, y + 60.0, W - 108.0, p.ink, &c.name());
        let mut ty = y + 100.0;
        for l in ui.c.wrap(F::Semi, 15.0, &{ let t = c.text(); let mut i = t.chars(); format!("{}{}.", i.next().map(|a| a.to_uppercase().to_string()).unwrap_or_default(), i.as_str()) }, W - 48.0).iter().take(3) {
            ui.c.text(F::Semi, 15.0, x + 24.0, ty, p.ink, l);
            ty += 21.0;
        }
        ty += 6.0;
        ui.c.text_fit(F::Medium, 13.0, x + 24.0, ty, W - 48.0, p.muted, match &c.why { Why::Start { place: Place::Extension, now, .. } => now, _ if c.nameless() => "Windows не говорит, какая именно.", _ => &c.exe });
        ty += 19.0;
        ui.c.text_fit(F::Medium, 13.0, x + 24.0, ty, W - 48.0, p.muted, if matches!(c.why, Why::Start { place: Place::Extension, .. }) { "Если компьютер не рабочий и расширение тебе незнакомо, отмени." } else if c.nameless() { "Закрой незнакомые программы и проверь компьютер антивирусом." } else if matches!(c.why, Why::Swap { .. }) && !c.can_jail() { "Проверь, что это за программа и чем она занята." } else if c.hollow() { "Это настоящая программа Windows, но внутри неё, похоже, работает чужой код." } else if c.shared() { "Эта программа Windows выполняет чужие команды: дело в том, кто её запустил." } else { "Издатель неизвестен: у программы нет подписи." });
        let by = y + h - 62.0;
        if self.busy { ui.c.text(F::Semi, 14.5, x + 24.0, by + 25.0, p.muted, "Выполняю…"); return; }
        // окно всплывает само: щелчок, который предназначался игре, решением не считаем
        let ready = ui.now - self.born > 0.7;
        let mut list = vec![(if c.can_jail() { "В карантин" } else if (c.shared() || c.nameless()) && c.frozen.is_empty() { "Понятно" } else { "Остановить" }, if c.can_jail() { Verdict::Jail } else { Verdict::Kill }, Btn::Primary)];
        if c.autostart() { list.push(("Без автозапуска", Verdict::Undo, Btn::Soft)); } else if c.can_jail() { list.push(("Остановить", Verdict::Kill, Btn::Soft)); }
        if c.only_entry() { list = vec![("Отменить", Verdict::Undo, Btn::Primary)]; }
        // неизвестно кого разрешить нельзя
        if !c.nameless() || c.autostart() { list.push(("Разрешить", Verdict::Allow, Btn::Outline)); }
        let bw = (W - 48.0 - 10.0 * (list.len() - 1) as f32) / list.len() as f32;
        for (i, (t, v, b)) in list.into_iter().enumerate() {
            if button(ui, x + 24.0 + i as f32 * (bw + 10.0), by, bw, 40.0, t, b) && ready {
                self.busy = true;
                let id = c.id;
                std::thread::spawn(move || {
                    if let Err(e) = g::decide(id, v) { if let Ok(mut l) = ERRORS.lock() { l.push(e); } }
                    poke();
                });
                ui.animate();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::guard::{Loot, Pid};

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let one = |why, exe: &str| Case { id: 1, exe: exe.into(), why, frozen: vec![Pid { id: 1, born: 1 }] };
        let a = one(Why::Loot(Loot::Decoy), r"C:\Users\Mimi\AppData\Local\Temp\Rar$EXa1234.5678\free_skins_2026\setup_free.exe");
        let b = one(Why::Start { place: Place::Service, name: "x".into(), was: None, now: String::new() }, r"C:\Users\Mimi\Downloads\setup_free.exe");
        let mut c = one(Why::Start { place: Place::Extension, name: "x".into(), was: None, now: "abcdefghijklmnop;https://example.invalid/update.xml".into() }, "Расширение браузера");
        c.frozen.clear();
        let mut d = one(Why::Loot(Loot::Wallet), r"C:\Windows\System32\notepad.exe");
        d.frozen.clear();
        let e = one(Why::Swap { safe: true }, r"C:\Users\Mimi\AppData\Roaming\update\helper.exe");
        let mut f = one(Why::Swap { safe: false }, "Неизвестная программа");
        f.frozen.clear();
        for (n, v) in [("ask5", vec![e]), ("ask6", vec![f]), ("ask1", vec![a.clone(), b.clone()]), ("ask2", vec![b]), ("ask3", vec![c]), ("ask4", vec![d])] {
            let h = height(&v[0]);
            host::snapshot(&mut Ask { cases: v, busy: false, born: 0.0 }, W + PAD * 2.0, h + PAD * 2.0, 1.5, &format!("{dir}/{n}.png"), true, None);
        }
    }
}
