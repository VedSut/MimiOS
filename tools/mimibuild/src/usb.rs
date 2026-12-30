//! Записать MimiOS на флешку: MBR + FAT32 (UEFI и BIOS), файлы из D:\MimiOS-build\stage (то же, что в ISO).
//! Запускать от администратора. Флешка стирается целиком.

use crate::act::*;
use crate::disk::{self, Rules, Stick};
use std::path::Path;

/// тот ли это диск: USB-флешка нужной модели не больше 128 ГБ, и на ней нет ничего от этой Windows
fn check(d: Option<&Stick>, model: &str, r: &Rules) -> Res {
    let ok = d.is_some_and(|d| d.usb && d.removable && d.model.to_lowercase().contains(&model.to_lowercase()) && d.size <= 128 << 30 && r.sure && !r.busy.iter().any(|b| b.0 == d.num));
    if ok { Ok(()) } else { Err(format!("диск не похож на флешку {model}: {d:?}")) }
}

/// E, но не чужая: если буква занята другим диском, то U
fn letter(num: u32, taken: bool, all: &[Stick]) -> char {
    if taken && !all.iter().any(|d| d.num == num && d.vols.iter().any(|v| v.letter == 'E')) { 'U' } else { 'E' }
}

fn script(num: u32, letter: char) -> String {
    format!("select disk {num}\nclean\nconvert mbr\ncreate partition primary\nformat fs=fat32 quick label=MIMIOS\nactive\nassign letter={letter}\nexit")
}

pub fn write(c: &Ctx, num: u32, model: &str) -> Res {
    let b = base();
    let st = format!(r"{b}\stage");
    c.status(&format!(r"{b}\work\12_usb.status"), || {
        // план идёт дальше и без флешки: он ничего не стирает
        let stop = |e: String| if c.plan { println!("  НАСТОЯЩИЙ ЗАПУСК ОСТАНОВИТСЯ ЗДЕСЬ: {e}"); Ok(()) } else { Err(e) };
        let all = disk::list();
        // пока hold открыт, Windows не отдаст этот номер другому диску
        let hold = disk::probe(num);
        check(hold.as_ref().map(|h| &h.1), model, &disk::rules(Path::new(&st), None)).or_else(stop)?;
        let from = format!(r"{st}\sources");
        let img = files(&from, is_image);
        if img.is_empty() { stop("нет stage: сначала iso".into())?; }
        for f in &img { if size(&format!(r"{from}\{f}"))? > u32::MAX as u64 { stop("образ больше 4 ГБ не влезет на FAT32: соберите с rebuild --split".into())?; } }
        let l = letter(num, Path::new(r"E:\").exists(), &all);
        let dp = format!(r"{}\mimios_usb.txt", std::env::temp_dir().to_string_lossy().trim_end_matches('\\'));
        c.write(&dp, &script(num, l), Enc::Utf8)?;
        let n = c.exec(None, "diskpart.exe", &["/s", &dp], Show::All)?.0;
        drop(hold);
        if n != 0 { return Err(format!("diskpart -> {n}")); }
        if !c.plan { std::thread::sleep(std::time::Duration::from_secs(3)); }
        let n = c.exec(None, "robocopy.exe", &[&st, &format!(r"{l}:\"), "/E", "/R:1", "/W:1", "/NP", "/NFL", "/NDL", "/NJH"], Show::All)?.0;
        if n >= 8 { return Err(format!("robocopy -> {n}")); }
        c.exec(None, &format!(r"{st}\boot\bootsect.exe"), &["/nt60", &format!("{l}:"), "/mbr", "/force"], Show::All)?;
        if c.plan { println!(r"  сверка SHA-1: {from}\{{{}}} и {l}:\sources", img.join(", ")); return Ok(format!("{l}:")); }
        let mut sum = String::new();
        for f in &img {
            sum = crate::file_hash(&format!(r"{from}\{f}"), false)?;
            if sum != crate::file_hash(&format!(r"{l}:\sources\{f}"), false)? { return Err(format!("{f} на флешке не совпадает")); }
        }
        Ok(format!("{l}: {sum}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::tests::stick;

    #[test]
    fn wrong_disk_is_never_erased() {
        let r = Rules { busy: vec![(0, "система")], sure: true, allow: None };
        let ok = |d: &Stick| check(Some(d), "datatraveler", &r).is_ok();
        assert!(ok(&stick(1, 29)) && ok(&stick(1, 128)));
        assert!(check(None, "DataTraveler", &r).is_err());
        for d in [stick(0, 29), stick(1, 129), Stick { usb: false, ..stick(1, 29) }, Stick { removable: false, ..stick(1, 29) }, Stick { model: "SanDisk Ultra".into(), ..stick(1, 29) }] { assert!(!ok(&d), "{d:?}"); }
        assert!(check(Some(&stick(1, 29)), "DataTraveler", &Rules::default()).is_err());
    }

    #[test]
    fn letter_and_script() {
        let all = [stick(1, 29), Stick { vols: vec![], ..stick(2, 29) }]; // E: у диска 1
        assert_eq!((letter(1, true, &all), letter(2, true, &all), letter(2, false, &all), letter(1, true, &[])), ('E', 'U', 'E', 'U'));
        assert!(script(3, 'U').starts_with("select disk 3\nclean\n") && script(3, 'U').contains("assign letter=U\n"));
    }
}
