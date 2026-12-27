//! Мелочи, общие для всех частей: строки Windows, SHA-256, размеры и время словами.

use std::fs::File;
use std::os::windows::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Security::Cryptography::*;

pub const STOPPED: &str = "Остановлено";
pub const GB: u64 = 1 << 30;

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

pub fn unwide(w: &[u16]) -> String { String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]) }

pub fn go_on(stop: &AtomicBool) -> Result<(), String> { if stop.load(Ordering::Relaxed) { Err(STOPPED.into()) } else { Ok(()) } }

pub type Sum = [u8; 32];

/// SHA-256 по кускам (средствами Windows)
pub struct Sha(BCRYPT_HASH_HANDLE);
impl Sha {
    pub fn new() -> Sha {
        let mut h = std::ptr::null_mut();
        let r = unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) };
        assert!(r == 0, "BCryptCreateHash: {r:#x}");
        Sha(h)
    }
    pub fn add(&mut self, b: &[u8]) {
        let r = unsafe { BCryptHashData(self.0, b.as_ptr(), b.len() as u32, 0) };
        assert!(r == 0, "BCryptHashData: {r:#x}");
    }
    pub fn sum(self) -> Sum {
        let mut o = [0u8; 32];
        let r = unsafe { BCryptFinishHash(self.0, o.as_mut_ptr(), 32, 0) };
        assert!(r == 0, "BCryptFinishHash: {r:#x}");
        o
    }
}
impl Clone for Sha {
    fn clone(&self) -> Sha {
        let mut h = std::ptr::null_mut();
        let r = unsafe { BCryptDuplicateHash(self.0, &mut h, std::ptr::null_mut(), 0, 0) };
        assert!(r == 0, "BCryptDuplicateHash: {r:#x}");
        Sha(h)
    }
}
impl Drop for Sha { fn drop(&mut self) { unsafe { BCryptDestroyHash(self.0); } } }

pub fn read_at(f: &File, mut at: u64, mut b: &mut [u8]) -> std::io::Result<()> {
    while !b.is_empty() {
        let n = f.seek_read(b, at)?;
        if n == 0 { return Err(std::io::ErrorKind::UnexpectedEof.into()); }
        at += n as u64;
        b = &mut b[n..];
    }
    Ok(())
}

pub fn write_at(f: &File, mut at: u64, mut b: &[u8]) -> std::io::Result<()> {
    while !b.is_empty() {
        let n = f.seek_write(b, at)?;
        if n == 0 { return Err(std::io::ErrorKind::WriteZero.into()); }
        at += n as u64;
        b = &b[n..];
    }
    Ok(())
}

/// как в Проводнике: «28,9 ГБ»
pub fn size(b: u64) -> String {
    if b < GB { format!("{} МБ", b >> 20) } else { format!("{:.1} ГБ", b as f64 / GB as f64).replace('.', ",").replace(",0 ", " ") }
}

pub fn left(secs: f64) -> String {
    let m = (secs / 60.0).ceil() as u64;
    if m <= 1 { return "осталось меньше минуты".into(); }
    if m >= 60 { return format!("осталось около {} ч {} мин", m / 60, m % 60); }
    format!("осталось около {m} {}", if m % 10 == 1 && m != 11 { "минуты" } else { "минут" })
}

/// скорость за последние секунды: по ней и оставшееся время
#[derive(Default)]
pub struct Meter { seen: std::collections::VecDeque<(f64, u64)> }
impl Meter {
    /// t — секунды от любого начала, done — сделано байт
    pub fn feed(&mut self, t: f64, done: u64) {
        if self.seen.back().is_some_and(|l| done < l.1) { self.seen.clear(); }
        if self.seen.back().is_some_and(|l| t - l.0 < 0.5) { return; }
        self.seen.push_back((t, done));
        while self.seen.len() > 2 && t - self.seen[1].0 >= 15.0 { self.seen.pop_front(); }
    }
    /// байт в секунду; первые секунды ничего не значат
    pub fn rate(&self) -> Option<f64> {
        let (a, b) = (self.seen.front()?, self.seen.back()?);
        (b.0 - a.0 >= 3.0).then(|| (b.1 - a.1) as f64 / (b.0 - a.0))
    }
    pub fn left(&self, rest: u64) -> Option<f64> { self.rate().filter(|r| *r > 0.0).map(|r| rest as f64 / r) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha() {
        let mut a = Sha::new();
        a.add(b"a");
        let b = a.clone();
        a.add(b"bc");
        assert_eq!(a.sum()[..4], [0xba, 0x78, 0x16, 0xbf]);
        assert_eq!(b.sum()[..4], [0xca, 0x97, 0x81, 0x12]);
    }

    #[test]
    fn time_left() {
        let mut m = Meter::default();
        for t in 0..=2 { m.feed(t as f64, t * 10); }
        assert_eq!(m.rate(), None);
        for t in 3..=30 { m.feed(t as f64, t * 10); }
        assert_eq!(m.left(600), Some(60.0));
        // стало вдвое медленнее: через 15 секунд оценка уже новая
        for t in 1..=16 { m.feed(30.0 + t as f64, 300 + t * 5); }
        assert_eq!(m.left(600), Some(120.0));
        // новый шаг начинается с нуля
        m.feed(50.0, 0);
        assert_eq!(m.rate(), None);
        // стоим на месте: времени не обещаем
        m.feed(60.0, 0);
        assert_eq!(m.left(600), None);
        assert_eq!(left(20.0), "осталось меньше минуты");
        assert_eq!(left(200.0), "осталось около 4 минут");
        assert_eq!(left(21.0 * 60.0), "осталось около 21 минуты");
        assert_eq!(left(11.0 * 60.0), "осталось около 11 минут");
        assert_eq!(left(80.0 * 60.0), "осталось около 1 ч 20 мин");
    }

    #[test]
    fn sizes() {
        assert_eq!(size(31_029_460_992), "28,9 ГБ");
        assert_eq!(size(32 * GB), "32 ГБ");
        assert_eq!(size(300 << 20), "300 МБ");
    }
}
