//! Дневник: сколько времени за компьютером и в играх, помидоры, откаты. Лежит только на этом компьютере
//! (%LOCALAPPDATA%\MimiOS\diary.txt), пишет его оболочка раз в минуту. По нему Mimi растёт и собирает итоги недели.

use crate::util::*;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// день, что, имя → сколько. День 0 — за всё время
type Book = BTreeMap<(u32, String, String), u32>;

/// подробности старше этого не нужны: опыт хранится отдельно
const KEEP: u32 = 70;

fn file() -> PathBuf { PathBuf::from(env("LOCALAPPDATA")).join(r"MimiOS\diary.txt") }

/// номер дня от 1970 года по местному времени
pub fn today() -> u32 { let t = local_time(); day_of(t.wYear as i64, t.wMonth as i64, t.wDay as i64) }

fn day_of(y: i64, m: i64, d: i64) -> u32 {
    let y = if m <= 2 { y - 1 } else { y };
    let (e, m) = (y.div_euclid(400), (m + 9) % 12);
    let yo = y - e * 400;
    let doe = yo * 365 + yo / 4 - yo / 100 + (153 * m + 2) / 5 + d - 1;
    (e * 146097 + doe - 719468).max(0) as u32
}

/// (день, месяц) номера дня
pub fn date(day: u32) -> (u32, u32) {
    let z = day as i64 + 719468;
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    ((doy - (153 * mp + 2) / 5 + 1) as u32, (if mp < 10 { mp + 3 } else { mp - 9 }) as u32)
}

/// понедельник той же недели (1 января 1970 — четверг)
pub fn monday(day: u32) -> u32 { day - (day + 3) % 7 }

fn parse(s: &str) -> Book {
    s.lines().filter_map(|l| { let mut i = l.splitn(4, '|'); let (d, k, v) = (i.next()?.parse().ok()?, i.next()?.to_string(), i.next()?.parse().ok()?); Some(((d, k, i.next()?.to_string()), v)) }).collect()
}
fn print(b: &Book) -> String { b.iter().map(|((d, k, n), v)| format!("{d}|{k}|{v}|{n}\n")).collect() }

/// None — файл есть, но сейчас не читается: писать поверх нельзя, иначе сотрётся всё накопленное
fn try_load() -> Option<Book> {
    match std::fs::read_to_string(file()) { Ok(s) => Some(parse(&s)), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Book::new()), Err(_) => None }
}
fn load() -> Book { try_load().unwrap_or_default() }

fn save(b: &Book) {
    let f = file();
    if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
    // через временный файл: выключение посреди записи не стирает прогресс
    let t = f.with_extension("new");
    if std::fs::write(&t, print(b)).is_ok() { let _ = std::fs::rename(t, f); }
}

/// сколько опыта даёт запись (десятые доли очка)
fn worth(kind: &str) -> u32 { match kind { "act" => 1, "pom" => 30, _ => 0 } }

fn put(b: &mut Book, day: u32, kind: &str, name: &str, n: u32) {
    let first = kind == "act" && !b.contains_key(&(day, "act".into(), String::new()));
    *b.entry((day, kind.into(), name.replace(['\n', '\r'], " "))).or_insert(0) += n;
    let xp = worth(kind) * n + if first { 50 } else { 0 };
    if xp > 0 { *b.entry((0, "xp".into(), String::new())).or_insert(0) += xp; }
    b.retain(|k, _| k.0 == 0 || k.0 + KEEP > day);
}

fn xp_of(b: &Book) -> u32 { b.get(&(0, "xp".into(), String::new())).copied().unwrap_or(0) }

/// записать; Some(уровень) — Mimi только что выросла
pub fn add(kind: &str, name: &str, n: u32) -> Option<u32> {
    let mut b = try_load()?;
    let was = level(xp_of(&b)).0;
    put(&mut b, today(), kind, name, n);
    let now = level(xp_of(&b)).0;
    save(&b);
    (now > was).then_some(now)
}

pub fn xp() -> u32 { xp_of(&load()) }

/// (уровень, набрано на нём, нужно до следующего)
pub fn level(xp: u32) -> (u32, u32, u32) {
    let need = |l: u32| 150 * l * (l - 1);
    let mut l = 1;
    while xp >= need(l + 1) { l += 1; }
    (l, xp - need(l), need(l + 1) - need(l))
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Week { pub start: u32, pub days: [u32; 7], pub games: Vec<(String, u32)>, pub pom: u32, pub clips: u32, pub before: u32 }

impl Week {
    pub fn total(&self) -> u32 { self.days.iter().sum() }
    pub fn play(&self) -> u32 { self.games.iter().map(|g| g.1).sum() }
}

fn week_of(b: &Book, start: u32) -> Week {
    let mut w = Week { start, ..Default::default() };
    let mut g: BTreeMap<&str, u32> = BTreeMap::new();
    for ((d, k, n), v) in b {
        if *d + 7 >= start && *d < start && k == "act" { w.before += v; }
        if *d < start || *d >= start + 7 { continue; }
        match k.as_str() { "act" => w.days[(d - start) as usize] += v, "game" => *g.entry(n).or_insert(0) += v, "pom" => w.pom += v, "clip" => w.clips += v, _ => {} }
    }
    w.games = g.into_iter().map(|(a, b)| (a.to_string(), b)).collect();
    w.games.sort_by(|a, b| b.1.cmp(&a.1));
    w
}
pub fn week(start: u32) -> Week { week_of(&load(), start) }

/// во что здесь играли: от любимого к редкому
pub fn games() -> Vec<String> {
    let mut g: BTreeMap<String, u32> = BTreeMap::new();
    for ((_, k, n), v) in load() { if k == "game" { *g.entry(n).or_insert(0) += v; } }
    let mut v: Vec<(String, u32)> = g.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v.into_iter().map(|a| a.0).collect()
}

pub fn fmt_min(m: u32) -> String {
    if m < 60 { format!("{m} мин") } else if m % 60 == 0 { format!("{} ч", m / 60) } else { format!("{} ч {} мин", m / 60, m % 60) }
}

// ------------------------------------------------------------------ наблюдение (поток оболочки)

/// На весь экран бывают не только игры. Браузеры, чаты, терминалы и лаунчеры перечислены в `focus::rules`
const NOT_GAMES: [&str; 77] = [
    // видео и музыка
    "vlc.exe", "mpc-hc.exe", "mpc-hc64.exe", "mpc-be.exe", "mpc-be64.exe", "mpv.exe", "mpvnet.exe", "potplayer.exe", "potplayer64.exe", "potplayermini.exe", "potplayermini64.exe", "kmplayer.exe", "kmplayer64.exe", "smplayer.exe", "gom.exe",
    "wmplayer.exe", "kodi.exe", "plex.exe", "stremio.exe", "aimp.exe", "itunes.exe", "foobar2000.exe",
    // звонки, запись, чужие экраны
    "zoom.exe", "webex.exe", "obs32.exe", "obs64.exe", "streamlabs desktop.exe", "anydesk.exe", "teamviewer.exe", "rustdesk.exe", "virtualbox.exe", "virtualboxvm.exe", "vmware.exe", "vmplayer.exe",
    // документы и картинки
    "powerpnt.exe", "winword.exe", "excel.exe", "onenote.exe", "soffice.bin", "wps.exe", "wpp.exe", "acrobat.exe", "acrord32.exe", "foxitpdfreader.exe", "sumatrapdf.exe", "obsidian.exe", "notion.exe", "photos.exe", "imageglass.exe", "i_view64.exe",
    // рисование, монтаж, разработка
    "photoshop.exe", "illustrator.exe", "afterfx.exe", "adobe premiere pro.exe", "lightroom.exe", "resolve.exe", "blender.exe", "krita.exe", "figma.exe", "clipstudiopaint.exe",
    "code.exe", "cursor.exe", "devenv.exe", "idea64.exe", "pycharm64.exe", "webstorm64.exe", "clion64.exe", "rider64.exe", "studio64.exe", "sublime_text.exe", "notepad++.exe", "unity.exe", "unrealeditor.exe", "ue4editor.exe", "unrealeditorfortnite-win64-shipping.exe",
    "explorer.exe", "mimi.exe",
];

/// В папках игр Steam и Epic лежат и обычные программы (начало имени папки)
const NOT_GAME_DIRS: [&str; 27] = ["wallpaper_engine", "blender", "aseprite", "krita", "obs studio", "sharex", "soundpad", "steamvr", "steamworks", "lossless scaling", "borderless gaming", "godot", "gamemaker", "rpg maker", "sourcefilmmaker", "source filmmaker",
    "substance", "vtube studio", "3dmark", "fences", "displayfusion", "ue_", "directxredist", "epic online services", "twinmotion", "realitycapture", "launcher"];

/// имя игры по пути программы; None — это не игра
pub fn game_name(exe: &str, full: bool) -> Option<String> {
    use crate::shell::focus::rules::{browser, launcher, terminal, trays};
    let low = exe.to_lowercase();
    let name = low.rsplit('\\').next()?;
    // в папке Windows игр нет, зато там рамка приложений Microsoft Store: она живёт и после их закрытия
    if name.is_empty() || NOT_GAMES.contains(&name) || low.starts_with(&format!("{}\\", windir().to_string_lossy().to_lowercase())) { return None; }
    // игры Steam и Epic называются по своей папке, даже если окно не на весь экран
    for root in [r"\steamapps\common\", r"\epic games\"] {
        if let Some(i) = low.find(root) { let r = exe.get(i + root.len()..)?; let n = r.split('\\').next()?; if r.contains('\\') { let l = n.to_lowercase(); return (!NOT_GAME_DIRS.iter().any(|d| l.starts_with(d))).then(|| n.to_string()); } }
    }
    if name == "robloxplayerbeta.exe" { return Some("Roblox".into()); }
    if !full || browser(exe) || trays(exe) || terminal(exe) || launcher(exe) { return None; }
    let d = crate::monitor::file_description(exe).filter(|d| d.chars().count() < 40);
    Some(d.unwrap_or_else(|| exe.rsplit('\\').next().unwrap_or("").trim_end_matches(".exe").to_string()))
}

/// раз в минуту из дока
pub fn tick(full: bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let (exe, idle) = unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        let mut l = LASTINPUTINFO { cbSize: 8, dwTime: 0 };
        GetLastInputInfo(&mut l);
        (super::procs::exe_path(pid).unwrap_or_default(), windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(l.dwTime) / 1000)
    };
    let game = game_name(&exe, full);
    // геймпад Windows вводом не считает, поэтому в игре терпим дольше
    if idle > if game.is_some() { 1200 } else { 180 } { return; }
    if let Some(g) = game { if !full { crate::pet::alongside(); } grown(add("game", &g, 1)); }
    grown(add("act", "", 1));
    let st = local_time();
    let m = monday(today());
    if st.wDayOfWeek == 0 && st.wHour >= 18 && setting("WeekSaid") != Some(m.to_string()) && !crate::shell::notify::quiet() {
        set_setting("WeekSaid", &m.to_string());
        let w = week(m);
        if w.total() >= 60 { crate::shell::notify::push("Итоги недели готовы", &format!("За компьютером {}. Нажми, чтобы посмотреть.", fmt_min(w.total())), "care:week", None); }
    }
}

/// отметить событие из оболочки: помидор, откат
pub fn mark(kind: &str) { grown(add(kind, "", 1)); }

/// что открылось на этом уровне; сезонных нарядов бывает сразу несколько
fn gift(l: u32) -> String {
    let v: Vec<&str> = crate::wear::ALL.iter().filter(|w| w.level == l).map(|w| w.name).collect();
    match v.len() {
        0 => "Спасибо, что ты рядом!".into(),
        1 => format!("Открылся наряд: {}. Нажми, чтобы примерить.", v[0]),
        _ => format!("Открылись наряды: {}. Нажми, чтобы примерить.", v.join(", ")),
    }
}

fn grown(l: Option<u32>) {
    let Some(l) = l else { return };
    crate::shell::notify::push(&format!("Mimi теперь {l} уровня"), &gift(l), "care:mimi", None);
    crate::pet::play(crate::scene::Scene::Cheer, 5.0, "Смотри, я подросла!");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_new_wear_is_named() {
        for w in crate::wear::ALL { assert!(gift(w.level).contains(w.name), "{}", w.name); }
        assert!(gift(1).starts_with("Спасибо"));
    }
    #[test]
    fn calendar() {
        assert_eq!(day_of(1970, 1, 1), 0);
        assert_eq!(day_of(2026, 12, 23), 20810);
        assert_eq!(date(20810), (23, 12));
        assert_eq!(date(day_of(2028, 2, 29)), (29, 2));
        // 23.12.2026 — среда, понедельник был 21-го
        assert_eq!(date(monday(20810)), (21, 12));
        assert_eq!(monday(monday(20810)), monday(20810));
    }
    #[test]
    fn grows_and_sums() {
        let mut b = Book::new();
        let m = monday(20810);
        for d in [m - 1, m, m, m + 2] { put(&mut b, d, "act", "", 30); }
        put(&mut b, m, "game", "A|b", 20);
        put(&mut b, m + 2, "game", "C", 50);
        put(&mut b, m, "pom", "", 2);
        assert_eq!(parse(&print(&b)), b);
        let w = week_of(&b, m);
        assert_eq!((w.total(), w.days[0], w.before, w.pom, w.play()), (90, 60, 30, 2, 70));
        assert_eq!(w.games[0], ("C".to_string(), 50));
        // 120 минут + 2 помидора + 3 первых входа за день
        assert_eq!(xp_of(&b), 120 + 60 + 150);
        assert_eq!(level(0), (1, 0, 300));
        assert_eq!(level(300).0, 2);
        assert_eq!(level(899).0, 2);
        // старые дни уходят, опыт остаётся
        put(&mut b, m + 200, "act", "", 1);
        assert_eq!(b.keys().filter(|k| k.0 != 0).count(), 1);
        assert!(xp_of(&b) > 330);
    }
    #[test]
    fn names_games() {
        assert_eq!(game_name(r"D:\SteamLibrary\steamapps\common\Portal 2\portal2.exe", false).as_deref(), Some("Portal 2"));
        assert_eq!(game_name(r"C:\Program Files\Mozilla Firefox\firefox.exe", true), None);
        assert_eq!(game_name(r"C:\x\game.exe", false), None);
        assert_eq!(game_name(r"C:\x\game.exe", true).as_deref(), Some("game"));
    }
    #[test]
    fn full_screen_is_not_always_a_game() {
        let w = windir().to_string_lossy().to_string();
        for e in [format!(r"{w}\System32\ApplicationFrameHost.exe"), format!(r"{w}\System32\mstsc.exe"), r"C:\Program Files\Zen Browser\zen.exe".into(), r"C:\Apps\Zoom\bin\Zoom.exe".into(), r"C:\Program Files\Adobe\Photoshop.exe".into(),
            r"C:\Program Files\Oracle\VirtualBox\VirtualBoxVM.exe".into(), r"C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe".into(), r"D:\Epic Games\UE_5.4\Engine\Binaries\Win64\UnrealEditor.exe".into(),
            r"D:\Steam\steamapps\common\Blender\blender.exe".into(), r"D:\Steam\steamapps\common\wallpaper_engine\bin\ui32.exe".into()] { assert_eq!((game_name(&e, true), game_name(&e, false)), (None, None), "{e}"); }
        // лаунчер в папке самой игры — это уже игра
        assert_eq!(game_name(r"D:\Steam\steamapps\common\Portal 2\launcher.exe", false).as_deref(), Some("Portal 2"));
        assert_eq!(game_name(r"D:\Epic Games\Hades\x64\Hades.exe", false).as_deref(), Some("Hades"));
        assert_eq!(game_name(r"C:\WindowsGames\game.exe", true).as_deref(), Some("game"));
    }
}
