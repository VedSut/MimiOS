//! Сервер для телефона: принимает соединения из домашней сети и, если разрешено, через посредника (`far`). Живёт в отдельном процессе с обычными правами.

use super::crypt::{self, Key};
use super::json::J;
use super::wire::{self, Id, Link, Mode, Msg, Rx};
use crate::care::phone::{clean, free, room};
use crate::util::*;
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// порт поиска и первый из портов связи
pub const PORT: u16 = 47115;
pub const PORTS: u16 = 5;
pub const PHONES: usize = 4;
/// код с экрана живёт две минуты
pub const PAIR_LIFE: Duration = Duration::from_secs(120);
const PAIR_TRIES: u32 = 5;

/// соединений всего; из них ещё не представившихся
const CONNS: usize = 32;
const FRESH: usize = 8;
/// файлов одновременно с одного телефона
const FILES: usize = 4;
/// неудачных попыток с одного адреса, после которых он минуту не обслуживается
const FAILS: u32 = 20;
const JAIL: Duration = Duration::from_secs(60);
/// «адрес» телефона, который пришёл через посредника: неудачи считаются на каждый телефон и не мешают домашней сети
fn far_ip(id: &Id) -> IpAddr { IpAddr::V6((*id).into()) }
/// телефон напоминает о себе каждые четыре минуты; уснувший — реже
const QUIET: Duration = Duration::from_secs(25 * 60);
const CLIP_MAX: usize = 200_000;
const CHUNK: usize = 128 * 1024;

/// просьбы, которые передаются оболочке. Остального она не увидит
const FORWARD: [&str; 14] = ["watch", "vol", "mute", "media", "cover", "power", "apps", "icon", "stop", "guard", "mode", "cmd_ask", "cmd", "cmd_stop"];

#[derive(Clone)]
struct Phone { id: Id, name: String, key: Key }

struct Talk { phone: Id, /** через посредника */ far: bool, no: u64, q: SyncSender<J>, files: Arc<AtomicUsize>, sock: std::net::TcpStream }

struct Code { id: Id, key: Key, until: Instant, tries: u32 }

#[derive(Default)]
struct State { phones: Vec<Phone>, talks: Vec<Talk>, code: Option<Code>, /** ждут решения человека */ waits: HashMap<u64, SyncSender<Option<J>>>, offers: Vec<(u64, PathBuf)>, fails: HashMap<IpAddr, (u32, Instant)> }

pub struct Hub { /** проверка: пускать и с этого же компьютера */ own: bool, st: Mutex<State>, say: Box<dyn Fn(J) + Send + Sync>, next: AtomicU64, all: AtomicUsize, fresh: AtomicUsize, /** непредставившиеся через посредника: домашним местам не мешают */ fresh_far: AtomicUsize, dir: PathBuf, pc: String,
    /** посредник; пусто — настоящий */ relay: String, /** связь вне дома включена */ far: AtomicBool, /** номер списка телефонов: сменился — прежние линии к посреднику закрываются */ lines: AtomicU64 }

/// счётчик, который уменьшится сам, чем бы дело ни кончилось
struct Seat<'a>(&'a AtomicUsize);
impl<'a> Seat<'a> { fn take(c: &'a AtomicUsize, max: usize) -> Option<Seat<'a>> { if c.fetch_add(1, Ordering::SeqCst) >= max { c.fetch_sub(1, Ordering::SeqCst); None } else { Some(Seat(c)) } } }
impl Drop for Seat<'_> { fn drop(&mut self) { self.0.fetch_sub(1, Ordering::SeqCst); } }

pub fn id_of(s: &str) -> Option<Id> { crypt::unb64n(s) }

/// только своя сеть: домашние адреса и адреса частных VPN
fn near(ip: IpAddr) -> bool {
    match ip { IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local() || a.octets()[0] == 100 && a.octets()[1] & 0xC0 == 64, IpAddr::V6(_) => false }
}

/// адрес этого компьютера, на любом из его адаптеров: только свой адрес Windows даёт занять
fn ours(ip: IpAddr) -> bool { ip.is_loopback() || UdpSocket::bind((ip, 0)).is_ok() }

fn cut(s: &str, n: usize) -> String { s.chars().filter(|c| !c.is_control()).take(n).collect::<String>().trim().to_string() }

impl Hub {
    pub fn new(own: bool, dir: PathBuf, pc: String, relay: String, say: Box<dyn Fn(J) + Send + Sync>) -> Arc<Hub> {
        Arc::new(Hub { own, st: Mutex::default(), say, next: AtomicU64::new(1), all: AtomicUsize::new(0), fresh: AtomicUsize::new(0), fresh_far: AtomicUsize::new(0), dir, pc, relay, far: AtomicBool::new(false), lines: AtomicU64::new(0) })
    }
    fn st(&self) -> MutexGuard<'_, State> { self.st.lock().unwrap_or_else(|e| e.into_inner()) }

    /// приказ оболочки
    pub fn order(self: &Arc<Self>, o: &J) {
        match o.str("do") {
            "phones" => {
                let v: Vec<Phone> = o.arr("list").iter().filter_map(|p| Some(Phone { id: id_of(p.str("id"))?, name: p.str("name").into(), key: crypt::unb64n(p.str("key"))? })).take(PHONES).collect();
                let mut st = self.st();
                st.phones = v;
                let State { phones, talks, .. } = &mut *st;
                // отвязанный телефон узнаёт об этом и сразу теряет связь
                talks.retain(|t| { let keep = phones.iter().any(|p| p.id == t.phone); if !keep && (t.q.try_send(obj! { "ev" => "unlinked" }).is_err() || t.q.try_send(J::Null).is_err()) { let _ = t.sock.shutdown(std::net::Shutdown::Both); } keep });
                drop(st);
                self.online();
                self.reach_out();
            }
            "far" => {
                let on = o.flag("on") == Some(true);
                if self.far.swap(on, Ordering::SeqCst) == on { return; }
                self.reach_out();
                self.send(None, &obj! { "ev" => "far", "on" => on });
                // выключили — и уже идущие разговоры через посредника заканчиваются: телефон мог быть в чужих руках
                if !on { self.st().talks.retain(|t| { if t.far && t.q.try_send(J::Null).is_err() { let _ = t.sock.shutdown(std::net::Shutdown::Both); } !t.far }); self.online(); }
            }
            "code" => {
                let (Some(id), Some(s)) = (id_of(o.str("id")), crypt::unb64n::<16>(o.str("secret"))) else { return };
                self.st().code = wire::pair_key(&s).map(|key| Code { id, key, until: Instant::now() + PAIR_LIFE, tries: 0 });
            }
            "uncode" => { let mut st = self.st(); st.code = None; for (_, w) in st.waits.drain() { let _ = w.try_send(None); } }
            "paired" => if let Some(w) = o.u64("wait").and_then(|n| self.st().waits.remove(&n)) { let m = o.get("msg"); let _ = w.try_send((*m != J::Null).then(|| m.clone())); },
            "send" => { let to = o.str("to"); let id = id_of(to); if to.is_empty() || id.is_some() { self.send(id, o.get("msg")); } }
            "offer" => {
                let v: Vec<PathBuf> = o.arr("paths").iter().filter_map(|p| if let J::Str(s) = p { Some(PathBuf::from(s)) } else { None }).filter(|p| p.is_absolute() && p.is_file()).collect();
                {
                    let mut st = self.st();
                    if o.flag("reset") == Some(true) { st.offers.clear(); }
                    for p in v { if st.offers.len() < 200 && !st.offers.iter().any(|x| x.1 == p) { let n = self.next.fetch_add(1, Ordering::SeqCst); st.offers.push((n, p)); } }
                }
                let m = self.files();
                self.send(None, &m);
            }
            _ => {}
        }
    }

    fn files(&self) -> J {
        let v: Vec<(u64, PathBuf)> = self.st().offers.clone();
        let l: Vec<J> = v.iter().filter_map(|(n, p)| Some(obj! { "id" => *n, "name" => p.file_name()?.to_string_lossy().to_string(), "size" => p.metadata().ok()?.len() })).collect();
        obj! { "ev" => "files", "list" => l }
    }

    /// None — всем телефонам. Тот, кто не успевает читать, теряет связь, а не держит остальных
    fn send(&self, to: Option<Id>, m: &J) {
        if !matches!(m, J::Obj(_)) { return; }
        self.st().talks.retain(|t| { if to.is_some_and(|i| i != t.phone) || t.q.try_send(m.clone()).is_ok() { return true; } let _ = t.sock.shutdown(std::net::Shutdown::Both); false });
    }

    fn online(&self) {
        let mut v: Vec<J> = Vec::new();
        for t in &self.st().talks { let i = J::Str(crypt::b64(&t.phone)); if !v.contains(&i) { v.push(i); } }
        (self.say)(obj! { "online" => v });
    }

    fn failed(&self, ip: IpAddr) {
        let mut st = self.st();
        st.fails.retain(|_, f| f.1.elapsed() < JAIL);
        if st.fails.len() < 256 || st.fails.contains_key(&ip) { let f = st.fails.entry(ip).or_insert((0, Instant::now())); f.0 += 1; f.1 = Instant::now(); }
    }
    fn jailed(&self, ip: IpAddr) -> bool { self.st().fails.get(&ip).is_some_and(|f| f.0 >= FAILS && f.1.elapsed() < JAIL) }

    fn find(&self, mode: Mode, id: &Id) -> Option<Key> {
        let mut st = self.st();
        match mode {
            Mode::Link => st.phones.iter().find(|p| p.id == *id).map(|p| p.key),
            Mode::Pair => {
                let c = st.code.as_mut().filter(|c| c.id == *id && c.until > Instant::now())?;
                c.tries += 1;
                let (k, last) = (c.key, c.tries >= PAIR_TRIES);
                if last { st.code = None; }
                Some(k)
            }
        }
    }

    /// связь вне дома: по линии к посреднику на каждый телефон
    fn reach_out(self: &Arc<Self>) {
        let no = self.lines.fetch_add(1, Ordering::SeqCst) + 1;
        if !self.far.load(Ordering::SeqCst) { return; }
        let base = if self.relay.is_empty() { super::far::RELAY } else { &self.relay };
        for p in self.st().phones.clone() {
            let (hub, base, me) = (self.clone(), base.to_string(), self.clone());
            let _ = std::thread::Builder::new().stack_size(256 << 10).spawn(move || super::far::attend(hub, base, p.id, p.key, move || me.lines.load(Ordering::SeqCst) == no));
        }
    }
    /// соединение через посредника: только для того телефона, чья это линия, и никогда для подключения нового
    pub fn client_far(self: &Arc<Self>, c: std::net::TcpStream, id: Id) {
        if self.jailed(far_ip(&id)) { return; }
        self.client(c, far_ip(&id), Some(id));
    }

    fn client(self: &Arc<Self>, c: std::net::TcpStream, ip: IpAddr, only: Option<Id>) {
        let Some(_seat) = Seat::take(&self.all, CONNS) else { return };
        let g = {
            let Some(_fresh) = Seat::take(if only.is_some() { &self.fresh_far } else { &self.fresh }, FRESH) else { return };
            match wire::accept(c, |m, i| if only.is_some_and(|o| m != Mode::Link || o != *i) { None } else { self.find(m, i) }) { Ok(g) => g, Err(_) => { self.failed(ip); return } }
        };
        match g.mode {
            // код одноразовый: второй раз по нему не войти, даже если первый телефон отклонят
            Mode::Pair => { let used = { let mut st = self.st(); let ok = st.code.as_ref().is_some_and(|c| c.id == g.id); st.code = None; ok }; if used { self.pair(g.link, g.code); } }
            Mode::Link => { self.st().fails.remove(&ip); self.linked(g.link, g.id, only.is_some()); }
        }
    }

    fn pair(&self, mut l: Link, code: String) {
        let Some(Msg::Json(j)) = l.rx.next(Duration::from_secs(10)) else { return };
        let name = cut(j.str("name"), 40);
        let sign = crypt::unb64n::<65>(j.str("sign"));
        if j.str("op") != "pair" || name.is_empty() || sign.is_some_and(|p| !crypt::point_ok(&p)) { return; }
        let (tx, rx) = sync_channel(1);
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        self.st().waits.insert(n, tx);
        (self.say)(obj! { "pair" => n, "name" => name, "code" => code, "sign" => sign.map(|p| crypt::b64(&p)) });
        // телефон мог уйти, не дождавшись: тогда вопрос на экране надо убрать
        let (gone, Link { mut tx, rx: mut r }) = (Arc::new(AtomicUsize::new(0)), l);
        let g2 = gone.clone();
        let _ = std::thread::Builder::new().stack_size(256 << 10).spawn(move || { let _ = r.next(PAIR_LIFE); g2.store(1, Ordering::SeqCst); });
        let end = Instant::now() + PAIR_LIFE;
        let ans = loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(a) => break a,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if gone.load(Ordering::SeqCst) == 0 && Instant::now() < end => {}
                Err(_) => break None,
            }
        };
        self.st().waits.remove(&n);
        let yes = ans.is_some();
        let sent = tx.json(&ans.unwrap_or_else(|| obj! { "err" => "no" }));
        (self.say)(obj! { "pairgone" => n, "ok" => yes && sent.is_some() });
        std::thread::sleep(Duration::from_millis(300));
        tx.close();
    }

    fn linked(self: &Arc<Self>, mut l: Link, id: Id, far: bool) {
        let Some(Msg::Json(j)) = l.rx.next(Duration::from_secs(10)) else { return };
        match j.str("op") {
            "hi" => self.talk(l, id, far),
            "put" | "get" => {
                // файлы идут отдельным соединением, но только при живой связи и не больше четырёх сразу
                let Some(files) = self.st().talks.iter().find(|t| t.phone == id).map(|t| t.files.clone()) else { let _ = l.tx.json(&obj! { "err" => "Связь ещё не установлена" }); return };
                let Some(_seat) = Seat::take(&files, FILES) else { let _ = l.tx.json(&obj! { "err" => "Слишком много файлов сразу" }); return };
                if j.str("op") == "put" { self.take(l, &j, &id); } else { self.give(l, &j, &id); }
            }
            _ => {}
        }
    }

    /// телефон всё ещё в списке: отвязать могли посреди разговора
    fn known(&self, id: &Id) -> bool { self.st().phones.iter().any(|p| p.id == *id) }
    fn name(&self, id: &Id) -> String { self.st().phones.iter().find(|p| p.id == *id).map(|p| p.name.clone()).unwrap_or_default() }

    fn talk(self: &Arc<Self>, l: Link, id: Id, far: bool) {
        let Link { mut rx, mut tx } = l;
        let Some(sock) = tx.socket() else { return };
        let (q, out) = sync_channel::<J>(64);
        let no = self.next.fetch_add(1, Ordering::SeqCst);
        let _ = q.try_send(obj! { "ev" => "hi", "pc" => &self.pc, "v" => wire::VERSION as u32, "far" => self.far.load(Ordering::SeqCst) });
        let _ = q.try_send(self.files());
        {
            let mut st = self.st();
            // пока здоровались, телефон могли отвязать, а связь вне дома — выключить
            if !st.phones.iter().any(|p| p.id == id) || far && !self.far.load(Ordering::SeqCst) { return; }
            // прежняя связь этого же телефона осталась от другой сети
            st.talks.retain(|t| { if t.phone == id { let _ = t.sock.shutdown(std::net::Shutdown::Both); } t.phone != id });
            st.talks.push(Talk { phone: id, far, no, q: q.clone(), files: Arc::default(), sock });
        }
        let w = std::thread::Builder::new().stack_size(256 << 10).spawn(move || { while let Ok(m) = out.recv() { if m == J::Null || tx.json(&m).is_none() { break; } } tx.close(); });
        if w.is_ok() {
            self.online();
            (self.say)(obj! { "new" => crypt::b64(&id) });
            self.listen(&mut rx, &id, &q);
        }
        self.st().talks.retain(|t| t.no != no);
        let _ = q.try_send(J::Null);
        self.online();
    }

    fn listen(&self, rx: &mut Rx, id: &Id, q: &SyncSender<J>) {
        let (mut left, mut at) = (60.0f64, Instant::now());
        while let Some(Msg::Json(j)) = rx.next(QUIET) {
            // не больше двадцати просьб в секунду в среднем
            left = (left + at.elapsed().as_secs_f64() * 20.0).min(60.0) - 1.0;
            at = Instant::now();
            if left < 0.0 || !self.known(id) { return; }
            let op = j.str("op");
            let n = j.get("n").clone();
            let ans = match op {
                "ping" => Some(obj! { "ok" => true }),
                "clip_get" => Some(match clip_take() { Ok(t) => obj! { "ok" => true, "text" => t }, Err(e) => obj! { "err" => e } }),
                "clip_set" => { let t = j.str("text"); Some(if t.is_empty() || t.len() > CLIP_MAX || t.contains('\0') { obj! { "err" => "Этот текст компьютер не примет" } } else if clip_put(t) { obj! { "ok" => true } } else { obj! { "err" => "Буфер обмена занят другой программой" } }) }
                o if FORWARD.contains(&o) => {
                    let s = j.to_string();
                    if s.len() <= 4096 { (self.say)(obj! { "ask" => j.clone(), "from" => crypt::b64(id) }); None } else { Some(obj! { "err" => "Не понимаю" }) }
                }
                _ => Some(obj! { "err" => "Обнови Mimi на компьютере: такой команды она ещё не знает" }),
            };
            if let Some(mut a) = ans { a.set("re", n); if q.try_send(a).is_err() { return; } }
        }
    }

    /// файл с телефона
    fn take(&self, mut l: Link, j: &J, id: &Id) {
        let no = |l: &mut Link, e: &str| { let _ = l.tx.json(&obj! { "err" => e }); std::thread::sleep(Duration::from_millis(200)); };
        let (name, Some(size)) = (clean(j.str("name")), j.u64("size")) else { return no(&mut l, "Не понимаю") };
        if std::fs::create_dir_all(&self.dir).is_err() { return no(&mut l, "Не получается создать папку на компьютере"); }
        if room(&self.dir).is_some_and(|r| r < size.saturating_add(1 << 30)) { return no(&mut l, "На компьютере мало места"); }
        let Some(r) = crypt::random::<8>() else { return };
        let part = self.dir.join(format!("{}.part", crypt::hex(&r)));
        let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(&part) else { return no(&mut l, "Не получается записать файл") };
        let ok = (|| {
            l.tx.json(&obj! { "ok" => true })?;
            let mut done = 0u64;
            while done < size {
                let Msg::Data(d) = l.rx.next(Duration::from_secs(30))? else { return None };
                done += d.len() as u64;
                if d.is_empty() || done > size || !self.known(id) { return None; }
                f.write_all(&d).ok()?;
            }
            f.flush().ok()
        })().is_some();
        drop(f);
        // имя занимаем по одному: два одинаковых файла сразу не затрут друг друга
        static ONE: Mutex<()> = Mutex::new(());
        let to = { let _one = ONE.lock(); let to = free(&self.dir, &name); (ok && std::fs::rename(&part, &to).is_ok()).then_some(to) };
        let Some(to) = to else { let _ = std::fs::remove_file(&part); return no(&mut l, "Файл не дошёл целиком") };
        let _ = l.tx.json(&obj! { "done" => true });
        (self.say)(obj! { "got" => to.to_string_lossy().to_string(), "size" => size, "phone" => self.name(id) });
        let _ = l.rx.next(Duration::from_secs(2));
    }

    /// файл на телефон: только из выбранных на компьютере, по номеру
    fn give(&self, mut l: Link, j: &J, id: &Id) {
        let p = j.u64("id").and_then(|n| self.st().offers.iter().find(|o| o.0 == n).map(|o| o.1.clone()));
        let Some((name, mut f, size)) = p.and_then(|p| { let f = std::fs::File::open(&p).ok()?; let n = f.metadata().ok()?.len(); Some((p.file_name()?.to_string_lossy().to_string(), f, n)) }) else { let _ = l.tx.json(&obj! { "err" => "Этого файла на компьютере уже нет" }); return };
        let ok = (|| {
            l.tx.json(&obj! { "ok" => true, "name" => &name, "size" => size })?;
            let mut b = vec![0u8; CHUNK];
            let mut left = size;
            // файл могут дописывать прямо сейчас: отдаём столько, сколько обещали
            while left > 0 {
                let want = (CHUNK as u64).min(left) as usize;
                let n = f.read(&mut b[..want]).ok().filter(|n| *n > 0)?;
                if !self.known(id) { return None; }
                l.tx.data(&b[..n])?;
                left -= n as u64;
            }
            // телефон подтверждает, что записал
            matches!(l.rx.next(Duration::from_secs(60))?, Msg::Json(j) if j.str("op") == "saved").then_some(())
        })().is_some();
        if ok { (self.say)(obj! { "gave" => name, "phone" => self.name(id) }); }
    }

    /// принимать соединения; возвращает порт
    pub fn listen_on(self: &Arc<Self>, ip: &str, ports: std::ops::Range<u16>) -> Option<u16> {
        let l = ports.into_iter().find_map(|p| TcpListener::bind((ip, p)).ok())?;
        let port = l.local_addr().ok()?.port();
        let me = self.clone();
        std::thread::spawn(move || loop {
            let Ok((c, a)) = l.accept() else { std::thread::sleep(Duration::from_millis(100)); continue };
            if !near(a.ip()) || me.jailed(a.ip()) { continue; }
            // переполнены — закрываем сразу, не заводя поток
            if me.fresh.load(Ordering::SeqCst) >= FRESH || me.all.load(Ordering::SeqCst) >= CONNS { continue; }
            // программа на этом же компьютере телефоном притвориться не должна
            if !me.own && ours(a.ip()) { continue; }
            let m2 = me.clone();
            let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || m2.client(c, a.ip(), None));
        });
        Some(port)
    }

    /// отвечать своим телефонам, которые ищут компьютер после смены адреса. Чужим — молчание
    pub fn answer_on(self: &Arc<Self>, ip: &str, at: u16, port: u16) -> Option<u16> {
        let s = UdpSocket::bind((ip, at)).ok()?;
        let mine = s.local_addr().ok()?.port();
        let me = self.clone();
        std::thread::spawn(move || {
            let mut b = [0u8; 256];
            let (mut left, mut t) = (30.0f64, Instant::now());
            loop {
                let Ok((n, a)) = s.recv_from(&mut b) else { std::thread::sleep(Duration::from_millis(50)); continue };
                if n != wire::ASK || &b[..4] != b"MIM?" || !near(a.ip()) { continue; }
                left = (left + t.elapsed().as_secs_f64() * 30.0).min(30.0);
                t = Instant::now();
                if left < 1.0 { continue; }
                left -= 1.0;
                let keys: Vec<Key> = me.st().phones.iter().map(|p| p.key).collect();
                if let Some(r) = keys.iter().find(|k| wire::ask_ok(k, &b[..n])).and_then(|k| wire::here(k, &b[4..36], port)) { let _ = s.send_to(&r, a as SocketAddr); }
            }
        });
        Some(mine)
    }
}

// ------------------------------------------------------------------ буфер обмена

fn clip_put(t: &str) -> bool { set_clipboard(t) }

/// текст из буфера. Пароли и то, что программы просят не запоминать, компьютер не покидают
fn clip_take() -> Result<String, &'static str> {
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::Memory::*;
    if !clipboard_open() { return Err("Буфер обмена занят другой программой"); }
    let r = unsafe {
        let fmt = |n: &str| RegisterClipboardFormatW(wide(n).as_ptr());
        let has = |n: &str| IsClipboardFormatAvailable(fmt(n)) != 0;
        // «не запоминать» записывают и так: формат есть, а внутри ноль
        let zero = |n: &str| {
            let h = GetClipboardData(fmt(n));
            if h.is_null() || GlobalSize(h) < 4 { return false; }
            let p = GlobalLock(h) as *const u32;
            if p.is_null() { return true; }
            let v = std::ptr::read_unaligned(p);
            GlobalUnlock(h);
            v == 0
        };
        if has("ExcludeClipboardContentFromMonitorProcessing") || has("Clipboard Viewer Ignore") || zero("CanIncludeInClipboardHistory") || zero("CanUploadToCloudClipboard") { Err("Похоже, там пароль. Его Mimi не отдаёт") }
        else {
            let h = GetClipboardData(13);
            let p = if h.is_null() { std::ptr::null() } else { GlobalLock(h) as *const u16 };
            if p.is_null() { Err("В буфере компьютера нет текста") } else {
                let w = std::slice::from_raw_parts(p, GlobalSize(h) / 2);
                let s = from_wide(w);
                GlobalUnlock(h);
                if s.is_empty() { Err("В буфере компьютера нет текста") } else if s.len() > CLIP_MAX { Err("Текст слишком большой: отправь его файлом") } else { Ok(s) }
            }
        }
    };
    unsafe { CloseClipboard(); }
    r
}

// ------------------------------------------------------------------ сам процесс

/// Mimi.exe --phone-link: запускает оболочка. Канал закрылся — оболочки больше нет, и серверу тоже незачем работать
pub fn run() -> i32 {
    std::panic::set_hook(Box::new(|i| log(&format!("phone-link panic: {i}"))));
    let say = |j: J| { let mut o = std::io::stdout().lock(); let _ = writeln!(o, "{j}").and_then(|_| o.flush()); };
    // с правами администратора этот процесс работать не должен
    if is_admin() { say(obj! { "fail" => "Сервер для телефона получил лишние права и не запустился" }); return 5; }
    let mut lines = std::io::stdin().lock().lines();
    let Some(cfg) = lines.next().and_then(Result::ok).and_then(|l| J::parse(&l)) else { return 2 };
    let ip = if cfg.str("bind").is_empty() { "0.0.0.0" } else { cfg.str("bind") };
    let at = cfg.u64("port").and_then(|p| u16::try_from(p).ok()).unwrap_or(PORT);
    let dir = if cfg.str("dir").is_empty() { crate::care::phone::folder() } else { cfg.str("dir").into() };
    let hub = Hub::new(ip == "127.0.0.1", dir, cut(cfg.str("pc"), 40), cfg.str("relay").into(), Box::new(say));
    let Some(port) = hub.listen_on(ip, at..at.saturating_add(PORTS)) else { say(obj! { "fail" => "Порты для телефона заняты другой программой" }); return 3 };
    let find = hub.answer_on(ip, at, port);
    say(obj! { "up" => port as u32, "find" => find.is_some(), "level" => spawn_level() });
    for l in lines { match l { Ok(l) => if let Some(j) = J::parse(&l) { hub.order(&j) }, Err(_) => break } }
    0
}
fn spawn_level() -> u32 { super::spawn::level() }

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;
    use std::sync::mpsc::{channel, Receiver};

    struct Rig { hub: Arc<Hub>, at: SocketAddr, rx: Receiver<J>, dir: PathBuf }
    impl Drop for Rig { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }

    fn rig(name: &str) -> Rig {
        let dir = std::env::temp_dir().join(format!("mimi_link_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let hub = Hub::new(true, dir.clone(), "Проверка".into(), std::env::var("MIMI_RELAY").unwrap_or_default(), Box::new(move |j| { let _ = tx.lock().unwrap().send(j); }));
        let port = hub.listen_on("127.0.0.1", 0..1).unwrap();
        Rig { hub, at: ([127, 0, 0, 1], port).into(), rx, dir }
    }
    impl Rig {
        fn wait(&self, k: &str) -> J { let end = Instant::now() + Duration::from_secs(5); loop { let j = self.rx.recv_timeout(end.saturating_duration_since(Instant::now())).unwrap_or_else(|_| panic!("нет «{k}»")); if *j.get(k) != J::Null { return j; } } }
        fn phones(&self, v: &[(Id, Key)]) { self.hub.order(&obj! { "do" => "phones", "list" => v.iter().map(|(i, k)| obj! { "id" => crypt::b64(i), "name" => "Телефон", "key" => crypt::b64(k) }).collect::<Vec<_>>() }); }
        fn link(&self, p: &(Id, Key)) -> Link { wire::connect(self.at, Mode::Link, &p.0, &p.1).map_err(|e| panic!("не пустил: {e}")).unwrap().0 }
        /// связь для просьб; первые два события уже прочитаны
        fn talk(&self, p: &(Id, Key)) -> Link { let mut l = self.link(p); l.tx.json(&obj! { "op" => "hi" }).unwrap(); assert_eq!(json(&mut l).str("ev"), "hi"); assert_eq!(json(&mut l).str("ev"), "files"); l }
    }
    fn phone() -> (Id, Key) { (crypt::random().unwrap(), crypt::random().unwrap()) }
    const T: Duration = Duration::from_secs(5);
    fn json(l: &mut Link) -> J { match l.rx.next(T) { Some(Msg::Json(j)) => j, x => panic!("{x:?}") } }
    fn dead(l: &mut Link) -> bool { loop { match l.rx.next(T) { None => return true, Some(Msg::Json(j)) if j.str("ev") == "unlinked" => {} , x => panic!("{x:?}") } } }

    #[test]
    fn asks_and_answers() {
        let (r, p) = (rig("ask"), phone());
        r.phones(&[p]);
        let mut l = r.talk(&p);
        assert_eq!(r.wait("new").str("new"), crypt::b64(&p.0));
        l.tx.json(&obj! { "op" => "ping", "n" => 7u64 }).unwrap();
        let a = json(&mut l);
        assert_eq!((a.u64("re"), a.flag("ok")), (Some(7), Some(true)));
        l.tx.json(&obj! { "op" => "vol", "v" => 40u64, "n" => 8u64 }).unwrap();
        let a = r.wait("ask");
        assert_eq!((a.get("ask").str("op"), a.str("from")), ("vol", crypt::b64(&p.0).as_str()));
        r.hub.order(&obj! { "do" => "send", "to" => crypt::b64(&p.0), "msg" => obj! { "re" => 8u64, "ok" => true } });
        assert_eq!(json(&mut l).u64("re"), Some(8));
        // чего нет в списке, до оболочки не доходит
        l.tx.json(&obj! { "op" => "run", "cmd" => "calc", "n" => 9u64 }).unwrap();
        assert!(!json(&mut l).str("err").is_empty());
        assert!(r.rx.try_iter().all(|j| *j.get("ask") == J::Null));
        // вторая связь того же телефона заменяет первую
        let mut l2 = r.talk(&p);
        assert!(dead(&mut l));
        // отвязали: связь рвётся, новая не открывается
        r.phones(&[]);
        assert_eq!(json(&mut l2).str("ev"), "unlinked");
        assert!(dead(&mut l2));
        assert_eq!(wire::connect(r.at, Mode::Link, &p.0, &p.1).err(), Some(1));
    }

    #[test]
    fn strangers_get_nothing() {
        let (r, p) = (rig("bad"), phone());
        r.phones(&[p]);
        // чужой ключ при известном номере
        assert!(wire::connect(r.at, Mode::Link, &p.0, &phone().1).is_err());
        assert_eq!(wire::connect(r.at, Mode::Pair, &p.0, &p.1).err(), Some(1));
        let raw = |b: &[u8]| { let mut c = TcpStream::connect(r.at).unwrap(); c.set_read_timeout(Some(Duration::from_secs(7))).unwrap(); let _ = c.write_all(b); let mut v = Vec::new(); let _ = c.read_to_end(&mut v); v };
        assert!(raw(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").is_empty());
        assert!(raw(&[0xFF; 4096]).is_empty());
        // записанное чужое рукопожатие: ответ придёт, но без ключа дальше не пройти
        let me = crypt::Pair::new().unwrap();
        let mut h = [b"MIMI", &[1u8, 0][..], &p.0, &[9; 32], &me.open].concat();
        h.extend(wire::hello_mac(&p.1, &h).unwrap());
        for _ in 0..2 {
            let mut c = TcpStream::connect(r.at).unwrap();
            c.write_all(&h).unwrap();
            let mut a = [0u8; wire::REPLY];
            c.read_exact(&mut a).unwrap();
            c.write_all(&[7; 32]).unwrap();
            c.set_read_timeout(Some(T)).unwrap();
            assert_eq!(c.read(&mut [0; 8]).unwrap_or(0), 0);
        }
        // подменённая точка: метка не сойдётся
        let mut bad = h.clone();
        bad[60] ^= 1;
        assert!(raw(&bad).is_empty());
        // молчун не держит место дольше пяти секунд
        let mut c = TcpStream::connect(r.at).unwrap();
        c.write_all(b"MIM").unwrap();
        c.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        let t = Instant::now();
        assert_eq!(c.read(&mut [0; 8]).unwrap_or(0), 0);
        assert!(t.elapsed() < Duration::from_secs(7));
        // свой телефон после всего этого работает
        r.talk(&p);
    }

    #[test]
    fn flood_is_refused() {
        let (r, p) = (rig("flood"), phone());
        r.phones(&[p]);
        let many: Vec<_> = (0..200).filter_map(|_| TcpStream::connect(r.at).ok()).collect();
        std::thread::sleep(Duration::from_millis(300));
        assert!(r.hub.fresh.load(Ordering::SeqCst) <= FRESH && r.hub.all.load(Ordering::SeqCst) <= CONNS);
        drop(many);
        std::thread::sleep(Duration::from_millis(400));
        r.talk(&p);
        // перебор с одного адреса: после двадцати неудач он минуту не обслуживается
        for _ in 0..FAILS + 2 { let _ = wire::connect(r.at, Mode::Link, &p.0, &[1; 32]); }
        assert!(r.hub.jailed([127, 0, 0, 1].into()));
        assert!(wire::connect(r.at, Mode::Link, &p.0, &p.1).is_err());
    }

    /// испорченный поток после честного рукопожатия
    #[test]
    fn broken_stream_closes() {
        let (r, p) = (rig("stream"), phone());
        r.phones(&[p]);
        for case in 0..5 {
            let mut l = r.talk(&p);
            let mut c = l.tx.socket().unwrap();
            match case {
                0 => c.write_all(&[0xFF; 4]).unwrap(),                                  // 4 ГБ
                1 => c.write_all(&[0; 4]).unwrap(),                                     // пустое
                2 => c.write_all(&[&[0, 0, 0, 40][..], &[5; 40]].concat()).unwrap(),    // не тем ключом
                3 => l.tx.data(b"file").unwrap(),                                       // кусок файла там, где ждут слова
                _ => { c.write_all(&[0, 0, 1, 0, 1, 2]).unwrap(); c.shutdown(std::net::Shutdown::Write).unwrap(); } // обрыв посередине
            }
            assert!(dead(&mut l), "{case}");
        }
        // повтор настоящего сообщения: записываем и шлём ещё раз
        let mut l = r.link(&p);
        l.tx.json(&obj! { "op" => "hi" }).unwrap();
        json(&mut l); json(&mut l);
        let mut c = l.tx.socket().unwrap();
        let spy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let side = TcpStream::connect(spy.local_addr().unwrap()).unwrap();
        let mut got = spy.accept().unwrap().0;
        let was = l.tx.swap_socket(side);
        l.tx.json(&obj! { "op" => "ping", "n" => 1u64 }).unwrap();
        l.tx.swap_socket(was);
        let mut b = vec![0u8; 4096];
        let n = got.read(&mut b).unwrap();
        c.write_all(&b[..n]).unwrap();
        assert_eq!(json(&mut l).u64("re"), Some(1));
        c.write_all(&b[..n]).unwrap();
        assert!(dead(&mut l), "повтор принят");
        r.talk(&p);
    }

    #[test]
    fn code_works_once() {
        let r = rig("pair");
        let (id, secret): (Id, [u8; 16]) = (crypt::random().unwrap(), crypt::random().unwrap());
        let k = wire::pair_key(&secret).unwrap();
        let show = || r.hub.order(&obj! { "do" => "code", "id" => crypt::b64(&id), "secret" => crypt::b64(&secret) });
        show();
        let sign = crypt::Pair::new().unwrap().open;
        let (mut l, code) = wire::connect(r.at, Mode::Pair, &id, &k).unwrap();
        l.tx.json(&obj! { "op" => "pair", "name" => "Телефон\u{7}", "sign" => crypt::b64(&sign) }).unwrap();
        let q = r.wait("pair");
        assert_eq!((q.str("name"), q.str("code"), q.str("sign")), ("Телефон", code.as_str(), crypt::b64(&sign).as_str()));
        // второй раз тот же код не действует
        assert_eq!(wire::connect(r.at, Mode::Pair, &id, &k).err(), Some(1));
        r.hub.order(&obj! { "do" => "paired", "wait" => q.u64("pair"), "msg" => obj! { "id" => "x" } });
        assert_eq!(json(&mut l).str("id"), "x");
        assert_eq!(r.wait("pairgone").flag("ok"), Some(true));
        // отказ человека
        show();
        let (mut l, _) = wire::connect(r.at, Mode::Pair, &id, &k).unwrap();
        l.tx.json(&obj! { "op" => "pair", "name" => "a" }).unwrap();
        r.wait("pair");
        r.hub.order(&obj! { "do" => "uncode" });
        assert_eq!(json(&mut l).str("err"), "no");
        // перебор ключа: пять попыток, и код сгорает
        show();
        for _ in 0..PAIR_TRIES { assert!(wire::connect(r.at, Mode::Pair, &id, &[3; 32]).is_err()); }
        assert_eq!(wire::connect(r.at, Mode::Pair, &id, &k).err(), Some(1));
        // просроченный код
        show();
        r.hub.st().code.as_mut().unwrap().until = Instant::now();
        assert_eq!(wire::connect(r.at, Mode::Pair, &id, &k).err(), Some(1));
        // телефон ушёл, не дождавшись: вопрос снимается
        show();
        let (mut l, _) = wire::connect(r.at, Mode::Pair, &id, &k).unwrap();
        l.tx.json(&obj! { "op" => "pair", "name" => "a" }).unwrap();
        r.wait("pair");
        l.tx.close();
        assert_eq!(r.wait("pairgone").flag("ok"), Some(false));
    }

    #[test]
    fn files_both_ways() {
        let (r, p) = (rig("files"), phone());
        r.phones(&[p]);
        let body: Vec<u8> = (0..700_000u32).map(|i| (i * 7 >> 3) as u8).collect();
        let put = |name: &str, size: u64| { let mut l = r.link(&p); l.tx.json(&obj! { "op" => "put", "name" => name, "size" => size }).unwrap(); l };
        // без живой связи файлы не принимаются
        assert!(!json(&mut put("a", 1)).str("err").is_empty());
        let mut t = r.talk(&p);
        for want in ["_.._Windows_win.ini", "_.._Windows_win (2).ini"] {
            let mut l = put(r"..\..\Windows\win.ini", body.len() as u64);
            assert_eq!(json(&mut l).flag("ok"), Some(true));
            for c in body.chunks(CHUNK) { l.tx.data(c).unwrap(); }
            assert_eq!(json(&mut l).flag("done"), Some(true));
            assert!(r.wait("got").str("got").ends_with(want));
            assert_eq!(std::fs::read(r.dir.join(want)).unwrap(), body);
        }
        // пустой файл
        let mut l = put("пусто.txt", 0);
        json(&mut l);
        assert_eq!(json(&mut l).flag("done"), Some(true));
        // больше обещанного, обрыв и обещание занять весь диск
        let mut l = put("много.bin", 10);
        json(&mut l);
        l.tx.data(&body[..11]).unwrap();
        assert!(!json(&mut l).str("err").is_empty());
        let mut l = put("обрыв.bin", 1000);
        json(&mut l);
        l.tx.data(&body[..10]).unwrap();
        l.tx.close();
        assert!(!json(&mut put("диск.bin", 1 << 52)).str("err").is_empty());
        std::thread::sleep(Duration::from_millis(500));
        let mut left: Vec<String> = std::fs::read_dir(&r.dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["_.._Windows_win (2).ini", "_.._Windows_win.ini", "пусто.txt"]);
        // на телефон — только выбранное
        let f = r.dir.join("пусто.txt");
        std::fs::write(&f, &body).unwrap();
        r.hub.order(&obj! { "do" => "offer", "paths" => vec![J::from(f.to_string_lossy().to_string()), J::from(r"C:\нет такого"), J::from("Cargo.toml")] });
        let list = json(&mut t);
        assert_eq!((list.str("ev"), list.arr("list").len()), ("files", 1));
        let id = list.arr("list")[0].u64("id").unwrap();
        let get = |n: u64| { let mut l = r.link(&p); l.tx.json(&obj! { "op" => "get", "id" => n }).unwrap(); let h = json(&mut l); (l, h) };
        let (mut l, h) = get(id);
        assert_eq!((h.str("name"), h.u64("size")), ("пусто.txt", Some(body.len() as u64)));
        let mut got = Vec::new();
        while got.len() < body.len() { match l.rx.next(T) { Some(Msg::Data(d)) => got.extend(d), x => panic!("{x:?}") } }
        assert_eq!(got, body);
        l.tx.json(&obj! { "op" => "saved" }).unwrap();
        assert_eq!(r.wait("gave").str("gave"), "пусто.txt");
        assert!(!get(id + 1000).1.str("err").is_empty());
    }

    #[test]
    fn found_only_by_own_phone() {
        let (r, p) = (rig("find"), phone());
        r.phones(&[phone(), p]);
        let at = r.hub.answer_on("127.0.0.1", 0, 50000).unwrap();
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        s.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
        let ask = |k: &Key| { let n: [u8; 32] = crypt::random().unwrap(); let m = [&b"MIM?"[..], &n, &crypt::hmac(k, &[b"mimi find 1", &n]).unwrap()].concat(); s.send_to(&m, ("127.0.0.1", at)).unwrap(); let mut b = [0u8; 128]; s.recv(&mut b).ok().map(|k| (n, b[..k].to_vec())) };
        assert!(ask(&phone().1).is_none());
        s.send_to(&[1; 200], ("127.0.0.1", at)).unwrap();
        let (n, a) = ask(&p.1).unwrap();
        assert_eq!(a, wire::here(&p.1, &n, 50000).unwrap());
        // в ответе нет ни имени компьютера, ни номера телефона
        assert_eq!(a.len(), 38);
    }

    #[test]
    fn local_only() {
        for (a, ok) in [("192.168.1.5", true), ("10.0.0.2", true), ("172.20.1.1", true), ("169.254.1.1", true), ("100.80.1.1", true), ("8.8.8.8", false), ("100.128.0.1", false), ("172.32.0.1", false), ("::1", false)] { assert_eq!(near(a.parse().unwrap()), ok, "{a}"); }
        for (a, ok) in [("127.0.0.1", true), ("127.8.8.8", true), ("192.0.2.77", false)] { assert_eq!(ours(a.parse().unwrap()), ok, "{a}"); }
    }

    /// отвязали посреди передачи: файл обрывается, а просьбы больше не доходят
    #[test]
    fn unlinking_stops_everything() {
        let (r, p) = (rig("cut"), phone());
        r.phones(&[p]);
        let mut t = r.talk(&p);
        let mut l = r.link(&p);
        l.tx.json(&obj! { "op" => "put", "name" => "долгий.bin", "size" => 1000u64 }).unwrap();
        assert_eq!(json(&mut l).flag("ok"), Some(true));
        l.tx.data(&[1; 100]).unwrap();
        r.phones(&[]);
        let _ = l.tx.data(&[1; 100]);
        assert!(!json(&mut l).str("err").is_empty());
        let _ = t.tx.json(&obj! { "op" => "power", "do" => "off", "n" => 1u64 });
        assert!(dead(&mut t));
        std::thread::sleep(Duration::from_millis(300));
        assert!(r.rx.try_iter().all(|j| *j.get("ask") == J::Null && *j.get("got") == J::Null));
        assert_eq!(std::fs::read_dir(&r.dir).unwrap().count(), 0);
    }
}
