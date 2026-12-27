//! Экраны и переходы. Вид тот же, что у установщика: Mimi слева, карточка шага справа.

use crate::disk::{self, No, Stick};
use crate::gfx::*;
use crate::iso::Iso;
use crate::net::{self, Image, Say};
use crate::puppet::{Input, Kind, Life, Puppet};
use crate::util::*;
use crate::write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen { Source, Load, Usb, Confirm, Write, Done, Error }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act { Next, Back, Refresh, Online, File, Stick(usize), Write, Stop, Retry, Close }

const ORDER: [Screen; 6] = [Screen::Source, Screen::Load, Screen::Usb, Screen::Confirm, Screen::Write, Screen::Done];

/// заголовок, под ним, что говорит Mimi
fn words(s: Screen) -> (&'static str, &'static str, &'static str) {
    match s {
        Screen::Source => ("MimiOS на флешку", "флешка получится загрузочной", "Привет! Я Mimi. Сделаю флешку, с которой ставится MimiOS. Откуда взять систему?"),
        Screen::Load => ("Скачиваю", "потом сверю каждый файл", "Качаю систему. Если связь пропадёт, продолжу с того же места."),
        Screen::Usb => ("Какая флешка?", "внешние диски сюда не попадают", "Вставь флешку от 8 ГБ и выбери её. Важные файлы с неё сначала скопируй."),
        Screen::Confirm => ("Точно эта?", "вернуть файлы потом не получится", "Ой, осторожно! Всё, что есть на этой флешке, исчезнет. Проверь, что выбрана нужная."),
        Screen::Write => ("Записываю", "не вынимай флешку", "Пишу систему на флешку, а потом перечитаю всё и сверю."),
        Screen::Done => ("Готово!", "флешка записана и проверена", "Всё получилось! Теперь компьютер нужно загрузить с этой флешки."),
        Screen::Error => ("Не получилось", "ничего страшного, попробуем ещё", "Ой... Что-то пошло не так. Давай посмотрим, в чём дело."),
    }
}

fn kind(s: Screen) -> Kind {
    match s { Screen::Confirm | Screen::Error => Kind::Oops, Screen::Load | Screen::Write => Kind::Work, Screen::Done => Kind::Happy, _ => Kind::Stand }
}

/// высота рисунка и «обрезан нижним краем» — как в установщике
fn tall(k: Kind) -> (f32, bool) { match k { Kind::Oops => (500.0, true), Kind::Happy => (590.0, true), _ => (560.0, false) } }

const CX0: f32 = 520.0;
const CY0: f32 = 112.0;
const CX1: f32 = 1224.0;
const CY1: f32 = 676.0;
const X: f32 = CX0 + 48.0;
const W: f32 = CX1 - CX0 - 96.0;
const BY: f32 = CY1 - 76.0;
const SHOWN: usize = 3;
const PALE: Rgba = Rgba::rgb(251, 246, 245);
const DIM: Rgba = Rgba::rgb(206, 186, 180);

/// что делает фоновая работа
#[derive(Default)]
struct Job { step: usize, done: u64, total: u64, wait: bool, checking: bool, iso: Option<Iso>, end: Option<Result<(), String>> }

type Slot<T> = Arc<Mutex<Option<T>>>;

pub struct App {
    pub demo: bool,
    allow: Option<u32>,
    screen: Screen,
    from: Screen,
    t0: Instant,
    skip_typing: bool,
    msg: String,
    /// последний образ на GitHub: пусто, пока ищем
    image: Slot<Result<Image, String>>,
    online: bool,
    iso: Option<Arc<Iso>>,
    found: Slot<(Vec<Stick>, Vec<String>)>,
    sticks: Vec<Stick>,
    /// флешки, которые видны, но не подходят, и почему
    skipped: Vec<String>,
    looking: bool,
    sel: Option<usize>,
    top: usize,
    job: Arc<Mutex<Job>>,
    stop: Arc<AtomicBool>,
    meter: Meter,
    /// чем занята работа: у скачивания и сверки скорости разные
    phase: (usize, bool),
    began: Instant,
    hits: Vec<(f32, f32, f32, f32, Act)>,
    focus: Option<Act>,
    pub mouse: (f32, f32),
    pub quit: bool,
    fonts: &'static Fonts,
    dolls: Vec<Puppet>,
    life: Life,
    drawn: Instant,
    changed: Instant,
}

impl App {
    pub fn new(demo: bool, allow: Option<u32>) -> App {
        let art: [(Kind, &[u8]); 4] = [
            (Kind::Stand, include_bytes!("../../../installer/assets/img/mimi_stand.png")), (Kind::Oops, include_bytes!("../../../installer/assets/img/mimi_oops.png")),
            (Kind::Work, include_bytes!("../../../installer/assets/img/mimi_work.png")), (Kind::Happy, include_bytes!("../../../installer/assets/img/mimi_happy.png")),
        ];
        let dolls = art.iter().filter_map(|(k, b)| {
            let p = Puppet::new(*k, b)?;
            Some(if *k == Kind::Stand { p.with_hand(include_bytes!("../../../installer/assets/img/mimi_stand_hand.png")) } else { p })
        }).collect();
        let now = Instant::now();
        let mut a = App {
            demo, allow, screen: Screen::Source, from: Screen::Source, t0: now, skip_typing: false, msg: String::new(),
            image: Default::default(), online: true, iso: None, found: Default::default(), sticks: Vec::new(), skipped: Vec::new(), looking: false, sel: None, top: 0,
            job: Default::default(), stop: Default::default(), meter: Default::default(), phase: (0, false), began: now, hits: Vec::new(), focus: None, mouse: (900.0, 360.0), quit: false,
            fonts: Box::leak(Box::new(Fonts::load())), dolls, life: Life::new(std::process::id()), drawn: now, changed: now,
        };
        a.look_online();
        a.enter(Screen::Source);
        a
    }

    fn enter(&mut self, s: Screen) {
        if kind(s) != kind(self.screen) { self.changed = Instant::now(); self.life.bump(1.0); }
        self.screen = s;
        self.t0 = Instant::now();
        self.skip_typing = false;
        self.msg.clear();
        // Enter не должен ни стирать, ни останавливать
        self.focus = match s { Screen::Source | Screen::Usb => Some(Act::Next), Screen::Confirm => Some(Act::Back), Screen::Done => Some(Act::Close), Screen::Error => Some(Act::Retry), _ => None };
        if s == Screen::Usb { self.look_sticks(); }
    }

    // ------------------------------------------------------------ фоновая работа

    fn look_online(&mut self) {
        let slot = self.image.clone();
        *slot.lock().unwrap() = if self.demo { Some(Ok(Image::sample())) } else { None };
        if !self.demo { std::thread::spawn(move || { let r = net::latest(); *slot.lock().unwrap() = Some(r); }); }
    }

    fn look_sticks(&mut self) {
        if self.looking { return; }
        (self.sticks, self.skipped, self.sel, self.top) = (Vec::new(), Vec::new(), None, 0);
        self.looking = true;
        let (slot, demo, allow) = (self.found.clone(), self.demo, self.allow);
        let iso = self.iso.as_ref().map(|i| i.path.clone()).unwrap_or_default();
        std::thread::spawn(move || { let r = if demo { sample_sticks() } else { sticks(&iso, allow) }; *slot.lock().unwrap() = Some(r); });
    }

    /// запустить долгую работу: пока она идёт, компьютер не засыпает
    fn begin(&mut self, s: Screen, work: impl FnOnce(&Mutex<Job>, &AtomicBool) -> Result<(), String> + Send + 'static) {
        self.job = Default::default();
        self.stop = Default::default();
        self.meter = Default::default();
        self.began = Instant::now();
        self.enter(s);
        let (job, stop) = (self.job.clone(), self.stop.clone());
        std::thread::spawn(move || {
            unsafe { windows_sys::Win32::System::Power::SetThreadExecutionState(0x8000_0001); } // ES_CONTINUOUS | ES_SYSTEM_REQUIRED
            let r = work(&job, &stop);
            job.lock().unwrap().end = Some(r);
        });
    }

    fn load(&mut self) {
        let Some(Ok(img)) = self.image.lock().unwrap().clone() else { return };
        if self.demo { return self.begin(Screen::Load, |j, s| pretend(j, s, &[0], 3_700_000_000)); }
        // только что скачанный и сверенный образ всё ещё открыт: второй раз его не проверяем
        if self.iso.as_ref().is_some_and(|i| i.checked && i.name().trim_end_matches(".part") == img.name) { return self.enter(Screen::Usb); }
        // выбранный вручную файл может быть тем же самым: отпускаем его
        self.iso = None;
        self.begin(Screen::Load, move |job, stop| {
            job.lock().unwrap().total = img.bytes();
            let (f, path) = net::download(&img, &mut |s| {
                let mut j = job.lock().unwrap();
                (j.wait, j.checking) = (matches!(s, Say::Wait), matches!(s, Say::Check(_)));
                if let Say::Got(n) | Say::Check(n) = s { j.done = n; }
            }, stop)?;
            job.lock().unwrap().iso = Some(Iso::from(f, &path, true)?);
            Ok(())
        });
    }

    fn write(&mut self) {
        let Some(d) = self.sel.and_then(|i| self.sticks.get(i)).cloned() else { return };
        if self.demo { return self.begin(Screen::Write, |j, s| pretend(j, s, &[0, 1, 2, 3], 3_700_000_000)); }
        let (Some(iso), allow) = (self.iso.clone(), self.allow) else { return };
        self.begin(Screen::Write, move |job, stop| write::write(&iso, &d, allow, &mut |step, done, total| {
            let mut j = job.lock().unwrap();
            (j.step, j.done, j.total) = (step, done, total);
        }, stop));
    }

    /// раз в кадр: что сделалось в фоне
    pub fn tick(&mut self) {
        let found = self.found.lock().unwrap().take();
        if let Some((s, no)) = found {
            self.looking = false;
            // единственную флешку можно выбрать сразу: впереди ещё подтверждение
            self.sel = (s.len() == 1).then_some(0);
            (self.sticks, self.skipped) = (s, no);
        }
        if !matches!(self.screen, Screen::Load | Screen::Write) { return; }
        let (end, iso, done, phase) = { let mut j = self.job.lock().unwrap(); (j.end.take(), j.iso.take(), j.done, (j.step, j.checking)) };
        if phase != self.phase { self.phase = phase; self.meter = Default::default(); }
        self.meter.feed(self.began.elapsed().as_secs_f64(), done);
        let Some(end) = end else { return };
        match (self.screen, end) {
            (Screen::Load, Ok(())) => { if let Some(i) = iso { self.iso = Some(Arc::new(i)); } self.enter(Screen::Usb); }
            (_, Ok(())) => self.enter(Screen::Done),
            (Screen::Load, Err(e)) if e == STOPPED => { self.enter(Screen::Source); self.msg = "Скачанное осталось на диске, продолжу с того же места".into(); }
            (s, Err(e)) => {
                self.from = s;
                self.enter(Screen::Error);
                self.msg = if e == STOPPED { "Запись остановлена. Загрузиться с этой флешки пока нельзя: запиши её заново.".into() } else { e };
            }
        }
    }

    /// можно ли закрыть окно: недописанная флешка не загрузится
    pub fn may_close(&mut self) -> bool {
        if self.screen != Screen::Write { return true; }
        self.msg = "Идёт запись. Чтобы выйти, сначала останови её".into();
        false
    }

    // ------------------------------------------------------------ ввод

    fn act(&mut self, a: Act) {
        self.msg.clear();
        match a {
            Act::Next => self.next(),
            Act::Back => match self.screen { Screen::Usb => self.enter(Screen::Source), Screen::Confirm => self.enter(Screen::Usb), Screen::Error => self.enter(Screen::Source), _ => {} },
            Act::Refresh => self.look_sticks(),
            Act::Online => self.online = true,
            Act::File => {
                let picked = if self.demo { None } else { crate::pick_iso() };
                match picked.map(|p| Iso::open(&p)) {
                    Some(Ok(i)) => { self.iso = Some(Arc::new(i)); self.online = false; }
                    Some(Err(e)) => self.msg = e,
                    None => self.online = self.online && !self.demo,
                }
            }
            Act::Stick(i) => self.sel = Some(i),
            Act::Write => self.write(),
            Act::Stop => { self.stop.store(true, Ordering::Relaxed); }
            Act::Retry => match self.from { Screen::Load => self.load(), _ => self.enter(Screen::Usb) },
            Act::Close => self.quit = true,
        }
    }

    fn next(&mut self) {
        match self.screen {
            Screen::Source if self.online => {
                let state = self.image.lock().unwrap().as_ref().map(|r| r.is_ok());
                match state { Some(true) => self.load(), Some(false) => self.look_online(), None => {} }
            }
            Screen::Source if self.demo || self.iso.is_some() => self.enter(Screen::Usb),
            Screen::Source => self.act(Act::File),
            Screen::Usb => {
                let Some(d) = self.sel.and_then(|i| self.sticks.get(i)) else { self.msg = "Сначала выбери флешку".into(); return };
                match self.iso.as_ref().map(|i| write::fits(i, d)) { Some(Err(e)) => self.msg = e, _ => self.enter(Screen::Confirm) }
            }
            _ => {}
        }
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.skip_typing = true;
        if let Some(a) = self.hits.iter().find(|h| x >= h.0 && x <= h.0 + h.2 && y >= h.1 && y <= h.1 + h.3).map(|h| h.4) { self.focus = Some(a); self.act(a); }
    }

    pub fn wheel(&mut self, delta: i32) {
        if self.screen != Screen::Usb { return; }
        if delta < 0 && self.top + SHOWN < self.sticks.len() { self.top += 1; }
        if delta > 0 { self.top = self.top.saturating_sub(1); }
    }

    pub fn key(&mut self, vk: u16, shift: bool) {
        let n = self.hits.len();
        let cur = self.hits.iter().position(|h| Some(h.4) == self.focus);
        match vk {
            0x09 if n > 0 => self.focus = Some(self.hits[match cur { None => 0, Some(i) if shift => (i + n - 1) % n, Some(i) => (i + 1) % n }].4),
            0x0D | 0x20 => if let Some(i) = cur { let a = self.hits[i].4; self.act(a); },
            0x1B => self.act(Act::Back),
            0x26 | 0x28 if self.screen == Screen::Usb && !self.sticks.is_empty() => {
                let last = self.sticks.len() - 1;
                let i = match self.sel { None => 0, Some(i) if vk == 0x26 => i.saturating_sub(1), Some(i) => (i + 1).min(last) };
                self.sel = Some(i);
                self.top = self.top.clamp((i + 1).saturating_sub(SHOWN), i);
                self.msg.clear();
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ отрисовка

    /// рамка фокуса и место для щелчка
    fn hit(&mut self, c: &mut Canvas, r: (f32, f32, f32, f32), round: f32, a: Act) {
        if self.focus == Some(a) { c.rrect_stroke(r.0 - 4.0, r.1 - 4.0, r.2 + 8.0, r.3 + 8.0, round + 4.0, 2.0, ACCENT.alpha(140)); }
        self.hits.push((r.0, r.1, r.2, r.3, a));
    }

    /// кнопка в нижнем ряду; ответ — где начинать следующую
    fn button(&mut self, c: &mut Canvas, x: f32, label: &str, primary: bool, a: Act) -> f32 {
        let f = &self.fonts.semibold;
        let w = c.text_width(f, 19.0, label) + 56.0;
        let (bg, fg) = match (primary, a) { (true, Act::Write) => (DANGER, CARD), (true, _) => (ACCENT, CARD), _ => (CHIP, ACCENT) };
        self.hit(c, (x, BY, w, 50.0), 25.0, a);
        c.rrect(x, BY, w, 50.0, 25.0, bg);
        c.text_center(f, 19.0, x + w / 2.0, BY + 32.0, fg, label);
        x + w + 12.0
    }

    /// строка выбора: кружок, название, подпись, справа размер
    fn row(&mut self, c: &mut Canvas, y: f32, on: bool, name: &str, sub: &str, right: &str, a: Act) {
        let f = self.fonts;
        self.hit(c, (X, y, W, 62.0), 16.0, a);
        c.rrect(X, y, W, 62.0, 16.0, if on { CHIP } else { PALE });
        if on { c.rrect_stroke(X, y, W, 62.0, 16.0, 2.0, ACCENT); c.circle(X + 26.0, y + 31.0, 9.0, ACCENT); c.circle(X + 26.0, y + 31.0, 3.6, CARD); }
        else { c.rrect_stroke(X + 17.0, y + 22.0, 18.0, 18.0, 9.0, 1.5, DIM); }
        let rw = c.text_width(&f.bold, 17.0, right);
        c.text(&f.bold, 17.0, X + W - rw - 18.0, y + 37.0, INK, right);
        let room = W - 52.0 - 18.0 - rw - 14.0;
        let (name, sub) = (cut(c, &f.bold, 17.0, name, room), cut(c, &f.medium, 14.5, sub, room));
        c.text(&f.bold, 17.0, X + 52.0, y + 27.0, INK, &name);
        c.text(&f.medium, 14.5, X + 52.0, y + 48.0, MUTED, &sub);
    }

    fn lines(&self, c: &mut Canvas, x: f32, y: f32, w: f32, size: f32, col: Rgba, text: &str, max: usize) -> f32 {
        let l = c.wrap(&self.fonts.medium, size, text, w);
        for (i, l) in l.iter().take(max).enumerate() { c.text(&self.fonts.medium, size, x, y + i as f32 * size * 1.4, col, l); }
        y + l.len().min(max) as f32 * size * 1.4
    }

    pub fn draw(&mut self, c: &mut Canvas) {
        self.hits.clear();
        let f = self.fonts;
        c.clear(BG);
        let w = c.text(&f.extrabold, 26.0, 56.0, 64.0, INK, "MimiOS");
        c.text(&f.medium, 17.0, 68.0 + w, 63.0, MUTED, "загрузочная флешка");
        let at = if self.screen == Screen::Error { self.from } else { self.screen };
        let step = ORDER.iter().position(|s| *s == at).unwrap_or(0);
        for k in 0..ORDER.len() { c.rrect(CX1 - (ORDER.len() - k) as f32 * 54.0 + 12.0, 52.0, 42.0, 8.0, 4.0, if k <= step { ACCENT } else { Rgba::rgb(226, 211, 206) }); }

        let (title, sub, say) = words(self.screen);
        let total = say.chars().count();
        let typed = if self.skip_typing { total } else { (((self.t0.elapsed().as_secs_f32() - 0.15).max(0.0) * 42.0) as usize).min(total) };
        self.draw_mimi(c, typed < total);

        c.soft_shadow(CX0, CY0, CX1 - CX0, CY1 - CY0, 32.0, 22.0, 34);
        c.rrect(CX0, CY0, CX1 - CX0, CY1 - CY0, 32.0, CARD);
        c.text(&f.extrabold, 32.0, X, CY0 + 66.0, INK, title);
        c.text(&f.semibold, 20.0, X, CY0 + 100.0, ACCENT, sub);
        let mut used = 0;
        let mut y = CY0 + 146.0;
        for l in c.wrap(&f.medium, 22.0, say, W) {
            let part: String = l.chars().take(typed.saturating_sub(used)).collect();
            c.text(&f.medium, 22.0, X, y, Rgba::rgb(82, 60, 53), &part);
            used += l.chars().count() + 1;
            y += 31.0;
        }
        match self.screen {
            Screen::Source => self.draw_source(c, y),
            Screen::Load | Screen::Write => self.draw_work(c, y),
            Screen::Usb => self.draw_usb(c, y),
            Screen::Confirm => self.draw_confirm(c, y),
            Screen::Done => self.draw_done(c, y - 4.0),
            Screen::Error => self.draw_error(c, y),
        }
    }

    fn draw_mimi(&mut self, c: &mut Canvas, talk: bool) {
        let k = kind(self.screen);
        let (h, cut) = tall(k);
        c.rrect(56.0, 206.0, 420.0, LH - 206.0 + 60.0, 32.0, Rgba::rgb(248, 210, 218));
        let dt = self.drawn.elapsed().as_secs_f32();
        self.drawn = Instant::now();
        let since = self.changed.elapsed().as_secs_f32();
        let (dx, dy) = (self.mouse.0 - 290.0, self.mouse.1 - (LH - h * 0.82));
        let near = self.mouse.0 > -200.0 && self.mouse.0 < LW + 200.0;
        let m = self.life.step(dt, &Input {
            look: near.then(|| ((dx / 420.0).clamp(-1.0, 1.0), (dy / 320.0).clamp(-1.0, 1.0))),
            talk,
            joy: match k { Kind::Happy => 1.0, Kind::Oops => 0.1, Kind::Work => 0.35, _ => 0.6 },
            wave: matches!(k, Kind::Stand | Kind::Happy) && since < 2.4,
            ..Default::default()
        });
        // новая поза упруго встаёт на место
        let e = if since < 0.6 { (-since * 8.0).exp() * (since * 22.0).cos() * 0.06 } else { 0.0 };
        if let Some(d) = self.dolls.iter_mut().find(|d| d.kind == k) {
            d.prepare(h * c.s);
            let w = d.size().0 * h / 500.0;
            if !cut { c.rrect(290.0 - w * 0.3, LH - 50.0, w * 0.6, 14.0, 7.0, Rgba(74, 47, 40, 40)); }
            c.doll(d, 290.0, if cut { LH + 14.0 } else { LH - 36.0 }, h, (1.0 + e * 0.7, 1.0 - e), &m);
        }
    }

    fn draw_source(&mut self, c: &mut Canvas, y: f32) {
        let state = self.image.lock().unwrap().clone();
        let (sub, right, bad) = match &state {
            None => ("ищу последний выпуск на GitHub…".to_string(), String::new(), None),
            Some(Ok(i)) => (format!("версия {}, проверю после скачивания", i.version), size(i.bytes()), None),
            Some(Err(e)) => ("сейчас не получится".to_string(), String::new(), Some(e.clone())),
        };
        self.row(c, y, self.online, "Скачать последнюю MimiOS", &sub, &right, Act::Online);
        let (name, sz) = match self.iso.as_ref().filter(|_| !self.online) { Some(i) => (i.name(), size(i.bytes())), None => ("если образ уже есть на компьютере".into(), String::new()) };
        self.row(c, y + 74.0, !self.online, "Выбрать файл ISO", &name, &sz, Act::File);
        let note = if !self.msg.is_empty() { Some(self.msg.clone()) } else { bad.clone().filter(|_| self.online) };
        if let Some(n) = note { self.lines(c, X + 4.0, y + 168.0, W - 8.0, 16.0, if bad.is_some() || self.iso.is_none() { DANGER } else { MUTED }, &n, 4); }
        self.button(c, X, if bad.is_some() && self.online { "Проверить ещё раз" } else { "Дальше" }, true, Act::Next);
    }

    fn draw_usb(&mut self, c: &mut Canvas, y: f32) {
        let f = self.fonts;
        let list = self.sticks.clone();
        if list.is_empty() {
            c.rrect(X, y, W, 86.0, 16.0, PALE);
            let (a, b) = if self.looking { ("Смотрю, что подключено…", "") } else { ("Подходящих флешек не вижу", "Вставь флешку от 8 до 256 ГБ и нажми «Обновить»") };
            c.text(&f.bold, 17.0, X + 20.0, y + 36.0, INK, a);
            c.text(&f.medium, 15.0, X + 20.0, y + 62.0, MUTED, b);
        }
        for (k, d) in list.iter().enumerate().skip(self.top).take(SHOWN) {
            let on = self.sel == Some(k);
            self.row(c, y - 6.0 + (k - self.top) as f32 * 70.0, on, &d.model, &about(d), &size(d.size), Act::Stick(k));
        }
        if list.len() > SHOWN {
            let k = 202.0 / list.len() as f32;
            c.rrect(X + W + 12.0, y - 6.0, 5.0, 202.0, 2.5, Rgba::rgb(240, 228, 225));
            c.rrect(X + W + 12.0, y - 6.0 + self.top as f32 * k, 5.0, SHOWN as f32 * k, 2.5, DIM);
        }
        let ny = y + if list.is_empty() { 112.0 } else { list.len().min(SHOWN) as f32 * 70.0 + 14.0 };
        let big = self.sel.and_then(|i| list.get(i)).filter(|d| write::part_size(d.size) < d.size);
        if !self.msg.is_empty() { let m = self.msg.clone(); self.lines(c, X + 4.0, ny, W - 8.0, 16.0, DANGER, &m, 2); }
        else if !self.skipped.is_empty() { let t = format!("Не подходит: {}", self.skipped.join("; ")); self.lines(c, X + 4.0, ny, W - 8.0, 16.0, MUTED, &t, 2); }
        else if big.is_some() { self.lines(c, X + 4.0, ny, W - 8.0, 16.0, MUTED, BIG, 2); }
        let x = self.button(c, X, "Дальше", true, Act::Next);
        let x = self.button(c, x, "Обновить", false, Act::Refresh);
        self.button(c, x, "Назад", false, Act::Back);
    }

    fn draw_confirm(&mut self, c: &mut Canvas, y: f32) {
        let f = self.fonts;
        let Some(d) = self.sel.and_then(|i| self.sticks.get(i)).cloned() else { return };
        c.rrect(X, y, W, 104.0, 16.0, DANGER_CHIP);
        let name = cut(c, &f.bold, 21.0, &d.model, W - 160.0);
        c.text(&f.bold, 21.0, X + 20.0, y + 37.0, INK, &name);
        let s = size(d.size);
        let w = c.text_width(&f.bold, 21.0, &s);
        c.text(&f.bold, 21.0, X + W - w - 20.0, y + 37.0, INK, &s);
        let sub = cut(c, &f.medium, 15.5, &about(&d), W - 40.0);
        c.text(&f.medium, 15.5, X + 20.0, y + 62.0, MUTED, &sub);
        c.text(&f.semibold, 15.5, X + 20.0, y + 87.0, DANGER, "Все файлы на ней будут стёрты");
        let img = match &self.iso {
            Some(i) => format!("Запишу {}. {}", i.name(), if i.checked { "Контрольная сумма сошлась" } else { "Этот файл выбран вручную, с выпуском на GitHub я его не сверяла" }),
            None => "Запишу MimiOS.iso. Контрольная сумма сошлась".into(),
        };
        let ny = self.lines(c, X + 4.0, y + 132.0, W - 8.0, 16.0, MUTED, &img, 2);
        if write::part_size(d.size) < d.size { self.lines(c, X + 4.0, ny + 6.0, W - 8.0, 16.0, MUTED, BIG, 2); }
        let x = self.button(c, X, "Стереть и записать", true, Act::Write);
        self.button(c, x, "Назад", false, Act::Back);
    }

    fn draw_work(&mut self, c: &mut Canvas, y: f32) {
        let f = self.fonts;
        let (step, done, total, wait, checking) = { let j = self.job.lock().unwrap(); (j.step, j.done, j.total, j.wait, j.checking) };
        let load = self.screen == Screen::Load;
        let k = if total > 0 { done as f32 / total as f32 } else { 0.0 };
        c.rrect(X, y, W, 14.0, 7.0, Rgba::rgb(240, 228, 225));
        c.rrect(X, y, (W * k).max(14.0), 14.0, 7.0, ACCENT);
        let w = if total > 0 { c.text(&f.extrabold, 40.0, X, y + 62.0, INK, &format!("{:.0}%", (k * 100.0).floor())) + 18.0 } else { 0.0 };
        let stopping = self.stop.load(Ordering::Relaxed);
        let head = if stopping { "Останавливаю…" } else if wait { "Связь пропала, пробую снова…" } else if load && checking { "Сверяю контрольную сумму" } else if load { "Скачиваю MimiOS" } else { write::STEPS[step] };
        c.text(&f.bold, 17.0, X + w, y + 42.0, INK, head);
        let rate = self.meter.rate();
        if total > 0 && !wait && !stopping {
            let mut t = format!("{} из {}", size(done), size(total));
            if let Some(r) = rate { t += &format!(" · {:.1} МБ/с", r / 1048576.0).replace('.', ","); }
            if let Some(s) = self.meter.left(total - done) { t += &format!(" · {}", left(s)); }
            c.text(&f.medium, 15.0, X + w, y + 63.0, MUTED, &t);
        }
        if load {
            self.lines(c, X + 4.0, y + 104.0, W - 8.0, 16.0, MUTED, "Можно пользоваться компьютером. Если остановить или закрыть программу, скачанное не пропадёт.", 2);
        } else {
            for (i, s) in write::STEPS.iter().enumerate() {
                let ry = y + 96.0 + i as f32 * 27.0;
                c.circle(X + 8.0, ry, 8.0, if i < step { OK } else if i == step { ACCENT } else { Rgba::rgb(216, 198, 192) });
                if i < step { c.check(X, ry - 8.0, 16.0, CARD); }
                c.text(if i == step { &f.bold } else { &f.medium }, 16.0, X + 26.0, ry + 6.0, if i <= step { INK } else { MUTED }, s);
            }
            // первые секунды скорость скачет
            let slow = step == 1 && rate.is_some_and(|r| r < 8e6) && self.began.elapsed().as_secs() > 30 || self.demo && step == 1;
            let tip = if !self.msg.is_empty() { self.msg.clone() } else if slow { "Флешка медленная, но всё идёт как надо. Быстрее будет в порту USB 3: он часто синий.".into() } else { String::new() };
            self.lines(c, X + 4.0, y + 212.0, W - 8.0, 16.0, if self.msg.is_empty() { MUTED } else { DANGER }, &tip, 2);
        }
        // пока работает diskpart, прервать его нельзя
        if !stopping && (load || step > 0) { self.button(c, X, "Остановить", false, Act::Stop); }
    }

    fn draw_done(&mut self, c: &mut Canvas, y: f32) {
        let f = self.fonts;
        c.text(&f.bold, 16.0, X, y + 8.0, INK, "1. Вставь флешку в нужный компьютер и перезагрузи его");
        c.text(&f.bold, 16.0, X, y + 36.0, INK, "2. Сразу нажимай клавишу меню загрузки и выбери флешку");
        for (i, (who, key)) in [("Acer, Dell, Lenovo, Gigabyte", "F12"), ("ASUS", "F8 или Esc"), ("HP", "F9 или Esc"), ("MSI, ASRock", "F11")].iter().enumerate() {
            let (x, ry) = (X + (i % 2) as f32 * (W / 2.0 + 4.0), y + 50.0 + (i / 2) as f32 * 40.0);
            c.rrect(x, ry, W / 2.0 - 4.0, 34.0, 12.0, PALE);
            c.text(&f.medium, 14.5, x + 14.0, ry + 22.0, MUTED, who);
            let w = c.text_width(&f.bold, 14.5, key);
            c.text(&f.bold, 14.5, x + W / 2.0 - 18.0 - w, ry + 22.0, ACCENT, key);
        }
        c.text(&f.bold, 16.0, X, y + 154.0, INK, "3. Дальше поведёт Mimi: диск, имя, программы");
        let mut t = "Флешки нет в меню или компьютер ругается на Secure Boot? Выключи Secure Boot и Fast Boot в настройках BIOS.".to_string();
        if let Some(i) = self.iso.as_ref().filter(|i| i.checked) { t += &format!(" Скачанный образ больше не нужен, его можно удалить: {}", i.path.display()); }
        self.lines(c, X, y + 184.0, W, 15.5, MUTED, &t, 4);
        self.button(c, X, "Закрыть", true, Act::Close);
    }

    fn draw_error(&mut self, c: &mut Canvas, y: f32) {
        c.rrect(X, y, W, 176.0, 16.0, DANGER_CHIP);
        let m = self.msg.clone();
        self.lines(c, X + 20.0, y + 36.0, W - 40.0, 17.0, Rgba::rgb(120, 30, 50), &m, 6);
        let x = self.button(c, X, "Попробовать снова", true, Act::Retry);
        self.button(c, x, "Начать сначала", false, Act::Back);
    }

    // ------------------------------------------------------------ для --shot

    pub fn shot(&mut self, name: &str) {
        self.enter(Screen::Usb);
        (self.sticks, self.skipped) = sample_sticks();
        self.sel = Some(0);
        self.looking = true; // пробный поиск не нужен
        let job = |step, done, checking| *self.job.lock().unwrap() = Job { step, done, total: 3_700_000_000, checking, ..Default::default() };
        let s = match name {
            "load" => { job(0, 1_480_000_000, false); Screen::Load }
            "check" => { job(0, 2_900_000_000, true); Screen::Load }
            "write" => { job(1, 1_110_000_000, false); Screen::Write }
            "verify" => { job(3, 2_500_000_000, false); Screen::Write }
            "usb" | "usbmany" | "nousb" => Screen::Usb,
            "confirm" | "confirmbig" => Screen::Confirm,
            "done" => Screen::Done,
            "error" => { self.from = Screen::Write; Screen::Error }
            _ => Screen::Source,
        };
        self.enter(s);
        for i in 0..20 { self.meter.feed(i as f64, i * 5_300_000); }
        self.skip_typing = true;
        // enter(Usb) очистил список
        if name != "nousb" { (self.sticks, self.skipped) = sample_sticks(); self.sel = Some(0); }
        match name {
            "nousb" => { self.sticks.clear(); self.sel = None; self.looking = false; self.skipped = vec!["SanDisk Ultra: меньше 8 ГБ".into()]; }
            "usbmany" => { for i in 0..3 { let mut d = self.sticks[i % 2].clone(); d.model = "Очень длинное название накопителя от неизвестного производителя".into(); self.sticks.push(d); } self.sel = Some(1); self.skipped.clear(); }
            "confirmbig" => self.sel = Some(1),
            "old" => *self.image.lock().unwrap() = Some(Err("Последний образ, 1.4.2, лежит на GitHub архивом 7z, его я не распаковываю. Скачай обе части, распакуй их программой 7-Zip и выбери здесь файл ISO".into())),
            "error" => self.msg = "Запись на флешку оборвалась: Устройство не готово. (os error 21). Проверь, что её не вынули, и попробуй другой порт USB".into(),
            _ => {}
        }
    }
}

const BIG: &str = "Раздел получится на 31 ГБ, остальное место останется пустым: больше FAT32 в Windows не умеет.";

/// обрезать строку по ширине
fn cut(c: &Canvas, f: &ab_glyph::FontRef, size: f32, t: &str, w: f32) -> String {
    if c.text_width(f, size, t) <= w { return t.into(); }
    let mut s = t.to_string();
    while !s.is_empty() && c.text_width(f, size, &format!("{s}…")) > w { s.pop(); }
    format!("{}…", s.trim_end())
}

/// «E: ДАННЫЕ, занято 12 ГБ»
fn about(d: &Stick) -> String {
    if d.vols.is_empty() { return "без буквы, что на ней, не видно".into(); }
    let v = d.vols.iter().map(|v| format!("{}: {}", v.letter, v.label).trim_end().to_string()).collect::<Vec<_>>().join(", ");
    let v = if d.vols.last().is_some_and(|l| l.label.is_empty()) { v + " " } else { v + ", " };
    // том без файловой системы Windows не читает: пустым его не называем
    if d.vols.iter().any(|v| v.total == 0) { return v + "содержимое не читается"; }
    v + &if d.used() >> 20 < 100 { "почти пустая".into() } else { format!("занято {}", size(d.used())) }
}

fn sticks(iso: &Path, allow: Option<u32>) -> (Vec<Stick>, Vec<String>) {
    let r = disk::rules(iso, allow);
    let (mut ok, mut no) = (Vec::new(), Vec::new());
    for d in disk::list() {
        match disk::check(&d, &r) { Ok(()) => ok.push(d), Err(No::Why(w)) if d.size > 0 => no.push(format!("{} {}, {w}", d.model, d.letters())), Err(_) => {} }
    }
    (ok, no)
}

// ---------------------------------------------------------------- примерные данные для --demo и --shot

fn sample_sticks() -> (Vec<Stick>, Vec<String>) {
    let d = |num, model: &str, gb: f64, letter, label: &str, used| Stick {
        num, model: model.into(), serial: String::new(), size: (gb * GB as f64) as u64, usb: true, removable: true,
        vols: vec![disk::Vol { letter, label: label.into(), used, total: (gb * GB as f64) as u64 }],
    };
    (vec![d(1, "Kingston DataTraveler 3.0", 28.9, 'E', "ФОТО", 12 * GB + GB / 3), d(2, "SanDisk Ultra", 114.6, 'F', "", 0)], Vec::new())
}

fn pretend(job: &Mutex<Job>, stop: &AtomicBool, steps: &[usize], total: u64) -> Result<(), String> {
    for &step in steps {
        for i in 0..=100 {
            go_on(stop)?;
            { let mut j = job.lock().unwrap(); (j.step, j.done, j.total) = (step, total / 100 * i, if step % 2 == 1 || steps.len() == 1 { total } else { 0 }); }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    Ok(())
}
