//! «Проверить на VirusTotal»: считает контрольную сумму файла и открывает по ней страницу с отчётом.
//! Если есть ключ API и такого файла там ещё не видели, загружает его. Загруженное видят другие, поэтому
//! программы и архивы уходят сразу, а про всё остальное (документы, фото) сначала вопрос.

use crate::util::*;
use std::path::{Path, PathBuf};

const VERB: &str = r"Software\Classes\*\shell\MimiVirusTotal";
/// больше вкладок за раз не открываем
pub const MOST: usize = 5;

/// есть ли что проверять: от одного до пяти файлов, без папок и значков Windows
pub fn fits<P: AsRef<Path>>(v: &[P]) -> bool { !v.is_empty() && v.len() <= MOST && v.iter().all(|p| p.as_ref().is_file()) }

/// считает отдельный процесс с обычными правами: большой файл не задержит окно
pub fn check<P: AsRef<Path>>(v: &[P]) {
    let v: Vec<String> = v.iter().map(|p| p.as_ref().to_string_lossy().into_owned()).collect();
    let mut a = vec!["--virustotal"];
    a.extend(v.iter().map(|s| s.as_str()));
    spawn_mimi(&a);
}

fn page(sha: &str) -> String { format!("https://www.virustotal.com/gui/file/{}", sha.to_lowercase()) }

const API: &str = "https://www.virustotal.com/api/v3";
pub const KEY_PAGE: &str = "https://www.virustotal.com/gui/my-apikey";
/// больше VirusTotal не принимает
const LIMIT: u64 = 650 << 20;
const SURE: [&str; 27] = ["exe", "msi", "msix", "appx", "dll", "sys", "scr", "com", "pif", "cpl", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta", "jar", "apk", "lnk", "reg", "zip", "rar", "7z", "iso"];

/// ключ хранится зашифрованным для этой учётной записи Windows
pub fn key() -> Option<String> {
    let h = setting("VirusTotalKey").filter(|s| !s.is_empty())?;
    let b: Option<Vec<u8>> = (0..h.len() / 2).map(|i| u8::from_str_radix(h.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    String::from_utf8(crypt(&b?, false)?).ok()
}
pub fn set_key(k: &str) -> bool {
    let k = k.trim();
    if k.is_empty() { set_setting("VirusTotalKey", ""); return true; }
    if !looks_like_key(k) { return false; }
    let Some(b) = crypt(k.as_bytes(), true) else { return false };
    set_setting("VirusTotalKey", &b.iter().map(|b| format!("{b:02x}")).collect::<String>());
    true
}
fn looks_like_key(k: &str) -> bool { k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()) }

fn crypt(b: &[u8], lock: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Security::Cryptography::*;
    unsafe {
        let i = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
        let mut o: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        let n = std::ptr::null();
        let ok = if lock { CryptProtectData(&i, n, n as _, n as _, n as _, CRYPTPROTECT_UI_FORBIDDEN, &mut o) } else { CryptUnprotectData(&i, std::ptr::null_mut(), n as _, n as _, n as _, CRYPTPROTECT_UI_FORBIDDEN, &mut o) };
        if ok == 0 { return None; }
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        windows_sys::Win32::Foundation::LocalFree(o.pbData as _);
        Some(v)
    }
}

/// какую страницу открыть: готовый отчёт или проверку только что загруженного файла
fn report(p: &Path, name: &str, sha: &str) -> String {
    let old = page(sha);
    let Some(key) = key() else {
        if !flag("VirusTotalHint", false) { set_flag("VirusTotalHint", true); notify("Новые файлы могут загружаться сами", "Для этого нужен бесплатный ключ VirusTotal. Нажми, чтобы добавить.", "settings:guard", None); }
        return old;
    };
    let hdr = format!("x-apikey: {key}\r\n");
    let said = |code: u32| match code { 401 | 403 => "VirusTotal не принял ключ. Проверь его в разделе «Защита».".to_string(), 429 => "Кончился бесплатный лимит VirusTotal: 4 запроса в минуту, 500 в день. Попробуй позже.".into(), c => format!("VirusTotal ответил ошибкой {c}.") };
    let fail = |e: String| { notify("Файл не загружен", &format!("{name}: {e}"), "", None); old.clone() };
    match super::http::request(&format!("{API}/files/{sha}"), &hdr, None) {
        Ok((200, _)) => return old,
        Ok((404, _)) => {}
        Ok((c, _)) => return fail(said(c)),
        Err(e) => return fail(e),
    }
    let size = p.metadata().map(|m| m.len()).unwrap_or(0);
    if size > LIMIT { return fail("он больше 650 МБ, такие VirusTotal не принимает.".into()); }
    if !SURE.contains(&p.extension().unwrap_or_default().to_string_lossy().to_lowercase().as_str()) && !agree(name) { return old; }
    notify("Загружаю на VirusTotal", &format!("{name}, {}. Отчёт откроется сам.", fmt_size(size)), "", None);
    let to = if size <= 32 << 20 { format!("{API}/files") } else {
        match super::http::request(&format!("{API}/files/upload_url"), &hdr, None) {
            Ok((200, t)) => match super::http::json_strings(&t, "data").into_iter().next().and_then(|u| ours(&u)) { Some(u) => u, None => return fail("непонятный ответ VirusTotal.".into()) },
            Ok((c, _)) => return fail(said(c)),
            Err(e) => return fail(e),
        }
    };
    match upload(&to, &hdr, p, name) {
        Ok((200, t)) => match super::http::json_strings(&t, "id").into_iter().next() { Some(id) => analysis(&id), None => old },
        Ok((c, _)) => fail(said(c)),
        Err(e) => fail(e),
    }
}

fn analysis(id: &str) -> String { format!("https://www.virustotal.com/gui/file-analysis/{}", id.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>()) }

/// адрес для больших файлов даёт сам VirusTotal; отправляем только к нему и только с шифрованием
fn ours(u: &str) -> Option<String> {
    let r = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))?;
    let host = r.split('/').next()?;
    (host == "virustotal.com" || host.ends_with(".virustotal.com")).then(|| format!("https://{r}"))
}

fn upload(url: &str, hdr: &str, p: &Path, name: &str) -> Result<(u32, String), String> {
    let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    let b = format!("mimi{:08x}{:08x}{:08x}", rand_u32(), rand_u32(), rand_u32());
    let head = format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n", name.replace(['"', '\r', '\n'], "_")).into_bytes();
    let body = super::http::Body { head, file: &mut f, size, tail: format!("\r\n--{b}--\r\n").into_bytes() };
    super::http::request(url, &format!("{hdr}Content-Type: multipart/form-data; boundary={b}\r\n"), Some(body))
}

fn agree(name: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let t = format!("VirusTotal ещё не видел файл «{name}».\n\nЗагрузить его? Загруженные файлы могут увидеть другие люди, поэтому личные документы и фото лучше не отправлять.");
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(&t).as_ptr(), wide("Проверка на VirusTotal").as_ptr(), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST) == IDYES }
}

pub fn run(args: &[String]) {
    unsafe { windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), 2); }
    for a in args.iter().take(MOST) {
        let mut p = PathBuf::from(a);
        // у ярлыка проверяем программу, на которую он ведёт
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            if let Some(t) = crate::shell::apps::lnk_target(&p).map(|t| PathBuf::from(t.0)).filter(|t| t.is_file()) { p = t; }
        }
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if p.metadata().is_ok_and(|m| m.len() > 300 << 20) { notify("Готовлю проверку", &format!("{name}: файл большой, это займёт немного времени."), "", None); }
        match super::guard::sha256(&p) {
            Some(h) => { let u = report(&p, &name, &h); if !shell_open(&u, None, None, None) { notify("Не открылся браузер", "Проверь, какой браузер выбран основным.", "", None); } }
            None => notify("Файл не читается", &format!("{name}: он занят или защищён."), "", None),
        }
    }
}

/// пункт с тем же названием в обычном меню Windows: Проводник, окна открытия файлов, «Меню Windows»
pub fn register() {
    let ico = PathBuf::from(env("LOCALAPPDATA")).join(r"MimiOS\virustotal.ico");
    if !ico.exists() {
        if let Some(d) = ico.parent() { let _ = std::fs::create_dir_all(d); }
        if let Some(b) = make_ico() { let _ = std::fs::write(&ico, b); }
    }
    reg_set_str(HKCU, VERB, "MUIVerb", "Проверить на VirusTotal");
    reg_set_str(HKCU, VERB, "Icon", &ico.to_string_lossy());
    reg_set_str(HKCU, VERB, "MultiSelectModel", "Single");
    reg_set_str(HKCU, &format!(r"{VERB}\command"), "", &format!("\"{}\" --virustotal \"%1\"", mimi_exe().display()));
}
use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER as HKCU;

/// значок в трёх размерах, внутри PNG
fn make_ico() -> Option<Vec<u8>> {
    use crate::gfx::{Canvas, Rgba};
    let pics: Vec<(u32, Vec<u8>)> = [16u32, 24, 32].iter().filter_map(|n| {
        let mut c = Canvas::new(*n, *n, 1.0);
        crate::widgets::icon(&mut c, crate::widgets::Ic::VirusTotal, 0.0, 0.0, *n as f32, Rgba::rgb(57, 78, 255));
        Some((*n, c.pm.encode_png().ok()?))
    }).collect();
    let mut o = vec![0, 0, 1, 0, pics.len() as u8, 0];
    let mut at = 6 + 16 * pics.len() as u32;
    for (n, b) in &pics {
        o.extend([*n as u8, *n as u8, 0, 0, 1, 0, 32, 0]);
        o.extend((b.len() as u32).to_le_bytes());
        o.extend(at.to_le_bytes());
        at += b.len() as u32;
    }
    for (_, b) in pics { o.extend(b); }
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uploads_whole_file() {
        use std::io::{Read, Write};
        let f = std::env::temp_dir().join("mimi_vt_up.bin");
        let data: Vec<u8> = (0..700_000u32).map(|i| (i * 7) as u8).collect();
        std::fs::write(&f, &data).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let (mut v, mut b) = (Vec::new(), [0u8; 65536]);
            loop {
                let n = c.read(&mut b).unwrap(); v.extend(&b[..n]);
                let Some(i) = v.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                let h = String::from_utf8_lossy(&v[..i]).to_string();
                let len: usize = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|s| s.parse().unwrap())).unwrap();
                if v.len() >= i + 4 + len { c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 42\r\n\r\n{\"data\": {\"type\": \"analysis\", \"id\": \"a=\"}} ").unwrap(); return (h, v[i + 4..].to_vec()); }
            }
        });
        let r = upload(&url, "x-apikey: test\r\n", &f, "a \"b\".exe").unwrap();
        let (h, b) = t.join().unwrap();
        assert!(h.starts_with("POST /api ") && h.contains("x-apikey: test"));
        let i = b.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(&b[i..i + data.len()], &data[..]);
        assert!(String::from_utf8_lossy(&b[..i]).contains("name=\"file\"; filename=\"a _b_.exe\""));
        assert_eq!(r.0, 200);
        assert_eq!(analysis(&crate::sys::http::json_strings(&r.1, "id")[0]), "https://www.virustotal.com/gui/file-analysis/a%3D");
        let _ = std::fs::remove_file(f);
    }
    #[test]
    fn keeps_the_key() {
        let k = "0123456789abcdef".repeat(4);
        assert!(looks_like_key(&k) && !looks_like_key("abc") && !looks_like_key(&"я".repeat(32)));
        let e = crypt(k.as_bytes(), true).unwrap();
        assert!(!e.windows(8).any(|w| w == b"01234567"));
        assert_eq!(crypt(&e, false).unwrap(), k.as_bytes());
        assert_eq!(ours("http://www.virustotal.com/_ah/upload/x/").as_deref(), Some("https://www.virustotal.com/_ah/upload/x/"));
        assert!(ours("https://virustotal.com.evil.ru/x").is_none() && ours("https://evil.ru/virustotal.com").is_none());
    }
    /// настоящий сервер с заведомо неверным ключом: связь и заголовок работают
    #[test]
    #[ignore = "нужен интернет"]
    fn real_server() {
        let r = crate::sys::http::request(&format!("{API}/files/275a021bbfb6489e54d471899f7db9d1663fc695ec2fe2a2c4538aabf651fd0f"), &format!("x-apikey: {}\r\n", "0".repeat(64)), None).unwrap();
        println!("{r:?}");
        assert_eq!(r.0, 401);
    }

    #[test]
    fn known_file() {
        let d = std::env::temp_dir().join("mimi_vt_test");
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a b.txt");
        std::fs::write(&f, "abc").unwrap();
        assert_eq!(page(&crate::sys::guard::sha256(&f).unwrap()), "https://www.virustotal.com/gui/file/ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(fits(&[&f]) && !fits(&[&d]) && !fits::<PathBuf>(&[]) && !fits(&["::{645FF040}"]) && !fits(&vec![&f; 6]));
        let i = make_ico().unwrap();
        assert_eq!((i[4], &i[54..58]), (3, &b"\x89PNG"[..]));
        if let Ok(s) = std::env::var("MIMI_SHOTS") {
            let mut c = crate::gfx::Canvas::new(400, 100, 1.0);
            c.clear(crate::gfx::Rgba::rgb(255, 255, 255));
            for (n, k) in [(crate::widgets::Ic::VirusTotal, 0), (crate::widgets::Ic::Shield, 1), (crate::widgets::Ic::Copy, 2), (crate::widgets::Ic::Info, 3)] { crate::widgets::icon(&mut c, n, 10.0 + k as f32 * 90.0, 10.0, 72.0, crate::gfx::Rgba::rgb(74, 47, 40)); }
            c.pm.save_png(format!("{s}/vt.png")).unwrap();
            std::fs::write(format!("{s}/vt.ico"), i).unwrap();
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
