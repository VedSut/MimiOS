//! «Только игра», правила без Windows: какие процессы относятся к программе, кого нельзя трогать никогда,
//! есть ли в окне несохранённое, с чем открывать программу обратно. Здесь только чистые функции.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Close, Mute }

#[derive(Clone, PartialEq, Debug)]
pub struct Rule { pub exe: String, pub mode: Mode }

/// номер процесса и время его запуска: номер Windows отдаёт следующему, пара не повторяется
pub type Id = (u32, u64);

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Proc {
    pub id: Id,
    pub ppid: u32,
    /// полный путь; только имя, если Windows его не сказала
    pub exe: String,
    /// запущен этим человеком в этом сеансе с обычными правами
    pub ours: bool,
    /// командная строка целиком; известна только у своих
    pub cmd: String,
}

pub fn rules_from(v: &[String]) -> Vec<Rule> {
    v.iter().filter_map(|l| { let (m, exe) = l.split_once('|')?; Some(Rule { exe: exe.to_string(), mode: match m { "close" => Mode::Close, "mute" => Mode::Mute, _ => return None } }) })
        .filter(|r| path_ok(&r.exe) && !launcher(&r.exe)).take(40).collect()
}
pub fn rules_to(v: &[Rule]) -> Vec<String> { v.iter().map(|r| format!("{}|{}", if r.mode == Mode::Close { "close" } else { "mute" }, r.exe)).collect() }

pub fn file(exe: &str) -> String { exe.rsplit('\\').next().unwrap_or("").to_lowercase() }

/// Программа независимо от версии. Discord и другие после обновления живут в новой папке (app-1.0.9187),
/// приложения из Microsoft Store — тоже
pub fn key(exe: &str) -> String {
    let version = |s: &str| s.contains('.') && s.chars().all(|c| c.is_ascii_digit() || c == '.');
    let low = exe.to_lowercase();
    let store = low.contains(r"\windowsapps\");
    low.split('\\').map(|p| {
        if version(p.strip_prefix("app-").unwrap_or(p)) { return "*".to_string(); }
        match (store, p.split_once('_'), p.rsplit_once("__")) { (true, Some((name, _)), Some((_, who))) => format!("{name}_*_{who}"), _ => p.to_string() }
    }).collect::<Vec<_>>().join("\\")
}

fn dir(key: &str) -> &str { key.rfind('\\').map_or("", |i| &key[..=i]) }

fn parent<'a>(p: &Proc, all: &'a [Proc]) -> Option<&'a Proc> { all.iter().find(|q| q.id.0 == p.ppid && q.id.0 != p.id.0 && q.id.1 <= p.id.1) }

/// предки от ближнего к дальнему
fn line<'a>(p: &Proc, all: &'a [Proc]) -> Vec<&'a Proc> {
    let mut v: Vec<&Proc> = Vec::new();
    let mut at = parent(p, all);
    while let Some(q) = at { if v.len() > 30 { break; } v.push(q); at = parent(q, all); }
    v
}

/// процессы программы: она сама и её помощники из той же папки
pub fn group<'a>(exe: &str, all: &'a [Proc]) -> Vec<&'a Proc> {
    let k = key(exe);
    all.iter().filter(|p| {
        let pk = key(&p.exe);
        // игры Steam лежат внутри папки Steam, но они не часть Steam
        pk == k || (pk.starts_with(dir(&k)) && pk.contains(r"\steamapps\") == k.contains(r"\steamapps\") && line(p, all).iter().any(|q| key(&q.exe) == k))
    }).collect()
}

/// столько копий программы ещё можно открыть обратно
const COPIES: usize = 8;

/// с чем открыть программу обратно: по строке на каждый самостоятельно запущенный экземпляр; пусто — все не вернуть
pub fn starts(exe: &str, all: &[Proc]) -> Vec<(String, String)> {
    let g = group(exe, all);
    let k = key(exe);
    let mut v: Vec<(String, String)> = Vec::new();
    for p in g.iter().filter(|p| key(&p.exe) == k && !p.cmd.contains("--type=") && !parent(p, all).is_some_and(|q| g.iter().any(|r| r.id == q.id))) {
        let s = (p.exe.clone(), again(&p.exe, &args_of(&p.cmd, &p.exe)));
        if !v.contains(&s) { v.push(s); }
    }
    if v.len() > COPIES { return Vec::new(); }
    if v.is_empty() { if let Some(p) = g.iter().find(|p| key(&p.exe) == k) { v.push((p.exe.clone(), String::new())); } }
    v
}

// ------------------------------------------------------------------ кого не трогать

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keep { Foreign, System, Mimi, AntiCheat, Game, Launcher }

const ANTICHEAT: [&str; 23] = ["easyanticheat.exe", "easyanticheat_eos.exe", "easyanticheat_eos_setup.exe", "start_protected_game.exe", "beservice.exe", "beservice_x64.exe", "belauncher.exe", "vgc.exe", "vgtray.exe", "vgm.exe",
    "faceit.exe", "faceitclient.exe", "faceitservice.exe", "esportalac.exe", "pnkbstra.exe", "pnkbstrb.exe", "sguard64.exe", "sguardsvc64.exe", "ace-tray.exe", "gamemon.des", "gamemon64.des", "equ8_conf.exe", "xigncode.exe"];
const ANTICHEAT_DIRS: [&str; 7] = ["anticheat", "anti-cheat", "battleye", "riot vanguard", "faceit ac", "gameguard", "xigncode"];

/// Лаунчеры. Без них игра закрывается или теряет сеть, а узнать, чья она, не всегда можно
const LAUNCHERS: [&str; 23] = ["battle.net.exe", "agent.exe", "eadesktop.exe", "ealauncher.exe", "eabackgroundservice.exe", "origin.exe", "upc.exe", "ubisoftconnect.exe", "ubisoftgamelauncher.exe", "uplaywebcore.exe", "riotclientservices.exe",
    "riotclientux.exe", "riotclientuxrender.exe", "leagueclient.exe", "leagueclientux.exe", "launcher.exe", "launcherpatcher.exe", "socialclubhelper.exe", "galaxyclient.exe", "xboxpcapp.exe", "gamingservices.exe", "lgc.exe", "minecraftlauncher.exe"];
const STEAM: [&str; 5] = ["steam.exe", "steamservice.exe", "steamwebhelper.exe", "gameoverlayui.exe", "gameoverlayui64.exe"];

/// Лаунчер не закрываем и не приглушаем никогда: игра, открытая из приглушённого, получила бы его низкий приоритет
pub fn launcher(exe: &str) -> bool { let n = file(exe); LAUNCHERS.contains(&n.as_str()) || STEAM.contains(&n.as_str()) || n.starts_with("epic") }

/// папка игры: у Steam и Epic — вся, у остальных — та, где лежит программа
fn game_dir(exe: &str) -> String {
    let low = exe.to_lowercase();
    for root in [r"\steamapps\common\", r"\epic games\"] {
        if let Some(i) = low.find(root) { let a = i + root.len(); if let Some(j) = low[a..].find('\\') { return low[..a + j + 1].to_string(); } }
    }
    dir(&low).to_string()
}

/// Почему процесс нельзя ни закрывать, ни приглушать; None — можно. win — папка Windows
pub fn keep(p: &Proc, games: &[Id], all: &[Proc], win: &str) -> Option<Keep> {
    let (low, name) = (p.exe.to_lowercase(), file(&p.exe));
    if name == "mimi.exe" { return Some(Keep::Mimi); }
    let of_windows = |exe: &str| { let e = exe.to_lowercase(); !e.contains('\\') || e.starts_with(&format!("{}\\", win.to_lowercase().trim_end_matches('\\'))) || file(&e) == "explorer.exe" };
    if of_windows(&low) || parent(p, all).is_some_and(|q| file(&q.exe) == "services.exe") { return Some(Keep::System); }
    if ANTICHEAT.contains(&name.as_str()) || ANTICHEAT_DIRS.iter().any(|d| low.contains(d)) { return Some(Keep::AntiCheat); }
    let play: Vec<&Proc> = all.iter().filter(|q| games.contains(&q.id)).collect();
    let mine = line(p, all);
    if games.contains(&p.id) || mine.iter().any(|q| games.contains(&q.id)) || play.iter().any(|g| low.starts_with(&game_dir(&g.exe))) { return Some(Keep::Game); }
    // тот, кто запустил игру, и его помощники. Проводник и Mimi открывают всё подряд, они не в счёт
    let up: Vec<Id> = play.iter().flat_map(|g| line(g, all)).filter(|q| !of_windows(&q.exe) && file(&q.exe) != "mimi.exe").map(|q| q.id).collect();
    if up.contains(&p.id) || mine.iter().any(|q| up.contains(&q.id)) || launcher(&p.exe) { return Some(Keep::Launcher); }
    (!p.ours).then_some(Keep::Foreign)
}

/// Запущенное приглушёнными программами, но не из списка: например, браузер, открытый ссылкой из чата.
/// Низкий приоритет достался ему по наследству, хотя об этом никто не просил
pub fn heirs(quiet: &[Id], since: u64, all: &[Proc]) -> Vec<Id> {
    all.iter().filter(|p| p.id.1 > since && !quiet.contains(&p.id) && line(p, all).iter().any(|q| quiet.contains(&q.id))).map(|p| p.id).collect()
}

/// Папки программ, о которых надо знать всё: из списка и уже закрытых. Закрытую могли убрать из списка посреди игры
pub fn near<'a>(exes: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut v: Vec<String> = exes.map(|e| dir(&key(e)).to_string()).filter(|d| !d.is_empty()).collect();
    v.sort();
    v.dedup();
    v
}

/// терминалы: по крестику прервётся то, что в них работает, а после игры та же команда запустилась бы снова
const TERMINALS: [&str; 13] = ["pwsh.exe", "windowsterminal.exe", "wt.exe", "alacritty.exe", "wezterm-gui.exe", "mintty.exe", "conemu.exe", "conemu64.exe", "hyper.exe", "tabby.exe", "kitty.exe", "putty.exe", "mobaxterm.exe"];
pub fn terminal(exe: &str) -> bool { TERMINALS.contains(&file(exe).as_str()) }

/// кого только приглушаем: терминалы и приложения из Microsoft Store, их по пути к exe обратно не открыть
pub fn can_close(exe: &str) -> bool { !terminal(exe) && !exe.to_lowercase().contains(r"\windowsapps\") }

const CHROMIUM: [&str; 8] = ["chrome.exe", "msedge.exe", "brave.exe", "vivaldi.exe", "opera.exe", "browser.exe", "chromium.exe", "thorium.exe"];
const GECKO: [&str; 4] = ["firefox.exe", "librewolf.exe", "waterfox.exe", "zen.exe"];
const TRAYS: [&str; 14] = ["discord.exe", "discordptb.exe", "discordcanary.exe", "telegram.exe", "ayugram.exe", "whatsapp.exe", "viber.exe", "slack.exe", "ms-teams.exe", "teams.exe", "skype.exe", "qbittorrent.exe", "utorrent.exe", "spotify.exe"];

pub fn chromium(exe: &str) -> bool { CHROMIUM.contains(&file(exe).as_str()) }
pub fn gecko(exe: &str) -> bool { GECKO.contains(&file(exe).as_str()) }
pub fn browser(exe: &str) -> bool { chromium(exe) || gecko(exe) }
pub fn trays(exe: &str) -> bool { TRAYS.contains(&file(exe).as_str()) }

/// с чего начать: у браузера можно потерять вкладки, а остальные по крестику всё равно не закроются
pub fn suggest(exe: &str, in_tray: bool) -> Mode { if in_tray || browser(exe) || trays(exe) || !can_close(exe) { Mode::Mute } else { Mode::Close } }

// ------------------------------------------------------------------ жёсткий режим

/// Без них игра теряет управление, звук или связь, поэтому жёсткий режим их не трогает, хотя в списке исключений их нет:
/// мышь и клавиатура, геймпады, вентиляторы, звук, запись, VPN, виртуальные машины. Начало имени файла
const NEEDED: [&str; 74] = [
    "lghub", "logioptions", "logi_", "lcore.exe", "setpoint", "razer", "rzsynapse", "synapse", "steelseries", "icue", "corsair", "ngenuity", "armoury", "asus", "rog", "bloody", "glorious", "redragon", "wooting", "autohotkey", "rewasd", "ds4windows", "x360ce", "joytokey", "antimicro",
    "predatorsense", "nitrosense", "msiafterburner", "rtss", "fancontrol", "throttlestop", "dragoncenter", "msi center", "lenovovantage", "omen", "icon.exe",
    "voicemeeter", "nahimic", "rtkaud", "ravcpl", "soundpad", "krisp", "voicemod", "clownfish", "waves",
    "obs64", "obs32", "streamlabs", "medal", "nvidia", "nvcontainer", "nvsphelper", "radeonsoftware", "outplayed",
    "happ", "v2ray", "nekoray", "nekobox", "hiddify", "clash", "amnezia", "wireguard", "openvpn", "outline", "warp", "windscribe", "protonvpn", "nordvpn", "tailscale", "winws", "goodbyedpi",
    "virtualbox", "vmware", "vmplayer",
];
/// то же по имени целиком: слишком короткие, чтобы искать по началу
const NEEDED_EXACT: [&str; 6] = ["throne.exe", "xray.exe", "sing-box.exe", "karing.exe", "warp.exe", "zapret.exe"];

/// Нужна железу или связи, или прямо сейчас что-то ставит: прерванная установка оставила бы программу сломанной
pub fn needed(exe: &str) -> bool {
    let n = file(exe);
    NEEDED.iter().any(|s| n.starts_with(s)) || NEEDED_EXACT.contains(&n.as_str()) || ["setup", "install", "unins", "msiexec"].iter().any(|s| n.contains(s))
}

/// с чем исключения приходят сразу
pub const SPARE: [&str; 1] = ["discord.exe"];

/// Программа в исключениях. Записано или имя файла (тогда подходит любая папка), или путь. Discord бывает трёх видов
pub fn spared(exe: &str, list: &[String]) -> bool {
    let (k, n) = (key(exe), file(exe));
    list.iter().any(|s| if s.contains('\\') { key(s) == k } else if s.eq_ignore_ascii_case("discord.exe") { n.starts_with("discord") } else { s.to_lowercase() == n })
}
pub fn spare_ok(s: &str) -> bool { path_ok(s) || (s.len() < 100 && s.to_lowercase().ends_with(".exe") && !s.contains(['\\', '/', ':', '"', '|', '*', '?', '<', '>']) && !s.chars().any(|c| c.is_control())) }

/// Все программы, которые жёсткий режим может закрыть или приглушить, по одной записи на программу.
/// Открытое из исключений и терминалов не трогаем: сборка в терминале или ссылка из чата — часть их работы
pub fn everyone(games: &[Id], all: &[Proc], win: &str, spare: &[String]) -> Vec<String> {
    let skip = |p: &Proc| needed(&p.exe) || spared(&p.exe, spare);
    let mut v: Vec<(usize, &Proc)> = all.iter().filter(|p| path_ok(&p.exe) && keep(p, games, all, win).is_none()).filter_map(|p| {
        let up = line(p, all);
        (!skip(p) && !up.iter().any(|q| skip(q) || terminal(&q.exe))).then_some((up.len(), p))
    }).collect();
    // сначала родители: помощники из той же папки войдут в их группу
    v.sort_by_key(|(n, p)| (*n, p.id.1));
    let mut out: Vec<String> = Vec::new();
    let mut seen: Vec<Id> = Vec::new();
    for (_, p) in v {
        if seen.contains(&p.id) { continue; }
        seen.extend(group(&p.exe, all).iter().map(|q| q.id));
        out.push(p.exe.clone());
    }
    out
}

/// в заголовке окна видно, что есть несохранённое: «*Без имени», «● main.rs», «рисунок.psd @ 100% *», «Книга* - Excel»
pub fn unsaved(title: &str) -> bool {
    let t = title.trim();
    t.starts_with(['*', '●']) || t.ends_with('*') || [" - ", " — ", " – "].iter().any(|s| t.contains(&format!("*{s}")))
}

// ------------------------------------------------------------------ чем открыть обратно

/// параметры без имени самой программы
pub fn args_of(cmd: &str, exe: &str) -> String {
    let c = cmd.trim_start();
    if let Some(r) = c.strip_prefix('"') { return r.split_once('"').map_or("", |r| r.1).trim().to_string(); }
    // путь с пробелами бывает и без кавычек
    match c.get(..exe.len()) { Some(h) if h.eq_ignore_ascii_case(exe) => c[exe.len()..].trim().to_string(), _ => c.split_once([' ', '\t']).map_or("", |r| r.1).trim().to_string() }
}

/// параметры по одному, кавычки остаются на месте
fn split(args: &str) -> Vec<String> {
    let (mut v, mut cur, mut q) = (Vec::new(), String::new(), false);
    for c in args.chars() {
        if c == '"' { q = !q; }
        if c.is_whitespace() && !q { if !cur.is_empty() { v.push(std::mem::take(&mut cur)); } } else { cur.push(c); }
    }
    if !cur.is_empty() { v.push(cur); }
    v
}

/// ссылка, по которой программу открыли: «zoommtg://…», «--url=zoommtg://…», «magnet:…». Прокси — настройка, а не ссылка
fn link(a: &str) -> bool {
    let a = a.replace('"', "").to_lowercase();
    if a.starts_with('-') && a.split_once('=').is_some_and(|(k, _)| k.contains("proxy")) { return false; }
    let v = if a.starts_with('-') { a.split_once('=').map_or("", |x| x.1) } else { &a };
    a.contains("://") || ["magnet:", "mailto:", "tel:", "callto:"].iter().any(|s| v.starts_with(s))
}

/// С чем запускать второй раз. Ссылка уже открывалась (например, вход в звонок), повторять её нельзя, а параметры
/// рядом с ней без неё не работают: Firefox с одним «-osint -url» сразу закрывается. Браузеру — только его профиль
pub fn again(exe: &str, args: &str) -> String {
    let v = split(args);
    let keep: Vec<String> = if chromium(exe) {
        v.into_iter().filter(|a| ["--profile-directory=", "--user-data-dir="].iter().any(|s| a.trim_start_matches('"').starts_with(s))).chain(["--restore-last-session".to_string()]).collect()
    } else if gecko(exe) {
        v.windows(2).find(|w| matches!(w, [k, n] if ["-p", "--p", "-profile", "--profile"].contains(&k.to_lowercase().as_str()) && !n.starts_with('-'))).map(|w| w.to_vec()).unwrap_or_default()
    } else if v.iter().any(|a| link(a)) { Vec::new() } else { v };
    let s = keep.join(" ");
    if args_ok(&s) { s } else { String::new() }
}

fn args_ok(a: &str) -> bool { a.len() <= 4096 && !a.chars().any(|c| c.is_control()) && a.matches('"').count() % 2 == 0 }

/// полный путь к exe на диске с буквой, без хитростей
pub fn path_ok(p: &str) -> bool {
    let b = p.as_bytes();
    p.len() < 1000 && b.len() > 7 && b[0].is_ascii_alphabetic() && &b[1..3] == b":\\" && p.to_lowercase().ends_with(".exe")
        && !p[2..].contains([':', '/', '"', '<', '>', '|', '*', '?']) && !p.chars().any(|c| c.is_control()) && !p[3..].split('\\').any(|s| s.is_empty() || s == "." || s == "..")
}

/// закрытое ради игры
#[derive(Clone, PartialEq, Debug)]
pub struct Saved { pub exe: String, pub args: String, /** сколько раз уже предложили открыть */ pub asked: u8 }

/// как было у приглушённого процесса
#[derive(Clone, PartialEq, Debug)]
pub struct Old { pub id: Id, pub exe: String, pub class: u32, pub mem: u32, pub eco: (u32, u32) }

/// Записи меняются и обычными программами, а читает их оболочка с высшими правами: лишнее отбрасывается
pub fn saved_ok(s: &Saved, win: &str) -> bool {
    path_ok(&s.exe) && args_ok(&s.args) && can_close(&s.exe) && keep(&Proc { exe: s.exe.clone(), ours: true, ..Default::default() }, &[], &[], win).is_none()
}

pub fn store_to(saved: &[Saved], olds: &[Old]) -> Vec<String> {
    saved.iter().map(|s| format!("close|{}|{}|{}", s.asked, s.exe, s.args))
        .chain(olds.iter().map(|o| format!("mute|{}|{}|{}|{}|{}|{}|{}", o.id.0, o.id.1, o.class, o.mem, o.eco.0, o.eco.1, o.exe))).collect()
}

pub fn store_from(v: &[String], win: &str) -> (Vec<Saved>, Vec<Old>) {
    let (mut s, mut m) = (Vec::new(), Vec::new());
    for l in v {
        let Some((k, r)) = l.split_once('|') else { continue };
        if k == "close" {
            let mut i = r.splitn(3, '|');
            if let (Some(Ok(asked)), Some(exe), Some(args)) = (i.next().map(|a| a.parse()), i.next(), i.next()) {
                let e = Saved { exe: exe.into(), args: args.into(), asked };
                if saved_ok(&e, win) && s.len() < 40 { s.push(e); }
            }
        } else if k == "mute" {
            let p: Vec<&str> = r.splitn(7, '|').collect();
            let n = |i: usize| p.get(i).and_then(|v| v.parse::<u64>().ok());
            if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f), Some(exe)) = (n(0), n(1), n(2), n(3), n(4), n(5), p.get(6)) {
                // выше обычного высокого не бывает: «реального времени» просить некому
                let class = if [0x40, 0x4000, 0x20, 0x8000, 0x80].contains(&c) { c as u32 } else { 0x20 };
                if path_ok(exe) && m.len() < 400 && a <= u32::MAX as u64 { m.push(Old { id: (a as u32, b), exe: exe.to_string(), class, mem: d.clamp(1, 5) as u32, eco: (e as u32 & 1, f as u32 & 1) }); }
            }
        }
    }
    (s, m)
}

#[cfg(test)]
mod tests {
    use super::*;
    const WIN: &str = r"C:\Windows";

    fn p(id: u32, ppid: u32, exe: &str) -> Proc { Proc { id: (id, id as u64), ppid, exe: exe.into(), ours: true, cmd: format!("\"{exe}\"") } }

    #[test]
    fn never_touched() {
        let all = [
            p(1, 0, r"C:\Windows\explorer.exe"), p(2, 1, r"D:\Steam\steam.exe"), p(3, 2, r"D:\Steam\bin\cef\steamwebhelper.exe"),
            p(4, 2, r"D:\Steam\steamapps\common\Portal 2\portal2.exe"), p(5, 4, r"D:\Steam\steamapps\common\Portal 2\bin\crash.exe"), p(6, 1, r"D:\Steam\steamapps\common\wallpaper_engine\wallpaper32.exe"),
            p(7, 1, r"C:\Program Files\EasyAntiCheat\EasyAntiCheat.exe"), p(8, 1, r"C:\Program Files\Riot Vanguard\vgtray.exe"), p(9, 1, r"C:\Windows\MimiOS\Mimi.exe"), p(10, 1, r"C:\Windows\System32\notepad.exe"),
            p(11, 1, r"C:\Users\A\AppData\Local\Discord\app-1.0.9\Discord.exe"), p(12, 1, r"C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"),
            p(13, 90, r"C:\Program Files\App\service.exe"), p(14, 1, r"C:\Program Files\Battle.net\Battle.net.exe"), p(15, 1, "System"), p(16, 1, r"E:\Tools\explorer.exe"), Proc { id: (90, 0), ..p(90, 0, r"C:\Windows\System32\services.exe") },
        ];
        let game = [(4, 4)];
        let k = |id: u32| keep(all.iter().find(|q| q.id.0 == id).unwrap(), &game, &all, WIN);
        assert_eq!([k(1), k(10), k(13), k(15), k(16)], [Some(Keep::System); 5]);
        assert_eq!([k(2), k(3), k(12), k(14)], [Some(Keep::Launcher); 4]);
        assert_eq!([k(4), k(5)], [Some(Keep::Game); 2]);
        assert_eq!([k(7), k(8)], [Some(Keep::AntiCheat); 2]);
        assert_eq!(k(9), Some(Keep::Mimi));
        assert_eq!([k(6), k(11)], [None; 2]);
        // чужой или с высшими правами
        assert_eq!(keep(&Proc { ours: false, ..all[10].clone() }, &game, &all, WIN), Some(Keep::Foreign));
        // лаунчер остаётся, даже если игра не из него: следующую откроют из него
        let e = [p(2, 1, r"D:\Steam\steam.exe"), p(12, 1, r"C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"), p(20, 1, r"D:\Epic Games\Fortnite\Fortnite.exe")];
        assert_eq!((keep(&e[0], &[(20, 20)], &e, WIN), keep(&e[1], &[(20, 20)], &e, WIN)), (Some(Keep::Launcher), Some(Keep::Launcher)));
        // игру открыла программа, о которой мы не знаем: она и её помощники остаются
        let u = [p(1, 0, r"C:\Windows\explorer.exe"), p(2, 1, r"C:\Play\hub.exe"), p(3, 2, r"C:\Play\web.exe"), p(4, 2, r"D:\G\game.exe"), p(5, 1, r"C:\Other\a.exe")];
        assert_eq!([2, 3, 5].map(|i| keep(u.iter().find(|q| q.id.0 == i).unwrap(), &[(4, 4)], &u, WIN)), [Some(Keep::Launcher), Some(Keep::Launcher), None]);
    }

    #[test]
    fn whole_program() {
        let d = |v: &str, f: &str| format!(r"C:\Users\A\AppData\Local\Discord\app-{v}\{f}");
        let mut all = vec![p(1, 0, r"C:\Windows\explorer.exe"), p(2, 1, &d("1.0.9", "Discord.exe")), p(3, 2, &d("1.0.9", "Discord.exe")), p(4, 3, &d("1.0.9", r"modules\helper.exe")), p(5, 2, r"C:\Windows\System32\cmd.exe"), p(6, 1, r"C:\Other\Discord.exe")];
        all[2].cmd.push_str(" --type=renderer");
        // правило записано при прошлой версии
        let g: Vec<u32> = group(&d("1.0.7", "Discord.exe"), &all).iter().map(|q| q.id.0).collect();
        assert_eq!(g, [2, 3, 4]);
        assert_eq!(starts(&d("1.0.7", "Discord.exe"), &all), [(d("1.0.9", "Discord.exe"), String::new())]);
        // процесс с тем же номером, что у ушедшего родителя, но моложе, — не родитель
        let late = [Proc { id: (2, 50), ..p(2, 1, r"C:\A\a.exe") }, Proc { id: (3, 10), ..p(3, 2, r"C:\A\b.exe") }];
        assert_eq!(group(r"C:\A\a.exe", &late).len(), 1);
        // Steam — это не игры внутри его папки
        let s = [p(2, 1, r"D:\Steam\steam.exe"), p(3, 2, r"D:\Steam\bin\steamwebhelper.exe"), p(4, 2, r"D:\Steam\steamapps\common\X\x.exe")];
        assert_eq!(group(r"D:\Steam\steam.exe", &s).len(), 2);
        assert_eq!(key(r"C:\Program Files\WindowsApps\Spotify_1.2.3.0_x64__zpd\Spotify.exe"), key(r"C:\Program Files\WindowsApps\Spotify_1.9.0.0_x64__zpd\Spotify.exe"));
    }

    #[test]
    fn unsaved_titles() {
        for t in ["*Без имени – Блокнот", "● main.rs - проект - Visual Studio Code", "рисунок.psd @ 100% (RGB/8) *", "Книга1* - Excel"] { assert!(unsaved(t), "{t}"); }
        for t in ["Без имени – Блокнот", "• Discord | #общий", "5 * 5 = 25 - Поиск", "main.rs - Visual Studio Code", ""] { assert!(!unsaved(t), "{t}"); }
    }

    #[test]
    fn opens_again() {
        assert_eq!(args_of(r#""C:\A b\a.exe"  -x "C:\Мой файл.txt""#, r"C:\A b\a.exe"), r#"-x "C:\Мой файл.txt""#);
        assert_eq!(args_of(r"C:\A b\a.exe -x", r"C:\A b\a.exe"), "-x");
        assert_eq!(args_of("a.exe -x", r"C:\A b\a.exe"), "-x");
        assert_eq!(args_of("a.exe", r"C:\A b\a.exe"), "");
        assert_eq!(again(r"C:\c\chrome.exe", r#"--flag "--profile-directory=Profile 1" https://ya.ru"#), r#""--profile-directory=Profile 1" --restore-last-session"#);
        assert_eq!(again(r"C:\z\zoom.exe", r#"-a "zoommtg://join?x=1" file.txt"#), "");
        assert_eq!(again(r"C:\z\zoom.exe", r#"-a "C:\Мой файл.txt" /port:80"#), r#"-a "C:\Мой файл.txt" /port:80"#);
        assert_eq!(again(r"C:\z\a.exe", "x\ny"), "x y");
    }

    #[test]
    fn record_is_not_trusted() {
        let s = |exe: &str, args: &str| Saved { exe: exe.into(), args: args.into(), asked: 1 };
        let o = Old { id: (5, 77), exe: r"C:\A\a.exe".into(), class: 0x20, mem: 5, eco: (0, 0) };
        let good = [s(r"C:\Program Files\A\a.exe", r#"-x "a | b""#), s(r"D:\b.exe", "")];
        assert_eq!(store_from(&store_to(&good, &[o.clone()]), WIN), (good.to_vec(), vec![o.clone()]));
        for e in [r"C:\Windows\System32\cmd.exe", r"C:\A\..\Windows\System32\cmd.exe", r"\\host\s\a.exe", "a.exe", "https://a/b.exe", r"C:\A\a.lnk", r"C:\A\a.txt:x.exe", r"C:/A/a.exe", r"C:\Windows\MimiOS\Mimi.exe", r"C:\A\\a.exe", ""] { assert!(!saved_ok(&s(e, ""), WIN), "{e}"); }
        assert!(!saved_ok(&s(r"C:\A\a.exe", "a\nb"), WIN));
        assert!(!saved_ok(&s(r"C:\A\a.exe", "\"a"), WIN));
        // «реального времени» обычная программа себе через нас не получит
        let evil = store_from(&[r"mute|5|77|256|99|7|7|C:\A\a.exe".into(), "mute|x".into(), "close|1".into(), "мусор".into()], WIN);
        assert_eq!(evil, (vec![], vec![Old { eco: (1, 1), ..o }]));
        assert_eq!(rules_from(&[r"close|C:\A\a.exe".into(), r"mute|C:\B\b.exe".into(), r"kill|C:\B\b.exe".into(), "close|b.exe".into(), r"mute|D:\Steam\steam.exe".into()]).len(), 2);
    }

    #[test]
    fn first_choice() {
        assert_eq!(suggest(r"C:\A\Telegram.exe", false), Mode::Mute);
        assert_eq!(suggest(r"C:\A\firefox.exe", false), Mode::Mute);
        assert_eq!(suggest(r"C:\A\editor.exe", false), Mode::Close);
        assert_eq!(suggest(r"C:\Program Files\WindowsApps\X_1_x__y\x.exe", false), Mode::Mute);
        assert_eq!(suggest(r"C:\Program Files\PowerShell\7\pwsh.exe", false), Mode::Mute);
    }

    #[test]
    fn heirs_get_their_pace_back() {
        // чат приглушён в момент 100: браузер из него открыли позже, блокнот раньше, а помощник чата приглушён сам
        let t = |id: u32, ppid: u32, at: u64, exe: &str| Proc { id: (id, at), ..p(id, ppid, exe) };
        let all = [t(1, 0, 1, r"C:\Windows\explorer.exe"), t(2, 1, 50, r"C:\Chat\chat.exe"), t(3, 2, 150, r"C:\Web\web.exe"), t(4, 3, 151, r"C:\Web\tab.exe"), t(5, 2, 60, r"C:\Note\note.exe"), t(6, 2, 160, r"C:\Chat\voice.exe"), t(7, 1, 170, r"C:\Other\a.exe")];
        assert_eq!(heirs(&[(2, 50), (6, 160)], 100, &all), [(3, 150), (4, 151)]);
        assert_eq!(heirs(&[], 100, &all), []);
    }

    #[test]
    fn link_is_not_repeated() {
        let ff = r"C:\Program Files\Mozilla Firefox\firefox.exe";
        // с одним «-osint -url» без адреса Firefox сразу закрывается
        assert_eq!(again(ff, r#"-osint -url "https://ya.ru""#), "");
        assert_eq!(again(ff, r#"-no-remote -P "Мой профиль" -url https://ya.ru"#), r#"-P "Мой профиль""#);
        assert_eq!(again(ff, r#"-profile "D:\Portable\Data" "C:\a.html""#), r#"-profile "D:\Portable\Data""#);
        assert_eq!(again(ff, "-P"), "");
        // Zoom второй раз в звонок не входит, торрент второй раз не добавляется
        assert_eq!(again(r"C:\z\zoom.exe", r#""--url=zoommtg://zoom.us/join?confno=1""#), "");
        assert_eq!(again(r"C:\q\qbittorrent.exe", r#""magnet:?xt=urn:btih:1""#), "");
        assert_eq!(again(r"C:\d\Discord.exe", "--url -- discord://a/b"), "");
        // прокси — настройка, а не ссылка
        assert_eq!(again(r"C:\d\Discord.exe", "--proxy-server=http://127.0.0.1:8080"), "--proxy-server=http://127.0.0.1:8080");
    }
}
