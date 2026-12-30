//! Наборы оформления: обои, цвет, тема, звуки, курсоры и наряд Mimi одним щелчком.
//!
//! Свои наборы лежат в %LOCALAPPDATA%\MimiOS\packs: `<id>.txt` с настройками и `<id>.jpg` с обоями.
//! Файл .mimipack — тот же текст, пустая строка и картинка. Он приходит от чужих людей, поэтому разбирает его и
//! пересохраняет картинку отдельный процесс с обычными правами (`Mimi.exe --looks import`), а не окно настроек.

use super::*;
use crate::gfx::Rgba;
use crate::look::Mode;
use std::path::Path;

const HEAD_MAX: usize = 4096;
const IMAGE_MAX: usize = 24 << 20;
/// больше 8K обоев не бывает; дальше начинаются картинки-бомбы
const SIDE_MAX: u32 = 8192;
const AREA_MAX: u64 = 34_000_000;
const OWN_MAX: usize = 60;

#[derive(Clone, PartialEq, Debug)]
pub struct Pack { pub name: String, /** None — цвет от обоев */ pub accent: Option<Rgba>, pub theme: Mode, pub voice: bool, /** системные звуки её голосом */ pub system: bool, pub paws: bool, /** пусто — наряд не трогать */ pub wear: String }

#[derive(Clone)]
pub(super) struct Card { pub id: String, pub pack: Pack, pub wall: String, pub own: bool, dot: Option<Rgba> }

/// готовые наборы: имя, номер картинки, цвет из `look::SWATCHES`, тема, голос вместе с системными звуками, лапки, наряд
const READY: [(&str, u8, Option<usize>, Mode, bool, bool, &str); 6] = [
    ("Лепестки", 1, None, Mode::Auto, true, true, "flower"),
    ("Ясное небо", 3, Some(5), Mode::Light, true, false, ""),
    ("Звёздная пыль", 2, Some(0), Mode::Dark, true, true, "star"),
    ("Тихий день", 6, Some(0), Mode::Light, false, true, ""),
    ("Янтарный вечер", 7, Some(2), Mode::Dark, true, true, ""),
    ("Полёт", 5, Some(1), Mode::Auto, false, false, ""),
];

fn ready() -> Vec<Card> {
    let d = windir().join(r"Web\Wallpaper\MimiOS");
    READY.iter().map(|r| Card {
        id: format!("ready{}", r.1), wall: d.join(format!("astolfo_{}.jpg", r.1)).to_string_lossy().to_string(), own: false, dot: None,
        pack: Pack { name: r.0.into(), accent: r.2.and_then(|i| look::SWATCHES.get(i)).map(|s| s.1), theme: r.3, voice: r.4, system: r.4, paws: r.5, wear: r.6.into() },
    }).collect()
}

fn dir() -> Option<PathBuf> { std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"MimiOS\packs")) }
fn is_id(s: &str) -> bool { s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }

/// все наборы: готовые, за ними свои
pub(super) fn all() -> Vec<Card> {
    let mut v: Vec<Card> = ready().into_iter().filter(|c| file_exists(&c.wall)).collect();
    if let Some(d) = dir() {
        if flag("Lanos", false) { v.extend(Some(lanos_card(&d)).filter(|c| file_exists(&c.wall))); }
        v.extend(own(&d));
    }
    v
}

fn lanos_card(d: &Path) -> Card {
    Card { id: "lanos".into(), wall: d.join("lanos.jpg").to_string_lossy().to_string(), own: false, dot: None,
        pack: Pack { name: "Ланос 2011".into(), accent: Some(lanos::CHERRY), theme: Mode::Dark, voice: true, system: true, paws: false, wear: String::new() } }
}

/// открыть секретный набор и сразу надеть. Звать не из потока окна
pub fn lanos() -> String {
    let Some(d) = dir().filter(|_| ask(&["lanos"]) == 0) else { return "Не завёлся. Попробуй ещё раз.".into() };
    set_flag("Lanos", true);
    let copy = if cached(&current_wallpaper()) && ask(&["keep"]) == 0 { copy_of(&d) } else { None };
    wear_on(&lanos_card(&d), copy)
}

fn draw_lanos(d: &Path) -> Result<(), Bad> {
    std::fs::create_dir_all(d).map_err(|_| Bad::Disk)?;
    let png = lanos::draw(2.0).pm.encode_png().map_err(|_| Bad::Image)?;
    std::fs::write(d.join("lanos.jpg"), redraw_jpg(&png)?).map_err(|_| Bad::Disk)
}

fn own(d: &Path) -> Vec<Card> {
    let Ok(rd) = std::fs::read_dir(d) else { return Vec::new() };
    let mut v: Vec<(std::time::SystemTime, Card)> = rd.flatten().filter_map(|e| {
        let n = e.file_name().to_string_lossy().to_string();
        let id = n.strip_suffix(".txt").filter(|i| is_id(i))?;
        let wall = d.join(format!("{id}.jpg"));
        if !wall.is_file() { return None; }
        let (pack, _) = head(&read_up_to(&e.path(), HEAD_MAX).ok()?).ok()?;
        Some((e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), Card { id: id.into(), pack, wall: wall.to_string_lossy().to_string(), own: true, dot: None }))
    }).take(OWN_MAX).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
    v.into_iter().map(|c| c.1).collect()
}

// ------------------------------------------------------------------ файл набора

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Jpg, Png }

/// что пошло не так; номер — код выхода `--looks`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bad { Foreign = 2, Newer = 3, Broken = 4, Large = 5, Image = 6, Disk = 7, Many = 8 }

fn said(code: u32) -> &'static str {
    match code {
        2 => "Это не набор MimiOS.",
        3 => "Набор сделан в более новой MimiOS: сначала обновитесь.",
        4 => "Файл набора повреждён.",
        5 => "Картинка обоев слишком большая.",
        6 => "Картинка обоев не открылась.",
        7 => "Не получилось записать файл.",
        8 => "Своих наборов уже много. Удалите лишние.",
        _ => "Не получилось. Попробуйте ещё раз.",
    }
}

/// имя для показа: без управляющих и невидимых знаков, которые переворачивают или прячут текст
pub fn clean_name(s: &str) -> String {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    s.chars().filter(|c| !hidden(*c)).take(40).collect::<String>().trim().to_string()
}

fn text(p: &Pack, image: usize) -> String {
    let snd = |on: bool| if on { "mimi" } else { "off" };
    let mut s = format!("MIMIPACK 1\nname: {}\naccent: {}\ntheme: {}\nsounds: {}\nsystem: {}\ncursor: {}\n", clean_name(&p.name), p.accent.map(|c| format!("#{}", look::to_hex(c))).unwrap_or_else(|| "wall".into()),
        match p.theme { Mode::Auto => "auto", Mode::Light => "light", Mode::Dark => "dark" }, snd(p.voice), snd(p.system), if p.paws { "paws" } else { "windows" });
    if !p.wear.is_empty() { s += &format!("wear: {}\n", p.wear); }
    s + &format!("image: jpg {image}\n\n")
}

/// заголовок набора и то, что он обещает о картинке
fn head(b: &[u8]) -> Result<(Pack, (Kind, usize)), Bad> {
    if !b.starts_with(b"MIMIPACK ") { return Err(Bad::Foreign); }
    let t = std::str::from_utf8(b).map_err(|_| Bad::Broken)?;
    let mut lines = t.lines();
    match lines.next().and_then(|l| l[9..].trim().parse::<u32>().ok()) { Some(1) => {} Some(n) if n > 1 => return Err(Bad::Newer), _ => return Err(Bad::Broken) }
    let mut p = Pack { name: String::new(), accent: None, theme: Mode::Auto, voice: true, system: true, paws: false, wear: String::new() };
    let (mut image, mut system) = (None, None);
    let snd = |v: &str| match v { "mimi" => Ok(true), "off" => Ok(false), _ => Err(Bad::Broken) };
    let mut seen: Vec<&str> = Vec::new();
    for l in lines.take_while(|l| !l.is_empty()) {
        let (k, v) = l.split_once(": ").ok_or(Bad::Broken)?;
        if seen.contains(&k) { return Err(Bad::Broken); }
        seen.push(k);
        match (k, v) {
            ("name", _) => p.name = clean_name(v),
            ("accent", "wall") => p.accent = None,
            ("accent", _) => p.accent = Some(v.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(look::hex).ok_or(Bad::Broken)?),
            ("theme", _) => p.theme = match v { "auto" => Mode::Auto, "light" => Mode::Light, "dark" => Mode::Dark, _ => return Err(Bad::Broken) },
            ("sounds", _) => p.voice = snd(v)?,
            ("system", _) => system = Some(snd(v)?),
            ("cursor", _) => p.paws = match v { "paws" => true, "windows" => false, _ => return Err(Bad::Broken) },
            ("wear", _) => if v.len() <= 24 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') { p.wear = v.into() } else { return Err(Bad::Broken) },
            ("image", _) => {
                let (kind, n) = v.split_once(' ').ok_or(Bad::Broken)?;
                let kind = match kind { "jpg" => Kind::Jpg, "png" => Kind::Png, _ => return Err(Bad::Image) };
                let n: usize = if n.bytes().all(|b| b.is_ascii_digit()) { n.parse().map_err(|_| Bad::Large)? } else { return Err(Bad::Broken) };
                if n > IMAGE_MAX { return Err(Bad::Large); }
                image = Some((kind, n));
            }
            // незнакомое поле из будущей версии не мешает
            _ => {}
        }
    }
    if p.name.is_empty() { p.name = "Без названия".into(); }
    // строки нет — системные звуки идут за голосом
    p.system = system.unwrap_or(p.voice);
    Ok((p, image.ok_or(Bad::Broken)?))
}

/// разобрать .mimipack целиком: длина сходится до байта, картинка — то, чем назвалась, и разумного размера
pub fn parse(b: &[u8]) -> Result<(Pack, Kind, &[u8]), Bad> {
    if !b.starts_with(b"MIMIPACK ") { return Err(Bad::Foreign); }
    let end = b[..b.len().min(HEAD_MAX)].windows(2).position(|w| w == b"\n\n").ok_or(Bad::Broken)? + 2;
    let (pack, (kind, n)) = head(&b[..end])?;
    let img = &b[end..];
    if img.len() != n { return Err(Bad::Broken); }
    check(img, Some(kind))?;
    Ok((pack, kind, img))
}

/// вид и размер картинки по её первым байтам, до распаковки
fn check(b: &[u8], want: Option<Kind>) -> Result<Kind, Bad> {
    let (kind, w, h) = size(b).ok_or(Bad::Image)?;
    if want.is_some_and(|k| k != kind) || w < 16 || h < 16 { return Err(Bad::Image); }
    if w > SIDE_MAX || h > SIDE_MAX || w as u64 * h as u64 > AREA_MAX { return Err(Bad::Large); }
    Ok(kind)
}

fn size(b: &[u8]) -> Option<(Kind, u32, u32)> {
    let be32 = |i: usize| b.get(i..i + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
    let be16 = |i: usize| b.get(i..i + 2).map(|s| u16::from_be_bytes([s[0], s[1]]) as usize);
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return if be32(8)? == 13 && b.get(12..16)? == b"IHDR" { Some((Kind::Png, be32(16)?, be32(20)?)) } else { None };
    }
    if !b.starts_with(&[0xFF, 0xD8, 0xFF]) { return None; }
    let mut i = 2;
    loop {
        if *b.get(i)? != 0xFF { return None; }
        let m = *b.get(i + 1)?;
        match m {
            0xFF => { i += 1; continue; }
            0x01 | 0xD0..=0xD7 => { i += 2; continue; }
            0xC0..=0xCF if !matches!(m, 0xC4 | 0xC8 | 0xCC) => return Some((Kind::Jpg, be16(i + 7)? as u32, be16(i + 5)? as u32)),
            // начались данные, а размера всё нет
            0x00 | 0xD8..=0xDA => return None,
            _ => {}
        }
        let n = be16(i + 2)?;
        if n < 2 { return None; }
        i += 2 + n;
    }
}

fn read_up_to(p: &Path, max: usize) -> Result<Vec<u8>, Bad> {
    use std::io::Read;
    let f = std::fs::File::open(p).map_err(|_| Bad::Disk)?;
    if !f.metadata().map(|m| m.is_file()).unwrap_or(false) { return Err(Bad::Foreign); }
    let mut b = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut b).map_err(|_| Bad::Disk)?;
    if b.len() > max { Err(Bad::Large) } else { Ok(b) }
}

/// распаковать картинку и сохранить заново в JPEG не больше 4K: в набор попадают только пиксели,
/// без места съёмки и прочих данных из исходного файла
fn redraw_jpg(b: &[u8]) -> Result<Vec<u8>, Bad> {
    let kind = check(b, None)?;
    pixels(b, kind).map_err(|e| { log(&format!("pack image: {e}")); Bad::Image })
}

fn pixels(b: &[u8], kind: Kind) -> windows::core::Result<Vec<u8>> {
    use windows::Graphics::Imaging::*;
    use windows::Storage::Streams::*;
    let st = InMemoryRandomAccessStream::new()?;
    let w = DataWriter::CreateDataWriter(&st)?;
    w.WriteBytes(b)?;
    w.StoreAsync()?.get()?;
    w.FlushAsync()?.get()?;
    st.Seek(0)?;
    // распаковщик назван явно: другим форматам, которые знает Windows, сюда хода нет
    let dec = BitmapDecoder::CreateWithIdAsync(match kind { Kind::Jpg => BitmapDecoder::JpegDecoderId()?, Kind::Png => BitmapDecoder::PngDecoderId()? }, &st)?.get()?;
    let (iw, ih) = (dec.PixelWidth()?, dec.PixelHeight()?);
    if iw > SIDE_MAX || ih > SIDE_MAX || iw as u64 * ih as u64 > AREA_MAX { return Err(windows::Win32::Foundation::E_INVALIDARG.into()); }
    let k = (3840.0 / iw.max(ih) as f32).min(1.0);
    let (ow, oh) = (((iw as f32 * k).round() as u32).max(1), ((ih as f32 * k).round() as u32).max(1));
    let t = BitmapTransform::new()?;
    t.SetScaledWidth(ow)?;
    t.SetScaledHeight(oh)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    let px = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied, &t, ExifOrientationMode::IgnoreExifOrientation, ColorManagementMode::ColorManageToSRgb)?.get()?.DetachPixelData()?;
    let out = InMemoryRandomAccessStream::new()?;
    let set = BitmapPropertySet::new()?;
    set.Insert(&windows::core::HSTRING::from("ImageQuality"), &BitmapTypedValue::Create(&windows::Foundation::PropertyValue::CreateSingle(0.94)?, windows::Foundation::PropertyType::Single)?)?;
    let enc = BitmapEncoder::CreateWithEncodingOptionsAsync(BitmapEncoder::JpegEncoderId()?, &out, &set)?.get()?;
    enc.SetPixelData(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore, ow, oh, 96.0, 96.0, &px)?;
    enc.FlushAsync()?.get()?;
    let n = out.Size()? as u32;
    let r = DataReader::CreateDataReader(&out.GetInputStreamAt(0)?)?;
    r.LoadAsync(n)?.get()?;
    let mut v = vec![0u8; n as usize];
    r.ReadBytes(&mut v)?;
    Ok(v)
}

/// новый свой набор; имя файла придумываем сами
fn store(d: &Path, p: &Pack, jpg: &[u8]) -> Result<String, Bad> {
    std::fs::create_dir_all(d).map_err(|_| Bad::Disk)?;
    if own(d).len() >= OWN_MAX { return Err(Bad::Many); }
    let id = format!("{:08x}{:08x}", rand_u32(), crate::shell::remind::now_unix() as u32);
    let img = d.join(format!("{id}.jpg"));
    let r = std::fs::write(&img, jpg).and_then(|_| std::fs::write(d.join(format!("{id}.txt")), text(p, jpg.len())));
    if r.is_err() { let _ = std::fs::remove_file(&img); return Err(Bad::Disk); }
    Ok(id)
}

fn import(d: &Path, file: &Path) -> Result<String, Bad> {
    let b = read_up_to(file, HEAD_MAX + IMAGE_MAX)?;
    let (pack, _, img) = parse(&b)?;
    store(d, &pack, &redraw_jpg(img)?)
}

fn export(d: &Path, id: &str, to: &Path) -> Result<(), Bad> {
    if !is_id(id) { return Err(Bad::Foreign); }
    let (pack, _) = head(&read_up_to(&d.join(format!("{id}.txt")), HEAD_MAX)?)?;
    let img = read_up_to(&d.join(format!("{id}.jpg")), IMAGE_MAX)?;
    std::fs::write(to, [text(&pack, img.len()).as_bytes(), &img].concat()).map_err(|_| Bad::Disk)
}

/// убрать набор. Его картинку, если она сейчас на рабочем столе или нужна для возврата, оставить до следующей уборки
fn delete(d: &Path, id: &str, keep: &[String]) -> Result<(), Bad> {
    if !is_id(id) { return Err(Bad::Foreign); }
    std::fs::remove_file(d.join(format!("{id}.txt"))).map_err(|_| Bad::Disk)?;
    for e in std::fs::read_dir(d).map_err(|_| Bad::Disk)?.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let Some(i) = n.strip_suffix(".jpg").filter(|i| is_id(i)) else { continue };
        let used = keep.iter().any(|k| k.eq_ignore_ascii_case(&e.path().to_string_lossy()));
        if !used && !d.join(format!("{i}.txt")).exists() { let _ = std::fs::remove_file(e.path()); }
    }
    Ok(())
}

/// нынешнее оформление как набор
fn save(d: &Path, name: &str) -> Result<String, Bad> {
    let wall = PathBuf::from(current_wallpaper());
    let b = read_up_to(&wall, 64 << 20).map_err(|e| if e == Bad::Large { e } else { Bad::Image })?;
    // BMP и WebP Windows открывает сама: берём их через миниатюру во весь экран
    let jpg = match check(&b, None) {
        Ok(_) => redraw_jpg(&b)?,
        Err(Bad::Large) => return Err(Bad::Large),
        Err(_) => redraw_jpg(&persona::load_any(&wall, 2560).and_then(|p| p.encode_png().ok()).ok_or(Bad::Image)?)?,
    };
    let now = Snap::now(&current_wallpaper());
    store(d, &Pack { name: clean_name(name), accent: if now.custom { look::hex(&now.accent) } else { None }, theme: now.theme, voice: now.voice, system: now.scheme, paws: now.paws, wear: now.wear }, &jpg)
}

/// Показ слайдов и обои из других программ Windows хранит у себя под одним и тем же именем: как только встанут новые,
/// прежняя картинка пропадёт, хотя файл останется
fn cached(wall: &str) -> bool {
    let w = wall.to_lowercase();
    w.contains(r"\themes\cachedfiles\") || w.rsplit('\\').next().is_some_and(|n| n.starts_with("transcoded"))
}

/// прежних обоев уже не показать
fn gone(wall: &str) -> bool { !wall.is_empty() && (cached(wall) || !file_exists(wall)) }

const COPIES: [&str; 2] = ["before.jpg", "before.png"];

/// отложить такую картинку, чтобы было что вернуть
fn keep(d: &Path, wall: &Path) -> Result<(), Bad> {
    let b = read_up_to(wall, 64 << 20)?;
    let name = COPIES[match size(&b).ok_or(Bad::Image)?.0 { Kind::Jpg => 0, Kind::Png => 1 }];
    std::fs::create_dir_all(d).map_err(|_| Bad::Disk)?;
    for n in COPIES { let _ = std::fs::remove_file(d.join(n)); }
    std::fs::write(d.join(name), &b).map_err(|_| Bad::Disk)
}

fn copy_of(d: &Path) -> Option<String> { COPIES.iter().map(|n| d.join(n)).find(|p| p.is_file()).map(|p| p.to_string_lossy().to_string()) }

/// `Mimi.exe --looks …`: вся работа с файлами, с обычными правами. Возвращает код выхода
pub fn helper(args: &[String]) -> i32 {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    // по одному: два процесса сразу могли бы дважды дописать один файл
    unsafe {
        use windows_sys::Win32::System::Threading::*;
        let m = CreateMutexW(std::ptr::null(), 0, wide(r"Local\MimiLooks").as_ptr());
        if !m.is_null() { WaitForSingleObject(m, 15_000); }
    }
    let a = |i: usize| args.get(i).map(|s| s.as_str()).unwrap_or("");
    if a(0) == "skin" { return crate::sys::apptheme::sync() as i32; }
    let Some(d) = dir() else { return Bad::Disk as i32 };
    let r = match a(0) {
        "save" => save(&d, a(1)).map(|_| ()),
        "import" => import(&d, Path::new(a(1))).map(|_| ()),
        "export" => export(&d, a(1), Path::new(a(2))),
        "delete" => delete(&d, a(1), &[current_wallpaper(), before().map(|b| b.snap.wall).unwrap_or_default()]),
        "lanos" => draw_lanos(&d),
        "keep" => keep(&d, Path::new(&current_wallpaper())),
        _ => return 1,
    };
    match r { Ok(()) => 0, Err(e) => e as i32 }
}

/// выполнить `--looks` и дождаться; звать не из потока окна
pub fn ask(args: &[&str]) -> u32 {
    use windows_sys::Win32::System::Threading::*;
    let exe = mimi_exe();
    let mut line = vec!["--looks"];
    line.extend(args);
    if !is_admin() {
        return std::process::Command::new(exe).args(&line).status().ok().and_then(|s| s.code()).map(|c| c as u32).unwrap_or(1);
    }
    let line = line.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ");
    let Some(h) = spawn_user(&exe.to_string_lossy(), &line, None, false) else { return 1 };
    let mut code = 1;
    unsafe {
        if WaitForSingleObject(h, 90_000) == WAIT_OBJECT_0 { GetExitCodeProcess(h, &mut code); } else { TerminateProcess(h, 1); }
        CloseHandle(h);
    }
    code
}

// ------------------------------------------------------------------ применить и вернуть

/// всё, что меняет набор, как оно есть сейчас
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Snap { wall: String, custom: bool, accent: String, theme: Mode, voice: bool, scheme: bool, paws: bool, wear: String, rotate: bool }

impl Snap {
    pub(super) fn now(wall: &str) -> Snap {
        Snap {
            wall: wall.into(), custom: !look::from_wallpaper(), accent: setting("AccentCustom").unwrap_or_default(), theme: look::mode(), voice: flag("Voice", true),
            scheme: crate::sounds::scheme_on(), paws: crate::sys::cursors::active(), wear: setting("PetWear").unwrap_or_default(), rotate: flag("WallRotate", false),
        }
    }
    fn text(&self) -> String {
        let b = |v: bool| if v { "1" } else { "0" };
        let t = match self.theme { Mode::Auto => "auto", Mode::Light => "light", Mode::Dark => "dark" };
        [self.wall.as_str(), b(self.custom), &self.accent, t, b(self.voice), b(self.scheme), b(self.paws), &self.wear, b(self.rotate)].join("|")
    }
    fn parse(s: &str) -> Option<Snap> {
        let v: Vec<&str> = s.split('|').collect();
        let [wall, custom, accent, theme, voice, scheme, paws, wear, rotate] = v[..] else { return None };
        Some(Snap {
            wall: wall.into(), custom: custom == "1", accent: accent.into(), theme: match theme { "light" => Mode::Light, "dark" => Mode::Dark, _ => Mode::Auto },
            voice: voice == "1", scheme: scheme == "1", paws: paws == "1", wear: wear.into(), rotate: rotate == "1",
        })
    }
    /// стоит ли сейчас этот набор; наряд не в счёт: он мог ещё не открыться
    fn is(&self, c: &Card) -> bool {
        let p = &c.pack;
        self.wall.eq_ignore_ascii_case(&c.wall) && self.custom == p.accent.is_some() && p.accent.is_none_or(|a| look::to_hex(a) == self.accent)
            && (self.theme, self.voice, self.scheme, self.paws) == (p.theme, p.voice, p.system, p.paws)
    }
    /// привести систему к этому виду, трогая только отличия
    fn apply(&self) {
        let was = Snap::now(&current_wallpaper());
        if was.rotate != self.rotate { set_flag("WallRotate", self.rotate); crate::shell::mark_rotated(); }
        if self.custom { if let Some(c) = look::hex(&self.accent) { if !was.custom || was.accent != self.accent { look::set_custom(c); } } } else if was.custom { look::set_from_wallpaper(); }
        if was.theme != self.theme { look::set_mode(self.theme); }
        if !was.wall.eq_ignore_ascii_case(&self.wall) && !gone(&self.wall) { set_wallpaper(&self.wall); }
        if was.voice != self.voice { set_flag("Voice", self.voice); }
        if was.scheme != self.scheme { crate::sounds::set_scheme(self.scheme); }
        if was.paws != self.paws { crate::sys::cursors::apply(self.paws); }
        if was.wear != self.wear { set_setting("PetWear", &self.wear); }
        host::set_dark(theme_dark());
        broadcast_settings();
    }
}

/// значение реестра, как оно записано: ключ, имя, строка; None — такого значения нет
type Cell = (String, String, Option<String>);

/// где лежит всё, что меняет набор, кроме настроек самой MimiOS
fn places(events: &[(String, String)]) -> Vec<(String, String)> {
    use crate::{sounds, sys::cursors};
    let mut v: Vec<(String, String)> = WALL_FILL.iter().map(|w| (WALL_KEY.into(), w.0.into())).collect();
    v.extend(cursors::values(false, Path::new("")).into_iter().map(|c| (cursors::KEY.into(), c.0.into())));
    v.extend(sounds::values(false, events).into_iter().map(|s| (s.0, String::new())));
    v
}

fn cells(at: Vec<(String, String)>, get: impl Fn(&str, &str) -> Option<String>) -> Vec<Cell> { at.into_iter().map(|(k, n)| { let v = get(&k, &n); (k, n, v) }).collect() }

/// Вид целиком: снимок и значения под ним. Снимок знает только «лапки или нет», а вернуть надо и чужую схему курсоров,
/// и свои звуки отдельных событий, и обои «по центру»
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Kept { snap: Snap, raw: Vec<Cell> }

impl Kept {
    fn now() -> Kept { Kept { snap: Snap::now(&current_wallpaper()), raw: cells(places(&crate::sounds::events()), |k, n| reg_text(HKCU, k, n)) } }
    /// первая строка — снимок, дальше по строке на значение: ключ, имя, «=текст» или «-», если значения нет
    fn text(&self) -> String {
        let mut s = self.snap.text();
        for (k, n, v) in &self.raw { s += &match v { Some(v) => format!("\n{k}\t{n}\t={v}"), None => format!("\n{k}\t{n}\t-") }; }
        s
    }
    /// непонятные строки пропускаются: чего не прочли, того не трогаем
    fn parse(s: &str) -> Option<Kept> {
        let mut l = s.split('\n');
        let snap = Snap::parse(l.next()?)?;
        let cell = |l: &str| {
            let (k, l) = l.split_once('\t')?;
            let (n, v) = l.split_once('\t')?;
            let v = if v == "-" { None } else { Some(v.strip_prefix('=')?.to_string()) };
            Some((k.to_string(), n.to_string(), v))
        };
        Some(Kept { snap, raw: l.filter_map(cell).collect() })
    }
    /// что записать, чтобы стало как здесь. Чужих мест не бывает: сверяемся с теми, что меняет набор
    fn undo(&self, now: &[Cell]) -> Vec<Cell> { self.raw.iter().filter(|c| now.iter().any(|n| n.0 == c.0 && n.1 == c.1 && n.2 != c.2)).cloned().collect() }
    /// тот же вид; звук, который добавило обновление, не в счёт
    fn same(&self, now: &Kept) -> bool { self.snap == now.snap && self.undo(&now.raw).is_empty() }
    /// путь назад: что записать в реестр и какую картинку показать. lost — прежней картинки больше нет
    fn way_back(&self, now: &Kept, lost: bool) -> (Vec<Cell>, Option<&str>) {
        let mut undo = self.undo(&now.raw);
        // обои остаются от набора, значит и расположение их
        if lost { undo.retain(|c| c.0 != WALL_KEY); }
        let placed = self.raw.iter().any(|c| c.0 == WALL_KEY);
        let moved = undo.iter().any(|c| c.0 == WALL_KEY) || !now.snap.wall.eq_ignore_ascii_case(&self.snap.wall);
        (undo, (placed && moved && !lost).then_some(self.snap.wall.as_str()))
    }
}

/// Свой ли это вид или остался от набора. Перебирая наборы, человек хочет вернуться к своему виду, а не к предыдущему
/// набору. Запись after пуста, если прошлое применение оборвалось на полпути: такой вид тоже не свой
fn own_look(before: Option<&Kept>, after: Option<&str>, now: &Kept) -> bool { before.is_none() || after.and_then(Kept::parse).is_some_and(|a| !a.same(now)) }

/// наряд, который можно надеть: Ok(None) — набор его не трогает или такого здесь нет, Err — ещё закрыт
fn wear_for(id: &str, level: u32) -> Result<Option<&'static str>, (&'static str, u32)> {
    if id == crate::wear::SEASON { return Ok(Some(crate::wear::SEASON)); }
    match crate::wear::ALL.iter().find(|w| w.id == id) { None => Ok(None), Some(w) if w.open(level) => Ok(Some(w.id)), Some(w) => Err((w.name, w.level)) }
}

/// прежний вид, если набор уже применяли
pub(super) fn before() -> Option<Kept> { setting("PackBefore").and_then(|s| Kept::parse(&s)) }

/// включить набор; copy — отложенная копия нынешних обоев. Возвращает, что сказать
fn wear_on(c: &Card, copy: Option<String>) -> String {
    if !file_exists(&c.wall) { return "Картинки этого набора больше нет на диске.".into(); }
    let mut now = Kept::now();
    let was = now.snap.clone();
    if own_look(before().as_ref(), setting("PackAfter").as_deref(), &now) {
        if let Some(w) = copy { now.snap.wall = w; }
        set_setting("PackBefore", &now.text());
    }
    set_setting("PackAfter", "");
    let p = &c.pack;
    let (wear, locked) = match wear_for(&c.pack.wear, crate::sys::diary::level(crate::sys::diary::xp()).0) { Ok(w) => (w, None), Err(l) => (None, Some(l)) };
    Snap {
        wall: c.wall.clone(), custom: p.accent.is_some(), accent: p.accent.map(look::to_hex).unwrap_or(was.accent), theme: p.theme, voice: p.voice, scheme: p.system, paws: p.paws,
        wear: wear.map(String::from).unwrap_or(was.wear), rotate: false,
    }.apply();
    set_setting("PackAfter", &Kept::now().text());
    if let Some((n, l)) = locked { return format!("Набор «{}» на месте. Наряд «{n}» откроется на {l} уровне.", p.name); }
    if was.rotate { return format!("Набор «{}» на месте. Смена обоев по расписанию выключена.", p.name); }
    format!("Набор «{}» на месте.", p.name)
}

/// готовый набор, выбранный ещё в установщике
pub fn wear_ready(id: &str) { if let Some(c) = ready().iter().find(|c| c.id == id) { log(&format!("first look: {}", wear_on(c, None))); } }

fn put_back() -> &'static str {
    let Some(s) = before() else { return "Возвращать нечего." };
    // оборвётся на полпути — запись о прежнем виде должна уцелеть
    set_setting("PackAfter", "");
    let lost = gone(&s.snap.wall);
    let (undo, wall) = s.way_back(&Kept::now(), lost);
    for (k, n, v) in &undo { match v { Some(v) => reg_set_text(HKCU, k, n, v, v.contains('%')), None => reg_delete_value(HKCU, k, n) }; }
    if undo.iter().any(|c| c.0 == crate::sys::cursors::KEY) { crate::sys::cursors::reload(); }
    // не через set_wallpaper: она поставила бы «во весь экран» поверх прежнего расположения
    if let Some(w) = wall { show_wallpaper(w); }
    s.snap.apply();
    for k in ["PackBefore", "PackAfter"] { reg_delete_value(HKCU, MIMI_KEY, k); }
    if lost { "Всё как было, кроме обоев: той картинки больше нет на диске." } else { "Всё как было." }
}

// ------------------------------------------------------------------ страница

const TITLE: &str = "Наборы оформления";

impl Settings {
    /// строка на странице «Оформление»: три маленькие картинки и переход к наборам
    pub(super) fn packs_row(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
        let p = ui.p;
        let h = 92.0;
        group(ui, x, y, w, h);
        let (tw, th) = (96.0, 54.0);
        for i in (0..3).rev() {
            let Some(c) = self.packs.get(i) else { continue };
            let tx = x + 20.0 + i as f32 * 38.0;
            let ty = y + (h - th) / 2.0;
            ui.c.rrect(tx - 3.0, ty - 3.0, tw + 6.0, th + 6.0, 16.0, p.surface);
            match self.ld.get(&c.wall, 256, true) { Some(img) => ui.c.image_round(&img, tx, ty, tw, th, 13.0), None => ui.c.rrect(tx, ty, tw, th, 13.0, p.press) }
        }
        if link_row(ui, x + 186.0, y, w - 186.0, h, TITLE, "Обои, цвет, тема, звуки и курсор одним щелчком", false) { self.open_sub(Sub::Packs); }
        y + h + 28.0
    }

    /// работа в стороне от окна; что вернула, выполняется уже в нём. Прошлая ещё идёт — сказать об этом
    pub(super) fn aside(&mut self, work: impl FnOnce() -> Apply + Send + 'static) {
        if self.busy { self.toast("Ещё заканчиваю прошлое дело. Повторите через пару секунд."); return; }
        self.busy = true;
        let h = self.hwnd as isize;
        std::thread::spawn(move || {
            let f = work();
            let f: Apply = Box::new(move |s| { s.busy = false; f(s); });
            if let Ok(mut l) = LOADED.lock() { l.push((Page::Look, f)); }
            unsafe { PostMessageW(h as HWND, host::WM_APP_REDRAW, 0, 0); }
        });
    }

    /// работа с файлами; потом список наборов читается заново
    fn pack_job(&mut self, args: Vec<String>, done: String) {
        self.aside(move || {
            let code = ask(&args.iter().map(|s| s.as_str()).collect::<Vec<_>>());
            let list = all();
            Box::new(move |s| { s.packs = list; s.toast(if code == 0 { done } else { said(code).into() }); })
        });
    }

    fn pack_wear(&mut self, c: Card) {
        let h = self.hwnd as isize;
        let on = move |copy: Option<String>| host::later(move || Self::pack_done(h as HWND, wear_on(&c, copy)));
        if !cached(&current_wallpaper()) { return on(None); }
        self.aside(move || {
            let copy = if ask(&["keep"]) == 0 { dir().and_then(|d| copy_of(&d)) } else { None };
            Box::new(move |_| on(copy))
        });
    }

    fn pack_done(h: HWND, say: String) {
        host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.wall = current_wallpaper(); s.pack_undo = before().is_some(); s.toast(say); });
        host::redraw_all();
    }

    pub(super) fn page_packs(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, TITLE, "Обои, цвет, тема, звуки и курсор меняются вместе. Прежний вид можно вернуть.") + 4.0;
        let h = self.hwnd;
        if button(ui, x, y, 176.0, 38.0, "Сохранить текущее", Btn::Primary) { self.pack_name.set(""); self.modal = Modal::PackName; ui.inp.focus = NAME_FIELD; }
        if button(ui, x + 186.0, y, 146.0, 38.0, "Открыть файл…", Btn::Soft) {
            host::later(move || {
                let Some(f) = crate::dialogs::pick_file(h, "Набор оформления", "Наборы MimiOS", "*.mimipack") else { return };
                host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Settings) }.pack_job(vec!["import".into(), f.to_string_lossy().to_string()], "Набор добавлен в конец списка.".into()));
                host::redraw(h);
            });
        }
        if self.pack_undo {
            // в узком окне три кнопки в ряд не помещаются
            let (bx, by) = if w < 520.0 { y += 48.0; (x, y) } else { (x + w - 176.0, y) };
            if button(ui, bx, by, 176.0, 38.0, "Вернуть, как было", Btn::Outline) { host::later(move || Self::pack_done(h, put_back().into())); }
        }
        y += 62.0;

        let gap = 14.0;
        let cols = ((w + gap) / 236.0).floor().clamp(2.0, 4.0) as usize;
        let tw = (w - (cols - 1) as f32 * gap) / cols as f32;
        let ph = ((tw - 16.0) * 9.0 / 16.0).round();
        let th = ph + 112.0;
        let now = Snap::now(&self.wall);
        for (title, own) in [("Готовые", false), ("Мои", true)] {
            let list: Vec<usize> = (0..self.packs.len()).filter(|i| self.packs[*i].own == own).collect();
            if list.is_empty() { continue; }
            y = group_title(ui, x, y, title) + 4.0;
            for (n, i) in list.iter().enumerate() {
                let (cx, cy) = (x + (n % cols) as f32 * (tw + gap), y + (n / cols) as f32 * (th + gap));
                if cy > ui.h + 50.0 || cy + th < -50.0 { continue; }
                self.pack_card(ui, *i, cx, cy, tw, ph, &now);
            }
            y += list.len().div_ceil(cols) as f32 * (th + gap) + 14.0;
        }
        if !self.packs.iter().any(|c| c.own) { ui.c.text(F::Medium, 13.5, x + 4.0, y + 4.0, p.muted, "Сохраните свой вид, и он появится здесь. Набором можно поделиться: он помещается в один файл."); y += 24.0; }
        y + 10.0
    }

    #[allow(clippy::too_many_arguments)]
    fn pack_card(&mut self, ui: &mut Ui, i: usize, x: f32, y: f32, w: f32, ph: f32, now: &Snap) {
        let p = ui.p;
        let c = self.packs[i].clone();
        let on = now.is(&c);
        ui.c.rrect(x, y, w, ph + 112.0, 22.0, p.surface);
        if on { ui.c.rrect_stroke(x + 1.25, y + 1.25, w - 2.5, ph + 109.5, 21.0, 2.5, p.accent); }
        let (ix, iy, iw) = (x + 8.0, y + 8.0, w - 16.0);
        match self.ld.get(&c.wall, 512, true) {
            Some(img) => {
                // цвет от обоев показываем тем же, каким он станет
                if c.dot.is_none() { self.packs[i].dot = Some(c.pack.accent.unwrap_or_else(|| look::dominant(img.pm.data()).unwrap_or(look::BRAND))); }
                ui.c.image_round(&img, ix, iy, iw, ph, 15.0);
            }
            None => ui.c.rrect(ix, iy, iw, ph, 15.0, p.press),
        }
        // белая картинка на белой карточке не должна терять край
        ui.c.rrect_stroke(ix + 0.5, iy + 0.5, iw - 1.0, ph - 1.0, 14.5, 1.0, p.ink.a(26));
        if c.own {
            let (bx, by) = (ix + iw - 38.0, iy + 8.0);
            ui.c.circle(bx + 15.0, by + 15.0, 15.0, p.surface);
            if icon_button(ui, bx, by, 30.0, Ic::Dots, p.ink) {
                self.menu_for = MenuFor::Pack(i);
                self.menu.show(bx, by + 34.0, vec![MenuItem::new("Сохранить в файл…", Some(Ic::Download)), MenuItem::new("Удалить", Some(Ic::Trash)).danger().sep()], 60 + i);
            }
        }
        let ty = iy + ph;
        let dot = self.packs[i].dot.or(c.pack.accent);
        if let Some(d) = dot { ui.c.circle(x + w - 24.0, ty + 26.0, 9.0, look::tone(d, if p.dark { 0.74 } else { 0.575 }, 0.08, if p.dark { 0.14 } else { 0.17 })); }
        ui.c.text_fit(F::Bold, 15.0, x + 16.0, ty + 25.0, w - 60.0, p.ink, &c.pack.name);
        let mut d = vec![match c.pack.theme { Mode::Auto => "По времени суток", Mode::Light => "Светлая", Mode::Dark => "Тёмная" }];
        if c.pack.paws { d.push("лапки"); }
        d.push(match (c.pack.voice, c.pack.system) { (true, _) => "голос Mimi", (_, true) => "звуки системы", _ => "без звуков" });
        ui.c.text_fit(F::Medium, 12.5, x + 16.0, ty + 45.0, w - 32.0 - if d.len() < 3 { 24.0 } else { 0.0 }, p.muted, &d.join(", "));
        let by = ty + 58.0;
        if on { ui.c.text_center(F::Bold, 13.5, x + w / 2.0, by + 22.0, p.accent, "Сейчас включён"); }
        else if button(ui, x + 8.0, by, w - 16.0, 36.0, "Применить", Btn::Soft) { self.pack_wear(c); }
    }

    /// пункт меню «…» на своём наборе
    pub(super) fn pack_menu(&mut self, i: usize, item: usize) {
        let Some(c) = self.packs.get(i).cloned().filter(|c| c.own) else { return };
        if item == 1 { self.modal = Modal::PackDelete(c.id, c.pack.name); return; }
        let h = self.hwnd;
        host::later(move || {
            let file: String = c.pack.name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
            let Some(f) = crate::dialogs::save_file(h, "Сохранить набор", "Наборы MimiOS", "mimipack", file.trim_end_matches('.')) else { return };
            host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Settings) }.pack_job(vec!["export".into(), c.id, f.to_string_lossy().to_string()], "Файл готов, им можно поделиться.".into()));
            host::redraw(h);
        });
    }

    pub(super) fn pack_name_modal(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let (x, y) = modal(ui, 440.0, 216.0);
        ui.c.text(F::Extra, 19.0, x + 24.0, y + 44.0, p.ink, "Как назвать набор?");
        // имя не пропадёт: окошко подождёт, пока закончится прошлая работа
        let wait = self.busy;
        ui.c.text(F::Medium, 13.5, x + 24.0, y + 68.0, p.muted, if wait { "Ещё пару секунд: заканчиваю прошлое дело." } else { "Запомню обои, цвет, тему, звуки, курсор и наряд Mimi." });
        let r = edit(ui, NAME_FIELD, &mut self.pack_name, x + 24.0, y + 88.0, 392.0, 44.0, "Например, Зимний вечер", None);
        if r.changed && self.pack_name.text.chars().count() > 40 { let t: String = self.pack_name.text.chars().take(40).collect(); self.pack_name.set(&t); }
        let name = clean_name(&self.pack_name.text);
        if (button(ui, x + 440.0 - 154.0, y + 152.0, 130.0, 40.0, "Сохранить", if wait { Btn::Soft } else { Btn::Primary }) || r.submit) && !name.is_empty() && !wait {
            self.modal = Modal::None;
            ui.inp.focus = 0;
            self.pack_job(vec!["save".into(), name.clone()], format!("Набор «{name}» сохранён."));
        } else if button(ui, x + 440.0 - 274.0, y + 152.0, 110.0, 40.0, "Отмена", Btn::Ghost) || r.cancel || ui.key(VK_ESCAPE) { self.modal = Modal::None; ui.inp.focus = 0; }
        end_modal(ui);
    }

    pub(super) fn pack_delete_modal(&mut self, ui: &mut Ui, id: String, name: String) {
        let p = ui.p;
        let (x, y) = modal(ui, 440.0, 180.0);
        ui.c.text(F::Extra, 19.0, x + 24.0, y + 44.0, p.ink, "Удалить набор?");
        ui.c.text_fit(F::Semi, 15.0, x + 24.0, y + 74.0, 392.0, p.ink, &name);
        if button(ui, x + 440.0 - 134.0, y + 116.0, 110.0, 40.0, "Удалить", Btn::Danger) { self.modal = Modal::None; self.pack_job(vec!["delete".into(), id], "Набор удалён.".into()); }
        else if button(ui, x + 440.0 - 254.0, y + 116.0, 110.0, 40.0, "Отмена", Btn::Ghost) || ui.key(VK_ESCAPE) { self.modal = Modal::None; }
        end_modal(ui);
    }

    /// цвета в чужих программах: что можно и чего нельзя
    pub(super) fn skin_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y = group_title(ui, x, y, "Цвета в других программах");
        group(ui, x, y, w, ROW * 3.0);
        row_text(ui, x, y, w, ROW, "Firefox в цветах MimiOS", "Вкладки, панели, меню и новая вкладка. Видно после перезапуска Firefox", 90.0);
        let on = crate::sys::apptheme::on();
        if toggle(ui, x + w - 64.0, y + 22.0, on) {
            if !self.busy { set_flag("SkinFirefox", !on); }
            self.aside(move || {
                use crate::sys::apptheme::NO_PROFILE;
                let code = ask(&["skin"]);
                // Переключатель не обещает лишнего. Не включилось — выключен, и цвета убраны отовсюду, куда успели лечь.
                // Не убралось — включён, чтобы можно было повторить
                if !on && code != 0 { set_flag("SkinFirefox", false); if code != NO_PROFILE { ask(&["skin"]); } }
                if on && code != 0 && code != NO_PROFILE { set_flag("SkinFirefox", true); }
                let say = match code {
                    0 if on => "Цвета убраны. Перезапустите Firefox, и он станет прежним.",
                    0 => "Готово. Перезапустите Firefox. Если в нём выбрана своя тема, останется она.",
                    NO_PROFILE if !on => "Сначала откройте Firefox хотя бы один раз.",
                    NO_PROFILE => "Цвета выключены.",
                    _ if on => "Убрать цвета не получилось. Закройте Firefox и попробуйте ещё раз.",
                    crate::sys::apptheme::FAILED => "Файлы оформления Firefox изменить не получилось.",
                    _ => "Не получилось. Попробуйте ещё раз.",
                };
                Box::new(move |s| s.toast(say))
            });
        }
        hairline(ui, x, y + ROW, w);
        row_text(ui, x, y + ROW, w, ROW, "Discord", "Цвета не меняются. С темой «как у компьютера» сам светлеет и темнеет вместе с MimiOS", 0.0);
        hairline(ui, x, y + ROW * 2.0, w);
        row_text(ui, x, y + ROW * 2.0, w, ROW, "Steam", "Остаётся в своих цветах: сменить их Steam не даёт", 0.0);
        y + ROW * 3.0 + 28.0
    }
}

const NAME_FIELD: u64 = 0x9AC4;

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> { let mut p = tiny_skia::Pixmap::new(w, h).unwrap(); p.fill(tiny_skia::Color::from_rgba8(203, 70, 115, 255)); p.encode_png().unwrap() }
    fn jpg() -> Vec<u8> { redraw_jpg(&png(64, 36)).unwrap() }
    fn sample() -> Pack { Pack { name: "Зимний вечер".into(), accent: Some(Rgba::rgb(1, 171, 205)), theme: Mode::Dark, voice: false, system: true, paws: true, wear: "star".into() } }
    fn file(p: &Pack, img: &[u8]) -> Vec<u8> { [text(p, img.len()).as_bytes(), img].concat() }
    /// заголовок с заменой одной строки
    fn with(from: &str, to: &str, img: &[u8]) -> Vec<u8> { let t = text(&sample(), img.len()); assert!(t.contains(from), "{from}"); [t.replace(from, to).as_bytes(), img].concat() }

    #[test]
    fn pack_survives_the_trip() {
        let j = jpg();
        let f = file(&sample(), &j);
        assert_eq!(parse(&f), Ok((sample(), Kind::Jpg, &j[..])));
        let p = Pack { accent: None, theme: Mode::Auto, voice: true, system: false, paws: false, wear: String::new(), name: "а".into() };
        assert_eq!(parse(&file(&p, &j)).unwrap().0, p);
        let g = png(64, 36);
        assert_eq!(parse(&with("image: jpg", "image: png", &g)).unwrap().1, Kind::Png);
        // поле из будущей версии не мешает
        assert_eq!(parse(&with("theme: dark", "theme: dark\nfont: big", &j)).unwrap().0, sample());
        // системные звуки не названы — они такие же, как голос
        assert_eq!(parse(&with("system: mimi\n", "", &j)).unwrap().0, Pack { system: false, ..sample() });
    }

    #[test]
    fn bad_files_are_refused() {
        let j = jpg();
        for (from, to, e) in [
            ("MIMIPACK 1", "MIMIPACK 2", Bad::Newer), ("MIMIPACK 1", "MIMIPACK x", Bad::Broken), ("MIMIPACK 1", "MIMIPACK ", Bad::Broken), ("MIMIPACK 1", "PK", Bad::Foreign),
            ("#01abcd", "#01abc", Bad::Broken), ("#01abcd", "#+1abcd", Bad::Broken), ("#01abcd", "#ффф", Bad::Broken), ("#01abcd", "red", Bad::Broken),
            ("theme: dark", "theme: ../x", Bad::Broken), ("theme: dark", "theme", Bad::Broken), ("theme: dark", "sounds: off", Bad::Broken),
            ("sounds: off", r"sounds: C:\x.wav", Bad::Broken), ("system: mimi", "system: yes", Bad::Broken), ("cursor: paws", "cursor: a.cur", Bad::Broken),
            ("wear: star", r"wear: ..\x", Bad::Broken), ("wear: star", "wear: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", Bad::Broken),
            ("image: jpg", "image: svg", Bad::Image), ("image: jpg", "image: png", Bad::Image), ("image: jpg ", "image: jpg 1", Bad::Broken), ("image: jpg ", "image: jpg -", Bad::Broken),
            ("image: jpg ", "image: jpg 99999999999999999999999", Bad::Large), ("image: jpg ", "image: jpg 90000000", Bad::Large), ("image: jpg", "picture: jpg", Bad::Broken),
        ] { assert_eq!(parse(&with(from, to, &j)).map(|p| p.0), Err(e), "{to}"); }
        assert_eq!(parse(&file(&sample(), b"<svg onload=alert(1)>")).map(|p| p.0), Err(Bad::Image));
        assert_eq!(parse(&file(&Pack { name: "x".into(), ..sample() }, b"")).map(|p| p.0), Err(Bad::Image));
        assert_eq!(parse(&[b"MIMIPACK 1\n".as_slice(), &vec![b'a'; 9000]].concat()).map(|p| p.0), Err(Bad::Broken));
        assert_eq!(parse(&with("name: ", "name: \u{0}", &j)).unwrap().0.name, "Зимний вечер");
    }

    /// любой обрыв и любой испорченный байт: отказ или годный набор, но не падение
    #[test]
    fn damage_never_panics() {
        let g = png(40, 20);
        let f = with("image: jpg", "image: png", &g);
        for n in 0..f.len() { assert!(parse(&f[..n]).is_err(), "{n}"); }
        let j = file(&sample(), &jpg());
        for f in [f, j] { for i in 0..f.len() { for v in [0u8, 0xFF, b'\n', f[i] ^ 0x20] { let mut b = f.clone(); b[i] = v; let _ = parse(&b); } } }
        for b in [&[0xFFu8, 0xD8, 0xFF][..], &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0], &[0xFF, 0xD8, 0xFF, 0xFF, 0xFF], &[0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8], &[0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xFF, 1], b"\x89PNG\r\n\x1a\n"] { assert_eq!(size(b), None); }
    }

    #[test]
    fn image_bombs_are_refused() {
        let mut g = png(64, 36);
        g[16..20].copy_from_slice(&60_000u32.to_be_bytes());
        g[20..24].copy_from_slice(&60_000u32.to_be_bytes());
        assert_eq!(redraw_jpg(&g), Err(Bad::Large));
        assert_eq!(redraw_jpg(&png(8, 8)), Err(Bad::Image));
        // размер честный, а внутри мусор: распаковщик отказывает, окно живо
        let mut g = png(64, 36);
        let n = g.len();
        g[40..n - 12].fill(0x55);
        assert_eq!(redraw_jpg(&g), Err(Bad::Image));
        assert_eq!(size(&jpg()), Some((Kind::Jpg, 64, 36)));
    }

    #[test]
    fn names_are_plain() {
        assert_eq!(clean_name("  a\u{202e}gpj\u{200b}\n\u{7}b  "), "agpjb");
        assert_eq!(clean_name(&"я".repeat(100)).chars().count(), 40);
        assert_eq!(clean_name("\u{feff}\n"), "");
    }

    #[test]
    fn store_export_import_delete() {
        let d = std::env::temp_dir().join(format!("mimi_packs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let id = store(&d, &Pack { name: r"..\..\evil".into(), ..sample() }, &jpg()).unwrap();
        assert!(is_id(&id));
        let f = d.join("out.mimipack");
        export(&d, &id, &f).unwrap();
        assert_eq!(export(&d, r"..\x", &f), Err(Bad::Foreign));
        let id2 = import(&d, &f).unwrap();
        let v = own(&d);
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|c| c.pack.name == r"..\..\evil" && c.pack.wear == "star" && Path::new(&c.wall).parent() == Some(d.as_path())));
        let used = d.join(format!("{id}.jpg")).to_string_lossy().to_uppercase();
        delete(&d, &id, &[used]).unwrap();
        assert!(d.join(format!("{id}.jpg")).exists() && own(&d).len() == 1);
        delete(&d, &id2, &[]).unwrap();
        assert!(!d.join(format!("{id}.jpg")).exists() && !d.join(format!("{id2}.jpg")).exists());
        assert_eq!(delete(&d, "../../x", &[]), Err(Bad::Foreign));
        assert_eq!(import(&d, &d), Err(Bad::Disk));
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn snap() -> Snap { Snap { wall: r"C:\Мои обои\а б.jpg".into(), custom: true, accent: "01abcd".into(), theme: Mode::Dark, voice: true, scheme: false, paws: true, wear: "будущий".into(), rotate: true } }

    #[test]
    fn look_is_remembered() {
        let s = snap();
        assert_eq!(Snap::parse(&s.text()), Some(s.clone()));
        for b in ["", "a|b", "|||||||||||"] { assert_eq!(Snap::parse(b), None); }
        let c = Card { id: String::new(), pack: Pack { voice: true, ..sample() }, wall: s.wall.to_ascii_uppercase(), own: true, dot: None };
        assert!(Snap { scheme: true, ..s.clone() }.is(&c) && !s.is(&c));
        // голос выключен, а системные звуки её: сохранённый набор узнаёт сам себя
        let c = Card { pack: sample(), ..c };
        assert!(Snap { voice: false, scheme: true, ..s.clone() }.is(&c) && !Snap { voice: false, ..s }.is(&c));
    }

    type Reg = std::collections::BTreeMap<(String, String), String>;
    const HAND: &str = r"AppEvents\Schemes\Apps\.Default\SystemHand\.Current";
    const OPEN: &str = r"AppEvents\Schemes\Apps\.Default\Open\.Current";
    const BIN: &str = r"AppEvents\Schemes\Apps\Explorer\EmptyRecycleBin\.Current";
    const CUR: &str = crate::sys::cursors::KEY;
    fn events() -> Vec<(String, String)> { [HAND, OPEN, BIN].map(|k| (k.to_string(), r"C:\mimi\голос.wav".to_string())).to_vec() }
    fn look(r: &Reg, snap: Snap) -> Kept { Kept { snap, raw: cells(places(&events()), |k, n| r.get(&(k.into(), n.into())).cloned()) } }
    /// то, что пишет в реестр применение набора
    fn dress(r: &mut Reg, on: bool) {
        for (n, v) in crate::sys::cursors::values(on, Path::new(r"C:\лапки")) { r.insert((CUR.into(), n.into()), v); }
        for (k, v) in crate::sounds::values(on, &events()) { r.insert((k, String::new()), v); }
        for (n, v) in WALL_FILL { r.insert((WALL_KEY.into(), n.into()), v.into()); }
    }

    /// чужая схема курсоров, свои звуки событий и расположение обоев возвращаются до последнего значения
    #[test]
    fn undo_brings_everything_back() {
        // Wait и AppStarting не записаны вовсе, у корзины нет звука, IBeam набор не меняет
        let mine: Reg = [
            (CUR, "", "Мои курсоры"), (CUR, "Arrow", r"%SystemRoot%\cursors\моя стрелка.cur"), (CUR, "Hand", ""), (CUR, "IBeam", r"C:\i.cur"),
            (r"AppEvents\Schemes", "", ".Default"), (HAND, "", r"%SystemRoot%\media\Windows Ding.wav"), (OPEN, "", ""), (WALL_KEY, "WallpaperStyle", "6"), (WALL_KEY, "TileWallpaper", "1"),
        ].into_iter().map(|(k, n, v)| ((k.to_string(), n.to_string()), v.to_string())).collect();
        let saved = look(&mine, snap()).text();
        let mut reg = mine.clone();
        for on in [true, false] {
            dress(&mut reg, on);
            assert_ne!(reg, mine);
            let back = Kept::parse(&saved).unwrap();
            assert_eq!(back, look(&mine, snap()));
            let now = look(&reg, Snap { wall: r"C:\набор.jpg".into(), ..snap() });
            let (undo, wall) = back.way_back(&now, false);
            assert_eq!(wall, Some(snap().wall.as_str()));
            let mut r = reg.clone();
            for (k, n, v) in undo { match v { Some(v) => { r.insert((k, n), v); } None => { r.remove(&(k, n)); } } }
            assert_eq!(r, mine);
            // прежней картинки нет: обои набора остаются со своим расположением
            let (undo, wall) = back.way_back(&now, true);
            assert!(wall.is_none() && undo.iter().all(|c| c.0 != WALL_KEY) && undo.iter().any(|c| c.0 == CUR));
        }
        // набор с теми же обоями: картинка та же, но расположение вернуть надо; а если всё на месте, рабочий стол не мигает
        assert!(look(&mine, snap()).way_back(&look(&reg, snap()), false).1.is_some());
        let kept = look(&mine, snap());
        let (undo, wall) = kept.way_back(&kept, false);
        assert!(undo.is_empty() && wall.is_none());
        // вместо картинки был просто цвет
        let plain = Kept::parse(&look(&mine, Snap { wall: String::new(), ..snap() }).text()).unwrap();
        assert_eq!(plain.way_back(&look(&reg, snap()), gone("")).1, Some(""));
    }

    /// запись могла сделать другая версия или кто угодно: возвращаем понятное, остальное не трогаем
    #[test]
    fn odd_records_are_harmless() {
        let reg = { let mut r = Reg::new(); dress(&mut r, true); r };
        let now = look(&reg, snap());
        for s in ["", "a|b", "\n\n", "|||||||||||\nx\ty\t=z", "ключ\tимя\t=значение"] { assert_eq!(Kept::parse(s), None, "{s:?}"); }
        // прежний вид записи — одна строка: место обоев неизвестно, картинку ставит apply
        let old = Kept::parse(&snap().text()).unwrap();
        assert_eq!(old.way_back(&now, false), (vec![], None));
        let odd = Kept::parse(&format!("{}\n\nмусор\n\t\t\n{CUR}\tArrow\n{CUR}\tHand\tбез знака\n{CUR}\tHand\t--\nSoftware\\Policies\\X\tY\t=1\n{CUR}\tScheme Source\t-\n{HAND}\t\t=a\tb=c", snap().text())).unwrap();
        assert_eq!(odd.way_back(&now, false).0, [(HAND.to_string(), String::new(), Some("a\tb=c".to_string()))]);
    }

    /// вернуть надо к виду до первого набора, даже если прошлое применение оборвалось
    #[test]
    fn first_look_is_the_one_to_return_to() {
        let mut reg = Reg::new();
        let mine = look(&reg, snap());
        dress(&mut reg, true);
        let after = look(&reg, Snap { voice: false, ..snap() });
        assert!(own_look(None, None, &mine) && own_look(None, Some(&mine.text()), &mine));
        assert!(!own_look(Some(&mine), Some(&after.text()), &after));
        for broken in [None, Some(""), Some("чужое")] { assert!(!own_look(Some(&mine), broken, &after)); }
        // после набора человек сам сменил курсор или тему: это уже его вид
        let mut reg2 = reg.clone();
        reg2.insert((CUR.into(), "Arrow".into()), r"C:\моя.cur".into());
        assert!(own_look(Some(&mine), Some(&after.text()), &look(&reg2, after.snap.clone())));
        assert!(own_look(Some(&mine), Some(&after.text()), &look(&reg, Snap { theme: Mode::Light, ..after.snap.clone() })));
        // обновление добавило событие со звуком: вид от этого своим не стал
        let mut fewer = after.clone();
        fewer.raw.retain(|c| c.0 != BIN);
        assert!(!own_look(Some(&mine), Some(&fewer.text()), &after));
    }

    #[test]
    fn windows_own_copy_is_set_aside() {
        for w in [r"C:\Users\a\AppData\Roaming\Microsoft\Windows\Themes\TranscodedWallpaper", r"C:\Users\a\AppData\Roaming\Microsoft\Windows\Themes\CachedFiles\CachedImage_1920_1080_POS4.jpg", r"C:\x\Transcoded_000"] { assert!(cached(w) && gone(w), "{w}"); }
        for w in ["", r"C:\Windows\Web\Wallpaper\MimiOS\astolfo_1.jpg", r"C:\Users\a\AppData\Local\Microsoft\Windows\Themes\Sea\DesktopBackground\1.jpg"] { assert!(!cached(w), "{w}"); }
        let d = std::env::temp_dir().join(format!("mimi_keep_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (src, to) = (d.join("TranscodedWallpaper"), d.join("packs"));
        assert_eq!(copy_of(&to), None);
        for (img, name) in [(jpg(), "before.jpg"), (png(64, 36), "before.png")] {
            std::fs::write(&src, &img).unwrap();
            keep(&to, &src).unwrap();
            assert_eq!(copy_of(&to), Some(to.join(name).to_string_lossy().to_string()));
            assert_eq!(std::fs::read(to.join(name)).unwrap(), img);
            assert_eq!(std::fs::read_dir(&to).unwrap().count(), 1);
        }
        std::fs::write(&src, "не картинка").unwrap();
        assert_eq!(keep(&to, &src), Err(Bad::Image));
        // уборка наборов копию не трогает
        let id = store(&to, &sample(), &jpg()).unwrap();
        delete(&to, &id, &[]).unwrap();
        assert!(copy_of(&to).is_some());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn locked_wear_stays_in_the_wardrobe() {
        for w in crate::wear::ALL.iter() {
            assert_eq!(wear_for(w.id, w.level), Ok(Some(w.id)));
            // в свой сезон вещь надевается на любом уровне
            assert_eq!(wear_for(w.id, w.level - 1), if w.in_season() { Ok(Some(w.id)) } else { Err((w.name, w.level)) });
        }
        assert_eq!(wear_for("нет такого", 99), Ok(None));
        assert_eq!(wear_for("", 99), Ok(None));
        assert_eq!(wear_for("season", 1), Ok(Some("season")));
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shot_packs() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let art = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\art\out\Windows\Web\Wallpaper\MimiOS").canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let mut s = blank(Page::Look);
        s.who = ("Mimi".into(), "MIMIOS".into());
        s.ready.push(Page::Look);
        s.walls = (1..=7).map(|i| Path::new(&art).join(format!("astolfo_{i}.jpg"))).collect();
        s.wall = s.walls[0].to_string_lossy().to_string();
        s.packs = ready();
        for (c, r) in s.packs.iter_mut().zip(READY) { c.wall = format!(r"{art}\astolfo_{}.jpg", r.1); }
        let mut mine = Card { id: "0123456789abcdef".into(), own: true, ..s.packs[4].clone() };
        mine.pack.name = "Мой вечер с очень длинным названием".into();
        let n = Snap::now("");
        s.packs.push(Card { id: "fedcba9876543210".into(), own: true, wall: s.wall.clone(), dot: None, pack: Pack { name: "Как сейчас".into(), accent: if n.custom { look::hex(&n.accent) } else { None }, theme: n.theme, voice: n.voice, system: n.scheme, paws: n.paws, wear: String::new() } });
        s.packs.push(mine);
        // первый кадр только просит миниатюры
        host::snapshot(&mut s, 1100.0, 2600.0, 1.0, &format!("{dir}/look_light.png"), false, None);
        s.sub = Sub::Packs;
        host::snapshot(&mut s, 1100.0, 2600.0, 1.0, &format!("{dir}/look_light.png"), false, None);
        std::thread::sleep(std::time::Duration::from_millis(2500));
        for dark in [false, true] {
            host::set_dark(dark);
            let t = if dark { "dark" } else { "light" };
            s.modal = Modal::None;
            s.sub = Sub::None;
            host::snapshot(&mut s, 1100.0, 2100.0, 1.0, &format!("{dir}/look_{t}.png"), false, None);
            s.sub = Sub::Packs;
            host::snapshot(&mut s, 1100.0, 1150.0, 1.0, &format!("{dir}/packs_{t}.png"), false, None);
            host::snapshot(&mut s, 820.0, 760.0, 1.0, &format!("{dir}/packs_small_{t}.png"), false, None);
            s.pack_undo = true;
            host::snapshot(&mut s, 1100.0, 1150.0, 1.0, &format!("{dir}/packs_undo_{t}.png"), false, None);
            host::snapshot(&mut s, 820.0, 760.0, 1.0, &format!("{dir}/packs_small_undo_{t}.png"), false, None);
            s.pack_undo = false;
            s.modal = Modal::PackName;
            host::snapshot(&mut s, 1100.0, 760.0, 1.0, &format!("{dir}/packs_name_{t}.png"), false, None);
            s.busy = true;
            host::snapshot(&mut s, 1100.0, 760.0, 1.0, &format!("{dir}/packs_wait_{t}.png"), false, None);
            s.busy = false;
        }
    }
}
