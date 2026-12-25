//! Связь вне дома: компьютер сам держит соединение с посредником и по его вызову открывает по одному на каждое соединение телефона.
//!
//! Посредник (`apps/relay`) пересылает байты, как провод: рукопожатие и шифр из `wire` идут внутри, поэтому читать или подменять их он
//! не может. Подключить новый телефон этим путём нельзя, только работать с уже подключённым. Описание — apps/phone/PROTOCOL.md.

use super::crypt::{self, hmac, Key};
use super::server::Hub;
use super::wire::Id;
use crate::util::{log, wide};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Networking::WinHttp::*;

pub const RELAY: &str = "https://mimi-relay.soundclaude-app.workers.dev";
/// столько отправленного может оставаться без подтверждения: иначе быстрый компьютер завалил бы посредника данными для медленного телефона
const WINDOW: u64 = 2 << 20;
const ACK: u64 = 256 << 10;
const CHUNK: usize = 128 << 10;
/// соединений одного телефона разом
const STREAMS: usize = 8;

/// имя комнаты у посредника: знают его только этот телефон и этот компьютер, а сам ключ по нему не найти
pub fn room(k: &Key) -> Option<String> { hmac(k, &[b"mimi relay 1"]).map(|r| crypt::b64(&r)) }

// ------------------------------------------------------------------ WebSocket через WinHTTP

struct H(*mut c_void);
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { WinHttpCloseHandle(self.0); } } } }

/// читает один поток, пишут несколько по очереди. Поля закрываются сверху вниз
struct Ws { ws: AtomicPtr<c_void>, _con: H, _ses: H, one: Mutex<()> }
impl Drop for Ws { fn drop(&mut self) { self.cut(); } }
// WinHTTP разрешает одновременно читать и писать из разных потоков
unsafe impl Send for Ws {}
unsafe impl Sync for Ws {}

enum Got { Data(usize), Text(String) }

impl Ws {
    /// Ошибка — код ответа или 0, если посредник недоступен
    fn open(base: &str, path: &str, room: &str) -> Result<Ws, u32> {
        let (tls, rest) = match base.strip_prefix("https://") { Some(r) => (true, r), None => (false, base.strip_prefix("http://").ok_or(0u32)?) };
        let (host, port) = rest.split_once(':').map_or((rest, if tls { 443 } else { 80 }), |(h, p)| (h, p.parse().unwrap_or(0)));
        let hdr = wide(&format!("X-Mimi-Room: {room}\r\n"));
        unsafe {
            let ok = |h: *mut c_void| if h.is_null() { Err(0u32) } else { Ok(H(h)) };
            let ses = ok(WinHttpOpen(wide("MimiOS").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0))?;
            WinHttpSetTimeouts(ses.0, 10_000, 10_000, 20_000, 20_000);
            let con = ok(WinHttpConnect(ses.0, wide(host).as_ptr(), port, 0))?;
            let req = ok(WinHttpOpenRequest(con.0, wide("GET").as_ptr(), wide(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), if tls { WINHTTP_FLAG_SECURE } else { 0 }))?;
            // имя комнаты не должно уйти по другому адресу
            let off = WINHTTP_DISABLE_REDIRECTS;
            if WinHttpSetOption(req.0, WINHTTP_OPTION_DISABLE_FEATURE, &off as *const u32 as _, 4) == 0
                || WinHttpSetOption(req.0, WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, std::ptr::null(), 0) == 0
                || WinHttpSendRequest(req.0, hdr.as_ptr(), u32::MAX, std::ptr::null(), 0, 0, 0) == 0
                || WinHttpReceiveResponse(req.0, std::ptr::null_mut()) == 0 { return Err(0); }
            let (mut code, mut n) = (0u32, 4u32);
            WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, std::ptr::null(), &mut code as *mut u32 as _, &mut n, std::ptr::null_mut());
            if code != 101 { return Err(code); }
            let ws = ok(WinHttpWebSocketCompleteUpgrade(req.0, 0))?;
            let raw = ws.0;
            std::mem::forget(ws);
            Ok(Ws { ws: AtomicPtr::new(raw), _con: con, _ses: ses, one: Mutex::new(()) })
        }
    }
    fn h(&self) -> *mut c_void { self.ws.load(Ordering::SeqCst) }
    /// закрыть сразу. Ждать ответа recv может вечно: срока ожидания у WebSocket в WinHTTP нет, а закрытие его прерывает
    fn cut(&self) {
        // кто-то как раз отправляет — ждать его нельзя, он может висеть; иначе новая отправка увидит уже пустую ручку
        let _one = self.one.try_lock();
        let h = self.ws.swap(std::ptr::null_mut(), Ordering::SeqCst); if !h.is_null() { unsafe { WinHttpCloseHandle(h); } }
    }
    fn recv(&self, b: &mut [u8]) -> Option<Got> {
        let (mut n, mut kind) = (0u32, 0i32);
        if unsafe { WinHttpWebSocketReceive(self.h(), b.as_mut_ptr() as _, b.len() as u32, &mut n, &mut kind) } != 0 { return None; }
        match kind {
            WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE | WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE => Some(Got::Data(n as usize)),
            WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE if n <= 64 => Some(Got::Text(String::from_utf8(b[..n as usize].to_vec()).ok()?)),
            _ => None,
        }
    }
    fn send(&self, kind: i32, b: &[u8]) -> Option<()> { let _one = self.one.lock(); (unsafe { WinHttpWebSocketSend(self.h(), kind, b.as_ptr() as _, b.len() as u32) } == 0).then_some(()) }
    fn text(&self, s: &str) -> Option<()> { self.send(WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE, s.as_bytes()) }
    /// попрощаться: посредник закроет соединение, и recv в другом потоке вернётся
    fn bye(&self) { let _one = self.one.lock(); unsafe { WinHttpWebSocketShutdown(self.h(), 1000, std::ptr::null(), 0); } }
}

// ------------------------------------------------------------------ вызовы

/// Ждать вызовов для одного телефона, пока live. Обрыв — подключиться снова, при неудачах всё реже
pub fn attend(hub: Arc<Hub>, base: String, id: Id, key: Key, live: impl Fn() -> bool + Send + Sync + 'static) {
    let Some(room) = room(&key) else { return };
    let (live, streams) = (Arc::new(live), Arc::new(AtomicUsize::new(0)));
    let (mut bad, mut told) = (0usize, false);
    while live() {
        let at = Instant::now();
        match Ws::open(&base, "/1/pc", &room) {
            Ok(ws) => { told = false; wait(&hub, &base, &room, id, Arc::new(ws), &live, &streams); }
            Err(e) => if !told { told = true; log(&format!("phone-far: посредник не отвечает ({e})")); },
        }
        // долго работало — оборвалось случайно; иначе не стучаться всем разом и подряд
        bad = if at.elapsed() > Duration::from_secs(60) { 0 } else { (bad + 1).min(5) };
        let pause = Duration::from_secs([1, 2, 5, 30, 60, 300][bad]) + Duration::from_millis(crypt::random::<1>().map_or(0, |r| r[0] as u64 * 8));
        let end = Instant::now() + pause;
        while live() && Instant::now() < end { std::thread::sleep(Duration::from_millis(500)); }
    }
}

fn wait(hub: &Arc<Hub>, base: &str, room: &str, id: Id, ws: Arc<Ws>, live: &Arc<impl Fn() -> bool + Send + Sync + 'static>, streams: &Arc<AtomicUsize>) {
    // держать линию открытой и заметить, что она больше не нужна
    let (w2, l2) = (ws.clone(), live.clone());
    let (over, born) = (Arc::new(AtomicUsize::new(0)), Instant::now());
    let heard = Arc::new(AtomicU64::new(0));
    let (o2, h2) = (over.clone(), heard.clone());
    let ping = std::thread::Builder::new().stack_size(128 << 10).spawn(move || {
        let mut at = Instant::now();
        while o2.load(Ordering::SeqCst) == 0 {
            if !l2() { w2.bye(); std::thread::sleep(Duration::from_millis(500)); break; }
            // после сна или смены сети соединение бывает мёртвым, хотя с виду открыто
            if born.elapsed().as_secs() > h2.load(Ordering::SeqCst) + DEAD { break; }
            if at.elapsed() > PING { at = Instant::now(); if w2.text("ping").is_none() { break; } }
            std::thread::sleep(Duration::from_millis(500));
        }
        w2.cut();
    });
    if ping.is_err() { return; }
    let mut b = [0u8; 256];
    while let Some(Got::Text(t)) = ws.recv(&mut b) {
        heard.store(born.elapsed().as_secs(), Ordering::SeqCst);
        if t == "pong" { continue; }
        // номер вызова попадёт в адрес: ничего, кроме шестнадцатеричных цифр и чёрточек, там быть не может
        if t.len() != 36 || !t.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f' | b'-')) { break; }
        if !live() || streams.fetch_add(1, Ordering::SeqCst) >= STREAMS { streams.fetch_sub(1, Ordering::SeqCst); continue; }
        let (hub, base, room, s2) = (hub.clone(), base.to_string(), room.to_string(), streams.clone());
        let r = std::thread::Builder::new().stack_size(512 << 10).spawn(move || { let _ = carry(&hub, &base, &room, id, &t); s2.fetch_sub(1, Ordering::SeqCst); });
        if r.is_err() { streams.fetch_sub(1, Ordering::SeqCst); }
    }
    over.store(1, Ordering::SeqCst);
    ws.bye();
    if let Ok(p) = ping { let _ = p.join(); }
}
const PING: Duration = Duration::from_secs(55);
const DEAD: u64 = 130;

/// пара соединённых сокетов внутри процесса. Чужая программа, успевшая постучаться первой, не подойдёт: адрес не тот
fn pair() -> Option<(TcpStream, TcpStream)> {
    let l = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let a = TcpStream::connect(l.local_addr().ok()?).ok()?;
    let me = a.local_addr().ok()?;
    for _ in 0..8 { let (b, from) = l.accept().ok()?; if from == me { let _ = (a.set_nodelay(true), b.set_nodelay(true)); return Some((a, b)); } }
    None
}

#[derive(Default)]
struct Flow { sent: u64, acked: u64, over: bool }

/// одно соединение телефона
fn carry(hub: &Arc<Hub>, base: &str, room: &str, id: Id, call: &str) -> Option<()> {
    let ws = Arc::new(Ws::open(base, &format!("/1/pc/{call}"), room).ok()?);
    let (ours, bridge) = pair()?;
    let (up, down) = join(ws.clone(), bridge)?;
    hub.client_far(ours, id);
    let _ = up.join();
    // с посредником попрощались; не ответил — закрываем сами
    let end = Instant::now() + Duration::from_secs(5);
    while !down.is_finished() && Instant::now() < end { std::thread::sleep(Duration::from_millis(50)); }
    ws.cut();
    let _ = down.join();
    Some(())
}

/// соединить WebSocket и сокет, с которым сервер работает как с обычным
fn join(ws: Arc<Ws>, bridge: TcpStream) -> Option<(JoinHandle<()>, JoinHandle<()>)> {
    let flow = Arc::new((Mutex::new(Flow::default()), Condvar::new()));
    let (w2, f2, mut out) = (ws.clone(), flow.clone(), bridge.try_clone().ok()?);
    // телефон → сервер
    let down = std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
        let (mut b, mut got, mut told) = (vec![0u8; CHUNK], 0u64, 0u64);
        while let Some(g) = w2.recv(&mut b) {
            match g {
                Got::Data(n) => {
                    if out.write_all(&b[..n]).is_err() { break; }
                    got += n as u64;
                    if got - told >= ACK { told = got; if w2.text(&format!("a{got}")).is_none() { break; } }
                }
                Got::Text(t) => {
                    let Some(n) = t.strip_prefix('a').and_then(|n| n.parse::<u64>().ok()) else { break };
                    let mut f = f2.0.lock().unwrap_or_else(|e| e.into_inner());
                    // подтвердить больше, чем отправлено, нельзя
                    if n > f.sent { break; }
                    f.acked = f.acked.max(n);
                    f2.1.notify_all();
                }
            }
        }
        f2.0.lock().unwrap_or_else(|e| e.into_inner()).over = true;
        f2.1.notify_all();
        // дочитать пришедшее серверу дадим
        let _ = out.shutdown(Shutdown::Write);
    }).ok()?;
    // сервер → телефон
    let (w3, mut inp) = (ws.clone(), bridge);
    let up = std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
        let mut b = vec![0u8; CHUNK];
        while let Ok(n @ 1..) = inp.read(&mut b) {
            let mut f = flow.0.lock().unwrap_or_else(|e| e.into_inner());
            // телефон пропал, не попрощавшись: не ждать подтверждений вечно
            let end = Instant::now() + Duration::from_secs(30);
            while !f.over && f.sent + n as u64 > f.acked + WINDOW && Instant::now() < end { f = flow.1.wait_timeout(f, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0; }
            if f.over || f.sent + n as u64 > f.acked + WINDOW { break; }
            f.sent += n as u64;
            drop(f);
            if w3.send(WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE, &b[..n]).is_none() { break; }
        }
        w3.bye();
        let _ = inp.shutdown(Shutdown::Both);
    });
    if up.is_err() { ws.bye(); }
    Some((up.ok()?, down))
}

#[cfg(test)]
mod tests {
    use super::super::json::J;
    use super::super::wire::{self, Link, Mode, Msg};
    use super::*;
    use std::sync::mpsc::{channel, Receiver};

    fn base() -> String { std::env::var("MIMI_RELAY").unwrap_or(RELAY.into()) }
    /// телефон: то же, что делает net/Far.kt
    fn call(k: &Key, id: &Id, mode: Mode, room_of: &Key) -> Result<Link, u32> {
        let ws = Arc::new(Ws::open(&base(), "/1/phone", &room(room_of).unwrap())?);
        let Some(Got::Text(t)) = ws.recv(&mut [0u8; 256]) else { return Err(1) };
        assert_eq!(t, "go");
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let at = l.local_addr().unwrap();
        std::thread::spawn(move || { let b = l.accept().unwrap().0; let _ = b.set_nodelay(true); let (a, b) = join(ws, b).unwrap(); let _ = (a.join(), b.join()); });
        wire::connect(at, mode, id, k).map(|l| l.0).map_err(|e| e as u32)
    }
    const T: Duration = Duration::from_secs(15);
    fn json(l: &mut Link) -> J { match l.rx.next(T) { Some(Msg::Json(j)) => j, x => panic!("{x:?}") } }
    fn wait(rx: &Receiver<J>, k: &str) -> J { loop { let j = rx.recv_timeout(T).unwrap_or_else(|_| panic!("нет «{k}»")); if *j.get(k) != J::Null { return j; } } }
    /// линия к посреднику открывается не сразу
    fn until(mut f: impl FnMut() -> bool) -> bool { let end = Instant::now() + T; loop { if f() { return true; } if Instant::now() > end { return false; } std::thread::sleep(Duration::from_millis(200)); } }

    /// закрытие прерывает ожидание: иначе после сна компьютер ждал бы вызовов в давно мёртвом соединении
    #[test]
    #[ignore = "нужен посредник"]
    fn cut_wakes_the_reader() {
        let ws = Arc::new(Ws::open(&base(), "/1/pc", &room(&crypt::random().unwrap()).unwrap()).ok().unwrap());
        let (t, w2) = (Instant::now(), ws.clone());
        std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(1)); w2.cut(); });
        assert!(ws.recv(&mut [0u8; 256]).is_none());
        assert!(t.elapsed() < Duration::from_secs(4) && ws.text("ping").is_none());
    }

    #[test]
    #[ignore = "нужен посредник: MIMI_RELAY=http://127.0.0.1:8787 (npx wrangler dev) или настоящий"]
    fn through_the_relay() {
        let dir = std::env::temp_dir().join(format!("mimi_far_{}", std::process::id()));
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let hub = Hub::new(true, dir.clone(), "Проверка".into(), base(), Box::new(move |j| { let _ = tx.lock().unwrap().send(j); }));
        let phone = || -> (Id, Key) { (crypt::random().unwrap(), crypt::random().unwrap()) };
        let (p, other) = (phone(), phone());
        let list = |v: &[(Id, Key)]| obj! { "do" => "phones", "list" => v.iter().map(|(i, k)| obj! { "id" => crypt::b64(i), "name" => "Телефон", "key" => crypt::b64(k) }).collect::<Vec<_>>() };
        let far = |on: bool| hub.order(&obj! { "do" => "far", "on" => on });
        hub.order(&list(&[p, other]));
        // выключено — компьютера у посредника нет
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(call(&p.1, &p.0, Mode::Link, &p.1).err(), Some(404));
        far(true);
        assert!(until(|| call(&p.1, &p.0, Mode::Link, &p.1).is_ok()));
        // чужой ключ, чужая линия, подключение нового телефона
        assert!(call(&other.1, &p.0, Mode::Link, &p.1).is_err());
        assert_eq!(call(&other.1, &other.0, Mode::Link, &p.1).err(), Some(1));
        let secret = [5u8; 16];
        hub.order(&obj! { "do" => "code", "id" => crypt::b64(&p.0), "secret" => crypt::b64(&secret) });
        assert_eq!(call(&wire::pair_key(&secret).unwrap(), &p.0, Mode::Pair, &p.1).err(), Some(1));

        let mut l = call(&p.1, &p.0, Mode::Link, &p.1).unwrap();
        l.tx.json(&obj! { "op" => "hi" }).unwrap();
        assert_eq!(json(&mut l).flag("far"), Some(true));
        assert_eq!(json(&mut l).str("ev"), "files");
        let t = Instant::now();
        for n in 0..10u64 { l.tx.json(&obj! { "op" => "ping", "n" => n }).unwrap(); assert_eq!(json(&mut l).u64("re"), Some(n)); }
        println!("ответ за {} мс", t.elapsed().as_millis() / 10);
        // файл больше окна в обе стороны
        let body: Vec<u8> = (0..12_000_001u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        let t = Instant::now();
        let mut f = call(&p.1, &p.0, Mode::Link, &p.1).unwrap();
        f.tx.json(&obj! { "op" => "put", "name" => "проба.bin", "size" => body.len() as u64 }).unwrap();
        assert_eq!(json(&mut f).flag("ok"), Some(true));
        for c in body.chunks(CHUNK) { f.tx.data(c).unwrap(); }
        assert_eq!(json(&mut f).flag("done"), Some(true));
        println!("на компьютер {:.1} МБ/с", 12.0 / t.elapsed().as_secs_f32());
        let got = wait(&rx, "got").str("got").to_string();
        assert!(std::fs::read(&got).unwrap() == body);
        hub.order(&obj! { "do" => "offer", "paths" => vec![J::from(got.as_str())] });
        let n = json(&mut l).arr("list")[0].u64("id").unwrap();
        let t = Instant::now();
        let mut f = call(&p.1, &p.0, Mode::Link, &p.1).unwrap();
        f.tx.json(&obj! { "op" => "get", "id" => n }).unwrap();
        assert_eq!(json(&mut f).u64("size"), Some(body.len() as u64));
        let mut back = Vec::new();
        while back.len() < body.len() { match f.rx.next(T) { Some(Msg::Data(d)) => back.extend(d), x => panic!("{x:?}") } }
        assert!(back == body);
        println!("на телефон {:.1} МБ/с", 12.0 / t.elapsed().as_secs_f32());
        f.tx.json(&obj! { "op" => "saved" }).unwrap();
        wait(&rx, "gave");
        // выключили: телефон об этом узнаёт, связь рвётся, новая не открывается
        far(false);
        assert_eq!(json(&mut l).flag("on"), Some(false));
        assert!(l.rx.next(T).is_none());
        assert!(until(|| call(&p.1, &p.0, Mode::Link, &p.1).err() == Some(404)));
        // отвязали: связь рвётся и через посредника
        far(true);
        assert!(until(|| call(&p.1, &p.0, Mode::Link, &p.1).is_ok()));
        let mut l = call(&p.1, &p.0, Mode::Link, &p.1).unwrap();
        l.tx.json(&obj! { "op" => "hi" }).unwrap();
        assert_eq!((json(&mut l).str("ev").to_string(), json(&mut l).str("ev").to_string()), ("hi".into(), "files".into()));
        hub.order(&list(&[other]));
        assert_eq!(json(&mut l).str("ev"), "unlinked");
        assert!(l.rx.next(T).is_none());
        assert!(until(|| call(&p.1, &p.0, Mode::Link, &p.1).err() == Some(404)));
        far(false);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
