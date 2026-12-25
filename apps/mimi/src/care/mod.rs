//! Mimi Care: наряды и уровень Mimi, итоги недели, телефон рядом, место на диске и «Почему тормозит?».

pub mod disk;
pub mod phone;
pub mod qr;
pub mod slow;

use crate::art::{self, Pose};
use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::puppet::Kind;
use crate::sys::diary;
use crate::util::*;
use crate::wear;
use crate::widgets::*;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab { Mimi, Week, Phone, Disk, Slow }
const TABS: [(Tab, &str, &str); 5] = [(Tab::Mimi, "Mimi", "mimi"), (Tab::Week, "Неделя", "week"), (Tab::Phone, "Телефон", "phone"), (Tab::Disk, "Место", "disk"), (Tab::Slow, "Тормозит?", "slow")];

const ROW: f32 = 64.0;

enum Phone { Off, Starting, On(phone::Server, Vec<bool>), Failed(String) }

struct Disk { drives: Vec<(String, u64, u64)>, root: Option<disk::Node>, drive: String, path: Vec<String>, sel: Vec<String>, bin: u64, run: Option<Arc<disk::Progress>>, ask: bool }

struct Slow { v: Vec<slow::Snap>, e: slow::Env, out: Vec<slow::Finding> }

pub struct Care {
    hwnd: HWND,
    tab: Tab,
    sc: Scroll,
    theme_msg: u32,
    toast: Option<(String, f64)>,
    xp: u32,
    doll: Option<(Option<wear::Wear>, Rc<Img>)>,
    try_on: Option<wear::Wear>,
    /// головы в нарядах для плиток: рисуются один раз
    heads: Vec<Option<Rc<Img>>>,
    week: diary::Week,
    clip: Option<PathBuf>,
    phone: Phone,
    disk: Disk,
    slow: Slow,
}

/// ответы из других потоков; забирает их таймер окна
static PHONE: Mutex<Option<Result<phone::Server, String>>> = Mutex::new(None);
static TREE: Mutex<Option<(String, disk::Node)>> = Mutex::new(None);
static SNAPS: Mutex<Vec<slow::Snap>> = Mutex::new(Vec::new());
static WATCH: AtomicBool = AtomicBool::new(false);

fn blank(tab: Tab) -> Care {
    Care { hwnd: std::ptr::null_mut(), tab, sc: Scroll::default(), theme_msg: theme_msg(), toast: None, xp: 0, doll: None, try_on: wear::current(), heads: Vec::new(), week: Default::default(), clip: None, phone: Phone::Off,
        disk: Disk { drives: Vec::new(), root: None, drive: String::new(), path: Vec::new(), sel: Vec::new(), bin: 0, run: None, ask: false }, slow: Slow { v: Vec::new(), e: Default::default(), out: Vec::new() } }
}

pub fn run(args: &[String]) {
    host::init_process();
    let want = args.first().and_then(|a| TABS.iter().find(|t| t.2 == a.to_lowercase()));
    unsafe {
        let h = FindWindowW(wide("MimiCare").as_ptr(), std::ptr::null());
        if !h.is_null() {
            if let Some(t) = want {
                let s = wide(t.2);
                let mut c = windows_sys::Win32::System::DataExchange::COPYDATASTRUCT { dwData: 0x5E7, cbData: (s.len() * 2) as u32, lpData: s.as_ptr() as _ };
                SendMessageW(h, WM_COPYDATA, 0, &mut c as *mut _ as isize);
            }
            if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
            SetForegroundWindow(h);
            return;
        }
    }
    let tab = want.map(|t| t.0).unwrap_or(Tab::Mimi);
    let h = host::create(Spec::app("MimiCare", "Mimi Care", 960.0, 760.0), Box::new(blank(tab)));
    host::with_view(h, |v| { let c = unsafe { &mut *(v as *mut dyn View as *mut Care) }; c.hwnd = h; c.open(tab); });
    host::set_timer(h, 1, 500);
    host::render(h);
    host::run();
}

/// рисунок Mimi в наряде
fn doll(w: Option<wear::Wear>) -> Option<Img> {
    Some(Img::new(wear::picture(Kind::Happy, include_bytes!("../../assets/img/mimi_happy.png"), w)?))
}

/// голова в наряде для плитки: нижнюю пустую часть рисунка не берём
fn head(w: Option<wear::Wear>) -> Option<Img> {
    let pm = wear::picture(Kind::Work, include_bytes!("../../assets/img/mimi_crawl_head.png"), w)?;
    pm.clone_rect(tiny_skia::IntRect::from_xywh(0, 30, pm.width(), 262.min(pm.height() - 30))?).map(Img::new)
}

fn newest_clip(from: u32) -> Option<PathBuf> {
    let old = std::time::Duration::from_secs(diary::today().saturating_sub(from) as u64 * 86400 + 86400);
    std::fs::read_dir(crate::replay::cfg().dir).ok()?.flatten().filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("mp4")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).filter(|(t, _)| t.elapsed().map(|a| a < old).unwrap_or(true)).max().map(|x| x.1)
}

impl Care {
    fn open(&mut self, t: Tab) {
        // телефон виден в сети только пока открыта его вкладка
        if t != Tab::Phone && !matches!(self.phone, Phone::Off) { self.phone = Phone::Off; shell_cmd("phone-off"); }
        if t != Tab::Slow { WATCH.store(false, Ordering::SeqCst); }
        self.tab = t;
        self.sc.reset();
        match t {
            Tab::Mimi => { self.xp = diary::xp(); }
            Tab::Week => self.show_week(diary::monday(diary::today())),
            Tab::Phone => if matches!(self.phone, Phone::Off | Phone::Failed(_)) {
                self.phone = Phone::Starting;
                if let Ok(mut p) = PHONE.lock() { *p = None; }
                std::thread::spawn(|| { let r = phone::start(); if let Ok(mut p) = PHONE.lock() { *p = Some(r); } });
            },
            Tab::Disk => { self.disk.drives = disk::drives(); self.disk.bin = disk::bin_size(); }
            Tab::Slow => if !WATCH.swap(true, Ordering::SeqCst) {
                self.slow = Slow { v: Vec::new(), e: slow::env(), out: Vec::new() };
                std::thread::spawn(|| {
                    let mut w = slow::Watch::new();
                    while WATCH.load(Ordering::SeqCst) {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        let s = w.snap();
                        if let Ok(mut v) = SNAPS.lock() { v.push(s); }
                    }
                });
            },
        }
        if !self.hwnd.is_null() { host::redraw(self.hwnd); }
    }

    fn show_week(&mut self, start: u32) { self.week = diary::week(start); self.clip = newest_clip(start).filter(|_| start + 7 > diary::today()); }
    fn say(&mut self, s: &str) { self.toast = Some((s.to_string(), host::now())); }

    fn scan(&mut self, drive: &str) {
        if let Some(r) = &self.disk.run { r.stop.store(true, Ordering::SeqCst); }
        let pr = Arc::new(disk::Progress::default());
        self.disk.run = Some(pr.clone());
        self.disk.root = None;
        self.disk.path.clear();
        self.disk.sel.clear();
        self.disk.drive = drive.to_string();
        let d = drive.to_string();
        std::thread::spawn(move || { let t = disk::scan(&d, &pr); if !pr.stop.load(Ordering::SeqCst) { if let Ok(mut g) = TREE.lock() { *g = Some((d, t)); } } });
    }

    fn full(&self, name: &str) -> PathBuf { let mut p = PathBuf::from(&self.disk.drive); for s in &self.disk.path { p.push(s); } p.join(name) }

    /// забрать готовое из потоков; true — перерисовать
    fn take(&mut self) -> bool {
        let mut ch = false;
        if let Some(r) = PHONE.lock().ok().and_then(|mut p| p.take()) {
            // ответ мог прийти, когда вкладку уже закрыли
            if self.tab == Tab::Phone { self.phone = match r { Ok(s) => { let q = qr::make(&s.url).unwrap_or_default(); Phone::On(s, q) } Err(e) => Phone::Failed(e) }; ch = true; }
            else { drop(r); shell_cmd("phone-off"); }
        }
        if let Some((d, t)) = TREE.lock().ok().and_then(|mut t| t.take()) { if d == self.disk.drive { self.disk.root = Some(t); self.disk.run = None; ch = true; } }
        let v = SNAPS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
        if !v.is_empty() && self.tab == Tab::Slow {
            self.slow.v.extend(v);
            let n = self.slow.v.len();
            if n > 90 { self.slow.v.drain(..n - 90); }
            if n % 15 == 0 { self.slow.e = slow::env(); }
            if n >= 6 { self.slow.out = slow::explain(&self.slow.v, &self.slow.e); }
            ch = true;
        }
        ch
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.image(&art::get(Pose::Head), 20.0, 13.0, 38.0, 38.0, 1.0);
        let mut x = 76.0;
        for (t, n, _) in TABS {
            let w = ui.c.text_width(F::Bold, 14.5, n) + 34.0;
            ui.nodrag(x, 12.0, w, 40.0);
            let (on, hov) = (self.tab == t, ui.hover(x, 12.0, w, 40.0));
            if on { ui.c.rrect(x, 12.0, w, 40.0, 13.0, p.nav); } else if hov { ui.c.rrect(x, 12.0, w, 40.0, 13.0, p.press); ui.cursor(Cursor::Hand); }
            ui.c.text_center(F::Bold, 14.5, x + w / 2.0, 37.0, if on { p.on_nav } else if hov { p.ink } else { p.muted }, n);
            if ui.clicked(x, 12.0, w, 40.0) && !on { self.open(t); }
            x += w + 6.0;
        }
    }

    // -------------------------------------------------------------- Mimi

    fn page_mimi(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        let (lvl, have, need) = diary::level(self.xp);
        if self.doll.as_ref().map(|d| d.0) != Some(self.try_on) { if let Some(i) = doll(self.try_on) { self.doll = Some((self.try_on, Rc::new(i))); } }
        let h = 300.0;
        ui.c.rrect(x, y, w, h, 26.0, p.voice);
        if let Some((_, i)) = &self.doll { let ih = h - 6.0; let iw = ih * i.w() as f32 / i.h() as f32; ui.c.image(&i.clone(), x + w - iw - 30.0, y + h - ih, iw, ih, 1.0); }
        ui.c.text(F::Extra, 34.0, x + 30.0, y + 66.0, p.on_voice, &format!("{lvl} уровень"));
        let bw = (w - 300.0).min(420.0);
        progress(ui.c, x + 30.0, y + 92.0, bw, 12.0, have as f32 / need as f32, p.on_voice.a(50), p.accent);
        ui.c.text(F::Semi, 14.0, x + 30.0, y + 130.0, p.on_voice.a(210), &format!("До следующего: {}", plural(((need - have) as usize).div_ceil(10), "очко", "очка", "очков")));
        for (i, l) in ui.c.wrap(F::Medium, 14.0, "Mimi растёт, пока ты рядом: за время за компьютером, каждый новый день и законченные помидоры.", bw).iter().enumerate() { ui.c.text(F::Medium, 14.0, x + 30.0, y + 168.0 + i as f32 * 21.0, p.on_voice.a(180), l); }
        y += h + 28.0;

        y = group_title(ui, x, y, "Наряды");
        let worn = wear::current();
        let auto = setting("PetWear").as_deref() == Some(wear::SEASON);
        group(ui, x, y, w, ROW);
        row_text(ui, x, y, w, ROW, "Одеваться по сезону", "Наряд меняется сам: колпак к Новому году, венок весной, шляпа летом", 90.0);
        if toggle(ui, x + w - 64.0, y + 22.0, auto) { set_setting("PetWear", if auto { "" } else { wear::SEASON }); self.try_on = wear::current(); broadcast_settings(); }
        y += ROW + 16.0;
        if self.heads.is_empty() { self.heads = std::iter::once(None).chain(wear::ALL.iter().map(|i| Some(i.wear))).map(|w| head(w).map(Rc::new)).collect(); }
        let cols = ((w + 14.0) / 200.0).floor().max(2.0);
        let (tw, th) = ((w + 14.0) / cols - 14.0, 176.0);
        for i in 0..=wear::ALL.len() {
            let it = if i == 0 { None } else { Some(&wear::ALL[i - 1]) };
            let (wr, name) = it.map(|i| (Some(i.wear), i.name)).unwrap_or((None, "Без наряда"));
            let (tx, ty) = (x + (i as f32 % cols) * (tw + 14.0), y + (i as f32 / cols).floor() * (th + 14.0));
            let open = it.is_none_or(|i| i.open(lvl));
            let (on, look, hov) = (worn == wr, self.try_on == wr, ui.hover(tx, ty, tw, th));
            ui.c.rrect(tx, ty, tw, th, 20.0, if hov { p.press } else { p.card });
            if on || look { ui.c.rrect_stroke(tx + 1.0, ty + 1.0, tw - 2.0, th - 2.0, 19.0, 2.0, if on { p.accent } else { p.line }); }
            if hov { ui.cursor(Cursor::Hand); }
            if let Some(Some(h)) = self.heads.get(i) { let ih = 112.0; let iw = ih * h.w() as f32 / h.h() as f32; ui.c.image(&h.clone(), tx + (tw - iw) / 2.0, ty + 6.0, iw, ih, if open { 1.0 } else { 0.45 }); }
            ui.c.text_center(F::Bold, 14.0, tx + tw / 2.0, ty + 137.0, if open { p.ink } else { p.muted }, name);
            let note = if on { "Надето".into() } else if !open { format!("Откроется на {} уровне", it.map_or(1, |i| i.level)) } else if it.is_some_and(|i| i.level > lvl) { "Сейчас сезон".into() } else { String::new() };
            ui.c.text_center(F::Medium, 12.5, tx + tw / 2.0, ty + 157.0, if on { p.accent } else { p.muted }, &note);
            if ui.clicked(tx, ty, tw, th) {
                self.try_on = wr;
                if open { set_setting("PetWear", it.map(|i| i.id).unwrap_or("")); broadcast_settings(); }
                else { self.say(&format!("Пока только примерка: наряд откроется на {} уровне", it.map_or(1, |i| i.level))); }
            }
        }
        y + ((wear::ALL.len() + 1) as f32 / cols).ceil() * (th + 14.0) + 14.0
    }

    // -------------------------------------------------------------- неделя

    fn page_week(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        let k = self.week.clone();
        let now = diary::monday(diary::today());
        let d = |n: u32| { let (d, m) = diary::date(n); format!("{d:02}.{m:02}") };
        ui.c.text(F::Extra, 26.0, x, y + 30.0, p.ink, if k.start == now { "Эта неделя" } else { "Итоги недели" });
        ui.c.text(F::Semi, 14.5, x, y + 56.0, p.muted, &format!("{} – {}", d(k.start), d(k.start + 6)));
        let later = if k.start < now { 120.0 } else { 0.0 };
        if button(ui, x + w - 110.0 - later, y + 12.0, 110.0, 38.0, "Раньше", Btn::Soft) && k.start + 63 > now { self.show_week(k.start - 7); }
        if k.start < now && button(ui, x + w - 110.0, y + 12.0, 110.0, 38.0, "Позже", Btn::Soft) { self.show_week(k.start + 7); }
        y += 80.0;
        if k.total() == 0 {
            group(ui, x, y, w, 90.0);
            row_text(ui, x, y, w, 90.0, "Пока пусто", "Mimi начала считать только что. Загляни через день-другой", 20.0);
            return y + 118.0;
        }
        let tw = (w - 32.0) / 3.0;
        let diff = k.total() as i64 - k.before as i64;
        let cmp = if k.before == 0 { String::new() } else if diff == 0 { "как на прошлой".into() } else { format!("на {} {}, чем на прошлой", diary::fmt_min(diff.unsigned_abs() as u32), if diff > 0 { "больше" } else { "меньше" }) };
        for (i, (t, v, n)) in [("За компьютером", diary::fmt_min(k.total()), cmp), ("В играх", diary::fmt_min(k.play()), k.games.first().map(|g| g.0.clone()).unwrap_or_default()), ("Помидоры", k.pom.to_string(), if k.clips > 0 { format!("и {}", plural(k.clips as usize, "откат", "отката", "откатов")) } else { String::new() })].iter().enumerate() {
            let tx = x + i as f32 * (tw + 16.0);
            ui.c.rrect(tx, y, tw, 112.0, 22.0, p.surface);
            ui.c.text(F::Semi, 14.0, tx + 20.0, y + 32.0, p.muted, t);
            ui.c.text_fit(F::Extra, 25.0, tx + 20.0, y + 66.0, tw - 40.0, p.ink, v);
            ui.c.text_fit(F::Medium, 13.0, tx + 20.0, y + 92.0, tw - 40.0, p.muted, n);
        }
        y += 140.0;
        y = group_title(ui, x, y, "По дням");
        group(ui, x, y, w, 190.0);
        let mx = k.days.iter().copied().max().unwrap_or(1).max(60) as f32;
        let bw = (w - 40.0) / 7.0;
        for (i, m) in k.days.iter().enumerate() {
            let (bx, h) = (x + 20.0 + i as f32 * bw, 104.0 * *m as f32 / mx);
            if *m > 0 { ui.c.rrect(bx + bw * 0.2, y + 146.0 - h.max(6.0), bw * 0.6, h.max(6.0), 6.0, p.accent); ui.c.text_center(F::Semi, 12.5, bx + bw / 2.0, y + 136.0 - h.max(6.0), p.ink, &if *m < 60 { format!("{m} мин") } else { format!("{:.1} ч", *m as f32 / 60.0).replace('.', ",") }); }
            ui.c.text_center(F::Semi, 13.5, bx + bw / 2.0, y + 172.0, p.muted, ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"][i]);
        }
        y += 218.0;
        if !k.games.is_empty() {
            y = group_title(ui, x, y, "Во что играли");
            let n = k.games.len().min(6);
            group(ui, x, y, w, n as f32 * 52.0);
            for (i, (g, m)) in k.games.iter().take(n).enumerate() {
                let ry = y + i as f32 * 52.0;
                if i > 0 { hairline(ui, x, ry, w); }
                ui.c.text_fit(F::Bold, 15.0, x + 20.0, ry + 32.0, w - 220.0, p.ink, g);
                ui.c.text_right(F::Semi, 14.0, x + w - 20.0, ry + 32.0, p.muted, &diary::fmt_min(*m));
            }
            y += n as f32 * 52.0 + 28.0;
        }
        if let Some(c) = self.clip.clone() {
            y = group_title(ui, x, y, "Последний откат");
            group(ui, x, y, w, ROW);
            row_text(ui, x, y, w, ROW, &c.file_stem().unwrap_or_default().to_string_lossy(), "Видео с этой недели", 150.0);
            if button(ui, x + w - 124.0, y + 13.0, 104.0, 38.0, "Открыть", Btn::Primary) { shell_open(&c.to_string_lossy(), None, None, None); }
            y += ROW + 28.0;
        }
        ui.c.text(F::Medium, 13.0, x + 4.0, y, p.muted, "Всё это хранится только на твоём компьютере.");
        y + 24.0
    }

    // -------------------------------------------------------------- телефон

    fn give(&mut self, v: Vec<PathBuf>) {
        if let Phone::On(s, _) = &self.phone { if let Ok(mut g) = s.sh.lock() { for p in v { if p.is_file() && !g.give.contains(&p) { g.give.push(p); } } } }
    }

    /// Приложение Mimi. Включают и подключают его в окне оболочки: этому окну, как любой обычной программе, доверить такое нельзя
    fn phone_app(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
        use crate::link::store;
        let (on, n) = (store::on(), store::count());
        let y = group_title(ui, x, y, "Приложение Mimi");
        let give = on && n > 0;
        group(ui, x, y, w, if give { ROW * 2.0 } else { ROW });
        let d = if !on { "Пульт, буфер обмена, файлы и вопросы Guard на телефоне".to_string() } else if n == 0 { "Включено, телефон ещё не подключён".to_string() } else { format!("Подключено: {}", plural(n, "телефон", "телефона", "телефонов")) };
        row_text(ui, x, y, w, ROW, "Mimi на телефоне", &d, 150.0);
        if button(ui, x + w - 144.0, y + 13.0, 124.0, 38.0, if give { "Настроить" } else { "Подключить" }, if give { Btn::Soft } else { Btn::Primary }) && !shell_cmd("phone") { self.say("Оболочка Mimi сейчас не запущена."); }
        if !give { return y + ROW + 28.0; }
        hairline(ui, x, y + ROW, w);
        row_text(ui, x, y + ROW, w, ROW, "Отправить файл", "Появится в приложении, во вкладке «Обмен»", 150.0);
        if button(ui, x + w - 144.0, y + ROW + 13.0, 124.0, 38.0, "Выбрать…", Btn::Primary) {
            let hw = self.hwnd;
            host::later(move || if let Some(f) = crate::dialogs::pick_file(hw, "Файл для телефона", "Все файлы", "*.*") { let ok = shell_cmd(&format!("phone-give:{}", f.to_string_lossy())); host::with_view(hw, |v| unsafe { &mut *(v as *mut dyn View as *mut Care) }.say(if ok { "Файл ждёт в приложении." } else { "Оболочка Mimi сейчас не запущена." })); host::redraw(hw); });
        }
        y + ROW * 2.0 + 28.0
    }

    fn page_phone(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        ui.c.text(F::Extra, 26.0, x, y + 30.0, p.ink, "Телефон рядом");
        ui.c.text(F::Semi, 14.5, x, y + 56.0, p.muted, "Фото и файлы по Wi-Fi, без кабеля и облака.");
        y += 80.0;
        y = self.phone_app(ui, x, y, w);
        y = group_title(ui, x, y, "Любой телефон, без приложения");
        let (url, code, give, got, now, seen) = match &self.phone {
            Phone::On(s, q) => { let Ok(g) = s.sh.lock() else { return y }; (s.url.clone(), q.clone(), g.give.clone(), g.got.clone(), g.now.clone(), g.visits > 0) }
            Phone::Failed(e) => {
                group(ui, x, y, w, 90.0);
                row_text(ui, x, y, w, 90.0, "Не получилось", e, 170.0);
                if button(ui, x + w - 144.0, y + 26.0, 124.0, 38.0, "Ещё раз", Btn::Primary) { host::later({ let h = self.hwnd; move || { host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Care) }.open(Tab::Phone)); } }); }
                return y + 118.0;
            }
            _ => { group(ui, x, y, w, 90.0); row_text(ui, x, y, w, 90.0, "Готовлю страницу для телефона…", "Это займёт пару секунд", 20.0); return y + 118.0; }
        };
        let h = 280.0;
        group(ui, x, y, w, h);
        // код всегда чёрный на белом: иначе часть камер его не читает
        let (q, cell) = (232.0, 232.0 / (qr::SIDE + 8) as f32);
        ui.c.rrect(x + 24.0, y + 24.0, q, q, 14.0, Rgba::rgb(255, 255, 255));
        let s = ui.c.s;
        let snap = |v: f32| (v * s).round() / s;
        for (i, _) in code.iter().enumerate().filter(|(_, b)| **b) {
            let (cx, cy) = ((i % qr::SIDE + 4) as f32, (i / qr::SIDE + 4) as f32);
            let (x0, y0, x1, y1) = (snap(x + 24.0 + cx * cell), snap(y + 24.0 + cy * cell), snap(x + 24.0 + (cx + 1.0) * cell), snap(y + 24.0 + (cy + 1.0) * cell));
            ui.c.rect(x0, y0, x1 - x0, y1 - y0, Rgba::rgb(0, 0, 0));
        }
        let (tx, tw) = (x + q + 52.0, w - q - 76.0);
        ui.c.text(F::Extra, 18.0, tx, y + 54.0, p.ink, if seen { "Телефон подключился" } else { "Наведи камеру телефона на код" });
        let mut ty = y + 84.0;
        for l in ui.c.wrap(F::Medium, 14.0, "Телефон должен быть в той же сети, что и компьютер. Страница работает, пока открыта эта вкладка. Адрес никому не показывай: по нему можно забрать файлы из списка ниже.", tw) { ui.c.text(F::Medium, 14.0, tx, ty, p.muted, &l); ty += 20.0; }
        ty += 6.0;
        if button(ui, tx, ty, 170.0, 38.0, "Скопировать адрес", Btn::Soft) { clipboard_set_text(&url); self.say("Адрес скопирован."); }
        if let Some((n, a, b)) = &now {
            ui.c.text_fit(F::Semi, 13.5, tx, y + h - 40.0, tw, p.ink, &format!("Принимаю: {n}"));
            progress(ui.c, tx, y + h - 28.0, tw, 8.0, *a as f32 / (*b).max(1) as f32, p.chip, p.accent);
        }
        y += h + 28.0;

        y = group_title(ui, x, y, "Для телефона");
        group(ui, x, y, w, ROW * (give.len() + 1) as f32);
        row_text(ui, x, y, w, ROW, "Добавить файл", "Или скопируй файлы в Mimi Files и нажми здесь Ctrl+V", 150.0);
        if button(ui, x + w - 124.0, y + 13.0, 104.0, 38.0, "Выбрать…", Btn::Primary) {
            let hw = self.hwnd;
            host::later(move || if let Some(f) = crate::dialogs::pick_file(hw, "Файл для телефона", "Все файлы", "*.*") { host::with_view(hw, |v| unsafe { &mut *(v as *mut dyn View as *mut Care) }.give(vec![f])); host::redraw(hw); });
        }
        for (i, f) in give.iter().enumerate() {
            let ry = y + (i + 1) as f32 * ROW;
            hairline(ui, x, ry, w);
            row_text(ui, x, ry, w, ROW, &f.file_name().unwrap_or_default().to_string_lossy(), &fmt_size(f.metadata().map(|m| m.len()).unwrap_or(0)), 150.0);
            if button(ui, x + w - 124.0, ry + 13.0, 104.0, 38.0, "Убрать", Btn::Outline) { if let Phone::On(s, _) = &self.phone { if let Ok(mut g) = s.sh.lock() { g.give.retain(|a| a != f); } } }
        }
        y += ROW * (give.len() + 1) as f32 + 28.0;
        y = group_title(ui, x, y, "С телефона");
        let n = got.len().min(8);
        group(ui, x, y, w, ROW * (n + 1) as f32);
        row_text(ui, x, y, w, ROW, if got.is_empty() { "Пока ничего" } else { "Папка с файлами" }, &phone::folder().to_string_lossy(), 150.0);
        if button(ui, x + w - 124.0, y + 13.0, 104.0, 38.0, "Открыть", Btn::Soft) { let d = phone::folder(); let _ = std::fs::create_dir_all(&d); spawn_mimi(&["--files", &d.to_string_lossy()]); }
        for (i, (f, s)) in got.iter().take(n).enumerate() {
            let ry = y + (i + 1) as f32 * ROW;
            hairline(ui, x, ry, w);
            row_text(ui, x, ry, w, ROW, &f.file_name().unwrap_or_default().to_string_lossy(), &fmt_size(*s), 20.0);
        }
        y + ROW * (n + 1) as f32 + 28.0
    }

    // -------------------------------------------------------------- место

    fn page_disk(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        ui.c.text(F::Extra, 26.0, x, y + 30.0, p.ink, "Куда делось место?");
        y += 52.0;
        let mut dx = x;
        for (d, t, f) in self.disk.drives.clone() {
            let dw = 210.0;
            if dx + dw > x + w { dx = x; y += 92.0; }
            let on = d == self.disk.drive;
            ui.c.rrect(dx, y, dw, 80.0, 20.0, p.surface);
            if on { ui.c.rrect_stroke(dx + 1.0, y + 1.0, dw - 2.0, 78.0, 19.0, 2.0, p.accent); }
            ui.c.text(F::Extra, 17.0, dx + 18.0, y + 31.0, p.ink, &format!("Диск {}", &d[..1]));
            ui.c.text_right(F::Medium, 12.5, dx + dw - 18.0, y + 30.0, p.muted, &format!("свободно {}", fmt_size(f)));
            progress(ui.c, dx + 18.0, y + 48.0, dw - 36.0, 10.0, (t - f) as f32 / t as f32, p.chip, if (f as f32) < t as f32 * 0.1 { p.danger } else { p.accent });
            if ui.hover(dx, y, dw, 80.0) { ui.cursor(Cursor::Hand); }
            if ui.clicked(dx, y, dw, 80.0) { self.scan(&d); }
            dx += dw + 12.0;
        }
        y += 104.0;
        if self.disk.bin > 0 {
            group(ui, x, y, w, ROW);
            row_text(ui, x, y, w, ROW, "Корзина", &format!("Занимает {}", fmt_size(self.disk.bin)), 170.0);
            if button(ui, x + w - 144.0, y + 13.0, 124.0, 38.0, "Очистить", Btn::Outline) {
                let h = self.hwnd;
                // Windows сама переспросит
                host::later(move || { unsafe { windows_sys::Win32::UI::Shell::SHEmptyRecycleBinW(h, std::ptr::null(), 0); } host::with_view(h, |v| { let c = unsafe { &mut *(v as *mut dyn View as *mut Care) }; c.disk.bin = disk::bin_size(); c.disk.drives = disk::drives(); }); host::redraw(h); });
            }
            y += ROW + 24.0;
        }
        if let Some(r) = &self.disk.run {
            let used = self.disk.drives.iter().find(|d| d.0 == self.disk.drive).map(|d| d.1 - d.2).unwrap_or(1);
            let b = r.bytes.load(Ordering::Relaxed);
            group(ui, x, y, w, 90.0);
            ui.c.text(F::Bold, 15.0, x + 20.0, y + 36.0, p.ink, &format!("Считаю: {} в {}", fmt_size(b), plural(r.files.load(Ordering::Relaxed) as usize, "файле", "файлах", "файлах")));
            progress(ui.c, x + 20.0, y + 56.0, w - 40.0, 10.0, (b as f32 / used as f32).min(0.99), p.chip, p.accent);
            return y + 118.0;
        }
        let Some(root) = &self.disk.root else { ui.c.text(F::Semi, 15.0, x + 4.0, y + 20.0, p.muted, "Выбери диск, и я посчитаю, что на нём самое тяжёлое."); return y + 50.0 };
        let Some(node) = disk::at(root, &self.disk.path).cloned() else { self.disk.path.clear(); return y };
        // путь
        if !self.disk.path.is_empty() && button(ui, x, y, 96.0, 36.0, "Назад", Btn::Soft) { self.disk.path.pop(); self.disk.sel.clear(); }
        let px = if self.disk.path.is_empty() { x + 4.0 } else { x + 112.0 };
        ui.c.text_fit(F::Bold, 15.0, px, y + 24.0, w - 260.0, p.ink, &self.full("").to_string_lossy());
        ui.c.text_right(F::Bold, 15.0, x + w - 4.0, y + 24.0, p.muted, &fmt_size(node.size));
        y += 50.0;
        // карта: самые тяжёлые и всё остальное одним куском
        let top: Vec<&disk::Node> = node.kids.iter().take(24).collect();
        let rest = node.size.saturating_sub(top.iter().map(|k| k.size).sum());
        let mut sizes: Vec<f64> = top.iter().map(|k| k.size as f64).collect();
        if rest > 0 { sizes.push(rest as f64); }
        let mut go = None;
        for (i, (rx, ry, rw, rh)) in disk::treemap(&sizes, x, y, w, 280.0).into_iter().enumerate() {
            let (bx, by, bw, bh) = (rx + 1.5, ry + 1.5, rw - 3.0, rh - 3.0);
            if bw < 2.0 || bh < 2.0 { continue; }
            let k = top.get(i);
            let hov = ui.hover(bx, by, bw, bh);
            let col = match k { None => p.chip, Some(k) if k.dir => p.accent.mix(p.surface, (0.10 + i as f32 * 0.035).min(0.62)), Some(_) => p.pink.mix(p.surface, 0.35) };
            ui.c.rrect(bx, by, bw, bh, 9.0f32.min(bw / 2.0).min(bh / 2.0), if hov { col.mix(p.ink, 0.12) } else { col });
            if bw > 70.0 && bh > 40.0 {
                let ink = if k.is_none() || i > 8 { p.ink } else { p.on_accent };
                ui.c.text_fit(F::Bold, 13.5, bx + 10.0, by + 21.0, bw - 20.0, ink, k.map(|k| k.name.as_str()).unwrap_or("Остальное"));
                ui.c.text_fit(F::Medium, 12.5, bx + 10.0, by + 37.0, bw - 20.0, ink, &fmt_size(k.map(|k| k.size).unwrap_or(rest)));
            }
            if let Some(k) = k.filter(|k| k.dir) { if hov { ui.cursor(Cursor::Hand); } if ui.clicked(bx, by, bw, bh) { go = Some(k.name.clone()); } }
        }
        y += 304.0;
        // список
        let picked: u64 = node.kids.iter().filter(|k| self.disk.sel.contains(&k.name)).map(|k| k.size).sum();
        if !self.disk.sel.is_empty() {
            ui.c.rrect(x, y, w, 60.0, 16.0, p.voice);
            ui.c.text(F::Semi, 14.5, x + 20.0, y + 36.0, p.on_voice, &format!("Выбрано: {}, {}", self.disk.sel.len(), fmt_size(picked)));
            if button(ui, x + w - 144.0, y + 11.0, 124.0, 38.0, "В корзину", Btn::Primary) { self.disk.ask = true; }
            y += 76.0;
        }
        let n = node.kids.len().min(40);
        if n > 0 { group(ui, x, y, w, n as f32 * 52.0); }
        for (i, k) in node.kids.iter().take(n).enumerate() {
            let ry = y + i as f32 * 52.0;
            if i > 0 { hairline(ui, x, ry, w); }
            let steam = k.kids.iter().any(|q| q.name.eq_ignore_ascii_case("steamapps"));
            let no = disk::guarded(&self.full(&k.name).to_string_lossy()).or(steam.then_some("Игры удаляй через Steam"));
            let on = self.disk.sel.contains(&k.name);
            if no.is_none() && checkbox(ui, x + 18.0, ry + 15.0, on, "") { if on { self.disk.sel.retain(|s| *s != k.name); } else { self.disk.sel.push(k.name.clone()); } }
            icon(ui.c, if k.dir { Ic::Folder } else { Ic::Doc }, x + 54.0, ry + 16.0, 20.0, p.muted);
            let nw = ui.c.text_fit(F::Bold, 14.5, x + 86.0, ry + 32.0, w - 420.0, p.ink, &k.name);
            if let Some(t) = no { ui.c.text_fit(F::Medium, 12.5, x + 98.0 + nw, ry + 31.5, w - 260.0 - nw - 98.0, p.muted, t); }
            ui.c.text_right(F::Semi, 14.0, x + w - 20.0, ry + 32.0, p.ink, &fmt_size(k.size));
            if k.dir { if ui.hover(x + 50.0, ry, w - 50.0, 52.0) { ui.cursor(Cursor::Hand); } if ui.clicked(x + 50.0, ry, w - 50.0, 52.0) { go = Some(k.name.clone()); } }
        }
        if let Some(g) = go { self.disk.path.push(g); self.disk.sel.clear(); self.sc.reset(); }
        y + n as f32 * 52.0 + 28.0
    }

    fn ask_delete(&mut self, ui: &mut Ui) {
        if !self.disk.ask { return; }
        let p = ui.p;
        let (w, h) = (440.0, 196.0);
        let (x, y) = modal(ui, w, h);
        ui.c.text(F::Extra, 19.0, x + 26.0, y + 42.0, p.ink, "Убрать в корзину?");
        let names = self.disk.sel.join(", ");
        for (i, l) in ui.c.wrap(F::Medium, 14.0, &names, w - 52.0).iter().take(3).enumerate() { ui.c.text_fit(F::Medium, 14.0, x + 26.0, y + 70.0 + i as f32 * 20.0, w - 52.0, p.muted, l); }
        if button(ui, x + w - 262.0, y + h - 60.0, 112.0, 40.0, "Отмена", Btn::Soft) || ui.key(VK_ESCAPE) { self.disk.ask = false; }
        if button(ui, x + w - 140.0, y + h - 60.0, 114.0, 40.0, "В корзину", Btn::Primary) {
            self.disk.ask = false;
            let v: Vec<PathBuf> = self.disk.sel.iter().map(|n| self.full(n)).filter(|p| disk::guarded(&p.to_string_lossy()).is_none()).collect();
            let hw = self.hwnd;
            host::later(move || {
                crate::files::fs::recycle(hw, &v);
                host::with_view(hw, |c| {
                    let c = unsafe { &mut *(c as *mut dyn View as *mut Care) };
                    // верим диску, а не ответу: часть могла остаться занятой
                    let gone: Vec<&PathBuf> = v.iter().filter(|p| !p.exists()).collect();
                    for g in &gone { let mut q = c.disk.path.clone(); q.push(g.file_name().unwrap_or_default().to_string_lossy().into_owned()); if let Some(r) = &mut c.disk.root { disk::cut(r, &q); } }
                    c.disk.sel.clear();
                    c.disk.bin = disk::bin_size();
                    c.disk.drives = disk::drives();
                    c.say(if gone.len() == v.len() { "Готово. Место освободится, когда очистишь корзину." } else { "Часть файлов занята или защищена, они остались на месте." });
                });
                host::redraw(hw);
            });
        }
        end_modal(ui);
    }

    // -------------------------------------------------------------- тормозит

    fn page_slow(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        let n = self.slow.v.len();
        let ready = n >= 6;
        ui.c.rrect(x, y, w, 150.0, 26.0, p.voice);
        let bad = self.slow.out.iter().any(|f| f.level != slow::Level::Note);
        let img = art::get(if !ready { Pose::Work } else if bad { Pose::Oops } else { Pose::Happy });
        let iw = 132.0 * img.w() as f32 / img.h() as f32;
        ui.c.image(&img, x + w - iw - 28.0, y + 18.0, iw, 132.0, 1.0);
        ui.c.text(F::Extra, 26.0, x + 28.0, y + 50.0, p.on_voice, if !ready { "Смотрю, что происходит…" } else if bad { "Нашла причину" } else { "Всё в порядке" });
        for (i, l) in ui.c.wrap(F::Medium, 14.0, "Тормозит игра? Не закрывай это окно, вернись в игру на минуту и загляни сюда снова. Я запомню, что было за последние полторы минуты.", w - iw - 90.0).iter().take(3).enumerate() { ui.c.text(F::Medium, 14.0, x + 28.0, y + 80.0 + i as f32 * 20.0, p.on_voice.a(190), l); }
        y += 176.0;
        if let Some(s) = self.slow.v.last() {
            let mut t = vec![("Процессор", format!("{:.0}%", s.cpu)), ("Память", format!("{:.0}%", s.mem.0 as f32 / s.mem.1.max(1) as f32 * 100.0)), ("Диск", format!("{:.0}%", s.disk))];
            if let Some(g) = s.gpu.load { t.push(("Видеокарта", format!("{g:.0}%"))); }
            if let Some(g) = s.gpu.temp { t.push(("Нагрев карты", format!("{g}°"))); }
            let tw = (w - 12.0 * (t.len() - 1) as f32) / t.len() as f32;
            for (i, (a, b)) in t.iter().enumerate() {
                let tx = x + i as f32 * (tw + 12.0);
                ui.c.rrect(tx, y, tw, 78.0, 18.0, p.surface);
                ui.c.text_fit(F::Semi, 13.0, tx + 16.0, y + 28.0, tw - 24.0, p.muted, a);
                ui.c.text(F::Extra, 22.0, tx + 16.0, y + 58.0, p.ink, b);
            }
            y += 104.0;
        }
        if !ready { return y; }
        for f in self.slow.out.clone() {
            let bw = if f.fix.is_some() { 190.0 } else { 0.0 };
            let lines = ui.c.wrap(F::Medium, 14.0, &f.text, w - 84.0 - bw);
            let h = 58.0 + lines.len() as f32 * 20.0;
            group(ui, x, y, w, h);
            let col = match f.level { slow::Level::Bad => p.danger, slow::Level::Warn => p.warn, slow::Level::Note => p.muted };
            icon(ui.c, if f.level == slow::Level::Note { Ic::Info } else { Ic::Warn }, x + 20.0, y + 19.0, 22.0, col);
            ui.c.text(F::Extra, 16.0, x + 58.0, y + 35.0, p.ink, &f.title);
            for (i, l) in lines.iter().enumerate() { ui.c.text(F::Medium, 14.0, x + 58.0, y + 60.0 + i as f32 * 20.0, p.muted, l); }
            if let Some((t, a)) = f.fix {
                if button(ui, x + w - bw + 4.0, y + (h - 38.0) / 2.0, bw - 24.0, 38.0, t, Btn::Soft) {
                    match a { "monitor" => { spawn_mimi(&["--monitor"]); } "disk" => { let h = self.hwnd; host::later(move || { host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Care) }.open(Tab::Disk)); }); } a => { spawn_mimi(&["--settings", a]); } }
                }
            }
            y += h + 14.0;
        }
        if self.slow.out.is_empty() { ui.c.text(F::Semi, 14.5, x + 4.0, y + 16.0, p.muted, "Ничего подозрительного за это время не было."); y += 40.0; }
        y + 14.0
    }
}

impl View for Care {
    fn frame(&mut self, ui: &mut Ui) {
        self.take();
        let p = ui.p;
        ui.c.clear(p.bg);
        chrome(ui, 0.0);
        self.tabs(ui);
        let (cy, ch) = (64.0, ui.h - 64.0);
        let mut sc = std::mem::take(&mut self.sc);
        let off = scroll_begin(ui, 0xCA2E, &mut sc, 0.0, cy, ui.w, ch);
        self.sc = sc;
        let w = (ui.w - 64.0).min(860.0);
        let (x, top) = ((ui.w - w) / 2.0, cy + 12.0 - off);
        let end = match self.tab { Tab::Mimi => self.page_mimi(ui, x, top, w), Tab::Week => self.page_week(ui, x, top, w), Tab::Phone => self.page_phone(ui, x, top, w), Tab::Disk => self.page_disk(ui, x, top, w), Tab::Slow => self.page_slow(ui, x, top, w) };
        let mut sc = std::mem::take(&mut self.sc);
        scroll_end(ui, 0xCA2E, &mut sc, 0.0, cy, ui.w, ch, end - top + 28.0);
        self.sc = sc;
        if let Some((t, at)) = self.toast.clone() {
            if ui.now - at > 4.0 { self.toast = None; } else {
                let tw = ui.c.text_width(F::Semi, 14.0, &t) + 40.0;
                let (tx, ty) = ((ui.w - tw) / 2.0, ui.h - 64.0);
                ui.c.rrect(tx, ty, tw, 42.0, 21.0, p.voice);
                ui.c.text(F::Semi, 14.0, tx + 20.0, ty + 26.5, p.on_voice, &t);
            }
        }
        if self.tab == Tab::Phone && ui.key_mod(0x56, true, false) { let v = clipboard_files().0; if v.is_empty() { self.say("В буфере нет файлов."); } else { self.give(v); } }
        self.ask_delete(ui);
        if ui.key_mod(0x57, true, false) || !self.disk.ask && ui.key(VK_ESCAPE) { unsafe { PostMessageW(ui.hwnd, WM_CLOSE, 0, 0); } }
    }

    fn timer(&mut self, _hwnd: HWND, id: usize) -> bool { id == 1 && (self.take() || self.toast.is_some() || self.tab == Tab::Phone || self.disk.run.is_some()) }

    fn message(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if msg == self.theme_msg && msg != 0 { host::set_dark(theme_dark()); host::later(move || host::redraw(hwnd)); return Some(0); }
        if msg == WM_COPYDATA {
            let c = unsafe { &*(lp as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT) };
            if c.dwData == 0x5E7 && !c.lpData.is_null() {
                let a = from_wide(unsafe { std::slice::from_raw_parts(c.lpData as *const u16, c.cbData as usize / 2) });
                if let Some(t) = TABS.iter().find(|t| t.2 == a) { self.open(t.0); }
                return Some(1);
            }
        }
        None
    }

    fn closing(&mut self, _hwnd: HWND) -> bool {
        if let Some(r) = &self.disk.run { r.stop.store(true, Ordering::SeqCst); }
        // правило брандмауэра снимает оболочка
        if !matches!(self.phone, Phone::Off) { self.phone = Phone::Off; shell_cmd("phone-off"); }
        true
    }

    fn min_size(&self) -> (f32, f32) { (760.0, 520.0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let shot = |c: &mut Care, n: &str| host::snapshot(c, 960.0, if n == "mimi" { 1330.0 } else { 1100.0 }, 1.0, &format!("{dir}/care_{n}.png"), false, None);
        let mut c = blank(Tab::Mimi);
        c.xp = 1400;
        c.try_on = Some(wear::Wear::Bow);
        shot(&mut c, "mimi");
        c.tab = Tab::Week;
        c.week = diary::Week { start: 20808, days: [190, 60, 240, 35, 0, 310, 0], games: vec![("Portal 2".into(), 240), ("Roblox".into(), 95)], pom: 6, clips: 2, before: 700 };
        c.clip = Some("Portal 2 23.12.2026 19-40.mp4".into());
        shot(&mut c, "week");
        c.tab = Tab::Phone;
        c.phone = Phone::Failed("Компьютер не подключён к домашней сети".into());
        shot(&mut c, "phone_fail");
        c.tab = Tab::Slow;
        let s = slow::Snap { cpu: 96.0, perf: 100.0, mem: (30 << 30, 32 << 30), commit: (1, 10), disk: 12.0, gpu: crate::sys::gpu::Gpu { load: Some(98.0), temp: Some(87), limits: Some(0x20), ..Default::default() }, procs: vec![("game".into(), 70.0, 9 << 30), ("Discord".into(), 8.0, 1 << 30)] };
        c.slow.v = vec![s; 10];
        c.slow.out = slow::explain(&c.slow.v, &slow::Env { free: 4 << 30, total: 500 << 30, ..Default::default() });
        shot(&mut c, "slow");
        c.tab = Tab::Disk;
        let k = |n: &str, s: u64, dir: bool| disk::Node { name: n.into(), size: s << 30, dir, ..Default::default() };
        c.disk.drives = vec![(r"C:\".into(), 500 << 30, 40 << 30), (r"D:\".into(), 1000 << 30, 300 << 30)];
        c.disk.bin = 3 << 30;
        c.disk.drive = r"D:\".into();
        c.disk.root = Some(disk::Node { name: r"D:\".into(), size: 700 << 30, dir: true, kids: vec![k("SteamLibrary", 380, true), k("Видео", 120, true), k("MimiOS-build", 90, true), k("старый образ.iso", 40, false), k("Музыка", 30, true), k("Проекты", 20, true)], ..Default::default() });
        c.disk.sel = vec!["старый образ.iso".into()];
        shot(&mut c, "disk");
        // все рисунки Mimi во всех нарядах
        let arts: [(Kind, &[u8]); 6] = [(Kind::Stand, include_bytes!("../../assets/img/mimi_stand.png")), (Kind::Work, include_bytes!("../../assets/img/mimi_work.png")), (Kind::Sit, include_bytes!("../../assets/img/mimi_sit.png")), (Kind::Happy, include_bytes!("../../assets/img/mimi_happy.png")), (Kind::Oops, include_bytes!("../../assets/img/mimi_oops.png")), (Kind::Work, include_bytes!("../../assets/img/mimi_crawl_head.png"))];
        let mut all = crate::gfx::Canvas::new(1500, 14 * 260, 1.0);
        all.clear(Rgba::rgb(250, 236, 230));
        for (r, i) in wear::ALL.iter().enumerate() { for (n, (kind, b)) in arts.iter().enumerate() {
            let img = Img::new(wear::picture(*kind, b, Some(i.wear)).unwrap());
            all.image(&img, 20.0 + n as f32 * 245.0, 6.0 + r as f32 * 260.0, 250.0 * img.w() as f32 / img.h() as f32, 250.0, 1.0);
        } }
        all.pm.save_png(format!("{dir}/wear.png")).unwrap();
        // живое окно телефона
        let mut c = blank(Tab::Phone);
        let u = "http://192.168.100.107:54321/a1b2c3d4e5f60718293a4b/";
        let s = phone::test_server(u);
        c.phone = Phone::On(s, qr::make(u).unwrap());
        shot(&mut c, "phone");
    }
}
