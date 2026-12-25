//! «Открыть в комнате Mimi»: подозрительная программа работает отдельно от всего остального, а потом Mimi рассказывает, что та делала.
//! Три процесса: `--room` (вопрос, стены, отчёт; высшие права), `--room-ui` (панель на столе комнаты) и `--room-run` (сама программа, без прав).

pub mod keep;
pub mod watch;

use crate::gfx::F;
use crate::host::{self, Spec, Ui, View};

use crate::util::*;
use crate::widgets::*;
use crate::art;
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use watch::{Mark, Report};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const KINDS: [&str; 16] = ["exe", "msi", "scr", "com", "pif", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta", "jar", "lnk"];
/// самое большее, что копируется вместе с программой
const MOST: u64 = 2 << 30;
const MANY: usize = 5000;

/// можно ли открыть это в комнате
pub fn fits<P: AsRef<Path>>(v: &[P]) -> bool { v.len() == 1 && v[0].as_ref().extension().is_some_and(|e| KINDS.iter().any(|k| e.eq_ignore_ascii_case(k))) && v[0].as_ref().is_file() }

/// Из меню файлов. У Mimi Files обычные права, поэтому комнату открывает оболочка: иначе Windows спросила бы разрешение
pub fn ask<P: AsRef<Path>>(f: P) {
    let f = f.as_ref().to_string_lossy().to_string();
    if is_admin() || shell_down() { spawn_mimi(&["--room", &f]); return; }
    set_setting("RoomAsk", &f);
    broadcast_settings();
}
fn shell_down() -> bool { unsafe { let m = OpenMutexW(0x0010_0000, 0, wide(r"Local\MimiOS.Shell").as_ptr()); if !m.is_null() { CloseHandle(m); return false; } GetLastError() != ERROR_ACCESS_DENIED } }

/// оболочка: не просит ли кто-нибудь комнату. Программа внутри всё равно запустится только после вопроса человеку
pub fn asked() {
    let Some(f) = setting("RoomAsk").filter(|f| !f.is_empty()) else { return };
    reg_delete_value(HKCU, MIMI_KEY, "RoomAsk");
    if fits(&[&f]) { spawn_mimi(&["--room", &f]); }
}

/// при запуске оболочки: комната могла не убраться, если компьютер выключили
pub fn tidy() { if is_admin() && keep::left() && !busy() { std::thread::spawn(|| { keep::home_desk(); keep::wipe(); }); } }

const ONE: &str = r"Local\MimiOS.Room";
pub fn busy() -> bool { unsafe { let m = OpenMutexW(0x0010_0000, 0, wide(ONE).as_ptr()); if m.is_null() { GetLastError() == ERROR_ACCESS_DENIED } else { CloseHandle(m); true } } }

/// процесс живёт в комнате или трогает её файлы
pub fn inside_room(pid: u32, path: &str) -> bool { busy() && (path.to_lowercase().contains(r"\users\mimiroom") || keep::sid_of(keep::USER).is_some_and(|s| keep::owned(pid, &s))) }

// ------------------------------------------------------------------ ход дела

enum Phase { Ask, Wait(&'static str), Inside, Done(Box<Report>), Fail(String), Bye }
enum Cmd { Take, End }

struct Shared { phase: Phase, say: Option<String> }
type Sh = Arc<Mutex<Shared>>;

fn set(sh: &Sh, p: Phase) { if let Ok(mut s) = sh.lock() { s.phase = p; } }

/// соседние файлы программы: без них она часто не запускается. Общие папки вроде «Загрузок» не берём
fn around(f: &Path) -> Option<(usize, u64)> {
    let d = f.parent()?;
    let u = user_dirs();
    if d.parent().is_none() || [&u.desktop, &u.downloads, &u.documents, &home()].contains(&&d.to_path_buf()) || f.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) { return None; }
    let mut v = Vec::new();
    watch::walk(d, 8, &mut v);
    let size = v.iter().map(|x| x.1).sum();
    (v.len() > 1 && v.len() <= MANY && size <= MOST).then_some((v.len(), size))
}

fn bring(f: &Path, whole: bool, to: &Path) -> Result<PathBuf, String> {
    let e = |e: std::io::Error| format!("Файл не скопировался в комнату: {e}");
    std::fs::create_dir_all(to).map_err(e)?;
    let name = f.file_name().ok_or("Нет такого файла")?;
    let (Some(d), true) = (f.parent(), whole) else {
        let p = to.join(name);
        // без пометки «из интернета»: копируются только сами данные
        let mut r = std::fs::File::open(f).map_err(e)?;
        std::io::copy(&mut r, &mut std::fs::File::create(&p).map_err(e)?).map_err(e)?;
        return Ok(p);
    };
    let base = to.join(d.file_name().unwrap_or(name));
    let mut v = Vec::new();
    watch::walk(d, 8, &mut v);
    for (p, ..) in v {
        let Ok(rel) = p.strip_prefix(d) else { continue };
        let t = base.join(rel);
        if let Some(d) = t.parent() { std::fs::create_dir_all(d).map_err(e)?; }
        let mut r = std::fs::File::open(&p).map_err(e)?;
        std::io::copy(&mut r, &mut std::fs::File::create(&t).map_err(e)?).map_err(e)?;
    }
    Ok(base.join(name))
}

/// процесс панели на столе комнаты и две трубы к нему
struct Panel { proc: HANDLE, to: std::fs::File, from: Option<std::fs::File> }
unsafe impl Send for Panel {}

fn panel(name: &str, net: bool) -> Option<Panel> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Pipes::CreatePipe;
    unsafe {
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: std::ptr::null_mut(), bInheritHandle: 1 };
        let n = std::ptr::null_mut;
        let (mut ir, mut iw, mut or, mut ow): (HANDLE, HANDLE, HANDLE, HANDLE) = (n(), n(), n(), n());
        if CreatePipe(&mut ir, &mut iw, &sa, 0) == 0 || CreatePipe(&mut or, &mut ow, &sa, 0) == 0 { return None; }
        for h in [iw, or] { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0); }
        let exe = mimi_exe().to_string_lossy().to_string();
        let mut line = wide(&format!("{} --room-ui {} {}", quote_arg(&exe), quote_arg(name), net as u8));
        let mut desk = wide(&format!(r"WinSta0\{}", keep::DESK));
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of_val(&si) as u32;
        si.lpDesktop = desk.as_mut_ptr();
        si.dwFlags = STARTF_USESTDHANDLES;
        (si.hStdInput, si.hStdOutput, si.hStdError) = (ir, ow, ow);
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(wide(&exe).as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, 0, std::ptr::null(), std::ptr::null(), &si, &mut pi) != 0;
        CloseHandle(ir);
        CloseHandle(ow);
        if !ok { CloseHandle(iw); CloseHandle(or); return None; }
        CloseHandle(pi.hThread);
        Some(Panel { proc: pi.hProcess, to: std::fs::File::from_raw_handle(iw as _), from: Some(std::fs::File::from_raw_handle(or as _)) })
    }
}

/// вся жизнь комнаты: построить, впустить, выпустить человека, рассказать, убрать
fn live(file: PathBuf, whole: bool, net: bool, sh: Sh, cmds: Receiver<Cmd>) {
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut k = match keep::Keep::build() { Ok(k) => k, Err(e) => return set(&sh, Phase::Fail(e)) };
    set(&sh, Phase::Wait("Копирую программу…"));
    let r = inside(&mut k, &file, whole, net, &name, &sh);
    keep::home_desk();
    let mut rep = match r { Ok(r) => r, Err(e) => { k.close(); return set(&sh, Phase::Fail(e)); } };
    rep.name = name.clone();
    let (home, files) = (k.home.clone(), rep.files.clone());
    set(&sh, Phase::Done(Box::new(rep)));
    while let Ok(Cmd::Take) = cmds.recv() {
        let to = (1..).map(|i| user_dirs().downloads.join(if i == 1 { "Из комнаты Mimi".into() } else { format!("Из комнаты Mimi {i}") })).find(|p| !p.exists()).unwrap_or_default();
        let n = watch::take(&home, &files, &to);
        if n > 0 { shell_open(&to.to_string_lossy(), None, None, None); }
        if let Ok(mut s) = sh.lock() { s.say = Some(if n > 0 { format!("{} в «Загрузках»", plural(n, "файл", "файла", "файлов")) } else { "Забирать нечего".into() }); }
    }
    if !k.close() { notify("Комната убралась не полностью", "Mimi доделает это при следующем входе в систему.", "", None); }
    set(&sh, Phase::Bye);
}

fn inside(k: &mut keep::Keep, file: &Path, whole: bool, mut net: bool, name: &str, sh: &Sh) -> Result<Report, String> {
    let dest = bring(file, whole, &k.box_)?;
    set(sh, Phase::Wait("Расставляю приманки…"));
    let was = watch::before(k);
    if !watch::listen(k) { log("room: no trace"); }
    if net && !k.net.set(true) { net = false; }
    let mut p = panel(name, net).ok_or("Не открылась панель комнаты")?;
    let (tx, rx) = channel::<String>();
    if let Some(f) = p.from.take() { std::thread::spawn(move || for l in std::io::BufReader::new(f).lines().map_while(Result::ok) { if tx.send(l).is_err() { break; } }); }
    // без панели из комнаты не выйти, поэтому сначала она, потом всё остальное
    if rx.recv_timeout(Duration::from_secs(15)).ok().as_deref() != Some("ready") { unsafe { TerminateProcess(p.proc, 1); CloseHandle(p.proc); } return Err("Панель комнаты не ответила".into()); }
    if !k.show() { unsafe { TerminateProcess(p.proc, 1); CloseHandle(p.proc); } return Err("Windows не переключила рабочий стол".into()); }
    set(sh, Phase::Inside);
    let t0 = std::time::Instant::now();
    let start = k.launch(&dest);
    let mut procs: BTreeMap<String, u32> = BTreeMap::new();
    let (mut count, mut failed, mut asked_net) = (usize::MAX, None, net);
    let me = mimi_exe().to_string_lossy().to_lowercase();
    if let Err(e) = &start { let _ = writeln!(p.to, "say {e}"); }
    loop {
        match rx.recv_timeout(Duration::from_millis(400)) {
            Ok(l) => match l.as_str() {
                "exit" => break,
                "stop" => k.stop(),
                "net 1" | "net 0" => { let on = l.ends_with('1'); if k.net.set(on) { net = on; asked_net |= on; } let _ = writeln!(p.to, "net {}", net as u8); }
                _ => {}
            },
            // панель закрылась или упала: человека надо вернуть
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        for id in started(k.port) {
            let Some(e) = crate::sys::procs::exe_path(id) else { continue };
            if e.to_lowercase() == me || e.to_lowercase().ends_with(r"\conhost.exe") { continue; }
            *procs.entry(e).or_insert(0) += 1;
        }
        if let (Ok(h), None) = (&start, failed) {
            let mut c = 0u32;
            if unsafe { WaitForSingleObject(*h, 0) == WAIT_OBJECT_0 && GetExitCodeProcess(*h, &mut c) != 0 } { failed = Some(c as i32); if c != 0 { let _ = writeln!(p.to, "say {}", reason(c as i32)); } }
        }
        let n = keep::pids(&k.sid).into_iter().filter(|p| crate::sys::procs::exe_path(*p).is_some_and(|e| { let e = e.to_lowercase(); e != me && !quiet(&e) })).count();
        if n != count { count = n; let _ = writeln!(p.to, "count {n}"); }
    }
    keep::home_desk();
    set(sh, Phase::Wait("Смотрю, что она делала…"));
    k.stop();
    unsafe { if WaitForSingleObject(p.proc, 2000) != WAIT_OBJECT_0 { TerminateProcess(p.proc, 1); } CloseHandle(p.proc); if let Ok(h) = start { CloseHandle(h); } }
    let mut r = watch::collect(k, &was, &procs);
    (r.secs, r.net, r.failed) = (t0.elapsed().as_secs(), asked_net, failed.filter(|c| *c != 0));
    Ok(r)
}

/// помощники, которых Windows заводит каждому вошедшему: сами по себе они не «программа ещё работает»
fn quiet(exe: &str) -> bool { [r"\conhost.exe", r"\ctfmon.exe", r"\sihost.exe", r"\taskhostw.exe", r"\svchost.exe", r"\runtimebroker.exe", r"\dllhost.exe", r"\rundll32.exe"].iter().any(|n| exe.ends_with(n)) }

/// номера процессов, которые появились в задании с прошлого раза
fn started(port: HANDLE) -> Vec<u32> {
    let mut v = Vec::new();
    unsafe {
        let (mut m, mut key, mut o) = (0u32, 0usize, std::ptr::null_mut());
        // 6 — новый процесс; его номер лежит на месте указателя
        while windows_sys::Win32::System::IO::GetQueuedCompletionStatus(port, &mut m, &mut key, &mut o, 0) != 0 { if m == 6 { v.push(o as usize as u32); } }
    }
    v
}

fn reason(c: i32) -> String {
    match c { 740 => "Она требует прав администратора, а в комнате их нет".into(), 193 | 216 => "Это не программа для этой Windows".into(), 1155 => "Такой файл здесь нечем открыть".into(), 225 | 226 => "Windows приняла её за вирус и не запустила".into(), c => format!("Программа не запустилась (код {c})") }
}

// ------------------------------------------------------------------ окно: вопрос и отчёт

struct Room { hwnd: HWND, file: PathBuf, around: Option<(usize, u64)>, whole: bool, net: bool, open: Vec<String>, sh: Sh, tx: Option<Sender<Cmd>>, sc: Scroll, toast: Option<(String, f64)> }

/// `--room файл`
pub fn run(args: &[String]) {
    let Some(f) = args.first().filter(|f| fits(&[f])) else { return };
    if !is_admin() { shell_open(&mimi_exe().to_string_lossy(), Some(&format!("--room {}", quote_arg(f))), Some("runas"), None); return; }
    host::init_process();
    if busy() { notify("Комната уже открыта", "Закрой прошлый отчёт, и можно будет открыть новую.", "", None); return; }
    unsafe { CreateMutexW(std::ptr::null(), 0, wide(ONE).as_ptr()); }
    let file = PathBuf::from(f);
    let around = around(&file);
    let open = keep::disks().into_iter().filter(|d| !d.1).map(|d| d.0[..2].to_string()).collect();
    let r = Room { hwnd: std::ptr::null_mut(), file, whole: around.is_some(), around, net: false, open, sh: Arc::new(Mutex::new(Shared { phase: Phase::Ask, say: None })), tx: None, sc: Scroll::default(), toast: None };
    let h = host::create(Spec::app("MimiRoom", "Комната Mimi", 640.0, 600.0), Box::new(r));
    host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Room) }.hwnd = h);
    host::set_timer(h, 1, 150);
    host::render(h);
    host::run();
}

/// строка отчёта: заголовок, пояснение, плохо ли это
type Line = (String, String, bool);

fn lines(r: &Report) -> Vec<Line> {
    let list = |v: &[String], n: usize| { let more = v.len().saturating_sub(n); format!("{}{}", v[..v.len() - more].join(", "), if more > 0 { format!(" и ещё {more}") } else { String::new() }) };
    let mut v: Vec<Line> = Vec::new();
    if let Some(c) = r.failed { v.push(("Не запустилась".into(), reason(c), false)); }
    if !r.loot.is_empty() { v.push((format!("Искала {}", r.loot.join(", ")), "Ей достались приманки: настоящих данных в комнате нет".into(), true)); }
    if r.home { v.push(("Заглядывала в твою папку".into(), "Комната её туда не пустила".into(), true)); }
    if !r.shut.is_empty() { v.push((format!("Обращалась к диску {}", r.shut.join(", ")), "Диск был закрыт".into(), true)); }
    if !r.starts.is_empty() { v.push(("Прописалась в автозапуск".into(), list(&r.starts, 4), true)); }
    if !r.outside.is_empty() { v.push(("Оставляла файлы вне своей папки".into(), format!("Уже убраны: {}", list(&r.outside, 3)), true)); }
    if !r.sites.is_empty() { v.push((if r.net { "Связывалась с сайтами" } else { "Хотела в интернет" }.into(), list(&r.sites, 8), false)); }
    if !r.procs.is_empty() { v.push(("Работали программы".into(), list(&r.procs, 8), false)); }
    let names = |p: bool| r.files.iter().filter(|f| f.program == p).filter_map(|f| f.path.file_name()).map(|n| n.to_string_lossy().to_string()).collect::<Vec<_>>();
    let (a, b) = (names(true), names(false));
    if !a.is_empty() { v.push((format!("Распаковала {}", plural(a.len(), "программу", "программы", "программ")), list(&a, 6), false)); }
    if !b.is_empty() { v.push((format!("Создала {}", plural(b.len(), "файл", "файла", "файлов")), list(&b, 6), false)); }
    if v.is_empty() { v.push(("Ничего не сделала".into(), "Ни файлов, ни сайтов, ни других программ".into(), false)); }
    v
}

impl Room {
    fn begin(&mut self) {
        let (tx, rx) = channel();
        self.tx = Some(tx);
        set(&self.sh, Phase::Wait("Готовлю комнату…"));
        let (f, w, n, sh) = (self.file.clone(), self.whole && self.around.is_some(), self.net, self.sh.clone());
        std::thread::spawn(move || live(f, w, n, sh, rx));
    }

    fn page_ask(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let (x, w) = (32.0, ui.w - 64.0);
        let mut y = 64.0;
        ui.c.text(F::Extra, 26.0, x, y + 22.0, p.ink, "Открыть в комнате Mimi?");
        ui.c.text_fit(F::Semi, 15.0, x, y + 50.0, w, p.ink, &self.file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        y += 70.0;
        for l in ui.c.wrap(F::Medium, 14.5, "Программа поработает на отдельном рабочем столе и не увидит твои документы, пароли, диски с файлами и буфер обмена. Потом я расскажу, что она делала, и сотру комнату.", w) { ui.c.text(F::Medium, 14.5, x, y + 10.0, p.muted, &l); y += 20.0; }
        y += 24.0;
        let rows = 1 + self.around.is_some() as usize;
        group(ui, x, y, w, 68.0 * rows as f32);
        row_text(ui, x, y, w, 68.0, "Пустить в интернет", "Домашняя сеть останется закрытой. Менять можно и внутри", 90.0);
        if toggle(ui, x + w - 64.0, y + 22.0, self.net) { self.net = !self.net; }
        y += 68.0;
        if let Some((n, s)) = self.around {
            hairline(ui, x, y, w);
            row_text(ui, x, y, w, 68.0, "Взять всю папку", &format!("{}, {}. Без соседних файлов может не запуститься", plural(n, "файл", "файла", "файлов"), fmt_size(s)), 90.0);
            if toggle(ui, x + w - 64.0, y + 22.0, self.whole) { self.whole = !self.whole; }
            y += 68.0;
        }
        y += 26.0;
        if !self.open.is_empty() {
            for l in ui.c.wrap(F::Semi, 14.0, &format!("Флешку {} закрыть нельзя: вынь её, если на ней есть важное.", self.open.join(", ")), w) { ui.c.text(F::Semi, 14.0, x, y, p.danger, &l); y += 20.0; }
            y += 6.0;
        }
        for l in ui.c.wrap(F::Medium, 13.5, "Комната защищает файлы и пароли, но это не отдельный компьютер. Если внутри почти наверняка вирус, лучше не открывать совсем.", w) { ui.c.text(F::Medium, 13.5, x, y, p.muted, &l); y += 19.0; }
        let by = ui.h - 72.0;
        if button(ui, x + w - 190.0, by, 190.0, 44.0, "Открыть в комнате", Btn::Primary) { self.begin(); }
        if button(ui, x + w - 310.0, by, 108.0, 44.0, "Отмена", Btn::Ghost) || ui.key(VK_ESCAPE) { let h = ui.hwnd; host::later(move || unsafe { DestroyWindow(h); }); }
    }

    fn page_wait(&mut self, ui: &mut Ui, t: &str, d: &str) {
        let p = ui.p;
        let img = art::get(art::Pose::Work);
        let (mh, cy) = (190.0, ui.h / 2.0);
        let mw = mh * img.w() as f32 / img.h() as f32;
        ui.c.image(&img, (ui.w - mw) / 2.0, cy - mh, mw, mh, 1.0);
        ui.c.text_center(F::Extra, 22.0, ui.w / 2.0, cy + 40.0, p.ink, t);
        if !d.is_empty() { ui.c.text_center(F::Medium, 14.5, ui.w / 2.0, cy + 68.0, p.muted, d); }
    }

    fn page_done(&mut self, ui: &mut Ui, r: &Report) {
        let p = ui.p;
        let (x, w, top, foot) = (32.0, ui.w - 64.0, 56.0, 88.0);
        let ch = ui.h - top - foot;
        let mut sc = std::mem::take(&mut self.sc);
        let off = scroll_begin(ui, 0x4003, &mut sc, 0.0, top, ui.w, ch);
        let mut y = top + 4.0 - off;
        let (pose, t, d) = match r.mark() {
            Mark::Bad => (art::Pose::Oops, "Похоже на воровку паролей", "Обычно запускать её не стоит: файл лучше удалить."),
            Mark::Odd => (art::Pose::Oops, "Ведёт себя необычно", "Посмотри список ниже. Обычным программам такое нужно редко."),
            Mark::Calm if r.failed.is_some() => (art::Pose::Oops, "Не запустилась", "Комната ничего о ней не узнала."),
            Mark::Calm => (art::Pose::Happy, "Плохого я не заметила", "Это не обещание: хитрая программа могла затаиться."),
        };
        let img = art::get(pose);
        let (cardh, mh) = (112.0, 128.0);
        let mw = mh * img.w() as f32 / img.h() as f32;
        ui.c.rrect(x, y + 20.0, w, cardh, 26.0, p.hero);
        ui.c.text_fit(F::Extra, 22.0, x + 24.0, y + 66.0, w - mw - 60.0, p.on_hero, t);
        for (i, l) in ui.c.wrap(F::Semi, 13.5, d, w - mw - 60.0).iter().take(2).enumerate() { ui.c.text(F::Semi, 13.5, x + 24.0, y + 90.0 + i as f32 * 18.0, p.on_hero.mix(p.hero, 0.18), l); }
        ui.c.image(&img, x + w - mw - 18.0, y + 20.0 + cardh - mh, mw, mh, 1.0);
        y += 20.0 + cardh + 24.0;
        y = group_title(ui, x, y, &format!("{}, {}", r.name, if r.secs < 60 { format!("{} с", r.secs) } else { format!("{} мин", r.secs / 60) }));
        let rows: Vec<(Line, Vec<String>)> = lines(r).into_iter().map(|l| { let w = ui.c.wrap(F::Medium, 13.5, &l.1, w - 68.0); (l, w) }).collect();
        let hs: Vec<f32> = rows.iter().map(|r| 46.0 + r.1.len() as f32 * 18.0).collect();
        group(ui, x, y, w, hs.iter().sum());
        for (i, ((t, _, bad), d)) in rows.iter().enumerate() {
            if i > 0 { hairline(ui, x, y, w); }
            ui.c.circle(x + 28.0, y + 24.0, 5.0, if *bad { p.danger } else { p.faint });
            ui.c.text_fit(F::Semi, 15.0, x + 48.0, y + 29.0, w - 68.0, p.ink, t);
            for (j, l) in d.iter().enumerate() { ui.c.text(F::Medium, 13.5, x + 48.0, y + 49.0 + j as f32 * 18.0, p.muted, l); }
            y += hs[i];
        }
        scroll_end(ui, 0x4003, &mut sc, 0.0, top, ui.w, ch, y + off - top + 20.0);
        self.sc = sc;
        let by = ui.h - 64.0;
        if button(ui, x + w - 170.0, by, 170.0, 42.0, "Стереть комнату", Btn::Primary) { let h = ui.hwnd; host::later(move || unsafe { PostMessageW(h, WM_CLOSE, 0, 0); }); }
        if r.files.iter().any(|f| !f.program) && button(ui, x + w - 360.0, by, 178.0, 42.0, "Забрать документы", Btn::Outline) { if let Some(t) = &self.tx { let _ = t.send(Cmd::Take); } }
    }
}

impl View for Room {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.clear(p.bg);
        chrome(ui, 0.0);
        let sh = self.sh.clone();
        let Ok(mut s) = sh.lock() else { return };
        if let Some(t) = s.say.take() { self.toast = Some((t, ui.now)); }
        match &s.phase {
            Phase::Ask => { drop(s); self.page_ask(ui); }
            Phase::Wait(t) => { let t = *t; drop(s); self.page_wait(ui, t, "Обычно это несколько секунд"); }
            Phase::Inside => { drop(s); self.page_wait(ui, "Программа в комнате", "Вернуться можно кнопкой «Выйти» внизу того стола"); }
            Phase::Done(r) => { let r = r.clone(); drop(s); self.page_done(ui, &r); }
            Phase::Fail(e) => {
                let e = e.clone();
                drop(s);
                self.page_wait(ui, "Комната не открылась", &e);
                if button(ui, (ui.w - 120.0) / 2.0, ui.h - 80.0, 120.0, 42.0, "Закрыть", Btn::Primary) { let h = ui.hwnd; host::later(move || unsafe { DestroyWindow(h); }); }
            }
            Phase::Bye => { drop(s); let h = ui.hwnd; host::later(move || unsafe { DestroyWindow(h); }); }
        }
        if let Some((t, at)) = self.toast.clone() {
            if ui.now - at > 4.0 { self.toast = None; } else {
                let tw = ui.c.text_width(F::Semi, 14.0, &t) + 40.0;
                let (tx, ty) = ((ui.w - tw) / 2.0, ui.h - 126.0);
                ui.c.rrect(tx, ty, tw, 42.0, 21.0, p.voice);
                ui.c.text(F::Semi, 14.0, tx + 20.0, ty + 26.5, p.on_voice, &t);
            }
        }
    }
    fn timer(&mut self, _hwnd: HWND, _id: usize) -> bool { !matches!(self.sh.lock().map(|s| matches!(s.phase, Phase::Ask)), Ok(true)) }
    fn closing(&mut self, hwnd: HWND) -> bool {
        let Ok(s) = self.sh.lock() else { return true };
        match s.phase {
            Phase::Ask | Phase::Fail(_) | Phase::Bye => true,
            Phase::Done(_) => {
                drop(s);
                set(&self.sh, Phase::Wait("Стираю комнату…"));
                if let Some(t) = &self.tx { let _ = t.send(Cmd::End); }
                host::later(move || host::redraw(hwnd));
                false
            }
            // пока комната открыта, закрывать окно нельзя: некому будет её убрать
            _ => false,
        }
    }
    fn min_size(&self) -> (f32, f32) { (560.0, 560.0) }
}

// ------------------------------------------------------------------ панель внутри комнаты

/// Пустой стол: одноцветное окно под всеми остальными
struct Back;
impl View for Back {
    fn frame(&mut self, ui: &mut Ui) { let p = ui.p; ui.c.rect(0.0, 0.0, ui.w, ui.h, p.hero.mix(p.ink, 0.55)); }
    fn dismiss(&mut self, _hwnd: HWND) {}
}

struct Bar { name: String, net: bool, count: Option<usize>, note: String, inbox: Arc<Mutex<Vec<String>>>, sure: bool }
const BAR: (f32, f32) = (760.0, 64.0);

fn tell(s: &str) { let mut o = std::io::stdout(); let _ = writeln!(o, "{s}"); let _ = o.flush(); }

impl View for Bar {
    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        for l in self.inbox.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default() {
            match l.split_once(' ') { Some(("count", n)) => self.count = n.parse().ok(), Some(("say", t)) => self.note = t.into(), Some(("net", n)) => self.net = n == "1", _ => {} }
        }
        ui.c.rrect(0.0, 0.0, ui.w, ui.h, 24.0, p.surface);
        icon(ui.c, Ic::Shield, 20.0, 21.0, 22.0, p.accent);
        ui.c.text_fit(F::Bold, 14.5, 54.0, 28.0, 250.0, p.ink, &self.name);
        let d = if !self.note.is_empty() { self.note.clone() } else { match self.count { None => "Запускается…".into(), Some(0) => "Закрылась. Можно выходить".into(), Some(n) => format!("Сейчас внутри: {}", plural(n, "программа", "программы", "программ")) } };
        ui.c.text_fit(F::Medium, 13.0, 54.0, 47.0, 250.0, p.muted, &d);
        ui.c.text(F::Semi, 14.0, 330.0, 37.0, p.ink, "Интернет");
        if toggle(ui, 404.0, 20.0, self.net) { tell(if self.net { "net 0" } else { "net 1" }); }
        if button(ui, ui.w - 296.0, 12.0, 130.0, 40.0, "Остановить", Btn::Outline) { tell("stop"); }
        if button(ui, ui.w - 156.0, 12.0, 144.0, 40.0, if self.sure { "Выхожу…" } else { "Выйти" }, Btn::Primary) && !self.sure { self.sure = true; tell("exit"); }

    }
    fn timer(&mut self, hwnd: HWND, _id: usize) -> bool {
        // чужое окно «поверх всех» не должно закрыть выход
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        true
    }
    fn dismiss(&mut self, _hwnd: HWND) {}
}

/// `--room-ui имя 0|1`: процесс уже на столе комнаты
pub fn run_panel(args: &[String]) {
    host::init_process();
    let mut sp = Spec::layered("MimiRoomBack");
    sp.topmost = false;
    let b = host::create(sp, Box::new(Back));
    let m = |i| unsafe { GetSystemMetrics(i) };
    host::place(b, m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN), m(SM_CXVIRTUALSCREEN), m(SM_CYVIRTUALSCREEN));
    host::show(b, false);
    unsafe { SetWindowPos(b, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    let inbox: Arc<Mutex<Vec<String>>> = Default::default();
    let bar = Bar { name: args.first().cloned().unwrap_or_default(), net: args.get(1).is_some_and(|a| a == "1"), count: None, note: String::new(), inbox: inbox.clone(), sure: false };
    let h = host::create(Spec::layered("MimiRoomBar"), Box::new(bar));
    let s = host::dpi_scale(h);
    let (w, t) = ((BAR.0 * s) as i32, (BAR.1 * s) as i32);
    host::place(h, (m(SM_CXSCREEN) - w) / 2, m(SM_CYSCREEN) - t - (18.0 * s) as i32, w, t);
    host::show(h, false);
    host::set_timer(h, 1, 300);
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) { if let Ok(mut v) = inbox.lock() { v.push(l); } }
        // тот, кто построил комнату, пропал: вернуть человека на его стол
        keep::home_desk();
        std::process::exit(0);
    });
    tell("ready");
    host::run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_fits() {
        let d = std::env::temp_dir().join(format!("mimi_fits_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for n in ["a.EXE", "b.txt", "c"] { std::fs::write(d.join(n), "x").unwrap(); }
        assert!(fits(&[d.join("a.EXE")]) && !fits(&[d.join("b.txt")]) && !fits(&[d.join("c")]) && !fits(&[d.join("нет.exe")]) && !fits::<PathBuf>(&[]));
        assert_eq!(around(&d.join("a.EXE")).map(|a| a.0), Some(3));
        let to = d.join("to");
        assert_eq!(bring(&d.join("a.EXE"), false, &to).unwrap(), to.join("a.EXE"));
        std::fs::remove_dir_all(&d).unwrap();
        assert!(bring(&d.join("a.EXE"), false, &to).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    fn bad() -> Report {
        let f = |n: &str, program| watch::New { path: PathBuf::from(n), size: 10, program };
        Report { name: "FreeRobux.exe".into(), secs: 134, loot: vec!["вход в Discord".into(), "пароли и входы браузера".into()], shut: vec!["D:".into()], starts: vec!["WindowsUpdater".into()], sites: vec!["discord.com".into(), "api.ipify.org".into()],
            procs: vec!["FreeRobux.exe".into(), "powershell.exe ×3".into()], files: vec![f("svhost.exe", true), f("log.txt", false)], ..Default::default() }
    }

    #[test]
    fn report_in_words() {
        let l = lines(&bad());
        assert_eq!(l.iter().filter(|x| x.2).count(), 3);
        assert!(l.iter().any(|x| x.0 == "Хотела в интернет" && x.1 == "discord.com, api.ipify.org"));
        assert_eq!(lines(&Report::default()).len(), 1);
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for dark in [false, true] {
            host::set_dark(dark);
            let t = if dark { "dark" } else { "light" };
            let calm = Report { name: "setup.exe".into(), secs: 40, procs: vec!["setup.exe".into()], ..Default::default() };
            for (n, ph) in [("ask", Phase::Ask), ("wait", Phase::Wait("Готовлю комнату…")), ("bad", Phase::Done(Box::new(bad()))), ("calm", Phase::Done(Box::new(calm)))] {
                let mut r = Room { hwnd: std::ptr::null_mut(), file: r"C:\Users\M\Downloads\FreeRobux.exe".into(), around: Some((14, 52_000_000)), whole: true, net: false, open: vec!["E:".into()], sh: Arc::new(Mutex::new(Shared { phase: ph, say: None })), tx: None, sc: Scroll::default(), toast: None };
                host::snapshot(&mut r, 640.0, 660.0, 1.0, &format!("{dir}/room_{n}_{t}.png"), false, None);
            }
            let mut b = Bar { name: "FreeRobux.exe".into(), net: false, count: Some(2), note: String::new(), inbox: Default::default(), sure: false };
            host::snapshot(&mut b, BAR.0, BAR.1, 1.5, &format!("{dir}/room_bar_{t}.png"), true, None);
        }
    }
}
