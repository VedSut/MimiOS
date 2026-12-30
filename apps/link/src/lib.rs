//! Протокол связи телефона с компьютером: то, что обязано совпасть на обеих сторонах до байта. Описание — ../phone/PROTOCOL.md.
//!
//! Берут его Mimi.exe (`apps/mimi/src/link`) и приложение (`apps/phone/rust`). Самой криптографии и сети здесь нет: хеши и метки
//! считает та сторона, что зовёт (`Crypto`), на компьютере это Windows CNG, на телефоне — Java и Android Keystore.
//! На любые чужие данные ответ — None, а не паника.

#![forbid(unsafe_code)]

use std::net::Ipv4Addr;

pub type Key = [u8; 32];
/// точка P-256 без сжатия: 04 | X | Y
pub type Point = [u8; 65];
pub type Id = [u8; 16];

pub const VERSION: u8 = 1;
/// начало рукопожатия без метки
pub const HEAD: usize = 4 + 1 + 1 + 16 + 32 + 65;
pub const HELLO: usize = HEAD + 32;
pub const REPLY: usize = 1 + 32 + 65 + 32;
/// открытого текста в одном сообщении не больше
pub const MAX: usize = 256 * 1024;
pub const TAG: usize = 16;

/// Криптография вызывающей стороны. None — она отказала
pub trait Crypto {
    fn sha256(&mut self, parts: &[&[u8]]) -> Option<Key>;
    fn hmac(&mut self, key: &Key, parts: &[&[u8]]) -> Option<Key>;
    /// HMAC ключом телефона K. На телефоне он лежит в Keystore, поэтому сам ключ сюда не попадает
    fn mac(&mut self, parts: &[&[u8]]) -> Option<Key>;
}

/// сравнение, время которого не зависит от того, где различие
pub fn same(a: &[u8], b: &[u8]) -> bool { a.len() == b.len() && std::hint::black_box(a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y))) == 0 }

// ------------------------------------------------------------------ рукопожатие

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Link, Pair }

/// режим по первым шести байтам: чужих узнаём сразу, остального не ждём
pub fn mode(b: &[u8; 6]) -> Option<Mode> {
    match (&b[..4], b[4], b[5]) { (b"MIMI", VERSION, 0) => Some(Mode::Link), (b"MIMI", VERSION, 1) => Some(Mode::Pair), _ => None }
}
pub fn head(mode: Mode, id: &Id, nonce: &Key, open: &Point) -> Vec<u8> { [b"MIMI", &[VERSION, (mode == Mode::Pair) as u8][..], id, nonce, open].concat() }
pub fn hello_mac(c: &mut impl Crypto, head: &[u8]) -> Option<Key> { c.mac(&[b"mimi hello 1", head]) }

/// ключи одного соединения
pub struct Session { pub c2s: Key, pub s2c: Key, pub fin_s: Key, pub fin_c: Key, /** шесть цифр: их сверяет человек при подключении */ pub code: String }

/// hello — первое сообщение целиком, x — общий секрет ECDH
pub fn derive(c: &mut impl Crypto, hello: &[u8], ns: &Key, es: &Point, x: &Key) -> Option<Session> {
    let th = c.sha256(&[b"mimi th 1", hello, ns, es])?;
    let prk = c.mac(&[b"mimi prk 1", x, &th])?;
    let mut f = |l: &[u8]| c.hmac(&prk, &[l, &th]);
    let n = f(b"code")?;
    let n = u32::from_be_bytes([n[0], n[1], n[2], n[3]]) % 1_000_000;
    Some(Session { c2s: f(b"c2s")?, s2c: f(b"s2c")?, fin_s: f(b"fin s")?, fin_c: f(b"fin c")?, code: format!("{:03} {:03}", n / 1000, n % 1000) })
}

/// ключ, с которым идёт подключение нового телефона: из секрета в QR-коде
pub fn pair_key(c: &mut impl Crypto, secret: &Id) -> Option<Key> { c.sha256(&[b"mimi pair 1", secret]) }

/// имя комнаты у посредника: знают его только этот телефон и этот компьютер, а сам ключ по нему не найти
pub fn room(c: &mut impl Crypto) -> Option<String> { c.mac(&[b"mimi relay 1"]).map(|r| b64(&r)) }

// ------------------------------------------------------------------ сообщения

/// длина, которая идёт перед сообщением и входит в проверяемые данные; None — столько за раз нельзя
pub fn frame(text: usize) -> Option<[u8; 4]> { (text <= MAX).then(|| ((1 + text + TAG) as u32).to_be_bytes()) }
/// сколько читать после длины. Проверяется до того, как просить под это память
pub fn size(l: [u8; 4]) -> Option<usize> { Some(u32::from_be_bytes(l) as usize).filter(|n| (1 + TAG..=1 + MAX + TAG).contains(n)) }
/// одноразовое число AES-GCM: номер сообщения в эту сторону, по сети он не передаётся
pub fn iv(n: u64) -> [u8; 12] {
    let mut iv = [0; 12];
    iv[4..].copy_from_slice(&n.to_be_bytes());
    iv
}

// ------------------------------------------------------------------ поиск в сети: имён и номеров телефонов в нём нет

pub const ASK: usize = 4 + 32 + 32;
pub fn ask(c: &mut impl Crypto, nonce: &Key) -> Option<Vec<u8>> { Some([&b"MIM?"[..], nonce, &c.mac(&[b"mimi find 1", nonce])?].concat()) }
pub fn ask_ok(c: &mut impl Crypto, b: &[u8]) -> bool { b.len() == ASK && &b[..4] == b"MIM?" && c.mac(&[b"mimi find 1", &b[4..36]]).is_some_and(|m| same(&m, &b[36..])) }
pub fn here(c: &mut impl Crypto, nonce: &[u8], port: u16) -> Option<Vec<u8>> {
    let p = port.to_be_bytes();
    Some([&b"MIM!"[..], &p, &c.mac(&[b"mimi here 1", nonce, &p])?].concat())
}
/// порт из ответа, если ответил свой компьютер
pub fn here_port(c: &mut impl Crypto, nonce: &[u8], b: &[u8]) -> Option<u16> {
    if b.len() != 38 || &b[..4] != b"MIM!" { return None; }
    let m = c.mac(&[b"mimi here 1", nonce, &b[4..6]])?;
    same(&m, &b[6..]).then(|| u16::from_be_bytes([b[4], b[5]]))
}

/// только адреса домашних сетей и частных VPN
pub fn near(a: Ipv4Addr) -> bool { a.is_private() || a.is_link_local() || a.octets()[0] == 100 && a.octets()[1] & 0xC0 == 64 }

// ------------------------------------------------------------------ код с экрана

#[derive(Debug, PartialEq)]
pub struct Ticket { pub host: Ipv4Addr, pub port: u16, pub id: Id, pub secret: Id }

impl Ticket {
    pub fn text(&self) -> String { format!("MIMI1/{}:{}/{}/{}", self.host, self.port, b64(&self.id), b64(&self.secret)) }
    pub fn read(t: &str) -> Option<Ticket> {
        let mut p = t.trim().strip_prefix("MIMI1/")?.split('/');
        let (at, id, secret) = (p.next()?, p.next()?, p.next()?);
        let (host, port) = at.split_once(':')?;
        // parse у чисел принимает и плюс
        if p.next().is_some() || !port.bytes().all(|c| c.is_ascii_digit()) { return None; }
        let t = Ticket { host: host.parse().ok()?, port: port.parse().ok()?, id: unb64(id)?.try_into().ok()?, secret: unb64(secret)?.try_into().ok()? };
        (t.port != 0 && near(t.host)).then_some(t)
    }
}

// ------------------------------------------------------------------ что подписывает телефон

/// «Разрешить» в Guard: число вопроса, ответ и слова с экрана телефона
pub fn allow_data(c: &mut impl Crypto, ask: &Key, v: &str, face: &str) -> Option<Vec<u8>> { Some([&b"mimi allow 1"[..], ask, &c.sha256(&[v.as_bytes(), b"\n", face.as_bytes()])?].concat()) }
/// команда компьютеру
pub fn cmd_data(c: &mut impl Crypto, ask: &Key, text: &str) -> Option<Vec<u8>> { Some([&b"mimi cmd 1"[..], ask, &c.sha256(&[text.as_bytes()])?].concat()) }

/// подпись из хранилища Android приходит в DER, компьютер ждёт r | s по 32 байта
pub fn raw_sign(der: &[u8]) -> Option<[u8; 64]> {
    fn part(b: &[u8]) -> Option<([u8; 32], &[u8])> {
        let (&[2, n], b) = b.split_first_chunk()? else { return None };
        let (v, rest) = b.split_at_checked(n as usize)?;
        let v = &v[v.iter().take_while(|b| **b == 0).count()..];
        let mut o = [0; 32];
        o[32usize.checked_sub(v.len())?..].copy_from_slice(v);
        Some((o, rest))
    }
    let (&[0x30, n], b) = der.split_first_chunk()? else { return None };
    let (r, b) = part(b.get(..n as usize)?)?;
    let (s, _) = part(b)?;
    let mut o = [0; 64];
    o[..32].copy_from_slice(&r);
    o[32..].copy_from_slice(&s);
    Some(o)
}

// ------------------------------------------------------------------ запись байтов буквами

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url без «=»
pub fn b64(d: &[u8]) -> String {
    let mut o = String::with_capacity(d.len() * 4 / 3 + 3);
    for c in d.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() { o.push(B64[(v >> (18 - 6 * i) & 63) as usize] as char); }
    }
    o
}
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let (mut o, mut v, mut n) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0u32);
    if s.len() % 4 == 1 { return None; }
    for c in s.bytes() {
        v = v << 6 | B64.iter().position(|b| *b == c)? as u32;
        n += 6;
        if n >= 8 { n -= 8; o.push((v >> n) as u8); v &= (1 << n) - 1; }
    }
    (v == 0).then_some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tickets() {
        let ok = Ticket { host: Ipv4Addr::new(192, 168, 1, 20), port: 47115, id: [0; 16], secret: [1; 16] };
        assert_eq!(Ticket::read(&ok.text()), Some(ok));
        let (id, s) = (b64(&[0; 16]), b64(&[1; 16]));
        assert_eq!(Ticket::read(&format!(" MIMI1/10.0.0.2:1/{id}/{s}\n")).unwrap().port, 1);
        for t in ["", "https://github.com", "MIMI1/", "MIMI1/192.168.1.2:47115", "MIMI1/8.8.8.8:47115/I/S", "MIMI1/192.168.1.300:47115/I/S", "MIMI1/192.168.1.2:0/I/S", "MIMI1/192.168.1.2:65536/I/S", "MIMI1/192.168.1.2:+80/I/S", "MIMI1/192.168.1.2:/I/S",
            "MIMI1/192.168.1.2:47115/I/", "MIMI1/192.168.1.2:47115/I/S/", "MIMI1/192.168.1.2:47115/I/SA", "MIMI2/192.168.1.2:47115/I/S", "MIMI1/evil.com:47115/I/S", "MIMI1/127.0.0.1:47115/I/S"] { assert_eq!(Ticket::read(&t.replace("/I/", &format!("/{id}/")).replace("/S", &format!("/{s}"))), None, "{t}"); }
        assert!(near(Ipv4Addr::new(100, 80, 0, 1)) && !near(Ipv4Addr::new(100, 128, 0, 1)) && !near(Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn sizes() {
        assert_eq!((size([0; 4]), size([0, 0, 0, 16]), size([0, 0, 0, 17]), size([255; 4])), (None, None, Some(17), None));
        assert_eq!((size(frame(MAX).unwrap()), frame(MAX + 1)), (Some(MAX + 17), None));
        assert_eq!(size(((MAX + 18) as u32).to_be_bytes()), None);
        assert_eq!(iv(0x0102), [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2]);
    }

    /// чужие данные: любой обрывок и любой испорченный байт дают ответ, а не панику
    #[test]
    fn junk() {
        let good = [&[0x30, 69, 2, 33, 0][..], &[0xF0; 32], &[2, 32], &[7; 32]].concat();
        assert_eq!(raw_sign(&good).unwrap(), [[0xF0; 32], [7; 32]].concat()[..]);
        assert_eq!(raw_sign(&[0x30, 6, 2, 1, 5, 2, 1, 6]).unwrap()[31..], [&[5][..], &[0; 31], &[6]].concat());
        for i in 0..good.len() {
            assert!(raw_sign(&good[..i]).is_none(), "{i}");
            for v in [0, 1, 127, 128, 255] { let mut b = good.clone(); b[i] = v; let _ = raw_sign(&b); }
        }
        assert!(raw_sign(&[&[0x30, 37, 2, 33, 1][..], &[0; 32], &[2, 0]].concat()).is_none(), "число длиннее 32 байт");
        for s in ["", "a", "ab", "abc", "abcd", "привет"] { assert_eq!(unb64(&b64(s.as_bytes())).unwrap(), s.as_bytes()); }
        assert!(unb64("a").is_none() && unb64("ab=").is_none() && unb64("ab").is_none() && unb64("я").is_none());
    }
}
