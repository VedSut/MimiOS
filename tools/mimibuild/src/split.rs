//! Разрезать ISO на части меньше 2 ГБ для выпуска на GitHub: имя.iso.001, .002… и SHA256SUMS.txt (суммы частей и целого).
//! Это простое разрезание без сжатия: такие части качает и склеивает MimiUSB, а вручную — 7-Zip или copy /b a.iso.001+a.iso.002 a.iso

use crate::act::*;
use crate::util::Sha;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

pub fn split(c: &Ctx, iso: &str, as_name: &str, out: &str, part_mb: u64) -> Res {
    let iso = iso.replace('/', "\\");
    let name = if as_name.is_empty() { name(&iso) } else { as_name };
    // имя попадает в адрес GitHub, а MimiUSB берёт только такие
    if name.len() < 5 || !ends(name, ".iso") || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err(format!("имя {name} не подходит: только латиница, цифры, точка, дефис и подчёркивание, в конце .iso"));
    }
    if !(1..2048).contains(&part_mb) { return Err("часть должна быть меньше 2 ГБ".into()); }
    let (total, part) = (size(&iso)?, part_mb << 20);
    if total > 999 * part { return Err("частей больше 999".into()); }
    c.mkdir(out)?;
    if list(out).iter().any(|n| starts(n, &format!("{name}.")) || n.eq_ignore_ascii_case("SHA256SUMS.txt")) { return Err(format!("в {out} уже лежат части или SHA256SUMS.txt: возьми пустую папку")); }
    let parts: Vec<String> = (1..=total.div_ceil(part)).map(|i| format!("{name}.{i:03}")).collect();
    if c.plan {
        for p in &parts { println!(r"  write  {out}\{p}"); }
        println!(r"  write  {out}\SHA256SUMS.txt");
        return Ok(());
    }

    let bad = |p: &str, e: std::io::Error| format!("{p}: {e}");
    let mut buf = vec![0u8; 4 << 20];
    let mut src = File::open(&iso).map_err(|e| bad(&iso, e))?;
    let (mut all, mut read) = (Sha::new(), 0);
    for p in &parts {
        let mut dst = File::create_new(Path::new(out).join(p)).map_err(|e| bad(p, e))?;
        let mut left = part;
        while left > 0 {
            let n = src.read(&mut buf[..left.min(4 << 20) as usize]).map_err(|e| bad(&iso, e))?;
            if n == 0 { break; }
            dst.write_all(&buf[..n]).map_err(|e| bad(p, e))?;
            all.add(&buf[..n]);
            left -= n as u64;
            read += n as u64;
        }
    }
    if read != total { return Err(format!("{iso} изменился во время разрезания")); }

    // суммы считаются по записанным файлам; заодно видно, что вместе они снова дают тот же образ
    let (mut joined, mut lines) = (Sha::new(), Vec::new());
    for p in &parts {
        let (mut one, mut f) = (Sha::new(), File::open(Path::new(out).join(p)).map_err(|e| bad(p, e))?);
        loop {
            let n = f.read(&mut buf).map_err(|e| bad(p, e))?;
            if n == 0 { break; }
            one.add(&buf[..n]);
            joined.add(&buf[..n]);
        }
        lines.push(format!("{}  {p}\n", crate::hex(&one.sum())));
    }
    let sum = all.sum();
    if joined.sum() != sum { return Err("части не складываются в тот же образ".into()); }
    let text = format!("{}  {name}\n{}", crate::hex(&sum), lines.concat());
    std::fs::write(Path::new(out).join("SHA256SUMS.txt"), &text).map_err(|e| bad("SHA256SUMS.txt", e))?;
    c.say(text.trim_end());
    Ok(())
}
