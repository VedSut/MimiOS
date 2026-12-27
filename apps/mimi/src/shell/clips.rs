//! Последние откаты и записи в игровой панели: ряд карточек и просмотр на месте.
//! Папку, длительности и кадры читает фоновый поток, один раз на файл; проигрыватель живёт, только пока открыт просмотр.

use crate::clipcut::{self, clock, Reel};
use crate::gfx::{Img, Rgba, F};
use crate::host::{self, Cursor, Ui};
use crate::icons::{raw_to_img, shell_image, Raw};
use crate::util::*;
use crate::widgets::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, SYSTEMTIME, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

/// сообщения окну панели: проигрыватель и фоновый поток
pub const MSG_REEL: u32 = host::WM_APP_USER + 1;
pub const MSG_LOOK: u32 = host::WM_APP_USER + 2;
const MOST: usize = 20;
const ROW: usize = 5;

/// time — FILETIME последней записи
#[derive(Clone, Debug, PartialEq)]
struct Clip { path: PathBuf, game: String, time: u64, size: u64 }

/// что узнал фоновый поток; None вместо длительности — файл не открылся
struct Look { dur: Option<f64>, img: Option<Rc<Img>> }

enum News { List(Vec<Clip>), Look(PathBuf, Option<f64>, Option<Raw>), Busy(PathBuf) }

/// самое новое видео в папке откатов
pub fn newest(dir: &Path) -> Option<PathBuf> { recent(dir, 1).pop().map(|c| c.path) }

/// новые первыми: сама папка и папки игр в ней
fn recent(dir: &Path, most: usize) -> Vec<Clip> {
    use std::os::windows::fs::MetadataExt;
    let read = |d: &Path| std::fs::read_dir(d).map(|r| r.flatten().collect::<Vec<_>>()).unwrap_or_default();
    let mut v = Vec::new();
    let mut add = |e: &std::fs::DirEntry, game: &str| {
        let path = e.path();
        if !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("mp4")) { return; }
        let Ok(m) = e.metadata() else { return };
        if m.is_file() && m.len() > 0 { v.push(Clip { path, game: game.into(), time: m.last_write_time(), size: m.len() }); }
    };
    for e in read(dir) {
        // ссылки на другие папки не открываем: оболочка читает эти файлы с правами администратора
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() { let g = e.file_name().to_string_lossy().to_string(); for f in read(&e.path()) { add(&f, &g); } } else if t.is_file() { add(&e, "Видео"); }
    }
    v.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.path.cmp(&a.path)));
    v.truncate(most);
    v
}

fn local(ft: u64) -> SYSTEMTIME {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Time::*;
    unsafe {
        let (mut u, mut l): (SYSTEMTIME, SYSTEMTIME) = std::mem::zeroed();
        FileTimeToSystemTime(&FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 }, &mut u);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &u, &mut l);
        l
    }
}

/// «сегодня, 14:05», «вчера, 9:30», «24 декабря»; days — сколько суток назад
fn when(t: &SYSTEMTIME, days: i64) -> String {
    match days {
        ..=0 => format!("сегодня, {}:{:02}", t.wHour, t.wMinute),
        1 => format!("вчера, {}:{:02}", t.wHour, t.wMinute),
        _ => format!("{} {}", t.wDay, MONTHS_GEN[(t.wMonth as usize).clamp(1, 12) - 1]),
    }
}

/// номер суток по местному времени
fn day(t: &SYSTEMTIME) -> i64 {
    use windows_sys::Win32::Foundation::FILETIME;
    let d = SYSTEMTIME { wHour: 12, wMinute: 0, wSecond: 0, wMilliseconds: 0, ..*t };
    let mut f = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    unsafe { windows_sys::Win32::System::Time::SystemTimeToFileTime(&d, &mut f); }
    (((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) / 864_000_000_000) as i64
}

fn when_now(ft: u64) -> String { let t = local(ft); when(&t, day(&local_time()) - day(&t)) }

/// файл ещё пишется
fn busy(p: &Path) -> bool { std::fs::OpenOptions::new().write(true).open(p).is_err_and(|e| e.raw_os_error() == Some(32)) }

/// в корзину, когда проигрыватель отпустит файл
fn bin(hwnd: isize, p: PathBuf) {
    std::thread::spawn(move || {
        use std::os::windows::fs::OpenOptionsExt;
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        for _ in 0..20 { if std::fs::OpenOptions::new().read(true).share_mode(0).open(&p).is_ok() { break; } std::thread::sleep(Duration::from_millis(100)); }
        if !crate::files::fs::recycle(std::ptr::null_mut(), &[p]) { shell_cmd("replay:kept:"); }
        // lParam 1 — перечитать папку: если файл не удалился, он вернётся в ряд
        unsafe { PostMessageW(hwnd as HWND, MSG_LOOK, 0, 1); }
    });
}

#[derive(Default)]
pub struct Shelf { list: Option<Vec<Clip>>, looks: HashMap<PathBuf, Look>, rx: Option<Receiver<News>>, pub(super) page: usize, open: Option<Clip>, reel: Option<Reel>, ask: bool, copied: bool }

impl Shelf {
    /// перечитать папку в фоне; известные файлы второй раз не открываются
    pub fn refresh(&mut self, hwnd: HWND) {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let known: Vec<PathBuf> = self.looks.iter().filter(|l| l.1.dur.is_some()).map(|l| l.0.clone()).collect();
        let h = hwnd as isize;
        std::thread::spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
            let say = |n: News| { let ok = tx.send(n).is_ok(); if ok { unsafe { PostMessageW(h as HWND, MSG_LOOK, 0, 0); } } ok };
            let v = recent(&crate::replay::cfg().dir, MOST);
            if !say(News::List(v.clone())) { return; }
            for c in v {
                if known.contains(&c.path) { continue; }
                let mut i = clipcut::info(&c.path);
                if i.is_none() && busy(&c.path) { if say(News::Busy(c.path)) { continue; } return; }
                if i.is_none() && crate::replay::mend(&c.path).is_some() { i = clipcut::info(&c.path); }
                let img = shell_image(&c.path.to_string_lossy(), 256, true);
                if !say(News::Look(c.path, i.map(|i| i.dur), img)) { return; }
            }
        });
    }

    /// новости фонового потока
    pub fn pump(&mut self) {
        while let Some(Ok(n)) = self.rx.as_ref().map(|r| r.try_recv()) {
            match n {
                News::List(v) => { self.looks.retain(|p, _| v.iter().any(|c| c.path == *p)); self.page = self.page.min(v.len().saturating_sub(1) / ROW); self.list = Some(v); }
                News::Look(p, dur, img) => { self.looks.insert(p, Look { dur, img: img.and_then(raw_to_img).map(Rc::new) }); }
                News::Busy(p) => if let Some(l) = &mut self.list { l.retain(|c| c.path != p); },
            }
        }
    }

    pub fn viewing(&self) -> bool { self.open.is_some() }
    pub fn moving(&self) -> bool { self.reel.as_ref().is_some_and(|r| r.moving()) }
    pub fn tick(&mut self) -> bool { self.reel.as_mut().is_some_and(|r| r.tick()) }
    pub fn said(&mut self, wp: WPARAM) { if let Some(r) = &mut self.reel { r.said(wp); } }

    /// к списку; проигрыватель уничтожается
    pub fn back(&mut self) { self.reel = None; self.open = None; self.ask = false; self.copied = false; }

    fn view(&mut self, c: Clip, hwnd: HWND) {
        self.back();
        let mut r = Reel::open(&c.path, hwnd, MSG_REEL);
        r.play();
        self.reel = Some(r);
        self.open = Some(c);
    }

    /// ряд последних видео
    pub fn row(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, tray: Rgba) {
        let p = ui.p;
        ui.c.rrect(x, y, w, h, 18.0, tray);
        ui.c.text(F::Bold, 14.5, x + 18.0, y + 27.0, p.ink, "Последние видео");
        let n = self.list.as_ref().map_or(0, |l| l.len());
        let mut bx = x + w - 14.0;
        if n > 0 {
            let bw = ui.c.text_width(F::Bold, 13.5, "Вся папка") + 24.0;
            bx -= bw;
            if button(ui, bx, y + 8.0, bw, 30.0, "Вся папка", Btn::Ghost) { spawn_mimi(&["--files", &crate::replay::cfg().dir.to_string_lossy()]); }
        }
        if n > ROW {
            let last = (n - 1) / ROW;
            let mut to = self.page as i32;
            for (ic, d) in [(Ic::ChevRight, 1), (Ic::ChevLeft, -1)] {
                bx -= 32.0;
                let can = (0..=last as i32).contains(&(self.page as i32 + d));
                if icon_button(ui, bx, y + 8.0, 30.0, ic, if can { p.ink } else { p.faint }) { to += d; }
            }
            if ui.hover(x, y, w, h) && ui.inp.wheel != 0.0 { to -= ui.inp.wheel.signum() as i32; }
            self.page = to.clamp(0, last as i32) as usize;
        }
        let Some(list) = &self.list else { return };
        if list.is_empty() {
            icon(ui.c, Ic::Video, x + w / 2.0 - 13.0, y + h / 2.0 - 26.0, 26.0, p.muted);
            ui.c.text_center(F::Bold, 14.5, x + w / 2.0, y + h / 2.0 + 24.0, p.ink, "Здесь появятся ваши видео");
            ui.c.text_center(F::Semi, 12.5, x + w / 2.0, y + h / 2.0 + 44.0, p.muted, "Win+Alt+R записывает экран, Win+Alt+G сохраняет последние минуты игры");
            return;
        }
        let gap = 10.0;
        let cw = (w - 28.0 - gap * (ROW - 1) as f32) / ROW as f32;
        let ch = (cw * 9.0 / 16.0).round();
        let mut go = None;
        for (i, c) in list.iter().skip(self.page * ROW).take(ROW).enumerate() {
            // края по целым точкам экрана, иначе у кадра видна тонкая кайма
            let snap = |v: f32| (v * ui.c.s).round() / ui.c.s;
            let (cx, cy) = (snap(x + 14.0 + i as f32 * (cw + gap)), snap(y + 46.0));
            let (cw, ch) = (snap(cw), snap(ch));
            let hov = ui.hover(cx, cy, cw, ch + 42.0);
            let look = self.looks.get(&c.path);
            ui.c.rrect(cx, cy, cw, ch, 12.0, clipcut::BLACK);
            match look.and_then(|l| l.img.as_ref()) {
                Some(m) => {
                    // кадр заполняет карточку, лишнее по краям срезано
                    let k = (cw / m.w().max(1) as f32).max(ch / m.h().max(1) as f32);
                    let (iw, ih) = (m.w() as f32 * k, m.h() as f32 * k);
                    ui.c.push_clip(cx, cy, cw, ch);
                    ui.c.image(m, cx + (cw - iw) / 2.0, cy + (ch - ih) / 2.0, iw, ih, 1.0);
                    ui.c.pop_clip();
                    ui.c.corners(cx, cy, cw, ch, 12.0, tray);
                }
                None => icon(ui.c, Ic::Video, cx + cw / 2.0 - 11.0, cy + ch / 2.0 - 11.0, 22.0, p.muted),
            }
            if hov {
                ui.cursor(Cursor::Hand);
                ui.c.circle(cx + cw / 2.0, cy + ch / 2.0, 19.0, p.accent);
                icon(ui.c, Ic::Play, cx + cw / 2.0 - 9.0, cy + ch / 2.0 - 10.0, 20.0, p.on_accent);
            }
            if let Some(d) = look.and_then(|l| l.dur) {
                let t = clock(d);
                let tw = ui.c.text_width(F::Bold, 11.5, &t) + 12.0;
                ui.c.rrect(cx + cw - tw - 6.0, cy + ch - 25.0, tw, 19.0, 7.0, clipcut::BLACK.a(215));
                ui.c.text(F::Bold, 11.5, cx + cw - tw, cy + ch - 11.5, Rgba::rgb(255, 250, 245), &t);
            }
            ui.c.text_fit(F::Bold, 13.0, cx + 3.0, cy + ch + 19.0, cw - 6.0, p.ink, &c.game);
            ui.c.text_fit(F::Semi, 11.5, cx + 3.0, cy + ch + 36.0, cw - 6.0, p.muted, &format!("{} · {}", when_now(c.time), fmt_size(c.size)));
            if ui.clicked(cx, cy, cw, ch + 42.0) { go = Some(c.clone()); }
        }
        if let Some(c) = go { self.view(c, ui.hwnd); }
    }

    /// просмотр вместо содержимого панели; done — закрыть панель
    pub fn viewer(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, tray: Rgba) -> bool {
        let p = ui.p;
        let Some(c) = self.open.clone() else { return false };
        let path = c.path.to_string_lossy().to_string();
        let mut done = false;
        let mut leave = icon_button(ui, x - 6.0, y - 2.0, 36.0, Ic::Back, p.ink);
        let mut bx = x + w;
        let mut put = |ui: &mut Ui, t: &str, k: Btn| { let bw = ui.c.text_width(F::Bold, 13.5, t) + 28.0; bx -= bw + 8.0; button(ui, bx + 8.0, y - 2.0, bw, 36.0, t, k) };
        if self.ask {
            if put(ui, "Удалить", Btn::Danger) {
                self.reel = None;
                if let Some(l) = &mut self.list { l.retain(|v| v.path != c.path); }
                bin(ui.hwnd as isize, c.path.clone());
                leave = true;
            }
            if put(ui, "Оставить", Btn::Soft) { self.ask = false; }
        } else {
            if put(ui, "Обрезать", Btn::Primary) { spawn_mimi(&["--clip", &path]); done = true; }
            if put(ui, if self.copied { "Скопировано" } else { "Скопировать" }, Btn::Soft) { self.copied = clipboard_set_files(&[c.path.clone()], false); }
            if put(ui, "В папке", Btn::Soft) { spawn_mimi(&["--files", &path]); done = true; }
            if put(ui, "Удалить", Btn::Soft) { self.ask = true; }
        }
        let tw = bx - x - 44.0;
        ui.c.text_fit(F::Extra, 16.0, x + 38.0, y + 14.0, tw, p.ink, if self.ask { "Удалить это видео?" } else { &c.game });
        ui.c.text_fit(F::Semi, 12.5, x + 38.0, y + 32.0, tw, p.muted, &if self.ask { "Оно попадёт в корзину".to_string() } else { format!("{} · {}", when_now(c.time), fmt_size(c.size)) });

        let (vy, vh) = (y + 46.0, h - 46.0 - 54.0);
        if let Some(r) = &mut self.reel {
            r.draw(ui, x, vy, w, vh);
            ui.c.rrect(x, vy + vh + 10.0, w, 44.0, 16.0, tray);
            r.controls(ui, x + 8.0, vy + vh + 14.0, w - 16.0);
            if ui.key(VK_SPACE) { r.toggle(); }
            for (k, d) in [(VK_LEFT, -5.0), (VK_RIGHT, 5.0)] { if ui.key(k) { r.seek(r.time() + d); } }
        }
        if ui.key(VK_ESCAPE) { if self.ask { self.ask = false; } else { leave = true; } }
        if leave { self.back(); }
        done
    }

    /// для картинок: выдуманные видео
    #[cfg(test)]
    pub fn sample(n: usize, view: bool) -> Self {
        let now = { let t = local_time(); let mut f = unsafe { std::mem::zeroed() }; unsafe { windows_sys::Win32::System::Time::SystemTimeToFileTime(&t, &mut f); } (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64 };
        let games = ["cs2", "Minecraft", "Рабочий стол", "ARK Survival Ascended", "cs2", "Terraria", "cs2"];
        let list: Vec<Clip> = (0..n).map(|i| Clip { path: format!("{i}.mp4").into(), game: games[i % 7].into(), time: now - i as u64 * i as u64 * 200_000_000_000, size: 48_000_000 * (i as u64 * 7 + 1) }).collect();
        let looks = list.iter().enumerate().map(|(i, c)| (c.path.clone(), Look { dur: Some(31.0 + i as f64 * 260.0), img: (i != 3).then(|| Rc::new(clipcut::tests::picture(320, 180, i as u32))) })).collect();
        let open = view.then(|| list[0].clone());
        Shelf { list: Some(list), looks, reel: view.then(|| Reel::still(clipcut::tests::picture(1600, 900, 2), 11.4, 31.0)), open, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_and_only_videos() {
        let d = std::env::temp_dir().join("mimi_clips_recent");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("cs2").join("глубже")).unwrap();
        std::fs::create_dir_all(d.join("Minecraft")).unwrap();
        let t0 = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for (n, age, len) in [("cs2/a.mp4", 30, 5), ("cs2/b.MP4", 10, 7), ("Minecraft/c.mp4", 20, 3), ("d.mp4", 40, 1), ("cs2/e.mp4.part", 1, 9), ("cs2/f.png", 2, 9), ("пусто.mp4", 3, 0), ("cs2/глубже/g.mp4", 4, 9)] {
            let f = std::fs::File::create(d.join(n)).unwrap();
            f.set_len(len).unwrap();
            f.set_modified(t0 - Duration::from_secs(age)).unwrap();
        }
        let v = recent(&d, 20);
        assert_eq!(v.iter().map(|c| (c.path.file_name().unwrap().to_string_lossy().to_string(), c.game.as_str(), c.size)).collect::<Vec<_>>(),
            [("b.MP4".to_string(), "cs2", 7), ("c.mp4".into(), "Minecraft", 3), ("a.mp4".into(), "cs2", 5), ("d.mp4".into(), "Видео", 1)]);
        assert_eq!(recent(&d, 2).len(), 2);
        assert!(recent(&d.join("нет"), 5).is_empty());
        let f = std::fs::File::open(d.join("d.mp4")).unwrap();
        assert!(!busy(&d.join("d.mp4")));
        drop(f);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn days() {
        let t = |d, h, m| SYSTEMTIME { wYear: 2026, wMonth: 12, wDayOfWeek: 0, wDay: d, wHour: h, wMinute: m, wSecond: 0, wMilliseconds: 0 };
        let now = t(27, 0, 5);
        let w = |x: SYSTEMTIME| when(&x, day(&now) - day(&x));
        assert_eq!([w(t(27, 0, 1)), w(t(26, 23, 59)), w(t(24, 9, 30))], ["сегодня, 0:01", "вчера, 23:59", "24 декабря"]);
    }
}
