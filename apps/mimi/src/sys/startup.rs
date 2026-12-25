//! Автозагрузка: ключи Run и папки «Автозагрузка», включение через StartupApproved (как в диспетчере задач).

use crate::util::*;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Src { UserRun, MachineRun, MachineRun32, UserFolder, CommonFolder }

#[derive(Clone, Debug)]
pub struct Item { pub name: String, pub cmd: String, pub exe: String, pub src: Src, pub enabled: bool, pub file: Option<PathBuf> }

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

impl Src {
    pub fn machine(self) -> bool { matches!(self, Src::MachineRun | Src::MachineRun32 | Src::CommonFolder) }
    pub fn approved_sub(self) -> &'static str {
        match self { Src::UserRun | Src::MachineRun => "Run", Src::MachineRun32 => "Run32", _ => "StartupFolder" }
    }
    pub fn id(self) -> &'static str {
        match self { Src::UserRun => "userrun", Src::MachineRun => "run", Src::MachineRun32 => "run32", Src::UserFolder => "userfolder", Src::CommonFolder => "folder" }
    }
    pub fn from_id(s: &str) -> Option<Src> {
        Some(match s { "userrun" => Src::UserRun, "run" => Src::MachineRun, "run32" => Src::MachineRun32, "userfolder" => Src::UserFolder, "folder" => Src::CommonFolder, _ => return None })
    }
}

/// путь к exe из командной строки
pub fn exe_of(cmd: &str) -> String {
    let c = expand_env(cmd.trim());
    if let Some(r) = c.strip_prefix('"') { return r.split('"').next().unwrap_or("").to_string(); }
    // не to_lowercase: у «İ» он меняет длину, и место в строке съезжает
    let low = c.to_ascii_lowercase();
    if let Some(i) = low.find(".exe") { return c[..i + 4].to_string(); }
    c.split(' ').next().unwrap_or("").to_string()
}

fn enabled(machine: bool, sub: &str, name: &str) -> bool {
    let root = if machine { HKLM } else { HKCU };
    match reg_bin(root, &format!(r"{APPROVED}\{sub}"), name) { Some(b) if !b.is_empty() => b[0] & 1 == 0, _ => true }
}

/// папки «Автозагрузка»: своя и общая. Переменные среды может подменить обычная программа, поэтому спрашиваем Windows
pub fn folders() -> [PathBuf; 2] {
    use windows_sys::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};
    let t = r"Microsoft\Windows\Start Menu\Programs\Startup";
    [known_folder(&FOLDERID_Startup).unwrap_or_else(|| PathBuf::from(env("APPDATA")).join(t)), known_folder(&FOLDERID_CommonStartup).unwrap_or_else(|| PathBuf::from(env("ProgramData")).join(t))]
}

pub fn list() -> Vec<Item> {
    let mut v = Vec::new();
    for (root, path, src) in [
        (HKCU, r"Software\Microsoft\Windows\CurrentVersion\Run", Src::UserRun),
        (HKLM, r"Software\Microsoft\Windows\CurrentVersion\Run", Src::MachineRun),
        (HKLM, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", Src::MachineRun32),
    ] {
        for (n, c) in reg_values(root, path) {
            if n.is_empty() { continue; }
            v.push(Item { enabled: enabled(src.machine(), src.approved_sub(), &n), exe: exe_of(&c), name: n, cmd: c, src, file: None });
        }
    }
    for (dir, src) in folders().into_iter().zip([Src::UserFolder, Src::CommonFolder]) {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if fname.eq_ignore_ascii_case("desktop.ini") { continue; }
            let p = e.path();
            let target = if fname.to_lowercase().ends_with(".lnk") { crate::shell::apps::lnk_target(&p).unwrap_or_default().0 } else { p.to_string_lossy().to_string() };
            let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(fname.clone());
            v.push(Item { enabled: enabled(src.machine(), src.approved_sub(), &fname), exe: target.clone(), name, cmd: target, src, file: Some(p) });
        }
    }
    v.sort_by_key(|i| i.name.to_lowercase());
    v
}

pub fn value_name(it: &Item) -> String {
    match &it.file { Some(f) => f.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), None => it.name.clone() }
}

/// значение StartupApproved: 02… — включено, 03… — выключено (с временем выключения)
pub fn approved_bytes(on: bool) -> Vec<u8> {
    let mut b = vec![if on { 2u8 } else { 3u8 }, 0, 0, 0];
    let mut ft = windows_sys::Win32::Foundation::FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut ft); }
    let t = if on { 0u64 } else { ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64 };
    b.extend_from_slice(&t.to_le_bytes());
    b
}

/// HKCU пишем сами; для общих записей нужен помощник с правами администратора
pub fn set_enabled(it: &Item, on: bool) -> bool {
    let name = value_name(it);
    if it.src.machine() {
        let args = format!("--admin approve {} {} {}", it.src.id(), quote_arg(&name), if on { "on" } else { "off" });
        return run_elevated_wait(&mimi_exe().to_string_lossy(), &args) == Some(0);
    }
    reg_set_bin(HKCU, &format!(r"{APPROVED}\{}", it.src.approved_sub()), &name, &approved_bytes(on))
}

/// вызывается в помощнике администратора
pub fn admin_approve(src: Src, name: &str, on: bool) -> bool {
    reg_set_bin(HKLM, &format!(r"{APPROVED}\{}", src.approved_sub()), name, &approved_bytes(on))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_from_command() {
        // строчная «İ» длиннее заглавной: место съезжало внутрь русской буквы, и оболочка падала
        assert_eq!(exe_of(r"C:\İ\я.exeя -x"), r"C:\İ\я.exe");
        assert_eq!(exe_of(r"C:\İ\App.EXE -min"), r"C:\İ\App.EXE");
        assert_eq!(exe_of(r#""C:\Program Files\a.exe" -x"#), r"C:\Program Files\a.exe");
    }

    #[test]
    fn startup_folders_stay_the_same() {
        // пути лежат в сохранённом списке Guard: другой вид того же пути выглядел бы как новая запись
        let t = r"Microsoft\Windows\Start Menu\Programs\Startup";
        assert_eq!(folders(), [PathBuf::from(env("APPDATA")).join(t), PathBuf::from(env("ProgramData")).join(t)]);
    }
}
