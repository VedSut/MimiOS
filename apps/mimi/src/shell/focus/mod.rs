//! Режим «Только игра»: на время игры лишние программы закрываются или приглушаются, после игры всё возвращается.
//!
//! `rules.rs` решает, кого можно трогать, `plan.rs` — когда и что делать; здесь только Windows.
//! Программы никогда не завершаются силой: их окнам приходит обычное «закрыть», а не закрывшиеся остаются.
//! Список закрытого хранится в HKCU\Software\MimiOS\FocusBack и записывается до закрытия: это переживает и сбой, и перезагрузку.
//! Реестр, а не файл: оболочка с высшими правами не должна писать по пути, который может подменить обычная программа.

pub mod desk;
pub mod plan;
pub mod profile;
pub mod rules;

use crate::util::*;
use plan::*;
use profile::Level;
use rules::*;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const LIST: &str = "FocusList";
const BACK: &str = "FocusBack";

const SPARES: &str = "FocusSpare";

/// состояние для игровой панели
#[derive(Clone, Default)]
pub struct View { pub level: Level, pub playing: bool, pub names: Vec<String>, pub closed: usize, pub muted: usize }

struct Shared { front: (u32, bool), once: Option<Level>, playing: bool, /** игра сейчас на переднем плане */ ahead: bool, game: Option<String>, counts: (usize, usize), say: Vec<(String, String, String)>, events: VecDeque<(bool, u64)> }
static SHARED: Mutex<Shared> = Mutex::new(Shared { front: (0, false), once: None, playing: false, ahead: false, game: None, counts: (0, 0), say: Vec::new(), events: VecDeque::new() });
static BRING: AtomicBool = AtomicBool::new(false);
static WORKER: OnceLock<Option<std::thread::Thread>> = OnceLock::new();

fn shared() -> MutexGuard<'static, Shared> { SHARED.lock().unwrap_or_else(|e| e.into_inner()) }

pub fn rules() -> Vec<Rule> { rules_from(&reg_multi(HKCU, MIMI_KEY, LIST)) }
pub fn set_rules(v: &[Rule]) { reg_set_multi(HKCU, MIMI_KEY, LIST, &rules_to(v)); }

/// кого жёсткий режим не закрывает
pub fn spares() -> Vec<String> {
    // пустой список человек мог сделать сам, поэтому «ничего не записано» — другое
    if reg_bin(HKCU, MIMI_KEY, SPARES).is_none() { return SPARE.iter().map(|s| s.to_string()).collect(); }
    reg_multi(HKCU, MIMI_KEY, SPARES).into_iter().filter(|s| spare_ok(s)).take(60).collect()
}
pub fn set_spares(v: &[String]) {
    // пустое многострочное значение Windows хранит как «ничего нет», поэтому вместо него черта
    let v: Vec<String> = if v.is_empty() { vec!["-".into()] } else { v.to_vec() };
    reg_set_multi(HKCU, MIMI_KEY, SPARES, &v);
}

/// имя программы для человека; читается из файла один раз
pub fn name(exe: &str) -> String {
    static SEEN: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).entry(exe.to_lowercase()).or_insert_with(|| {
        crate::monitor::file_description(exe).map(|d| d.trim().to_string()).filter(|d| !d.is_empty() && d.chars().count() < 40).unwrap_or_else(|| stem(exe))
    }).clone()
}
fn stem(exe: &str) -> String { std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| exe.to_string()) }

pub fn view() -> View {
    let (once, playing, game, (closed, muted)) = { let s = shared(); (s.once, s.playing, s.game.clone(), s.counts) };
    View { level: once.unwrap_or_else(|| profile::level(game.as_deref())), playing, names: rules().iter().map(|r| name(&r.exe)).collect(), closed, muted }
}

/// идёт игра, в том числе свёрнутая: оболочку сейчас лучше не перезапускать
pub fn playing() -> bool { shared().playing }
/// человек сейчас в самой игре, а не свернул её
pub fn in_front() -> bool { shared().ahead }

/// включить или выключить на эту игру (из игровой панели); после неё снова действует настройка
pub fn set_once(l: Level) { shared().once = Some(l); wake(); }

/// открыть закрытое до сбоя: щелчок по уведомлению
pub fn bring_back() { BRING.store(true, Ordering::SeqCst); wake(); }

/// Игра началась (true, 0) или закончилась (false, сколько минут длилась); каждое событие отдаётся один раз.
/// Работает, даже когда «Только игра» выключена. Конец приходит через 15 секунд после выхода: вдруг игру перезапускают
pub fn game_event() -> Option<(bool, u64)> { shared().events.pop_front() }

fn wake() { if let Some(Some(t)) = WORKER.get() { t.unpark(); } }

/// раз в две секунды из дока: что на переднем плане и не пора ли что-то сказать. Всё остальное — в своём потоке
pub fn tick() {
    WORKER.get_or_init(|| std::thread::Builder::new().name("focus".into()).spawn(work).ok().map(|h| h.thread().clone()));
    let full = super::try_with(|s| s.fullscreen).unwrap_or(false);
    let (h, pid) = super::stats::game().unwrap_or((0, 0));
    // «Есть окно на весь экран» — ещё не про это окно: оно может быть на другом мониторе
    let game = (pid, full && fills(h as HWND));
    let say = { let mut s = shared(); s.front = game; if full { Vec::new() } else { std::mem::take(&mut s.say) } };
    wake();
    for (t, b, a) in say { super::notify::push(&t, &b, &a, None); }
}

/// Окно занимает весь экран. Развёрнутое не в счёт: док уступает ему место, и Windows принимает за игру обычную программу со своей рамкой
pub(crate) fn fills(h: HWND) -> bool {
    let m = monitor_rect(h, false);
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        IsIconic(h) == 0 && IsZoomed(h) == 0 && GetWindowRect(h, &mut r) != 0 && covers(&r, &m)
    }
}
fn covers(r: &RECT, m: &RECT) -> bool { r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom }

// ------------------------------------------------------------------ свой поток

fn work() {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), 2);
    }
    let born = std::time::Instant::now();
    let win = windir().to_string_lossy().to_string();
    let (left, olds) = store_from(&reg_multi(HKCU, MIMI_KEY, BACK), &win);
    desk::repair();
    profile::repair();
    // оболочка упала посреди игры: вернуть приглушённым прежнюю скорость
    for o in &olds { loud(o); }
    let mut w = Worker { eyes: Eyes::default(), olds: Vec::new(), saved: left.clone(), plan: Plan::new(0.0, left), since: None, kids: Vec::new(), trim: false };
    if !olds.is_empty() { w.store(false); }
    let mut front: (u32, bool, Option<String>) = (0, false, None);
    loop {
        std::thread::park();
        let ((pid, full), once) = { let s = shared(); (s.front, s.once) };
        if (pid, full) != (front.0, front.1) { front = (pid, full, crate::sys::procs::exe_path(pid).and_then(|e| profile::game(&e).or_else(|| crate::sys::diary::game_name(&e, full)))); }
        // пока следить не за чем, снимков нет, и номера процессов успевают смениться: прежнее не годится
        if front.2.is_none() && !w.plan.busy() && !BRING.load(Ordering::SeqCst) { w.eyes.known.clear(); continue; }
        let level = once.unwrap_or_else(|| profile::level(w.plan.playing().or(front.2.as_deref())));
        let hard = level == Level::Hard;
        let set = Set { on: level != Level::Off, rules: rules(), win: win.clone(), hard, spare: if hard { spares() } else { Vec::new() }, desk: flag("FocusDesk", true) };
        w.trim = hard;
        let windows = w.plan.wants_windows(set.on) || BRING.load(Ordering::SeqCst);
        // без снимка показалось бы, что закрылись все сразу
        // жёсткому режиму надо знать обо всех программах: пустая строка подходит к любой папке
        let dirs = if hard { vec![String::new()] } else { near(set.rules.iter().map(|r| r.exe.as_str()).chain(w.saved.iter().map(|s| s.exe.as_str()))) };
        let Some(mut snap) = w.eyes.look(dirs, windows) else { continue };
        if hard && windows { snap.gui = gui(); }
        if w.plan.playing().is_some() { snap.shown = Some(shown()); }
        snap.front = pid;
        snap.game = front.2.clone();
        // щелчок мог прийти уже после снимка, а окон в нём нет
        if windows && BRING.swap(false, Ordering::SeqCst) { let a = w.plan.accept(&snap); w.act(a, &snap); }
        let a = w.plan.step(born.elapsed().as_secs_f64(), &snap, &set);
        w.act(a, &snap);
        let (p, c) = (w.plan.playing().map(String::from), w.plan.counts(&snap));
        let ahead = snap.procs.iter().any(|q| q.id.0 == pid && w.plan.is_game(&q.id));
        let mut s = shared();
        s.playing = p.is_some();
        s.ahead = ahead;
        s.game = p;
        s.counts = c;
    }
}

/// since — когда приглушили первого из olds; kids — кого с тех пор открыли приглушённые
struct Worker { eyes: Eyes, plan: Plan, olds: Vec<Old>, saved: Vec<Saved>, since: Option<u64>, kids: Vec<Id>, /** приглушённым ещё и освободить память */ trim: bool }

impl Worker {
    fn act(&mut self, acts: Vec<Act>, snap: &Snap) {
        let mut ok = true;
        let alive = |id: &Id| snap.procs.iter().any(|p| p.id == *id);
        self.olds.retain(|o| alive(&o.id));
        self.kids.retain(alive);
        // как было, записывается раньше, чем меняется: после сбоя будет что вернуть
        let mut quiet: Vec<Old> = Vec::new();
        for a in &acts { if let Act::Mute(id) = a { if let Some(o) = snap.procs.iter().find(|p| p.id == *id).and_then(|p| before(p.id, &p.exe, self.since)) { quiet.push(o); } } }
        if !quiet.is_empty() {
            self.olds.retain(|o| !quiet.iter().any(|q| q.id == o.id));
            self.olds.extend(quiet.iter().cloned());
            if self.store(false) {
                self.since.get_or_insert_with(clock);
                for o in &quiet { hush(o); if self.trim { trim(o.id.0); } }
            }
        }
        // запоминаем сразу: когда приглушённая закроется, родство уже не увидеть
        if let Some(t) = self.since {
            let muted: Vec<Id> = self.olds.iter().map(|o| o.id).collect();
            for id in heirs(&muted, t, &snap.procs) { if !self.kids.contains(&id) { self.kids.push(id); } }
        }
        let (mut failed, mut lost, mut back) = (Vec::new(), Vec::new(), false);
        for a in acts {
            match a {
                Act::Save(v) => { self.saved = v; ok = self.store(true); }
                Act::Close(ids) => if ok { close(&ids, snap); } else { log("focus: could not save the list, nothing is closed"); self.saved = self.plan.abort(); back = true; },
                Act::End(ids) => if ok { for pid in end(&ids, snap) { self.plan.refused(pid); } } else { log("focus: could not save the list, nothing is closed"); self.saved = self.plan.abort(); back = true; },
                Act::Kill(ids) => for id in ids { if let Some(p) = snap.procs.iter().find(|p| p.id == id) { if same(id, &p.exe) { let _ = crate::sys::procs::kill(id.0); } } },
                Act::Desk(false) => { if !desk::off() { log("focus: the desktop stays"); } }
                Act::Desk(true) => { desk::on(); }
                Act::Mute(_) => {}
                Act::Unmute(id) => { if let Some(i) = self.olds.iter().position(|o| o.id == id) { loud(&self.olds.remove(i)); back = true; } }
                // файла больше нет — говорим сразу; не справился Проводник — предложим ещё раз
                Act::Open(s) => if !can_open(&s) { failed.push(name(&s.exe)); } else if !open(&s) { lost.push(s); },
                Act::Offer(v) => {
                    let mut n: Vec<String> = Vec::new();
                    // имя файла, а не описание: запись мог изменить кто угодно
                    for s in &v { let t = stem(&s.exe); if !n.contains(&t) { n.push(t); } }
                    say("Открыть закрытое ради игры?", &format!("{}. Нажми, и программы вернутся.", n.join(", ")), "focus:back");
                }
                Act::Say(v) => say("«Только игра»: не всё получилось", &v.iter().map(|(e, w)| format!("{}: {}", name(e), why(*w))).collect::<Vec<_>>().join(". "), "settings:games"),
                Act::Event(on, min) => {
                    if on { profile::enter(self.plan.playing().unwrap_or("")); } else { profile::leave(); }
                    let mut s = shared();
                    if !on { s.once = None; }
                    if s.events.len() >= 4 { s.events.pop_front(); }
                    s.events.push_back((on, min));
                }
            }
        }
        for s in lost { self.saved = self.plan.put_back(s); back = true; }
        if back { self.store(false); }
        if self.olds.is_empty() { if let Some(t) = self.since.take() {
            for id in std::mem::take(&mut self.kids) {
                // процесс игры не трогаем: его может стеречь античит
                if self.plan.is_game(&id) || (snap.game.is_some() && snap.front == id.0) { continue; }
                if let Some(p) = snap.procs.iter().find(|p| p.id == id) { free(id, &p.exe, t); }
            }
        } }
        if !failed.is_empty() { say("Не получилось открыть обратно", &failed.join(", "), "settings:games"); }
    }

    /// now — сразу на диск, не дожидаясь Windows
    fn store(&self, now: bool) -> bool {
        let v = store_to(&self.saved, &self.olds);
        if v.is_empty() { return reg_bin(HKCU, MIMI_KEY, BACK).is_none() || reg_delete_value(HKCU, MIMI_KEY, BACK); }
        if !reg_set_multi(HKCU, MIMI_KEY, BACK, &v) { return false; }
        if !now { return true; }
        let Some(k) = reg_open(HKCU, MIMI_KEY, true) else { return false };
        let r = unsafe { windows_sys::Win32::System::Registry::RegFlushKey(k) };
        reg_close(k);
        r == 0
    }
}

fn say(t: &str, b: &str, a: &str) { shared().say.push((t.into(), b.into(), a.into())); }

fn why(w: Why) -> &'static str {
    match w {
        Why::Unsaved => "есть несохранённое",
        Why::Busy => "ждёт ответа в своём окне",
        Why::Refused => "не закрылась сама",
        Why::Tray => "свернулась в трей, поэтому приглушена",
        Why::Many => "открыта в нескольких окнах, вернулись бы не все, поэтому приглушена",
        Why::Desk => "есть окно на другом рабочем столе, поэтому приглушена",
        Why::Console => "закрытие прервало бы её работу, поэтому приглушена",
        Why::Tabs => "если вкладок нет, нажми Ctrl+Shift+T",
        Why::Kept(Keep::Launcher) => "нужна этой игре",
        Why::Kept(_) => "открыта с правами администратора",
    }
}

// ------------------------------------------------------------------ снимок процессов и окон

/// помнит то, что у процесса не меняется: путь, права, командную строку
#[derive(Default)]
struct Eyes { known: HashMap<u32, (String, Proc)>, dirs: Vec<String> }

impl Eyes {
    /// dirs — папки, о программах из которых нужны права и командная строка; None — Windows не дала список процессов
    fn look(&mut self, dirs: Vec<String>, windows: bool) -> Option<Snap> {
        if self.dirs != dirs { self.dirs = dirs; self.known.clear(); }
        let dirs = &self.dirs;
        let base = trust_level();
        let mut procs = Vec::new();
        for (pid, ppid, file) in list()? {
            let p = match self.known.get(&pid) {
                Some((f, p)) if *f == file && p.ppid == ppid => p.clone(),
                _ => {
                    let p = read(pid, ppid, &file, base, |exe| { let k = key(exe); dirs.iter().any(|d| k.starts_with(d)) });
                    self.known.insert(pid, (file, p.clone()));
                    p
                }
            };
            procs.push(p);
        }
        self.known.retain(|k, _| procs.iter().any(|p| p.id.0 == *k));
        Some(Snap { procs, wins: if windows { wins() } else { Vec::new() }, ..Default::default() })
    }
}

/// (номер, родитель, имя файла)
pub fn list() -> Option<Vec<(u32, u32, String)>> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    let mut v = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return None; }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            if e.th32ProcessID != 0 { v.push((e.th32ProcessID, e.th32ParentProcessID, from_wide(&e.szExeFile))); }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    (!v.is_empty()).then_some(v)
}

struct Handle(HANDLE);
impl Drop for Handle { fn drop(&mut self) { unsafe { CloseHandle(self.0); } } }
fn open_proc(pid: u32, access: u32) -> Option<Handle> { let h = unsafe { OpenProcess(access, 0, pid) }; (!h.is_null()).then_some(Handle(h)) }

fn born(h: &Handle) -> u64 {
    unsafe {
        let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        if GetProcessTimes(h.0, &mut c, &mut x, &mut k, &mut u) == 0 { return 0; }
        (c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64
    }
}

fn read(pid: u32, ppid: u32, file: &str, base: u32, close_look: impl Fn(&str) -> bool) -> Proc {
    let mut p = Proc { id: (pid, 0), ppid, exe: file.to_string(), ours: false, cmd: String::new() };
    let Some(h) = open_proc(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return p };
    p.id.1 = born(&h);
    if let Some(e) = crate::sys::procs::exe_path(pid) { p.exe = e; }
    if close_look(&p.exe) { p.ours = ours(&h, pid, base); if p.ours { p.cmd = command_line(&h).unwrap_or_default(); } }
    p
}

type Token = (Vec<u64>, u32);
/// чей процесс и насколько ему доверяет Windows
fn token(h: &Handle) -> Option<Token> {
    use windows_sys::Win32::Security::*;
    unsafe {
        let mut t: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(h.0, TOKEN_QUERY, &mut t) == 0 { return None; }
        let t = Handle(t);
        let ask = |what: TOKEN_INFORMATION_CLASS| -> Option<Vec<u64>> {
            let mut n = 0u32;
            let mut b = vec![0u64; 64];
            (GetTokenInformation(t.0, what, b.as_mut_ptr() as _, (b.len() * 8) as u32, &mut n) != 0).then_some(b)
        };
        let user = ask(TokenUser)?;
        let label = ask(TokenIntegrityLevel)?;
        let sid = (*(label.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        let n = *GetSidSubAuthorityCount(sid);
        if n == 0 { return None; }
        Some((user, *GetSidSubAuthority(sid, n as u32 - 1)))
    }
}

/// выше этого уровня — «с правами администратора»: столько прав у Проводника, с ними же откроем программу обратно
pub fn trust_level() -> u32 {
    // в жёстком режиме Проводник закрыт: помним, какие права у него были
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x2000);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), &mut pid); }
    if let Some(t) = open_proc(pid, PROCESS_QUERY_LIMITED_INFORMATION).and_then(|h| token(&h)) { LAST.store(t.1, Ordering::Relaxed); }
    LAST.load(Ordering::Relaxed)
}

fn ours(h: &Handle, pid: u32, base: u32) -> bool {
    use windows_sys::Win32::Security::{EqualSid, TOKEN_USER};
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let me = unsafe { GetCurrentProcessId() };
    let (Some(a), Some(b)) = (token(h), open_proc(me, PROCESS_QUERY_LIMITED_INFORMATION).and_then(|h| token(&h))) else { return false };
    let (mut s, mut mine) = (u32::MAX, 0u32);
    unsafe {
        ProcessIdToSessionId(pid, &mut s) != 0 && ProcessIdToSessionId(me, &mut mine) != 0 && s == mine && a.1 <= base
            && EqualSid((*(a.0.as_ptr() as *const TOKEN_USER)).User.Sid, (*(b.0.as_ptr() as *const TOKEN_USER)).User.Sid) != 0
    }
}

/// командная строка, какой её знает Windows, без чтения чужой памяти
fn command_line(h: &Handle) -> Option<String> {
    #[link(name = "ntdll")] extern "system" { fn NtQueryInformationProcess(h: HANDLE, what: i32, out: *mut u8, len: u32, ret: *mut u32) -> i32; }
    let mut b = vec![0u64; 8200];
    let size = b.len() * 8;
    unsafe {
        let mut n = 0u32;
        // ProcessCommandLineInformation: UNICODE_STRING, следом сам текст
        if NtQueryInformationProcess(h.0, 60, b.as_mut_ptr() as _, size as u32, &mut n) < 0 { return None; }
        let len = *(b.as_ptr() as *const u16) as usize;
        let p = *b.as_ptr().add(1) as usize;
        let from = b.as_ptr() as usize;
        if p < from || p + len > from + size { return None; }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(p as *const u16, len / 2)))
    }
}

/// окно, его процесс и почему закрывать его нельзя
fn each_window(mut f: impl FnMut(HWND, u32, Option<Why>)) {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<HWND>)).push(h); 1 }
    let mut all: Vec<HWND> = Vec::new();
    let me = unsafe { GetCurrentProcessId() };
    unsafe { EnumWindows(Some(cb), &mut all as *mut Vec<HWND> as LPARAM); }
    for h in all {
        let desk = super::wins::on_other_desk(h, me);
        if !desk && !super::wins::is_task_window(h, me) { continue; }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, &mut pid); }
        let soft = if desk { Some(Why::Desk) } else { (super::wins::class_name(h as isize) == "ConsoleWindowClass").then_some(Why::Console) };
        f(h, pid, soft);
    }
}

/// все окна верхнего уровня, и спрятанные тоже: так живут программы, свёрнутые к часам
fn all_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL { (*(lp as *mut Vec<HWND>)).push(h); 1 }
    let mut v: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(cb), &mut v as *mut Vec<HWND> as LPARAM); }
    v.into_iter().map(|h| { let mut pid = 0u32; unsafe { GetWindowThreadProcessId(h, &mut pid); } (h, pid) }).collect()
}

/// у кого есть свои окна. Служебные, которые Windows заводит каждому сама, не в счёт
fn gui() -> Vec<u32> {
    let mut v: Vec<u32> = all_windows().into_iter().filter(|(h, _)| !matches!(super::wins::class_name(*h as isize).as_str(), "IME" | "MSCTFIME UI" | "ConsoleWindowClass" | "")).map(|w| w.1).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// окно ждёт ответа в своём окошке или не отвечает: просить его закрыться нельзя
fn stuck(h: HWND) -> bool { unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h) == 0 || IsHungAppWindow(h) != 0 } }

/// у кого есть окно, которое человек видит или может развернуть; на другом рабочем столе — тоже.
/// Чем меньше условий, тем лучше: игру с необычным окном нельзя счесть закрытой
fn shown() -> Vec<u32> {
    let real = |h: HWND| unsafe {
        let mut r: RECT = std::mem::zeroed();
        IsWindowVisible(h) != 0 && (IsIconic(h) != 0 || (GetWindowRect(h, &mut r) != 0 && r.right - r.left > 1 && r.bottom - r.top > 1))
    };
    all_windows().into_iter().filter(|w| real(w.0)).map(|w| w.1).collect()
}

fn wins() -> Vec<Win> {
    let mut v = Vec::new();
    each_window(|h, pid, soft| v.push(Win { pid, title: super::wins::title(h as isize), stuck: stuck(h), soft }));
    v
}

// ------------------------------------------------------------------ действия

/// тот же процесс, что был на снимке
fn same(id: Id, exe: &str) -> bool {
    open_proc(id.0, PROCESS_QUERY_LIMITED_INFORMATION).is_some_and(|h| born(&h) == id.1) && crate::sys::procs::exe_path(id.0).is_some_and(|e| e.eq_ignore_ascii_case(exe))
}

/// попросить окна закрыться, как крестиком
fn close(ids: &[Id], snap: &Snap) {
    let ids: Vec<u32> = ids.iter().filter(|i| snap.procs.iter().any(|p| p.id == **i && same(p.id, &p.exe))).map(|i| i.0).collect();
    // пока готовились, могло появиться несохранённое; тогда не трогаем ни одного окна
    let mut v = Vec::new();
    each_window(|h, pid, soft| if ids.contains(&pid) { v.push((h, soft)); });
    if v.iter().any(|(h, soft)| soft.is_some() || stuck(*h) || unsaved(&super::wins::title(*h as isize))) { return; }
    for (h, _) in v { super::wins::close(h as isize); }
}

/// Попросить закрыться так, как это делает Windows при выключении компьютера: спросить всех, и только если никто не против —
/// сообщить, что пора. Браузер при этом сохраняет все свои окна, а программы из трея действительно уходят. Возвращает тех, кто отказался
fn end(ids: &[Id], snap: &Snap) -> Vec<u32> {
    const CLOSEAPP: isize = 1;
    let ids: Vec<u32> = ids.iter().filter(|i| snap.procs.iter().any(|p| p.id == **i && same(p.id, &p.exe))).map(|i| i.0).collect();
    let v: Vec<(HWND, u32)> = all_windows().into_iter().filter(|w| ids.contains(&w.1)).collect();
    // пока готовились, могло появиться несохранённое
    if let Some(w) = v.iter().find(|w| unsaved(&super::wins::title(w.0 as isize))) { return vec![w.1]; }
    let ask = |h: HWND, m: u32, wp: usize| unsafe { let mut r = 1usize; (SendMessageTimeoutW(h, m, wp, CLOSEAPP, SMTO_ABORTIFHUNG, 4000, &mut r) != 0).then_some(r) };
    let no: Vec<u32> = v.iter().filter(|w| ask(w.0, WM_QUERYENDSESSION, 0) == Some(0)).map(|w| w.1).collect();
    for (h, _) in &v { ask(*h, WM_ENDSESSION, no.is_empty() as usize); }
    no
}

fn can_open(s: &Saved) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    // сетевой диск тоже бывает с буквой (4 — сеть)
    path_ok(&s.exe) && s.exe.get(..3).is_some_and(|d| unsafe { GetDriveTypeW(wide(d).as_ptr()) } != 4) && std::path::Path::new(&s.exe).is_file()
}

/// открыть свёрнутым и без фокуса, с обычными правами
fn open(s: &Saved) -> bool {
    let dir = std::path::Path::new(&s.exe).parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
    if is_admin() { return crate::sys::desktop::explorer_open_as(&s.exe, (!s.args.is_empty()).then_some(s.args.as_str()), None, Some(&dir), SW_SHOWMINNOACTIVE); }
    // больше 32 — открылось
    unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), wide(&s.exe).as_ptr(), wide(&s.args).as_ptr(), wide(&dir).as_ptr(), SW_SHOWMINNOACTIVE) as isize > 32 }
}

// ------------------------------------------------------------------ приглушить

/// отдать игре память, которую программа сейчас не трогает; понадобится — Windows вернёт
fn trim(pid: u32) { if let Some(h) = open_proc(pid, PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION) { unsafe { windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet(h.0); } } }

fn eco(h: &Handle, control: u32, state: u32) {
    let e = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: control, StateMask: state };
    unsafe { SetProcessInformation(h.0, ProcessPowerThrottling, &e as *const _ as _, std::mem::size_of_val(&e) as u32); }
}

fn memory(h: &Handle, v: u32) { unsafe { SetProcessInformation(h.0, ProcessMemoryPriority, &v as *const u32 as _, 4); } }

/// как у процесса сейчас
fn volume(id: Id, exe: &str) -> Option<Old> {
    if !same(id, exe) { return None; }
    let h = open_proc(id.0, PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        let class = GetPriorityClass(h.0);
        if class == 0 { return None; }
        let mut mem = 5u32;
        if GetProcessInformation(h.0, ProcessMemoryPriority, &mut mem as *mut u32 as _, 4) == 0 { mem = 5; }
        let mut e = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: 0, StateMask: 0 };
        if GetProcessInformation(h.0, ProcessPowerThrottling, &mut e as *mut _ as _, std::mem::size_of_val(&e) as u32) == 0 { e.ControlMask = 0; e.StateMask = 0; }
        Some(Old { id, exe: exe.to_string(), class, mem, eco: (e.ControlMask & 1, e.StateMask & 1) })
    }
}

/// время сейчас в том же счёте, что и время запуска процесса
fn clock() -> u64 {
    unsafe {
        let mut t: FILETIME = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut t);
        (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
    }
}

/// Как было до нас. since — когда начали приглушать: запущенный после этого приглушённой программой
/// родился уже с её низким приоритетом, и возвращать ему надо обычный
fn before(id: Id, exe: &str, since: Option<u64>) -> Option<Old> {
    let o = volume(id, exe)?;
    Some(if o.class == BELOW_NORMAL_PRIORITY_CLASS && since.is_some_and(|t| id.1 > t) { Old { class: NORMAL_PRIORITY_CLASS, mem: 5, eco: (0, 0), ..o } } else { o })
}

/// вернуть обычный приоритет тому, кому низкий достался по наследству; остальных не трогать
fn free(id: Id, exe: &str, since: u64) {
    if let (Some(now), Some(o)) = (volume(id, exe), before(id, exe, Some(since))) { if now != o { loud(&o); } }
}

/// Уступать игре процессор и память. Приоритет «ниже среднего», а не низший: в Discord не должен пропадать голос
fn hush(o: &Old) {
    if !same(o.id, &o.exe) { return; }
    let Some(h) = open_proc(o.id.0, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION) else { return };
    if o.class != IDLE_PRIORITY_CLASS { unsafe { SetPriorityClass(h.0, BELOW_NORMAL_PRIORITY_CLASS); } }
    memory(&h, o.mem.min(2));
    eco(&h, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_EXECUTION_SPEED);
}

/// вернуть, как было. Запись могла быть чужой, поэтому только своим процессам и только если приоритет не сменили без нас
fn loud(o: &Old) {
    if !same(o.id, &o.exe) { return; }
    let Some(h) = open_proc(o.id.0, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION) else { return };
    if !ours(&h, o.id.0, trust_level()) { return; }
    unsafe { if GetPriorityClass(h.0) == BELOW_NORMAL_PRIORITY_CLASS { SetPriorityClass(h.0, o.class); } }
    memory(&h, o.mem);
    eco(&h, o.eco.0, o.eco.1);
}

// ------------------------------------------------------------------ для настроек

/// программа, которую можно добавить в список
#[derive(Clone, PartialEq, Debug)]
pub struct Open { pub exe: String, pub name: String, /** живёт в трее или это окно с командой */ pub mute: bool }

/// что открыто сейчас: с окном или со значком в трее. Не для потока окна: спрашивает у Проводника
pub fn running() -> Vec<Open> {
    let base = trust_level();
    let win = windir().to_string_lossy().to_string();
    let all: Vec<Proc> = list().unwrap_or_default().into_iter().map(|(pid, ppid, f)| read(pid, ppid, &f, base, |_| true)).collect();
    let mut pids: Vec<(u32, bool)> = Vec::new();
    // окон с другого рабочего стола в списке нет: так же прячутся и уснувшие приложения из Microsoft Store
    each_window(|_, pid, soft| if soft != Some(Why::Desk) { pids.push((pid, soft == Some(Why::Console))); });
    pids.extend(super::tray::list().iter().map(|t| (t.pid, true)));
    let mut v: Vec<Open> = Vec::new();
    for (pid, mute) in pids {
        let Some(p) = all.iter().find(|p| p.id.0 == pid) else { continue };
        if !path_ok(&p.exe) || keep(p, &[], &all, &win).is_some() { continue; }
        match v.iter_mut().find(|o| key(&o.exe) == key(&p.exe)) { Some(o) => o.mute |= mute, None => v.push(Open { exe: p.exe.clone(), name: name(&p.exe), mute }) }
    }
    v.sort_by_key(|o| o.name.to_lowercase());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pupil() -> (std::process::Child, Proc) {
        use std::os::windows::process::CommandExt;
        // ping живёт сам несколько секунд, окон у него нет
        let c = std::process::Command::new(windir().join(r"System32\PING.EXE")).args(["-n", "20", "127.0.0.1"]).stdout(std::process::Stdio::null()).creation_flags(0x0800_0000).spawn().unwrap();
        let p = read(c.id(), 0, "PING.EXE", trust_level().max(0x3000), |_| true);
        (c, p)
    }

    #[test]
    fn reads_own_process() {
        let (mut c, p) = pupil();
        let args = args_of(&p.cmd, &p.exe);
        // приоритет меняем только у своего учебного процесса и сразу возвращаем
        let old = volume(p.id, &p.exe);
        let now = old.as_ref().map(|o| { hush(o); let q = volume(p.id, &p.exe); loud(o); (q, volume(p.id, &p.exe)) });
        let foreign = volume((p.id.0, p.id.1 + 1), &p.exe);
        let _ = c.kill();
        let _ = c.wait();
        assert!(p.exe.to_lowercase().ends_with(r"system32\ping.exe") && p.ours && p.id.1 > 0, "{p:?}");
        assert_eq!(args, "-n 20 127.0.0.1");
        let old = old.unwrap();
        let (quiet, back) = now.unwrap();
        let quiet = quiet.unwrap();
        // низший приоритет достаётся от запустившего тесты и не повышается
        assert_eq!((quiet.class, quiet.mem), (if old.class == IDLE_PRIORITY_CLASS { old.class } else { BELOW_NORMAL_PRIORITY_CLASS }, 2));
        let back = back.unwrap();
        // если проверка идёт с высшими правами, Проводник ниже нас и loud такой процесс не тронет
        if trust_level() >= 0x3000 || !is_admin() { assert_eq!((back.class, back.mem), (old.class, old.mem)); }
        assert_eq!(foreign, None);
    }

    /// запущенное приглушённой программой рождается приглушённым: после игры ему положен обычный приоритет
    #[test]
    fn child_of_quiet_is_not_stuck() {
        use std::os::windows::process::CommandExt;
        // приоритет задан явно: сами тесты могли запустить с низшим
        let mut c = std::process::Command::new(windir().join(r"System32\cmd.exe")).raw_arg("/d /c \"ping -n 2 127.0.0.1 >nul & ping -n 9 127.0.0.1 >nul\"").creation_flags(0x0800_0000 | NORMAL_PRIORITY_CLASS).spawn().unwrap();
        let p = read(c.id(), 0, "cmd.exe", trust_level().max(0x3000), |_| true);
        let old = volume(p.id, &p.exe).unwrap();
        let t = clock();
        hush(&old);
        let mut kid = None;
        for _ in 0..80 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let all: Vec<Proc> = list().unwrap().into_iter().filter(|q| q.0 == p.id.0 || q.1 == p.id.0).map(|(pid, ppid, f)| read(pid, ppid, &f, 0, |_| false)).collect();
            // запас в полсекунды: вместе с cmd Windows открывает ещё и conhost, и он мог успеть раньше нас
            kid = heirs(&[p.id], t + 5_000_000, &all).first().and_then(|id| all.iter().find(|q| q.id == *id)).cloned();
            if kid.is_some() { break; }
        }
        let kid = kid.unwrap();
        let (born, right) = (volume(kid.id, &kid.exe).unwrap(), before(kid.id, &kid.exe, Some(t)).unwrap());
        // открытый раньше, чем начали приглушать, сам выбрал низкий приоритет: его и вернём
        let own = before(kid.id, &kid.exe, Some(kid.id.1)).unwrap();
        free(kid.id, &kid.exe, t);
        let now = volume(kid.id, &kid.exe).unwrap();
        let _ = c.kill();
        let _ = c.wait();
        let _ = crate::sys::procs::kill(kid.id.0);
        println!("родился с {born:?}");
        assert_eq!((old.class, born.class, right.class), (NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS));
        if trust_level() >= 0x3000 || !is_admin() { assert_eq!((now.class, now.mem, now.eco), (NORMAL_PRIORITY_CLASS, 5, (0, 0))); }
        assert_eq!(own, born);
    }

    /// программу закрыли ради игры и убрали из списка: о ней всё равно надо знать, открыта ли она
    #[test]
    fn closed_program_is_seen_without_a_rule() {
        let (mut c, p) = pupil();
        let mut e = Eyes::default();
        let find = |s: Option<Snap>| s.unwrap().procs.into_iter().find(|q| q.id == p.id).unwrap();
        let none = find(e.look(near([].into_iter()), false));
        let saved = find(e.look(near([p.exe.as_str()].into_iter()), false));
        let _ = c.kill();
        let _ = c.wait();
        assert!(!none.ours);
        // тесты с высшими правами: их процессы «чужие» для Проводника
        if trust_level() >= 0x3000 || !is_admin() { assert!(saved.ours && saved.cmd.contains("127.0.0.1"), "{saved:?}"); }
    }

    #[test]
    fn whole_screen() {
        let r = |l, t, r, b| RECT { left: l, top: t, right: r, bottom: b };
        let m = r(1920, 0, 3840, 1080);
        assert!(covers(&r(1920, 0, 3840, 1080), &m) && covers(&r(1912, -8, 3848, 1088), &m));
        // окно на соседнем мониторе и окно с полосой внизу
        assert!(!covers(&r(0, 0, 1920, 1080), &m) && !covers(&r(1920, 0, 3840, 1040), &m));
    }

    /// только чтение: снимок этого компьютера и сколько он занимает
    #[test]
    fn looks_quickly() {
        let mut e = Eyes::default();
        let dirs = near([r"C:\Нет\такой.exe"].into_iter());
        let first = std::time::Instant::now();
        let s = e.look(dirs.clone(), true).unwrap();
        let first = first.elapsed();
        let t = std::time::Instant::now();
        let n = e.look(dirs, false).unwrap().procs.len();
        println!("процессов {n}, первый снимок {} мкс, следующие {} мкс", first.as_micros(), t.elapsed().as_micros());
        assert!(s.procs.iter().any(|p| p.id.0 == std::process::id()));
        // ни один чужой путь не попал в список, поэтому ни одного процесса трогать нельзя
        assert!(s.procs.iter().all(|p| !p.ours && keep(p, &[], &s.procs, &windir().to_string_lossy()).is_some()));
    }
}
