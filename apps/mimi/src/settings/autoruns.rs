//! Расширенный просмотр автозагрузки: службы, драйверы, задания и скрытые места, с издателем каждой записи.

use super::*;
use crate::sys::autoruns::{self, Cat, Entry, Sign};

const TALL: f32 = 86.0;
const CATS: [(&str, Option<Cat>); 6] = [("Всё", None), ("Вход", Some(Cat::Logon)), ("Службы", Some(Cat::Service)), ("Драйверы", Some(Cat::Driver)), ("Задания", Some(Cat::Task)), ("Прочее", Some(Cat::Other))];

#[derive(Default)]
pub(super) struct Data { list: Option<std::sync::Arc<Vec<Entry>>>, cat: usize, windows: bool, q: TextEdit }

impl Settings {
    pub(super) fn open_autoruns(&mut self) {
        if self.page != Page::Startup { self.load(Page::Startup); }
        self.open_sub(Sub::Autoruns);
        self.auto.list = None;
    }

    pub(super) fn autorun_set(&mut self, e: Entry) {
        self.aside(move || {
            let ok = autoruns::set(&e, !e.on);
            let (l, st) = (autoruns::list(), startup::list());
            Box::new(move |s| {
                s.auto.list = Some(l.into());
                s.starts = st;
                s.toast(if !ok { format!("Не получилось: {}. Возможно, запись защищена.", e.name) } else if e.on { format!("Выключено: {}.", e.name) } else { format!("Снова включено: {}.", e.name) });
            })
        });
    }

    pub(super) fn page_autoruns(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Расширенный просмотр", "Всё, что запускается само. Выключенное остаётся в списке, его можно вернуть. Изменения заметны после перезагрузки.");
        if let Some(i) = segmented(ui, x, y, &CATS.map(|c| c.0), self.auto.cat) { self.auto.cat = i; }
        y += 48.0;
        edit(ui, 0xA070, &mut self.auto.q, x, y, w.min(320.0), 40.0, "Название, издатель или файл", Some(Ic::Search));
        if checkbox(ui, x + w.min(320.0) + 20.0, y + 10.0, self.auto.windows, "Показывать записи Windows") { self.auto.windows = !self.auto.windows; }
        y += 56.0;
        let Some(all) = self.auto.list.clone() else {
            group(ui, x, y, w, ROW);
            if !self.busy { self.aside(|| { let l = autoruns::list(); Box::new(move |s| s.auto.list = Some(l.into())) }); }
            row_text(ui, x, y, w, ROW, "Проверяю подписи…", "Это займёт несколько секунд", 0.0);
            return y + ROW + 24.0;
        };
        let q = self.auto.q.text.trim().to_lowercase();
        let publisher = |e: &Entry| match &e.sign { Sign::By(n) => n.clone(), Sign::None => "Без подписи".into(), Sign::Missing => "Файл не найден".into(), Sign::Unknown => String::new() };
        let list: Vec<&Entry> = all.iter().filter(|e| (self.auto.windows || !e.windows) && CATS[self.auto.cat].1.is_none_or(|c| c == e.cat)
            && (q.is_empty() || format!("{}\n{}\n{}\n{}", e.name, publisher(e), e.cmd, e.exe).to_lowercase().contains(&q))).collect();
        if !is_admin() && matches!(CATS[self.auto.cat].1, None | Some(Cat::Task)) {
            ui.c.text(F::Medium, 13.5, x + 4.0, y + 8.0, p.muted, "Задания видны администратору: откройте настройки из дока или Пуска.");
            y += 26.0;
        }
        group(ui, x, y, w, if list.is_empty() { ROW } else { list.len() as f32 * TALL });
        if list.is_empty() { row_text(ui, x, y, w, ROW, "Ничего не нашлось", if self.auto.windows { "Попробуйте другое слово или раздел" } else { "Записи Windows скрыты" }, 0.0); return y + ROW + 24.0; }
        let mut flip = None;
        for (i, e) in list.iter().enumerate() {
            let ry = y + i as f32 * TALL;
            if ry > ui.h + 100.0 || ry + TALL < -100.0 { continue; }
            if i > 0 { hairline(ui, x + 44.0, ry, w - 44.0); }
            let hov = ui.hover(x, ry, w, TALL);
            if hov { ui.c.rrect(x + 6.0, ry + 6.0, w - 12.0, TALL - 12.0, 16.0, p.hover); ui.cursor(Cursor::Hand); }
            let ic = if e.exe.to_lowercase().ends_with(".exe") && !matches!(e.sign, Sign::Missing | Sign::Unknown) { crate::shell::apps::IconSrc::Shell(e.exe.clone()) } else { crate::shell::apps::IconSrc::Glyph(Ic::Rocket) };
            crate::shell::apps::draw_icon(ui.c, &mut self.ld, &ic, &e.name, x + 18.0, ry + 27.0, 32.0, &p);
            let (tx, tw) = (x + 64.0, w - 64.0 - if e.lock.is_some() { 160.0 } else { 90.0 });
            ui.c.text_fit(F::Semi, 15.0, tx, ry + 29.0, tw, if e.on { p.ink } else { p.muted }, &e.name);
            let who = publisher(e);
            let col = match e.sign { Sign::Missing => p.danger, Sign::None => p.warn, _ => p.muted };
            let ww = if who.is_empty() { 0.0 } else { ui.c.text_width(F::Semi, 13.0, &who).min(tw * 0.6) };
            ui.c.text_fit(F::Semi, 13.0, tx, ry + 49.0, tw * 0.6 + 1.0, col, &who);
            ui.c.text_fit(F::Medium, 13.0, tx + ww, ry + 49.0, tw - ww, p.muted, &if ww > 0.0 { format!(" · {}", e.place) } else { e.place.to_string() });
            ui.c.text_fit(F::Medium, 12.5, tx, ry + 67.0, tw, p.faint, &e.cmd);
            let sw = x + w - 64.0;
            if let Some(l) = e.lock { ui.c.text_right(F::Semi, 13.0, x + w - 20.0, ry + TALL / 2.0 + 5.0, p.muted, l); }
            else if toggle(ui, sw, ry + 31.0, e.on) { flip = Some((*e).clone()); }
            else if ui.clicked(sw - 8.0, ry, 72.0, TALL) { /* рядом с переключателем: меню не нужно */ }
            if ui.clicked(x, ry, w, TALL) {
                let there = !matches!(e.sign, Sign::Missing | Sign::Unknown);
                let items = vec![MenuItem::new("Показать файл", Some(Ic::Folder)).off(!there), MenuItem::new("Проверить на VirusTotal", Some(Ic::Shield)).off(!there),
                    MenuItem::new("Найти в интернете", Some(Ic::Globe)), MenuItem::new("Скопировать команду", Some(Ic::Copy))];
                self.menu_for = MenuFor::Autorun(all.iter().position(|a| std::ptr::eq(a, *e)).unwrap_or(0));
                self.menu.show(ui.inp.mx, ui.inp.my, items, 3);
            }
        }
        // без драйвера может пропасть звук или сеть, об этом стоит спросить
        if let Some(e) = flip { if e.on && e.cat == Cat::Driver { self.modal = Modal::Autorun(e); } else { self.autorun_set(e); } }
        y + list.len() as f32 * TALL + 24.0
    }

    pub(super) fn autorun_menu(&mut self, k: usize, item: usize) {
        let Some(e) = self.auto.list.as_ref().and_then(|l| l.get(k)) else { return };
        match item {
            0 => { spawn_mimi(&["--files", &e.exe, "--select", &e.exe]); }
            1 => crate::sys::virustotal::check(&[&e.exe]),
            2 => { let n = if e.exe.is_empty() { e.name.clone() } else { file_name(&e.exe) }; shell_open(&crate::shell::search::web_url(&n), None, None, None); }
            _ => { clipboard_set_text(&e.cmd); self.toast("Команда скопирована."); }
        }
    }

    pub(super) fn autorun_modal(&mut self, ui: &mut Ui, e: Entry) {
        let p = ui.p;
        let (x, y) = modal(ui, 460.0, 212.0);
        ui.c.text(F::Extra, 19.0, x + 24.0, y + 44.0, p.ink, "Выключить драйвер?");
        ui.c.text_fit(F::Semi, 15.0, x + 24.0, y + 74.0, 412.0, p.ink, &e.name);
        for (i, l) in ui.c.wrap(F::Medium, 13.5, "Устройство или программа, которым он нужен, перестанут работать после перезагрузки. Вернуть его можно здесь же.", 412.0).iter().enumerate() { ui.c.text(F::Medium, 13.5, x + 24.0, y + 98.0 + i as f32 * 19.0, p.muted, l); }
        if button(ui, x + 460.0 - 144.0, y + 150.0, 120.0, 40.0, "Выключить", Btn::Danger) { self.modal = Modal::None; self.autorun_set(e); }
        else if button(ui, x + 460.0 - 264.0, y + 150.0, 110.0, 40.0, "Отмена", Btn::Ghost) || ui.key(VK_ESCAPE) { self.modal = Modal::None; }
        end_modal(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::autoruns::sample;

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let by = |s: &str| Sign::By(s.into());
        let list = vec![
            sample(Cat::Logon, "Discord", "Автозагрузка, для вас", r"C:\Users\Mimi\AppData\Local\Discord\Update.exe", by("Discord Inc."), true, None),
            sample(Cat::Service, "MimiOS: экран приветствия", "Служба", r"C:\Windows\MimiOS\Mimi.exe", Sign::None, true, Some("Часть MimiOS")),
            sample(Cat::Driver, "NVIDIA Virtual Audio", "Драйвер", r"C:\Windows\System32\drivers\nvvad64v.sys", by("Microsoft Windows Hardware Compatibility Publisher"), true, None),
            sample(Cat::Task, "OneTimeUpdater", "Задание", r"C:\ProgramData\upd\upd.exe", Sign::None, false, None),
            sample(Cat::Other, "notepad.exe", "Запускается вместо программы", r"C:\Tools\gone.exe", Sign::Missing, true, None),
        ];
        for dark in [false, true] {
            host::set_dark(dark);
            let mut s = blank(Page::Startup);
            s.who = ("Mimi".into(), "MIMIOS".into());
            s.shown_at = -10.0;
            s.ready.push(Page::Startup);
            s.sub = Sub::Autoruns;
            s.auto.list = Some(list.clone().into());
            let t = if dark { "dark" } else { "light" };
            host::snapshot(&mut s, 1100.0, 800.0, 1.0, &format!("{dir}/autoruns_{t}.png"), false, None);
            host::snapshot(&mut s, 860.0, 700.0, 1.0, &format!("{dir}/autoruns_small_{t}.png"), false, None);
            s.modal = Modal::Autorun(list[2].clone());
            host::snapshot(&mut s, 1100.0, 800.0, 1.0, &format!("{dir}/autoruns_ask_{t}.png"), false, None);
            (s.modal, s.sub) = (Modal::None, Sub::None);
            host::snapshot(&mut s, 1100.0, 800.0, 1.0, &format!("{dir}/startup_{t}.png"), false, None);
        }
    }
}
