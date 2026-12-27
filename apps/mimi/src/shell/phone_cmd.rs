//! Команды с телефона. По умолчанию выключены: их включают в окне оболочки. Каждую команду телефон подписывает после
//! отпечатка, лица или PIN, подпись годится один раз, а выполняется команда без прав администратора.

use super::*;

/// заголовок уведомления на компьютере; самому телефону о его же команде не сообщаем
pub const FROM: &str = "Команда с телефона";
/// число для подписи ждёт человека столько
const LIFE: Duration = Duration::from_secs(120);
const LONG: Duration = Duration::from_secs(300);
const OUT: usize = 200_000;
const PIECE: usize = 16_000;

/// команда выполняется одна: число, с которым её подписали, и чем её остановить
static NOW: Mutex<Option<(String, String, spawn::Kill)>> = Mutex::new(None);
fn now<R>(f: impl FnOnce(&mut Option<(String, String, spawn::Kill)>) -> R) -> R { f(&mut NOW.lock().unwrap_or_else(|e| e.into_inner())) }

fn signed_data(ask: &crypt::Key, text: &str) -> Option<Vec<u8>> { Some([&b"mimi cmd 1"[..], ask, &crypt::sha256(&[text.as_bytes()])?].concat()) }

/// та ли это команда, которую человек подтвердил на телефоне
fn may(ask: Option<(crypt::Key, Instant)>, a: &J, key: Option<crypt::Point>) -> Result<(), &'static str> {
    let text = a.str("text");
    if text.trim().is_empty() || text.len() > 2000 || text.chars().any(char::is_control) { return Err("Такую команду компьютер не примет"); }
    let Some((ask, _)) = ask.filter(|q| q.1.elapsed() < LIFE && crypt::unb64n::<32>(a.str("ask")) == Some(q.0)) else { return Err("Команда устарела, отправь её ещё раз") };
    let Some(key) = key else { return Err("На телефоне не было блокировки экрана. Поставь её и подключи телефон заново") };
    if signed_data(&ask, text).is_some_and(|d| crypt::unb64(a.str("sig")).is_some_and(|s| crypt::signed(&key, &d, &s))) { Ok(()) } else { Err("Телефон не подтвердил, что это ты") }
}

impl Desk {
    /// новое число для подписи; прежнее у этого телефона пропадает
    pub(super) fn cmd_ask(&mut self, from: &str) -> J {
        if !store::cmd() { return no("Команды выключены в окне «Mimi на телефоне» на компьютере"); }
        let Some(k) = crypt::random::<32>() else { return no("Windows не дала случайных чисел") };
        self.cmds.insert(from.into(), (k, Instant::now()));
        obj! { "ok" => true, "ask" => crypt::b64(&k) }
    }

    pub(super) fn cmd(&mut self, from: &str, a: &J) -> J {
        let ask = self.cmds.remove(from);
        if !store::cmd() { return no("Команды выключены в окне «Mimi на телефоне» на компьютере"); }
        let Some(phone) = sh(|s| s.phones.iter().find(|p| p.id == from).cloned()) else { return no("Телефон отвязан") };
        if let Err(e) = may(ask, a, phone.sign) { return no(e); }
        let (text, id) = (a.str("text").to_string(), a.str("ask").to_string());
        let r = now(|n| {
            if n.is_some() { return Err("Прошлая команда ещё выполняется".to_string()); }
            let (run, kill) = spawn::command(&text)?;
            *n = Some((from.into(), id.clone(), kill));
            Ok(run)
        });
        let run = match r { Ok(r) => r, Err(e) => { log(&format!("phone-cmd: {e}")); return no(&e); } };
        sh(|s| s.says.push((format!("{FROM} {}", phone.name).trim().to_string(), text.chars().take(200).collect(), "phone".into())));
        poke();
        let from = from.to_string();
        std::thread::spawn(move || {
            let allowed = || store::cmd() && sh(|s| s.phones.iter().any(|p| p.id == from));
            let (code, why) = watch(run, allowed, |t| send(&from, obj! { "ev" => "cmd", "id" => &id, "out" => t }));
            now(|n| *n = None);
            send(&from, obj! { "ev" => "cmd", "id" => &id, "done" => true, "code" => code as f64, "why" => why });
        });
        yes()
    }

    /// остановить можно только свою команду
    pub(super) fn cmd_stop(&self, from: &str, a: &J) -> J {
        now(|n| match n { Some((f, id, k)) if f == from && id == a.str("ask") => { k.now(); yes() } _ => no("Команда уже закончилась") })
    }
}

/// отдавать вывод по мере появления, пока команда не закончится. Возвращает её код и причину, если её остановила Mimi
fn watch(run: spawn::Run, allowed: impl Fn() -> bool, mut say: impl FnMut(String)) -> (i32, &'static str) {
    let (tx, rx) = sync_channel::<Vec<u8>>(16);
    let mut from = run.from;
    std::thread::spawn(move || { let mut b = [0u8; 4096]; while let Ok(n) = from.read(&mut b) { if n == 0 || tx.send(b[..n].to_vec()).is_err() { return; } } });
    let (t, mut buf, mut sent, mut why) = (Instant::now(), Vec::new(), 0, "");
    let mut code = None;
    loop {
        // канал остаётся открытым, если команда запустила программу с окном: ждём саму команду, а не его
        let mut open = true;
        let end = Instant::now() + Duration::from_millis(300);
        while buf.len() < PIECE {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) { Ok(b) => buf.extend(b), Err(e) => { open = e == RecvTimeoutError::Timeout; break; } }
        }
        let last = code.is_some() && (buf.len() < PIECE || !open);
        // буква могла прийти не целиком
        let keep = match std::str::from_utf8(&buf) { Err(e) if e.error_len().is_none() && !last => e.valid_up_to(), _ => buf.len() };
        let piece: Vec<u8> = buf.drain(..keep).collect();
        if !piece.is_empty() && sent < OUT {
            sent += piece.len();
            say(decode_console(&piece).replace("\r\n", "\n"));
            if sent >= OUT { say("\n… дальше вывод не показан: он слишком длинный\n".into()); }
        }
        if last { return (code.unwrap_or(-1), why); }
        if code.is_none() {
            if why.is_empty() && t.elapsed() > LONG { why = "Команда шла дольше пяти минут, Mimi её остановила"; run.kill.now(); }
            if why.is_empty() && !allowed() { why = "Команды с телефона выключили"; run.kill.now(); }
            code = run.kill.code(if open { 0 } else { 300 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_signed() {
        // настоящий телефон считает ту же подпись: пример из vectors.txt
        let t = include_str!("../../../phone/vectors.txt");
        let get = |k: &str| { let l = t.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap(); (0..l.len() / 2).map(|i| u8::from_str_radix(&l[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<u8>>() };
        let key: crypt::Point = get("sign_open").try_into().unwrap();
        let ask: crypt::Key = get("allow_ask").try_into().unwrap();
        let text = String::from_utf8(get("cmd_text")).unwrap();
        assert_eq!(signed_data(&ask, &text).unwrap(), get("cmd_data"));
        let a = |text: &str, ask: &[u8], sig: &[u8]| obj! { "text" => text, "ask" => crypt::b64(ask), "sig" => crypt::b64(sig) };
        let (sig, q) = (get("cmd_sign"), Some((ask, Instant::now())));
        assert!(may(q, &a(&text, &ask, &sig), Some(key)).is_ok());
        // другая команда, другое число, без числа, старое число, без ключа, чужой ключ, без подписи
        assert!(may(q, &a(&format!("{text} & del x"), &ask, &sig), Some(key)).is_err());
        assert!(may(Some(([1; 32], Instant::now())), &a(&text, &ask, &sig), Some(key)).is_err());
        assert!(may(None, &a(&text, &ask, &sig), Some(key)).is_err());
        assert!(may(Instant::now().checked_sub(LIFE).map(|t| (ask, t)), &a(&text, &ask, &sig), Some(key)).is_err());
        assert!(may(q, &a(&text, &ask, &sig), None).is_err());
        assert!(may(q, &a(&text, &ask, &sig), Some(crypt::Pair::new().unwrap().open)).is_err());
        assert!(may(q, &a(&text, &ask, &[]), Some(key)).is_err());
        // подпись «Разрешить» командой не станет
        assert!(may(q, &a(&text, &ask, &get("sign")), Some(key)).is_err());
        assert!(may(q, &a("dir\ndel x", &ask, &sig), Some(key)).is_err());
    }

    fn run(text: &str) -> (i32, String) {
        let (r, _) = spawn::command(text).unwrap();
        let mut out = String::new();
        let (code, why) = watch(r, || true, |t| out += &t);
        assert_eq!(why, "");
        (code, out)
    }

    #[test]
    fn commands_run() {
        let (code, out) = run("echo Привет \"мир\" & echo ошибка 1>&2 & exit /b 7");
        assert_eq!(code, 7);
        assert!(out.contains("Привет \"мир\"") && out.contains("ошибка"), "{out}");
        // без прав администратора, с каким бы уровнем ни работала сама оболочка; ввода нет, и команда его не ждёт
        let (_, out) = run(r"%SystemRoot%\System32\whoami.exe /groups & set /p x=");
        assert!(out.contains("S-1-16-8192") && !out.contains("S-1-16-12288"), "{out}");
        assert_eq!(run("mimi_no_such_program").0, 1);
        // много вывода не теряется и не вешает
        let (_, out) = run("for /l %i in (1,1,4000) do @echo строка %i");
        assert!(out.contains("строка 1\n") && out.contains("строка 4000\n"), "{}", out.len());
    }

    #[test]
    fn stop_kills_the_whole_tree() {
        let (r, kill) = spawn::command("cmd /c ping -n 60 127.0.0.1").unwrap();
        let t = Instant::now();
        std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(700)); kill.now(); });
        assert_eq!(watch(r, || true, |_| {}).0, 1);
        assert!(t.elapsed() < Duration::from_secs(10));
        // право забрали посреди работы
        let (r, _k) = spawn::command("ping -n 60 127.0.0.1").unwrap();
        assert!(!watch(r, || false, |_| {}).1.is_empty() && t.elapsed() < Duration::from_secs(20));
    }
}
