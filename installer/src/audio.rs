//! Голос Mimi: WAV зашиты в exe, играются через PlaySound из памяти.
//! В WinPE звуковое устройство появляется не сразу (wpeinit поднимает HD Audio, потом службы
//! регистрируют выход), поэтому реплика ждёт устройство до 20 секунд. Ход событий пишется в
//! %TEMP%\mimi_audio.log.

use std::sync::Mutex;
use std::time::Instant;

use windows_sys::Win32::Media::Audio::{
    waveOutGetNumDevs, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutSetVolume, waveOutUnprepareHeader,
    waveOutWrite, PlaySoundW, CALLBACK_NULL, HWAVEOUT, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, WAVEFORMATEX, WAVEHDR,
    WAVE_MAPPER,
};

macro_rules! voice {
    ($($k:literal),*) => {
        static VOICES: &[(&str, &[u8])] = &[$(($k, include_bytes!(concat!("../assets/voice/", $k, ".wav")))),*];
    };
}
voice!("hello", "drivers", "check", "disk", "warn", "account", "apps", "look", "install", "done", "error", "firstlogon", "welcome", "repair");

static PENDING: Mutex<Option<(&'static str, Instant)>> = Mutex::new(None);
static START: Mutex<Option<Instant>> = Mutex::new(None);

fn get(key: &str) -> Option<(&'static str, &'static [u8])> {
    VOICES.iter().find(|(k, _)| *k == key).map(|(k, b)| (*k, *b))
}

pub fn log(msg: &str) {
    let t0 = *START.lock().unwrap().get_or_insert_with(Instant::now);
    let line = format!("[{:7.2}] {msg}\n", t0.elapsed().as_secs_f32());
    let p = std::env::temp_dir().join("mimi_audio.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
}

fn devices() -> u32 {
    unsafe { waveOutGetNumDevs() }
}

/// открытое устройство и буфер текущей реплики (заголовок живёт в куче, пока играет)
struct Out {
    h: HWAVEOUT,
    hdr: Box<WAVEHDR>,
}
unsafe impl Send for Out {}
static OUT: Mutex<Option<Out>> = Mutex::new(None);

/// разбор WAV: формат и PCM-данные
fn parse(b: &'static [u8]) -> Option<(WAVEFORMATEX, &'static [u8])> {
    let mut i = 12;
    let mut fmt = None;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let sz = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let body = b.get(i + 8..(i + 8 + sz).min(b.len()))?;
        if id == b"fmt " && body.len() >= 16 {
            let u16_ = |o: usize| u16::from_le_bytes([body[o], body[o + 1]]);
            let u32_ = |o: usize| u32::from_le_bytes([body[o], body[o + 1], body[o + 2], body[o + 3]]);
            fmt = Some(WAVEFORMATEX {
                wFormatTag: u16_(0), nChannels: u16_(2), nSamplesPerSec: u32_(4), nAvgBytesPerSec: u32_(8),
                nBlockAlign: u16_(12), wBitsPerSample: u16_(14), cbSize: 0,
            });
        }
        if id == b"data" {
            return Some((fmt?, body));
        }
        i += 8 + sz + (sz & 1);
    }
    None
}

fn close_out() {
    if let Some(mut o) = OUT.lock().unwrap().take() {
        unsafe {
            waveOutReset(o.h);
            waveOutUnprepareHeader(o.h, &mut *o.hdr, std::mem::size_of::<WAVEHDR>() as u32);
            windows_sys::Win32::Media::Audio::waveOutClose(o.h);
        }
    }
}

/// голос записан в 24 кГц моно; устройство почти всегда работает в 48 кГц стерео.
/// Переводим сами, чтобы не зависеть от системного ресемплера (в WinPE его может не быть).
fn to_48k_stereo(fmt: &WAVEFORMATEX, data: &[u8]) -> Option<&'static [u8]> {
    if fmt.wFormatTag != 1 || fmt.wBitsPerSample != 16 || fmt.nChannels != 1 {
        return None;
    }
    let src: Vec<i16> = data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
    if src.is_empty() { return None; }
    let ratio = fmt.nSamplesPerSec as f64 / 48000.0;
    let n = (src.len() as f64 / ratio) as usize;
    let mut out = Vec::with_capacity(n * 4);
    for i in 0..n {
        let p = i as f64 * ratio;
        let j = p as usize;
        let f = p - j as f64;
        let a = src[j.min(src.len() - 1)] as f64;
        let b = src[(j + 1).min(src.len() - 1)] as f64;
        let v = (a + (b - a) * f).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    Some(Box::leak(out.into_boxed_slice()))
}

static CONVERTED: Mutex<Vec<(&'static str, &'static [u8])>> = Mutex::new(Vec::new());

fn open_dev(fmt: &WAVEFORMATEX) -> Result<(HWAVEOUT, u32), u32> {
    let mut last = 0;
    // сначала устройство 0 напрямую (без wave mapper), потом mapper
    for dev in [0u32, WAVE_MAPPER] {
        let mut h: HWAVEOUT = std::ptr::null_mut();
        let r = unsafe { waveOutOpen(&mut h, dev, fmt, 0, 0, CALLBACK_NULL) };
        if r == 0 { return Ok((h, dev)); }
        last = r;
    }
    Err(last)
}

/// прямой вывод через waveOut (в WinPE надёжнее PlaySound, и видно коды ошибок)
fn wave_play(key: &'static str, b: &'static [u8]) -> bool {
    close_out();
    let Some((fmt0, data0)) = parse(b) else { return false };
    let conv = {
        let mut c = CONVERTED.lock().unwrap();
        match c.iter().find(|(k, _)| *k == key) {
            Some((_, d)) => Some(*d),
            None => to_48k_stereo(&fmt0, data0).inspect(|d| c.push((key, *d))),
        }
    };
    let (fmt, data) = match conv {
        Some(d) => (WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: 48000, nAvgBytesPerSec: 192000, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 }, d),
        None => (fmt0, data0),
    };
    unsafe {
        let h = match open_dev(&fmt) {
            Ok((h, dev)) => { log(&format!("waveOutOpen {key}: dev={dev:#x}")); h }
            Err(r) => { log(&format!("waveOutOpen {key}: err={r}")); return false; }
        };
        waveOutSetVolume(h, 0xFFFF_FFFF);
        let mut hdr = Box::new(WAVEHDR {
            lpData: data.as_ptr() as *mut u8, dwBufferLength: data.len() as u32, dwBytesRecorded: 0, dwUser: 0,
            dwFlags: 0, dwLoops: 0, lpNext: std::ptr::null_mut(), reserved: 0,
        });
        let sz = std::mem::size_of::<WAVEHDR>() as u32;
        let r1 = waveOutPrepareHeader(h, &mut *hdr, sz);
        let r2 = waveOutWrite(h, &mut *hdr, sz);
        log(&format!("waveOut {key}: prepare={r1} write={r2} rate={} ch={}", { fmt.nSamplesPerSec }, { fmt.nChannels }));
        *OUT.lock().unwrap() = Some(Out { h, hdr });
        r1 == 0 && r2 == 0
    }
}

fn raw_play(key: &'static str, b: &'static [u8]) -> bool {
    if wave_play(key, b) {
        return true;
    }
    let ok = unsafe { PlaySoundW(b.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) } != 0;
    log(&format!("PlaySound {key}: ok={ok} devices={}", devices()));
    ok
}

/// сыграть реплику; если устройства ещё нет, отложить (см. poll)
/// без звука (снимки экранов --shot)
pub static MUTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn play(key: &str) {
    if MUTE.load(std::sync::atomic::Ordering::Relaxed) { return; }
    let Some((k, b)) = get(key) else { return };
    if devices() > 0 && raw_play(k, b) {
        *PENDING.lock().unwrap() = None;
    } else {
        log(&format!("defer {k}: devices={}", devices()));
        *PENDING.lock().unwrap() = Some((k, Instant::now()));
    }
}

/// вызывается из таймера: доиграть отложенную реплику, когда появится устройство.
/// true = реплика только что началась (текст надо печатать заново, синхронно с голосом)
pub fn poll() -> bool {
    let pending = *PENDING.lock().unwrap();
    if let Some((k, since)) = pending {
        if since.elapsed().as_secs() > 20 {
            log(&format!("give up {k}"));
            *PENDING.lock().unwrap() = None;
            return false;
        }
        if devices() > 0 {
            if let Some((k, b)) = get(k) {
                if raw_play(k, b) {
                    *PENDING.lock().unwrap() = None;
                    return true;
                }
            }
        }
    }
    false
}

pub fn stop() {
    *PENDING.lock().unwrap() = None;
    close_out();
    unsafe { PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0) };
}

/// длительность реплики в секундах (по заголовку WAV)
pub fn duration(key: &str) -> Option<f32> {
    let (_, b) = get(key)?;
    let mut i = 12;
    let mut byte_rate = 0u32;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let sz = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        if id == b"fmt " && i + 20 <= b.len() {
            byte_rate = u32::from_le_bytes([b[i + 16], b[i + 17], b[i + 18], b[i + 19]]);
        }
        if id == b"data" && byte_rate > 0 {
            return Some(sz as f32 / byte_rate as f32);
        }
        i += 8 + sz + (sz & 1);
    }
    None
}
