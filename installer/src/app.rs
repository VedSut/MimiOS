//! Экраны установщика и логика переходов. Mimi говорит на каждом экране.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tiny_skia::Pixmap;

use crate::gfx::*;
use crate::puppet::{Input, Kind, Life, Puppet};
use crate::screens::{Cmd, Mon};
use crate::sys::{self, Disk, Driver, LoadState, Progress, Shared};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Pe, Demo, FirstLogon }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen { Welcome, Drivers, Disk, Account, Apps, Look, Confirm, Installing, Done, Error, Post, PostDone, Repair }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Next, Back, Sound, AddDriver, Driver(usize), Disk(usize), Refresh, Field(usize),
    Install, Reboot, Cmd, Retry, Close, Layout,
    App(usize), Theme(u8), Wall(usize), Avatar(usize), Rotate,
    Repair, RShell, RReset, RRescue,
    /// окно выбора экрана: открыть, выбрать экран, разрешение, найти ещё, закрыть; оставить или вернуть разрешение
    Screens, Mon(usize), Res(usize), FindMon, ScreensOk, KeepRes, UndoRes,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Face { Hello, Oops, Work, Happy }

pub struct Line { pub key: &'static str, pub text: &'static str }

fn line(s: Screen) -> Line {
    let (key, text) = match s {
        Screen::Welcome => ("hello", "Привет! Я Мими. Помогу поставить систему, это совсем быстро!"),
        Screen::Drivers => ("drivers", "Если нужны свои драйверы, добавь их здесь. А если нет, просто жми дальше."),
        Screen::Disk => ("disk", "Теперь выбери диск, на который ставим систему."),
        Screen::Account => ("account", "Как тебя зовут? Придумай имя и, если хочешь, пароль."),
        Screen::Apps => ("apps", "Что поставить сразу? Отметь программы, я скачаю их сама при первом входе."),
        Screen::Look => ("look", "А теперь красота! Выбери тему, обои и аватар. Потом всё можно поменять."),
        Screen::Confirm => ("warn", "Ой, осторожно! Всё, что есть на этом диске, будет стёрто. Точно продолжаем?"),
        Screen::Installing => ("install", "Начинаю установку. Можешь пока выпить чаю, я всё сделаю сама."),
        Screen::Done => ("done", "Готово! Сейчас перезагружу компьютер. Увидимся на рабочем столе!"),
        Screen::Error => ("error", "Ой... Что-то пошло не так. Давай посмотрим, в чём дело."),
        Screen::Repair => ("repair", "Что-то сломалось? Не страшно, сейчас починим. Выбери, что сделать."),
        Screen::Post => ("firstlogon", "С возвращением! Осталось чуть-чуть: ставлю программы и навожу красоту."),
        Screen::PostDone => ("welcome", "Всё готово! Добро пожаловать в МимиОС. Хорошего тебе дня!"),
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
        Screen::Disk => ("Куда ставим?", "выбери диск для MimiOS"),
        Screen::Account => ("Знакомимся", "локальная учётная запись, без аккаунта Microsoft"),
        Screen::Apps => ("Программы", "скачаются при первом входе, если есть интернет"),
        Screen::Look => ("Оформление", "тема, обои и аватар"),
        Screen::Confirm => ("Последний шаг", "проверь, что выбран правильный диск"),
        Screen::Installing => ("Устанавливаю", "это займёт несколько минут"),
        Screen::Done => ("Готово!", "MimiOS установлена"),
        Screen::Error => ("Что-то сломалось", "установка остановлена, диск можно проверить"),
        Screen::Repair => ("Починка", "для MimiOS, которая уже стоит на этом компьютере"),
        Screen::Post => ("Почти всё", "ставлю программы и навожу красоту"),
        Screen::PostDone => ("Добро пожаловать", "MimiOS готова к работе"),
    }
}

const ORDER: [Screen; 8] = [Screen::Welcome, Screen::Drivers, Screen::Disk, Screen::Account, Screen::Apps, Screen::Look, Screen::Confirm, Screen::Installing];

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
    c.soft_shadow(cx - 300.0, cy - 100.0, 600.0, 200.0, 32.0, 22.0, 34);
    c.rrect(cx - 300.0, cy - 100.0, 600.0, 200.0, 32.0, CARD);
    c.text_center(&f.extrabold, 30.0, cx, cy - 30.0, INK, "Установка идёт на другом экране");
    c.text_center(&f.medium, 19.0, cx, cy + 6.0, MUTED, "Щёлкни здесь или нажми F8, чтобы перенести её сюда");
    c.rrect(cx - 95.0, cy + 30.0, 190.0, 46.0, 23.0, ACCENT);
    c.text_center(&f.semibold, 18.0, cx, cy + 59.0, CARD, "Перенести сюда");
}

const MIMI_H: f32 = 560.0;
/// высота спрайта и «обрезан нижним краем экрана» (поясные арты как в визуальных новеллах)
const FACE_H: [(f32, bool); 4] = [(MIMI_H, false), (500.0, true), (MIMI_H, false), (590.0, true)];
const CX0: f32 = 520.0;
const CY0: f32 = 112.0;
const CX1: f32 = 1224.0;
const CY1: f32 = 600.0;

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
    sel_disk: Option<usize>,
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
    thumbs: Thumbs,
    repair: Option<sys::Installed>,
    rstate: sys::RepairShared,
}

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
            sel_disk: None,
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
            thumbs: Thumbs::load(),
            repair: None,
            rstate: Default::default(),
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
        self.fields = ["Yax".into(), "secret".into(), "MIMI-PC".into()];
        self.drivers_scanned = true;
        let mk = |n: &str, c: &str, st: LoadState| Driver { inf: PathBuf::from(n), name: n.into(), class: c.into(), checked: true, load: st };
        self.drivers = vec![
            mk("IntelRST / iaStorVD.inf", "SCSIAdapter", LoadState::Loaded),
            mk("Realtek LAN / rt640x64.inf", "Net", LoadState::Loaded),
            mk("NVIDIA / nv_dispi.inf", "Display", LoadState::Skipped),
            mk("Realtek Audio / HDXRT.inf", "MEDIA", LoadState::Skipped),
            mk("Intel Wi-Fi / Netwtw10.inf", "Net", LoadState::Failed),
        ];
        self.drivers[3].checked = false;
        self.enter(s);
        if self.disks.is_empty() || s != Screen::Disk {
            self.disks = vec![
                Disk { num: 0, model: "Samsung SSD 970 EVO Plus".into(), size: 512_110_190_592, bus: "NVMe", is_media: false },
                Disk { num: 1, model: "WDC WD10EZEX".into(), size: 1_000_204_886_016, bus: "SATA", is_media: false },
                Disk { num: 2, model: "SanDisk Ultra".into(), size: 30_752_636_928, bus: "USB", is_media: true },
            ];
        }
        self.sel_disk = Some(0);
        self.skip_typing = true;
        {
            let mut p = self.prog.lock().unwrap();
            p.pct = 46.0;
            p.step = 1;
            p.label = if s == Screen::Post { "Ставлю Firefox".into() } else { sys::STEPS[1].into() };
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
            Screen::Drivers | Screen::Disk | Screen::Apps | Screen::Look => Some(Act::Next),
            _ => None,
        }
    }

    fn enter(&mut self, s: Screen) {
        self.screen = s;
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
            Screen::Disk => self.refresh_disks(),
            Screen::Repair => self.repair = sys::find_installed(self.real_repair()),
            Screen::Done => self.done_at = Some(Instant::now()),
            Screen::PostDone => self.done_at = Some(Instant::now()),
            _ => {}
        }
        if self.sound { crate::audio::play(line(s).key); }
    }

    fn refresh_disks(&mut self) {
        // номер в списке мог сдвинуться (вынули или вставили флешку): ищем тот же самый диск
        let was = self.sel_disk.and_then(|i| self.disks.get(i)).map(|d| (d.num, d.size, d.model.clone()));
        self.disks = sys::list_disks();
        // показ без прав администратора дисков не видит: образцы, установка в нём всё равно ненастоящая
        if self.mode == Mode::Demo && self.disks.is_empty() {
            let d = |num: u32, model: &str, gb: u64, bus: &'static str, is_media: bool| sys::Disk { num, model: model.into(), size: gb << 30, bus, is_media };
            self.disks = vec![d(0, "Samsung SSD 980", 931, "NVMe", false), d(1, "WDC WD10EZEX", 931, "SATA", false), d(2, "MimiOS USB", 29, "USB", true)];
        }
        self.sel_disk = was.and_then(|w| self.disks.iter().position(|d| !d.is_media && (d.num, d.size, d.model.clone()) == w));
        if self.sel_disk.is_none() {
            self.sel_disk = self.disks.iter().position(|d| !d.is_media);
        }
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
        let d = &self.disks[self.sel_disk.unwrap()];
        let plan = sys::Plan {
            disk: d.num,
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
        format!("apps={}\ntheme={}\nwall={}\navatar={}\nrotate={}\n", apps.join(","), ["auto", "light", "dark"][self.theme as usize],
                WALLS[self.wall], if self.avatar == 0 { "astolfo" } else { "mimi" }, if self.rotate { 1 } else { 0 })
    }

    fn start_post(&mut self) {
        let steps = sys::post_steps(&self.post_dir);
        let p = self.prog.clone();
        let dir = self.post_dir.clone();
        let demo = !dir.join("steps.txt").exists();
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
                self.panel_msg = "Экраны обновлены".into();
                self.screen_cmd = Some(Cmd::Find);
            }
            Act::Next => self.next(),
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
            Act::Disk(i) => {
                if self.disks.get(i).map(|d| !d.is_media).unwrap_or(false) { self.sel_disk = Some(i); }
            }
            Act::Refresh => self.refresh_disks(),
            Act::Field(i) => self.field = i,
            Act::Install => self.start_install(),
            Act::Reboot => {
                // во время спасения файлов или правки реестра перезагрузка оборвала бы работу на середине
                if self.screen == Screen::Repair && self.rstate.lock().unwrap().busy.is_some() { self.msg = "Подождите: работа ещё идёт".into(); }
                else { self.reboot(); }
            }
            Act::Cmd => crate::open_cmd(),
            Act::Retry => self.enter(Screen::Disk),
            Act::Close => self.quit = true,
            Act::Layout => crate::next_layout(),
            Act::App(i) => { if let Some(a) = self.apps.get_mut(i) { *a = !*a; } }
            Act::Theme(t) => self.theme = t,
            Act::Wall(i) => self.wall = i,
            Act::Avatar(i) => self.avatar = i,
            Act::Rotate => self.rotate = !self.rotate,
            Act::Repair => self.enter(Screen::Repair),
            Act::RShell | Act::RReset | Act::RRescue => {
                if let Some(inst) = self.repair.clone() {
                    if self.rstate.lock().unwrap().busy.is_none() {
                        let job = match a { Act::RShell => sys::RepairJob::Shell(!inst.shell_on), Act::RReset => sys::RepairJob::Reset, _ => sys::RepairJob::Rescue };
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
            Screen::Disk if self.sel_disk.is_none() => self.msg = "Выбери диск из списка".into(),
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

    /// выбрать диск и перевести на него фокус: иначе Enter вернул бы выбор на диск, где фокус остался
    fn pick_disk(&mut self, i: usize) {
        self.sel_disk = Some(i);
        self.want_focus = Some(Act::Disk(i));
    }

    fn back(&mut self) {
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
        if self.screen == Screen::Disk && self.disks.len() > 4 && delta != 0 { self.key(if delta < 0 { 0x28 } else { 0x26 }, false); }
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
        match vk {
            TAB if n > 0 => {
                self.focus = if shift { (self.focus + n - 1) % n } else { (self.focus + 1) % n };
                if let Act::Field(i) = self.focusables[self.focus] { self.field = i; }
            }
            ENTER => {
                if !self.typing_done() { self.skip_typing = true; }
                match self.focusables.get(self.focus).copied() {
                    Some(Act::Field(_)) | None => self.next(),
                    Some(Act::Disk(i)) if self.sel_disk == Some(i) => self.next(),
                    Some(a) => self.act(a),
                }
            }
            SPACE => {
                if let Some(a @ (Act::Driver(_) | Act::Disk(_) | Act::Sound | Act::RShell | Act::RReset | Act::RRescue | Act::App(_) | Act::Theme(_) | Act::Wall(_) | Act::Avatar(_) | Act::Rotate)) = self.focusables.get(self.focus).copied() { self.act(a); }
            }
            UP | DOWN if self.screen == Screen::Disk && !self.disks.is_empty() => {
                let cur = self.sel_disk.unwrap_or(0) as i32;
                let mut i = cur;
                loop {
                    i += if vk == UP { -1 } else { 1 };
                    if i < 0 || i >= self.disks.len() as i32 { break; }
                    if !self.disks[i as usize].is_media { self.pick_disk(i as usize); break; }
                }
            }
            ESC => self.back(),
            0x08 => self.backspace(),
            _ => {}
        }
    }

    /// стереть последний символ поля (Backspace приходит как клавиша, а не как символ)
    fn backspace(&mut self) {
        if self.screen != Screen::Account { return; }
        self.fields[self.field].pop();
        self.msg.clear();
    }

    pub fn char(&mut self, c: char) {
        if self.panel || self.screen != Screen::Account { return; }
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
        let p = self.prog.lock().unwrap().clone();
        match self.screen {
            Screen::Installing if p.error.is_some() => { self.msg = p.error.clone().unwrap(); let m = self.msg.clone(); self.enter(Screen::Error); self.msg = m; }
            Screen::Installing if p.done => self.enter(Screen::Done),
            Screen::Post if p.done => self.enter(Screen::PostDone),
            Screen::Done => {
                if self.done_at.map(|t| t.elapsed().as_secs() >= 15).unwrap_or(false) { self.reboot(); }
            }
            Screen::PostDone => {
                if self.done_at.map(|t| t.elapsed().as_secs() >= 25).unwrap_or(false) { self.quit = true; }
            }
            _ => {}
        }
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
            (true, Act::Install) => (DANGER, CARD),
            (true, _) => (ACCENT, CARD),
            (false, _) => (CHIP, ACCENT),
        };
        if self.focused(a) {
            c.rrect_stroke(x - 4.0, y - 4.0, w + 8.0, h + 8.0, 29.0, 2.0, ACCENT.alpha(140));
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
                c.rrect(x, 52.0, 42.0, 8.0, 4.0, if k <= i { ACCENT } else { Rgba::rgb(226, 211, 206) });
            }
        }

        // какой экран: щелчок открывает выбор
        {
            let label = if self.mons.len() > 1 { format!("Экран {} из {}", self.mon + 1, self.mons.len()) } else { "Экран".to_string() };
            let w = c.text_width(&f.semibold, 15.0, &label) + 54.0;
            if self.focused(Act::Screens) { c.rrect_stroke(CX0 - 3.0, 37.0, w + 6.0, 40.0, 20.0, 2.0, ACCENT.alpha(140)); }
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
        c.rrect(56.0, 206.0, 420.0, LH - 206.0 + 60.0, 32.0, Rgba::rgb(248, 210, 218));
        let talking = !self.typing_done() && t > 0.2;
        let dt = self.imgs.at.elapsed().as_secs_f32();
        self.imgs.at = Instant::now();
        if self.imgs.last != Some(fc) { self.imgs.last = Some(fc); self.imgs.changed = Instant::now(); self.imgs.life.bump(1.0); }
        let since = self.imgs.changed.elapsed().as_secs_f32();
        let (hx, hy) = (290.0, LH - fh * 0.82);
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
            let feet = if cut { LH + 14.0 } else { LH - 36.0 };
            if !cut { c.rrect(290.0 - lw * 0.3, LH - 50.0, lw * 0.6, 14.0, 7.0, Rgba(74, 47, 40, 40)); }
            c.doll(d, 290.0, feet, fh, (1.0 + e * 0.7, 1.0 - e), &motion);
        }

        // карточка
        c.soft_shadow(CX0, CY0, CX1 - CX0, CY1 - CY0, 32.0, 22.0, 34);
        c.rrect(CX0, CY0, CX1 - CX0, CY1 - CY0, 32.0, CARD);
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
            Screen::Disk => self.draw_disks(c, body_y),
            Screen::Account => self.draw_account(c, body_y),
            Screen::Apps => self.draw_apps(c, body_y),
            Screen::Repair => self.draw_repair(c, body_y),
            Screen::Look => self.draw_look(c, body_y),
            Screen::Confirm => self.draw_confirm(c, body_y),
            Screen::Installing | Screen::Post => self.draw_progress(c, body_y),
            Screen::Done | Screen::PostDone => self.draw_done(c),
            Screen::Error => self.draw_error(c, body_y),
        }

        // последним в очереди Tab: первым в фокусе остаётся содержимое шага
        self.focusables.push(Act::Screens);

        // сообщение под карточкой
        if !self.msg.is_empty() && self.screen != Screen::Error {
            let m = self.msg.clone();
            let tw = c.text_width(&self.fonts.semibold, 16.0, &m);
            c.rrect(CX0, CY1 + 24.0, tw + 36.0, 36.0, 18.0, CHIP);
            c.text(&self.fonts.semibold, 16.0, CX0 + 18.0, CY1 + 48.0, ACCENT, &m);
        }
        // подсказка
        if self.mode != Mode::FirstLogon {
            let hint = "Shift+F10 — командная строка";
            let w = c.text_width(&self.fonts.medium, 14.0, hint);
            c.text(&self.fonts.medium, 14.0, CX1 - w, LH - 26.0, MUTED, hint);
        }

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
        let (w, h) = (820.0, 508.0);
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
                if self.focused(a) { c.rrect_stroke(mx - 4.0, my - 4.0, mw + 8.0, mh + 8.0, 18.0, 2.0, ACCENT.alpha(140)); }
                c.rrect(mx, my, mw, mh, 14.0, if on { ACCENT } else { CARD });
                if !on { c.rrect_stroke(mx, my, mw, mh, 14.0, 1.5, LINE); }
                let cx = mx + mw / 2.0;
                c.text_center(&f.extrabold, 34.0, cx, my + mh / 2.0 + 2.0, if on { CARD } else { INK }, &(i + 1).to_string());
                c.text_center(&f.semibold, 13.5, cx, my + mh / 2.0 + 25.0, if on { CARD } else { MUTED }, &format!("{} × {}", m.w, m.h));
                if !m.name.is_empty() && mw > 150.0 { c.text_center(&f.medium, 12.0, cx, my + mh / 2.0 + 43.0, if on { CARD } else { MUTED }, &m.name); }
                self.hit(mx, my, mw, mh, a);
            }
        }
        // разрешение выбранного экрана
        let ry = y + 326.0;
        if let Some((at, ..)) = &self.trial {
            let left = 12u64.saturating_sub(at.elapsed().as_secs());
            c.text(&f.semibold, 17.0, x + 44.0, ry + 8.0, INK, "Всё хорошо видно?");
            c.text(&f.medium, 15.0, x + 44.0, ry + 32.0, MUTED, &format!("Если не ответить, прежнее разрешение вернётся через {left} с"));
            let bw = self.button(c, x + 44.0, ry + 50.0, "Оставить", true, Act::KeepRes);
            self.button(c, x + 44.0 + bw + 14.0, ry + 50.0, "Вернуть", false, Act::UndoRes);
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
                if self.focused(a) { c.rrect_stroke(rx - 3.0, yy - 3.0, tw + 6.0, 38.0, 19.0, 2.0, ACCENT.alpha(140)); }
                c.rrect(rx, yy, tw, 32.0, 16.0, if on { ACCENT } else { BG });
                c.text(&f.semibold, 14.0, rx + 14.0, yy + 21.0, if on { CARD } else { INK }, &label);
                self.hit(rx, yy, tw, 32.0, a);
                rx += tw + 8.0;
            }
        }
        let by = y + h - 82.0;
        let bw = self.button(c, x + 44.0, by, "Готово", true, Act::ScreensOk);
        if crate::live(self.mode) { self.button(c, x + 44.0 + bw + 14.0, by, "Найти экраны", false, Act::FindMon); }
        if !self.panel_msg.is_empty() {
            let m = self.panel_msg.clone();
            let tw = c.text_width(&f.medium, 15.0, &m);
            c.text(&f.medium, 15.0, x + w - 44.0 - tw, by + 31.0, MUTED, &m);
        }
    }

    fn bottom_buttons(&mut self, c: &mut Canvas, back: bool, next_label: &str, next: Act) {
        let y = CY1 - 86.0;
        let w = self.button(c, CX0 + 48.0, y, next_label, true, next);
        if back { self.button(c, CX0 + 48.0 + w + 14.0, y, "Назад", false, Act::Back); }
    }

    fn draw_welcome(&mut self, c: &mut Canvas) {
        let y = CY1 - 86.0;
        let w = self.button(c, CX0 + 48.0, y, "Начнём", true, Act::Next);
        let label = if self.sound { "Звук включён" } else { "Без звука" };
        self.button(c, CX0 + 48.0 + w + 14.0, y, label, false, Act::Sound);
        // починка уже установленной системы: тихая ссылка справа
        let t = "Починить MimiOS";
        let f = self.fonts;
        let tw = c.text_width(&f.semibold, 16.0, t);
        let (lx, ly) = (CX1 - 48.0 - tw, y + 32.0);
        if self.focused(Act::Repair) { c.rrect_stroke(lx - 10.0, y + 6.0, tw + 20.0, 38.0, 19.0, 2.0, ACCENT.alpha(140)); }
        c.text(&f.semibold, 16.0, lx, ly, MUTED, t);
        c.rrect(lx, ly + 5.0, tw, 1.2, 0.6, Rgba::rgb(214, 194, 188));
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
                c.rrect(x, y0, w, 84.0, 16.0, Rgba::rgb(251, 246, 245));
                c.text(&f.semibold, 17.0, x + 20.0, y0 + 36.0, INK, "Установленная MimiOS не найдена");
                c.text(&f.medium, 15.0, x + 20.0, y0 + 62.0, MUTED, "Ищу папку Windows\\MimiOS на дисках этого компьютера");
            }
            Some(inst) => {
                c.text(&f.semibold, 14.0, x, y0 + 6.0, MUTED, &format!("Система на диске {}:  ·  пользователи: {}", inst.letter, if inst.users.is_empty() { "нет".into() } else { inst.users.join(", ") }));
                let rows: [(&str, &str, &str, Act); 3] = [
                    if inst.shell_on { ("Выключить оболочку Mimi", "Вход с обычной панелью задач Windows", "Выключить", Act::RShell) }
                    else { ("Оболочка Mimi выключена", "Вход сейчас с панелью задач Windows", "Включить", Act::RShell) },
                    ("Сбросить настройки Mimi", "Как после установки, файлы на месте", "Сбросить", Act::RReset),
                    ("Спасти файлы на флешку", "Документы, рабочий стол, фото → MimiRescue", "Скопировать", Act::RRescue),
                ];
                let rh = 52.0;
                for (k, (t, d, b, a)) in rows.iter().enumerate() {
                    let ry = y0 + 18.0 + k as f32 * (rh + 6.0);
                    let foc = self.focused(*a);
                    c.rrect(x, ry, w, rh, 14.0, if foc { CHIP } else { Rgba::rgb(251, 246, 245) });
                    c.text(&f.semibold, 15.5, x + 18.0, ry + 22.0, INK, t);
                    c.text(&f.medium, 13.0, x + 18.0, ry + 41.0, MUTED, d);
                    let busy = st.busy.is_some();
                    let bw = c.text_width(&f.semibold, 14.5, b) + 32.0;
                    let bx = x + w - 10.0 - bw;
                    c.rrect(bx, ry + 9.0, bw, 34.0, 17.0, if busy { Rgba::rgb(238, 226, 223) } else if *a == Act::RShell && !inst.shell_on { ACCENT } else { CARD });
                    if !busy && !(*a == Act::RShell && !inst.shell_on) { c.rrect_stroke(bx + 0.5, ry + 9.5, bw - 1.0, 33.0, 16.5, 1.2, LINE); }
                    let fg = if busy { MUTED } else if *a == Act::RShell && !inst.shell_on { CARD } else { ACCENT };
                    c.text_center(&f.semibold, 14.5, bx + bw / 2.0, ry + 31.0, fg, b);
                    // и во время работы: иначе Tab сбивается
                    self.hit(x, ry, w, rh, *a);
                }
            }
        }
        let y = CY1 - 86.0;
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
            c.rrect(x, y0, w, rh * 2.0, 16.0, Rgba::rgb(251, 246, 245));
            c.text(&f.semibold, 17.0, x + 20.0, y0 + 36.0, INK, "Папка Drivers на флешке не найдена");
            c.text(&f.medium, 15.0, x + 20.0, y0 + 62.0, MUTED, "Положи драйверы (.inf) в X:\\Drivers или выбери папку вручную");
        } else {
            let total = self.drivers.len();
            let loaded = self.drivers.iter().filter(|d| d.load == LoadState::Loaded).count();
            let chosen = self.drivers.iter().filter(|d| d.checked).count();
            let info = format!("Найдено: {total} · В систему: {chosen} · Загружено в установщик: {loaded}");
            c.text(&f.semibold, 14.0, x, y0 + 14.0, MUTED, &info);
            let y1 = y0 + 28.0;
            for (k, i) in (self.drv_scroll..total.min(self.drv_scroll + rows)).enumerate() {
                let d = self.drivers[i].clone();
                let ry = y1 + k as f32 * rh;
                let foc = self.focused(Act::Driver(i));
                c.rrect(x, ry, w, rh - 6.0, 12.0, if foc { CHIP } else { Rgba::rgb(251, 246, 245) });
                c.rrect(x + 12.0, ry + 9.0, 20.0, 20.0, 6.0, if d.checked { ACCENT } else { CARD });
                if !d.checked { c.rrect_stroke(x + 12.0, ry + 9.0, 20.0, 20.0, 6.0, 1.5, Rgba::rgb(206, 186, 180)); }
                if d.checked { c.check(x + 12.0, ry + 9.0, 20.0, CARD); }
                let name: String = d.name.chars().take(52).collect();
                c.text(&f.semibold, 16.0, x + 44.0, ry + 25.0, INK, &name);
                let (st, col) = match d.load {
                    LoadState::Loaded => ("загружен", OK),
                    LoadState::Loading => ("загружаю…", ACCENT),
                    LoadState::Failed => ("не подошёл", DANGER),
                    _ => ("", MUTED),
                };
                let cls = if d.class.is_empty() { "?" } else { d.class.as_str() };
                let tag = if st.is_empty() { cls.to_string() } else { format!("{cls} · {st}") };
                let tw = c.text_width(&f.medium, 14.0, &tag);
                c.text(&f.medium, 14.0, x + w - tw - 14.0, ry + 24.0, col, &tag);
                self.hit(x, ry, w, rh - 6.0, Act::Driver(i));
            }
            if total > rows {
                let more = format!("{}–{} из {} · колесо мыши", self.drv_scroll + 1, (self.drv_scroll + rows).min(total), total);
                let tw = c.text_width(&self.fonts.medium, 14.0, &more);
                c.text(&self.fonts.medium, 14.0, x + w - tw, y0 + 14.0, MUTED, &more);
            }
        }
        let y = CY1 - 86.0;
        let w1 = self.button(c, CX0 + 48.0, y, "Дальше", true, Act::Next);
        let w2 = self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Добавить папку…", false, Act::AddDriver);
        self.button(c, CX0 + 48.0 + w1 + w2 + 28.0, y, "Назад", false, Act::Back);
    }

    fn draw_disks(&mut self, c: &mut Canvas, y0: f32) {
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        let rh = 60.0;
        if self.disks.is_empty() {
            c.rrect(x, y0, w, 96.0, 16.0, DANGER_CHIP);
            c.text(&self.fonts.semibold, 17.0, x + 20.0, y0 + 38.0, INK, "Не вижу ни одного диска");
            c.text(&self.fonts.medium, 15.0, x + 20.0, y0 + 66.0, MUTED, "Вернись назад и добавь драйвер контроллера (RAID, Intel RST, NVMe)");
        }
        // видно четыре диска; список едет за выбранным
        let first = self.sel_disk.map(|i| (i + 1).saturating_sub(4)).unwrap_or(0);
        if self.disks.len() > 4 {
            let t = format!("Показаны {}–{} из {}, листать стрелками или колесом", first + 1, first + 4, self.disks.len());
            c.text(&self.fonts.medium, 14.0, x + 4.0, y0 + 4.0 * (rh + 8.0) + 12.0, MUTED, &t);
        }
        for (i, d) in self.disks.clone().iter().enumerate().skip(first).take(4) {
            let ry = y0 + (i - first) as f32 * (rh + 8.0);
            let sel = self.sel_disk == Some(i);
            let bg = if d.is_media { Rgba::rgb(245, 239, 237) } else if sel { CHIP } else { Rgba::rgb(251, 246, 245) };
            c.rrect(x, ry, w, rh, 16.0, bg);
            if sel { c.rrect_stroke(x, ry, w, rh, 16.0, 2.0, ACCENT); }
            c.circle(x + 26.0, ry + rh / 2.0, 10.0, if sel { ACCENT } else { CARD });
            if !sel { c.rrect_stroke(x + 16.0, ry + rh / 2.0 - 10.0, 20.0, 20.0, 10.0, 1.5, Rgba::rgb(206, 186, 180)); }
            if sel { c.circle(x + 26.0, ry + rh / 2.0, 4.0, CARD); }
            let ink = if d.is_media { MUTED } else { INK };
            let model: String = d.model.chars().take(40).collect();
            c.text(&self.fonts.bold, 18.0, x + 50.0, ry + 27.0, ink, &format!("Диск {} · {}", d.num, model));
            let mut info = format!("{}", sys::gib(d.size));
            if !d.bus.is_empty() { info.push_str(&format!(" · {}", d.bus)); }
            if d.is_media { info.push_str(" · это установочная флешка"); }
            c.text(&self.fonts.medium, 15.0, x + 50.0, ry + 48.0, MUTED, &info);
            if !d.is_media { self.hit(x, ry, w, rh, Act::Disk(i)); }
        }
        let y = CY1 - 86.0;
        let w1 = self.button(c, CX0 + 48.0, y, "Дальше", true, Act::Next);
        let w2 = self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Обновить", false, Act::Refresh);
        self.button(c, CX0 + 48.0 + w1 + w2 + 28.0, y, "Назад", false, Act::Back);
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
            c.rrect(fx, fy + 24.0, fw, 50.0, 14.0, Rgba::rgb(251, 246, 245));
            c.rrect_stroke(fx, fy + 24.0, fw, 50.0, 14.0, if active { 2.0 } else { 1.2 }, if active { ACCENT } else { LINE });
            let shown = if i == 1 { "•".repeat(self.fields[i].chars().count()) } else { self.fields[i].clone() };
            let tw = c.text(&self.fonts.semibold, 19.0, fx + 18.0, fy + 56.0, INK, &shown);
            if active && blink { c.rrect(fx + 20.0 + tw, fy + 37.0, 2.0, 24.0, 1.0, ACCENT); }
            self.hit(fx, fy + 24.0, fw, 50.0, Act::Field(i));
        }
        let lay = format!("Раскладка: {} · сменить", crate::layout_name());
        let lw = c.text_width(&self.fonts.semibold, 15.0, &lay) + 32.0;
        let (lx, ly) = (x + fw + 24.0, y0 + 116.0);
        c.rrect(lx, ly, lw, 40.0, 20.0, CHIP);
        c.text(&self.fonts.semibold, 15.0, lx + 16.0, ly + 26.0, ACCENT, &lay);
        self.hit(lx, ly, lw, 40.0, Act::Layout);
        let y = CY1 - 86.0;
        let w = self.button(c, CX0 + 48.0, y, "Дальше", true, Act::Next);
        self.button(c, CX0 + 48.0 + w + 14.0, y, "Назад", false, Act::Back);
        // фокус по Tab попадает в поля
        if let Some(Act::Field(i)) = self.focusables.get(self.focus).copied() { self.field = i; }
    }

    /// пилюля-переключатель: Some(ширина)
    fn chip(&mut self, c: &mut Canvas, x: f32, y: f32, label: &str, on: bool, a: Act) -> f32 {
        let f = self.fonts;
        let h = 38.0;
        let tw = c.text_width(&f.semibold, 16.0, label);
        let w = tw + if on { 58.0 } else { 36.0 };
        if self.focused(a) { c.rrect_stroke(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 22.0, 2.0, ACCENT.alpha(140)); }
        if on {
            c.rrect(x, y, w, h, 19.0, ACCENT);
            c.check(x + 14.0, y + 10.0, 18.0, CARD);
            c.text(&f.semibold, 16.0, x + 40.0, y + 25.0, CARD, label);
        } else {
            c.rrect(x, y, w, h, 19.0, Rgba::rgb(251, 246, 245));
            c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 19.0, 1.2, LINE);
            c.text(&f.semibold, 16.0, x + 18.0, y + 25.0, INK, label);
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
            let cw = c.text_width(&f.semibold, 16.0, APPS[i].0) + if on { 58.0 } else { 36.0 };
            if x + cw > x0 + w { x = x0; y += 46.0; }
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
        c.text(&f.semibold, 14.0, x + 2.0, y0 + 10.0, MUTED, "Тема");
        let theme = self.theme;
        let mut cx = x;
        cx += self.chip(c, cx, y0 + 20.0, "По времени суток", theme == 0, Act::Theme(0)) + 8.0;
        cx += self.chip(c, cx, y0 + 20.0, "Светлая", theme == 1, Act::Theme(1)) + 8.0;
        self.chip(c, cx, y0 + 20.0, "Тёмная", theme == 2, Act::Theme(2));
        // аватары кружками
        let ax = x + w - 252.0;
        c.text(&f.semibold, 14.0, ax + 2.0, y0 + 10.0, MUTED, "Аватар");
        let scale = c.s;
        for k in 0..2 {
            let bx = ax + k as f32 * 130.0;
            let sel = self.avatar == k;
            let a = Act::Avatar(k);
            let bw = 122.0;
            if self.focused(a) { c.rrect_stroke(bx - 3.0, y0 + 15.0, bw + 6.0, 54.0, 26.0, 2.0, ACCENT.alpha(140)); }
            c.rrect(bx, y0 + 18.0, bw, 48.0, 24.0, if sel { CHIP } else { Rgba::rgb(251, 246, 245) });
            if sel { c.rrect_stroke(bx, y0 + 18.0, bw, 48.0, 24.0, 2.0, ACCENT); }
            if let Some(img) = self.thumbs.get(6 + k, scale) { let img = img.clone(); c.image_phys(&img, bx + 4.0, y0 + 22.0); }
            c.text(&f.semibold, 16.0, bx + 54.0, y0 + 48.0, INK, if k == 0 { "Astolfo" } else { "Mimi" });
            self.hit(bx, y0 + 18.0, bw, 48.0, a);
        }
        // обои
        let wy = y0 + 92.0;
        c.text(&f.semibold, 14.0, x + 2.0, wy, MUTED, "Обои");
        let rl = "Менять каждый день";
        let rw = c.text_width(&f.semibold, 14.0, rl) + 40.0;
        let (rx, ry) = (x + w - rw, wy - 20.0);
        if self.focused(Act::Rotate) { c.rrect_stroke(rx - 3.0, ry - 3.0, rw + 6.0, 34.0, 17.0, 2.0, ACCENT.alpha(140)); }
        c.rrect(rx + 4.0, ry + 7.0, 16.0, 16.0, 5.0, if self.rotate { ACCENT } else { CARD });
        if self.rotate { c.check(rx + 4.0, ry + 7.0, 16.0, CARD); } else { c.rrect_stroke(rx + 4.0, ry + 7.0, 16.0, 16.0, 5.0, 1.5, Rgba::rgb(206, 186, 180)); }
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
            if sel { c.rrect_stroke(tx - 3.0, ty - 3.0, tw + 6.0, WALL_H + 6.0, 11.0, 2.5, ACCENT); }
            else if self.focused(a) { c.rrect_stroke(tx - 3.0, ty - 3.0, tw + 6.0, WALL_H + 6.0, 11.0, 2.0, ACCENT.alpha(140)); }
            self.hit(tx, ty, tw, WALL_H, a);
        }
        let y = CY1 - 86.0;
        let w1 = self.button(c, CX0 + 48.0, y, "Дальше", true, Act::Next);
        self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Назад", false, Act::Back);
    }

    fn draw_confirm(&mut self, c: &mut Canvas, y0: f32) {
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        if let Some(d) = self.sel_disk.and_then(|i| self.disks.get(i)).cloned() {
            c.rrect(x, y0, w, 112.0, 16.0, DANGER_CHIP);
            c.text(&self.fonts.bold, 18.0, x + 20.0, y0 + 34.0, INK, &format!("Диск {} · {} · {}", d.num, d.model, sys::gib(d.size)));
            c.text(&self.fonts.medium, 15.0, x + 20.0, y0 + 62.0, Rgba::rgb(150, 40, 60), "Все разделы и файлы на этом диске будут удалены.");
            let fw = if sys::is_uefi() || self.mode != Mode::Pe { "UEFI, разметка GPT" } else { "BIOS, разметка MBR" };
            c.text(&self.fonts.medium, 15.0, x + 20.0, y0 + 88.0, MUTED, &format!("Пользователь: {} · Компьютер: {} · {}", self.fields[0].trim(), self.fields[2].trim().to_uppercase(), fw));
            let n = self.apps.iter().filter(|a| **a).count();
            let progs = if n == 0 { "без доп. программ".to_string() } else { format!("программ: {n}") };
            c.text(&self.fonts.medium, 15.0, x + 4.0, y0 + 140.0, MUTED, &format!("После установки: {progs} · тема {} · аватар {}",
                ["по времени суток", "светлая", "тёмная"][self.theme as usize], if self.avatar == 0 { "Astolfo" } else { "Mimi" }));
        }
        let y = CY1 - 86.0;
        let w = self.button(c, CX0 + 48.0, y, "Стереть и установить", true, Act::Install);
        self.button(c, CX0 + 48.0 + w + 14.0, y, "Назад", false, Act::Back);
    }

    fn draw_progress(&mut self, c: &mut Canvas, y0: f32) {
        let p = self.prog.lock().unwrap().clone();
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        let y = y0 + 6.0;
        c.rrect(x, y, w, 14.0, 7.0, Rgba::rgb(240, 228, 225));
        c.rrect(x, y, (w * p.pct / 100.0).max(14.0), 14.0, 7.0, ACCENT);
        let pct = format!("{:.0}%", p.pct);
        c.text(&self.fonts.extrabold, 40.0, x, y + 72.0, INK, &pct);
        c.text(&self.fonts.semibold, 18.0, x + 110.0, y + 64.0, MUTED, &p.label);
        if self.screen == Screen::Installing {
            for (i, st) in sys::STEPS.iter().enumerate() {
                let done = i < p.step;
                let cur = i == p.step;
                let col = if done { OK } else if cur { ACCENT } else { Rgba::rgb(216, 198, 192) };
                let ry = y + 104.0 + i as f32 * 27.0;
                c.circle(x + 8.0, ry, 8.0, col);
                if done { c.check(x, ry - 8.0, 16.0, CARD); }
                c.text(if cur { &self.fonts.bold } else { &self.fonts.medium }, 16.0, x + 26.0, ry + 6.0, if done || cur { INK } else { MUTED }, st);
            }
        }
    }

    fn draw_done(&mut self, c: &mut Canvas) {
        let left = self.done_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let y = CY1 - 86.0;
        if self.screen == Screen::Done {
            let s = 15u64.saturating_sub(left);
            self.button(c, CX0 + 48.0, y, &format!("Перезагрузить сейчас ({s})"), true, Act::Reboot);
        } else {
            self.button(c, CX0 + 48.0, y, "Поехали!", true, Act::Close);
        }
    }

    fn draw_error(&mut self, c: &mut Canvas, y0: f32) {
        let (x, w) = (CX0 + 48.0, CX1 - CX0 - 96.0);
        c.rrect(x, y0, w, 150.0, 16.0, DANGER_CHIP);
        let lines = c.wrap(&self.fonts.medium, 14.0, &self.msg, w - 40.0);
        for (i, l) in lines.iter().take(7).enumerate() {
            c.text(&self.fonts.medium, 14.0, x + 20.0, y0 + 28.0 + i as f32 * 19.0, Rgba::rgb(120, 30, 50), l);
        }
        let y = CY1 - 86.0;
        let w1 = self.button(c, CX0 + 48.0, y, "Попробовать снова", true, Act::Retry);
        let w2 = self.button(c, CX0 + 48.0 + w1 + 14.0, y, "Командная строка", false, Act::Cmd);
        self.button(c, CX0 + 48.0 + w1 + w2 + 28.0, y, "Перезагрузить", false, Act::Reboot);
    }
}
