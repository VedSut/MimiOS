//! Таймеры, напоминания и «помидор». Живут в оболочке, переживают перезагрузку (реестр).
//!
//! Задать: в поиске Пуска («таймер 20», «напомни через час позвонить», «напомни в 18:30 …», «помидор»),
//! в меню Mimi и в быстрых настройках.

use crate::util::*;
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Timer, Remind, Work(u32), Break(u32) }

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
        let kind = match k.split_once(':') { Some(("w", n)) => Kind::Work(n.parse().ok()?), Some(("b", n)) => Kind::Break(n.parse().ok()?), _ => if k == "r" { Kind::Remind } else { Kind::Timer } };
        Some(Rem { id: i as u64 + 1, end, total, text: it.next().unwrap_or("").to_string(), kind })
    }).collect()
}

fn save(v: &[Rem]) {
    let lines: Vec<String> = v.iter().map(|r| {
        let k = match r.kind { Kind::Timer => "t".to_string(), Kind::Remind => "r".into(), Kind::Work(n) => format!("w:{n}"), Kind::Break(n) => format!("b:{n}") };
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
    refresh();
}

fn refresh() {
    if let Some(d) = super::try_with(|s| s.dock) { crate::host::redraw(d); }
    if let Some(p) = super::try_with(|s| s.pet) { if !p.is_null() { crate::host::redraw(p); } }
}

/// раз в секунду из дока: сработавшие — уведомить
pub fn tick() {
    let now = now_unix();
    let due: Vec<Rem> = with(|v| {
        let d: Vec<Rem> = v.iter().filter(|r| r.end <= now).cloned().collect();
        if !d.is_empty() { v.retain(|r| r.end > now); save(v); }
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
        let (h, m) = tok.split_once(':').or_else(|| tok.split_once('.'))?;
        let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
        if h > 23 || m > 59 { return None; }
        let st = local_time();
        let cur = st.wHour as i64 * 3600 + st.wMinute as i64 * 60 + st.wSecond as i64;
        let mut d = h * 3600 + m * 60 - cur;
        if d <= 0 { d += 86400; }
        return Some(Parsed::In(d, orig_tail(tok)));
    }
    // «20», «20 минут», «полчаса», «час», «1.5 часа», «90 сек»
    let words: Vec<&str> = rest.split_whitespace().collect();
    let (mut secs, mut used) = (0i64, 0usize);
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let num: Option<f64> = w.replace(',', ".").parse().ok();
        let unit_of = |u: &str| -> Option<i64> {
            if u.starts_with("сек") || u == "s" || u == "sec" { Some(1) }
            else if u.starts_with("мин") || u == "m" || u == "min" { Some(60) }
            else if u.starts_with("час") || u == "h" || u == "ч" { Some(3600) }
            else { None }
        };
        if let Some(n) = num {
            let (k, step) = match words.get(i + 1).and_then(|u| unit_of(u)) { Some(k) => (k, 2), None => (60, 1) };
            secs += (n * k as f64) as i64;
            i += step;
            used = i;
        } else if w == "полчаса" { secs += 1800; i += 1; used = i; }
        else if w == "час" || w == "часик" { secs += 3600; i += 1; used = i; }
        else if w == "минуту" || w == "минутку" { secs += 60; i += 1; used = i; }
        else if w == "и" && secs > 0 { i += 1; }
        else { break; }
    }
    if secs <= 0 || secs > 7 * 86400 { return None; }
    let consumed = words[..used].join(" ");
    let text = if consumed.is_empty() { String::new() } else { orig_tail(&consumed) };
    Some(Parsed::In(secs, text))
}
