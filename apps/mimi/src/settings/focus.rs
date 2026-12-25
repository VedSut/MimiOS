//! «Что закрывать» в разделе «Игры»: ничего, программы по списку или всё, кроме исключений.

use super::*;
use crate::shell::apps::{draw_icon, IconSrc};
use super::profiles::LEVELS;
use crate::shell::focus::{self, profile::Level, rules::{spared, can_close, chromium, gecko, key, suggest, terminal, trays, Mode, Rule}};

#[derive(Clone, Default)]
pub(super) struct Data { list: Vec<(Rule, String)>, run: Vec<focus::Open>, pick: bool, /** исключения: запись, имя, где лежит (для значка) */ spare: Vec<(String, String, String)> }

/// исключение для показа: Discord записан без папки, поэтому ищем его среди открытых и на обычном месте
fn shown(s: &str, run: &[focus::Open]) -> (String, String, String) {
    if s.contains('\\') { return (s.into(), focus::name(s), s.into()); }
    let at = run.iter().map(|o| o.exe.clone()).find(|e| spared(e, &[s.to_string()])).or_else(|| {
        let d = std::path::PathBuf::from(env("LOCALAPPDATA")).join(s.trim_end_matches(".exe"));
        std::fs::read_dir(d).ok()?.flatten().map(|e| e.path().join(s)).filter(|p| p.is_file()).last().map(|p| p.to_string_lossy().to_string())
    });
    let t = s.trim_end_matches(".exe");
    let name = t.chars().next().map(|c| c.to_uppercase().collect::<String>() + &t[c.len_utf8()..]).unwrap_or_default();
    (s.into(), name, at.unwrap_or_else(|| s.into()))
}

impl Data {
    /// не в потоке окна: имена читаются из файлов, а значки трея спрашиваются у Проводника
    pub(super) fn read() -> Self {
        let run = focus::running();
        Data { list: focus::rules().into_iter().map(|r| { let n = focus::name(&r.exe); (r, n) }).collect(), spare: focus::spares().iter().map(|s| shown(s, &run)).collect(), run, pick: false }
    }
    #[cfg(test)]
    pub(super) fn sample(pick: bool) -> Self {
        let r = |exe: &str, mode: Mode, n: &str| (Rule { exe: exe.into(), mode }, n.to_string());
        let o = |exe: &str, n: &str, mute: bool| focus::Open { exe: exe.into(), name: n.into(), mute };
        let run = vec![o(r"C:\Program Files\OBS\obs.exe", "OBS Studio", false), o(r"C:\Users\Mimi\AppData\Local\Viber\Viber.exe", "Viber", true)];
        Data { list: vec![r(r"C:\Program Files\Google\chrome.exe", Mode::Close, "Google Chrome"), r(r"C:\Users\Mimi\Discord\app-1.0.9\Discord.exe", Mode::Mute, "Discord"), r(r"C:\Apps\Telegram.exe", Mode::Close, "Telegram Desktop"), r(r"C:\Apps\Figma.exe", Mode::Close, "Figma")], run, pick, spare: vec![("discord.exe".into(), "Discord".into(), "discord.exe".into())] }
    }
    fn save(&self) { focus::set_rules(&self.list.iter().map(|r| r.0.clone()).collect::<Vec<_>>()); }
}

/// что будет с программой
fn about(r: &Rule) -> &'static str {
    match r.mode {
        _ if terminal(&r.exe) => "Останется открытой, но уступит игре: закрытие прервало бы её работу",
        _ if !can_close(&r.exe) => "Останется открытой, но уступит игре. Закрыть её нельзя: она из Microsoft Store",
        Mode::Mute => "Останется открытой, но уступит игре процессор и память",
        // приватное окно не возвращает ни один браузер
        Mode::Close if chromium(&r.exe) => "Закроется, только если окно одно. Вернёт вкладки, кроме приватных",
        Mode::Close if gecko(&r.exe) => "Закроется, только если окно одно. Вкладки вернёт, если сам их хранит",
        Mode::Close if trays(&r.exe) => "Если вместо закрытия уйдёт в трей, просто уступит игре",
        Mode::Close => "Закроется и откроется снова после игры",
    }
}

impl Settings {
    fn focus_icon(&mut self, ui: &mut Ui, exe: &str, name: &str, x: f32, y: f32) { let p = ui.p; draw_icon(ui.c, &mut self.ld, &IconSrc::Shell(exe.into()), name, x + 16.0, y + 16.0, 36.0, &p); }

    /// общий режим и то, что к нему относится: список или исключения
    pub(super) fn focus_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let level = self.level();
        let names: Vec<&str> = LEVELS.iter().map(|l| l.1).collect();
        let sw = names.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        y = group_title(ui, x, y, "Что закрывать во время игры");
        let wide = w > sw + 300.0;
        let rh = if wide { ROW } else { ROW + 48.0 };
        let d = match level {
            Level::Off => "Программы остаются открытыми",
            Level::Soft => "Закроются программы из списка, после игры вернутся",
            Level::Hard => "Закроется всё, кроме исключений, после игры вернётся",
        };
        group(ui, x, y, w, rh);
        row_text(ui, x, y, w, ROW, "Закрывать", d, if wide { sw + 40.0 } else { 20.0 });
        let (sx, sy) = if wide { (x + w - 20.0 - sw, y + 16.0) } else { (x + 20.0, y + ROW - 4.0) };
        if let Some(i) = segmented(ui, sx, sy, &names, LEVELS.iter().position(|l| l.0 == level).unwrap_or(0)) { self.set_level(LEVELS[i].0); self.focus.pick = false; }
        y += rh + 20.0;
        match level { Level::Off => y + 8.0, Level::Soft => self.focus_list(ui, x, y, w), Level::Hard => self.spare_list(ui, x, y, w) }
    }

    fn spare_list(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        let keep: Vec<String> = self.focus.spare.iter().map(|s| s.0.clone()).collect();
        let run: Vec<focus::Open> = self.focus.run.iter().filter(|o| !spared(&o.exe, &keep)).cloned().collect();
        let pick = self.focus.pick;
        let picks = if pick { run.len().max(1) as f32 * ROW } else { 0.0 };
        // предупреждение на две строки: режим сильный, и сюрпризов быть не должно
        let note = ui.c.wrap(F::Medium, 13.5, "Программы закрываются, как при выключении компьютера: загрузки прервутся, а если есть несохранённое, программа останется открытой. Терминалы, драйверы мыши и звука, VPN, запись видео и античит Mimi не закрывает.", w - 40.0);
        let nh = note.len() as f32 * 19.0 + 26.0;
        group(ui, x, y, w, ROW * (self.focus.spare.len() + 2) as f32 + picks + nh);
        for (i, l) in note.iter().enumerate() { ui.c.text(F::Medium, 13.5, x + 20.0, y + 27.0 + i as f32 * 19.0, p.muted, l); }
        y += nh;
        hairline(ui, x, y, w);
        row_text(ui, x, y, w, ROW, "И рабочий стол Windows", "Значки на нём исчезнут до конца игры, док останется", 90.0);
        let on = flag("FocusDesk", true);
        if toggle(ui, x + w - 64.0, y + 22.0, on) { set_flag("FocusDesk", !on); broadcast_settings(); }
        y += ROW;
        let mut drop = None;
        for i in 0..self.focus.spare.len() {
            let (_, name, at) = self.focus.spare[i].clone();
            hairline(ui, x, y, w);
            self.focus_icon(ui, &at, &name, x, y);
            row_text(ui, x + 44.0, y, w - 44.0, ROW, &name, "Останется открытой", 44.0);
            if icon_button(ui, x + w - 52.0, y + 16.0, 36.0, Ic::Close, p.muted) { drop = Some(i); }
            y += ROW;
        }
        hairline(ui, x, y, w);
        let bw = 104.0;
        row_text(ui, x, y, w, ROW, "Добавить исключение", "Выбери из тех, что сейчас открыты", bw + 36.0);
        if button(ui, x + w - 20.0 - bw, y + 15.0, bw, 38.0, if pick { "Готово" } else { "Выбрать" }, if pick { Btn::Primary } else { Btn::Outline }) { self.focus.pick = !pick; if !pick { self.focus_reload(); } }
        y += ROW;
        let mut add = None;
        if pick {
            if run.is_empty() { hairline(ui, x, y, w); row_text(ui, x, y, w, ROW, "Добавлять некого", "Открой программу, и она появится здесь", 20.0); y += ROW; }
            for o in &run {
                hairline(ui, x, y, w);
                self.focus_icon(ui, &o.exe, &o.name, x, y);
                row_text(ui, x + 44.0, y, w - 44.0, ROW, &o.name, &o.exe, bw + 36.0);
                if button(ui, x + w - 20.0 - bw, y + 15.0, bw, 38.0, "Добавить", Btn::Soft) { add = Some((o.exe.clone(), o.name.clone(), o.exe.clone())); }
                y += ROW;
            }
        }
        if drop.is_some() || add.is_some() {
            if let Some(i) = drop { self.focus.spare.remove(i); }
            if let Some(a) = add { self.focus.spare.push(a); }
            focus::set_spares(&self.focus.spare.iter().map(|s| s.0.clone()).collect::<Vec<_>>());
        }
        y + 28.0
    }

    fn focus_list(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        const MODES: [&str; 2] = ["Закрыть", "Приглушить"];
        let sw = MODES.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        // выбор справа, а в узком окне — под подписью
        let wide = w > sw + 380.0;
        let rh = if wide { ROW } else { ROW + 46.0 };
        let run: Vec<focus::Open> = self.focus.run.iter().filter(|o| !self.focus.list.iter().any(|r| key(&r.0.exe) == key(&o.exe))).cloned().collect();
        let picks = if self.focus.pick { run.len().max(1) as f32 * ROW } else { 0.0 };

        group(ui, x, y, w, ROW + self.focus.list.len() as f32 * rh + picks);

        let mut drop = None;
        for i in 0..self.focus.list.len() {
            let (r, name) = self.focus.list[i].clone();
            if i > 0 { hairline(ui, x, y, w); }
            self.focus_icon(ui, &r.exe, &name, x, y);
            row_text(ui, x + 44.0, y, w - 44.0, ROW, &name, about(&r), if wide { sw + 62.0 } else { 44.0 });
            let (sx, sy) = if wide { (x + w - 60.0 - sw, y + 16.0) } else { (x + 64.0, y + ROW - 6.0) };
            if can_close(&r.exe) {
                if let Some(m) = segmented(ui, sx, sy, &MODES, (r.mode == Mode::Mute) as usize) { self.focus.list[i].0.mode = [Mode::Close, Mode::Mute][m]; self.focus.save(); }
            }
            if icon_button(ui, x + w - 52.0, y + 16.0, 36.0, Ic::Close, ui.p.muted) { drop = Some(i); }
            y += rh;
        }
        if let Some(i) = drop { self.focus.list.remove(i); self.focus.save(); }

        if !self.focus.list.is_empty() { hairline(ui, x, y, w); }
        let pick = self.focus.pick;
        let bw = 104.0;
        row_text(ui, x, y, w, ROW, "Добавить программу", if self.focus.list.is_empty() && !pick { "Пока ничего не выбрано, и закрывать нечего" } else { "Выбери из тех, что сейчас открыты" }, bw + 36.0);
        if button(ui, x + w - 20.0 - bw, y + 15.0, bw, 38.0, if pick { "Готово" } else { "Выбрать" }, if pick { Btn::Primary } else { Btn::Outline }) {
            self.focus.pick = !pick;
            if !pick { self.focus_reload(); }
        }
        y += ROW;
        if pick {
            if run.is_empty() { hairline(ui, x, y, w); row_text(ui, x, y, w, ROW, "Добавлять некого", "Открой программу, и она появится здесь", 20.0); y += ROW; }
            for o in &run {
                hairline(ui, x, y, w);
                self.focus_icon(ui, &o.exe, &o.name, x, y);
                row_text(ui, x + 44.0, y, w - 44.0, ROW, &o.name, &o.exe, bw + 36.0);
                if button(ui, x + w - 20.0 - bw, y + 15.0, bw, 38.0, "Добавить", Btn::Soft) {
                    self.focus.list.push((Rule { exe: o.exe.clone(), mode: suggest(&o.exe, o.mute) }, o.name.clone()));
                    self.focus.save();
                }
                y += ROW;
            }
        }
        y + 28.0
    }

    /// перечитать открытые программы
    fn focus_reload(&self) {
        let h = self.hwnd as isize;
        std::thread::spawn(move || {
            let run = focus::running();
            if let Ok(mut l) = LOADED.lock() { l.push((Page::Games, Box::new(move |s: &mut Settings| s.focus.run = run))); }
            unsafe { PostMessageW(h as HWND, host::WM_APP_REDRAW, 0, 0); }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for dark in [false, true] {
            host::set_dark(dark);
            use crate::sys::schemes::{ECO, PERF};
            for (n, w, d, l) in [("empty", 1100.0, Data::default(), Level::Soft), ("list", 1100.0, Data::sample(false), Level::Soft), ("pick", 1100.0, Data::sample(true), Level::Soft), ("narrow", 820.0, Data::sample(true), Level::Hard), ("hard", 1100.0, Data::sample(false), Level::Hard)] {
                let mut s = blank(Page::Games);
                s.who = ("Mimi".into(), "MIMIOS".into());
                s.ready.push(Page::Games);
                s.focus = d;
                s.prof = super::super::profiles::Data::sample(n == "pick");
                s.prof_level(l);
                s.schemes = [(PERF, "MimiOS Performance", true), (ECO, "MimiOS Экономия", false)].map(|(guid, n, active)| sysopts::Scheme { guid, name: n.into(), active }).to_vec();
                s.shown_at = -10.0;
                host::snapshot(&mut s, w, 1500.0, 1.0, &format!("{dir}/focus_{n}_{}.png", if dark { "dark" } else { "light" }), false, None);
                if n == "hard" { s.sub = Sub::Profile("Cyberpunk 2077".into()); host::snapshot(&mut s, w, 800.0, 1.0, &format!("{dir}/profile_{}.png", if dark { "dark" } else { "light" }), false, None); }
            }
        }
    }
}
