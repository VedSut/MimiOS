//! Последний образ на GitHub: найти, скачать с докачкой, сверить каждую часть и целое.
//! Образ лежит кусками «имя.iso.001, .002…» (их режет mimibuild split) и SHA256SUMS.txt. Куски сразу пишутся на свои места в одном файле.

use crate::http;
use crate::util::*;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const FEED: &str = "https://api.github.com/repos/VedSut/MimiOS/releases?per_page=100";
const FILES: &str = "https://github.com/VedSut/MimiOS/releases/download/";

#[derive(Clone, Debug, PartialEq)]
pub struct Part { pub name: String, pub url: String, pub size: u64 }
#[derive(Clone, Debug, PartialEq)]
pub struct Image { pub version: String, pub name: String, pub parts: Vec<Part>, sums: String }
impl Image {
    pub fn bytes(&self) -> u64 { self.parts.iter().map(|p| p.size).sum() }
    /// для --demo и --shot
    pub fn sample() -> Image { Image { version: env!("CARGO_PKG_VERSION").into(), name: "MimiOS.iso".into(), parts: vec![Part { name: String::new(), url: String::new(), size: 3_900_000_000 }], sums: String::new() } }
}

pub fn latest() -> Result<Image, String> { find(&http::get_text(FEED, Some("application/vnd.github+json"))?) }

/// числа "key": 123 из JSON. В тексте выпуска кавычки экранированы, поэтому спутать с ним нельзя
fn numbers(json: &str, key: &str) -> Vec<u64> {
    json.split(&format!("\"{key}\"")).skip(1).filter_map(|t| {
        let t = t.trim_start().strip_prefix(':')?.trim_start();
        t[..t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len())].parse().ok()
    }).collect()
}

/// самый новый выпуск, в котором есть образ
fn find(json: &str) -> Result<Image, String> {
    let (urls, sizes) = (http::json_strings(json, "browser_download_url"), numbers(json, "size"));
    if urls.len() != sizes.len() { return Err("GitHub ответил непонятно. Попробуй позже или выбери файл ISO".into()); }
    let mut tags: Vec<(Vec<u32>, String, Vec<Part>)> = Vec::new();
    for (url, size) in urls.into_iter().zip(sizes) {
        let Some((tag, name)) = url.strip_prefix(FILES).and_then(|r| r.split_once('/')) else { continue };
        // из имени получится имя файла на диске
        if !name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) { continue; }
        let p = Part { name: name.into(), url: url.clone(), size };
        match tags.iter_mut().find(|t| t.1 == tag) {
            Some(t) => t.2.push(p),
            None => tags.push((tag.trim_start_matches('v').split('.').map(|n| n.parse().unwrap_or(0)).collect(), tag.into(), vec![p])),
        }
    }
    tags.sort_by(|a, b| b.0.cmp(&a.0));
    let mut old = None;
    for (_, tag, files) in tags {
        let version = tag.trim_start_matches('v').to_string();
        if old.is_none() && files.iter().any(|f| f.name.ends_with(".iso.7z.001")) { old = Some(version.clone()); }
        let Some(name) = files.iter().find_map(|f| f.name.strip_suffix(".001").or(Some(&f.name)).filter(|n| n.ends_with(".iso"))).map(String::from) else { continue };
        let mut parts: Vec<Part> = files.iter().filter(|f| f.name == name || f.name.strip_prefix(&name).and_then(|r| r.strip_prefix('.')).is_some_and(|r| r.len() == 3 && r.parse::<u32>().is_ok())).cloned().collect();
        parts.sort_by(|a, b| a.name.cmp(&b.name));
        let whole = parts.len() == 1 && parts[0].name == name || parts.iter().enumerate().all(|(i, p)| p.name == format!("{name}.{:03}", i + 1));
        let sums = files.iter().find(|f| f.name == "SHA256SUMS.txt").map(|f| f.url.clone());
        return match sums {
            Some(sums) if whole => Ok(Image { version, name, parts, sums }),
            _ => Err(format!("В выпуске {version} образ выложен не полностью. Попробуй позже")),
        };
    }
    Err(match old {
        Some(v) => format!("Последний образ, {v}, лежит на GitHub архивом 7z, его я не распаковываю. Скачай обе части, распакуй их программой 7-Zip и выбери здесь файл ISO"),
        None => "На GitHub пока нет ни одного образа. Выбери файл ISO, если он у тебя есть".into(),
    })
}

type Sums = Vec<(String, Sum)>;

/// строки «сумма  имя», как у sha256sum
fn sums(text: &str) -> Sums {
    text.trim_start_matches('\u{FEFF}').lines().filter_map(|l| {
        let (h, n) = l.trim().split_once(char::is_whitespace)?;
        if h.len() != 64 || !h.is_ascii() { return None; }
        let mut s = [0u8; 32];
        for (i, o) in s.iter_mut().enumerate() { *o = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()?; }
        Some((n.trim_start().trim_start_matches('*').to_string(), s))
    }).collect()
}

pub enum Say { Got(u64), Check(u64), Wait }

/// папка, где уже лежит начатое, иначе первая, где хватит места
fn place(name: &str, need: u64, dirs: &[(PathBuf, u64)]) -> Result<PathBuf, String> {
    let have = |d: &Path| [name.to_string(), format!("{name}.part")].iter().filter_map(|n| d.join(n).metadata().ok()).map(|m| m.len()).max();
    let need = need + (64 << 20);
    dirs.iter().find(|(d, free)| have(d).is_some_and(|h| free + h >= need)).or_else(|| dirs.iter().find(|d| d.1 >= need)).map(|d| d.0.clone())
        .ok_or_else(|| format!("Для образа нужно {} свободного места на диске этого компьютера. Освободи место и попробуй снова", size(need)))
}

/// скачать образ и вернуть открытый файл: между проверкой и записью подменить его нельзя
pub fn download(img: &Image, say: &mut dyn FnMut(Say), stop: &AtomicBool) -> Result<(File, PathBuf), String> {
    let list = sums(&http::get_text(&img.sums, None)?);
    let to = place(&img.name, img.bytes(), &crate::disk::folders())?;
    let (ready, part) = (to.join(&img.name), to.join(format!("{}.part", img.name)));
    // чтение и переименование другим программам можно, запись нельзя. Готовый файл и сами только читаем
    let open = |p: &Path, new: bool| std::fs::OpenOptions::new().read(true).write(new).create(new).truncate(false).share_mode(5).open(p);
    if ready.metadata().is_ok_and(|m| m.len() == img.bytes()) {
        if let Ok(f) = open(&ready, false) {
            match assemble(&f, img, &list, &mut |_, _, _| Err(String::new()), say, stop, None) { Ok(()) => return Ok((f, ready)), Err(e) if e == STOPPED => return Err(e), Err(_) => {} }
        }
    }
    let f = open(&part, true).map_err(|e| format!("Не получилось записать в папку {}: {e}", to.display()))?;
    assemble(&f, img, &list, &mut |url, from, sink| http::stream(url, from, sink), say, stop, Some(Duration::from_secs(2)))?;
    let done = !ready.exists() && std::fs::rename(&part, &ready).is_ok();
    Ok((f, if done { ready } else { part }))
}

type Sink<'a> = &'a mut dyn FnMut(u64, &[u8]) -> Result<(), String>;
type Fetch<'a> = &'a mut dyn FnMut(&str, u64, Sink) -> Result<(), String>;

/// pause — первая пауза между попытками; без неё ничего не качаем и чужой файл не трогаем
fn assemble(f: &File, img: &Image, list: &Sums, fetch: Fetch, say: &mut dyn FnMut(Say), stop: &AtomicBool, pause: Option<Duration>) -> Result<(), String> {
    let want = |n: &str| list.iter().find(|s| s.0.eq_ignore_ascii_case(n)).map(|s| s.1).ok_or_else(|| format!("В выпуске нет контрольной суммы для {n}, проверить скачанное нечем"));
    let whole = want(&img.name)?;
    let want: Vec<Sum> = img.parts.iter().map(|p| want(&p.name)).collect::<Result<_, _>>()?;
    let disk = |e: std::io::Error| format!("Образ не записывается на диск: {e}");
    if f.metadata().map_err(disk)?.len() > img.bytes() && pause.is_some() { f.set_len(img.bytes()).map_err(disk)?; }
    let mut all = Sha::new();
    let mut base = 0;
    for (p, want) in img.parts.iter().zip(want) {
        let mut again = pause.is_some();
        loop {
            if let Some(pause) = pause { fill(f, p, base, fetch, say, stop, pause)?; }
            let (mut one, mut both) = (Sha::new(), all.clone());
            let mut buf = vec![0u8; 1 << 20];
            let mut at = 0;
            while at < p.size {
                go_on(stop)?;
                let n = (p.size - at).min(buf.len() as u64) as usize;
                read_at(f, base + at, &mut buf[..n]).map_err(|e| format!("Скачанный образ не читается: {e}"))?;
                one.add(&buf[..n]);
                both.add(&buf[..n]);
                at += n as u64;
                say(Say::Check(base + at));
            }
            if one.sum() == want { all = both; break; }
            if !again { return Err(format!("Файл {} скачался с ошибкой: контрольная сумма не сошлась", p.name)); }
            // испорченный кусок качаем заново один раз
            again = false;
            f.set_len(base).map_err(disk)?;
        }
        base += p.size;
    }
    if all.sum() != whole { return Err("Контрольная сумма целого образа не сошлась. Записывать его нельзя".into()); }
    Ok(())
}

/// докачать кусок. Что уже есть, видно по длине файла
fn fill(f: &File, p: &Part, base: u64, fetch: Fetch, say: &mut dyn FnMut(Say), stop: &AtomicBool, pause: Duration) -> Result<(), String> {
    let mut have = f.metadata().map_err(|e| e.to_string())?.len().saturating_sub(base).min(p.size);
    let mut misses = 0;
    while have < p.size {
        go_on(stop)?;
        let (start, mut fatal) = (have, None);
        let r = fetch(&p.url, have, &mut |at, b| {
            let r = go_on(stop).and_then(|_| if at + b.len() as u64 > p.size { Err(format!("Файл {} на GitHub другого размера. Попробуй позже", p.name)) } else { Ok(()) })
                .and_then(|_| write_at(f, base + at, b).map_err(|e| format!("Образ не записывается на диск: {e}")));
            if let Err(e) = r { fatal = Some(e.clone()); return Err(e); }
            have = at + b.len() as u64;
            say(Say::Got(base + have));
            Ok(())
        });
        if let Some(e) = fatal { return Err(e); }
        if have >= p.size { break; }
        misses = if have > start { 0 } else { misses + 1 };
        if misses == 5 { return Err(format!("{}. Скачанное сохранено, продолжу с того же места", r.err().unwrap_or("Файл пришёл не целиком".into()))); }
        say(Say::Wait);
        // 2, 4, 8, 16 секунд; «Остановить» ждать не заставляем
        for _ in 0..20u32 << misses { go_on(stop)?; std::thread::sleep(pause / 20); }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(rel: &[(&str, &[(&str, u64)])]) -> String {
        let r: Vec<String> = rel.iter().map(|(t, a)| {
            let a: Vec<String> = a.iter().map(|(n, s)| format!(r#"{{"name":"{n}","size": {s},"digest":"sha256:00","browser_download_url":"{FILES}{t}/{n}"}}"#)).collect();
            format!(r#"{{"tag_name":"{t}","assets":[{}],"body":"в тексте бывает \"size\": 5 и \"browser_download_url\": \"x\""}}"#, a.join(","))
        }).collect();
        format!("[{}]", r.join(","))
    }

    #[test]
    fn newest_image() {
        let old = ("v1.4.2", &[("M.iso.7z.001", 5), ("M.iso.7z.002", 5), ("SHA256SUMS.txt", 1)][..]);
        let no = ("v2.2.0", &[("Mimi.exe", 9), ("MimiOS-update.zip", 8)][..]);
        let v21 = ("v2.1.0", &[("Mimi.exe", 9), ("B.iso.002", 30), ("B.iso.001", 70), ("SHA256SUMS.txt", 1)][..]);
        let v29 = ("v2.0.9", &[("A.iso.001", 1), ("SHA256SUMS.txt", 1)][..]);
        let i = find(&json(&[no, v29, v21, old])).unwrap();
        assert_eq!((i.version.as_str(), i.name.as_str(), i.bytes()), ("2.1.0", "B.iso", 100));
        assert_eq!(i.parts.iter().map(|p| p.size).collect::<Vec<_>>(), [70, 30]);
        assert_eq!(i.sums, format!("{FILES}v2.1.0/SHA256SUMS.txt"));
        // только старый архив, пусто, нет куска, нет сумм, опасное имя, чужой адрес
        assert!(find(&json(&[no, old])).unwrap_err().contains("1.4.2, лежит на GitHub архивом 7z"));
        assert!(find(&json(&[no])).unwrap_err().contains("нет ни одного образа"));
        assert!(find("[]").is_err());
        assert!(find(&json(&[("v3.0.0", &[("C.iso.001", 1), ("C.iso.003", 1), ("SHA256SUMS.txt", 1)])])).unwrap_err().contains("не полностью"));
        assert!(find(&json(&[("v3.0.0", &[("C.iso.001", 1)])])).unwrap_err().contains("не полностью"));
        assert!(find(&json(&[("v3.0.0", &[("..%5CC.iso", 1), ("SHA256SUMS.txt", 1)])])).unwrap_err().contains("нет ни одного"));
        assert!(find(&json(&[v21]).replace("VedSut", "Other")).unwrap_err().contains("нет ни одного"));
        // образ меньше 2 ГБ лежит одним файлом
        assert_eq!(find(&json(&[("v3.0.0", &[("C.iso", 7), ("SHA256SUMS.txt", 1)])])).unwrap().parts.len(), 1);
    }

    #[test]
    fn sums_file() {
        let h = "ab".repeat(32);
        let s = sums(&format!("\u{FEFF}{h}  a.iso\r\n{h} *b.iso.001\r\n\r\nмусор строка\r\n{}  c\r\n", "zz".repeat(32)));
        assert_eq!(s, [("a.iso".to_string(), [0xab; 32]), ("b.iso.001".to_string(), [0xab; 32])]);
    }

    struct Net { data: Vec<u8>, image: Image, list: Sums, dir: PathBuf }
    impl Net {
        fn new(name: &str) -> Net {
            let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 + i / 251) as u8).collect();
            let sum = |b: &[u8]| { let mut h = Sha::new(); h.add(b); h.sum() };
            let part = |n: &str, size| Part { name: n.into(), url: n.into(), size };
            let dir = std::env::temp_dir().join(format!("mimiusb-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Net {
                image: Image { version: "1".into(), name: "x.iso".into(), parts: vec![part("x.iso.001", 200_000), part("x.iso.002", 100_000)], sums: String::new() },
                list: vec![("x.iso".into(), sum(&data)), ("x.iso.001".into(), sum(&data[..200_000])), ("x.iso.002".into(), sum(&data[200_000..]))],
                data, dir,
            }
        }
        fn file(&self) -> File { std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(self.dir.join("f")).unwrap() }
        fn part(&self, url: &str) -> &[u8] { if url.ends_with("1") { &self.data[..200_000] } else { &self.data[200_000..] } }
        fn go(&self, fetch: Fetch, stop: &AtomicBool) -> Result<(), String> { assemble(&self.file(), &self.image, &self.list, fetch, &mut |_| {}, stop, Some(Duration::ZERO)) }
    }
    impl Drop for Net { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }

    #[test]
    fn resumes_and_joins() {
        let n = Net::new("resume");
        let go = AtomicBool::new(false);
        // связь рвётся каждые 70 000 байт, докачка всегда с того же места
        let mut asked = Vec::new();
        n.go(&mut |u, from, sink| {
            asked.push((u.to_string(), from));
            let b = n.part(u);
            let end = (from as usize + 70_000).min(b.len());
            for (i, c) in b[from as usize..end].chunks(9_000).enumerate() { sink(from + i as u64 * 9_000, c)?; }
            if end < b.len() { Err("обрыв".into()) } else { Ok(()) }
        }, &go).unwrap();
        assert_eq!(asked.iter().map(|a| a.1).collect::<Vec<_>>(), [0, 70_000, 140_000, 0, 70_000]);
        assert_eq!(std::fs::read(n.dir.join("f")).unwrap(), n.data);
        // всё уже скачано: в сеть не ходим
        n.go(&mut |_, _, _| panic!("лишний запрос"), &go).unwrap();
        // программу закрыли на середине второго куска; сервер докачку не умеет и шлёт с начала
        n.file().set_len(250_000).unwrap();
        n.go(&mut |u, from, sink| { assert_eq!((u, from), ("x.iso.002", 50_000)); sink(0, n.part(u)) }, &go).unwrap();
        assert_eq!(std::fs::read(n.dir.join("f")).unwrap(), n.data);
    }

    #[test]
    fn bad_bytes_and_stop() {
        let n = Net::new("bad");
        let go = AtomicBool::new(false);
        // испорченный кусок качается ещё раз, и только он
        let mut asked = Vec::new();
        n.go(&mut |u, from, sink| {
            let mut b = n.part(u)[from as usize..].to_vec();
            if u.ends_with("2") && !asked.contains(&u.to_string()) { b[5] ^= 1; }
            asked.push(u.to_string());
            sink(from, &b)
        }, &go).unwrap();
        assert_eq!(asked, ["x.iso.001", "x.iso.002", "x.iso.002"]);
        // портится всегда — отказ, а не запись
        n.file().set_len(0).unwrap();
        assert!(n.go(&mut |u, from, sink| { let mut b = n.part(u).to_vec(); b[5] ^= 1; sink(from, &b[from as usize..]) }, &go).unwrap_err().contains("не сошлась"));
        // длиннее обещанного
        n.file().set_len(0).unwrap();
        assert!(n.go(&mut |_, _, sink| sink(0, &n.data), &go).unwrap_err().contains("другого размера"));
        // нет сети совсем: пять попыток и понятный ответ
        n.file().set_len(0).unwrap();
        let mut tries = 0;
        assert!(n.go(&mut |_, _, _| { tries += 1; Err("Нет интернета".into()) }, &go).unwrap_err().contains("Нет интернета. Скачанное сохранено"));
        assert_eq!(tries, 5);
        // сумма целого другая, хотя части сошлись; суммы нет вовсе
        let mut m = Net::new("whole");
        m.list[0].1 = [0; 32];
        assert!(m.go(&mut |u, from, sink| sink(from, &m.part(u)[from as usize..]), &go).unwrap_err().contains("целого образа"));
        m.list.remove(0);
        assert!(m.go(&mut |_, _, _| panic!("не должно качаться"), &go).unwrap_err().contains("нет контрольной суммы"));
        go.store(true, std::sync::atomic::Ordering::Relaxed);
        n.file().set_len(0).unwrap();
        assert_eq!(n.go(&mut |_, _, _| panic!("уже остановлено"), &go).unwrap_err(), STOPPED);
    }

    #[test]
    fn where_to_put() {
        let n = Net::new("place");
        let other = n.dir.join("other");
        let gb = |k: u64| k * GB;
        assert_eq!(place("x.iso", gb(4), &[(other.clone(), gb(3)), (n.dir.clone(), gb(5))]).unwrap(), n.dir);
        assert!(place("x.iso", gb(4), &[(other.clone(), gb(3))]).unwrap_err().contains("4,1 ГБ"));
        // начатое продолжаем там, где начали
        std::fs::write(n.dir.join("x.iso.part"), "1").unwrap();
        assert_eq!(place("x.iso", gb(4), &[(other, gb(9)), (n.dir.clone(), gb(5))]).unwrap(), n.dir);
    }

    /// весь путь на настоящем образе: части от mimibuild split отдаёт местный сервер, MIMI_PARTS=http://127.0.0.1:порт/имя.iso, MIMI_SIZES=размеры частей
    #[test]
    #[ignore = "нужен местный сервер"]
    fn local() {
        let base = std::env::var("MIMI_PARTS").unwrap();
        let name = base.rsplit('/').next().unwrap().to_string();
        let parts = std::env::var("MIMI_SIZES").unwrap().split(',').enumerate().map(|(i, s)| Part { name: format!("{name}.{:03}", i + 1), url: format!("{base}.{:03}", i + 1), size: s.parse().unwrap() }).collect();
        let img = Image { version: "0".into(), name: name.clone(), parts, sums: base.replace(&name, "SHA256SUMS.txt") };
        let go = AtomicBool::new(false);
        let mut waits = 0;
        let (f, path) = download(&img, &mut |s| if matches!(s, Say::Wait) { waits += 1 }, &go).unwrap();
        assert!(waits > 0, "сервер должен был оборвать связь");
        assert_eq!(path.file_name().unwrap().to_string_lossy(), name);
        // пока файл у нас, менять его нельзя
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        let iso = crate::iso::Iso::from(f, &path, true).unwrap_or_else(|e| panic!("{e}"));
        assert!(iso.items.len() > 50);
        drop(iso);
        // второй раз — только сверка, без сети
        let mut got = 0;
        let (f, _) = download(&img, &mut |s| if matches!(s, Say::Got(_)) { got += 1 }, &go).unwrap();
        assert_eq!(got, 0);
        drop(f);
        std::fs::remove_file(path).unwrap();
    }

    /// настоящий GitHub: разбор ответа и докачка 64-байтной подписи с середины
    #[test]
    #[ignore = "нужен интернет"]
    fn live() {
        println!("{:?}", latest());
        let url = format!("{FILES}v2.0.1/MimiOS-update.sig");
        let (mut all, mut tail) = (Vec::new(), Vec::new());
        http::stream(&url, 0, |at, b| { assert_eq!(at, all.len() as u64); all.extend_from_slice(b); Ok(()) }).unwrap();
        http::stream(&url, 40, |at, b| { assert_eq!(at, 40 + tail.len() as u64); tail.extend_from_slice(b); Ok(()) }).unwrap();
        assert_eq!((all.len(), &all[40..]), (64, &tail[..]));
    }
}
