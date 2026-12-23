//! Значки и миниатюры файлов через оболочку Windows. Тяжёлую работу делает фоновый поток,
//! окну приходит WM_APP_REDRAW, когда картинка готова.

use crate::gfx::Img;
use crate::util::wide;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use tiny_skia::Pixmap;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct Raw { pub w: u32, pub h: u32, pub rgba: Vec<u8> }

/// встроенные значки MimiOS (папки, диски, типы файлов)
pub fn builtin(name: &str) -> Option<Rc<Img>> {
    thread_local! { static B: RefCell<HashMap<String, Rc<Img>>> = RefCell::new(HashMap::new()); }
    if let Some(i) = B.with(|b| b.borrow().get(name).cloned()) { return Some(i); }
    let bytes: &[u8] = match name {
        "folder" => include_bytes!("../assets/icons/folder.png"),
        "folder_desktop" => include_bytes!("../assets/icons/folder_desktop.png"),
        "folder_documents" => include_bytes!("../assets/icons/folder_documents.png"),
        "folder_downloads" => include_bytes!("../assets/icons/folder_downloads.png"),
        "folder_music" => include_bytes!("../assets/icons/folder_music.png"),
        "folder_pictures" => include_bytes!("../assets/icons/folder_pictures.png"),
        "folder_videos" => include_bytes!("../assets/icons/folder_videos.png"),
        "folder_user" => include_bytes!("../assets/icons/folder_user.png"),
        "folder_favorite" => include_bytes!("../assets/icons/folder_favorite.png"),
        "drive" => include_bytes!("../assets/icons/drive.png"),
        "drive_system" => include_bytes!("../assets/icons/drive_system.png"),
        "drive_usb" => include_bytes!("../assets/icons/drive_usb.png"),
        "drive_net" => include_bytes!("../assets/icons/drive_net.png"),
        "drive_disc" => include_bytes!("../assets/icons/drive_disc.png"),
        "this_pc" => include_bytes!("../assets/icons/this_pc.png"),
        "recycle_empty" => include_bytes!("../assets/icons/recycle_empty.png"),
        "recycle_full" => include_bytes!("../assets/icons/recycle_full.png"),
        "network" => include_bytes!("../assets/icons/network.png"),
        "file" => include_bytes!("../assets/icons/file.png"),
        "file_text" => include_bytes!("../assets/icons/file_text.png"),
        "file_image" => include_bytes!("../assets/icons/file_image.png"),
        "file_audio" => include_bytes!("../assets/icons/file_audio.png"),
        "file_video" => include_bytes!("../assets/icons/file_video.png"),
        "file_archive" => include_bytes!("../assets/icons/file_archive.png"),
        "file_pdf" => include_bytes!("../assets/icons/file_pdf.png"),
        "file_code" => include_bytes!("../assets/icons/file_code.png"),
        "mimios" => include_bytes!("../assets/icons/mimios.png"),
        _ => return None,
    };
    let img = Rc::new(Img::png(bytes));
    B.with(|b| b.borrow_mut().insert(name.to_string(), img.clone()));
    Some(img)
}

/// встроенный значок по расширению (если тип наш)
pub fn builtin_for_ext(ext: &str) -> &'static str {
    match ext {
        "txt" | "log" | "ini" | "cfg" | "md" | "rtf" | "doc" | "docx" | "odt" | "csv" => "file_text",
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico" | "tif" | "tiff" | "svg" | "heic" => "file_image",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" => "file_audio",
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" => "file_video",
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "cab" | "iso" => "file_archive",
        "pdf" => "file_pdf",
        "json" | "xml" | "html" | "htm" | "css" | "js" | "ts" | "py" | "rs" | "c" | "cpp" | "h" | "cs" | "java" | "ps1" | "bat" | "cmd" | "sh" | "yaml" | "yml" | "toml" | "lua" | "go" => "file_code",
        _ => "file",
    }
}

pub fn raw_to_img(r: Raw) -> Option<Img> {
    let mut pm = Pixmap::new(r.w, r.h)?;
    pm.data_mut().copy_from_slice(&r.rgba);
    Some(Img::new(pm))
}

/// HBITMAP (32 бит) -> RGBA с премультипликацией
pub unsafe fn hbitmap_to_raw(hbm: HBITMAP) -> Option<Raw> {
    let mut bm: BITMAP = std::mem::zeroed();
    if GetObjectW(hbm as _, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut BITMAP as _) == 0 { return None; }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 { return None; }
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(std::ptr::null_mut());
    let n = GetDIBits(dc, hbm, 0, h as u32, buf.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS);
    ReleaseDC(std::ptr::null_mut(), dc);
    if n == 0 { return None; }
    let any_alpha = buf.chunks_exact(4).any(|p| p[3] != 0);
    let straight = any_alpha && buf.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
    let mut out = vec![0u8; buf.len()];
    for (o, i) in out.chunks_exact_mut(4).zip(buf.chunks_exact(4)) {
        let a = if any_alpha { i[3] } else { 255 };
        let (r, g, b) = (i[2], i[1], i[0]);
        if straight {
            o[0] = (r as u32 * a as u32 / 255) as u8;
            o[1] = (g as u32 * a as u32 / 255) as u8;
            o[2] = (b as u32 * a as u32 / 255) as u8;
        } else {
            o[0] = r.min(a);
            o[1] = g.min(a);
            o[2] = b.min(a);
        }
        o[3] = a;
    }
    Some(Raw { w: w as u32, h: h as u32, rgba: out })
}

pub unsafe fn hicon_to_raw(hicon: HICON) -> Option<Raw> {
    let mut ii: ICONINFO = std::mem::zeroed();
    if GetIconInfo(hicon, &mut ii) == 0 { return None; }
    let r = if !ii.hbmColor.is_null() { hbitmap_to_raw(ii.hbmColor) } else { None };
    if !ii.hbmColor.is_null() { DeleteObject(ii.hbmColor); }
    if !ii.hbmMask.is_null() { DeleteObject(ii.hbmMask); }
    r
}

/// картинка элемента оболочки: значок или миниатюра (поток должен быть инициализирован COM)
pub fn shell_image(path: &str, size: u32, thumb: bool) -> Option<Raw> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let w = wide(path);
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let flags = if thumb { SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY } else { SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY };
        let hbm = item.GetImage(SIZE { cx: size as i32, cy: size as i32 }, flags).ok()?;
        let raw = hbitmap_to_raw(hbm.0 as HBITMAP);
        windows::Win32::Graphics::Gdi::DeleteObject(hbm);
        let _ = item.as_raw();
        raw
    }
}

/// видимая часть картинки без прозрачных полей и бледной тени
pub fn content(r: &Raw) -> (f32, f32, f32) {
    let (w, h) = (r.w as usize, r.h as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, p) in r.rgba.chunks_exact(4).enumerate() {
        if p[3] < 96 { continue; }
        let (x, y) = (i % w, i / w);
        x0 = x0.min(x); x1 = x1.max(x + 1); y0 = y0.min(y); y1 = y1.max(y + 1);
    }
    if x1 <= x0 || y1 <= y0 { return (0.5, 0.5, 1.0); }
    let part = ((x1 - x0) as f32 / w as f32).max((y1 - y0) as f32 / h as f32);
    ((x0 + x1) as f32 / 2.0 / w as f32, (y0 + y1) as f32 / 2.0 / h as f32, part)
}

// ------------------------------------------------------------------ фоновая загрузка

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key { path: String, size: u32, thumb: bool }

pub struct Loader {
    tx: Sender<(Key, usize)>,
    rx: Receiver<(Key, Option<Raw>)>,
    cache: HashMap<Key, Option<Rc<Img>>>,
    /// середина и доля видимой части значка
    parts: HashMap<Key, (f32, f32, f32)>,
    pending: HashSet<Key>,
    hwnd: usize,
}

impl Loader {
    pub fn new(hwnd: windows_sys::Win32::Foundation::HWND) -> Self {
        let (tx, wrx) = channel::<(Key, usize)>();
        let (wtx, rx) = channel::<(Key, Option<Raw>)>();
        std::thread::spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
            while let Ok((k, h)) = wrx.recv() {
                // свежие запросы важнее: если очередь длинная, всё равно отвечаем по порядку
                let r = shell_image(&k.path, k.size, k.thumb);
                if wtx.send((k, r)).is_err() { break; }
                unsafe { PostMessageW(h as _, crate::host::WM_APP_REDRAW, 0, 0); }
            }
        });
        Loader { tx, rx, cache: HashMap::new(), parts: HashMap::new(), pending: HashSet::new(), hwnd: hwnd as usize }
    }

    pub fn set_hwnd(&mut self, hwnd: windows_sys::Win32::Foundation::HWND) { self.hwnd = hwnd as usize; }

    fn pump(&mut self) {
        while let Ok((k, r)) = self.rx.try_recv() {
            self.pending.remove(&k);
            if let (false, Some(r)) = (k.thumb, &r) { self.parts.insert(k.clone(), content(r)); }
            self.cache.insert(k, r.and_then(raw_to_img).map(Rc::new));
        }
    }

    /// None — ещё грузится или не получилось
    pub fn get(&mut self, path: &str, size: u32, thumb: bool) -> Option<Rc<Img>> {
        self.pump();
        let k = Key { path: path.to_string(), size, thumb };
        if let Some(v) = self.cache.get(&k) { return v.clone(); }
        if self.pending.insert(k.clone()) { let _ = self.tx.send((k, self.hwnd)); }
        None
    }

    /// где в загруженном значке рисунок: середина (доли стороны) и размер большей стороны
    pub fn content(&self, path: &str, size: u32) -> (f32, f32, f32) {
        self.parts.get(&Key { path: path.to_string(), size, thumb: false }).copied().unwrap_or((0.5, 0.5, 1.0))
    }

    /// уже известно, что картинки нет (миниатюры не бывает)
    pub fn failed(&mut self, path: &str, size: u32, thumb: bool) -> bool {
        self.pump();
        matches!(self.cache.get(&Key { path: path.to_string(), size, thumb }), Some(None))
    }

    pub fn clear(&mut self) {
        if self.cache.len() > 3000 { self.cache.clear(); self.parts.clear(); }
    }
}

#[cfg(test)]
mod content_tests {
    use super::*;

    #[test]
    fn finds_visible_part() {
        // 10×10, рисунок в столбцах 2…5 и строках 4…9, вокруг бледная тень
        let mut rgba = vec![0u8; 400];
        for y in 0..10 { for x in 0..10 { rgba[(y * 10 + x) * 4 + 3] = if (2..6).contains(&x) && (4..10).contains(&y) { 255 } else { 40 }; } }
        assert_eq!(content(&Raw { w: 10, h: 10, rgba }), (0.4, 0.7, 0.6));
        assert_eq!(content(&Raw { w: 2, h: 2, rgba: vec![0; 16] }), (0.5, 0.5, 1.0));
    }
}
