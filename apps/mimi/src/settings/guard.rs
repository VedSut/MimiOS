//! Раздел «Защита»: Mimi Guard.

use super::*;
use crate::sys::{guard as g, virustotal as vt};

#[derive(Clone, Default, PartialEq)]
pub(super) struct Data { on: bool, vt: bool, allowed: Vec<(String, String)>, jailed: Vec<(String, String)>, log: Vec<(String, String)> }

impl Data {
    pub(super) fn read() -> Self { Data { on: g::enabled(), vt: vt::key().is_some(), allowed: g::allowed(), jailed: g::jailed(), log: g::log_lines() } }
    #[cfg(test)]
    pub(super) fn sample() -> Self {
        let t = |a: &str, b: &str| (a.to_string(), b.to_string());
        Data { on: true, vt: false, allowed: vec![t("1", r"D:\Игры\Мод\launcher.exe")], jailed: vec![t("2", r"C:\Users\Mimi\Downloads\setup_free.exe")],
            log: vec![t("23.12 21:04", "setup_free.exe: в карантин"), t("23.12 21:03", "setup_free.exe открывает сохранённые пароли и входы браузера")] }
    }
}

impl Settings {
    pub(super) fn page_guard(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y += self.title(ui, x, y, w, "Защита", "Mimi Guard останавливает незнакомые программы, которые лезут к паролям и в автозапуск, портят документы или подменяют адрес кошелька, и спрашивает, что с ними делать.");
        let d = self.guard.clone();

        group(ui, x, y, w, ROW);
        row_text(ui, x, y, w, ROW, "Mimi Guard", if d.on { "Следит. Антивирус он не заменяет" } else { "Выключен" }, 90.0);
        if toggle(ui, x + w - 64.0, y + 22.0, d.on) {
            if g::set_enabled(!d.on) { self.guard.on = !d.on; broadcast_settings(); } else { self.toast("Не получилось: нужны права администратора."); }
        }
        y += ROW + 28.0;

        y = group_title(ui, x, y, "Проверка на VirusTotal");
        group(ui, x, y, w, if d.vt { ROW } else { ROW * 2.0 });
        if d.vt {
            row_text(ui, x, y, w, ROW, "Ключ добавлен", "Если VirusTotal ещё не видел файл, Mimi загрузит его сама", 140.0);
            if button(ui, x + w - 124.0, y + 15.0, 104.0, 38.0, "Убрать", Btn::Outline) { vt::set_key(""); self.guard.vt = false; }
            y += ROW + 28.0;
        } else {
            row_text(ui, x, y, w, ROW, "Загружать новые файлы самой", "Нужен бесплатный ключ: войди на сайт и скопируй его оттуда", 170.0);
            if button(ui, x + w - 154.0, y + 15.0, 134.0, 38.0, "Взять ключ", Btn::Soft) { shell_open(vt::KEY_PAGE, None, None, None); }
            let r = edit(ui, 0x7E57, &mut self.vt_key, x + 20.0, y + ROW + 13.0, w - 190.0, 40.0, "Вставь ключ сюда", Some(Ic::VirusTotal));
            if (button(ui, x + w - 154.0, y + ROW + 13.0, 134.0, 40.0, "Сохранить", Btn::Primary) || r.submit) && !self.vt_key.text.trim().is_empty() {
                if vt::set_key(&self.vt_key.text) { self.vt_key.set(""); self.guard.vt = true; self.toast("Ключ сохранён."); } else { self.toast("Это не похоже на ключ: в нём 64 знака."); }
            }
            y += ROW * 2.0 + 28.0;
        }

        y = group_title(ui, x, y, "Карантин");
        group(ui, x, y, w, d.jailed.len().max(1) as f32 * ROW);
        if d.jailed.is_empty() { row_text(ui, x, y, w, ROW, "Пусто", "Сюда попадают файлы, которые ты решишь убрать", 20.0); }
        for (i, (id, from)) in d.jailed.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x, ry, w); }
            row_text(ui, x, ry, w, ROW, &file_name(from), from, 140.0);
            if button(ui, x + w - 124.0, ry + 15.0, 104.0, 38.0, "Вернуть", Btn::Outline) {
                match g::give_back(id) { Ok(()) => self.toast("Файл вернулся на место."), Err(e) => self.toast(&e) }
                self.guard = Data::read();
            }
        }
        y += d.jailed.len().max(1) as f32 * ROW + 28.0;

        y = group_title(ui, x, y, "Разрешённые программы");
        group(ui, x, y, w, d.allowed.len().max(1) as f32 * ROW);
        if d.allowed.is_empty() { row_text(ui, x, y, w, ROW, "Пока никого", "Программам с подписью издателя разрешение не нужно", 20.0); }
        for (i, (hash, path)) in d.allowed.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x, ry, w); }
            row_text(ui, x, ry, w, ROW, &file_name(path), path, 140.0);
            if button(ui, x + w - 124.0, ry + 15.0, 104.0, 38.0, "Убрать", Btn::Outline) { g::forget(hash); self.guard = Data::read(); }
        }
        y += d.allowed.len().max(1) as f32 * ROW + 28.0;

        if !d.log.is_empty() {
            y = group_title(ui, x, y, "Что было");
            let n = d.log.len().min(12);
            group(ui, x, y, w, n as f32 * ROW);
            for (i, (t, s)) in d.log.iter().take(n).enumerate() {
                let ry = y + i as f32 * ROW;
                if i > 0 { hairline(ui, x, ry, w); }
                row_text(ui, x, ry, w, ROW, s, t, 20.0);
            }
            y += n as f32 * ROW + 28.0;
        }
        y
    }
}
