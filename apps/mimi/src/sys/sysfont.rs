//! Шрифт Mimi (Manrope) в окнах Windows: заголовки, меню, сообщения, подписи значков и программы, которые берут шрифт
//! у системы. По умолчанию выключен.
//!
//! Общая часть, для неё нужны права (`Mimi.exe --admin font on|off`): файлы в C:\Windows\Fonts, их записи в Fonts и запасные
//! шрифты для недостающих знаков (SystemLink). Семейство называется «Mimi Manrope», поэтому все записи только наши: чужие и
//! системные не меняются, прежних значений у них нет, а выключить — значит просто удалить. Свой Manrope человека остаётся своим.
//!
//! Segoe UI не подменяется нарочно. DirectWrite (сайты, «Параметры», программы из магазина) подмен не знает и segoeui.ttf
//! добавляет сам, так что там пропали бы только настоящие полужирные начертания.
//!
//! Часть пользователя: шрифты в WindowMetrics. Прежние лежат в HKCU\Software\MimiOS, FontWas…; потерялись — вернётся Segoe UI.
//! Вся логика работает через Reg, поэтому тесты проверяют её на реестре понарошку.

use crate::util::*;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum K { Fonts, Link, Metrics, User }

impl K {
    fn path(self) -> (HKEY, &'static str) {
        match self {
            K::Fonts => (HKLM, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts"),
            K::Link => (HKLM, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\FontLink\SystemLink"),
            K::Metrics => (HKCU, r"Control Panel\Desktop\WindowMetrics"),
            K::User => (HKCU, MIMI_KEY),
        }
    }
}

type Val = (u32, Vec<u8>);

/// реестр; Err — не прочиталось (это не то же самое, что «нет такого»)
trait Reg {
    fn get(&self, k: K, name: &str) -> Result<Option<Val>, ()>;
    fn set(&mut self, k: K, name: &str, v: &Val) -> bool;
    fn del(&mut self, k: K, name: &str) -> bool;
}

struct Real;

impl Reg for Real {
    fn get(&self, k: K, name: &str) -> Result<Option<Val>, ()> {
        let (root, path) = k.path();
        unsafe {
            let mut h: HKEY = std::ptr::null_mut();
            match RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut h) { 0 => {} ERROR_FILE_NOT_FOUND => return Ok(None), _ => return Err(()) }
            let n = wide(name);
            let (mut ty, mut size) = (0u32, 0u32);
            let mut r = RegQueryValueExW(h, n.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut size);
            let mut buf = vec![0u8; size as usize];
            if r == 0 && size > 0 { r = RegQueryValueExW(h, n.as_ptr(), std::ptr::null(), &mut ty, buf.as_mut_ptr(), &mut size); }
            RegCloseKey(h);
            buf.truncate(size as usize);
            match r { 0 => Ok(Some((ty, buf))), ERROR_FILE_NOT_FOUND => Ok(None), _ => Err(()) }
        }
    }
    fn set(&mut self, k: K, name: &str, v: &Val) -> bool {
        let (root, path) = k.path();
        let Some(h) = reg_open(root, path, true) else { return false };
        unsafe {
            let ok = RegSetValueExW(h, wide(name).as_ptr(), 0, v.0, v.1.as_ptr(), v.1.len() as u32) == 0;
            RegCloseKey(h);
            ok
        }
    }
    fn del(&mut self, k: K, name: &str) -> bool {
        let (root, path) = k.path();
        reg_delete_value(root, path, name) || matches!(self.get(k, name), Ok(None))
    }
}

fn put(r: &mut dyn Reg, k: K, name: &str, v: &Val) -> bool { r.set(k, name, v) && r.get(k, name) == Ok(Some(v.clone())) }

fn sz(s: &str) -> Val { (REG_SZ, wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()) }
fn words(b: &[u8]) -> Vec<u16> { b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() }

// ------------------------------------------------------------------ шрифт для всего компьютера

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fail { Busy = 3, Files = 4, Write = 5, Restore = 6 }

const FAMILY: &str = "Mimi Manrope";

struct Face { family: &'static str, style: &'static str, file: &'static str }

const FACES: [Face; 4] = [
    Face { family: FAMILY, style: "Regular", file: "MimiManrope-Regular.ttf" },
    Face { family: FAMILY, style: "Bold", file: "MimiManrope-Bold.ttf" },
    Face { family: "Mimi Manrope SemiBold", style: "Regular", file: "MimiManrope-SemiBold.ttf" },
    Face { family: "Mimi Manrope ExtraBold", style: "Regular", file: "MimiManrope-ExtraBold.ttf" },
];

impl Face {
    /// полное имя шрифта: под ним Windows ищет запасные
    fn full(&self) -> String { if self.style == "Regular" { self.family.to_string() } else { format!("{} {}", self.family, self.style) } }
    fn key(&self, k: K) -> String { if k == K::Fonts { format!("{} (TrueType)", self.full()) } else { self.full() } }
    fn value(&self, r: &dyn Reg, k: K) -> Option<Val> {
        if k == K::Fonts { return Some(sz(self.file)); }
        // арабский, иврит и прочее, чего нет в Manrope, берётся из файла Segoe UI, дальше — как у него самого
        let (first, like) = if self.full() == FAMILY { ("SEGOEUI.TTF,Segoe UI\0", "Segoe UI") } else { ("SEGOEUIB.TTF,Segoe UI Bold\0", "Segoe UI Bold") };
        let mut l: Vec<u16> = first.encode_utf16().collect();
        match r.get(K::Link, like).ok()? { Some((REG_MULTI_SZ, b)) if b.len() > 2 => l.extend(words(&b)), _ => l.push(0) }
        Some((REG_MULTI_SZ, l.iter().flat_map(|c| c.to_le_bytes()).collect()))
    }
}

/// все записи по порядку. Обычное начертание — последнее: по нему видно, включён ли шрифт,
/// и оборванное выключение остаётся «включённым», чтобы его можно было повторить
fn entries() -> impl Iterator<Item = (K, &'static Face)> { [K::Link, K::Fonts].into_iter().flat_map(|k| FACES.iter().rev().map(move |f| (k, f))) }

fn turn_on(r: &mut dyn Reg, files: impl FnOnce() -> bool) -> Result<(), Fail> {
    let e = if !files() { Fail::Files } else if entries().all(|(k, f)| f.value(r, k).is_some_and(|v| put(r, k, &f.key(k), &v))) { return Ok(()) } else { Fail::Write };
    turn_off(r)?;
    Err(e)
}

fn turn_off(r: &mut dyn Reg) -> Result<(), Fail> { if entries().all(|(k, f)| r.del(k, &f.key(k))) { Ok(()) } else { Err(Fail::Restore) } }

fn recorded(r: &dyn Reg) -> bool { FACES.first().is_some_and(|f| r.get(K::Fonts, &f.key(K::Fonts)) == Ok(Some(sz(f.file)))) }

fn dir() -> PathBuf { windir().join("Fonts") }

/// стоит ли шрифт: и записан, и файл на месте
pub fn on() -> bool { recorded(&Real) && FACES.iter().all(|f| dir().join(f.file).is_file()) }

/// сначала рядом и целиком на диск: пропади питание, запись в реестре не должна указывать на пустой файл
fn install(dir: &Path) -> bool {
    let write = |to: &Path, data: &[u8]| -> std::io::Result<()> {
        use std::io::Write;
        let tmp = beside(to);
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, to)
    };
    let same = |p: &Path, data: &[u8]| std::fs::read(p).is_ok_and(|b| b == data);
    let ok = fonts().is_some_and(|v| v.iter().all(|(name, data)| {
        let p = dir.join(name);
        if same(&p, data) { return true; }
        if let Err(e) = write(&p, data) { log(&format!("window font {name}: {e}")); }
        same(&p, data)
    }));
    sweep(dir);
    ok
}

fn beside(p: &Path) -> PathBuf { p.with_extension("ttf.new") }
/// недописанные файлы: от сбоя сейчас или от прошлого раза
fn sweep(dir: &Path) { for f in &FACES { let _ = std::fs::remove_file(beside(&dir.join(f.file))); } }

/// два переключения сразу перепутали бы файлы и записи
fn lock() -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(windir().join(r"MimiOS\font.lock")).ok()
}

/// `--admin font on|off`
pub fn admin(want: bool) -> i32 {
    let Some(_lock) = lock() else { return Fail::Busy as i32 };
    let dir = dir();
    let r = if want { turn_on(&mut Real, || install(&dir)) } else { turn_off(&mut Real) };
    if let Err(e) = r { log(&format!("window font {}: {e:?}", if want { "on" } else { "off" })); }
    sweep(&dir);
    let on = on();
    for f in &FACES {
        let p = dir.join(f.file);
        let w = wide(&p.to_string_lossy());
        unsafe {
            if on { AddFontResourceW(w.as_ptr()); continue; }
            for _ in 0..8 { if RemoveFontResourceW(w.as_ptr()) == 0 { break; } }
        }
        // занятый файл остаётся лежать без записи в реестре. Удалять при перезагрузке нельзя: шрифт могут включить снова раньше неё
        let _ = std::fs::remove_file(&p);
    }
    unsafe { SendNotifyMessageW(HWND_BROADCAST, WM_FONTCHANGE, 0, 0); }
    r.err().map(|e| e as i32).unwrap_or(0)
}

/// переключить с запросом прав; Err — что сказать человеку
pub fn switch(want: bool) -> Result<(), &'static str> {
    let code = run_elevated_wait(&mimi_exe().to_string_lossy(), &format!("--admin font {}", if want { "on" } else { "off" }));
    sync();
    match code {
        Some(0) => Ok(()),
        None => Err("Не получилось: нужно разрешение администратора."),
        Some(c) if c == Fail::Busy as u32 => Err("Шрифт уже переключается. Попробуйте чуть позже."),
        _ if want => Err("Не получилось, шрифт Windows остался прежним."),
        _ => Err("Вернулось не всё. Попробуйте выключить ещё раз."),
    }
}

// ------------------------------------------------------------------ заголовки, меню и сообщения этого пользователя

const ROLES: [&str; 6] = ["CaptionFont", "SmCaptionFont", "MenuFont", "StatusFont", "MessageFont", "IconFont"];
/// где в LOGFONTW лежит имя шрифта
const FACE: std::ops::Range<usize> = 28..92;
/// начертания Windows и наши им под стать: полужирный остаётся полужирным
const PAIRS: [(&str, &str); 5] = [("Segoe UI", FAMILY), ("Segoe UI Light", FAMILY), ("Segoe UI Semilight", FAMILY), ("Segoe UI Semibold", "Mimi Manrope SemiBold"), ("Segoe UI Black", "Mimi Manrope ExtraBold")];

fn face(b: &[u8]) -> Option<String> { b.get(FACE).map(|f| from_wide(&words(f))) }
fn ours(f: &str) -> bool { FACES.iter().any(|x| x.family.eq_ignore_ascii_case(f)) }
fn windows(f: &str) -> bool { PAIRS.iter().any(|p| p.0.eq_ignore_ascii_case(f)) }
fn mate(f: &str) -> &'static str { PAIRS.iter().find(|p| p.0.eq_ignore_ascii_case(f)).map_or(FAMILY, |p| p.1) }
fn unmate(f: &str) -> &'static str { PAIRS.iter().find(|p| p.1.eq_ignore_ascii_case(f)).map_or("Segoe UI", |p| p.0) }

/// тот же LOGFONTW с другим шрифтом: размер, жирность и набор знаков прежние
fn reface(b: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut v = b.to_vec();
    let f = v.get_mut(FACE)?;
    f.fill(0);
    for (d, c) in f.chunks_exact_mut(2).zip(name.encode_utf16()) { d.copy_from_slice(&c.to_le_bytes()); }
    Some(v)
}

fn kept(role: &str) -> String { format!("FontWas{role}") }

/// прежний шрифт. Свой прежним не считается: опись могла пропасть при сбросе настроек, а шрифт остаться
fn was(r: &dyn Reg, role: &str) -> Result<Option<Val>, ()> { Ok(r.get(K::User, &kept(role))?.filter(|v| face(&v.1).is_some_and(|f| !ours(&f)))) }

fn metrics_on(r: &mut dyn Reg) -> bool {
    let mut one = |n: &str| -> Result<bool, ()> {
        let Some((ty, b)) = r.get(K::Metrics, n)? else { return Ok(true) };
        let Some(f) = face(&b).filter(|f| !ours(f)) else { return Ok(true) };
        match was(r, n)? {
            None => if !put(r, K::User, &kept(n), &(ty, b.clone())) { return Ok(false); },
            // тема ставит шрифт Windows, его меняем снова; любой другой человек выбрал сам
            Some(w) => if !windows(&f) && face(&w.1).as_deref() != Some(f.as_str()) { return Ok(true); },
        }
        Ok(reface(&b, mate(&f)).is_none_or(|v| put(r, K::Metrics, n, &(ty, v))))
    };
    ROLES.iter().fold(true, |ok, n| one(n) == Ok(true) && ok)
}

/// меняется только имя шрифта: размер мог с тех пор стать другим вместе с масштабом экрана.
/// Шрифт, который человек выбрал сам, остаётся
fn metrics_off(r: &mut dyn Reg) -> bool {
    let mut one = |n: &str| -> Result<bool, ()> {
        if let Some((ty, b)) = r.get(K::Metrics, n)? {
            if let Some(f) = face(&b).filter(|f| ours(f)) {
                let mut v = reface(&b, unmate(&f)).ok_or(())?;
                if let Some((_, w)) = was(r, n)? { if let (Some(to), Some(from)) = (v.get_mut(FACE), w.get(FACE)) { to.copy_from_slice(from); } }
                if !put(r, K::Metrics, n, &(ty, v)) { return Ok(false); }
            }
        }
        Ok(r.get(K::User, &kept(n))?.is_none() || r.del(K::User, &kept(n)))
    };
    ROLES.iter().fold(true, |ok, n| one(n) == Ok(true) && ok)
}

/// Привести окна этого пользователя к общей настройке. Зовётся после переключения, смены темы (она ставит свои шрифты)
/// и при запуске оболочки: шрифт мог выключить другой пользователь.
pub fn sync() {
    let on = on();
    if !(if on { metrics_on(&mut Real) } else { metrics_off(&mut Real) }) { log(&format!("window fonts {}: not all", if on { "on" } else { "off" })); }
    live();
}

/// то же для уже открытых окон, без записи в реестр: SystemParametersInfo пересчитала бы там и размеры
fn live() {
    // чужое не трогаем: меняется только то, что стало нашим или было им
    let swap = |role: &str, l: &mut LOGFONTW| -> bool {
        let old = from_wide(&l.lfFaceName);
        let Some(new) = Real.get(K::Metrics, role).ok().flatten().and_then(|v| face(&v.1)) else { return false };
        if new == old || !(ours(&new) || ours(&old)) { return false; }
        l.lfFaceName = [0; 32];
        for (d, c) in l.lfFaceName.iter_mut().take(31).zip(new.encode_utf16()) { *d = c; }
        true
    };
    unsafe {
        let mut any = false;
        let mut m: NONCLIENTMETRICSW = std::mem::zeroed();
        m.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
        if SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, m.cbSize, &mut m as *mut _ as _, 0) != 0 {
            for (n, l) in [("CaptionFont", &mut m.lfCaptionFont), ("SmCaptionFont", &mut m.lfSmCaptionFont), ("MenuFont", &mut m.lfMenuFont), ("StatusFont", &mut m.lfStatusFont), ("MessageFont", &mut m.lfMessageFont)] { any |= swap(n, l); }
            if any { SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, m.cbSize, &mut m as *mut _ as _, 0); }
        }
        let mut l: LOGFONTW = std::mem::zeroed();
        let n = std::mem::size_of::<LOGFONTW>() as u32;
        if SystemParametersInfoW(SPI_GETICONTITLELOGFONT, n, &mut l as *mut _ as _, 0) != 0 && swap("IconFont", &mut l) { SystemParametersInfoW(SPI_SETICONTITLELOGFONT, n, &mut l as *mut _ as _, 0); any = true; }
        if any { SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETNONCLIENTMETRICS as usize, 0); }
    }
}

// ------------------------------------------------------------------ файлы шрифта

/// Файлы внутри Mimi вырезаны из переменного шрифта, и все четыре называют себя «Manrope ExtraLight».
/// Для Windows каждому нужны свои имя и жирность. Обычным становится Medium, как в программах Mimi.
fn fonts() -> Option<Vec<(&'static str, Vec<u8>)>> {
    let [medium, semi, bold, extra] = crate::gfx::MANROPE;
    FACES.iter().zip([(medium, 400), (bold, 700), (semi, 600), (extra, 800)]).map(|(f, (src, w))| Some((f.file, rename(src, f.family, f.style, w)?))).collect()
}

/// Высота строки как у Segoe UI (в тысячных кегля): окна рассчитаны на неё, иначе подписи съехали бы вниз
const ASCENT: u32 = 1079;
const DESCENT: u32 = 251;

fn rename(src: &[u8], family: &str, style: &str, weight: u16) -> Option<Vec<u8>> {
    let u16_ = |b: &[u8], o: usize| Some(u16::from_be_bytes(b.get(o..o + 2)?.try_into().ok()?));
    let u32_ = |b: &[u8], o: usize| Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?));
    fn w16(b: &mut [u8], o: usize, v: u16) -> Option<()> { b.get_mut(o..o + 2)?.copy_from_slice(&v.to_be_bytes()); Some(()) }
    let mut tabs: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    for i in 0..u16_(src, 4)? as usize {
        let r = src.get(12 + i * 16..28 + i * 16)?;
        let (o, n) = (u32_(r, 8)? as usize, u32_(r, 12)? as usize);
        let tag: [u8; 4] = r[..4].try_into().ok()?;
        // STAT описывает переменный шрифт, старое имя заменяем целиком
        if &tag != b"STAT" && &tag != b"name" { tabs.push((tag, src.get(o..o.checked_add(n)?)?.to_vec())); }
    }
    let bold = style == "Bold";
    let full = if style == "Regular" { family.to_string() } else { format!("{family} {style}") };
    let kind = family.strip_prefix(FAMILY).map(str::trim_start).filter(|k| !k.is_empty()).unwrap_or(style);
    let ps = format!("{}-{kind}", FAMILY.replace(' ', ""));
    let names: [(u16, String); 11] = [
        (0, "Copyright 2018 The Manrope Project Authors (https://github.com/googlefonts/manrope)".into()), (1, family.into()), (2, style.into()), (3, format!("MimiOS;{ps}")), (4, full), (5, "Version 4.505".into()), (6, ps),
        (13, "This Font Software is licensed under the SIL Open Font License, Version 1.1.".into()), (14, "https://scripts.sil.org/OFL".into()), (16, FAMILY.into()), (17, kind.into()),
    ];
    let (mut rec, mut text) = (Vec::new(), Vec::new());
    for (id, s) in &names {
        let t: Vec<u8> = s.encode_utf16().flat_map(|c| c.to_be_bytes()).collect();
        for v in [3, 1, 0x409, *id, t.len() as u16, text.len() as u16] { rec.extend(v.to_be_bytes()); }
        text.extend(t);
    }
    let mut name: Vec<u8> = [0u16, names.len() as u16, 6 + rec.len() as u16].iter().flat_map(|v| v.to_be_bytes()).collect();
    name.extend(rec);
    name.extend(text);
    tabs.push((*b"name", name));
    tabs.sort_by_key(|t| t.0);

    let upm = u16_(&tabs.iter().find(|t| &t.0 == b"head")?.1, 18)? as u32;
    let (asc, desc) = (((upm * ASCENT + 500) / 1000) as u16, ((upm * DESCENT + 500) / 1000) as u16);
    for (tag, b) in &mut tabs {
        match &tag[..] {
            b"head" => { b.get_mut(8..12)?.fill(0); w16(b, 44, bold as u16)?; }
            b"hhea" => { w16(b, 4, asc)?; w16(b, 6, desc.wrapping_neg())?; w16(b, 8, 0)?; }
            b"OS/2" => {
                w16(b, 4, weight)?;
                let sel = u16_(b, 62)? & !0x61;
                w16(b, 62, sel | if bold { 0x20 } else { 0x40 })?;
                for (o, v) in [(68, asc), (70, desc.wrapping_neg()), (72, 0), (74, asc), (76, desc)] { w16(b, o, v)?; }
            }
            _ => {}
        }
    }

    let sum = |b: &[u8]| b.chunks(4).fold(0u32, |s, c| { let mut w = [0u8; 4]; w[..c.len()].copy_from_slice(c); s.wrapping_add(u32::from_be_bytes(w)) });
    let n = tabs.len() as u16;
    let lg = n.checked_ilog2()? as u16;
    let mut out = src.get(..4)?.to_vec();
    for v in [n, 16 << lg, lg, n * 16 - (16 << lg)] { out.extend(v.to_be_bytes()); }
    let (mut at, mut head) = (12 + 16 * tabs.len(), 0);
    for (tag, b) in &tabs {
        if tag == b"head" { head = at; }
        out.extend(tag);
        for v in [sum(b), at as u32, b.len() as u32] { out.extend(v.to_be_bytes()); }
        at += b.len().next_multiple_of(4);
    }
    for (_, b) in &tabs { out.extend(b); out.resize(out.len().next_multiple_of(4), 0); }
    let adj = 0xB1B0_AFBAu32.wrapping_sub(sum(&out));
    out.get_mut(head + 8..head + 12)?.copy_from_slice(&adj.to_be_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// реестр понарошку; fail_at — какая по счёту запись не пройдёт, dead — и все после неё тоже
    #[derive(Default, Clone)]
    struct Fake { m: BTreeMap<(K, String), Val>, n: usize, fail_at: usize, dead: bool }

    fn logfont(name: &str) -> Val { let mut b = vec![0u8; 92]; b[0] = 244; b[17] = 1; b[91] = 7; for (i, c) in name.encode_utf16().chain([0]).enumerate() { b[28 + i * 2..30 + i * 2].copy_from_slice(&c.to_le_bytes()); } (REG_BINARY, b) }

    impl Fake {
        fn windows() -> Fake {
            let mut f = Fake::default();
            for (n, file) in [("Segoe UI (TrueType)", "segoeui.ttf"), ("Segoe UI Bold (TrueType)", "segoeuib.ttf"), ("Segoe UI Emoji (TrueType)", "seguiemj.ttf"), ("Manrope (TrueType)", "свой.ttf")] { f.m.insert((K::Fonts, n.into()), sz(file)); }
            f.m.insert((K::Link, "Segoe UI".into()), (REG_MULTI_SZ, "TAHOMA.TTF,Tahoma\0SEGUISYM.TTF,Segoe UI Symbol\0\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect()));
            for n in ROLES { f.m.insert((K::Metrics, n.into()), logfont("Segoe UI")); }
            f.m.insert((K::Metrics, "SmCaptionFont".into()), logfont("Segoe UI Semibold"));
            f
        }
        fn write(&mut self) -> bool { self.n += 1; self.fail_at == 0 || if self.dead { self.n < self.fail_at } else { self.n != self.fail_at } }
        fn font(&self, role: &str) -> String { face(&self.m[&(K::Metrics, role.into())].1).unwrap() }
        fn choose(&mut self, role: &str, name: &str) { self.m.insert((K::Metrics, role.into()), logfont(name)); }
        /// записи Windows и человека для всего компьютера целы, что бы ни случилось
        fn intact(&self, was: &Fake) -> bool { was.m.iter().filter(|e| matches!(e.0.0, K::Fonts | K::Link)).all(|(k, v)| self.m.get(k) == Some(v)) }
    }

    impl Reg for Fake {
        fn get(&self, k: K, n: &str) -> Result<Option<Val>, ()> { Ok(self.m.get(&(k, n.to_string())).cloned()) }
        fn set(&mut self, k: K, n: &str, v: &Val) -> bool { if !self.write() { return false; } self.m.insert((k, n.into()), v.clone()); true }
        fn del(&mut self, k: K, n: &str) -> bool { if !self.write() { return false; } self.m.remove(&(k, n.to_string())); true }
    }

    #[test]
    fn there_and_back() {
        let was = Fake::windows();
        let mut r = was.clone();
        assert_eq!(turn_on(&mut r, || true), Ok(()));
        assert!(recorded(&r) && r.intact(&was));
        assert_eq!(r.m[&(K::Fonts, "Mimi Manrope Bold (TrueType)".into())], sz("MimiManrope-Bold.ttf"));
        let l = String::from_utf16(&words(&r.m[&(K::Link, "Mimi Manrope".into())].1)).unwrap();
        assert_eq!(l, "SEGOEUI.TTF,Segoe UI\0TAHOMA.TTF,Tahoma\0SEGUISYM.TTF,Segoe UI Symbol\0\0");
        // у жирного своих запасных в этой Windows нет: список всё равно закрыт двумя нулями
        assert!(words(&r.m[&(K::Link, "Mimi Manrope Bold".into())].1).ends_with(&[0, 0]));
        let on = r.m.clone();
        assert_eq!(turn_on(&mut r, || true), Ok(()));
        assert_eq!(r.m, on);
        assert_eq!(turn_off(&mut r), Ok(()));
        assert_eq!(r.m, was.m);
        assert_eq!(turn_off(&mut r), Ok(()));
        assert_eq!(turn_on(&mut r, || false), Err(Fail::Files));
        assert_eq!(r.m, was.m);
    }

    #[test]
    fn broken_midway() {
        let was = Fake::windows();
        let mut full = was.clone();
        assert!(turn_on(&mut full, || true).is_ok());
        for at in 1..=full.n {
            // одна запись не прошла: всё убирается само
            let mut r = Fake { fail_at: at, ..was.clone() };
            assert_eq!(turn_on(&mut r, || true), Err(Fail::Write));
            assert_eq!(r.m, was.m, "сбой на записи {at}");
            // процесс убили: шрифт не считается включённым, а выключение и новое включение работают
            for again in [false, true] {
                let mut r = Fake { fail_at: at, dead: true, ..was.clone() };
                let _ = turn_on(&mut r, || true);
                assert!(!recorded(&r) && r.intact(&was), "обрыв на записи {at}");
                r.fail_at = 0;
                if again { assert!(turn_on(&mut r, || true).is_ok()); assert_eq!(r.m, full.m); }
                assert_eq!(turn_off(&mut r), Ok(()));
                assert_eq!(r.m, was.m, "обрыв на записи {at}");
            }
        }
        // прерванное выключение остаётся «включённым» и доводится до конца вторым разом
        full.n = 0;
        let mut probe = full.clone();
        assert!(turn_off(&mut probe).is_ok());
        for at in 1..=probe.n {
            let mut r = Fake { fail_at: at, dead: true, ..full.clone() };
            assert_eq!(turn_off(&mut r), Err(Fail::Restore));
            assert!(recorded(&r) && r.intact(&was));
            r.fail_at = 0;
            assert_eq!(turn_off(&mut r), Ok(()));
            assert_eq!(r.m, was.m);
        }
    }

    #[test]
    fn window_fonts() {
        let was = Fake::windows();
        let mut r = was.clone();
        assert!(metrics_on(&mut r));
        assert_eq!((r.font("MenuFont").as_str(), r.font("SmCaptionFont").as_str()), ("Mimi Manrope", "Mimi Manrope SemiBold"));
        let b = &r.m[&(K::Metrics, "MenuFont".into())].1;
        assert_eq!((b[0], b[17], b.len()), (244, 1, 92));
        let (on, n) = (r.m.clone(), r.n);
        assert!(metrics_on(&mut r));
        assert_eq!((&r.m, r.n), (&on, n));
        // тема вернула шрифт Windows: ставим снова, прежний помним тот же
        r.choose("MenuFont", "Segoe UI");
        assert!(metrics_on(&mut r));
        assert_eq!(r.m, on);
        assert!(metrics_off(&mut r));
        assert_eq!(r.m, was.m);
        // выключать нечего: в реестр не пишем
        let n = r.n;
        assert!(metrics_off(&mut r));
        assert_eq!((&r.m, r.n), (&was.m, n));
        assert!(reface(&[0; 40], FAMILY).is_none());
    }

    #[test]
    fn own_choice_stays() {
        let mut r = Fake::windows();
        r.choose("StatusFont", "Arial");
        metrics_on(&mut r);
        assert_eq!(r.font("StatusFont"), FAMILY);
        // выбран после включения: не меняет его ни запуск оболочки, ни выключение
        r.choose("IconFont", "Verdana");
        for _ in 0..2 { assert!(metrics_on(&mut r)); assert_eq!(r.font("IconFont"), "Verdana"); }
        // тема сбросила и то, что до включения было своим
        r.choose("StatusFont", "Segoe UI");
        metrics_on(&mut r);
        assert_eq!(r.font("StatusFont"), FAMILY);
        // масштаб экрана сменился: новый размер остаётся
        r.m.get_mut(&(K::Metrics, "MenuFont".into())).unwrap().1[0] = 238;
        metrics_off(&mut r);
        assert_eq!((r.font("IconFont").as_str(), r.font("StatusFont").as_str(), r.font("MenuFont").as_str()), ("Verdana", "Arial", "Segoe UI"));
        assert_eq!(r.m[&(K::Metrics, "MenuFont".into())].1[0], 238);
        assert!(!r.m.keys().any(|k| k.0 == K::User));
    }

    /// «Сбросить настройки Mimi» с флешки стирает прежние шрифты, а сами окна остаются с нашим
    #[test]
    fn lost_user_backup() {
        for spoiled in [false, true] {
            let mut r = Fake::windows();
            metrics_on(&mut r);
            for n in ROLES { if spoiled { r.m.insert((K::User, kept(n)), (REG_BINARY, vec![1, 2, 3])); } else { r.m.remove(&(K::User, kept(n))); } }
            // оболочка запустилась, а на одном из шрифтов ещё и сменилась тема
            r.choose("MenuFont", "Segoe UI");
            assert!(metrics_on(&mut r));
            assert!(metrics_off(&mut r));
            for n in ROLES { assert_eq!(r.font(n), if n == "SmCaptionFont" { "Segoe UI Semibold" } else { "Segoe UI" }, "{n}"); }
            assert!(!r.m.keys().any(|k| k.0 == K::User));
        }
    }

    #[test]
    fn window_fonts_broken_midway() {
        let was = Fake::windows();
        let mut full = was.clone();
        assert!(metrics_on(&mut full));
        for at in 1..=full.n {
            for (dead, again) in [(false, false), (true, false), (true, true)] {
                let mut r = Fake { fail_at: at, dead, ..was.clone() };
                assert!(!metrics_on(&mut r));
                r.fail_at = 0;
                if again { assert!(metrics_on(&mut r)); assert_eq!(r.m, full.m); }
                assert!(metrics_off(&mut r));
                assert_eq!(r.m, was.m, "обрыв на записи {at}");
            }
        }
        full.n = 0;
        let mut probe = full.clone();
        assert!(metrics_off(&mut probe));
        for at in 1..=probe.n {
            let mut r = Fake { fail_at: at, dead: true, ..full.clone() };
            assert!(!metrics_off(&mut r));
            r.fail_at = 0;
            assert!(metrics_off(&mut r));
            assert_eq!(r.m, was.m);
        }
    }

    #[test]
    fn files_land_whole() {
        let d = std::env::temp_dir().join(format!("mimi_fontdir_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // от прошлого раза остались недописанный файл и половина шрифта
        std::fs::write(d.join("MimiManrope-Bold.ttf.new"), "x").unwrap();
        std::fs::write(d.join("MimiManrope-Regular.ttf"), "x").unwrap();
        assert!(install(&d));
        for (n, b) in fonts().unwrap() { assert!(std::fs::read(d.join(n)).unwrap() == b); }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), FACES.len());
        // чужая программа держит файл: не вышло, но мусора нет
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::write(d.join("MimiManrope-Regular.ttf"), "x").unwrap();
        let hold = std::fs::OpenOptions::new().read(true).share_mode(1).open(d.join("MimiManrope-Regular.ttf")).unwrap();
        assert!(!install(&d));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), FACES.len());
        drop(hold);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Windows понимает файлы: шрифт виден только этому процессу (FR_PRIVATE), в систему ничего не ставится
    #[test]
    fn windows_reads_them() {
        let dir = std::env::temp_dir().join(format!("mimi_fonts_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = fonts().unwrap().into_iter().map(|(n, d)| { let p = dir.join(n); std::fs::write(&p, d).unwrap(); p }).collect();
        for p in &files { assert_eq!(unsafe { AddFontResourceExW(wide(&p.to_string_lossy()).as_ptr(), FR_PRIVATE, std::ptr::null()) }, 1, "{p:?}"); }
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let font = |face: &str, w: i32, h: i32| CreateFontW(-h, 0, 0, 0, w, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide(face).as_ptr());
            for (face, w, real) in [("Mimi Manrope", 400, 400), ("Mimi Manrope", 700, 700), ("Mimi Manrope SemiBold", 400, 600), ("Mimi Manrope ExtraBold", 400, 800)] {
                let f = font(face, w, 12);
                SelectObject(dc, f);
                let mut b = [0u16; 64];
                GetTextFaceW(dc, 64, b.as_mut_ptr());
                let mut tm: TEXTMETRICW = std::mem::zeroed();
                GetTextMetricsW(dc, &mut tm);
                assert_eq!((from_wide(&b).as_str(), tm.tmWeight), (face, real));
                let t = wide("Съешь ещё этих мягких булок №1 — Ёж");
                let mut g = vec![0u16; t.len() - 1];
                GetGlyphIndicesW(dc, t.as_ptr(), g.len() as i32, g.as_mut_ptr(), GGI_MARK_NONEXISTING_GLYPHS);
                assert!(g.iter().all(|x| *x != 0xFFFF && *x != 0), "{face}: нет кириллицы");
                DeleteObject(f);
            }
            if let Ok(out) = std::env::var("MIMI_SHOTS") {
                let (w, h) = (900i32, 420i32);
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
                let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
                SelectObject(dc, CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0));
                std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize).fill(255);
                let mut y = 14;
                for (face, wt) in [("Segoe UI", 400), ("Mimi Manrope", 400), ("Segoe UI", 700), ("Mimi Manrope", 700), ("Segoe UI Semibold", 400), ("Mimi Manrope SemiBold", 400), ("Mimi Manrope ExtraBold", 400)] {
                    for (x, px) in [(14, 12), (430, 16)] {
                        SelectObject(dc, font(face, wt, px));
                        let t = wide("Файл  Правка  Вид  Сохранить как… Ёжик №5 Öl 123");
                        let mut s: SIZE = std::mem::zeroed();
                        GetTextExtentPoint32W(dc, t.as_ptr(), t.len() as i32 - 1, &mut s);
                        println!("{face} {wt} {px}px: {}×{}", s.cx, s.cy);
                        TextOutW(dc, x, y, t.as_ptr(), t.len() as i32 - 1);
                    }
                    y += 54;
                }
                GdiFlush();
                let mut pm = tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
                for (o, i) in pm.data_mut().chunks_exact_mut(4).zip(std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).chunks_exact(4)) { o.copy_from_slice(&[i[2], i[1], i[0], 255]); }
                pm.save_png(format!("{out}/system_font.png")).unwrap();
            }
            DeleteDC(dc);
            for p in &files { RemoveFontResourceExW(wide(&p.to_string_lossy()).as_ptr(), FR_PRIVATE, std::ptr::null()); }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn odd_font() {
        assert!(rename(&[0; 5], "a", "Regular", 400).is_none());
        let src = crate::gfx::MANROPE[0];
        for n in [12, 100, 300, 5000] { assert!(rename(&src[..n], "a", "Regular", 400).is_none()); }
    }
}
