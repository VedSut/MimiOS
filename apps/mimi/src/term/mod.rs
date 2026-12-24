//! Mimi Terminal: PowerShell и командная строка во вкладках.

mod font;
mod pty;
pub mod vt;

use crate::art::{self, Pose};
use crate::gfx::{Pal, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use pty::Pty;
use std::sync::atomic::Ordering;
use vt::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const HEAD: f32 = 54.0;
const PX: f32 = 18.0;

#[derive(Clone, PartialEq)]
enum Shell { Ps, Cmd, Run(String) }

impl Shell {
    fn name(&self) -> &str { match self { Shell::Ps => "PowerShell", Shell::Cmd => "Командная строка", Shell::Run(c) => c } }
    fn line(&self) -> String {
        let sys = windir().join("System32");
        let cmd = sys.join("cmd.exe").to_string_lossy().to_string();
        match self {
            Shell::Ps => format!("\"{}\" -NoLogo -NoExit -Command \"{}\"", sys.join(r"WindowsPowerShell\v1.0\powershell.exe").to_string_lossy(), PS_INIT.replace('\n', " ").replace('"', "\\\"")),
            // команда после /k убирает строки с версией Windows
            Shell::Cmd => format!("\"{cmd}\" /k cd ."),
            Shell::Run(c) => format!("\"{cmd}\" /k {c}"),
        }
    }
}

/// приглашение: папка на цветной плашке, ветка git, сколько шла команда; цвета — из палитры терминала
const PS_INIT: &str = r#"
function global:prompt {
$ok=$?; $e=[char]27; $l=[char]0xE0B6; $r=[char]0xE0B4;
$p=$ExecutionContext.SessionState.Path.CurrentLocation.Path; $t=$p;
if($p -eq $HOME){$t='~'}elseif($p.StartsWith($HOME+'\')){$t='~'+$p.Substring($HOME.Length)}
$s="$e[35m$l$e[30;45m$t$e[0;35m$r$e[0m";
$d=$p; while($d){ $g=[IO.Path]::Combine($d,'.git\HEAD'); if([IO.File]::Exists($g)){ $b=[IO.File]::ReadAllText($g).Trim(); if($b.StartsWith('ref: refs/heads/')){$b=$b.Substring(16)}else{$b=$b.Substring(0,7)}; $s+=" $e[33m$b$e[0m"; break }; $d=[IO.Path]::GetDirectoryName($d) }
$h=Get-History -Count 1; if($h){ $q=($h.EndExecutionTime-$h.StartExecutionTime).TotalSeconds; if($q -ge 2){ $s+=" $e[90m$([math]::Round($q,1)) с$e[0m" } }
try{$Host.UI.RawUI.WindowTitle=$t}catch{}
$c=if($ok){'95'}else{'91'};
"$s`n$e[${c}m$([char]0x276F)$e[0m " };
$Host.PrivateData.ErrorBackgroundColor='Black'; $Host.PrivateData.WarningBackgroundColor='Black'; $Host.PrivateData.VerboseBackgroundColor='Black';
$Host.PrivateData.ProgressBackgroundColor='Black'; $Host.PrivateData.ProgressForegroundColor='Magenta';
try{ Set-PSReadLineOption -Colors @{Command='Magenta';Parameter='Cyan';String='Yellow';Variable='Green';Number='Yellow';Operator='Gray';Comment='DarkGray';Keyword='Blue';Member='White'} }catch{}
"#;

/// номер строки (сквозной, с учётом выброшенной истории) и столбец
type Pos = (usize, usize);

struct Tab { id: u64, shell: Shell, pty: Pty, scroll: f32, sel: Option<(Pos, Pos)>, used: bool, fade: f64 }

pub struct Terminal {
    tabs: Vec<Tab>,
    cur: usize,
    next: u64,
    dir: String,
    hwnd: HWND,
    size: f32,
    menu: Menu,
    selecting: bool,
    /// кнопка нажата в программе, которая сама следит за мышью; последняя клетка
    mouse: Option<(usize, usize)>,
    wheel: f32,
    bar_drag: bool,
    skip_char: bool,
    high: u16,
    info: Option<crate::sys::info::Info>,
    theme_msg: u32,
    admin: bool,
    blink: f64,
    error: Option<String>,
    want: Option<Shell>,
}

/// отдать содержимое команды терминалу (из Пуска, «Выполнить», Mimi Files)
pub fn open(args: &[&str]) -> bool { let mut v = vec!["--terminal"]; v.extend_from_slice(args); spawn_mimi(&v) }

pub fn open_admin(cmd: bool) -> bool { shell_open(&mimi_exe().to_string_lossy(), Some(if cmd { "--terminal cmd" } else { "--terminal" }), Some("runas"), None) }

pub fn run(args: &[String]) {
    host::init_process();
    fresh_env();
    let mut shell = Shell::Ps;
    let mut dir = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "cmd" => shell = Shell::Cmd,
            "--dir" => { dir = args.get(i + 1).cloned().unwrap_or_default(); i += 1; }
            "--run" => { shell = Shell::Run(args[i + 1..].join(" ")); break; }
            _ => {}
        }
        i += 1;
    }
    if dir.is_empty() || !std::path::Path::new(&dir).is_dir() { dir = home().to_string_lossy().to_string(); }
    std::env::set_var("PROMPT", "$E]0;$P$E\\$E[35m\u{E0B6}$E[30;45m$P$E[0;35m\u{E0B4}$E[0m$_$E[95m\u{276F}$E[0m ");
    std::env::set_var("TERM_PROGRAM", "MimiTerminal");
    std::env::set_var("COLORTERM", "truecolor");
    let size = setting("TermSize").and_then(|s| s.parse().ok()).unwrap_or(19.0f32).clamp(12.0, 40.0);
    let v = Terminal {
        tabs: Vec::new(), cur: 0, next: 1, dir, hwnd: std::ptr::null_mut(), size, menu: Menu::default(), selecting: false, mouse: None, wheel: 0.0, bar_drag: false, skip_char: false, high: 0,
        info: None, theme_msg: theme_msg(), admin: is_admin(), blink: 0.0, error: None, want: Some(shell),
    };
    let h = host::create(Spec::app("MimiTerminal", "Mimi Terminal", 1040.0, 660.0), Box::new(v));
    host::set_timer(h, 1, 530);
    host::run();
}

/// фон и шестнадцать цветов терминала
pub fn colors(p: &Pal) -> (Rgba, [Rgba; 16]) { (if p.dark { Rgba::rgb(27, 18, 16) } else { Rgba::rgb(47, 30, 26) }, ansi(p)) }

fn ansi(p: &Pal) -> [Rgba; 16] {
    let c = Rgba::rgb;
    let g = p.glow;
    [c(42, 26, 22), c(232, 118, 124), c(140, 201, 161), c(233, 184, 114), c(150, 172, 238), g, c(127, 200, 196), c(233, 217, 210),
     c(150, 122, 112), c(255, 146, 150), c(170, 224, 184), c(255, 208, 143), c(178, 197, 255), g.mix(c(255, 255, 255), 0.25), c(160, 227, 222), c(255, 246, 241)]
}

fn color(c: Col, pal: &[Rgba; 16], def: Rgba) -> Rgba {
    match c >> 24 {
        1 => {
            let n = (c & 255) as usize;
            if n < 16 { return pal[n]; }
            if n >= 232 { let v = (8 + (n - 232) * 10) as u8; return Rgba::rgb(v, v, v); }
            let n = n - 16;
            let l = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
            Rgba::rgb(l(n / 36), l(n / 6 % 6), l(n % 6))
        }
        2 => Rgba::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8),
        _ => def,
    }
}

impl Terminal {
    fn open_tab(&mut self, sh: Shell, cols: usize, rows: usize) {
        let h = self.hwnd as isize;
        let wake = move || unsafe { PostMessageW(h as HWND, host::WM_APP_REDRAW, 0, 0); };
        match Pty::spawn(&sh.line(), &self.dir, cols, rows, wake) {
            Some(p) => {
                self.tabs.push(Tab { id: self.next, shell: sh, pty: p, scroll: 0.0, sel: None, used: false, fade: 0.0 });
                self.next += 1;
                self.cur = self.tabs.len() - 1;
                self.error = None;
            }
            None => self.error = Some(format!("Не получилось открыть «{}».", sh.name())),
        }
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() { return; }
        self.tabs.remove(i);
        if self.cur > i || self.cur >= self.tabs.len() { self.cur = self.cur.saturating_sub(1); }
        if self.tabs.is_empty() { let h = self.hwnd; host::later(move || unsafe { PostMessageW(h, WM_CLOSE, 0, 0); }); }
    }

    fn send(&mut self, d: &[u8]) {
        self.blink = host::now();
        if let Some(t) = self.tabs.get_mut(self.cur) {
            t.scroll = 0.0;
            t.sel = None;
            t.pty.write(d);
        }
    }

    fn paste(&mut self) {
        let marks = self.tabs.get(self.cur).and_then(|t| t.pty.term.lock().ok().map(|x| x.paste_marks)).unwrap_or(false);
        let Some(s) = clipboard_text().filter(|s| !s.is_empty()) else {
            // в буфере картинка: Claude Code забирает её сам по Alt+V
            if marks && clipboard_has_image() { self.send(b"\x1bv"); }
            return;
        };
        let mut s = s.replace("\r\n", "\r").replace('\n', "\r").replace('\x1b', "");
        if marks { s = format!("\x1b[200~{s}\x1b[201~"); }
        self.send(s.as_bytes());
    }

    fn copy(&mut self) -> bool {
        let Some(t) = self.tabs.get_mut(self.cur) else { return false };
        let Some((a, b)) = t.sel else { return false };
        let s = {
            let Ok(m) = t.pty.term.lock() else { return false };
            let f = |p: Pos| (p.0.saturating_sub(m.dropped), p.1);
            m.text(f(a), f(b))
        };
        t.sel = None;
        if s.is_empty() { return false; }
        clipboard_set_text(&s);
        true
    }

    fn zoom(&mut self, d: f32) {
        self.size = if d == 0.0 { 19.0 } else { (self.size + d).clamp(12.0, 40.0) };
        set_setting("TermSize", &format!("{:.0}", self.size));
    }

    /// true — клавиша обработана здесь, следующий WM_CHAR не нужен
    fn key(&mut self, vk: u16) -> bool {
        let st = |k: u16| unsafe { GetKeyState(k as i32) < 0 };
        let (c, s, a) = (st(VK_CONTROL), st(VK_SHIFT), st(VK_MENU));
        if c && !a {
            match vk {
                0x54 => { self.want = Some(self.tabs.get(self.cur).map(|t| t.shell.clone()).filter(|s| !matches!(s, Shell::Run(_))).unwrap_or(Shell::Ps)); return true; }
                0x57 => { let i = self.cur; self.close_tab(i); return true; }
                0x56 => { self.paste(); return true; }
                0x43 if s || self.tabs.get(self.cur).map(|t| t.sel.is_some()).unwrap_or(false) => { self.copy(); return true; }
                VK_TAB => {
                    let n = self.tabs.len().max(1);
                    self.cur = if s { (self.cur + n - 1) % n } else { (self.cur + 1) % n };
                    return true;
                }
                0x31..=0x39 => { let i = (vk - 0x31) as usize; if i < self.tabs.len() { self.cur = i; } return true; }
                VK_OEM_PLUS | VK_ADD => { self.zoom(1.0); return true; }
                VK_OEM_MINUS | VK_SUBTRACT => { self.zoom(-1.0); return true; }
                0x30 | VK_NUMPAD0 => { self.zoom(0.0); return true; }
                _ => {}
            }
        }
        if let Some(k) = alt_key(vk, c, s, a) { self.send(&k); return true; }
        if s && !c && vk == VK_INSERT { self.paste(); return true; }
        if s && !c && (vk == VK_PRIOR || vk == VK_NEXT) {
            let rows = self.tabs.get(self.cur).map(|t| t.pty.size.1).unwrap_or(20) as f32 - 1.0;
            self.scroll(if vk == VK_PRIOR { rows } else { -rows });
            return true;
        }
        let app = self.tabs.get(self.cur).and_then(|t| t.pty.term.lock().ok().map(|x| x.app_keys)).unwrap_or(false);
        let m = 1 + s as u32 + 2 * a as u32 + 4 * c as u32;
        let csi = |f: char| if m > 1 { format!("\x1b[1;{m}{f}") } else if app && !matches!(f, 'P'..='S') { format!("\x1bO{f}") } else { format!("\x1b[{f}") };
        let til = |n: u32| if m > 1 { format!("\x1b[{n};{m}~") } else { format!("\x1b[{n}~") };
        let f1 = |f: char| if m > 1 { format!("\x1b[1;{m}{f}") } else { format!("\x1bO{f}") };
        let q = match vk {
            VK_UP => csi('A'), VK_DOWN => csi('B'), VK_RIGHT => csi('C'), VK_LEFT => csi('D'), VK_HOME => csi('H'), VK_END => csi('F'),
            VK_INSERT => til(2), VK_DELETE => til(3), VK_PRIOR => til(5), VK_NEXT => til(6),
            VK_F1 => f1('P'), VK_F2 => f1('Q'), VK_F3 => f1('R'), VK_F4 if !a => f1('S'),
            VK_F5 => til(15), VK_F6 => til(17), VK_F7 => til(18), VK_F8 => til(19), VK_F9 => til(20), VK_F10 => til(21), VK_F11 => til(23), VK_F12 => til(24),
            VK_TAB if s => "\x1b[Z".into(),
            _ => return false,
        };
        self.send(q.as_bytes());
        true
    }

    fn scroll(&mut self, d: f32) {
        if let Some(t) = self.tabs.get_mut(self.cur) {
            let max = t.pty.term.lock().map(|m| m.back.len()).unwrap_or(0) as f32;
            t.scroll = (t.scroll + d).clamp(0.0, max);
        }
    }

    fn head(&mut self, ui: &mut Ui) {
        let p = ui.p;
        chrome(ui, 0.0);
        ui.c.image(&art::get(Pose::Head), 14.0, 9.0, 36.0, 36.0, 1.0);
        let mut x = 60.0;
        if self.admin {
            icon(ui.c, Ic::Shield, x, 18.0, 18.0, p.accent);
            x += 28.0;
        }
        let n = self.tabs.len().max(1) as f32;
        let tw = ((ui.w - x - 60.0 - 150.0) / n - 6.0).clamp(64.0, 210.0);
        let mut close = None;
        for i in 0..self.tabs.len() {
            let on = i == self.cur;
            let t = &self.tabs[i];
            let raw = t.pty.term.lock().map(|m| m.title.clone()).unwrap_or_default();
            let title = tab_title(&raw, &t.shell);
            let id = idn("term_tab", t.id as usize);
            let k = ui.anim_from(id, 0.0, 1.0, 0.06);
            let w = tw * k.max(0.3);
            ui.nodrag(x, 9.0, w, 36.0);
            let hov = ui.hover(x, 9.0, w, 36.0);
            if on { ui.c.rrect(x, 9.0, w, 36.0, 13.0, p.accent); } else if hov { ui.c.rrect(x, 9.0, w, 36.0, 13.0, p.surface); }
            let ink = if on { p.on_accent } else { p.muted };
            icon(ui.c, if t.shell == Shell::Ps { Ic::Terminal } else { Ic::ChevRight }, x + 11.0, 19.0, 16.0, ink);
            ui.c.text_fit(F::Bold, 13.5, x + 34.0, 31.5, w - 64.0, ink, &title);
            let (cx, cy) = (x + w - 28.0, 17.0);
            if on || hov {
                let ch = ui.hover(cx, cy, 20.0, 20.0);
                if ch { ui.c.circle(cx + 10.0, cy + 10.0, 10.0, ink.a(50)); ui.cursor(Cursor::Hand); }
                icon(ui.c, Ic::Close, cx + 4.0, cy + 4.0, 12.0, ink);
                if ui.clicked(cx, cy, 20.0, 20.0) { close = Some(i); }
            }
            if close.is_none() && ui.pressed_in(x, 9.0, w, 36.0) { self.cur = i; }
            x += w + 6.0;
        }
        ui.nodrag(x, 9.0, 36.0, 36.0);
        if icon_button(ui, x, 9.0, 36.0, Ic::Plus, p.ink) {
            self.menu.show(x, 50.0, vec![
                MenuItem::new("PowerShell", Some(Ic::Terminal)).hint("Ctrl+T"),
                MenuItem::new("Командная строка", Some(Ic::ChevRight)),
                MenuItem::new("PowerShell от администратора", Some(Ic::Shield)).sep().off(self.admin),
                MenuItem::new("Командная строка от администратора", Some(Ic::Shield)).off(self.admin),
            ], 1);
        }
        if let Some(i) = close { self.close_tab(i); }
    }

    /// карточка справа, пока в новой вкладке ничего не запускали
    fn hello(&mut self, ui: &mut Ui, k: f32, pal: &[Rgba; 16]) {
        let p = ui.p;
        let (w, h) = (330.0, 268.0);
        if ui.w < 860.0 || ui.h < 400.0 { return; }
        let (x, y) = (ui.w - w - 34.0 + (1.0 - k) * 24.0, HEAD + 22.0);
        let al = |c: Rgba| c.a((c.3 as f32 * k) as u8);
        ui.c.rrect(x, y, w, h, 24.0, al(p.surface));
        let img = art::get(Pose::Work);
        let mh = 122.0;
        let mw = mh * img.w() as f32 / img.h() as f32;
        ui.c.image(&img, x + w - mw - 18.0, y + 14.0, mw, mh, k);
        ui.c.text(F::Extra, 21.0, x + 22.0, y + 42.0, al(p.ink), "MimiOS");
        ui.c.text(F::Semi, 13.0, x + 22.0, y + 63.0, al(p.muted), &format!("{}, терминал", user_name()));
        for (i, c) in pal[1..7].iter().enumerate() { ui.c.circle(x + 30.0 + i as f32 * 21.0, y + 90.0, 7.0, al(*c)); }
        if self.info.is_none() { self.info = Some(crate::sys::info::get()); }
        let Some(inf) = &self.info else { return };
        let gpu = inf.gpus.first().cloned().unwrap_or_default();
        let (used, total) = { let m = crate::sys::procs::memory(); (m.0, m.1) };
        let up = crate::sys::info::fmt_uptime(unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000);
        let rows = [(Ic::Cpu, inf.cpu.clone()), (Ic::Display, gpu), (Ic::Ram, format!("{} из {}", fmt_size(used), fmt_size(total))), (Ic::Clock, format!("Включён {up}"))];
        let mut ry = y + 142.0;
        for (ic, t) in rows {
            if t.is_empty() { continue; }
            icon(ui.c, ic, x + 22.0, ry, 17.0, al(p.accent));
            ui.c.text_fit(F::Semi, 13.5, x + 50.0, ry + 13.5, w - 72.0, al(p.ink), &t);
            ry += 29.0;
        }
    }

    fn body(&mut self, ui: &mut Ui, bg: Rgba, pal: &[Rgba; 16]) {
        let p = ui.p;
        let s = ui.c.s;
        let px = (self.size * s).round();
        let (cw, ch) = font::cell(px);
        let (x0, y0) = ((PX * s) as i32, ((HEAD + 12.0) * s) as i32);
        let cols = ((ui.c.pw() as i32 - x0 * 2) / cw).max(10) as usize;
        let rows = ((ui.c.ph() as i32 - y0 - (10.0 * s) as i32) / ch).max(3) as usize;
        if let Some(sh) = self.want.take() { self.open_tab(sh, cols, rows); }
        if let Some(e) = &self.error {
            art::draw(ui.c, Pose::Oops, ui.w / 2.0 - 60.0, ui.h / 2.0 + 10.0, 150.0);
            ui.c.text_center(F::Bold, 16.0, ui.w / 2.0, ui.h / 2.0 + 46.0, p.ink, e);
        }
        if self.tabs.is_empty() { return; }
        let active = ui.active && !self.menu.open;
        let (mx, my) = (ui.inp.mx, ui.inp.my);
        let area = (0.0, HEAD, ui.w - 14.0, ui.h - HEAD);
        let inside = ui.hover(area.0, area.1, area.2, area.3) && !self.menu.open;
        if ui.inp.wheel != 0.0 && !self.menu.open {
            let d = std::mem::take(&mut ui.inp.wheel);
            if ui.inp.ctrl { self.zoom(d.signum()); ui.animate(); }
            else {
                let (alt, app, ev) = {
                    let x = ((((mx * s) as i32 - x0) / cw).max(0) as usize).min(cols - 1);
                    let y = ((((my * s) as i32 - y0) / ch).max(0) as usize).min(rows - 1);
                    self.tabs[self.cur].pty.term.lock().map(|m| (m.alt_on, m.app_keys, m.mouse_event(if d > 0.0 { 64 } else { 65 }, x, y, true))).unwrap_or((false, false, None))
                };
                // с Shift листаем историю терминала, даже если колесо нужно программе
                if alt || ev.is_some() && !ui.inp.shift {
                    // тачпад присылает доли щелчка: копим до целого
                    if self.wheel * d < 0.0 { self.wheel = 0.0; }
                    self.wheel += d;
                    let n = self.wheel.abs().floor() as usize;
                    self.wheel -= self.wheel.signum() * n as f32;
                    let one = ev.unwrap_or_else(|| match (d > 0.0, app) { (true, false) => "\x1b[A", (false, false) => "\x1b[B", (true, true) => "\x1bOA", (false, true) => "\x1bOB" }.repeat(3).into_bytes());
                    if n > 0 { self.tabs[self.cur].pty.write(&one.repeat(n)); }
                } else { self.scroll(d * 3.0); }
            }
        }
        let t = &mut self.tabs[self.cur];
        t.pty.dirty.store(false, Ordering::Release);
        t.pty.resize(cols, rows);
        // ответы программе уходят после отрисовки: запись может ждать, а замок нужен читающему потоку
        let mut out: Vec<u8> = Vec::new();
        let term = t.pty.term.clone();
        let Ok(guard) = term.lock() else { return };
        let m = &*guard;
        // у полноэкранной программы истории нет
        t.scroll = if m.alt_on { 0.0 } else { t.scroll.min(m.back.len() as f32) };
        let first = m.back.len() - t.scroll.round() as usize;
        // мышь: выделение
        let at = |mx: f32, my: f32| -> Pos {
            let c = (((mx * s) as i32 - x0) as f32 / cw as f32).floor().clamp(0.0, cols as f32 - 1.0) as usize;
            let r = (((my * s) as i32 - y0) as f32 / ch as f32).floor().clamp(0.0, rows as f32 - 1.0) as usize;
            (first + r + m.dropped, c)
        };
        let mut link = None;
        if inside {
            ui.cursor(Cursor::IBeam);
            if ui.inp.ctrl {
                let (l, c) = at(mx, my);
                link = m.line(l - m.dropped).and_then(|r| url_at(r, c));
                if link.is_some() { ui.cursor(Cursor::Hand); }
            }
        }
        // программа сама следит за мышью: щелчки отдаём ей; с Shift — обычное выделение
        let cell = { let p = at(mx, my); (p.1, p.0 - first - m.dropped) };
        if ui.inp.pressed && inside && !ui.inp.used && m.mouse != 0 && !ui.inp.shift && link.is_none() {
            ui.inp.used = true;
            t.sel = None;
            self.mouse = Some(cell);
            if let Some(e) = m.mouse_event(0, cell.0, cell.1, true) { out.extend(e); }
        }
        if let Some(was) = self.mouse {
            if ui.inp.down && was != cell && m.mouse >= 1002 { if let Some(e) = m.mouse_event(32, cell.0, cell.1, true) { out.extend(e); } self.mouse = Some(cell); }
            if !ui.inp.down { if let Some(e) = m.mouse_event(0, cell.0, cell.1, false) { out.extend(e); } self.mouse = None; }
        }
        if ui.inp.pressed && inside && !ui.inp.used {
            ui.inp.used = true;
            let pos = at(mx, my);
            if let Some(u) = &link { shell_open(u, None, None, None); }
            else if ui.inp.dbl {
                if let Some(r) = m.line(pos.0 - m.dropped) {
                    let word = |c: &Cell| !c.ch.is_whitespace() && !"\"'()[]{}<>|,;".contains(c.ch);
                    if r.get(pos.1).map(word).unwrap_or(false) {
                        let (mut a, mut b) = (pos.1, pos.1);
                        while a > 0 && word(&r[a - 1]) { a -= 1; }
                        while b + 1 < r.len() && word(&r[b + 1]) { b += 1; }
                        t.sel = Some(((pos.0, a), (pos.0, b)));
                    }
                }
            } else { t.sel = None; self.selecting = true; }
        }
        if self.selecting {
            if ui.inp.down || ui.inp.released {
                let (px0, py0) = (ui.inp.px, ui.inp.py);
                if (mx - px0).abs() + (my - py0).abs() > 4.0 {
                    let a = t.sel.map(|v| v.0).unwrap_or_else(|| at(px0, py0));
                    t.sel = Some((a, at(mx, my)));
                    // у края окна выделение прокручивает историю
                    if my < HEAD { t.scroll = (t.scroll + 1.0).min(m.back.len() as f32); ui.animate(); }
                    if my > ui.h { t.scroll = (t.scroll - 1.0).max(0.0); ui.animate(); }
                }
            }
            if !ui.inp.down { self.selecting = false; }
        }
        // сетка
        let ink = p.ink;
        let sel = t.sel.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        let sel_bg = p.glow.a(80);
        for r in 0..rows {
            let li = first + r;
            let Some(row) = m.line(li) else { break };
            let y = y0 + r as i32 * ch;
            // фон одинаковых ячеек — одним прямоугольником
            let look = |c: &Cell| -> (Rgba, Option<Rgba>) {
                let mut f = color(c.fg, pal, ink);
                // «чёрный» фон программы — это фон окна
                let mut b = if c.bg == DEF || c.bg == idx(0) { None } else { Some(color(c.bg, pal, bg)) };
                if c.at & INV != 0 { let o = b.unwrap_or(bg); b = Some(f); f = o; }
                if c.at & BOLD != 0 && c.fg >> 24 == 1 && c.fg & 255 < 8 && b.is_none() { f = pal[(c.fg & 255) as usize + 8]; }
                if c.at & DIM != 0 { f = f.mix(bg, 0.4); }
                (f, b)
            };
            let mut i = 0;
            while i < row.len().min(cols) {
                let b = look(&row[i]).1;
                let mut j = i + 1;
                while j < row.len().min(cols) && look(&row[j]).1 == b { j += 1; }
                if let Some(b) = b { font::fill(ui.c, x0 + i as i32 * cw, y, (j - i) as i32 * cw, ch, b); }
                i = j;
            }
            if let Some((a, b)) = sel {
                let l = li + m.dropped;
                if l >= a.0 && l <= b.0 {
                    let from = if l == a.0 { a.1 } else { 0 };
                    let to = if l == b.0 { b.1 + 1 } else { cols };
                    if to > from { font::fill(ui.c, x0 + from as i32 * cw, y, (to - from) as i32 * cw, ch, sel_bg); }
                }
            }
            for (i, c) in row.iter().take(cols).enumerate() {
                if c.at & (TAIL | HIDE) != 0 { continue; }
                let (f, _) = look(c);
                let x = x0 + i as i32 * cw;
                if c.ch != ' ' { font::draw(ui.c, c.ch, c.at & BOLD != 0, px, x, y, width(c.ch) == 2, f); }
                let th = (s * 1.2).round().max(1.0) as i32;
                if c.at & UNDER != 0 { font::fill(ui.c, x, y + ch - th * 2, cw, th, f); }
                if c.at & STRIKE != 0 { font::fill(ui.c, x, y + ch / 2, cw, th, f); }
            }
        }
        // курсор
        let cy = m.back.len() + m.y;
        if m.cursor_on && cy >= first && cy < first + rows {
            let (x, y) = (x0 + m.x as i32 * cw, y0 + (cy - first) as i32 * ch);
            let g = p.glow;
            if !active { ui.c.rrect_stroke(x as f32 / s + 0.75, y as f32 / s + 1.5, cw as f32 / s - 1.5, ch as f32 / s - 3.0, 3.0, 1.5, g.a(170)); }
            else if ((ui.now - self.blink) / 0.53) as i64 % 2 == 0 {
                match m.shape {
                    1 | 2 => {
                        ui.c.rrect(x as f32 / s, y as f32 / s + 1.0, cw as f32 / s, ch as f32 / s - 2.0, 3.0, g);
                        if let Some(c) = m.scr[m.y].get(m.x) { if c.ch != ' ' { font::draw(ui.c, c.ch, false, px, x, y, false, bg); } }
                    }
                    3 | 4 => font::fill(ui.c, x, y + ch - (3.0 * s) as i32, cw, (2.5 * s) as i32, g),
                    _ => ui.c.rrect(x as f32 / s, y as f32 / s + 2.0, 2.5, ch as f32 / s - 4.0, 1.2, g),
                }
            }
        }
        // полоса прокрутки
        let total = m.back.len() + rows;
        if total > rows && !m.alt_on {
            let (bx, by, bh) = (ui.w - 13.0, HEAD + 10.0, ui.h - HEAD - 20.0);
            let hh = (bh * rows as f32 / total as f32).max(34.0);
            let maxs = m.back.len() as f32;
            let ty = by + (bh - hh) * (1.0 - t.scroll / maxs);
            let hov = ui.hover(bx - 4.0, by, 16.0, bh);
            if ui.inp.pressed && hov { self.bar_drag = true; }
            if !ui.inp.down { self.bar_drag = false; }
            if self.bar_drag { t.scroll = ((1.0 - (my - by - hh / 2.0) / (bh - hh)) * maxs).clamp(0.0, maxs); }
            ui.c.rrect(bx, ty, if hov || self.bar_drag { 7.0 } else { 5.0 }, hh, 3.5, p.muted.a(if hov || self.bar_drag { 190 } else { 90 }));
        }
        drop(guard);
        if !out.is_empty() { t.pty.write(&out); }
    }

}

/// Alt с буквой — команда программе, и в русской раскладке она та же: Alt+V, а не Alt+М
fn alt_key(vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<Vec<u8>> {
    if !alt || ctrl || !(0x41..=0x5A).contains(&vk) { return None; }
    let c = vk as u8;
    Some(vec![0x1b, if shift { c } else { c.to_ascii_lowercase() }])
}

/// "C:\Windows\System32\cmd.exe - ping ya.ru" → "ping ya.ru", путь → последняя папка
fn tab_title(raw: &str, sh: &Shell) -> String {
    let l = raw.to_lowercase();
    if let Some((_, t)) = raw.split_once(" - ") { if l.contains(".exe") && !t.trim().is_empty() && t.trim() != "cd  ." && t.trim() != "cd ." { return t.trim().to_string(); } }
    // заголовок задаёт наше приглашение: «папка - команда»
    if raw.get(1..3) == Some(":\\") { if let Some((_, t)) = raw.rsplit_once(" - ") { if !t.trim().is_empty() { return t.trim().to_string(); } } }
    if raw.is_empty() || l.contains(".exe") { return sh.name().to_string(); }
    if raw.starts_with('~') || raw.get(1..2) == Some(":") {
        let t = raw.trim_end_matches('\\').rsplit('\\').next().unwrap_or(raw);
        return if t == "~" { sh.name().to_string() } else { t.to_string() };
    }
    raw.to_string()
}

fn url_at(r: &Row, c: usize) -> Option<String> {
    let ok = |c: &Cell| !c.ch.is_whitespace() && !"\"'<>|`".contains(c.ch);
    if !r.get(c).map(ok).unwrap_or(false) { return None; }
    let (mut a, mut b) = (c, c);
    while a > 0 && ok(&r[a - 1]) { a -= 1; }
    while b + 1 < r.len() && ok(&r[b + 1]) { b += 1; }
    let w: String = r[a..=b].iter().map(|c| c.ch).collect();
    let i = w.find("https://").or_else(|| w.find("http://"))?;
    Some(w[i..].trim_end_matches(['.', ',', ')', ';', ':']).to_string())
}

impl View for Terminal {
    fn frame(&mut self, ui: &mut Ui) {
        self.hwnd = ui.hwnd;
        // программа вкладки завершилась (exit): вкладка закрывается сама
        while let Some(i) = self.tabs.iter().position(|t| t.pty.dead.load(Ordering::Acquire)) { self.close_tab(i); }
        let base = ui.p;
        ui.p = base.on_cocoa();
        let (bg, pal) = colors(&base);
        ui.p.surface = bg.mix(ui.p.on_side, 0.09);
        ui.p.hover = ui.p.surface;
        ui.p.press = ui.p.surface;
        ui.p.accent = base.glow;
        ui.c.clear(bg);
        if !self.tabs.is_empty() || self.want.is_some() || self.error.is_some() { self.body(ui, bg, &pal); }
        if let Some((used, fade)) = self.tabs.get(self.cur).map(|t| (t.used, t.fade)) {
            let k = if used { 1.0 - ((ui.now - fade) / 0.18) as f32 } else { 1.0 };
            if k > 0.0 { self.hello(ui, k.clamp(0.0, 1.0), &pal); if used { ui.animate(); } }
        }
        self.head(ui);
        if ui.rclicked(0.0, HEAD, ui.w, ui.h - HEAD) && !self.menu.open {
            let has = self.tabs.get(self.cur).map(|t| t.sel.is_some()).unwrap_or(false);
            self.menu.show(ui.inp.mx, ui.inp.my, vec![
                MenuItem::new("Копировать", Some(Ic::Copy)).hint("Ctrl+C").off(!has),
                MenuItem::new("Вставить", Some(Ic::Paste)).hint("Ctrl+V"),
                MenuItem::new("Выделить всё", Some(Ic::List)),
                MenuItem::new("Очистить экран", Some(Ic::Trash)).sep(),
            ], 2);
        }
        ui.p = base;
        if let Some(i) = menu(ui, &mut self.menu) {
            match (self.menu.tag, i) {
                (1, 0) => self.want = Some(Shell::Ps),
                (1, 1) => self.want = Some(Shell::Cmd),
                (1, n) => { let c = n == 3; host::later(move || { open_admin(c); }); }
                (2, 0) => { self.copy(); }
                (2, 1) => self.paste(),
                (2, 2) => if let Some(t) = self.tabs.get_mut(self.cur) {
                    let v = t.pty.term.lock().map(|m| ((m.dropped, 0), (m.dropped + m.back.len() + m.y, m.cols - 1))).ok();
                    t.sel = v;
                },
                (2, 3) => {
                    if let Some(t) = self.tabs.get_mut(self.cur) { if let Ok(mut m) = t.pty.term.lock() { m.dropped += m.back.len(); m.back.clear(); } t.scroll = 0.0; }
                    self.send(b"\x1bcls\r");
                }
                _ => {}
            }
            ui.animate();
        }
    }

    fn timer(&mut self, hwnd: HWND, id: usize) -> bool { id == 1 && unsafe { GetForegroundWindow() } == hwnd }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        if msg == self.theme_msg && msg != 0 { host::set_dark(theme_dark()); host::later(move || host::redraw(hwnd)); return Some(0); }
        if self.menu.open || self.tabs.is_empty() { return None; }
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                self.skip_char = false;
                let vk = wp as u16;
                if msg == WM_SYSKEYDOWN && (vk == VK_F4 || vk == VK_MENU || vk == VK_SPACE) { return None; }
                if vk == VK_RETURN { if let Some(t) = self.tabs.get_mut(self.cur) { if !t.used { t.used = true; t.fade = host::now(); } } }
                if self.key(vk) { self.skip_char = true; host::later(move || host::redraw(hwnd)); return Some(0); }
                Some(0)
            }
            WM_CHAR | WM_SYSCHAR => {
                if std::mem::take(&mut self.skip_char) { return Some(0); }
                let u = wp as u16;
                if (0xD800..0xDC00).contains(&u) { self.high = u; return Some(0); }
                let Some(Ok(c)) = (if (0xDC00..0xE000).contains(&u) { char::decode_utf16([self.high, u]).next() } else { char::decode_utf16([u]).next() }) else { return Some(0) };
                let mut s = String::new();
                if msg == WM_SYSCHAR { s.push('\x1b'); }
                // Backspace и Ctrl+Backspace у консоли наоборот
                s.push(match c { '\x08' => '\x7f', '\x7f' => '\x08', c => c });
                self.send(s.as_bytes());
                Some(0)
            }
            _ => None,
        }
    }

    fn min_size(&self) -> (f32, f32) { (520.0, 320.0) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn alt_letters_ignore_layout() {
        assert_eq!(super::alt_key(0x56, false, false, true).unwrap(), b"\x1bv");
        assert_eq!(super::alt_key(0x56, false, true, true).unwrap(), b"\x1bV");
        // AltGr и обычные буквы — это текст
        assert!(super::alt_key(0x56, true, false, true).is_none() && super::alt_key(0x56, false, false, false).is_none());
    }
}
