//! Пакет обновления для Mimi Store и выпуск на GitHub.

use crate::act::*;
use crate::json::J;
use ed25519_compact::{KeyPair, Seed};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn version() -> Res<String> {
    let p = format!(r"{}\apps\mimi\Cargo.toml", src());
    let t = std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))?;
    t.lines().find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"')).map(String::from).ok_or(format!("нет версии в {p}"))
}

/// Пакет обновления: out\update\MimiOS-update.zip и подпись MimiOS-update.sig.
/// Внутри те же файлы, что shell кладёт в образ. Если меняется что-то ещё (реестр, службы), передать --script путь.cmd:
/// он выполнится с правами системы. --reboot — попросить перезагрузку.
/// Ключ подписи лежит вне git: %LOCALAPPDATA%\MimiOS-build\update.key. Без него обновления не выпустить.
pub fn update(c: &Ctx, exe: &str, out: &str, script: &str, reboot: bool) -> Res {
    let src = src();
    let mut key = format!(r"{}\MimiOS-build\update.key", std::env::var("LOCALAPPDATA").unwrap_or_default());
    if !Path::new(&key).exists() { key = r"D:\MimiOS-key\update.key".into(); } // копия, которая переживает переустановку Windows
    if !Path::new(&key).exists() { return Err(format!("нет ключа подписи: {key}")); }
    let ver = version()?;
    let mut exe = exe.to_string();
    if exe.is_empty() {
        // всегда свежая сборка: старый Mimi.exe под новым номером обновлялся бы снова и снова
        let n = c.exec(Some(&format!(r"{src}\apps\mimi")), "cargo", &["build", "--release"], Show::All)?.0;
        if n != 0 { return Err(format!("cargo build -> {n}")); }
        exe = format!(r"{src}\apps\mimi\target\release\Mimi.exe");
    }

    let t = format!(r"{out}\tree");
    c.remove(&t)?;
    crate::image::copy_mimi(c, &exe, &format!(r"{t}\Windows"))?;
    let mut m = format!("version={ver}\nreboot={}", reboot as u8);
    if !script.is_empty() { c.copy(script, &format!(r"{t}\update.cmd"))?; m += "\nrun=update.cmd"; }
    c.write(&format!(r"{t}\manifest.txt"), &m, Enc::Utf8)?;

    let (zip, sig) = (format!(r"{out}\MimiOS-update.zip"), format!(r"{out}\MimiOS-update.sig"));
    for p in [&zip, &sig] { c.remove(p)?; }
    let tar = format!(r"{}\System32\tar.exe", std::env::var("WINDIR").unwrap_or(r"C:\Windows".into()));
    let mut args = vec!["-a", "-c", "-f", &zip, "-C", &t, "manifest.txt", "Windows"];
    if !script.is_empty() { args.push("update.cmd"); }
    let n = c.exec(None, &tar, &args, Show::All)?.0;
    if n != 0 { return Err(format!("tar -> {n}")); }
    if c.plan { println!("  sign   {zip} -> {sig}   (ключ {key})\n  delete {t}"); return Ok(()); }
    std::fs::write(&sig, sign(&key, &zip)?).map_err(|e| format!("{sig}: {e}"))?;
    c.remove(&t)?;
    crate::say!(c, "{ver} -> {zip}, {:.1} МБ", size(&zip)? as f64 / (1 << 20) as f64);
    Ok(())
}

/// то же, что apps\mimi\examples\sign.rs: ключ — 32 случайных байта
fn sign(key: &str, file: &str) -> Res<Vec<u8>> {
    let seed = std::fs::read(key).ok().and_then(|b| Seed::from_slice(&b).ok()).ok_or("ключ подписи: нужно 32 байта")?;
    let k = KeyPair::from_seed(seed);
    let b = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let s = k.sk.sign(&b, None);
    k.pk.verify(&b, &s).map_err(|e| format!("подпись: {e}"))?;
    Ok(s.to_vec())
}

pub struct Release { pub repo: String, pub notes: String, /** каждый меньше 2 ГБ */ pub files: Vec<String>, pub script: String, pub reboot: bool }

/// Выпуск обновления Mimi на GitHub: тег vX.Y.Z из apps\mimi\Cargo.toml, вложения Mimi.exe (для версий до 1.2) и подписанный
/// пакет обновления, который ставит Mimi Store. Всё лежит в одном открытом репозитории: исходники, выпуски и пакет.
/// Пакет нужен в каждом выпуске: Mimi Store смотрит только на последний.
/// Токен берётся из Git Credential Manager (тот же вход, что для git push).
pub fn release(c: &Ctx, r: &Release) -> Res {
    for f in &r.files { if size(f)? >= 2 << 30 { return Err(format!("{f} больше 2 ГБ: GitHub не примет")); } }
    let ver = version()?;
    let (out, tag) = (format!(r"{}\out\update", base()), format!("v{ver}"));
    update(c, "", &out, &r.script, r.reboot)?;
    let mut all = vec![format!(r"{}\apps\mimi\target\release\Mimi.exe", src()), format!(r"{out}\MimiOS-update.zip"), format!(r"{out}\MimiOS-update.sig")];
    all.extend(r.files.iter().cloned());
    let api = format!("https://api.github.com/repos/{}/releases", r.repo);
    if c.plan {
        println!("  exec   git credential fill   (токен GitHub)\n  GET    {api}/tags/{tag}\n  POST   {api}   черновик {tag}, если такого выпуска ещё нет");
        for f in &all { println!("  POST   вложение {} <- {f}   (прежнее с тем же именем удаляется)", name(f)); }
        println!("  PATCH  выпуск {tag}: опубликовать и сделать последним");
        return Ok(());
    }
    let hub = Hub { token: token()? };

    let mut rel = hub.api("GET", &format!("{api}/tags/{tag}"), None).unwrap_or(J::Null);
    if rel == J::Null {
        let text = if r.notes.is_empty() { format!("MimiOS {ver}") } else { r.notes.clone() };
        let body = J::Obj(vec![("tag_name".into(), tag.as_str().into()), ("name".into(), format!("MimiOS {ver}").into()), ("body".into(), text.into()), ("target_commitish".into(), "main".into()), ("draft".into(), true.into())]);
        rel = hub.api("POST", &api, Some(&body.to_string()))?;
    }
    if rel.str("url").is_empty() || rel.str("upload_url").is_empty() { return Err(format!("GitHub ответил не про выпуск: {rel}")); }
    // выпуск остаётся черновиком, пока не загрузится всё: обновление появляется у людей последним
    for f in &all { c.say(&hub.send(&rel, f)?); }
    if rel.flag("draft") == Some(true) { rel = hub.api("PATCH", rel.str("url"), Some(r#"{"draft":false,"make_latest":"true"}"#))?; }
    crate::say!(c, "{tag} -> {}", rel.str("html_url"));
    Ok(())
}

/// программа, которой нужен ввод
fn feed(exe: &str, args: &[&str], input: &str) -> Res<(i32, String)> {
    let bad = |e: std::io::Error| format!("{exe} не запускается: {e}");
    let mut kid = Command::new(exe).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(bad)?;
    let _ = kid.stdin.take().unwrap().write_all(input.as_bytes());
    let o = kid.wait_with_output().map_err(bad)?;
    Ok((o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned()))
}

fn token() -> Res<String> {
    let t = feed("git", &["credential", "fill"], "protocol=https\nhost=github.com\n\n")?.1;
    t.lines().find_map(|l| l.strip_prefix("password=")).filter(|t| !t.is_empty()).map(String::from).ok_or("нет токена GitHub в Git Credential Manager".into())
}

/// строка настроек curl
fn conf(k: &str, v: &str) -> String { format!("{k} = \"{}\"\n", v.replace('\\', "\\\\").replace('"', "\\\"")) }

/// адрес загрузки приходит с хвостом «{?name,label}»
fn upload_url(u: &str, name: &str) -> String { format!("{}?name={name}", u.split('{').next().unwrap()) }

struct Hub { token: String }
impl Hub {
    /// curl получает токен и текст через stdin, а не в командной строке: её видят другие программы
    fn curl(&self, args: &[&str], more: &str) -> Res<(i32, String)> {
        let base = ["-sS", "--fail-with-body", "--http1.1", "-K", "-", "-H", "User-Agent: MimiOS-release"];
        feed("curl.exe", &[&base, args].concat(), &(conf("header", &format!("Authorization: Bearer {}", self.token)) + more))
    }
    fn api(&self, method: &str, url: &str, body: Option<&str>) -> Res<J> {
        let mut args = vec!["-H", "Accept: application/vnd.github+json", "-X", method];
        if body.is_some() { args.extend(["-H", "Content-Type: application/json; charset=utf-8"]); }
        args.push(url);
        let (n, t) = self.curl(&args, &body.map_or(String::new(), |b| conf("data-raw", b)))?;
        if n != 0 { return Err(format!("{method} {url} -> curl {n} {t}")); }
        if t.trim().is_empty() { return Ok(J::Null); }
        J::parse(&t).ok_or(format!("{method} {url}: непонятный ответ"))
    }
    /// файл идёт потоком, не через память
    fn send(&self, rel: &J, path: &str) -> Res<String> {
        let name = name(path);
        for a in rel.arr("assets").iter().filter(|a| a.str("name").eq_ignore_ascii_case(name)) { self.api("DELETE", a.str("url"), None)?; }
        let (n, t) = self.curl(&["--retry", "3", "-H", "Content-Type: application/octet-stream", "-X", "POST", "-T", path, &upload_url(rel.str("upload_url"), name)], "")?;
        let mut got = J::parse(&t).unwrap_or(J::Null);
        if n != 0 || got.u64("size").unwrap_or(0) == 0 {
            // GitHub на больших файлах бывает отвечает 504, хотя файл принят: смотрим, что лежит в выпуске на самом деле
            if !cfg!(test) { std::thread::sleep(std::time::Duration::from_secs(20)); }
            let now = self.api("GET", rel.str("url"), None)?;
            let sum = format!("sha256:{}", crate::file_hash(path, true)?);
            got = now.arr("assets").iter().find(|a| a.str("name").eq_ignore_ascii_case(name) && a.str("state") == "uploaded" && a.str("digest") == sum).cloned().ok_or(format!("{name} -> curl {n} {t}"))?;
        }
        if got.u64("size") != Some(size(path)?) { return Err(format!("{name} загружен не полностью")); }
        Ok(format!("{name} -> {} байт, {}", size(path)?, got.str("digest")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_text() {
        let j = J::from("Строка «1»\n\"два\" \\три").to_string();
        assert_eq!(conf("data-raw", &j), "data-raw = \"\\\"Строка «1»\\\\u000a\\\\\\\"два\\\\\\\" \\\\\\\\три\\\"\"\n");
        assert_eq!(upload_url("https://u/1/assets{?name,label}", "a.zip"), "https://u/1/assets?name=a.zip");
        assert_eq!(upload_url("https://u/1/assets", "a"), "https://u/1/assets?name=a");
    }
}
