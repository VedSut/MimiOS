//! Криптография связи с телефоном: только то, что уже есть в Windows (CNG). Ничего своего здесь нет — лишь обёртки,
//! которые на любые чужие данные отвечают None, а не паникой.

use windows_sys::Win32::Security::Cryptography::*;

pub use mimi_link::{b64, same, unb64, Key, Point, TAG};

pub fn random<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0u8; N];
    (unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), N as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) } == 0).then_some(b)
}

fn hash(alg: BCRYPT_ALG_HANDLE, key: &[u8], parts: &[&[u8]]) -> Option<Key> {
    let data = parts.concat();
    let mut o = [0u8; 32];
    let k = if key.is_empty() { std::ptr::null() } else { key.as_ptr() };
    (unsafe { BCryptHash(alg, k, key.len() as u32, data.as_ptr(), data.len() as u32, o.as_mut_ptr(), 32) } == 0).then_some(o)
}
pub fn sha256(parts: &[&[u8]]) -> Option<Key> { hash(BCRYPT_SHA256_ALG_HANDLE, &[], parts) }
pub fn hmac(key: &Key, parts: &[&[u8]]) -> Option<Key> { hash(BCRYPT_HMAC_SHA256_ALG_HANDLE, key, parts) }

/// этой криптографией общий протокол (apps/link) считает метки; внутри — ключ телефона, если он нужен
pub struct Cng<'a>(pub Option<&'a Key>);
impl mimi_link::Crypto for Cng<'_> {
    fn sha256(&mut self, parts: &[&[u8]]) -> Option<Key> { sha256(parts) }
    fn hmac(&mut self, key: &Key, parts: &[&[u8]]) -> Option<Key> { hmac(key, parts) }
    fn mac(&mut self, parts: &[&[u8]]) -> Option<Key> { hmac(self.0?, parts) }
}

struct Kh(BCRYPT_KEY_HANDLE);
impl Drop for Kh { fn drop(&mut self) { unsafe { BCryptDestroyKey(self.0); } } }
// ключ CNG можно передавать между потоками, пользуется им один
unsafe impl Send for Kh {}

/// открытый ключ другой стороны; точку не с кривой Windows отвергает сама
fn public(alg: BCRYPT_ALG_HANDLE, magic: u32, p: &Point) -> Option<Kh> {
    if p[0] != 4 { return None; }
    let mut b = Vec::with_capacity(72);
    b.extend(magic.to_le_bytes());
    b.extend(32u32.to_le_bytes());
    b.extend(&p[1..]);
    let mut h = std::ptr::null_mut();
    (unsafe { BCryptImportKeyPair(alg, std::ptr::null_mut(), BCRYPT_ECCPUBLIC_BLOB, &mut h, b.as_ptr(), b.len() as u32, 0) } == 0 && !h.is_null()).then(|| Kh(h))
}

/// ключ на одно соединение
pub struct Pair { key: Kh, pub open: Point }

impl Pair {
    pub fn new() -> Option<Pair> {
        let mut h = std::ptr::null_mut();
        if unsafe { BCryptGenerateKeyPair(BCRYPT_ECDH_P256_ALG_HANDLE, &mut h, 256, 0) } != 0 { return None; }
        let key = Kh(h);
        let (mut b, mut n) = ([0u8; 72], 0u32);
        unsafe {
            if BCryptFinalizeKeyPair(key.0, 0) != 0 || BCryptExportKey(key.0, std::ptr::null_mut(), BCRYPT_ECCPUBLIC_BLOB, b.as_mut_ptr(), 72, &mut n, 0) != 0 || n != 72 { return None; }
        }
        let mut open = [4u8; 65];
        open[1..].copy_from_slice(&b[8..]);
        Some(Pair { key, open })
    }

    /// заданный ключ: для проверки на общих примерах с приложением
    #[cfg(test)]
    pub fn fixed(open: &Point, secret: &Key) -> Option<Pair> {
        let mut b = Vec::new();
        b.extend(BCRYPT_ECDH_PRIVATE_P256_MAGIC.to_le_bytes());
        b.extend(32u32.to_le_bytes());
        b.extend(&open[1..]);
        b.extend(secret);
        let mut h = std::ptr::null_mut();
        (unsafe { BCryptImportKeyPair(BCRYPT_ECDH_P256_ALG_HANDLE, std::ptr::null_mut(), BCRYPT_ECCPRIVATE_BLOB, &mut h, b.as_ptr(), b.len() as u32, 0) } == 0).then(|| Pair { key: Kh(h), open: *open })
    }

    /// общий секрет: координата X, старший байт первым
    pub fn agree(&self, other: &Point) -> Option<Key> {
        let o = public(BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECDH_PUBLIC_P256_MAGIC, other)?;
        let mut s = std::ptr::null_mut();
        let (mut x, mut n) = ([0u8; 32], 0u32);
        unsafe {
            if BCryptSecretAgreement(self.key.0, o.0, &mut s, 0) != 0 { return None; }
            let ok = BCryptDeriveKey(s, BCRYPT_KDF_RAW_SECRET, std::ptr::null(), x.as_mut_ptr(), 32, &mut n, 0) == 0 && n == 32;
            BCryptDestroySecret(s);
            if !ok { return None; }
        }
        x.reverse(); // Windows отдаёт его младшим байтом вперёд
        Some(x)
    }
}

/// подпись ECDSA P-256 над SHA-256(data); подпись — r | s по 32 байта
pub fn signed(open: &Point, data: &[u8], sig: &[u8]) -> bool {
    let (Some(k), Some(h)) = (public(BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, open), sha256(&[data])) else { return false };
    sig.len() == 64 && unsafe { BCryptVerifySignature(k.0, std::ptr::null(), h.as_ptr(), 32, sig.as_ptr(), 64, 0) } == 0
}
pub fn point_ok(p: &Point) -> bool { public(BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, p).is_some() }

/// AES-256-GCM в одну сторону; номер сообщения — счётчик, он никогда не повторяется и по сети не передаётся
pub struct Stream { key: Kh, n: u64 }

impl Stream {
    pub fn new(k: &Key) -> Option<Stream> {
        let mut h = std::ptr::null_mut();
        (unsafe { BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut h, std::ptr::null_mut(), 0, k.as_ptr(), 32, 0) } == 0).then(|| Stream { key: Kh(h), n: 0 })
    }

    fn run(&mut self, seal: bool, aad: &[u8], data: &mut [u8], tag: &mut [u8; TAG]) -> Option<()> {
        let mut iv = mimi_link::iv(self.n);
        self.n = self.n.checked_add(1)?;
        unsafe {
            let mut i: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO = std::mem::zeroed();
            i.cbSize = std::mem::size_of_val(&i) as u32;
            i.dwInfoVersion = 1;
            i.pbNonce = iv.as_mut_ptr();
            i.cbNonce = 12;
            i.pbAuthData = aad.as_ptr() as *mut u8;
            i.cbAuthData = aad.len() as u32;
            i.pbTag = tag.as_mut_ptr();
            i.cbTag = TAG as u32;
            let (p, len, mut n) = (data.as_mut_ptr(), data.len() as u32, 0u32);
            let inf = &i as *const _ as *const core::ffi::c_void;
            let r = if seal { BCryptEncrypt(self.key.0, p, len, inf, std::ptr::null_mut(), 0, p, len, &mut n, 0) } else { BCryptDecrypt(self.key.0, p, len, inf, std::ptr::null_mut(), 0, p, len, &mut n, 0) };
            (r == 0 && n == len).then_some(())
        }
    }

    /// зашифровать на месте и дописать метку
    pub fn seal(&mut self, aad: &[u8], data: &mut Vec<u8>) -> Option<()> {
        let mut t = [0u8; TAG];
        self.run(true, aad, data, &mut t)?;
        data.extend(t);
        Some(())
    }
    /// None — сообщение чужое, повторное, изменённое или не по порядку
    pub fn open(&mut self, aad: &[u8], data: &mut Vec<u8>) -> Option<()> {
        let n = data.len().checked_sub(TAG)?;
        let mut t = [0u8; TAG];
        t.copy_from_slice(&data[n..]);
        data.truncate(n);
        self.run(false, aad, data, &mut t)
    }
}

/// спрятать от других пользователей компьютера: расшифрует только эта учётная запись
pub fn protect(d: &[u8]) -> Option<Vec<u8>> { dpapi(d, true) }
pub fn unprotect(d: &[u8]) -> Option<Vec<u8>> { dpapi(d, false) }
fn dpapi(d: &[u8], hide: bool) -> Option<Vec<u8>> {
    unsafe {
        let i = CRYPT_INTEGER_BLOB { cbData: d.len() as u32, pbData: d.as_ptr() as *mut u8 };
        let mut o = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let (z, f) = (std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN);
        let ok = if hide { CryptProtectData(&i, z, z as _, z as _, z as _, f, &mut o) } else { CryptUnprotectData(&i, std::ptr::null_mut(), z as _, z as _, z as _, f, &mut o) } != 0;
        if !ok || o.pbData.is_null() { return None; }
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        windows_sys::Win32::Foundation::LocalFree(o.pbData as _);
        Some(v)
    }
}

// ------------------------------------------------------------------ запись байтов буквами

/// ровно N байт
pub fn unb64n<const N: usize>(s: &str) -> Option<[u8; N]> { if s.len() > N * 2 { return None; } unb64(s)?.try_into().ok() }

pub fn hex(d: &[u8]) -> String { d.iter().map(|b| format!("{b:02x}")).collect() }
