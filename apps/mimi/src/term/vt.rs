//! Экран терминала: разбор управляющих последовательностей и сетка знаков с историей.

use std::collections::VecDeque;

/// цвет ячейки: 0 — обычный, 1<<24|n — из палитры, 2<<24|rgb — точный
pub type Col = u32;
pub const DEF: Col = 0;
pub const fn idx(n: u32) -> Col { 1 << 24 | n }

pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4;
pub const UNDER: u8 = 8;
pub const INV: u8 = 16;
pub const HIDE: u8 = 32;
pub const STRIKE: u8 = 64;
/// вторая половина широкого знака
pub const TAIL: u8 = 128;

#[derive(Clone, Copy, PartialEq)]
pub struct Cell { pub ch: char, pub fg: Col, pub bg: Col, pub at: u8 }
const BLANK: Cell = Cell { ch: ' ', fg: DEF, bg: DEF, at: 0 };

pub type Row = Vec<Cell>;
const HISTORY: usize = 8000;

enum St { Ground, Esc, EscSkip, Csi, Osc, OscEsc, Str, StrEsc }

pub struct Term {
    pub cols: usize,
    pub rows: usize,
    pub scr: Vec<Row>,
    pub back: VecDeque<Row>,
    /// сколько строк истории уже выброшено: чтобы номера строк не сдвигались
    pub dropped: usize,
    pub x: usize,
    pub y: usize,
    pub cursor_on: bool,
    /// DECSCUSR: 0..2 — блок, 3..4 — черта снизу, 5..6 — черта слева
    pub shape: u32,
    pub title: String,
    pub app_keys: bool,
    pub paste_marks: bool,
    pub alt_on: bool,
    /// что из мыши просит программа: 0 — ничего, 1000 — щелчки и колесо, 1002 — и перетаскивание, 1003 — любое движение
    pub mouse: u32,
    /// вид сообщений о мыши: SGR (1006) или старый
    pub sgr_mouse: bool,
    /// ответы программе (положение курсора и подобное)
    pub reply: Vec<u8>,
    pub bell: bool,
    alt_keep: Option<(Vec<Row>, usize, usize)>,
    pen: Cell,
    wrap: bool,
    top: usize,
    bot: usize,
    saved: (usize, usize, Cell),
    st: St,
    params: String,
    osc: String,
    utf: Vec<u8>,
    #[cfg(test)] pub raw: Vec<u8>,
}

/// ширина знака в ячейках
pub fn width(c: char) -> usize {
    let u = c as u32;
    match u {
        0x300..=0x36F | 0x200B..=0x200F | 0xFE00..=0xFE0F => 0,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F680..=0x1F6FF | 0x1F900..=0x1FAFF | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// цвета и подчёркивания с двоеточиями («38:2::255:0:0», «4:3») → обычная запись
fn colons(s: &str) -> String {
    s.split(';').filter_map(|p| {
        let v: Vec<&str> = p.split(':').collect();
        match v[..] {
            [_] => Some(p.to_string()),
            ["4", "0"] => Some("24".into()),
            ["4", ..] => Some("4".into()),
            [k @ ("38" | "48"), "2", .., r, g, b] => Some(format!("{k};2;{r};{g};{b}")),
            [k @ ("38" | "48"), "5", n, ..] => Some(format!("{k};5;{n}")),
            _ => None,
        }
    }).collect::<Vec<_>>().join(";")
}

impl Term {
    pub fn new(cols: usize, rows: usize) -> Self {
        Term {
            cols, rows, scr: vec![vec![BLANK; cols]; rows], back: VecDeque::new(), dropped: 0, x: 0, y: 0, cursor_on: true, shape: 5, title: String::new(),
            app_keys: false, paste_marks: false, alt_on: false, mouse: 0, sgr_mouse: false, reply: Vec::new(), bell: false, alt_keep: None, pen: BLANK, wrap: false, top: 0, bot: rows - 1,
            saved: (0, 0, BLANK), st: St::Ground, params: String::new(), osc: String::new(), utf: Vec::new(), #[cfg(test)] raw: Vec::new(),
        }
    }

    pub fn total(&self) -> usize { self.back.len() + self.rows }
    /// строка по сквозному номеру (0 — самая старая из сохранённых)
    pub fn line(&self, i: usize) -> Option<&Row> { if i < self.back.len() { self.back.get(i) } else { self.scr.get(i - self.back.len()) } }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        if (cols, rows) == (self.cols, self.rows) { return; }
        // стало ниже: лишнее сверху уходит в историю, пока курсор не поместится
        while self.scr.len() > rows {
            if self.y >= rows { let r = self.scr.remove(0); if !self.alt_on { self.push_back(r); } self.y -= 1; } else { self.scr.pop(); }
        }
        while self.scr.len() < rows { self.scr.push(vec![BLANK; cols]); }
        for r in &mut self.scr { r.resize(cols, BLANK); }
        if let Some((k, _, _)) = &mut self.alt_keep { k.resize(rows, vec![BLANK; cols]); for r in k { r.resize(cols, BLANK); } }
        self.cols = cols;
        self.rows = rows;
        self.top = 0;
        self.bot = rows - 1;
        self.x = self.x.min(cols - 1);
        self.y = self.y.min(rows - 1);
        self.wrap = false;
    }

    fn push_back(&mut self, mut r: Row) {
        while r.last() == Some(&BLANK) { r.pop(); }
        self.back.push_back(r);
        if self.back.len() > HISTORY { self.back.pop_front(); self.dropped += 1; }
    }

    fn blank(&self) -> Cell { Cell { bg: self.pen.bg, ..BLANK } }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n.min(self.bot - self.top + 1) {
            let r = self.scr.remove(self.top);
            if self.top == 0 && !self.alt_on { self.push_back(r); }
            let b = self.blank();
            self.scr.insert(self.bot, vec![b; self.cols]);
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n.min(self.bot - self.top + 1) {
            self.scr.remove(self.bot);
            let b = self.blank();
            self.scr.insert(self.top, vec![b; self.cols]);
        }
    }

    fn feed_line(&mut self) { if self.y == self.bot { self.scroll_up(1); } else if self.y + 1 < self.rows { self.y += 1; } }

    fn put(&mut self, c: char) {
        let w = width(c);
        if w == 0 { return; }
        if self.wrap || self.x + w > self.cols { self.x = 0; self.wrap = false; self.feed_line(); }
        let (x, y) = (self.x, self.y);
        self.scr[y][x] = Cell { ch: c, ..self.pen };
        if w == 2 && x + 1 < self.cols { self.scr[y][x + 1] = Cell { ch: ' ', at: self.pen.at | TAIL, ..self.pen }; }
        if x + w >= self.cols { self.x = self.cols - 1; self.wrap = true; } else { self.x = x + w; }
    }

    pub fn feed(&mut self, data: &[u8]) {
        #[cfg(test)] self.raw.extend_from_slice(data);
        let mut buf = std::mem::take(&mut self.utf);
        buf.extend_from_slice(data);
        let mut i = 0;
        while i < buf.len() {
            match std::str::from_utf8(&buf[i..]) {
                Ok(s) => { for c in s.chars() { self.ch(c); } i = buf.len(); }
                Err(e) => {
                    let ok = e.valid_up_to();
                    let s = unsafe { std::str::from_utf8_unchecked(&buf[i..i + ok]) }.to_string();
                    for c in s.chars() { self.ch(c); }
                    i += ok;
                    match e.error_len() {
                        Some(n) => { self.ch('\u{FFFD}'); i += n; }
                        None => { self.utf = buf[i..].to_vec(); return; }
                    }
                }
            }
        }
    }

    fn ch(&mut self, c: char) {
        match self.st {
            St::Ground => match c {
                '\x1b' => self.st = St::Esc,
                '\r' => { self.x = 0; self.wrap = false; }
                '\n' | '\x0b' | '\x0c' => { self.wrap = false; self.feed_line(); }
                '\x08' => { self.wrap = false; self.x = self.x.saturating_sub(1); }
                '\t' => { self.x = ((self.x / 8 + 1) * 8).min(self.cols - 1); }
                '\x07' => self.bell = true,
                c if (c as u32) < 0x20 || c == '\x7f' => {}
                c => self.put(c),
            },
            St::Esc => {
                self.st = St::Ground;
                match c {
                    '[' => { self.params.clear(); self.st = St::Csi; }
                    ']' => { self.osc.clear(); self.st = St::Osc; }
                    'P' | 'X' | '^' | '_' => self.st = St::Str,
                    '(' | ')' | '*' | '+' | '#' | ' ' | '%' => self.st = St::EscSkip,
                    '7' => self.saved = (self.x, self.y, self.pen),
                    '8' => self.restore(),
                    'D' => self.feed_line(),
                    'E' => { self.x = 0; self.feed_line(); }
                    'M' => if self.y == self.top { self.scroll_down(1) } else { self.y = self.y.saturating_sub(1) },
                    'c' => { let (c, r) = (self.cols, self.rows); let b = std::mem::take(&mut self.back); let d = self.dropped; *self = Term::new(c, r); self.back = b; self.dropped = d; }
                    _ => {}
                }
            }
            St::EscSkip => self.st = St::Ground,
            St::Csi => match c {
                '\x40'..='\x7e' => { self.st = St::Ground; self.csi(c); }
                '\x1b' => self.st = St::Esc,
                c => if self.params.len() < 128 { self.params.push(c) },
            },
            St::Osc => match c {
                '\x07' => { self.st = St::Ground; self.osc_done(); }
                '\x1b' => self.st = St::OscEsc,
                c => if self.osc.len() < 4096 { self.osc.push(c) },
            },
            St::OscEsc => { self.st = St::Ground; self.osc_done(); if c != '\\' { self.st = St::Esc; self.ch(c); } }
            St::Str => if c == '\x1b' { self.st = St::StrEsc } else if c == '\x07' { self.st = St::Ground },
            St::StrEsc => self.st = if c == '\\' { St::Ground } else { St::Str },
        }
    }

    fn restore(&mut self) {
        let (x, y, p) = self.saved;
        self.x = x.min(self.cols - 1);
        self.y = y.min(self.rows - 1);
        self.pen = p;
        self.wrap = false;
    }

    fn osc_done(&mut self) {
        let s = std::mem::take(&mut self.osc);
        if let Some((k, v)) = s.split_once(';') { if k == "0" || k == "2" { self.title = v.trim().to_string(); } }
    }

    fn csi(&mut self, f: char) {
        let raw = std::mem::take(&mut self.params);
        let private = raw.starts_with(['?', '>', '=', '<']);
        let body = raw.trim_start_matches(['?', '>', '=', '<']);
        let (body, inter) = match body.find(|c: char| ('\x20'..='\x2f').contains(&c)) { Some(i) => (&body[..i], &body[i..]), None => (body, "") };
        let flat;
        let body = if f == 'm' && body.contains(':') { flat = colons(body); &flat } else { body };
        let ps: Vec<usize> = body.split([';', ':']).map(|s| s.parse::<usize>().unwrap_or(0).min(65535)).collect();
        let n = |i: usize, d: usize| ps.get(i).copied().filter(|v| *v > 0).unwrap_or(d);
        let (cols, rows) = (self.cols, self.rows);
        if private && !matches!(f, 'h' | 'l') { return; }
        if inter == " " && f == 'q' { self.shape = ps.first().copied().unwrap_or(0) as u32; return; }
        if !inter.is_empty() { if inter == "!" && f == 'p' { self.pen = BLANK; self.cursor_on = true; self.mouse = 0; self.top = 0; self.bot = rows - 1; } return; }
        if !matches!(f, 'm' | 'h' | 'l' | 'n') { self.wrap = false; }
        let b = self.blank();
        match f {
            'A' => self.y = self.y.saturating_sub(n(0, 1)),
            'B' | 'e' => self.y = (self.y + n(0, 1)).min(rows - 1),
            'C' | 'a' => self.x = (self.x + n(0, 1)).min(cols - 1),
            'D' => self.x = self.x.saturating_sub(n(0, 1)),
            'E' => { self.x = 0; self.y = (self.y + n(0, 1)).min(rows - 1); }
            'F' => { self.x = 0; self.y = self.y.saturating_sub(n(0, 1)); }
            'G' | '`' => self.x = (n(0, 1) - 1).min(cols - 1),
            'd' => self.y = (n(0, 1) - 1).min(rows - 1),
            'H' | 'f' => { self.y = (n(0, 1) - 1).min(rows - 1); self.x = (n(1, 1) - 1).min(cols - 1); }
            'J' => {
                let m = ps.first().copied().unwrap_or(0);
                let (x, y) = (self.x, self.y);
                match m {
                    0 => { self.scr[y][x..].fill(b); for r in &mut self.scr[y + 1..] { r.fill(b); } }
                    1 => { for r in &mut self.scr[..y] { r.fill(b); } self.scr[y][..=x].fill(b); }
                    2 => for r in &mut self.scr { r.fill(b); },
                    3 => { self.dropped += self.back.len(); self.back.clear(); }
                    _ => {}
                }
            }
            'K' => {
                let (x, y) = (self.x, self.y);
                match ps.first().copied().unwrap_or(0) { 0 => self.scr[y][x..].fill(b), 1 => self.scr[y][..=x].fill(b), 2 => self.scr[y].fill(b), _ => {} }
            }
            'X' => { let (x, y) = (self.x, self.y); let e = (x + n(0, 1)).min(cols); self.scr[y][x..e].fill(b); }
            '@' => { let (x, y) = (self.x, self.y); for _ in 0..n(0, 1).min(cols - x) { self.scr[y].pop(); self.scr[y].insert(x, b); } }
            'P' => { let (x, y) = (self.x, self.y); for _ in 0..n(0, 1).min(cols - x) { self.scr[y].remove(x); self.scr[y].push(b); } }
            'L' if self.y >= self.top && self.y <= self.bot => { let t = std::mem::replace(&mut self.top, self.y); self.scroll_down(n(0, 1)); self.top = t; }
            'M' if self.y >= self.top && self.y <= self.bot => for _ in 0..n(0, 1).min(self.bot - self.y + 1) { self.scr.remove(self.y); self.scr.insert(self.bot, vec![b; cols]); },
            'S' => self.scroll_up(n(0, 1)),
            'T' => self.scroll_down(n(0, 1)),
            'r' => {
                let (t, bt) = (n(0, 1) - 1, n(1, rows).min(rows) - 1);
                if t < bt { self.top = t; self.bot = bt; self.x = 0; self.y = 0; }
            }
            's' => self.saved = (self.x, self.y, self.pen),
            'u' => self.restore(),
            'n' => if ps.first() == Some(&6) { let s = format!("\x1b[{};{}R", self.y + 1, self.x + 1); self.reply.extend_from_slice(s.as_bytes()); },
            'c' => self.reply.extend_from_slice(b"\x1b[?1;0c"),
            'h' | 'l' if private => for m in &ps { self.mode(*m, f == 'h'); },
            'm' => self.sgr(&ps),
            _ => {}
        }
    }

    fn mode(&mut self, m: usize, on: bool) {
        match m {
            1 => self.app_keys = on,
            25 => self.cursor_on = on,
            1000 | 1002 | 1003 => self.mouse = if on { m as u32 } else { 0 },
            1006 => self.sgr_mouse = on,
            2004 => self.paste_marks = on,
            47 | 1047 | 1049 if on != self.alt_on => {
                if on {
                    let blank = vec![vec![BLANK; self.cols]; self.rows];
                    self.alt_keep = Some((std::mem::replace(&mut self.scr, blank), self.x, self.y));
                } else if let Some((s, x, y)) = self.alt_keep.take() { self.scr = s; self.x = x.min(self.cols - 1); self.y = y.min(self.rows - 1); }
                self.alt_on = on;
                self.top = 0;
                self.bot = self.rows - 1;
            }
            _ => {}
        }
    }

    fn sgr(&mut self, ps: &[usize]) {
        let mut i = 0;
        while i < ps.len() {
            let p = &mut self.pen;
            match ps[i] {
                0 => *p = BLANK,
                1 => p.at |= BOLD,
                2 => p.at |= DIM,
                3 => p.at |= ITALIC,
                4 | 21 => p.at |= UNDER,
                7 => p.at |= INV,
                8 => p.at |= HIDE,
                9 => p.at |= STRIKE,
                22 => p.at &= !(BOLD | DIM),
                23 => p.at &= !ITALIC,
                24 => p.at &= !UNDER,
                27 => p.at &= !INV,
                28 => p.at &= !HIDE,
                29 => p.at &= !STRIKE,
                v @ 30..=37 => p.fg = idx(v as u32 - 30),
                v @ 40..=47 => p.bg = idx(v as u32 - 40),
                v @ 90..=97 => p.fg = idx(v as u32 - 82),
                v @ 100..=107 => p.bg = idx(v as u32 - 92),
                39 => p.fg = DEF,
                49 => p.bg = DEF,
                v @ (38 | 48) => {
                    let c = match ps.get(i + 1) {
                        Some(5) => { let c = idx(ps.get(i + 2).copied().unwrap_or(0) as u32 & 255); i += 2; c }
                        Some(2) => {
                            let g = |k: usize| ps.get(i + k).copied().unwrap_or(0) as u32 & 255;
                            let c = 2 << 24 | g(2) << 16 | g(3) << 8 | g(4);
                            i += 4;
                            c
                        }
                        _ => DEF,
                    };
                    if v == 38 { p.fg = c } else { p.bg = c }
                }
                // цвет подчёркивания не рисуем, но его числа — не отдельные команды
                58 => i += match ps.get(i + 1) { Some(5) => 2, Some(2) => 4, _ => 0 },
                _ => {}
            }
            i += 1;
        }
    }

    /// сообщение программе о мыши; b — кнопка: 0…2, 32 + кнопка — движение, 64 и 65 — колесо. Столбец и строка с нуля
    pub fn mouse_event(&self, b: u32, x: usize, y: usize, down: bool) -> Option<Vec<u8>> {
        if self.mouse == 0 { return None; }
        if self.sgr_mouse { return Some(format!("\x1b[<{b};{};{}{}", x + 1, y + 1, if down { 'M' } else { 'm' }).into_bytes()); }
        // в старом виде координаты — один байт
        if x > 222 || y > 222 { return None; }
        Some(vec![0x1b, b'[', b'M', 32 + if down { b as u8 } else { 3 }, 33 + x as u8, 33 + y as u8])
    }

    /// текст между двумя точками (номер строки, столбец), включая обе
    pub fn text(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        for l in a.0..=b.0 {
            let Some(r) = self.line(l) else { break };
            let from = if l == a.0 { a.1 } else { 0 };
            let to = if l == b.0 { (b.1 + 1).min(r.len()) } else { r.len() };
            let s: String = r.get(from.min(to)..to).unwrap_or(&[]).iter().filter(|c| c.at & TAIL == 0).map(|c| c.ch).collect();
            let full = l != b.0 && r.len() == self.cols && r.last().map(|c| c.ch != ' ').unwrap_or(false);
            out.push_str(if full { &s } else { s.trim_end() });
            if l != b.0 && !full { out.push_str("\r\n"); }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_goes_to_the_program() {
        let mut t = Term::new(80, 24);
        assert_eq!(t.mouse_event(64, 4, 9, true), None);
        t.feed(b"\x1b[?1049h\x1b[?1000;1002;1006h");
        assert!(t.alt_on);
        assert_eq!(t.mouse_event(64, 4, 9, true).unwrap(), b"\x1b[<64;5;10M");
        assert_eq!(t.mouse_event(0, 0, 0, false).unwrap(), b"\x1b[<0;1;1m");
        t.feed(b"\x1b[?1006l");
        assert_eq!(t.mouse_event(65, 0, 0, true).unwrap(), [0x1b, b'[', b'M', 97, 33, 33]);
        t.feed(b"\x1b[?1002l\x1b[?1049l");
        assert!(!t.alt_on && t.mouse_event(64, 0, 0, true).is_none());
    }

    /// огромные числа из вывода программы не должны переполнять сложение
    #[test]
    fn huge_numbers() {
        for f in ('@'..='~').filter(|f| *f != '[') {
            let mut t = Term::new(10, 4);
            t.feed(format!("abc\x1b[2;3H\x1b[{0}{f}\x1b[2;3H\x1b[{0};{0}{f}\x1b[2;3H\x1b[3;{0}{f}x", usize::MAX).as_bytes());
        }
    }

    #[test]
    fn colours_with_colons() {
        let mut t = Term::new(10, 2);
        t.feed(b"\x1b[38:2::1:2:3;4:3ma\x1b[0;58;2;2;2;2mb");
        assert_eq!((t.scr[0][0].fg, t.scr[0][0].at, t.scr[0][1].at), (2 << 24 | 0x010203, UNDER, 0));
    }
}
