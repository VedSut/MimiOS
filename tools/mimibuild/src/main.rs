//! Сборка образа MimiOS и выпусков. Запускать от администратора, образ — задачей планировщика от SYSTEM.

mod act;
#[path = "../../../apps/usb/src/disk.rs"]
#[allow(dead_code)]
mod disk;
mod image;
#[path = "../../../apps/mimi/src/link/json.rs"]
#[allow(dead_code)]
mod json;
mod reg;
mod release;
mod split;
mod updates;
mod usb;
#[path = "../../../apps/usb/src/util.rs"]
#[allow(dead_code)]
mod shared;
mod util {
    pub use crate::shared::*;
    #[cfg(test)]
    pub use crate::tests::rand_u32; // для проверок json.rs
}

use act::{base, Ctx, Res};
use std::collections::HashMap;

const HELP: &str = r"mimibuild <шаг> [ключи] [--plan]

Образ с нуля: extract, install, stage1, shell, boot, export, iso. Последние четыре вместе — rebuild.
  extract                                      носитель, WinPE и Windows 10 Pro из официального ESD
  install  [--skip-cleanup] [--skip-export]    облегчить и оформить Windows
  stage1   [--no-commit]                       службы, тема окон, значки
  updates  [--wim F] [--mount D] [--updates D] [--state D] [--ubr N]   обновления Windows (от SYSTEM)
  shell    [--no-commit]                       оболочка и программы Mimi
  boot                                         среда установки
  export   [--split]                           упаковать образ; --split: частями для FAT32
  iso      [--stub | --wim] [--suffix S]       собрать ISO
  rebuild  [--iso-only] [--split] [--suffix S] свежий ISO по готовому образу
  usb      [--disk 1] [--model DataTraveler]   записать флешку: СТИРАЕТСЯ ЦЕЛИКОМ

Выпуск:
  update   [--exe F] [--out D] [--script F] [--reboot]                 подписанный пакет обновления
  release  [--repo R] [--notes T | --notes-file F] [--files F,F…] [--update-script F] [--reboot]
  split    --iso F [--name N.iso] [--out D] [--part-mb 1900]           части ISO и SHA256SUMS.txt

--plan: показать каждое действие и ничего не менять";

pub fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
pub fn unhex(s: &str) -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex")).collect() }

/// SHA-256 или SHA-1 файла
pub fn file_hash(p: &str, sha256: bool) -> Res<String> {
    use std::io::Read;
    use windows_sys::Win32::Security::Cryptography::*;
    let mut f = std::fs::File::open(p).map_err(|e| format!("{p}: {e}"))?;
    let (alg, len) = if sha256 { (BCRYPT_SHA256_ALG_HANDLE, 32) } else { (BCRYPT_SHA1_ALG_HANDLE, 20) };
    let (mut h, mut buf, mut o) = (std::ptr::null_mut(), vec![0u8; 1 << 20], vec![0u8; len]);
    let mut ok = unsafe { BCryptCreateHash(alg, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) } == 0;
    let r = loop {
        match f.read(&mut buf) { Ok(0) => break Ok(()), Ok(n) => ok &= unsafe { BCryptHashData(h, buf.as_ptr(), n as u32, 0) } == 0, Err(e) => break Err(format!("{p}: {e}")) }
    };
    ok &= unsafe { BCryptFinishHash(h, o.as_mut_ptr(), len as u32, 0) } == 0;
    unsafe { BCryptDestroyHash(h) };
    r?;
    if ok { Ok(hex(&o)) } else { Err(format!("{p}: хеш не посчитался")) }
}

/// ключи после шага. Незнакомый ключ — ошибка: опечатка в --split стоила бы часа сборки
struct Args(HashMap<String, String>);
impl Args {
    fn new(a: &[String], flags: &[&str], values: &[&str]) -> Res<Args> {
        let (mut m, mut it) = (HashMap::new(), a.iter());
        while let Some(x) = it.next() {
            let k = x.strip_prefix("--").unwrap_or("");
            let v = if flags.contains(&k) || k == "plan" { String::new() } else if values.contains(&k) { it.next().ok_or(format!("после {x} нужно значение"))?.clone() } else { return Err(format!("непонятно: {x}\n\n{HELP}")) };
            if m.insert(k.to_string(), v).is_some() { return Err(format!("{x} указан дважды")); }
        }
        Ok(Args(m))
    }
    fn on(&self, k: &str) -> bool { self.0.contains_key(k) }
    fn get(&self, k: &str, or: &str) -> String { self.0.get(k).cloned().unwrap_or(or.into()) }
    fn num<T: std::str::FromStr>(&self, k: &str, or: T) -> Res<T> { match self.0.get(k) { None => Ok(or), Some(v) => v.parse().map_err(|_| format!("--{k}: не число: {v}")) } }
}

fn run(a: &[String]) -> Res {
    let Some(step) = a.first() else { return Err(HELP.into()) };
    let args = |flags: &[&str], values: &[&str]| Args::new(&a[1..], flags, values);
    let c = &Ctx::new(a.iter().any(|x| x == "--plan"));
    match step.as_str() {
        "extract" => { args(&[], &[])?; image::extract(c) }
        "install" => { let o = args(&["skip-cleanup", "skip-export"], &[])?; image::install(c, o.on("skip-cleanup"), o.on("skip-export")) }
        "stage1" => image::stage1(c, args(&["no-commit"], &[])?.on("no-commit")),
        "updates" => {
            let o = args(&[], &["wim", "mount", "updates", "state", "ubr"])?;
            let b = base();
            updates::run(c, &updates::Opts {
                wim: o.get("wim", &format!(r"{b}\work\install.wim")), mount: o.get("mount", &format!(r"{b}\mount_upd")), updates: o.get("updates", &format!(r"{b}\downloads\updates_2026-12")),
                state: o.get("state", &format!(r"{b}\work\updates_state")), ubr: o.num("ubr", 6456)?,
            })
        }
        "shell" => image::shell(c, args(&["no-commit"], &[])?.on("no-commit")),
        "boot" => { args(&[], &[])?; image::boot(c) }
        "export" => image::export(c, args(&["split"], &[])?.on("split")),
        "iso" => { let o = args(&["stub", "wim"], &["suffix"])?; image::iso(c, o.on("stub"), o.on("wim"), &o.get("suffix", "")).map(|_| ()) }
        "rebuild" => { let o = args(&["iso-only", "split"], &["suffix"])?; image::rebuild(c, o.on("iso-only"), o.on("split"), &o.get("suffix", "")) }
        "usb" => { let o = args(&[], &["disk", "model"])?; usb::write(c, o.num("disk", 1)?, &o.get("model", "DataTraveler")) }
        "update" => { let o = args(&["reboot"], &["exe", "out", "script"])?; release::update(c, &o.get("exe", ""), &o.get("out", &format!(r"{}\out\update", base())), &o.get("script", ""), o.on("reboot")) }
        "release" => {
            let o = args(&["reboot"], &["repo", "notes", "notes-file", "files", "update-script"])?;
            let notes = match o.0.get("notes-file") { Some(f) => std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?.trim_start_matches('\u{feff}').to_string(), None => o.get("notes", "") };
            let files = o.get("files", "").split(',').filter(|f| !f.is_empty()).map(|f| f.replace('/', "\\")).collect();
            release::release(c, &release::Release { repo: o.get("repo", "VedSut/MimiOS"), notes, files, script: o.get("update-script", ""), reboot: o.on("reboot") })
        }
        "split" => { let o = args(&[], &["iso", "name", "out", "part-mb"])?; if !o.on("iso") { return Err("нужен --iso".into()); } split::split(c, &o.get("iso", ""), &o.get("name", ""), &o.get("out", &format!(r"{}\out\split", base())), o.num("part-mb", 1900)?) }
        _ => Err(format!("нет шага {step}\n\n{HELP}")),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&a) { eprintln!("{e}"); std::process::exit(1); }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn rand_u32() -> u32 {
        thread_local! { static S: std::cell::Cell<u32> = const { std::cell::Cell::new(2463534242) }; }
        S.with(|s| { let mut x = s.get(); x ^= x << 13; x ^= x >> 17; x ^= x << 5; s.set(x); x })
    }

    #[test]
    fn typo_in_a_key_stops() {
        let a = |t: &str| Args::new(&t.split(' ').map(String::from).collect::<Vec<_>>(), &["split"], &["suffix"]);
        let o = a("--split --suffix _v2 --plan").unwrap();
        assert!(o.on("split") && o.get("suffix", "") == "_v2");
        for t in ["--spilt", "split", "--suffix", "--split --split"] { assert!(a(t).is_err(), "{t}"); }
    }

    /// прогон шага в песочнице: MIMIBUILD_RUN="shell --no-commit", MIMIBUILD_BASE=папка (см. compare\)
    #[test]
    #[ignore]
    fn sandbox() {
        let a: Vec<String> = std::env::var("MIMIBUILD_RUN").unwrap().split('|').map(String::from).collect();
        let r = run(&a);
        println!("ИТОГ {r:?}");
        r.unwrap();
    }
}
