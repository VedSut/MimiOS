//! Firefox в цветах MimiOS: свои файлы mimios.css в папке chrome профиля, одна строка @import в userChrome.css и
//! userContent.css и блок в user.js. Чужие строки не трогаются, откат убирает только своё.
//!
//! Discord и Steam не меняются: снаружи своих цветов они не принимают, а правка их файлов и внедрение кода
//! нарушают правила Discord и ломают Steam при обновлениях.
//!
//! Файлы пишет отдельный процесс с обычными правами (`Mimi.exe --looks skin`): папка профиля принадлежит
//! пользователю, и оболочка с высшими правами не должна ходить по ссылкам из неё.

use crate::gfx::{Pal, Rgba};
use crate::util::*;
use std::io;
use std::path::{Path, PathBuf};

pub fn on() -> bool { flag("SkinFirefox", false) }

/// цвета сменились: обновить файлы в стороне
pub fn refresh() {
    if on() { std::thread::spawn(|| crate::settings::packs::ask(&["skin"])); }
}

/// в профиле ни разу не открывали Firefox
pub const NO_PROFILE: u32 = 20;
pub const FAILED: u32 = 21;

/// привести все профили к нынешней настройке; код выхода для `--looks skin`
pub fn sync() -> u32 {
    let (l, d) = (crate::look::palette(false), crate::look::palette(true));
    sync_in(&roots(), on(), &chrome_css(&l, &d), &page_css(&l, &d))
}

fn sync_in(roots: &[PathBuf], on: bool, chrome: &str, page: &str) -> u32 {
    let mut list: Vec<PathBuf> = Vec::new();
    for p in roots.iter().flat_map(|r| profiles(r).into_iter().chain(skinned(r))) { if !list.contains(&p) { list.push(p); } }
    if list.is_empty() { return NO_PROFILE; }
    let mut bad = false;
    for p in &list {
        if let Err(e) = if on { put(p, chrome, page) } else { take(p) } { bad = true; log(&format!("firefox skin: {e}")); }
    }
    if bad { FAILED } else { 0 }
}

fn roots() -> Vec<PathBuf> {
    [("APPDATA", r"Mozilla\Firefox"), ("LOCALAPPDATA", r"Packages\Mozilla.Firefox_n80bbvh6b1yt2\LocalCache\Roaming\Mozilla\Firefox")]
        .iter().filter_map(|(e, p)| std::env::var_os(e).map(|d| PathBuf::from(d).join(p))).filter(|d| d.is_dir()).collect()
}

/// профили из profiles.ini и installs.ini
pub fn profiles(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    let mut add = |path: &str, rel: bool| {
        let p = Path::new(path);
        if path.is_empty() || p.components().any(|c| c == std::path::Component::ParentDir) || rel != p.is_relative() { return; }
        let p = if rel { root.join(p) } else { p.to_path_buf() };
        if p.is_dir() && !v.contains(&p) { v.push(p); }
    };
    for name in ["profiles.ini", "installs.ini"] {
        let Ok(b) = std::fs::read(root.join(name)) else { continue };
        let t = String::from_utf8_lossy(&b).into_owned();
        for sec in t.trim_start_matches('\u{feff}').split("\n[") {
            let get = |k: &str| sec.lines().skip(1).filter_map(|l| l.split_once('=')).find(|(n, _)| n.trim() == k).map(|(_, v)| v.trim().replace('/', "\\"));
            let head = sec.trim_start_matches('[');
            if head.starts_with("Profile") {
                if let Some(p) = get("Path") { add(&p, get("IsRelative").as_deref() != Some("0")); }
            } else if name == "installs.ini" || head.starts_with("Install") {
                if let Some(p) = get("Default") { add(&p, Path::new(&p).is_relative()); }
            }
        }
    }
    v
}

/// профили, где наше уже стоит. Новый Firefox держит в profiles.ini только тот из своих профилей, что открывали
/// последним: остальные надо найти самим, иначе цвета в них останутся навсегда
fn skinned(root: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(root.join("Profiles")).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir() && has_ours(p)).collect()).unwrap_or_default()
}

// ------------------------------------------------------------------ чужие файлы: добавить своё и убрать своё

const SIGN: &str = "/* MimiOS: цвета от обоев. Файл обновляется сам, выключить: Mimi Settings, Оформление */";
const NEW_DIR: &str = "/* папка chrome создана MimiOS */";
const FILES: [(&str, &str); 2] = [("userChrome.css", "mimios.css"), ("userContent.css", "mimios-page.css")];
/// разрешение на свои стили. После выключения Firefox помнит его сам, в prefs.js: на вид это не влияет
const PREF: &str = "user_pref(\"toolkit.legacyUserProfileCustomizations.stylesheets\", true);";

fn find(b: &[u8], s: &[u8]) -> Option<usize> { b.windows(s.len()).position(|w| w == s) }

fn newline(b: &[u8]) -> &'static str { if b.is_empty() || find(b, b"\r\n").is_some() { "\r\n" } else { "\n" } }

fn import(css: &str, new: bool) -> String { format!("@import url(\"{css}\"); /* MimiOS{} */", if new { ", new file" } else { "" }) }

/// строка @import первой: выше неё в CSS могут быть только метка кодировки и @charset
fn add_import(b: &[u8], css: &str, new: bool) -> Vec<u8> {
    let nl = newline(b);
    let mut at = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { 3 } else { 0 };
    if b[at..].starts_with(b"@charset \"") {
        if let Some(i) = b[at..].iter().position(|c| *c == b';') { at += i + 1; }
        if b[at..].starts_with(b"\r\n") { at += 2 } else if b[at..].starts_with(b"\n") { at += 1 }
    }
    [&b[..at], import(css, new).as_bytes(), nl.as_bytes(), &b[at..]].concat()
}

/// без нашей строки; второе — файл создавали мы
fn cut_import(b: &[u8], css: &str) -> (Vec<u8>, bool) {
    for new in [false, true] {
        let s = import(css, new);
        if let Some(i) = find(b, s.as_bytes()) {
            let mut e = i + s.len();
            if b[e..].starts_with(b"\r\n") { e += 2 } else if b[e..].starts_with(b"\n") { e += 1 }
            return ([&b[..i], &b[e..]].concat(), new);
        }
    }
    (b.to_vec(), false)
}

/// блок для user.js; tag: « +» — перевод строки перед ним тоже наш, « new» — файл создан нами
fn block(nl: &str, tag: &str) -> String { format!("{}// >>> MimiOS{tag}{nl}{PREF}{nl}// <<< MimiOS{nl}", if tag == " +" { nl } else { "" }) }

fn add_block(b: &[u8], new: bool) -> Vec<u8> {
    let tag = if new { " new" } else if b.is_empty() || b.ends_with(b"\n") { "" } else { " +" };
    [b, block(newline(b), tag).as_bytes()].concat()
}

/// ищется блок целиком: если его правили руками, это уже не наше
fn cut_block(b: &[u8]) -> (Vec<u8>, bool) {
    for nl in ["\r\n", "\n"] {
        for tag in [" +", " new", ""] {
            let s = block(nl, tag);
            if let Some(i) = find(b, s.as_bytes()) {
                let tail = &b[i + s.len()..];
                // под блоком дописали своё: перевод строки остаётся, иначе две чужие строки склеятся в одну
                let gap = if tag == " +" && !tail.is_empty() { nl } else { "" };
                return ([&b[..i], gap.as_bytes(), tail].concat(), tag == " new");
            }
        }
    }
    (b.to_vec(), false)
}

/// файл, в который мы не пишем: нашего в нём нет, и убирать там нечего
fn alien(why: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }
fn is_alien(e: &io::Error) -> bool { e.kind() == io::ErrorKind::InvalidData }

/// ссылка на файл или папку, в том числе junction
fn is_link(p: &Path) -> bool { std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) }

/// файл человека; None — его нет. Слишком большой или в UTF-16 не трогаем
fn read(p: &Path) -> io::Result<Option<Vec<u8>>> {
    match std::fs::metadata(p) {
        // ссылка на отключённый диск: файл есть, просто не здесь, и заменять её своим нельзя
        Err(e) if e.kind() == io::ErrorKind::NotFound => return if is_link(p) { Err(alien("ссылка ведёт в никуда")) } else { Ok(None) },
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() || m.len() > 4 << 20 => return Err(alien("не обычный файл")),
        Ok(_) => {}
    }
    let b = std::fs::read(p)?;
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) { return Err(alien("файл в UTF-16")); }
    Ok(Some(b))
}

/// записать целиком или никак. Если файл — ссылка (настройки хранят в другой папке), пишем туда, куда она ведёт
fn write(p: &Path, b: &[u8]) -> io::Result<()> {
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if std::fs::read(&p).is_ok_and(|old| old == b) { return Ok(()); }
    let tmp = p.with_extension(format!("mimios{}", std::process::id()));
    // на диск до переименования: иначе после отключения света на месте файла человека окажется пустой
    let save = || { use io::Write; let mut f = std::fs::File::create(&tmp)?; f.write_all(b)?; f.sync_all() };
    let r = save().and_then(|_| std::fs::rename(&tmp, &p));
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

/// заменить наше в чужом файле: None — убрать, Some — поставить заново
fn patch(p: &Path, cut: impl Fn(&[u8]) -> (Vec<u8>, bool), add: Option<&dyn Fn(&[u8], bool) -> Vec<u8>>) -> io::Result<()> {
    let old = match read(p) { Err(e) if add.is_none() && is_alien(&e) => return Ok(()), r => r? };
    let (rest, new) = cut(old.as_deref().unwrap_or(b""));
    let new = (new || old.is_none()) && rest.is_empty();
    match add {
        Some(f) => write(p, &f(&rest, new)),
        None if old.is_none() => Ok(()),
        // ссылку ставил человек: файл за ней пустеет, а она остаётся
        None if new && !is_link(p) => std::fs::remove_file(p),
        None => write(p, &rest),
    }
}

/// наш ли это файл; чужой с таким же именем не трогаем
fn ours(p: &Path) -> io::Result<Option<bool>> {
    match read(p)? {
        None => Ok(None),
        Some(b) if b.starts_with(SIGN.as_bytes()) => Ok(Some(find(&b, NEW_DIR.as_bytes()).is_some())),
        Some(_) => Err(alien("mimios.css создан не MimiOS")),
    }
}

/// осталось ли в профиле хоть что-то наше
fn has_ours(profile: &Path) -> bool {
    let dir = profile.join("chrome");
    let line = |p: PathBuf, cut: &dyn Fn(&[u8]) -> (Vec<u8>, bool)| matches!(read(&p), Ok(Some(b)) if cut(&b).0 != b);
    line(profile.join("user.js"), &cut_block) || FILES.iter().any(|(user, css)| matches!(ours(&dir.join(css)), Ok(Some(_))) || line(dir.join(user), &|b| cut_import(b, css)))
}

/// поставить цвета в профиль
pub fn put(profile: &Path, chrome: &str, page: &str) -> io::Result<()> {
    let dir = profile.join("chrome");
    // exists() на оборванной ссылке ответил бы «нет», и откат удалил бы её как свою папку
    let (had, fresh) = (has_ours(profile), std::fs::symlink_metadata(&dir).is_err());
    let r = fill(profile, &dir, fresh, chrome, page);
    // не вышло целиком — не оставлять половину. Где цвета уже стояли, остаются прежние
    if r.is_err() && !had {
        let _ = take(profile);
        if fresh { let _ = std::fs::remove_dir(&dir); }
    }
    r
}

fn fill(profile: &Path, dir: &Path, fresh: bool, chrome: &str, page: &str) -> io::Result<()> {
    if fresh { std::fs::create_dir(dir)?; }
    let mut mark = fresh;
    for (_, css) in FILES { mark |= ours(&dir.join(css))?.unwrap_or(false); }
    // сначала цвета, потом ссылки на них: прерванная запись не оставит ссылку в пустоту
    for ((_, css), body) in FILES.iter().zip([chrome, page]) {
        write(&dir.join(css), format!("{SIGN}\n{}{body}", if mark { format!("{NEW_DIR}\n") } else { String::new() }).as_bytes())?;
    }
    for (user, css) in FILES { patch(&dir.join(user), |b| cut_import(b, css), Some(&|b: &[u8], new| add_import(b, css, new)))?; }
    patch(&profile.join("user.js"), cut_block, Some(&add_block))
}

/// убрать своё. Файл, который не поддался, не мешает убрать остальное; вернётся первая ошибка
pub fn take(profile: &Path) -> io::Result<()> {
    let dir = profile.join("chrome");
    let mut r = patch(&profile.join("user.js"), cut_block, None);
    for (user, css) in FILES { r = r.and(patch(&dir.join(user), |b| cut_import(b, css), None)); }
    let mut fresh = false;
    for (_, css) in FILES {
        match ours(&dir.join(css)) {
            Ok(Some(f)) => { fresh |= f; r = r.and(std::fs::remove_file(dir.join(css))); }
            Err(e) if !is_alien(&e) => r = r.and(Err(e)),
            _ => {}
        }
    }
    // непустую папку Windows не удалит, а вместо ссылки на папку удалила бы саму ссылку
    if fresh && !is_link(&dir) { let _ = std::fs::remove_dir(&dir); }
    r
}

// ------------------------------------------------------------------ цвета

fn hex(c: Rgba) -> String { format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2) }

/// обе темы сразу: Firefox сам берёт нужную, когда MimiOS светлеет или темнеет
fn vars(l: &Pal, d: &Pal, list: &[(&str, fn(&Pal) -> Rgba)]) -> String {
    list.iter().map(|(n, f)| format!("    --{n}: light-dark({}, {}) !important;\n", hex(f(l)), hex(f(d)))).collect()
}

const ACCENT: &[(&str, fn(&Pal) -> Rgba)] = &[
    ("color-accent-primary", |p| p.accent), ("color-accent-primary-hover", |p| p.accent.mix(p.ink, 0.12)),
    ("color-accent-primary-active", |p| p.accent.mix(p.ink, 0.24)), ("color-accent-primary-selected", |p| p.accent),
    ("button-text-color-primary", |p| p.on_accent),
];

/// окно Firefox. Имена переменных взяты из Firefox 162. Если в нём выбрана тема из каталога дополнений, остаётся она.
/// Приватное окно не трогаем: его узнают по тёмно-фиолетовому цвету
pub fn chrome_css(l: &Pal, d: &Pal) -> String {
    let main: &[(&str, fn(&Pal) -> Rgba)] = &[
        ("toolbox-background-color", |p| if p.dark { p.bg } else { p.press }), ("toolbox-background-color-inactive", |p| if p.dark { p.bg } else { p.press }),
        ("toolbox-text-color", |p| p.ink), ("toolbox-text-color-inactive", |p| p.muted),
        ("toolbar-background-color", |p| if p.dark { p.surface } else { p.bg }), ("toolbar-text-color", |p| p.ink),
        ("toolbar-field-background-color", |p| if p.dark { p.hover } else { p.card }), ("toolbar-field-background-color-focus", |p| p.card),
        ("toolbar-field-text-color", |p| p.ink), ("toolbar-field-text-color-focus", |p| p.ink), ("toolbar-field-border-color", |p| p.line),
        ("toolbarbutton-icon-fill", |p| if p.dark { p.ink } else { p.muted }), ("toolbarbutton-icon-fill-attention", |p| p.accent),
        ("tab-background-color-selected", |p| if p.dark { p.press } else { p.card }), ("tab-text-color-selected", |p| p.ink),
        ("tab-border-color-selected-leading", |p| p.accent), ("tab-border-color-selected-trailing", |p| p.accent),
        ("popup-background-color", |p| p.card), ("popup-border-color", |p| p.line), ("panel-background-color", |p| p.card), ("panel-text-color", |p| p.ink),
        ("sidebar-background-color", |p| p.bg), ("sidebar-text-color", |p| p.ink), ("chrome-content-separator-color", |p| p.line),
        ("text-color", |p| p.ink), ("button-text-color", |p| p.ink), ("input-background-color", |p| p.card),
    ];
    format!("@media not (forced-colors) {{\n@supports (color: light-dark(red, red)) {{\n  :root:is([theme-in-app], :not([lwtheme])):not([privatebrowsingmode=\"temporary\"]) {{\n{}{}    --toolbox-background-gradient: none !important;\n    --tab-background-color: transparent !important;\n    --toolbarbutton-background-color-hover: color-mix(in srgb, var(--color-accent-primary) 20%, transparent) !important;\n    --toolbarbutton-background-color-active: color-mix(in srgb, var(--color-accent-primary) 34%, transparent) !important;\n  }}\n}}\n}}\n", vars(l, d, main), vars(l, d, ACCENT))
}

/// новая вкладка, настройки и дополнения. На сайты не действует
pub fn page_css(l: &Pal, d: &Pal) -> String {
    let main: &[(&str, fn(&Pal) -> Rgba)] = &[("background-color-canvas", |p| p.bg), ("background-color-box", |p| p.card)];
    let at = ["about:newtab", "about:home", "about:preferences", "about:settings", "about:addons"].map(|u| format!("url-prefix(\"{u}\")")).join(", ");
    format!("@-moz-document {at} {{\n@media not (forced-colors) {{\n  :root:not([lwt-newtab]) {{\n{}{}  }}\n}}\n}}\n", vars(l, d, main), vars(l, d, ACCENT))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// своя папка на каждый тест; настоящий профиль не участвует
    struct Tmp(PathBuf);
    impl Tmp { fn new(n: &str) -> Self { let p = std::env::temp_dir().join(format!("mimi_skin_{n}_{}", std::process::id())); let _ = std::fs::remove_dir_all(&p); std::fs::create_dir_all(&p).unwrap(); Tmp(p) } }
    impl Drop for Tmp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    fn names(d: &Path) -> Vec<String> { let mut v: Vec<_> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect(); v.sort(); v }

    #[test]
    fn someone_elses_text_survives() {
        for s in ["", "a{}", "a{}\n", "\r\n", "@charset \"utf-8\";\r\n@import \"x.css\";\r\na{}", "@charset \"utf-8\"; a{}", "\u{feff}b{}\n", "@charset \"utf-8", "// x\nuser_pref(\"a\", 1);", "user_pref(\"a\", 1);\r\n\r\n"] {
            for new in [false, true] {
                let a = add_import(s.as_bytes(), "mimios.css", new);
                assert_eq!(cut_import(&a, "mimios.css"), (s.as_bytes().to_vec(), new), "{s:?}");
            }
            let b = add_block(s.as_bytes(), false);
            assert_eq!(cut_block(&b), (s.as_bytes().to_vec(), false), "{s:?}");
        }
        let a = String::from_utf8(add_import("@charset \"utf-8\";\na{}".as_bytes(), "mimios.css", false)).unwrap();
        assert!(a.starts_with("@charset \"utf-8\";\n@import url(\"mimios.css\");"), "{a}");
    }

    #[test]
    fn clean_profile_comes_back_clean() {
        let t = Tmp::new("clean");
        for _ in 0..3 { put(&t.0, "a{}", "b{}").unwrap(); }
        assert_eq!(names(&t.0), ["chrome", "user.js"]);
        assert_eq!(names(&t.0.join("chrome")), ["mimios-page.css", "mimios.css", "userChrome.css", "userContent.css"]);
        assert_eq!(std::fs::read_to_string(t.0.join("user.js")).unwrap().matches(PREF).count(), 1);
        take(&t.0).unwrap();
        assert!(names(&t.0).is_empty());
        take(&t.0).unwrap();
    }

    #[test]
    fn own_styles_stay() {
        let t = Tmp::new("own");
        let c = t.0.join("chrome");
        std::fs::create_dir(&c).unwrap();
        std::fs::write(c.join("userChrome.css"), "#x { color: red }").unwrap();
        std::fs::write(t.0.join("user.js"), "user_pref(\"a\", 1);").unwrap();
        put(&t.0, "a{}", "b{}").unwrap();
        // человек дописал своё, пока тема стояла
        let u = std::fs::read_to_string(c.join("userChrome.css")).unwrap();
        assert!(u.starts_with("@import url(\"mimios.css\");") && u.ends_with("#x { color: red }"));
        std::fs::write(c.join("userContent.css"), std::fs::read_to_string(c.join("userContent.css")).unwrap() + "p{}").unwrap();
        put(&t.0, "c{}", "d{}").unwrap();
        take(&t.0).unwrap();
        assert_eq!(names(&c), ["userChrome.css", "userContent.css"]);
        assert_eq!(std::fs::read_to_string(c.join("userChrome.css")).unwrap(), "#x { color: red }");
        assert_eq!(std::fs::read_to_string(c.join("userContent.css")).unwrap(), "p{}");
        assert_eq!(std::fs::read_to_string(t.0.join("user.js")).unwrap(), "user_pref(\"a\", 1);");
    }

    #[test]
    fn foreign_file_is_not_overwritten() {
        let t = Tmp::new("foreign");
        let c = t.0.join("chrome");
        std::fs::create_dir(&c).unwrap();
        std::fs::write(c.join("mimios.css"), "мой файл").unwrap();
        assert!(put(&t.0, "a{}", "b{}").is_err());
        take(&t.0).unwrap();
        assert_eq!(names(&c), ["mimios.css"]);
        assert_eq!(std::fs::read_to_string(c.join("mimios.css")).unwrap(), "мой файл");
        std::fs::remove_file(c.join("mimios.css")).unwrap();
        std::fs::write(c.join("userChrome.css"), [0xFF, 0xFE, 0x61, 0]).unwrap();
        assert!(put(&t.0, "a{}", "b{}").is_err());
        assert_eq!(std::fs::read(c.join("userChrome.css")).unwrap(), [0xFF, 0xFE, 0x61, 0]);
    }

    /// всё, что лежит в папке: путь, содержимое и время записи
    fn tree(d: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
        let mut v = Vec::new();
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            v.push((p.clone(), if p.is_file() { std::fs::read(&p).unwrap() } else { Vec::new() }, std::fs::metadata(&p).unwrap().modified().unwrap()));
            if p.is_dir() { v.extend(tree(&p)); }
        }
        v.sort();
        v
    }
    /// папка Firefox с профилями; в profiles.ini записан только первый
    fn firefox(t: &Tmp, dirs: &[&str]) -> Vec<PathBuf> {
        std::fs::write(t.0.join("profiles.ini"), format!("[Profile0]\nIsRelative=1\nPath=Profiles/{}\n", dirs[0])).unwrap();
        dirs.iter().map(|n| { let p = t.0.join("Profiles").join(n); std::fs::create_dir_all(&p).unwrap(); p }).collect()
    }
    fn go(t: &Tmp, on: bool) -> u32 { sync_in(std::slice::from_ref(&t.0), on, "a{}", "b{}") }

    #[test]
    fn lines_added_below_stay_lines() {
        let b = [&add_block("// моё".as_bytes(), false)[..], b"user_pref(\"b\", 2);\n"].concat();
        assert_eq!(String::from_utf8(cut_block(&b).0).unwrap(), "// моё\nuser_pref(\"b\", 2);\n");
        // файл начинали мы, но с чужой строкой он уже не наш и остаётся
        let b = [&add_block(b"", true)[..], b"user_pref(\"b\", 2);\n"].concat();
        assert_eq!(cut_block(&b).0, b"user_pref(\"b\", 2);\n");
    }

    /// оболочка зовёт `--looks skin` и тогда, когда цвета выключены: чужой профиль при этом не меняется ни на байт
    #[test]
    fn switched_off_touches_nothing() {
        let t = Tmp::new("off");
        let p = firefox(&t, &["a.default", "b"]);
        std::fs::create_dir(p[1].join("chrome")).unwrap();
        std::fs::write(p[1].join("chrome").join("userChrome.css"), "#x{}").unwrap();
        for (n, s) in [("user.js", "// моё"), ("prefs.js", PREF)] { std::fs::write(p[1].join(n), s).unwrap(); }
        std::fs::write(p[0].join("user.js"), "").unwrap();
        std::fs::create_dir(p[0].join("chrome")).unwrap();
        let was = tree(&t.0);
        assert_eq!(go(&t, false), 0);
        assert_eq!(tree(&t.0), was);
        // профилей нет вовсе
        let e = Tmp::new("none");
        assert_eq!((go(&e, false), go(&e, true)), (NO_PROFILE, NO_PROFILE));
        assert!(names(&e.0).is_empty());
    }

    /// Firefox переписал profiles.ini на новый профиль: из прежнего цвета тоже уходят
    #[test]
    fn forgotten_profile_is_cleaned() {
        let t = Tmp::new("groups");
        let p = firefox(&t, &["old", "new", "alien"]);
        std::fs::create_dir(p[2].join("chrome")).unwrap();
        std::fs::write(p[2].join("chrome").join("userChrome.css"), "#x{}").unwrap();
        assert_eq!(go(&t, true), 0);
        firefox(&t, &["new"]);
        assert_eq!(sync_in(std::slice::from_ref(&t.0), true, "c{}", "d{}"), 0);
        for d in &p[..2] { assert!(std::fs::read_to_string(d.join("chrome").join("mimios.css")).unwrap().ends_with("c{}")); }
        assert_eq!(go(&t, false), 0);
        assert!(names(&p[0]).is_empty() && names(&p[1]).is_empty());
        assert_eq!(names(&p[2].join("chrome")), ["userChrome.css"]);
    }

    /// не получилось включить — в профиле не остаётся половины
    #[test]
    fn failed_put_leaves_no_half() {
        for n in ["bare", "chrome"] {
            let t = Tmp::new(&format!("half_{n}"));
            if n == "chrome" { std::fs::create_dir(t.0.join("chrome")).unwrap(); std::fs::write(t.0.join("chrome").join("userChrome.css"), "#x{}").unwrap(); }
            // последний файл в UTF-16: до него всё уже записано
            std::fs::write(t.0.join("user.js"), [0xFF, 0xFE, 0x61, 0]).unwrap();
            assert!(put(&t.0, "a{}", "b{}").is_err());
            assert_eq!(names(&t.0), if n == "bare" { vec!["user.js"] } else { vec!["chrome", "user.js"] });
            if n == "chrome" { assert_eq!(names(&t.0.join("chrome")), ["userChrome.css"]); assert_eq!(std::fs::read(t.0.join("chrome").join("userChrome.css")).unwrap(), b"#x{}"); }
            assert_eq!(std::fs::read(t.0.join("user.js")).unwrap(), [0xFF, 0xFE, 0x61, 0]);
            // такой user.js и выключить не мешает
            take(&t.0).unwrap();
        }
    }

    /// файл занят другой программой: остальное убирается, а выключить потом можно ещё раз
    #[test]
    fn locked_file_does_not_stop_the_rest() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = Tmp::new("lock");
        let p = firefox(&t, &["a", "b"]);
        assert_eq!(go(&t, true), 0);
        firefox(&t, &["b"]);
        assert_eq!(go(&t, true), 0);
        let f = std::fs::OpenOptions::new().read(true).share_mode(0).open(p[0].join("user.js")).unwrap();
        assert_eq!(go(&t, false), FAILED);
        assert_eq!(names(&p[0]), ["user.js"]);
        assert!(names(&p[1]).is_empty());
        drop(f);
        assert_eq!(go(&t, false), 0);
        assert!(names(&p[0]).is_empty());
        // цвета уже стояли, а обновить их не дали: остаются прежние
        assert_eq!(go(&t, true), 0);
        let f = std::fs::OpenOptions::new().read(true).share_mode(1).open(p[1].join("chrome").join("mimios.css")).unwrap();
        assert_eq!(sync_in(std::slice::from_ref(&t.0), true, "c{}", "d{}"), FAILED);
        drop(f);
        assert!(std::fs::read_to_string(p[1].join("chrome").join("mimios.css")).unwrap().ends_with("a{}") && p[1].join("user.js").exists());
    }

    /// ссылка на папку: junction можно создать и без прав администратора
    fn junction(link: &Path, to: &Path) -> bool {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("cmd").raw_arg(format!("/c mklink /J \"{}\" \"{}\"", link.display(), to.display())).creation_flags(0x0800_0000).output().is_ok_and(|o| o.status.success())
    }

    #[test]
    fn links_stay_links() {
        let t = Tmp::new("links");
        let (p, far) = (t.0.join("profile"), t.0.join("far"));
        for d in [&p, &far] { std::fs::create_dir(d).unwrap(); }
        put(&p, "a{}", "b{}").unwrap();
        // человек перенёс папку chrome в другое место и оставил вместо неё ссылку
        for n in names(&p.join("chrome")) { std::fs::copy(p.join("chrome").join(&n), far.join(&n)).unwrap(); }
        std::fs::remove_dir_all(p.join("chrome")).unwrap();
        assert!(junction(&p.join("chrome"), &far));
        assert!(is_link(&p.join("chrome")));
        take(&p).unwrap();
        assert!(is_link(&p.join("chrome")) && names(&far).is_empty());
        // за ссылкой ничего нет: диск отключён. Ссылка остаётся как была
        std::fs::remove_dir(&far).unwrap();
        let was = names(&p);
        assert!(put(&p, "a{}", "b{}").is_err());
        take(&p).unwrap();
        assert!(is_link(&p.join("chrome")) && names(&p) == was);
        // то же с самим файлом: ссылка на файл без прав не создаётся, а на папку ведёт себя так же
        let q = t.0.join("q");
        std::fs::create_dir(&q).unwrap();
        std::fs::create_dir(&far).unwrap();
        assert!(junction(&q.join("user.js"), &far));
        std::fs::remove_dir(&far).unwrap();
        assert!(read(&q.join("user.js")).is_err_and(|e| is_alien(&e)));
        assert!(put(&q, "a{}", "b{}").is_err());
        assert_eq!(names(&q), ["user.js"]);
        assert!(is_link(&q.join("user.js")));
        std::fs::remove_dir(q.join("user.js")).unwrap();
        std::fs::remove_dir(p.join("chrome")).unwrap();
    }

    #[test]
    fn finds_profiles() {
        let t = Tmp::new("ini");
        for d in ["Profiles/a.default", "Profiles/b.default-release"] { std::fs::create_dir_all(t.0.join(d)).unwrap(); }
        std::fs::write(t.0.join("profiles.ini"), "[Install308046B0AF4A39CB]\r\nDefault=Profiles/b.default-release\r\nLocked=1\r\n\r\n[Profile1]\r\nName=default\r\nIsRelative=1\r\nPath=Profiles/a.default\r\nDefault=1\r\n\r\n[Profile2]\r\nIsRelative=1\r\nPath=../..\r\n\r\n[Profile3]\r\nIsRelative=0\r\nPath=Q:\\нет\r\n[General]\r\nVersion=2\r\n").unwrap();
        std::fs::write(t.0.join("installs.ini"), "[308046B0AF4A39CB]\nDefault=Profiles/b.default-release\n").unwrap();
        assert_eq!(profiles(&t.0), [t.0.join("Profiles").join("b.default-release"), t.0.join("Profiles").join("a.default")]);
        std::fs::write(t.0.join("profiles.ini"), [0u8, 255, 91, 10, 61]).unwrap();
        assert_eq!(profiles(&t.0).len(), 1);
    }

    #[test]
    fn colours_are_whole() {
        let (l, d) = (crate::gfx::palette(false, crate::look::BRAND), crate::gfx::palette(true, crate::look::BRAND));
        for s in [chrome_css(&l, &d), page_css(&l, &d)] {
            assert_eq!(s.matches('{').count(), s.matches('}').count());
            assert!(s.contains(&format!("--color-accent-primary: light-dark({}, {})", hex(l.accent), hex(d.accent))));
        }
        // приватное окно остаётся узнаваемым
        assert!(chrome_css(&l, &d).contains(r#":not([privatebrowsingmode="temporary"]) {"#));
        if let Ok(dir) = std::env::var("MIMI_SHOTS") { let _ = std::fs::write(format!("{dir}/mimios.css"), chrome_css(&l, &d)); let _ = std::fs::write(format!("{dir}/mimios-page.css"), page_css(&l, &d)); }
    }
}
