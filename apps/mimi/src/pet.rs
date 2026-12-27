//! Mimi на рабочем столе: стоит и дышит над доком, гуляет, садится, залезает на док,
//! потягивается, машет, грызёт косточку, ловит курсор, радуется, когда её гладят,
//! засыпает, когда вы отошли, и замечает, что творится в системе (флешка, зарядка,
//! интернет, поздний час, долгая работа). Её можно взять мышью и уронить.

use crate::gfx::{Rgba, F};
use crate::puppet::{self, Kind, Life, Puppet};
use crate::scene::{self, Scene};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use tiny_skia::Transform;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WIN_W: f32 = 270.0;
const WIN_H: f32 = 326.0 + LOW;
/// запас под ногами: на боку окна тело висит ниже точки опоры
const LOW: f32 = 64.0;
/// единица рисунка на четвереньках против стоящей Mimi
const CRAWL: f32 = 1.2;
/// радиус, по которому Mimi переваливается через угол окна
const BEND: f32 = 40.0;
const PET_H: f32 = 150.0;
/// в покое кадр рисуется раз в столько мс: чаще — пока моргает, говорит или виляет хвостом, реже — когда только дышит
const CALM: (u32, u32) = (40, 75);
/// Кадры движения: около 60 в секунду на любом мониторе. На 240 Гц Mimi рисовалась 240 раз в секунду,
/// хотя за такой кадр сдвигается на долю точки
const STEP: std::time::Duration = std::time::Duration::from_micros(12_800);
const SIT_H: f32 = 118.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Idle,
    Walk { to: f32 },
    Sit { until: f64 },
    /// сидит на доке
    Perch { until: f64 },
    Sleep,
    Hop { t0: f64 },
    Stretch { t0: f64 },
    Wave { t0: f64 },
    Eat { t0: f64 },
    Pat { t0: f64 },
    Chase { until: f64 },
    /// танцует под музыку
    Dance { t0: f64 },
    Drag { gx: f32, gy: f32 },
    Fall { vx: f32, vy: f32 },
    Land { t0: f64 },
    /// лезет по боковой стороне окна наверх; left — по левой
    Climb { win: isize, left: bool, turn: f32 },
    Work,
    /// сценка: геймпад, какао, книга, отдых лёжа, радость
    Play { what: Scene, t0: f64, until: f64 },
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Goal { None, Dock, Window { win: isize, left: bool } }

const STRETCH: f64 = 1.9;
const WAVE: f64 = 1.6;
const EAT: f64 = 4.5;
const PAT: f64 = 1.8;

/// реплики: (имя файла голоса, текст)
const CLICK: &[(&str, &str)] = &[
    ("pet_click_1", "Ой! Привет-привет!"),
    ("pet_click_2", "Щекотно!"),
    ("pet_click_3", "Я тут, если что."),
    ("pet_click_4", "Гав! То есть… привет."),
    ("pet_click_5", "Чем займёмся?"),
];
/// реплики, которые открываются с уровнем
const GROWN: [(u32, &str); 8] = [
    (2, "Мы уже неплохо знаем друг друга."), (3, "С тобой время летит быстро."), (4, "Помню, как я тут только появилась."), (5, "Хочешь, покажу свои наряды? Они в Mimi Care."),
    (6, "Мне кажется, мы отличная команда."), (7, "Сколько всего мы уже сделали вместе!"), (8, "Я по тебе скучаю, когда компьютер выключен."), (10, "Я теперь совсем взрослая. Но косточку всё равно хочу."),
];

/// что сказать: обычная реплика (с голосом) или одна из открытых
fn chat_line() -> (Option<&'static str>, &'static str) {
    let l = crate::sys::diary::level(crate::sys::diary::xp()).0;
    let n = GROWN.iter().filter(|g| g.0 <= l).count();
    let i = rand_u32() as usize % (CHAT.len() + n);
    if i < CHAT.len() { (Some(CHAT[i].0), CHAT[i].1) } else { (None, GROWN[i - CHAT.len()].1) }
}

const CHAT: &[(&str, &str)] = &[
    ("pet_chat_1", "Не забудь попить воды."),
    ("pet_chat_2", "Может, сделаем перерыв?"),
    ("pet_chat_3", "Мне нравится твой рабочий стол."),
    ("pet_chat_4", "Если что-то потеряешь — нажми Win и напиши."),
];

pub struct Pet {
    hwnd: HWND,
    last_pos: (i32, i32),
    dolls: Vec<Puppet>,
    /// движения: дыхание, веки, взгляд, пружины волос и хвоста
    life: Life,
    drawn_at: f64,
    /// где Mimi была на прошлом кадре: по скорости отлетают волосы и уши
    drawn_xy: (f32, f32),
    last_kind: Kind,
    /// когда сменилась поза: новая поза упруго подпрыгивает
    kind_at: f64,
    /// пока идёт речь — рот двигается
    talk_until: f64,
    winked: f64,
    /// фаза шага: растёт с пройденным путём, а не со временем
    gait: f32,
    /// голова для ползания: тело рисует crawl
    head: Option<Puppet>,
    was_crawl: bool,
    scale: f32,
    /// размер из настроек: 0.8 / 1 / 1.25
    size: f32,
    /// ноги Mimi на экране, в пикселях
    x: f32,
    ground: f32,
    /// окно, на котором она сейчас, его место в прошлый раз и до какого времени там сидеть
    on: Option<(isize, RECT)>,
    on_until: f64,
    /// окно двигают: пока едет, кадры нужны чаще
    ride_at: f64,
    cover_at: f64,
    covered: u32,
    /// спрыгнула сама — на то же окно на лету не садится
    jumped: bool,
    y: f32,
    face_left: bool,
    state: State,
    goal: Goal,
    next_think: f64,
    last_tick: f64,
    bubble: Option<(String, f64)>,
    press: Option<(f32, f32, f64)>,
    drag_hist: Vec<(f64, f32, f32)>,
    /// скорость для волос и ушей, сглаженная: между кадрами 240 Гц мышь сдвигается рывками
    vel: (f32, f32),
    cpu: crate::sys::procs::CpuTotal,
    cpu_avg: f32,
    cpu_at: f64,
    menu: Menu,
    next_chat: f64,
    // поглаживание: курсор водят туда-сюда над Mimi
    pat_x: f32,
    pat_dir: f32,
    pat_n: Vec<f64>,
    // курсор рядом: можно поиграть
    near_since: Option<f64>,
    last_cursor: (i32, i32),
    chase_at: f64,
    // система
    sys_at: f64,
    last_ac: Option<bool>,
    batt_warned: bool,
    last_link: Option<bool>,
    active_since: f64,
    night_said: bool,
    open_drive: Option<(String, f64)>,
    was_away: bool,
    /// после прыжка сесть на док
    perch_after_hop: bool,
    /// после короткого действия вернуться на док
    perch_resume: bool,
    // музыка: с какого момента играет и когда затихла
    music_since: Option<f64>,
    quiet_since: Option<f64>,
    music_at: f64,
    level: f32,
    danced_at: f64,
    /// заснула на доке: там клубком не помещается
    perched_at_sleep: bool,
    worn: Option<crate::wear::Wear>,
    ev: Events,
    /// экран погашен, сеанс заблокирован: Mimi никто не видит
    dark: bool,
    locked: bool,
    /// через сколько мс в покое что-то сместится заметно глазу
    calm_ms: u32,
    last_motion: puppet::Motion,
}

/// что Mimi уже отметила: одно событие — одна реплика
#[derive(Default)]
struct Events {
    full: bool,
    /// обновилась: сказать, когда рабочий стол уже виден
    updated: bool,
    /// какой Новый год уже встретили
    year: u16,
    /// игра в окне: когда Mimi в последний раз играла рядом и когда игра точно шла
    game_at: f64,
    near_at: f64,
}

/// чем заняться самой: вечером — книга и какао, днём — что угодно
fn pastime(hour: u16, r: u32) -> (Scene, f64) {
    let secs = 24.0 + (r / 7 % 26) as f64;
    let calm = [Scene::Book, Scene::Cocoa];
    let any = [Scene::Lie, Scene::Pad, Scene::Book, Scene::Cocoa, Scene::Lie];
    (if hour >= 21 || hour < 7 { calm[r as usize % 2] } else { any[r as usize % 5] }, secs)
}

/// какой год встречают сейчас: первые десять минут 1 января
fn new_year(y: u16, mon: u16, day: u16, h: u16, min: u16) -> Option<u16> { (mon == 1 && day == 1 && h == 0 && min < 10).then_some(y) }

fn size_setting() -> f32 {
    // крупнее на 2K становятся только подписи, сама Mimi остаётся прежнего роста
    let k = host::hi_res(unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() });
    let size: f32 = match setting("PetSize").as_deref() { Some("small") => 0.8, Some("big") => 1.25, _ => 1.0 };
    size / k
}

/// как часто Mimi заговаривает сама: (от, до) в секундах; None — молчит
fn chat_every() -> Option<(f64, f64)> {
    match setting("PetChat").as_deref() {
        Some("never") => None,
        Some("rare") => Some((1800.0, 3600.0)),
        Some("often") => Some((300.0, 600.0)),
        _ => Some((900.0, 1800.0)),
    }
}

fn blank(now: f64) -> Pet {
    Pet {
        last_pos: (i32::MIN, i32::MIN),
        hwnd: std::ptr::null_mut(), dolls: Vec::new(), life: Life::new(rand_u32()), drawn_at: now, drawn_xy: (0.0, 0.0), last_kind: Kind::Stand, kind_at: -1.0, talk_until: 0.0, winked: 0.0, gait: 0.0, head: None, was_crawl: false, scale: 1.0, size: size_setting(), x: 0.0, ground: 0.0, on: None, on_until: 0.0, ride_at: -1.0, cover_at: 0.0, covered: 0, jumped: false, y: 0.0, face_left: false,
        state: State::Idle, goal: Goal::None,
        next_think: now + 6.0, last_tick: now, bubble: None, press: None, drag_hist: Vec::new(), vel: (0.0, 0.0), cpu: crate::sys::procs::CpuTotal::new(),
        cpu_avg: 0.0, cpu_at: 0.0, menu: Menu::default(), next_chat: now + chat_every().map(|c| c.0).unwrap_or(1e9),
        pat_x: 0.0, pat_dir: 0.0, pat_n: Vec::new(), near_since: None, last_cursor: (0, 0), chase_at: now + 60.0,
        sys_at: now + 5.0, last_ac: None, batt_warned: false, last_link: None, active_since: now, night_said: false, open_drive: None, was_away: false,
        perch_after_hop: false, perch_resume: false,
        music_since: None, quiet_since: None, music_at: 0.0, level: 0.0, danced_at: -1e9, perched_at_sleep: false, worn: None, ev: Events::default(),
        dark: false, locked: false, calm_ms: CALM.0, last_motion: puppet::Motion::default(),
    }
}

pub fn create() -> HWND {
    let mut sp = Spec::layered("MimiPet");
    sp.title = "Mimi";
    let pet = blank(host::now());
    let h = host::create(sp, Box::new(pet));
    host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Pet) };
        p.hwnd = h;
        p.rescale();
        let wa = crate::util::work_area().0;
        p.x = (wa.2 as f32) - 220.0 * p.scale;
        p.y = p.ground;
        let st = local_time();
        let hello = match st.wHour { 5..=11 => "Доброе утро!", 12..=16 => "Добрый день!", 17..=22 => "Добрый вечер!", _ => "Не спится?" };
        let eve = st.wMonth == 12 && st.wDay >= 25;
        p.say(if eve { "С наступающим Новым годом!" } else { hello }, None);
        // первая загрузка после обновления; на новой системе говорить не о чем
        let v = crate::sys::update::VERSION;
        // до 1.5.0 своей отметки у Mimi не было, но прежнюю версию помнит обновление: его запись сменится позже
        let was = setting("PetVersion").or_else(|| setting("LastVersion"));
        if was.as_deref() != Some(v) {
            p.ev.updated = was.is_some_and(|w| crate::sys::update::newer(v, &w));
            set_setting("PetVersion", v);
        }
    });
    place(h);
    host::show(h, false);
    host::set_timer(h, 1, 80);
    // узнавать, когда гаснет экран и блокируется сеанс
    #[link(name = "wtsapi32")] extern "system" { fn WTSRegisterSessionNotification(h: HWND, flags: u32) -> i32; }
    unsafe {
        windows_sys::Win32::System::Power::RegisterPowerSettingNotification(h, &DISPLAY, 0);
        WTSRegisterSessionNotification(h, 0);
    }
    h
}

/// GUID_SESSION_DISPLAY_STATUS: горит ли экран
pub const DISPLAY: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x2b84c20e_ad23_4ddf_93db_05ffbd7efca5);

/// под каким окном держаться: экскурсия или установщик при первом входе, иначе поверх всех
fn under() -> HWND {
    crate::shell::tour::window().unwrap_or_else(|| {
        let h = unsafe { FindWindowW(wide("MimiSetupWnd").as_ptr(), std::ptr::null()) };
        if h.is_null() { HWND_TOPMOST } else { h }
    })
}

fn place(h: HWND) {
    host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Pet) };
        let (w, hh) = p.win_px();
        let x = p.x as i32 - w / 2;
        let y = p.y as i32 - hh + p.low() as i32;
        p.last_pos = (x, y);
        unsafe { SetWindowPos(h, under(), x, y, w, hh, SWP_NOACTIVATE); }
    });
}

/// реплика Mimi от других частей оболочки (таймер, снимок экрана); happy — помахать
pub fn remark(text: &str, happy: bool) {
    let Some(h) = crate::shell::try_with(|s| s.pet) else { return };
    if h.is_null() { return; }
    let t = text.to_string();
    host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Pet) };
        p.rouse(false);
        p.say(&t, None);
        if happy && p.calm() { p.act(State::Wave { t0: host::now() }); }
    });
    host::set_timer(h, 1, 33);
}

fn dressed(k: Kind, png: &[u8]) -> Option<Puppet> {
    let mut pm = tiny_skia::Pixmap::decode_png(png).ok()?;
    let w = crate::wear::current();
    if let Some(w) = w { crate::wear::dress(&mut pm, k, w); }
    let mut p = Puppet::from_pixmap(k, pm);
    p.top = w.and_then(crate::wear::top);
    Some(p)
}

/// наряд сменили: рисунки собираются заново
pub fn dress() {
    let now = crate::wear::current();
    let Some(h) = crate::shell::try_with(|s| s.pet) else { return };
    if h.is_null() { return; }
    let new = host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Pet) };
        let new = !p.dolls.is_empty() && p.worn != now;
        if new { p.dolls.clear(); p.rescale(); }
        new
    });
    if new == Some(true) { host::redraw(h); }
}

/// показать сценку и сказать: события из других частей оболочки. secs — сколько она длится
pub fn play(what: Scene, secs: f64, text: &str) {
    let Some(h) = crate::shell::try_with(|s| s.pet) else { return };
    if h.is_null() { return; }
    let t = text.to_string();
    host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Pet) };
        p.rouse(true);
        if !t.is_empty() { p.say(&t, None); }
        if p.calm() { p.play(what, host::now(), secs); }
    });
    host::set_timer(h, 1, 33);
}

/// игра в окне: Mimi рядом играет тоже. Зовётся раз в минуту, пока идёт игра
pub fn alongside() {
    if !flag("PetReact", true) || !flag("PetScenes", true) { return; }
    let Some(h) = crate::shell::try_with(|s| s.pet) else { return };
    if h.is_null() { return; }
    host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Pet) };
        let now = host::now();
        p.ev.near_at = now;
        if matches!(p.state, State::Dance { .. }) { p.rouse(true); }
        // уже играет: просто продолжает, до следующего раза ещё минута
        if let State::Play { what: Scene::Pad, until, .. } = &mut p.state { *until = now + 75.0; p.ev.game_at = now; return; }
        if !p.calm() { return; }
        let fresh = now - p.ev.game_at > 600.0 || p.ev.game_at == 0.0;
        p.ev.game_at = now;
        if fresh { p.say("Чур, я тоже играю!", None); }
        p.play(Scene::Pad, now, 75.0);
    });
    host::set_timer(h, 1, 33);
}

/// сейчас же полезть на окно, с которым работает человек (для проверки)
pub fn climb() {
    let Some(h) = crate::shell::try_with(|s| s.pet) else { return };
    if h.is_null() { return; }
    host::with_view(h, |v| {
        let p = unsafe { &mut *(v as *mut dyn View as *mut Pet) };
        if p.on.is_none() { p.go_window(); }
    });
    host::set_timer(h, 1, 33);
}

/// музыкальная нота: головка и хвостик
fn note(c: &mut crate::gfx::Canvas, x: f32, y: f32, s: f32, col: Rgba, double: bool) {
    c.circle(x, y, s * 0.32, col);
    c.rect(x + s * 0.24, y - s * 1.1, s * 0.11, s * 1.1, col);
    if double {
        c.circle(x + s * 0.75, y - s * 0.12, s * 0.32, col);
        c.rect(x + s * 0.99, y - s * 1.22, s * 0.11, s * 1.1, col);
        c.path_fill(&{
            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(x + s * 0.24, y - s * 1.1);
            pb.line_to(x + s * 1.1, y - s * 1.22);
            pb.line_to(x + s * 1.1, y - s * 0.98);
            pb.line_to(x + s * 0.24, y - s * 0.86);
            pb.close();
            pb.finish().unwrap()
        }, col);
    } else {
        c.path_fill(&{
            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(x + s * 0.35, y - s * 1.1);
            pb.quad_to(x + s * 0.8, y - s * 0.8, x + s * 0.6, y - s * 0.45);
            pb.quad_to(x + s * 0.62, y - s * 0.78, x + s * 0.35, y - s * 0.82);
            pb.close();
            pb.finish().unwrap()
        }, col);
    }
}

fn heart(c: &mut crate::gfx::Canvas, x: f32, y: f32, s: f32, col: Rgba) {
    let r = s * 0.27;
    c.circle(x - r * 0.95, y - r * 0.4, r, col);
    c.circle(x + r * 0.95, y - r * 0.4, r, col);
    c.path_fill(&{
        let mut pb = tiny_skia::PathBuilder::new();
        pb.move_to(x - r * 1.9, y - r * 0.15);
        pb.line_to(x + r * 1.9, y - r * 0.15);
        pb.line_to(x, y + s * 0.55);
        pb.close();
        pb.finish().unwrap()
    }, col);
}

/// косточка: d — сколько уже съедено (0..1)
fn bone(c: &mut crate::gfx::Canvas, x: f32, y: f32, len: f32, rot: f32, d: f32, fill: Rgba, ink: Rgba) {
    let l = len * (1.0 - d * 0.75);
    let (ca, sa) = (rot.to_radians().cos(), rot.to_radians().sin());
    let r = len * 0.17;
    let ends = [(-l / 2.0, -r * 0.75), (-l / 2.0, r * 0.75), (l / 2.0, -r * 0.75), (l / 2.0, r * 0.75)];
    let tr = |a: f32, b: f32| (x + a * ca - b * sa, y + a * sa + b * ca);
    for (i, &(a, b)) in ends.iter().enumerate() {
        // съеденный конец пропадает
        if d > 0.5 && i >= 2 { continue; }
        let (px, py) = tr(a, b);
        c.circle(px, py, r + 1.2, ink);
    }
    c.path_fill(&{
        let mut pb = tiny_skia::PathBuilder::new();
        let pts = [tr(-l / 2.0, -r * 0.55 - 1.2), tr(l / 2.0, -r * 0.55 - 1.2), tr(l / 2.0, r * 0.55 + 1.2), tr(-l / 2.0, r * 0.55 + 1.2)];
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] { pb.line_to(p.0, p.1); }
        pb.close();
        pb.finish().unwrap()
    }, ink);
    for (i, &(a, b)) in ends.iter().enumerate() {
        if d > 0.5 && i >= 2 { continue; }
        let (px, py) = tr(a, b);
        c.circle(px, py, r, fill);
    }
    c.path_fill(&{
        let mut pb = tiny_skia::PathBuilder::new();
        let pts = [tr(-l / 2.0, -r * 0.55), tr(l / 2.0, -r * 0.55), tr(l / 2.0, r * 0.55), tr(-l / 2.0, r * 0.55)];
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] { pb.line_to(p.0, p.1); }
        pb.close();
        pb.finish().unwrap()
    }, fill);
}

impl Pet {
    fn win_px(&self) -> (i32, i32) {
        let k = self.size.max(1.0);
        ((WIN_W * k * self.scale) as i32, (WIN_H * k * self.scale) as i32)
    }

    fn rescale(&mut self) {
        self.scale = host::dpi_scale(self.hwnd);
        self.size = size_setting();
        let s = self.scale * self.size;
        if self.dolls.is_empty() {
            self.worn = crate::wear::current();
            let art: [(Kind, &[u8]); 5] = [
                (Kind::Stand, include_bytes!("../assets/img/mimi_stand.png")), (Kind::Work, include_bytes!("../assets/img/mimi_work.png")),
                (Kind::Sit, include_bytes!("../assets/img/mimi_sit.png")), (Kind::Happy, include_bytes!("../assets/img/mimi_happy.png")),
                (Kind::Oops, include_bytes!("../assets/img/mimi_oops.png")),
            ];
            self.dolls = art.iter().filter_map(|(k, b)| {
                let p = dressed(*k, b)?;
                Some(if *k == Kind::Stand { p.with_hand(include_bytes!("../assets/img/mimi_stand_hand.png")) } else { p })
            }).collect();
            self.head = dressed(Kind::Work, include_bytes!("../assets/img/mimi_crawl_head.png"));
        }
        if let Some(h) = &mut self.head { h.prepare(PET_H * CRAWL * s); }
        for d in &mut self.dolls { d.prepare(if d.kind == Kind::Sit { SIT_H } else { PET_H } * s); }
        let wa = crate::util::work_area().0;
        self.ground = wa.3 as f32 + 4.0 * self.scale;
        if !matches!(self.state, State::Drag { .. } | State::Fall { .. } | State::Climb { .. }) { self.y = self.floor(); }
    }

    fn say(&mut self, text: &str, voice: Option<&str>) {
        self.bubble = Some((text.to_string(), host::now()));
        self.talk_until = host::now() + (text.chars().count() as f64 * 0.062).clamp(0.5, 3.4);
        if let Some(v) = voice { crate::sounds::play(v); }
    }

    fn pose(&self) -> Kind {
        match self.state {
            State::Hop { .. } | State::Eat { .. } | State::Pat { .. } | State::Dance { .. } => Kind::Happy,
            State::Drag { .. } | State::Fall { .. } | State::Stretch { .. } => Kind::Oops,
            State::Sit { .. } | State::Sleep | State::Perch { .. } => Kind::Sit,
            // идёт в позе, где ноги стоят врозь: ими и шагает
            State::Work | State::Walk { .. } | State::Chase { .. } | State::Climb { .. } | State::Play { .. } => Kind::Work,
            _ => Kind::Stand,
        }
    }

    /// сколько пикселей окна Mimi ниже её ног
    fn low(&self) -> f32 { LOW * self.size.max(1.0) * self.scale }

    /// на четвереньках: лезет по боку окна или идёт по его верху
    fn crawling(&self) -> bool { matches!(self.state, State::Climb { .. }) || (self.on.is_some() && matches!(self.state, State::Walk { .. })) }

    fn bounds(&self) -> (f32, f32) {
        let m = primary_monitor();
        let half = 60.0 * self.scale;
        let (l, r) = (m.left as f32 + half, m.right as f32 - half);
        match self.on {
            Some((_, w)) => { let e = 46.0 * self.scale; let lo = (w.left as f32 + e).max(l); (lo, (w.right as f32 - e).min(r).max(lo)) }
            None => (l, r),
        }
    }

    /// на чём стоит: верх окна или низ экрана
    fn floor(&self) -> f32 { self.on.map_or(self.ground, |(_, w)| w.top as f32 + 5.0 * self.scale) }

    /// рамка окна, если на нём можно сидеть: обычное, не развёрнутое, сверху хватает места для Mimi
    fn seat(&self, h: isize) -> Option<RECT> {
        use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
        let hw = h as HWND;
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            if IsWindow(hw) == 0 || IsIconic(hw) != 0 || IsZoomed(hw) != 0 || !crate::shell::wins::is_task_window(hw, windows_sys::Win32::System::Threading::GetCurrentProcessId()) { return None; }
            if DwmGetWindowAttribute(hw, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut RECT as _, 16) != 0 { return None; }
        }
        fits(&r, &primary_monitor(), PET_H * self.size * self.scale, self.scale).then_some(r)
    }

    /// окно, с которым человек сейчас работает
    fn front(&self) -> Option<(isize, RECT)> {
        if !flag("PetWindows", true) { return None; }
        let h = crate::shell::wins::foreground_root();
        self.seat(h).map(|r| (h, r))
    }

    /// пойти к ближнему краю окна, чтобы залезть наверх; false — подходящего окна нет
    fn go_window(&mut self) -> bool {
        let Some((win, r)) = self.front() else { return false };
        let (lo, hi) = self.bounds();
        let ok = |x: f32| x >= lo && x <= hi;
        let (l, rr) = (r.left as f32, r.right as f32);
        let left = if ok(l) && ok(rr) { (self.x - l).abs() < (self.x - rr).abs() } else if ok(l) { true } else if ok(rr) { false } else { return false };
        let to = if left { l } else { rr };
        self.face_left = to < self.x;
        self.goal = Goal::Window { win, left };
        self.state = State::Walk { to };
        true
    }

    fn land_on(&mut self, win: isize, r: RECT, now: f64) {
        self.on = Some((win, r));
        self.on_until = now + 60.0 + (rand_u32() % 60) as f64;
        self.covered = 0;
        // шла к доку, а попала сюда: туда уже не идёт
        self.goal = Goal::None;
        self.y = self.floor();
    }

    /// окна больше нет, его свернули или Mimi надоело: прыжок вниз
    fn leave_window(&mut self, hop: bool) {
        if self.on.take().is_none() { return; }
        self.jumped = true;
        self.perch_resume = false;
        self.goal = Goal::None;
        let side = if self.face_left { -1.0 } else { 1.0 };
        self.state = if hop { State::Fall { vx: 170.0 * side * self.scale, vy: -420.0 * self.scale } } else { State::Fall { vx: 0.0, vy: 0.0 } };
    }

    /// Mimi едет вместе с окном, на котором сидит
    fn ride(&mut self, now: f64) {
        let Some((win, was)) = self.on else { return };
        if matches!(self.state, State::Drag { .. } | State::Fall { .. } | State::Climb { .. }) { return; }
        let Some(r) = self.seat(win) else { self.leave_window(false); return };
        if (r.left, r.top, r.right) != (was.left, was.top, was.right) {
            // тянут за правый край — остаёмся на месте, двигают целиком — едем
            let dx = if r.right - r.left == was.right - was.left { r.left - was.left } else { 0 };
            self.x += dx as f32;
            if let State::Walk { to } = &mut self.state { *to += dx as f32; }
            self.on = Some((win, r));
            self.ride_at = now;
            let (lo, hi) = self.bounds();
            self.x = self.x.clamp(lo, hi);
        }
        self.y = self.floor();
        // окно закрыли другим: сидеть уже не на чем
        if now > self.cover_at {
            self.cover_at = now + 0.4;
            let at = unsafe { GetAncestor(WindowFromPoint(POINT { x: self.x as i32, y: r.top + (22.0 * self.scale) as i32 }), GA_ROOT) } as isize;
            self.covered = if at == win || at == self.hwnd as isize { 0 } else { self.covered + 1 };
            if self.covered >= 3 || !flag("PetWindows", true) { self.leave_window(false); return; }
        }
        if now > self.on_until && self.calm() { self.leave_window(true); }
    }

    /// её несут мышью, она падает или едет на окне: место меняется каждый кадр монитора
    fn carried(&self) -> bool { host::now() - self.ride_at < 0.4 || matches!(self.state, State::Drag { .. } | State::Fall { .. }) }

    /// спокойные состояния, из которых Mimi может что-то затеять
    fn calm(&self) -> bool { matches!(self.state, State::Idle | State::Sit { .. } | State::Perch { .. }) }

    /// разбудить (busy — и оторвать от занятия). Где была, там и остаётся: на доке — на доке
    fn rouse(&mut self, busy: bool) {
        let dock = match self.state { State::Sleep => self.perched_at_sleep, State::Play { .. } | State::Dance { .. } if busy => self.perch_resume, _ => return };
        if matches!(self.state, State::Dance { .. }) { self.danced_at = host::now(); }
        self.perch_resume = false;
        self.settle(host::now(), dock);
    }

    /// занять себя сценкой
    fn play(&mut self, what: Scene, now: f64, secs: f64) {
        self.act(State::Play { what, t0: now, until: now + secs });
        // пока занята, музыку не слушает: старый отсчёт позвал бы танцевать под первый же звук
        self.music_since = None;
    }

    fn perched(&self) -> bool { matches!(self.state, State::Perch { .. }) }

    /// сидит на доке или на окне, хотя бы и занята делом: закончит и останется там же
    fn seated(&self) -> bool {
        self.perched() || self.perch_resume && matches!(self.state, State::Stretch { .. } | State::Wave { .. } | State::Eat { .. } | State::Pat { .. } | State::Dance { .. } | State::Play { .. })
    }

    /// закончить действие: на доке — продолжить сидеть, иначе стоять
    fn settle(&mut self, now: f64, was_perched: bool) {
        self.state = if was_perched { State::Perch { until: now + 30.0 + (rand_u32() % 40) as f64 } } else { State::Idle };
        self.next_think = now + 5.0;
    }

    fn think(&mut self, now: f64) {
        let r = rand_u32() % 100;
        let (lo, hi) = self.bounds();
        match self.state {
            State::Idle => {
                if r < 40 {
                    let d = (200.0 + (rand_u32() % 500) as f32) * self.scale * if rand_u32() % 2 == 0 { -1.0 } else { 1.0 };
                    let to = (self.x + d).clamp(lo, hi);
                    if (to - self.x).abs() > 40.0 { self.face_left = to < self.x; self.goal = Goal::None; self.state = State::Walk { to }; }
                } else if r < 55 && self.on.is_none() && flag("PetDock", true) {
                    // залезть на док: дойти до его правого края и запрыгнуть
                    if let Some((l, _, rr)) = crate::shell::dock::pill_screen() {
                        let to = (rr - 46.0 * self.scale).max(l + 46.0 * self.scale);
                        self.face_left = to < self.x;
                        self.goal = Goal::Dock;
                        self.state = State::Walk { to };
                    }
                } else if r < 68 {
                    self.state = State::Sit { until: now + 20.0 + (rand_u32() % 25) as f64 };
                } else if r < 78 {
                    self.state = State::Stretch { t0: now };
                    if rand_u32() % 2 == 0 { self.say("Уа-а-ах…", None); }
                } else if r < 81 {
                    self.state = State::Eat { t0: now };
                    self.say("Ням!", None);
                } else if r < 91 && flag("PetScenes", true) {
                    let (what, secs) = pastime(local_time().wHour, rand_u32());
                    self.play(what, now, secs);
                } else if self.on.is_none() && self.go_window() && rand_u32() % 3 == 0 {
                    self.say("А что там наверху?", None);
                }
                self.next_think = now + 8.0 + (rand_u32() % 14) as f64;
            }
            State::Sit { until } if now > until => { self.state = State::Idle; self.next_think = now + 5.0; }
            State::Perch { until } => {
                if self.on.is_some() {
                    // по верху окна можно и погулять
                    if r < 25 { self.act(State::Stretch { t0: now }); }
                    else if r < 60 {
                        let to = lo + (hi - lo) * (rand_u32() % 1000) as f32 / 1000.0;
                        self.face_left = to < self.x;
                        self.state = State::Walk { to };
                    }
                    self.next_think = now + 8.0 + (rand_u32() % 10) as f64;
                } else if now > until {
                    self.leave_dock();
                    self.next_think = now + 4.0;
                } else {
                    if r < 25 { self.act(State::Stretch { t0: now }); }
                    else if r < 50 && flag("PetScenes", true) { self.play(if r % 2 == 0 { Scene::Book } else { Scene::Cocoa }, now, 30.0); }
                    self.next_think = now + 10.0 + (rand_u32() % 10) as f64;
                }
            }
            _ => { self.next_think = now + 4.0; }
        }
    }

    /// раз в несколько секунд: батарея, сеть, время, долгая работа
    fn watch_system(&mut self, now: f64, idle_s: u32) {
        if !flag("PetReact", true) { return; }
        // батарея и зарядка
        let mut ps: windows_sys::Win32::System::Power::SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { windows_sys::Win32::System::Power::GetSystemPowerStatus(&mut ps) } != 0 && ps.BatteryFlag != 128 && ps.BatteryFlag != 255 {
            let ac = ps.ACLineStatus == 1;
            if self.last_ac == Some(false) && ac { self.say("Ммм, зарядка!", None); self.batt_warned = false; }
            if self.last_ac == Some(true) && ac && ps.BatteryLifePercent == 100 && !self.ev.full && self.calm() {
                self.ev.full = true;
                self.say("Полный заряд!", None);
                self.play(Scene::Battery(100), now, 6.0);
            }
            if ps.BatteryLifePercent < 95 { self.ev.full = false; } else if self.last_ac.is_none() { self.ev.full = true; }
            if !ac && ps.BatteryLifePercent <= 15 && !self.batt_warned {
                self.batt_warned = true;
                self.say(&format!("Батарея {}%. Подключи зарядку, пожалуйста.", ps.BatteryLifePercent), None);
                if self.calm() { self.play(Scene::Battery(ps.BatteryLifePercent), now, 9.0); }
            }
            self.last_ac = Some(ac);
        }
        let st = local_time();
        if let Some(y) = new_year(st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute) {
            if self.ev.year != y {
                self.rouse(true);
                if self.calm() { self.ev.year = y; self.say("С Новым годом! Пусть всё сбудется!", None); self.play(Scene::Sparkler, now, 45.0); }
            }
        }
        if self.ev.updated && idle_s < 60 {
            self.rouse(true);
            if self.calm() {
                self.ev.updated = false;
                self.say(&format!("Я обновилась до {}! Смотри, что нового, в Mimi Store.", crate::sys::update::VERSION), None);
                self.play(Scene::Cheer, now, 5.0);
            }
        }
        // интернет
        if let Some(on) = crate::shell::try_with(|s| !matches!(s.net.link, crate::sys::net::Link::None)) {
            match self.last_link {
                Some(true) if !on => self.say("Ой, интернет пропал.", None),
                Some(false) if on => { self.say("Интернет вернулся!", None); if self.calm() && !self.perched() { self.state = State::Hop { t0: now }; } }
                _ => {}
            }
            self.last_link = Some(on);
        }
        // долго за компьютером
        if idle_s > 300 { self.active_since = now; }
        if now - self.active_since > 7200.0 && self.calm() {
            self.active_since = now;
            self.say("Ты уже два часа за компьютером. Давай потянемся!", None);
            self.state = State::Stretch { t0: now };
        }
        // поздний час
        let h = local_time().wHour;
        if (1..5).contains(&h) && idle_s < 30 && !self.night_said && self.calm() {
            self.night_said = true;
            self.say("Уже глубокая ночь. Может, пора спать?", None);
        }
        if h >= 6 { self.night_said = false; }
    }

    fn tick(&mut self) {
        let now = host::now();
        let dt = ((now - self.last_tick) as f32).min(0.1);
        self.last_tick = now;
        let s = self.scale;
        // загрузка процессора раз в секунду
        if now - self.cpu_at > 1.0 {
            self.cpu_at = now;
            let c = self.cpu.sample();
            self.cpu_avg = self.cpu_avg * 0.7 + c * 0.3;
        }
        // бездействие пользователя
        let idle_s = unsafe {
            let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            GetLastInputInfo(&mut li);
            (windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime)) / 1000
        };
        // музыка в системе: если играет дольше 4 секунд — потанцевать (свой голос короче). Звук игры рядом — не повод
        let dancing = matches!(self.state, State::Dance { .. });
        let game = self.ev.near_at > 0.0 && now - self.ev.near_at < 90.0;
        if now - self.music_at > 0.25 && (self.calm() && !game || dancing) && flag("PetDance", true) {
            self.music_at = now;
            let pk = crate::sys::audio::peak();
            self.level = self.level * 0.55 + pk * 0.45;
            if pk > 0.015 {
                self.quiet_since = None;
                let since = *self.music_since.get_or_insert(now);
                if !dancing && now - since > 4.0 && now - self.danced_at > 25.0 {
                    let lines = ["О, музыка!", "Это моя любимая!", "Потанцуем?", "Ля-ля-ля!"];
                    self.say(lines[rand_u32() as usize % lines.len()], None);
                    self.act(State::Dance { t0: now });
                }
            } else {
                let q = *self.quiet_since.get_or_insert(now);
                if now - q > 2.5 {
                    self.music_since = None;
                    if dancing {
                        self.danced_at = now;
                        let p = self.perch_resume;
                        self.perch_resume = false;
                        self.settle(now, p);
                    }
                }
            }
        }
        if now > self.sys_at {
            self.sys_at = now + 5.0;
            self.watch_system(now, idle_s);
            // наряд по сезону меняется и без перезапуска
            host::later(dress);
            // размер поменяли в Настройках
            if (size_setting() - self.size).abs() > 0.01 {
                let h = self.hwnd;
                host::later(move || {
                    host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Pet) }.rescale());
                    place(h);
                });
            }
        }
        if idle_s > 300 { self.was_away = true; }
        match self.state {
            State::Sleep => {
                if idle_s < 2 {
                    self.perch_resume = self.perched_at_sleep;
                    self.state = State::Wave { t0: now };
                    self.say(if rand_u32() % 2 == 0 { "Ой, я задремала…" } else { "С возвращением!" }, Some("pet_wake"));
                    self.next_think = now + 6.0;
                    self.was_away = false;
                }
            }
            // начатое дело сначала доводит до конца: иначе событие без человека у компьютера показать нельзя
            State::Idle | State::Sit { .. } | State::Walk { .. } | State::Perch { .. } if idle_s > 180 => { self.perched_at_sleep = self.perched(); self.state = State::Sleep; }
            State::Idle | State::Sit { .. } if self.cpu_avg > 75.0 => { self.state = State::Work; self.say("Ух, сколько работы!", Some("pet_work")); }
            State::Work if self.cpu_avg < 45.0 => { self.state = State::Idle; self.next_think = now + 5.0; }
            _ => {}
        }
        if self.was_away && idle_s < 2 && self.calm() {
            self.was_away = false;
            self.state = State::Wave { t0: now };
            self.say("С возвращением!", None);
        }
        // курсор рядом и двигается — Mimi бежит за ним
        let mut pt = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut pt); }
        let moved = (pt.x, pt.y) != self.last_cursor;
        self.last_cursor = (pt.x, pt.y);
        let near = (pt.x as f32 - self.x).abs() < 260.0 * s && pt.y as f32 > self.y - 320.0 * s && (pt.y as f32) < self.y + 10.0 * s;
        if near && moved && self.state == State::Idle {
            let since = *self.near_since.get_or_insert(now);
            if now - since > 1.5 && now > self.chase_at {
                self.state = State::Chase { until: now + 5.0 };
                self.chase_at = now + 120.0;
                self.say("Поймаю!", None);
            }
        } else if !near { self.near_since = None; }
        self.ride(now);
        // док меняет ширину (открылись/закрылись окна) — не повисать в воздухе
        if self.on.is_none() && self.seated() {
            match crate::shell::dock::pill_screen() {
                Some((l, _, r)) => {
                    let (lo, hi) = (l + 40.0 * s, r - 40.0 * s);
                    if lo < hi { self.x = self.x.clamp(lo, hi); }
                }
                None => { self.perch_resume = false; self.state = State::Idle; }
            }
        }
        match self.state {
            State::Walk { to } => {
                let sp = 56.0 * self.size * s * dt;
                if (to - self.x).abs() <= sp {
                    self.x = to;
                    if self.goal == Goal::Dock {
                        // запрыгнуть и сесть
                        self.goal = Goal::None;
                        self.state = State::Hop { t0: now };
                        self.next_think = now + 0.6;
                        self.perch_after_hop = true;
                    } else if let Goal::Window { win, left } = self.goal {
                        self.goal = Goal::None;
                        self.state = State::Climb { win, left, turn: 0.0 };
                    } else if self.on.is_some() {
                        self.settle(now, true);
                    } else { self.state = State::Idle; }
                } else { self.x += sp * (to - self.x).signum(); }
            }
            State::Chase { until } => {
                let dx = pt.x as f32 - self.x;
                self.face_left = dx < 0.0;
                let sp = 150.0 * s * dt;
                if dx.abs() > 30.0 * s { self.x += sp * dx.signum(); }
                let (lo, hi) = self.bounds();
                self.x = self.x.clamp(lo, hi);
                if now > until { self.state = State::Hop { t0: now }; self.say("Почти поймала!", None); }
            }
            State::Hop { t0 } => {
                if now - t0 > 0.55 {
                    if self.perch_after_hop {
                        self.perch_after_hop = false;
                        self.state = State::Perch { until: now + 40.0 + (rand_u32() % 50) as f64 };
                        self.next_think = now + 10.0;
                    } else { self.state = State::Idle; self.next_think = now + 6.0; }
                }
            }
            State::Stretch { t0 } if now - t0 > STRETCH => { let p = self.perch_resume; self.perch_resume = false; self.settle(now, p); }
            State::Wave { t0 } if now - t0 > WAVE => { let p = self.perch_resume; self.perch_resume = false; self.settle(now, p); }
            State::Eat { t0 } if now - t0 > EAT => { self.say("Вкусно!", None); let p = self.perch_resume; self.perch_resume = false; self.settle(now, p); }
            State::Pat { t0 } if now - t0 > PAT => { let p = self.perch_resume; self.perch_resume = false; self.settle(now, p); }
            State::Climb { win, left, turn } => {
                match self.seat(win).filter(|_| flag("PetWindows", true)) {
                    Some(r) => {
                        let edge = if left { r.left } else { r.right } as f32;
                        let top = r.top as f32 + 5.0 * s;
                        self.face_left = !left;
                        if (edge - self.x).abs() > 90.0 * s { self.state = State::Fall { vx: 0.0, vy: 0.0 }; self.jumped = true; }
                        else if turn == 0.0 && self.y > top + BEND * s {
                            self.x += (edge - self.x) * (1.0 - (-dt / 0.05).exp());
                            // до низа окна допрыгивает, дальше ползёт
                            self.y = (self.y - if self.y > r.bottom as f32 { 620.0 } else { 130.0 } * s * dt).max(top + BEND * s);
                        } else {
                            // переваливается через угол и проползает немного вперёд
                            let dir = if left { 1.0 } else { -1.0 };
                            let t = (turn + 90.0 * dt / (BEND * 1.62)).min(1.0);
                            self.x = edge + dir * BEND * s * t * t;
                            self.y = top + BEND * s * (1.0 - t) * (1.0 - t);
                            if t < 1.0 { self.state = State::Climb { win, left, turn: t }; } else {
                                self.land_on(win, r, now);
                                let (lo, hi) = self.bounds();
                                self.state = State::Walk { to: (edge + dir * (110.0 + (rand_u32() % 160) as f32) * s).clamp(lo, hi) };
                                self.next_think = now + 8.0;
                            }
                        }
                    }
                    None => { self.state = State::Fall { vx: 0.0, vy: 0.0 }; self.jumped = true; }
                }
            }
            State::Drag { gx, gy } => {
                // первые мгновения Mimi подтягивается к курсору, а не прыгает
                let k = (-dt / 0.06).exp();
                let (gx, gy) = (gx * k, gy * k);
                self.state = State::Drag { gx, gy };
                self.x = pt.x as f32 + gx;
                self.y = (pt.y as f32 + gy).max(primary_monitor().top as f32);
                self.drag_hist.push((now, pt.x as f32, pt.y as f32));
                self.drag_hist.retain(|h| now - h.0 < 0.12);
                if unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } >= 0 {
                    // отпустили — бросок
                    let (vx, vy) = match (self.drag_hist.first(), self.drag_hist.last()) {
                        (Some(a), Some(b)) if b.0 - a.0 > 0.01 => (((b.1 - a.1) / (b.0 - a.0) as f32).clamp(-2500.0, 2500.0), ((b.2 - a.2) / (b.0 - a.0) as f32).clamp(-2500.0, 1500.0)),
                        _ => (0.0, 0.0),
                    };
                    // ноги ниже точки захвата (за голову) на рост Mimi
                    self.y += (PET_H * self.size - 6.0) * s;
                    self.state = State::Fall { vx, vy };
                    unsafe { ReleaseCapture(); }
                }
            }
            State::Fall { mut vx, mut vy } => {
                vy += 2600.0 * s * dt;
                vx *= 1.0 - 0.8 * dt;
                self.x += vx * dt;
                let was = self.y;
                self.y += vy * dt;
                // выше верхнего края экрана не улетает: стукается головой и падает
                let ceil = primary_monitor().top as f32 + PET_H * self.size * s;
                if self.y < ceil && vy < 0.0 { self.y = ceil; vy = -vy * 0.2; }
                // уронили на окно — остаётся на нём
                if vy > 0.0 && !self.jumped {
                    if let Some((w, r)) = self.front() {
                        let top = r.top as f32 + 5.0 * s;
                        if was <= top && self.y >= top && self.x > r.left as f32 && self.x < r.right as f32 {
                            self.land_on(w, r, now);
                            self.state = State::Land { t0: now };
                            self.say("Отсюда всё видно!", None);
                            return;
                        }
                    }
                }
                let (lo, hi) = self.bounds();
                if self.x < lo { self.x = lo; vx = -vx * 0.4; }
                if self.x > hi { self.x = hi; vx = -vx * 0.4; }
                if self.y >= self.ground {
                    self.y = self.ground;
                    self.jumped = false;
                    if vy > 900.0 * s { vy = -vy * 0.3; self.state = State::Fall { vx, vy }; } else { self.state = State::Land { t0: now }; if rand_u32() % 3 == 0 { self.say("Уф.", Some("pet_land")); } }
                } else { self.state = State::Fall { vx, vy }; }
            }
            State::Play { until, .. } if now > until => { let p = self.perch_resume; self.perch_resume = false; self.settle(now, p); }
            State::Land { t0 } => { if now - t0 > 0.25 { let on = self.on.is_some(); self.settle(now, on); } }
            _ => {}
        }
        if now > self.next_think && self.calm() { self.think(now); }
        if now > self.next_chat && self.calm() && idle_s < 60 && !flag("DND", false) {
            if let Some((a, b)) = chat_every() {
                let (v, t) = chat_line();
                self.say(t, v.filter(|_| flag("PetChatVoice", false)));
                self.next_chat = now + a + (rand_u32() as f64 % (b - a).max(1.0));
            } else { self.next_chat = now + 600.0; }
        }
        if let Some((_, at)) = &self.bubble { if now - at > 4.0 { self.bubble = None; } }
        if let Some((_, at)) = &self.open_drive { if now - at > 12.0 { self.open_drive = None; } }
        if !matches!(self.state, State::Drag { .. } | State::Fall { .. } | State::Land { .. } | State::Climb { .. }) && (self.y - self.floor()).abs() > 0.5 { self.y = self.floor(); }
        // в покое 25 кадров/с, без человека за компьютером и во сне — реже
        let iv = match self.state {
            // никто не видит: только считать время
            _ if self.dark || self.locked => 1000,
            State::Sleep => 100,
            State::Idle | State::Sit { .. } | State::Perch { .. } | State::Work | State::Play { .. } if self.bubble.is_none() => if idle_s > 60 { 90 } else { self.calm_ms },
            _ => 33,
        };
        // в движении кадры идут по частоте монитора, таймер только страхует
        host::set_timer(self.hwnd, 1, if self.paced() { iv.max(250) } else { iv });
    }

    /// движения на этот кадр. head — где голова в окне (логические точки), unit — точек в единице рисунка
    fn motion(&mut self, now: f64, flip: f32, head: (f32, f32), s: f32, unit: f32, hwnd: HWND) -> puppet::Motion {
        let dt = (now - self.drawn_at) as f32;
        self.drawn_at = now;
        let at = (self.x, self.y);
        let v = if dt > 0.001 && dt < 0.3 { ((at.0 - self.drawn_xy.0) / dt / s / unit * flip, (at.1 - self.drawn_xy.1) / dt / s / unit) } else { (0.0, 0.0) };
        let k = 1.0 - (-dt.max(0.0) / 0.035).exp();
        self.vel = (self.vel.0 + (v.0 - self.vel.0) * k, self.vel.1 + (v.1 - self.vel.1) * k);
        let way = if matches!(self.state, State::Climb { .. }) { v.0.abs() + v.1.abs() } else { v.0.abs() };
        self.gait = (self.gait + (way * dt / if self.crawling() { crate::crawl::STRIDE } else { puppet::STRIDE }).min(0.3) * std::f32::consts::TAU) % (std::f32::consts::TAU * 64.0);
        self.drawn_xy = at;
        if host::reduced_motion() { return puppet::Motion { lids: if self.state == State::Sleep { [1.0; 2] } else { [0.0; 2] }, ..Default::default() }; }
        // курсор: рядом — смотрит на него, далеко — занята своим
        let mut pt = POINT { x: 0, y: 0 };
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetCursorPos(&mut pt); GetWindowRect(hwnd, &mut rc); }
        let (dx, dy) = ((pt.x - rc.left) as f32 / s - head.0, (pt.y - rc.top) as f32 / s - head.1);
        let far = (dx * dx + dy * dy).sqrt();
        let idle = unsafe {
            let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            GetLastInputInfo(&mut li);
            windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime)
        };
        let look = (far < 620.0 && idle < 6000).then(|| ((dx / (far * 0.35 + 70.0)).clamp(-1.0, 1.0) * flip, (dy / (far * 0.35 + 90.0)).clamp(-1.0, 1.0)));
        let mut i = puppet::Input { look, vel: self.vel, talk: now < self.talk_until, ..Default::default() };
        match self.state {
            State::Sleep => i.asleep = true,
            State::Play { what, t0, .. } => what.input((now - t0) as f32, &mut i),
            State::Walk { .. } if self.crawling() => { i.joy = 0.5; i.look = Some((0.7, 0.2)); }
            State::Walk { .. } => { i.walk = Some(self.gait); i.joy = 0.45; i.look = Some((0.6, 0.0)); }
            State::Climb { .. } => { i.joy = 0.6; i.look = Some((0.4, -0.9)); }
            State::Chase { .. } => { i.walk = Some(self.gait * 0.6); i.joy = 1.0; }
            State::Dance { t0 } => { i.dance = Some((now - t0) as f32 * std::f32::consts::PI * 2.1); i.joy = 1.0; }
            State::Pat { .. } => { i.squint = true; i.joy = 1.0; i.look = None; }
            State::Eat { .. } => { i.talk = true; i.joy = 0.8; }
            State::Hop { .. } => i.joy = 1.0,
            State::Wave { t0 } => {
                i.wave = true; i.joy = 0.9;
                if now - t0 > 0.35 && self.winked != t0 { self.winked = t0; self.life.wink(); }
            }
            State::Stretch { .. } => i.squint = true,
            State::Land { t0 } if self.winked != t0 => { self.winked = t0; self.life.bump(2.2); }
            _ if far < 130.0 => i.joy = 0.7,
            _ => {}
        }
        let m = self.life.step(dt, &i);
        // сколько точек экрана в секунду сейчас проходит самая быстрая часть: по ней и частота кадров в покое
        let px = m.moved(&self.last_motion) / dt.max(0.001) * unit * s;
        self.last_motion = m;
        self.calm_ms = if i.talk { CALM.0 } else { ((800.0 / px.max(1.0)) as u32).clamp(CALM.0, CALM.1) };
        m
    }

    /// слезть с дока: сойти за его ближний край
    fn leave_dock(&mut self) {
        if self.on.is_some() { self.leave_window(true); return; }
        let (lo, hi) = self.bounds();
        let to = match crate::shell::dock::pill_screen() {
            Some((l, _, r)) => if (r - self.x) < (self.x - l) { r + 70.0 * self.scale } else { l - 70.0 * self.scale },
            None => self.x + 80.0 * self.scale,
        }.clamp(lo, hi);
        self.face_left = to < self.x;
        self.goal = Goal::None;
        self.perch_resume = false;
        self.state = State::Walk { to };
    }

    /// начать короткое действие; если Mimi сидела на доке — после него вернуться туда
    fn act(&mut self, st: State) {
        self.perch_resume = self.seated();
        self.state = st;
    }
}

/// хватает ли места: окно не узкое, верх на экране, над ним помещается Mimi, а под ним есть куда падать
fn fits(r: &RECT, m: &RECT, tall: f32, s: f32) -> bool {
    (r.right - r.left) as f32 > 240.0 * s && r.top as f32 > m.top as f32 + tall && (r.top as f32) < m.bottom as f32 - 160.0 * s
        && r.right as f32 > m.left as f32 + 120.0 * s && (r.left as f32) < m.right as f32 - 120.0 * s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_on_the_dock() {
        for on in [true, false] {
            let mut p = blank(0.0);
            p.state = if on { State::Perch { until: 9.0 } } else { State::Idle };
            p.play(Scene::Book, 0.0, 9.0);
            p.rouse(true);
            assert_eq!(p.perched(), on);
            p.play(Scene::Pad, 0.0, 9.0);
            p.rouse(false);
            assert!(matches!(p.state, State::Play { what: Scene::Pad, .. }));
            p.perched_at_sleep = on;
            p.state = State::Sleep;
            p.rouse(false);
            assert_eq!(p.perched(), on);
        }
    }

    /// дело закончилось прыжком или прогулкой: следующее уже не возвращает на док
    #[test]
    fn no_jump_back_to_dock() {
        let mut p = blank(0.0);
        p.state = State::Perch { until: 9.0 };
        p.play(Scene::Book, 0.0, 9.0);
        assert!(p.seated());
        // пересела на пол, не закончив: отметка о доке осталась, но уже ничего не значит
        p.state = State::Sit { until: 9.0 };
        p.act(State::Eat { t0: 0.0 });
        assert!(!p.seated() && !p.perch_resume);
        // а два дела подряд на доке там же и заканчиваются
        p.state = State::Perch { until: 9.0 };
        p.act(State::Dance { t0: 0.0 });
        p.rouse(true);
        assert!(p.perched());
    }

    #[test]
    fn new_year_once() {
        assert_eq!(new_year(2027, 1, 1, 0, 3), Some(2027));
        assert_eq!(new_year(2026, 12, 31, 23, 59), None);
        assert_eq!(new_year(2027, 1, 1, 9, 0), None);
    }

    /// Mimi в окне целиком, с тенью и облачком: MIMI_SHOTS=папка, MIMI_WEAR=наряд
    #[test]
    fn shot() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let now = host::now();
        let play = |what, t: f64| State::Play { what, t0: now - t, until: now + 99.0 };
        let all = [State::Idle, State::Sit { until: 1e9 }, State::Hop { t0: now - 0.2 }, State::Stretch { t0: now - 0.6 }, State::Sleep, play(Scene::Pad, 1.0), play(Scene::Cocoa, 3.4), play(Scene::Lie, 1.0), play(Scene::Cheer, 1.0), play(Scene::Sparkler, 1.0)];
        for (i, st) in all.into_iter().enumerate() {
            let mut p = blank(now);
            p.rescale();
            for d in p.dolls.iter_mut().chain(p.head.iter_mut()) { d.top = crate::wear::top(crate::wear::Wear::Santa); }
            p.worn = Some(crate::wear::Wear::Santa);
            p.state = st;
            if i % 2 == 1 { p.say("Чур, я тоже играю!", None); p.bubble.as_mut().unwrap().1 -= 1.0; }
            host::snapshot(&mut p, WIN_W, WIN_H, 1.5, &format!("{dir}/pet_{i}.png"), true, None);
        }
    }

    /// цена одного кадра: cargo test --release cost -- --ignored --nocapture
    #[test]
    #[ignore]
    fn cost() {
        let now = host::now();
        let all = [("стоит", State::Idle), ("сидит", State::Sit { until: 1e9 }), ("идёт", State::Walk { to: 1e9 }), ("книга", State::Play { what: Scene::Book, t0: now, until: 1e9 }), ("спит", State::Sleep)];
        for (name, st) in all {
            let mut p = blank(now);
            p.rescale();
            p.scale = 1.25;
            for d in &mut p.dolls { d.prepare(if d.kind == Kind::Sit { SIT_H } else { PET_H } * 1.25); }
            p.state = st;
            let (a, b, c) = host::cost(&mut p, WIN_W, WIN_H, 1.25, 300);
            println!("{name}: рисование {a:.3} мс, очистка {b:.3}, перевод {c:.3}");
        }
    }

    /// чего никто не видит, то не рисуется; медленному движению хватает 60 кадров в секунду
    #[test]
    fn draws_when_seen() {
        let mut p = blank(host::now());
        p.state = State::Walk { to: 1e9 };
        assert!(p.paced() && p.rest() == STEP);
        p.state = State::Fall { vx: 0.0, vy: 0.0 };
        assert!(p.paced() && p.rest().is_zero());
        p.locked = true;
        assert!(!p.paced());
    }

    #[test]
    fn windows_to_sit_on() {
        let m = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
        let w = |left, top, right, bottom| RECT { left, top, right, bottom };
        assert!(fits(&w(400, 300, 1500, 1000), &m, 150.0, 1.0));
        // места над окном нет, окно внизу, узкое, на другом экране
        assert!(!fits(&w(400, 0, 1500, 1000), &m, 150.0, 1.0));
        assert!(!fits(&w(400, 1350, 1500, 1430), &m, 150.0, 1.0));
        assert!(!fits(&w(400, 300, 500, 1000), &m, 150.0, 1.0));
        assert!(!fits(&w(2600, 300, 3600, 1000), &m, 150.0, 1.0));
    }
}

impl View for Pet {
    fn dismiss(&mut self, _hwnd: HWND) {  }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let now = host::now() as f32;
        let nowd = host::now();
        let pose = self.pose();
        let Some(di) = self.dolls.iter().position(|d| d.kind == pose) else { return };
        let s = ui.c.s;
        // размер рисунка на экране в логических точках: iw*k на ih*k
        let k = 1.0;
        let ih = if pose == Kind::Sit { SIT_H } else { PET_H } * self.size;
        let crawl = self.crawling();
        // тело поворачивается вместе с опорой: бок окна, угол, верх
        let lean = if let State::Climb { turn, .. } = self.state { -90.0 * (1.0 - turn) } else { 0.0 };
        // спит клубком, если лежит не на краю дока
        let curled = (self.state == State::Sleep && !self.perched_at_sleep && flag("PetScenes", true)).then_some((Scene::Curl, 0.0));
        let act = if let State::Play { what, t0, .. } = self.state { Some((what, (nowd - t0) as f32)) } else { curled };
        let ih = if act.is_some() { PET_H * self.size } else { ih };
        let unit = ih / 500.0 * if crawl { CRAWL } else { act.map_or(1.0, |a| a.0.zoom()) };
        let iw = self.dolls[di].size().0 * unit;
        let pet_h = PET_H * self.size;
        let feet_x = ui.w / 2.0;
        let low = LOW * self.size.max(1.0);
        let feet_y = ui.h - 8.0 - low;
        let flip = if self.face_left { -1.0 } else { 1.0 };
        // окно Mimi у края экрана наполовину за ним: облачко и меню держим в видимой части
        let (vis_l, vis_r) = {
            let mut rc: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(ui.hwnd, &mut rc); }
            let m = primary_monitor();
            (((m.left - rc.left) as f32 / s).max(0.0) + 4.0, ((m.right - rc.left) as f32 / s).min(ui.w) - 4.0)
        };
        let (mut sx, mut sy, mut rot, mut dy) = (1.0f32, 1.0f32, 0.0f32, 0.0f32);
        let mut hang = false;
        match self.state {
            State::Idle | State::Work => {}
            State::Play { what, t0, .. } => if what == Scene::Cheer { dy = -((nowd - t0) as f32 * 7.0).sin().abs() * 9.0; },
            State::Sit { .. } | State::Perch { .. } => {}
            State::Sleep if curled.is_some() => {}
            State::Sleep => { let b = (now * 1.1).sin(); sy = 1.0 + 0.012 * b; }
            State::Walk { .. } => if !crawl { rot = 2.5 * flip },
            State::Climb { .. } => {}
            State::Chase { .. } => { dy = -(now * 14.0).sin().abs() * 6.0; rot = 5.0 * flip; }
            State::Dance { t0 } => {
                // ~126 ударов в минуту; громче музыка — выше прыжки
                let t = (nowd - t0) as f32;
                let beat = t * std::f32::consts::PI * 2.1;
                let amp = (0.55 + self.level * 2.2).min(1.3);
                dy = -beat.sin().abs() * 11.0 * amp;
                rot = (beat * 0.5).sin() * 7.0;
                let sq = 1.0 - 0.05 * (1.0 - beat.sin().abs()) * amp;
                sy = sq; sx = 2.0 - sq;
            }
            State::Hop { t0 } => {
                let t = ((nowd - t0) as f32 / 0.55).clamp(0.0, 1.0);
                dy = -4.0 * t * (1.0 - t) * 46.0;
                let sq = if t < 0.12 { 1.0 - (0.12 - t) * 1.2 } else if t > 0.88 { 1.0 - (t - 0.88) * 1.2 } else { 1.0 };
                sy = sq; sx = 2.0 - sq;
            }
            State::Stretch { t0 } => {
                // тянется вверх, на пике чуть замирает
                let t = ((nowd - t0) / STRETCH) as f32;
                let e = (t * std::f32::consts::PI).sin().powf(0.7);
                sy = 1.0 + 0.075 * e; sx = 1.0 - 0.035 * e;
                rot = (t * std::f32::consts::PI * 2.0).sin() * 2.0;
            }
            State::Wave { t0 } => {
                let t = ((nowd - t0) / WAVE) as f32;
                rot = (t * 13.0).sin() * 1.6 * (1.0 - t);
                dy = -(t * 13.0).sin().abs() * 3.0 * (1.0 - t);
            }
            State::Eat { t0 } => {
                // жуёт: короткие кивки
                let t = (nowd - t0) as f32;
                let chew = ((t * 7.0).sin() * 0.5 + 0.5).powf(3.0);
                sy = 1.0 - 0.02 * chew; sx = 1.0 + 0.01 * chew;
            }
            State::Pat { t0 } => {
                let t = ((nowd - t0) / PAT) as f32;
                rot = (t * 18.0).sin() * 3.5 * (1.0 - t);
                let b = (now * 6.0).sin(); sy = 1.0 + 0.02 * b;
            }
            State::Drag { .. } => {
                hang = true;
                let vx = match (self.drag_hist.first(), self.drag_hist.last()) { (Some(a), Some(b)) if b.0 - a.0 > 0.01 => (b.1 - a.1) / (b.0 - a.0) as f32, _ => 0.0 };
                rot = (-vx / s * 0.02).clamp(-22.0, 22.0) + (now * 3.0).sin() * 3.0;
            }
            State::Fall { .. } => { rot = (now * 6.0).sin() * 6.0; }
            State::Land { t0 } => { let t = ((nowd - t0) as f32 / 0.25).clamp(0.0, 1.0); let sq = 1.0 - 0.16 * (1.0 - t); sy = sq; sx = 2.0 - sq; }
        }
        // новая поза упруго встаёт на место
        if pose != self.last_kind || crawl != self.was_crawl { self.last_kind = pose; self.was_crawl = crawl; self.kind_at = nowd; self.life.bump(1.0); }
        let since = (nowd - self.kind_at) as f32;
        if since < 0.5 && !hang && !host::reduced_motion() {
            let e = (-since * 9.0).exp() * (since * 24.0).cos() * 0.10;
            sy *= 1.0 - e; sx *= 1.0 + e * 0.7;
        }
        let motion = self.motion(nowd, flip, (feet_x, feet_y - ih * 0.8), s, unit, ui.hwnd);
        // тень на «полу» (на доке — на его кромке)
        if !matches!(self.state, State::Drag { .. } | State::Fall { .. } | State::Climb { .. }) {
            let sw = act.map_or(iw * k * 0.62, |a| a.0.wide() * 1.8 * unit) * (1.0 + dy / 300.0);
            ui.c.rrect(feet_x - sw / 2.0, feet_y - 4.0, sw, 8.0, 4.0, Rgba(20, 10, 40, if self.perched() { 70 } else { 46 }));
        }
        let tf = if hang {
            // висит, взята за голову
            Transform::from_translate(feet_x, ui.h - pet_h - 8.0 - low).pre_rotate(rot).pre_scale(unit * flip, unit).pre_translate(-iw / unit / 2.0, 0.0)
        } else {
            Transform::from_translate(feet_x, feet_y + dy).pre_rotate(rot).pre_scale(unit * sx * flip, unit * sy).pre_translate(-iw / unit / 2.0, -500.0)
        };
        match &self.head {
            Some(h) if crawl => {
                let tf = Transform::from_translate(feet_x, feet_y).pre_scale(unit * sx * flip, unit * sy).pre_rotate(lean);
                crate::crawl::draw(&mut ui.c.pm, tf.post_scale(s, s), h, &motion, self.gait, lean);
            }
            Some(h) if act.is_some() => {
                let (what, t) = act.unwrap_or((Scene::Book, 0.0));
                let tf = Transform::from_translate(feet_x, feet_y + dy).pre_scale(unit * sx * flip, unit * sy);
                scene::draw(&mut ui.c.pm, tf.post_scale(s, s), h, &motion, what, t);
            }
            _ => self.dolls[di].draw(&mut ui.c.pm, tf.post_scale(s, s), &motion, 1.0, None),
        }
        let top = if crawl { feet_y - 250.0 * unit } else if hang { ui.h - pet_h - 8.0 - low } else if let Some((a, _)) = act { feet_y + dy - a.tall() * unit } else { feet_y + dy - ih * k * sy };
        // шапка выше макушки: облачко, сон и таймер поднимаются над ней
        let top = top - if hang { 0.0 } else { crate::wear::above(self.worn) * PET_H * self.size };
        let bh_img = ih * k * sy;
        // сон: «з-з-з»
        if self.state == State::Sleep {
            for i in 0..3 {
                let ph = (now * 0.5 + i as f32 / 3.0) % 1.0;
                let a = (255.0 * (1.0 - ph)).clamp(0.0, 255.0) as u8;
                ui.c.text(F::Extra, 14.0 + i as f32 * 4.0, feet_x + flip * (30.0 + ph * 26.0 + i as f32 * 6.0) - if flip < 0.0 { 9.0 } else { 0.0 }, top + 10.0 - ph * 46.0, p.voice.a(a), "z");
            }
        }
        // косточка в лапах
        if let State::Eat { t0 } = self.state {
            let t = ((nowd - t0) / EAT) as f32;
            let d = (t * 4.0).floor() / 4.0; // откусывает кусками
            let bx = feet_x + flip * iw * k * 0.22;
            let by = top + bh_img * 0.46 + ((now * 7.0).sin() * 0.5 + 0.5) * 2.0;
            bone(ui.c, bx, by, 34.0 * self.size, -25.0 * flip, d, Rgba(250, 244, 232, 255), Rgba(70, 46, 40, 255));
            // крошки
            for i in 0..4 {
                let ph = ((now * 1.6 + i as f32 * 0.27) % 1.0) as f32;
                let cx = bx + flip * (6.0 + i as f32 * 5.0) * ph;
                ui.c.circle(cx, by + 6.0 + ph * 40.0, 1.8, Rgba(232, 214, 190, (220.0 * (1.0 - ph)) as u8));
            }
        }
        // сердечки, когда гладят
        if let State::Pat { t0 } = self.state {
            for i in 0..4 {
                let ph = ((((nowd - t0) / PAT) as f32 + i as f32 * 0.22) % 1.0).clamp(0.0, 1.0);
                let a = (255.0 * (1.0 - ph) * (ph * 6.0).min(1.0)) as u8;
                let hx = feet_x + (i as f32 - 1.5) * 18.0 + (ph * 9.0 + i as f32).sin() * 6.0;
                heart(ui.c, hx, top + 8.0 - ph * 60.0, 13.0 + i as f32 % 2.0 * 4.0, p.pink.a(a));
            }
        }
        // ноты, пока танцует
        if let State::Dance { t0 } = self.state {
            for i in 0..3 {
                let ph = ((((nowd - t0) as f32) * 0.55 + i as f32 / 3.0) % 1.0).clamp(0.0, 1.0);
                let a = (255.0 * (1.0 - ph) * (ph * 5.0).min(1.0)) as u8;
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                let nx = feet_x + side * (iw * k * 0.42 + ph * 14.0) + (ph * 7.0 + i as f32).sin() * 5.0;
                note(ui.c, nx, top + 30.0 + bh_img * 0.2 - ph * 70.0, 15.0, if i == 1 { p.pink.a(a) } else { p.accent.a(a) }, i == 2);
            }
        }
        // таймер: сколько осталось — маленькой плашкой над головой
        if self.bubble.is_none() && !matches!(self.state, State::Drag { .. } | State::Fall { .. }) {
            if let Some((left, frac, kind)) = crate::shell::remind::nearest() {
                if left < 6 * 3600 {
                    let t = crate::shell::remind::fmt_left(left);
                    let brk = matches!(kind, crate::shell::remind::Kind::Break(_));
                    let tw = ui.c.text_width(F::Bold, 12.5, &t) + 44.0;
                    let (cx, cy) = (feet_x - tw / 2.0, (top - 34.0).max(4.0));
                    ui.c.shadow(cx, cy, tw, 26.0, 13.0, 6.0, p.shadow, 50);
                    ui.c.rrect(cx, cy, tw, 26.0, 13.0, p.card);
                    ui.c.ring(cx + 15.0, cy + 13.0, 7.0, 2.2, p.line);
                    ui.c.arc(cx + 15.0, cy + 13.0, 7.0, 0.0, 360.0 * frac, 2.2, if brk { p.ok } else { p.accent });
                    ui.c.text(F::Bold, 12.5, cx + 28.0, cy + 17.5, p.ink, &t);
                }
            }
        }
        // облачко с репликой
        if let Some((t, at)) = self.bubble.clone() {
            let age = nowd - at;
            let a = if age > 3.6 { ((4.0 - age) / 0.4).clamp(0.0, 1.0) } else { (age / 0.15).clamp(0.0, 1.0) } as f32;
            let lines = ui.c.wrap(F::Bold, 13.5, &t, 200.0);
            let bw = lines.iter().map(|l| ui.c.text_width(F::Bold, 13.5, l)).fold(0.0, f32::max) + 28.0;
            let bh = lines.len() as f32 * 19.0 + 20.0;
            let bx = (feet_x - bw / 2.0).clamp(vis_l, (vis_r - bw).max(vis_l));
            let by = (top - bh - 14.0 - (1.0 - a) * 6.0).max(4.0);
            let al = |c: Rgba| c.a((c.3 as f32 * a) as u8);
            ui.c.shadow(bx, by, bw, bh, 14.0, 8.0, p.shadow, (60.0 * a) as u8);
            ui.c.rrect(bx, by, bw, bh, 14.0, al(p.voice));
            ui.c.path_fill(&{
                let mut pb = tiny_skia::PathBuilder::new();
                pb.move_to(feet_x - 8.0, by + bh - 1.0);
                pb.line_to(feet_x + 8.0, by + bh - 1.0);
                pb.line_to(feet_x + 2.0, by + bh + 9.0);
                pb.close();
                pb.finish().unwrap()
            }, al(p.voice));
            for (i, l) in lines.iter().enumerate() { ui.c.text(F::Semi, 13.5, bx + 14.0, by + 25.0 + i as f32 * 19.0, al(p.on_voice), l); }
        }
        // мышь: щелчок — прыжок и реплика, перетаскивание — взять, поглаживание — сердечки, правая кнопка — меню
        let bw = act.map_or(iw * k, |a| a.0.wide().max(90.0) * 2.0 * unit);
        // на боку окна половина Mimi ниже опоры
        let foot = if matches!(self.state, State::Climb { .. }) { feet_y + low } else { feet_y };
        let body = (feet_x - bw / 2.0, top, bw, (foot - top).max(20.0).min(ih * k * 1.3));
        let over = ui.inside(body.0, body.1, body.2, body.3);
        if over && !self.menu.open { ui.cursor(Cursor::Hand); }
        // окно прозрачное для мыши вне силуэта: позицию курсора берём у системы, иначе движения мимо пикселей теряются
        let (cmx, cmy) = {
            let mut pt = POINT { x: 0, y: 0 };
            let mut rc: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetCursorPos(&mut pt); GetWindowRect(ui.hwnd, &mut rc); }
            ((pt.x - rc.left) as f32 / s, (pt.y - rc.top) as f32 / s)
        };
        let near = cmx >= body.0 - 6.0 && cmx <= body.0 + body.2 + 6.0 && cmy >= body.1 && cmy <= body.1 + body.3;
        if near && !ui.inp.down && !self.menu.open {
            let dx = cmx - self.pat_x;
            if dx.abs() > 4.0 {
                let dir = dx.signum();
                if dir != self.pat_dir { self.pat_n.push(nowd); self.pat_dir = dir; }
                self.pat_x = cmx;
            }
            self.pat_n.retain(|t| nowd - t < 1.6);
            if self.pat_n.len() >= 5 && (self.calm() || matches!(self.state, State::Walk { .. })) {
                self.pat_n.clear();
                self.act(State::Pat { t0: nowd });
                let lines = ["Мур… то есть гав!", "Ещё-ещё!", "Хи-хи, приятно."];
                self.say(lines[rand_u32() as usize % lines.len()], None);
            }
        } else if !near { self.pat_n.clear(); }
        if ui.inp.pressed && over && !self.menu.open && !ui.inp.used {
            ui.inp.used = true;
            let mut pt = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut pt); }
            self.press = Some((pt.x as f32, pt.y as f32, nowd));
        }
        if let Some((px, py, _)) = self.press {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut pt); }
            if ui.inp.down && ((pt.x as f32 - px).abs() + (pt.y as f32 - py).abs()) > 6.0 * s {
                self.press = None;
                // точка захвата: голова над курсором
                self.state = State::Drag { gx: self.x - pt.x as f32, gy: self.y - pt.y as f32 - (PET_H * self.size - 6.0) * s };
                self.last_tick = nowd;
                self.on = None;
                self.jumped = false;
                self.perch_resume = false;
                self.drag_hist.clear();
                unsafe { SetCapture(ui.hwnd); }
                if rand_u32() % 2 == 0 { self.say("Эй, куда несёшь?!", Some("pet_drag")); }
            } else if ui.inp.released {
                self.press = None;
                if let Some((drive, _)) = self.open_drive.take() {
                    // вставили флешку — щелчок по Mimi открывает её
                    spawn_mimi(&["--files", &drive]);
                    self.say("Открываю!", None);
                } else if !matches!(self.state, State::Hop { .. }) {
                    if self.seated() { self.act(State::Wave { t0: nowd }); } else { self.state = State::Hop { t0: nowd }; }
                    let (v, t) = CLICK[rand_u32() as usize % CLICK.len()];
                    self.say(t, Some(v));
                }
            }
        }
        if ui.rclicked(body.0, body.1, body.2, body.3) {
            let (mx, my) = (ui.inp.mx, ui.inp.my);
            let sitting = matches!(self.state, State::Sit { .. });
            self.menu.show((mx - 100.0).clamp(vis_l, (vis_r - 230.0).max(vis_l)), (my - 262.0).max(4.0), vec![
                MenuItem::new("Сказать Mimi…", Some(Ic::Pencil)).hint("Win+S"),
                MenuItem::new("Скажи что-нибудь", Some(Ic::Heart)),
                MenuItem::new("Угостить косточкой", Some(Ic::Paw)),
                MenuItem::new("Займись чем-нибудь", Some(Ic::Star)),
                MenuItem::new("Таймер и напоминания", Some(Ic::Clock)),
                MenuItem::new(if sitting { "Встань" } else { "Посиди" }, Some(Ic::Paw)),
                MenuItem::new(if self.on.is_some() { "Спрыгни с окна" } else if self.seated() { "Слезь с дока" } else { "Залезь на док" }, Some(Ic::Tray)),
                MenuItem::new("Настройки Mimi", Some(Ic::Gear)).sep(),
                MenuItem::new("Спрятать Mimi", Some(Ic::Hide)),
            ], 1);
        }
        if self.menu.open { ui.overlay(0.0, 0.0, ui.w, ui.h); }
        if let Some(i) = menu(ui, &mut self.menu) {
            match i {
                0 => host::later(|| crate::shell::start::toggle(crate::shell::start::Mode::Search)),
                1 => { let (v, t) = chat_line(); self.say(t, v); }
                2 => { self.act(State::Eat { t0: nowd }); self.say("Ура, косточка!", None); }
                3 => { let (what, secs) = pastime(local_time().wHour, rand_u32()); self.play(what, nowd, secs); }
                4 => {
                    let mut rc: RECT = unsafe { std::mem::zeroed() };
                    unsafe { GetWindowRect(ui.hwnd, &mut rc); }
                    let (ax, ay) = (((rc.left + rc.right) / 2), rc.top + ((body.1 - 10.0) * s) as i32);
                    host::later(move || crate::shell::popup::open(crate::shell::popup::Kind::Timer, ax, ay.max(300)));
                }
                5 => { self.state = if matches!(self.state, State::Sit { .. }) { State::Idle } else { State::Sit { until: nowd + 60.0 } }; }
                6 => {
                    if self.seated() || self.on.is_some() { self.leave_dock(); }
                    else if let Some((l, _, r)) = crate::shell::dock::pill_screen() {
                        let to = (r - 46.0 * self.scale).max(l + 46.0 * self.scale);
                        self.face_left = to < self.x;
                        self.goal = Goal::Dock;
                        self.state = State::Walk { to };
                    }
                }
                7 => { spawn_mimi(&["--settings", "mimi"]); }
                _ => {
                    set_flag("Pet", false);
                    let h = ui.hwnd;
                    host::later(move || unsafe { DestroyWindow(h); });
                    crate::shell::try_with(|s| s.pet = std::ptr::null_mut());
                }
            }
        }
    }

    fn rest(&self) -> std::time::Duration { if self.carried() { std::time::Duration::ZERO } else { STEP } }

    fn paced(&self) -> bool {
        if self.dark || self.locked { return false; }
        host::now() - self.ride_at < 0.4 || matches!(self.state, State::Climb { .. } | State::Drag { .. } | State::Fall { .. } | State::Land { .. } | State::Walk { .. } | State::Chase { .. } | State::Hop { .. } | State::Wave { .. } | State::Stretch { .. } | State::Pat { .. })
    }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool {
        if id != 1 { return false; }
        // спрятана (игра на весь экран): вернётся — таймер снова пойдёт чаще
        if !host::visible(hwnd) { host::set_timer(hwnd, 1, 1000); return false; }
        // на время меню и при перетаскивании — без перемещения окна по своей воле
        self.tick();
        let (w, hh) = self.win_px();
        let (x, y) = if let State::Drag { .. } = self.state {
            (self.x as i32 - w / 2, self.y as i32 - ((WIN_H * self.size.max(1.0) - PET_H * self.size - 2.0) * self.scale - self.low()) as i32)
        } else { (self.x as i32 - w / 2, self.y as i32 - hh + self.low() as i32) };
        // окно двигаем, только когда Mimi правда сместилась
        if self.last_pos != (x, y) {
            self.last_pos = (x, y);
            unsafe { SetWindowPos(hwnd, under(), x, y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE); }
        }
        if self.dark || self.locked { return false; }
        // за мышью и окном Mimi едет в каждом кадре монитора, а рисуется реже
        !self.carried() || host::now() - self.drawn_at > STEP.as_secs_f64()
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if msg == WM_DPICHANGED || msg == WM_DISPLAYCHANGE || msg == WM_SETTINGCHANGE {
            let moved = msg != WM_SETTINGCHANGE;
            host::later(move || {
                host::with_view(hwnd, |v| {
                    let p = unsafe { &mut *(v as *mut dyn View as *mut Pet) };
                    p.rescale();
                    // экран стал уже: не остаться за его краем
                    if moved { let (lo, hi) = p.bounds(); p.x = p.x.clamp(lo, hi); }
                });
                place(hwnd);
            });
        }
        if msg == WM_SHOWWINDOW && wp != 0 { host::set_timer(hwnd, 1, 33); }
        // WM_POWERBROADCAST с PBT_POWERSETTINGCHANGE: 0 — экран погашен, 1 — горит, 2 — притушен
        if msg == 0x0218 && wp == 0x8013 && lp != 0 {
            let p = unsafe { &*(lp as *const windows_sys::Win32::System::Power::POWERBROADCAST_SETTING) };
            if p.PowerSetting.data1 == DISPLAY.data1 { self.dark = p.Data[0] == 0; host::set_timer(hwnd, 1, 33); }
        }
        // WM_WTSSESSION_CHANGE: заблокировали и вернулись
        if msg == 0x02B1 && (wp == 7 || wp == 8) { self.locked = wp == 7; host::set_timer(hwnd, 1, 33); }
        // вставили флешку или диск: DBT_DEVICEARRIVAL с томом
        if msg == WM_DEVICECHANGE && wp == 0x8000 && lp != 0 && flag("PetReact", true) {
            #[repr(C)] struct Hdr { size: u32, kind: u32, _r: u32, mask: u32, _f: u16 }
            let h = unsafe { &*(lp as *const Hdr) };
            if h.kind == 2 {
                if let Some(i) = (0..26).find(|i| h.mask & (1 << i) != 0) {
                    let drive = format!("{}:\\", (b'A' + i as u8) as char);
                    self.say(&format!("Новый диск {}. Нажми на меня — открою.", &drive[..2]), None);
                    self.open_drive = Some((drive, host::now()));
                    if self.calm() { self.act(State::Wave { t0: host::now() }); }
                    host::set_timer(hwnd, 1, 33);
                }
            }
        }
        None
    }
}
