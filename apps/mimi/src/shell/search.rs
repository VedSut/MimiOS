//! Поиск Mimi: приложения, файлы и папки (свой индекс), настройки и команды, калькулятор, интернет.

use super::apps::{App, IconSrc};
use crate::util::*;
use crate::widgets::Ic;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd { Shutdown, Restart, Sleep, Logoff, Lock, EmptyBin, Run(String, String), Settings(String), Url(String), Timer(i64, String), Pomodoro, Store, Tour, Pick, Care(&'static str) }

#[derive(Clone, Debug)]
pub enum Act { App(usize), Open(PathBuf), Cmd(Cmd), Copy(String), Web(String) }

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum Section { Timer, Apps, Settings, Calc, Files, Web }

impl Section {
    pub fn title(self) -> &'static str {
        match self { Section::Timer => "Таймер", Section::Apps => "Приложения", Section::Settings => "Настройки и команды", Section::Calc => "Калькулятор", Section::Files => "Файлы и папки", Section::Web => "Интернет" }
    }
}

#[derive(Clone, Debug)]
pub struct Hit { pub title: String, pub sub: String, pub icon: IconSrc, pub act: Act, pub section: Section, pub score: i32 }

struct Entry { lc: String, path: PathBuf, dir: bool }

pub struct Engine { files: Arc<Mutex<Vec<Entry>>>, cmds: Vec<(String, String, Ic, Cmd)> }

fn index_dir(dir: &std::path::Path, depth: u32, out: &mut Vec<Entry>, cap: usize) {
    if out.len() >= cap { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if out.len() >= cap { return; }
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.starts_with('$') || name.eq_ignore_ascii_case("desktop.ini") || name.eq_ignore_ascii_case("thumbs.db") { continue; }
        let Ok(md) = e.metadata() else { continue };
        use std::os::windows::fs::MetadataExt;
        let attr = md.file_attributes();
        if attr & 0x2 != 0 || attr & 0x4 != 0 { continue; } // скрытые и системные
        let dir = md.is_dir();
        if dir && matches!(name.to_lowercase().as_str(), "node_modules" | "target" | "__pycache__" | "appdata" | ".git" | "cache" | "temp" | "tmp") { continue; }
        let p = e.path();
        out.push(Entry { lc: name.to_lowercase(), path: p.clone(), dir });
        if dir && depth > 0 && attr & 0x400 == 0 { index_dir(&p, depth - 1, out, cap); }
    }
}

fn build_index() -> Vec<Entry> {
    let mut out = Vec::new();
    let h = home();
    index_dir(&h, 7, &mut out, 250_000);
    // другие локальные диски — неглубоко
    unsafe {
        let mask = windows_sys::Win32::Storage::FileSystem::GetLogicalDrives();
        for i in 0..26 {
            if mask & (1 << i) == 0 { continue; }
            let root = format!("{}:\\", (b'A' + i as u8) as char);
            if root.starts_with('C') { continue; }
            let t = windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(wide(&root).as_ptr());
            if t != 3 { continue; } // только несъёмные
            index_dir(std::path::Path::new(&root), 4, &mut out, 400_000);
        }
    }
    out
}

fn cmd_list() -> Vec<(String, String, Ic, Cmd)> {
    let s = |p: &str| Cmd::Settings(p.into());
    let r = |e: &str, a: &str| Cmd::Run(e.into(), a.into());
    vec![
        ("Оформление: светлая и тёмная тема".into(), "тема цвет обои светлая тёмная внешний вид персонализация theme dark light wallpaper".into(), Ic::Palette, s("look")),
        ("Обои рабочего стола".into(), "обои фон wallpaper картинка".into(), Ic::Image, s("look")),
        ("Экран и разрешение".into(), "экран дисплей разрешение монитор частота display resolution".into(), Ic::Display, s("display")),
        ("Звук и громкость".into(), "звук громкость динамики наушники sound volume".into(), Ic::Speaker(2), s("sound")),
        ("Сеть и Wi-Fi".into(), "сеть интернет wifi вайфай wi-fi ethernet network".into(), Ic::Wifi(4), s("network")),
        ("Bluetooth и устройства".into(), "bluetooth блютуз устройства мышь наушники".into(), Ic::Bluetooth, s("devices")),
        ("Приложения и удаление программ".into(), "удалить программы приложения uninstall apps".into(), Ic::Apps, s("apps")),
        ("Автозагрузка".into(), "автозагрузка автозапуск startup".into(), Ic::Rocket, s("startup")),
        ("Функции Windows".into(), "функции службы печать принтер обновления защитник поиск уведомления features".into(), Ic::Puzzle, s("features")),
        ("Mimi: питомец, звуки, док".into(), "mimi мими питомец звуки док пуск".into(), Ic::Paw, s("mimi")),
        ("О системе и драйверы".into(), "система о компьютере драйверы имя пк процессор память about drivers".into(), Ic::Info, s("system")),
        ("Устройства и драйверы".into(), "драйверы драйвер устройства видеокарта звуковая сетевая не работает drivers devices".into(), Ic::Cpu, s("drivers")),
        ("Mimi Store: программы".into(), "магазин store установить программы скачать браузер игры steam discord".into(), Ic::Apps, Cmd::Store),
        ("Почему тормозит?".into(), "тормозит лагает медленно греется перегрев fps проверка slow".into(), Ic::Cpu, Cmd::Care("slow")),
        ("Куда делось место?".into(), "место диск память занято очистить размер папок disk space".into(), Ic::Disk, Cmd::Care("disk")),
        ("Телефон рядом".into(), "телефон фото передать файлы qr wifi phone android iphone".into(), Ic::Wifi(4), Cmd::Care("phone")),
        ("Итоги недели".into(), "итоги неделя статистика сколько играл время week".into(), Ic::Calendar, Cmd::Care("week")),
        ("Наряды Mimi".into(), "наряд уровень бантик корона одеть mimi".into(), Ic::Paw, Cmd::Care("mimi")),
        ("Экскурсия по MimiOS".into(), "экскурсия тур помощь обучение как пользоваться tour help".into(), Ic::Paw, Cmd::Tour),
        ("Таймер и помидор".into(), "таймер напомни напоминание помидор будильник timer pomodoro".into(), Ic::Clock, Cmd::Timer(0, String::new())),
        ("Пипетка: узнать цвет на экране".into(), "пипетка цвет код цвета пиксель color picker".into(), Ic::Palette, Cmd::Pick),
        ("Время и язык".into(), "время дата язык раскладка клавиатура region".into(), Ic::Clock, s("time")),
        ("Диспетчер устройств".into(), "диспетчер устройств devmgmt драйверы".into(), Ic::Cpu, r("devmgmt.msc", "")),
        ("Управление дисками".into(), "диски разделы diskmgmt".into(), Ic::Disk, r("diskmgmt.msc", "")),
        ("Службы".into(), "службы services".into(), Ic::Gear, r("services.msc", "")),
        ("Сетевые подключения".into(), "сетевые подключения адаптеры ncpa".into(), Ic::Ethernet, r("ncpa.cpl", "")),
        ("Звук (классическая панель)".into(), "звук mmsys устройства воспроизведения".into(), Ic::Speaker(1), r("mmsys.cpl", "")),
        ("Электропитание".into(), "электропитание питание батарея power".into(), Ic::Battery(80, false), r("powercfg.cpl", "")),
        ("Мышь".into(), "мышь курсор mouse".into(), Ic::Sliders, r("main.cpl", "")),
        ("Учётные записи пользователей".into(), "пользователи учётные записи пароль netplwiz".into(), Ic::User, r("netplwiz", "")),
        ("Свойства системы".into(), "свойства системы переменные среды sysdm".into(), Ic::Info, r("sysdm.cpl", "")),
        ("Параметры Windows (классические)".into(), "параметры windows settings ms-settings".into(), Ic::Gear, Cmd::Url("ms-settings:".into())),
        ("Выключить компьютер".into(), "выключить завершение работы shutdown".into(), Ic::Power, Cmd::Shutdown),
        ("Перезагрузить".into(), "перезагрузка перезагрузить restart reboot".into(), Ic::Restart, Cmd::Restart),
        ("Спящий режим".into(), "сон спящий режим sleep".into(), Ic::Sleep, Cmd::Sleep),
        ("Выйти из системы".into(), "выйти выход logoff sign out".into(), Ic::Logout, Cmd::Logoff),
        ("Заблокировать".into(), "заблокировать блокировка lock".into(), Ic::Lock, Cmd::Lock),
        ("Очистить корзину".into(), "корзина очистить recycle".into(), Ic::Trash, Cmd::EmptyBin),
    ]
}

impl Engine {
    pub fn new() -> Self {
        let files = Arc::new(Mutex::new(Vec::new()));
        let f2 = files.clone();
        std::thread::spawn(move || loop {
            let idx = build_index();
            // прежний список освобождаем уже без замка: поиск в это время не остался бы без файлов
            drop(f2.lock().map(|mut f| std::mem::replace(&mut *f, idx)));
            // первый список нужен скоро, а обновления раз в 10 минут не должны отбирать диск у игры
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN); }
            std::thread::sleep(std::time::Duration::from_secs(600));
        });
        Engine { files, cmds: cmd_list() }
    }

    pub fn query(&self, q: &str, apps: &[App]) -> Vec<Hit> {
        let q = q.trim();
        if q.is_empty() { return Vec::new(); }
        let mut hits = self.run(q, apps);
        let strong = hits.iter().any(|h| h.score >= 60 && h.section != Section::Web);
        if !strong {
            // набрано не в той раскладке
            let alt = swap_layout(q);
            if alt != q {
                let mut more = self.run(&alt, apps);
                more.retain(|h| h.section != Section::Web && h.section != Section::Calc);
                for h in &mut more { h.score -= 5; }
                hits.extend(more);
            }
        }
        hits.sort_by(|a, b| a.section.cmp(&b.section).then(b.score.cmp(&a.score)));
        // ограничения по разделам
        let mut out = Vec::new();
        let mut cnt = std::collections::HashMap::new();
        for h in hits {
            let n = cnt.entry(h.section).or_insert(0);
            let lim = match h.section { Section::Apps => 6, Section::Files => 7, Section::Settings => 5, _ => 2 };
            if *n < lim && !out.iter().any(|o: &Hit| o.title == h.title && o.section == h.section) { *n += 1; out.push(h); }
        }
        out
    }

    fn run(&self, q: &str, apps: &[App]) -> Vec<Hit> {
        let ql = q.to_lowercase();
        let mut hits = Vec::new();
        match super::remind::parse(q) {
            Some(super::remind::Parsed::In(secs, text)) => {
                let title = if text.is_empty() { format!("Таймер на {}", super::remind::fmt_dur(secs)) } else { format!("Напомнить: {text}") };
                let sub = if text.is_empty() { "Enter — запустить, Mimi позовёт".to_string() } else { format!("Через {}", super::remind::fmt_dur(secs)) };
                hits.push(Hit { title, sub, icon: IconSrc::Glyph(Ic::Clock), act: Act::Cmd(Cmd::Timer(secs, text)), section: Section::Timer, score: 120 });
            }
            Some(super::remind::Parsed::Pomodoro) => {
                hits.push(Hit { title: "Помидор: 25 минут работы".into(), sub: "Потом 5 минут отдыха, каждый четвёртый — 15".into(), icon: IconSrc::Glyph(Ic::Clock), act: Act::Cmd(Cmd::Pomodoro), section: Section::Timer, score: 120 });
            }
            None => {}
        }
        if let Some(v) = calc(q) {
            let s = fmt_num(v);
            hits.push(Hit { title: format!("= {s}"), sub: "Enter — скопировать результат".into(), icon: IconSrc::Glyph(Ic::Calc), act: Act::Copy(s), section: Section::Calc, score: 100 });
        }
        for (i, a) in apps.iter().enumerate() {
            let sc = score(&a.name.to_lowercase(), &ql).max(score(&a.kw, &ql) - 25);
            if sc > 0 {
                hits.push(Hit { title: a.name.clone(), sub: if a.system { "Служебное".into() } else { "Приложение".into() }, icon: a.icon.clone(), act: Act::App(i), section: Section::Apps, score: sc + if a.system { 0 } else { 5 } });
            }
        }
        for (t, kw, ic, c) in &self.cmds {
            let sc = score(&t.to_lowercase(), &ql).max(score(kw, &ql) - 10);
            if sc > 0 {
                hits.push(Hit { title: t.clone(), sub: match c { Cmd::Settings(_) => "Mimi Settings".into(), Cmd::Store | Cmd::Care(_) => "Приложение Mimi".into(), Cmd::Timer(..) => "Напиши «таймер 10» или «напомни через час …»".into(), Cmd::Run(..) | Cmd::Url(_) => "Инструмент Windows".into(), _ => "Команда".into() }, icon: IconSrc::Glyph(*ic), act: Act::Cmd(c.clone()), section: Section::Settings, score: sc });
            }
        }
        if ql.chars().count() >= 2 {
            if let Ok(f) = self.files.try_lock() {
                let mut fh: Vec<(i32, &Entry)> = Vec::new();
                for e in f.iter() {
                    let sc = score(&e.lc, &ql);
                    if sc > 0 { fh.push((sc + if e.dir { 3 } else { 0 }, e)); }
                }
                fh.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.lc.len().cmp(&b.1.lc.len())));
                for (sc, e) in fh.into_iter().take(12) {
                    let name = e.path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    let parent = e.path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                    let ext = e.path.extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                    let icon = if e.dir { IconSrc::Builtin("folder") } else { IconSrc::Shell(e.path.to_string_lossy().to_string()) };
                    let _ = ext;
                    hits.push(Hit { title: name, sub: parent, icon, act: Act::Open(e.path.clone()), section: Section::Files, score: sc });
                }
            }
        }
        hits.push(Hit { title: format!("Найти «{q}» в интернете"), sub: engine_name(), icon: IconSrc::Glyph(Ic::Globe), act: Act::Web(q.to_string()), section: Section::Web, score: 1 });
        hits
    }
}

/// оценка совпадения строки с запросом (0 — нет)
pub fn score(s: &str, q: &str) -> i32 {
    if s == q { return 100; }
    if s.starts_with(q) { return 85; }
    // начало слова
    let mut prev_sep = true;
    for (i, c) in s.char_indices() {
        if prev_sep && s[i..].starts_with(q) { return 70; }
        prev_sep = c == ' ' || c == '-' || c == '_' || c == '.' || c == '(' || c == '/' || c == '\\';
    }
    if q.chars().count() >= 2 && s.contains(q) { return 45; }
    // первые буквы слов: «mf» -> «mimi files»
    if q.chars().count() >= 2 {
        let initials: String = s.split(|c: char| c == ' ' || c == '-' || c == '_').filter_map(|w| w.chars().next()).collect();
        if initials.starts_with(q) { return 40; }
    }
    0
}

pub fn swap_layout(q: &str) -> String {
    const EN: &str = "`qwertyuiop[]asdfghjkl;'zxcvbnm,./";
    const RU: &str = "ёйцукенгшщзхъфывапролджэячсмитьбю.";
    let en: Vec<char> = EN.chars().collect();
    let ru: Vec<char> = RU.chars().collect();
    let is_ru = q.chars().any(|c| ru.contains(&c.to_lowercase().next().unwrap_or(c)) && c != '.');
    q.chars().map(|c| {
        let lc = c.to_lowercase().next().unwrap_or(c);
        let up = c != lc;
        let m = if is_ru { ru.iter().position(|&x| x == lc).map(|i| en[i]) } else { en.iter().position(|&x| x == lc).map(|i| ru[i]) };
        match m { Some(x) => if up { x.to_uppercase().next().unwrap_or(x) } else { x }, None => c }
    }).collect()
}

pub fn engine_name() -> String {
    match setting("SearchEngine").as_deref() { Some("yandex") => "Яндекс".into(), Some("ddg") => "DuckDuckGo".into(), _ => "Google".into() }
}

pub fn web_url(q: &str) -> String {
    let enc: String = q.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        b' ' => "+".into(),
        _ => format!("%{b:02X}"),
    }).collect();
    match setting("SearchEngine").as_deref() {
        Some("yandex") => format!("https://yandex.ru/search/?text={enc}"),
        Some("ddg") => format!("https://duckduckgo.com/?q={enc}"),
        _ => format!("https://www.google.com/search?q={enc}"),
    }
}

// ------------------------------------------------------------------ калькулятор

pub fn calc(q: &str) -> Option<f64> {
    let s: String = q.replace(',', ".").replace('×', "*").replace('÷', "/").replace(' ', "");
    if s.is_empty() || !s.chars().any(|c| "+-*/^%(".contains(c)) || !s.chars().any(|c| c.is_ascii_digit()) { return None; }
    if !s.chars().all(|c| c.is_ascii_digit() || "+-*/^%().".contains(c) || c.is_ascii_alphabetic()) { return None; }
    let mut p = Parser { s: s.as_bytes(), i: 0 };
    let v = p.expr()?;
    if p.i != p.s.len() || !v.is_finite() { return None; }
    Some(v)
}

struct Parser<'a> { s: &'a [u8], i: usize }
impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> { self.s.get(self.i).copied() }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(c) = self.peek() {
            if c == b'+' { self.i += 1; v += self.term()?; } else if c == b'-' { self.i += 1; v -= self.term()?; } else { break; }
        }
        Some(v)
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        while let Some(c) = self.peek() {
            match c {
                b'*' => { self.i += 1; v *= self.power()?; }
                b'/' => { self.i += 1; v /= self.power()?; }
                b'%' => { self.i += 1; if self.peek().map(|c| c.is_ascii_digit() || c == b'(').unwrap_or(false) { v %= self.power()?; } else { v /= 100.0; } }
                _ => break,
            }
        }
        Some(v)
    }
    fn power(&mut self) -> Option<f64> {
        let b = self.unary()?;
        if self.peek() == Some(b'^') { self.i += 1; let e = self.power()?; return Some(b.powf(e)); }
        Some(b)
    }
    fn unary(&mut self) -> Option<f64> {
        if self.peek() == Some(b'-') { self.i += 1; return Some(-self.unary()?); }
        if self.peek() == Some(b'+') { self.i += 1; return self.unary(); }
        self.primary()
    }
    fn primary(&mut self) -> Option<f64> {
        let c = self.peek()?;
        if c == b'(' {
            self.i += 1;
            let v = self.expr()?;
            if self.peek() != Some(b')') { return None; }
            self.i += 1;
            return Some(v);
        }
        if c.is_ascii_alphabetic() {
            let st = self.i;
            while self.peek().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) { self.i += 1; }
            let name = std::str::from_utf8(&self.s[st..self.i]).ok()?.to_lowercase();
            if name == "pi" { return Some(std::f64::consts::PI); }
            let v = self.primary()?;
            return match name.as_str() { "sqrt" => Some(v.sqrt()), "sin" => Some(v.to_radians().sin()), "cos" => Some(v.to_radians().cos()), "tan" => Some(v.to_radians().tan()), "abs" => Some(v.abs()), "ln" => Some(v.ln()), "log" => Some(v.log10()), _ => None };
        }
        let st = self.i;
        while self.peek().map(|c| c.is_ascii_digit() || c == b'.').unwrap_or(false) { self.i += 1; }
        std::str::from_utf8(&self.s[st..self.i]).ok()?.parse().ok()
    }
}

pub fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { return format!("{}", v as i64); }
    let s = format!("{:.10}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.replace('.', ",")
}
