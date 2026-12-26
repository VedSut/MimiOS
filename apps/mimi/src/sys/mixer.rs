//! Громкость отдельных программ: сеансы Core Audio на устройстве вывода по умолчанию.
//! Windows сама помнит эти громкости, своих настроек здесь нет.

use super::audio::enumerator;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use windows::core::Interface;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

/// ключ строки системных звуков
pub const SYSTEM: &str = "system";

/// программа со звуком: key — путь к exe строчными буквами
#[derive(Clone, Debug, PartialEq)]
pub struct App { pub key: String, pub path: String, pub name: String, pub vol: f32, pub muted: bool }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set { Vol(f32), Mute(bool) }

impl App {
    fn apply(&mut self, s: Set) {
        match s { Set::Vol(v) => { self.vol = v; if v > 0.0 { self.muted = false; } } Set::Mute(m) => self.muted = m }
    }
}

/// живые сеансы: путь к программе (или SYSTEM), громкость, без звука, управление
fn sessions() -> Option<Vec<(String, f32, bool, ISimpleAudioVolume)>> {
    let mut out = Vec::new();
    unsafe {
        let dev = enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let all = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()?.GetSessionEnumerator().ok()?;
        for i in 0..all.GetCount().unwrap_or(0) {
            let Ok(c) = all.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            if c.GetState().map_or(true, |s| s == AudioSessionStateExpired) { continue; }
            let path = if c.IsSystemSoundsSession() == S_OK { Some(SYSTEM.to_string()) } else { c.GetProcessId().ok().and_then(super::procs::exe_path) };
            let (Some(path), Ok(v)) = (path, c.cast::<ISimpleAudioVolume>()) else { continue };
            let (Ok(vol), Ok(m)) = (v.GetMasterVolume(), v.GetMute()) else { continue };
            out.push((path, vol, m.as_bool(), v));
        }
    }
    Some(out)
}

/// несколько сеансов одной программы — одна строка: громкость самого громкого, «без звука» — когда молчат все
fn group<T>(v: Vec<(String, f32, bool, T)>) -> Vec<(App, Vec<T>)> {
    let mut out: Vec<(App, Vec<T>)> = Vec::new();
    for (path, vol, muted, t) in v {
        let key = path.to_lowercase();
        match out.iter_mut().find(|g| g.0.key == key) {
            Some((a, ts)) => { a.vol = a.vol.max(vol); a.muted &= muted; ts.push(t); }
            None => out.push((App { key, path, name: String::new(), vol, muted }, vec![t])),
        }
    }
    out
}

fn name_of(path: &str) -> String {
    if path == SYSTEM { return "Звуки Windows".into(); }
    if path.eq_ignore_ascii_case(&crate::util::mimi_exe().to_string_lossy()) { return "Mimi".into(); }
    crate::monitor::file_description(path).unwrap_or_else(|| std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
}

fn apps(names: &mut HashMap<String, String>) -> Vec<(App, Vec<ISimpleAudioVolume>)> {
    let mut g = group(sessions().unwrap_or_default());
    for (a, _) in &mut g { a.name = names.entry(a.key.clone()).or_insert_with(|| name_of(&a.path)).clone(); }
    g
}

fn apply(ses: &[ISimpleAudioVolume], s: Set) {
    for v in ses {
        unsafe {
            match s {
                Set::Vol(x) => { let _ = v.SetMasterVolume(x.clamp(0.0, 1.0), std::ptr::null()); if x > 0.0 { let _ = v.SetMute(false, std::ptr::null()); } }
                Set::Mute(m) => { let _ = v.SetMute(m, std::ptr::null()); }
            }
        }
    }
}

fn com() { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } }

/// Список программ для открытого окна громкости. Опрашивает свой поток; он кончается вместе с этим значением.
pub struct Mixer { tx: Sender<(String, Set)>, rx: Receiver<(u64, Vec<App>)>, sent: u64, pub list: Vec<App> }

impl Mixer {
    pub fn open(hwnd: isize) -> Mixer {
        let (tx, cmds) = channel::<(String, Set)>();
        let (out, rx) = channel();
        std::thread::spawn(move || {
            com();
            let (mut names, mut done, mut last) = (HashMap::new(), 0u64, None);
            loop {
                let mut now = apps(&mut names);
                let state = (done, now.iter().map(|g| g.0.clone()).collect::<Vec<_>>());
                if last.as_ref() != Some(&state) {
                    if out.send(state.clone()).is_err() { break; }
                    crate::host::redraw(hwnd as _);
                    last = Some(state);
                }
                match cmds.recv_timeout(std::time::Duration::from_millis(500)) {
                    Ok(first) => for (key, s) in std::iter::once(first).chain(cmds.try_iter()) {
                        done += 1;
                        if let Some(g) = now.iter_mut().find(|g| g.0.key == key) { apply(&g.1, s); }
                    },
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Mixer { tx, rx, sent: 0, list: Vec::new() }
    }

    #[cfg(test)]
    pub fn fake(list: Vec<App>) -> Mixer { Mixer { tx: channel().0, rx: channel().1, sent: 0, list } }

    pub fn set(&mut self, key: &str, s: Set) {
        if let Some(a) = self.list.iter_mut().find(|a| a.key == key) { a.apply(s); }
        if self.tx.send((key.to_string(), s)).is_ok() { self.sent += 1; }
    }

    /// Забрать новый список. Ответ, снятый до последнего нашего изменения, пропускается: иначе ползунок прыгнул бы назад
    pub fn pump(&mut self) -> bool {
        let new = self.rx.try_iter().filter(|(n, _)| *n == self.sent).last();
        new.map(|(_, l)| self.list = l).is_some()
    }
}

/// Изменить громкость программы по фразе; None — у неё сейчас нет звука. Отвечает не сразу: звать не из потока интерфейса
pub fn change(is: impl Fn(&App) -> bool, f: impl Fn(&App) -> Set) -> Option<App> {
    com();
    let (mut a, ses) = apps(&mut HashMap::new()).into_iter().find(|g| is(&g.0))?;
    let s = f(&a);
    apply(&ses, s);
    a.apply(s);
    Some(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_row_per_program() {
        let g = group(vec![(r"C:\D\Discord.exe".into(), 0.3, true, 1), (SYSTEM.into(), 1.0, false, 2), (r"c:\d\discord.exe".into(), 0.8, false, 3)]);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].0.vol, g[0].0.muted, g[0].1.clone()), (0.8, false, vec![1, 3]));
        assert_eq!(name_of(SYSTEM), "Звуки Windows");
    }

    /// список, снятый до нашего изменения, ползунок назад не двигает
    #[test]
    fn stale_answer_is_ignored() {
        let a = |vol| App { key: "a".into(), path: "a".into(), name: "A".into(), vol, muted: false };
        let ((tx, _cmds), (out, rx)) = (channel(), channel());
        let mut m = Mixer { tx, rx, sent: 0, list: vec![a(0.2)] };
        m.set("a", Set::Vol(0.7));
        out.send((0, vec![a(0.2)])).unwrap();
        assert!(!m.pump() && m.list[0].vol == 0.7);
        out.send((1, vec![a(0.7)])).unwrap();
        out.send((1, vec![a(0.5)])).unwrap();
        assert!(m.pump() && m.list[0].vol == 0.5);
    }
}
