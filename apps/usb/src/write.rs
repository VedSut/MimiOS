//! Запись: стереть, скопировать файлы из образа, сделать загрузочной для BIOS, перечитать и сверить.
//! Разметка та же, что в build\12_usb.ps1: MBR + FAT32, её понимают и UEFI, и BIOS.

use crate::disk::{self, Rules, Stick};
use crate::iso::Iso;
use crate::util::*;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;

pub const STEPS: [&str; 4] = ["Стираю флешку", "Копирую файлы", "Делаю загрузочной", "Перечитываю и сверяю"];
/// diskpart не форматирует в FAT32 разделы больше 32 ГБ
const PART: u64 = 32 * GB;

/// размер раздела, который получится на флешке
pub fn part_size(disk: u64) -> u64 { if disk > PART { 32000 << 20 } else { disk } }

/// влезет ли образ. Спрашивается до стирания
pub fn fits(iso: &Iso, d: &Stick) -> Result<(), String> {
    let (need, have) = (iso.room(), part_size(d.size));
    if need > have { Err(format!("Образу нужно {}, а на флешке {}. Возьми флешку побольше", size(need), size(have))) } else { Ok(()) }
}

fn script(num: u32, disk: u64) -> String {
    // ровно 32768 МБ diskpart уже считает слишком большим томом
    let size = if disk > PART { format!(" size={}", part_size(disk) >> 20) } else { String::new() };
    format!("select disk {num}\r\nclean\r\nconvert mbr\r\ncreate partition primary{size}\r\nformat fs=fat32 quick label=MIMIOS\r\nactive\r\nassign\r\nexit\r\n")
}

/// последняя сверка перед стиранием: на этом номере всё ещё та самая флешка и трогать её можно
fn confirm(picked: &Stick, now: Option<&Stick>, r: &Rules) -> Result<(), String> {
    let Some(now) = now else { return Err("Флешка пропала. Вставь её и выбери снова. Ничего не стёрто".into()) };
    if !picked.same(now) { return Err("Под этим номером теперь другой диск. Выбери флешку заново. Ничего не стёрто".into()); }
    if disk::check(now, r).is_err() { return Err("Этот диск стирать нельзя. Выбери другую флешку. Ничего не стёрто".into()); }
    Ok(())
}

fn run(exe: &str, args: &[&str]) -> Result<(), String> {
    let out = std::process::Command::new(disk::system32().join(exe)).args(args).creation_flags(0x0800_0000).stdin(std::process::Stdio::null()).output().map_err(|e| format!("{exe} не запускается: {e}"))?;
    if out.status.success() { return Ok(()); }
    // консольные программы пишут в кодировке OEM (по-русски cp866)
    let b = [out.stdout, out.stderr].concat();
    let mut w = vec![0u16; b.len()];
    let n = unsafe { windows_sys::Win32::Globalization::MultiByteToWideChar(1, 0, b.as_ptr(), b.len() as i32, w.as_mut_ptr(), w.len() as i32) };
    let text = String::from_utf16_lossy(&w[..n.max(0) as usize]);
    let last: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    Err(last[last.len().saturating_sub(2)..].join(" "))
}

/// say(шаг, сделано, всего)
pub fn write(iso: &Iso, picked: &Stick, allow: Option<u32>, say: &mut dyn FnMut(usize, u64, u64), stop: &AtomicBool) -> Result<(), String> {
    say(0, 0, 0);
    fits(iso, picked)?;
    if !disk::system32().join("bootsect.exe").is_file() || !disk::system32().join("diskpart.exe").is_file() { return Err("В этой Windows нет diskpart или bootsect, без них флешку не сделать. Попробуй на другом компьютере. Ничего не стёрто".into()); }
    let rules = disk::rules(&iso.path, allow);
    let now = disk::probe(picked.num);
    confirm(picked, now.as_ref().map(|n| &n.1), &rules)?;
    // hold держит номер за этой флешкой, пока работает diskpart
    let (hold, _) = now.unwrap();
    if disk::read_only(&hold) { return Err("Флешка защищена от записи. Проверь переключатель на корпусе или возьми другую. Ничего не стёрто".into()); }
    go_on(stop)?;
    let letter = erase(picked)?;
    drop(hold);
    let root = format!("{letter}:\\");

    let total = iso.bytes();
    let mut sums = Vec::new();
    let mut done = 0;
    say(1, 0, total);
    let lost = |e: std::io::Error| match e.raw_os_error() {
        Some(112) => "На флешке кончилось место: её настоящий размер меньше заявленного. Такая флешка не подойдёт".to_string(),
        _ => format!("Запись на флешку оборвалась: {e}. Проверь, что её не вынули, и попробуй другой порт USB"),
    };
    for i in &iso.items {
        go_on(stop)?;
        let to = Path::new(&root).join(&i.path);
        if i.dir { std::fs::create_dir_all(&to).map_err(lost)?; continue; }
        let mut f = File::create(&to).map_err(lost)?;
        let (mut h, mut fresh) = (Sha::new(), 0);
        iso.read(i, |b| {
            go_on(stop)?;
            f.write_all(b).map_err(lost)?;
            h.add(b);
            fresh += b.len();
            // без этого записанное копится в памяти, и проценты врут
            if fresh >= 16 << 20 { f.sync_data().map_err(lost)?; fresh = 0; }
            done += b.len() as u64;
            say(1, done, total);
            Ok(())
        })?;
        f.sync_all().map_err(lost)?;
        sums.push((to, i.size, h.sum()));
    }

    say(2, 0, 0);
    run("bootsect.exe", &["/nt60", &format!("{letter}:"), "/mbr", "/force"]).map_err(|e| format!("Не записался загрузчик: {e}"))?;

    done = 0;
    say(3, 0, total);
    for (p, size, sum) in &sums {
        if same_on_disk(p, *size, sum, &mut |n| { done += n; say(3, done, total); go_on(stop) })? { continue; }
        return Err(format!("Файл {} на флешке не совпал с образом. Скорее всего, флешка неисправна: попробуй другую", p.display()));
    }
    // служебные записи тома тоже на флешке, а не в памяти. Если том занят, файлы уже сброшены по одному
    if let Ok(v) = std::fs::OpenOptions::new().read(true).write(true).share_mode(3).open(format!(r"\\.\{letter}:")) { let _ = v.sync_all(); }
    Ok(())
}

/// стереть и разметить; ответ — буква нового раздела
fn erase(d: &Stick) -> Result<char, String> {
    let bad = |e: String| format!("Разметить флешку не получилось: {e}. Закрой программы и окна Проводника, которые её открыли, и попробуй снова");
    let text = script(d.num, d.size);
    let path = std::env::temp_dir().join(format!("mimiusb-{}.txt", std::process::id()));
    let r = (|| {
        std::fs::write(&path, &text).map_err(|e| e.to_string())?;
        // сценарий выполнится с правами администратора: держим файл закрытым для записи и читаем, что в нём
        let mut f = std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).map_err(|e| e.to_string())?;
        let mut got = String::new();
        f.read_to_string(&mut got).map_err(|e| e.to_string())?;
        if got != text { return Err("сценарий разметки изменила другая программа".to_string()); }
        run("diskpart.exe", &["/s", &path.to_string_lossy()])
    })();
    let _ = std::fs::remove_file(&path);
    r.map_err(bad)?;
    for _ in 0..60 {
        if let Some(l) = disk::letter_of(d.num) {
            if std::fs::read_dir(format!("{l}:\\")).is_ok() { return Ok(l); }
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Err(bad("Windows не показала новый раздел".into()))
}

/// прочитать файл в обход кэша Windows, то есть с самого носителя, и сверить
fn same_on_disk(p: &Path, size: u64, want: &Sum, say: &mut dyn FnMut(u64) -> Result<(), String>) -> Result<bool, String> {
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    const N: usize = 1 << 20;
    let bad = |e: std::io::Error| format!("Записанное не читается с флешки: {e}. Попробуй другой порт USB или другую флешку");
    let mut f = std::fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_NO_BUFFERING).open(p).map_err(bad)?;
    // такому чтению нужен адрес, кратный сектору
    let mut buf = vec![0u8; N + 4096];
    let from = buf.as_ptr().align_offset(4096);
    let buf = &mut buf[from..from + N];
    let (mut h, mut got) = (Sha::new(), 0);
    loop {
        let n = f.read(buf).map_err(bad)?;
        if n == 0 { break; }
        h.add(&buf[..n]);
        got += n as u64;
        say(n as u64)?;
        if n < N { break; }
    }
    Ok(got == size && h.sum() == *want)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::tests::stick;

    #[test]
    fn diskpart_script() {
        assert_eq!(script(3, 29 * GB), "select disk 3\r\nclean\r\nconvert mbr\r\ncreate partition primary\r\nformat fs=fat32 quick label=MIMIOS\r\nactive\r\nassign\r\nexit\r\n");
        assert!(!script(3, 32 * GB).contains("size="));
        assert!(script(3, 58 * GB).contains("create partition primary size=32000\r\n"));
    }

    #[test]
    fn last_look() {
        let r = Rules { busy: vec![(0, "система")], sure: true, allow: None };
        let a = stick(1, 29);
        assert_eq!(confirm(&a, Some(&a), &r), Ok(()));
        assert!(confirm(&a, None, &r).unwrap_err().contains("пропала"));
        assert!(confirm(&a, Some(&Stick { serial: "другая".into(), ..a.clone() }), &r).unwrap_err().contains("другой диск"));
        assert!(confirm(&a, Some(&Stick { size: 58 * GB, ..a.clone() }), &r).unwrap_err().contains("другой диск"));
        assert!(confirm(&stick(0, 29), Some(&stick(0, 29)), &r).unwrap_err().contains("нельзя"));
    }

    #[test]
    fn room() {
        let iso = crate::iso::tests::fake(&[("a", 3 * GB), ("b", 1), ("c", 4 * GB)]);
        assert!(fits(&iso, &stick(1, 8)).is_ok());
        assert!(fits(&iso, &stick(1, 7)).unwrap_err().contains("7,1 ГБ"));
        // на большой флешке раздел всё равно 32 ГБ
        let big = crate::iso::tests::fake(&[("a", 33 * GB)]);
        assert!(fits(&big, &stick(1, 128)).is_err());
    }

    #[test]
    fn reads_back() {
        let p = std::env::temp_dir().join(format!("mimiusb-back-{}", std::process::id()));
        let data: Vec<u8> = (0..3_000_001u32).map(|i| i as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let mut h = Sha::new();
        h.add(&data);
        let sum = h.sum();
        let len = data.len() as u64;
        assert!(same_on_disk(&p, len, &sum, &mut |_| Ok(())).unwrap());
        assert!(!same_on_disk(&p, len + 1, &sum, &mut |_| Ok(())).unwrap());
        assert!(!same_on_disk(&p, len, &[0; 32], &mut |_| Ok(())).unwrap());
        assert_eq!(same_on_disk(&p, len, &sum, &mut |_| Err(STOPPED.into())).unwrap_err(), STOPPED);
        std::fs::remove_file(&p).unwrap();
    }
}
