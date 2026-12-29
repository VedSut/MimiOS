//! Файлы внутри образа. ISO не монтируется: у облегчённых Windows это бывает выключено, а в Проводнике появился бы лишний диск.
//! Читается ровно то, что делает build\04_iso.ps1 (oscdimg -u2 -udfver102): UDF 1.02, сектор 2048, один раздел.

use crate::util::*;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const S: u64 = 2048;

#[derive(Clone, Debug)]
pub struct Item { pub path: String, pub dir: bool, pub size: u64, runs: Vec<(u64, u64)> }

/// образ открыт так, что изменить его, пока мы работаем, никто не может
pub struct Iso { pub file: File, pub path: PathBuf, pub items: Vec<Item>, /** сверен с SHA256SUMS.txt выпуска */ pub checked: bool }

fn u16_at(b: &[u8], i: usize) -> u64 { b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as u64).unwrap_or(0) }
fn u32_at(b: &[u8], i: usize) -> u64 { b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as u64).unwrap_or(0) }

fn sector(f: &File, n: u64, tag: u64) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; S as usize];
    read_at(f, n * S, &mut b).map_err(|_| "Файл образа обрывается: он скачан не целиком")?;
    if u16_at(&b, 0) != tag { return Err("Это не образ MimiOS или он повреждён".into()); }
    Ok(b)
}

impl Iso {
    pub fn open(path: &Path) -> Result<Iso, String> {
        // другим программам — только чтение
        let file = std::fs::OpenOptions::new().read(true).share_mode(1).open(path).map_err(|e| format!("Образ не открывается: {e}"))?;
        Iso::from(file, path, false)
    }

    pub fn from(file: File, path: &Path, checked: bool) -> Result<Iso, String> {
        let items = list(&file)?;
        let has = |p: &str| items.iter().any(|i| !i.dir && i.path.eq_ignore_ascii_case(p));
        let whole = ["mimios.tag", "bootmgr", r"boot\bcd", r"efi\boot\bootx64.efi", r"sources\boot.wim"].iter().all(|p| has(p));
        if !whole || !["install.esd", "install.wim", "install.swm"].iter().any(|n| has(&format!(r"sources\{n}"))) { return Err("Это не установочный образ MimiOS".into()); }
        if let Some(i) = items.iter().find(|i| i.size > u32::MAX as u64) {
            return Err(format!("В образе есть файл {} на {}. На флешку, с которой загружается любой компьютер, файлы больше 4 ГБ не помещаются. Нужен другой образ", i.path, size(i.size)));
        }
        // список файлов лежит в начале и читается даже у обрывка: узнать об этом надо до стирания флешки
        if !all_there(&items, file.metadata().map_err(|e| format!("Образ не читается: {e}"))?.len()) { return Err("Файл образа обрывается: он скачан не целиком".into()); }
        Ok(Iso { file, path: path.into(), items, checked })
    }

    pub fn name(&self) -> String { self.path.file_name().unwrap_or_default().to_string_lossy().into_owned() }
    pub fn bytes(&self) -> u64 { self.items.iter().map(|i| i.size).sum() }
    /// сколько места займут файлы на FAT32 (кластер до 32 КБ) и запас на саму таблицу
    pub fn room(&self) -> u64 { self.items.iter().map(|i| i.size.next_multiple_of(32 << 10).max(32 << 10)).sum::<u64>() + (64 << 20) }

    /// содержимое файла кусками
    pub fn read(&self, it: &Item, mut sink: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
        let mut buf = vec![0u8; 1 << 20];
        let mut rest = it.size;
        for &(at, len) in &it.runs {
            let mut done = 0;
            while done < len && rest > 0 {
                let n = (len - done).min(rest).min(buf.len() as u64);
                read_at(&self.file, at + done, &mut buf[..n as usize]).map_err(|e| format!("Образ не читается: {e}"))?;
                sink(&buf[..n as usize])?;
                done += n;
                rest -= n;
            }
        }
        if rest > 0 { return Err(format!("Образ повреждён: файл {} короче, чем должен быть", it.path)); }
        Ok(())
    }
}

/// содержимое каждого файла целиком лежит внутри образа длиной end
fn all_there(items: &[Item], end: u64) -> bool {
    items.iter().all(|i| i.runs.iter().all(|r| r.0 + r.1 <= end) && i.runs.iter().map(|r| r.1).sum::<u64>() >= i.size)
}

fn list(f: &File) -> Result<Vec<Item>, String> {
    let anchor = sector(f, 256, 2)?;
    let (len, at) = (u32_at(&anchor, 16) / S, u32_at(&anchor, 20));
    let (mut part, mut root) = (None, None);
    for n in at..at + len.min(64) {
        let mut b = vec![0u8; S as usize];
        read_at(f, n * S, &mut b).map_err(|_| "Файл образа обрывается: он скачан не целиком")?;
        match u16_at(&b, 0) {
            5 => part = Some(u32_at(&b, 188)),
            // карта разделов типа 1: адреса прямые, без таблиц переадресации
            6 if u32_at(&b, 212) == S && b[440] == 1 => root = Some(u32_at(&b, 252)),
            8 => break,
            _ => {}
        }
    }
    let (Some(part), Some(set)) = (part, root) else { return Err("Это не образ MimiOS или он повреждён".into()) };
    let set = sector(f, part + set, 256)?;
    let mut out = Vec::new();
    walk(f, part, u32_at(&set, 404), "", 0, &mut out)?;
    Ok(out)
}

/// запись о файле: папка ли, размер и где лежит
fn entry(f: &File, part: u64, at: u64) -> Result<Item, String> {
    let b = sector(f, part + at, 261)?;
    let bad = || "Образ устроен незнакомо, прочитать его не получилось".to_string();
    let (dir, kind) = (b[27] == 4, b[34] & 7);
    let size = u32_at(&b, 56) | u32_at(&b, 60) << 32;
    let from = 176 + u32_at(&b, 168) as usize;
    let len = u32_at(&b, 172) as usize;
    if from + len > b.len() { return Err(bad()); }
    let runs = match kind {
        // мелкий файл лежит прямо в записи
        3 => vec![((part + at) * S + from as u64, len as u64)],
        0 | 1 => {
            let mut v = Vec::new();
            for d in b[from..from + len].chunks_exact(if kind == 0 { 8 } else { 16 }) {
                let l = u32_at(d, 0);
                if l == 0 { break; }
                if l >> 30 != 0 { return Err(bad()); }
                v.push(((part + u32_at(d, 4)) * S, l));
            }
            v
        }
        _ => return Err(bad()),
    };
    Ok(Item { path: String::new(), dir, size, runs })
}

fn walk(f: &File, part: u64, at: u64, to: &str, depth: u32, out: &mut Vec<Item>) -> Result<(), String> {
    let bad = || "Образ повреждён: список файлов не читается".to_string();
    let e = entry(f, part, at)?;
    if !e.dir || depth > 16 || e.size > 16 << 20 { return Err(bad()); }
    let mut d = Vec::new();
    for (a, l) in &e.runs {
        let k = d.len();
        d.resize(k + (*l).min(16 << 20) as usize, 0);
        read_at(f, *a, &mut d[k..]).map_err(|_| bad())?;
    }
    d.truncate(e.size as usize);
    let mut i = 0;
    while i + 38 <= d.len() {
        if u16_at(&d, i) != 257 { return Err(bad()); }
        let (flags, n, extra) = (d[i + 18], d[i + 19] as usize, u16_at(&d, i + 36) as usize);
        let name = d.get(i + 38 + extra..i + 38 + extra + n).ok_or_else(bad)?;
        // удалённые записи и ссылка на папку выше
        if flags & 0x0C == 0 {
            let name: String = match name.split_first() {
                Some((8, r)) => r.iter().map(|c| *c as char).collect(),
                Some((16, r)) => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
                _ => return Err(bad()),
            };
            // имя из файла не должно вывести запись за пределы флешки
            if name.is_empty() || name == "." || name == ".." || name.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c)) || out.len() > 20_000 { return Err(bad()); }
            let mut it = entry(f, part, u32_at(&d, i + 24))?;
            it.path = if to.is_empty() { name } else { format!("{to}\\{name}") };
            let (dir, path) = (it.dir, it.path.clone());
            out.push(it);
            if dir { walk(f, part, u32_at(&d, i + 24), &path, depth + 1, out)?; }
        }
        i += (38 + extra + n).next_multiple_of(4);
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn fake(items: &[(&str, u64)]) -> Iso {
        Iso { file: File::open(std::env::current_exe().unwrap()).unwrap(), path: "x.iso".into(), checked: false,
              items: items.iter().map(|(p, s)| Item { path: p.to_string(), dir: false, size: *s, runs: vec![] }).collect() }
    }

    #[test]
    fn not_an_image() {
        let e = Iso::open(&std::env::current_exe().unwrap()).err().unwrap();
        assert!(e.contains("не образ"), "{e}");
    }

    #[test]
    fn cut_short() {
        let i = |size, runs: &[(u64, u64)]| [Item { path: "a".into(), dir: false, size, runs: runs.to_vec() }];
        assert!(all_there(&i(3000, &[(2048, 2048), (8192, 952)]), 9144) && all_there(&i(0, &[]), 0));
        assert!(!all_there(&i(3000, &[(2048, 2048), (8192, 952)]), 9143) && !all_there(&i(3000, &[(2048, 2048)]), 9144));
    }

    /// обрывок настоящего образа: MIMI_ISO=путь
    #[test]
    #[ignore = "нужен настоящий образ"]
    fn real_cut_short() {
        use std::io::Read;
        let p = std::env::temp_dir().join(format!("mimi_cut_{}.iso", std::process::id()));
        std::io::copy(&mut File::open(std::env::var("MIMI_ISO").unwrap()).unwrap().take(8 << 20), &mut File::create(&p).unwrap()).unwrap();
        let e = Iso::open(&p).err();
        std::fs::remove_file(&p).unwrap();
        assert!(e.as_ref().is_some_and(|e| e.contains("не целиком")), "{e:?}");
    }

    /// настоящий образ: MIMI_ISO=путь, MIMI_LIST=куда написать список «сумма размер путь»
    #[test]
    #[ignore = "нужен настоящий образ"]
    fn real() {
        let iso = Iso::open(Path::new(&std::env::var("MIMI_ISO").unwrap())).unwrap_or_else(|e| panic!("{e}"));
        let mut out = String::new();
        for i in iso.items.iter().filter(|i| !i.dir) {
            let mut h = Sha::new();
            iso.read(i, |b| { h.add(b); Ok(()) }).unwrap();
            out += &format!("{} {} {}\n", h.sum().iter().map(|b| format!("{b:02x}")).collect::<String>(), i.size, i.path);
        }
        std::fs::write(std::env::var("MIMI_LIST").unwrap(), out).unwrap();
    }
}
