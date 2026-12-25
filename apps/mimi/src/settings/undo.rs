//! «Вернуть как было»: список снимков системы и возврат к одному из них.

use super::*;
use crate::sys::undo::{self, Point};

#[derive(Default)]
pub(super) struct Data { list: Option<Vec<Point>>, used: u64, /** делаем снимок или возвращаемся */ busy: bool }

impl Settings {
    pub(super) fn open_undo(&mut self) {
        if self.page != Page::System { self.load(Page::System); }
        self.open_sub(Sub::Undo);
        self.undo_reload();
    }

    fn undo_reload(&mut self) { self.aside(|| { let (l, u) = (undo::list(), undo::used()); Box::new(move |s| { s.undo.list = Some(l); s.undo.used = u; }) }); }

    fn undo_make(&mut self) {
        self.undo.busy = true;
        self.aside(|| {
            let r = run_capture(&mimi_exe().to_string_lossy(), &["--undo", "make", "Сделан вручную", "now"]);
            let (l, u) = (undo::list(), undo::used());
            Box::new(move |s| {
                (s.undo.busy, s.undo.list, s.undo.used) = (false, Some(l), u);
                s.toast(match r { Some((0, _)) => "Снимок готов.".to_string(), Some((_, t)) if !t.trim().is_empty() => format!("{}.", t.trim()), _ => "Снимок не получился.".into() });
            })
        });
    }

    pub(super) fn page_undo(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Вернуть как было", "Mimi запоминает систему перед каждой установкой и обновлением и раз в день. Что-то сломалось — вернись к любому снимку. Документы и фото при этом не трогаются.");
        y = group_title(ui, x, y, "Снимки системы");
        if self.undo.list.as_ref().is_none_or(|l| l.is_empty()) && !is_admin() {
            group(ui, x, y, w, ROW);
            row_text(ui, x, y, w, ROW, "Снимки видны администратору", "Открой настройки из дока или Пуска", 20.0);
            return y + ROW + 24.0;
        }
        let list = self.undo.list.clone();
        let n = list.as_ref().map_or(1, |l| l.len().max(1));
        group(ui, x, y, w, ROW * n as f32);
        match &list {
            None => row_text(ui, x, y, w, ROW, "Ищу снимки…", "", 20.0),
            Some(l) if l.is_empty() => row_text(ui, x, y, w, ROW, "Снимков пока нет", "Первый появится сам, а можно сделать его сейчас", 20.0),
            Some(l) => for (i, q) in l.iter().enumerate() {
                let ry = y + i as f32 * ROW;
                if i > 0 { hairline(ui, x, ry, w); }
                let d = if q.back { "Перед прошлым возвратом: отсюда можно передумать" } else if q.name.is_empty() { "Снимок Windows" } else { &q.name };
                row_text(ui, x, ry, w, ROW, &undo::when(q.at), d, 140.0);
                if !self.undo.busy && button(ui, x + w - 128.0, ry + 15.0, 108.0, 38.0, "Вернуть", Btn::Outline) {
                    let q = q.clone();
                    self.aside(move || { let c = undo::changed(q.at); Box::new(move |s| s.modal = Modal::Undo(q, c)) });
                }
            },
        }
        y += ROW * n as f32 + 28.0;
        y = group_title(ui, x, y, "Когда снимать");
        group(ui, x, y, w, ROW * 2.0);
        let on = undo::auto();
        row_text(ui, x, y, w, ROW, "Снимать самой", "Перед программами из Mimi Store, перед обновлением и раз в день", 90.0);
        if toggle(ui, x + w - 64.0, y + 22.0, on) { undo::set_auto(!on); }
        hairline(ui, x, y + ROW, w);
        let d = if self.undo.used > 0 { format!("Снимки занимают {}, старые убираются сами", fmt_size(self.undo.used)) } else { "Займёт до минуты, работать можно дальше".into() };
        row_text(ui, x, y + ROW, w, ROW, "Сделать снимок сейчас", &d, 140.0);
        let bx = x + w - 128.0;
        if self.undo.busy { ui.c.text_right(F::Semi, 14.0, x + w - 20.0, y + ROW + 39.0, p.muted, "Снимаю…"); } else if button(ui, bx, y + ROW + 15.0, 108.0, 38.0, "Снять", Btn::Primary) { self.undo_make(); }
        y += ROW * 2.0 + 16.0;
        for l in ui.c.wrap(F::Medium, 13.5, "Возврат делает сама Windows во время перезагрузки. Если она совсем перестала загружаться, отсюда вернуться не получится.", w - 8.0) { ui.c.text(F::Medium, 13.5, x + 4.0, y + 14.0, p.muted, &l); y += 19.0; }
        y + 24.0
    }

    pub(super) fn undo_modal(&mut self, ui: &mut Ui, q: Point, apps: Vec<String>) {
        let p = ui.p;
        let mut say = String::from("Компьютер перезагрузится, это займёт несколько минут. Выключать его в это время нельзя. Сохрани открытые документы.");
        say.push_str(" Документы и фото останутся, а программы, скрипты и ярлыки на диске с Windows станут такими, какими были тогда.");
        let gone = if apps.is_empty() { "После снимка программы не ставились.".to_string() } else {
            let more = apps.len().saturating_sub(6);
            format!("Уйдут или станут прежней версии: {}{}.", apps[..apps.len() - more].join(", "), if more > 0 { format!(" и ещё {more}") } else { String::new() })
        };
        let (a, b) = (ui.c.wrap(F::Medium, 14.0, &say, 452.0), ui.c.wrap(F::Semi, 14.0, &gone, 452.0));
        let h = 152.0 + (a.len() + b.len()) as f32 * 20.0;
        let (x, y) = modal(ui, 500.0, h);
        ui.c.text_fit(F::Extra, 19.0, x + 24.0, y + 44.0, 452.0, p.ink, &format!("Вернуть: {}?", undo::when(q.at).to_lowercase()));
        let mut ty = y + 74.0;
        for l in &a { ui.c.text(F::Medium, 14.0, x + 24.0, ty, p.muted, l); ty += 20.0; }
        ty += 8.0;
        for l in &b { ui.c.text(F::Semi, 14.0, x + 24.0, ty, p.ink, l); ty += 20.0; }
        let by = y + h - 60.0;
        if button(ui, x + 500.0 - 224.0, by, 200.0, 40.0, "Вернуть и перезагрузить", Btn::Primary) {
            self.modal = Modal::None;
            self.undo.busy = true;
            self.aside(move || {
                let r = run_capture(&mimi_exe().to_string_lossy(), &["--undo", "back", &q.seq.to_string()]);
                Box::new(move |s| { s.undo.busy = false; if let Some((c, t)) = r { if c != 0 { s.toast(format!("{}.", if t.trim().is_empty() { "Не получилось" } else { t.trim() })); } } })
            });
        } else if button(ui, x + 500.0 - 344.0, by, 110.0, 40.0, "Отмена", Btn::Ghost) || ui.key(VK_ESCAPE) { self.modal = Modal::None; }
        end_modal(ui);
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
            let t = if dark { "dark" } else { "light" };
            let mut s = blank(Page::System);
            s.who = ("Mimi".into(), "MIMIOS".into());
            s.shown_at = -10.0;
            s.ready.push(Page::System);
            s.sub = Sub::Undo;
            let q = |seq, at, name: &str, back| Point { seq, at, name: name.into(), back };
            s.undo = Data { list: Some(vec![q(4, 134_100_000_000_000_000, "Перед установкой: Blender", false), q(3, 134_099_000_000_000_000, "Раз в день", false), q(2, 134_090_000_000_000_000, "", true)]), used: 5_300_000_000, busy: false };
            host::snapshot(&mut s, 1100.0, 800.0, 1.0, &format!("{dir}/undo_{t}.png"), false, None);
            s.modal = Modal::Undo(q(3, 134_099_000_000_000_000, "", false), ["Blender", "OBS Studio", "Steam"].map(String::from).to_vec());
            host::snapshot(&mut s, 1100.0, 800.0, 1.0, &format!("{dir}/undo_ask_{t}.png"), false, None);
        }
    }
}
