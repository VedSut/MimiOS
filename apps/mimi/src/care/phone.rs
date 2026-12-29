//! «Телефон рядом»: страница в домашней сети, через которую телефон отправляет и забирает файлы.
//! Работает, только пока открыта вкладка. Адрес содержит случайный ключ; файлы, которых не выбирали, не отдаются.

use crate::util::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RULE: &str = "MimiPhone";

#[derive(Default)]
pub struct Shared { pub give: Vec<PathBuf>, pub got: Vec<(PathBuf, u64)>, pub now: Option<(String, u64, u64)>, pub visits: usize }

pub struct Server { pub url: String, pub sh: Arc<Mutex<Shared>>, addr: std::net::SocketAddr, stop: Arc<AtomicBool> }

/// правило брандмауэра ставит оболочка: у неё есть права. Только домашняя сеть и только эта программа
pub fn firewall(on: bool) {
    // команды приходят из разных потоков: выполняем по одной, и всегда последнюю
    static WANT: AtomicBool = AtomicBool::new(false);
    static ONE: Mutex<()> = Mutex::new(());
    WANT.store(on, Ordering::SeqCst);
    let _one = ONE.lock();
    let on = WANT.load(Ordering::SeqCst);
    let name = format!("name={RULE}");
    run_capture("netsh.exe", &["advfirewall", "firewall", "delete", "rule", &name]);
    if on { run_capture("netsh.exe", &["advfirewall", "firewall", "add", "rule", &name, "dir=in", "action=allow", "protocol=TCP", "remoteip=localsubnet", "profile=any", &format!("program={}", mimi_exe().display())]); }
}
fn rule_ready() -> bool { run_capture("netsh.exe", &["advfirewall", "firewall", "show", "rule", &format!("name={RULE}")]).is_some_and(|r| r.0 == 0) }

fn token() -> String { (0..4).map(|_| format!("{:08x}", rand_u32())).collect::<String>()[..22].to_string() }

pub fn folder() -> PathBuf { home().join(r"Downloads\С телефона") }

/// адрес компьютера в домашней сети: адаптер с выходом в интернет
pub fn lan() -> Option<String> {
    let v = crate::sys::net::adapters();
    let ok = |a: &&crate::sys::net::Adapter| a.up && a.gateway && !a.ipv4.is_empty() && !a.ipv4.starts_with("169.254");
    v.iter().filter(ok).find(|a| a.wifi || !a.desc.to_lowercase().contains("virtual")).or_else(|| v.iter().find(ok)).map(|a| a.ipv4.clone())
}

/// запустить; занимает до нескольких секунд (правило брандмауэра), поэтому не в потоке окна
pub fn start() -> Result<Server, String> {
    let ip = lan().ok_or("Компьютер не подключён к домашней сети")?;
    shell_cmd("phone-on");
    for _ in 0..20 { if rule_ready() { break; } std::thread::sleep(Duration::from_millis(200)); }
    serve(&ip, folder())
}

fn serve(ip: &str, dir: PathBuf) -> Result<Server, String> {
    let l = TcpListener::bind((ip, 0)).map_err(|_| "Не получилось открыть страницу для телефона")?;
    let addr = l.local_addr().map_err(|e| e.to_string())?;
    let key = token();
    let s = Server { url: format!("http://{addr}/{key}/"), sh: Default::default(), addr, stop: Default::default() };
    let (sh, stop) = (s.sh.clone(), s.stop.clone());
    std::thread::spawn(move || {
        let busy = Arc::new(AtomicUsize::new(0));
        for c in l.incoming() {
            if stop.load(Ordering::SeqCst) { return; }
            let Ok(c) = c else { continue };
            if busy.load(Ordering::SeqCst) >= 12 { continue; }
            busy.fetch_add(1, Ordering::SeqCst);
            let (sh, stop, busy, key, dir) = (sh.clone(), stop.clone(), busy.clone(), key.clone(), dir.clone());
            std::thread::spawn(move || { let _ = answer(c, &key, &sh, &stop, &dir); busy.fetch_sub(1, Ordering::SeqCst); });
        }
    });
    Ok(s)
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // разбудить ожидание, чтобы порт закрылся сразу
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(300));
    }
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let h = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match h { Some(v) => { o.push(v); i += 3; } None => { o.push(b[i]); i += 1; } }
    }
    String::from_utf8_lossy(&o).into_owned()
}
fn escape(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
fn json(s: &str) -> String { let mut o = String::from("\""); for c in s.chars() { match c { '"' | '\\' => { o.push('\\'); o.push(c); } c if (c as u32) < 32 || c == '<' => o.push_str(&format!("\\u{:04x}", c as u32)), c => o.push(c) } } o.push('"'); o }

/// имя файла от телефона: без папок и без того, что Windows не принимает
pub fn clean(n: &str) -> String {
    let n: String = n.chars().map(|c| if (c as u32) < 32 || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let n = n.trim_matches([' ', '.']);
    // длинное имя сокращается, а расширение остаётся
    let (a, ext) = n.rsplit_once('.').filter(|x| x.1.chars().count() <= 16).map_or((n, String::new()), |(a, e)| (a, format!(".{e}")));
    let n = (a.chars().take(120 - ext.chars().count()).collect::<String>() + &ext).trim_end_matches([' ', '.']).to_string();
    let stem = n.split('.').next().unwrap_or("").trim().to_uppercase();
    let dev = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
    if n.is_empty() || dev { format!("Файл {n}").trim().to_string() } else { n }
}

/// свободное имя: «фото.jpg», «фото (2).jpg»…
pub fn free(dir: &Path, n: &str) -> PathBuf {
    let (a, b) = n.rsplit_once('.').map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((n.to_string(), String::new()));
    (1..).map(|i| dir.join(if i == 1 { n.to_string() } else { format!("{a} ({i}){b}") })).find(|p| !p.exists()).unwrap()
}

fn say(c: &mut TcpStream, code: &str, ty: &str, body: &[u8]) -> std::io::Result<()> {
    write!(c, "HTTP/1.1 {code}\r\nContent-Type: {ty}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", body.len())?;
    c.write_all(body)
}

fn answer(mut c: TcpStream, key: &str, sh: &Mutex<Shared>, stop: &AtomicBool, dir: &Path) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(20)))?;
    c.set_write_timeout(Some(Duration::from_secs(20)))?;
    let mut buf = Vec::new();
    let mut b = [0u8; 4096];
    let end = loop {
        let n = c.read(&mut b)?;
        if n == 0 { return Ok(()); }
        buf.extend(&b[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i; }
        if buf.len() > 16384 { return Ok(()); }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let text = "text/plain; charset=utf-8";
    let Some(rest) = path.strip_prefix('/').and_then(|p| p.strip_prefix(key)).and_then(|p| p.strip_prefix('/')) else { return say(&mut c, "404 Not Found", text, b"") };
    let field = |k: &str| head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string()));
    match (method, rest) {
        ("GET", "") => { if let Ok(mut s) = sh.lock() { s.visits += 1; } say(&mut c, "200 OK", "text/html; charset=utf-8", include_str!("phone.html").as_bytes()) }
        ("GET", "list") => {
            let v: Vec<String> = sh.lock().map(|s| s.give.iter().map(|p| format!("{{\"n\":{},\"s\":{}}}", json(&p.file_name().unwrap_or_default().to_string_lossy()), json(&fmt_size(p.metadata().map(|m| m.len()).unwrap_or(0))))).collect()).unwrap_or_default();
            say(&mut c, "200 OK", "application/json; charset=utf-8", format!("[{}]", v.join(",")).as_bytes())
        }
        ("GET", r) if r.starts_with("f/") => {
            let p = r[2..].parse::<usize>().ok().and_then(|i| sh.lock().ok().and_then(|s| s.give.get(i).cloned()));
            let Some((p, mut f)) = p.and_then(|p| std::fs::File::open(&p).ok().map(|f| (p, f))) else { return say(&mut c, "404 Not Found", text, b"") };
            let n = f.metadata()?.len();
            write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {n}\r\nContent-Disposition: attachment; filename*=UTF-8''{}\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", escape(&p.file_name().unwrap_or_default().to_string_lossy()))?;
            let mut b = vec![0u8; 1 << 17];
            loop { let k = f.read(&mut b)?; if k == 0 || stop.load(Ordering::SeqCst) { return Ok(()); } c.write_all(&b[..k])?; }
        }
        ("POST", r) if r.starts_with("up?n=") => {
            let Some(size) = field("Content-Length").and_then(|v| v.parse::<u64>().ok()) else { return say(&mut c, "411 Length Required", text, b"") };
            std::fs::create_dir_all(dir)?;
            if room(dir).is_some_and(|r| r < size.saturating_add(1 << 30)) { return say(&mut c, "507 Insufficient Storage", text, "На компьютере мало места".as_bytes()); }
            let name = clean(&unescape(&r[5..]));
            let part = dir.join(format!("{}.part", token()));
            let r = (|| -> std::io::Result<()> {
                let mut f = std::fs::File::create(&part)?;
                let mut done = 0u64;
                let mut chunk = buf[end + 4..].to_vec();
                let mut b = vec![0u8; 1 << 17];
                loop {
                    chunk.truncate((size - done).min(chunk.len() as u64) as usize);
                    f.write_all(&chunk)?;
                    done += chunk.len() as u64;
                    if let Ok(mut s) = sh.lock() { s.now = Some((name.clone(), done, size)); }
                    if done >= size { return Ok(()); }
                    let n = c.read(&mut b)?;
                    if n == 0 || stop.load(Ordering::SeqCst) { return Err(std::io::ErrorKind::UnexpectedEof.into()); }
                    chunk = b[..n].to_vec();
                }
            })();
            // имя занимаем под замком: два одинаковых файла сразу не затрут друг друга
            let mut s = sh.lock().map_err(|_| std::io::ErrorKind::Other)?;
            s.now = None;
            let to = free(dir, &name);
            if let Err(e) = r.and_then(|_| std::fs::rename(&part, &to)) { let _ = std::fs::remove_file(&part); return Err(e); }
            s.got.insert(0, (to, size));
            drop(s);
            say(&mut c, "200 OK", text, b"ok")
        }
        _ => say(&mut c, "404 Not Found", text, b""),
    }
}

pub fn room(p: &Path) -> Option<u64> {
    let mut a = 0u64;
    (unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide(&p.to_string_lossy()).as_ptr(), &mut a, std::ptr::null_mut(), std::ptr::null_mut()) } != 0).then_some(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ask(s: &Server, req: &[u8]) -> Vec<u8> { let mut c = TcpStream::connect(s.addr).unwrap(); c.write_all(req).unwrap(); let mut v = Vec::new(); let _ = c.read_to_end(&mut v); v }

    #[test]
    fn sends_both_ways() {
        let d = std::env::temp_dir().join("mimi_phone_test");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let s = serve("127.0.0.1", d.join("in")).unwrap();
        let key = s.url.trim_end_matches('/').rsplit('/').next().unwrap().to_string();
        let ok = |v: &[u8]| v.starts_with(b"HTTP/1.1 200");
        assert!(ok(&ask(&s, format!("GET /{key}/ HTTP/1.1\r\n\r\n").as_bytes())));
        for bad in ["/", "/x/", "/list", &format!("/{key}x/"), &format!("/{key}/f/0"), &format!("/{key}/../a")] { assert!(!ok(&ask(&s, format!("GET {bad} HTTP/1.1\r\n\r\n").as_bytes())), "{bad}"); }
        // с телефона: опасное имя, повтор имени, оборванная передача
        let body = vec![7u8; 300_000];
        let up = |n: &str, len: usize| { let mut r = format!("POST /{key}/up?n={} HTTP/1.1\r\ncontent-length: {len}\r\n\r\n", escape(n)).into_bytes(); r.extend(&body); r };
        assert!(ok(&ask(&s, &up(r"..\..\фото.jpg", body.len()))) && ok(&ask(&s, &up(r"..\..\фото.jpg", body.len()))));
        let mut c = TcpStream::connect(s.addr).unwrap(); c.write_all(&up("обрыв.bin", body.len() + 5)).unwrap(); drop(c);
        std::thread::sleep(Duration::from_millis(300));
        let mut v: Vec<_> = std::fs::read_dir(d.join("in")).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.metadata().unwrap().len())).collect();
        v.sort();
        assert_eq!(v, [("_.._фото (2).jpg".to_string(), 300_000), ("_.._фото.jpg".to_string(), 300_000)]);
        // на телефон
        std::fs::write(d.join("песня <1>.txt".replace(['<', '>'], "_")), "привет").unwrap();
        s.sh.lock().unwrap().give.push(d.join("песня _1_.txt"));
        assert!(ask(&s, format!("GET /{key}/f/0 HTTP/1.1\r\n\r\n").as_bytes()).ends_with("привет".as_bytes()));
        assert!(String::from_utf8_lossy(&ask(&s, format!("GET /{key}/list HTTP/1.1\r\n\r\n").as_bytes())).contains("песня _1_.txt"));
        assert_eq!((clean("con.txt").as_str(), clean("..").as_str(), clean("COM1.txt").as_str(), clean("COMB.txt").as_str()), ("Файл con.txt", "Файл", "Файл COM1.txt", "COMB.txt"));
        assert_eq!(clean(&("ж".repeat(200) + ".jpg")), "ж".repeat(116) + ".jpg");
        assert_eq!((clean(&"a".repeat(200)).len(), clean(&("a. ".to_string() + &"b".repeat(200))).len()), (120, 120));
        assert!(super::super::qr::make("http://255.255.255.255:65535/0123456789012345678901/").is_some());
        let a = s.addr;
        drop(s);
        std::thread::sleep(Duration::from_millis(200));
        assert!(TcpStream::connect_timeout(&a, Duration::from_millis(500)).is_err(), "после закрытия вкладки страница ещё работает");
        let _ = std::fs::remove_dir_all(d);
    }

    /// код для проверки настоящим считывателем: MIMI_SHOTS=папка
    #[test]
    fn qr_for_reader() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let t = "http://192.168.100.107:54321/a1b2c3d4e5f60718293a4b/";
        let m = super::super::qr::make(t).unwrap();
        std::fs::write(format!("{dir}/qr.txt"), format!("{t}\n{}", m.iter().map(|b| if *b { '1' } else { '0' }).collect::<String>())).unwrap();
    }
}

#[cfg(test)]
pub fn test_server(url: &str) -> Server { let mut s = serve("127.0.0.1", std::env::temp_dir()).unwrap(); s.url = url.into(); s }
