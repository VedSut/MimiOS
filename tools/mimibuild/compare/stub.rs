//! Заглушки утилит для сверки: одна программа под именами dism.exe, reg.exe, takeown.exe… Пишет в журнал, с чем её позвали,
//! и изображает ответ в песочнице. Реестр — свои кусты (RegLoadAppKey), реестр компьютера не задевается.
//! Папка песочницы — две выше этого файла: SB\bin\dism.exe.
#![allow(non_snake_case)]
use std::ffi::c_void;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::exit;

type H = *mut c_void;
#[link(name = "advapi32")]
extern "system" {
    fn RegLoadAppKeyW(f: *const u16, k: *mut H, sam: u32, opt: u32, res: u32) -> u32;
    fn RegCreateKeyExW(h: H, s: *const u16, r: u32, c: *const u16, o: u32, sam: u32, sa: H, k: *mut H, d: *mut u32) -> u32;
    fn RegOpenKeyExW(h: H, s: *const u16, o: u32, sam: u32, k: *mut H) -> u32;
    fn RegSetValueExW(h: H, n: *const u16, r: u32, t: u32, d: *const u8, l: u32) -> u32;
    fn RegDeleteTreeW(h: H, s: *const u16) -> u32;
    fn RegDeleteValueW(h: H, n: *const u16) -> u32;
    fn RegEnumKeyW(h: H, i: u32, n: *mut u16, l: u32) -> u32;
    fn RegEnumValueW(h: H, i: u32, n: *mut u16, l: *mut u32, r: H, t: *mut u32, d: *mut u8, dl: *mut u32) -> u32;
}
fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn hive(f: &str) -> H { let mut k = std::ptr::null_mut(); let r = unsafe { RegLoadAppKeyW(w(f).as_ptr(), &mut k, 0xF003F, 0, 0) }; assert!(r == 0, "куст {f}: {r}"); k }
fn open(h: H, s: &str) -> Option<H> { let mut k = std::ptr::null_mut(); (unsafe { RegOpenKeyExW(h, w(s).as_ptr(), 0, 0xF003F, &mut k) } == 0).then_some(k) }
fn put(h: H, s: &str, n: Option<&str>, t: u32, d: &[u8]) {
    let mut k = std::ptr::null_mut();
    unsafe { assert!(RegCreateKeyExW(h, w(s).as_ptr(), 0, std::ptr::null(), 0, 0xF003F, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) == 0, "{s}"); if let Some(n) = n { assert!(RegSetValueExW(k, w(n).as_ptr(), 0, t, d.as_ptr(), d.len() as u32) == 0); } }
}
fn unhex(s: &str) -> Vec<u8> { (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect() }
fn dump(h: H, path: &str, out: &mut Vec<String>) {
    let k = open(h, "").unwrap();
    out.push(path.to_string());
    for i in 0.. {
        let (mut n, mut nl, mut t, mut d, mut dl) = (vec![0u16; 16384], 16384, 0, vec![0u8; 1 << 20], 1 << 20);
        if unsafe { RegEnumValueW(k, i, n.as_mut_ptr(), &mut nl, std::ptr::null_mut(), &mut t, d.as_mut_ptr(), &mut dl) } != 0 { break; }
        out.push(format!("{path}|{}={t}:{}", String::from_utf16_lossy(&n[..nl as usize]), d[..dl as usize].iter().map(|b| format!("{b:02x}")).collect::<String>()));
    }
    for i in 0.. {
        let mut n = vec![0u16; 300];
        if unsafe { RegEnumKeyW(k, i, n.as_mut_ptr(), 300) } != 0 { break; }
        let n = String::from_utf16_lossy(&n[..n.iter().position(|c| *c == 0).unwrap()]);
        dump(open(k, &n).unwrap(), &format!("{path}\\{n}"), out);
    }
}
/// строки «путь|имя|вид|hex» или «путь»; первый кусок пути — имя куста. «-путь» удаляет
fn apply(file: &str, facts: &str, root: &str) {
    let h = hive(file);
    for l in facts.lines().map(|l| l.trim_start_matches('\u{feff}')) {
        let (del, l) = match l.strip_prefix('-') { Some(l) => (true, l), None => (false, l) };
        let p: Vec<&str> = l.split('|').collect();
        let Some(sub) = p[0].strip_prefix(&format!("{root}\\")) else { continue };
        if del { unsafe { RegDeleteTreeW(h, w(sub).as_ptr()); } continue; }
        if p.len() > 3 { put(h, sub, Some(p[1]), p[2].parse().unwrap(), &unhex(p[3])) } else { put(h, sub, None, 0, &[]) }
    }
}
fn copy_tree(a: &Path, b: &Path) {
    let _ = fs::create_dir_all(b);
    for e in fs::read_dir(a).into_iter().flatten().flatten() {
        let (p, q) = (e.path(), b.join(e.file_name()));
        if p.is_dir() { copy_tree(&p, &q) } else { fs::copy(&p, &q).unwrap_or_else(|e| panic!("{} {e}", p.display())); }
    }
}

fn main() {
    let exe = std::env::current_exe().unwrap();
    let me = exe.file_stem().unwrap().to_string_lossy().to_lowercase();
    let sb: PathBuf = std::env::var("SB").map(PathBuf::from).unwrap();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let s: Vec<&str> = a.iter().map(String::as_str).collect();
    let log = |t: String| { writeln!(fs::OpenOptions::new().append(true).create(true).open(sb.join("log.txt")).unwrap(), "{t}").unwrap() };
    let line = std::iter::once(format!("{me}.exe")).chain(a.iter().map(|x| if x.is_empty() || x.contains(' ') { format!("\"{x}\"") } else { x.clone() })).collect::<Vec<_>>().join(" ");
    let arg = |p: &str| a.iter().find_map(|x| x.strip_prefix(p)).unwrap_or("").to_string();
    let map = |name: &str| fs::read_to_string(sb.join("hives.map")).unwrap_or_default().lines().rev().find_map(|l| l.strip_prefix(&format!("{name}=")).map(String::from));
    match me.as_str() {
        "stub" => match s[0] {
            "mkhive" => apply(s[1], &fs::read_to_string(s[2]).unwrap(), s[3]),
            "dump" => { let mut v = Vec::new(); dump(hive(s[1]), s[2], &mut v); v.sort(); println!("{}", v.join("\n")); }
            _ => exit(9),
        },
        "reg" => {
            let (hive_name, sub) = s.get(1).and_then(|k| k.strip_prefix("HKLM\\")).map_or(("", ""), |k| k.split_once('\\').unwrap_or((k, "")));
            let name = match s.iter().position(|x| *x == "/v") { Some(i) => Some(s[i + 1]), None => s.contains(&"/ve").then_some("") };
            let h = || map(hive_name).map(|f| hive(&f));
            match s[0] {
                "load" => { log(format!("load   {} <- {}", s[1], s[2])); fs::OpenOptions::new().append(true).create(true).open(sb.join("hives.map")).unwrap().write_all(format!("{hive_name}={}\n", s[2]).as_bytes()).unwrap(); }
                "unload" => log(format!("unload {}", s[1])),
                "query" => { let Some(h) = h() else { exit(1) }; if open(h, sub).is_none() { exit(1) } if name.is_some() { println!("msacm32.drv"); } }
                "delete" => { let h = h().unwrap(); match name {
                    Some(n) => { log(format!("delval {} [{n}]", s[1])); if let Some(k) = open(h, sub) { unsafe { RegDeleteValueW(k, w(n).as_ptr()); } } }
                    None => if open(h, sub).is_some() { log(format!("delkey {}", s[1])); unsafe { RegDeleteTreeW(h, w(sub).as_ptr()); } } else { exit(1) },
                } }
                "import" => {
                    let b = fs::read(s[1]).unwrap();
                    let t = String::from_utf16(&b[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap().replace("\r\r\n", "\r\n").replace("\\\r\n  ", "");
                    let mut key = "";
                    let (mut root, mut of) = (std::ptr::null_mut(), "");
                    for l in t.split("\r\n") {
                        if let Some(k) = l.strip_prefix("[HKEY_LOCAL_MACHINE\\") {
                            let (a, b) = k.trim_end_matches(']').split_once('\\').unwrap();
                            if of != a { root = hive(&map(a).unwrap()); of = a; }
                            key = b; put(root, key, None, 0, &[]); log(format!("set    HKLM\\{a}\\{b}"));
                        } else if let Some((n, v)) = l.split_once('=') {
                            let n = n.trim_matches('"').replace("\\\\", "\\"); let n = if n == "@" { "" } else { &n };
                            let un = |v: &str| v.trim_matches('"').replace("\\\\", "\\");
                            let u16s = |s: &str| w(s).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>();
                            let hexes = |v: &str| v.split(',').map(|x| u8::from_str_radix(x.trim(), 16).unwrap()).collect::<Vec<u8>>();
                            let (ty, d, show) = if v.starts_with('"') { (1, u16s(&un(v)), format!("sz:{}", un(v))) }
                                else if let Some(x) = v.strip_prefix("dword:") { let x = u32::from_str_radix(x, 16).unwrap(); (4, x.to_le_bytes().to_vec(), format!("dword:{x}")) }
                                else if let Some(x) = v.strip_prefix("hex(2):") { let d = hexes(x); let s: Vec<u16> = d.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(); (2, d, format!("exp:{}", String::from_utf16(&s).unwrap().trim_end_matches('\0'))) }
                                else { let d = hexes(v.strip_prefix("hex:").expect(v)); let h = d.iter().map(|b| format!("{b:02x}")).collect::<String>(); (3, d, format!("bin:{h}")) };
                            put(root, key, Some(n), ty, &d); log(format!("set    HKLM\\{of}\\{key} [{n}] = {show}"));
                        }
                    }
                }
                "add" => {
                    let at = |k: &str| s.iter().position(|x| *x == k).map(|i| s[i + 1]);
                    let (t, d) = (at("/t").unwrap(), at("/d").unwrap_or("<НЕТ>"));
                    let txt = |s: &str| w(s).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>();
                    let (n, b, show) = match t {
                        "REG_DWORD" => { let v = d.strip_prefix("0x").map_or(d.parse::<u32>().ok(), |h| u32::from_str_radix(h, 16).ok()); if v.is_none() { log(format!("СТРАННОЕ ЧИСЛО {line}")); exit(1) } let v = v.unwrap(); (4, v.to_le_bytes().to_vec(), format!("dword:{v}")) }
                        "REG_SZ" => (1, txt(d), format!("sz:{d}")), "REG_EXPAND_SZ" => (2, txt(d), format!("exp:{d}")), "REG_BINARY" => (3, unhex(d), format!("bin:{}", d.to_lowercase())), _ => exit(1),
                    };
                    log(format!("set    {} [{}] = {show}", s[1], name.unwrap_or("<нет имени>")));
                    put(h().unwrap(), sub, name, n, &b);
                }
                _ => log(format!("exec   {line}")),
            }
        }
        "dism" => {
            log(format!("exec   {line}"));
            let has = |k: &str| s.contains(&k);
            let m = arg("/MountDir:");
            if has("/Mount-Image") {
                let f = arg("/ImageFile:");
                let from = if f.ends_with("boot.wim") { "boot" } else if f.ends_with("pro_src.wim") { "src" } else { "main" };
                copy_tree(&sb.join("img").join(from), Path::new(&m));
            } else if has("/Unmount-Image") {
                let to = sb.join("result").join(Path::new(&m).file_name().unwrap());
                if has("/Commit") { copy_tree(Path::new(&m), &to); }
                for e in fs::read_dir(&m).unwrap().flatten() { let p = e.path(); if p.is_dir() { fs::remove_dir_all(p).unwrap() } else { fs::remove_file(p).unwrap() } }
            } else if has("/Export-Image") { fs::write(arg("/DestinationImageFile:"), line.as_bytes()).unwrap(); }
            else if has("/Split-Image") { let f = arg("/SWMFile:"); for x in [f.clone(), f.replace(".swm", "2.swm")] { fs::write(x, line.as_bytes()).unwrap(); } }
            else if let Some(q) = s.iter().find(|x| x.starts_with("/Get-")) { print!("{}", fs::read_to_string(sb.join(format!("{}.txt", &q[1..]))).unwrap_or_default()); }
            else if has("/Add-Package") && arg("/PackagePath:").contains("NDP") {
                // «обновление»: правит кусты и файлы образа
                let m = arg("/Image:");
                let t = fs::read_to_string(sb.join("mutate.txt")).unwrap();
                for (f, r) in [("Windows\\System32\\config\\SYSTEM", "zSYS"), ("Windows\\System32\\config\\SOFTWARE", "zSOFT"), ("Users\\Default\\NTUSER.DAT", "zDEF")] { apply(&format!("{m}\\{f}"), &t, r); }
                copy_tree(&sb.join("img\\mutate"), Path::new(&m));
                fs::copy(sb.join("appx_after.txt"), sb.join("Get-ProvisionedAppxPackages.txt")).unwrap();
            }
            if std::env::var("SB_FAIL").is_ok() && has("/Cleanup-Image") { println!("Error: 0x800f0806"); exit(-2146498554) }
        }
        "robocopy" => { log(format!("exec   {line}")); if !s[1].starts_with("E:") && !s[1].starts_with("U:") { copy_tree(Path::new(s[0]), Path::new(s[1])); } exit(1) }
        "attrib" => { log(format!("exec   {line}")); exit(std::process::Command::new("C:\\Windows\\System32\\attrib.exe").args(&a).status().unwrap().code().unwrap()) }
        "oscdimg" => { log(format!("exec   {line}")); eprintln!("100% complete"); println!("Done."); fs::write(s.last().unwrap(), b"iso").unwrap(); }
        "expand" => { log(format!("exec   {line}")); for c in ["WSUSSCAN.cab", "Windows10.0-KB1-x64-NDP48.cab", "Windows10.0-KB2-x64.cab", "SSU-1-x64.cab"] { fs::write(format!("{}\\{c}", s[2]), b"").unwrap(); } }
        "cargo" => if s[0] == "run" { exit(std::process::Command::new(sb.join("sign.exe")).args(&a[5..]).status().unwrap().code().unwrap()) } else { log(format!("exec   {line}   (в папке {})", std::env::current_dir().unwrap().display())) },
        "git" => { let mut t = String::new(); std::io::stdin().read_to_string(&mut t).unwrap(); log(format!("exec   {line} <- {}", t.replace('\r', "").replace('\n', "/"))); println!("protocol=https\nhost=github.com\nusername=x\npassword=TOK-EN"); }
        "curl" => {
            let mut t = String::new(); std::io::stdin().read_to_string(&mut t).unwrap();
            let url = s.last().unwrap();
            let method = s.iter().position(|x| *x == "-X").map(|i| s[i + 1]).unwrap();
            if line.contains("TOK-EN") { log("ТОКЕН В КОМАНДНОЙ СТРОКЕ".into()); }
            if !t.contains("header = \"Authorization: Bearer TOK-EN\"") { log("НЕТ ТОКЕНА".into()); }
            let up = s.iter().position(|x| *x == "-T").map(|i| s[i + 1]);
            log(format!("http   {method} {url}{}", up.map_or(String::new(), |f| format!(" <- {f}"))));
            if let Some(b) = t.lines().find(|l| l.starts_with("data-raw")) { log(format!("body   {b}")); }
            let rel = |assets: &str, draft| format!("{{\"url\":\"https://api/rel/1\",\"upload_url\":\"https://up/rel/1/assets{{?name,label}}\",\"html_url\":\"https://page\",\"draft\":{draft},\"assets\":[{assets}]}}");
            if let Some(f) = up {
                let n = fs::metadata(f).unwrap().len();
                if f.ends_with(".apk") { println!("{{\"message\":\"timeout\"}}"); exit(22) }
                println!("{{\"size\":{n},\"digest\":\"sha256:x\"}}");
            } else if url.contains("/tags/") { println!("{{\"message\":\"Not Found\"}}"); exit(22) }
            else if method == "POST" { println!("{}", rel("{\"name\":\"Mimi.exe\",\"url\":\"https://api/asset/7\"}", true)); }
            else if method == "GET" { println!("{}", rel(&fs::read_to_string(sb.join("apk.json")).unwrap(), true)); }
            else if method == "PATCH" { println!("{}", rel("", false)); }
        }
        _ => log(format!("exec   {line}")), // takeown, icacls, bcdedit, diskpart, bootsect
    }
}
