//! Экраны установщика и логика переходов. Mimi говорит на каждом экране.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tiny_skia::Pixmap;

use crate::check::{self, Level, Report};
use crate::gfx::*;
use crate::parts::{self, Kind as PKind, Op, Style, Target};
use crate::puppet::{Input, Kind, Life, Puppet};
use crate::screens::{Cmd, Mon};
use crate::sys::{self, Disk, Driver, LoadState, Progress, Shared};

/// экраны «Возможности» и «Wi-Fi»
#[path = "more.rs"]
mod more;
pub use more::EXTRAS;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Pe, Demo, FirstLogon }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen { Welcome, Drivers, Check, Disk, Account, Apps, Look, Extras, Confirm, Installing, Done, Error, Post, PostDone, Repair, Wifi }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Next, Back, Sound, Recheck, AddDriver, Driver(usize), Row(usize), Refresh, Field(usize),
    Install, Reboot, PowerOff, Stay, Retry, Close, Layout,
    App(usize), Theme(u8), Wall(usize), Avatar(usize), Rotate,
    Repair, RShell, RReset, RRescue, RBoot, RReport,
    /// готовый набор оформления; что включить сразу; отчёт об ошибке на флешку
    Pack(usize), Extra(usize), Report,
    /// Wi-Fi: сеть, поле пароля, показать пароль, подключиться, без интернета
    Net(usize), NetPw, Peek, NetGo, NetSkip,
    /// раздел: форматировать, удалить, создать; очистить весь диск; ответ в окне вопроса; размер «всё место»
    PFormat, PDelete, PCreate, PClean, AskYes, AskNo, SizeAll,
    /// окно выбора экрана: открыть, выбрать экран, разрешение, найти ещё, закрыть; оставить или вернуть разрешение
    Screens, Mon(usize), Res(usize), FindMon, ScreensOk, KeepRes, UndoRes,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Face { Hello, Oops, Work, Happy }

pub struct Line { pub key: &'static str, pub text: &'static str }

fn line(s: Screen) -> Line {
    let (key, text) = match s {
        Screen::Welcome => ("hello", "Привет! Я Mimi. Помогу поставить систему, это совсем быстро!"),
        Screen::Drivers => ("drivers", "Если нужны свои драйверы, добавь их здесь. А если нет, просто жми дальше."),
        Screen::Check => ("check", "Сейчас быстро проверю компьютер, чтобы ничего не сломалось на полпути."),
        Screen::Disk => ("disk", "Теперь выбери диск, на который ставим систему."),
        Screen::Account => ("account", "Как тебя зовут? Придумай имя и, если хочешь, пароль."),
        Screen::Apps => ("apps", "Что поставить сразу? Отметь программы, я скачаю их сама при первом входе."),
        Screen::Look => ("look", "А теперь красота! Выбери тему, обои и аватар. Потом всё можно поменять."),
        Screen::Extras => ("extras", "Что включить сразу? Передумать можно в любой момент, в настройках Mimi."),
        Screen::Wifi => ("wifi", "Интернета пока нет. Выбери свою сеть, и я скачаю всё, что нужно."),
        Screen::Confirm => ("warn", "Ой, осторожно! Всё, что есть на этом месте, будет стёрто. Точно продолжаем?"),
        Screen::Installing => ("install", "Начинаю установку. Можешь пока выпить чаю, я всё сделаю сама."),
        Screen::Done => ("done", "Готово! Сейчас перезагружу компьютер. Увидимся на рабочем столе!"),
        Screen::Error => ("error", "Ой... Что-то пошло не так. Давай посмотрим, в чём дело."),
        Screen::Repair => ("repair", "Что-то сломалось? Не страшно, сейчас починим. Выбери, что сделать."),
        Screen::Post => ("firstlogon", "С возвращением! Осталось чуть-чуть: ставлю программы и навожу красоту."),
        Screen::PostDone => ("welcome", "Всё готово! Добро пожаловать в MimiOS. Хорошего тебе дня!"),
    };
    Line { key, text }
}

fn face(s: Screen) -> Face {
    match s {
        Screen::Confirm | Screen::Error => Face::Oops,
        Screen::Installing | Screen::Post => Face::Work,
        Screen::Done | Screen::PostDone | Screen::Look => Face::Happy,
        _ => Face::Hello,
    }
}

fn title(s: Screen) -> (&'static str, &'static str) {
    match s {
        Screen::Welcome => ("Привет! Я Mimi", "и я проведу тебя через установку"),
        Screen::Drivers => ("Драйверы", "свои драйверы попадут в систему сразу"),
        Screen::Check => ("Проверка", "пока ничего не стёрто"),
        Screen::Disk => ("Куда ставим?", "выбери раздел, остальные останутся как есть"),
        Screen::Account => ("Знакомимся", "локальная учётная запись, без аккаунта Microsoft"),
        Screen::Apps => ("Программы", "скачаются при первом входе, если есть интернет"),
        Screen::Look => ("Оформление", "готовый набор или свои тема и обои"),
        Screen::Extras => ("Возможности", "то, что умеет MimiOS, кроме обычной Windows"),
        Screen::Wifi => ("Wi-Fi", "для программ, драйверов и свежей Mimi"),
        Screen::Confirm => ("Последний шаг", "проверь, что выбран правильный раздел"),
        Screen::Installing => ("Устанавливаю", "это займёт несколько минут"),
        Screen::Done => ("Готово!", "MimiOS установлена"),
        Screen::Error => ("Что-то сломалось", "установка остановлена"),
        Screen::Repair => ("Починка", "для MimiOS, которая уже стоит на этом компьютере"),
        Screen::Post => ("Почти всё", "ставлю программы и навожу красоту"),
        Screen::PostDone => ("Добро пожаловать", "MimiOS готова к работе"),
    }
}

const ORDER: [Screen; 10] = [Screen::Welcome, Screen::Drivers, Screen::Check, Screen::Disk, Screen::Account, Screen::Apps, Screen::Look, Screen::Extras, Screen::Confirm, Screen::Installing];

/// программы Mimi Store на выбор: подпись и имя в каталоге Mimi.exe (Firefox и 7-Zip уже в образе)
pub const APPS: [(&str, &str); 18] = [
    ("Chrome", "Google Chrome"), ("Brave", "Brave"), ("Telegram", "Telegram"), ("Discord", "Discord"),
    ("Steam", "Steam"), ("Epic Games", "Epic Games"), ("Roblox", "Roblox"), ("Minecraft", "Minecraft Launcher"),
    ("VLC", "VLC"), ("MPC-HC", "MPC-HC"), ("Spotify", "Spotify"), ("OBS", "OBS Studio"),
    ("Audacity", "Audacity"), ("ONLYOFFICE", "ONLYOFFICE"), ("Notepad++", "Notepad++"), ("qBittorrent", "qBittorrent"),
    ("VS Code", "Visual Studio Code"), ("Git", "Git"),
];
/// обои на выбор: файлы в образе
pub const WALLS: [&str; 6] = [
    r"C:\Windows\Web\Wallpaper\MimiOS\astolfo_1.jpg", r"C:\Windows\Web\Wallpaper\MimiOS\astolfo_2.jpg",
    r"C:\Windows\Web\Wallpaper\MimiOS\astolfo_3.jpg", r"C:\Windows\Web\Wallpaper\MimiOS\astolfo_4.jpg",
    r"C:\Windows\Web\Wallpaper\MimiOS\astolfo_5.jpg", r"C:\Windows\Web\Wallpaper\MimiOS\astolfo_6.jpg",
];

/// миниатюры для экрана «Оформление»: обои и аватары (масштаб под экран считается один раз)
pub struct Thumbs { src: Vec<Option<Pixmap>>, scaled: Vec<Option<Pixmap>>, scaled_for: f32 }

impl Thumbs {
    fn load() -> Self {
        let dec = |b: &[u8]| Pixmap::decode_png(b).ok();
        let src = vec![
            dec(include_bytes!("../assets/img/wall_0.png")), dec(include_bytes!("../assets/img/wall_1.png")),
            dec(include_bytes!("../assets/img/wall_2.png")), dec(include_bytes!("../assets/img/wall_3.png")),
            dec(include_bytes!("../assets/img/wall_4.png")), dec(include_bytes!("../assets/img/wall_5.png")),
            dec(include_bytes!("../assets/img/ava_astolfo.png")), dec(include_bytes!("../assets/img/ava_mimi.png")),
        ];
        Thumbs { scaled: vec![None; src.len()], src, scaled_for: 0.0 }
    }
    /// i: 0..6 обои (высота 54), 6..8 аватары (высота 44)
    fn get(&mut self, i: usize, scale: f32) -> Option<&Pixmap> {
        if (self.scaled_for - scale).abs() > 0.001 {
            for k in 0..self.src.len() {
                let h = if k < 6 { WALL_H } else { AVA };
                self.scaled[k] = self.src[k].as_ref().map(|p| scale_image(p, h * scale));
            }
            self.scaled_for = scale;
        }
        self.scaled.get(i).and_then(|p| p.as_ref())
    }
}
const WALL_H: f32 = 52.0;
const AVA: f32 = 40.0;

/// живая Mimi: по кукле на каждое лицо
pub struct Images { dolls: Vec<Puppet>, life: Life, last: Option<Face>, at: Instant, changed: Instant }

impl Images {
    pub fn load() -> Self {
        let art: [(Kind, &[u8]); 4] = [
            (Kind::Stand, include_bytes!("../assets/img/mimi_stand.png")), (Kind::Oops, include_bytes!("../assets/img/mimi_oops.png")),
            (Kind::Work, include_bytes!("../assets/img/mimi_work.png")), (Kind::Happy, include_bytes!("../assets/img/mimi_happy.png")),
        ];
        Images { dolls: art.iter().filter_map(|(k, b)| {
                let p = Puppet::new(*k, b)?;
                Some(if *k == Kind::Stand { p.with_hand(include_bytes!("../assets/img/mimi_stand_hand.png")) } else { p })
            }).collect(), life: Life::new(std::process::id()), last: None, at: Instant::now(), changed: Instant::now() }
    }
}
fn kind(f: Face) -> Kind { match f { Face::Hello => Kind::Stand, Face::Oops => Kind::Oops, Face::Work => Kind::Work, Face::Happy => Kind::Happy } }

/// окно-подсказка на экранах, где установщика сейчас нет
pub fn draw_side(c: &mut Canvas) {
    let f = Fonts::load();
    c.clear(BG);
    let (cx, cy) = (LW / 2.0, LH / 2.0);
    c.soft_shadow(cx - 300.0, cy - 108.0, 600.0, 220.0, 32.0, 22.0, 34);
    c.rrect(cx - 300.0, cy - 108.0, 600.0, 220.0, 32.0, CARD);
    c.text_center(&f.extrabold, 30.0, cx, cy - 30.0, INK, "Установка идёт на другом экране");
    c.text_center(&f.medium, 19.0, cx, cy + 6.0, MUTED, "Щёлкни здесь или нажми F8, чтобы перенести её сюда");
    c.rrect(cx - 95.0, cy + 30.0, 190.0, 46.0, 23.0, ACCENT);
    c.text_center(&f.semibold, 18.0, cx, cy + 59.0, CARD, "Перенести сюда");
}

const MIMI_H: f32 = 560.0;
/// высота спрайта и «обрезан нижним краем экрана» (поясные арты как в визуальных новеллах)
const FACE_H: [(f32, bool); 4] = [(MIMI_H, false), (460.0, true), (MIMI_H, false), (590.0, true)];
const CX0: f32 = 520.0;
const CY0: f32 = 112.0;
const CX1: f32 = 1224.0;
const CY1: f32 = 600.0;

/// вопрос поверх списка разделов
#[derive(Clone, Copy, PartialEq)]
enum Ask { Format, Delete, Clean, Create }

/// строка списка: диск, раздел или свободное место
#[derive(Clone, Copy, PartialEq, Debug)]
enum Row { Head(usize), Part(usize, usize), Gap(usize, u64, u64) }

/// работа с диском в фоне: что делаю и чем кончилось
#[derive(Default)]
struct DiskJob { busy: bool, done: Option<Result<(), String>> }

/// карточки, которым нужно больше места, выше остальных
const DISK_Y1: f32 = 676.0;
fn tall(s: Screen) -> bool { matches!(s, Screen::Disk | Screen::Check | Screen::Look | Screen::Extras | Screen::Repair | Screen::Wifi) }
const LIST_H: f32 = 236.0;
const ROW_H: f32 = 40.0;
const HEAD_H: f32 = 30.0;

pub struct App {
    pub mode: Mode,
    pub screen: Screen,
    t0: Instant,
    start: Instant,
    pub sound: bool,
    skip_typing: bool,
    pub drivers: Vec<Driver>,
    drivers_scanned: bool,
    drv_scroll: usize,
    pub disks: Vec<Disk>,
    /// выбранная строка: номер диска и начало раздела или свободного места
    sel: Option<(u32, u64)>,
    list_top: usize,
    ask: Option<Ask>,
    size: String,
    djob: Arc<Mutex<DiskJob>>,
    /// драйвер видеокарты для второго экрана: идёт загрузка, чем кончилась
    video: Arc<Mutex<(bool, Option<String>)>>,
    video_auto: bool,
    fields: [String; 3],
    field: usize,
    msg: String,
    prog: Shared,
    pe_load: Arc<Mutex<Vec<(PathBuf, LoadState)>>>,
    hits: Vec<(f32, f32, f32, f32, Act)>,
    pub focus: usize,
    want_focus: Option<Act>,
    /// что в фокусе на этом кадре: список элементов во время рисования ещё собирается
    in_focus: Option<Act>,
    focusables: Vec<Act>,
    done_at: Option<Instant>,
    pub quit: bool,
    // экраны
    mons: Vec<Mon>,
    mon: usize,
    panel: bool,
    pub screen_cmd: Option<Cmd>,
    /// новое разрешение на пробу: когда включили, что вернуть
    trial: Option<(Instant, String, u32, u32)>,
    panel_msg: String,
    pub mouse: (f32, f32),
    imgs: Images,
    fonts: &'static Fonts,
    post_dir: PathBuf,
    apps: [bool; 18],
    /// 0 — по времени суток, 1 — светлая, 2 — тёмная
    theme: u8,
    wall: usize,
    avatar: usize,
    rotate: bool,
    /// готовый набор оформления вместо своего выбора
    pack: Option<usize>,
    extras: [bool; EXTRAS.len()],
    net: more::Net,
    thumbs: Thumbs,
    repair: Option<sys::Installed>,
    rstate: sys::RepairShared,
    /// проверка компьютера: пусто, пока идёт
    report: Arc<Mutex<Option<Report>>>,
    /// вопрос «выйти из установки?» (Esc)
    bye: bool,
    /// чем кончилось сохранение отчёта
    saved: Option<Result<String, String>>,
}

/// медленнее этого флешка читается заметно долго, МБ/с
const SLOW: f32 = 12.0;

impl App {
    pub fn new(mode: Mode) -> Self {
        let screen = if mode == Mode::FirstLogon { Screen::Post } else { Screen::Welcome };
        let mut a = App {
            mode,
            screen,
            t0: Instant::now(),
            start: Instant::now(),
            sound: true,
            skip_typing: false,
            drivers: Vec::new(),
            drivers_scanned: false,
            drv_scroll: 0,
            disks: Vec::new(),
            sel: None,
            list_top: 0,
            ask: None,
            size: String::new(),
            djob: Default::default(),
            video: Default::default(),
            video_auto: false,
            fields: [String::new(), String::new(), "MIMI-PC".into()],
            field: 0,
            msg: String::new(),
            prog: Arc::new(Mutex::new(Progress::default())),
            pe_load: Arc::new(Mutex::new(Vec::new())),
            hits: Vec::new(),
            focus: 0,
            want_focus: None,
            in_focus: None,
            focusables: Vec::new(),
            done_at: None,
            quit: false,
            mons: Vec::new(),
            mon: 0,
            panel: false,
            screen_cmd: None,
            trial: None,
            panel_msg: String::new(),
            mouse: (900.0, 360.0),
            imgs: Images::load(),
            fonts: Box::leak(Box::new(Fonts::load())),
            post_dir: PathBuf::from("C:\\Windows\\Setup\\MimiOS"),
            apps: [false; 18],
            theme: 0,
            wall: 0,
            avatar: 0,
            rotate: false,
            pack: None,
            extras: EXTRAS.map(|e| e.3),
            net: Default::default(),
            thumbs: Thumbs::load(),
            repair: None,
            rstate: Default::default(),
            report: Default::default(),
            bye: false,
            saved: None,
        };
        if mode == Mode::FirstLogon {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(d) = exe.parent() { a.post_dir = d.to_path_buf(); }
            }
            a.start_post();
        }
        a.enter(screen);
        a
    }

    /// для --shot: открыть экран с примерными данными, реплика уже напечатана
    pub fn debug_goto(&mut self, s: Screen) {
        self.fields = ["Mimi".into(), "secret".into(), "MIMI-PC".into()];
        self.drivers_scanned = true;
        let mk = |n: &str, c: &str, st: LoadState| Driver { inf: PathBuf::from(n), name: n.into(), class: c.into(), checked: true, load: st, missing: Vec::new() };
        self.drivers = vec![
            mk("IntelRST / iaStorVD.inf", "SCSIAdapter", LoadState::Loaded),
            mk("Realtek LAN / rt640x64.inf", "Net", LoadState::Loaded),
            mk("NVIDIA / nv_dispi.inf", "Display", LoadState::Skipped),
            mk("Realtek Audio / HDXRT.inf", "MEDIA", LoadState::Skipped),
            mk("Intel Wi-Fi / Netwtw10.inf", "Net", LoadState::Failed),
        ];
        self.drivers[3].checked = false;
        self.drivers[2].missing = vec!["NvTelemetry64.dll".into()];
        self.enter(s);
        self.disks = parts::sample();
        self.sel = Some((0, self.disks[0].parts[2].start));
        self.skip_typing = true;
        {
            let mut p = self.prog.lock().unwrap();
            p.pct = 46.0;
            p.step = 1;
            p.label = if s == Screen::Post { "Ставлю Firefox".into() } else { sys::STEPS[1].into() };
            (p.ends, p.speed) = if s == Screen::Post { (None, 0.0) } else { (Some(Instant::now() + std::time::Duration::from_secs(290)), 9.4) };
        }
        if s == Screen::Error {
            self.msg = "DISM не смог распаковать образ (код 2).\nError: 2\nThe system cannot find the file specified.".into();
        }
        if s == Screen::Account { self.field = 0; }
    }

    // ------------------------------------------------------------ переходы

    // ------------------------------------------------------------ экраны

    pub fn set_screens(&mut self, mons: Vec<Mon>, cur: &str) {
        self.mon = mons.iter().position(|m| m.dev == cur).unwrap_or(0);
        self.mons = mons;
    }

    /// экран не принял разрешение (или это демо, где экран не трогаем)
    pub fn mode_failed(&mut self) {
        self.trial = None;
        self.panel_msg = if !crate::live(self.mode) { "В демо разрешение не меняется" } else { "Экран не принял это разрешение" }.into();
    }

    fn move_to(&mut self, i: usize) {
        if let Some(m) = self.mons.get(i) { if i != self.mon { self.screen_cmd = Some(Cmd::MoveTo(m.dev.clone())); } }
    }

    /// Enter ведёт дальше, а не переключает первый пункт списка; перед стиранием диска в фокусе «Назад»:
    /// нажатый по инерции Enter ничего не сотрёт
    fn first_focus(s: Screen) -> Option<Act> {
        match s {
            Screen::Confirm => Some(Act::Back),
            Screen::Drivers | Screen::Check | Screen::Disk | Screen::Apps | Screen::Look | Screen::Extras => Some(Act::Next),
            _ => None,
        }
    }

    fn enter(&mut self, s: Screen) {
        self.screen = s;
        self.bye = false;
        self.saved = None;
        self.t0 = Instant::now();
        self.skip_typing = false;
        self.focus = 0;
        self.focusables.clear();
        self.want_focus = Self::first_focus(s);
        self.msg.clear();
        match s {
            Screen::Drivers if !self.drivers_scanned => {
                self.drivers = sys::scan_driver_roots();
                self.drivers_scanned = true;
                self.load_in_pe();
            }
            Screen::Check => self.start_check(),
            Screen::Disk => self.refresh_disks(),
            Screen::Repair => self.repair = sys::find_installed(self.real_repair()),
            Screen::Wifi => self.start_wifi(),
            Screen::Done => self.done_at = Some(Instant::now()),
            Screen::PostDone => self.done_at = Some(Instant::now()),
            _ => {}
        }
        if self.sound { crate::audio::play(line(s).key); }
    }

    /// для --shot: установка прошла, но драйвер не встал
    pub fn debug_failed(&mut self) { self.prog.lock().unwrap().failed = vec!["NVIDIA GeForce RTX 2070: нет файла NvTelemetry64.dll".into()]; }

    /// для --shot: окно вопроса
    pub fn debug_ask(&mut self) { self.sel = parts::gaps(&self.disks[1]).first().map(|g| (1, g.0)); self.act(Act::PCreate); }

    fn start_check(&mut self) {
        // ответ прошлой проверки, если она ещё идёт, уйдёт в прежнюю ячейку
        self.report = Default::default();
        if self.mode != Mode::Pe { *self.report.lock().unwrap() = Some(check::sample()); return; }
        let (cell, drivers) = (self.report.clone(), self.drivers.clone());
        std::thread::spawn(move || { let r = check::run(&drivers); *cell.lock().unwrap() = Some(r); });
    }

    fn refresh_disks(&mut self) {
        // в показе диски ненастоящие и меняются только в памяти
        if self.mode != Mode::Pe { if self.disks.is_empty() { self.disks = parts::sample(); } } else { self.disks = sys::list_disks(); }
        let rows = self.rows();
        if !rows.iter().any(|r| self.key_of(*r).is_some() && self.key_of(*r) == self.sel) {
            // сам выбирается только однозначный вариант: единственный раздел с Windows или единственное место, где система поместится
            let fits = |r: &&Row| self.target_of(**r).is_some_and(|(d, t)| parts::blocker(&self.disks[d], &t, self.uefi()).is_none());
            let win: Vec<&Row> = rows.iter().filter(|r| matches!(r, Row::Part(d, p) if self.disks[*d].parts[*p].windows)).filter(fits).collect();
            let any: Vec<&Row> = rows.iter().filter(fits).collect();
            let one = if win.len() == 1 { Some(*win[0]) } else if any.len() == 1 { Some(*any[0]) } else { None };
            self.sel = one.and_then(|r| self.key_of(r));
        }
        self.reveal();
    }

    fn uefi(&self) -> bool { self.mode != Mode::Pe || sys::is_uefi() }

    fn rows(&self) -> Vec<Row> {
        let mut v = Vec::new();
        for (i, d) in self.disks.iter().enumerate() {
            v.push(Row::Head(i));
            if d.is_media { continue; }
            let mut r: Vec<(u64, Row)> = d.parts.iter().enumerate().map(|(k, p)| (p.start, Row::Part(i, k))).chain(parts::gaps(d).into_iter().map(|g| (g.0, Row::Gap(i, g.0, g.1)))).collect();
            r.sort_by_key(|x| x.0);
            v.extend(r.into_iter().map(|x| x.1));
        }
        v
    }

    fn key_of(&self, r: Row) -> Option<(u32, u64)> {
        match r { Row::Head(_) => None, Row::Part(d, p) => Some((self.disks[d].num, self.disks[d].parts[p].start)), Row::Gap(d, s, _) => Some((self.disks[d].num, s)) }
    }

    fn target_of(&self, r: Row) -> Option<(usize, Target)> {
        match r {
            Row::Head(_) => None,
            Row::Part(d, p) => { let (n, p) = (self.disks[d].num, &self.disks[d].parts[p]); Some((d, Target::Part { disk: n, start: p.start, len: p.len })) }
            Row::Gap(d, start, len) => Some((d, Target::Free { disk: self.disks[d].num, start, len })),
        }
    }

    fn sel_row(&self) -> Option<Row> { let s = self.sel?; self.rows().into_iter().find(|r| self.key_of(*r) == Some(s)) }

    /// сколько строк видно, если список начинается с top
    fn visible(rows: &[Row], top: usize) -> usize {
        let mut h = 0.0;
        rows.iter().skip(top).take_while(|r| { h += if matches!(r, Row::Head(_)) { HEAD_H } else { ROW_H }; h <= LIST_H }).count()
    }

    /// прокрутить список к выбранной строке
    fn reveal(&mut self) {
        let rows = self.rows();
        self.list_top = self.list_top.min(rows.len().saturating_sub(1));
        let Some(i) = self.sel.and_then(|s| rows.iter().position(|r| self.key_of(*r) == Some(s))) else { return };
        // вместе с первым разделом видно и название диска
        let lead = if i > 0 && matches!(rows[i - 1], Row::Head(_)) { i - 1 } else { i };
        if lead < self.list_top { self.list_top = lead; }
        while i >= self.list_top + Self::visible(&rows, self.list_top) { self.list_top += 1; }
    }

    fn disk_busy(&self) -> bool { self.djob.lock().unwrap().busy }

    /// выполнить подтверждённое действие
    fn run_ask(&mut self) {
        let (Some(ask), Some(row)) = (self.ask, self.sel_row()) else { self.ask = None; return };
        let Some((di, _)) = self.target_of(row) else { return };
        let disk = self.disks[di].num;
        let op = match (ask, row) {
            (Ask::Clean, _) => Op::Clean { disk },
            (Ask::Format, Row::Part(d, p)) => { let p = &self.disks[d].parts[p]; Op::Format { disk, start: p.start, len: p.len } }
            (Ask::Delete, Row::Part(d, p)) => { let p = &self.disks[d].parts[p]; Op::Delete { disk, start: p.start, len: p.len } }
            (Ask::Create, Row::Gap(_, start, len)) => {
                let gb: u64 = self.size.parse().unwrap_or(0);
                if gb == 0 { self.msg = "Напиши размер в гигабайтах".into(); return; }
                Op::Create { disk, start, len, mb: if gb >= len >> 30 { 0 } else { gb * 1024 } }
            }
            _ => { self.ask = None; return }
        };
        self.ask = None;
        self.msg.clear();
        self.want_focus = Some(Act::Next);
        if self.mode != Mode::Pe { parts::pretend(&mut self.disks, &op); self.refresh_disks(); return; }
        let num = match &op { parts::Op::Format { disk, .. } | parts::Op::Delete { disk, .. } | parts::Op::Create { disk, .. } | parts::Op::Clean { disk } => *disk };
        let Some(was) = self.disks.iter().find(|d| d.num == num).cloned() else { return };
        self.djob.lock().unwrap().busy = true;
        let (job, uefi) = (self.djob.clone(), self.uefi());
        std::thread::spawn(move || { let r = parts::run(&op, &was, uefi); *job.lock().unwrap() = DiskJob { busy: false, done: Some(r) }; });
    }

    /// второй экран часто подключён к видеокарте, для которой в среде установки нет драйвера: пробуем взять его из папки Drivers
    /// один экран при запуске: второй может ждать драйвера, поэтому пробуем сами, без кнопки.
    /// Если в прошлый раз компьютер на этом завис, осталась метка, и сами больше не пробуем.
    fn auto_screens(&mut self) {
        self.video_auto = true;
        if self.mode != Mode::Pe || self.mons.len() != 1 { return; }
        self.video.lock().unwrap().0 = true;
        let v = self.video.clone();
        std::thread::spawn(move || {
            let infs: Vec<(PathBuf, bool)> = sys::scan_driver_roots().iter()
                .filter(|d| d.class.eq_ignore_ascii_case("display") && !crate::slim::hung(&d.inf))
                .map(|d| (d.inf.clone(), !d.missing.is_empty())).collect();
            let m = if infs.is_empty() { None } else { Some(load_video(infs)) };
            *v.lock().unwrap() = (false, m);
        });
    }

    fn find_screens(&mut self) {
        if self.mode != Mode::Pe || self.mons.len() > 1 { self.panel_msg = "Экраны обновлены".into(); self.screen_cmd = Some(Cmd::Find); return; }
        if self.video.lock().unwrap().0 { self.panel_msg = "Пробую драйвер видеокарты…".into(); return; }
        if !self.drivers_scanned { self.drivers = sys::scan_driver_roots(); self.drivers_scanned = true; self.load_in_pe(); }
        let infs: Vec<(PathBuf, bool)> = self.drivers.iter().filter(|d| d.class.eq_ignore_ascii_case("display")).map(|d| (d.inf.clone(), !d.missing.is_empty())).collect();
        if infs.is_empty() { self.panel_msg = "Нет драйвера видеокарты в папке Drivers".into(); self.screen_cmd = Some(Cmd::Find); return; }
        self.panel_msg = "Пробую драйвер видеокарты…".into();
        self.video.lock().unwrap().0 = true;
        let v = self.video.clone();
        std::thread::spawn(move || { let m = load_video(infs); *v.lock().unwrap() = (false, Some(m)); });
    }

    /// драйверы контроллеров дисков и сети нужны уже в среде установки
    fn load_in_pe(&mut self) {
        if self.mode != Mode::Pe { return; }
        let todo: Vec<PathBuf> = self.drivers.iter().filter(|d| sys::should_load_in_pe(&d.class)).map(|d| d.inf.clone()).collect();
        for d in self.drivers.iter_mut() {
            d.load = if sys::should_load_in_pe(&d.class) { LoadState::Loading } else { LoadState::Skipped };
        }
        let shared = self.pe_load.clone();
        std::thread::spawn(move || {
            for inf in todo {
                let ok = sys::drvload(&inf);
                shared.lock().unwrap().push((inf, if ok { LoadState::Loaded } else { LoadState::Failed }));
            }
        });
    }

    fn start_install(&mut self) {
        let Some((di, target)) = self.sel_row().and_then(|r| self.target_of(r)) else { self.enter(Screen::Disk); return };
        let plan = sys::Plan {
            target,
            disk: self.disks[di].clone(),
            user: self.fields[0].trim().to_string(),
            pass: self.fields[1].clone(),
            pc: self.fields[2].trim().to_uppercase(),
            drivers: self.drivers.iter().filter(|x| x.checked).map(|x| x.inf.clone()).collect(),
            demo: self.mode != Mode::Pe,
            choices: self.choices(),
        };
        *self.prog.lock().unwrap() = Progress::default();
        let p = self.prog.clone();
        std::thread::spawn(move || sys::install(plan, p));
        self.enter(Screen::Installing);
    }

    /// выбор с экранов «Программы» и «Оформление» для первого входа (choices.txt)
    fn choices(&self) -> String {
        let apps: Vec<&str> = APPS.iter().zip(self.apps.iter()).filter(|(_, on)| **on).map(|(a, _)| a.1).collect();
        let on: Vec<&str> = EXTRAS.iter().zip(self.extras).filter(|(_, on)| *on).map(|(e, _)| e.0).collect();
        let pack = self.pack.map(|i| more::PACKS[i].1).unwrap_or("");
        format!("apps={}\ntheme={}\nwall={}\navatar={}\nrotate={}\npack={pack}\non={}\n", apps.join(","), ["auto", "light", "dark"][self.theme as usize],
                WALLS[self.wall], if self.avatar == 0 { "astolfo" } else { "mimi" }, if self.rotate { 1 } else { 0 }, on.join(","))
    }

    fn start_post(&mut self) {
        let steps = sys::post_steps(&self.post_dir);
        let p = self.prog.clone();
        let dir = self.post_dir.clone();
        let demo = !sys::real_post(&dir);
        let steps = if demo {
            ["Ставлю Visual C++ и DirectX", "Ставлю Firefox", "Ставлю 7-Zip", "Включаю максимальную производительность", "Навожу красоту"]
                .iter().map(|l| sys::PostStep { label: l.to_string(), cmd: String::new() }).collect()
        } else { steps };
        std::thread::spawn(move || sys::run_post(steps, dir, demo, p));
    }

    pub fn act(&mut self, a: Act) {
        match a {
            Act::Screens => { self.panel = true; self.panel_msg.clear(); self.want_focus = Some(Act::ScreensOk); }
            Act::ScreensOk => { self.panel = false; self.focus = 0; self.want_focus = Self::first_focus(self.screen); }
            Act::Mon(i) => { self.panel_msg.clear(); self.move_to(i); }
            Act::Res(i) => {
                let Some(m) = self.mons.get(self.mon) else { return };
                let Some(&(w, h)) = m.modes.get(i) else { return };
                if (w as i32, h as i32) == (m.w, m.h) { return; }
                self.panel_msg.clear();
                self.trial = Some((Instant::now(), m.dev.clone(), m.w as u32, m.h as u32));
                self.want_focus = Some(Act::UndoRes);
                self.screen_cmd = Some(Cmd::Mode(m.dev.clone(), w, h));
            }
            Act::KeepRes => { self.trial = None; self.want_focus = Some(Act::ScreensOk); }
            Act::UndoRes => { if let Some((_, d, w, h)) = self.trial.take() { self.screen_cmd = Some(Cmd::Mode(d, w, h)); } self.want_focus = Some(Act::ScreensOk); }
            Act::FindMon => {
                self.find_screens();
            }
            Act::Next => self.next(),
            Act::Recheck => self.start_check(),
            Act::Back => self.back(),
            Act::Sound => {
                self.sound = !self.sound;
                if !self.sound { crate::audio::stop(); }
            }
            Act::AddDriver => {
                if let Some(dir) = crate::pick_inf_folder() {
                    let mut v = sys::scan_folder(&dir);
                    v.retain(|n| !self.drivers.iter().any(|d| d.inf == n.inf));
                    let n = v.len();
                    if self.mode == Mode::Pe {
                        let todo: Vec<PathBuf> = v.iter().filter(|d| sys::should_load_in_pe(&d.class)).map(|d| d.inf.clone()).collect();
                        for d in v.iter_mut() {
                            d.load = if sys::should_load_in_pe(&d.class) { LoadState::Loading } else { LoadState::Skipped };
                        }
                        let shared = self.pe_load.clone();
                        std::thread::spawn(move || for inf in todo {
                            let ok = sys::drvload(&inf);
                            shared.lock().unwrap().push((inf, if ok { LoadState::Loaded } else { LoadState::Failed }));
                        });
                    }
                    self.drivers.extend(v);
                    self.msg = if n == 0 { "В этой папке нет .inf-драйверов".into() } else { format!("Добавлено драйверов: {n}") };
                }
            }
            Act::Driver(i) => {
                if let Some(d) = self.drivers.get_mut(i) { d.checked = !d.checked; }
            }
            Act::Row(i) => if !self.disk_busy() {
                if let Some(k) = self.rows().get(i).and_then(|r| self.key_of(*r)) { self.sel = Some(k); self.msg.clear(); }
            }
            Act::PFormat | Act::PDelete | Act::PCreate | Act::PClean => if !self.disk_busy() && self.sel_row().is_some() {
                self.msg.clear();
                let k = match a { Act::PFormat => Ask::Format, Act::PDelete => Ask::Delete, Act::PCreate => Ask::Create, _ => Ask::Clean };
                if let (Ask::Create, Some(Row::Gap(_, _, len))) = (k, self.sel_row()) { self.size = (len >> 30).to_string(); }
                self.ask = Some(k);
                // стирание не подтвердить случайным Enter
                self.want_focus = Some(if k == Ask::Create { Act::AskYes } else { Act::AskNo });
            }
            Act::AskYes => self.run_ask(),
            Act::AskNo => { self.ask = None; self.msg.clear(); self.want_focus = Some(Act::Next); }
            Act::SizeAll => if let Some(Row::Gap(_, _, len)) = self.sel_row() { self.size = (len >> 30).to_string(); }
            Act::Refresh => if !self.disk_busy() { self.refresh_disks() },
            Act::Field(i) => self.field = i,
            Act::Install => self.start_install(),
            Act::Reboot => {
                // во время спасения файлов или правки реестра перезагрузка оборвала бы работу на середине
                if self.screen == Screen::Repair && self.rstate.lock().unwrap().busy.is_some() { self.msg = "Подожди, работа ещё идёт".into(); } else { self.msg.clear(); self.reboot(); }
            }
            Act::PowerOff => {
                // в среде установки окно не закрываем: выход из него сам по себе означает перезагрузку
                if self.mode == Mode::Pe { self.bye = false; self.msg = "Выключаю компьютер…".into(); let _ = sys::run_quiet("wpeutil.exe", &["shutdown"]); }
                else { self.quit = true; }
            }
            Act::Stay => { self.bye = false; self.focus = 0; self.want_focus = Self::first_focus(self.screen); }
            Act::Retry => self.enter(Screen::Disk),
            Act::Close => self.quit = true,
            Act::Layout => crate::next_layout(),
            Act::App(i) => { if let Some(a) = self.apps.get_mut(i) { *a = !*a; } }
            // своя тема или обои — уже не готовый набор
            Act::Theme(t) => { self.theme = t; self.pack = None; }
            Act::Wall(i) => { self.wall = i; self.pack = None; }
            Act::Avatar(i) => self.avatar = i,
            Act::Rotate => { self.rotate = !self.rotate; self.pack = None; }
            Act::Pack(i) => self.pick_pack(i),
            Act::Extra(i) => self.extras[i] = !self.extras[i],
            Act::Report => self.save_report(),
            Act::Net(_) | Act::NetPw | Act::Peek | Act::NetGo | Act::NetSkip => self.net_act(a),
            Act::Repair => self.enter(Screen::Repair),
            Act::RShell | Act::RReset | Act::RRescue | Act::RBoot | Act::RReport => {
                if let Some(inst) = self.repair.clone() {
                    if self.rstate.lock().unwrap().busy.is_none() {
                        let job = match a { Act::RShell => sys::RepairJob::Shell(!inst.shell_on), Act::RReset => sys::RepairJob::Reset, Act::RBoot => sys::RepairJob::Boot, Act::RReport => sys::RepairJob::Report, _ => sys::RepairJob::Rescue };
                        sys::repair(inst, job, self.real_repair(), self.rstate.clone());
                    }
                }
            }
        }
    }

    fn real_repair(&self) -> bool { self.mode == Mode::Pe || std::env::var("MIMI_REPAIR_DRIVE").is_ok() }

    fn reboot(&mut self) {
        if self.mode == Mode::Pe {
            let _ = sys::run_quiet("wpeutil.exe", &["reboot"]);
        }
        self.quit = true;
    }

    fn next(&mut self) {
        match self.screen {
            Screen::Disk => {
                if self.disk_busy() { return; }
                let Some((d, t)) = self.sel_row().and_then(|r| self.target_of(r)) else { self.msg = "Выбери раздел или свободное место".into(); return };
                if let Some(b) = parts::blocker(&self.disks[d], &t, self.uefi()) { self.msg = b; return; }
                self.enter(Screen::Account);
            }
            Screen::Account => {
                if let Err(e) = sys::valid_user(&self.fields[0]) { self.msg = e.into(); return; }
                let pc = self.fields[2].trim().to_uppercase();
                if let Err(e) = sys::valid_pc(&pc) { self.msg = e.into(); return; }
                if self.fields[0].trim().to_uppercase() == pc { self.msg = "Имя пользователя и имя компьютера должны отличаться".into(); return; }
                self.enter(Screen::Apps);
            }
            Screen::Confirm => self.start_install(),
            Screen::Done | Screen::PostDone => self.act(if self.mode == Mode::FirstLogon { Act::Close } else { Act::Reboot }),
            s => {
                if let Some(i) = ORDER.iter().position(|x| *x == s) {
                    if i + 1 < ORDER.len() - 1 { self.enter(ORDER[i + 1]); }
                }
            }
        }
    }

    /// выйти можно, пока ничего не пишется на диск
    fn can_leave(&self) -> bool {
        !matches!(self.screen, Screen::Installing | Screen::Post | Screen::PostDone | Screen::Wifi) && !self.disk_busy() && self.rstate.lock().unwrap().busy.is_none()
    }

    fn back(&mut self) {
        if self.disk_busy() { return; }
        if self.screen == Screen::Repair {
            if self.rstate.lock().unwrap().busy.is_none() { self.enter(Screen::Welcome); }
            return;
        }
        if let Some(i) = ORDER.iter().position(|x| *x == self.screen) {
            if i > 0 && self.screen != Screen::Installing { self.enter(ORDER[i - 1]); }
        }
    }

    // ------------------------------------------------------------ ввод

    pub fn click(&mut self, x: f32, y: f32) {
        // клик по карточке во время печати: показать текст целиком
        if !self.panel && !self.typing_done() && x >= CX0 && x <= CX1 && y >= CY0 && y <= CY0 + 230.0 {
            self.skip_typing = true;
        }
        let hit = self.hits.iter().rev().find(|h| x >= h.0 && x <= h.0 + h.2 && y >= h.1 && y <= h.1 + h.3).map(|h| h.4);
        if let Some(a) = hit {
            if let Some(i) = self.focusables.iter().position(|f| *f == a) { self.focus = i; }
            self.act(a);
        }
    }

    pub fn wheel(&mut self, delta: i32) {
        if self.panel { return; }
        if self.screen == Screen::Wifi { self.net_wheel(delta); }
        if self.screen == Screen::Disk && self.ask.is_none() {
            let rows = self.rows();
            if delta < 0 && self.list_top + Self::visible(&rows, self.list_top) < rows.len() { self.list_top += 1; }
            if delta > 0 && self.list_top > 0 { self.list_top -= 1; }
        }
        if self.screen == Screen::Drivers {
            if delta < 0 && self.drv_scroll + 4 < self.drivers.len() { self.drv_scroll += 1; }
            if delta > 0 && self.drv_scroll > 0 { self.drv_scroll -= 1; }
        }
    }

    pub fn key(&mut self, vk: u16, shift: bool) {
        const TAB: u16 = 0x09; const ENTER: u16 = 0x0D; const ESC: u16 = 0x1B; const SPACE: u16 = 0x20;
        const UP: u16 = 0x26; const DOWN: u16 = 0x28; const F10: u16 = 0x79;
        if vk == F10 && shift { crate::open_cmd(); return; }
        let n = self.focusables.len();
        // F8 — на следующий экран с любого шага, даже если окна установщика не видно
        if vk == 0x77 && self.mons.len() > 1 { self.move_to((self.mon + 1) % self.mons.len()); return; }
        if self.panel {
            match vk {
                TAB if n > 0 => self.focus = if shift { (self.focus + n - 1) % n } else { (self.focus + 1) % n },
                ENTER | SPACE => if let Some(a) = self.focusables.get(self.focus).copied() { self.act(a); },
                ESC => self.act(if self.trial.is_some() { Act::UndoRes } else { Act::ScreensOk }),
                0x25 if self.mon > 0 => self.move_to(self.mon - 1),
                0x27 => self.move_to(self.mon + 1),
                _ => {}
            }
            return;
        }
        if self.bye {
            match vk {
                TAB if n > 0 => self.focus = if shift { (self.focus + n - 1) % n } else { (self.focus + 1) % n },
                ENTER | SPACE => if let Some(a) = self.focusables.get(self.focus).copied() { self.act(a); },
                ESC => self.act(Act::Stay),
                _ => {}
            }
            return;
        }
        if self.ask.is_some() {
            match vk {
                TAB if n > 0 => self.focus = if shift { (self.focus + n - 1) % n } else { (self.focus + 1) % n },
                ENTER | SPACE => if let Some(a) = self.focusables.get(self.focus).copied() { self.act(a); },
                ESC => self.act(Act::AskNo),
                0x08 => { self.size.pop(); self.msg.clear(); }
                _ => {}
            }
            return;
        }
        match vk {
            TAB if n > 0 => {
                self.focus = if shift { (self.focus + n - 1) % n } else { (self.focus + 1) % n };
                if let Act::Field(i) = self.focusables[self.focus] { self.field = i; }
            }
            ENTER => {
                if !self.typing_done() { self.skip_typing = true; }
                match self.focusables.get(self.focus).copied() {
                    Some(Act::NetPw) => self.act(Act::NetGo),
                    Some(Act::Field(_)) | None => self.next(),
                    Some(Act::Row(i)) if self.rows().get(i).and_then(|r| self.key_of(*r)) == self.sel => self.next(),
                    Some(a) => self.act(a),
                }
            }
            SPACE => {
                if let Some(a @ (Act::Driver(_) | Act::Row(_) | Act::PFormat | Act::PDelete | Act::PCreate | Act::PClean | Act::Sound | Act::RShell | Act::RReset | Act::RRescue | Act::RBoot | Act::RReport | Act::Pack(_) | Act::Extra(_) | Act::Peek | Act::App(_) | Act::Theme(_) | Act::Wall(_) | Act::Avatar(_) | Act::Rotate)) = self.focusables.get(self.focus).copied() { self.act(a); }
            }
            UP | DOWN if self.screen == Screen::Disk && !self.disk_busy() => {
                let rows = self.rows();
                let can: Vec<usize> = (0..rows.len()).filter(|i| self.key_of(rows[*i]).is_some()).collect();
                let cur = can.iter().position(|i| self.key_of(rows[*i]) == self.sel);
                let to = match cur { None => 0, Some(k) if vk == UP => k.saturating_sub(1), Some(k) => (k + 1).min(can.len().saturating_sub(1)) };
                if let Some(&i) = can.get(to) { self.sel = self.key_of(rows[i]); self.msg.clear(); self.reveal(); self.want_focus = Some(Act::Row(i)); }
            }
            ESC => if self.can_leave() { self.bye = true; self.msg.clear(); self.want_focus = Some(Act::PowerOff); },
            0x08 => self.backspace(),
            _ => {}
        }
    }

    /// стереть последний символ поля (Backspace приходит как клавиша, а не как символ)
    fn backspace(&mut self) {
        if self.screen == Screen::Wifi { self.net.pw.pop(); self.net.touched = Instant::now(); self.net.msg.clear(); }
        if self.screen != Screen::Account { return; }
        self.fields[self.field].pop();
        self.msg.clear();
    }

    pub fn char(&mut self, c: char) {
        if self.ask == Some(Ask::Create) && c.is_ascii_digit() && !self.panel { if self.size.len() < 6 { self.size.push(c); } self.msg.clear(); return; }
        if self.screen == Screen::Wifi && !self.panel { self.net_char(c); return; }
        if self.panel || self.bye || self.screen != Screen::Account { return; }
        let f = &mut self.fields[self.field];
        match c {
            c if !c.is_control() => {
                let max = if self.field == 2 { 15 } else { 32 };
                if f.chars().count() < max { f.push(c); }
            }
            _ => {}
        }
        self.msg.clear();
    }

    // ------------------------------------------------------------ состояние

    fn typing_done(&self) -> bool {
        self.skip_typing || self.typed_chars() >= line(self.screen).text.chars().count()
    }

    fn typed_chars(&self) -> usize {
        let l = line(self.screen);
        let total = l.text.chars().count();
        if self.skip_typing { return total; }
        let dur = if self.sound { crate::audio::duration(l.key).unwrap_or(0.0) } else { 0.0 };
        let cps = if dur > 0.5 { total as f32 / (dur * 0.92) } else { 42.0 };
        ((self.t0.elapsed().as_secs_f32() - 0.15).max(0.0) * cps) as usize
    }

    pub fn tick(&mut self) {
        // не подтвердили новое разрешение — значит, экран его не показывает
        if self.trial.as_ref().is_some_and(|t| t.0.elapsed().as_secs() >= 12) { self.act(Act::UndoRes); }
        if self.sound && crate::audio::poll() && !self.skip_typing {
            self.t0 = Instant::now();
        }
        // драйверы, загруженные в среду установки
        let upd: Vec<_> = std::mem::take(&mut *self.pe_load.lock().unwrap());
        for (inf, st) in upd {
            if let Some(d) = self.drivers.iter_mut().find(|d| d.inf == inf) { d.load = st; }
        }
        let done = self.djob.lock().unwrap().done.take();
        if let Some(r) = done { self.refresh_disks(); self.msg = r.err().map(|e| e.lines().next().unwrap_or("").to_string()).unwrap_or_default(); }
        if !self.video_auto && !self.mons.is_empty() { self.auto_screens(); }
        let video = self.video.lock().unwrap().1.take();
        if let Some(m) = video { self.panel_msg = m; self.screen_cmd = Some(Cmd::Find); }
        let p = self.prog.lock().unwrap().clone();
        match self.screen {
            Screen::Installing if p.error.is_some() => { self.msg = p.error.clone().unwrap(); let m = self.msg.clone(); self.enter(Screen::Error); self.msg = m; }
            Screen::Installing if p.done => self.enter(Screen::Done),
            Screen::Post if p.done => self.enter(Screen::PostDone),
            Screen::Post if p.ask_net && !p.net_done => self.enter(Screen::Wifi),
            Screen::Wifi => self.net_tick(),
            Screen::Done => {
                // о невставших драйверах надо успеть прочитать: сами не перезагружаемся
                if p.failed.is_empty() && self.done_at.map(|t| t.elapsed().as_secs() >= 15).unwrap_or(false) { self.reboot(); }
            }
            Screen::PostDone => {
                if p.failed.is_empty() && self.done_at.map(|t| t.elapsed().as_secs() >= 25).unwrap_or(false) { self.quit = true; }
            }
            _ => {}
        }
    }

    /// Пора ли рисовать кадр. Пока ставится система, Mimi двигается вдвое реже: процессор нужнее распаковке
    pub fn due(&self) -> bool {
        self.quit || self.screen_cmd.is_some() || !matches!(self.screen, Screen::Installing | Screen::Post) || !self.typing_done() || self.imgs.at.elapsed().as_millis() >= 55
    }

    // ------------------------------------------------------------ отрисовка

    fn hit(&mut self, x: f32, y: f32, w: f32, h: f32, a: Act) {
        self.hits.push((x, y, w, h, a));
        if !self.focusables.contains(&a) { self.focusables.push(a); }
    }

    fn focused(&self, a: Act) -> bool {
        self.in_focus == Some(a)
    }

    fn button(&mut self, c: &mut Canvas, x: f32, y: f32, label: &str, primary: bool, a: Act) -> f32 {
        let w = c.text_width(&self.fonts.semibold, 19.0, label) + 56.0;
        let h = 50.0;
        let (bg, fg) = match (primary, a) {
            // пока меняется разметка, кнопки не отвечают
            _ if self.screen == Screen::Disk && !self.panel && self.disk_busy() => (WELL, MUTED),
            (true, Act::Install) | (false, Act::AskYes) => (DANGER, CARD),
            (true, _) => (ACCENT, CARD),
            (false, _) => (CHIP, ACCENT),
        };
        if self.focused(a) {
            c.rrect_stroke(x - 4.0, y - 4.0, w + 8.0, h + 8.0, 29.0, 2.0, ACCENT);
        }
        c.rrect(x, y, w, h, 25.0, bg);
        c.text_center(&self.fonts.semibold, 19.0, x + w / 2.0, y + 32.0, fg, label);
        self.hit(x, y, w, h, a);
        w
    }

    pub fn draw(&mut self, c: &mut Canvas) {
        self.hits.clear();
        let prev_focus = self.focusables.get(self.focus).copied();
        self.focusables.clear();
        self.in_focus = self.want_focus.or(prev_focus);
        let t = self.start.elapsed().as_secs_f32();
        c.clear(BG);
        // фон вне логической области тоже заливаем
        let f = self.fonts;

        // шапка
        let w = c.text(&f.extrabold, 26.0, 56.0, 64.0, INK, "MimiOS");
        let sub = if self.mode == Mode::FirstLogon { "первый запуск" } else { "установка Windows 10 Lite" };
        c.text(&f.medium, 17.0, 56.0 + w + 12.0, 63.0, MUTED, sub);
        if let Some(i) = ORDER.iter().position(|x| *x == self.screen) {
            for k in 0..ORDER.len() {
                let x = 1224.0 - (ORDER.len() - k) as f32 * 54.0 + 12.0;
                c.rrect(x, 52.0, 42.0, 8.0, 4.0, if k <= i { ACCENT } else { OFF });
            }
        }

        // какой экран: щелчок открывает выбор
        {
            let label = if self.mons.len() > 1 { format!("Экран {} из {}", self.mon + 1, self.mons.len()) } else { "Экран".to_string() };
            let w = c.text_width(&f.semibold, 15.0, &label) + 54.0;
            if self.focused(Act::Screens) { c.rrect_stroke(CX0 - 3.0, 37.0, w + 6.0, 40.0, 20.0, 2.0, ACCENT); }
            c.rrect(CX0, 40.0, w, 34.0, 17.0, CHIP);
            c.rrect_stroke(CX0 + 16.0, 49.0, 18.0, 12.0, 3.0, 1.8, ACCENT);
            c.rrect(CX0 + 21.0, 63.5, 8.0, 2.0, 1.0, ACCENT);
            c.text(&f.semibold, 15.0, CX0 + 42.0, 62.0, ACCENT, &label);
            self.hits.push((CX0, 40.0, w, 34.0, Act::Screens));
        }

        // Mimi
        let fc = face(self.screen);
        let (fh, cut) = FACE_H[fc as usize];
        // Mimi выглядывает из розовой карточки, которая уходит за нижний край
        // на экранах 4:3 под разметкой остаётся поле: Mimi стоит на нижнем крае окна, а не висит над ним
        let low = c.oy / c.s;
        c.rrect(56.0, 206.0 + low, 420.0, LH - 206.0 + 60.0, 32.0, HERO);
        let talking = !self.typing_done() && t > 0.2;
        let dt = self.imgs.at.elapsed().as_secs_f32();
        self.imgs.at = Instant::now();
        if self.imgs.last != Some(fc) { self.imgs.last = Some(fc); self.imgs.changed = Instant::now(); self.imgs.life.bump(1.0); }
        let since = self.imgs.changed.elapsed().as_secs_f32();
        let (hx, hy) = (290.0, LH + low - fh * 0.82);
        let (dx, dy) = (self.mouse.0 - hx, self.mouse.1 - hy);
        let on = self.mouse.0 > -200.0 && self.mouse.0 < LW + 200.0;
        let inp = Input {
            look: on.then(|| ((dx / 420.0).clamp(-1.0, 1.0), (dy / 320.0).clamp(-1.0, 1.0))),
            talk: talking,
            joy: match fc { Face::Happy => 1.0, Face::Hello => 0.6, Face::Work => 0.35, Face::Oops => 0.1 },
            wave: matches!(fc, Face::Hello | Face::Happy) && since < 2.4,
            ..Default::default()
        };
        let motion = self.imgs.life.step(dt, &inp);
        // новая поза упруго встаёт на место
        let e = if since < 0.6 { (-since * 8.0).exp() * (since * 22.0).cos() * 0.06 } else { 0.0 };
        if let Some(d) = self.imgs.dolls.iter_mut().find(|d| d.kind == kind(fc)) {
            d.prepare(fh * c.s);
            let lw = d.size().0 * fh / 500.0;
            // поясной арт выходит из-за нижнего края
            let feet = low + if cut { LH + 14.0 } else { LH - 36.0 };
            if !cut { c.rrect(290.0 - lw * 0.3, LH + low - 50.0, lw * 0.6, 14.0, 7.0, Rgba(74, 47, 40, 40)); }
            c.doll(d, 290.0, feet, fh, (1.0 + e * 0.7, 1.0 - e), &motion);
        }

        // карточка
        let y1 = if tall(self.screen) { DISK_Y1 } else { CY1 };
        c.soft_shadow(CX0, CY0, CX1 - CX0, y1 - CY0, 32.0, 22.0, 34);
        c.rrect(CX0, CY0, CX1 - CX0, y1 - CY0, 32.0, CARD);
        let (t1, t2) = title(self.screen);
        let f = self.fonts;
        c.text(&f.extrabold, 32.0, CX0 + 48.0, CY0 + 66.0, INK, t1);
        c.text(&f.semibold, 20.0, CX0 + 48.0, CY0 + 100.0, ACCENT, t2);

        // реплика Mimi, печатается под голос
        let l = line(self.screen);
        let shown = self.typed_chars();
        let lines = c.wrap(&f.medium, 22.0, l.text, CX1 - CX0 - 96.0);
        let mut y = CY0 + 146.0;
        let mut used = 0;
        for ln in &lines {
            let n = ln.chars().count();
            let take = shown.saturating_sub(used).min(n);
            let part: String = ln.chars().take(take).collect();
            c.text(&f.medium, 22.0, CX0 + 48.0, y, Rgba::rgb(82, 60, 53), &part);
            used += n + 1;
            y += 31.0;
        }
        let body_y = CY0 + 146.0 + lines.len() as f32 * 31.0 + 6.0;

        match self.screen {
            Screen::Welcome => self.draw_welcome(c),
            Screen::Drivers => self.draw_drivers(c, body_y),
            Screen::Check => self.draw_check(c, body_y),
            Screen::Disk => self.draw_disks(c, body_y),
            Screen::Account => self.draw_account(c, body_y),
            Screen::Apps => self.draw_apps(c, body_y),
            Screen::Repair => self.draw_repair(c, body_y),
            Screen::Look => self.draw_look(c, body_y),
            Screen::Extras => self.draw_extras(c, body_y),
            Screen::Wifi => self.draw_wifi(c, body_y),
            Screen::Confirm => self.draw_confirm(c, body_y),
            Screen::Installing | Screen::Post => self.draw_progress(c, body_y),
            Screen::Done | Screen::PostDone => self.draw_done(c, body_y),
            Screen::Error => self.draw_error(c, body_y),
        }

        // последним в очереди Tab: первым в фокусе остаётся содержимое шага
        self.focusables.push(Act::Screens);

        // сообщение под карточкой
        if !self.msg.is_empty() && !matches!(self.screen, Screen::Error | Screen::Disk) {
            let m = self.msg.clone();
            let y = if tall(self.screen) { DISK_Y1 + 6.0 } else { CY1 + 24.0 };
            let tw = c.text_width(&self.fonts.semibold, 16.0, &m);
            c.rrect(CX0, y, tw + 36.0, 36.0, 18.0, CHIP);
            c.text(&self.fonts.semibold, 16.0, CX0 + 18.0, y + 24.0, ACCENT, &m);
        }
        // подсказка
        if self.mode != Mode::FirstLogon {
            let hint = if self.can_leave() { "Esc — выйти · Shift+F10 — командная строка" } else { "Shift+F10 — командная строка" };
            let w = c.text_width(&self.fonts.medium, 14.0, hint);
            c.text(&self.fonts.medium, 14.0, CX1 - w, LH + low - 20.0, MUTED, hint);
        }

        if self.ask.is_some() { self.draw_ask(c); }
        if self.bye { self.draw_bye(c); }
        if self.panel { self.draw_screens(c); }

        if let Some(pf) = self.want_focus.take().or(prev_focus) {
            if let Some(i) = self.focusables.iter().position(|a| *a == pf) { self.focus = i; }
        }
        if self.focus >= self.focusables.len() { self.focus = 0; }
    }

    /// выбор экрана и разрешения поверх текущего шага
    fn draw_screens(&mut self, c: &mut Canvas) {
        self.hits.clear();
        self.focusables.clear();
        let f = self.fonts;
        let (w, h) = (820.0, 530.0);
        let (x, y) = ((LW - w) / 2.0, (LH - h) / 2.0);
        c.rrect(-2000.0, -2000.0, LW + 4000.0, LH + 4000.0, 0.0, Rgba(51, 33, 28, 110));
        c.soft_shadow(x, y, w, h, 32.0, 26.0, 60);
        c.rrect(x, y, w, h, 32.0, CARD);
        let many = self.mons.len() > 1;
        c.text(&f.extrabold, 28.0, x + 44.0, y + 58.0, INK, if many { "Где показывать установку?" } else { "Экран" });
        let sub = if many { "Щёлкни по экрану, и установщик переедет туда. Клавиша F8 делает то же самое." } else { "Сейчас виден один экран. Подключи второй и нажми «Найти экраны»." };
        c.text(&f.medium, 16.0, x + 44.0, y + 86.0, MUTED, sub);
        // экраны так, как они стоят на столе
        let area = (x + 44.0, y + 108.0, w - 88.0, 190.0);
        c.rrect(area.0, area.1, area.2, area.3, 22.0, BG);
        let mons = self.mons.clone();
        if !mons.is_empty() {
            let (l, t) = (mons.iter().map(|m| m.x).min().unwrap(), mons.iter().map(|m| m.y).min().unwrap());
            let (r, b) = (mons.iter().map(|m| m.x + m.w).max().unwrap(), mons.iter().map(|m| m.y + m.h).max().unwrap());
            let k = ((area.2 - 60.0) / (r - l) as f32).min((area.3 - 40.0) / (b - t) as f32);
            let (ox, oy) = (area.0 + (area.2 - (r - l) as f32 * k) / 2.0, area.1 + (area.3 - (b - t) as f32 * k) / 2.0);
            for (i, m) in mons.iter().enumerate() {
                let (mx, my, mw, mh) = (ox + (m.x - l) as f32 * k + 4.0, oy + (m.y - t) as f32 * k + 4.0, m.w as f32 * k - 8.0, m.h as f32 * k - 8.0);
                let on = i == self.mon;
                let a = Act::Mon(i);
                if self.focused(a) { c.rrect_stroke(mx - 4.0, my - 4.0, mw + 8.0, mh + 8.0, 18.0, 2.0, ACCENT); }
                c.rrect(mx, my, mw, mh, 14.0, if on { ACCENT } else { CARD });
                if !on { c.rrect_stroke(mx, my, mw, mh, 14.0, 1.5, LINE); }
                let named = !m.name.is_empty() && mw > 150.0;
                let (cx, cy) = (mx + mw / 2.0, my + mh / 2.0 - if named { 9.0 } else { 0.0 });
                c.text_center(&f.extrabold, 34.0, cx, cy + 2.0, if on { CARD } else { INK }, &(i + 1).to_string());
                c.text_center(&f.semibold, 14.0, cx, cy + 25.0, if on { CARD } else { MUTED }, &format!("{} × {}", m.w, m.h));
                if named { c.text_center(&f.medium, 13.0, cx, cy + 44.0, if on { CARD } else { MUTED }, &c.ellipsize(&f.medium, 13.0, &m.name, mw - 16.0)); }
                self.hit(mx, my, mw, mh, a);
            }
        }
        // разрешение выбранного экрана
        let (ry, by) = (y + 326.0, y + h - 82.0);
        if let Some((at, ..)) = &self.trial {
            let left = 12u64.saturating_sub(at.elapsed().as_secs());
            c.text(&f.semibold, 17.0, x + 44.0, ry + 8.0, INK, "Всё хорошо видно?");
            c.text(&f.medium, 15.0, x + 44.0, ry + 32.0, MUTED, &format!("Если не ответить, прежнее разрешение вернётся через {left} с"));
            let bw = self.button(c, x + 44.0, by, "Оставить", true, Act::KeepRes);
            self.button(c, x + 44.0 + bw + 14.0, by, "Вернуть", false, Act::UndoRes);
            return;
        }
        if let Some(m) = mons.get(self.mon) {
            c.text(&f.semibold, 15.0, x + 44.0, ry + 4.0, INK, "Разрешение");
            let (mut rx, mut yy) = (x + 44.0, ry + 16.0);
            for (i, (rw, rh)) in m.modes.iter().enumerate() {
                let label = format!("{rw} × {rh}");
                let tw = c.text_width(&f.semibold, 14.0, &label) + 28.0;
                if rx + tw > x + w - 44.0 { rx = x + 44.0; yy += 40.0; }
                let on = (*rw as i32, *rh as i32) == (m.w, m.h);
                let a = Act::Res(i);
                if self.focused(a) { c.rrect_stroke(rx - 3.0, yy - 3.0, tw + 6.0, 38.0, 19.0, 2.0, ACCENT); }
                c.rrect(rx, yy, tw, 32.0, 16.0, if on { ACCENT } else { BG });
                c.text(&f.semibold, 14.0, rx + 14.0, yy + 21.0, if on { CARD } else { INK }, &label);
                self.hit(rx, yy, tw, 32.0, a);
                rx += tw + 8.0;
            }
        }
        let bw = self.button(c, x + 44.0, by, "Готово", true, Act::ScreensOk);
        if crate::live(self.mode) { self.button(c, x + 44.0 + bw + 14.0, by, "Найти экраны", false, Act::FindMon); }
        if !self.panel_msg.is_empty() {
            let m = self.panel_msg.clone();
            let tw = c.text_width(&f.medium, 15.0, &m);
            c.text(&f.medium, 15.0, x + w - 44.0 - tw, by + 31.0, MUTED, &m);
        }
    }

    fn draw_welcome(&mut self, c: &mut Canvas) {
        for (i, t) in ["Проверю компьютер: диски, память, питание и сеть", "Спрошу, куда ставить. Без твоего согласия ничего не сотру", "Поставлю систему, программы и оформление"].iter().enumerate() {
            let y = CY0 + 183.0 + i as f32 * 56.0;
            c.rrect(CX0 + 48.0, y, CX1 - CX0 - 96.0, 48.0, 14.0, WELL);
            c.circle(CX0 + 76.0, y + 24.0, 13.0, CHIP);
            c.text_center(&self.fonts.bold, 15.0, CX0 + 76.0, y + 29.0, ACCENT, &(i + 1).to_string());
            c.text(&self.fonts.semibold, 16.0, CX0 + 104.0, y + 29.5, INK, t);
        }
        let y = CY1 - 86.0;
        let w = self.button(c, CX0 + 48.0, y, "Начнём", true, Act::Next);
        let label = if self.sound { "Звук включён" } else { "Без звука" };
        self.button(c, CX0 + 48.0 + w + 14.0, y, label, false, Act::Sound);
        // починка уже установленной системы: тихая ссылка справа
        let t = "Починить MimiOS";
        let f = self.fonts;
        let tw = c.text_width(&f.semibold, 16.0, t);
        let (lx, ly) = (CX1 - 48.0 - tw, y + 32.0);
        if self.focused(Act::Repair) { c.rrect_stroke(lx - 10.0, y + 6.0, tw + 20.0, 38.0, 19.0, 2.0, ACCENT); }
        c.text(&f.semibold, 16.0, lx, ly, MUTED, t);
        c.rrect(lx, ly + 5.0, tw, 1.2, 0.6, FAINT);
        self.hit(lx - 10.0, y + 6.0, tw + 20.0, 38.0, Act::Repair);
    }

    fn draw_repair(&mut self, c: &mut Canvas, y0: f32) {
        let f = self.fonts;
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        let st = self.rstate.lock().unwrap().clone();
        if st.refresh {
            self.rstate.lock().unwrap().refresh = false;
            self.repair = sys::find_installed(self.real_repair());
        }
        match self.repair.clone() {
            None => {
                c.rrect(x, y0, w, 84.0, 16.0, WELL);
                c.text(&f.semibold, 17.0, x + 20.0, y0 + 36.0, INK, "Установленная MimiOS не найдена");
                c.text(&f.medium, 15.0, x + 20.0, y0 + 62.0, MUTED, "Искала папку Windows\\MimiOS на всех дисках");
            }
            Some(inst) => {
                c.text(&f.semibold, 14.0, x, y0 + 6.0, MUTED, &format!("Система на диске {}, пользователи: {}", inst.letter, if inst.users.is_empty() { "нет".into() } else { inst.users.join(", ") }));
                let rows: [(&str, &str, &str, Act); 5] = [
                    ("Починить загрузчик", "Если компьютер не видит систему. Файлы на месте", "Починить", Act::RBoot),
                    if inst.shell_on { ("Выключить оболочку Mimi", "Вход с обычной панелью задач Windows", "Выключить", Act::RShell) }
                    else { ("Оболочка Mimi выключена", "Вход сейчас с панелью задач Windows", "Включить", Act::RShell) },
                    ("Сбросить настройки Mimi", "Как после установки, файлы на месте", "Сбросить", Act::RReset),
                    ("Спасти файлы на флешку", "Документы, рабочий стол и фото в папку MimiRescue", "Скопировать", Act::RRescue),
                    ("Собрать отчёт", "Журналы установки на флешку, без паролей", "Собрать", Act::RReport),
                ];
                let rh = 44.0;
                for (k, (t, d, b, a)) in rows.iter().enumerate() {
                    let ry = y0 + 16.0 + k as f32 * (rh + 4.0);
                    if self.focused(*a) { c.rrect_stroke(x - 3.0, ry - 3.0, w + 6.0, rh + 6.0, 17.0, 2.0, ACCENT); }
                    c.rrect(x, ry, w, rh, 14.0, WELL);
                    c.text(&f.semibold, 15.5, x + 18.0, ry + 19.0, INK, t);
                    c.text(&f.medium, 14.0, x + 18.0, ry + 36.5, MUTED, d);
                    let busy = st.busy.is_some();
                    let bw = c.text_width(&f.semibold, 14.5, b) + 32.0;
                    let bx = x + w - 10.0 - bw;
                    c.rrect(bx, ry + 6.0, bw, 32.0, 16.0, if busy { OFF } else if *a == Act::RShell && !inst.shell_on { ACCENT } else { CARD });
                    if !busy && !(*a == Act::RShell && !inst.shell_on) { c.rrect_stroke(bx + 0.5, ry + 6.5, bw - 1.0, 31.0, 15.5, 1.2, LINE); }
                    let fg = if busy { MUTED } else if *a == Act::RShell && !inst.shell_on { CARD } else { ACCENT };
                    c.text_center(&f.semibold, 14.5, bx + bw / 2.0, ry + 27.0, fg, b);
                    // и во время работы: иначе Tab сбивается
                    self.hit(x, ry, w, rh, *a);
                }
            }
        }
        let y = DISK_Y1 - 80.0;
        let w1 = self.button(c, CX0 + 48.0, y, "Перезагрузить", true, Act::Reboot);
        self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Назад", false, Act::Back);
        let (t, col) = match (&st.busy, &st.msg) {
            (Some(b), _) => (b.clone(), ACCENT),
            (None, m) if !m.is_empty() => (m.clone(), if st.ok { OK } else { DANGER }),
            _ => (String::new(), MUTED),
        };
        if !t.is_empty() {
            let maxw = CX1 - 48.0 - (CX0 + 48.0 + w1 + 140.0);
            let mut t = t;
            while c.text_width(&f.semibold, 14.0, &t) > maxw && t.chars().count() > 2 {
                t = t.chars().take(t.chars().count() - 2).collect::<String>() + "…";
                t = t.replacen("……", "…", 1);
            }
            let tw = c.text_width(&f.semibold, 14.0, &t);
            c.text(&f.semibold, 14.0, CX1 - 48.0 - tw, y + 31.0, col, &t);
        }
    }

    fn draw_drivers(&mut self, c: &mut Canvas, y0: f32) {
        let f = self.fonts;
        let rows = 4usize;
        let rh = 42.0;
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        if self.drivers.is_empty() {
            c.rrect(x, y0, w, rh * 2.0, 16.0, WELL);
            c.text(&f.semibold, 17.0, x + 20.0, y0 + 36.0, INK, "Папка Drivers на флешке не найдена");
            c.text(&f.medium, 15.0, x + 20.0, y0 + 62.0, MUTED, "Создай её и положи туда драйверы (.inf) или выбери другую папку");
        } else {
            let total = self.drivers.len();
            let loaded = self.drivers.iter().filter(|d| d.load == LoadState::Loaded).count();
            let chosen = self.drivers.iter().filter(|d| d.checked).count();
            let info = format!("Найдено: {total} · Поставлю в систему: {chosen} · Уже работают здесь: {loaded}");
            c.text(&f.semibold, 14.0, x, y0 + 14.0, MUTED, &info);
            let y1 = y0 + 28.0;
            for (k, i) in (self.drv_scroll..total.min(self.drv_scroll + rows)).enumerate() {
                let d = self.drivers[i].clone();
                let ry = y1 + k as f32 * rh;
                let foc = self.focused(Act::Driver(i));
                if foc { c.rrect_stroke(x - 3.0, ry - 3.0, w + 6.0, rh, 15.0, 2.0, ACCENT); }
                c.rrect(x, ry, w, rh - 6.0, 12.0, if foc { CHIP } else { WELL });
                c.rrect(x + 12.0, ry + 9.0, 20.0, 20.0, 6.0, if d.checked { ACCENT } else { CARD });
                if !d.checked { c.rrect_stroke(x + 12.0, ry + 9.0, 20.0, 20.0, 6.0, 1.5, FAINT); }
                if d.checked { c.check(x + 12.0, ry + 9.0, 20.0, CARD); }
                let (st, col) = match d.load {
                    LoadState::Loaded => ("работает", OK),
                    LoadState::Loading => ("загружаю…", ACCENT),
                    LoadState::Failed => ("не подошёл", DANGER),
                    _ => ("", MUTED),
                };
                let lost = sys::missing_text(&d.missing);
                let (st, col) = if lost.is_empty() { (st, col) } else { (lost.as_str(), DANGER) };
                let cls = match d.class.to_lowercase().as_str() { "" => "устройство", "scsiadapter" | "hdc" => "диски", "net" => "сеть", "display" => "видеокарта", "media" => "звук", "system" => "плата", _ => d.class.as_str() };
                let tag = if st.is_empty() { cls.to_string() } else { format!("{cls} · {st}") };
                let tw = c.text_width(&f.medium, 14.0, &tag);
                c.text(&f.medium, 14.0, x + w - tw - 14.0, ry + 24.0, col, &tag);
                c.text(&f.semibold, 16.0, x + 44.0, ry + 25.0, INK, &c.ellipsize(&f.semibold, 16.0, &d.name, w - tw - 78.0));
                self.hit(x, ry, w, rh - 6.0, Act::Driver(i));
            }
            if total > rows {
                let more = format!("{}–{} из {}, крути колесо", self.drv_scroll + 1, (self.drv_scroll + rows).min(total), total);
                let tw = c.text_width(&self.fonts.medium, 14.0, &more);
                c.text(&self.fonts.medium, 14.0, x + w - tw, y0 + 14.0, MUTED, &more);
            }
        }
        let y = CY1 - 86.0;
        let w1 = self.button(c, CX0 + 48.0, y, "Дальше", true, Act::Next);
        let w2 = self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Добавить папку…", false, Act::AddDriver);
        self.button(c, CX0 + 48.0 + w1 + w2 + 28.0, y, "Назад", false, Act::Back);
    }

    fn draw_check(&mut self, c: &mut Canvas, y0: f32) {
        let f = self.fonts;
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        let rep = self.report.lock().unwrap().clone();
        let mut y = y0 - 8.0;
        match &rep {
            None => { c.text(&f.semibold, 17.0, x, y + 30.0, MUTED, "Смотрю диски, память, питание и сеть…"); }
            Some(r) => for it in &r.items {
                let lines = c.wrap(&f.medium, 14.5, &it.text, w - 66.0);
                let h = 36.0 + lines.len() as f32 * 19.0;
                c.rrect(x, y, w, h, 14.0, if it.level == Level::Warn { DANGER_CHIP } else { WELL });
                c.circle(x + 26.0, y + h / 2.0, 11.0, match it.level { Level::Good => OK, Level::Note => FAINT, Level::Warn => DANGER });
                if it.level == Level::Good { c.check(x + 16.0, y + h / 2.0 - 10.0, 20.0, CARD); }
                else {
                    c.rrect(x + 24.7, y + h / 2.0 - 6.0, 2.6, 7.5, 1.3, CARD);
                    c.circle(x + 26.0, y + h / 2.0 + 5.0, 1.6, CARD);
                }
                c.text(&f.bold, 16.0, x + 50.0, y + 23.0, INK, &it.title);
                for (i, l) in lines.iter().enumerate() { c.text(&f.medium, 14.5, x + 50.0, y + 42.0 + i as f32 * 19.0, MUTED, l); }
                y += h + 6.0;
            }
        }
        let by = DISK_Y1 - 80.0;
        let warns = rep.as_ref().map(|r| r.warns()).unwrap_or(0);
        let mut bx = CX0 + 48.0;
        bx += self.button(c, bx, by, if warns > 0 { "Всё равно дальше" } else { "Дальше" }, true, Act::Next) + 14.0;
        if rep.is_some() { bx += self.button(c, bx, by, "Проверить ещё раз", false, Act::Recheck) + 14.0; }
        self.button(c, bx, by, "Назад", false, Act::Back);
    }

    fn draw_disks(&mut self, c: &mut Canvas, y0: f32) {
        let f = self.fonts;
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        let rows = self.rows();
        let busy = self.disk_busy();
        if self.disks.is_empty() {
            c.rrect(x, y0, w, 96.0, 16.0, DANGER_CHIP);
            c.text(&f.semibold, 17.0, x + 20.0, y0 + 38.0, INK, "Не вижу ни одного диска");
            c.text(&f.medium, 15.0, x + 20.0, y0 + 66.0, MUTED, "Вернись к шагу «Драйверы» и добавь драйвер диска: RAID, Intel RST или NVMe");
        }
        let top = self.list_top;
        let shown = Self::visible(&rows, top);
        let mut ry = y0 - 4.0;
        for (i, row) in rows.iter().enumerate().skip(top).take(shown) {
            let (name, tag, info, kind) = match *row {
                Row::Head(d) => {
                    let d = &self.disks[d];
                    let mut t = sys::gib(d.size);
                    if !d.bus.is_empty() { t += &format!(" · {}", d.bus); }
                    if d.is_media { t = "установочная флешка".into(); } else if d.style == Style::Unknown { t = "разметка не читается".into(); }
                    let tw = c.text_width(&f.medium, 14.0, &t);
                    c.text(&f.medium, 14.0, x + w - tw - 14.0, ry + 20.0, MUTED, &t);
                    c.text(&f.bold, 14.5, x + 4.0, ry + 20.0, MUTED, &c.ellipsize(&f.bold, 14.5, &format!("Диск {} · {}", d.num, d.model), w - tw - 40.0));
                    ry += HEAD_H;
                    continue;
                }
                Row::Part(d, p) => {
                    let p = &self.disks[d].parts[p];
                    let mut t = sys::size(p.len);
                    if let (Some(fr), PKind::Data) = (p.free, p.kind) { t += &format!(" · свободно {}", sys::size(fr)); }
                    (p.title(), if p.windows { "Windows" } else { "" }, t, p.kind)
                }
                Row::Gap(_, _, len) => ("Свободное место".to_string(), "", sys::size(len), PKind::Other),
            };
            let gap = matches!(row, Row::Gap(..));
            let sel = self.key_of(*row) == self.sel && self.sel.is_some();
            let h = ROW_H - 5.0;
            c.rrect(x, ry, w, h, 12.0, if sel { CHIP } else { WELL });
            if sel { c.rrect_stroke(x, ry, w, h, 12.0, 2.0, ACCENT); }
            if self.focused(Act::Row(i)) { c.rrect_stroke(x - 3.5, ry - 3.5, w + 7.0, h + 7.0, 15.0, 2.0, ACCENT); }
            c.circle(x + 22.0, ry + h / 2.0, 8.0, if sel { ACCENT } else { CARD });
            if sel { c.circle(x + 22.0, ry + h / 2.0, 3.2, CARD); } else { c.rrect_stroke(x + 14.0, ry + h / 2.0 - 8.0, 16.0, 16.0, 8.0, 1.5, FAINT); }
            let plain = gap || kind != PKind::Data;
            let name = c.ellipsize(&f.bold, 16.0, &name, 300.0);
            let nw = c.text(if plain { &f.medium } else { &f.bold }, 16.0, x + 42.0, ry + 23.0, if plain { MUTED } else { INK }, &name);
            if !tag.is_empty() {
                let tw = c.text_width(&f.semibold, 13.0, tag) + 18.0;
                c.rrect(x + 52.0 + nw, ry + 7.0, tw, 21.0, 10.5, if sel { CARD } else { CHIP });
                c.text(&f.semibold, 13.0, x + 61.0 + nw, ry + 22.0, ACCENT, tag);
            }
            let tw = c.text_width(&f.medium, 14.0, &info);
            c.text(&f.medium, 14.0, x + w - tw - 14.0, ry + 22.0, MUTED, &info);
            self.hit(x, ry, w, h, Act::Row(i));
            ry += ROW_H;
        }
        // полоса прокрутки
        if shown < rows.len() {
            let k = LIST_H / rows.len() as f32;
            c.rrect(x + w + 10.0, y0 - 4.0, 5.0, LIST_H, 2.5, LINE);
            c.rrect(x + w + 10.0, y0 - 4.0 + top as f32 * k, 5.0, shown as f32 * k, 2.5, FAINT);
        }
        // действия с выбранной строкой
        let ay = y0 + LIST_H + 4.0;
        if busy {
            c.text(&f.semibold, 16.0, x + 4.0, ay + 25.0, ACCENT, "Меняю разметку, не выключай компьютер…");
        } else {
            let mut acts: Vec<(&str, Act)> = Vec::new();
            match self.sel_row() {
                Some(Row::Part(d, p)) => {
                    if self.disks[d].parts[p].kind == PKind::Data { acts.push(("Форматировать", Act::PFormat)); }
                    acts.push(("Удалить", Act::PDelete));
                    acts.push(("Очистить весь диск", Act::PClean));
                }
                Some(Row::Gap(d, ..)) => {
                    acts.push(("Создать раздел", Act::PCreate));
                    if !self.disks[d].parts.is_empty() { acts.push(("Очистить весь диск", Act::PClean)); }
                }
                _ => if !self.disks.is_empty() { c.text(&f.medium, 15.0, x + 4.0, ay + 25.0, MUTED, "Выбери раздел или свободное место"); }
            }
            let mut ax = x;
            for (t, a) in acts { ax += self.chip(c, ax, ay, t, false, a) + 8.0; }
        }
        let y = DISK_Y1 - 80.0;
        let w1 = self.button(c, x, y, "Дальше", true, Act::Next);
        let w2 = self.button(c, x + w1 + 14.0, y, "Обновить", false, Act::Refresh);
        let w3 = self.button(c, x + w1 + w2 + 28.0, y, "Назад", false, Act::Back);
        if !self.msg.is_empty() && self.ask.is_none() {
            let mx = x + w1 + w2 + w3 + 44.0;
            let lines = c.wrap(&f.semibold, 14.0, &self.msg, x + w - mx);
            let n = lines.len().min(3);
            for (i, l) in lines.iter().take(3).enumerate() { c.text(&f.semibold, 14.0, mx, y + 30.0 - (n - 1) as f32 * 8.5 + i as f32 * 17.0, DANGER, l); }
        }
    }

    /// вопрос перед изменением диска
    fn draw_bye(&mut self, c: &mut Canvas) {
        self.hits.clear();
        self.focusables.clear();
        let f = self.fonts;
        let (w, h) = (640.0, 230.0);
        let (x, y) = ((LW - w) / 2.0, (LH - h) / 2.0);
        c.rrect(-2000.0, -2000.0, LW + 4000.0, LH + 4000.0, 0.0, Rgba(51, 33, 28, 110));
        c.soft_shadow(x, y, w, h, 32.0, 26.0, 60);
        c.rrect(x, y, w, h, 32.0, CARD);
        let (t, d) = match self.screen {
            Screen::Done => ("Закончить?", "MimiOS уже установлена. Флешку можно вынуть после выключения."),
            Screen::Error => ("Выйти из установки?", "Она не закончена. Начать заново можно в любой момент, с этой же флешки."),
            Screen::Repair => ("Выйти?", "Починить систему можно и в другой раз, с этой же флешки."),
            _ => ("Выйти из установки?", "Систему я ещё не ставила. Вернуться можно в любой момент, с этой же флешки."),
        };
        c.text(&f.extrabold, 28.0, x + 44.0, y + 60.0, INK, t);
        for (i, l) in c.wrap(&f.medium, 17.0, d, w - 88.0).iter().take(2).enumerate() { c.text(&f.medium, 17.0, x + 44.0, y + 94.0 + i as f32 * 25.0, INK, l); }
        let (mut bx, by) = (x + 44.0, y + h - 78.0);
        bx += self.button(c, bx, by, "Выключить", true, Act::PowerOff) + 14.0;
        bx += self.button(c, bx, by, "Перезагрузить", false, Act::Reboot) + 14.0;
        self.button(c, bx, by, "Остаться", false, Act::Stay);
    }

    /// для --shot
    pub fn debug_bye(&mut self) { self.key(0x1B, false); }

    fn draw_ask(&mut self, c: &mut Canvas) {
        let (Some(ask), Some(row)) = (self.ask, self.sel_row()) else { self.ask = None; return };
        self.hits.clear();
        self.focusables.clear();
        let f = self.fonts;
        let (w, h) = (640.0, 300.0);
        let (x, y) = ((LW - w) / 2.0, (LH - h) / 2.0);
        c.rrect(-2000.0, -2000.0, LW + 4000.0, LH + 4000.0, 0.0, Rgba(51, 33, 28, 110));
        c.soft_shadow(x, y, w, h, 32.0, 26.0, 60);
        c.rrect(x, y, w, h, 32.0, CARD);
        let name = match row {
            Row::Part(d, p) => { let p = &self.disks[d].parts[p]; format!("{} · {}", p.title(), sys::size(p.len)) }
            Row::Gap(_, _, len) => format!("Свободное место · {}", sys::size(len)),
            Row::Head(_) => String::new(),
        };
        let di = self.target_of(row).map(|t| t.0).unwrap_or(0);
        let kind = if let Row::Part(d, p) = row { Some(self.disks[d].parts[p].kind) } else { None };
        let (t, sub, text, yes) = match ask {
            Ask::Format => ("Форматировать раздел?", name, "Все файлы на этом разделе будут стёрты. Другие разделы не изменятся.".to_string(), "Форматировать"),
            Ask::Delete if matches!(kind, Some(PKind::Efi)) => ("Удалить загрузчик?", name, "Без этого раздела не загрузится ни одна система на диске, пока не поставишь новую.".to_string(), "Удалить"),
            Ask::Delete => ("Удалить раздел?", name, "Раздел и все файлы на нём исчезнут, место станет свободным. Другие разделы не изменятся.".to_string(), "Удалить"),
            Ask::Clean => {
                let d = &self.disks[di];
                let list: Vec<String> = d.parts.iter().filter(|p| p.kind == PKind::Data).map(|p| p.title()).collect();
                let what = if list.is_empty() { "Все разделы и файлы исчезнут.".to_string() } else { format!("Исчезнут все разделы и файлы: {}.", list.join(", ")) };
                ("Очистить весь диск?", format!("Диск {} · {} · {}", d.num, d.model, sys::gib(d.size)), what, "Стереть всё")
            }
            Ask::Create => ("Новый раздел", name, String::new(), "Создать"),
        };
        c.text(&f.extrabold, 28.0, x + 44.0, y + 60.0, INK, t);
        c.text(&f.semibold, 17.0, x + 44.0, y + 92.0, ACCENT, &c.ellipsize(&f.semibold, 17.0, &sub, w - 88.0));
        if ask == Ask::Create {
            let (fx, fy) = (x + 44.0, y + 118.0);
            c.rrect(fx, fy, 170.0, 50.0, 14.0, WELL);
            c.rrect_stroke(fx, fy, 170.0, 50.0, 14.0, 2.0, ACCENT);
            let tw = c.text(&f.semibold, 20.0, fx + 18.0, fy + 32.0, INK, &self.size);
            if (self.start.elapsed().as_millis() / 530) % 2 == 0 { c.rrect(fx + 20.0 + tw, fy + 13.0, 2.0, 24.0, 1.0, ACCENT); }
            c.text(&f.medium, 17.0, fx + 128.0, fy + 32.0, MUTED, "ГБ");
            self.chip(c, fx + 186.0, fy + 6.0, "Всё место", false, Act::SizeAll);
            let note = if self.msg.is_empty() { "Напиши размер цифрами. Остаток останется свободным." } else { self.msg.as_str() };
            c.text(&f.medium, 15.0, fx, fy + 78.0, if self.msg.is_empty() { MUTED } else { DANGER }, note);
        } else {
            for (i, l) in c.wrap(&f.medium, 17.0, &text, w - 88.0).iter().take(4).enumerate() { c.text(&f.medium, 17.0, x + 44.0, y + 130.0 + i as f32 * 25.0, INK, l); }
        }
        let by = y + h - 78.0;
        let bw = self.button(c, x + 44.0, by, yes, ask == Ask::Create, Act::AskYes);
        self.button(c, x + 58.0 + bw, by, "Отмена", false, Act::AskNo);
    }

    fn draw_account(&mut self, c: &mut Canvas, y0: f32) {
        let labels = ["Имя пользователя", "Пароль (можно пустой)", "Имя компьютера"];
        let x = CX0 + 48.0;
        let fw = (CX1 - CX0 - 96.0 - 24.0) / 2.0;
        let pos = [(x, y0), (x + fw + 24.0, y0), (x, y0 + 92.0)];
        let blink = (self.start.elapsed().as_millis() / 530) % 2 == 0;
        for i in 0..3 {
            let (fx, fy) = pos[i];
            c.text(&self.fonts.semibold, 15.0, fx + 4.0, fy + 14.0, MUTED, labels[i]);
            let active = self.field == i;
            c.rrect(fx, fy + 24.0, fw, 50.0, 14.0, WELL);
            c.rrect_stroke(fx, fy + 24.0, fw, 50.0, 14.0, if active { 2.0 } else { 1.2 }, if active { ACCENT } else { LINE });
            let shown = if i == 1 { "•".repeat(self.fields[i].chars().count()) } else { self.fields[i].clone() };
            // длинное видно с конца, там же и курсор
            let mut shown = shown.as_str();
            while c.text_width(&self.fonts.semibold, 19.0, shown) > fw - 40.0 { shown = &shown[shown.chars().next().map_or(0, char::len_utf8)..]; }
            let tw = c.text(&self.fonts.semibold, 19.0, fx + 18.0, fy + 56.0, INK, shown);
            if active && blink { c.rrect(fx + 20.0 + tw, fy + 37.0, 2.0, 24.0, 1.0, ACCENT); }
            self.hit(fx, fy + 24.0, fw, 50.0, Act::Field(i));
        }
        let lay = format!("Раскладка: {} · сменить", crate::layout_name());
        let lw = c.text_width(&self.fonts.semibold, 15.0, &lay) + 32.0;
        let (lx, ly) = (x + fw + 24.0, y0 + 121.0);
        if self.focused(Act::Layout) { c.rrect_stroke(lx - 3.0, ly - 3.0, lw + 6.0, 46.0, 23.0, 2.0, ACCENT); }
        c.rrect(lx, ly, lw, 40.0, 20.0, CHIP);
        c.text(&self.fonts.semibold, 15.0, lx + 16.0, ly + 26.0, ACCENT, &lay);
        self.hit(lx, ly, lw, 40.0, Act::Layout);
        let y = CY1 - 86.0;
        let w = self.button(c, CX0 + 48.0, y, "Дальше", true, Act::Next);
        self.button(c, CX0 + 48.0 + w + 14.0, y, "Назад", false, Act::Back);
        // фокус по Tab попадает в поля
        if let Some(Act::Field(i)) = self.focusables.get(self.focus).copied() { self.field = i; }
    }

    /// пилюля-переключатель, возвращает ширину; она не меняется от отметки, чтобы соседние не прыгали
    fn chip(&mut self, c: &mut Canvas, x: f32, y: f32, label: &str, on: bool, a: Act) -> f32 {
        let f = self.fonts;
        let h = 38.0;
        let tw = c.text_width(&f.semibold, 16.0, label);
        let w = tw + 42.0;
        if self.focused(a) { c.rrect_stroke(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 22.0, 2.0, ACCENT); }
        if on {
            c.rrect(x, y, w, h, 19.0, ACCENT);
            c.check(x + 9.0, y + 10.0, 18.0, CARD);
            c.text(&f.semibold, 16.0, x + 30.0, y + 25.0, CARD, label);
        } else {
            c.rrect(x, y, w, h, 19.0, WELL);
            c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 19.0, 1.2, LINE);
            c.text(&f.semibold, 16.0, x + 21.0, y + 25.0, INK, label);
        }
        self.hit(x, y, w, h, a);
        w
    }

    fn draw_apps(&mut self, c: &mut Canvas, y0: f32) {
        let (x0, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        let (mut x, mut y) = (x0, y0);
        for i in 0..APPS.len() {
            let f = self.fonts;
            let on = self.apps[i];
            let cw = c.text_width(&f.semibold, 16.0, APPS[i].0) + 42.0;
            if x + cw > x0 + w { x = x0; y += 45.0; }
            x += self.chip(c, x, y, APPS[i].0, on, Act::App(i)) + 8.0;
        }
        let n = self.apps.iter().filter(|a| **a).count();
        let y = CY1 - 86.0;
        let w1 = self.button(c, CX0 + 48.0, y, if n == 0 { "Пропустить" } else { "Дальше" }, true, Act::Next);
        self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Назад", false, Act::Back);
        if n > 0 {
            let t = format!("Выбрано: {n}");
            let tw = c.text_width(&self.fonts.semibold, 15.0, &t);
            c.text(&self.fonts.semibold, 15.0, CX1 - 48.0 - tw, y + 31.0, MUTED, &t);
        }
    }

    fn draw_look(&mut self, c: &mut Canvas, y0: f32) {
        let f = self.fonts;
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        let y0 = y0 + self.draw_packs(c, x, y0, w);
        c.text(&f.semibold, 14.0, x + 2.0, y0 + 10.0, MUTED, "Тема");
        let theme = self.theme;
        let mut cx = x;
        cx += self.chip(c, cx, y0 + 23.0, "По времени суток", theme == 0, Act::Theme(0)) + 8.0;
        cx += self.chip(c, cx, y0 + 23.0, "Светлая", theme == 1, Act::Theme(1)) + 8.0;
        self.chip(c, cx, y0 + 23.0, "Тёмная", theme == 2, Act::Theme(2));
        // аватары кружками
        let ax = x + w - 252.0;
        c.text(&f.semibold, 14.0, ax + 2.0, y0 + 10.0, MUTED, "Аватар");
        let scale = c.s;
        for k in 0..2 {
            let bx = ax + k as f32 * 130.0;
            let sel = self.avatar == k;
            let a = Act::Avatar(k);
            let bw = 122.0;
            if self.focused(a) { c.rrect_stroke(bx - 3.0, y0 + 15.0, bw + 6.0, 54.0, 26.0, 2.0, ACCENT); }
            c.rrect(bx, y0 + 18.0, bw, 48.0, 24.0, if sel { CHIP } else { WELL });
            if sel { c.rrect_stroke(bx, y0 + 18.0, bw, 48.0, 24.0, 2.0, ACCENT); }
            if let Some(img) = self.thumbs.get(6 + k, scale) { let img = img.clone(); c.image_phys(&img, bx + 4.0, y0 + 22.0); }
            c.text(&f.semibold, 16.0, bx + 54.0, y0 + 48.0, INK, if k == 0 { "Astolfo" } else { "Mimi" });
            self.hit(bx, y0 + 18.0, bw, 48.0, a);
        }
        // обои
        let wy = y0 + 92.0;
        c.text(&f.semibold, 14.0, x + 2.0, wy, MUTED, "Обои");
        let rl = "Менять каждый день";
        let rw = c.text_width(&f.semibold, 14.0, rl) + 28.0;
        let (rx, ry) = (x + w - rw, wy - 20.0);
        if self.focused(Act::Rotate) { c.rrect_stroke(rx - 7.0, ry - 1.0, rw + 16.0, 32.0, 16.0, 2.0, ACCENT); }
        c.rrect(rx, ry + 7.0, 16.0, 16.0, 5.0, if self.rotate { ACCENT } else { CARD });
        if self.rotate { c.check(rx, ry + 7.0, 16.0, CARD); } else { c.rrect_stroke(rx, ry + 7.0, 16.0, 16.0, 5.0, 1.5, FAINT); }
        c.text(&f.semibold, 14.0, rx + 28.0, ry + 20.0, INK, rl);
        self.hit(rx, ry, rw, 28.0, Act::Rotate);
        let n = WALLS.len();
        let gap = 10.0;
        let tw = (w - gap * (n - 1) as f32) / n as f32;
        for i in 0..n {
            let tx = x + i as f32 * (tw + gap);
            let ty = wy + 12.0;
            let sel = self.wall == i;
            let a = Act::Wall(i);
            if let Some(img) = self.thumbs.get(i, scale) {
                let img = img.clone();
                let iw = img.width() as f32 / scale;
                c.image_phys(&img, tx + (tw - iw) / 2.0, ty);
            }
            // у белых обоев своего края не видно
            c.rrect_stroke(tx, ty, tw, WALL_H, 8.0, 1.2, LINE);
            if sel { c.rrect_stroke(tx - 0.5, ty - 0.5, tw + 1.0, WALL_H + 1.0, 8.0, 3.0, ACCENT); }
            if self.focused(a) { c.rrect_stroke(tx - 4.0, ty - 4.0, tw + 8.0, WALL_H + 8.0, 12.0, 2.0, ACCENT); }
            self.hit(tx, ty, tw, WALL_H, a);
        }
        let y = DISK_Y1 - 80.0;
        let w1 = self.button(c, CX0 + 48.0, y, "Дальше", true, Act::Next);
        self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Назад", false, Act::Back);
    }

    fn draw_confirm(&mut self, c: &mut Canvas, y0: f32) {
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        if let Some((row, (di, _))) = self.sel_row().and_then(|r| self.target_of(r).map(|t| (r, t))) {
            let d = self.disks[di].clone();
            let gap = matches!(row, Row::Gap(..));
            c.rrect(x, y0, w, 112.0, 16.0, if gap { WELL } else { DANGER_CHIP });
            let (head, what, me) = match row {
                Row::Part(_, p) => (format!("{} · {}", d.parts[p].title(), sys::size(d.parts[p].len)), "Файлы на этом разделе будут стёрты.", Some(p)),
                Row::Gap(_, _, len) => (format!("Свободное место · {}", sys::size(len)), "Здесь появится новый раздел.", None),
                Row::Head(_) => return,
            };
            c.text(&self.fonts.bold, 18.0, x + 20.0, y0 + 34.0, INK, &c.ellipsize(&self.fonts.bold, 18.0, &format!("{head} · диск {}", d.num), w - 40.0));
            let keep: Vec<String> = d.parts.iter().enumerate().filter(|(i, p)| Some(*i) != me && p.kind == PKind::Data).map(|(_, p)| p.title().replace("  ", " ")).collect();
            let keep = if keep.is_empty() { String::new() } else { format!(" Не трогаю: {}.", keep.join(", ")) };
            c.text(&self.fonts.medium, 15.0, x + 20.0, y0 + 62.0, if gap { MUTED } else { DANGER }, &c.ellipsize(&self.fonts.medium, 15.0, &format!("{what}{keep}"), w - 40.0));
            let fw = if self.uefi() { "UEFI" } else { "BIOS" };
            c.text(&self.fonts.medium, 15.0, x + 20.0, y0 + 88.0, MUTED, &format!("Пользователь: {} · Компьютер: {} · {}", self.fields[0].trim(), self.fields[2].trim().to_uppercase(), fw));
            if self.report.lock().unwrap().as_ref().is_some_and(|r| r.bad.contains(&d.num)) {
                c.text(&self.fonts.bold, 15.0, x + 4.0, y0 + 164.0, DANGER, "Этот диск сообщает, что скоро откажет. Лучше выбрать другой");
            }
            let n = self.apps.iter().filter(|a| **a).count();
            let progs = if n == 0 { "без дополнительных программ".to_string() } else { format!("программ: {n}") };
            let look = match self.pack { Some(i) => format!("набор «{}»", more::PACKS[i].0), None => format!("тема {}", ["по времени суток", "светлая", "тёмная"][self.theme as usize]) };
            c.text(&self.fonts.medium, 15.0, x + 4.0, y0 + 140.0, MUTED, &format!("После установки: {progs} · {look} · аватар {}", if self.avatar == 0 { "Astolfo" } else { "Mimi" }));
        }
        let y = CY1 - 86.0;
        let label = if matches!(self.sel_row(), Some(Row::Gap(..))) { "Установить" } else { "Стереть и установить" };
        let w = self.button(c, CX0 + 48.0, y, label, true, Act::Install);
        self.button(c, CX0 + 48.0 + w + 14.0, y, "Назад", false, Act::Back);
    }

    /// отчёт на флешку: что случилось, диски, драйверы и журналы
    fn save_report(&mut self) {
        let p = self.prog.lock().unwrap().clone();
        let t = crate::report::text(&self.msg, p.step, &p.log, &self.disks, &self.drivers);
        self.saved = Some(if self.mode != Mode::Pe { Ok("в демо отчёт не пишется".into()) }
            else { crate::report::save_anywhere(&t, &crate::report::pe_logs()).map(|d| format!("Отчёт лежит в {}", d.display())) });
    }

    fn draw_progress(&mut self, c: &mut Canvas, y0: f32) {
        let p = self.prog.lock().unwrap().clone();
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        let y = y0 + 6.0;
        c.rrect(x, y, w, 14.0, 7.0, LINE);
        c.rrect(x, y, (w * p.pct / 100.0).max(14.0), 14.0, 7.0, ACCENT);
        let pct = format!("{:.0}%", p.pct);
        c.text(&self.fonts.extrabold, 40.0, x, y + 72.0, INK, &pct);
        let pw = c.text_width(&self.fonts.extrabold, 40.0, &pct);
        c.text(&self.fonts.semibold, 18.0, x + pw + 16.0, y + 64.0, MUTED, &p.label);
        if self.screen == Screen::Installing {
            if let Some(e) = p.ends {
                let t = format!("Осталось {}", sys::minutes(e.saturating_duration_since(Instant::now()).as_secs()));
                let tw = c.text_width(&self.fonts.semibold, 18.0, &t);
                c.text(&self.fonts.semibold, 18.0, x + w - tw, y + 64.0, INK, &t);
            }
            if p.step == 1 && p.speed > 0.0 {
                let t = format!("{:.0} МБ/с", p.speed.max(1.0));
                let tw = c.text_width(&self.fonts.medium, 15.0, &t);
                c.text(&self.fonts.medium, 15.0, x + w - tw, y + 90.0, MUTED, &t);
                }
            let slow = p.step == 1 && p.speed > 0.0 && p.speed < SLOW;
            c.text(&self.fonts.medium, 15.0, x, y + 256.0, MUTED, if slow { "Флешка читается медленно, но всё идёт как надо. Не выключай компьютер." } else { "Не выключай компьютер и не вынимай флешку." });
            for (i, st) in sys::STEPS.iter().enumerate() {
                let done = i < p.step;
                let cur = i == p.step;
                let col = if done { OK } else if cur { ACCENT } else { OFF };
                let ry = y + 104.0 + i as f32 * 27.0;
                c.circle(x + 8.0, ry, 8.0, col);
                if done { c.check(x, ry - 8.0, 16.0, CARD); }
                c.text(if cur { &self.fonts.bold } else { &self.fonts.medium }, 16.0, x + 26.0, ry + 6.0, if done || cur { INK } else { MUTED }, st);
            }
        }
    }

    fn draw_done(&mut self, c: &mut Canvas, y0: f32) {
        let left = self.done_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let y = CY1 - 86.0;
        let failed = self.prog.lock().unwrap().failed.clone();
        if !failed.is_empty() {
            let f = self.fonts;
            let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
            let rows = c.wrap(&f.medium, 14.0, &failed.join("\n"), w - 40.0).len() + (self.screen == Screen::PostDone) as usize;
            c.rrect(x, y0, w, 55.0 + 19.0 * rows.min(5) as f32, 16.0, DANGER_CHIP);
            c.text(&f.semibold, 16.0, x + 20.0, y0 + 30.0, INK, if self.screen == Screen::PostDone { "Без драйвера остались, поставь его вручную:" } else { "Эти драйверы не установились, их нужно поставить заново:" });
            let mut lines = c.wrap(&f.medium, 14.0, &failed.join("\n"), w - 40.0);
            // при первом входе файлы остаются на диске: говорим, где их взять
            let room = if self.screen == Screen::PostDone { 4 } else { 5 };
            lines.truncate(room);
            if self.screen == Screen::PostDone && self.post_dir.join("drivers").is_dir() { lines.push("Файлы: C:\\Windows\\Setup\\MimiOS\\drivers".into()); }
            for (i, l) in lines.iter().enumerate() {
                c.text(&f.medium, 14.0, x + 20.0, y0 + 54.0 + i as f32 * 19.0, Rgba::rgb(120, 30, 50), l);
            }
        }
        if self.screen == Screen::Done {
            let label = if failed.is_empty() { format!("Перезагрузить сейчас ({})", 15u64.saturating_sub(left)) } else { "Перезагрузить".to_string() };
            self.button(c, CX0 + 48.0, y, &label, true, Act::Reboot);
        } else {
            if self.prog.lock().unwrap().reboot { c.text(&self.fonts.medium, 15.0, CX0 + 48.0, y - 18.0, MUTED, "Новые драйверы заработают после перезагрузки."); }
            self.button(c, CX0 + 48.0, y, "Поехали!", true, Act::Close);
        }
    }

    fn draw_error(&mut self, c: &mut Canvas, y0: f32) {
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        c.rrect(x, y0, w, 150.0, 16.0, DANGER_CHIP);
        // код для телефона: страница, где проблему можно описать
        let url = crate::report::issue_url(self.prog.lock().unwrap().step, &self.msg, self.uefi());
        if let Some(m) = crate::qr::make(&url) {
            use crate::qr::SIDE;
            // целое число точек экрана на клетку, иначе камера читает хуже
            let k = (126.0 * c.s / (SIDE + 6) as f32).floor().max(1.0) / c.s;
            let q = k * (SIDE + 6) as f32;
            let (qx, qy) = (x + w - q - 12.0, y0 + (150.0 - q) / 2.0);
            c.rrect(qx, qy, q, q, 10.0, CARD);
            for (i, _) in m.iter().enumerate().filter(|m| *m.1) { c.rrect(qx + (i % SIDE + 3) as f32 * k, qy + (i / SIDE + 3) as f32 * k, k, k, 0.0, INK); }
        }
        let mut lines = c.wrap(&self.fonts.medium, 15.0, &self.msg, w - 40.0 - 140.0);
        if lines.len() > 6 { lines.truncate(6); lines[5] += "…"; }
        for (i, l) in lines.iter().enumerate() {
            c.text(&self.fonts.medium, 15.0, x + 20.0, y0 + 30.0 + i as f32 * 20.0, Rgba::rgb(120, 30, 50), l);
        }
        let (t, col) = match &self.saved {
            None => ("Наведи камеру телефона на код: там можно рассказать о проблеме".to_string(), MUTED),
            Some(Ok(t)) => (t.clone(), OK),
            Some(Err(t)) => (t.clone(), DANGER),
        };
        c.text(&self.fonts.medium, 15.0, x, y0 + 174.0, col, &t);
        let y = CY1 - 86.0;
        let w1 = self.button(c, CX0 + 48.0, y, "Попробовать снова", true, Act::Retry);
        let w2 = self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Сохранить отчёт", false, Act::Report);
        self.button(c, CX0 + 48.0 + w1 + w2 + 28.0, y, "Перезагрузить", false, Act::Reboot);
    }
}

/// загрузить драйверы видеокарты и дождаться второго экрана; ответ — что сказать человеку
fn load_video(infs: Vec<(PathBuf, bool)>) -> String {
    use crate::slim::{self, Fail};
    let (mut ok, mut big, mut broken) = (false, false, false);
    let dirs: Vec<PathBuf> = infs.iter().map(|i| i.0.clone()).collect();
    for d in &dirs { slim::mark(d, true); }
    for (inf, lost) in infs {
        let need = inf.parent().map(sys::dir_size).unwrap_or(0);
        // небольшой драйвер загружаем целиком, большой — только то, без чего экран не загорится
        if !lost && need * 2 + (64 << 20) < parts::free_space("X:\\") && sys::drvload(&inf) { ok = true; continue; }
        match slim::load(&inf) {
            Ok(()) => ok = true,
            Err(Fail::Big) => big = true,
            Err(Fail::Broken) => broken = true,
            Err(Fail::Rejected) => {}
        }
    }
    // видеокарта просыпается не сразу: ждём экран до 20 секунд
    let mut many = false;
    if ok {
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            crate::screens::extend();
            many = crate::screens::list().len() > 1;
            if many { break; }
        }
        slim::note(&format!("screens after driver: {}", crate::screens::list().len()));
    }
    for d in &dirs { slim::mark(d, false); }
    if many { "Второй экран найден" } else if ok { "Драйвер загружен, второго экрана не видно" } else if broken { "Драйвер видеокарты неполный" } else if big { "Экран включится после установки" } else { "Драйвер видеокарты не подошёл" }.into()
}

#[cfg(test)]
mod tests;
