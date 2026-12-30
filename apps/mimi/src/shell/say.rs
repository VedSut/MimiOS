//! Mimi понимает фразы: «выключи через час», «сделай дискорд тише», «найди фото за неделю».
//!
//! Разбор — чистая функция без догадок: каждое слово должно найти своё место, иначе это обычный поиск.

use super::apps::App;
use super::remind::{self, Power};
use super::wins::Win;
use super::with;
use crate::util::*;

/// программа, о которой говорят: имя для ответа и ключ, как у окон и ярлыков
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prog { pub name: String, pub key: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When { Now, In(i64), At(i64, i64) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vol { Set(u8), Step(i8), Mute(bool) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Play { Pause, Go, Next, Prev }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Any, Photo, Video, Docs, Zip }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Say {
    Power(Power, When),
    KeepOn,
    Volume(Vol),
    AppVolume(Prog, Vol),
    Play(Play),
    Quiet(bool),
    Dark(bool),
    Night(bool),
    /// 0 — Wi-Fi, 1 — Bluetooth
    Radio(u8, bool),
    Open(Prog),
    Close(Prog),
    /// страница Mimi Settings и как её назвать
    Page(&'static str, &'static str),
    /// номер в FOLDERS
    Folder(usize),
    /// вид, с какого и по какой день назад, только скачанное
    Files { kind: Kind, from: u16, to: u16, got: bool },
    /// показать найденный файл в папке
    Show(String),
    /// секрет: набор «Ланос 2011»
    Lanos,
}

// ------------------------------------------------------------------ слова

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum W {
    Off, OffNoun, On, Restart, Sleep, SleepNoun, Send, Lock, Cancel, Not, Pc, Screen, Sound, Quiet, Loud, Make, Mute, Max, Percent, Prep, To,
    Pause, Stop, Go, Skip, Next, Prev, Music, Disturb, Mode, Dark, Light, Theme, Night, Glow, Wifi, Bt, Open, Close, Find, Got, Any,
    Today, Yesterday, Before, Week, Month, Day, File, Photo, Video, Docs, Zip,
}

const WORDS: &[(W, &str)] = &[
    (W::Off, "выключи выключить выключай выключать отключи отключить вырубай выруби вырубить погаси"),
    (W::OffNoun, "выключение отключение перезагрузку перезагрузка перезапуск блокировку"),
    (W::On, "включи включить включай вруби врубай"),
    (W::Restart, "перезагрузи перезагрузить перезагружай перезагрузись перезапусти перезапустить"),
    (W::Sleep, "усыпи усыпить усыпляй"),
    (W::SleepNoun, "сон спящий"),
    (W::Send, "отправь отправить уложи переведи"),
    (W::Lock, "заблокируй заблокировать блокируй залочь"),
    (W::Cancel, "отмени отменить отмена отменяй"),
    (W::Not, "не"),
    (W::Pc, "компьютер компьютера компьютером комп компа пк ноутбук ноут систему винду виндовс windows"),
    (W::Screen, "экран"),
    (W::Sound, "звук звука звуку громкость громкости"),
    (W::Quiet, "тише потише тихо убавь приглуши"),
    (W::Loud, "громче погромче громко прибавь"),
    (W::Make, "сделай сделать поставь поставить установи верни"),
    (W::Mute, "заглуши заглушить без убери"),
    (W::Max, "максимум полную"),
    (W::Percent, "% процент процента процентов"),
    (W::Prep, "на в во у за"),
    (W::To, "до"),
    (W::Pause, "пауза паузу"),
    (W::Stop, "останови остановить стоп"),
    (W::Go, "продолжи продолжай играй"),
    (W::Skip, "дальше"),
    (W::Next, "следующая следующую следующий следующее переключи"),
    (W::Prev, "предыдущая предыдущую предыдущий прошлая прошлую прошлый"),
    (W::Music, "музыка музыку музыки песня песню песни трек трека"),
    (W::Disturb, "беспокоить беспокой беспокойте мешай мешать отвлекай отвлекать"),
    (W::Mode, "режим"),
    (W::Dark, "темная темную темный темной"),
    (W::Light, "светлая светлую светлый светлой"),
    (W::Theme, "тема тему темы"),
    (W::Night, "ночной"),
    (W::Glow, "свет"),
    (W::Wifi, "wifi wi-fi вайфай вай-фай вифи"),
    (W::Bt, "bluetooth блютуз блютус блутус"),
    (W::Open, "открой открыть открывай запусти запустить запускай"),
    (W::Close, "закрой закрыть закрывай"),
    (W::Find, "найди найти поищи покажи показать"),
    (W::Got, "скачал скачала скачали скачано скачивал скачивала скачанное скачанные скачанный загрузил загрузила"),
    (W::Any, "я что какой какие где все всё эту этой этот мои последние последнюю последний"),
    (W::Today, "сегодня сегодняшний сегодняшние сегодняшнее"),
    (W::Yesterday, "вчера вчерашний вчерашние вчерашнее"),
    (W::Before, "позавчера позавчерашний позавчерашние"),
    (W::Week, "неделю неделе недели"),
    (W::Month, "месяц месяца"),
    (W::Day, "день дня дней"),
    (W::File, "файл файлы файла файлов"),
    (W::Photo, "фото фотку фотки фотографию фотографии картинку картинки снимок снимки"),
    (W::Video, "видео ролик ролики"),
    (W::Docs, "документ документы"),
    (W::Zip, "архив архивы"),
];

/// вежливые и пустые слова
const POLITE: &str = "пожалуйста пожалуста плиз пж ну а и же бы мне мой мою мое мои можешь можно давай сейчас немедленно будь добра добр добры эй слушай программу программа приложение игру папку";
const MIMI: &str = "mimi мими мимишка мимочка";

fn among(list: &str, w: &str) -> bool { list.split(' ').any(|x| x == w) }

/// отличаются не больше чем на одну букву: лишняя, пропущенная, другая или две соседние местами
fn near(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 { return false; }
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (x, y) = (&a[head..], &b[head..]);
    if x.is_empty() || y.is_empty() { return true; }
    x[1..] == y[1..] || x[1..] == *y || *x == y[1..] || (x.len() > 1 && y.len() > 1 && x[0] == y[1] && x[1] == y[0] && x[2..] == y[2..])
}

/// опечатка прощается только в длинном слове и только если оно похоже на одно-единственное
fn class(w: &str) -> Option<W> {
    if let Some(c) = WORDS.iter().find(|c| among(c.1, w)) { return Some(c.0); }
    if w.chars().count() < 6 { return None; }
    let mut like = WORDS.iter().filter(|c| c.1.split(' ').any(|x| x.chars().count() >= 6 && near(x, w)));
    match (like.next(), like.next()) { (Some(c), None) => Some(c.0), _ => None }
}

fn split(q: &str) -> Vec<String> {
    q.to_lowercase().replace('ё', "е").replace('%', " % ").split_whitespace()
        .map(|w| w.trim_matches(|c: char| ".,!?;:«»\"()—".contains(c)))
        .map(|w| w.strip_suffix("-ка").unwrap_or(w).to_string()).filter(|w| !w.is_empty() && w != "-").collect()
}

/// время из фразы: «через час», «в 23:30», «в 9 вечера»; слова о времени из списка уходят
fn when(words: &mut Vec<String>) -> Option<When> {
    if let Some(i) = words.iter().position(|w| w == "через") {
        let rest: Vec<&str> = words[i + 1..].iter().map(|s| s.as_str()).collect();
        let (secs, used) = remind::dur(&rest);
        if secs <= 0 || secs > 86400 { return None; }
        words.drain(i..=i + used);
        return Some(When::In(secs));
    }
    for i in 0..words.len().saturating_sub(1) {
        if words[i] != "в" && words[i] != "во" { continue; }
        let w = words[i + 1].as_str();
        let (mut at, mut n) = match w { "полночь" => ((0, 0), 2), "полдень" => ((12, 0), 2), _ => match remind::hm(w).or_else(|| w.parse().ok().filter(|h| (0..24).contains(h)).map(|h: i64| (h, 0))) { Some(t) => (t, 2), None => continue } };
        if words.get(i + n).is_some_and(|w| among("час часа часов", w)) { n += 1; }
        if let Some(part) = words.get(i + n) {
            let h = at.0;
            match part.as_str() { "вечера" | "дня" if h < 12 => at.0 += 12, "ночи" | "утра" if h == 12 => at.0 = 0, "вечера" | "дня" | "ночи" | "утра" => {} _ => n -= 1 }
            n += 1;
        }
        words.drain(i..i + n);
        return Some(When::At(at.0, at.1));
    }
    Some(When::Now)
}

// ------------------------------------------------------------------ имена программ

/// как программы называют по-русски, когда простая запись латиницей не подходит
const NICK: &[(&str, &str)] = &[
    ("хром", "chrome"), ("гугл", "google"), ("файрфокс", "firefox"), ("фаерфокс", "firefox"), ("эдж", "edge"), ("спотифай", "spotify"), ("вайбер", "viber"), ("ватсап", "whatsapp"), ("вотсап", "whatsapp"),
    ("телега", "telegram"), ("телегу", "telegram"), ("тг", "telegram"), ("дс", "discord"), ("скайп", "skype"), ("эксель", "excel"), ("пейнт", "paint"), ("фотошоп", "photoshop"), ("майнкрафт", "minecraft"),
    ("кс", "counter strike"), ("проводник", "mimi files"), ("терминал", "mimi terminal"), ("магазин", "mimi store"), ("вскод", "visual studio code"),
];

/// слово на слух: «Discord» и «дискорд», «Steam» и «стим» дают одно и то же
fn sound(w: &str) -> String {
    let mut s = String::new();
    for c in w.to_lowercase().chars() {
        let part = match c {
            'а' => "a", 'б' => "b", 'в' | 'w' => "v", 'г' => "g", 'д' => "d", 'е' | 'ё' | 'э' => "e", 'ж' => "zh", 'з' => "z", 'и' | 'й' | 'ы' | 'y' => "i", 'к' | 'q' => "k", 'л' => "l", 'м' => "m", 'н' => "n", 'о' => "o", 'п' => "p",
            'р' => "r", 'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f", 'х' => "h", 'ц' => "ts", 'ч' => "ch", 'ш' | 'щ' => "sh", 'ю' => "iu", 'я' => "ia", 'x' => "ks", 'ь' | 'ъ' => "",
            _ => { s.push(c); continue }
        };
        s.push_str(part);
    }
    let s = s.replace("ch", "\u{1}").replace('c', "k").replace('\u{1}', "ch").replace("ph", "f").replace("ea", "i").replace("ee", "i").replace("oo", "u");
    let mut out = String::new();
    for c in s.chars() { if !out.ends_with(c) || c.is_ascii_digit() { out.push(c); } }
    out
}

/// без окончания: «дискорда», «дискорде», «оперу»
fn stem(s: &str) -> &str { let t = s.trim_end_matches(['a', 'e', 'i', 'o', 'u']); if t.len() >= 3 { t } else { s } }

fn sounds(name: &str) -> Vec<String> { name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(sound).collect() }

/// программа по словам человека: сначала полное имя, потом начало, потом любое слово, потом с опечаткой
pub fn find<'a>(progs: &'a [Prog], words: &[&str]) -> Option<&'a Prog> {
    let q: Vec<String> = words.iter().flat_map(|w| sounds(NICK.iter().find(|n| n.0 == *w || (w.chars().count() > 3 && near(n.0, w) && w.starts_with(n.0))).map_or(*w, |n| n.1))).collect();
    if q.is_empty() || q.iter().all(|w| w.len() < 2) { return None; }
    progs.iter().filter_map(|p| {
        let n = sounds(&p.name);
        let at = |same: &dyn Fn(&str, &str) -> bool| (0..(n.len() + 1).saturating_sub(q.len())).find(|&i| n[i..].iter().zip(&q).all(|(a, b)| same(a, b)));
        let exact = at(&|a, b| stem(a) == stem(b));
        let i = exact.or_else(|| at(&|a, b| stem(a) == stem(b) || (a.len() >= 6 && b.len() >= 6 && near(stem(a), stem(b)))))?;
        Some(((exact.is_none(), n.len() != q.len(), i > 0, p.name.len()), p))
    }).min_by_key(|x| x.0).map(|x| x.1)
}

/// окно или сеанс звука принадлежит этой программе. label — заголовок окна или описание файла
fn same(p: &Prog, key: &str, path: &str, label: &str) -> bool {
    let file = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    key == p.key || [file.as_str(), label].iter().any(|l| !l.is_empty() && sounds(l) == sounds(&p.name))
}

/// всё, что можно назвать по имени: установленное и открытое сейчас
pub fn progs(apps: &[App], wins: &[Win]) -> Vec<Prog> {
    let open = wins.iter().filter(|w| !apps.iter().any(|a| a.key == w.key)).map(|w| {
        let name = w.key.strip_prefix("uwp:").map(|t| t.to_string()).or_else(|| std::path::Path::new(&w.exe).file_stem().map(|s| s.to_string_lossy().to_string()));
        Prog { name: name.unwrap_or_default(), key: w.key.clone() }
    });
    apps.iter().map(|a| Prog { name: a.name.clone(), key: a.key.clone() }).chain(open).collect()
}

// ------------------------------------------------------------------ разбор

const PAGES: &[(&str, &str, &str)] = &[
    ("звук звука громкости", "sound", "настройки звука"), ("экран экрана монитора", "display", "настройки экрана"), ("сеть сети интернета wifi wi-fi вайфай", "network", "настройки сети"),
    ("bluetooth блютуз устройств мыши наушников", "devices", "настройки Bluetooth и устройств"), ("оформление оформления обоев темы", "look", "настройки оформления"), ("автозагрузку автозагрузки автозагрузка", "startup", "автозагрузку"),
    ("системы", "system", "настройки системы"), ("времени языка", "time", "настройки времени и языка"), ("mimi мими", "mimi", "настройки Mimi"),
];
const FOLDERS: &[(&str, &str)] = &[("загрузки загрузку", "загрузки"), ("документы", "документы"), ("картинки изображения фото фотографии", "изображения"), ("музыку", "папку с музыкой"), ("видео", "папку с видео"), ("стол", "папку рабочего стола")];

pub fn parse(q: &str, progs: &[Prog]) -> Option<Say> {
    // это имя файла или длинный текст, а не просьба
    if q.chars().count() > 100 { return None; }
    let mut words = split(q);
    let polite = |w: &String| among(MIMI, w) || among(POLITE, w);
    let lead = words.iter().take_while(|w| polite(w)).count();
    words.drain(..lead);
    if let Some(s) = inner(words.clone(), progs) { return Some(s); }
    // «сделай тише, мими»; но «выключи мими» — это не про компьютер
    while words.last().is_some_and(polite) { words.pop(); }
    if words.len() < 2 { return None; }
    inner(words, progs)
}

fn inner(mut words: Vec<String>, progs: &[Prog]) -> Option<Say> {
    if words.iter().any(|w| among("ланос lanos", w)) && words.iter().all(|w| among("ланос lanos део деу дэу daewoo заведи завести включи тема тему 2011 года", w)) { return Some(Say::Lanos); }
    let when = when(&mut words)?;
    words.retain(|w| !among(POLITE, w));
    if words.is_empty() || words.len() > 9 { return None; }
    let cls: Vec<Option<W>> = words.iter().map(|w| class(w)).collect();
    let has = |c: W| cls.contains(&Some(c));
    let only = |list: &[W]| cls.iter().all(|c| c.is_some_and(|c| list.contains(&c)));
    let is = |need: &[W], extra: &[W]| need.iter().all(|c| has(*c)) && cls.iter().all(|c| c.is_some_and(|c| need.contains(&c) || extra.contains(&c)));

    // питание: только здесь у фразы бывает время
    let sleepy = is(&[W::SleepNoun], &[W::Send, W::On, W::Pc, W::Prep, W::Mode]) && (has(W::Send) || has(W::On));
    let power = if is(&[W::Off], &[W::Pc, W::Today]) { Some(Power::Off) } else if is(&[W::Restart], &[W::Pc, W::Today]) { Some(Power::Restart) } else if is(&[W::Sleep], &[W::Pc, W::Today]) || sleepy { Some(Power::Sleep) }
        else if is(&[W::Lock], &[W::Pc, W::Screen]) { Some(Power::Lock) } else { None };
    if let Some(p) = power.filter(|_| when != When::Now || !has(W::Today)) { return Some(Say::Power(p, when)); }
    if when != When::Now { return None; }

    let off_word = [W::Off, W::OffNoun, W::Restart, W::Sleep, W::SleepNoun, W::Lock];
    if (has(W::Cancel) || has(W::Not)) && off_word.iter().any(|c| has(*c)) && only(&[&off_word[..], &[W::Cancel, W::Not, W::Pc]].concat()) { return Some(Say::KeepOn); }
    if is(&[W::Not, W::Disturb], &[W::On, W::Off, W::Mode]) { return Some(Say::Quiet(!has(W::Off))); }
    if has(W::Not) { return None; }

    let turn = has(W::On) != has(W::Off);
    for (i, r) in [W::Wifi, W::Bt].into_iter().enumerate() { if turn && is(&[r], &[W::On, W::Off]) { return Some(Say::Radio(i as u8, has(W::On))); } }
    if has(W::Dark) != has(W::Light) && is(&[W::Theme], &[W::Dark, W::Light, W::On, W::Off, W::Make, W::Prep]) { return Some(Say::Dark(has(W::Dark) != has(W::Off))); }
    if is(&[W::Night, W::Glow], &[W::On, W::Off, W::Make]) { return Some(Say::Night(!has(W::Off))); }

    // музыка
    if is(&[W::Pause], &[W::Make, W::Prep, W::Music, W::On]) || is(&[W::Stop, W::Music], &[]) || is(&[W::Off, W::Music], &[]) { return Some(Say::Play(Play::Pause)); }
    if is(&[W::Go], &[W::Music]) || is(&[W::On, W::Music], &[]) { return Some(Say::Play(Play::Go)); }
    if is(&[W::Skip], &[]) || is(&[W::Next, W::Music], &[W::On, W::Make, W::Prep]) { return Some(Say::Play(Play::Next)); }
    if is(&[W::Prev, W::Music], &[W::On, W::Make]) { return Some(Say::Play(Play::Prev)); }

    if let Some(s) = files(&words, &cls) { return Some(s); }

    // «открой …», «закрой …»: всё, кроме самого глагола, — название
    let rest = |verb: W| -> Vec<&str> { words.iter().zip(&cls).filter(|(_, c)| **c != Some(verb)).map(|(w, _)| w.as_str()).collect() };
    if has(W::Close) { return find(progs, &rest(W::Close)).cloned().map(Say::Close); }
    if has(W::Open) || has(W::Find) {
        let name = rest(if has(W::Open) { W::Open } else { W::Find });
        return place(&name).or_else(|| find(progs, &name).filter(|_| has(W::Open)).cloned().map(Say::Open));
    }
    volume(&words, &cls, progs)
}

fn place(name: &[&str]) -> Option<Say> {
    if name.first().is_some_and(|w| among("настройки параметры", w)) {
        if name.len() == 1 { return Some(Say::Page("", "настройки")); }
        return PAGES.iter().find(|p| name[1..].iter().all(|w| among(p.0, w))).map(|p| Say::Page(p.1, p.2));
    }
    let one = match name { [w] => w, ["рабочий", w @ "стол"] => w, _ => return None };
    if *one == "стол" && name.len() == 1 { return None; }
    if among("автозагрузку", one) { return Some(Say::Page("startup", "автозагрузку")); }
    FOLDERS.iter().position(|f| among(f.0, one)).map(Say::Folder)
}

fn files(words: &[String], cls: &[Option<W>]) -> Option<Say> {
    let has = |c: W| cls.contains(&Some(c));
    let num: Vec<u16> = words.iter().zip(cls).filter(|(_, c)| c.is_none()).filter_map(|(w, _)| w.parse().ok()).collect();
    let spans = [(W::Today, (0, 0)), (W::Yesterday, (1, 1)), (W::Before, (2, 2)), (W::Week, (7, 0)), (W::Month, (30, 0)), (W::Day, (num.first().copied().unwrap_or(1), 0))];
    let kinds = [(W::File, Kind::Any), (W::Photo, Kind::Photo), (W::Video, Kind::Video), (W::Docs, Kind::Docs), (W::Zip, Kind::Zip)];
    let known = |c: W| matches!(c, W::Find | W::Got | W::Any | W::Prep) || spans.iter().any(|s| s.0 == c) || kinds.iter().any(|k| k.0 == c);
    let nums = if has(W::Day) { 1 } else { 0 };
    if num.len() > nums || cls.iter().filter(|c| c.is_none()).count() != num.len() || !cls.iter().flatten().all(|c| known(*c)) { return None; }
    let (mut span, mut kind) = (spans.iter().filter(|s| has(s.0)), kinds.iter().filter(|k| has(k.0)));
    let (Some(s), None) = (span.next(), span.next()) else { return None };
    let (k, None) = (kind.next(), kind.next()) else { return None };
    let got = has(W::Got);
    // «вчера» или «видео за неделю» без просьбы найти — обычный поиск
    if !(got || has(W::Find) && k.is_some()) || s.1.0 == 0 && s.0 == W::Day || s.1.0 > 366 { return None; }
    Some(Say::Files { kind: k.map_or(Kind::Any, |k| k.1), from: s.1.0, to: s.1.1, got })
}

fn volume(words: &[String], cls: &[Option<W>], progs: &[Prog]) -> Option<Say> {
    let has = |c: W| cls.contains(&Some(c));
    let (mut num, mut name) = (None, Vec::new());
    for (w, c) in words.iter().zip(cls) {
        match (c, w.parse::<u32>()) {
            (Some(W::Make | W::Sound | W::Quiet | W::Loud | W::Mute | W::On | W::Off | W::Prep | W::To | W::Percent | W::Max), _) => {}
            (Some(W::Music), _) => name.push(w.as_str()),
            (None, Ok(n)) if num.is_none() && n <= 100 => num = Some(n as u8),
            (None, Err(_)) => name.push(w.as_str()),
            _ => return None,
        }
    }
    let (on, off) = (has(W::On), has(W::Off) || has(W::Mute));
    let step = has(W::Quiet) != has(W::Loud);
    let v = if has(W::Quiet) && has(W::Loud) || on && off { return None }
        else if step && !on && !off && !has(W::Max) { match num { Some(n) if has(W::To) => Vol::Set(n), n => { let d = n.unwrap_or(10) as i8; Vol::Step(if has(W::Quiet) { -d } else { d }) } } }
        else if on || off { if step || num.is_some() || has(W::Max) || !has(W::Sound) && !cls.contains(&Some(W::Mute)) { return None; } Vol::Mute(off) }
        else if has(W::Max) && num.is_none() { Vol::Set(100) }
        else { Vol::Set(num?) };
    // «музыку тише» — это про весь звук, если такой программы нет
    let plain = name.is_empty() || name.iter().all(|w| class(w) == Some(W::Music));
    if !plain { if let Some(p) = find(progs, &name) { return (has(W::Sound) || has(W::Percent) || has(W::Mute) || has(W::Max) || step).then(|| Say::AppVolume(p.clone(), v)); } }
    (plain && (has(W::Sound) || step)).then_some(Say::Volume(v))
}

// ------------------------------------------------------------------ слова в ответ

fn days(from: u16, to: u16) -> String {
    match (from, to) { (0, _) => "за сегодня".into(), (1, 1) => "за вчера".into(), (2, 2) => "за позавчера".into(), (7, _) => "за неделю".into(), (30, _) => "за месяц".into(), (1, _) => "за день".into(), (n, _) => format!("за {}", plural(n as usize, "день", "дня", "дней")) }
}

impl Say {
    /// что Mimi сделает: «выключит компьютер через 1 час»
    pub fn title(&self) -> String {
        let vol = |v: &Vol, what: &str| match v {
            Vol::Set(n) => format!("поставит громкость{what} {n}%"),
            Vol::Step(n) => format!("сделает{what} {} на {}%", if *n < 0 { "тише" } else { "громче" }, n.unsigned_abs()),
            Vol::Mute(m) => format!("{} звук{what}", if *m { "выключит" } else { "включит" }),
        };
        match self {
            Say::Power(p, w) => format!("{}{}", p.words().0, match w { When::Now => String::new(), When::In(s) => format!(" через {}", remind::fmt_dur(*s)), When::At(h, m) => format!(" в {h}:{m:02}") }),
            Say::KeepOn => "отменит выключение".into(),
            Say::Volume(v) => vol(v, ""),
            Say::AppVolume(p, v) => format!("{}: {}", p.name, vol(v, "")),
            Say::Play(p) => match p { Play::Pause => "поставит музыку на паузу", Play::Go => "включит музыку", Play::Next => "включит следующую песню", Play::Prev => "включит предыдущую песню" }.into(),
            Say::Quiet(on) => if *on { "включит «Не беспокоить»" } else { "выключит «Не беспокоить»" }.into(),
            Say::Dark(d) => if *d { "включит тёмную тему" } else { "включит светлую тему" }.into(),
            Say::Night(on) => format!("{} ночной свет", if *on { "включит" } else { "выключит" }),
            Say::Radio(k, on) => format!("{} {}", if *on { "включит" } else { "выключит" }, if *k == 0 { "Wi-Fi" } else { "Bluetooth" }),
            Say::Open(p) => format!("откроет {}", p.name),
            Say::Close(p) => format!("закроет {}", p.name),
            Say::Page(_, t) => format!("откроет {t}"),
            Say::Folder(i) => format!("откроет {}", FOLDERS.get(*i).map_or("", |f| f.1)),
            Say::Files { kind, from, to, got } => format!("{}{} {}", if *got { "скачанные " } else { "" }, match kind { Kind::Any => "файлы", Kind::Photo => "фото", Kind::Video => "видео", Kind::Docs => "документы", Kind::Zip => "архивы" }, days(*from, *to)),
            Say::Show(_) => "покажет файл в папке".into(),
            Say::Lanos => "заведёт Ланос".into(),
        }
    }

    pub fn hint(&self) -> &'static str {
        match self {
            Say::Power(_, w) if *w != When::Now => "Предупредит за минуту. Отменить: «отмени выключение»",
            Say::Close(_) => "Попросит программу закрыться, несохранённое она предложит сохранить",
            _ => "Enter — выполнить",
        }
    }
}

/// ответ Mimi: облачком, а если её не видно — уведомлением
pub fn answer(t: &str) {
    if crate::host::visible(with(|s| s.pet)) { crate::pet::remark(t, true); } else { super::notify::here("Mimi", t, "", None); }
}

fn after_volume() { super::refresh_status(); crate::host::redraw(with(|s| s.dock)); }

pub fn run(s: &Say) {
    use super::{media, search::Cmd};
    use crate::sys::{audio, mixer, quick};
    match s {
        Say::Power(p, When::Now) => p.run(),
        Say::Power(p, w) => {
            let secs = match w { When::At(h, m) => remind::until(*h, *m), When::In(s) => *s, When::Now => 0 };
            remind::add_power(*p, secs);
            answer(&format!("{} через {}. Отменить: «отмени выключение».", p.words().1, remind::fmt_dur(secs)));
        }
        Say::KeepOn => answer(if remind::keep_on() { "Отменила. Компьютер останется включённым." } else { "Выключение и не было назначено." }),
        Say::Volume(v) => {
            let Some((now, _)) = audio::get() else { return answer("Не нашла, на чём играть звук.") };
            let to = match v { Vol::Mute(m) => { audio::set_mute(*m); after_volume(); return answer(if *m { "Тишина." } else { "Звук включён." }); } Vol::Set(n) => *n as f32 / 100.0, Vol::Step(n) => (now + *n as f32 / 100.0).clamp(0.0, 1.0) };
            audio::set(to);
            after_volume();
            answer(&format!("Громкость {}%.", (to * 100.0).round()));
        }
        Say::AppVolume(p, v) => {
            let (p, v) = (p.clone(), *v);
            std::thread::spawn(move || {
                let done = mixer::change(|a| same(&p, &a.key, &a.path, &a.name), |a| match v { Vol::Mute(m) => mixer::Set::Mute(m), Vol::Set(n) => mixer::Set::Vol(n as f32 / 100.0), Vol::Step(n) => mixer::Set::Vol((a.vol + n as f32 / 100.0).clamp(0.0, 1.0)) });
                shell_cmd(&match done { None => format!("say:{} сейчас молчит: менять нечего.", p.name), Some(a) if a.muted => format!("say:{} теперь без звука.", p.name), Some(a) => format!("say:{}: громкость {}%.", p.name, (a.vol * 100.0).round()) });
            });
        }
        Say::Play(p) => {
            let Some(now) = media::plain() else { return answer("Сейчас ничего не играет.") };
            let (cmd, t) = match p {
                Play::Pause if !now.playing => (None, "Уже на паузе."), Play::Go if now.playing => (None, "Уже играет."),
                Play::Next if !now.next => (None, "Проигрыватель не даёт переключить дальше."), Play::Prev if !now.prev => (None, "Проигрыватель не даёт вернуться назад."),
                Play::Pause => (Some(media::Cmd::Toggle), "Поставила на паузу."), Play::Go => (Some(media::Cmd::Toggle), "Играем!"), Play::Next => (Some(media::Cmd::Next), "Следующая!"), Play::Prev => (Some(media::Cmd::Prev), "Вернула предыдущую."),
            };
            if let Some(c) = cmd { media::send(c); }
            answer(t);
        }
        Say::Quiet(on) => { set_flag("DND", *on); answer(if *on { "Тишина. Уведомления ждут в списке у часов." } else { "Снова показываю уведомления." }); }
        Say::Dark(d) => {
            let m = if *d { crate::look::Mode::Dark } else { crate::look::Mode::Light };
            std::thread::spawn(move || crate::look::set_mode(m));
            answer(if *d { "Включаю тёмную тему." } else { "Включаю светлую тему." });
        }
        Say::Night(on) => {
            set_flag("NightLight", *on);
            quick::sync_night(true);
            answer(if *on { "Тёплые тона включены." } else if quick::night_wanted() { "Сейчас он горит по расписанию. Расписание — в настройках Mimi." } else { "Обычные цвета вернулись." });
        }
        Say::Radio(k, on) => {
            let (r, name) = (quick::radios(), if *k == 0 { "Wi-Fi" } else { "Bluetooth" });
            if r.known && (if *k == 0 { r.wifi } else { r.bt }).is_none() { return answer(&format!("Адаптера {name} здесь нет.")); }
            quick::set_radio(*k, *on, 0);
            answer(&format!("{} {name}.", if *on { "Включаю" } else { "Выключаю" }));
        }
        Say::Open(p) => {
            let app = with(|s| s.apps.iter().find(|a| a.key == p.key && a.name == p.name).cloned());
            if let Some(a) = app { super::apps::launch(&a); }
            else if let Some(w) = with(|s| s.wins.iter().find(|w| w.key == p.key).map(|w| w.hwnd)) { super::wins::activate(w); }
            answer(&format!("Открываю {}.", p.name));
        }
        Say::Close(p) => {
            let ws: Vec<isize> = super::wins::list().iter().filter(|w| same(p, &w.key, &w.exe, &w.title)).map(|w| w.hwnd).collect();
            for w in &ws { super::wins::close(*w); }
            answer(&if ws.is_empty() { format!("Открытых окон {} нет.", p.name) } else { format!("Закрываю {}.", p.name) });
        }
        Say::Page(p, t) => { super::run_cmd(&Cmd::Settings(p.to_string())); answer(&format!("Открываю {t}.")); }
        Say::Folder(i) => {
            let d = user_dirs();
            let (Some(dir), Some(f)) = ([d.downloads, d.documents, d.pictures, d.music, d.videos, d.desktop].into_iter().nth(*i), FOLDERS.get(*i)) else { return };
            spawn_mimi(&["--files", &dir.to_string_lossy()]);
            answer(&format!("Открываю {}.", f.1));
        }
        Say::Files { .. } => answer(&format!("Не нашла {}.", s.title())),
        Say::Show(f) => {
            let dir = std::path::Path::new(f).parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
            spawn_mimi(&["--files", &dir, "--select", f]);
            answer("Вот он!");
        }
        Say::Lanos => {
            answer("Кручу стартер…");
            crate::sounds::play_wav(|| Some(crate::settings::lanos::motor()));
            std::thread::spawn(|| { com(); shell_cmd(&format!("say:{}", crate::settings::packs::lanos())); });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<Prog> {
        ["Discord", "Telegram Desktop", "Google Chrome", "Firefox", "Steam", "Spotify", "Microsoft Word", "Mimi Files", "Mimi Settings", "Mimi Store", "Блокнот", "Visual Studio Code", "Opera", "Яндекс Музыка"]
            .iter().map(|n| Prog { name: n.to_string(), key: n.to_lowercase() }).collect()
    }
    fn p(q: &str) -> Option<Say> { parse(q, &list()) }
    fn app(n: &str) -> Prog { Prog { name: n.into(), key: n.to_lowercase() } }

    #[track_caller]
    fn all(want: Say, qs: &[&str]) { for q in qs { assert_eq!(p(q).as_ref(), Some(&want), "{q}"); } }

    #[test]
    fn lanos() {
        all(Say::Lanos, &["ланос", "део ланос", "Daewoo Lanos 2011", "заведи ланос", "тема део ланос 2011 года"]);
        for q in ["ланос фото", "2011", "тема", "заведи"] { assert_ne!(p(q), Some(Say::Lanos), "{q}"); }
    }

    #[test]
    fn power() {
        use When::*;
        all(Say::Power(Power::Off, Now), &["выключи", "выключи компьютер", "Мими, выключи комп, пожалуйста", "компьютер выключи", "Выключить компьютер!", "выключи-ка пк", "выклчюи компьютер", "выключи компютер", "mimi выключи ноутбук сейчас"]);
        all(Say::Power(Power::Restart, Now), &["перезагрузи", "перезагрузи компьютер", "перезагрузи винду", "перзагрузи комп"]);
        all(Say::Power(Power::Sleep, Now), &["усыпи компьютер", "отправь компьютер в сон", "включи спящий режим"]);
        all(Say::Power(Power::Lock, Now), &["заблокируй", "заблокируй экран", "Мими заблокируй компьютер"]);
        all(Say::Power(Power::Off, In(3600)), &["выключи через час", "через час выключи компьютер", "выключи компьютер через 1 час", "выключи комп через 60 минут, пожалуйста", "мими, выключи компьютер через час"]);
        all(Say::Power(Power::Off, In(1800)), &["выключи через 30 минут", "выключи через полчаса", "выключи компьютер через тридцать минут", "выключи через 30"]);
        all(Say::Power(Power::Off, In(5400)), &["выключи через полтора часа", "через 1 час 30 минут выключи", "выключи через час и 30 минут", "выключи через 1,5 часа"]);
        all(Say::Power(Power::Restart, In(1500)), &["перезагрузи через двадцать пять минут"]);
        all(Say::Power(Power::Off, At(23, 30)), &["выключи в 23:30", "выключи компьютер в 23.30", "в 23:30 выключи компьютер", "выключи сегодня в 23:30"]);
        all(Say::Power(Power::Sleep, At(21, 0)), &["усыпи в 9 вечера", "усыпи компьютер в 21", "усыпи в 21 час", "усыпи в 21:00"]);
        all(Say::Power(Power::Off, At(0, 0)), &["выключи в полночь", "выключи в 12 ночи", "выключи в 0:00"]);
        all(Say::KeepOn, &["отмени выключение", "отмена выключения", "не выключай", "не выключай компьютер", "отмени перезагрузку", "мими, отмени выключение компьютера"]);
        // спорное не выключает ничего
        for q in ["вылючи", "выключи мими", "выключи экран", "выключи через", "выключи через пять", "выключи в 25:00", "выключи в 7 раз", "выключи через -5 минут", "выключи через 300 часов", "не", "выключи включи", "включи компьютер", "выключи сегодня", "отмени", "отмени таймер"] { assert_eq!(p(q), None, "{q}"); }
    }

    #[test]
    fn sound_words() {
        all(Say::Volume(Vol::Step(-10)), &["тише", "сделай тише", "сделай потише, пожалуйста", "убавь звук", "убавь громкость", "Мими, сделай звук тише", "музыку тише"]);
        all(Say::Volume(Vol::Step(20)), &["громче на 20", "сделай громче на 20 процентов", "прибавь звук на 20%"]);
        all(Say::Volume(Vol::Set(30)), &["громкость 30", "громкость 30%", "громкость 30 %", "поставь громкость на 30 процентов", "звук на 30", "сделай звук 30", "убавь звук до 30"]);
        all(Say::Volume(Vol::Set(100)), &["громкость на максимум", "звук на полную"]);
        all(Say::Volume(Vol::Mute(true)), &["выключи звук", "звук выключи", "без звука", "отключи звук", "убери звук"]);
        all(Say::Volume(Vol::Mute(false)), &["включи звук", "включи-ка звук"]);
        all(Say::AppVolume(app("Discord"), Vol::Step(-10)), &["сделай дискорд тише", "дискорд тише", "тише дискорд", "сделай тише в дискорде", "сделай дисорд тише", "discord тише"]);
        all(Say::AppVolume(app("Discord"), Vol::Set(20)), &["дискорд 20 %", "дискорд 20%", "громкость дискорда 20", "сделай громкость дискорда 20 процентов"]);
        all(Say::AppVolume(app("Google Chrome"), Vol::Mute(true)), &["выключи звук в хроме", "заглуши хром", "хром без звука"]);
        all(Say::AppVolume(app("Яндекс Музыка"), Vol::Step(10)), &["яндекс музыку громче"]);
        for q in ["громкость", "звук", "дискорд", "дискорд 20", "30", "30 %", "громкость 300", "громкость 20 30", "сделай", "тише громче", "выключи", "громкость экрана 30"].iter().filter(|q| **q != "выключи") { assert_eq!(p(q), None, "{q}"); }
    }

    #[test]
    fn switches() {
        all(Say::Play(Play::Pause), &["пауза", "поставь паузу", "поставь на паузу", "поставь музыку на паузу", "останови музыку", "выключи музыку"]);
        all(Say::Play(Play::Go), &["продолжи", "включи музыку", "играй"]);
        all(Say::Play(Play::Next), &["дальше", "следующая песня", "включи следующую песню", "следующий трек", "следущая песня"]);
        all(Say::Play(Play::Prev), &["предыдущая песня", "верни прошлую песню"]);
        all(Say::Quiet(true), &["не беспокоить", "не беспокой", "включи режим не беспокоить", "мими, не мешай"]);
        all(Say::Quiet(false), &["выключи не беспокоить"]);
        all(Say::Dark(true), &["темная тема", "тёмная тема", "включи тёмную тему", "сделай тему тёмной", "выключи светлую тему"]);
        all(Say::Dark(false), &["светлая тема", "поставь светлую тему"]);
        all(Say::Night(true), &["ночной свет", "включи ночной свет"]);
        all(Say::Night(false), &["выключи ночной свет"]);
        all(Say::Radio(0, false), &["вайфай выключи", "выключи wi-fi", "отключи вай-фай"]);
        all(Say::Radio(1, true), &["включи блютуз", "bluetooth включи"]);
        for q in ["тема", "вайфай", "блютуз", "следующая", "светлая темная тема", "свет", "ночной режим", "беспокоить"] { assert_eq!(p(q), None, "{q}"); }
    }

    #[test]
    fn opening() {
        all(Say::Open(app("Telegram Desktop")), &["открой телеграм", "запусти телеграм", "открой телеграмм", "открой telegram", "телеграм открой", "Мими, открой, пожалуйста, телегу"]);
        all(Say::Open(app("Steam")), &["открой стим", "запусти steam"]);
        all(Say::Open(app("Microsoft Word")), &["открой ворд", "открой word"]);
        all(Say::Open(app("Mimi Files")), &["открой mimi files", "открой проводник"]);
        all(Say::Open(app("Блокнот")), &["открой блокнот"]);
        all(Say::Open(app("Visual Studio Code")), &["открой вскод", "открой visual studio code", "открой visual studio"]);
        all(Say::Close(app("Google Chrome")), &["закрой хром", "закрой гугл хром", "хром закрой", "закрой chrome, пожалуйста"]);
        all(Say::Close(app("Opera")), &["закрой оперу"]);
        all(Say::Page("sound", "настройки звука"), &["открой настройки звука", "покажи настройки звука"]);
        all(Say::Page("mimi", "настройки Mimi"), &["открой настройки mimi"]);
        all(Say::Page("", "настройки"), &["открой настройки"]);
        all(Say::Folder(0), &["открой загрузки", "открой папку загрузки", "покажи загрузки", "открой мои загрузки"]);
        all(Say::Folder(5), &["открой рабочий стол"]);
        for q in ["открой", "закрой", "закрой все", "закрой вкладку", "открой дверь", "открой стол", "не закрывай хром", "не открой телеграм", "телеграм", "загрузки", "настройки звука", "открой настройки дискорда"] { assert_eq!(p(q), None, "{q}"); }
    }

    #[test]
    fn finding() {
        let f = |kind, from, to, got| Say::Files { kind, from, to, got };
        all(f(Kind::Any, 1, 1, false), &["найди вчерашний файл", "найди вчерашние файлы", "покажи файлы за вчера", "найди вчершаний файл"]);
        all(f(Kind::Photo, 7, 0, false), &["найди фото за неделю", "найди фотографии за последнюю неделю", "покажи картинки за эту неделю"]);
        all(f(Kind::Any, 0, 0, true), &["что я скачал сегодня", "что я сегодня скачала", "что скачано сегодня", "Мими, что я скачал сегодня?"]);
        all(f(Kind::Video, 3, 0, false), &["найди видео за 3 дня", "найди видео за последние 3 дня"]);
        all(f(Kind::Docs, 30, 0, true), &["найди скачанные документы за месяц"]);
        all(f(Kind::Zip, 2, 2, false), &["найди позавчерашние архивы"]);
        for q in ["найди", "найди файл", "вчера", "фото за неделю", "неделя", "сегодня", "найди отчёт за неделю", "найди фото за 5 недель", "найди фото и видео за неделю", "найди видео за 0 дней", "что я"] { assert_eq!(p(q), None, "{q}"); }
    }

    /// обычный поиск остаётся обычным
    #[test]
    fn plain_search() {
        for q in ["", " ", "выключатель", "Громкость.mp3", "тише воды", "тише воды ниже травы", "Выключатель света.pdf", "звуки природы", "пауза между словами", "дальше некуда", "громкость и частота", "хром", "chrome", "discord", "steam", "мими", "mimi", "mimi files", "пожалуйста",
            "напомни через 20 минут про чай", "таймер 10 минут", "напомни в 18:30 выключить духовку", "помидор", "2+2", "20%", "50 % от 300", "отчёт 2026", "ночной дозор", "темная башня", "светлая сторона", "закрытый показ", "открытка", "следующая станция", "музыка", "видео", "фото",
            "выключение", "перезагрузка", "спящий режим", "включи", "закройщик", "громче всех", "найди себя", "что делать", "сон в летнюю ночь", "без тебя", "экран", "заблокированные", "скачать музыку", "скачать дискорд", "компьютер", "выключи свет на кухне", "word 2019", "громкий звук"] { assert_eq!(p(q), None, "{q}"); }
    }

    #[test]
    fn names() {
        for (a, b) in [("Discord", "дискорд"), ("Steam", "стим"), ("Zoom", "зум"), ("Opera", "опера"), ("Roblox", "роблокс"), ("OBS", "обс"), ("Word", "ворд")] { assert_eq!(sound(a), sound(b)); }
        assert!(near("громкость", "громость") && near("выключи", "выклчюи") && near("a", "") && !near("открой", "закрой") && !near("аб", "вг"));
        let d = Prog { name: "Discord".into(), key: r"c:\d\update.exe".into() };
        assert!(same(&d, r"c:\d\app-1\discord.exe", r"C:\d\app-1\Discord.exe", "") && same(&d, r"c:\d\update.exe", "", ""));
        // вкладка браузера с похожим заголовком — не программа
        assert!(!same(&d, r"c:\f\firefox.exe", r"C:\f\firefox.exe", "Discord — Mozilla Firefox"));
    }

    #[test]
    fn told_plainly() {
        assert_eq!(p("выключи через час").unwrap().title(), "выключит компьютер через 1 час");
        assert_eq!(p("выключи в 9 утра").unwrap().title(), "выключит компьютер в 9:00");
        assert_eq!(p("сделай дискорд тише").unwrap().title(), "Discord: сделает тише на 10%");
        assert_eq!(p("что я скачал сегодня").unwrap().title(), "скачанные файлы за сегодня");
    }
}
