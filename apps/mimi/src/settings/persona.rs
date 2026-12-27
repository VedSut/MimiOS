//! Экран блокировки и аватар пользователя.
//!
//! Картинки готовятся здесь, в процессе настроек (там уже есть COM для миниатюр JPG и прочего),
//! а в системные папки их кладёт `Mimi.exe --admin lock|avatar` через UAC.
//! Аватар в MimiOS общий для всех (политика UseDefaultTile): файлы user*.png в ProgramData.

use crate::util::*;
use std::path::{Path, PathBuf};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

pub const PICS: &str = r"Microsoft\User Account Pictures";
const CSP: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\PersonalizationCSP";
pub const LOCK_DEFAULT: &str = r"C:\Windows\Web\Screen\mimios_lock.jpg";

pub fn pics_dir() -> PathBuf { PathBuf::from(env("ProgramData")).join(PICS) }
fn backup_dir() -> PathBuf { windir().join(r"MimiOS\avatar_default") }

/// текущая картинка экрана блокировки
pub fn lock_path() -> String { reg_str(HKLM, CSP, "LockScreenImagePath").unwrap_or_else(|| LOCK_DEFAULT.into()) }

/// любая картинка с диска: PNG напрямую, остальное — через миниатюры оболочки
pub fn load_any(path: &Path, max: u32) -> Option<Pixmap> {
    if path.extension().map(|e| e.eq_ignore_ascii_case("png")).unwrap_or(false) {
        if let Ok(p) = Pixmap::load_png(path) { return Some(p); }
    }
    let r = crate::icons::shell_image(&path.to_string_lossy(), max, true)?;
    let mut pm = Pixmap::new(r.w, r.h)?;
    pm.data_mut().copy_from_slice(&r.rgba);
    Some(pm)
}

/// квадрат size×size из середины картинки
fn square(src: &Pixmap, size: u32) -> Option<Pixmap> {
    let side = src.width().min(src.height()) as f32;
    let k = size as f32 / side;
    let (ox, oy) = ((src.width() as f32 - side) / 2.0, (src.height() as f32 - side) / 2.0);
    let mut dst = Pixmap::new(size, size)?;
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::from_translate(-ox, -oy).post_scale(k, k), None);
    Some(dst)
}

/// аватар «Mimi»: голова на мягком фоне
fn mimi_square(size: u32) -> Option<Pixmap> {
    let head = Pixmap::decode_png(include_bytes!("../../assets/img/mimi_head.png")).ok()?;
    let mut pm = Pixmap::new(size, size)?;
    pm.fill(tiny_skia::Color::from_rgba8(246, 222, 232, 255));
    let s = size as f32;
    let k = (s * 0.86) / head.height().max(head.width()) as f32;
    let (w, h) = (head.width() as f32 * k, head.height() as f32 * k);
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    pm.draw_pixmap(0, 0, head.as_ref(), &paint, Transform::from_scale(k, k).post_translate((s - w) / 2.0, s - h + s * 0.04), None);
    Some(pm)
}

/// 24-битный BMP (user.bmp) из картинки без прозрачности
fn bmp24(pm: &Pixmap) -> Vec<u8> {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let row = (w * 3 + 3) & !3;
    let size = 54 + row * h;
    let mut b = Vec::with_capacity(size);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(size as u32).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(h as i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    let d = pm.data();
    for y in (0..h).rev() {
        let start = b.len();
        for x in 0..w {
            let i = (y * w + x) * 4;
            b.extend_from_slice(&[d[i + 2], d[i + 1], d[i]]);
        }
        b.resize(start + row, 0);
    }
    b
}

/// подготовить файлы аватара во временной папке; None в src — Mimi
pub fn prepare_avatar(src: Option<&Path>) -> Result<PathBuf, String> {
    let big = match src {
        Some(p) => square(&load_any(p, 1024).ok_or("Не получилось открыть картинку.")?, 448),
        None => mimi_square(448),
    }.ok_or("Не получилось подготовить картинку.")?;
    // на светлом фоне без прозрачности: экран входа рисует её в круге
    let mut flat = Pixmap::new(448, 448).ok_or("память")?;
    flat.fill(tiny_skia::Color::WHITE);
    flat.draw_pixmap(0, 0, big.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    let dir = std::env::temp_dir().join("mimi_avatar");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let save = |name: &str, pm: &Pixmap| -> Result<(), String> { pm.save_png(dir.join(name)).map_err(|e| e.to_string()) };
    save("user.png", &flat)?;
    for (n, s) in [("user-192.png", 192), ("user-48.png", 48), ("user-40.png", 40), ("user-32.png", 32)] {
        save(n, &square(&flat, s).ok_or("размер")?)?;
    }
    std::fs::write(dir.join("user.bmp"), bmp24(&flat)).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn elevated(args: &str) -> Option<u32> { run_elevated_wait(&mimi_exe().to_string_lossy(), args) }

/// поставить аватар: "default" — как после установки, иначе папка из prepare_avatar
pub fn apply_avatar(dir_or_default: &str) -> bool { elevated(&format!("--admin avatar \"{dir_or_default}\"")) == Some(0) }

/// поставить экран блокировки: "default" или путь к картинке
pub fn apply_lock(path_or_default: &str) -> bool { elevated(&format!("--admin lock \"{path_or_default}\"")) == Some(0) }

// ------------------------------------------------------------------ с правами администратора

pub fn admin_avatar(arg: &str) -> i32 {
    let pics = pics_dir();
    let bak = backup_dir();
    let names = ["user.png", "user-192.png", "user-48.png", "user-40.png", "user-32.png", "user.bmp"];
    if !bak.is_dir() {
        if std::fs::create_dir_all(&bak).is_err() { return 1; }
        for n in names { let _ = std::fs::copy(pics.join(n), bak.join(n)); }
    }
    let from = if arg == "default" { bak } else { PathBuf::from(arg) };
    let mut ok = true;
    for n in names {
        let f = from.join(n);
        if f.exists() { ok &= std::fs::copy(&f, pics.join(n)).is_ok(); }
    }
    if ok { 0 } else { 1 }
}

/// размытый тёмный фон 960×540: сильно уменьшить и плавно растянуть обратно
fn soft_back(src: &Pixmap) -> Option<Pixmap> {
    let fit = |src: &Pixmap, w: u32, h: u32| -> Option<Pixmap> {
        let k = (w as f32 / src.width() as f32).max(h as f32 / src.height() as f32);
        let mut d = Pixmap::new(w, h)?;
        let p = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
        d.draw_pixmap(0, 0, src.as_ref(), &p, Transform::from_scale(k, k).post_translate((w as f32 - src.width() as f32 * k) / 2.0, (h as f32 - src.height() as f32 * k) / 2.0), None);
        Some(d)
    };
    let mut o = fit(&fit(&fit(src, 480, 270)?, 240, 135)?, 960, 540)?;
    for p in o.data_mut().chunks_exact_mut(4) {
        for (c, t) in p.iter_mut().zip([28.0f32, 18.0, 52.0]) { *c = (*c as f32 * 0.62 + t * 0.38) as u8; }
        p[3] = 255;
    }
    Some(o)
}

pub fn admin_lock(arg: &str) -> i32 {
    let screen = windir().join(r"Web\Screen");
    // прежние свои картинки убрать; новое имя каждый раз, иначе Windows покажет старую из кэша
    if let Ok(rd) = std::fs::read_dir(&screen) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("mimios_lock_user_") { let _ = std::fs::remove_file(e.path()); }
        }
    }
    // фон экрана приветствия: та же картинка, размытая и затемнённая
    let _ = std::fs::remove_file(crate::greet::back_user());
    if arg != "default" {
        if let Some(pm) = load_any(Path::new(arg), 1024).and_then(|p| soft_back(&p)) { let _ = pm.save_png(crate::greet::back_user()); }
    }
    let target = if arg == "default" { PathBuf::from(LOCK_DEFAULT) } else {
        let src = PathBuf::from(arg);
        let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "jpg".into());
        let t = screen.join(format!("mimios_lock_user_{}.{ext}", crate::shell::remind::now_unix()));
        if std::fs::copy(&src, &t).is_err() { return 1; }
        t
    };
    let p = target.to_string_lossy().to_string();
    let ok = reg_set_str(HKLM, CSP, "LockScreenImagePath", &p) & reg_set_str(HKLM, CSP, "LockScreenImageUrl", &p) & reg_set_dword(HKLM, CSP, "LockScreenImageStatus", 1);
    if ok { 0 } else { 1 }
}

/// `--apply-look theme=auto|light|dark wall="…" avatar=mimi rotate=1`: выбор из установщика при первом входе
pub fn apply_look(args: &[String]) -> i32 {
    let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(&format!("{k}="))).map(|v| v.trim_matches('"').to_string()).unwrap_or_default();
    let wall = get("wall");
    if !wall.is_empty() && Path::new(&wall).exists() { super::set_wallpaper(&wall); }
    use crate::look::{set_mode, Mode};
    let mode = match get("theme").as_str() { "light" => Mode::Light, "dark" => Mode::Dark, _ => Mode::Auto };
    set_mode(mode);
    set_flag("WallRotate", get("rotate") == "1");
    crate::shell::mark_rotated();
    if get("avatar") == "astolfo" && setting("AvatarChoice").as_deref() == Some("mimi") {
        let ok = if is_admin() { admin_avatar("default") == 0 } else { apply_avatar("default") };
        if ok { set_setting("AvatarChoice", "astolfo"); }
    }
    if get("avatar") == "mimi" {
        if let Ok(dir) = prepare_avatar(None) {
            let d = dir.to_string_lossy().to_string();
            let ok = if is_admin() { admin_avatar(&d) == 0 } else { apply_avatar(&d) };
            if ok { set_setting("AvatarChoice", "mimi"); }
        }
    }
    let pack = get("pack");
    if !pack.is_empty() { super::packs::wear_ready(&pack); }
    // что включить сразу: выбор с экрана «Возможности»
    for f in get("on").split(',') {
        match f {
            "guard" => { crate::sys::guard::set_enabled(true); }
            // в фоне и только в играх: рабочий стол не записывается
            "replay" => { set_flag("ReplayGames", true); set_flag("Replay", true); }
            "focus" => set_flag("Focus", true),
            // окно с кодом откроется после экскурсии
            "phone" => set_flag("PhoneFirst", true),
            _ => {}
        }
    }
    0
}
