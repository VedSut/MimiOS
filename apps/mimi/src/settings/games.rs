//! Раздел «Игры»: панель Win+G, показатели поверх игры и откаты.

use super::*;
use crate::replay::{self, cfg};
use crate::shell::stats;

/// положение ползунка битрейта
pub(super) fn bar(mbps: u32) -> f32 { (mbps.clamp(replay::MIN_MBPS, replay::MAX_MBPS) - replay::MIN_MBPS) as f32 / (replay::MAX_MBPS - replay::MIN_MBPS) as f32 }
fn mbps(v: f32) -> u32 { (replay::MIN_MBPS as f32 + v * (replay::MAX_MBPS - replay::MIN_MBPS) as f32).round() as u32 }

fn save(key: &str, v: &str) { set_setting(key, v); broadcast_settings(); }

/// строка с переключателем
pub(super) fn switch(ui: &mut Ui, x: f32, y: f32, w: f32, t: &str, d: &str, key: &str, def: bool) {
    row_text(ui, x, y, w, ROW, t, d, 90.0);
    let on = flag(key, def);
    if toggle(ui, x + w - 64.0, y + 22.0, on) { set_flag(key, !on); broadcast_settings(); }
}

/// строка с выбором справа; если не помещается — выбор под подписью. Возвращает высоту
pub(super) fn choice(ui: &mut Ui, x: f32, y: f32, w: f32, t: &str, d: &str, items: &[&str], sel: usize) -> (f32, Option<usize>) {
    let sw = items.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
    if sw < w - 270.0 {
        row_text(ui, x, y, w, ROW, t, d, sw + 40.0);
        (ROW, segmented(ui, x + w - 20.0 - sw, y + 16.0, items, sel))
    } else {
        row_text(ui, x, y, w, ROW, t, d, 20.0);
        (ROW + 48.0, segmented(ui, x + 20.0, y + ROW - 4.0, items, sel))
    }
}

/// высота той же строки заранее: карточка рисуется раньше содержимого
pub(super) fn choice_h(ui: &Ui, w: f32, items: &[&str]) -> f32 {
    if items.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0 < w - 270.0 { ROW } else { ROW + 48.0 }
}

fn near(list: &[u32], v: u32) -> usize { list.iter().enumerate().min_by_key(|(_, a)| a.abs_diff(v)).map(|a| a.0).unwrap_or(0) }

impl Settings {
    pub(super) fn page_games(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Игры", "Что закрыть и какое питание включить на время игры, показатели и видео лучших моментов.");

        y = group_title(ui, x, y, "Игровая панель");
        group(ui, x, y, w, ROW * 2.0);
        switch(ui, x, y, w, "Игровая панель", "Win+G: последние видео, запись, нагрузка, громкость и показатели", "GamePanel", true);
        y += ROW;
        hairline(ui, x, y, w);
        row_text(ui, x, y, w, ROW, "Запись экрана", "Win+Alt+R начинает и заканчивает. Качество, звук и папка — как у откатов", 20.0);
        y += ROW + 28.0;

        y = self.focus_group(ui, x, y, w);
        y = self.profiles_group(ui, x, y, w);

        // ---------------- показатели
        y = group_title(ui, x, y, "Показатели поверх игры");
        let corners = ["Слева сверху", "Справа сверху", "Слева снизу", "Справа снизу"];
        let hc = choice_h(ui, w, &corners);
        let chips = 118.0;
        group(ui, x, y, w, ROW * 3.0 + hc + chips);
        switch(ui, x, y, w, "Показатели поверх игры", "FPS, видеокарта, процессор. Win+Alt+F показывает и прячет", "GameStats", false);
        y += ROW;
        hairline(ui, x, y, w);
        switch(ui, x, y, w, "Только в играх", "На рабочем столе и в обычных программах их не видно", "StatGameOnly", false);
        y += ROW;
        hairline(ui, x, y, w);
        let keys = ["tl", "tr", "bl", "br"];
        let cur = keys.iter().position(|k| Some(*k) == setting("StatCorner").as_deref()).unwrap_or(0);
        let (h, r) = choice(ui, x, y, w, "Где показывать", "", &corners, cur);
        if let Some(i) = r { save("StatCorner", keys[i]); }
        y += h;
        hairline(ui, x, y, w);
        let (h, r) = choice(ui, x, y, w, "Вид", "", &["Столбик", "Строка"], (setting("StatView").as_deref() == Some("row")) as usize);
        if let Some(i) = r { save("StatView", ["col", "row"][i]); }
        y += h;
        hairline(ui, x, y, w);
        ui.c.text(F::Bold, 15.0, x + 20.0, y + 28.0, p.ink, "Что показывать");
        let (mut cx, mut cy) = (x + 20.0, y + 42.0);
        for (key, name, def) in stats::ITEMS {
            let on = flag(key, def);
            let cw = ui.c.text_width(F::Bold, 13.0, name) + 24.0;
            if cx + cw > x + w - 20.0 { cx = x + 20.0; cy += 36.0; }
            if button(ui, cx, cy, cw, 30.0, name, if on { Btn::Primary } else { Btn::Soft }) { set_flag(key, !on); broadcast_settings(); }
            cx += cw + 6.0;
        }
        y += chips + 28.0;

        // ---------------- откаты
        let c = cfg();
        let st = replay::state();
        y = group_title(ui, x, y, "Откаты");
        let times: Vec<&str> = replay::TIMES.iter().map(|t| t.1).collect();
        let heights: Vec<&str> = replay::HEIGHTS.iter().map(|t| t.1).collect();
        let total = ROW * 9.0 + choice_h(ui, w, &times) + choice_h(ui, w, &heights);
        group(ui, x, y, w, total);
        let d = match st {
            replay::State::Off => "Win+Alt+G сохраняет в видео то, что только что было в игре",
            replay::State::Starting => "Включаю запись…",
            replay::State::On => "Запись идёт. Win+Alt+G сохранит последние минуты",
            replay::State::Waiting => "Жду, когда откроется игра",
            replay::State::Failed => "Записать не получается: проверь драйвер видеокарты",
        };
        if matches!(st, replay::State::Starting) { host::set_timer(ui.hwnd, 5, 500); }
        switch(ui, x, y, w, "Записывать откаты", d, "Replay", false);
        y += ROW;
        hairline(ui, x, y, w);
        let list: Vec<u32> = replay::TIMES.iter().map(|t| t.0).collect();
        let (h, r) = choice(ui, x, y, w, "Время отката", "Сколько последних секунд или минут сохранять", &times, near(&list, c.secs));
        if let Some(i) = r { save("ReplaySecs", &list[i].to_string()); }
        y += h;
        hairline(ui, x, y, w);
        let list: Vec<u32> = replay::HEIGHTS.iter().map(|t| t.0).collect();
        let (h, r) = choice(ui, x, y, w, "Качество", "Размер картинки в видео", &heights, list.iter().position(|v| *v == c.height).unwrap_or(0));
        if let Some(i) = r { save("ReplayHeight", &list[i].to_string()); }
        y += h;
        hairline(ui, x, y, w);
        let (h, r) = choice(ui, x, y, w, "Кадров в секунду", "", &["30", "60", "120"], near(&replay::FPS, c.fps));
        if let Some(i) = r { save("ReplayFps", &replay::FPS[i].to_string()); }
        y += h;
        hairline(ui, x, y, w);
        // битрейт: число меняется сразу, запись перезапускается, когда ползунок отпустили
        let sw = (w * 0.34).min(240.0);
        row_text(ui, x, y, w, ROW, "Битрейт", "Больше — чётче картинка и тяжелее файл", sw + 130.0);
        let was = ui.inp.active == 0x7D1C;
        slider(ui, 0x7D1C, x + w - sw - 116.0, y + 22.0, sw, &mut self.mbps);
        let v = mbps(self.mbps);
        if was && ui.inp.released { save("ReplayMbps", &v.to_string()); }
        ui.c.text_right(F::Bold, 14.0, x + w - 20.0, y + 39.0, p.ink, &format!("{v} Мбит/с"));
        y += ROW;
        hairline(ui, x, y, w);
        let (h, r) = choice(ui, x, y, w, "Формат", "HEVC чётче при том же размере, H.264 открывается везде", &["H.264", "HEVC"], c.hevc as usize);
        if let Some(i) = r { save("ReplayCodec", ["h264", "hevc"][i]); }
        y += h;
        hairline(ui, x, y, w);
        switch(ui, x, y, w, "Звук компьютера", "Игра, музыка и голоса друзей", "ReplaySound", true);
        y += ROW;
        hairline(ui, x, y, w);
        switch(ui, x, y, w, "Микрофон", "Твой голос тоже попадёт в видео", "ReplayMic", false);
        y += ROW;
        hairline(ui, x, y, w);
        switch(ui, x, y, w, "Только в играх", "Рабочий стол и обычные окна не записываются", "ReplayGames", false);
        y += ROW;
        hairline(ui, x, y, w);
        row_text(ui, x, y, w, ROW, "Папка", &c.dir.to_string_lossy(), 250.0);
        if button(ui, x + w - 124.0, y + 15.0, 104.0, 38.0, "Выбрать…", Btn::Outline) {
            let h = self.hwnd;
            host::later(move || if let Some(d) = crate::dialogs::pick_folder(h, "Куда сохранять откаты") { save("ReplayDir", &d.to_string_lossy()); host::redraw(h); });
        }
        if button(ui, x + w - 230.0, y + 15.0, 98.0, 38.0, "Открыть", Btn::Soft) {
            let _ = std::fs::create_dir_all(&c.dir);
            spawn_mimi(&["--files", &c.dir.to_string_lossy()]);
        }
        y += ROW;
        hairline(ui, x, y, w);
        let size = replay::Cfg { mbps: v, ..c.clone() }.size();
        row_text(ui, x, y, w, ROW, "Сколько займёт", &format!("Один откат — до {}. Столько же места нужно, пока идёт запись", fmt_size(size)), 20.0);
        y + ROW + 28.0
    }
}
