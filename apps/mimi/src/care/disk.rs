//! «Куда делось место?»: размеры папок диска, карта самого тяжёлого, удаление выбранного в корзину.

use crate::util::*;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

/// мельче не запоминаем поимённо, только складываем
const SMALL: u64 = 4 << 20;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Node { pub name: String, pub size: u64, pub dir: bool, pub kids: Vec<Node>, pub job: Option<usize> }

#[derive(Default)]
pub struct Progress { pub files: AtomicU64, pub bytes: AtomicU64, pub stop: AtomicBool }

/// содержимое одной папки: подпапки и свои файлы. Ссылки на другие места не обходим: их содержимое посчитается там, где лежит
fn read(p: &Path, pr: &Progress) -> (Vec<String>, Vec<Node>, u64) {
    let (mut dirs, mut big, mut sum) = (Vec::new(), Vec::new(), 0);
    let mut n = 0;
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        let a = m.file_attributes();
        let name = e.file_name().to_string_lossy().into_owned();
        if a & 0x10 != 0 { if a & 0x400 == 0 { dirs.push(name); } continue; }
        // файл лежит в облаке, на диске его нет
        let s = if a & 0x0040_1000 != 0 { 0 } else { m.len() };
        n += 1;
        sum += s;
        if s >= SMALL { big.push(Node { name, size: s, ..Default::default() }); }
    }
    pr.files.fetch_add(n, Ordering::Relaxed);
    pr.bytes.fetch_add(sum, Ordering::Relaxed);
    (dirs, big, sum)
}

fn finish(mut kids: Vec<Node>, own: u64, name: &str) -> Node {
    let size = own + kids.iter().filter(|k| k.dir).map(|k| k.size).sum::<u64>();
    kids.retain(|k| k.size >= SMALL);
    kids.sort_by(|a, b| b.size.cmp(&a.size));
    Node { name: name.into(), size, dir: true, kids, job: None }
}

fn walk(p: &Path, name: &str, pr: &Progress) -> Node {
    if pr.stop.load(Ordering::Relaxed) { return Node { name: name.into(), dir: true, ..Default::default() }; }
    let (dirs, mut kids, own) = read(p, pr);
    for d in dirs { kids.push(walk(&p.join(&d), &d, pr)); }
    finish(kids, own, name)
}

/// верхние уровни обходим сразу, остальное раздаём потокам
fn plan(p: &Path, name: &str, depth: u32, pr: &Progress, jobs: &mut Vec<PathBuf>) -> (Node, u64) {
    let (dirs, mut kids, own) = read(p, pr);
    for d in dirs {
        let q = p.join(&d);
        if depth == 0 { jobs.push(q); kids.push(Node { name: d, dir: true, job: Some(jobs.len() - 1), ..Default::default() }); }
        else { let (mut n, o) = plan(&q, &d, depth - 1, pr, jobs); n.size = o; kids.push(n); }
    }
    (Node { name: name.into(), size: 0, dir: true, kids, job: None }, own)
}
fn gather(n: Node, own: u64, done: &mut Vec<Node>) -> Node {
    let kids = n.kids.into_iter().map(|k| match k.job { Some(j) => std::mem::take(&mut done[j]), None if k.dir => { let o = k.size; gather(k, o, done) } None => k }).collect();
    finish(kids, own, &n.name)
}

pub fn scan(root: &str, pr: &Arc<Progress>) -> Node {
    // с этой приставкой Windows открывает и очень длинные пути
    let base = PathBuf::from(format!(r"\\?\{root}"));
    let mut jobs = Vec::new();
    let (tree, own) = plan(&base, root, 2, pr, &mut jobs);
    let next = AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<Node>> = jobs.iter().map(|_| Default::default()).collect();
    let n = std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(2).clamp(2, 6);
    std::thread::scope(|s| for _ in 0..n { s.spawn(|| loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(p) = jobs.get(i) else { return };
        let r = walk(p, &p.file_name().unwrap_or_default().to_string_lossy(), pr);
        *out[i].lock().unwrap() = r;
    }); });
    let mut done: Vec<Node> = out.into_iter().map(|m| m.into_inner().unwrap()).collect();
    gather(tree, own, &mut done)
}

pub fn at<'a>(root: &'a Node, path: &[String]) -> Option<&'a Node> { let mut n = root; for p in path { n = n.kids.iter().find(|k| k.dir && k.name == *p)?; } Some(n) }

/// убрать из дерева то, что удалили
pub fn cut(n: &mut Node, path: &[String]) -> u64 {
    let Some((a, rest)) = path.split_first() else { return 0 };
    let Some(i) = n.kids.iter().position(|k| k.name == *a) else { return 0 };
    let d = if rest.is_empty() { n.kids.remove(i).size } else { cut(&mut n.kids[i], rest) };
    n.size = n.size.saturating_sub(d);
    d
}

/// почему это нельзя удалить отсюда; None — можно
pub fn guarded(p: &str) -> Option<&'static str> {
    let l = p.trim_end_matches('\\').to_lowercase();
    let win = windir().to_string_lossy().to_lowercase();
    let under = |d: &str| !d.is_empty() && (l == d || l.starts_with(&format!("{d}\\")));
    let over = |d: &str| d.starts_with(&format!("{l}\\"));
    if l.len() <= 2 { return Some("Это весь диск"); }
    let tail = l.get(3..).unwrap_or("");
    let first = tail.split('\\').next().unwrap_or("");
    if under(&win) || ["$recycle.bin", "system volume information", "recovery", "boot", "efi", "pagefile.sys", "hiberfil.sys", "swapfile.sys", "bootmgr"].contains(&first) { return Some("Нужно самой Windows"); }
    if ["program files", "program files (x86)", "programdata"].contains(&first) { return Some(if l.contains(r"\steamapps\") { "Игры удаляй через Steam" } else { "Программы удаляй в Mimi Settings" }); }
    if l.contains(r"\steamapps") || l.ends_with(r"\steamlibrary") { return Some("Игры удаляй через Steam"); }
    if l.contains(r"\epic games") { return Some("Игры удаляй через Epic"); }
    let me = home().to_string_lossy().to_lowercase();
    if l == me || over(&me) || first == "users" && l.split('\\').count() <= 3 { return Some("Папка пользователя"); }
    let app = format!(r"{me}\appdata");
    if l == app || [r"\local", r"\roaming", r"\locallow"].iter().any(|s| l == format!("{app}{s}")) { return Some("Данные всех программ"); }
    let d = user_dirs();
    if [&d.desktop, &d.documents, &d.downloads, &d.pictures, &d.music, &d.videos].iter().any(|x| { let x = x.to_string_lossy().to_lowercase(); x == l || over(&x) }) { return Some("Открой и выбери внутри"); }
    None
}

/// карта: площади пропорциональны размерам, прямоугольники близки к квадратам
pub fn treemap(v: &[f64], x: f32, y: f32, w: f32, h: f32) -> Vec<(f32, f32, f32, f32)> {
    let total: f64 = v.iter().sum();
    let mut out = Vec::with_capacity(v.len());
    if total <= 0.0 || w <= 0.0 || h <= 0.0 { return out; }
    let k = (w * h) as f64 / total;
    let (mut x, mut y, mut w, mut h) = (x as f64, y as f64, w as f64, h as f64);
    let mut i = 0;
    while i < v.len() {
        let side = w.min(h).max(1e-6);
        let worst = |s: f64, mx: f64, mn: f64| (side * side * mx / (s * s)).max(s * s / (side * side * mn.max(1e-9)));
        let (mut n, mut sum) = (1, v[i] * k);
        while i + n < v.len() {
            let a = v[i + n] * k;
            if worst(sum + a, v[i] * k, a) > worst(sum, v[i] * k, v[i + n - 1] * k) { break; }
            sum += a;
            n += 1;
        }
        let t = sum / side;
        let mut o = 0.0;
        for a in &v[i..i + n] {
            let l = a * k / t.max(1e-9);
            out.push(if w >= h { (x as f32, (y + o) as f32, t as f32, l as f32) } else { ((x + o) as f32, y as f32, l as f32, t as f32) });
            o += l;
        }
        if w >= h { x += t; w -= t; } else { y += t; h -= t; }
        i += n;
    }
    out
}

/// (диск, всего, свободно)
pub fn drives() -> Vec<(String, u64, u64)> {
    use windows_sys::Win32::Storage::FileSystem::*;
    let m = unsafe { GetLogicalDrives() };
    (0..26).filter(|i| m >> i & 1 == 1).filter_map(|i| {
        let r = format!("{}:\\", (b'A' + i as u8) as char);
        let w = wide(&r);
        unsafe {
            if ![2, 3].contains(&GetDriveTypeW(w.as_ptr())) { return None; }
            let (mut t, mut f) = (0u64, 0u64);
            (GetDiskFreeSpaceExW(w.as_ptr(), std::ptr::null_mut(), &mut t, &mut f) != 0 && t > 0).then_some((r, t, f))
        }
    }).collect()
}

pub fn bin_size() -> u64 {
    use windows_sys::Win32::UI::Shell::*;
    unsafe { let mut i: SHQUERYRBINFO = std::mem::zeroed(); i.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32; if SHQueryRecycleBinW(std::ptr::null(), &mut i) == 0 { i.i64Size as u64 } else { 0 } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_everything() {
        let d = std::env::temp_dir().join("mimi_disk_test");
        let _ = std::fs::remove_dir_all(&d);
        let deep = d.join(r"a\b\c\d\e");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("big.bin"), vec![0u8; 5 << 20]).unwrap();
        std::fs::write(d.join(r"a\small.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(d.join("top.bin"), vec![0u8; 6 << 20]).unwrap();
        // ссылка на саму папку не должна ни зациклить, ни удвоить размер
        let l = d.join("loop");
        run_capture("cmd.exe", &["/c", "mklink", "/J", &l.to_string_lossy(), &d.to_string_lossy()]);
        assert!(l.exists());
        let p = Arc::new(Progress::default());
        let mut t = scan(&d.to_string_lossy(), &p);
        assert_eq!(t.size, (11 << 20) + 1000);
        assert_eq!(p.bytes.load(Ordering::Relaxed), t.size);
        assert_eq!(t.kids[0].name, "top.bin");
        let path: Vec<String> = ["a", "b", "c", "d", "e"].iter().map(|s| s.to_string()).collect();
        assert_eq!(at(&t, &path).unwrap().kids[0].size, 5 << 20);
        assert_eq!(cut(&mut t, &path), 5 << 20);
        assert_eq!((t.size, t.kids.iter().find(|k| k.name == "a").unwrap().size), ((6 << 20) + 1000, 1000));
        let _ = std::fs::remove_dir(&l);
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn map_fills_the_place() {
        let r = treemap(&[50.0, 25.0, 10.0, 10.0, 5.0], 10.0, 20.0, 300.0, 100.0);
        let area: f32 = r.iter().map(|r| r.2 * r.3).sum();
        assert!((area - 30000.0).abs() < 5.0);
        assert!((r[0].2 * r[0].3 - 15000.0).abs() < 5.0);
        for a in &r { assert!(a.0 >= 9.9 && a.1 >= 19.9 && a.0 + a.2 <= 310.1 && a.1 + a.3 <= 120.1, "{a:?}"); }
    }
    #[test]
    fn keeps_windows_safe() {
        let h = home().to_string_lossy().into_owned();
        for p in [r"C:\", r"C:\Windows", r"C:\Windows\System32\x.dll", r"C:\Users", h.as_str(), &format!(r"{h}\AppData\Local"), &format!(r"{h}\Documents"), r"D:\SteamLibrary\steamapps\common\Game", r"D:\SteamLibrary", r"C:\pagefile.sys", r"C:\Program Files\x"] { assert!(guarded(p).is_some(), "{p}"); }
        for p in [r"D:\Видео\a.mp4", &format!(r"{h}\Downloads\a.iso"), &format!(r"{h}\AppData\Local\Temp\x")] { assert!(guarded(p).is_none(), "{p}"); }
    }
}
