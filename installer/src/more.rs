//! Экраны «Возможности» (что включить сразу) и «Wi-Fi» (первый вход), ряд готовых наборов на экране «Оформление».
use super::*;
use crate::net::{self, WifiNet};

/// имя в choices.txt, подпись, пояснение, включено ли сразу
pub const EXTRAS: [(&str, &str, &str, bool); 5] = [
    ("drivers", "Найти недостающие драйверы", "При первом входе, в каталоге Microsoft", true),
    ("replay", "Откаты в играх", "Win+Alt+G сохранит последнюю минуту игры", false),
    ("focus", "Только игра", "Лишние программы закроются на время игры и вернутся", false),
    ("guard", "Mimi Guard", "Спросит, если чужая программа полезет к паролям", false),
    ("phone", "Mimi на телефоне", "После входа покажу код для подключения", false),
];

/// готовые наборы Mimi.exe (settings/packs.rs): имя, номер, обои на этом экране, тема
pub const PACKS: [(&str, &str, Option<usize>, u8); 6] = [
    ("Лепестки", "ready1", Some(0), 0), ("Ясное небо", "ready3", Some(2), 1), ("Звёздная пыль", "ready2", Some(1), 2),
    ("Тихий день", "ready6", Some(5), 1), ("Янтарный вечер", "ready7", None, 2), ("Полёт", "ready5", Some(4), 0),
];

/// без ответа столько секунд — дальше без интернета: компьютер могли оставить одного
const PATIENCE: u64 = 240;
const NET_ROWS: usize = 4;
const SOFT: Rgba = Rgba::rgb(251, 246, 245);

pub struct Net {
    seen: Arc<Mutex<(Vec<WifiNet>, bool)>>,
    sel: Option<String>,
    top: usize,
    pub pw: String,
    peek: bool,
    pub msg: String,
    /// когда нажали «Подключиться»
    busy: Option<Instant>,
    pub touched: Instant,
}

impl Default for Net {
    fn default() -> Self { Net { seen: Default::default(), sel: None, top: 0, pw: String::new(), peek: false, msg: String::new(), busy: None, touched: Instant::now() } }
}

impl App {
    pub(super) fn pick_pack(&mut self, i: usize) {
        if self.pack == Some(i) { self.pack = None; return; }
        self.pack = Some(i);
        // то, что видно на этом экране, показывает набор; картинки «Янтарного вечера» здесь нет
        if let Some(w) = PACKS[i].2 { self.wall = w; }
        self.theme = PACKS[i].3;
        self.rotate = false;
    }

    /// ряд готовых наборов; возвращает занятую высоту
    pub(super) fn draw_packs(&mut self, c: &mut Canvas, x: f32, y0: f32, w: f32) -> f32 {
        let f = self.fonts;
        c.text(&f.semibold, 14.0, x + 2.0, y0 + 10.0, MUTED, "Готовый набор: цвет, обои, звуки и курсор");
        // подписи разной длины делят ряд так, чтобы он занял всю ширину
        let pad = |c: &Canvas| (w - 8.0 * 2.0 - PACKS[..3].iter().map(|p| c.text_width(&f.semibold, 15.0, p.0)).sum::<f32>()) / 3.0;
        for row in 0..2 {
            let names = &PACKS[row * 3..row * 3 + 3];
            let p = if row == 0 { pad(c) } else { (w - 16.0 - names.iter().map(|p| c.text_width(&f.semibold, 15.0, p.0)).sum::<f32>()) / 3.0 };
            let (mut cx, y) = (x, y0 + 18.0 + row as f32 * 38.0);
            for (k, n) in names.iter().enumerate() {
                let i = row * 3 + k;
                let (a, on) = (Act::Pack(i), self.pack == Some(i));
                let cw = c.text_width(&f.semibold, 15.0, n.0) + p;
                if self.focused(a) { c.rrect_stroke(cx - 3.0, y - 3.0, cw + 6.0, 38.0, 19.0, 2.0, ACCENT.alpha(140)); }
                c.rrect(cx, y, cw, 32.0, 16.0, if on { ACCENT } else { SOFT });
                if !on { c.rrect_stroke(cx + 0.5, y + 0.5, cw - 1.0, 31.0, 15.5, 1.2, LINE); }
                c.text_center(&f.semibold, 15.0, cx + cw / 2.0, y + 21.5, if on { CARD } else { INK }, n.0);
                self.hit(cx, y, cw, 32.0, a);
                cx += cw + 8.0;
            }
        }
        102.0
    }

    pub(super) fn draw_extras(&mut self, c: &mut Canvas, y0: f32) {
        let f = self.fonts;
        let (x, w, rh) = (CX0 + 48.0, CX1 - CX0 - 96.0, 46.0);
        for (i, (_, t, d, _)) in EXTRAS.iter().enumerate() {
            let (a, on, y) = (Act::Extra(i), self.extras[i], y0 + i as f32 * (rh + 5.0));
            c.rrect(x, y, w, rh, 14.0, if self.focused(a) { CHIP } else { SOFT });
            c.text(&f.semibold, 16.0, x + 18.0, y + 20.0, INK, t);
            c.text(&f.medium, 13.5, x + 18.0, y + 38.0, MUTED, d);
            let (sx, sy) = (x + w - 62.0, y + 11.0);
            c.rrect(sx, sy, 44.0, 24.0, 12.0, if on { ACCENT } else { Rgba::rgb(222, 206, 200) });
            c.circle(sx + if on { 32.0 } else { 12.0 }, sy + 12.0, 9.0, CARD);
            self.hit(x, y, w, rh, a);
        }
        let y = DISK_Y1 - 80.0;
        let w1 = self.button(c, x, y, "Дальше", true, Act::Next);
        self.button(c, x + w1 + 14.0, y, "Назад", false, Act::Back);
    }

    // ------------------------------------------------------------ Wi-Fi

    pub(super) fn start_wifi(&mut self) {
        self.net = Net::default();
        if !sys::real_post(&self.post_dir) {
            let n = |s: &str, signal, secured| WifiNet { ssid: s.into(), signal, secured, connected: false, profile: String::new(), sae: false };
            *self.net.seen.lock().unwrap() = (vec![n("Домашняя сеть", 92, true), n("TP-Link_5G", 71, true), n("Кафе на углу", 48, false), n("Keenetic-2041", 30, true), n("HUAWEI-B535", 18, true)], false);
            self.net.sel = Some("Домашняя сеть".into());
            return;
        }
        let cell = self.net.seen.clone();
        // следующий показ экрана заведёт новую ячейку, и этот поток закончится сам
        std::thread::spawn(move || for i in 0.. {
            if Arc::strong_count(&cell) == 1 { return; }
            if i % 5 == 0 { net::wifi_scan(); }
            let new = (net::wifi_list(), sys::online());
            *cell.lock().unwrap() = new;
            std::thread::sleep(std::time::Duration::from_secs(2));
        });
    }

    fn picked(&self) -> Option<WifiNet> { let s = self.net.sel.as_ref()?; self.net.seen.lock().unwrap().0.iter().find(|n| n.ssid == *s).cloned() }

    /// сети нужен пароль, которого Windows ещё не знает
    fn needs_pw(&self) -> bool { self.picked().is_some_and(|n| n.secured && n.profile.is_empty()) }

    pub(super) fn net_act(&mut self, a: Act) {
        self.net.touched = Instant::now();
        match a {
            Act::NetSkip => self.net_done(),
            Act::Peek => self.net.peek = !self.net.peek,
            _ if self.net.busy.is_some() => {}
            Act::Net(i) => {
                let n = self.net.seen.lock().unwrap().0.get(i).map(|n| n.ssid.clone());
                if n != self.net.sel { self.net.pw.clear(); self.net.msg.clear(); }
                self.net.sel = n;
                self.want_focus = Some(if self.needs_pw() { Act::NetPw } else { Act::NetGo });
            }
            Act::NetGo => {
                let Some(n) = self.picked() else { self.net.msg = "Выбери сеть из списка".into(); return };
                let ask = self.needs_pw();
                if ask && self.net.pw.chars().count() < 8 { self.net.msg = "В пароле Wi-Fi не меньше 8 символов".into(); return; }
                self.net.msg.clear();
                *crate::util::NEWS.lock().unwrap() = None;
                self.net.busy = Some(Instant::now());
                if !sys::real_post(&self.post_dir) { return; }
                if let Err(e) = net::wifi_connect(&n, ask.then_some(self.net.pw.as_str())) { self.net.busy = None; self.net.msg = e; }
            }
            _ => {}
        }
    }

    /// ответ получен: первый вход продолжается
    fn net_done(&mut self) {
        self.prog.lock().unwrap().net_done = true;
        self.net = Net::default();
        self.enter(Screen::Post);
    }

    pub(super) fn net_tick(&mut self) {
        // подключиться можно и кабелем, пока открыт этот экран
        if self.net.seen.lock().unwrap().1 { self.net_done(); return; }
        if self.net.busy.is_none() && self.net.touched.elapsed().as_secs() >= PATIENCE { self.net_done(); return; }
        let Some(t) = self.net.busy else { return };
        let bad = crate::util::NEWS.lock().unwrap().take().is_some();
        if bad || t.elapsed().as_secs() >= 32 {
            self.net.busy = None;
            self.net.touched = Instant::now();
            self.net.msg = if self.net.pw.is_empty() { "Не получилось подключиться" } else { "Не вышло. Проверь пароль" }.into();
        }
    }

    pub(super) fn net_wheel(&mut self, delta: i32) {
        let n = self.net.seen.lock().unwrap().0.len();
        if delta < 0 && self.net.top + NET_ROWS < n { self.net.top += 1; }
        if delta > 0 { self.net.top = self.net.top.saturating_sub(1); }
        self.net.touched = Instant::now();
    }

    pub(super) fn net_char(&mut self, ch: char) {
        if ch.is_control() || self.net.busy.is_some() || !self.needs_pw() || self.net.pw.chars().count() >= 63 { return; }
        self.net.pw.push(ch);
        self.net.msg.clear();
        self.net.touched = Instant::now();
        self.want_focus = Some(Act::NetPw);
    }

    pub fn debug_wifi_bad(&mut self) { self.net.pw = "12345678".into(); self.net.msg = "Не вышло. Проверь пароль".into(); }

    pub(super) fn draw_wifi(&mut self, c: &mut Canvas, y0: f32) {
        let f = self.fonts;
        let (x, w, rh) = (CX0 + 48.0, CX1 - CX0 - 96.0, 40.0);
        let list = self.net.seen.lock().unwrap().0.clone();
        // Tab доходит и до сетей за краем списка
        self.net.top = self.net.top.min(list.len().saturating_sub(NET_ROWS));
        if list.is_empty() {
            c.rrect(x, y0, w, 84.0, 16.0, SOFT);
            c.text(&f.semibold, 17.0, x + 20.0, y0 + 36.0, INK, "Ищу сети…");
            c.text(&f.medium, 15.0, x + 20.0, y0 + 62.0, MUTED, "Можно подключить и кабель: я замечу его сама");
        }
        for (k, n) in list.iter().enumerate().skip(self.net.top).take(NET_ROWS) {
            let (a, on, y) = (Act::Net(k), self.net.sel.as_ref() == Some(&n.ssid), y0 + (k - self.net.top) as f32 * rh);
            if self.focused(a) { c.rrect_stroke(x - 2.0, y - 2.0, w + 4.0, rh - 1.0, 14.0, 2.0, ACCENT.alpha(140)); }
            c.rrect(x, y, w, rh - 5.0, 12.0, if on { CHIP } else { SOFT });
            c.text(&f.semibold, 16.0, x + 18.0, y + 23.0, INK, &n.ssid.chars().take(34).collect::<String>());
            let t = if !n.profile.is_empty() { "сохранена" } else if n.secured { "с паролем" } else { "без пароля" };
            let tw = c.text_width(&f.medium, 14.0, t);
            c.text(&f.medium, 14.0, x + w - 62.0 - tw, y + 23.0, MUTED, t);
            for b in 0..4 {
                let h = 5.0 + b as f32 * 4.0;
                c.rrect(x + w - 44.0 + b as f32 * 7.0, y + 26.0 - h, 5.0, h, 2.0, if n.signal > [0, 20, 45, 70][b] { ACCENT } else { Rgba::rgb(222, 206, 200) });
            }
            self.hit(x, y, w, rh - 5.0, a);
        }
        if list.len() > NET_ROWS {
            let t = format!("{}–{} из {} · колесо мыши", self.net.top + 1, self.net.top + NET_ROWS, list.len());
            let tw = c.text_width(&f.medium, 14.0, &t);
            c.text(&f.medium, 14.0, x + w - tw, CY0 + 100.0, MUTED, &t);
        }
        if self.needs_pw() {
            let (y, fw) = (y0 + NET_ROWS as f32 * rh + 8.0, w - 236.0);
            let on = self.focused(Act::NetPw);
            c.rrect(x, y, fw, 46.0, 14.0, SOFT);
            c.rrect_stroke(x, y, fw, 46.0, 14.0, if on { 2.0 } else { 1.2 }, if on { ACCENT } else { LINE });
            if self.net.pw.is_empty() && !on { c.text(&f.medium, 16.0, x + 18.0, y + 29.0, MUTED, "Пароль от Wi-Fi"); }
            // длинный пароль виден с конца, там же и курсор
            let all: Vec<char> = if self.net.peek { self.net.pw.chars().collect() } else { vec!['•'; self.net.pw.chars().count()] };
            let mut from = 0;
            while c.text_width(&f.semibold, 18.0, &all[from..].iter().collect::<String>()) > fw - 44.0 { from += 1; }
            let tw = c.text(&f.semibold, 18.0, x + 18.0, y + 30.0, INK, &all[from..].iter().collect::<String>());
            if on && (self.start.elapsed().as_millis() / 530) % 2 == 0 { c.rrect(x + 20.0 + tw, y + 12.0, 2.0, 22.0, 1.0, ACCENT); }
            self.hit(x, y, fw, 46.0, Act::NetPw);
            let mut bx = x + fw + 12.0;
            for (t, a) in [(if self.net.peek { "Скрыть" } else { "Показать" }, Act::Peek), (crate::layout_name(), Act::Layout)] {
                let cw = if a == Act::Layout { x + w - bx } else { 128.0 };
                if self.focused(a) { c.rrect_stroke(bx - 3.0, y, cw + 6.0, 46.0, 23.0, 2.0, ACCENT.alpha(140)); }
                c.rrect(bx, y + 3.0, cw, 40.0, 20.0, CHIP);
                c.text_center(&f.semibold, 15.0, bx + cw / 2.0, y + 28.5, ACCENT, t);
                self.hit(bx, y + 3.0, cw, 40.0, a);
                bx += cw + 10.0;
            }
        }
        let y = DISK_Y1 - 80.0;
        let w1 = self.button(c, x, y, "Подключиться", true, Act::NetGo);
        let w2 = self.button(c, x + w1 + 14.0, y, "Без интернета", false, Act::NetSkip);
        let (t, col) = if self.net.busy.is_some() { ("Подключаюсь…".to_string(), ACCENT) } else { (self.net.msg.clone(), DANGER) };
        for (i, l) in c.wrap(&f.semibold, 14.0, &t, w - w1 - w2 - 34.0).iter().take(2).enumerate() { c.text(&f.semibold, 14.0, x + w1 + w2 + 34.0, y + 22.0 + i as f32 * 19.0, col, l); }
    }
}
