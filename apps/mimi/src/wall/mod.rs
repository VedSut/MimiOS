//! Живые обои: погода поверх обычной картинки или своё видео, под значками рабочего стола.
//! Рисует отдельный процесс (`--wall`) с обычными правами: сбой видеодрайвера или кривой файл не заденут оболочку.
//! Обычные обои остаются под его окном, поэтому без него на столе просто прежняя картинка.
//!
//! На время игры процесс закрывается, а не ждёт: только так видеопамять и декодер достаются игре целиком.
//! Во всех остальных случаях (окно на весь экран, батарея, погашенный экран) он стоит на последнем кадре и ничего не делает.

pub(crate) mod sky;

use crate::util::*;
use crate::video::{self, Player};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::RECT as WRECT;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, ScreenToClient, MONITOR_DEFAULTTONULL};
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "MimiWall";
const VIEW: &str = "MimiWallView";
/// от оболочки: wParam — что закрывает стол, lParam — погода за окном
const MSG_STATE: u32 = WM_APP + 1;
/// первый кадр готов; wParam — для какой картинки
const MSG_SHOW: u32 = WM_APP + 2;
const MSG_VIDEO: u32 = WM_APP + 3;
/// погода не чаще 30 кадров в секунду: ей этого хватает
const FRAME: Duration = Duration::from_micros(33_333);

pub const FILES: &str = "*.mp4;*.m4v;*.mov;*.mkv;*.webm;*.avi;*.wmv";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scene { Snow, Rain, Fog, Calm }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Off, Weather, Video }

#[derive(Clone, PartialEq, Debug)]
pub struct Cfg { pub kind: Kind, /** None — как за окном */ pub scene: Option<Scene>, pub file: String, /** от батареи стоять */ pub battery: bool }

pub fn cfg() -> Cfg {
    Cfg {
        kind: match setting("LiveWall").as_deref() { Some("weather") => Kind::Weather, Some("video") => Kind::Video, _ => Kind::Off },
        scene: match setting("LiveWallShow").as_deref() { Some("snow") => Some(Scene::Snow), Some("rain") => Some(Scene::Rain), Some("calm") => Some(Scene::Calm), _ => None },
        file: setting("LiveWallFile").unwrap_or_default(),
        battery: flag("LiveWallBattery", true),
    }
}

impl Cfg {
    fn on(&self) -> bool { match self.kind { Kind::Off => false, Kind::Weather => true, Kind::Video => !self.file.is_empty() } }
    /// подпись окна: по ней оболочка видит, что работает процесс с прежними настройками или от прежней версии
    fn sign(&self) -> String { format!("{self:?} {}", crate::replay::build()) }
}

/// что рисовать по погоде из виджета (deskwidgets::kind); NO — ещё не известна
fn scene_for(k: u8) -> Scene { match k { 5 => Scene::Snow, 4 | 6 => Scene::Rain, 3 => Scene::Fog, _ => Scene::Calm } }
const NO: u8 = 255;

// ------------------------------------------------------------------ со стороны оболочки

static ON: AtomicBool = AtomicBool::new(false);
/// видео не открылось: не пробовать снова, пока не поменяют настройки
static BAD: AtomicBool = AtomicBool::new(false);
static OUTSIDE: AtomicU8 = AtomicU8::new(NO);
/// когда последний раз спрашивали погоду и когда запускали процесс
static ASKED: AtomicU64 = AtomicU64::new(0);
static BORN: AtomicU64 = AtomicU64::new(0);
/// сколько запусков подряд не продержались минуту
static FALLS: AtomicU8 = AtomicU8::new(0);
/// что процесс уже знает
static SENT: AtomicU64 = AtomicU64::new(u64::MAX);

pub fn asked() { ASKED.store(unsafe { GetTickCount64() }, SeqCst); }
pub fn outside(k: u8) { OUTSIDE.store(k, SeqCst); }

/// привести процесс в соответствие с настройками
pub fn sync() {
    let c = cfg();
    ON.store(c.on(), SeqCst);
    BAD.store(false, SeqCst);
    FALLS.store(0, SeqCst);
    BORN.store(0, SeqCst);
    step(close(c.on().then(|| c.sign())));
}

/// закрыть процесс; keep — кроме процесса с такой подписью. Возвращает окно оставленного
fn close(keep: Option<String>) -> HWND {
    let (mut h, mut kept) = (std::ptr::null_mut(), std::ptr::null_mut());
    for _ in 0..50 {
        h = unsafe { FindWindowExW(std::ptr::null_mut(), h, wide(CLASS).as_ptr(), std::ptr::null()) };
        if h.is_null() { break; }
        let mut b = [0u16; 1024];
        let n = unsafe { GetWindowTextW(h, b.as_mut_ptr(), 1024) };
        // заголовок окна короче длинной подписи: сравниваем то, что поместилось
        let title = &b[..n.max(0) as usize];
        if keep.as_ref().is_some_and(|k| { let k = wide(k); n > 0 && k[..k.len() - 1].starts_with(title) }) { kept = h; continue; }
        unsafe { PostMessageW(h, WM_CLOSE, 0, 0); }
    }
    kept
}

fn window() -> HWND { unsafe { FindWindowW(wide(CLASS).as_ptr(), std::ptr::null()) } }

/// сколько ждать перед новым запуском, мс: видеодрайвер, который падает раз за разом, не мучаем
fn pause_after(falls: u8) -> u64 { if falls == 0 { 0 } else { 4000 << falls.min(8) } }

/// раз в две секунды из дока: процесс закрылся сам (сменились мониторы, перезапустился Проводник) — поднять
pub fn tick() { if ON.load(SeqCst) { step(window()); } }

fn step(h: HWND) {
    if !ON.load(SeqCst) || BAD.load(SeqCst) { return; }
    if crate::shell::focus::playing() {
        if !h.is_null() { close(None); }
        return;
    }
    let now = unsafe { GetTickCount64() };
    // виджет погоды спрашивает её сам каждые полчаса; выключен — спрашиваем мы
    let wait = if OUTSIDE.load(SeqCst) == NO { 60_000 } else { 35 * 60_000 };
    let last = ASKED.load(SeqCst);
    if (last == 0 || now - last.min(now) > wait) && !crate::shell::with(|s| s.fullscreen) {
        let c = cfg();
        if c.kind == Kind::Weather && c.scene.is_none() { asked(); std::thread::spawn(crate::shell::deskwidgets::load); }
    }
    let lived = now - BORN.load(SeqCst).min(now);
    if !h.is_null() { if lived > 60_000 { FALLS.store(0, SeqCst); } return; }
    let falls = FALLS.load(SeqCst);
    if lived < pause_after(falls) { return; }
    FALLS.store(falls.saturating_add(1), SeqCst);
    BORN.store(now, SeqCst);
    SENT.store(u64::MAX, SeqCst);
    spawn_mimi(&["--wall"]);
}

/// Десять раз в секунду из дока, вместе с его собственной проверкой окон. full — программа на весь экран,
/// desk — стол поднят над окнами, wins — (окно, свёрнуто)
pub fn watch(full: bool, desk: bool, wins: &[(isize, bool)]) {
    if !ON.load(SeqCst) { return; }
    let bits = full as u64 | ((!desk && covered(wins)) as u64) << 1;
    let k = OUTSIDE.load(SeqCst);
    let msg = bits | (k as u64) << 8;
    if SENT.load(SeqCst) == msg { return; }
    let h = window();
    if !h.is_null() && unsafe { PostMessageW(h, MSG_STATE, bits as usize, k as isize) } != 0 { SENT.store(msg, SeqCst); }
}

/// на каждом мониторе есть развёрнутое окно: стола не видно нигде
fn covered(wins: &[(isize, bool)]) -> bool {
    let mut m: Vec<isize> = wins.iter().filter(|w| !w.1).map(|w| w.0 as HWND).filter(|&h| unsafe { IsWindowVisible(h) != 0 && IsIconic(h) == 0 && (IsZoomed(h) != 0 || crate::shell::focus::fills(h)) })
        .map(|h| unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONULL) } as isize).filter(|m| *m != 0).collect();
    m.sort_unstable();
    m.dedup();
    !m.is_empty() && m.len() as i32 >= unsafe { GetSystemMetrics(SM_CMONITORS) }
}

/// слово от процесса обоев
pub fn said(s: &str) {
    match s {
        // только что запустился: рассказать ему всё заново
        "hello" => SENT.store(u64::MAX, SeqCst),
        "bad" => {
            BAD.store(true, SeqCst);
            crate::shell::notify::here("Живые обои не включились", "Файла нет на месте, или Windows не понимает это видео. Лучше всего подходит обычный MP4.", "settings:look", None);
        }
        _ => {}
    }
}

// ------------------------------------------------------------------ процесс обоев

/// всё, от чего зависит, играть или стоять
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Now { /** оболочка ответила */ told: bool, full: bool, covered: bool, battery: bool, saver: bool, dark: bool, locked: bool }

/// battery_stops — настройка «От батареи останавливать». Режим экономии важнее её
fn plays(n: &Now, battery_stops: bool) -> bool { n.told && !(n.full || n.covered || n.dark || n.locked || n.saver || (n.battery && battery_stops)) }

struct Input { now: Now, outside: u8, /** какой по счёту обычной картинке соответствует кадр */ pic: usize }
static INPUT: Mutex<Input> = Mutex::new(Input { now: Now { told: false, full: false, covered: false, battery: false, saver: false, dark: false, locked: false }, outside: NO, pic: 1 });
static WAKE: Condvar = Condvar::new();
static HOME: AtomicIsize = AtomicIsize::new(0);
static ECO: AtomicBool = AtomicBool::new(false);

fn input() -> MutexGuard<'static, Input> { INPUT.lock().unwrap_or_else(|e| e.into_inner()) }
fn tell(f: impl FnOnce(&mut Input)) { f(&mut input()); WAKE.notify_all(); }

/// Сохранять нечего, а обычный выход ждал бы видеодрайвер, который мог и зависнуть. Оболочка поднимет процесс заново, если он ещё нужен
fn quit() -> ! { unsafe { TerminateProcess(GetCurrentProcess(), 0); } std::process::exit(0) }

fn power() {
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    unsafe { GetSystemPowerStatus(&mut s); }
    tell(|i| { i.now.battery = s.ACLineStatus == 0; i.now.saver = s.SystemStatusFlag == 1 || ECO.load(SeqCst); });
}

type Guid = windows_sys::core::GUID;
/// GUID_ACTIVE_POWER_SCHEME, GUID_POWER_SAVING_STATUS
const SCHEME: Guid = Guid::from_u128(0x31f9f286_5084_42fe_b720_2b0264993763);
const SAVING: Guid = Guid::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5);

unsafe extern "system" fn proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    static CREATED: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    match msg {
        MSG_STATE => tell(|i| { i.now.told = true; i.now.full = w & 1 != 0; i.now.covered = w & 2 != 0; i.outside = l as u8; }),
        MSG_SHOW => if input().pic == w { ShowWindow(HOME.load(SeqCst) as HWND, SW_SHOWNA); },
        // окно ждать не должно: его очередь ввода общая с Проводником
        MSG_VIDEO if w == video::FAILED => { std::thread::spawn(bad); }
        WM_TIMER => if attach(h) { KillTimer(h, 1); },
        WM_POWERBROADCAST => {
            if w == PBT_POWERSETTINGCHANGE as usize && l != 0 {
                let p = &*(l as *const POWERBROADCAST_SETTING);
                if p.PowerSetting.data1 == crate::pet::DISPLAY.data1 { let dark = p.Data[0] == 0; tell(|i| i.now.dark = dark); }
                if p.PowerSetting.data1 == SCHEME.data1 && p.DataLength >= 16 {
                    let g = std::ptr::read_unaligned(p.Data.as_ptr() as *const Guid);
                    ECO.store(crate::sys::schemes::same(&g, &crate::sys::schemes::ECO), SeqCst);
                }
            }
            power();
            return 1;
        }
        // WM_WTSSESSION_CHANGE: сеанс отключили или заблокировали; снова можно — только после разблокировки
        0x02B1 => match w { 2 | 4 | 7 => tell(|i| i.now.locked = true), 8 => tell(|i| i.now.locked = false), _ => {} },
        // Сменилась обычная картинка: показать её сразу, даже когда стоим на паузе, а погода ляжет поверх с первым же кадром
        WM_SETTINGCHANGE if w == SPI_SETDESKWALLPAPER as usize && cfg().kind == Kind::Weather => {
            ShowWindow(HOME.load(SeqCst) as HWND, SW_HIDE);
            tell(|i| i.pic += 1);
        }
        WM_DISPLAYCHANGE => if HOME.load(SeqCst) != 0 && screens() != *SCREENS.lock().unwrap_or_else(|e| e.into_inner()) { quit() },
        WM_CLOSE => quit(),
        WM_ENDSESSION if w != 0 => quit(),
        // Проводник запустился заново: прежнего места за значками больше нет
        m if m == *CREATED.get_or_init(|| RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())) => { let v = HOME.load(SeqCst) as HWND; if !v.is_null() && IsWindow(v) == 0 { quit() } }
        _ => return DefWindowProcW(h, msg, w, l),
    }
    0
}

unsafe extern "system" fn view_proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg { WM_ERASEBKGND => 1, WM_DESTROY => quit(), _ => DefWindowProcW(h, msg, w, l) }
}

static SCREENS: Mutex<Vec<[i32; 4]>> = Mutex::new(Vec::new());
fn screens() -> Vec<[i32; 4]> { crate::shell::snip::monitors().iter().map(|r| [r.left, r.top, r.right, r.bottom]).collect() }

/// место всех мониторов вместе
fn union(s: &[[i32; 4]]) -> [i32; 4] { s.iter().fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |a, r| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]) }

/// Встать между картинкой и значками. false — Проводника ещё нет
unsafe fn attach(main: HWND) -> bool {
    if HOME.load(SeqCst) != 0 { return true; }
    let s = screens();
    if s.is_empty() { return false; }
    let Some(layer) = crate::sys::desktop::wall_layer() else { return false };
    let u = union(&s);
    let mut p = POINT { x: u[0], y: u[1] };
    ScreenToClient(layer, &mut p);
    // выключенное окно не получает мыши; показывается с первым кадром
    let v = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_NOPARENTNOTIFY, wide(VIEW).as_ptr(), std::ptr::null(), WS_CHILD | WS_DISABLED, p.x, p.y, u[2] - u[0], u[3] - u[1], layer, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
    if v.is_null() { log(&format!("wall window: {}", GetLastError())); return false; }
    HOME.store(v as isize, SeqCst);
    *SCREENS.lock().unwrap_or_else(|e| e.into_inner()) = s.clone();
    let (main, v) = (main as isize, v as isize);
    std::thread::spawn(move || {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        if let Err(e) = paint(v, main, &cfg(), &s) { log(&format!("wall: {e}")); }
        quit()
    });
    true
}

pub fn run() {
    unsafe {
        // один на сеанс; прежний в это время закрывается
        let m = CreateMutexW(std::ptr::null(), 0, wide(r"Local\MimiOS.Wall").as_ptr());
        if !m.is_null() && WaitForSingleObject(m, 5000) == WAIT_TIMEOUT { return; }
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // занят процессор — обои уступают
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
        for (name, f) in [(CLASS, proc as unsafe extern "system" fn(HWND, u32, usize, isize) -> isize), (VIEW, view_proc)] {
            let name = wide(name);
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(f);
            wc.lpszClassName = name.as_ptr();
            RegisterClassW(&wc);
        }
        // отдельное скрытое окно: окну внутри чужого Windows о мониторах, питании и блокировке не сообщает
        let h = CreateWindowExW(WS_EX_TOOLWINDOW, wide(CLASS).as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        // настройки читаем, когда окно уже есть: о том, что поменяют позже, sync скажет через него
        let c = cfg();
        if h.is_null() || !c.on() { return; }
        SetWindowTextW(h, wide(&c.sign()).as_ptr());
        for g in [&crate::pet::DISPLAY, &SCHEME, &SAVING] { RegisterPowerSettingNotification(h, g, 0); }
        #[link(name = "wtsapi32")] extern "system" { fn WTSRegisterSessionNotification(h: HWND, flags: u32) -> i32; }
        WTSRegisterSessionNotification(h, 0);
        power();
        shell_cmd("wall:hello");
        // при входе Проводник появляется позже нас
        if !attach(h) { SetTimer(h, 1, 500, None); }
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 { DispatchMessageW(&m); }
    }
}

fn bad() { shell_cmd("wall:bad"); quit() }

/// Дождаться, когда можно играть. Пока нельзя, поток спит, а видео стоит: ни кадров, ни декодера
fn gate(stops: bool, film: Option<&Player>) -> (u8, usize) {
    let mut i = input();
    if plays(&i.now, stops) { return (i.outside, i.pic); }
    // плеер может ответить не сразу, а окну обоев ждать нельзя: зовём его, отпустив замок
    drop(i);
    if let Some(f) = film { f.pause(); }
    i = input();
    while !plays(&i.now, stops) { i = WAKE.wait(i).unwrap_or_else(|e| e.into_inner()); }
    let r = (i.outside, i.pic);
    drop(i);
    if let Some(f) = film { f.play(); }
    r
}

fn swapchain(dev: &ID3D11Device, view: isize, w: u32, h: u32) -> Result<IDXGISwapChain1> {
    unsafe {
        let d: IDXGIDevice1 = dev.cast()?;
        // видеокарта сначала обслужит всех остальных
        let _ = d.SetGPUThreadPriority(-4);
        let _ = d.SetMaximumFrameLatency(1);
        let f: IDXGIFactory2 = d.GetAdapter()?.GetParent()?;
        let make = |effect| f.CreateSwapChainForHwnd(dev, windows::Win32::Foundation::HWND(view as _), &DXGI_SWAP_CHAIN_DESC1 {
            Width: w, Height: h, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_STRETCH, SwapEffect: effect, AlphaMode: DXGI_ALPHA_MODE_IGNORE, ..Default::default()
        }, None, None);
        // слабому драйверу (виртуальная машина) новый способ может не даться
        make(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL).or_else(|_| make(DXGI_SWAP_EFFECT_SEQUENTIAL))
    }
}

fn paint(view: isize, main: isize, c: &Cfg, s: &[[i32; 4]]) -> Result<()> {
    gate(c.battery, None);
    let u = union(s);
    let (w, h) = ((u[2] - u[0]) as u32, (u[3] - u[1]) as u32);
    let at: Vec<WRECT> = s.iter().map(|r| WRECT { left: r[0] - u[0], top: r[1] - u[1], right: r[2] - u[0], bottom: r[3] - u[1] }).collect();
    let film = if c.kind == Kind::Video { match Player::open_silent(&c.file, main as HWND, MSG_VIDEO) { Some(p) => Some(p), None => { bad(); None } } } else { None };
    let dev = match &film { Some(f) => f.dev().clone(), None => video::device()?.0 };
    let sc = swapchain(&dev, view, w, h)?;
    let buf: ID3D11Texture2D = unsafe { sc.GetBuffer(0)? };
    let mut shown = 0;
    let mut present = |pic: usize| -> Result<()> {
        unsafe { sc.Present(0, DXGI_PRESENT(0)).ok()?; }
        if shown != pic { shown = pic; unsafe { PostMessageW(main as HWND, MSG_SHOW, pic, 0); } }
        Ok(())
    };
    if let Some(f) = &film {
        let born = Instant::now();
        while f.size().is_none() {
            // звук без картинки или формат, который открылся, но не играет
            if born.elapsed() > Duration::from_secs(15) { bad(); }
            std::thread::sleep(Duration::from_millis(20));
        }
        f.drop_sound();
        f.repeat(true);
        f.play();
        let (mut last, mut gap) = (Instant::now(), 0.04f32);
        loop {
            let (_, pic) = gate(c.battery, film.as_ref());
            if !f.fresh() { std::thread::sleep(Duration::from_millis(3)); continue; }
            let Some((fw, fh)) = f.size() else { continue };
            for r in &at { f.blit(&buf, video::cover(fw as f32, fh as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32), *r)?; }
            present(pic)?;
            // следующий кадр раньше не появится: спим почти до него, а не спрашиваем всё время
            gap = last.elapsed().as_secs_f32().clamp(0.004, gap * 1.02);
            last = Instant::now();
            std::thread::sleep(Duration::from_secs_f32(gap * 0.7));
        }
    }
    let mut sky = sky::Sky::new(&dev, &buf)?;
    let (mut t, mut last, mut have) = (0.0f64, Instant::now(), None);
    loop {
        let (k, pic) = gate(c.battery, None);
        let scene = c.scene.unwrap_or_else(|| scene_for(k));
        if have != Some((scene, pic)) { sky.backdrop(&crate::settings::current_wallpaper(), &at, scene)?; have = Some((scene, pic)); }
        let start = Instant::now();
        // после паузы частицы продолжают с того же места
        t += (start - last).as_secs_f64().min(0.1);
        last = start;
        sky.draw(t)?;
        present(pic)?;
        let spent = start.elapsed();
        // туман плывёт медленно, ему хватает и половины кадров. Не успеваем — половину времени всё равно оставляем другим
        let frame = if scene == Scene::Fog { FRAME * 2 } else { FRAME };
        std::thread::sleep(frame.saturating_sub(spent).max(spent));
    }
}

#[cfg(test)]
mod tests;
