//! Обрезка видео, `Mimi.exe --clip файл.mp4`: просмотр, две границы, точная копия куска и сжатие под предел Discord.
//! Работает с обычными правами: сюда попадают и чужие файлы из Mimi Files.
//! Начало режется точно, поэтому видео пересжимается (видеокартой, а без неё — программой). Источник не меняется.

use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::icons::{raw_to_img, Raw};
use crate::replay::{add_sound, audio_type, sample, video_type};
use crate::util::*;
use crate::video::{self, Player};
use crate::widgets::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::{Interface, Result, GUID, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{E_ABORT, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;

const SEC: f64 = 10_000_000.0;
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

// ------------------------------------------------------------------ чтение

/// bps — бит видео в секунду
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info { pub dur: f64, pub w: u32, pub h: u32, pub fps: f64, pub bps: f64, pub hevc: bool }

/// подготовить поток к работе с видео
fn ready() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    ONCE.call_once(|| if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) } { log(&format!("clip: {e}")); });
}

unsafe fn attributes(n: u32) -> Result<IMFAttributes> { let mut a = None; MFCreateAttributes(&mut a, n)?; a.ok_or_else(|| E_ABORT.into()) }

unsafe fn reader(p: &Path, gpu: Option<&IMFDXGIDeviceManager>) -> Result<IMFSourceReader> {
    let a = attributes(3)?;
    // чтение само переводит кадр в нужный размер и цвета
    a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
    if let Some(g) = gpu { a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, g)?; a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?; }
    MFCreateSourceReaderFromURL(PCWSTR(wide(&p.to_string_lossy()).as_ptr()), &a)
}

/// длительность, размер и поток видео. Читает файл: звать не из потока окна
pub fn info(p: &Path) -> Option<Info> {
    ready();
    unsafe {
        let r = reader(p, None).ok()?;
        let dur = u64::try_from(&r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok()?).ok()? as f64 / SEC;
        let t = r.GetNativeMediaType(VIDEO, 0).ok()?;
        let (size, rate) = (t.GetUINT64(&MF_MT_FRAME_SIZE).ok()?, t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(30 << 32 | 1));
        let whole = std::fs::metadata(p).ok()?.len() as f64 * 8.0 / dur.max(0.1);
        Some(Info {
            dur, w: (size >> 32) as u32, h: size as u32, fps: (rate >> 32) as f64 / (rate as u32).max(1) as f64,
            bps: t.GetUINT32(&MF_MT_AVG_BITRATE).ok().filter(|b| *b > 0).map_or(whole, |b| b as f64),
            hevc: t.GetGUID(&MF_MT_SUBTYPE).is_ok_and(|g| g == MFVideoFormat_HEVC),
        })
    }
}

unsafe fn go_to(r: &IMFSourceReader, t: i64) -> Result<()> { r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(t)) }

/// следующий кусок дорожки; None — дорожка кончилась
unsafe fn next(r: &IMFSourceReader, stream: u32) -> Result<Option<(IMFSample, i64)>> {
    loop {
        let (mut fl, mut t, mut s) = (0u32, 0i64, None);
        r.ReadSample(stream, 0, None, Some(&mut fl), Some(&mut t), Some(&mut s))?;
        if let Some(s) = s { return Ok(Some((s, t))); }
        if fl & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 { return Ok(None); }
    }
}

/// n кадров для полосы, высотой h точек; each возвращает false, когда дальше не нужно
pub fn strip(p: &Path, i: &Info, n: usize, h: u32, mut each: impl FnMut(usize, Raw) -> bool) {
    ready();
    let w = (i.w as u64 * h as u64 / i.h.max(1) as u64).max(2) as u32;
    let r = (|| -> Result<()> { unsafe {
        let r = reader(p, gpu().as_ref())?;
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        r.SetStreamSelection(VIDEO, true)?;
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, crate::replay::pair(w, h))?;
        r.SetCurrentMediaType(VIDEO, None, &t)?;
        for k in 0..n {
            go_to(&r, (i.dur * SEC * (k as f64 + 0.5) / n as f64) as i64)?;
            // первым приходит ближайший опорный кадр: для полосы его хватает
            let Some((s, _)) = next(&r, VIDEO)? else { break };
            let b = s.ConvertToContiguousBuffer()?;
            let (mut d, mut len) = (std::ptr::null_mut(), 0u32);
            b.Lock(&mut d, None, Some(&mut len))?;
            let ok = len as usize >= (w * h * 4) as usize;
            let rgba = if ok { std::slice::from_raw_parts(d, (w * h * 4) as usize).chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], 255]).collect() } else { Vec::new() };
            b.Unlock()?;
            if ok && !each(k, Raw { w, h, rgba }) { break; }
        }
        Ok(())
    } })();
    if let Err(e) = r { log(&format!("clip strip: {e}")); }
}

// ------------------------------------------------------------------ обрезка и сжатие

/// video — бит в секунду, audio — байт в секунду
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan { w: u32, h: u32, fps: u32, video: u32, audio: u32 }

/// Каким сделать видео длиной dur секунд. limit — предел в байтах; None — копия в исходном качестве.
/// Ответ None — в предел не поместится ничего, на что можно смотреть
fn plan(i: &Info, dur: f64, limit: Option<f64>) -> Option<Plan> {
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    let fps = (i.fps.round() as u32).clamp(1, 240);
    // пересжатие чуть портит картинку: запас битрейта это скрывает
    let full = (i.bps * if i.hevc { 1.8 } else { 1.25 }).clamp(2e6, 120e6);
    let Some(limit) = limit else { return Some(Plan { w: even(i.w as f64), h: even(i.h as f64), fps, video: full as u32, audio: 24000 }) };
    // 14 кбит/с и 2 % уходят на разметку файла
    let total = limit * 8.0 * 0.98 / dur.max(0.1) - 14e3;
    let audio = if total > 1.5e6 { 20000 } else if total > 600e3 { 16000 } else { 12000 };
    let video = (total - audio as f64 * 8.0).min(full);
    if video < 120e3 { return None; }
    // чётче кадр поменьше, чем большой из одних квадратов; ниже 720p сначала жертвуем плавностью
    let ladder = [(4320, 60), (2160, 60), (1440, 60), (1080, 60), (720, 60), (720, 30), (540, 30), (480, 30), (360, 30), (240, 30)];
    let fit = |(h, f): (u32, u32)| { let h = h.min(i.h); (even(i.w as f64 * h as f64 / i.h.max(1) as f64), even(h as f64), f.min(fps)) };
    let (w, h, fps) = ladder.into_iter().map(fit).find(|(w, h, f)| video >= (w * h) as f64 * *f as f64 * 0.04).unwrap_or(fit((240, 30)));
    Some(Plan { w, h, fps, video: video as u32, audio })
}

/// самая долгая длительность, которая ещё помещается в предел
fn longest(i: &Info, limit: f64) -> f64 { let mut d = 5.0; while d < 36000.0 && plan(i, d + 5.0, Some(limit)).is_some() { d += 5.0; } d }

/// ход работы: тысячные доли и просьба остановиться
#[derive(Default)]
pub struct Work { pub done: AtomicU32, pub stop: AtomicBool }

unsafe fn gpu() -> Option<IMFDXGIDeviceManager> {
    let mut d = None;
    D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, None).ok()?;
    let d: ID3D11Device = d?;
    let _ = d.cast::<ID3D11Multithread>().ok()?.SetMultithreadProtected(true);
    let (mut tok, mut m) = (0u32, None);
    MFCreateDXGIDeviceManager(&mut tok, &mut m).ok()?;
    let m = m?;
    m.ResetDevice(&d, tok).ok()?;
    Some(m)
}

/// Вырезать кусок from…to (секунды) в новый файл. limit — предел в байтах. Чужих файлов не трогает: если имя dst
/// за это время заняли, берёт следующее. Ответ — где видео лежит. Недописанное за собой убирает
pub fn cut(src: &Path, dst: &Path, i: &Info, from: f64, to: f64, limit: Option<f64>, work: &Work) -> std::result::Result<PathBuf, String> {
    use crate::files::fs::{claim, new_file};
    ready();
    let bad = |e: std::io::Error| { log(&format!("clip save: {e}")); "Не получилось сохранить файл.".to_string() };
    let (dir, text) = (dst.parent().unwrap_or(Path::new(".")), |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned());
    let part = claim(dir, &text(dst.file_name()), ".part", new_file).map_err(bad)?;
    let r = squeeze(src, &part, i, from, to, limit, work).and_then(|_| claim(dir, &text(dst.file_stem()), ".mp4", |p| move_new(&part, p)).map_err(bad));
    if r.is_err() { let _ = std::fs::remove_file(&part); }
    r
}

/// std::fs::rename молча заменил бы готовый файл
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let (a, b) = (wide(&from.to_string_lossy()), wide(&to.to_string_lossy()));
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

fn squeeze(src: &Path, part: &Path, i: &Info, from: f64, to: f64, limit: Option<f64>, work: &Work) -> std::result::Result<(), String> {
    let dur = to - from;
    let mut aim = limit;
    let mut last = String::new();
    for _ in 0..5 {
        let Some(p) = plan(i, dur, aim) else {
            let most = longest(i, limit.unwrap_or(0.0)) as u32;
            return Err(format!("Для такого размера это слишком длинно. Оставь не больше {}:{:02}.", most / 60, most % 60));
        };
        // видеокарта занята, не умеет такой размер или её нет — сжимает программа
        let r = unsafe { gpu() }.map_or(Err(E_ABORT.into()), |g| unsafe { encode(src, part, i, from, to, &p, Some(&g), work) })
            .or_else(|e| if work.stop.load(Ordering::Relaxed) { Err(e) } else { log(&format!("clip gpu: {e}")); unsafe { encode(src, part, i, from, to, &p, None, work) } });
        let size = std::fs::metadata(part).map_or(0, |m| m.len()) as f64;
        match r {
            Ok(()) if limit.is_none_or(|l| size <= l) => return Ok(()),
            // кодировщик вышел за расчёт: ещё раз, поправив цель на промах
            Ok(()) => { aim = aim.map(|a| a * (limit.unwrap_or(size) / size) * 0.97); last = "Не получилось уложиться в размер. Попробуй кусок короче.".into(); }
            Err(e) => {
                if work.stop.load(Ordering::Relaxed) { return Err(String::new()); }
                log(&format!("clip: {e}"));
                return Err("Не получилось обработать видео. Проверь, есть ли место на диске.".into());
            }
        }
    }
    Err(last)
}

#[allow(clippy::too_many_arguments)]
unsafe fn encode(src: &Path, dst: &Path, i: &Info, from: f64, to: f64, p: &Plan, gpu: Option<&IMFDXGIDeviceManager>, work: &Work) -> Result<()> {
    let (from, to) = ((from * SEC) as i64, (to * SEC) as i64);
    let r = reader(src, gpu)?;
    let nv12 = video_type(&MFVideoFormat_NV12, p.w, p.h, p.fps)?;
    r.SetCurrentMediaType(VIDEO, None, &nv12)?;
    let sound = r.GetNativeMediaType(AUDIO, 0).is_ok();
    if sound && r.SetCurrentMediaType(AUDIO, None, &audio_type(&MFAudioFormat_PCM, 48000, 2, 192_000)?).is_err() {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        r.SetCurrentMediaType(AUDIO, None, &t)?;
    }

    let a = attributes(3)?;
    a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
    if let Some(g) = gpu { a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, g)?; a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?; }
    let sw = MFCreateSinkWriterFromURL(PCWSTR(wide(&dst.to_string_lossy()).as_ptr()), None, &a)?;
    let o = video_type(&MFVideoFormat_H264, p.w, p.h, p.fps)?;
    o.SetUINT32(&MF_MT_AVG_BITRATE, p.video)?;
    o.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
    let vs = sw.AddStream(&o)?;
    let e = attributes(4)?;
    for (k, v) in [(CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32), (CODECAPI_AVEncCommonMeanBitRate, p.video), (CODECAPI_AVEncCommonMaxBitRate, p.video / 2 * 3), (CODECAPI_AVEncMPVGOPSize, p.fps * 2)] { e.SetUINT32(&k, v)?; }
    sw.SetInputMediaType(vs, &r.GetCurrentMediaType(VIDEO)?, &e)?;
    let (mut au, mut rate, mut block) = (0, 48000i64, 4usize);
    if sound {
        let t = r.GetCurrentMediaType(AUDIO)?;
        (rate, block) = (t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?.max(1) as i64, t.GetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT)?.max(1) as usize);
        au = add_sound(&sw, &t, p.audio)?;
    }
    sw.BeginWriting()?;
    if from > 0 { go_to(&r, from)?; }

    let step = SEC as i64 / p.fps as i64;
    let thin = (p.fps as f64) < i.fps - 1.0;
    let (mut vt, mut at, mut due) = (Some(0i64), sound.then_some(0i64), 0i64);
    // читаем ту дорожку, которая отстала: иначе одна ждала бы другую
    while vt.is_some() || at.is_some() {
        if work.stop.load(Ordering::Relaxed) { return Err(E_ABORT.into()); }
        if at.is_none() || vt.is_some_and(|v| v <= at.unwrap_or(0)) {
            let Some((s, t)) = next(&r, VIDEO)?.filter(|s| s.1 < to) else { vt = None; sw.NotifyEndOfSegment(vs)?; continue };
            let t = t - from;
            vt = Some(t.max(0));
            // от опорного кадра до начала куска — только расшифровать
            if t < -step / 2 { continue; }
            if thin { if t < due - step / 2 { continue; } due = (due + step).max(t); s.SetSampleDuration(step)?; }
            s.SetSampleTime(t.max(0))?;
            sw.WriteSample(vs, &s)?;
            work.done.store((t.max(0) as f64 * 1000.0 / (to - from).max(1) as f64) as u32, Ordering::Relaxed);
        } else {
            let Some((s, t)) = next(&r, AUDIO)?.filter(|s| s.1 < to) else { at = None; sw.NotifyEndOfSegment(au)?; continue };
            let b = s.ConvertToContiguousBuffer()?;
            let (mut d, mut len) = (std::ptr::null_mut(), 0u32);
            b.Lock(&mut d, None, Some(&mut len))?;
            let all = std::slice::from_raw_parts(d, len as usize);
            let at_byte = |t: i64| ((t.max(0) * rate / SEC as i64) as usize * block).min(all.len());
            let (x, y) = (at_byte(from - t), at_byte(to - t));
            let w = if y > x { sample(&all[x..y], (t - from).max(0), ((y - x) / block) as i64 * SEC as i64 / rate).and_then(|s| sw.WriteSample(au, &s)) } else { Ok(()) };
            let end = t - from + (all.len() / block) as i64 * SEC as i64 / rate;
            b.Unlock()?;
            w?;
            at = Some(end.max(at.unwrap_or(0) + 1));
        }
    }
    sw.Finalize()
}

// ------------------------------------------------------------------ просмотр: общий для игровой панели и окна обрезки

pub const BLACK: Rgba = Rgba::rgb(20, 13, 11);

/// «0:07», «12:40», «1:02:03»
pub fn clock(t: f64) -> String {
    let s = t.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Проигрыватель с управлением. Перемоток ждёт по одной: ползунок просит их чаще, чем видеокарта успевает.
/// still и at — для картинок в тестах и пока кадра нет
pub struct Reel { rx: Option<Receiver<Opened>>, start: bool, p: Option<Player>, still: Option<Img>, at: f64, len: f64, vol: f32, bad: bool, want: Option<f64>, busy: Option<Instant>, wait: Option<Instant>, px: (u32, u32) }

struct Opened(Option<Player>);
// проигрыватель Windows и устройство с защитой от одновременных вызовов не привязаны к потоку
unsafe impl Send for Opened {}

impl Reel {
    /// msg — сообщения проигрывателя, их надо отдавать в said. Открывает в фоне: видеокарта просыпается до секунды
    pub fn open(path: &Path, hwnd: HWND, msg: u32) -> Self {
        let (tx, rx) = channel();
        let (path, h) = (path.to_string_lossy().to_string(), hwnd as isize);
        std::thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            // просмотр уже закрыли — проигрыватель уничтожится здесь же
            if tx.send(Opened(Player::open(&path, h as HWND, msg))).is_ok() { unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as HWND, msg, 0, 0); } }
        });
        Reel { rx: Some(rx), start: false, p: None, still: None, at: 0.0, len: 0.0, vol: VOLUME.with(|v| v.get()), bad: false, want: None, busy: None, wait: None, px: (0, 0) }
    }

    pub fn said(&mut self, wp: usize) {
        if let Some(Ok(o)) = self.rx.as_ref().map(|r| r.try_recv()) {
            self.rx = None;
            self.bad = o.0.is_none();
            self.wait = Some(Instant::now());
            if let Some(p) = &o.0 { p.volume(self.vol); if self.start { p.play(); } }
            self.p = o.0;
        }
        if let Some(p) = &self.p { self.len = p.duration(); }
        match wp {
            video::READY => self.wait = Some(Instant::now()),
            video::FAILED => self.bad = true,
            video::SEEKED => { self.busy = None; self.wait = Some(Instant::now()); }
            _ => {}
        }
    }

    pub fn play(&mut self) { self.start = true; if let Some(p) = &self.p { p.play(); } }
    pub fn pause(&mut self) { self.start = false; if let Some(p) = &self.p { p.pause(); } }
    pub fn playing(&self) -> bool { !self.bad && self.p.as_ref().is_some_and(|p| p.playing()) }
    pub fn toggle(&mut self) { if self.playing() { self.pause() } else { self.play() } }
    pub fn time(&self) -> f64 { self.want.unwrap_or_else(|| if self.busy.is_some() { self.at } else { self.p.as_ref().map_or(self.at, |p| p.time()) }) }
    pub fn seek(&mut self, t: f64) { self.want = Some(t.clamp(0.0, (self.len - 0.05).max(0.0))); self.push(); }

    fn push(&mut self) {
        if self.busy.is_some_and(|b| b.elapsed().as_millis() < 800) { return; }
        let (Some(t), Some(p)) = (self.want.take(), &self.p) else { return };
        p.seek(t);
        self.at = t;
        (self.busy, self.wait) = (Some(Instant::now()), Some(Instant::now()));
    }

    /// есть ли чего ждать; на паузе — нет, и окно не тратит ничего
    pub fn moving(&self) -> bool { !self.bad && (self.playing() || self.want.is_some() || self.wait.is_some_and(|w| w.elapsed().as_secs() < 3)) }

    /// на каждый кадр монитора; true — пора перерисовать
    pub fn tick(&mut self) -> bool {
        self.push();
        let px = self.px;
        let new = self.p.as_mut().is_some_and(|p| p.frame(px.0, px.1));
        if new && self.busy.is_none() { self.wait = None; }
        new
    }

    /// видео, вписанное в прямоугольник; щелчок — пауза
    pub fn draw(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        // края по целым точкам экрана, иначе по кромке кадра видна тонкая линия
        let s = ui.c.s;
        let [x, y, w, h] = [x, y, w, h].map(|v| (v * s).round() / s);
        ui.c.rrect(x, y, w, h, 16.0, BLACK);
        let white = Rgba::rgb(255, 250, 245);
        if self.bad { ui.c.text_center(F::Bold, 15.0, x + w / 2.0, y + h / 2.0, white, "Не получилось открыть это видео"); return; }
        if let Some((vw, vh)) = self.p.as_ref().and_then(|p| p.size()) {
            let (vw, vh) = video::fit(vw as f32, vh as f32, w, h);
            self.px = ((vw * s).round().max(2.0) as u32, (vh * s).round().max(2.0) as u32);
        }
        if let Some(i) = self.p.as_ref().and_then(|p| p.img()).or(self.still.as_ref()) {
            let (iw, ih) = video::fit(i.w() as f32, i.h() as f32, w, h);
            // по целым точкам экрана: кадр готового размера ложится без пересчёта
            let (ix, iy) = (((x + (w - iw) / 2.0) * s).round() / s, ((y + (h - ih) / 2.0) * s).round() / s);
            ui.c.image(i, ix, iy, iw, ih, 1.0);
            let bg = ui.p.bg;
            ui.c.corners(x, y, w, h, 16.0, Rgba(bg.0, bg.1, bg.2, 255));
        }
        if self.rx.is_none() && !self.playing() && self.busy.is_none() {
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            ui.c.circle(cx, cy, 30.0, BLACK.a(170));
            icon(ui.c, Ic::Play, cx - 14.0, cy - 15.0, 30.0, white);
        }
        if ui.hover(x, y, w, h) { ui.cursor(Cursor::Hand); }
        if ui.clicked(x, y, w, h) { self.toggle(); }
    }

    /// строка высотой 36: пауза, время, полоса, громкость
    pub fn controls(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        if icon_button(ui, x, y, 36.0, if self.playing() { Ic::Pause } else { Ic::Play }, p.ink) { self.toggle(); }
        let t = self.time();
        let long = format!("{} / {}", clock(t), clock(self.len));
        let tw = ui.c.text_width(F::Bold, 13.0, &format!("{0} / {0}", clock(self.len.max(t)))) + 8.0;
        ui.c.text(F::Bold, 13.0, x + 44.0, y + 23.0, p.ink, &long);
        let (sx, sw) = (x + 56.0 + tw, w - 56.0 - tw - 170.0);
        let mut v = (t / self.len.max(0.1)).clamp(0.0, 1.0) as f32;
        if slider(ui, id("reel"), sx, y + 6.0, sw, &mut v) { self.seek(v as f64 * self.len); }
        self.sound(ui, x + w - 150.0, y);
    }

    /// громкость: 150 в ширину; запоминается, пока живёт процесс
    pub fn sound(&mut self, ui: &mut Ui, x: f32, y: f32) {
        let p = ui.p;
        let was = self.vol;
        if icon_button(ui, x, y, 36.0, if self.vol < 0.01 { Ic::Mute } else { Ic::Speaker(if self.vol < 0.34 { 0 } else if self.vol < 0.67 { 1 } else { 2 }) }, p.ink) { self.vol = if self.vol < 0.01 { 0.7 } else { 0.0 }; }
        slider(ui, id("reel_vol"), x + 46.0, y + 6.0, 90.0, &mut self.vol);
        if self.vol != was { VOLUME.with(|v| v.set(self.vol)); if let Some(p) = &self.p { p.volume(self.vol); } }
    }

    #[cfg(test)]
    pub fn still(img: Img, at: f64, len: f64) -> Self { Reel { rx: None, start: false, p: None, still: Some(img), at, len, vol: 0.7, bad: false, want: None, busy: None, wait: None, px: (0, 0) } }
}

thread_local! { static VOLUME: std::cell::Cell<f32> = const { std::cell::Cell::new(0.7) }; }

// ------------------------------------------------------------------ окно обрезки

const MSG_REEL: u32 = host::WM_APP_USER + 1;
const FRAMES: usize = 14;
const STRIP: f32 = 56.0;
const LIMITS: [Option<f64>; 3] = [None, Some(10e6), Some(50e6)];

/// что готовит фоновый поток: сведения о файле и кадры полосы
#[derive(Default)]
struct Found { info: Option<Option<Info>>, pics: Vec<(usize, Raw)> }

struct Job { work: Arc<Work>, thread: Option<JoinHandle<std::result::Result<PathBuf, String>>>, copy: bool }

enum Step { Pick, Busy(Job), Done(PathBuf, bool), Failed(String) }

/// from, to — границы в секундах; grab — какую держат: 0 — начало, 1 — конец, 2 — ходит по полосе
struct Cutter { path: PathBuf, reel: Option<Reel>, found: Arc<Mutex<Found>>, info: Option<Info>, bad: bool, pics: Vec<Option<Img>>, from: f64, to: f64, grab: Option<u8>, size: usize, step: Step }

pub fn run(args: &[String]) {
    host::init_process();
    let Some(path) = args.first().map(PathBuf::from).filter(|p| p.is_file()) else { notify("Видео не нашлось", "Возможно, его переместили или удалили.", "", None); return };
    let found = Arc::new(Mutex::new(Found::default()));
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let view = Cutter { path: path.clone(), reel: None, found: found.clone(), info: None, bad: false, pics: Vec::new(), from: 0.0, to: 0.0, grab: None, size: 0, step: Step::Pick };
    let h = host::create(Spec::app("MimiClip", &format!("{name} — обрезка"), 940.0, 740.0), Box::new(view));
    let at = h as isize;
    host::with_view(h, |v| { let c = unsafe { &mut *(v as *mut dyn View as *mut Cutter) }; c.reel = Some(Reel::open(&path, h, MSG_REEL)); });
    std::thread::spawn(move || {
        let mut i = info(&path);
        // прерванную запись чиним только в своей папке: чужих файлов окно не меняет
        if i.is_none() && path.starts_with(crate::replay::cfg().dir) && crate::replay::mend(&path).is_some() { i = info(&path); }
        found.lock().unwrap().info = Some(i);
        host::redraw(at as HWND);
        if let Some(i) = i { strip(&path, &i, FRAMES, 112, |k, r| { found.lock().unwrap().pics.push((k, r)); host::redraw(at as HWND); true }); }
    });
    host::render(h);
    host::run();
}

/// имя рядом с исходным: «cs2 … (обрезка).mp4»
fn out_name(src: &Path, size: usize) -> PathBuf {
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    crate::files::fs::free_name(src.parent().unwrap_or(Path::new(".")), &format!("{stem} ({})", ["обрезка", "Discord 10 МБ", "Discord 50 МБ"][size.min(2)]), ".mp4")
}

impl Cutter {
    fn whole(&self) -> bool { self.info.is_some_and(|i| self.from <= 0.0 && self.to >= i.dur) }

    fn start(&mut self, copy: bool, hwnd: HWND) {
        let Some(i) = self.info else { return };
        if let Some(r) = &mut self.reel { r.pause(); }
        // целое видео как есть и так готово
        if self.size == 0 && self.whole() { if copy && clipboard_set_files(&[self.path.clone()], false) { self.step = Step::Done(self.path.clone(), true); } return; }
        let (work, dst) = (Arc::new(Work::default()), out_name(&self.path, self.size));
        let (w, src, from, to, limit) = (work.clone(), self.path.clone(), self.from, self.to, LIMITS[self.size.min(2)]);
        let thread = Some(std::thread::spawn(move || cut(&src, &dst, &i, from, to, limit, &w)));
        self.step = Step::Busy(Job { work, thread, copy });
        host::set_timer(hwnd, 2, 100);
    }

    /// полоса с кадрами и двумя ручками
    fn line(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        let p = ui.p;
        let Some(dur) = self.info.map(|i| i.dur.max(0.1)) else { return };
        let free = !matches!(self.step, Step::Busy(_));
        let at = |t: f64| x + (t / dur) as f32 * w;
        ui.c.push_clip(x, y, w, STRIP);
        ui.c.rect(x, y, w, STRIP, BLACK);
        let fw = w / FRAMES as f32;
        for (k, m) in self.pics.iter().enumerate() {
            let Some(m) = m else { continue };
            let z = (fw / m.w() as f32).max(STRIP / m.h() as f32);
            let (iw, ih) = (m.w() as f32 * z, m.h() as f32 * z);
            ui.c.push_clip(x + k as f32 * fw, y, fw + 0.5, STRIP);
            ui.c.image(m, x + (k as f32 + 0.5) * fw - iw / 2.0, y + (STRIP - ih) / 2.0, iw, ih, 1.0);
            ui.c.pop_clip();
        }
        let (a, b) = (at(self.from), at(self.to));
        // отрезанное приглушено
        for (x0, x1) in [(x, a), (b, x + w)] { if x1 > x0 { ui.c.rect(x0, y, x1 - x0, STRIP, p.bg.a(190)); } }
        ui.c.pop_clip();
        ui.c.corners(x, y, w, STRIP, 14.0, p.bg);
        ui.c.rrect_stroke(a.min(b - 4.0), y - 1.5, (b - a).max(4.0), STRIP + 3.0, 14.0, 3.0, p.accent);
        for (hx, dir) in [(a, 1.0), (b, -1.0)] {
            // ручки стоят внутри куска, чтобы у краёв окна за них было удобно взяться
            let gx = hx + dir * 7.0;
            ui.c.rrect(gx - 7.0, y - 1.5, 14.0, STRIP + 3.0, 7.0, p.accent);
            ui.c.rrect(gx - 1.0, y + STRIP / 2.0 - 8.0, 2.0, 16.0, 1.0, p.on_accent);
        }
        if let Some(r) = &self.reel {
            let px = at(r.time().min(dur));
            ui.c.rrect(px - 2.5, y - 6.0, 5.0, STRIP + 12.0, 2.5, p.bg);
            ui.c.rrect(px - 1.5, y - 6.0, 3.0, STRIP + 12.0, 1.5, p.ink);
        }
        let near = |m: f32, h: f32| (m - h).abs() < 14.0;
        let hot = ui.hover(x - 14.0, y - 8.0, w + 28.0, STRIP + 16.0);
        if hot && free { ui.cursor(if near(ui.inp.mx, a + 7.0) || near(ui.inp.mx, b - 7.0) { Cursor::SizeWE } else { Cursor::Hand }); }
        ui.nodrag(x - 14.0, y - 8.0, w + 28.0, STRIP + 16.0);
        if free && ui.pressed_in(x - 14.0, y - 8.0, w + 28.0, STRIP + 16.0) {
            let m = ui.inp.mx;
            // кусок короткий, и ручки рядом: берём ту, что ближе
            let (da, db) = ((m - a - 7.0).abs(), (m - b + 7.0).abs());
            self.grab = Some(if da.min(db) > 14.0 { 2 } else if da <= db { 0 } else { 1 });
            if self.grab != Some(2) { if let Some(r) = &mut self.reel { r.pause(); } }
        }
        if let Some(g) = self.grab {
            let t = ((ui.inp.mx - x) / w).clamp(0.0, 1.0) as f64 * dur;
            self.set(g, t);
            if !ui.inp.down { self.grab = None; }
        }
    }

    /// подвинуть границу (0, 1) или место просмотра (2)
    fn set(&mut self, g: u8, t: f64) {
        let Some(i) = self.info else { return };
        let least = i.dur.min(0.5);
        let t = match g { 0 => { self.from = t.clamp(0.0, (self.to - least).max(0.0)); self.from } 1 => { self.to = t.clamp((self.from + least).min(i.dur), i.dur); self.to } _ => t };
        if g < 2 && !matches!(self.step, Step::Busy(_)) { self.step = Step::Pick; }
        if let Some(r) = &mut self.reel { if (r.time() - t).abs() > 0.01 { r.seek(t); } }
    }

    /// играть только выбранный кусок
    fn play(&mut self) {
        let Some(r) = &mut self.reel else { return };
        if !r.playing() && (r.time() < self.from - 0.05 || r.time() > self.to - 0.15) { r.seek(self.from); }
        r.toggle();
    }
}

fn secs(t: f64) -> String { if t < 60.0 { format!("{t:.1} с").replace('.', ",") } else { clock(t) } }

impl View for Cutter {
    fn min_size(&self) -> (f32, f32) { (760.0, 560.0) }
    fn paced(&self) -> bool { self.reel.as_ref().is_some_and(|r| r.moving()) }
    fn rest(&self) -> Duration { Duration::from_millis(12) }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool {
        if id == 1 {
            let Some(r) = &mut self.reel else { return false };
            if r.playing() && r.time() >= self.to && self.to > 0.0 { r.pause(); let t = self.to; r.seek(t); return true; }
            return r.tick();
        }
        if let Step::Busy(j) = &mut self.step {
            if j.thread.as_ref().is_some_and(|t| t.is_finished()) {
                host::kill_timer(hwnd, 2);
                let r = j.thread.take().map_or(Err(String::new()), |t| t.join().unwrap_or_else(|_| Err(String::new())));
                self.step = match r {
                    Ok(to) => { let copied = j.copy && clipboard_set_files(&[to.clone()], false); Step::Done(to, copied) }
                    Err(e) if e.is_empty() => Step::Pick,
                    Err(e) => Step::Failed(e),
                };
            }
        }
        true
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg != MSG_REEL { return None; }
        if let Some(r) = &mut self.reel { r.said(wp); }
        host::redraw(hwnd);
        Some(0)
    }

    /// недописанный файл за собой убирает поток: дождаться его
    fn destroyed(&mut self) {
        if let Step::Busy(j) = &mut self.step { j.work.stop.store(true, Ordering::Relaxed); if let Some(t) = j.thread.take() { let _ = t.join(); } }
    }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        {
            let mut f = self.found.lock().unwrap();
            if let Some(i) = f.info.take() { self.info = i; self.bad = i.is_none(); self.to = i.map_or(0.0, |i| i.dur); self.pics = (0..FRAMES).map(|_| None).collect(); }
            for (k, r) in f.pics.drain(..) { if let Some(s) = self.pics.get_mut(k) { *s = raw_to_img(r); } }
        }
        ui.c.rect(0.0, 0.0, ui.w, ui.h, p.bg);
        let name = self.path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        ui.c.text_fit(F::Extra, 16.0, 24.0, 30.0, ui.w - 190.0, p.ink, &name);
        let (x, w) = (24.0, ui.w - 48.0);
        let bottom = ui.h - 76.0;
        let sy = bottom - 20.0 - STRIP;
        let cy = sy - 58.0;
        let (vy, vh) = (52.0, cy - 62.0);
        match &mut self.reel {
            Some(r) if !self.bad => r.draw(ui, x, vy, w, vh),
            _ => { ui.c.rrect(x, vy, w, vh, 16.0, BLACK); ui.c.text_center(F::Bold, 15.0, ui.w / 2.0, vy + vh / 2.0, Rgba::rgb(255, 250, 245), "Не получилось открыть это видео"); }
        }
        if let Some(i) = self.info {
            let on = self.reel.as_ref().is_some_and(|r| r.playing());
            if icon_button(ui, x - 6.0, cy, 36.0, if on { Ic::Pause } else { Ic::Play }, p.ink) { self.play(); }
            let t = self.reel.as_ref().map_or(0.0, |r| r.time());
            let e = ui.c.text(F::Bold, 13.5, x + 38.0, cy + 23.0, p.ink, &clock(t)).max(x + 74.0);
            let free = !matches!(self.step, Step::Busy(_));
            let mut bx = x + 92.0_f32.max(e - x + 14.0);
            for (g, label) in [(0, "Начать отсюда"), (1, "Закончить здесь")] {
                let bw = ui.c.text_width(F::Bold, 13.5, label) + 26.0;
                if button(ui, bx, cy + 1.0, bw, 34.0, label, Btn::Soft) && free { self.set(g, t); }
                bx += bw + 8.0;
            }
            if let Some(r) = &mut self.reel { r.sound(ui, x + w - 142.0, cy); }
            let len = self.to - self.from;
            ui.c.text_right(F::Semi, 13.5, x + w - 156.0, cy + 23.0, p.muted, &if self.whole() { format!("Всё видео, {}", secs(len)) } else { format!("Останется {}", secs(len)) });
            self.line(ui, x, sy, w);
            self.actions(ui, &i, x, bottom, w);
        }
        if let Some(r) = &mut self.reel {
            for (k, d) in [(VK_LEFT, -1.0), (VK_RIGHT, 1.0)] {
                if ui.key_mod(k, false, true) { r.seek(r.time() + d / 10.0); }
                if ui.key(k) { r.seek(r.time() + d); }
            }
        }
        if ui.key(VK_SPACE) { self.play(); }
        chrome(ui, 0.0);
    }
}

impl Cutter {
    /// нижняя строка: размер и кнопки, ход работы или итог
    fn actions(&mut self, ui: &mut Ui, i: &Info, x: f32, y: f32, w: f32) {
        let p = ui.p;
        let ty = y + 24.0;
        let hwnd = ui.hwnd;
        match &self.step {
            Step::Busy(j) => {
                let k = j.work.done.load(Ordering::Relaxed).min(1000) as f32 / 1000.0;
                ui.c.text(F::Bold, 14.0, x, ty, p.ink, &format!("Готовлю видео, {:.0}%", k * 100.0));
                progress(ui.c, x + 190.0, y + 14.0, w - 190.0 - 124.0, 10.0, k, p.chip, p.accent);
                if button(ui, x + w - 108.0, y, 108.0, 40.0, "Отменить", Btn::Soft) { j.work.stop.store(true, Ordering::Relaxed); }
            }
            Step::Done(f, copied) => {
                let (f, copied) = (f.clone(), *copied);
                let size = std::fs::metadata(&f).map_or(0, |m| m.len());
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                ui.c.text_fit(F::Bold, 14.0, x, y + 16.0, w - 470.0, p.ink, if copied { "Скопировано, можно вставлять в чат" } else { "Готово" });
                ui.c.text_fit(F::Semi, 13.0, x, y + 35.0, w - 470.0, p.muted, &format!("{} · {name}", fmt_size(size)));
                if button(ui, x + w - 126.0, y, 126.0, 40.0, "Скопировать", Btn::Primary) && clipboard_set_files(&[f.clone()], false) { self.step = Step::Done(f, true); }
                else if button(ui, x + w - 296.0, y, 160.0, 40.0, "Показать в папке", Btn::Soft) { spawn_mimi(&["--files", &f.to_string_lossy()]); }
                else if button(ui, x + w - 450.0, y, 144.0, 40.0, "Обрезать ещё", Btn::Soft) { self.step = Step::Pick; }
            }
            Step::Failed(e) => {
                ui.c.text_fit(F::Bold, 14.0, x, ty, w - 130.0, p.danger, e);
                if button(ui, x + w - 108.0, y, 108.0, 40.0, "Понятно", Btn::Soft) { self.step = Step::Pick; }
            }
            Step::Pick => {
                let names = ["Как есть", "Discord 10 МБ", "Discord 50 МБ"];
                let sw = names.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
                if let Some(k) = segmented(ui, x, y + 2.0, &names, self.size) { self.size = k; }
                let idle = self.size == 0 && self.whole();
                let plan = plan(i, self.to - self.from, LIMITS[self.size.min(2)]);
                let note = match plan {
                    _ if idle => "Потяни края полосы, чтобы обрезать".to_string(),
                    None => "Слишком длинно для этого размера: оставь кусок короче".into(),
                    Some(q) => format!("{}p, {} кадров/с{}", q.h, q.fps, if self.size > 0 && q.h < 480 { ": короче будет чётче" } else { "" }),
                };
                let right = if idle { 126.0 } else { 306.0 };
                ui.c.text_fit(F::Semi, 13.0, x + sw + 16.0, ty, w - sw - right - 32.0, p.muted, &note);
                if plan.is_none() { return; }
                if button(ui, x + w - 126.0, y, 126.0, 40.0, "Скопировать", if idle { Btn::Primary } else { Btn::Soft }) { self.start(true, hwnd); }
                else if !idle && button(ui, x + w - 306.0, y, 170.0, 40.0, "Сохранить копию", Btn::Primary) { self.start(false, hwnd); }
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// выдуманный кадр
    pub fn picture(w: u32, h: u32, n: u32) -> Img {
        let mut c = crate::gfx::Canvas::new(w, h, 1.0);
        let (fw, fh) = (w as f32, h as f32);
        let k = [(96, 140, 190), (120, 168, 110), (206, 150, 90), (150, 110, 170), (190, 96, 96)][n as usize % 5];
        c.rect(0.0, 0.0, fw, fh, Rgba::rgb(k.0, k.1, k.2));
        c.circle(fw * 0.76, fh * 0.28, fh * 0.13, Rgba::rgb(255, 236, 190));
        c.rect(0.0, fh * 0.66, fw, fh * 0.34, Rgba::rgb(k.0 / 2, k.1 / 2, k.2 / 2));
        c.rrect(fw * (0.15 + 0.05 * (n % 7) as f32), fh * 0.42, fw * 0.12, fh * 0.34, fh * 0.03, Rgba::rgb(52, 36, 32));
        Img::new(c.pm)
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for (dark, t) in [(true, "dark"), (false, "light")] {
            host::set_dark(dark);
            let mut c = Cutter { path: "cs2 2026-12-27 00-17-53.mp4".into(), reel: Some(Reel::still(picture(1600, 900, 2), 74.0, 300.0)), found: Default::default(), info: Some(SRC), bad: false, pics: (0..FRAMES).map(|k| (k != 9).then(|| picture(200, 112, k as u32))).collect(), from: 62.0, to: 118.0, grab: None, size: 1, step: Step::Pick };
            let shot = |c: &mut Cutter, n: &str| host::snapshot(c, 940.0, 740.0, 1.25, &format!("{dir}/clip_{n}_{t}.png"), false, None);
            shot(&mut c, "pick");
            c.step = Step::Busy(Job { work: Arc::new(Work { done: AtomicU32::new(430), ..Default::default() }), thread: None, copy: false });
            shot(&mut c, "busy");
            c.step = Step::Done("cs2 2026-12-27 00-17-53 (Discord 10 МБ).mp4".into(), true);
            shot(&mut c, "done");
            c.step = Step::Pick;
            (c.from, c.to, c.size) = (0.0, 300.0, 0);
            shot(&mut c, "whole");
        }
    }

    #[test]
    fn handles_never_cross() {
        let mut c = Cutter { path: "a.mp4".into(), reel: None, found: Default::default(), info: Some(SRC), bad: false, pics: Vec::new(), from: 0.0, to: 300.0, grab: None, size: 0, step: Step::Pick };
        assert!(c.whole());
        c.set(1, 40.0);
        c.set(0, 100.0);
        assert_eq!((c.from, c.to), (39.5, 40.0));
        c.set(1, -5.0);
        assert_eq!((c.from, c.to), (39.5, 40.0));
        c.set(0, -5.0);
        c.set(1, 900.0);
        assert!(c.whole());
        assert_eq!([clock(7.9), clock(760.0), clock(3723.0)], ["0:07", "12:40", "1:02:03"]);
    }

    const SRC: Info = Info { dur: 300.0, w: 2560, h: 1440, fps: 60.0, bps: 38e6, hevc: false };

    #[test]
    fn bitrate_fits_the_limit() {
        for limit in [10e6, 50e6] { for dur in [1.0, 5.0, 15.0, 30.0, 60.0, 120.0, 240.0] {
            let p = plan(&SRC, dur, Some(limit)).unwrap();
            assert!((p.video as f64 / 8.0 + p.audio as f64) * dur < limit * 0.98, "{dur} {p:?}");
            assert!(p.w % 2 == 0 && p.h % 2 == 0 && p.h <= 1440 && p.fps <= 60);
        } }
        let q = |d: f64| plan(&SRC, d, Some(10e6)).map(|p| (p.h, p.fps));
        assert_eq!([q(5.0), q(30.0), q(60.0), q(120.0), q(3000.0)], [Some((1440, 60)), Some((720, 60)), Some((720, 30)), Some((480, 30)), None]);
        // короткому незачем быть тяжелее исходного, маленькое не растягивается, копия — в исходном размере
        assert!(plan(&SRC, 0.5, Some(50e6)).unwrap().video as f64 <= SRC.bps * 1.25);
        assert_eq!(plan(&Info { w: 640, h: 360, fps: 24.0, ..SRC }, 10.0, Some(50e6)).map(|p| (p.w, p.h, p.fps)), Some((640, 360, 24)));
        assert_eq!(plan(&SRC, 100.0, None).map(|p| (p.w, p.h, p.fps, p.video)), Some((2560, 1440, 60, 47_500_000)));
        let m = longest(&SRC, 10e6);
        assert!(plan(&SRC, m, Some(10e6)).is_some() && plan(&SRC, m + 6.0, Some(10e6)).is_none() && m > 240.0, "{m}");
    }

    /// просмотр без окна и без звука: открыть в фоне, играть, перемотать на паузе. MIMI_VIDEO=файл.mp4
    #[test]
    #[ignore]
    fn reel_plays() {
        VOLUME.with(|v| v.set(0.0));
        let t = Instant::now();
        let mut r = Reel::open(Path::new(&std::env::var("MIMI_VIDEO").expect("MIMI_VIDEO")), std::ptr::null_mut(), 0);
        println!("поток окна занят {:.1} мс", t.elapsed().as_secs_f64() * 1000.0);
        r.play();
        r.px = (800, 450);
        let frames = |r: &mut Reel, ms: u64| { let (t, mut n) = (Instant::now(), 0); while t.elapsed().as_millis() < ms as u128 { r.said(0); if r.tick() { n += 1; } std::thread::sleep(Duration::from_millis(4)); } n };
        assert!(frames(&mut r, 4000) > 30 && r.playing() && r.time() > 0.5 && r.len > 1.0);
        r.pause();
        for k in 0..10 { r.seek(r.len * k as f64 / 10.0); }
        let last = r.len * 0.9;
        assert!((r.time() - last).abs() < 0.01);
        // окна нет, и о конце перемотки сообщить некому
        std::thread::sleep(Duration::from_millis(900));
        frames(&mut r, 1500);
        r.said(video::SEEKED);
        frames(&mut r, 500);
        println!("после перемотки {:.2} из {:.2}", r.time(), r.len);
        assert!((r.time() - last).abs() < 0.5 && !r.playing());
    }

    /// на паузе виден первый кадр, а не чернота. MIMI_VIDEO=файл.mp4, первый кадр в нём не чёрный
    #[test]
    #[ignore]
    fn paused_reel_is_not_black() {
        VOLUME.with(|v| v.set(0.0));
        let mut r = Reel::open(Path::new(&std::env::var("MIMI_VIDEO").expect("MIMI_VIDEO")), std::ptr::null_mut(), 0);
        r.px = (800, 450);
        let t = Instant::now();
        while t.elapsed().as_secs() < 3 { r.said(0); r.tick(); std::thread::sleep(Duration::from_millis(2)); }
        let lit = |r: &Reel| r.p.as_ref().unwrap().img().expect("кадр").pm.data().chunks(4).filter(|c| c[0] > 30).count();
        assert!(lit(&r) > 1000);
        let first = r.p.as_ref().unwrap().img().unwrap().pm.data().to_vec();
        r.seek(r.len / 2.0);
        let t = Instant::now();
        while !r.tick() { assert!(t.elapsed().as_secs() < 6, "кадра после перемотки нет"); std::thread::sleep(Duration::from_millis(5)); }
        println!("кадр после перемотки через {} мс", t.elapsed().as_millis());
        assert!(lit(&r) > 1000 && r.p.as_ref().unwrap().img().unwrap().pm.data() != first);
    }

    #[test]
    fn foreign_files_stay() {
        let dir = std::env::temp_dir().join(format!("mimi_cut_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, part) = (dir.join("Game.mp4"), dir.join("Game (обрезка).mp4.part"));
        std::fs::write(&part, "чужое").unwrap();
        // исходника нет: свой недописанный файл убран, чужой цел
        let i = Info { dur: 8.0, w: 1280, h: 720, fps: 60.0, bps: 20e6, hevc: false };
        assert!(cut(&src, &out_name(&src, 0), &i, 1.0, 3.0, None, &Work::default()).is_err());
        assert_eq!(std::fs::read_to_string(&part).unwrap(), "чужое");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // занятое имя не заменяется
        assert_eq!(move_new(&part, &part.with_extension("нет")).map_err(|e| e.kind()), Ok(()));
        std::fs::write(&src, "готовое").unwrap();
        assert_eq!(move_new(&part.with_extension("нет"), &src).map_err(|e| e.kind()), Err(std::io::ErrorKind::AlreadyExists));
        assert_eq!(std::fs::read_to_string(&src).unwrap(), "готовое");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// настоящий файл с движением в кадре (легко сжимаемый не займёт 7 МБ): MIMI_VIDEO=файл.mp4 MIMI_OUT=папка cargo test --release cuts_a_file -- --ignored --nocapture
    #[test]
    #[ignore]
    fn cuts_a_file() {
        let src = PathBuf::from(std::env::var("MIMI_VIDEO").expect("MIMI_VIDEO"));
        let dir = PathBuf::from(std::env::var("MIMI_OUT").expect("MIMI_OUT")).join("cut");
        std::fs::create_dir_all(&dir).unwrap();
        let i = info(&src).unwrap();
        println!("{i:?}");
        let t = std::time::Instant::now();
        let mut pics = 0;
        strip(&src, &i, 8, 90, |k, r| { pics += 1; if k == 3 { let _ = raw_to_img(r).unwrap().pm.save_png(dir.join("strip.png")); } true });
        println!("полоса: {:.2} с", t.elapsed().as_secs_f64());
        assert_eq!(pics, 8);
        for (n, from, to, limit) in [("copy", 10.37, 14.62, None), ("ten", 20.0, 50.0, Some(10e6)), ("start", 0.0, 3.0, Some(50e6))] {
            let (dst, work, t) = (dir.join(format!("{n}.mp4")), Work::default(), std::time::Instant::now());
            let dst = cut(&src, &dst, &i, from, to, limit, &work).unwrap();
            let (o, size) = (info(&dst).unwrap(), std::fs::metadata(&dst).unwrap().len());
            println!("{n}: {:.2} с, {size} байт, {o:?}", t.elapsed().as_secs_f64());
            assert!((o.dur - (to - from)).abs() < 0.06, "{}", o.dur);
            assert!(limit.is_none_or(|l| size as f64 <= l) && (n != "ten" || size > 7_000_000));
        }
        // без видеокарты, как в виртуальной машине; звук на месте
        unsafe {
            let (dst, t, p) = (dir.join("soft.mp4"), std::time::Instant::now(), plan(&i, 4.0, Some(10e6)).unwrap());
            encode(&src, &dst, &i, 30.0, 34.0, &p, None, &Work::default()).unwrap();
            println!("программой: {:.2} с, {:?}", t.elapsed().as_secs_f64(), info(&dst).unwrap());
            let sound = |p: &Path| reader(p, None).unwrap().GetNativeMediaType(AUDIO, 0).is_ok();
            assert!((info(&dst).unwrap().dur - 4.0).abs() < 0.06 && sound(&dst) == sound(&src));
        }
        // отмена ничего не оставляет
        let (dst, work) = (dir.join("no.mp4"), Work::default());
        work.stop.store(true, Ordering::Relaxed);
        assert_eq!(cut(&src, &dst, &i, 0.0, 5.0, None, &work), Err(String::new()));
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.contains("no.") || n.contains("part")).collect();
        assert!(left.is_empty(), "{left:?}");
        if std::env::var("MIMI_KEEP").is_err() { let _ = std::fs::remove_dir_all(&dir); }
    }
}
