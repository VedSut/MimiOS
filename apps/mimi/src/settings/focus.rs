//! «Только игра» в разделе «Игры»: какие программы закрывать или приглушать на время игры.

use super::*;
use crate::shell::apps::{draw_icon, IconSrc};
use crate::shell::focus::{self, rules::{can_close, chromium, gecko, key, suggest, terminal, trays, Mode, Rule}};

#[derive(Clone, Default)]
pub(super) struct Data { list: Vec<(Rule, String)>, run: Vec<focus::Open>, pick: bool }

impl Data {
    /// не в потоке окна: имена читаются из файлов, а значки трея спрашиваются у Проводника
    pub(super) fn read() -> Self { Data { list: focus::rules().into_iter().map(|r| { let n = focus::name(&r.exe); (r, n) }).collect(), run: focus::running(), pick: false } }
    #[cfg(test)]
    pub(super) fn sample(pick: bool) -> Self {
        let r = |exe: &str, mode: Mode, n: &str| (Rule { exe: exe.into(), mode }, n.to_string());
        let o = |exe: &str, n: &str, mute: bool| focus::Open { exe: exe.into(), name: n.into(), mute };
        let run = vec![o(r"C:\Program Files\OBS\obs.exe", "OBS Studio", false), o(r"C:\Users\Mimi\AppData\Local\Viber\Viber.exe", "Viber", true)];
        Data { list: vec![r(r"C:\Program Files\Google\chrome.exe", Mode::Close, "Google Chrome"), r(r"C:\Users\Mimi\Discord\app-1.0.9\Discord.exe", Mode::Mute, "Discord"), r(r"C:\Apps\Telegram.exe", Mode::Close, "Telegram Desktop"), r(r"C:\Apps\Figma.exe", Mode::Close, "Figma")], run, pick }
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

    pub(super) fn focus_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        const MODES: [&str; 2] = ["Закрыть", "Приглушить"];
        let sw = MODES.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        // выбор справа, а в узком окне — под подписью
        let wide = w > sw + 380.0;
        let rh = if wide { ROW } else { ROW + 46.0 };
        let run: Vec<focus::Open> = self.focus.run.iter().filter(|o| !self.focus.list.iter().any(|r| key(&r.0.exe) == key(&o.exe))).cloned().collect();
        let picks = if self.focus.pick { run.len().max(1) as f32 * ROW } else { 0.0 };

        y = group_title(ui, x, y, "Только игра");
        group(ui, x, y, w, ROW * 2.0 + self.focus.list.len() as f32 * rh + picks);
        let on = flag("Focus", false);
        row_text(ui, x, y, w, ROW, "Только игра", "Лишнее закроется, когда начнётся игра, и вернётся после неё", 90.0);
        if toggle(ui, x + w - 64.0, y + 22.0, on) { set_flag("Focus", !on); broadcast_settings(); }
        y += ROW;

        let mut drop = None;
        for i in 0..self.focus.list.len() {
            let (r, name) = self.focus.list[i].clone();
            hairline(ui, x, y, w);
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

        hairline(ui, x, y, w);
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
            for (n, w, d) in [("empty", 1100.0, Data::default()), ("list", 1100.0, Data::sample(false)), ("pick", 1100.0, Data::sample(true)), ("narrow", 820.0, Data::sample(true))] {
                let mut s = blank(Page::Games);
                s.who = ("Mimi".into(), "MIMIOS".into());
                s.ready.push(Page::Games);
                s.focus = d;
                s.shown_at = -10.0;
                host::snapshot(&mut s, w, 960.0, 1.0, &format!("{dir}/focus_{n}_{}.png", if dark { "dark" } else { "light" }), false, None);
            }
        }
    }
}
