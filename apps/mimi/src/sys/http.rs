//! HTTP(S) через WinHTTP: страницы и загрузка файлов с прогрессом (Mimi Store, Mimi Update).

use crate::util::wide;
use windows_sys::Win32::Networking::WinHttp::*;

const UA: &str = "MimiOS/1.0";

struct H(*mut core::ffi::c_void);
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { WinHttpCloseHandle(self.0); } } } }

/// разобрать https://host[:port]/path?query
fn split(url: &str) -> Option<(bool, String, u16, String)> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") { (true, r) } else if let Some(r) = url.strip_prefix("http://") { (false, r) } else { return None };
    let (hostport, path) = match rest.find('/') { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "/") };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse().ok()?),
        _ => (hostport, if secure { 443 } else { 80 }),
    };
    Some((secure, host.to_string(), port, path.to_string()))
}

/// открыть запрос и дождаться ответа; (сессия, соединение, запрос, код, длина, итоговый URL)
fn open(url: &str, accept: Option<&str>) -> Result<(H, H, H, u32, Option<u64>), String> {
    talk(url, &accept.map(|a| format!("Accept: {a}\r\n")).unwrap_or_default(), None)
}

/// тело запроса: начало, файл, конец. Файл идёт кусками, в память целиком не читается
pub struct Body<'a> { pub head: Vec<u8>, pub file: &'a mut std::fs::File, pub size: u64, pub tail: Vec<u8> }

/// запрос со своими заголовками; с телом — POST. Возвращает код ответа и текст
pub fn request(url: &str, headers: &str, body: Option<Body>) -> Result<(u32, String), String> {
    let (_s, _c, req, code, _) = talk(url, headers, body)?;
    let mut out = Vec::new();
    read_all(&req, |b| { out.extend_from_slice(b); if out.len() > 8 << 20 { Err("Ответ слишком большой".into()) } else { Ok(()) } })?;
    Ok((code, String::from_utf8_lossy(&out).into_owned()))
}

fn talk(url: &str, hdr: &str, body: Option<Body>) -> Result<(H, H, H, u32, Option<u64>), String> {
    let (secure, host, port, path) = split(url).ok_or("Неверный адрес")?;
    unsafe {
        let ses = H(WinHttpOpen(wide(UA).as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0));
        if ses.0.is_null() { return Err("Сеть недоступна".into()); }
        // таймауты: разрешение имени, соединение, отправка, приём (мс)
        WinHttpSetTimeouts(ses.0, 15000, 15000, 30000, if body.is_some() { 300000 } else { 60000 });
        let con = H(WinHttpConnect(ses.0, wide(&host).as_ptr(), port, 0));
        if con.0.is_null() { return Err("Нет связи с сервером".into()); }
        let req = H(WinHttpOpenRequest(con.0, wide(if body.is_some() { "POST" } else { "GET" }).as_ptr(), wide(&path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), if secure { WINHTTP_FLAG_SECURE } else { 0 }));
        if req.0.is_null() { return Err("Не получилось создать запрос".into()); }
        let hw = wide(hdr);
        let total = match &body { Some(b) => u32::try_from(b.head.len() as u64 + b.size + b.tail.len() as u64).map_err(|_| "Файл слишком большой")?, None => 0 };
        let ok = WinHttpSendRequest(req.0, if hdr.is_empty() { std::ptr::null() } else { hw.as_ptr() }, if hdr.is_empty() { 0 } else { u32::MAX }, std::ptr::null(), 0, total, 0) != 0
            && match body { Some(b) => send_body(&req, b)?, None => true }
            && WinHttpReceiveResponse(req.0, std::ptr::null_mut()) != 0;
        if !ok { return Err("Нет интернета или сервер не ответил".into()); }
        let mut code = 0u32;
        let mut sz = 4u32;
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, std::ptr::null(), &mut code as *mut u32 as *mut _, &mut sz, std::ptr::null_mut());
        let mut len = 0u64;
        let mut sz = 8u32;
        let has_len = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER64, std::ptr::null(), &mut len as *mut u64 as *mut _, &mut sz, std::ptr::null_mut()) != 0;
        Ok((ses, con, req, code, if has_len { Some(len) } else { None }))
    }
}

fn send_body(req: &H, b: Body) -> Result<bool, String> {
    use std::io::Read;
    let put = |d: &[u8]| { let mut at = 0; while at < d.len() { let mut n = 0u32; if unsafe { WinHttpWriteData(req.0, d[at..].as_ptr() as _, (d.len() - at) as u32, &mut n) } == 0 || n == 0 { return false; } at += n as usize; } true };
    if !put(&b.head) { return Ok(false); }
    let (mut left, mut buf) = (b.size, vec![0u8; 1 << 17]);
    while left > 0 {
        let k = left.min(buf.len() as u64) as usize;
        let n = b.file.read(&mut buf[..k]).map_err(|e| format!("Файл не читается: {e}"))?;
        if n == 0 { return Err("Файл изменился во время отправки".into()); }
        if !put(&buf[..n]) { return Ok(false); }
        left -= n as u64;
    }
    Ok(put(&b.tail))
}

fn read_all(req: &H, mut sink: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut n = 0u32;
        if unsafe { WinHttpReadData(req.0, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut n) } == 0 { return Err("Связь оборвалась".into()); }
        if n == 0 { return Ok(()); }
        sink(&buf[..n as usize])?;
    }
}

/// содержимое страницы (до 8 МБ)
pub fn get(url: &str, accept: Option<&str>) -> Result<Vec<u8>, String> {
    let (_s, _c, req, code, _) = open(url, accept)?;
    if code >= 400 { return Err(format!("Сервер ответил {code}")); }
    let mut out = Vec::new();
    read_all(&req, |b| { out.extend_from_slice(b); if out.len() > 8 << 20 { Err("Ответ слишком большой".into()) } else { Ok(()) } })?;
    Ok(out)
}

pub fn get_text(url: &str, accept: Option<&str>) -> Result<String, String> { get(url, accept).map(|b| String::from_utf8_lossy(&b).to_string()) }

/// скачать в файл; progress(скачано, всего) вызывается по ходу; cancel — прервать
pub fn download(url: &str, to: &std::path::Path, mut progress: impl FnMut(u64, Option<u64>), cancel: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    use std::io::Write;
    let (_s, _c, req, code, total) = open(url, None)?;
    if code >= 400 { return Err(format!("Сервер ответил {code}")); }
    let tmp = to.with_extension("part");
    let mut f = std::fs::File::create(&tmp).map_err(|e| format!("Не получилось создать файл: {e}"))?;
    let mut got = 0u64;
    let r = read_all(&req, |b| {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) { return Err("Отменено".into()); }
        f.write_all(b).map_err(|e| format!("Запись: {e}"))?;
        got += b.len() as u64;
        progress(got, total);
        Ok(())
    });
    drop(f);
    if let Err(e) = r { let _ = std::fs::remove_file(&tmp); return Err(e); }
    if let Some(t) = total { if got < t { let _ = std::fs::remove_file(&tmp); return Err("Файл скачался не полностью".into()); } }
    let _ = std::fs::remove_file(to);
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())
}

/// скачать с места from; sink(место в файле, кусок). Сервер без докачки присылает всё сначала: место снова пойдёт с нуля
#[allow(dead_code)] // зовёт apps/usb, который берёт этот файл через #[path]
pub fn stream(url: &str, from: u64, mut sink: impl FnMut(u64, &[u8]) -> Result<(), String>) -> Result<(), String> {
    let range = if from > 0 { format!("Range: bytes={from}-\r\n") } else { String::new() };
    let (_s, _c, req, code, _) = talk(url, &range, None)?;
    let mut at = match code { 206 => from, 200 => 0, c => return Err(format!("Сервер ответил {c}")) };
    read_all(&req, |b| { sink(at, b)?; at += b.len() as u64; Ok(()) })
}

/// значение "key": "…" из JSON (простой поиск, без разбора всего документа)
pub fn json_strings(json: &str, key: &str) -> Vec<String> {
    let pat = format!("\"{key}\"");
    let mut out = Vec::new();
    let mut rest = json;
    while let Some(i) = rest.find(&pat) {
        rest = &rest[i + pat.len()..];
        let t = rest.trim_start();
        let Some(t) = t.strip_prefix(':') else { continue };
        let t = t.trim_start();
        let Some(t) = t.strip_prefix('"') else { continue };
        let mut s = String::new();
        let mut esc = false;
        let mut it = t.chars();
        let mut high = 0u32;
        while let Some(c) = it.next() {
            if esc {
                esc = false;
                match c {
                    'n' => s.push('\n'),
                    't' => s.push('\t'),
                    'r' | 'b' | 'f' => {}
                    'u' => {
                        let hex: String = it.by_ref().take(4).collect();
                        let u = u32::from_str_radix(&hex, 16).unwrap_or(0xFFFD);
                        if (0xD800..0xDC00).contains(&u) { high = u; continue; }
                        let u = if (0xDC00..0xE000).contains(&u) && high != 0 { 0x10000 + ((high - 0xD800) << 10) + (u - 0xDC00) } else { u };
                        high = 0;
                        s.push(char::from_u32(u).unwrap_or('\u{FFFD}'));
                    }
                    c => s.push(c),
                }
            }
            else if c == '\\' { esc = true; }
            else if c == '"' { break; }
            else { s.push(c); }
        }
        out.push(s);
    }
    out
}
