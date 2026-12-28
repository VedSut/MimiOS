//! Заряд беспроводных мышей, клавиатур, наушников и геймпадов: опрос в фоне, на сколько ещё хватит, предупреждения.
//!
//! Спрашиваем раз в три минуты, после подключения чего-нибудь и по щелчку в доке.
//! Пока игра на переднем плане — раз в пятнадцать минут: чтобы не мешать, но успеть предупредить о разрядке.
//! Сами вопросы — в `scan`, разбор ответов — в `proto`.

pub mod proto;
pub mod scan;

pub use proto::{Kind, Level, Power, Rough};
use crate::util::*;
use scan::{Found, State};
use std::collections::HashMap;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER as HKCU;

/// новые данные: доку — перерисоваться
pub const MSG_PERIPH: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 62;
pub const LOW: u8 = 20;
const VERY_LOW: u8 = 10;
const EVERY: u64 = 180;
/// пока человек играет
const GAME: u64 = 15 * 60;
/// кто-то спал, а за компьютером снова работают: мышь или клавиатура уже проснулась
const SOON: u64 = 45;
/// процент перестал расти: сняли с зарядки. Дольше перерыва между опросами в игре
const CLIMB: u64 = 20 * 60;
/// ответы реже этого — не подряд: устройство спало или было выключено
const GAP: u64 = 12 * 60;
/// устройство молчит дольше — убрать его из дока
const FORGET: u64 = 2 * 3600;
const LOG: &str = "PeriphLog";

#[derive(Clone, PartialEq, Debug)]
pub struct Dev {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub level: Level,
    pub power: Power,
    /// минут работы до разрядки
    pub left: Option<u32>,
    /// `left` посчитано по первому же проценту и ещё уточнится
    pub rough: bool,
    /// когда ответило в последний раз, секунды UNIX
    pub at: i64,
    /// сейчас не отвечает: показан последний известный заряд
    pub asleep: bool,
}

impl Dev {
    /// доля кольца
    pub fn frac(&self) -> f32 {
        match self.level { Level::Percent(p) | Level::About(p) => p.min(100) as f32 / 100.0, Level::Rough(r) => match r { Rough::High => 1.0, Rough::Mid => 0.6, Rough::Low => 0.18, Rough::Critical => 0.07 } }
    }
    pub fn plugged(&self) -> bool { self.power != Power::Battery }
    /// пора заряжать: красным
    pub fn low(&self) -> bool { !self.plugged() && self.frac() < LOW as f32 / 100.0 }

    /// крупно: «55%», для приблизительных «около 55%», без процентов — словами
    pub fn level_text(&self) -> String {
        match self.level { Level::Percent(p) => format!("{p}%"), Level::About(p) => format!("около {p}%"), Level::Rough(r) => match r { Rough::High => "Высокий", Rough::Mid => "Средний", Rough::Low => "Низкий", Rough::Critical => "Почти пусто" }.into() }
    }

    pub fn tip(&self) -> String {
        let l = match self.level { Level::Rough(_) => format!("заряд {}", self.level_text().to_lowercase()), _ => self.level_text() };
        format!("{}: {l}{}", self.name, match self.power { Power::Battery | Power::Unsaid => "", Power::Charging => ", заряжается", Power::Full => ", заряжено" })
    }

    /// сколько осталось и пояснение
    pub fn left_text(&self) -> (String, String) {
        match (self.power, self.level, self.left) {
            (Power::Charging, ..) => ("Заряжается".into(), String::new()),
            (Power::Full, ..) => ("Заряжено полностью".into(), String::new()),
            (_, Level::Rough(_), _) => ("Процентов устройство не сообщает".into(), "Только уровень, поэтому и время не посчитать".into()),
            (_, _, None) => ("Пока не знаю, на сколько хватит".into(), "Нужно понаблюдать около часа".into()),
            (_, _, Some(m)) if m < 60 => ("Осталось меньше часа".into(), String::new()),
            (_, _, Some(m)) => {
                let h = (m + 30) / 60;
                // точнее, чем знаем, не говорим
                let h = if h < 24 { h } else if h < 100 { (h + 2) / 5 * 5 } else { (h + 5) / 10 * 10 };
                let days = (h + 4) / 8;
                (format!("{} {} работы", if self.rough { "Грубо" } else { "Примерно" }, plural(h as usize, "час", "часа", "часов")), if h < 24 { String::new() } else { format!("Это {} по 8 часов", plural(days as usize, "день", "дня", "дней")) })
            }
        }
    }

    pub fn when_text(&self, now: i64) -> String {
        let s = (now - self.at).max(0);
        let ago = if s < 90 { "только что".into() } else if s < 3600 { format!("{} назад", plural((s / 60) as usize, "минуту", "минуты", "минут")) } else { format!("{} назад", plural((s / 3600) as usize, "час", "часа", "часов")) };
        if self.asleep { format!("Спит, заряд узнан {ago}") } else { format!("Обновлено {ago}") }
    }
}

// ------------------------------------------------------------------ на сколько хватит

/// Разрядка с последней зарядки. Время идёт, только пока устройство отвечает: ночь и выключенный компьютер не считаются,
/// и потерянные за это время проценты тоже.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Track {
    /// последний процент; вверх он прыгает только от зарядки
    pct: u8,
    /// секунд под наблюдением и сколько процентов за них ушло
    t: u32,
    d: u32,
    /// первое и последнее убывание (t, d): отсчёт от самого убывания, а не от середины процента
    first: Option<(u32, u32)>,
    last: Option<(u32, u32)>,
    n: u32,
    /// о чём уже предупредили: 1 — меньше 20 %, 2 — меньше 10 %
    warned: u8,
    /// день последнего ответа: давно забытые устройства из списка уходят
    day: u32,
}

impl Track {
    /// новое показание; dt — сколько секунд наблюдали без перерыва. true — есть что записать
    pub fn step(&mut self, pct: u8, plugged: bool, dt: Option<u32>) -> bool {
        // разброс в пару процентов — ещё не зарядка
        if plugged || pct >= self.pct.saturating_add(4) {
            let warned = if plugged || pct >= 30 { 0 } else { self.warned };
            let n = Track { pct, warned, day: self.day, ..Default::default() };
            let ch = n != *self;
            *self = n;
            return ch;
        }
        if let Some(dt) = dt {
            self.t = self.t.saturating_add(dt);
            if pct < self.pct {
                self.d += (self.pct - pct) as u32;
                if self.first.is_none() { self.first = Some((self.t, self.d)); } else { self.last = Some((self.t, self.d)); self.n += 1; }
            }
        }
        let ch = pct < self.pct;
        if ch { self.pct = pct; }
        ch
    }

    /// по скольким секундам и процентам считать
    fn span(&self) -> Option<(u32, u32)> {
        let (a, b) = (self.first?, self.last?);
        Some((b.0.checked_sub(a.0)?, b.1.checked_sub(a.1)?))
    }

    /// меньше часа или двух процентов: оценка есть, но грубая
    pub fn rough(&self) -> bool { self.span().is_some_and(|(dt, dd)| dt < 3600 || dd < 2) }

    /// минут работы до нуля; None — данных мало
    pub fn left(&self) -> Option<u32> {
        let (a, (dt, dd)) = (self.first?, self.span()?);
        // два падения подряд — ещё разброс, а не расход
        if dt < 20 * 60 || dd < 1 { return None; }
        let (dt, dd) = (dt as f64, dd as f64);
        // процент долго не меняется — значит, расход стал меньше
        let step = dd / self.n.max(1) as f64;
        let span = dt.max((self.t.saturating_sub(a.0)) as f64 * dd / (dd + step));
        Some((self.pct as f64 * span / dd / 60.0).min(5000.0 * 60.0) as u32)
    }

    /// нужно ли предупредить: один раз за разрядку ниже 20 % и ещё один ниже 10 %
    pub fn warn(&mut self, pct: u8, plugged: bool) -> Option<bool> {
        let lv = if plugged || pct >= LOW { 0 } else if pct >= VERY_LOW { 1 } else { 2 };
        if lv <= self.warned { return None; }
        self.warned = lv;
        Some(lv == 2)
    }

    fn save(&self, id: &str) -> String {
        let p = |v: Option<(u32, u32)>| v.map(|v| format!("{},{}", v.0, v.1)).unwrap_or_default();
        format!("{id}|{}|{}|{}|{}|{}|{}|{}|{}", self.pct, self.t, self.d, p(self.first), p(self.last), self.n, self.warned, self.day)
    }

    fn load(s: &str) -> Option<(String, Track)> {
        let v: Vec<&str> = s.split('|').collect();
        if v.len() != 9 || v[0].is_empty() { return None; }
        let p = |s: &str| s.split_once(',').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
        Some((v[0].into(), Track { pct: v[1].parse().ok().filter(|p| *p <= 100)?, t: v[2].parse().ok()?, d: v[3].parse().ok()?, first: p(v[4]), last: p(v[5]), n: v[6].parse().ok()?, warned: v[7].parse().ok()?, day: v[8].parse().ok()? }))
    }
}

/// Растёт ли процент. Только для приёмников, которые о зарядке не говорят (Unsaid): остальным верим на слово, их процент колеблется и без неё
struct Climb { from: u8, pct: u8, up: u64 }

impl Climb {
    /// новое показание. Один процент — ещё разброс, два подряд — зарядка
    fn step(&mut self, pct: u8, now: u64) -> Power {
        if pct > self.pct { self.up = now; }
        // полная батарея расти уже не может: на зарядке, пока процент не упадёт
        let over = pct < 100 && now.saturating_sub(self.up) > CLIMB;
        if pct < self.pct || over { *self = Climb { from: pct, pct, up: now }; }
        self.pct = pct;
        if pct < self.from.saturating_add(2) { Power::Battery } else if pct == 100 { Power::Full } else { Power::Charging }
    }
}

/// уведомление о малом заряде
fn warning(d: &Dev, very: bool) -> (String, String) {
    let t = match d.level { Level::Rough(_) => format!("{}: заряд заканчивается", d.name), _ => format!("{}: {}", d.name, match d.level { Level::About(p) => format!("осталось около {p}%"), _ => format!("осталось {}", d.level_text()) }) };
    (t, if very { "Скоро выключится, пора ставить на зарядку." } else { "Поставь на зарядку, когда будет удобно." }.into())
}

// ------------------------------------------------------------------ состояние между опросами

#[derive(Default)]
struct Model { climbs: HashMap<String, Climb>, tracks: HashMap<String, Track>, seen: HashMap<String, u64>, shown: Vec<Dev>, silent: HashMap<String, u64>, saved_at: u64 }

fn plain_name(k: Kind) -> &'static str { match k { Kind::Keyboard => "Клавиатура", Kind::Mouse => "Мышь", Kind::Headset => "Наушники", Kind::Gamepad => "Геймпад", Kind::Other => "Устройство" } }

impl Model {
    /// now — секунды работы компьютера без сна; game — перерыв в опросе был из-за игры. Возвращает уведомления и «пора записать»
    fn update(&mut self, found: Vec<Found>, now: u64, unix: i64, game: bool) -> (Vec<(String, String)>, bool) {
        let (mut out, mut notes, mut dirty) = (Vec::new(), Vec::new(), false);
        for f in found {
            let old = self.shown.iter().find(|d| d.id == f.id).cloned();
            let r = match f.state {
                State::Off => { self.seen.remove(&f.id); self.silent.remove(&f.id); continue }
                State::Silent => {
                    self.seen.remove(&f.id);
                    let since = *self.silent.entry(f.id.clone()).or_insert(now);
                    if let Some(d) = old.filter(|_| now.saturating_sub(since) < FORGET) { out.push(Dev { asleep: true, ..d }); }
                    continue;
                }
                State::Read(r) => r,
            };
            self.silent.remove(&f.id);
            // во время зарядки процент сообщают не все: тогда остаётся прошлый
            let Some(level) = r.level.or(old.as_ref().map(|d| d.level)) else { continue };
            // игра идёт часами, но устройство всё это время работало: перерыв из-за неё — не сон
            let dt = self.seen.insert(f.id.clone(), now).map(|p| now.saturating_sub(p)).filter(|g| *g <= if game { 12 * 3600 } else { GAP });
            let power = match level {
                Level::Percent(p) | Level::About(p) if r.power == Power::Unsaid => {
                    if dt.is_none() { self.climbs.remove(&f.id); }
                    self.climbs.entry(f.id.clone()).or_insert(Climb { from: p, pct: p, up: now }).step(p, now)
                }
                // о зарядке сказало само: после неё рост считать заново
                _ => { self.climbs.remove(&f.id); if r.power == Power::Unsaid { Power::Battery } else { r.power } }
            };
            let plugged = power != Power::Battery;
            let mut d = Dev { name: if f.name.is_empty() { plain_name(f.kind).into() } else { f.name }, id: f.id, kind: f.kind, level, power, left: None, rough: false, at: unix, asleep: false };
            let day = (unix / 86400).max(0) as u32;
            let new = !self.tracks.contains_key(&d.id);
            let t = self.tracks.entry(d.id.clone()).or_insert_with(|| Track { pct: match level { Level::Percent(p) | Level::About(p) => p, _ => 0 }, ..Default::default() });
            dirty |= new || t.day != day;
            t.day = day;
            let pct = match level {
                Level::Percent(p) | Level::About(p) => { dirty |= t.step(p, plugged, dt.map(|v| v as u32)); if !plugged { d.left = t.left(); d.rough = t.rough(); } p }
                Level::Rough(_) => { let p = (d.frac() * 100.0) as u8; if plugged || p >= 30 { dirty |= t.warned != 0; t.warned = 0; } p }
            };
            if let Some(very) = t.warn(pct, plugged) { notes.push(warning(&d, very)); dirty = true; }
            out.push(d);
        }
        out.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)).then_with(|| a.id.cmp(&b.id)));
        let ids: Vec<&String> = out.iter().map(|d| &d.id).collect();
        self.seen.retain(|k, _| ids.contains(&k));
        self.shown = out;
        // само время копится и без перемен: записать его изредка, чтобы не потерять при перезапуске
        if dirty || (now.saturating_sub(self.saved_at) > 1800 && !self.seen.is_empty()) { self.saved_at = now; dirty = true; }
        (notes, dirty)
    }

    fn load() -> Model { Model { tracks: reg_multi(HKCU, MIMI_KEY, LOG).iter().filter_map(|s| Track::load(s)).collect(), ..Default::default() } }

    fn save(&mut self) {
        let mut v: Vec<(String, Track)> = self.tracks.iter().map(|(k, t)| (k.clone(), t.clone())).collect();
        v.sort_by(|a, b| b.1.day.cmp(&a.1.day).then_with(|| a.0.cmp(&b.0)));
        v.truncate(16);
        reg_set_multi(HKCU, MIMI_KEY, LOG, &v.iter().map(|(k, t)| t.save(k)).collect::<Vec<_>>());
        self.tracks = v.into_iter().collect();
    }
}

/// кого показать в доке: не больше n, но разряженные — обязательно
pub fn for_dock(v: &[Dev], n: usize) -> Vec<Dev> {
    let mut i: Vec<usize> = (0..v.len()).collect();
    i.sort_by_key(|&i| !v[i].low());
    i.truncate(n);
    i.sort_unstable();
    i.into_iter().map(|i| v[i].clone()).collect()
}

// ------------------------------------------------------------------ поток опроса

#[derive(Default)]
struct Shared { devs: Vec<Dev>, notes: Vec<(String, String)>, now: bool, changed: Option<Instant>, game: bool }

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();

fn shared() -> MutexGuard<'static, Option<Shared>> { SHARED.lock().unwrap_or_else(|e| e.into_inner()) }
fn tell(f: impl FnOnce(&mut Shared)) { f(shared().get_or_insert_with(Default::default)); WAKE.notify_one(); }

pub fn devices() -> Vec<Dev> { shared().as_ref().map(|s| s.devs.clone()).unwrap_or_default() }
pub fn take_notes() -> Vec<(String, String)> { shared().as_mut().map(|s| std::mem::take(&mut s.notes)).unwrap_or_default() }
/// спросить сейчас: щелчок в доке, смена настройки
pub fn ask() { tell(|s| s.now = true); }
/// к компьютеру что-то подключили или отключили
pub fn plugged() { tell(|s| s.changed = Some(Instant::now())); }
/// игра на переднем плане: спрашиваем реже. Свёрнутая игра не считается
pub fn game(on: bool) { if shared().as_ref().map(|s| s.game).unwrap_or(false) != on { tell(|s| s.game = on); } }

/// секунды работы компьютера, без времени сна
fn awake() -> u64 {
    let mut t = 0u64;
    unsafe { windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime(&mut t); }
    t / 10_000_000
}

/// сколько секунд назад трогали мышь или клавиатуру
fn input_age() -> u32 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut l = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { if GetLastInputInfo(&mut l) == 0 { return u32::MAX; } windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(l.dwTime) / 1000 }
}

pub fn start(dock: isize) {
    std::thread::spawn(move || {
        let mut sc = scan::Scanner::default();
        let mut m = Model::load();
        // первые секунды после входа и без нас тяжёлые
        std::thread::sleep(Duration::from_secs(4));
        let mut game = false;
        loop {
            let on = flag("DockPeriph", true);
            let (mut any, mut silent) = (false, false);
            if on {
                let (found, some) = sc.scan();
                any = some;
                silent = found.iter().any(|f| f.state == State::Silent);
                let (notes, dirty) = m.update(found, awake(), crate::shell::remind::now_unix(), std::mem::take(&mut game));
                if dirty { m.save(); }
                tell(|s| { s.devs = m.shown.clone(); s.notes.extend(notes); });
            } else {
                m.shown.clear();
                m.seen.clear();
                tell(|s| { s.devs.clear(); s.notes.clear(); });
            }
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(dock as _, MSG_PERIPH, 0, 0); }
            let every = if silent && input_age() < 60 { SOON } else { EVERY };
            if wait(any.then_some(every), &mut game) { sc.forget(); }
        }
    });
}

/// когда спросить снова; None — ждать, пока не позовут. t0 — прошлый опрос
fn due(t0: Instant, every: Option<u64>, s: &Shared) -> Option<Instant> {
    // человек сам хочет знать: и в игре тоже
    if s.now { return Some(t0); }
    if s.game { return every.map(|e| t0 + Duration::from_secs(e.max(GAME))); }
    let next = every.map(|e| t0 + Duration::from_secs(e));
    // устройство появляется десятком узлов: дождаться, пока улягутся, и не чаще раза в десять секунд
    let Some(c) = s.changed else { return next };
    let at = (c + Duration::from_millis(2500)).max(t0 + Duration::from_secs(10));
    Some(next.map_or(at, |n| n.min(at)))
}

/// ждать повода спросить снова; true — менялся состав устройств. Спрашивать некого — ждём, пока что-нибудь подключат
fn wait(every: Option<u64>, was_game: &mut bool) -> bool {
    let t0 = Instant::now();
    let mut g = shared();
    loop {
        let s = g.get_or_insert_with(Default::default);
        if s.game { *was_game = true; }
        let next = due(t0, every, s);
        if next.is_some_and(|n| n <= Instant::now()) { s.now = false; return s.changed.take().is_some(); }
        let left = next.map(|n| n.saturating_duration_since(Instant::now())).unwrap_or(Duration::from_secs(3600));
        g = WAKE.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// устройства для картинок и тестов
#[cfg(test)]
pub fn sample() -> Vec<Dev> {
    let now = crate::shell::remind::now_unix();
    let d = |id: &str, name: &str, kind, level, power, left| Dev { id: id.into(), name: name.into(), kind, level, power, left, rough: false, at: now - 20, asleep: false };
    vec![
        d("k", "Клавиатура", Kind::Keyboard, Level::Percent(100), Power::Battery, Some(110 * 60)),
        d("m", "Мышь ATK", Kind::Mouse, Level::Percent(55), Power::Battery, Some(37 * 60)),
        d("h", "MCHOSE V9 PRO", Kind::Headset, Level::Percent(15), Power::Battery, Some(6 * 60 + 10)),
        d("g", "Геймпад", Kind::Gamepad, Level::Rough(Rough::Mid), Power::Battery, None),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto::Reading;

    const M: u32 = 180;

    /// мышь теряет процент раз в `per` опросов
    fn drain(t: &mut Track, steps: u32, per: u32) { for i in 1..=steps { let p = if i % per == 0 { t.pct - 1 } else { t.pct }; t.step(p, false, Some(M)); } }

    #[test]
    fn estimate_needs_data_then_is_right() {
        let mut t = Track { pct: 80, ..Default::default() };
        drain(&mut t, 19, 20);
        assert_eq!(t.left(), None);
        // 1 % в час
        drain(&mut t, 101, 20);
        let h = t.left().unwrap() as f64 / 60.0;
        assert!((h - t.pct as f64).abs() < 3.0, "{h} ч при {} %", t.pct);
        // устройство показывает заряд ступенями по 10 %
        let mut t = Track { pct: 90, ..Default::default() };
        for i in 1..=300u32 { let p = 90 - (i / 100 * 10) as u8; t.step(p, false, Some(M)); }
        let h = t.left().unwrap() as f64 / 60.0;
        assert!((h - 30.0).abs() < 2.0, "{h}"); // 60 % по 2 % в час
    }

    #[test]
    fn rough_comes_first() {
        // 1 % в час: первое падение ещё ничего не говорит, второе даёт грубую оценку, третье — обычную
        let mut t = Track { pct: 80, ..Default::default() };
        drain(&mut t, 20, 20);
        assert_eq!(t.left(), None);
        drain(&mut t, 20, 20);
        assert!(t.rough() && (t.left().unwrap() as i32 - 78 * 60).abs() < 3 * 60, "{:?}", t.left());
        drain(&mut t, 20, 20);
        assert!(!t.rough() && t.left().is_some());
        // процент дёрнулся два раза подряд
        let mut t = Track { pct: 80, ..Default::default() };
        drain(&mut t, 3, 1);
        assert_eq!(t.left(), None);
    }

    #[test]
    fn sleep_does_not_count() {
        let mut t = Track { pct: 80, ..Default::default() };
        drain(&mut t, 120, 20);
        let was = t.left().unwrap();
        // ночь: процент упал, но это не расход за работу
        t.step(t.pct - 5, false, None);
        let now = t.left().unwrap();
        assert!(now < was && now > was * 85 / 100, "{was} {now}");
    }

    #[test]
    fn idle_makes_it_longer() {
        let mut t = Track { pct: 80, ..Default::default() };
        drain(&mut t, 80, 20);
        let was = t.left().unwrap();
        for _ in 0..200 { t.step(t.pct, false, Some(M)); }
        assert!(t.left().unwrap() > was * 2);
    }

    #[test]
    fn charging_starts_over() {
        let mut t = Track { pct: 80, warned: 1, ..Default::default() };
        drain(&mut t, 120, 20);
        assert!(t.left().is_some());
        // разброс в два процента — не зарядка
        t.step(t.pct + 2, false, Some(M));
        assert!(t.left().is_some());
        assert!(t.step(t.pct + 1, true, Some(M)));
        assert_eq!((t.left(), t.warned), (None, 0));
        // второй раз на зарядке писать нечего
        assert!(!t.step(t.pct, true, Some(M)));
        // зарядили, пока компьютер был выключен
        let mut t = Track { pct: 20, ..Default::default() };
        drain(&mut t, 160, 20);
        t.step(95, false, None);
        assert_eq!((t.left(), t.pct), (None, 95));
    }

    #[test]
    fn log_survives() {
        let mut t = Track { pct: 80, day: 20446, warned: 1, ..Default::default() };
        assert_eq!(Track::load(&t.save("x")), Some(("x".into(), t.clone())));
        drain(&mut t, 120, 20);
        assert_eq!(Track::load(&t.save("logi:00ff")), Some(("logi:00ff".into(), t)));
        for bad in ["", "x", "x|1|2", "x|300|0|0|||0|0|0", "|1|0|0|||0|0|0", "x|-1|0|0|||0|0|0"] { assert_eq!(Track::load(bad), None, "{bad}"); }
    }

    #[test]
    fn warns_once() {
        let mut t = Track { pct: 25, ..Default::default() };
        let said: Vec<Option<bool>> = [25, 20, 19, 18, 21, 19, 10, 9, 8, 3].iter().map(|&p| { t.step(p, false, None); t.warn(p, false) }).collect();
        assert_eq!(said, [None, None, Some(false), None, None, None, None, Some(true), None, None]);
        t.step(5, true, None);
        assert_eq!(t.warn(5, true), None);
        t.step(5, false, None);
        assert_eq!(t.warn(5, false), Some(true));
    }

    fn read(id: &str, level: Option<Level>, power: Power) -> Found { Found { id: id.into(), name: String::new(), kind: Kind::Mouse, state: State::Read(Reading { level, power }) } }
    fn quiet(id: &str, state: State) -> Found { Found { id: id.into(), name: String::new(), kind: Kind::Mouse, state } }

    #[test]
    fn model() {
        let mut m = Model::default();
        // спит с самого начала: показывать нечего
        assert!(m.update(vec![quiet("a", State::Silent)], 0, 1000, false).0.is_empty() && m.shown.is_empty());
        let (n, save) = m.update(vec![read("a", Some(Level::Percent(15)), Power::Battery)], 180, 1180, false);
        assert_eq!((n.len(), save), (1, true));
        assert_eq!((m.shown[0].name.as_str(), n[0].0.as_str()), ("Мышь", "Мышь: осталось 15%"));
        let (n, save) = m.update(vec![read("a", Some(Level::Percent(15)), Power::Battery)], 360, 1360, false);
        assert_eq!((n.len(), save), (0, false));
        // уснула: виден последний заряд, через два часа молчания уходит из дока
        m.update(vec![quiet("a", State::Silent)], 540, 1540, false);
        assert!(m.shown[0].asleep && m.shown[0].at == 1360);
        m.update(vec![quiet("a", State::Silent)], 540 + FORGET, 9999, false);
        assert!(m.shown.is_empty());
        // на зарядке процент не сообщает и раньше не сообщала
        m.update(vec![read("b", None, Power::Charging)], 9000, 9999, false);
        assert!(m.shown.is_empty());
        // выключенное и отключённое исчезает сразу
        m.update(vec![read("a", Some(Level::Percent(50)), Power::Battery)], 9180, 9999, false);
        m.update(vec![quiet("a", State::Off)], 9360, 9999, false);
        assert!(m.shown.is_empty());
        // геймпад с уровнями
        let (n, _) = m.update(vec![read("p", Some(Level::Rough(Rough::Low)), Power::Battery)], 9540, 9999, false);
        assert_eq!(n[0].0, "Мышь: заряд заканчивается");
        assert!(m.update(vec![read("p", Some(Level::Rough(Rough::Low)), Power::Battery)], 9720, 9999, false).0.is_empty());
    }

    #[test]
    fn growing_means_charging() {
        let mut m = Model::default();
        let mut at = |now: u64, p: u8, power| { m.update(vec![read("k", Some(Level::Percent(p)), power)], now, 0, false); m.shown[0].power };
        use Power::*;
        assert_eq!([at(0, 21, Unsaid), at(180, 22, Unsaid), at(360, 23, Unsaid), at(540, 23, Unsaid)], [Battery, Battery, Charging, Charging]);
        // сняли: процент упал или двадцать минут стоит на месте
        assert_eq!([at(720, 22, Unsaid), at(900, 23, Unsaid), at(1080, 24, Unsaid)], [Battery, Battery, Charging]);
        assert_eq!([at(1700, 24, Unsaid), at(2300, 24, Unsaid), at(2480, 25, Unsaid)], [Charging, Battery, Battery]);
        // зарядили, пока компьютер спал, — сейчас уже не на зарядке
        assert_eq!(at(9000, 90, Unsaid), Battery);
        // полная остаётся на зарядке, пока процент не упадёт
        assert_eq!([at(9180, 99, Unsaid), at(9360, 100, Unsaid), at(9900, 100, Unsaid), at(10500, 100, Unsaid), at(11100, 100, Unsaid), at(11280, 99, Unsaid)], [Charging, Full, Full, Full, Full, Battery]);
        // устройство говорит о зарядке само: снятое с неё сразу на батарее
        assert_eq!([at(11460, 99, Charging), at(11640, 100, Unsaid)], [Charging, Battery]);
        // сообщает о зарядке само: колебания процента вверх зарядкой не считаем
        assert_eq!([at(11820, 38, Battery), at(12000, 40, Battery), at(12180, 43, Battery)], [Battery; 3]);
    }

    #[test]
    fn game_counts_but_night_does_not() {
        for (game, want) in [(true, 3 * 3600), (false, 0)] {
            let mut m = Model::default();
            m.update(vec![read("a", Some(Level::Percent(80)), Power::Battery)], 100, 0, false);
            m.update(vec![read("a", Some(Level::Percent(70)), Power::Battery)], 100 + 3 * 3600, 0, game);
            assert_eq!(m.tracks["a"].t, want);
            assert_eq!(m.tracks["a"].d, if game { 10 } else { 0 });
        }
    }

    #[test]
    fn game_slows_but_a_click_works() {
        let t0 = Instant::now();
        let sec = |n: Option<Instant>| n.map(|n| (n - t0).as_secs());
        let mut s = Shared::default();
        assert_eq!(sec(due(t0, Some(EVERY), &s)), Some(EVERY));
        assert_eq!(sec(due(t0, None, &s)), None);
        s.game = true;
        assert_eq!(sec(due(t0, Some(EVERY), &s)), Some(GAME));
        assert_eq!(sec(due(t0, Some(SOON), &s)), Some(GAME));
        assert_eq!(sec(due(t0, None, &s)), None);
        // подключённое посреди игры подождёт, щелчок — нет
        s.changed = Some(t0);
        assert_eq!(sec(due(t0, Some(EVERY), &s)), Some(GAME));
        s.now = true;
        assert_eq!(sec(due(t0, Some(EVERY), &s)), Some(0));
        // игру свернули
        s.now = false;
        s.game = false;
        assert_eq!(sec(due(t0, Some(EVERY), &s)), Some(10));
    }

    #[test]
    fn words() {
        let mut d = sample()[1].clone();
        let mut t = |level, power, left| { d.level = level; d.power = power; d.left = left; (d.level_text(), d.tip(), d.left_text()) };
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(t(Level::Percent(55), Power::Battery, None), ("55%".into(), "Мышь ATK: 55%".into(), s("Пока не знаю, на сколько хватит", "Нужно понаблюдать около часа")));
        assert_eq!(t(Level::About(55), Power::Charging, None), ("около 55%".into(), "Мышь ATK: около 55%, заряжается".into(), s("Заряжается", "")));
        assert_eq!(t(Level::Rough(Rough::Mid), Power::Battery, None).1, "Мышь ATK: заряд средний");
        assert_eq!(t(Level::Percent(5), Power::Battery, Some(40)).2, s("Осталось меньше часа", ""));
        assert_eq!(t(Level::Percent(5), Power::Battery, Some(130)).2, s("Примерно 2 часа работы", ""));
        assert_eq!(t(Level::Percent(80), Power::Battery, Some(91 * 60)).2, s("Примерно 90 часов работы", "Это 11 дней по 8 часов"));
        let mut d = sample()[1].clone();
        d.rough = true;
        assert_eq!(d.left_text(), s("Грубо 35 часов работы", "Это 4 дня по 8 часов"));
        d.at = 1000;
        assert_eq!(d.when_text(1010), "Обновлено только что");
        assert_eq!(d.when_text(1000 + 180), "Обновлено 3 минуты назад");
        d.asleep = true;
        assert_eq!(d.when_text(1000 + 3700), "Спит, заряд узнан 1 час назад");
    }

    #[test]
    fn four_rings_and_the_empty_one() {
        let mut v = sample();
        v[2].level = Level::Percent(90);
        for i in 0..3 { let mut d = v[0].clone(); d.id = format!("x{i}"); v.push(d); }
        v[6].level = Level::Percent(9);
        let ids: Vec<String> = for_dock(&v, 4).into_iter().map(|d| d.id).collect();
        assert_eq!(ids, ["k", "m", "h", "x2"]);
        v[6].power = Power::Charging;
        assert!(!v[6].low());
    }
}
