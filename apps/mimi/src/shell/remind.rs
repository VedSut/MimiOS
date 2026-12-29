//! Таймеры, напоминания и «помидор». Живут в оболочке, переживают перезагрузку (реестр).
//!
//! Задать: в поиске Пуска («таймер 20», «напомни через час позвонить», «напомни в 18:30 …», «помидор»),
//! в меню Mimi и в быстрых настройках.

use crate::util::*;
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Timer, Remind, Work(u32), Break(u32), Power(Power) }

/// отложенное выключение и его родня
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Power { Off, Restart, Sleep, Lock }

const POWER: [(Power, &str); 4] = [(Power::Off, "off"), (Power::Restart, "restart"), (Power::Sleep, "sleep"), (Power::Lock, "lock")];

impl Power {
    /// что сделает Mimi, что она говорит сама, как это назвать в списке
    pub fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Power::Off => ("выключит компьютер", "Выключу компьютер", "Выключение компьютера"),
            Power::Restart => ("перезагрузит компьютер", "Перезагружу компьютер", "Перезагрузка"),
            Power::Sleep => ("усыпит компьютер", "Усыплю компьютер", "Сон компьютера"),
            Power::Lock => ("заблокирует компьютер", "Заблокирую компьютер", "Блокировка компьютера"),
        }
    }
    pub fn run(self) {
        use crate::sys::power::*;
        match self { Power::Off => shutdown(), Power::Restart => restart(), Power::Sleep => sleep(), Power::Lock => lock() }
    }
}

#[derive(Clone, Debug)]
pub struct Rem { pub id: u64, pub end: i64, pub total: i64, pub text: String, pub kind: Kind }

pub const WORK: i64 = 25 * 60;
pub const BREAK: i64 = 5 * 60;
pub const LONG_BREAK: i64 = 15 * 60;

thread_local! { static LIST: RefCell<Option<Vec<Rem>>> = const { RefCell::new(None) }; }

pub fn now_unix() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

fn load() -> Vec<Rem> {
    reg_multi(HKCU, MIMI_KEY, "Reminders").iter().enumerate().filter_map(|(i, l)| {
        let mut it = l.splitn(4, '|');
        let end = it.next()?.parse().ok()?;
        let total = it.next()?.parse().ok()?;
        let k = it.next()?;
        let kind = match k.split_once(':') { Some(("w", n)) => Kind::Work(n.parse().ok()?), Some(("b", n)) => Kind::Break(n.parse().ok()?), Some(("p", n)) => Kind::Power(POWER.iter().find(|p| p.1 == n)?.0), _ => if k == "r" { Kind::Remind } else { Kind::Timer } };
        Some(Rem { id: i as u64 + 1, end, total, text: it.next().unwrap_or("").to_string(), kind })
    }).collect()
}

fn save(v: &[Rem]) {
    let lines: Vec<String> = v.iter().map(|r| {
        let k = match r.kind { Kind::Timer => "t".to_string(), Kind::Remind => "r".into(), Kind::Work(n) => format!("w:{n}"), Kind::Break(n) => format!("b:{n}"), Kind::Power(p) => format!("p:{}", POWER.iter().find(|x| x.0 == p).map_or("", |x| x.1)) };
        format!("{}|{}|{}|{}", r.end, r.total, k, r.text.replace('|', "/"))
    }).collect();
    reg_set_multi(HKCU, MIMI_KEY, "Reminders", &lines);
}

fn with<R>(f: impl FnOnce(&mut Vec<Rem>) -> R) -> R {
    LIST.with(|l| { let mut l = l.borrow_mut(); let v = l.get_or_insert_with(load); f(v) })
}

pub fn list() -> Vec<Rem> { with(|v| { let mut v = v.clone(); v.sort_by_key(|r| r.end); v }) }

/// ближайший: (осталось секунд, доля прошедшего, вид)
pub fn nearest() -> Option<(i64, f32, Kind)> {
    let now = now_unix();
    list().first().map(|r| ((r.end - now).max(0), 1.0 - ((r.end - now).max(0) as f32 / r.total.max(1) as f32), r.kind))
}

fn add(secs: i64, text: &str, kind: Kind) {
    with(|v| {
        let id = v.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        v.push(Rem { id, end: now_unix() + secs, total: secs, text: text.trim().to_string(), kind });
        save(v);
    });
    refresh();
}

pub fn add_timer(secs: i64, text: &str) {
    add(secs, text, if text.trim().is_empty() { Kind::Timer } else { Kind::Remind });
    crate::pet::remark(&format!("Хорошо! Напомню через {}.", fmt_dur(secs)), true);
}

pub fn pomodoro() {
    with(|v| { v.retain(|r| !matches!(r.kind, Kind::Work(_) | Kind::Break(_))); save(v); });
    add(WORK, "", Kind::Work(1));
    crate::pet::remark("Помидор пошёл! 25 минут работаем, потом отдых.", true);
}

pub fn cancel(id: u64) {
    with(|v| { v.retain(|r| r.id != id); save(v); });
    if power().is_none() { super::notify::dismiss(KEEP_ON); }
    refresh();
}

// ------------------------------------------------------------------ отложенное выключение

/// действие карточки «Выключу через минуту»
pub const KEEP_ON: &str = "keep-on";

thread_local! {
    static LAST_TICK: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    /// о каком сроке уже предупредили
    static WARNED: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

fn power() -> Option<(Rem, Power)> { with(|v| v.iter().find_map(|r| match r.kind { Kind::Power(p) => Some((r.clone(), p)), _ => None })) }

/// назначить; прежнее назначенное заменяется
pub fn add_power(p: Power, secs: i64) {
    with(|v| v.retain(|r| !matches!(r.kind, Kind::Power(_))));
    WARNED.set(0);
    add(secs, p.words().2, Kind::Power(p));
}

/// отменить назначенное; false — и не было
pub fn keep_on() -> bool { power().map(|(r, _)| cancel(r.id)).is_some() }

#[derive(PartialEq, Debug)]
enum Step { Wait, Warn, Run, Drop }

/// left — сколько осталось, gap — сколько прошло с прошлой проверки. Проверки идут раз в секунду: большой пропуск
/// значит, что компьютер спал или запускался. Если срок прошёл в это время или до него меньше минуты, не делаем ничего
fn step(left: i64, gap: i64, warned: bool) -> Step {
    if left < 60 && gap > 15 || left < -15 { Step::Drop } else if left <= 0 { Step::Run } else if left <= 60 && !warned { Step::Warn } else { Step::Wait }
}

fn power_tick(now: i64) {
    let gap = now - LAST_TICK.replace(now);
    let Some((r, p)) = power() else { return };
    match step(r.end - now, gap, WARNED.get() == r.end) {
        Step::Wait => {}
        Step::Warn => {
            WARNED.set(r.end);
            super::notify::urgent(&format!("{} через {}", p.words().1, fmt_dur(r.end - now)), "Нажмите сюда, чтобы отменить.", KEEP_ON, (r.end - now) as f64);
            crate::pet::remark(&format!("{} через {}. Передумать можно в уведомлении.", p.words().1, fmt_dur(r.end - now)), true);
        }
        Step::Run => { cancel(r.id); p.run(); }
        Step::Drop => { cancel(r.id); super::notify::here(&format!("{} отменяется", p.words().2), "Назначенное время пришлось на сон или запуск компьютера.", "", None); }
    }
}

fn refresh() {
    if let Some(d) = super::try_with(|s| s.dock) { crate::host::redraw(d); }
    if let Some(p) = super::try_with(|s| s.pet) { if !p.is_null() { crate::host::redraw(p); } }
}

/// раз в секунду из дока: сработавшие — уведомить
pub fn tick() {
    let now = now_unix();
    power_tick(now);
    let due: Vec<Rem> = with(|v| {
        let (d, rest): (Vec<Rem>, Vec<Rem>) = v.iter().cloned().partition(|r| r.end <= now && !matches!(r.kind, Kind::Power(_)));
        if !d.is_empty() { *v = rest; save(v); }
        d
    });
    for r in due {
        let late = now - r.end > 120; // проспали (компьютер был выключен)
        match r.kind {
            Kind::Work(n) => {
                if !late { crate::sys::diary::mark("pom"); }
                let long = n % 4 == 0;
                super::notify::push("Перерыв!", if long { "Четыре помидора позади. Отдохни 15 минут." } else { "25 минут прошло. Отдохни 5 минут: встань, попей воды." }, "", None);
                if long { crate::pet::play(crate::scene::Scene::Cheer, 5.0, "Четыре помидора! Вот это работа!"); }
                else { crate::pet::play(crate::scene::Scene::Cocoa, 40.0, "Перерыв! Я за какао."); }
                crate::sounds::play_any("timer");
                if !late { add(if long { LONG_BREAK } else { BREAK }, "", Kind::Break(n)); }
            }
            Kind::Break(n) => {
                super::notify::push("Перерыв закончился", "Начинаю следующий помидор. Остановить можно в быстрых настройках.", "", None);
                crate::pet::remark("Снова за работу!", true);
                crate::sounds::play_any("timer");
                if !late { add(WORK, "", Kind::Work(n + 1)); }
            }
            _ => {
                let title = if r.text.is_empty() { "Время вышло".to_string() } else { "Напоминание".to_string() };
                let body = if r.text.is_empty() { format!("Прошло {}.", fmt_dur(r.total)) } else { r.text.clone() };
                super::notify::push(&title, &body, "", None);
                crate::pet::remark(if r.text.is_empty() { "Дзынь! Время вышло." } else { &r.text }, true);
                crate::sounds::play_any("timer");
            }
        }
    }
}

pub fn fmt_dur(secs: i64) -> String {
    let m = (secs + 30) / 60;
    if secs < 60 { plural(secs as usize, "секунду", "секунды", "секунд") }
    else if m < 60 { plural(m as usize, "минуту", "минуты", "минут") }
    else if m % 60 == 0 { plural((m / 60) as usize, "час", "часа", "часов") }
    else { format!("{} {}", plural((m / 60) as usize, "час", "часа", "часов"), plural((m % 60) as usize, "минуту", "минуты", "минут")) }
}

pub fn fmt_left(secs: i64) -> String {
    if secs >= 3600 { format!("{}:{:02}:{:02}", secs / 3600, secs % 3600 / 60, secs % 60) } else { format!("{:02}:{:02}", secs / 60, secs % 60) }
}

/// разбор фразы из поиска: (через сколько секунд, текст, подпись для результата)
pub enum Parsed { In(i64, String), Pomodoro }

pub fn parse(q: &str) -> Option<Parsed> {
    let q = q.split_whitespace().collect::<Vec<_>>().join(" "); // лишние пробелы сбивали поиск текста
    let q = q.as_str();
    let low = q.trim().to_lowercase();
    if low == "помидор" || low == "pomodoro" || low.starts_with("помидор ") { return Some(Parsed::Pomodoro); }
    let rest = if let Some(r) = low.strip_prefix("таймер") { r.trim().to_string() }
        else if let Some(r) = low.strip_prefix("напомни") { r.trim().to_string() }
        else if let Some(r) = low.strip_prefix("timer") { r.trim().to_string() }
        else { return None };
    // сохранить исходный регистр текста напоминания
    let orig_tail = |consumed_low: &str| -> String {
        let idx = q.to_lowercase().find(consumed_low).map(|i| i + consumed_low.len()).unwrap_or(q.len());
        q.get(idx..).unwrap_or("").trim().to_string()
    };
    let rest = rest.strip_prefix("через").map(|s| s.trim().to_string()).unwrap_or(rest);
    // «в 18:30 …»
    if let Some(r) = rest.strip_prefix("в ") {
        let tok = r.split_whitespace().next()?;
        let (h, m) = hm(tok)?;
        return Some(Parsed::In(until(h, m), orig_tail(tok)));
    }
    let words: Vec<&str> = rest.split_whitespace().collect();
    let (secs, used) = dur(&words);
    if secs <= 0 || secs > 7 * 86400 { return None; }
    let consumed = words[..used].join(" ");
    let text = if consumed.is_empty() { String::new() } else { orig_tail(&consumed) };
    Some(Parsed::In(secs, text))
}

/// «18:30», «18.30»
pub(super) fn hm(tok: &str) -> Option<(i64, i64)> {
    let (h, m) = tok.split_once(':').or_else(|| tok.split_once('.'))?;
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some((h, m))
}

/// секунд до ближайшего такого времени
pub(super) fn until(h: i64, m: i64) -> i64 {
    let st = local_time();
    let d = h * 3600 + m * 60 - (st.wHour as i64 * 3600 + st.wMinute as i64 * 60 + st.wSecond as i64);
    if d <= 0 { d + 86400 } else { d }
}

/// число словом: «пять», «двадцать пять», «полтора»; сколько слов занято
fn spelled(words: &[&str]) -> Option<(f64, usize)> {
    let one = |w: &str| Some(match w { "один" | "одну" => 1.0, "полтора" | "полторы" => 1.5, "два" | "две" | "пару" => 2.0, "три" => 3.0, "четыре" => 4.0, "пять" => 5.0, "шесть" => 6.0, "семь" => 7.0, "восемь" => 8.0, "девять" => 9.0, "десять" => 10.0, "пятнадцать" => 15.0, "двадцать" => 20.0, "тридцать" => 30.0, "сорок" => 40.0, "пятьдесят" => 50.0, _ => return None });
    let a = one(words.first()?)?;
    match words.get(1).and_then(|w| one(w)) { Some(b) if a >= 20.0 && b < 10.0 => Some((a + b, 2)), _ => Some((a, 1)) }
}

/// сколько времени в начале фразы: «20», «20 минут», «полчаса», «час», «1.5 часа», «90 сек», «полтора часа»;
/// (секунды, сколько слов это заняло)
pub(super) fn dur(words: &[&str]) -> (i64, usize) {
    let (mut secs, mut used) = (0i64, 0usize);
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let num: Option<f64> = w.replace(',', ".").parse().ok().filter(|n| (0.0..1e6).contains(n));
        let unit_of = |u: &str| -> Option<i64> {
            if u.starts_with("сек") || u == "s" || u == "sec" { Some(1) }
            else if u.starts_with("мин") || u == "m" || u == "min" { Some(60) }
            else if u.starts_with("час") || u == "h" || u == "ч" { Some(3600) }
            else { None }
        };
        if let Some(n) = num {
            // число без единиц — минуты: в начале («таймер 20») или в самом конце после часов («час 30»). Иначе это уже текст: «100 рублей»
            let bare = used == 0 || i + 1 == words.len() && secs >= 3600 && secs % 3600 == 0 && n < 60.0;
            let (k, step) = match words.get(i + 1).and_then(|u| unit_of(u)) { Some(k) => (k, 2), None if bare => (60, 1), None => break };
            secs += (n * k as f64) as i64;
            i += step;
            used = i;
        } else if let Some((n, len, k)) = spelled(&words[i..]).and_then(|(n, len)| Some((n, len, unit_of(words.get(i + len)?)?))) {
            // число словом без «минут» или «часов» — уже текст напоминания
            secs += (n * k as f64) as i64;
            i += len + 1;
            used = i;
        } else if w == "полчаса" { secs += 1800; i += 1; used = i; }
        else if w == "час" || w == "часик" || w == "часок" { secs += 3600; i += 1; used = i; }
        else if w == "минуту" || w == "минутку" { secs += 60; i += 1; used = i; }
        else if w == "и" && secs > 0 { i += 1; }
        else { break; }
    }
    (secs, used)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_shutdown_never_happens() {
        // обычный ход: предупредить один раз и сделать вовремя
        assert_eq!((step(61, 1, false), step(60, 1, false), step(59, 1, true), step(0, 1, true), step(-3, 4, true)), (Step::Wait, Step::Warn, Step::Wait, Step::Run, Step::Run));
        // «выключи через 20 секунд»
        assert_eq!(step(20, 1, false), Step::Warn);
        // спал или был перезапущен: срок прошёл, только что прошёл, вот-вот наступит, ещё далеко
        assert_eq!((step(-4000, 7000, false), step(-2, 30, true), step(20, 1_700_000_000, false), step(3000, 7000, false)), (Step::Drop, Step::Drop, Step::Drop, Step::Wait));
    }

    fn at(q: &str) -> Option<(i64, String)> { match parse(q) { Some(Parsed::In(s, t)) => Some((s, t)), _ => None } }

    #[test]
    fn timers() {
        for (q, s, t) in [("таймер 10 минут", 600, ""), ("таймер 20", 1200, ""), ("напомни через 20 минут про чай", 1200, "про чай"), ("Напомни через час Позвонить Ане", 3600, "Позвонить Ане"), ("таймер полчаса", 1800, ""), ("напомни через 1,5 часа", 5400, ""),
            ("напомни через час и 5 минут чай", 3900, "чай"), ("напомни через полтора часа чай", 5400, "чай"), ("напомни через двадцать пять минут чай", 1500, "чай"), ("напомни через час два яйца", 3600, "два яйца"),
            ("напомни через 5 минут 100 рублей", 300, "100 рублей"), ("напомни через 5 минут 2 яйца", 300, "2 яйца"), ("напомни через час и 3 билета", 3600, "и 3 билета"), ("напомни через 5 минут 30 секунд чай", 330, "чай"), ("таймер 1 час 30", 5400, "")] {
            assert_eq!(at(q), Some((s, t.to_string())), "{q}");
        }
        for q in ["таймер", "напомни", "напомни про чай", "таймер inf", "таймер nan", "напомни в 25:00", "чай"] { assert_eq!(at(q), None, "{q}"); }
        assert!(at("напомни в 18:30 чай").is_some_and(|a| a.0 > 0 && a.0 <= 86400 && a.1 == "чай"));
    }
}
