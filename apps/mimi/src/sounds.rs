//! Голосовые звуки Mimi (файлы в %WINDIR%\MimiOS\sounds).

use crate::util::*;

/// звуки лежат рядом с Mimi.exe (так и в установленной системе: %WINDIR%\MimiOS\sounds)
pub fn dir() -> std::path::PathBuf {
    let local = mimi_exe().parent().map(|d| d.join("sounds"));
    match local { Some(d) if d.is_dir() => d, _ => windir().join("MimiOS").join("sounds") }
}

/// громкость голоса Mimi, 0–100 (настройка «Mimi» → «Громкость голоса»)
pub fn volume() -> u32 { setting("VoiceVolume").and_then(|v| v.parse().ok()).unwrap_or(100).min(100) }

// звук играет асинхронно из памяти: буфер живёт до следующего звука
static BUF: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

/// WAV с 16-битными сэмплами, приглушённый до vol (0..1); прочие форматы — как есть
fn scaled(mut d: Vec<u8>, vol: f32) -> Vec<u8> {
    if d.len() < 44 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" { return d; }
    let mut i = 12;
    let mut bits = 0u16;
    while i + 8 <= d.len() {
        let id = [d[i], d[i + 1], d[i + 2], d[i + 3]];
        let n = u32::from_le_bytes([d[i + 4], d[i + 5], d[i + 6], d[i + 7]]) as usize;
        let body = i + 8;
        if &id == b"fmt " && body + 16 <= d.len() { bits = u16::from_le_bytes([d[body + 14], d[body + 15]]); }
        if &id == b"data" && bits == 16 {
            let end = (body + n).min(d.len());
            for c in d[body..end].chunks_exact_mut(2) {
                let v = (i16::from_le_bytes([c[0], c[1]]) as f32 * vol) as i16;
                c.copy_from_slice(&v.to_le_bytes());
            }
            break;
        }
        i = body + n + (n & 1);
    }
    d
}

pub fn play(name: &str) { play_wav(|| std::fs::read(dir().join(format!("{name}.wav"))).ok()); }

/// звук из памяти: берётся, только если его сейчас можно слышать
pub fn play_wav(wav: impl FnOnce() -> Option<Vec<u8>>) {
    if !flag("Voice", true) { return; }
    // пока открыта игра на весь экран — тишина
    if flag("GameQuiet", true) && crate::shell::try_with(|s| s.fullscreen).unwrap_or(false) { return; }
    let vol = volume();
    if vol == 0 { return; }
    let Some(data) = wav() else { return };
    // громкость по кривой: середина ползунка звучит как середина, а не как почти полная
    let k = (vol as f32 / 100.0).powf(1.7);
    use windows_sys::Win32::Media::Audio::PlaySoundW;
    unsafe {
        PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0); // остановить прежний, пока его буфер ещё жив
        let mut b = BUF.lock().unwrap_or_else(|e| e.into_inner());
        *b = scaled(data, k);
        PlaySoundW(b.as_ptr() as *const u16, std::ptr::null_mut(), 0x0004 | 0x0001 | 0x0002); // MEMORY | ASYNC | NODEFAULT
    }
}

/// варианты одной реплики: name_1.wav, name_2.wav… — случайный
pub fn play_any(name: &str) {
    let mut v: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(stem) = n.strip_suffix(".wav") {
                if stem == name || (stem.starts_with(name) && stem[name.len()..].starts_with('_') && stem[name.len() + 1..].chars().all(|c| c.is_ascii_digit())) { v.push(stem.to_string()); }
            }
        }
    }
    if v.is_empty() { return; }
    let i = (crate::util::rand_u32() as usize) % v.len();
    play(&v[i]);
}

/// один раз за сеанс входа (значение в «Volatile Environment» стирается при выходе)
pub fn play_once_per_session(name: &str) {
    let k = "Volatile Environment";
    if reg_str(HKCU, k, "MimiGreeted").is_some() { return; }
    reg_set_str(HKCU, k, "MimiGreeted", "1");
    play_any(name);
}

const SCHEMES: &str = r"AppEvents\Schemes";

/// события, для которых есть голос Mimi: ключ «что играть сейчас» и её звук
pub fn events() -> Vec<(String, String)> {
    let apps = format!(r"{SCHEMES}\Apps");
    let mut v = Vec::new();
    for app in reg_subkeys(HKCU, &apps) {
        let ap = format!(r"{apps}\{app}");
        for ev in reg_subkeys(HKCU, &ap) {
            let ep = format!(r"{ap}\{ev}");
            if let Some(s) = reg_str(HKCU, &format!(r"{ep}\MimiOS"), "") { v.push((format!(r"{ep}\.Current"), s)); }
        }
    }
    v
}

/// что записать в реестр: ключ и его значение по умолчанию
pub fn values(on: bool, events: &[(String, String)]) -> Vec<(String, String)> {
    let mut v: Vec<_> = events.iter().map(|(k, s)| (k.clone(), if on { s.clone() } else { String::new() })).collect();
    v.push((SCHEMES.into(), if on { "MimiOS" } else { ".None" }.into()));
    v
}

/// звуки системы голосом Mimi (схема «MimiOS», ставится при сборке) или без звуков
pub fn set_scheme(on: bool) {
    for (k, v) in values(on, &events()) { reg_set_str(HKCU, &k, "", &v); }
}

pub fn scheme_on() -> bool { reg_str(HKCU, SCHEMES, "").as_deref() == Some("MimiOS") }
