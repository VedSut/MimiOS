//! Откаты: последние секунды игры всегда под рукой, Win+Alt+G сохраняет их в видео.
//! Пишет отдельный процесс (`--replay`): сбой видеодрайвера не должен задеть оболочку.
//! Картинку сжимает сама видеокарта, готовые кадры лежат во временных файлах, которые исчезают вместе с процессом.
//! Запись экрана по кнопке (Win+Alt+R) берёт те же сжатые кадры и сразу пишет их в свой файл: экран кодируется один раз.

use crate::util::*;
use std::collections::VecDeque;
use std::fs::File;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{Interface, Result, GUID, PCWSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, HMODULE, POINT, RECT as WRECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

const CLASS: &str = "MimiReplay";
const MSG_SAVE: u32 = wm::WM_APP + 1;
const MSG_STATE: u32 = wm::WM_APP + 2;
/// начать или закончить запись экрана; wParam — окно игры
const MSG_REC: u32 = wm::WM_APP + 3;
/// 0 — записи нет, иначе её секунды + 1
const MSG_REC_TIME: u32 = wm::WM_APP + 4;
/// запись дописана: без откатов процессу больше нечего делать
const MSG_DONE: u32 = wm::WM_APP + 5;
/// если на диске осталось меньше, запись заканчивается сама
const LEAST: u64 = 300 << 20;
const RATE: u32 = 48000;
/// 100 нс — единица времени в видео
const SEC: i64 = 10_000_000;

pub const TIMES: [(u32, &str); 7] = [(15, "15 секунд"), (30, "30 секунд"), (60, "1 минута"), (120, "2 минуты"), (300, "5 минут"), (600, "10 минут"), (1200, "20 минут")];
pub const HEIGHTS: [(u32, &str); 4] = [(0, "Как на экране"), (1440, "1440p"), (1080, "1080p"), (720, "720p")];
pub const FPS: [u32; 3] = [30, 60, 120];
pub const MIN_MBPS: u32 = 5;
pub const MAX_MBPS: u32 = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Cfg { pub secs: u32, pub height: u32, pub fps: u32, pub mbps: u32, pub hevc: bool, pub dir: PathBuf, pub sound: bool, pub mic: bool, pub games: bool }

pub fn cfg() -> Cfg {
    let num = |k: &str, d: u32, lo: u32, hi: u32| setting(k).and_then(|s| s.parse().ok()).unwrap_or(d).clamp(lo, hi);
    Cfg {
        secs: num("ReplaySecs", 60, 5, 1200),
        height: num("ReplayHeight", 0, 0, 4320),
        fps: num("ReplayFps", 60, 24, 120),
        mbps: num("ReplayMbps", 30, MIN_MBPS, MAX_MBPS),
        hevc: setting("ReplayCodec").as_deref() == Some("hevc"),
        dir: setting("ReplayDir").filter(|s| !s.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join("Videos").join("Откаты")),
        sound: flag("ReplaySound", true),
        mic: flag("ReplayMic", false),
        games: flag("ReplayGames", false),
    }
}

impl Cfg {
    /// сколько места займёт один откат, байт
    pub fn size(&self) -> u64 { self.secs as u64 * (self.mbps as u64 * 125_000 + if self.sound || self.mic { 24_000 } else { 0 }) }
    /// подпись окна записи: настройки, а за ними сборка Mimi.exe
    fn sign(&self) -> String { format!("{self:?} {}", build()) }
}

/// Какой Mimi.exe запущен: версия и время файла. После обновления процесс записи остаётся прежним,
/// пока его не сменить, и по этой строке его видно. Читается один раз: потом под тем же именем лежит уже другой файл
pub(crate) fn build() -> &'static str {
    static B: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    B.get_or_init(|| {
        let t = std::fs::metadata(mimi_exe()).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        format!("{} {t}", crate::sys::update::VERSION)
    })
}

// ------------------------------------------------------------------ со стороны оболочки

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State { Off, Starting, On, Waiting, Failed }

fn window() -> windows_sys::Win32::Foundation::HWND { unsafe { wm::FindWindowW(wide(CLASS).as_ptr(), std::ptr::null()) } }

/// чем уже идущая запись отличается от нужной
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit { Same, OldBuild, Other }

fn fit(title: &str, c: &Cfg) -> Fit {
    // в 1.6.0 и раньше в подписи были одни настройки
    if title == c.sign() { Fit::Same } else if title.starts_with(&format!("{c:?}")) { Fit::OldBuild } else { Fit::Other }
}

fn title(h: windows_sys::Win32::Foundation::HWND) -> String {
    let mut b = [0u16; 1024];
    let n = unsafe { wm::GetWindowTextW(h, b.as_mut_ptr(), 1024) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn rec_of(h: windows_sys::Win32::Foundation::HWND) -> Option<u32> {
    let mut r = 0usize;
    if !h.is_null() { unsafe { wm::SendMessageTimeoutW(h, MSG_REC_TIME, 0, 0, wm::SMTO_ABORTIFHUNG, 100, &mut r); } }
    (r as u32).checked_sub(1)
}

/// сколько секунд идёт запись экрана; None — не идёт
pub fn recording() -> Option<u32> { rec_of(window()) }

/// жив ли процесс записи
pub fn alive() -> bool { !window().is_null() }

/// начать или закончить запись экрана; game — окно игры
pub fn record(game: isize) {
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    let h = window();
    if !h.is_null() {
        let t = title(h);
        if t.is_empty() || t.ends_with(build()) { unsafe { wm::PostMessageW(h, MSG_REC, game as usize, 0); } return; }
        // прежняя версия записывать по кнопке не умеет
        unsafe { wm::PostMessageW(h, wm::WM_CLOSE, 0, 0); }
    }
    // процесс ещё поднимается: второе нажатие завело бы вторую запись
    let mut a = ASKED.lock().unwrap();
    if a.is_some_and(|t| t.elapsed() < Duration::from_secs(4)) { return; }
    *a = Some(Instant::now());
    spawn_mimi(&["--replay", "--rec", &game.to_string()]);
}

/// запись ведёт прежняя версия Mimi: сменить её, когда не идёт игра
static STALE: AtomicBool = AtomicBool::new(false);

/// раз в минуту: перейти на новую версию. Смена обрывает накопленное, поэтому посреди игры ждём её конца
pub fn tick(game: bool) {
    // сразу после запуска оболочка ещё не знает, что открыта игра
    static CALM: AtomicU32 = AtomicU32::new(0);
    if !STALE.load(Ordering::Relaxed) { return; }
    if game || game_in_front() { CALM.store(0, Ordering::Relaxed); return; }
    if CALM.fetch_add(1, Ordering::Relaxed) == 0 { return; }
    CALM.store(0, Ordering::Relaxed);
    apply(true);
}

/// привести запись в соответствие с настройками
pub fn sync() { apply(false) }

/// fresh — заменить и прежнюю версию
fn apply(fresh: bool) {
    let want = flag("Replay", false);
    let cfg = cfg();
    let mut stale = false;
    let mut kept = false;
    let mut all = Vec::new();
    let mut h = std::ptr::null_mut();
    loop {
        h = unsafe { wm::FindWindowExW(std::ptr::null_mut(), h, wide(CLASS).as_ptr(), std::ptr::null()) };
        if h.is_null() || all.len() > 50 { break; }
        all.push(h);
    }
    for h in all {
        // идущую запись экрана не обрываем: когда она закончится, оболочка сверит всё ещё раз
        if rec_of(h).is_some() { kept = true; continue; }
        if want && !kept {
            match fit(&title(h), &cfg) {
                Fit::Same => { kept = true; continue; }
                Fit::OldBuild if !fresh => { (kept, stale) = (true, true); continue; }
                _ => {}
            }
        }
        unsafe { wm::PostMessageW(h, wm::WM_CLOSE, 0, 0); }
    }
    STALE.store(stale, Ordering::Relaxed);
    if want && !kept { spawn_mimi(&["--replay"]); }
}

pub fn state() -> State {
    if !flag("Replay", false) { return State::Off; }
    let h = window();
    if h.is_null() { return State::Starting; }
    let mut r = 0usize;
    unsafe { wm::SendMessageTimeoutW(h, MSG_STATE, 0, 0, wm::SMTO_ABORTIFHUNG, 100, &mut r); }
    match r { 1 => State::On, 2 => State::Waiting, 3 => State::Failed, _ => State::Starting }
}

/// сохранить откат; game — окно игры. false — запись не идёт
pub fn save(game: isize) -> bool {
    let h = window();
    if h.is_null() || !flag("Replay", false) { return false; }
    unsafe { wm::PostMessageW(h, MSG_SAVE, game as usize, 0) != 0 }
}

// ------------------------------------------------------------------ хранилище

#[derive(Clone, Copy, Debug)]
struct Pkt { off: u64, len: u32, t: i64, key: bool }

struct Seg { file: File, pkts: Vec<Pkt>, size: u64 }

/// сжатые кадры за последние секунды, кусками по несколько секунд
struct Store { dir: PathBuf, keep: i64, segs: VecDeque<Arc<Mutex<Seg>>>, n: u32 }

impl Store {
    fn new(dir: PathBuf, secs: u32) -> Self { let _ = std::fs::create_dir_all(&dir); Store { dir, keep: secs as i64 * SEC, segs: VecDeque::new(), n: 0 } }

    fn push(&mut self, data: &[u8], t: i64, key: bool) -> std::io::Result<()> {
        let fresh = match self.segs.back() { None => true, Some(s) => key && s.lock().unwrap().pkts.first().is_some_and(|p| t - p.t >= 5 * SEC) };
        if fresh {
            if !key { return Ok(()); }
            self.n += 1;
            let file = temp(&self.dir.join(format!("{}-{}.tmp", std::process::id(), self.n)))?;
            self.segs.push_back(Arc::new(Mutex::new(Seg { file, pkts: Vec::new(), size: 0 })));
            // первый кусок не нужен, когда следующий уже покрывает всё время
            while self.segs.len() > 1 && self.segs[1].lock().unwrap().pkts.first().is_some_and(|p| t - p.t > self.keep) { self.segs.pop_front(); }
        }
        let mut s = self.segs.back().unwrap().lock().unwrap();
        let mut done = 0;
        while done < data.len() { done += s.file.seek_write(&data[done..], s.size + done as u64)?; }
        let off = s.size;
        s.pkts.push(Pkt { off, len: data.len() as u32, t, key });
        s.size += data.len() as u64;
        Ok(())
    }

    /// кадры последних `keep`: начало — на опорном кадре
    fn tail(&self) -> Vec<(Arc<Mutex<Seg>>, Pkt)> {
        let all: Vec<_> = self.segs.iter().flat_map(|s| { let p = s.lock().unwrap().pkts.clone(); p.into_iter().map(move |p| (s.clone(), p)) }).collect();
        let Some(end) = all.last().map(|p| p.1.t) else { return all };
        let from = all.iter().rposition(|p| p.1.key && end - p.1.t >= self.keep).or_else(|| all.iter().position(|p| p.1.key)).unwrap_or(0);
        all[from..].to_vec()
    }
}

/// время записи: стоит, пока запись на паузе
#[derive(Default)]
struct Clock { since: Option<Instant>, acc: i64 }

impl Clock {
    fn now(&self) -> i64 { self.acc + self.since.map_or(0, |s| (s.elapsed().as_nanos() / 100) as i64) }
    fn run(&mut self, on: bool) {
        if on == self.since.is_some() { return; }
        self.acc = self.now();
        self.since = on.then(Instant::now);
    }
}

/// секунда звука: тишина места не занимает, у микрофона каналы одинаковые и хранится один
enum Part { Silent, Mono, Stereo, Mem(Vec<[i16; 2]>) }

const PART: usize = RATE as usize;

/// Звук без сжатия, с привязкой к времени записи. Лежит во временном файле, как и видео:
/// в памяти пять минут двух дорожек занимали четверть гигабайта
struct Pcm { base: i64, parts: VecDeque<Part>, cur: Vec<[i16; 2]>, keep: usize, file: Option<File>, seen: Option<(i64, Vec<[i16; 2]>)> }

impl Pcm {
    fn new(dir: &Path, name: &str, secs: u32) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let file = temp(&dir.join(format!("{}-{name}.tmp", std::process::id()))).map_err(|e| log(&format!("replay sound: {e}"))).ok();
        Pcm { file, ..Pcm::short(secs) }
    }

    /// несколько секунд прямо в памяти
    fn short(secs: u32) -> Self { Pcm { base: 0, parts: VecDeque::new(), cur: Vec::with_capacity(PART), keep: secs as usize + 8, file: None, seen: None } }

    /// место секунды в файле: они ложатся по кругу
    fn at(&self, start: i64) -> u64 { (start / PART as i64) as u64 % (self.keep as u64 + 1) * PART as u64 * 4 }

    fn have(&self) -> i64 { self.base + (self.parts.len() * PART + self.cur.len()) as i64 }

    /// кусок, который закончился в момент `end` (в отсчётах)
    fn push(&mut self, end: i64, s: &[[i16; 2]]) {
        let start = end - s.len() as i64;
        let have = self.have();
        let slack = RATE as i64 / 20;
        if start > have + slack {
            // тишина: Windows в это время ничего не присылает
            if (start - have) as usize >= self.keep * PART {
                self.parts.clear();
                self.cur.clear();
                // секунды начинаются на ровных отсчётах: по ним считается место в файле
                self.base = start / PART as i64 * PART as i64;
            }
            let mut gap = (start - self.have()) as usize;
            while gap > 0 { let n = gap.min(PART - self.cur.len()); self.cur.resize(self.cur.len() + n, [0; 2]); gap -= n; self.flush(); }
        } else if have > end + slack { return; }
        let mut s = s;
        while !s.is_empty() { let (a, b) = s.split_at(s.len().min(PART - self.cur.len())); self.cur.extend_from_slice(a); s = b; self.flush(); }
    }

    /// секунда набралась: убрать её в файл
    fn flush(&mut self) {
        if self.cur.len() < PART { return; }
        let at = self.at(self.base + (self.parts.len() * PART) as i64);
        let put = |b: Vec<u8>| -> bool {
            let Some(f) = &self.file else { return false };
            let mut n = 0;
            while n < b.len() { match f.seek_write(&b[n..], at + n as u64) { Ok(k) if k > 0 => n += k, _ => return false } }
            true
        };
        let c = &self.cur;
        let part = if c.iter().all(|v| *v == [0; 2]) { Part::Silent }
            else if c.iter().all(|v| v[0] == v[1]) && put(c.iter().flat_map(|v| v[0].to_le_bytes()).collect()) { Part::Mono }
            else if put(c.iter().flatten().flat_map(|v| v.to_le_bytes()).collect()) { Part::Stereo }
            // на диске нет места — остаётся память
            else { Part::Mem(c.clone()) };
        self.parts.push_back(part);
        self.cur.clear();
        while self.parts.len() > self.keep { self.parts.pop_front(); self.base += PART as i64; }
    }

    /// звук с отсчёта from; чего нет — тишина
    fn read(&mut self, from: i64, out: &mut [[i16; 2]]) {
        for (k, o) in out.iter_mut().enumerate() {
            let i = from + k as i64;
            *o = [0; 2];
            if i < self.base { continue; }
            let (n, x) = (((i - self.base) / PART as i64) as usize, ((i - self.base) % PART as i64) as usize);
            if n >= self.parts.len() { if let Some(v) = self.cur.get((i - self.base) as usize - self.parts.len() * PART) { *o = *v; } continue; }
            let start = i - x as i64;
            if self.seen.as_ref().is_none_or(|s| s.0 != start) { self.seen = Some((start, self.load(n, start))); }
            *o = self.seen.as_ref().and_then(|s| s.1.get(x).copied()).unwrap_or([0; 2]);
        }
    }

    fn load(&self, n: usize, start: i64) -> Vec<[i16; 2]> {
        let size = match &self.parts[n] { Part::Silent => return Vec::new(), Part::Mem(v) => return v.clone(), Part::Mono => PART * 2, Part::Stereo => PART * 4 };
        let (mut b, mut n) = (vec![0u8; size], 0);
        let Some(f) = &self.file else { return Vec::new() };
        while n < size { match f.seek_read(&mut b[n..], self.at(start) + n as u64) { Ok(k) if k > 0 => n += k, _ => return Vec::new() } }
        let v = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]);
        (0..PART).map(|i| if size == PART * 2 { [v(i * 2); 2] } else { [v(i * 4), v(i * 4 + 2)] }).collect()
    }
}

/// временный файл: исчезает вместе с процессом, после сбоя ничего не остаётся
fn temp(p: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).share_mode(7).attributes(0x100).custom_flags(0x0400_0000).open(p)
}

/// звук компьютера и микрофон
struct Rings { sound: Option<Mutex<Pcm>>, mic: Option<Mutex<Pcm>> }

impl Rings {
    fn new(c: &Cfg, make: impl Fn(&str) -> Pcm) -> Self { Rings { sound: c.sound.then(|| Mutex::new(make("sound"))), mic: c.mic.then(|| Mutex::new(make("mic"))) } }
    fn any(&self) -> bool { self.sound.is_some() || self.mic.is_some() }
    /// звук, который закончился в момент t
    fn push(&self, mic: bool, t: i64, s: &[[i16; 2]]) { if let Some(r) = if mic { &self.mic } else { &self.sound } { r.lock().unwrap().push(t * RATE as i64 / SEC, s); } }
    /// n отсчётов вместе, готовые для файла
    fn mix(&self, from: i64, n: usize) -> Vec<u8> {
        let mut mix = vec![[0i32; 2]; n];
        let mut one = vec![[0i16; 2]; n];
        for r in [&self.sound, &self.mic].into_iter().flatten() {
            r.lock().unwrap().read(from, &mut one);
            for (m, v) in mix.iter_mut().zip(&one) { m[0] += v[0] as i32; m[1] += v[1] as i32; }
        }
        mix.iter().flatten().flat_map(|v| ((*v).clamp(-32768, 32767) as i16).to_le_bytes()).collect()
    }
}

/// Откатам достаётся не всё, что снято: запись экрана идёт и на рабочем столе, а откаты бывают «только в играх».
/// Пока им ничего не достаётся, их время стоит
#[derive(Default)]
struct Tap { on: bool, at: i64, skip: i64, key: bool }

impl Tap {
    /// true — после перерыва нужен опорный кадр
    fn run(&mut self, on: bool, now: i64) -> bool {
        if on == self.on { return false; }
        if on { self.skip += now - self.at; if now > self.at { self.key = false; } }
        (self.on, self.at) = (on, now);
        on && !self.key
    }
    fn map(&self, t: i64) -> Option<i64> { (self.on && t >= self.at).then_some(t - self.skip) }
}

/// запись экрана: кадры и звук забирает её поток; from — время первого кадра
struct Rec { tx: Sender<Piece>, snd: Arc<Rings>, from: Option<i64> }

enum Piece { Frame(Frame), Stop(&'static str) }
struct Frame { data: Vec<u8>, t: i64, key: bool, kind: Kind }

struct Shared { cfg: Cfg, clock: Mutex<Clock>, tap: Mutex<Tap>, store: Mutex<Store>, kind: Mutex<Option<Kind>>, snd: Rings, rec: Mutex<Option<Rec>>, key: AtomicBool }

impl Shared {
    fn new(cfg: Cfg, tmp: PathBuf) -> Self {
        Shared {
            clock: Mutex::default(), tap: Mutex::default(), kind: Mutex::new(None), rec: Mutex::new(None), key: AtomicBool::new(false),
            snd: Rings::new(&cfg, |n| Pcm::new(&tmp, n, cfg.secs)), store: Mutex::new(Store::new(tmp, cfg.secs)), cfg,
        }
    }

    /// сжатый кадр: откатам и записи
    fn packet(&self, data: &[u8], t: i64, key: bool, kind: &Kind) -> std::io::Result<()> {
        let mine = { let mut p = self.tap.lock().unwrap(); let m = p.map(t); if m.is_some() { p.key |= key; } m.filter(|_| p.key) };
        let kept = mine.map_or(Ok(()), |t| self.store.lock().unwrap().push(data, t, key));
        let mut rec = self.rec.lock().unwrap();
        let Some(r) = rec.as_mut() else { return kept };
        if r.from.is_none() && key { r.from = Some(t); }
        // shortcut: очередь без предела, упрётся в память, если диск встанет на минуты; тогда — предел и остановка записи
        if r.from.is_some() { let _ = r.tx.send(Piece::Frame(Frame { data: data.to_vec(), t, key, kind: kind.clone() })); }
        // откатам не хватило места, а запись может идти на другой диск: её не роняем
        if kept.is_err() { self.store.lock().unwrap().segs.clear(); }
        Ok(())
    }

    fn heard(&self, mic: bool, t: i64, s: &[[i16; 2]]) {
        if let Some(t) = self.tap.lock().unwrap().map(t) { self.snd.push(mic, t, s); }
        if let Some(r) = &*self.rec.lock().unwrap() { r.snd.push(mic, t, s); }
    }

    /// начать или закончить запись экрана
    fn toggle(self: &Arc<Self>, game: isize) {
        let mut rec = self.rec.lock().unwrap();
        // канал закроется, и поток записи допишет файл
        if rec.take().is_some() { return; }
        let (tx, rx) = channel();
        let snd = Arc::new(Rings::new(&self.cfg, |_| Pcm::short(3)));
        *rec = Some(Rec { tx, snd: snd.clone(), from: None });
        self.key.store(true, Ordering::SeqCst);
        ACTIVE.fetch_add(1, Ordering::SeqCst);
        let s = self.clone();
        std::thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let (file, why) = film(&s.cfg, &snd, &rx, &game_name(game), || { shell_cmd("replay:rec-on:"); });
            // остановилась сама
            { let mut r = s.rec.lock().unwrap(); if r.as_ref().is_some_and(|r| Arc::ptr_eq(&r.snd, &snd)) { *r = None; } }
            ACTIVE.fetch_sub(1, Ordering::SeqCst);
            if let Some(w) = why { log(&format!("rec: {w}")); }
            shell_cmd(&match (file, why) {
                (Some(f), None) => format!("replay:rec-saved:{}", f.display()),
                (Some(f), Some(w)) => format!("replay:rec-cut:{w}|{}", f.display()),
                (None, w) => format!("replay:rec-failed:{}", w.unwrap_or("Она закончилась раньше, чем успела начаться.")),
            });
            unsafe { wm::PostMessageW(window(), MSG_DONE, 0, 0); }
        });
    }
}

/// описание видео для файла
#[derive(Clone)]
struct Kind(IMFMediaType);
unsafe impl Send for Kind {}

static STATE: AtomicU32 = AtomicU32::new(0);
static SAVING: AtomicBool = AtomicBool::new(false);
/// сколько потоков пишут запись экрана: новая может начаться, пока прежняя дописывается
static ACTIVE: AtomicU32 = AtomicU32::new(0);
/// экран погашен: писать нечего, а открытый микрофон не дал бы компьютеру уснуть
static DARK: AtomicBool = AtomicBool::new(false);

// ------------------------------------------------------------------ процесс записи

static SHARED: Mutex<Option<Arc<Shared>>> = Mutex::new(None);

unsafe extern "system" fn proc(h: windows_sys::Win32::Foundation::HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        MSG_SAVE => {
            if let Some(s) = SHARED.lock().ok().and_then(|s| s.clone()) {
                if !SAVING.swap(true, Ordering::SeqCst) {
                    std::thread::spawn(move || {
                        let r = save_now(&s, w as isize);
                        SAVING.store(false, Ordering::SeqCst);
                        match r {
                            Ok(p) => { shell_cmd(&format!("replay:saved:{}", p.display())); }
                            Err(e) => { log(&format!("replay save: {e}")); shell_cmd(&format!("replay:failed:{e}")); }
                        }
                    });
                }
            }
            0
        }
        MSG_STATE => STATE.load(Ordering::SeqCst) as isize,
        MSG_REC => { if let Some(s) = SHARED.lock().ok().and_then(|s| s.clone()) { s.toggle(w as isize); } 0 }
        MSG_REC_TIME => {
            let from = SHARED.lock().ok().and_then(|s| s.clone()).map(|s| { let f = s.rec.lock().unwrap().as_ref().map(|r| r.from); (s, f) });
            match from {
                Some((s, Some(f))) => 1 + f.map_or(0, |f| (s.clock.lock().unwrap().now() - f).max(0) / SEC) as isize,
                _ => (ACTIVE.load(Ordering::SeqCst) > 0) as isize,
            }
        }
        MSG_DONE => { if ACTIVE.load(Ordering::SeqCst) == 0 && !flag("Replay", false) { wm::PostMessageW(h, wm::WM_CLOSE, 0, 0); } 0 }
        // PBT_POWERSETTINGCHANGE: подписаны только на экран, 0 — погашен
        wm::WM_POWERBROADCAST if w == 0x8013 && l != 0 => {
            DARK.store((*(l as *const windows_sys::Win32::System::Power::POWERBROADCAST_SETTING)).Data[0] == 0, Ordering::SeqCst);
            1
        }
        // дописать файл, если он сохраняется прямо сейчас
        wm::WM_CLOSE | wm::WM_ENDSESSION if msg == wm::WM_CLOSE || w != 0 => {
            wm::DestroyWindow(h);
            if let Some(s) = SHARED.lock().ok().and_then(|s| s.clone()) { s.rec.lock().unwrap().take(); }
            let t = Instant::now();
            while (SAVING.load(Ordering::SeqCst) || ACTIVE.load(Ordering::SeqCst) > 0) && t.elapsed() < Duration::from_secs(20) { std::thread::sleep(Duration::from_millis(50)); }
            std::process::exit(0);
        }
        _ => wm::DefWindowProcW(h, msg, w, l),
    }
}

/// --rec окно: сразу начать запись экрана
pub fn run(args: &[String]) {
    let rec = args.iter().position(|a| a == "--rec").and_then(|i| args.get(i + 1)?.parse::<isize>().ok());
    let began = Instant::now();
    // пишет только один процесс; прежний перед уходом может дописывать файл
    unsafe {
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        let m = CreateMutexW(std::ptr::null(), 0, wide(r"Local\MimiOS.Replay").as_ptr());
        if !m.is_null() && WaitForSingleObject(m, 30_000) == windows_sys::Win32::Foundation::WAIT_TIMEOUT { return; }
    }
    // прежний процесс уходил слишком долго: этой записи человек уже не ждёт
    let rec = rec.filter(|_| began.elapsed() < Duration::from_secs(10));
    if !flag("Replay", false) && rec.is_none() { return; }
    // прежняя запись закрывается по просьбе оболочки
    let t = Instant::now();
    while !window().is_null() { if t.elapsed() > Duration::from_secs(4) { return; } std::thread::sleep(Duration::from_millis(50)); }
    let cfg = unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) { log(&format!("replay: {e}")); shell_cmd(&if rec.is_some() { format!("replay:rec-failed:{NO_CARD}") } else { "replay:broken:".into() }); return; }
        let class = wide(CLASS);
        let mut wc: wm::WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.lpszClassName = class.as_ptr();
        wm::RegisterClassW(&wc);
        let h = wm::CreateWindowExW(wm::WS_EX_TOOLWINDOW, class.as_ptr(), wide("").as_ptr(), wm::WS_POPUP, 0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        // настройки читаем, когда окно уже есть: всё, что поменяют позже, sync пришлёт через него
        if !flag("Replay", false) && rec.is_none() { return; }
        let cfg = cfg();
        wm::SetWindowTextW(h, wide(&cfg.sign()).as_ptr());
        windows_sys::Win32::System::Power::RegisterPowerSettingNotification(h, &crate::pet::DISPLAY, 0);
        cfg
    };
    let tmp = PathBuf::from(env("LOCALAPPDATA")).join("MimiOS").join("replay");
    let s = Arc::new(Shared::new(cfg, tmp));
    *SHARED.lock().unwrap() = Some(s.clone());
    if let Some(g) = rec { s.toggle(g); }
    for (mic, on) in [(false, s.cfg.sound), (true, s.cfg.mic)] { let s = s.clone(); if on { std::thread::spawn(move || listen(&s, mic)); } }
    std::thread::spawn(move || video(&s));
    unsafe {
        let mut m: wm::MSG = std::mem::zeroed();
        while wm::GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 { wm::DispatchMessageW(&m); }
    }
}

// ------------------------------------------------------------------ звук

fn listen(s: &Shared, mic: bool) {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    loop {
        // устройство сменили или вытащили — начинаем заново с новым основным
        let _ = unsafe { listen_device(s, mic) };
        std::thread::sleep(Duration::from_secs(1));
    }
}

unsafe fn default_id(en: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<(IMMDevice, String)> {
    let d = en.GetDefaultAudioEndpoint(flow, eConsole)?;
    let p = d.GetId()?;
    let id = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    Ok((d, id))
}

unsafe fn listen_device(s: &Shared, mic: bool) -> Result<()> {
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let flow = if mic { eCapture } else { eRender };
    let (dev, id) = default_id(&en, flow)?;
    let c: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    let f = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 4, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
    let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY | if mic { 0 } else { AUDCLNT_STREAMFLAGS_LOOPBACK };
    c.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, SEC / 2, 0, &f, None)?;
    let cap: IAudioCaptureClient = c.GetService()?;
    c.Start()?;
    let mut check = Instant::now();
    let mut got: Vec<[i16; 2]> = Vec::new();
    loop {
        // буфер на полсекунды: забирать его 20 раз в секунду хватает с запасом
        std::thread::sleep(Duration::from_millis(50));
        // запись на паузе — микрофон и звук закрыты
        if s.clock.lock().unwrap().since.is_none() {
            c.Stop()?;
            while s.clock.lock().unwrap().since.is_none() { std::thread::sleep(Duration::from_millis(250)); }
            c.Reset()?;
            c.Start()?;
        }
        // всё, что накопилось, складывается вместе: конец последнего куска — это «сейчас»
        got.clear();
        loop {
            let mut n = cap.GetNextPacketSize()?;
            if n == 0 { break; }
            let (mut p, mut fl) = (std::ptr::null_mut(), 0u32);
            cap.GetBuffer(&mut p, &mut n, &mut fl, None, None)?;
            if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 { got.resize(got.len() + n as usize, [0; 2]); }
            else if n > 0 { got.extend_from_slice(std::slice::from_raw_parts(p as *const [i16; 2], n as usize)); }
            cap.ReleaseBuffer(n)?;
        }
        let (t, on) = { let k = s.clock.lock().unwrap(); (k.now(), k.since.is_some()) };
        if on && !got.is_empty() { s.heard(mic, t, &got); }
        if check.elapsed() > Duration::from_secs(2) {
            check = Instant::now();
            if default_id(&en, flow)?.1 != id { let _ = c.Stop(); return Ok(()); }
        }
    }
}

// ------------------------------------------------------------------ картинка

const NO_CARD: &str = "Видеокарта не смогла начать запись. Проверь, стоит ли её драйвер.";

fn video(s: &Shared) {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let mut fails = 0;
    loop {
        let began = Instant::now();
        let r = unsafe { session(s) };
        s.clock.lock().unwrap().run(false);
        if began.elapsed() > Duration::from_secs(20) { fails = 0; }
        if let Err(e) = r {
            log(&format!("replay: {e}"));
            fails += 1;
            if let Some(r) = &*s.rec.lock().unwrap() {
                if fails >= if r.from.is_some() { 5 } else { 2 } { let _ = r.tx.send(Piece::Stop(if r.from.is_some() { "Экран перестал отдавать картинку." } else { NO_CARD })); }
            }
            // экран входа и запрос прав временно закрывают доступ к экрану, поэтому пробуем и дальше, но реже
            if fails == 5 && flag("Replay", false) { STATE.store(3, Ordering::SeqCst); shell_cmd("replay:broken:"); }
        }
        std::thread::sleep(Duration::from_millis(if fails < 5 { 700 } else { 10_000 }));
    }
}

/// на переднем плане игра: окно занимает весь экран, и это не рабочий стол и не развёрнутая программа
fn game_in_front() -> bool {
    unsafe {
        let h = wm::GetForegroundWindow();
        if h.is_null() || matches!(crate::shell::wins::class_name(h as isize).as_str(), "Progman" | "WorkerW") || crate::shell::dock::plain_max(h) { return false; }
        let mut r = std::mem::zeroed();
        wm::GetWindowRect(h, &mut r);
        let m = primary_monitor();
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

unsafe fn screen() -> Result<(IDXGIAdapter1, IDXGIOutput1)> {
    let want = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let f: IDXGIFactory1 = CreateDXGIFactory1()?;
    for i in 0.. {
        let a = f.EnumAdapters1(i)?;
        for j in 0.. {
            let Ok(o) = a.EnumOutputs(j) else { break };
            if o.GetDesc()?.Monitor == want { return Ok((a, o.cast()?)); }
        }
    }
    unreachable!()
}

unsafe fn texture(d: &ID3D11Device, w: u32, h: u32, f: DXGI_FORMAT, bind: i32, misc: i32) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: f, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: bind as u32, CPUAccessFlags: 0, MiscFlags: misc as u32 };
    let mut t = None;
    d.CreateTexture2D(&desc, None, Some(&mut t))?;
    Ok(t.unwrap())
}

pub(crate) fn pair(a: u32, b: u32) -> u64 { (a as u64) << 32 | b as u64 }

pub(crate) unsafe fn video_type(sub: &GUID, w: u32, h: u32, fps: u32) -> Result<IMFMediaType> {
    let t = MFCreateMediaType()?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    t.SetGUID(&MF_MT_SUBTYPE, sub)?;
    t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
    t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
    t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
    t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
    t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
    Ok(t)
}

/// сжатие на видеокарте, которая показывает этот экран
unsafe fn encoder(dev: &ID3D11Device, c: &Cfg, w: u32, h: u32) -> Result<(IMFTransform, IMFDXGIDeviceManager)> {
    let sub = if c.hevc { MFVideoFormat_HEVC } else { MFVideoFormat_H264 };
    let (mut tok, mut mgr) = (0u32, None);
    MFCreateDXGIDeviceManager(&mut tok, &mut mgr)?;
    let mgr = mgr.unwrap();
    mgr.ResetDevice(dev, tok)?;
    let (i, o) = (MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 }, MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: sub });
    let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
    MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, Some(&i), Some(&o), &mut list, &mut n)?;
    let acts: Vec<IMFActivate> = (0..n as usize).filter_map(|k| std::ptr::read(list.add(k))).collect();
    CoTaskMemFree(Some(list as _));
    let mut last = windows::core::Error::from(MF_E_TOPO_CODEC_NOT_FOUND);
    for a in acts {
        // кодировщик другой видеокарты откажется от нашего устройства — берём следующий
        let r = (|| -> Result<IMFTransform> {
            let t: IMFTransform = a.ActivateObject()?;
            t.GetAttributes()?.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            t.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)?;
            if let Ok(api) = t.cast::<ICodecAPI>() {
                let bits = c.mbps * 1_000_000;
                for (k, v) in [(CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32), (CODECAPI_AVEncCommonMeanBitRate, bits), (CODECAPI_AVEncCommonMaxBitRate, bits / 2 * 3), (CODECAPI_AVEncMPVGOPSize, c.fps), (CODECAPI_AVEncMPVDefaultBPictureCount, 0)] {
                    let _ = api.SetValue(&k, &VARIANT::from(v));
                }
            }
            let ot = video_type(&sub, w, h, c.fps)?;
            ot.SetUINT32(&MF_MT_AVG_BITRATE, c.mbps * 1_000_000)?;
            if !c.hevc { ot.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?; }
            t.SetOutputType(0, &ot, 0)?;
            t.SetInputType(0, &video_type(&MFVideoFormat_NV12, w, h, c.fps)?, 0)?;
            Ok(t)
        })();
        match r { Ok(t) => return Ok((t, mgr)), Err(e) => last = e }
    }
    Err(last)
}

/// перевод кадра экрана в размер и цвета видео
struct Scaler { vd: ID3D11VideoDevice, vc: ID3D11VideoContext, en: ID3D11VideoProcessorEnumerator, vp: ID3D11VideoProcessor }

impl Scaler {
    unsafe fn new(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, (sw, sh): (u32, u32), (w, h): (u32, u32), fps: u32) -> Result<Self> {
        let (vd, vc): (ID3D11VideoDevice, ID3D11VideoContext) = (dev.cast()?, ctx.cast()?);
        let r = DXGI_RATIONAL { Numerator: fps, Denominator: 1 };
        let en = vd.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC { InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, InputFrameRate: r, InputWidth: sw, InputHeight: sh, OutputFrameRate: r, OutputWidth: w, OutputHeight: h, Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY })?;
        let vp = vd.CreateVideoProcessor(&en, 0)?;
        // экран — полный диапазон RGB, видео — BT.709 с диапазоном 16–235
        vc.VideoProcessorSetStreamColorSpace(&vp, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
        vc.VideoProcessorSetOutputColorSpace(&vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 2 | 1 << 4 });
        vc.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
        vc.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        Ok(Scaler { vd, vc, en, vp })
    }
    unsafe fn input(&self, t: &ID3D11Texture2D) -> Result<ID3D11VideoProcessorInputView> {
        let d = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { FourCC: 0, ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 } } };
        let mut v = None;
        self.vd.CreateVideoProcessorInputView(t, &self.en, &d, Some(&mut v))?;
        Ok(v.unwrap())
    }
    unsafe fn output(&self, t: &ID3D11Texture2D) -> Result<ID3D11VideoProcessorOutputView> {
        let d = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } } };
        let mut v = None;
        self.vd.CreateVideoProcessorOutputView(t, &self.en, &d, Some(&mut v))?;
        Ok(v.unwrap())
    }
    unsafe fn run(&self, from: &ID3D11VideoProcessorInputView, to: &ID3D11VideoProcessorOutputView) -> Result<()> {
        let mut s = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), ..Default::default() };
        s.pInputSurface = std::mem::ManuallyDrop::new(Some(from.clone()));
        let r = self.vc.VideoProcessorBlt(&self.vp, to, 0, std::slice::from_ref(&s));
        std::mem::ManuallyDrop::drop(&mut s.pInputSurface);
        r
    }
}

/// поворачивает кадр так, как его видит человек
struct Turner { sc: Scaler, from: ID3D11VideoProcessorInputView, to: ID3D11VideoProcessorOutputView }

impl Turner {
    unsafe fn new(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, (a, aw, ah): (&ID3D11Texture2D, u32, u32), (b, bw, bh): (&ID3D11Texture2D, u32, u32), turn: DXGI_MODE_ROTATION, fps: u32) -> Result<Option<Self>> {
        let r = match turn {
            DXGI_MODE_ROTATION_ROTATE90 => D3D11_VIDEO_PROCESSOR_ROTATION_90,
            DXGI_MODE_ROTATION_ROTATE180 => D3D11_VIDEO_PROCESSOR_ROTATION_180,
            DXGI_MODE_ROTATION_ROTATE270 => D3D11_VIDEO_PROCESSOR_ROTATION_270,
            _ => return Ok(None),
        };
        let sc = Scaler::new(dev, ctx, (aw, ah), (bw, bh), fps)?;
        // цвета не меняются: полный диапазон RGB и на входе, и на выходе
        sc.vc.VideoProcessorSetOutputColorSpace(&sc.vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
        sc.vc.VideoProcessorSetStreamRotation(&sc.vp, 0, true, r);
        Ok(Some(Turner { from: sc.input(a)?, to: sc.output(b)?, sc }))
    }
    unsafe fn run(&self) -> Result<()> { self.sc.run(&self.from, &self.to) }
}

/// видна ли стрелка на записываемом экране и где
unsafe fn cursor(org: &WRECT) -> Option<(wm::HCURSOR, i32, i32)> {
    let mut ci: wm::CURSORINFO = std::mem::zeroed();
    ci.cbSize = std::mem::size_of::<wm::CURSORINFO>() as u32;
    if wm::GetCursorInfo(&mut ci) == 0 || ci.flags != wm::CURSOR_SHOWING || ci.hCursor.is_null() { return None; }
    let (x, y) = (ci.ptScreenPos.x, ci.ptScreenPos.y);
    if x < org.left || y < org.top || x >= org.right || y >= org.bottom { return None; }
    let mut ii: wm::ICONINFO = std::mem::zeroed();
    if wm::GetIconInfo(ci.hCursor, &mut ii) == 0 { return None; }
    for b in [ii.hbmMask, ii.hbmColor] { if !b.is_null() { windows_sys::Win32::Graphics::Gdi::DeleteObject(b as _); } }
    Some((ci.hCursor, x - org.left - ii.xHotspot as i32, y - org.top - ii.yHotspot as i32))
}

unsafe fn session(s: &Shared) -> Result<()> {
    let c = &s.cfg;
    let (adapter, out) = screen()?;
    let od = out.GetDesc()?;
    let (org, turn) = (od.DesktopCoordinates, od.Rotation);
    let (sw, sh) = ((org.right - org.left) as u32, (org.bottom - org.top) as u32);
    // повёрнутый экран приходит в исходном положении панели
    let (rw, rh) = if matches!(turn, DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270) { (sh, sw) } else { (sw, sh) };
    let (mut dev, mut ctx) = (None, None);
    D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
    let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
    let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
    // игра занимает видеокарту целиком: без приоритета кадры записи ждали бы её
    let _ = dev.cast::<IDXGIDevice>()?.SetGPUThreadPriority(7);
    let mut dup = Some(out.DuplicateOutput(&dev)?);

    let h = (if c.height == 0 { sh } else { c.height.min(sh) }) & !1;
    let w = (sw as u64 * h as u64 / sh as u64) as u32 & !1;
    let bgra = |w, h, misc| texture(&dev, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0, misc);
    let (desk, comp) = (bgra(rw, rh, 0)?, bgra(sw, sh, D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0)?);
    let rot = Turner::new(&dev, &ctx, (&desk, rw, rh), (&comp, sw, sh), turn, c.fps)?;
    let sc = Scaler::new(&dev, &ctx, (sw, sh), (w, h), c.fps)?;
    let (desk_in, comp_in) = (if rot.is_none() { Some(sc.input(&desk)?) } else { None }, sc.input(&comp)?);
    let mut pool = Vec::new();
    for _ in 0..16 { let t = texture(&dev, w, h, DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET.0, 0)?; let v = sc.output(&t)?; pool.push((t, v)); }

    let mut enc = Coder::new(&dev, c, w, h)?;
    // кадры прежнего размера с новыми в один файл не сложить
    s.store.lock().unwrap().segs.clear();
    *s.kind.lock().unwrap() = None;

    let step = SEC / c.fps as i64;
    let (mut slot, mut next, mut last_t) = (0usize, 0i64, i64::MIN);
    let (mut have, mut checked) = (false, Instant::now() - Duration::from_secs(5));
    let mut on = false;
    loop {
        // игра то открывается, то сворачивается: проверяем дважды в секунду
        if checked.elapsed() > Duration::from_millis(500) {
            checked = Instant::now();
            let lit = !DARK.load(Ordering::SeqCst);
            let back = lit && flag("Replay", false) && (!c.games || game_in_front());
            on = back || lit && s.rec.lock().unwrap().is_some();
            let mut ck = s.clock.lock().unwrap();
            let was = ck.since.is_some();
            ck.run(on);
            if on && !was { next = ck.now(); }
            if s.tap.lock().unwrap().run(back, ck.now()) { s.key.store(true, Ordering::SeqCst); }
            STATE.store(if back { 1 } else { 2 }, Ordering::SeqCst);
        }
        enc.pump(s)?;
        if !on { std::thread::sleep(Duration::from_millis(100)); continue; }
        let now = s.clock.lock().unwrap().now();
        if now < next {
            // видеокарта ждёт кадр — будить её незачем; занята прошлым — спрашивать чаще, иначе следующий пропустим
            let most = if enc.needs > 0 { (step / 20) as u64 } else { 4000 };
            std::thread::sleep(Duration::from_micros((((next - now) / 10) as u64).clamp(200, most.max(4000))));
            continue;
        }
        // сильно отстали (компьютер спал) — не догоняем
        if now - next > SEC / 2 { next = now; }
        let t = next;
        next += step;

        // свежая картинка, если экран изменился
        if dup.is_none() { dup = out.DuplicateOutput(&dev).ok(); }
        if let Some(d) = &dup {
            let (mut fi, mut res) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            match d.AcquireNextFrame(if have { 0 } else { 100 }, &mut fi, &mut res) {
                Ok(()) => {
                    let r = (|| -> Result<bool> {
                        let tex: ID3D11Texture2D = res.as_ref().unwrap().cast()?;
                        let mut td = D3D11_TEXTURE2D_DESC::default();
                        tex.GetDesc(&mut td);
                        if td.Width != rw || td.Height != rh { return Ok(false); }
                        if fi.LastPresentTime != 0 || !have { ctx.CopyResource(&desk, &tex); have = true; }
                        Ok(true)
                    })();
                    let _ = d.ReleaseFrame();
                    // экран сменил размер: начать с новым
                    if !r? { return Ok(()); }
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    dup = None;
                    let (_, o) = screen()?;
                    let d = o.GetDesc()?;
                    let r = d.DesktopCoordinates;
                    if d.Rotation != turn || (r.right - r.left) as u32 != sw || (r.bottom - r.top) as u32 != sh { return Ok(()); }
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        // видеокарта не успевает — кадр пропускаем, время идёт дальше
        if !have || enc.needs <= 0 || t <= last_t { continue; }
        let (tex, view) = &pool[slot];
        slot = (slot + 1) % pool.len();
        if let Some(t) = &rot { t.run()?; }
        match (cursor(&org), &desk_in) {
            (Some((cur, x, y)), _) => {
                if rot.is_none() { ctx.CopyResource(&comp, &desk); }
                let surf: IDXGISurface1 = comp.cast()?;
                if let Ok(dc) = surf.GetDC(false) {
                    wm::DrawIconEx(dc.0 as _, x, y, cur, 0, 0, 0, std::ptr::null_mut(), wm::DI_NORMAL);
                    let _ = surf.ReleaseDC(None);
                }
                sc.run(&comp_in, view)?;
            }
            (None, Some(d)) => sc.run(d, view)?,
            (None, None) => sc.run(&comp_in, view)?,
        }
        enc.feed(s, tex, t, step)?;
        last_t = t;
    }
}

/// кодировщик за работой: кадры на входе, сжатое достаётся откатам и записи. needs — сколько кадров он готов взять
struct Coder { enc: IMFTransform, ev: IMFMediaEventGenerator, needs: i32, kind: Option<Kind>, _mgr: IMFDXGIDeviceManager }

impl Coder {
    unsafe fn new(dev: &ID3D11Device, c: &Cfg, w: u32, h: u32) -> Result<Self> {
        let (enc, _mgr) = encoder(dev, c, w, h)?;
        enc.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        enc.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        Ok(Coder { ev: enc.cast()?, enc, needs: 0, kind: None, _mgr })
    }

    /// разобрать всё, что готово у видеокарты
    unsafe fn pump(&mut self, s: &Shared) -> Result<()> {
        loop {
            let e = match self.ev.GetEvent(MF_EVENT_FLAG_NO_WAIT) { Ok(e) => e, Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()), Err(e) => return Err(e) };
            let ty = MF_EVENT_TYPE(e.GetType()? as i32);
            if ty == METransformNeedInput { self.needs += 1; }
            else if ty == METransformHaveOutput { self.take(s)?; }
            else if ty == MEError { e.GetStatus()?.ok()?; }
        }
    }

    unsafe fn feed(&mut self, s: &Shared, tex: &ID3D11Texture2D, t: i64, step: i64) -> Result<()> {
        if s.key.swap(false, Ordering::SeqCst) { if let Ok(api) = self.enc.cast::<ICodecAPI>() { let _ = api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32)); } }
        let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, BOOL(0))?;
        let len = buf.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
        buf.SetCurrentLength(len)?;
        let sm = MFCreateSample()?;
        sm.AddBuffer(&buf)?;
        sm.SetSampleTime(t)?;
        sm.SetSampleDuration(step)?;
        self.enc.ProcessInput(0, &sm, 0)?;
        self.needs -= 1;
        Ok(())
    }

    /// забрать у видеокарты сжатый кадр
    unsafe fn take(&mut self, s: &Shared) -> Result<()> {
        let enc = &self.enc;
        let mut o = [MFT_OUTPUT_DATA_BUFFER::default()];
        let mut st = 0u32;
        let r = enc.ProcessOutput(0, &mut o, &mut st);
        let sm = std::mem::ManuallyDrop::take(&mut o[0].pSample);
        drop(std::mem::ManuallyDrop::take(&mut o[0].pEvents));
        if let Err(e) = r {
            if e.code() == MF_E_TRANSFORM_STREAM_CHANGE { return enc.SetOutputType(0, &enc.GetOutputAvailableType(0, 0)?, 0); }
            return Err(e);
        }
        let Some(sm) = sm else { return Ok(()) };
        let kind = match &self.kind {
            Some(k) => k.clone(),
            None => { let k = Kind(enc.GetOutputCurrentType(0)?); self.kind = Some(k.clone()); *s.kind.lock().unwrap() = Some(k.clone()); k }
        };
        let b = sm.ConvertToContiguousBuffer()?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
        b.Lock(&mut p, None, Some(&mut n))?;
        let key = sm.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
        let r = s.packet(std::slice::from_raw_parts(p, n as usize), sm.GetSampleTime()?, key, &kind);
        b.Unlock()?;
        r.map_err(windows::core::Error::from)
    }
}

// ------------------------------------------------------------------ сохранение

/// имя папки и файла из названия программы
fn clean(name: &str) -> String {
    let s: String = name.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).collect();
    let s = s.trim().trim_end_matches('.').to_string();
    if s.is_empty() { "Рабочий стол".into() } else { s.chars().take(60).collect() }
}

fn game_name(h: isize) -> String {
    let mut pid = 0u32;
    unsafe { wm::GetWindowThreadProcessId(h as _, &mut pid); }
    let exe = crate::sys::procs::exe_path(pid).unwrap_or_default();
    let stem = Path::new(&exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if stem.eq_ignore_ascii_case("explorer") || stem.eq_ignore_ascii_case("mimi") { return clean(""); }
    clean(&stem)
}

/// место для нового видео: папка игры, в имени — дата и время
fn new_file(dir: &Path, game: &str) -> Option<PathBuf> {
    let dir = dir.join(game);
    std::fs::create_dir_all(&dir).ok()?;
    let t = local_time();
    Some(crate::files::fs::free_name(&dir, &format!("{game} {}-{:02}-{:02} {:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond), ".mp4"))
}

fn save_now(s: &Shared, game: isize) -> std::result::Result<PathBuf, String> {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let pk = s.store.lock().unwrap().tail();
    let kind = s.kind.lock().unwrap().clone();
    let (Some(kind), true) = (kind, pk.len() > 1) else { return Err("Пока нечего сохранять: запись только началась.".into()) };
    let path = new_file(&s.cfg.dir, &game_name(game)).ok_or_else(|| format!("Не получилось открыть папку {}", s.cfg.dir.display()))?;
    unsafe { write(s, &pk, &kind.0, &path) }.map_err(|e| { let _ = std::fs::remove_file(&path); log(&format!("replay write: {e}")); "Не получилось записать файл. Проверь, есть ли место на диске.".to_string() })?;
    Ok(path)
}

pub(crate) unsafe fn sample(data: &[u8], t: i64, d: i64) -> Result<IMFSample> {
    let b = MFCreateMemoryBuffer(data.len() as u32)?;
    let mut p = std::ptr::null_mut();
    b.Lock(&mut p, None, None)?;
    std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
    b.Unlock()?;
    b.SetCurrentLength(data.len() as u32)?;
    let s = MFCreateSample()?;
    s.AddBuffer(&b)?;
    s.SetSampleTime(t)?;
    s.SetSampleDuration(d)?;
    Ok(s)
}

/// Готовый mp4: видео уже сжато и ложится как есть, звук сжимается по дороге
struct Mp4 { sw: IMFSinkWriter, file: IMFByteStream, vs: u32, au: Option<u32>, t0: i64, pos: i64 }

impl Mp4 {
    /// t0 — время первого кадра; parts — файл из самостоятельных кусков: при сбое пропадёт только последний
    unsafe fn new(path: &Path, kind: &IMFMediaType, sound: bool, t0: i64, parts: bool) -> Result<Self> {
        let mut at = None;
        MFCreateAttributes(&mut at, 2)?;
        let at = at.unwrap();
        at.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        at.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, if parts { &MFTranscodeContainerType_FMPEG4 } else { &MFTranscodeContainerType_MPEG4 })?;
        let file = MFCreateFile(MF_ACCESSMODE_READWRITE, MF_OPENMODE_DELETE_IF_EXIST, MF_FILEFLAGS_NONE, PCWSTR(wide(&path.to_string_lossy()).as_ptr()))?;
        let sw = MFCreateSinkWriterFromURL(None, &file, &at)?;
        let vs = sw.AddStream(kind)?;
        sw.SetInputMediaType(vs, kind, None)?;
        let au = if sound { let i = audio_type(&MFAudioFormat_PCM, RATE, 2, RATE * 4)?; Some(add_sound(&sw, &i, 24000)?) } else { None };
        sw.BeginWriting()?;
        Ok(Mp4 { sw, file, vs, au, t0, pos: 0 })
    }

    /// звук до момента `to`, кусками по 0,1 с
    unsafe fn sound(&mut self, r: &Rings, to: i64) -> Result<()> {
        let Some(au) = self.au else { return Ok(()) };
        let chunk = RATE as i64 / 10;
        while self.pos * SEC / RATE as i64 <= to - self.t0 {
            let b = r.mix(self.t0 * RATE as i64 / SEC + self.pos, chunk as usize);
            self.sw.WriteSample(au, &sample(&b, self.pos * SEC / RATE as i64, SEC / 10)?)?;
            self.pos += chunk;
        }
        Ok(())
    }

    unsafe fn frame(&self, data: &[u8], t: i64, d: i64, key: bool) -> Result<()> {
        let sm = sample(data, t - self.t0, d)?;
        if key { sm.SetUINT32(&MFSampleExtension_CleanPoint, 1)?; }
        self.sw.WriteSample(self.vs, &sm)
    }
}

pub(crate) unsafe fn audio_type(sub: &GUID, rate: u32, ch: u32, bytes: u32) -> Result<IMFMediaType> {
    let t = MFCreateMediaType()?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
    t.SetGUID(&MF_MT_SUBTYPE, sub)?;
    t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
    t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, ch)?;
    t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
    t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes)?;
    if *sub == MFAudioFormat_PCM { t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, ch * 2)?; }
    Ok(t)
}

/// дорожка AAC для несжатого звука input; bytes — байт в секунду
pub(crate) unsafe fn add_sound(sw: &IMFSinkWriter, input: &IMFMediaType, bytes: u32) -> Result<u32> {
    let i = sw.AddStream(&audio_type(&MFAudioFormat_AAC, input.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?, input.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?, bytes)?)?;
    sw.SetInputMediaType(i, input, None)?;
    Ok(i)
}

unsafe fn write(s: &Shared, pk: &[(Arc<Mutex<Seg>>, Pkt)], kind: &IMFMediaType, path: &Path) -> Result<()> {
    let mut m = Mp4::new(path, kind, s.snd.any(), pk[0].1.t, false)?;
    let mut buf = Vec::new();
    for (i, (seg, p)) in pk.iter().enumerate() {
        // звук вперемежку с видео
        m.sound(&s.snd, p.t)?;
        buf.resize(p.len as usize, 0);
        { let g = seg.lock().unwrap(); let mut n = 0; while n < buf.len() { let k = g.file.seek_read(&mut buf[n..], p.off + n as u64).map_err(windows::core::Error::from)?; if k == 0 { return Err(MF_E_INVALID_STREAM_DATA.into()); } n += k; } }
        m.frame(&buf, p.t, pk.get(i + 1).map_or(SEC / s.cfg.fps as i64, |n| n.1.t - p.t), p.key)?;
    }
    m.sw.Finalize()
}

// ------------------------------------------------------------------ запись экрана по кнопке

fn free(dir: &Path) -> u64 {
    let mut n = 0u64;
    if unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide(&dir.to_string_lossy()).as_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 { return u64::MAX; }
    n
}

/// Писать кадры в файл, пока их присылают. Возвращает последний файл и причину, если запись остановилась сама
fn film(c: &Cfg, snd: &Rings, rx: &Receiver<Piece>, game: &str, begun: impl Fn()) -> (Option<PathBuf>, Option<&'static str>) {
    const DISK: &str = "На диске почти не осталось места.";
    const FAIL: &str = "Не получилось записать файл. Проверь, есть ли место на диске.";
    let step = SEC / c.fps as i64;
    let born = Instant::now();
    let mut looked = born;
    let mut out: Option<(Mp4, Kind)> = None;
    // длительность кадра известна, только когда пришёл следующий
    let mut held: Option<Frame> = None;
    let mut last = None;
    let end = |m: Mp4, held: &mut Option<Frame>| -> Result<()> { unsafe {
        if let Some(h) = held.take() { m.frame(&h.data, h.t, step, h.key)?; let mut m = m; m.sound(snd, h.t)?; return m.sw.Finalize(); }
        m.sw.Finalize()
    } };
    let mut go = || -> std::result::Result<(), &'static str> {
        loop {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(Piece::Stop(why)) => return Err(why),
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => if last.is_none() && born.elapsed() > Duration::from_secs(15) { return Err("Экран не отдаёт картинку. Попробуй ещё раз."); },
                Ok(Piece::Frame(f)) => {
                    // экран сменил размер: кадры разного размера в один файл не сложить
                    if out.as_ref().is_none_or(|o| o.1 .0 != f.kind.0) {
                        if let Some((m, _)) = out.take() { let _ = end(m, &mut held); }
                        if !f.key { continue; }
                        let p = new_file(&c.dir, game).ok_or("Не получилось открыть папку для видео.")?;
                        if free(&c.dir) < LEAST { return Err(DISK); }
                        let m = unsafe { Mp4::new(&p, &f.kind.0, snd.any(), f.t, true) }.map_err(|e| { let _ = std::fs::remove_file(&p); log(&format!("rec: {e}")); FAIL })?;
                        out = Some((m, f.kind.clone()));
                        if last.replace(p).is_none() { begun(); }
                    }
                    let (Some((m, _)), Some(h)) = (out.as_mut(), held.replace(f)) else { continue };
                    let next = held.as_ref().map_or(step, |f| f.t - h.t);
                    // звук приходит чуть позже картинки: пишем его с отставанием
                    unsafe { m.sound(snd, h.t - SEC / 2).and_then(|_| m.frame(&h.data, h.t, next, h.key)) }.map_err(|e| { log(&format!("rec: {e}")); FAIL })?;
                }
            }
            if looked.elapsed() > Duration::from_secs(3) {
                looked = Instant::now();
                // выключение питания не должно унести больше последних секунд
                if let Some((m, _)) = &out { let _ = unsafe { m.file.Flush() }; }
                if free(&c.dir) < LEAST { return Err(DISK); }
            }
        }
    };
    let why = go().err();
    if let Some((m, _)) = out.take() { if let Err(e) = end(m, &mut held) { log(&format!("rec end: {e}")); } }
    (last, why)
}

/// Питание пропало посреди записи: кадры целы, но длительность вписывается в начало файла только при остановке.
/// Без неё нет ни перемотки, ни обрезки; считаем её по кускам файла и вписываем сами
pub fn mend(p: &Path) -> Option<()> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(p).ok()?;
    let size = f.metadata().ok()?.len();
    let word = |b: &[u8], i: usize| Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let find = |b: &[u8], w: &[u8; 4]| b.windows(4).position(|x| x == w);
    let (mut at, mut whole, mut spot) = (0u64, 0u64, None);
    let mut head = [0u8; 8];
    while at + 8 <= size {
        f.seek_read(&mut head, at).ok()?;
        let n = word(&head, 0)? as u64;
        // последний кусок не дописан
        if n < 8 || at + n > size { break; }
        if matches!(&head[4..], b"moov" | b"moof") {
            let mut b = vec![0u8; n.min(4 << 20) as usize];
            f.seek_read(&mut b, at).ok()?;
            if &head[4..] == b"moov" {
                let m = find(&b, b"mvhd")?;
                // 64-битная длительность, пока пустая: иначе файл целый или не наш
                if b.get(m + 4)? != &1 || b.get(m + 28..m + 36)? != [0; 8] { return None; }
                spot = Some(at + m as u64 + 28);
            } else if word(&b, find(&b, b"tfhd")? + 8)? == 1 {
                let t = find(&b, b"trun")?;
                let (fl, count) = (word(&b, t + 4)?, word(&b, t + 8)?);
                if fl & 0x100 == 0 { return None; }
                let first = t + 12 + 4 * ((fl & 1) + (fl >> 2 & 1)) as usize;
                let step = 4 * (fl & 0xF00).count_ones() as usize;
                for i in 0..count as usize { whole += word(&b, first + i * step)? as u64; }
            }
        }
        at += n;
    }
    // время в шапке и у кадров видео писатель считает одинаково
    if whole > 0 { f.seek_write(&whole.to_be_bytes(), spot?).ok()?; }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_last_seconds() {
        let dir = std::env::temp_dir().join(format!("mimi_replay_test_{}", std::process::id()));
        let mut s = Store::new(dir.clone(), 10);
        // 40 секунд по 10 кадров, опорный раз в секунду
        for i in 0..400i64 { s.push(&[i as u8; 100], i * SEC / 10, i % 10 == 0).unwrap(); }
        let t = s.tail();
        assert!(t[0].1.key);
        let len = t.last().unwrap().1.t - t[0].1.t;
        assert!((10 * SEC..11 * SEC).contains(&len), "{len}");
        // старое удалено с диска, а нужное читается верно
        assert!(s.segs.len() <= 4);
        let (seg, p) = &t[5];
        let mut b = [0u8; 100];
        seg.lock().unwrap().file.seek_read(&mut b, p.off).unwrap();
        assert_eq!(b[0] as i64, (p.t * 10 / SEC) as u8 as i64);
        drop(t);
        drop(s);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn sound_stays_in_time() {
        let dir = std::env::temp_dir().join(format!("mimi_replay_sound_{}", std::process::id()));
        let mut p = Pcm::new(&dir, "t", 5);
        let get = |p: &mut Pcm, i: i64| { let mut v = [[9; 2]]; p.read(i, &mut v); v[0] };
        p.push(480, &[[1; 2]; 480]);
        // секунда тишины, потом снова звук
        p.push(48960, &[[2; 2]; 480]);
        assert_eq!([0, 20000, 48479, 48480, 48959, 90000].map(|i| get(&mut p, i)), [[1; 2], [0; 2], [0; 2], [2; 2], [2; 2], [0; 2]]);
        // помнит не больше положенного, и прочитанное из файла — то же самое: каналы разные, одинаковые и тишина
        let v = |i: i64| match i / 96_000 % 3 { 0 => [(i % 30_000) as i16, -(i % 777) as i16], 1 => [(i % 30_000) as i16; 2], _ => [0; 2] };
        for i in 0..2000 { let s = 48960 + i * 480; p.push(s + 480, &(s..s + 480).map(v).collect::<Vec<_>>()); }
        let end = 48960 + 2000 * 480;
        assert!(p.parts.len() <= p.keep && !p.parts.iter().any(|x| matches!(x, Part::Mem(_))));
        assert!(p.parts.iter().any(|x| matches!(x, Part::Mono)) && p.parts.iter().any(|x| matches!(x, Part::Stereo)) && p.parts.iter().any(|x| matches!(x, Part::Silent)));
        let mut out = vec![[0; 2]; 5 * PART];
        p.read(end - 5 * PART as i64, &mut out);
        assert!(out.iter().enumerate().all(|(k, o)| *o == v(end - 5 * PART as i64 + k as i64)));
        assert_eq!((get(&mut p, 100), get(&mut p, end)), ([0; 2], [0; 2]));
        // час паузы: старого уже нет, новое на месте
        p.push(end + 3600 * 48000, &[[5, 6]; 480]);
        assert_eq!((get(&mut p, end - 1), get(&mut p, end + 3600 * 48000 - 480), get(&mut p, end + 3600 * 48000 - 481)), ([0; 2], [5, 6], [0; 2]));
        // диск не дался — звук остаётся в памяти
        p.file = None;
        for i in 0..200 { p.push(end + 3600 * 48000 + (i + 1) * 480, &[[7, 8]; 480]); }
        assert_eq!(get(&mut p, end + 3600 * 48000 + 60_000), [7, 8]);
        drop(p);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir(&dir);
    }

    /// прежнюю версию узнаём и отличаем от смены настроек
    #[test]
    fn knows_the_old_build() {
        let c = Cfg { secs: 60, height: 0, fps: 60, mbps: 30, hevc: false, dir: "C:/x".into(), sound: true, mic: false, games: false };
        assert_eq!(fit(&c.sign(), &c), Fit::Same);
        assert_eq!(fit(&format!("{c:?}"), &c), Fit::OldBuild);
        assert_eq!(fit(&format!("{c:?} 1.6.0 1"), &c), Fit::OldBuild);
        assert_eq!(fit(&Cfg { secs: 30, ..c.clone() }.sign(), &c), Fit::Other);
        assert_eq!(fit("", &c), Fit::Other);
    }

    /// время откатов стоит, пока идёт одна запись экрана
    #[test]
    fn replays_skip_what_is_not_theirs() {
        let mut p = Tap::default();
        assert_eq!(p.map(0), None);
        // первые две секунды шла только запись
        assert!(p.run(true, 2 * SEC) && !p.run(true, 3 * SEC));
        assert_eq!((p.map(SEC), p.map(2 * SEC), p.map(5 * SEC)), (None, Some(0), Some(3 * SEC)));
        p.key = true;
        p.run(false, 5 * SEC);
        assert_eq!(p.map(6 * SEC), None);
        assert!(p.run(true, 9 * SEC));
        assert_eq!(p.map(9 * SEC), Some(3 * SEC));
        // экран погас, время стояло у всех: перерыва нет, и опорный кадр ждать незачем
        p.key = true;
        p.run(false, 10 * SEC);
        assert!(!p.run(true, 10 * SEC) && p.map(11 * SEC) == Some(5 * SEC));
    }

    /// запись остановилась, не дождавшись кадров: файла нет, а причина есть
    #[test]
    fn nothing_to_record() {
        let c = Cfg { secs: 5, height: 0, fps: 60, mbps: 10, hevc: false, dir: std::env::temp_dir().join("mimi_rec_none"), sound: true, mic: false, games: false };
        let snd = Rings::new(&c, |_| Pcm::short(3));
        let (tx, rx) = channel();
        tx.send(Piece::Stop(NO_CARD)).unwrap();
        assert_eq!(film(&c, &snd, &rx, "x", || panic!()), (None, Some(NO_CARD)));
        drop(tx);
        assert_eq!(film(&c, &snd, &rx, "x", || panic!()), (None, None));
        assert!(!c.dir.exists());
    }

    /// Нужна видеокарта с кодировщиком. Кадры нарисованы здесь же, экран не снимается: один кодировщик, а откаты и запись — каждый своё.
    /// MIMI_OUT=папка cargo test --release one_encoder_two_files -- --ignored --nocapture
    #[test]
    #[ignore]
    fn one_encoder_two_files() {
        let dir = PathBuf::from(std::env::var("MIMI_OUT").expect("MIMI_OUT")).join("rec");
        let _ = std::fs::remove_dir_all(&dir);
        let c = Cfg { secs: 60, height: 0, fps: 60, mbps: 20, hevc: false, dir: dir.clone(), sound: true, mic: true, games: true };
        let s = Arc::new(Shared::new(c, dir.join("tmp")));
        let step = SEC / 60;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(None, windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).unwrap();
            let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
            let _ = dev.cast::<ID3D11Multithread>().unwrap().SetMultithreadProtected(true);
            // кадры from..to секунд размером w×h: белая полоса едет слева направо, звук — пила
            let shoot = |enc: &mut Coder, w: u32, h: u32, from: i64, to: i64, still: bool| {
                let a = texture(&dev, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0, 0).unwrap();
                let sc = Scaler::new(&dev, &ctx, (w, h), (w, h), 60).unwrap();
                let ain = sc.input(&a).unwrap();
                let pool: Vec<_> = (0..16).map(|_| { let t = texture(&dev, w, h, DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET.0, 0).unwrap(); let v = sc.output(&t).unwrap(); (t, v) }).collect();
                for n in from * 60..to * 60 {
                    let x = if still { 0 } else { (n * 8) as u32 % w };
                    let px: Vec<u32> = (0..w * h).map(|i| if (i % w).abs_diff(x) < 40 { 0xFFFF_FFFF } else { 0xFF20_4060 }).collect();
                    ctx.UpdateSubresource(&a, 0, None, px.as_ptr() as _, w * 4, 0);
                    let (t, v) = &pool[n as usize % 16];
                    sc.run(&ain, v).unwrap();
                    let wait = Instant::now();
                    while enc.needs <= 0 { enc.pump(&s).unwrap(); assert!(wait.elapsed() < Duration::from_secs(5)); std::thread::sleep(Duration::from_micros(300)); }
                    enc.feed(&s, t, n * step, step).unwrap();
                    for mic in [false, true] { s.heard(mic, (n + 1) * step, &(0..800).map(|k| [(k * 10) as i16; 2]).collect::<Vec<_>>()); }
                }
                let wait = Instant::now();
                while wait.elapsed() < Duration::from_millis(200) { enc.pump(&s).unwrap(); std::thread::sleep(Duration::from_millis(5)); }
            };
            let begin = || {
                let (tx, rx) = channel();
                let snd = Arc::new(Rings::new(&s.cfg, |_| Pcm::short(3)));
                *s.rec.lock().unwrap() = Some(Rec { tx, snd: snd.clone(), from: None });
                s.key.store(true, Ordering::SeqCst);
                let s = s.clone();
                std::thread::spawn(move || { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); film(&s.cfg, &snd, &rx, "Проба", || ()) })
            };
            let mut enc = Coder::new(&dev, &s.cfg, 1280, 720).unwrap();
            s.tap.lock().unwrap().run(true, 0);
            shoot(&mut enc, 1280, 720, 0, 2, false);
            // запись началась посреди откатов
            let one = begin();
            shoot(&mut enc, 1280, 720, 2, 4, false);
            // игру свернули: откатам ничего не достаётся, запись идёт дальше
            s.tap.lock().unwrap().run(false, 4 * SEC);
            shoot(&mut enc, 1280, 720, 4, 7, true);
            if s.tap.lock().unwrap().run(true, 7 * SEC) { s.key.store(true, Ordering::SeqCst); }
            std::thread::sleep(Duration::from_millis(3200));
            shoot(&mut enc, 1280, 720, 7, 10, false);
            std::thread::sleep(Duration::from_millis(500));
            // сбой посреди записи: то, что уже на диске, открывается
            let live = std::fs::read_dir(dir.join("Проба")).unwrap().flatten().next().unwrap().path();
            let torn = dir.join("torn.mp4");
            std::fs::copy(&live, &torn).unwrap();
            assert!(crate::clipcut::info(&torn).is_none() && mend(&torn).is_some());
            println!("оборванный: {} байт, {:?}", std::fs::metadata(&torn).unwrap().len(), crate::clipcut::info(&torn));
            s.rec.lock().unwrap().take();
            let (file, why) = one.join().unwrap();
            let file = file.unwrap();
            println!("запись: {} байт, {:?}", std::fs::metadata(&file).unwrap().len(), crate::clipcut::info(&file));
            shoot(&mut enc, 1280, 720, 10, 11, false);
            let (pk, kind) = (s.store.lock().unwrap().tail(), s.kind.lock().unwrap().clone().unwrap());
            let back = dir.join("back.mp4");
            write(&s, &pk, &kind.0, &back).unwrap();
            println!("откат: {:?}", crate::clipcut::info(&back));
            // экран сменил размер посреди записи: два файла
            std::thread::sleep(Duration::from_millis(1100));
            let two = begin();
            shoot(&mut enc, 1280, 720, 11, 12, false);
            drop(enc);
            let mut enc = Coder::new(&dev, &s.cfg, 960, 540).unwrap();
            shoot(&mut enc, 960, 540, 12, 13, false);
            s.rec.lock().unwrap().take();
            let (last, _) = two.join().unwrap();
            let len = |p: &Path| crate::clipcut::info(p).unwrap().dur;
            assert!(why.is_none());
            assert!((len(&file) - 8.0).abs() < 0.3 && (len(&back) - 8.0).abs() < 0.3, "{} {}", len(&file), len(&back));
            assert!(len(&torn) > 3.0 && mend(&torn).is_none() && mend(&back).is_none(), "{}", len(&torn));
            assert_eq!(std::fs::read_dir(dir.join("Проба")).unwrap().count(), 3);
            assert_eq!(crate::clipcut::info(&last.unwrap()).map(|i| (i.w, i.h)), Some((960, 540)));
        }
        drop(s);
        if std::env::var("MIMI_KEEP").is_err() { let _ = std::fs::remove_dir_all(&dir); }
    }

    #[test]
    fn names() {
        assert_eq!(clean("Game: The <Best>?"), "Game The Best");
        assert_eq!(clean("..."), "Рабочий стол");
    }

    /// нужна видеокарта: угол, который у панели слева сверху, у повёрнутого экрана оказывается там, где его видит человек
    #[test]
    #[ignore]
    fn turns_the_picture() {
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(None, windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).unwrap();
            let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
            let bind = D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0;
            let (w, h) = (256u32, 128u32);
            let px: Vec<u32> = (0..w * h).map(|i| if i % w < 64 && i / w < 64 { 0xFFFF_0000 } else { 0xFF00_00FF }).collect();
            for (turn, bw, bh, x, y) in [(DXGI_MODE_ROTATION_ROTATE90, h, w, h - 20, 20), (DXGI_MODE_ROTATION_ROTATE180, w, h, w - 20, h - 20), (DXGI_MODE_ROTATION_ROTATE270, h, w, 20, w - 20)] {
                let a = texture(&dev, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, bind, 0).unwrap();
                ctx.UpdateSubresource(&a, 0, None, px.as_ptr() as _, w * 4, 0);
                let b = texture(&dev, bw, bh, DXGI_FORMAT_B8G8R8A8_UNORM, bind, D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0).unwrap();
                Turner::new(&dev, &ctx, (&a, w, h), (&b, bw, bh), turn, 60).unwrap().unwrap().run().unwrap();
                let mut d = D3D11_TEXTURE2D_DESC::default();
                b.GetDesc(&mut d);
                (d.Usage, d.BindFlags, d.CPUAccessFlags, d.MiscFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0);
                let mut c = None;
                dev.CreateTexture2D(&d, None, Some(&mut c)).unwrap();
                let c = c.unwrap();
                ctx.CopyResource(&c, &b);
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                ctx.Map(&c, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
                let at = |x: u32, y: u32| { let p = *((m.pData as *const u8).add((y * m.RowPitch + x * 4) as usize) as *const u32); (p >> 16 & 255, p & 255) };
                let red = |p: (u32, u32)| p.0 > 200 && p.1 < 60;
                assert!(red(at(x, y)), "{turn:?}: {:?}", at(x, y));
                assert_eq!([(20, 20), (bw - 20, 20), (20, bh - 20), (bw - 20, bh - 20)].iter().filter(|p| red(at(p.0, p.1))).count(), 1);
                ctx.Unmap(&c, 0);
            }
        }
    }
}
