//! Приложение на телефоне: окно подключения и просьбы, которые телефону можно выполнять.
//!
//! Сеть, шифр и чужие данные живут в отдельном процессе без прав (`link/server.rs`). Сюда доходят только просьбы из короткого списка,
//! и каждая проверяется здесь ещё раз. Подключить телефон, отвязать его и включить связь можно только в этом окне: оно принадлежит
//! оболочке с высшими правами, и обычная программа не может ни нажать в нём кнопку, ни снять код с экрана.

use super::focus::rules::{self, Keep};
use super::{focus, media, stats, wins};
use crate::art::{self, Pose};
use crate::care::qr;
use crate::gfx::{Rgba, F};
use crate::host::{self, Spec, Ui, View};
use crate::link::json::J;
use crate::link::{crypt, server, spawn, store};
use crate::sys::guard::{self as g, Case, Verdict};
use crate::sys::{audio, power, procs, schemes};
use crate::util::*;
use crate::widgets::*;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// команды с телефона
#[path = "phone_cmd.rs"]
mod cmd;

const MSG: u32 = WM_APP + 0x48;
const FROM: &str = "Файл с телефона";
const SITE: &str = "https://github.com/VedSut/MimiOS/releases/latest";

static WND: AtomicIsize = AtomicIsize::new(0);
/// номер включения: выключили — прежний поток заканчивает сам
static GEN: AtomicU64 = AtomicU64::new(0);

struct Pair { wait: u64, name: String, code: String, sign: Option<crypt::Point>, born: Instant }

#[derive(Default)]
struct Shared {
    on: bool, /** правило брандмауэра не добавилось */ walled: bool, tx: Option<SyncSender<J>>, stop: Option<spawn::Stop>, port: Option<u16>, fail: Option<String>,
    phones: Vec<store::Phone>, online: Vec<String>,
    /// код на экране: точки и время, до которого он действует
    code: Option<(Vec<bool>, Instant)>, pair: Option<Pair>, /** ключ выдан, телефон его ещё не подтвердил */ fresh: Option<(u64, String)>,
    /// что показать уведомлением: заголовок, текст, действие
    says: Vec<(String, String, String)>,
    /// последние уведомления для телефона, который был не на связи
    notes: VecDeque<(u64, J)>, sent: HashMap<String, u64>, next: u64,
}
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
fn sh<R>(f: impl FnOnce(&mut Shared) -> R) -> R { let mut l: MutexGuard<Option<Shared>> = SHARED.lock().unwrap_or_else(|e| e.into_inner()); f(l.get_or_insert_with(Shared::default)) }

fn poke() { let h = WND.load(Ordering::SeqCst); if h != 0 { unsafe { PostMessageW(h as HWND, MSG, 0, 0); } } }

/// строка серверу. Он не успевает читать — строка пропадает, оболочка из-за него не ждёт
fn tell(j: J) -> bool { sh(|s| s.tx.as_ref().is_some_and(|t| t.try_send(j).is_ok())) }
fn send(to: &str, m: J) { tell(obj! { "do" => "send", "to" => to, "msg" => m }); }

// ------------------------------------------------------------------ включение и сам процесс

pub fn create() {
    let mut sp = Spec::layered("MimiPhone");
    sp.noactivate = false;
    WND.store(host::create(sp, Box::new(Win::default())) as isize, Ordering::SeqCst);
    // в прошлый раз правило могло не убраться; у остальных это ничего не запускает
    if !store::on() { std::thread::spawn(|| { let _one = FIREWALL.lock(); if !store::on() { store::firewall(false); } }); }
    sync();
}

/// привести работу к настройке
pub fn sync() {
    let want = store::on();
    if sh(|s| s.on) == want { return; }
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if want {
        sh(|s| *s = Shared { on: true, ..Default::default() });
        std::thread::spawn(move || supervise(gen));
    } else {
        sh(|s| { if let Some(p) = &s.stop { p.now(); } *s = Shared::default(); });
        std::thread::spawn(move || { let _one = FIREWALL.lock(); if !live(gen) { return; } store::firewall(false); });
    }
}
static FIREWALL: Mutex<()> = Mutex::new(());
fn live(gen: u64) -> bool { GEN.load(Ordering::SeqCst) == gen }

/// держать сервер запущенным: упал — поднять, падает подряд — поднимать всё реже
fn supervise(gen: u64) {
    { let _one = FIREWALL.lock(); if !live(gen) { return; } let ok = store::firewall(true); sh(|s| if live(gen) { s.walled = !ok; }); }
    let phones = store::load();
    sh(|s| if live(gen) { s.phones = phones; });
    let mut bad = 0u32;
    while live(gen) {
        let t = Instant::now();
        let e = match spawn::start(&mimi_exe()) { Ok(c) => attend(gen, c), Err(e) => { log(&format!("phone-link: {e}")); Some("Не получилось запустить связь".to_string()) } };
        sh(|s| if live(gen) { s.tx = None; s.stop = None; s.port = None; s.online.clear(); s.code = None; s.pair = None; s.fresh = None; s.fail = e; });
        poke();
        bad = if t.elapsed() > Duration::from_secs(600) { 0 } else { (bad + 1).min(4) };
        std::thread::sleep(Duration::from_secs([1, 5, 30, 120, 300][bad as usize]));
    }
}

/// запустить поток, который пишет серверу; строки — в очередь
fn writer(mut to: std::fs::File) -> SyncSender<J> {
    let (tx, rx) = sync_channel::<J>(256);
    std::thread::spawn(move || while let Ok(j) = rx.recv() { if writeln!(to, "{j}").is_err() { break; } });
    tx
}

fn list(phones: &[store::Phone]) -> J { obj! { "do" => "phones", "list" => phones.iter().map(|p| obj! { "id" => &p.id, "name" => &p.name, "key" => crypt::b64(&p.key) }).collect::<Vec<_>>() } }

/// читать сервер, пока он жив. Возвращает, что показать человеку
fn attend(gen: u64, c: spawn::Child) -> Option<String> {
    let stop = c.stopper()?;
    let tx = writer(c.to);
    let pc = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Компьютер".into());
    let _ = tx.try_send(obj! { "pc" => pc, "dir" => crate::care::phone::folder().to_string_lossy().to_string() });
    let ok = sh(|s| { let ok = live(gen); if ok { let _ = tx.try_send(list(&s.phones)); let _ = tx.try_send(obj! { "do" => "far", "on" => store::far() }); s.tx = Some(tx); s.stop = Some(stop); } ok });
    if !ok { return None; }
    let mut r = BufReader::new(c.from);
    let mut fail = None;
    loop {
        // сервер разбирает чужие данные, поэтому и ему верим не до конца: длинная строка — конец разговора
        let mut b = Vec::new();
        match r.by_ref().take(64 << 10).read_until(b'\n', &mut b) { Ok(n) if n > 0 && b.last() == Some(&b'\n') => {} _ => break }
        if !live(gen) { break; }
        let Some(j) = std::str::from_utf8(&b).ok().and_then(J::parse) else { break };
        if !j.str("fail").is_empty() { fail = Some(j.str("fail").chars().take(120).collect()); break; }
        heard(j);
    }
    fail
}

fn heard(j: J) {
    if let Some(p) = j.u64("up") { sh(|s| { s.port = u16::try_from(p).ok(); s.fail = None; }); }
    else if *j.get("online") != J::Null { sh(|s| s.online = j.arr("online").iter().filter_map(|x| if let J::Str(x) = x { Some(x.clone()) } else { None }).take(server::PHONES).collect()); }
    else if let Some(n) = j.u64("pair") {
        let short = |k: &str, n: usize| j.str(k).chars().filter(|c| !c.is_control()).take(n).collect::<String>();
        let p = Pair { wait: n, name: short("name", 40), code: short("code", 7), sign: crypt::unb64n(j.str("sign")).filter(crypt::point_ok), born: Instant::now() };
        // спрашиваем, только если человек сам показал код; иначе сразу отказ
        if !sh(|s| { let asked = s.code.take().is_some(); if asked { s.pair = Some(p); } asked }) { tell(obj! { "do" => "paired", "wait" => n }); }
    }
    else if let Some(n) = j.u64("pairgone") {
        // ключ до телефона не дошёл: такой телефон в списке не нужен
        let lost = sh(|s| { if s.pair.as_ref().is_some_and(|p| p.wait == n) { s.pair = None; } s.fresh.take_if(|f| f.0 == n).filter(|_| j.flag("ok") != Some(true)).map(|f| f.1) });
        if let Some(id) = lost { unlink(&id); }
    }
    else if *j.get("ask") != J::Null { work(Job::Ask(j.str("from").into(), j.get("ask").clone())); return; }
    else if !j.str("new").is_empty() { work(Job::New(j.str("new").into())); }
    else if !j.str("got").is_empty() {
        let p = std::path::PathBuf::from(j.str("got"));
        let dir = crate::care::phone::folder();
        if p.parent() != Some(dir.as_path()) { return; }
        let who = j.str("phone").to_string();
        sh(|s| s.says.push((format!("{FROM} {who}").trim().to_string(), p.file_name().unwrap_or_default().to_string_lossy().to_string(), format!("files:{}", dir.display()))));
    }
    poke();
}

// ------------------------------------------------------------------ подключение и отвязка: только из окна

fn new_code() {
    let (Some(id), Some(secret)) = (crypt::random::<16>(), crypt::random::<16>()) else { return };
    let Some(port) = sh(|s| s.port) else { return };
    let Some(ip) = crate::care::phone::lan() else { sh(|s| s.fail = Some("Компьютер не подключён к домашней сети".into())); return };
    let Some(q) = qr::make(&format!("MIMI1/{ip}:{port}/{}/{}", crypt::b64(&id), crypt::b64(&secret))) else { return };
    tell(obj! { "do" => "code", "id" => crypt::b64(&id), "secret" => crypt::b64(&secret) });
    sh(|s| { s.fail = None; s.code = Some((q, Instant::now() + server::PAIR_LIFE)); });
}
fn drop_code() { let had = sh(|s| { let h = s.code.take().is_some() | s.pair.take().is_some(); h }); if had { tell(obj! { "do" => "uncode" }); } }

/// человек сверил числа и согласился: именно на тот телефон, который был на экране
fn accept(wait: u64) -> Result<(), String> {
    let Some(p) = sh(|s| s.pair.take_if(|p| p.wait == wait)) else { return Ok(()) };
    let (Some(id), Some(key)) = (crypt::random::<16>(), crypt::random::<32>()) else { return Err("Windows не дала случайных чисел".into()) };
    let t = local_time();
    let new = store::Phone { id: crypt::b64(&id), name: p.name, key, sign: p.sign, since: format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear) };
    let all = sh(|s| { let mut v = s.phones.clone(); v.push(new.clone()); v });
    if all.len() > server::PHONES { tell(obj! { "do" => "uncode" }); return Err(format!("Телефонов уже {}: отвяжи лишний", server::PHONES)); }
    if !store::save(&all) { tell(obj! { "do" => "uncode" }); return Err("Не получилось сохранить ключ телефона".into()); }
    sh(|s| { s.phones = all.clone(); s.fresh = Some((p.wait, new.id.clone())); });
    // сначала список: телефон переподключится сразу, как получит ключ
    tell(list(&all));
    tell(obj! { "do" => "paired", "wait" => p.wait, "msg" => obj! { "id" => &new.id, "key" => crypt::b64(&new.key), "pc" => std::env::var("COMPUTERNAME").unwrap_or_default() } });
    Ok(())
}
fn unlink(id: &str) {
    let all = sh(|s| { s.phones.retain(|p| p.id != id); s.sent.remove(id); s.phones.clone() });
    // сначала оборвать связь, потом стереть ключ
    if !tell(list(&all)) { sh(|s| if let Some(p) = &s.stop { p.now(); }); } // не услышал — перезапустится уже с новым списком
    if !store::save(&all) { sh(|s| s.fail = Some("Не получилось стереть ключ телефона".into())); }
}

/// файлы для телефона, выбранные на компьютере
pub fn give(path: &str) {
    // только диск с буквой: сетевой адрес заставил бы Windows входить на чужой компьютер
    let b = path.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" { return; }
    tell(obj! { "do" => "offer", "paths" => vec![J::from(path)] });
}

// ------------------------------------------------------------------ на телефон

/// уведомление Mimi (поток оболочки)
pub fn note(title: &str, body: &str) {
    // о файлах, которые телефон прислал сам, он и так знает
    if !sh(|s| s.on) || !store::wants("Notes") || title.starts_with(FROM) || title.starts_with(cmd::FROM) { return; }
    let cut = |t: &str, n: usize| t.chars().take(n).collect::<String>();
    let t = local_time();
    sh(|s| {
        s.next += 1;
        let m = obj! { "ev" => "note", "no" => s.next, "title" => cut(title, 120), "body" => cut(body, 600), "time" => format!("{:02}:{:02}", t.wHour, t.wMinute) };
        for id in s.online.clone() { s.sent.insert(id, s.next); }
        if let Some(t) = &s.tx { let _ = t.try_send(obj! { "do" => "send", "to" => "", "msg" => m.clone() }); }
        s.notes.push_back((s.next, m));
        if s.notes.len() > 20 { s.notes.pop_front(); }
    });
}
/// вопросы Guard изменились: появился новый или на него уже ответили
pub fn guard_changed() { if sh(|s| s.on) { work(Job::Guard); } }

enum Job { Ask(String, J), New(String), Guard }
static JOBS: OnceLock<SyncSender<Job>> = OnceLock::new();

/// просьбы выполняет один поток по очереди; переполнена очередь — просьба пропадёт, телефон повторит
fn work(j: Job) {
    let tx = JOBS.get_or_init(|| {
        let (tx, rx) = sync_channel::<Job>(64);
        std::thread::spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
            let mut d = Desk::new();
            let mut at = Instant::now();
            loop {
                d.watch.retain(|_, t| t.elapsed() < Duration::from_secs(30));
                let j = if d.watch.is_empty() { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { rx.recv_timeout((at + Duration::from_secs(2)).saturating_duration_since(Instant::now())) };
                match j {
                    // телефон могли отвязать, пока просьба шла
                    Ok(Job::Ask(from, _) | Job::New(from)) if !sh(|s| s.phones.iter().any(|p| p.id == from)) => { d.watch.remove(&from); }
                    Ok(Job::Ask(from, a)) => if let Some(mut r) = d.answer(&from, &a) { r.set("re", a.get("n").clone()); send(&from, r); },
                    Ok(Job::New(id)) => {
                        let m = d.questions();
                        send(&id, m);
                        let (left, last) = sh(|s| { let last = s.sent.get(&id).copied(); let v: Vec<J> = s.notes.iter().filter(|n| last.is_some_and(|l| n.0 > l)).map(|n| n.1.clone()).collect(); let now = s.next; s.sent.insert(id.clone(), now); (v, last) });
                        if last.is_some() && store::wants("Notes") { for n in left { send(&id, n); } }
                    }
                    Ok(Job::Guard) => { let m = d.questions(); send("", m); }
                    Err(RecvTimeoutError::Timeout) => { at = Instant::now(); let m = d.state(); for id in d.watch.keys() { send(id, m.clone()); } }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        tx
    });
    let _ = tx.try_send(j);
}

// ------------------------------------------------------------------ просьбы телефона

struct App { exe: String, wins: Vec<isize>, stop: Vec<rules::Id> }

/// вопрос Guard, каким его видит телефон. ask — случайное число: ответ на старый вопрос к новому не подойдёт
struct Quest { ask: crypt::Key, face: String, acts: Vec<(&'static str, &'static str, bool)> }

struct Desk { watch: HashMap<String, Instant>, meter: stats::Meter, disk: Option<Idle>, sampler: procs::Sampler, sampled: Option<Instant>, apps: HashMap<u64, App>, quests: HashMap<u64, Quest>, icons: HashMap<String, String>, /** числа, которыми телефоны подпишут команды */ cmds: HashMap<String, (crypt::Key, Instant)> }

fn yes() -> J { obj! { "ok" => true } }
fn no(e: &str) -> J { obj! { "err" => e } }

/// ответы на вопрос и нужна ли для них разблокировка телефона: всё, после чего программа продолжит работать, требует её
fn acts(c: &Case) -> Vec<(&'static str, &'static str, bool)> {
    if c.only_entry() { return vec![("undo", "Отменить", false), ("allow", "Разрешить", true)]; }
    let mut v = vec![if c.can_jail() { ("jail", "В карантин", false) } else if (c.shared() || c.nameless()) && c.frozen.is_empty() { ("kill", "Понятно", false) } else { ("kill", "Остановить", false) }];
    if c.autostart() { v.push(("undo", "Без автозапуска", !c.frozen.is_empty())); } else if c.can_jail() { v.push(("kill", "Остановить", false)); }
    if !c.nameless() || c.autostart() { v.push(("allow", "Разрешить", true)); }
    v
}
/// то, что человек прочтёт на телефоне. Подпись считается и от этих слов: подменить их по дороге нельзя
fn face(c: &Case) -> (String, String, String) {
    let t = c.text();
    let mut i = t.chars();
    let now = match &c.why { g::Why::Start { now, .. } if c.nameless() => now.clone(), _ if c.nameless() => String::new(), _ => c.exe.clone() };
    (c.name(), format!("{}{}.", i.next().map(|a| a.to_uppercase().to_string()).unwrap_or_default(), i.as_str()), now.chars().take(400).collect())
}
fn signed_data(ask: &crypt::Key, v: &str, face: &str) -> Option<Vec<u8>> { Some([&b"mimi allow 1"[..], ask, &crypt::sha256(&[v.as_bytes(), b"\n", face.as_bytes()])?].concat()) }

impl Desk {
    fn new() -> Desk { Desk { watch: HashMap::new(), meter: stats::Meter::new(), disk: None, sampler: procs::Sampler::new(), sampled: None, apps: HashMap::new(), quests: HashMap::new(), icons: HashMap::new(), cmds: HashMap::new() } }

    fn answer(&mut self, from: &str, a: &J) -> Option<J> {
        Some(match a.str("op") {
            "watch" => {
                if a.flag("on") == Some(false) { self.watch.remove(from); return Some(yes()); }
                if self.watch.len() < server::PHONES { self.watch.insert(from.into(), Instant::now()); }
                let mut m = self.state();
                m.set("ok", J::Bool(true));
                m
            }
            "vol" => match a.f64("v").filter(|v| (0.0..=100.0).contains(v)) { Some(v) => { audio::set(v as f32 / 100.0); yes() } None => no("Не понимаю") },
            "mute" => match a.flag("on") { Some(m) => { audio::set_mute(m); yes() } None => no("Не понимаю") },
            "media" => { media::send(match a.str("do") { "toggle" => media::Cmd::Toggle, "next" => media::Cmd::Next, "prev" => media::Cmd::Prev, _ => return Some(no("Не понимаю")) }); yes() }
            "cover" => match media::art().filter(|(k, png)| k == a.str("key") && png.len() < 190_000) { Some((k, png)) => obj! { "ok" => true, "key" => k, "png" => crypt::b64(&png) }, None => no("Обложки нет") },
            "power" => {
                let f: fn() = match a.str("do") { "lock" => power::lock, "sleep" => power::sleep, "off" => power::shutdown, "restart" => power::restart, _ => return Some(no("Не понимаю")) };
                // ответ успевает уйти, пока связь ещё есть
                std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(700)); f(); });
                yes()
            }
            "apps" => obj! { "ok" => true, "list" => self.apps() },
            "icon" => match a.u64("id").and_then(|i| self.apps.get(&i)).map(|p| p.exe.clone()) { Some(e) => obj! { "ok" => true, "png" => self.icon(&e) }, None => no("Программа уже закрыта") },
            "stop" => self.stop(a),
            "guard" => return self.decide(from, a),
            "mode" => mode(a),
            "cmd_ask" => self.cmd_ask(from),
            "cmd" => self.cmd(from, a),
            "cmd_stop" => self.cmd_stop(from, a),
            _ => no("Не понимаю"),
        })
    }

    fn state(&mut self) -> J {
        self.meter.sample();
        let n = &self.meter.now;
        let (vol, mute) = audio::get().map_or((None, false), |(v, m)| (Some((v * 100.0).round()), m));
        let playing = focus::playing();
        let game = playing.then(full_screen).flatten().map(|e| focus::name(&e));
        let pct = |v: f32| (v.is_finite()).then_some(v.clamp(0.0, 100.0).round());
        let m = media::plain().map(|m| obj! { "title" => m.title, "artist" => m.artist, "on" => m.playing, "next" => m.next, "prev" => m.prev, "key" => media::art().map(|a| a.0) });
        let (free, total) = drive();
        obj! {
            "ev" => "state", "vol" => vol, "mute" => mute, "media" => m, "cpu" => pct(n.cpu), "gpu" => n.gpu.load.and_then(pct), "temp" => n.gpu.temp, "mem" => n.mem.0, "memAll" => n.mem.1,
            "disk" => self.disk.get_or_insert_with(Idle::new).busy().and_then(pct), "free" => free, "total" => total, "fps" => n.fps.filter(|_| playing).map(|f| f.fps.round()),
            "playing" => playing, "game" => game, "batt" => power::battery().map(|b| b.0 as u32), "charge" => power::battery().map(|b| b.1), "modes" => modes(), "cmd" => store::cmd()
        }
    }

    // -------------------------------------------------------------- программы

    /// процессы и нагрузка. Доля процессора считается между двумя замерами
    fn snap(&mut self) -> Vec<(rules::Proc, f32, u64)> {
        if !self.sampled.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) { self.sampler.sample(); std::thread::sleep(Duration::from_millis(400)); }
        self.sampled = Some(Instant::now());
        let (me, base) = (who(std::process::id()), focus::trust_level());
        self.sampler.sample().into_iter().map(|p| {
            let w = who(p.pid);
            // свои — того же человека, в том же сеансе и с правами не выше Проводника: без UAC высокие права у всех
            let ours = matches!((&w, &me), (Some(a), Some(b)) if a.0 == b.0 && a.1 == b.1 && a.2 <= base);
            (rules::Proc { id: (p.pid, w.map_or(0, |w| w.3)), ppid: p.ppid, exe: if p.path.is_empty() { p.name } else { p.path }, ours, cmd: String::new() }, p.cpu, p.mem)
        }).collect()
    }

    fn apps(&mut self) -> Vec<J> {
        let snap = self.snap();
        let all: Vec<rules::Proc> = snap.iter().map(|p| p.0.clone()).collect();
        let win = windir().to_string_lossy().to_string();
        let mut by: Vec<(String, Vec<wins::Win>)> = Vec::new();
        for w in wins::list() {
            let store = w.exe.to_lowercase().ends_with(r"\applicationframehost.exe");
            let k = if store { w.key.clone() } else { rules::key(&w.exe) };
            match by.iter_mut().find(|b| b.0 == k) { Some(b) => b.1.push(w), None => by.push((k, vec![w])) }
        }
        self.apps.clear();
        let mut out = Vec::new();
        for (k, ws) in by.into_iter().take(60) {
            let exe = ws[0].exe.clone();
            let store = k.starts_with("uwp:");
            let own = |p: &&rules::Proc| p.exe.eq_ignore_ascii_case(&exe);
            let why = if store { None } else if !rules::path_ok(&exe) { Some(Keep::System) } else { match all.iter().find(own) { Some(p) => rules::keep(p, &[], &all, &win), None => Some(Keep::System) } };
            // окна Windows и самой Mimi в списке не нужны
            if matches!(why, Some(Keep::System | Keep::Mimi)) { continue; }
            // лаунчер закрыть можно: здесь это решает человек, а не «Только игра»
            let locked = match why { Some(Keep::AntiCheat) => Some("Античит: трогать нельзя"), Some(Keep::Foreign) => Some("Запущена с правами администратора"), _ => None };
            let part: Vec<&rules::Proc> = if store { Vec::new() } else { rules::group(&exe, &all) };
            let (mut cpu, mut mem, mut stop) = (0.0, 0, Vec::new());
            for p in part {
                if let Some(s) = snap.iter().find(|s| s.0.id == p.id) { cpu += s.1; mem += s.2; }
                if locked.is_none() && matches!(rules::keep(p, &[], &all, &win), None | Some(Keep::Launcher)) && p.ours && p.id.1 != 0 { stop.push(p.id); }
            }
            let id = u64::from_be_bytes(crypt::random::<8>().unwrap_or_default()) >> 12;
            let name = if store { ws[0].title.clone() } else { focus::name(&exe) };
            out.push(obj! { "id" => id, "name" => name, "title" => ws[0].title.chars().take(120).collect::<String>(), "wins" => ws.len() as u32, "cpu" => cpu.round(), "mem" => mem, "kill" => !stop.is_empty(), "lock" => locked, "key" => crypt::sha256(&[k.as_bytes()]).map(|h| crypt::b64(&h[..9])) });
            if locked.is_none() { self.apps.insert(id, App { exe, wins: ws.iter().map(|w| w.hwnd).collect(), stop }); }
        }
        out
    }

    /// номера действуют только для последнего показанного списка, а процесс должен быть тем же самым, а не новым с тем же номером
    fn stop(&mut self, a: &J) -> J {
        let Some(p) = a.u64("id").and_then(|i| self.apps.get(&i)) else { return no("Список устарел, обнови его") };
        if a.flag("hard") != Some(true) {
            let now: Vec<isize> = wins::list().into_iter().filter(|w| w.exe.eq_ignore_ascii_case(&p.exe) && p.wins.contains(&w.hwnd)).map(|w| w.hwnd).collect();
            if now.is_empty() { return no("Программа уже закрыта"); }
            now.into_iter().for_each(wins::close);
            return yes();
        }
        if p.stop.is_empty() { return no("Эту программу можно только закрыть"); }
        let (mut hit, mut left) = (0, 0);
        for id in &p.stop { match finish(*id) { Some(true) => hit += 1, Some(false) => left += 1, None => {} } }
        if left > 0 { no("Windows не дала остановить программу") } else if hit == 0 { no("Программа уже закрыта") } else { yes() }
    }

    fn icon(&mut self, exe: &str) -> String {
        if self.icons.len() > 100 { self.icons.clear(); }
        self.icons.entry(exe.to_lowercase()).or_insert_with(|| crate::icons::shell_image(exe, 64, false).and_then(|r| media::png(&r)).filter(|p| p.len() < 60_000).map(|p| crypt::b64(&p)).unwrap_or_default()).clone()
    }

    // -------------------------------------------------------------- Guard

    fn questions(&mut self) -> J {
        let cases = if store::wants("Guard") { g::cases() } else { Vec::new() };
        self.quests.retain(|id, _| cases.iter().any(|c| c.id == *id));
        let mut v = Vec::new();
        for c in cases.iter().take(20) {
            let (name, text, exe) = face(c);
            let (f, acts) = (format!("{name}\n{text}\n{exe}"), acts(c));
            // вопрос изменился — и число новое: согласие на прежние слова к новым не относится
            if !self.quests.get(&c.id).is_some_and(|q| q.face == f && q.acts == acts) {
                let Some(ask) = crypt::random() else { continue };
                self.quests.insert(c.id, Quest { ask, face: f, acts: acts.clone() });
            }
            let Some(q) = self.quests.get(&c.id) else { continue };
            v.push(obj! { "id" => c.id, "ask" => crypt::b64(&q.ask), "name" => name, "text" => text, "exe" => exe, "frozen" => !c.frozen.is_empty(), "acts" => acts.iter().map(|a| obj! { "v" => a.0, "t" => a.1, "sign" => a.2 }).collect::<Vec<_>>() });
        }
        obj! { "ev" => "guard", "list" => v }
    }

    fn decide(&mut self, from: &str, a: &J) -> Option<J> {
        // сверить со свежими вопросами, а не с теми, что были при отправке
        self.questions();
        let Some((id, q)) = a.u64("id").and_then(|i| self.quests.get(&i).map(|q| (i, q))) else { return Some(no("На этот вопрос уже ответили")) };
        let phone = sh(|s| s.phones.iter().find(|p| p.id == from).cloned());
        if let Err(e) = may(q, a, phone.as_ref().and_then(|p| p.sign)) { return Some(no(e)); }
        let v = match a.str("v") { "allow" => Verdict::Allow, "undo" => Verdict::Undo, "kill" => Verdict::Kill, _ => Verdict::Jail };
        let (from, n) = (from.to_string(), a.get("n").clone());
        self.quests.remove(&id);
        // карантин и остановка занимают время; остальные просьбы их не ждут
        std::thread::spawn(move || {
            let mut r = match g::decide(id, v) { Ok(()) => yes(), Err(e) => no(&e) };
            super::guard::poke();
            r.set("re", n);
            send(&from, r);
        });
        None
    }
}

/// можно ли принять такой ответ на вопрос Guard
fn may(q: &Quest, a: &J, key: Option<crypt::Point>) -> Result<(), &'static str> {
    if crypt::unb64n::<32>(a.str("ask")) != Some(q.ask) { return Err("Вопрос изменился: прочти его ещё раз"); }
    let Some(act) = q.acts.iter().find(|x| x.0 == a.str("v")) else { return Err("Так на этот вопрос не ответить") };
    if !act.2 { return Ok(()); }
    let Some(key) = key else { return Err("На телефоне не было блокировки экрана. Поставь её и подключи телефон заново") };
    let ok = signed_data(&q.ask, act.0, &q.face).is_some_and(|d| crypt::unb64(a.str("sig")).is_some_and(|s| crypt::signed(&key, &d, &s)));
    if ok { Ok(()) } else { Err("Телефон не подтвердил, что это ты") }
}

/// Режимы компьютера для телефона: «закрывать всё ради игры» и схемы питания. Телефон сам покажет то, что здесь перечислено, — по кнопке на каждый
/// `{ "id", "name", "on" }`, а нажатие вернётся в `mode` просьбой `{ "op": "mode", "id", "on" }`
fn modes() -> Vec<J> {
    use super::focus::profile::{general, Level};
    let mut v = vec![obj! { "id" => "hard", "name" => "Закрывать всё ради игры", "on" => general() == Level::Hard }];
    v.extend(crate::settings::sysopts::schemes().into_iter().take(12).map(|s| obj! { "id" => format!("power:{}", schemes::text(&s.guid)), "name" => format!("Питание: {}", s.name), "on" => s.active }));
    v
}
fn mode(a: &J) -> J {
    use super::focus::profile::{set_general, Level};
    let (id, on) = (a.str("id"), a.flag("on") == Some(true));
    if id == "hard" { set_general(if on { Level::Hard } else { Level::Off }); return yes(); }
    // включить можно только ту схему, что есть на компьютере; выключить нельзя — её сменяет другая
    let Some(g) = id.strip_prefix("power:").and_then(schemes::parse).filter(|g| crate::settings::sysopts::schemes().iter().any(|s| schemes::same(&s.guid, g))) else { return no("Такого режима на компьютере нет") };
    if !on || schemes::switch(&g, flag("KeepHz", true)) { yes() } else { no("Не получилось сменить схему питания") }
}

/// хозяин, сеанс, уровень прав и время запуска процесса
fn who(pid: u32) -> Option<(Vec<u8>, u32, u32, u64)> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return None; }
        let r = (|| { let mut s = u32::MAX; if windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(pid, &mut s) == 0 { return None; } let (sid, lvl) = spawn::who(h)?; Some((sid, s, lvl, born(h))) })();
        CloseHandle(h);
        r
    }
}
unsafe fn born(h: HANDLE) -> u64 {
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut c, mut e, mut k, mut u) = (z, z, z, z);
    if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) == 0 { 0 } else { (c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64 }
}
/// завершить именно этот процесс: время запуска сверяется по той же ручке. None — его уже нет
fn finish(id: rules::Id) -> Option<bool> {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, id.0);
        if h.is_null() { return if GetLastError() == ERROR_INVALID_PARAMETER { None } else { Some(false) }; }
        // дочерний процесс мог уже закрываться сам вслед за главным: это не отказ
        let r = (born(h) == id.1).then(|| TerminateProcess(h, 1) != 0 || WaitForSingleObject(h, 1000) == WAIT_OBJECT_0);
        CloseHandle(h);
        r
    }
}

/// программа, чьё окно занимает весь экран
fn full_screen() -> Option<String> {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let h = GetForegroundWindow();
        let (mut r, mut m): (RECT, MONITORINFO) = (std::mem::zeroed(), std::mem::zeroed());
        m.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if h.is_null() || GetWindowRect(h, &mut r) == 0 || GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) == 0 { return None; }
        let a = m.rcMonitor;
        if r.left > a.left || r.top > a.top || r.right < a.right || r.bottom < a.bottom { return None; }
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        procs::exe_path(pid).filter(|e| rules::file(e) != "mimi.exe" && rules::file(e) != "explorer.exe")
    }
}
/// свободно и всего на диске с Windows
fn drive() -> (Option<u64>, Option<u64>) {
    let (mut f, mut t) = (0u64, 0u64);
    let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide(&windir().to_string_lossy()).as_ptr(), &mut f, &mut t, std::ptr::null_mut()) } != 0;
    (ok.then_some(f), ok.then_some(t))
}

/// занятость дисков
struct Idle(isize, isize);
impl Idle {
    fn new() -> Idle {
        use windows_sys::Win32::System::Performance::*;
        let (mut q, mut c) = (0, 0);
        unsafe { if PdhOpenQueryW(std::ptr::null(), 0, &mut q) == 0 { PdhAddEnglishCounterW(q, wide(r"\PhysicalDisk(_Total)\% Idle Time").as_ptr(), 0, &mut c); PdhCollectQueryData(q); } }
        Idle(q, c)
    }
    fn busy(&self) -> Option<f32> {
        use windows_sys::Win32::System::Performance::*;
        unsafe {
            let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
            (self.1 != 0 && PdhCollectQueryData(self.0) == 0 && PdhGetFormattedCounterValue(self.1, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut v) == 0).then(|| 100.0 - v.Anonymous.doubleValue as f32)
        }
    }
}

// ------------------------------------------------------------------ окно

const W: f32 = 620.0;
const PAD: f32 = 28.0;
/// строки внизу ниже обычных: окно должно помещаться на экран высотой 768
const LOW: f32 = 56.0;
const ROW: f32 = 64.0;

/// view — то, что рисуется: снимок общего состояния
#[derive(Default)]
struct Win { on: bool, walled: bool, ready: bool, fail: Option<String>, phones: Vec<(String, String, String, bool)>, code: Option<(Vec<bool>, Instant)>, pair: Option<(u64, String, String, Instant)>, store: Option<Vec<bool>>, sure: Option<String>, notes: bool, guard: bool, far: bool, cmd: bool, no_admin: bool }

fn with_w<R>(f: impl FnOnce(&mut Win) -> R) -> Option<R> { host::with_view(WND.load(Ordering::SeqCst) as HWND, |v| f(unsafe { &mut *(v as *mut dyn View as *mut Win) })) }

pub fn open() {
    let h = WND.load(Ordering::SeqCst) as HWND;
    if h.is_null() { return; }
    with_w(|w| { w.sure = None; w.store = None; w.no_admin = !is_admin(); w.load(); });
    // код с экрана не должен попасть на снимок, в запись или трансляцию
    unsafe { SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE); }
    place(true);
    host::set_timer(h, 1, 500);
    host::show_enter(h, 0.2, -16.0);
}
fn close() { let h = WND.load(Ordering::SeqCst) as HWND; host::kill_timer(h, 1); host::hide(h); drop_code(); }

/// подогнать высоту под содержимое; окно сдвигается вверх, только если низ не помещается на экран
fn place(first: bool) {
    let h = WND.load(Ordering::SeqCst) as HWND;
    let Some(dp) = with_w(|w| w.height()) else { return };
    let s = host::dpi_scale(h);
    let m = primary_monitor();
    let (w, hh) = (((W + PAD * 2.0) * s) as i32, ((dp + PAD * 2.0) * s) as i32);
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(h, &mut r); }
    if first { host::place_entering(h, m.left + (m.right - m.left - w) / 2, m.top + ((m.bottom - m.top - hh) / 3).max(0), w, hh); } else if r.bottom - r.top != hh { unsafe { SetWindowPos(h, std::ptr::null_mut(), r.left, r.top.min(m.bottom - hh).max(m.top - (PAD * s) as i32), w, hh, SWP_NOACTIVATE | SWP_NOZORDER); } }
    host::redraw(h);
}

/// поток оболочки: разобрать, что пришло от сервера
fn refresh() {
    for (t, b, a) in sh(|s| std::mem::take(&mut s.says)) { super::notify::push(&t, &b, &a, None); }
    let h = WND.load(Ordering::SeqCst) as HWND;
    with_w(|w| w.load());
    if host::visible(h) { place(false); }
}

impl Win {
    fn load(&mut self) {
        sh(|s| {
            self.on = s.on;
            self.ready = s.port.is_some();
            self.fail = s.fail.clone();
            self.phones = s.phones.iter().map(|p| (p.id.clone(), p.name.clone(), p.since.clone(), s.online.contains(&p.id))).collect();
            self.code = s.code.clone();
            self.pair = s.pair.as_ref().map(|p| (p.wait, p.name.clone(), p.code.clone(), p.born));
            self.walled = s.walled;
        });
        self.notes = store::wants("Notes");
        self.guard = store::wants("Guard");
        self.far = store::far();
        self.cmd = store::cmd();
    }
    fn height(&self) -> f32 {
        if self.pair.is_some() { return 330.0; }
        if !self.on { return 360.0; }
        let top = if self.wide() { 252.0 } else { ROW + 20.0 + 32.0 + ROW * self.phones.len() as f32 };
        96.0 + ROW + 20.0 + top + 20.0 + LOW * 4.0 + 24.0
    }
    /// большая карточка с кодом; когда телефон уже есть, вместо неё строка и список: вместе они не помещаются на невысокий экран
    fn wide(&self) -> bool { self.phones.is_empty() || self.store.is_some() || self.code.as_ref().is_some_and(|c| c.1 > Instant::now()) }
}

/// код всегда чёрный на белом: иначе часть камер его не читает
fn draw_code(ui: &mut Ui, code: &[bool], x: f32, y: f32, q: f32) {
    let cell = q / (qr::SIDE + 8) as f32;
    ui.c.rrect(x, y, q, q, 14.0, Rgba::rgb(255, 255, 255));
    let s = ui.c.s;
    let snap = |v: f32| (v * s).round() / s;
    for (i, _) in code.iter().enumerate().filter(|(_, b)| **b) {
        let (cx, cy) = ((i % qr::SIDE + 4) as f32, (i / qr::SIDE + 4) as f32);
        let (x0, y0, x1, y1) = (snap(x + cx * cell), snap(y + cy * cell), snap(x + (cx + 1.0) * cell), snap(y + (cy + 1.0) * cell));
        ui.c.rect(x0, y0, x1 - x0, y1 - y0, Rgba::rgb(0, 0, 0));
    }
}

impl View for Win {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(close); }
    fn activated(&mut self, _hwnd: HWND, active: bool) { if active { host::later(super::guard::raise); } }
    fn timer(&mut self, _hwnd: HWND, _id: usize) -> bool { host::later(refresh); false }
    fn message(&mut self, _hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg != MSG { return None; }
        host::later(refresh);
        Some(0)
    }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        let (x, y, h) = (PAD, PAD, self.height());
        ui.c.shadow(x, y, W, h, 26.0, 18.0, p.shadow, if p.dark { 150 } else { 70 });
        ui.c.rrect(x, y, W, h, 26.0, p.bg);
        ui.c.rrect_stroke(x + 0.5, y + 0.5, W - 1.0, h - 1.0, 26.0, 1.0, if p.dark { Rgba(255, 255, 255, 20) } else { Rgba(74, 47, 40, 24) });
        ui.caption(x, y, W - 60.0, 76.0);
        if icon_button(ui, x + W - 52.0, y + 18.0, 34.0, Ic::Close, p.muted) || ui.key(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE) { host::later(close); }
        let (ix, iw) = (x + 24.0, W - 48.0);

        // новый телефон просит подключиться
        if let Some((wait, name, code, born)) = self.pair.clone() {
            ui.c.text_fit(F::Extra, 22.0, ix, y + 48.0, iw - 50.0, p.ink, &format!("Подключить «{name}»?"));
            for (i, l) in ui.c.wrap(F::Medium, 14.5, "Телефон сможет управлять громкостью, питанием и программами, забирать текст из буфера обмена и отвечать на вопросы Guard. Подключай только свой.", iw).iter().take(3).enumerate() { ui.c.text(F::Medium, 14.5, ix, y + 80.0 + i as f32 * 21.0, p.muted, l); }
            group(ui, ix, y + 136.0, iw, 96.0);
            let w = ui.c.text_width(F::Extra, 40.0, &code);
            ui.c.text(F::Extra, 40.0, ix + (iw - w) / 2.0, y + 184.0, p.ink, &code);
            let t = "На телефоне должно быть то же число";
            let w = ui.c.text_width(F::Medium, 13.5, t);
            ui.c.text(F::Medium, 13.5, ix + (iw - w) / 2.0, y + 214.0, p.muted, t);
            // вопрос появляется сам: щелчок, сделанный раньше него, согласием не считаем
            let ready = born.elapsed() > Duration::from_millis(700);
            let bw = (iw - 12.0) / 2.0;
            if button(ui, ix, y + h - 66.0, bw, 42.0, "Числа совпали, подключить", Btn::Primary) && ready {
                std::thread::spawn(move || { if let Err(e) = accept(wait) { sh(|s| s.fail = Some(e)); } poke(); });
                self.pair = None;
            }
            if button(ui, ix + bw + 12.0, y + h - 66.0, bw, 42.0, "Отмена", Btn::Soft) { drop_code(); host::later(refresh); }
            ui.animate_slow();
            return;
        }

        ui.c.text(F::Extra, 22.0, ix, y + 42.0, p.ink, "Mimi на телефоне");
        ui.c.text_fit(F::Medium, 14.0, ix, y + 66.0, iw - 60.0, p.muted, if self.far { "Дома связь идёт по твоей сети, вне дома — через интернет." } else { "Работает дома, по твоей сети, без чужих серверов." });
        let mut ty = y + 88.0;
        group(ui, ix, ty, iw, ROW);
        let state = match (&self.fail, self.on, self.ready) { (_, false, _) if self.no_admin => "Нужны права администратора: войди под своей учётной записью", (Some(e), ..) => e.as_str(), (_, false, _) => "Сейчас выключена: компьютер телефонам не отвечает", (_, _, false) => "Включаю…", _ if self.walled => "Включена, но брандмауэр может не пустить телефон", _ => "Включена" };
        row_text(ui, ix, ty, iw, ROW, "Связь с телефоном", state, 90.0);
        if toggle(ui, ix + iw - 72.0, ty + 18.0, self.on) {
            let v = !self.on;
            if store::set_on(v) { if !v { drop_code(); } sync(); } else { self.no_admin = true; sh(|s| s.fail = Some("Не получилось сохранить настройку".into())); }
            host::later(refresh);
        }
        ty += ROW + 20.0;
        if !self.on {
            let img = art::get(Pose::Hello);
            let k = 160.0 / img.h() as f32;
            ui.c.image(&img, ix + 14.0, ty - 2.0, img.w() as f32 * k, 160.0, 1.0);
            for (i, t) in ["Пульт: громкость, музыка, сон и выключение", "Общий буфер обмена и файлы в обе стороны", "Вопросы Guard: остановишь программу издалека", "Уведомления Mimi и список открытых программ"].iter().enumerate() {
                icon(ui.c, Ic::Check, ix + 110.0, ty + 14.0 + i as f32 * 34.0, 18.0, p.accent);
                ui.c.text_fit(F::Semi, 15.0, ix + 138.0, ty + 28.0 + i as f32 * 34.0, iw - 150.0, p.ink, t);
            }
            return;
        }

        if self.wide() {
        // код: приложение или подключение
        group(ui, ix, ty, iw, 252.0);
        let (q, tx, tw) = (212.0, ix + 256.0, iw - 276.0);
        let show_app = self.store.is_some();
        let live = self.code.as_ref().filter(|c| c.1 > Instant::now()).cloned();
        if let Some(c) = self.store.as_ref().or(live.as_ref().map(|c| &c.0)) { draw_code(ui, c, ix + 20.0, ty + 20.0, q); }
        else {
            ui.c.rrect(ix + 20.0, ty + 20.0, q, q, 14.0, p.chip);
            let img = art::get(if self.code.is_some() { Pose::Oops } else { Pose::Happy });
            let k = 160.0 / img.h() as f32;
            ui.c.image(&img, ix + 20.0 + (q - img.w() as f32 * k) / 2.0, ty + 46.0, img.w() as f32 * k, 160.0, 1.0);
        }
        let (t, d) = if show_app { ("Приложение для Android", "Наведи камеру на код и скачай файл MimiPhone. Телефон спросит, можно ли ставить приложения из браузера: разреши.") }
            else if live.is_some() { ("Наведи приложение на код", "Открой Mimi на телефоне и нажми «Подключить». Код действует две минуты и только один раз.") }
            else if self.code.is_some() { ("Код устарел", "Покажи новый: старый больше не действует.") }
            else { ("Подключи телефон", "Телефон должен быть в той же сети, что и компьютер. После подключения связь можно включить и вне дома: переключатель внизу.") };
        ui.c.text_fit(F::Extra, 17.0, tx, ty + 44.0, tw, p.ink, t);
        for (i, l) in ui.c.wrap(F::Medium, 13.5, d, tw).iter().take(6).enumerate() { ui.c.text(F::Medium, 13.5, tx, ty + 70.0 + i as f32 * 19.5, p.muted, l); }
        if button(ui, tx, ty + 150.0 + 36.0, tw, 38.0, if show_app { "Назад" } else { "Где взять приложение" }, Btn::Soft) { self.store = if show_app { None } else { qr::make(SITE) }; host::later(refresh); }
        if !show_app && live.is_none() && self.ready && self.phones.len() < server::PHONES && button(ui, tx, ty + 142.0 + 36.0 - 38.0, tw, 38.0, if self.code.is_some() { "Новый код" } else { "Показать код" }, Btn::Primary) { new_code(); host::later(refresh); }
        if let Some((_, end)) = live.filter(|_| !show_app) {
            let left = end.saturating_duration_since(Instant::now()).as_secs();
            ui.c.text(F::Semi, 14.0, tx, ty + 168.0, p.muted, &format!("Осталось {}:{:02}", left / 60, left % 60));
        }
        ty += 272.0;
        } else {
            group(ui, ix, ty, iw, ROW);
            row_text(ui, ix, ty, iw, ROW, "Ещё телефон", "Подключается по коду с экрана", 300.0);
            if button(ui, ix + iw - 300.0, ty + 13.0, 134.0, 38.0, "Приложение", Btn::Soft) { self.store = qr::make(SITE); host::later(refresh); }
            if self.ready && self.phones.len() < server::PHONES && button(ui, ix + iw - 154.0, ty + 13.0, 134.0, 38.0, "Показать код", Btn::Primary) { new_code(); host::later(refresh); }
            ty += ROW + 20.0;
            ty = group_title(ui, ix, ty, "Подключённые телефоны");
            group(ui, ix, ty, iw, ROW * self.phones.len() as f32);
            for (i, (id, name, since, on)) in self.phones.clone().iter().enumerate() {
                let ry = ty + i as f32 * ROW;
                if i > 0 { hairline(ui, ix, ry, iw); }
                let sure = self.sure.as_deref() == Some(id);
                row_text(ui, ix, ry, iw, ROW, name, &if sure { "Телефон потеряет доступ, подключать его придётся заново".to_string() } else if *on { "На связи".to_string() } else { format!("Не на связи, подключён {since}") }, 170.0);
                if button(ui, ix + iw - 154.0, ry + 13.0, 134.0, 38.0, if sure { "Да, отвязать" } else { "Отвязать" }, if sure { Btn::Danger } else { Btn::Outline }) {
                    if sure { self.sure = None; let id = id.clone(); std::thread::spawn(move || { unlink(&id); poke(); }); } else { self.sure = Some(id.clone()); }
                }
            }
            ty += ROW * self.phones.len() as f32 + 20.0;
        }
        group(ui, ix, ty, iw, LOW * 4.0);
        row_text(ui, ix, ty, iw, LOW, "Связь вне дома", "Через сервер-посредник: он видит только зашифрованные данные", 90.0);
        if toggle(ui, ix + iw - 72.0, ty + 14.0, self.far) {
            let v = !self.far;
            if store::set_far(v) { self.far = v; tell(obj! { "do" => "far", "on" => v }); } else { sh(|s| s.fail = Some("Не получилось сохранить настройку".into())); }
        }
        ty += LOW;
        hairline(ui, ix, ty, iw);
        row_text(ui, ix, ty, iw, LOW, "Команды с телефона", "Каждая — после отпечатка или PIN, без прав администратора", 90.0);
        if toggle(ui, ix + iw - 72.0, ty + 14.0, self.cmd) { if store::set_cmd(!self.cmd) { self.cmd = !self.cmd; } else { sh(|s| s.fail = Some("Не получилось сохранить настройку".into())); } }
        ty += LOW;
        hairline(ui, ix, ty, iw);
        row_text(ui, ix, ty, iw, LOW, "Вопросы Guard", "Телефон покажет, что остановил Guard, и передаст твой ответ", 90.0);
        if toggle(ui, ix + iw - 72.0, ty + 14.0, self.guard) { self.guard = !self.guard; store::set_wants("Guard", self.guard); guard_changed(); }
        hairline(ui, ix, ty + LOW, iw);
        row_text(ui, ix, ty + LOW, iw, LOW, "Уведомления Mimi", "Готовые файлы, таймеры, напоминания", 90.0);
        if toggle(ui, ix + iw - 72.0, ty + LOW + 14.0, self.notes) { self.notes = !self.notes; store::set_wants("Notes", self.notes); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::guard::{Loot, Pid, Why};

    fn case() -> Case { Case { id: 7, exe: r"C:\Users\Mimi\Downloads\setup_free.exe".into(), why: Why::Loot(Loot::Browser), frozen: vec![Pid { id: 1, born: 1 }] } }
    fn quest(acts: Vec<(&'static str, &'static str, bool)>) -> Quest { Quest { ask: [7; 32], face: "a\nb\nc".into(), acts } }

    #[test]
    fn resuming_needs_unlock() {
        let a = acts(&case());
        assert_eq!(a.iter().map(|x| (x.0, x.2)).collect::<Vec<_>>(), [("kill", false), ("allow", true)]);
        // настоящий телефон считает ту же подпись: пример из vectors.txt
        let t = include_str!("../../../phone/vectors.txt");
        let get = |k: &str| { let l = t.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap(); (0..l.len() / 2).map(|i| u8::from_str_radix(&l[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<u8>>() };
        let key: crypt::Point = get("sign_open").try_into().unwrap();
        let q = Quest { ask: get("allow_ask").try_into().unwrap(), face: String::from_utf8(get("allow_face")).unwrap(), acts: a };
        assert_eq!(signed_data(&q.ask, "allow", &q.face).unwrap(), get("sign_data"));
        let ans = |v: &str, ask: &[u8], sig: &[u8]| obj! { "v" => v, "ask" => crypt::b64(ask), "sig" => crypt::b64(sig) };
        let sig = get("sign");
        assert!(may(&q, &ans("allow", &q.ask, &sig), Some(key)).is_ok());
        assert!(may(&q, &ans("kill", &q.ask, &[]), None).is_ok());
        // без подписи, с чужим ключом, без ключа, на другой вопрос, с другими словами
        assert!(may(&q, &ans("allow", &q.ask, &[]), Some(key)).is_err());
        assert!(may(&q, &ans("allow", &q.ask, &sig), Some(crypt::Pair::new().unwrap().open)).is_err());
        assert!(may(&q, &ans("allow", &q.ask, &sig), None).is_err());
        assert!(may(&q, &ans("kill", &[1; 32], &[]), None).is_err());
        assert!(may(&Quest { face: "другая программа".into(), ..q }, &ans("allow", &get("allow_ask"), &sig), Some(key)).is_err());
        // чего в вопросе не было, тем и не ответить; подпись «разрешить» к «без автозапуска» не подходит
        assert!(may(&quest(vec![("kill", "", false)]), &ans("allow", &[7; 32], &sig), Some(key)).is_err());
    }

    #[test]
    fn bad_asks_do_nothing() {
        let mut d = Desk::new();
        for (op, k, v) in [("vol", "v", J::from("100")), ("vol", "v", J::from(1e9)), ("vol", "v", J::from(-1.0)), ("mute", "on", J::from("да")), ("media", "do", J::from("eject")), ("power", "do", J::from("format")), ("stop", "id", J::from(5u64)), ("icon", "id", J::from(5u64)), ("guard", "id", J::from(1u64)), ("mode", "id", J::from("x")), ("cmd", "text", J::from("dir")), ("cmd_ask", "text", J::from("dir")), ("cmd_stop", "ask", J::from("x")), ("cover", "key", J::from("..")), ("exec", "cmd", J::from("calc"))] {
            let mut a = obj! { "op" => op };
            a.set(k, v);
            assert!(!d.answer("x", &a).unwrap().str("err").is_empty(), "{op}");
        }
        // сетевые и относительные пути телефону не предлагаем (сервера в проверке нет, важно лишь не упасть)
        for p in [r"\\server\share\a", "a", "", r"C:x", "ы"] { give(p); }
    }

    /// процесс с тем же номером, но другим временем запуска не трогаем
    #[test]
    fn only_the_same_process() {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new(windir().join(r"System32\ping.exe")).args(["-n", "20", "127.0.0.1"]).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).spawn().unwrap();
        let (sid, _, level, t) = who(c.id()).unwrap();
        assert!(t > 0 && level >= 0x2000 && sid == who(std::process::id()).unwrap().0);
        assert_eq!(finish((c.id(), t + 1)), None);
        assert!(c.try_wait().unwrap().is_none());
        assert_eq!(finish((c.id(), t)), Some(true));
        c.wait().unwrap();
    }

    #[test]
    fn state_reads() {
        let mut d = Desk::new();
        let s = d.state();
        assert_eq!(s.str("ev"), "state");
        assert!(s.u64("memAll").unwrap() > 0 && s.u64("total").unwrap() > 0);
        assert!(s.to_string().len() < 4096);
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let ph = |n: &str, on| (n.to_string(), n.to_string(), "25.12.2026".to_string(), on);
        let code = qr::make("MIMI1/192.168.1.20:47115/AAAAAAAAAAAAAAAAAAAAAA/AAAAAAAAAAAAAAAAAAAAAA").unwrap();
        let base = || Win { on: true, ready: true, notes: true, guard: true, ..Default::default() };
        for (n, mut w) in [
            ("phone_off", Win::default()), ("phone_new", base()),
            ("phone_code", Win { code: Some((code.clone(), Instant::now() + Duration::from_secs(95))), phones: vec![ph("Galaxy S25+", true)], ..base() }),
            ("phone_old", Win { code: Some((code, Instant::now())), phones: vec![ph("Galaxy S25+", true), ph("Старый телефон", false)], sure: Some("Старый телефон".into()), ..base() }),
            ("phone_app", Win { store: qr::make(SITE), ..base() }),
            ("phone_ask", Win { pair: Some((1, "Galaxy S25+".into(), "482 913".into(), Instant::now())), ..base() }),
        ] {
            assert!(w.code.is_some() || !n.ends_with("code"));
            let h = w.height();
            for dark in [false, true] {
                host::set_dark(dark);
                host::snapshot(&mut w, W + PAD * 2.0, h + PAD * 2.0, 1.5, &format!("{dir}/{n}{}.png", if dark { "_dark" } else { "" }), true, None);
            }
            host::set_dark(false);
        }
    }

    /// у Проводника права обычной программы: и с UAC, и без него он «свой»
    #[test]
    fn ordinary_programs_are_ours() {
        let v = Desk::new().snap();
        if let Some(p) = v.iter().find(|p| rules::file(&p.0.exe) == "explorer.exe" && who(p.0.id.0).is_some_and(|w| w.0 == who(std::process::id()).unwrap().0)) { assert!(p.0.ours); }
    }

    /// что телефон увидит на этом компьютере; ничего не закрывает
    #[test]
    #[ignore]
    fn real_apps() { for a in Desk::new().apps() { println!("{} | остановить: {:?} | замок: {}", a.str("name"), a.flag("kill"), a.str("lock")); } }
}
