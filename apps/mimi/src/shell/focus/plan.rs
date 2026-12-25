//! «Только игра», ход событий: на входе снимок процессов, время и настройки, на выходе — что сделать.
//! Ничего не знает о Windows, поэтому вся последовательность проверяется тестами.

use super::rules::*;

/// столько игра должна быть на переднем плане, прежде чем считаться начатой
pub const STEADY: f64 = 10.0;
/// на столько можно отвлечься за это время
const GAP: f64 = 5.0;
/// игра исчезла: вдруг её перезапускают или лаунчер ещё открывает саму игру
pub const GRACE: f64 = 15.0;
/// у игры нет ни одного окна: её закрыли, а процесс остался в фоне (так делает Roblox)
pub const UNSEEN: f64 = 20.0;
/// сколько ждать, пока программа закроется
pub const WAIT: f64 = 20.0;
/// сколько после входа ждать, прежде чем предложить открыть закрытое до сбоя
pub const CALM: f64 = 20.0;
/// сколько раз предлагать
const ASKS: u8 = 3;

pub struct Win { pub pid: u32, pub title: String, /** ждёт ответа в своём окошке или не отвечает */ pub stuck: bool, /** почему это окно закрывать нельзя, а приглушить можно */ pub soft: Option<Why> }

#[derive(Default)]
pub struct Snap { pub procs: Vec<Proc>, /** окна, видимые человеку */ pub wins: Vec<Win>, pub front: u32, /** имя игры на переднем плане */ pub game: Option<String>, /** у кого есть хоть какие-то свои окна, даже спрятанные */ pub gui: Vec<u32>, /** у кого есть окно на экране или свёрнутое; None — не смотрели */ pub shown: Option<Vec<u32>> }

#[derive(Default)]
pub struct Set { pub on: bool, pub rules: Vec<Rule>, pub win: String, /** закрыть всё, кроме исключений */ pub hard: bool, pub spare: Vec<String>, /** закрывать и рабочий стол Windows */ pub desk: bool }

/// столько программе даётся, чтобы закрыться самой, как при выключении компьютера
pub const FORCE: f64 = 8.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    Unsaved, Busy, Refused,
    /// окна закрылись, а программа работает
    Tray,
    /// окон или копий больше, чем можно вернуть
    Many,
    /// есть окно на другом рабочем столе: его не видно, и что в нём, неизвестно
    Desk,
    /// в окне работает команда
    Console,
    /// браузер остался в фоне, и вкладки он вернёт не всегда
    Tabs,
    Kept(Keep),
}
impl Why {
    /// закрыть нельзя, но уступить игре программа может
    fn soft(self) -> bool { matches!(self, Why::Tray | Why::Many | Why::Desk | Why::Console) }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    /// записать закрываемое; стоит перед Close и без успеха закрывать нельзя
    Save(Vec<Saved>),
    Close(Vec<Id>),
    /// попросить закрыться так, как это делает Windows при выключении: окна сохраняют своё и не спрашивают лишнего
    End(Vec<Id>),
    /// согласились закрыться, окон уже нет, а процессы остались
    Kill(Vec<Id>),
    /// рабочий стол Windows: false — закрыть, true — вернуть
    Desk(bool),
    Mute(Id),
    Unmute(Id),
    Open(Saved),
    /// спросить, открыть ли закрытое до сбоя
    Offer(Vec<Saved>),
    /// после игры: что не удалось закрыть и почему
    Say(Vec<(String, Why)>),
    /// игра началась или закончилась, минуты
    Event(bool, u64),
}

#[derive(Clone, PartialEq, Debug)]
enum St { Asked(f64), /** жёсткий режим: попросили так, как при выключении */ Ended(f64), /** не ушла сама, завершили */ Forced(f64), Closed, Left(Why), /** окон не было с самого начала */ Hidden }

struct Item { exe: String, ids: Vec<Id>, saved: Vec<Saved>, st: St }
struct Cand { id: Id, name: String, since: f64, seen: f64 }
struct Session { name: String, ids: Vec<Id>, from: f64, last: f64, gone: Option<f64>, /** с какого времени у игры нет окон */ unseen: Option<f64>, done: bool, items: Vec<Item>, /** рабочий стол закрыт нами */ desk: bool, /** уже закрывали: второй раз за игру не нужно */ desk_done: bool }

pub struct Plan { cand: Option<Cand>, game: Option<Session>, muted: Vec<Id>, left: Vec<Saved>, saved: Vec<Saved>, born: f64, offered: bool, told: Vec<String> }

impl Plan {
    /// left — закрытое, но не открытое обратно в прошлый раз
    pub fn new(now: f64, left: Vec<Saved>) -> Self {
        let left: Vec<Saved> = left.into_iter().filter(|s| s.asked < ASKS).collect();
        Plan { cand: None, game: None, muted: Vec::new(), saved: left.clone(), left, born: now, offered: false, told: Vec::new() }
    }

    /// есть за чем следить: нужен снимок процессов
    pub fn busy(&self) -> bool { self.cand.is_some() || self.game.is_some() || !self.muted.is_empty() || self.waits() }
    /// есть что предложить
    fn waits(&self) -> bool { !self.left.is_empty() && !self.offered }
    /// нужны и окна
    pub fn wants_windows(&self, on: bool) -> bool { self.cand.is_some() || self.waits() || self.game.as_ref().is_some_and(|g| g.gone.is_some() || (on && !g.done) || g.items.iter().any(|i| matches!(i.st, St::Asked(_) | St::Ended(_) | St::Forced(_)))) }
    pub fn playing(&self) -> Option<&str> { self.game.as_ref().map(|g| g.name.as_str()) }
    pub fn is_game(&self, id: &Id) -> bool { self.game.as_ref().is_some_and(|g| g.ids.contains(id)) }
    /// закрыто, приглушено программ
    pub fn counts(&self, s: &Snap) -> (usize, usize) {
        let closed = self.game.as_ref().map_or(0, |g| g.items.iter().filter(|i| i.st == St::Closed).count());
        let mut k: Vec<String> = s.procs.iter().filter(|p| self.muted.contains(&p.id)).map(|p| key(&p.exe).rsplit_once('\\').map_or(String::new(), |d| d.0.to_string())).collect();
        k.sort();
        // помощник лежит в папке программы или глубже
        k.dedup_by(|a, b| a.starts_with(b.as_str()));
        (closed, k.len())
    }

    pub fn step(&mut self, now: f64, s: &Snap, set: &Set) -> Vec<Act> {
        let mut out = Vec::new();
        self.watch(now, s, set, &mut out);
        self.close(now, s, set, &mut out);
        self.mute(s, set, &mut out);
        self.desk(s, set, &mut out);
        if self.game.as_ref().is_some_and(|g| g.gone.is_some_and(|t| now - t >= GRACE)) && self.cand.is_none() { self.finish(s, &mut out); }
        if !self.offered && self.game.is_none() && self.cand.is_none() && now - self.born >= CALM { self.offer(s, &mut out); }
        self.save(&mut out);
        out
    }

    /// запись на диск не удалась: ничего не закрываем. Возвращает то, что должно остаться записанным
    pub fn abort(&mut self) -> Vec<Saved> {
        if let Some(g) = &mut self.game { g.items.retain(|i| !matches!(i.st, St::Asked(_) | St::Ended(_))); }
        self.records()
    }

    /// открыть обратно не вышло (например, перезапускается Проводник): не забываем, а предложим ещё раз
    pub fn put_back(&mut self, s: Saved) -> Vec<Saved> {
        if !self.left.contains(&s) { self.left.push(s); }
        self.offered = false;
        self.records()
    }

    /// программа ответила, что закрываться не готова: силой её не завершаем
    pub fn refused(&mut self, pid: u32) {
        if let Some(g) = &mut self.game { for i in g.items.iter_mut().filter(|i| matches!(i.st, St::Ended(_)) && i.ids.iter().any(|p| p.0 == pid)) { i.st = St::Left(Why::Refused); } }
    }

    fn records(&mut self) -> Vec<Saved> { self.saved = self.list(); self.saved.clone() }

    /// человек согласился открыть закрытое до сбоя
    pub fn accept(&mut self, s: &Snap) -> Vec<Act> {
        let mut out: Vec<Act> = std::mem::take(&mut self.left).into_iter().filter(|e| !opened(&e.exe, s)).map(Act::Open).collect();
        self.save(&mut out);
        out
    }

    fn watch(&mut self, now: f64, s: &Snap, set: &Set, out: &mut Vec<Act>) {
        let find = |id: &Id| s.procs.iter().any(|p| p.id == *id);
        // программа из списка — не игра, даже если её развернули на весь экран
        let listed = |p: &Proc| { let k = key(&p.exe); set.rules.iter().any(|r| key(&r.exe) == k) };
        if let (Some(name), Some(p)) = (&s.game, s.procs.iter().find(|p| p.id.0 == s.front)) {
            match &mut self.game {
                Some(g) if g.ids.contains(&p.id) => self.cand = None,
                _ if listed(p) => {}
                // лаунчер открыл саму игру или её перезапустили
                Some(g) if g.name == *name => { g.ids.push(p.id); self.cand = None; }
                _ => match &mut self.cand { Some(c) if c.name == *name => { c.seen = now; c.id = p.id; } _ => self.cand = Some(Cand { id: p.id, name: name.clone(), since: now, seen: now }) },
            }
        }
        if self.cand.as_ref().is_some_and(|c| now - c.seen > GAP || !find(&c.id)) { self.cand = None; }
        if self.cand.as_ref().is_some_and(|c| c.seen == now && now - c.since >= STEADY) {
            if let Some(c) = self.cand.take() {
                match &mut self.game {
                    Some(g) => { g.ids.push(c.id); g.name = c.name; }
                    None => { out.push(Act::Event(true, 0)); self.game = Some(Session { name: c.name, ids: vec![c.id], from: c.since, last: now, gone: None, unseen: None, done: false, items: Vec::new(), desk: false, desk_done: false }); }
                }
            }
        }
        if let Some(g) = &mut self.game {
            g.ids.retain(find);
            match &s.shown {
                Some(v) if !g.ids.iter().any(|i| v.contains(&i.0)) => { g.unseen.get_or_insert(now); }
                Some(_) => g.unseen = None,
                None => {}
            }
            if g.ids.is_empty() || g.unseen.is_some_and(|t| now - t >= UNSEEN) { g.gone.get_or_insert(now); } else { g.gone = None; g.last = now; }
        }
    }

    fn close(&mut self, now: f64, s: &Snap, set: &Set, out: &mut Vec<Act>) {
        let left = self.left.clone();
        let Some(g) = &mut self.game else { return };
        // включили снова — пройтись ещё раз по тем, кого не трогали
        if !set.on { g.done = false; }
        let mut close = Vec::new();
        // пока человек в другом окне, оно может быть как раз из списка
        if set.on && !g.done && g.ids.iter().any(|i| i.0 == s.front) {
            g.done = true;
            if set.hard { hard(g, now, s, set, &mut close); }
            else { for r in &set.rules {
                let grp = group(&r.exe, &s.procs);
                if grp.is_empty() || g.items.iter().any(|i| key(&i.exe) == key(&r.exe)) { continue; }
                let mut item = Item { exe: r.exe.clone(), ids: grp.iter().map(|p| p.id).collect(), saved: Vec::new(), st: St::Hidden };
                let wins: Vec<&Win> = s.wins.iter().filter(|w| item.ids.iter().any(|i| i.0 == w.pid)).collect();
                if let Some(k) = grp.iter().find_map(|p| keep(p, &g.ids, &s.procs, &set.win)) { item.st = St::Left(Why::Kept(k)); }
                else if r.mode == Mode::Mute { continue; }
                else if !can_close(&r.exe) || wins.is_empty() { }
                else if let Some(w) = wins.iter().find_map(|w| w.soft) { item.st = St::Left(w); }
                // окна браузера закрываются по одному, и вернул бы он только последнее
                else if browser(&r.exe) && wins.len() > 1 { item.st = St::Left(Why::Many); }
                else if wins.iter().any(|w| unsaved(&w.title)) { item.st = St::Left(Why::Unsaved); }
                else if wins.iter().any(|w| w.stuck) { item.st = St::Left(Why::Busy); }
                else {
                    item.saved = starts(&r.exe, &s.procs).into_iter().map(|(exe, args)| Saved { exe, args, asked: 0 }).filter(|e| saved_ok(e, &set.win)).collect();
                    // вернуть всё не получится — не закрываем
                    if item.saved.is_empty() { item.st = St::Left(Why::Many); } else { item.st = St::Asked(now); close.push(Act::Close(item.ids.clone())); }
                }
                g.items.push(item);
            } }
        }
        if !close.is_empty() {
            self.saved = list(&left, &self.game);
            out.push(Act::Save(self.saved.clone()));
            out.append(&mut close);
            return;
        }
        for i in &mut g.items { settle(i, s, |t| now - t >= WAIT); force(i, now, s, out); }
    }

    /// Рабочий стол закрывается последним, когда все уже ушли: через него же программы открываются с обычными правами.
    /// Возвращается сразу, как игра исчезла: ждать, не перезапустят ли её, перед пустым столом незачем
    fn desk(&mut self, s: &Snap, set: &Set, out: &mut Vec<Act>) {
        let Some(g) = &mut self.game else { return };
        let want = set.on && set.hard && set.desk && g.gone.is_none();
        if g.desk && !want { g.desk = false; out.push(Act::Desk(true)); }
        // приложениям из Microsoft Store Проводник нужен: он держит их окно
        let store = s.procs.iter().any(|p| g.ids.contains(&p.id) && p.exe.to_lowercase().contains(r"\windowsapps\"));
        if want && g.done && !g.desk_done && !store && g.ids.iter().any(|i| i.0 == s.front) && !g.items.iter().any(|i| matches!(i.st, St::Asked(_) | St::Ended(_) | St::Forced(_))) {
            (g.desk, g.desk_done) = (true, true);
            out.push(Act::Desk(false));
        }
    }

    fn mute(&mut self, s: &Snap, set: &Set, out: &mut Vec<Act>) {
        let mut want: Vec<Id> = Vec::new();
        if let (true, Some(g)) = (set.on, &self.game) {
            let rules = set.rules.iter().filter(|r| r.mode == Mode::Mute).map(|r| &r.exe);
            let hidden = g.items.iter().filter(|i| match i.st { St::Hidden => true, St::Left(w) => w.soft() || (set.hard && !matches!(w, Why::Kept(_))), _ => false }).map(|i| &i.exe);
            for exe in rules.chain(hidden) { for p in group(exe, &s.procs) { if !want.contains(&p.id) && keep(p, &g.ids, &s.procs, &set.win).is_none() { want.push(p.id); } } }
            // Игра закрылась, и тот, кто её открыл, больше не под защитой. Новых не приглушаем: следующую игру могут открыть из него же
            if g.ids.is_empty() { want.retain(|id| self.muted.contains(id)); }
        }
        self.muted.retain(|id| s.procs.iter().any(|p| p.id == *id));
        for id in self.muted.iter().filter(|i| !want.contains(i)) { out.push(Act::Unmute(*id)); }
        for id in want.iter().filter(|i| !self.muted.contains(i)) { out.push(Act::Mute(*id)); }
        self.muted = want;
    }

    fn finish(&mut self, s: &Snap, out: &mut Vec<Act>) {
        let Some(mut g) = self.game.take() else { return };
        for id in self.muted.drain(..) { out.push(Act::Unmute(id)); }
        if g.desk { out.push(Act::Desk(true)); }
        let mut say = Vec::new();
        for i in &mut g.items {
            // игру закрыли раньше, чем все успели уйти
            if matches!(i.st, St::Ended(_) | St::Forced(_)) { i.st = St::Asked(0.0); }
            settle(i, s, |_| true);
            match &i.st {
                // открытое самим человеком второй раз не открываем
                St::Closed => {
                    if !opened(&i.exe, s) { out.extend(i.saved.iter().cloned().map(Act::Open)); }
                    self.left.retain(|l| key(&l.exe) != key(&i.exe));
                }
                St::Left(Why::Tray) if browser(&i.exe) => {
                    if !opened(&i.exe, s) { out.extend(i.saved.iter().cloned().map(Act::Open)); say.push((i.exe.clone(), Why::Tabs)); }
                    self.left.retain(|l| key(&l.exe) != key(&i.exe));
                }
                St::Left(w) => {
                    // о том, что не изменится от игры к игре, хватит одного раза
                    let once = w.soft() || matches!(w, Why::Kept(_));
                    let quiet = matches!(w, Why::Kept(k) if !matches!(k, Keep::Launcher | Keep::Foreign));
                    if quiet || (once && self.told.contains(&key(&i.exe))) { continue; }
                    if once { self.told.push(key(&i.exe)); }
                    say.push((i.exe.clone(), *w));
                }
                _ => {}
            }
        }
        // закрытое до сбоя предлагали посреди этой игры: теперь самое время
        if self.left.iter().any(|l| l.asked < ASKS) { self.offered = false; }
        if !say.is_empty() { out.push(Act::Say(say)); }
        out.push(Act::Event(false, ((g.last - g.from) / 60.0).round().max(0.0) as u64));
    }

    fn offer(&mut self, s: &Snap, out: &mut Vec<Act>) {
        self.offered = true;
        self.left.retain(|e| e.asked < ASKS && !opened(&e.exe, s));
        if self.left.is_empty() { return; }
        for e in &mut self.left { e.asked += 1; }
        out.push(Act::Offer(self.left.clone()));
    }

    fn list(&self) -> Vec<Saved> { list(&self.left, &self.game) }
    fn save(&mut self, out: &mut Vec<Act>) {
        let l = self.list();
        if l != self.saved { self.saved = l; out.push(Act::Save(self.saved.clone())); }
    }
}

/// Программа уже открыта. Браузер бывает и без окон, в фоне: для человека он закрыт
fn opened(exe: &str, s: &Snap) -> bool {
    let k = key(exe);
    s.procs.iter().any(|p| p.ours && key(&p.exe) == k && (!browser(exe) || s.wins.iter().any(|w| w.pid == p.id.0)))
}

/// Жёсткий режим: просим закрыться всех, у кого есть окна. Тех, кто сказал «нет» или хранит несохранённое, оставляем приглушёнными
fn hard(g: &mut Session, now: f64, s: &Snap, set: &Set, close: &mut Vec<Act>) {
    // «Приглушить» в своём списке — это просьба не закрывать
    let quiet = |exe: &str| set.rules.iter().any(|r| r.mode == Mode::Mute && key(&r.exe) == key(exe));
    for exe in everyone(&g.ids, &s.procs, &set.win, &set.spare) {
        if g.items.iter().any(|i| key(&i.exe) == key(&exe)) || quiet(&exe) { continue; }
        let grp = group(&exe, &s.procs);
        let ids: Vec<Id> = grp.iter().map(|p| p.id).collect();
        let mut item = Item { exe: exe.clone(), ids, saved: Vec::new(), st: St::Hidden };
        let wins: Vec<&Win> = s.wins.iter().filter(|w| item.ids.iter().any(|i| i.0 == w.pid)).collect();
        if grp.iter().any(|p| keep(p, &g.ids, &s.procs, &set.win).is_some()) { item.st = St::Left(Why::Kept(Keep::Game)); }
        // без окон работают помощники и серверы: просить их некого, а вернуть их, как было, не вышло бы
        else if !can_close(&exe) || !item.ids.iter().any(|i| s.gui.contains(&i.0)) { }
        else if wins.iter().any(|w| w.soft == Some(Why::Console)) { item.st = St::Left(Why::Console); }
        else if wins.iter().any(|w| unsaved(&w.title)) { item.st = St::Left(Why::Unsaved); }
        else if wins.iter().any(|w| w.stuck) { item.st = St::Left(Why::Busy); }
        else {
            item.saved = starts(&exe, &s.procs).into_iter().map(|(exe, args)| Saved { exe, args, asked: 0 }).filter(|e| saved_ok(e, &set.win)).collect();
            // браузер без окон живёт в фоне: открытый обратно, он показал бы окно, которого не было
            let unseen = browser(&exe) && wins.is_empty();
            if unseen { item.saved.clear(); }
            if item.saved.is_empty() && !unseen { item.st = St::Left(Why::Many); } else { item.st = St::Ended(now); close.push(Act::End(item.ids.clone())); }
        }
        g.items.push(item);
    }
}

/// закрытие в жёстком режиме: сначала само, потом силой, но только если окон уже не осталось
fn force(i: &mut Item, now: f64, s: &Snap, out: &mut Vec<Act>) {
    let (t, forced) = match i.st { St::Ended(t) => (t, false), St::Forced(t) => (t, true), _ => return };
    let alive: Vec<Id> = i.ids.iter().filter(|id| s.procs.iter().any(|p| p.id == **id)).copied().collect();
    if alive.is_empty() { i.st = St::Closed; return; }
    if now - t < FORCE { return; }
    if forced || s.wins.iter().any(|w| alive.iter().any(|id| id.0 == w.pid)) { i.st = St::Left(Why::Refused); return; }
    i.st = St::Forced(now);
    out.push(Act::Kill(alive));
}

/// чем кончилась просьба закрыться; late — ждать больше нечего
fn settle(i: &mut Item, s: &Snap, late: impl Fn(f64) -> bool) {
    // отказавшаяся могла закрыться позже, когда человек ответил на её вопрос, а оставшаяся без окон — когда дописала своё.
    // Живущую в трее знаем по имени: её оттуда закрывает сам человек
    let t = match i.st { St::Asked(t) => t, St::Left(Why::Refused) => f64::MAX, St::Left(Why::Tray) if !trays(&i.exe) => f64::MAX, _ => return };
    // помощник из папки программы может её пережить
    let k = key(&i.exe);
    let alive = s.procs.iter().any(|p| i.ids.contains(&p.id) && key(&p.exe) == k);
    if !alive { i.st = St::Closed; } else if late(t) && i.st != St::Left(Why::Tray) {
        i.st = St::Left(if s.wins.iter().any(|w| i.ids.iter().any(|id| id.0 == w.pid)) { Why::Refused } else { Why::Tray });
    }
}

fn list(left: &[Saved], g: &Option<Session>) -> Vec<Saved> {
    let mut v = left.to_vec();
    if let Some(g) = g { for i in &g.items { if matches!(i.st, St::Asked(_) | St::Ended(_) | St::Forced(_) | St::Closed | St::Left(Why::Refused)) || (i.st == St::Left(Why::Tray) && !trays(&i.exe)) { for e in &i.saved { if !v.iter().any(|x| x.exe == e.exe && x.args == e.args) { v.push(e.clone()); } } } } }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: &str = r"D:\Steam\steamapps\common\Portal 2\portal2.exe";
    const EDIT: &str = r"C:\Apps\Edit\edit.exe";
    const CHAT: &str = r"C:\Apps\Chat\chat.exe";

    /// учебный компьютер
    struct Pc { t: f64, s: Snap, set: Set, plan: Plan, log: Vec<Act>, next: u32 }

    impl Pc {
        fn new(rules: &[(&str, Mode)]) -> Pc {
            let mut pc = Pc { t: 0.0, s: Snap::default(), set: Set { on: true, rules: rules.iter().map(|r| Rule { exe: r.0.into(), mode: r.1 }).collect(), win: r"C:\Windows".into(), ..Default::default() }, plan: Plan::new(0.0, vec![]), log: vec![], next: 10 };
            pc.run(r"C:\Windows\explorer.exe", "");
            pc
        }
        fn run(&mut self, exe: &str, title: &str) -> u32 {
            self.next += 1;
            self.s.procs.push(Proc { id: (self.next, self.next as u64), ppid: 11, exe: exe.into(), ours: true, cmd: format!("\"{exe}\" -a") });
            if !title.is_empty() { self.window(self.next, title); }
            self.next
        }
        fn window(&mut self, pid: u32, title: &str) { self.s.wins.push(Win { pid, title: title.into(), stuck: false, soft: None }); }
        fn play(&mut self, exe: &str, name: &str) -> u32 { let p = self.run(exe, name); self.front(p, name); p }
        fn front(&mut self, pid: u32, name: &str) { self.s.front = pid; self.s.game = (!name.is_empty()).then(|| name.to_string()); }
        fn kill(&mut self, pid: u32) { self.s.procs.retain(|p| p.id.0 != pid); self.s.wins.retain(|w| w.pid != pid); if self.s.front == pid { self.front(11, ""); } }
        /// прошло столько секунд; программы, которых попросили, закрываются, кроме stay
        fn wait(&mut self, secs: f64, stay: &[u32]) -> Vec<Act> {
            let (from, end) = (self.log.len(), self.t + secs);
            while self.t < end {
                self.t += 2.0;
                self.s.shown = Some(self.s.wins.iter().map(|w| w.pid).collect());
                let a = self.plan.step(self.t, &self.s, &self.set);
                for x in &a { if let Act::Close(v) = x { for i in v { if !stay.contains(&i.0) { self.kill(i.0); } } } }
                self.log.extend(a);
            }
            self.log[from..].to_vec()
        }
        /// оболочка упала и поднялась: из прошлого осталось только записанное
        fn crash(&mut self) {
            let last = self.log.iter().rev().find_map(|a| if let Act::Save(v) = a { Some(v.clone()) } else { None }).unwrap_or_default();
            self.plan = Plan::new(self.t, store_from(&store_to(&last, &[]), &self.set.win).0);
        }
    }

    // ---------------- жёсткий режим

    const CORD: &str = r"C:\Users\M\AppData\Local\Discord\app-1.0.9187\Discord.exe";
    const TRAY: &str = r"C:\Apps\Tray\tray.exe";

    impl Pc {
        fn hard() -> Pc { let mut pc = Pc::new(&[]); pc.set.hard = true; pc.set.desk = true; pc.set.spare = SPARE.iter().map(|s| s.to_string()).collect(); pc }
        /// программа со своими окнами; без заголовка — спрятанными
        fn app(&mut self, exe: &str, title: &str) -> u32 { let p = self.run(exe, title); self.s.gui.push(p); p }
        /// время идёт; просьбу закрыться выполняют все, кроме stay
        fn pass(&mut self, secs: f64, stay: &[u32]) -> Vec<Act> {
            let (from, end) = (self.log.len(), self.t + secs);
            while self.t < end {
                self.t += 2.0;
                let a = self.plan.step(self.t, &self.s, &self.set);
                for x in &a { match x { Act::End(v) => for i in v { if !stay.contains(&i.0) { self.kill(i.0); } }, Act::Kill(v) => for i in v { self.kill(i.0); }, _ => {} } }
                self.log.extend(a);
            }
            self.log[from..].to_vec()
        }
    }

    #[test]
    fn hard_closes_all_but_spared() {
        let mut pc = Pc::hard();
        let (chat, cord, mouse) = (pc.app(CHAT, "Чат"), pc.app(CORD, "Discord"), pc.app(r"C:\Program Files\LGHUB\lghub.exe", "G HUB"));
        let tray = pc.app(TRAY, "");
        let server = pc.run(r"C:\Apps\Srv\srv.exe", "");
        let game = pc.play(GAME, "Portal 2");
        pc.s.gui.push(game);
        let a = pc.pass(30.0, &[tray]);
        let asked: Vec<u32> = a.iter().filter_map(|x| if let Act::End(v) = x { Some(v.iter().map(|i| i.0)) } else { None }).flatten().collect();
        assert!(asked.contains(&chat) && asked.contains(&tray) && asked.len() == 2, "{asked:?}");
        assert!(![cord, mouse, server, game].iter().any(|p| asked.contains(p)));
        // ушедшая в трей согласилась закрыться, но осталась: завершаем её
        assert!(a.iter().any(|x| matches!(x, Act::Kill(v) if v.len() == 1 && v[0].0 == tray)));
        // без окон вернуть, как было, нельзя: только приглушаем
        assert!(a.iter().any(|x| matches!(x, Act::Mute(i) if i.0 == server)) && !a.iter().any(|x| matches!(x, Act::Mute(i) if i.0 == cord || i.0 == mouse)));
        // рабочий стол последним и один раз
        let at = |f: &dyn Fn(&Act) -> bool| a.iter().position(f).unwrap();
        assert!(at(&|x| matches!(x, Act::Desk(false))) > at(&|x| matches!(x, Act::Kill(_))));
        assert_eq!(a.iter().filter(|x| matches!(x, Act::Desk(_))).count(), 1);
        pc.kill(game);
        let b = pc.pass(4.0, &[]);
        assert_eq!(b.iter().filter(|x| matches!(x, Act::Desk(true))).count(), 1, "стол возвращается сразу");
        let c = pc.pass(20.0, &[]);
        assert_eq!(opens(&c), vec![CHAT, TRAY]);
        assert!(!c.iter().any(|x| matches!(x, Act::Desk(_))));
    }

    #[test]
    fn hard_never_forces_a_refusal() {
        let mut pc = Pc::hard();
        let (dirty, no) = (pc.app(EDIT, "*Без имени"), pc.app(CHAT, "Чат"));
        let game = pc.play(GAME, "Portal 2");
        while !pc.log.iter().any(|a| matches!(a, Act::End(_))) { pc.pass(2.0, &[no]); assert!(pc.t < 60.0); }
        pc.plan.refused(no);
        // окно спряталось, но ответ был «нет»
        pc.s.wins.retain(|w| w.pid != no);
        let a = pc.pass(30.0, &[no]);
        assert!(!pc.log.iter().any(|x| matches!(x, Act::Kill(_)) || matches!(x, Act::End(v) if v.iter().any(|i| i.0 == dirty))));
        for p in [dirty, no] { assert!(pc.log.iter().any(|x| matches!(x, Act::Mute(i) if i.0 == p)), "{p}"); }
        assert!(a.iter().any(|x| matches!(x, Act::Desk(false))));
        pc.kill(game);
        let b = pc.pass(20.0, &[]);
        assert!(opens(&b).is_empty());
        assert!(b.iter().any(|x| matches!(x, Act::Say(v) if v.len() == 2)));
    }

    #[test]
    fn hard_game_ends_while_closing() {
        let mut pc = Pc::hard();
        let slow = pc.app(TRAY, "");
        let game = pc.play(GAME, "Portal 2");
        while !pc.log.iter().any(|a| matches!(a, Act::End(_))) { pc.pass(2.0, &[slow]); assert!(pc.t < 60.0); }
        pc.kill(game);
        pc.pass(6.0, &[slow]);
        pc.kill(slow);
        assert_eq!(opens(&pc.pass(20.0, &[])), vec![TRAY]);
        assert!(!pc.log.iter().any(|x| matches!(x, Act::Desk(_))));
    }

    #[test]
    fn hard_store_game_keeps_the_desktop() {
        let mut pc = Pc::hard();
        pc.play(r"C:\Program Files\WindowsApps\Game_1.0_x64__8w\game.exe", "Игра");
        assert!(!pc.pass(40.0, &[]).iter().any(|x| matches!(x, Act::Desk(_))));
    }

    fn saved(exe: &str) -> Saved { Saved { exe: exe.into(), args: "-a".into(), asked: 0 } }
    fn opens(v: &[Act]) -> Vec<&str> { v.iter().filter_map(|a| if let Act::Open(s) = a { Some(s.exe.as_str()) } else { None }).collect() }
    fn closes(v: &[Act]) -> usize { v.iter().filter(|a| matches!(a, Act::Close(_))).count() }

    #[test]
    fn closes_and_returns() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close), (CHAT, Mode::Mute)]);
        let (e, c) = (pc.run(EDIT, "Письмо"), pc.run(CHAT, "Чат"));
        assert!(!pc.plan.busy());
        let g = pc.play(GAME, "Portal 2");
        assert_eq!(pc.wait(8.0, &[]), []);
        // запись раньше закрытия
        assert_eq!(pc.wait(6.0, &[]), [Act::Event(true, 0), Act::Save(vec![saved(EDIT)]), Act::Close(vec![(e, e as u64)]), Act::Mute((c, c as u64))]);
        assert_eq!(pc.wait(600.0, &[]), []);
        assert_eq!(pc.plan.counts(&pc.s), (1, 1));
        pc.kill(g);
        assert_eq!(pc.wait(12.0, &[]), []);
        assert_eq!(pc.wait(6.0, &[]), [Act::Unmute((c, c as u64)), Act::Open(saved(EDIT)), Act::Event(false, 10), Act::Save(vec![])]);
        assert!(!pc.plan.busy());
        assert_eq!(pc.wait(60.0, &[]), []);
    }

    #[test]
    fn off_or_empty_does_nothing() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close), (CHAT, Mode::Mute)]);
        pc.set.on = false;
        pc.run(EDIT, "Письмо");
        pc.run(CHAT, "Чат");
        let g = pc.play(GAME, "Portal 2");
        assert_eq!(pc.wait(60.0, &[]), [Act::Event(true, 0)]);
        // включили из игровой панели посреди игры
        pc.set.on = true;
        assert_eq!(pc.wait(2.0, &[]).len(), 3);
        // передумали: приглушённое возвращается сразу, закрытое — после игры
        pc.set.on = false;
        assert!(matches!(pc.wait(2.0, &[])[..], [Act::Unmute(_)]));
        pc.kill(g);
        assert_eq!(opens(&pc.wait(20.0, &[])), [EDIT]);
    }

    #[test]
    fn short_look_is_not_a_game() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(6.0, &[]);
        pc.front(11, "");
        assert_eq!(pc.wait(30.0, &[]), []);
        // мигнувший кадр без игры отсчёт не сбивает
        pc.front(g, "Portal 2");
        pc.wait(4.0, &[]);
        pc.front(11, "");
        pc.wait(2.0, &[]);
        pc.front(g, "Portal 2");
        assert_eq!(closes(&pc.wait(6.0, &[])), 1);
    }

    #[test]
    fn alt_tab_is_not_the_end() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(14.0, &[]);
        pc.front(11, "");
        assert_eq!(pc.wait(900.0, &[]), []);
        // за это время программу открыли снова: второй раз её не закрываем и не открываем
        pc.run(EDIT, "Письмо");
        pc.front(g, "Portal 2");
        assert_eq!(pc.wait(60.0, &[]), []);
        pc.kill(g);
        assert_eq!(opens(&pc.wait(20.0, &[])), [""; 0]);
    }

    /// игру закрыли, но её процесс остался в фоне
    #[test]
    fn game_without_windows_is_over() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(20.0, &[]);
        assert!(pc.plan.playing().is_some());
        // окно пропало ненадолго: загрузка или смена режима экрана
        pc.s.wins.retain(|w| w.pid != g);
        pc.front(11, "");
        pc.wait(UNSEEN - 4.0, &[]);
        pc.window(g, "Portal 2");
        pc.wait(GRACE + UNSEEN, &[]);
        assert!(pc.plan.playing().is_some());
        // а теперь насовсем
        pc.s.wins.retain(|w| w.pid != g);
        let a = pc.wait(UNSEEN + GRACE + 6.0, &[]);
        assert!(pc.plan.playing().is_none() && a.iter().any(|x| matches!(x, Act::Event(false, _))) && a.iter().any(|x| matches!(x, Act::Open(_))));
        // открыли снова из того же процесса
        pc.window(g, "Portal 2");
        pc.front(g, "Portal 2");
        pc.wait(20.0, &[]);
        assert!(pc.plan.playing().is_some());
    }

    #[test]
    fn restart_and_launcher() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let a = pc.play(r"D:\Steam\steamapps\common\Portal 2\launcher.exe", "Portal 2");
        assert_eq!(closes(&pc.wait(20.0, &[])), 1);
        // лаунчер открыл игру и ушёл
        let b = pc.play(GAME, "Portal 2");
        pc.wait(4.0, &[]);
        pc.kill(a);
        assert_eq!(pc.wait(60.0, &[]), []);
        // перезапуск игры
        pc.kill(b);
        pc.wait(8.0, &[]);
        let c = pc.play(GAME, "Portal 2");
        assert_eq!(pc.wait(60.0, &[]), []);
        pc.kill(c);
        assert_eq!(opens(&pc.wait(20.0, &[])), [EDIT]);
    }

    #[test]
    fn two_games_in_a_row() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let a = pc.play(GAME, "Portal 2");
        pc.wait(20.0, &[]);
        pc.kill(a);
        pc.wait(10.0, &[]);
        // вторая открылась под конец отсрочки: программы между играми не мелькают
        let b = pc.play(r"D:\Epic Games\Hades\Hades.exe", "Hades");
        assert_eq!(pc.wait(60.0, &[]), []);
        assert_eq!(pc.plan.playing(), Some("Hades"));
        pc.kill(b);
        assert_eq!(opens(&pc.wait(20.0, &[])), [EDIT]);
        // вторая после перерыва — всё сначала
        pc.run(EDIT, "Письмо");
        pc.play(GAME, "Portal 2");
        assert_eq!(closes(&pc.wait(20.0, &[])), 1);
    }

    #[test]
    fn crash_offers_and_never_opens_itself() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(20.0, &[]);
        pc.crash();
        // игра ещё идёт: молчим
        let a = pc.wait(120.0, &[]);
        assert_eq!((a, closes(&pc.log)), (vec![Act::Event(true, 0)], 1));
        pc.kill(g);
        let a = pc.wait(60.0, &[]);
        let asked = Saved { asked: 1, ..saved(EDIT) };
        assert_eq!(a, [Act::Event(false, 2), Act::Offer(vec![asked.clone()]), Act::Save(vec![asked.clone()])]);
        // не ответили, перезагрузились: предложим ещё дважды и перестанем
        for n in 2..=3 { pc.crash(); assert_eq!(pc.wait(60.0, &[])[0], Act::Offer(vec![Saved { asked: n, ..asked.clone() }])); }
        assert_eq!(pc.plan.accept(&pc.s), [Act::Open(Saved { asked: 3, ..asked }), Act::Save(vec![])]);
        pc.crash();
        assert_eq!(pc.wait(60.0, &[]), []);
    }

    #[test]
    fn crash_but_already_open() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(20.0, &[]);
        pc.kill(g);
        pc.crash();
        pc.run(EDIT, "Письмо");
        assert_eq!(pc.wait(60.0, &[]), [Act::Save(vec![])]);
    }

    #[test]
    fn refusals() {
        let two = r"C:\Apps\Two\two.exe";
        let three = r"C:\Apps\Three\three.exe";
        let mut pc = Pc::new(&[(EDIT, Mode::Close), (CHAT, Mode::Close), (two, Mode::Close), (three, Mode::Close)]);
        let (e, c, t) = (pc.run(EDIT, "*Письмо"), pc.run(CHAT, "Чат"), pc.run(two, "Док"));
        let h = pc.run(three, "");
        let g = pc.play(GAME, "Portal 2");
        let a = pc.wait(14.0, &[c, t]);
        // с несохранённым не трогаем вовсе; без окон — только приглушаем
        assert_eq!(a, [Act::Event(true, 0), Act::Save(vec![saved(CHAT), saved(two)]), Act::Close(vec![(c, c as u64)]), Act::Close(vec![(t, t as u64)]), Act::Mute((h, h as u64))]);
        // чат ушёл в трей, документ спрашивает о сохранении. Чат может ещё и закрыться, поэтому запись о нём остаётся до конца игры
        pc.s.wins.retain(|w| w.pid != c);
        let a = pc.wait(30.0, &[]);
        assert_eq!(a, [Act::Mute((c, c as u64))]);
        pc.kill(g);
        let a = pc.wait(20.0, &[]);
        assert_eq!(a.last(), Some(&Act::Save(vec![])));
        assert!(a.contains(&Act::Say(vec![(EDIT.into(), Why::Unsaved), (CHAT.into(), Why::Tray), (two.into(), Why::Refused)])), "{a:?}");
        assert_eq!(opens(&a), [""; 0]);
        assert!(pc.s.procs.iter().any(|p| p.id.0 == e));
        // в следующий раз о трее уже не говорим
        let g = pc.play(GAME, "Portal 2");
        pc.wait(60.0, &[c, t]);
        pc.kill(g);
        assert!(pc.wait(20.0, &[]).contains(&Act::Say(vec![(EDIT.into(), Why::Unsaved), (two.into(), Why::Refused)])));
    }

    #[test]
    fn answered_later() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        let e = pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(60.0, &[e]);
        // во время Alt+Tab человек сохранил, и программа закрылась
        pc.kill(e);
        pc.wait(60.0, &[]);
        pc.kill(g);
        let a = pc.wait(20.0, &[]);
        assert_eq!(opens(&a), [EDIT]);
        assert!(!a.iter().any(|x| matches!(x, Act::Say(_))));
    }

    #[test]
    fn no_record_no_closing() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        let e = pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(12.0, &[e]);
        // и в следующую запись эта программа не попадёт: она осталась открытой
        assert_eq!(pc.plan.abort(), []);
        assert_eq!(pc.wait(60.0, &[]), []);
        pc.kill(g);
        assert_eq!(pc.wait(20.0, &[]), [Act::Event(false, 1)]);
    }

    #[test]
    fn launcher_stays() {
        let steam = r"D:\Steam\steam.exe";
        let hub = r"C:\Play\hub.exe";
        let mut pc = Pc::new(&[(steam, Mode::Close), (hub, Mode::Close)]);
        pc.run(steam, "Steam");
        let h = pc.run(hub, "Игры");
        let g = pc.play(GAME, "Portal 2");
        // игру открыла программа из списка
        if let Some(p) = pc.s.procs.last_mut() { p.ppid = h; }
        assert_eq!(pc.wait(60.0, &[]), [Act::Event(true, 0)]);
        pc.kill(g);
        assert_eq!(pc.wait(20.0, &[]), [Act::Say(vec![(steam.into(), Why::Kept(Keep::Launcher)), (hub.into(), Why::Kept(Keep::Launcher))]), Act::Event(false, 1)]);
    }

    #[test]
    fn slow_close_still_returns() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        let e = pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(14.0, &[e]);
        // окно уже закрылось, а процесс ещё дописывает своё
        pc.s.wins.retain(|w| w.pid != e);
        pc.wait(30.0, &[e]);
        pc.kill(e);
        pc.wait(10.0, &[]);
        pc.kill(g);
        assert_eq!(opens(&pc.wait(20.0, &[])), [EDIT]);
    }

    #[test]
    fn helper_left_behind_is_not_the_program() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        let e = pc.run(EDIT, "Письмо");
        let h = pc.run(r"C:\Apps\Edit\sync.exe", "");
        if let Some(p) = pc.s.procs.last_mut() { p.ppid = e; }
        let g = pc.play(GAME, "Portal 2");
        // сама программа закрылась, её помощник остался
        pc.wait(60.0, &[h]);
        pc.kill(g);
        assert_eq!(opens(&pc.wait(20.0, &[])), [EDIT]);
    }

    #[test]
    fn browser_left_in_background_returns() {
        let web = r"C:\Program Files\Edge\msedge.exe";
        let mut pc = Pc::new(&[(web, Mode::Close)]);
        let b = pc.run(web, "Почта");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(14.0, &[b]);
        pc.s.wins.retain(|w| w.pid != b);
        pc.wait(60.0, &[b]);
        pc.kill(g);
        assert_eq!(opens(&pc.wait(20.0, &[])), [web]);
        // человек уже открыл окно сам: второе ни к чему
        let g = pc.play(GAME, "Portal 2");
        pc.window(b, "Почта");
        pc.wait(14.0, &[b]);
        pc.s.wins.retain(|w| w.pid != b);
        pc.wait(60.0, &[b]);
        pc.window(b, "Почта");
        pc.kill(g);
        assert_eq!(opens(&pc.wait(20.0, &[])), [""; 0]);
    }

    #[test]
    fn browser_with_two_windows_stays() {
        let web = r"C:\Program Files\Google\chrome.exe";
        let mut pc = Pc::new(&[(web, Mode::Close)]);
        let b = pc.run(web, "Почта");
        pc.window(b, "Музыка");
        pc.play(GAME, "Portal 2");
        let a = pc.wait(20.0, &[]);
        assert_eq!((closes(&a), a.contains(&Act::Mute((b, b as u64)))), (0, true), "{a:?}");
    }

    #[test]
    fn launcher_is_not_muted_between_games() {
        let steam = r"D:\Steam\steam.exe";
        let hub = r"C:\Play\hub.exe";
        let mut pc = Pc::new(&[(steam, Mode::Mute), (hub, Mode::Mute)]);
        pc.run(steam, "Steam");
        let h = pc.run(hub, "Игры");
        let g = pc.play(GAME, "Portal 2");
        if let Some(p) = pc.s.procs.last_mut() { p.ppid = h; }
        let a = pc.wait(20.0, &[]);
        pc.kill(g);
        // следующая игра, открытая из приглушённого лаунчера, получила бы его низкий приоритет
        let b = pc.wait(12.0, &[]);
        assert!(!a.iter().chain(&b).any(|a| matches!(a, Act::Mute(_))), "{a:?} {b:?}");
    }

    #[test]
    fn offers_again_after_the_game() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(20.0, &[]);
        // оболочка перезапустилась, пока игра свёрнута
        pc.front(11, "");
        pc.crash();
        pc.wait(40.0, &[]);
        pc.front(g, "Portal 2");
        pc.wait(60.0, &[]);
        pc.kill(g);
        assert!(pc.wait(40.0, &[]).iter().any(|a| matches!(a, Act::Offer(_))));
    }

    #[test]
    fn program_from_the_list_is_not_a_game() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close), (CHAT, Mode::Close)]);
        pc.run(CHAT, "Чат");
        let e = pc.run(EDIT, "Письмо");
        // редактор развернули на весь экран
        pc.front(e, "Edit");
        assert_eq!(pc.wait(60.0, &[]), []);
    }

    #[test]
    fn window_that_must_not_close() {
        for why in [Why::Desk, Why::Console] {
            let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
            let e = pc.run(EDIT, "Письмо");
            pc.window(e, "Второе");
            if let Some(w) = pc.s.wins.last_mut() { w.soft = Some(why); }
            let g = pc.play(GAME, "Portal 2");
            let a = pc.wait(20.0, &[]);
            assert_eq!((closes(&a), a.contains(&Act::Mute((e, e as u64)))), (0, true), "{a:?}");
            pc.kill(g);
            let a = pc.wait(20.0, &[]);
            assert!(a.contains(&Act::Say(vec![(EDIT.into(), why)])) && opens(&a).is_empty(), "{a:?}");
        }
    }

    #[test]
    fn failed_opening_is_not_forgotten() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        pc.run(EDIT, "Письмо");
        let g = pc.play(GAME, "Portal 2");
        pc.wait(20.0, &[]);
        pc.kill(g);
        assert_eq!(opens(&pc.wait(20.0, &[])), [EDIT]);
        // Проводник в это время перезапускался
        assert_eq!(pc.plan.put_back(saved(EDIT)), [saved(EDIT)]);
        let asked = Saved { asked: 1, ..saved(EDIT) };
        assert_eq!(pc.wait(10.0, &[]), [Act::Offer(vec![asked.clone()]), Act::Save(vec![asked.clone()])]);
        assert_eq!(pc.plan.accept(&pc.s), [Act::Open(asked), Act::Save(vec![])]);
    }

    #[test]
    fn too_many_copies_stay() {
        let mut pc = Pc::new(&[(EDIT, Mode::Close)]);
        for i in 0..9 { pc.run(EDIT, "Письмо"); if let Some(p) = pc.s.procs.last_mut() { p.cmd = format!("\"{EDIT}\" {i}.txt"); } }
        pc.play(GAME, "Portal 2");
        assert_eq!(closes(&pc.wait(20.0, &[])), 0);
    }
}
