//! Действия сборки: программы, файлы, реестр образа. Всё, что что-то меняет, проходит через Ctx:
//! с ключом --plan действие только печатается.

use crate::reg::{self, V};
use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

pub type Res<T = ()> = Result<T, String>;

#[derive(Default)]
pub struct Ctx {
    pub plan: bool,
    /// журнал шага: work\05_stage1.log и другие
    log: RefCell<Option<fs::File>>,
    /// образы, которые план «подключил»: на самом деле папки пустые
    mounted: RefCell<Vec<String>>,
    /// что в плане оставил export: самих файлов ещё нет
    pub packed: Cell<Option<&'static str>>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Show { All, /** без пустых строк и полосы хода DISM */ Lines, Hide }

#[derive(Clone, Copy)]
pub enum Enc { Utf8, Utf8Bom, Utf16 }

#[macro_export]
macro_rules! say { ($c:expr, $($t:tt)*) => { $c.say(&format!($($t)*)) } }

/// папка сборки. В проверках — своя, настоящая не задевается
pub fn base() -> String { if cfg!(test) { std::env::var("MIMIBUILD_BASE").expect("MIMIBUILD_BASE") } else { r"D:\MimiOS-build".into() } }

/// корень репозитория, из которого собрана эта программа
pub fn src() -> String { concat!(env!("CARGO_MANIFEST_DIR"), "|").trim_end_matches(r"\tools\mimibuild|").to_string() }

pub fn name(p: &str) -> &str { p.rsplit('\\').next().unwrap() }

pub fn size(p: &str) -> Res<u64> { fs::metadata(p).map(|m| m.len()).map_err(|e| format!("{p}: {e}")) }

pub fn gb(p: &str) -> Res<String> { Ok(format!("{:.2} GB", size(p)? as f64 / (1u64 << 30) as f64)) }

pub fn starts(s: &str, p: &str) -> bool { s.to_lowercase().starts_with(&p.to_lowercase()) }
pub fn ends(s: &str, p: &str) -> bool { s.to_lowercase().ends_with(&p.to_lowercase()) }

/// образ для ISO: install.esd или части install*.swm (export --split)
pub fn is_image(n: &str) -> bool { n.eq_ignore_ascii_case("install.esd") || starts(n, "install") && ends(n, ".swm") }

/// имена в папке; нет папки — пусто
pub fn list(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

pub fn files(dir: &str, f: impl Fn(&str) -> bool) -> Vec<String> { list(dir).into_iter().filter(|n| f(n) && Path::new(dir).join(n).is_file()).collect() }

/// все файлы папки с путями от неё
pub fn tree(dir: &str) -> Vec<String> {
    let mut v = Vec::new();
    for n in list(dir) {
        let p = format!(r"{dir}\{n}");
        if Path::new(&p).is_dir() { v.extend(tree(&p).into_iter().map(|x| format!(r"{n}\{x}"))); } else { v.push(n); }
    }
    v
}

/// местное время: год, месяц, день, час, минута, секунда
fn now() -> [u16; 6] {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond]
}
pub fn date() -> String { let t = now(); format!("{}.{:02}.{:02}", t[0], t[1], t[2]) }
pub fn time() -> String { let t = now(); format!("{:02}:{:02}:{:02}", t[3], t[4], t[5]) }
fn stamp() -> String { let t = now(); format!("{}{:02}{:02}_{:02}{:02}{:02}", t[0], t[1], t[2], t[3], t[4], t[5]) }

fn line(exe: &str, args: &[&str]) -> String {
    std::iter::once(&exe).chain(args).map(|a| if a.is_empty() || a.contains(' ') { format!("\"{a}\"") } else { a.to_string() }).collect::<Vec<_>>().join(" ")
}

impl Ctx {
    pub fn new(plan: bool) -> Ctx { Ctx { plan, ..Default::default() } }

    pub fn say(&self, t: &str) {
        println!("{t}");
        self.note(t);
    }
    fn note(&self, t: &str) { if let Some(f) = &mut *self.log.borrow_mut() { let _ = write!(f, "{t}\r\n"); } }
    /// дальше всё сказанное пишется и в журнал
    pub fn log(&self, p: &str) -> Res {
        if self.plan { return Ok(()); }
        *self.log.borrow_mut() = Some(fs::File::create(p).map_err(|e| format!("{p}: {e}"))?);
        Ok(())
    }
    /// true: настоящий запуск, действие выполнять. В плане действие печатается
    fn go(&self, what: std::fmt::Arguments) -> bool {
        if self.plan { println!("  {what}"); }
        !self.plan
    }

    // ------------------------------------------------------------ программы

    pub fn exec(&self, dir: Option<&str>, exe: &str, args: &[&str], show: Show) -> Res<(i32, String)> {
        if !self.go(format_args!("exec   {}{}", line(exe, args), dir.map_or(String::new(), |d| format!("   (в папке {d})")))) { return Ok((0, String::new())); }
        let bad = |e: std::io::Error| format!("{exe} не запускается: {e}");
        let mut cmd = Command::new(exe);
        // пустой ввод: программа не может зависнуть на вопросе
        cmd.args(args).stdin(Stdio::null());
        if let Some(d) = dir { cmd.current_dir(d); }
        if show == Show::Hide {
            let o = cmd.output().map_err(bad)?;
            return Ok((o.status.code().unwrap_or(-1), String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned()));
        }
        let mut kid = cmd.stdout(Stdio::piped()).spawn().map_err(bad)?;
        let mut out = kid.stdout.take().unwrap();
        let (mut buf, mut row) = ([0u8; 4096], Vec::new());
        while let Ok(n @ 1..) = out.read(&mut buf) {
            if show == Show::All { let mut o = std::io::stdout(); let _ = o.write_all(&buf[..n]); let _ = o.flush(); }
            for &b in &buf[..n] {
                if b != b'\n' && b != b'\r' { row.push(b); continue; }
                let t = String::from_utf8_lossy(&row).trim_end().to_string();
                row.clear();
                if t.is_empty() || t.starts_with('[') && t.ends_with(']') { continue; }
                if show == Show::Lines { self.say(&t) } else { self.note(&t) }
            }
        }
        Ok((kid.wait().map_err(bad)?.code().unwrap_or(-1), String::new()))
    }
    /// программа, чей ответ не важен: код только показывается
    pub fn quiet(&self, exe: &str, args: &[&str]) -> Res<i32> { self.exec(None, exe, args, Show::Hide).map(|r| r.0) }
    pub fn dism(&self, args: &[&str]) -> Res {
        let a = [&["/English"], args].concat();
        match self.exec(None, "dism.exe", &a, Show::All)?.0 { 0 => Ok(()), n => Err(format!("dism {} -> {n}", args.join(" "))) }
    }
    /// ответ DISM: пары «значение поля a, значение следующего за ним поля b»
    pub fn dism_list(&self, args: &[&str], a: &str, b: &str) -> Res<Vec<(String, String)>> {
        let (n, t) = self.exec(None, "dism.exe", &[&["/English"], args].concat(), Show::Hide)?;
        if n != 0 { return Err(format!("dism {} -> {n}\n{}", args.join(" "), t.trim())); }
        Ok(pairs(&t, a, b))
    }

    pub fn mount(&self, wim: &str, dir: &str, extra: &[&str]) -> Res {
        let (w, d) = (format!("/ImageFile:{wim}"), format!("/MountDir:{dir}"));
        self.dism(&[&["/Mount-Image", &w, "/Index:1", &d], extra].concat())?;
        if self.plan { self.mounted.borrow_mut().push(format!(r"{dir}\")); }
        Ok(())
    }
    pub fn unmount(&self, dir: &str, how: &str) -> Res {
        self.dism(&["/Unmount-Image", &format!("/MountDir:{dir}"), how])?;
        self.mounted.borrow_mut().retain(|m| *m != format!(r"{dir}\"));
        Ok(())
    }

    // ------------------------------------------------------------ файлы

    /// внутри образа, который план только «подключил»: что там лежит, неизвестно
    fn unseen(&self, p: &str) -> bool { self.mounted.borrow().iter().any(|m| p.starts_with(m.as_str())) }
    /// в плане считается, что в образе есть всё, о чём спрашивают
    pub fn exists(&self, p: &str) -> bool { Path::new(p).exists() || self.unseen(p) }

    pub fn mkdir(&self, p: &str) -> Res {
        if !self.go(format_args!("mkdir  {p}")) { return Ok(()); }
        fs::create_dir_all(p).map_err(|e| format!("не создаётся {p}: {e}"))
    }
    pub fn copy(&self, a: &str, b: &str) -> Res {
        if !self.go(format_args!("copy   {a} -> {b}{}", if self.exists(a) { "" } else { "   (сейчас этого файла нет)" })) { return Ok(()); }
        let r = fs::copy(a, b).or_else(|e| {
            // файл «только для чтения» заменяется, как у Copy-Item -Force
            let mut m = match fs::metadata(b) { Ok(m) if e.kind() == ErrorKind::PermissionDenied && m.permissions().readonly() => m.permissions(), _ => return Err(e) };
            #[allow(clippy::permissions_set_readonly_false)]
            m.set_readonly(false);
            fs::set_permissions(b, m)?;
            fs::copy(a, b)
        });
        r.map(|_| ()).map_err(|e| format!("не копируется {a} -> {b}: {e}"))
    }
    /// файлы папки, чьё имя подходит. Ни одного — ошибка: образ вышел бы без них
    pub fn copy_all(&self, dir: &str, f: impl Fn(&str) -> bool, to: &str) -> Res<usize> {
        let v = files(dir, f);
        if v.is_empty() { return Err(format!("нечего копировать из {dir}")); }
        for n in &v { self.copy(&format!(r"{dir}\{n}"), &format!(r"{to}\{n}"))?; }
        Ok(v.len())
    }
    pub fn copy_tree(&self, dir: &str, to: &str) -> Res {
        for d in std::iter::once(String::new()).chain(tree(dir).iter().filter_map(|f| f.rsplit_once('\\').map(|x| format!(r"\{}", x.0)))) {
            if !Path::new(&format!("{to}{d}")).is_dir() { self.mkdir(&format!("{to}{d}"))?; }
        }
        for f in tree(dir) { self.copy(&format!(r"{dir}\{f}"), &format!(r"{to}\{f}"))?; }
        Ok(())
    }
    /// строки в файл с окончаниями Windows
    pub fn write(&self, p: &str, text: &str, enc: Enc) -> Res {
        if !self.go(format_args!("write  {p}")) { for l in text.lines() { println!("         | {l}"); } return Ok(()); }
        let t: String = text.lines().map(|l| format!("{l}\r\n")).collect();
        let b = match enc {
            Enc::Utf8 => t.into_bytes(),
            Enc::Utf8Bom => format!("\u{feff}{t}").into_bytes(),
            Enc::Utf16 => format!("\u{feff}{t}").encode_utf16().flat_map(u16::to_le_bytes).collect(),
        };
        fs::write(p, b).map_err(|e| format!("не пишется {p}: {e}"))
    }
    /// удалить файл или папку, если есть
    pub fn remove(&self, p: &str) -> Res {
        if !self.exists(p) || !self.go(format_args!("delete {p}")) { return Ok(()); }
        if Path::new(p).is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) }.map_err(|e| format!("не удаляется {p}: {e}"))
    }
    pub fn rename(&self, a: &str, b: &str) -> Res {
        if !self.go(format_args!("rename {a} -> {b}")) { return Ok(()); }
        if Path::new(b).exists() { return Err(format!("{b} уже есть")); }
        fs::rename(a, b).map_err(|e| format!("не переименовывается {a}: {e}"))
    }
    /// старые образы в iso\sources. Удаляются до упаковки, иначе в ISO попал бы прошлый
    pub fn remove_images(&self, dir: &str) -> Res {
        for n in files(dir, |n| is_image(n) || n.eq_ignore_ascii_case("install.wim")) { self.remove(&format!(r"{dir}\{n}"))?; }
        Ok(())
    }

    /// файлы Windows принадлежат TrustedInstaller: сначала забрать
    pub fn own(&self, p: &str) -> Res {
        if !self.exists(p) { return Ok(()); }
        let dir = if self.unseen(p) { ![".exe", ".lnk", ".dll", ".jpg", ".png", ".bmp", ".cur", ".ani"].iter().any(|e| ends(p, e)) } else { Path::new(p).is_dir() };
        self.quiet("takeown.exe", &[&["/f", p][..], if dir { &["/r", "/d", "Y"][..] } else { &[] }].concat())?;
        self.quiet("icacls.exe", &[&[p, "/grant", "*S-1-5-32-544:F"][..], if dir { &["/t", "/c", "/q"][..] } else { &["/c", "/q"] }].concat())?;
        Ok(())
    }
    /// убрать лишнее из образа. Не вышло — видно в журнале, сборка идёт дальше
    pub fn junk(&self, p: &str) -> Res {
        if !self.exists(p) { return Ok(()); }
        self.own(p)?;
        match self.remove(p) { Ok(()) => say!(self, "  - {p}"), Err(e) => say!(self, "  {e}") }
        Ok(())
    }

    /// папка подключения должна быть пустой: занятую снимаем без сохранения, остатки откладываем в сторону
    pub fn reset_mount(&self, dir: &str) -> Res {
        let info = self.exec(None, "dism.exe", &["/English", "/Get-MountedWimInfo"], Show::Hide)?.1;
        if info.to_lowercase().contains(&dir.to_lowercase()) { self.quiet("dism.exe", &["/English", "/Unmount-Image", &format!("/MountDir:{dir}"), "/Discard"])?; }
        if !list(dir).is_empty() {
            let old = format!("{dir}_stale_{}", stamp());
            self.rename(dir, &old)?;
            say!(self, "leftovers -> {old}");
        }
        self.mkdir(dir)
    }

    /// файл состояния: running, потом «ok …» или «fail …». По нему задача планировщика узнаёт, чем кончилось
    pub fn status(&self, p: &str, f: impl FnOnce() -> Res<String>) -> Res {
        self.write(p, "running", Enc::Utf8)?;
        let r = f();
        self.write(p, &match &r { Ok(t) => format!("ok {t}"), Err(e) => format!("fail {e}") }, Enc::Utf8)?;
        r.map(|_| ())
    }

    // ------------------------------------------------------------ реестр образа

    /// кусты образа на время f. Отключаются всегда: иначе образ не закрыть
    pub fn hives<T>(&self, list: &[(&str, String)], f: impl FnOnce() -> Res<T>) -> Res<T> {
        let mut on = Vec::new();
        let mut r = Ok(());
        for (n, file) in list {
            if !self.go(format_args!(r"load   HKLM\{n} <- {file}")) { continue; }
            // в контейнере приложения (сессия Claude) RegLoadKey не работает: запускать через планировщик.
            // Без кустов образ вышел бы без служб и настроек
            r = reg::load(n, file).map_err(|e| format!("реестр образа не подключился: {n} ({e})"));
            if r.is_err() { break; }
            on.push(*n);
        }
        let r = r.and_then(|_| f());
        let mut stuck = Vec::new();
        for n in if self.plan { list.iter().map(|x| x.0).collect() } else { on } {
            if self.go(format_args!(r"unload HKLM\{n}")) { if let Err(e) = reg::unload(n) { stuck.push(format!("куст {n} не отключился ({e})")); } }
        }
        match r { Ok(_) if !stuck.is_empty() => Err(stuck.join("; ")), Err(e) if !stuck.is_empty() => Err(format!("{e}; {}", stuck.join("; "))), r => r }
    }
    pub fn set(&self, key: &str, name: &str, v: V) {
        if !self.go(format_args!("set    {key} [{name}] = {}", v.show())) { return; }
        if let Err(e) = reg::set(key, name, &v) { say!(self, "  reg FAIL {e}: {key} [{name}]"); }
    }
    pub fn dword(&self, key: &str, name: &str, v: u32) { self.set(key, name, V::Dword(v)) }
    pub fn sz(&self, key: &str, name: &str, v: &str) { self.set(key, name, V::Sz(v.into())) }
    pub fn exp(&self, key: &str, name: &str, v: &str) { self.set(key, name, V::Exp(v.into())) }
    /// удалить ключ целиком, если есть
    pub fn del_key(&self, key: &str) {
        if self.has(key) && self.go(format_args!("delkey {key}")) { if let Err(e) = reg::delete_key(key) { say!(self, "  reg FAIL {e}: удаление {key}"); } }
    }
    pub fn del_value(&self, key: &str, name: &str) { if self.go(format_args!("delval {key} [{name}]")) { let _ = reg::delete_value(key, name); } }
    /// в плане считается, что ключ есть
    pub fn has(&self, key: &str) -> bool { self.plan || reg::exists(key) }
}

fn pairs(t: &str, a: &str, b: &str) -> Vec<(String, String)> {
    let (mut v, mut first) = (Vec::new(), None);
    for (k, x) in t.lines().filter_map(|l| l.split_once(" : ").or_else(|| l.trim_end().strip_suffix(" :").map(|k| (k, "")))) {
        if k.trim() == a { first = Some(x.trim().to_string()); }
        if k.trim() == b { if let Some(f) = first.take() { v.push((f, x.trim().to_string())); } }
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn dism_answer() {
        let t = "Deployment Image Servicing and Management tool\r\nVersion: 10.0.19041.3636\r\n\r\nDisplayName : A.B\r\nVersion : 1\r\nResourceId : ~\r\nPackageName : A.B_1_neutral\r\nRegions : \r\n\r\nDisplayName : C\r\nPackageName : C_2\r\n\r\nThe operation completed successfully.\r\n";
        assert_eq!(super::pairs(t, "DisplayName", "PackageName"), [("A.B".into(), "A.B_1_neutral".into()), ("C".into(), "C_2".into())]);
    }
}
