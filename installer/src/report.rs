//! Отчёт об ошибке: папка MimiReport на флешке и QR-код со страницей, где проблему можно описать.
//! Имени пользователя, пароля и файла ответов (unattend.xml) в отчёте нет.
use std::path::{Path, PathBuf};

use crate::parts::Style;
use crate::sys;

/// адрес для QR-кода: в него помещается 78 байт, поэтому только версия, шаг и код
pub fn issue_url(step: usize, msg: &str, uefi: bool) -> String {
    format!("https://github.com/VedSut/MimiOS/issues/new?title={}+s{}+c{}+{}", env!("CARGO_PKG_VERSION"), step + 1, code_in(msg), if uefi { "uefi" } else { "bios" })
}

/// код ошибки из текста вида «… (код 1392)»
fn code_in(msg: &str) -> String {
    let at = msg.find("код ").map(|i| i + "код ".len()).unwrap_or(msg.len());
    let n: String = msg[at..].chars().take_while(|c| c.is_ascii_digit() || *c == '-').take(11).collect();
    if n.is_empty() { "0".into() } else { n }
}

/// что за компьютер и что произошло
pub fn text(msg: &str, step: usize, log: &str, disks: &[sys::Disk], drivers: &[sys::Driver]) -> String {
    let mut t = format!("MimiOS Setup {}\r\nшаг {}: {}\r\nпрошивка: {}\r\n\r\n{msg}\r\n\r\n== диски\r\n", env!("CARGO_PKG_VERSION"), step + 1,
                        sys::STEPS.get(step).unwrap_or(&""), if sys::is_uefi() { "UEFI" } else { "BIOS" });
    for d in disks {
        let style = match d.style { Style::Gpt => "GPT", Style::Mbr => "MBR", Style::Raw => "пустой", Style::Unknown => "?" };
        t += &format!("{} · {} · {} · {} · {style}{}\r\n", d.num, d.model, sys::size(d.size), d.bus, if d.is_media { " · флешка" } else { "" });
        for p in &d.parts { t += &format!("    {:?} · {} · {}{}\r\n", p.kind, sys::size(p.len), p.fs, if p.windows { " · Windows" } else { "" }); }
    }
    t += "\r\n== драйверы\r\n";
    for d in drivers.iter().filter(|d| d.checked) { t += &format!("{} · {:?} {}\r\n", d.name, d.load, sys::missing_text(&d.missing)); }
    t + "\r\n== журнал\r\n" + &log.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// журналы среды установки
pub fn pe_logs() -> Vec<PathBuf> {
    [r"X:\Windows\Logs\DISM\dism.log", r"X:\Windows\INF\setupapi.dev.log", crate::slim::LOG].iter().map(PathBuf::from).collect()
}

/// журналы установленной системы. unattend.xml не берём: в нём пароль
pub fn system_logs(l: char) -> Vec<PathBuf> {
    let d = format!("{l}:\\Windows\\Setup\\MimiOS");
    ["install.log", "firstlogon.log", "firststeps.log", "setupcomplete.log", "pe_dism.log", "pe_setupapi.log"].iter().map(|f| Path::new(&d).join(f)).collect()
}

/// сразу на диск, мимо кэша: флешку могут вынуть, как только появится «Отчёт лежит в…»
fn put(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(p)?;
    std::io::Write::write_all(&mut f, b)?;
    f.sync_all()
}

/// записать отчёт в новую папку; возвращает её путь
pub fn save(root: &Path, text: &str, logs: &[PathBuf]) -> std::io::Result<PathBuf> {
    let dir = (1..).map(|i| root.join("MimiReport").join(i.to_string())).find(|p| !p.exists()).unwrap();
    std::fs::create_dir_all(&dir)?;
    // метка UTF-8: Блокнот и старые программы не гадают с кодировкой
    put(&dir.join("report.txt"), format!("\u{FEFF}{text}").as_bytes())?;
    for l in logs { if let (Ok(b), Some(n)) = (std::fs::read(l), l.file_name()) { put(&dir.join(n), &b[b.len().saturating_sub(4 << 20)..])?; } }
    Ok(dir)
}

/// куда сохранять: установочная флешка, а если это диск ISO — любая другая съёмная
pub fn save_anywhere(text: &str, logs: &[PathBuf]) -> Result<PathBuf, String> {
    let media = sys::find_media().map(|m| m.0);
    let rest = sys::drive_letters().into_iter().filter(|l| Some(*l) != media && sys::removable(*l));
    for l in media.into_iter().chain(rest) { if let Ok(d) = save(Path::new(&format!("{l}:\\")), text, logs) { return Ok(d); } }
    Err("Записать отчёт некуда: вставь флешку и попробуй снова".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_fits_the_qr() {
        let u = issue_url(1, "DISM не смог распаковать образ (код -2146498529).\nError: 2", true);
        assert!(u.ends_with("+s2+c-2146498529+uefi"), "{u}");
        assert!(crate::qr::make(&u).is_some(), "{} байт", u.len());
        assert!(issue_url(4, "Флешка на месте?", false).ends_with("+s5+c0+bios"));
    }

    #[test]
    fn reports_do_not_overwrite_each_other() {
        let d = std::env::temp_dir().join(format!("mimi_report_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.log"), "журнал").unwrap();
        let logs = [d.join("a.log"), d.join("нет.log")];
        let (a, b) = (save(&d, "раз", &logs).unwrap(), save(&d, "два", &logs).unwrap());
        assert_ne!(a, b);
        assert!(std::fs::read_to_string(a.join("report.txt")).unwrap().contains("раз") && b.join("a.log").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
