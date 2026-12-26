//! «Живые обои» в разделе «Оформление».

use super::games::{choice, choice_h, switch};
use super::*;
use crate::wall::{self, Cfg, Kind, Scene};

const KINDS: [(&str, &str, Kind); 3] = [("Выключены", "off", Kind::Off), ("Погода", "weather", Kind::Weather), ("Своё видео", "video", Kind::Video)];
const SHOWS: [(&str, &str, Option<Scene>); 4] = [("Как за окном", "auto", None), ("Снег", "snow", Some(Scene::Snow)), ("Дождь", "rain", Some(Scene::Rain)), ("Спокойно", "calm", Some(Scene::Calm))];

fn save(key: &str, v: &str) { set_setting(key, v); broadcast_settings(); }

fn pick(h: windows_sys::Win32::Foundation::HWND) {
    host::later(move || if let Some(f) = crate::dialogs::pick_file(h, "Видео на рабочий стол", "Видео", wall::FILES) { save("LiveWallFile", &f.to_string_lossy()); host::redraw(h); });
}

impl Settings {
    pub(super) fn live_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32, c: &Cfg) -> f32 {
        y = group_title(ui, x, y, "Живые обои");
        let (kinds, shows) = (KINDS.map(|k| k.0), SHOWS.map(|k| k.0));
        let (hk, hs) = (choice_h(ui, w, &kinds), choice_h(ui, w, &shows));
        let gh = hk + match c.kind { Kind::Off => 0.0, Kind::Weather => hs + ROW, Kind::Video => ROW * 2.0 };
        group(ui, x, y, w, gh);
        let say = match c.kind { Kind::Off => "Погода поверх картинки или видео вместо неё", Kind::Weather => "Поверх картинки. В игре выключаются сами", Kind::Video => "Без звука, по кругу. В игре выключаются сами" };
        let eco = c.kind != Kind::Off && crate::sys::schemes::active().is_some_and(|g| crate::sys::schemes::same(&g, &crate::sys::schemes::ECO));
        let say = if eco { "Сейчас стоят: включена схема «MimiOS Экономия»" } else { say };
        let cur = KINDS.iter().position(|k| k.2 == c.kind).unwrap_or(0);
        if let (_, Some(i)) = choice(ui, x, y, w, "Живые обои", say, &kinds, cur) {
            save("LiveWall", KINDS[i].1);
            if KINDS[i].2 == Kind::Video && c.file.is_empty() { pick(self.hwnd); }
        }
        let mut ry = y + hk;
        if c.kind == Kind::Weather {
            hairline(ui, x, ry, w);
            let cur = SHOWS.iter().position(|k| k.2 == c.scene).unwrap_or(0);
            let say = ["По настоящей погоде в городе", "", "", "Лепестки и пылинки на свету"][cur];
            if let (_, Some(i)) = choice(ui, x, ry, w, "Что показывать", say, &shows, cur) { save("LiveWallShow", SHOWS[i].1); }
            ry += hs;
        }
        if c.kind == Kind::Video {
            hairline(ui, x, ry, w);
            let name = if c.file.is_empty() { "Файл не выбран".into() } else { file_name(&c.file) };
            row_text(ui, x, ry, w, ROW, "Видео", &name, 170.0);
            if button(ui, x + w - 150.0, ry + 15.0, 130.0, 38.0, "Выбрать…", Btn::Outline) { pick(self.hwnd); }
            ry += ROW;
        }
        if c.kind != Kind::Off {
            hairline(ui, x, ry, w);
            switch(ui, x, ry, w, "От батареи останавливать", "Картинка замрёт и не будет тратить заряд", "LiveWallBattery", true);
        }
        y + gh + 28.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Page1 { s: Settings, c: Vec<Cfg> }
    impl View for Page1 {
        fn dismiss(&mut self, _: windows_sys::Win32::Foundation::HWND) {}
        fn frame(&mut self, ui: &mut Ui) {
            let bg = ui.p.bg;
            ui.c.rect(0.0, 0.0, ui.w, ui.h, bg);
            let mut y = 20.0;
            for c in &self.c { y = self.s.live_group(ui, 24.0, y, ui.w - 48.0, c); }
        }
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for (dark, th) in [(false, "light"), (true, "dark")] {
            host::set_dark(dark);
            for w in [860.0, 560.0] {
                let c = |kind, scene, file: &str| Cfg { kind, scene, file: file.into(), battery: true };
                let mut v = Page1 { s: blank(Page::Look), c: vec![c(Kind::Off, None, ""), c(Kind::Weather, None, ""), c(Kind::Weather, Some(Scene::Calm), ""), c(Kind::Video, None, ""), c(Kind::Video, None, r"D:\Видео\Ночной город и дождь за окном поезда.mp4")] };
                host::snapshot(&mut v, w, 1450.0, 1.0, &format!("{dir}/live_{w}_{th}.png"), false, None);
            }
        }
    }
}
