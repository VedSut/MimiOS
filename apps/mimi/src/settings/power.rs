//! Электропитание: список схем и правка каждой, свои схемы, файлы .pow.

use super::*;
use crate::sys::schemes::{self as sc, Kind, GROUPS};
use windows_sys::core::GUID;

/// открытая схема
#[derive(Default)]
pub(super) struct Data { id: Option<GUID>, battery: bool, /** значения по порядку GROUPS */ vals: Vec<Option<(u32, u32)>>, /** ползунки, пока их двигают */ slide: Vec<f32>, name: TextEdit, sure: bool }

/// слева то, что в списке; для полного времени — подпись
fn label(k: &Kind, v: u32) -> String {
    match k {
        Kind::Percent(_) => format!("{v} %"),
        Kind::Choice(l) => l.iter().min_by_key(|a| a.0.abs_diff(v)).map(|a| a.1.to_string()).unwrap_or_default(),
        Kind::Time => sysopts::timeout_label(v),
    }
}

impl Settings {
    fn scheme_vals(&mut self) {
        let Some(id) = self.scheme.id else { return };
        self.scheme.vals = GROUPS.iter().flat_map(|g| g.1).map(|k| sc::read(&id, k)).collect();
        let b = self.scheme.battery;
        self.scheme.slide = self.scheme.vals.iter().map(|v| v.map_or(0.0, |v| (if b { v.1 } else { v.0 }).min(100) as f32 / 100.0)).collect();
    }

    pub(super) fn open_scheme(&mut self, id: GUID) {
        self.scheme = Data { id: Some(id), ..Default::default() };
        self.scheme.name.set(&self.schemes.iter().find(|s| sc::same(&s.guid, &id)).map(|s| s.name.clone()).unwrap_or_default());
        self.scheme_vals();
        self.open_sub(Sub::Scheme);
    }

    pub(super) fn schemes_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y = group_title(ui, x, y, "Схема питания");
        let sch = self.schemes.clone();
        let gh = sch.len() as f32 * ROW1 + ROW * 2.0;
        group(ui, x, y, w, gh);
        let (bw, mut open) = (112.0, None);
        for (i, s) in sch.iter().enumerate() {
            let ry = y + i as f32 * ROW1;
            if i > 0 { hairline(ui, x, ry, w); }
            let cw = w - bw - 28.0;
            let hov = ui.hover(x, ry, cw, ROW1);
            if hov && !s.active { ui.c.rrect(x + 6.0, ry + 6.0, cw - 6.0, ROW1 - 12.0, 14.0, p.hover); ui.cursor(Cursor::Hand); }
            radio_mark(ui, x + 20.0, ry + 17.0, s.active);
            ui.c.text_fit(if s.active { F::Bold } else { F::Semi }, 15.0, x + 52.0, ry + 32.5, cw - 60.0, p.ink, &s.name);
            if !s.active && ui.clicked(x, ry, cw, ROW1) && sc::switch(&s.guid, true) { self.schemes = sysopts::schemes(); self.toast(format!("Схема «{}».", s.name)); }
            if button(ui, x + w - 20.0 - bw, ry + 9.0, bw, 36.0, "Настроить", Btn::Soft) { open = Some(s.guid); }
        }
        y += sch.len() as f32 * ROW1;
        if !sch.is_empty() { hairline(ui, x, y, w); }
        row_text(ui, x, y, w, ROW, "Своя схема", "Копия той, что включена сейчас. Меняй в ней что хочешь", 140.0);
        if button(ui, x + w - 128.0, y + 15.0, 108.0, 38.0, "Создать", Btn::Primary) {
            match sch.iter().find(|s| s.active).and_then(|s| sc::create(&s.guid)) { Some(id) => { self.schemes = sysopts::schemes(); open = Some(id); } None => self.toast("Windows не дала создать схему.") }
        }
        y += ROW;
        hairline(ui, x, y, w);
        row_text(ui, x, y, w, ROW, "Схема из файла", "Файл .pow от другого компьютера или из интернета", 140.0);
        if button(ui, x + w - 128.0, y + 15.0, 108.0, 38.0, "Выбрать…", Btn::Outline) {
            let h = self.hwnd;
            host::later(move || {
                let Some(f) = crate::dialogs::pick_file(h, "Схема питания", "Схемы питания", "*.pow") else { return };
                let r = sc::import(&f);
                host::with_view(h, |v| {
                    let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) };
                    s.schemes = sysopts::schemes();
                    match r { Ok(id) => { s.open_scheme(id); s.toast("Схема добавлена. Включить её можно в списке."); } Err(e) => s.toast(format!("{e}.")) }
                });
                host::redraw(h);
            });
        }
        if let Some(id) = open { self.open_scheme(id); }
        y + ROW + 28.0
    }

    pub(super) fn page_scheme(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        let Some(id) = self.scheme.id else { self.go_back = true; return y };
        let Some(s) = self.schemes.iter().find(|s| sc::same(&s.guid, &id)).cloned() else { self.go_back = true; return y };
        y += self.title(ui, x, y, w, &s.name, if s.active { "Включена сейчас: изменения действуют сразу." } else { "Сейчас не включена: изменения подействуют, когда включишь." });
        if sysopts::has_battery() {
            if let Some(i) = segmented(ui, x, y, &["От сети", "От батареи"], self.scheme.battery as usize) { self.scheme.battery = i == 1; self.scheme_vals(); }
            y += 52.0;
        }
        let bat = self.scheme.battery;
        let mut n = 0;
        for (title, knobs) in GROUPS {
            let from = n;
            n += knobs.len();
            // чего у компьютера нет, того и не показываем
            let rows: Vec<usize> = (0..knobs.len()).filter(|i| self.scheme.vals.get(from + i).is_some_and(|v| v.is_some())).collect();
            if rows.is_empty() { continue; }
            y = group_title(ui, x, y, title);
            group(ui, x, y, w, rows.len() as f32 * ROW);
            for (r, i) in rows.iter().enumerate() {
                let (k, at) = (&knobs[*i], from + i);
                if r > 0 { hairline(ui, x, y, w); }
                let cur = self.scheme.vals[at].map(|v| if bat { v.1 } else { v.0 }).unwrap_or(0);
                if let Kind::Percent(least) = k.kind {
                    let sw = (w * 0.34).min(240.0);
                    row_text(ui, x, y, w, ROW, k.title, k.desc, sw + 96.0);
                    let sid = idn("scheme_knob", at);
                    let was = ui.inp.active == sid;
                    slider(ui, sid, x + w - sw - 84.0, y + 22.0, sw, &mut self.scheme.slide[at]);
                    let v = ((self.scheme.slide[at] * 100.0).round() as u32).max(least);
                    ui.c.text_right(F::Bold, 14.0, x + w - 20.0, y + 39.0, p.ink, &format!("{v} %"));
                    // запись при отпускании: каждое движение ползунка переключало бы процессор
                    if was && ui.inp.released && v != cur { if !sc::write(&id, k, bat, v) { self.toast("Windows не приняла это значение."); } self.scheme_vals(); }
                } else {
                    row_text(ui, x, y, w, ROW, k.title, k.desc, 250.0);
                    if select(ui, x + w - 236.0, y + 15.0, 216.0, &label(&k.kind, cur)) {
                        let list: Vec<(u32, String)> = match k.kind { Kind::Choice(l) => l.iter().map(|a| (a.0, a.1.to_string())).collect(), _ => sysopts::TIMEOUTS.iter().map(|a| (a.0, a.1.to_string())).collect() };
                        self.menu_vals = list.iter().map(|a| a.0).collect();
                        self.menu_for = MenuFor::Knob(at);
                        self.menu.show(x + w - 236.0, y + 57.0, list.iter().map(|(v, l)| MenuItem::new(l, (*v == cur).then_some(Ic::Check))).collect(), 2);
                    }
                }
                y += ROW;
            }
            y += 28.0;
        }
        let own = !sc::builtin(&id);
        y = group_title(ui, x, y, "Эта схема");
        group(ui, x, y, w, ROW * if own { 3.0 } else { 2.0 });
        if own {
            let bw = 108.0;
            edit(ui, 0x5C4E, &mut self.scheme.name, x + 20.0, y + 13.0, w - bw - 56.0, 42.0, "Название", None);
            let t = self.scheme.name.text.trim().to_string();
            if t != s.name && !t.is_empty() && t.chars().count() <= 60 && button(ui, x + w - 20.0 - bw, y + 15.0, bw, 38.0, "Сохранить", Btn::Primary) { if sc::rename(&id, &t) { self.schemes = sysopts::schemes(); } else { self.toast("Название не сохранилось."); } }
            y += ROW;
            hairline(ui, x, y, w);
        }
        row_text(ui, x, y, w, ROW, "Сохранить в файл", "Файл .pow можно перенести на другой компьютер", 150.0);
        if button(ui, x + w - 138.0, y + 15.0, 118.0, 38.0, "Сохранить…", Btn::Outline) {
            let h = self.hwnd;
            let file: String = s.name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
            host::later(move || {
                let Some(f) = crate::dialogs::save_file(h, "Сохранить схему", "Схемы питания", "pow", &file) else { return };
                let ok = sc::export(&id, &f);
                host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Settings) }.toast(if ok { "Файл готов." } else { "Сохранить не получилось." }));
                host::redraw(h);
            });
        }
        y += ROW;
        hairline(ui, x, y, w);
        let (t, d, b) = if own { ("Удалить схему", "Вернуть её можно будет только из файла", ["Удалить", "Точно?"]) } else { ("Как было", "Вернуть этой схеме значения MimiOS", ["Вернуть", "Точно?"]) };
        row_text(ui, x, y, w, ROW, t, d, 140.0);
        if button(ui, x + w - 128.0, y + 15.0, 108.0, 38.0, b[self.scheme.sure as usize], if self.scheme.sure { Btn::Danger } else { Btn::Outline }) {
            if !self.scheme.sure { self.scheme.sure = true; }
            else if own { let ok = sc::delete(&id); self.schemes = sysopts::schemes(); if ok { self.go_back = true; } else { self.scheme.sure = false; self.toast("Удалить не получилось."); } }
            else { let ok = sc::reset(&id); self.schemes = sysopts::schemes(); self.scheme.sure = false; self.scheme_vals(); self.toast(if ok { "Готово." } else { "Не получилось." }); }
        }
        y + ROW + 24.0
    }

    /// выбор из списка на странице схемы
    pub(super) fn knob_menu(&mut self, at: usize, item: usize) {
        let (Some(id), Some(k), Some(v)) = (self.scheme.id, GROUPS.iter().flat_map(|g| g.1).nth(at), self.menu_vals.get(item)) else { return };
        if !sc::write(&id, k, self.scheme.battery, *v) { self.toast("Windows не приняла это значение."); }
        self.scheme_vals();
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
            let mut s = blank(Page::Power);
            s.who = ("Mimi".into(), "MIMIOS".into());
            s.ready.push(Page::Power);
            s.shown_at = -10.0;
            let sch = |guid, name: &str, active| sysopts::Scheme { guid, name: name.into(), active };
            s.schemes = vec![sch(sc::PERF, "MimiOS Performance", true), sch(sc::ECO, "MimiOS Экономия", false), sch(GUID { data1: 7, data2: 0, data3: 0, data4: [0; 8] }, "Моя схема", false)];
            host::snapshot(&mut s, 1100.0, 1300.0, 1.0, &format!("{dir}/power_{t}.png"), false, None);
            s.scheme = Data { id: Some(s.schemes[2].guid), vals: GROUPS.iter().flat_map(|g| g.1).map(|k| Some(match k.kind { Kind::Percent(_) => (85, 60), Kind::Choice(_) => (1, 1), Kind::Time => (600, 300) })).collect(), ..Default::default() };
            s.scheme.slide = vec![0.85; s.scheme.vals.len()];
            s.scheme.name.set("Моя тихая схема");
            s.sub = Sub::Scheme;
            host::snapshot(&mut s, 1100.0, 1500.0, 1.0, &format!("{dir}/scheme_{t}.png"), false, None);
        }
    }
}
