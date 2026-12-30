//! Мост между приложением и общим протоколом `apps/link`. Со стороны Kotlin — `net/Core.kt`.
//!
//! Хеши и метки считает Java: ключ телефона лежит в Android Keystore, и сюда он не попадает. Чужие данные дают null или -1,
//! массив не той длины и паника — IOException, как любой обрыв связи.

use jni::errors::{Error, ErrorPolicy, JniError, Result};
use jni::objects::{JByteArray, JObject, JValue};
use jni::strings::JNIStr;
use jni::sys::{jboolean, jint, jlong};
use jni::{jni_mangle, jni_sig, jni_str, Env, EnvUnowned};
use mimi_link::{Crypto, Key, Mode, Ticket};

/// всё, что пошло не так, — IOException. Исключение самой Java (отказал Keystore) уходит дальше как есть
struct Io;
impl<T: Default> ErrorPolicy<T, Error> for Io {
    type Captures<'a: 'b, 'b> = ();
    fn on_error<'a: 'b, 'b>(env: &mut Env<'a>, _: &mut (), _: Error) -> Result<T> { fail(env) }
    fn on_panic<'a: 'b, 'b>(env: &mut Env<'a>, _: &mut (), _: Box<dyn std::any::Any + Send>) -> Result<T> { fail(env) }
}
fn fail<T: Default>(env: &mut Env) -> Result<T> {
    // throw_new сообщает об успехе ошибкой JavaException
    if !env.exception_check() { let _ = env.throw_new(jni_str!("java/io/IOException"), jni_str!("Чужое сообщение")); }
    Ok(T::default())
}

/// криптография Java: Core.sha256 и Core.hmac, ключом телефона — Sealer.mac
struct Java<'e, 'l, 'o> { env: &'e mut Env<'l>, core: &'o JObject<'o>, sealer: Option<&'o JObject<'o>> }
impl Java<'_, '_, '_> {
    fn call(&mut self, on: &JObject, name: &JNIStr, key: Option<&Key>, parts: &[&[u8]]) -> Option<Key> {
        // своё исключение Java остаётся ждать, его увидит fail
        let data = self.env.byte_array_from_slice(&parts.concat()).ok()?;
        let r = match key {
            Some(k) => { let k = self.env.byte_array_from_slice(k).ok()?; self.env.call_method(on, name, jni_sig!("([B[B)[B"), &[JValue::Object(&k), JValue::Object(&data)]) }
            None => self.env.call_method(on, name, jni_sig!("([B)[B"), &[JValue::Object(&data)]),
        };
        let r = self.env.cast_local::<JByteArray>(r.ok()?.l().ok()?).ok()?;
        self.env.convert_byte_array(&r).ok()?.try_into().ok()
    }
}
impl Crypto for Java<'_, '_, '_> {
    fn sha256(&mut self, parts: &[&[u8]]) -> Option<Key> { self.call(self.core, jni_str!("sha256"), None, parts) }
    fn hmac(&mut self, key: &Key, parts: &[&[u8]]) -> Option<Key> { self.call(self.core, jni_str!("hmac"), Some(key), parts) }
    fn mac(&mut self, parts: &[&[u8]]) -> Option<Key> { self.call(self.sealer?, jni_str!("mac"), None, parts) }
}

fn arr<const N: usize>(env: &Env, a: &JByteArray) -> Result<[u8; N]> { env.convert_byte_array(a)?.try_into().map_err(|_| WRONG) }
const WRONG: Error = Error::JniCall(JniError::InvalidArguments);
/// null — данные чужие
fn give<'l>(env: &mut Env<'l>, v: Option<Vec<u8>>) -> Result<JByteArray<'l>> { match v { Some(v) => env.byte_array_from_slice(&v), None => Ok(JByteArray::null()) } }
/// ответа нет, только если отказала криптография Java
fn must<'l>(env: &mut Env<'l>, v: Option<Vec<u8>>) -> Result<JByteArray<'l>> { env.byte_array_from_slice(&v.ok_or(WRONG)?) }

macro_rules! native {
    ($($(#[$d:meta])* fn $name:ident($env:ident, $core:ident $(, $a:ident: $t:ty)*) -> $r:ty $body:block)*) => { $(
        $(#[$d])*
        #[jni_mangle("app.mimios.phone.net.Core")]
        #[allow(unused_braces)]
        pub extern "system" fn $name<'l>(mut env: EnvUnowned<'l>, $core: JObject<'l> $(, $a: $t)*) -> $r { env.with_env(|$env| -> Result<$r> { $body }).resolve::<Io>() }
    )* };
}

native! {
    fn hello_head(env, _core, pairing: jboolean, id: JByteArray<'l>, nonce: JByteArray<'l>, open: JByteArray<'l>) -> JByteArray<'l> {
        let v = mimi_link::head(if pairing { Mode::Pair } else { Mode::Link }, &arr(env, &id)?, &arr(env, &nonce)?, &arr(env, &open)?);
        env.byte_array_from_slice(&v)
    }
    fn hello_mac(env, core, k: JObject<'l>, head: JByteArray<'l>) -> JByteArray<'l> {
        let h = env.convert_byte_array(&head)?;
        let v = mimi_link::hello_mac(&mut Java { env, core: &core, sealer: Some(&k) }, &h);
        must(env, v.map(Into::into))
    }
    /// c2s | s2c | fin s | fin c | шесть цифр
    fn derive(env, core, k: JObject<'l>, hello: JByteArray<'l>, ns: JByteArray<'l>, es: JByteArray<'l>, x: JByteArray<'l>) -> JByteArray<'l> {
        let (h, ns, es, x) = (env.convert_byte_array(&hello)?, arr(env, &ns)?, arr(env, &es)?, arr(env, &x)?);
        let v = mimi_link::derive(&mut Java { env, core: &core, sealer: Some(&k) }, &h, &ns, &es, &x);
        must(env, v.map(|s| [&s.c2s[..], &s.s2c, &s.fin_s, &s.fin_c, s.code.as_bytes()].concat()))
    }
    fn pair_key(env, core, secret: JByteArray<'l>) -> JByteArray<'l> {
        let s = arr(env, &secret)?;
        let v = mimi_link::pair_key(&mut Java { env, core: &core, sealer: None }, &s);
        must(env, v.map(Into::into))
    }
    fn room(env, core, k: JObject<'l>) -> JByteArray<'l> {
        let v = mimi_link::room(&mut Java { env, core: &core, sealer: Some(&k) });
        must(env, v.map(Into::into))
    }
    fn frame(env, _core, text: jint) -> JByteArray<'l> { give(env, usize::try_from(text).ok().and_then(mimi_link::frame).map(Into::into)) }
    fn size(env, _core, len: JByteArray<'l>) -> jint { Ok(mimi_link::size(arr(env, &len)?).map_or(-1, |n| n as jint)) }
    fn iv(env, _core, n: jlong) -> JByteArray<'l> { env.byte_array_from_slice(&mimi_link::iv(n as u64)) }
    fn ask(env, core, k: JObject<'l>, nonce: JByteArray<'l>) -> JByteArray<'l> {
        let n = arr(env, &nonce)?;
        let v = mimi_link::ask(&mut Java { env, core: &core, sealer: Some(&k) }, &n);
        must(env, v)
    }
    /// порт или -1
    fn here(env, core, k: JObject<'l>, nonce: JByteArray<'l>, b: JByteArray<'l>) -> jint {
        let (n, b) = (env.convert_byte_array(&nonce)?, env.convert_byte_array(&b)?);
        let p = mimi_link::here_port(&mut Java { env, core: &core, sealer: Some(&k) }, &n, &b);
        if env.exception_check() { return Err(Error::JavaException); }
        Ok(p.map_or(-1, jint::from))
    }
    /// порт 2 | номер 16 | секрет 16 | адрес буквами
    fn ticket(env, _core, text: JByteArray<'l>) -> JByteArray<'l> {
        let t = env.convert_byte_array(&text)?;
        let t = std::str::from_utf8(&t).ok().and_then(Ticket::read);
        give(env, t.map(|t| [&t.port.to_be_bytes()[..], &t.id, &t.secret, t.host.to_string().as_bytes()].concat()))
    }
    fn allow_data(env, core, ask: JByteArray<'l>, v: JByteArray<'l>, face: JByteArray<'l>) -> JByteArray<'l> {
        let (a, v, f) = (env.convert_byte_array(&ask)?, env.convert_byte_array(&v)?, env.convert_byte_array(&face)?);
        let v = mimi_link::allow_data(&mut Java { env, core: &core, sealer: None }, &a, &v, &f);
        must(env, v)
    }
    fn cmd_data(env, core, ask: JByteArray<'l>, text: JByteArray<'l>) -> JByteArray<'l> {
        let (a, t) = (env.convert_byte_array(&ask)?, env.convert_byte_array(&text)?);
        let v = mimi_link::cmd_data(&mut Java { env, core: &core, sealer: None }, &a, &t);
        must(env, v)
    }
    fn raw_sign(env, _core, der: JByteArray<'l>) -> JByteArray<'l> {
        let d = env.convert_byte_array(&der)?;
        give(env, mimi_link::raw_sign(&d).map(Into::into))
    }
}
