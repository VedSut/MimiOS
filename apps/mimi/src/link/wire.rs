//! Соединение: рукопожатие и сообщения. Что и в каком порядке лежит в байтах — apps/link, общее с приложением;
//! описание и разбор угроз — apps/phone/PROTOCOL.md.

use super::crypt::{self, Cng, Key, Pair, Point, Stream};
use super::json::J;
pub use mimi_link::{Id, Mode, Session, ASK, HELLO, REPLY, VERSION};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// на всё рукопожатие: медленная подача по байту соединение не удержит
const SHAKE: Duration = Duration::from_secs(5);

pub fn hello_mac(k: &Key, head: &[u8]) -> Option<Key> { mimi_link::hello_mac(&mut Cng(Some(k)), head) }
pub fn derive(k: &Key, hello: &[u8], ns: &Key, es: &Point, x: &Key) -> Option<Session> { mimi_link::derive(&mut Cng(Some(k)), hello, ns, es, x) }
pub fn pair_key(secret: &Id) -> Option<Key> { mimi_link::pair_key(&mut Cng(None), secret) }
pub fn ask_ok(k: &Key, b: &[u8]) -> bool { mimi_link::ask_ok(&mut Cng(Some(k)), b) }
pub fn here(k: &Key, nonce: &[u8], port: u16) -> Option<Vec<u8>> { mimi_link::here(&mut Cng(Some(k)), nonce, port) }

/// прочесть ровно столько, сколько нужно, не позже срока
fn read_until(c: &mut TcpStream, b: &mut [u8], end: Instant) -> Option<()> {
    let mut at = 0;
    while at < b.len() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() { return None; }
        c.set_read_timeout(Some(left)).ok()?;
        match c.read(&mut b[at..]) { Ok(0) | Err(_) => return None, Ok(n) => at += n }
    }
    Some(())
}

pub enum Refused { /** такого телефона нет в списке */ Unknown, /** не та метка, мусор, обрыв */ Bad }

pub struct Greeting { pub mode: Mode, pub id: Id, pub code: String, pub link: Link }

/// Компьютер принимает соединение. find отдаёт ключ по номеру; до проверки метки ничего, кроме неё, не считается
pub fn accept(mut c: TcpStream, find: impl FnOnce(Mode, &Id) -> Option<Key>) -> Result<Greeting, Refused> {
    use Refused::*;
    let end = Instant::now() + SHAKE;
    let _ = c.set_nodelay(true);
    c.set_write_timeout(Some(SHAKE)).map_err(|_| Bad)?;
    let mut h = [0u8; HELLO];
    // чужих узнаём по первым байтам, остального не ждём
    let mut six = [0u8; 6];
    read_until(&mut c, &mut six, end).ok_or(Bad)?;
    let mode = mimi_link::mode(&six).ok_or(Bad)?;
    h[..6].copy_from_slice(&six);
    read_until(&mut c, &mut h[6..], end).ok_or(Bad)?;
    let mut id: Id = [0; 16];
    id.copy_from_slice(&h[6..22]);
    let Some(k) = find(mode, &id) else { let _ = c.write_all(&[1]); return Err(Unknown) };
    if !hello_mac(&k, &h[..HELLO - 32]).is_some_and(|m| crypt::same(&m, &h[HELLO - 32..])) { return Err(Bad); }
    let mut ec: Point = [0; 65];
    ec.copy_from_slice(&h[54..119]);
    let (me, ns) = (Pair::new().ok_or(Bad)?, crypt::random::<32>().ok_or(Bad)?);
    let s = me.agree(&ec).and_then(|x| derive(&k, &h, &ns, &me.open, &x)).ok_or(Bad)?;
    c.write_all(&[&[0u8][..], &ns, &me.open, &s.fin_s].concat()).map_err(|_| Bad)?;
    let mut f = [0u8; 32];
    read_until(&mut c, &mut f, end).ok_or(Bad)?;
    if !crypt::same(&f, &s.fin_c) { return Err(Bad); }
    Ok(Greeting { mode, id, code: s.code, link: Link { rx: Rx { s: Stream::new(&s.c2s).ok_or(Bad)?, c: c.try_clone().map_err(|_| Bad)? }, tx: Tx { s: Stream::new(&s.s2c).ok_or(Bad)?, c } } })
}

/// сообщение: слова или кусок файла
#[derive(Debug, PartialEq)]
pub enum Msg { Json(J), Data(Vec<u8>) }

pub struct Rx { s: Stream, c: TcpStream }
pub struct Tx { s: Stream, c: TcpStream }
pub struct Link { pub rx: Rx, pub tx: Tx }

impl Rx {
    /// quiet — сколько ждать начала сообщения; начатое должно прийти за 20 секунд. None — соединение надо закрыть
    pub fn next(&mut self, quiet: Duration) -> Option<Msg> {
        let mut l = [0u8; 4];
        read_until(&mut self.c, &mut l[..1], Instant::now() + quiet)?;
        let end = Instant::now() + Duration::from_secs(20);
        read_until(&mut self.c, &mut l[1..], end)?;
        // длину проверяем до того, как просить под неё память
        let mut b = vec![0u8; mimi_link::size(l)?];
        read_until(&mut self.c, &mut b, end)?;
        self.s.open(&l, &mut b)?;
        match b.first()? {
            1 => J::parse(std::str::from_utf8(&b[1..]).ok()?).filter(|j| matches!(j, J::Obj(_))).map(Msg::Json),
            2 => { b.remove(0); Some(Msg::Data(b)) }
            _ => None,
        }
    }
}

impl Tx {
    fn send(&mut self, kind: u8, d: &[u8]) -> Option<()> {
        let l = mimi_link::frame(d.len())?;
        let mut b = Vec::with_capacity(d.len() + 1 + crypt::TAG);
        b.push(kind);
        b.extend_from_slice(d);
        self.s.seal(&l, &mut b)?;
        self.c.set_write_timeout(Some(Duration::from_secs(20))).ok()?;
        self.c.write_all(&[&l[..], &b].concat()).ok()
    }
    pub fn json(&mut self, j: &J) -> Option<()> { self.send(1, j.to_string().as_bytes()) }
    pub fn data(&mut self, d: &[u8]) -> Option<()> { self.send(2, d) }
    /// оборвать соединение, в том числе чтение в другом потоке
    pub fn close(&self) { let _ = self.c.shutdown(std::net::Shutdown::Both); }
    /// подсунуть другое соединение: проверка повтора
    #[cfg(test)]
    pub fn swap_socket(&mut self, c: TcpStream) -> TcpStream { std::mem::replace(&mut self.c, c) }
    pub fn socket(&self) -> Option<TcpStream> { self.c.try_clone().ok() }
}

/// Телефон: нужен только проверкам
#[cfg(test)]
pub fn connect(addr: std::net::SocketAddr, mode: Mode, id: &Id, k: &Key) -> Result<(Link, String), u8> {
    let mut c = TcpStream::connect(addr).map_err(|_| 100)?;
    c.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    let me = Pair::new().unwrap();
    let mut h = mimi_link::head(mode, id, &crypt::random().unwrap(), &me.open);
    h.extend(hello_mac(k, &h).unwrap());
    c.write_all(&h).map_err(|_| 101)?;
    let mut st = [0u8; 1];
    c.read_exact(&mut st).map_err(|_| 102)?;
    if st[0] != 0 { return Err(st[0]); }
    let mut r = [0u8; REPLY - 1];
    c.read_exact(&mut r).map_err(|_| 103)?;
    let (ns, es): ([u8; 32], Point) = (r[..32].try_into().unwrap(), r[32..97].try_into().unwrap());
    let s = derive(k, &h, &ns, &es, &me.agree(&es).unwrap()).unwrap();
    if !crypt::same(&s.fin_s, &r[97..]) { return Err(104); }
    c.write_all(&s.fin_c).map_err(|_| 105)?;
    Ok((Link { rx: Rx { s: Stream::new(&s.s2c).unwrap(), c: c.try_clone().unwrap() }, tx: Tx { s: Stream::new(&s.c2s).unwrap(), c } }, s.code))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// те же числа считают приложение (WireTest.kt) и независимый скрипт, который их создал (tools/vectors.mjs)
    #[test]
    fn same_as_everywhere() {
        let t = include_str!("../../../phone/vectors.txt");
        let get = |k: &str| -> Vec<u8> { let l = t.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or_else(|| panic!("{k}")).trim(); (0..l.len() / 2).map(|i| u8::from_str_radix(&l[i * 2..i * 2 + 2], 16).unwrap()).collect() };
        let k32 = |k: &str| -> Key { get(k).try_into().unwrap() };
        let pt = |k: &str| -> Point { get(k).try_into().unwrap() };
        let k = k32("key");
        assert_eq!(pair_key(&get("secret").try_into().unwrap()).unwrap(), k32("pair_key"));
        let s = Pair::fixed(&pt("server_open"), &k32("server_secret")).unwrap();
        let c = Pair::fixed(&pt("client_open"), &k32("client_secret")).unwrap();
        let x = s.agree(&pt("client_open")).unwrap();
        assert_eq!(x, k32("shared"));
        assert_eq!(x, c.agree(&pt("server_open")).unwrap());
        let hello = get("hello");
        assert_eq!(hello.len(), HELLO);
        assert_eq!(hello_mac(&k, &hello[..HELLO - 32]).unwrap(), hello[HELLO - 32..]);
        let v = derive(&k, &hello, &k32("server_nonce"), &s.open, &x).unwrap();
        assert_eq!((v.c2s, v.s2c, v.fin_s, v.fin_c), (k32("c2s"), k32("s2c"), k32("fin_s"), k32("fin_c")));
        assert_eq!(v.code.as_bytes(), get("code"));
        // два сообщения подряд: номер входит в шифр
        let mut st = Stream::new(&v.c2s).unwrap();
        for n in ["frame0", "frame1"] {
            let f = get(n);
            let mut b = [&[1u8][..], &get("text")].concat();
            let l = ((b.len() + crypt::TAG) as u32).to_be_bytes();
            st.seal(&l, &mut b).unwrap();
            assert_eq!([&l[..], &b].concat(), f);
        }
        let ask = get("ask");
        assert!(ask_ok(&k, &ask) && !ask_ok(&k32("shared"), &ask) && !ask_ok(&k, &ask[..60]));
        assert_eq!(here(&k, &ask[4..36], 47115).unwrap(), get("here"));
        assert_eq!(super::super::far::room(&k).unwrap(), crypt::b64(&get("room")));
        // то, что считает только телефон: его часть того же крейта
        let nonce: Key = ask[4..36].try_into().unwrap();
        assert_eq!(mimi_link::head(Mode::Link, &get("id").try_into().unwrap(), &k32("client_nonce"), &c.open), hello[..HELLO - 32]);
        assert_eq!(mimi_link::ask(&mut Cng(Some(&k)), &nonce).unwrap(), ask);
        let port = |k: &Key, b: &[u8]| mimi_link::here_port(&mut Cng(Some(k)), &nonce, b);
        assert_eq!((port(&k, &get("here")), port(&k32("shared"), &get("here")), port(&k, &get("here")[..37])), (Some(47115), None, None));
        assert!(crypt::signed(&pt("sign_open"), &get("sign_data"), &mimi_link::raw_sign(&get("sign_der")).unwrap()));
        // подпись разрешения
        let (open, data, sig) = (pt("sign_open"), get("sign_data"), get("sign"));
        assert!(crypt::signed(&open, &data, &sig));
        assert!(!crypt::signed(&open, &[&data[..], b"x"].concat(), &sig) && !crypt::signed(&pt("client_open"), &data, &sig) && !crypt::signed(&open, &data, &sig[..63]) && !crypt::signed(&open, &data, &[0; 64]));
    }

    #[test]
    fn bad_points_and_messages() {
        let me = Pair::new().unwrap();
        let mut p = Pair::new().unwrap().open;
        p[40] ^= 1; // точка не на кривой
        assert!(me.agree(&p).is_none() && me.agree(&[0; 65]).is_none() && me.agree(&[4; 65]).is_none());
        let mut z = [0u8; 65]; z[0] = 4;
        assert!(me.agree(&z).is_none());
        let k = crypt::random::<32>().unwrap();
        let (mut a, mut b) = (Stream::new(&k).unwrap(), Stream::new(&k).unwrap());
        let (mut m1, mut m2) = (b"one".to_vec(), b"two".to_vec());
        a.seal(b"l", &mut m1).unwrap();
        a.seal(b"l", &mut m2).unwrap();
        assert!(b.open(b"l", &mut m1.clone()).is_some());
        assert!(b.open(b"l", &mut m1.clone()).is_none(), "повтор принят");
        let mut c = Stream::new(&k).unwrap();
        assert!(c.open(b"l", &mut m2.clone()).is_none(), "пропуск сообщения не замечен");
        let mut c = Stream::new(&k).unwrap();
        assert!(c.open(b"L", &mut m1.clone()).is_none(), "чужая длина принята");
        assert!(Stream::new(&k).unwrap().open(b"l", &mut vec![1, 2, 3]).is_none());
        for s in ["", "a", "ab", "abc", "abcd", "привет"] { assert_eq!(crypt::unb64(&crypt::b64(s.as_bytes())).unwrap(), s.as_bytes()); }
        assert!(crypt::unb64("a").is_none() && crypt::unb64("ab=").is_none() && crypt::unb64n::<16>("abcd").is_none());
        let d = crypt::protect(b"key").unwrap();
        assert_eq!(crypt::unprotect(&d).unwrap(), b"key");
        assert!(d != b"key" && crypt::unprotect(b"junk").is_none());
    }
}
