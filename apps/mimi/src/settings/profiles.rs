//! Игровые профили в разделе «Игры»: что закрывать и какую схему питания включать в игре и после неё.

use super::*;
use crate::shell::focus::profile::{self as pf, Level, Plan, Profile};
use crate::sys::schemes as sc;

#[derive(Default)]
pub(super) struct Data { all: Profile, list: Vec<Profile>, /** игры из дневника, у которых своего профиля ещё нет */ known: Vec<String>, pick: bool, sure: bool }

pub(super) const LEVELS: [(Level, &str); 3] = [(Level::Off, "Ничего"), (Level::Soft, "По списку"), (Level::Hard, "Всё")];

impl Data {
    pub(super) fn read() -> Self {
        let list = pf::list();
        let known = crate::sys::diary::games().into_iter().filter(|g| !list.iter().any(|p| p.id == *g)).take(12).collect();
        Data { all: pf::common(), list, known, pick: false, sure: false }
    }
    #[cfg(test)]
    pub(super) fn sample(pick: bool) -> Self {
        let own = |id: &str, level, play, rest| Profile { id: id.into(), exe: String::new(), level, play, rest };
        Data {
            all: Profile { level: Some(Level::Hard), play: Some(Plan::Id(sc::PERF)), rest: Some(Plan::Id(sc::ECO)), ..Default::default() },
            list: vec![own("Roblox", Some(Level::Off), None, None), own("Cyberpunk 2077", Some(Level::Hard), Some(Plan::Id(sc::PERF)), Some(Plan::Was))],
            known: vec!["Portal 2".into(), "Minecraft".into()], pick, sure: false,
        }
    }
}

impl Settings {
    fn plan_name(&self, p: Option<Plan>) -> String {
        match p {
            None => "Как у всех игр".into(),
            Some(Plan::Keep) => "Не менять".into(),
            Some(Plan::Was) => "Как было до игры".into(),
            Some(Plan::Id(g)) => self.schemes.iter().find(|s| sc::same(&s.guid, &g)).map(|s| s.name.clone()).unwrap_or_else(|| "Схема удалена".into()),
        }
    }

    /// что можно выбрать: в профиле игры ещё и «как у всех»
    fn plans(&self, rest: bool) -> Vec<Option<Plan>> {
        let own = matches!(&self.sub, Sub::Profile(_));
        let mut v: Vec<Option<Plan>> = Vec::new();
        if own { v.push(None); }
        v.extend(self.schemes.iter().map(|s| Some(Plan::Id(s.guid))));
        if rest { v.push(Some(Plan::Was)); }
        v.push(Some(Plan::Keep));
        v
    }

    fn plan_row(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, rest: bool, cur: Option<Plan>) {
        let (t, d) = if rest { ("После игры", "Включится, когда игра закроется") } else { ("Во время игры", "Включится вместе с игрой") };
        row_text(ui, x, y, w, ROW, t, d, 270.0);
        let label = self.plan_name(cur);
        if select(ui, x + w - 256.0, y + 15.0, 236.0, &label) {
            let items = self.plans(rest).into_iter().map(|p| MenuItem::new(&self.plan_name(p), (p == cur).then_some(Ic::Check))).collect();
            self.menu_for = MenuFor::Plan(rest);
            self.menu.show(x + w - 256.0, y + 57.0, items, 2);
        }
    }

    pub(super) fn plan_menu(&mut self, rest: bool, item: usize) {
        let Some(p) = self.plans(rest).get(item).copied() else { return };
        let id = if let Sub::Profile(s) = &self.sub { s.clone() } else { String::new() };
        self.prof_change(&id, |q| if rest { q.rest = p } else { q.play = p });
    }

    fn prof_change(&mut self, id: &str, f: impl FnOnce(&mut Profile)) {
        let p = if id.is_empty() { Some(&mut self.prof.all) } else { self.prof.list.iter_mut().find(|p| p.id == id) };
        if let Some(p) = p { f(p); pf::save(p); broadcast_settings(); }
    }

    #[cfg(test)]
    pub(super) fn prof_level(&mut self, l: Level) { self.prof.all.level = Some(l); }

    /// режим общего профиля: его переключатель стоит в «Что закрывать»
    pub(super) fn level(&self) -> Level { self.prof.all.level.unwrap_or_default() }
    pub(super) fn set_level(&mut self, l: Level) { self.prof.all.level = Some(l); pf::set_general(l); broadcast_settings(); }

    pub(super) fn profiles_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let on = pf::power();
        y = group_title(ui, x, y, "Питание вместе с игрой");
        group(ui, x, y, w, ROW * if on { 3.0 } else { 1.0 });
        row_text(ui, x, y, w, ROW, "Менять схему питания", "В игре вся мощность, после неё тишина и экономия", 90.0);
        if toggle(ui, x + w - 64.0, y + 22.0, on) { set_flag("GamePower", !on); broadcast_settings(); }
        y += ROW;
        if on {
            for (rest, cur) in [(false, self.prof.all.play), (true, self.prof.all.rest)] { hairline(ui, x, y, w); self.plan_row(ui, x, y, w, rest, cur); y += ROW; }
        }
        y += 28.0;

        y = group_title(ui, x, y, "Профили игр");
        let picks = if self.prof.pick { (self.prof.known.len() + 1) as f32 * ROW } else { 0.0 };
        group(ui, x, y, w, ROW * (self.prof.list.len() + 1) as f32 + picks);
        let mut open = None;
        for i in 0..self.prof.list.len() {
            let q = self.prof.list[i].clone();
            if link_row(ui, x, y, w, ROW, &q.id, &self.about(&q), false) { open = Some(q.id); }
            y += ROW;
            hairline(ui, x, y, w);
        }
        let (bw, pick) = (112.0, self.prof.pick);
        row_text(ui, x, y, w, ROW, "Своя игра", "Для неё можно выбрать другой режим и другое питание", bw + 36.0);
        if button(ui, x + w - 20.0 - bw, y + 15.0, bw, 38.0, if pick { "Готово" } else { "Добавить" }, if pick { Btn::Primary } else { Btn::Outline }) { self.prof.pick = !pick; }
        y += ROW;
        if pick {
            for i in 0..self.prof.known.len() {
                let g = self.prof.known[i].clone();
                hairline(ui, x, y, w);
                row_text(ui, x, y, w, ROW, &g, "Mimi видела эту игру", bw + 36.0);
                if button(ui, x + w - 20.0 - bw, y + 15.0, bw, 38.0, "Выбрать", Btn::Soft) { open = Some(g); }
                y += ROW;
            }
            hairline(ui, x, y, w);
            row_text(ui, x, y, w, ROW, "Другая игра", "Укажи её файл .exe, и Mimi узнает её даже в окне", bw + 36.0);
            if button(ui, x + w - 20.0 - bw, y + 15.0, bw, 38.0, "Найти…", Btn::Soft) {
                let h = self.hwnd;
                host::later(move || {
                    let Some(f) = crate::dialogs::pick_file(h, "Файл игры", "Программы", "*.exe") else { return };
                    let exe = f.to_string_lossy().to_string();
                    let name = crate::sys::diary::game_name(&exe, true).unwrap_or_else(|| crate::shell::focus::name(&exe));
                    host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Settings) }.open_profile(name, exe));
                    host::redraw(h);
                });
            }
            y += ROW;
        }
        if let Some(n) = open { self.open_profile(n, String::new()); }
        y + 28.0
    }

    /// коротко, чем профиль отличается от общего
    fn about(&self, p: &Profile) -> String {
        let mut v = Vec::new();
        if let Some(l) = p.level { v.push(match l { Level::Off => "программы не закрываются", Level::Soft => "закрываются по списку", Level::Hard => "закрывается всё" }.to_string()); }
        if p.play.is_some() { v.push(format!("в игре: {}", self.plan_name(p.play))); }
        if p.rest.is_some() { v.push(format!("после: {}", self.plan_name(p.rest))); }
        if v.is_empty() { "Как у всех игр".into() } else { let s = v.join(" · "); let mut c = s.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }
    }

    fn open_profile(&mut self, id: String, exe: String) {
        if !self.prof.list.iter().any(|p| p.id == id) {
            let p = Profile { id: id.clone(), exe, ..Default::default() };
            pf::save(&p);
            self.prof.known.retain(|g| *g != id);
            self.prof.list.push(p);
        } else if !exe.is_empty() { self.prof_change(&id, |p| p.exe = exe); }
        self.prof.pick = false;
        self.prof.sure = false;
        self.open_sub(Sub::Profile(id));
    }

    pub(super) fn page_profile(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32, id: &str) -> f32 {
        let Some(p) = self.prof.list.iter().find(|p| p.id == id).cloned() else { self.go_back = true; return y };
        y += self.title(ui, x, y, w, &p.id, "Что не выбрано здесь, берётся из общих настроек.");
        y = group_title(ui, x, y, "Программы");
        let mut items = vec!["Как у всех"];
        items.extend(LEVELS.iter().map(|l| l.1));
        let sw = items.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        let wide = w > sw + 250.0;
        let rh = if wide { ROW } else { ROW + 48.0 };
        group(ui, x, y, w, rh);
        row_text(ui, x, y, w, ROW, "Что закрывать", "Список и исключения общие", if wide { sw + 40.0 } else { 20.0 });
        let cur = p.level.map_or(0, |l| LEVELS.iter().position(|a| a.0 == l).unwrap_or(0) + 1);
        let (sx, sy) = if wide { (x + w - 20.0 - sw, y + 16.0) } else { (x + 20.0, y + ROW - 4.0) };
        if let Some(i) = segmented(ui, sx, sy, &items, cur) { self.prof_change(id, |q| q.level = (i > 0).then(|| LEVELS[i - 1].0)); }
        y += rh + 28.0;
        y = group_title(ui, x, y, "Питание");
        if pf::power() {
            group(ui, x, y, w, ROW * 2.0);
            self.plan_row(ui, x, y, w, false, p.play);
            hairline(ui, x, y + ROW, w);
            self.plan_row(ui, x, y + ROW, w, true, p.rest);
            y += ROW * 2.0 + 28.0;
        } else {
            group(ui, x, y, w, ROW);
            row_text(ui, x, y, w, ROW, "Смена питания выключена", "Включается на странице «Игры» и действует на все профили", 140.0);
            if button(ui, x + w - 128.0, y + 15.0, 108.0, 38.0, "Включить", Btn::Primary) { set_flag("GamePower", true); broadcast_settings(); }
            y += ROW + 28.0;
        }
        y = group_title(ui, x, y, "Профиль");
        group(ui, x, y, w, ROW * if p.exe.is_empty() { 1.0 } else { 2.0 });
        if !p.exe.is_empty() { row_text(ui, x, y, w, ROW, "Файл игры", &p.exe, 20.0); y += ROW; hairline(ui, x, y, w); }
        row_text(ui, x, y, w, ROW, "Убрать профиль", "Игра останется, для неё будут действовать общие настройки", 140.0);
        if button(ui, x + w - 128.0, y + 15.0, 108.0, 38.0, if self.prof.sure { "Точно?" } else { "Убрать" }, if self.prof.sure { Btn::Danger } else { Btn::Outline }) {
            if self.prof.sure { pf::remove(id); self.prof.list.retain(|q| q.id != id); self.go_back = true; self.prof.sure = false; broadcast_settings(); } else { self.prof.sure = true; }
        }
        y + ROW + 24.0
    }
}
