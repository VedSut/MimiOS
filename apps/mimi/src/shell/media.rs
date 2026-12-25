//! Плеер в доке: что играет в системе (Spotify, браузер и любой другой проигрыватель, который сообщает о себе Windows).
//! Отдельный поток спит до события от Windows, оболочку будит только при изменениях.

use super::with;
use crate::gfx::Img;
use crate::icons::{raw_to_img, Raw};
use crate::util::*;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Imaging::*;
use windows::Media::Control::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const MSG_MEDIA: u32 = WM_APP + 61;

#[derive(Clone)]
pub struct Now { pub app: String, pub title: String, pub artist: String, pub playing: bool, pub can_next: bool, pub can_prev: bool, pub cover: Option<Rc<Img>> }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd { Toggle, Next, Prev, Update }

struct Shared { app: String, title: String, artist: String, playing: bool, can_next: bool, can_prev: bool, cover: Option<Raw>, fresh: bool }

static NOW: Mutex<Option<Shared>> = Mutex::new(None);
/// что играет, для телефона
pub struct Plain { pub title: String, pub artist: String, pub playing: bool, pub next: bool, pub prev: bool }
pub fn plain() -> Option<Plain> { NOW.lock().ok()?.as_ref().map(|n| Plain { title: n.title.clone(), artist: n.artist.clone(), playing: n.playing, next: n.can_next, prev: n.can_prev }) }
/// обложка текущей песни для телефона: метка песни и PNG
static ART: Mutex<Option<(String, Vec<u8>)>> = Mutex::new(None);
pub fn art() -> Option<(String, Vec<u8>)> { ART.lock().ok()?.clone() }
pub fn png(r: &Raw) -> Option<Vec<u8>> { tiny_skia::Pixmap::from_vec(r.rgba.clone(), tiny_skia::IntSize::from_wh(r.w, r.h)?)?.encode_png().ok() }
static TX: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);

pub fn send(c: Cmd) { if let Ok(g) = TX.lock() { if let Some(t) = g.as_ref() { let _ = t.send(c); } } }

/// запустить слежение (один раз, из оболочки)
pub fn start(dock: windows_sys::Win32::Foundation::HWND) {
    let (tx, rx) = channel();
    *TX.lock().unwrap() = Some(tx.clone());
    let h = dock as usize;
    std::thread::spawn(move || { if let Err(e) = watch(rx, tx, h) { log(&format!("media: {e}")); } });
}

thread_local! {
    /// обложка последней песни: событие без новой картинки её не стирает
    static LAST: std::cell::RefCell<Option<(String, String, Rc<Img>)>> = const { std::cell::RefCell::new(None) };
}

/// забрать новое состояние в поток оболочки
pub fn refresh() {
    let on = flag("DockMedia", true);
    let Ok(mut g) = NOW.lock() else { return };
    let new = match g.as_mut() {
        Some(n) if on => {
            let cover = if n.fresh { n.cover.take().and_then(raw_to_img).map(Rc::new) } else { None };
            let keep = LAST.with(|l| l.borrow().clone()).filter(|o| o.0 == n.title && o.1 == n.artist).map(|o| o.2);
            if let Some(c) = &cover { LAST.with(|l| *l.borrow_mut() = Some((n.title.clone(), n.artist.clone(), c.clone()))); }
            n.fresh = false;
            Some(Now { app: n.app.clone(), title: n.title.clone(), artist: n.artist.clone(), playing: n.playing, can_next: n.can_next, can_prev: n.can_prev, cover: cover.or(keep) })
        }
        _ => None,
    };
    drop(g);
    with(|s| s.media = new);
}

fn cover_of(p: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> windows::core::Result<Raw> {
    let st = p.Thumbnail()?.OpenReadAsync()?.get()?;
    let dec = BitmapDecoder::CreateAsync(&st)?.get()?;
    let (w, h) = (dec.PixelWidth()?.max(1), dec.PixelHeight()?.max(1));
    // телефон показывает обложку крупно, но в одно сообщение для него она должна влезть и вытянутая
    let (a, b) = (w.min(h) as f32, w.max(h) as f32);
    let k = (if crate::link::store::on() { (240.0 / a).min(320.0 / b).max(128.0 / a) } else { 128.0 / a }).min(1.0);
    let (sw, sh) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
    let t = BitmapTransform::new()?;
    t.SetScaledWidth(sw)?;
    t.SetScaledHeight(sh)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    let px = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Premultiplied, &t, ExifOrientationMode::IgnoreExifOrientation, ColorManagementMode::DoNotColorManage)?.get()?;
    let data = px.DetachPixelData()?;
    if data.len() < (sw * sh * 4) as usize { return Err(windows::core::Error::empty()); }
    Ok(Raw { w: sw, h: sh, rgba: data[..(sw * sh * 4) as usize].to_vec() })
}

fn watch(rx: Receiver<Cmd>, tx: Sender<Cmd>, dock: usize) -> windows::core::Result<()> {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let m = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
    let t = tx.clone();
    m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Cmd::Update); Ok(()) }))?;
    let mut cur: Option<GlobalSystemMediaTransportControlsSession> = None;
    let mut cover_for = String::new();
    let _ = tx.send(Cmd::Update);
    while let Ok(first) = rx.recv() {
        // события приходят пачкой: собрать их и ответить один раз
        std::thread::sleep(std::time::Duration::from_millis(60));
        let mut cmds = vec![first];
        while let Ok(c) = rx.try_recv() { cmds.push(c); }
        let ses = m.GetCurrentSession().ok();
        if ses.as_ref() != cur.as_ref() {
            if let Some(s) = &ses {
                let t = tx.clone();
                let _ = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Cmd::Update); Ok(()) }));
                let t = tx.clone();
                let _ = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Cmd::Update); Ok(()) }));
            }
            cur = ses.clone();
            cover_for.clear();
        }
        if let Some(s) = &ses {
            for c in &cmds {
                let _ = match c { Cmd::Toggle => s.TryTogglePlayPauseAsync(), Cmd::Next => s.TrySkipNextAsync(), Cmd::Prev => s.TrySkipPreviousAsync(), Cmd::Update => continue };
            }
        }
        let next = ses.and_then(|s| {
            let p = s.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
            let title = p.Title().ok()?.to_string();
            if title.trim().is_empty() { return None; }
            let artist = p.Artist().map(|a| a.to_string()).unwrap_or_default();
            let info = s.GetPlaybackInfo().ok()?;
            let ctl = info.Controls().ok();
            let key = format!("{title}|{artist}");
            // обложка нередко приходит позже названия: пока её нет, спрашиваем при каждом событии
            let cover = if cover_for != key { let c = cover_of(&p).ok(); if c.is_some() { cover_for = key; } c } else { None };
            Some(Shared {
                app: s.SourceAppUserModelId().map(|a| a.to_string()).unwrap_or_default(), title, artist,
                playing: info.PlaybackStatus().map(|x| x == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing).unwrap_or(false),
                can_next: ctl.as_ref().and_then(|c| c.IsNextEnabled().ok()).unwrap_or(false), can_prev: ctl.as_ref().and_then(|c| c.IsPreviousEnabled().ok()).unwrap_or(false),
                fresh: cover.is_some(), cover,
            })
        });
        if let Ok(mut a) = ART.lock() {
            match &next { Some(n) => { let key = format!("{}|{}", n.title, n.artist); if let Some(p) = n.cover.as_ref().and_then(png) { *a = Some((key, p)); } else if a.as_ref().is_some_and(|a| a.0 != key) { *a = None; } } None => *a = None }
        }
        if let Ok(mut g) = NOW.lock() {
            // оболочка могла не успеть забрать прошлую обложку этой же песни
            let mut next = next;
            if let (Some(n), Some(o)) = (next.as_mut(), g.as_mut()) {
                if n.cover.is_none() && o.fresh && o.title == n.title && o.artist == n.artist { n.cover = o.cover.take(); n.fresh = true; }
            }
            *g = next;
        }
        unsafe { PostMessageW(dock as _, MSG_MEDIA, 0, 0); }
    }
    Ok(())
}

/// открыть окно проигрывателя: по имени программы из его идентификатора
pub fn show_player(app: &str) {
    let id = app.rsplit(['\\', '!']).next().unwrap_or(app).to_lowercase();
    let stem = id.trim_end_matches(".exe").split(['.', '_']).next().unwrap_or("").to_string();
    if stem.is_empty() { return; }
    let w = with(|s| s.wins.iter().find(|w| { let e = w.exe.to_lowercase(); e.ends_with(&id) || std::path::Path::new(&e).file_stem().map(|f| f.to_string_lossy().contains(&stem)).unwrap_or(false) || w.key.to_lowercase().contains(&stem) }).map(|w| w.hwnd));
    if let Some(h) = w { super::wins::activate(h); }
}
