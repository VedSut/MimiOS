//! Разделы Настроек: электропитание, мышь и клавиатура, дата и время, конфиденциальность, Mimi;
//! подстраницы (программа, сеть Wi-Fi, адаптер, часовой пояс), поиск по настройкам и шапка страницы
//! с Mimi и её подсказкой.

use super::sysopts as so;
use crate::sys::zone;
use super::*;

/// что можно найти поиском: (раздел, заголовок строки на странице, пояснение, слова для поиска)
type Entry = (Page, &'static str, &'static str, &'static str);

const INDEX: &[Entry] = &[
    (Page::Look, "Тема", "Светлая, тёмная или по времени суток", "тёмная светлая оформление ночь вечер авто"),
    (Page::Look, "Цвет подбирать по обоям", "Или выбрать цвет вручную", "акцент цвет кнопки палитра розовый"),
    (Page::Look, "Наборы оформления", "Обои, цвет, тема, звуки и курсор одним щелчком", "набор тема готовые вид стиль mimipack сохранить"),
    (Page::Look, "Firefox в цветах MimiOS", "Вкладки, панели, меню и новая вкладка", "браузер firefox файрфокс цвета тема discord steam"),
    (Page::Look, "Размер дока", "Высота панели и значков", "панель задач больше меньше крупнее"),
    (Page::Look, "Плеер в доке", "Что играет, пауза и следующая песня", "музыка spotify трек песня"),
    (Page::Look, "Заряд устройств в доке", "Сколько осталось у мыши, клавиатуры и наушников", "батарея заряд мышь клавиатура наушники геймпад процент аккумулятор периферия"),
    (Page::Look, "Раскладки у края экрана", "Половины, трети и четверти", "прилипание окна снап разделить экран"),
    (Page::Look, "Прятать док под развёрнутым окном", "Окно занимает весь экран", "полный экран автоскрытие панель задач"),
    (Page::Look, "Шрифт Mimi в окнах Windows", "Заголовки, меню, сообщения, подписи значков", "шрифт буквы manrope segoe надписи текст"),
    (Page::Games, "Игровая панель", "Win+G: нагрузка поверх игры", "оверлей игра fps процессор"),
    (Page::Games, "Что закрывать во время игры", "По списку или всё сразу", "только игра жёсткий режим закрыть приглушить программы фокус лаги тормозит explorer проводник исключения оперативка"),
    (Page::Games, "Питание вместе с игрой", "Одна схема в игре, другая после неё", "профиль игры схема питания производительность экономия батарея"),
    (Page::Games, "Показатели поверх игры", "FPS, видеокарта, процессор", "оверлей кадры фпс температура nvidia"),
    (Page::Games, "Запись экрана", "Win+Alt+R начинает и заканчивает", "записать видео экран захват ролик клип"),
    (Page::Games, "Откаты", "Последние минуты игры в видео", "запись клип повтор replay shadowplay битрейт"),
    (Page::Look, "Обои", "Картинка рабочего стола", "фон картинка рабочий стол wallpaper"),
    (Page::Look, "Живые обои", "Погода или своё видео на рабочем столе", "анимированные обои видео снег дождь туман погода live wallpaper engine"),
    (Page::Display, "Разрешение", "Размер картинки на экране", "экран монитор пиксели 2k 4k"),
    (Page::Display, "Частота обновления", "Сколько раз в секунду обновляется экран", "герц гц fps плавность"),
    (Page::Display, "Масштаб, ночной свет и несколько экранов", "Окно Параметров Windows", "dpi масштаб ночной свет второй монитор"),
    (Page::Sound, "Громкость", "Общая громкость", "звук тише громче"),
    (Page::Sound, "Устройство вывода", "Колонки или наушники", "наушники колонки динамики"),
    (Page::Sound, "Микрофоны и классическая панель звука", "Запись и форматы", "микрофон запись"),
    (Page::Network, "Подключения", "Адаптеры и их состояние", "интернет ip кабель ethernet"),
    (Page::Network, "Сети Wi-Fi", "Подключиться к беспроводной сети", "вайфай wifi пароль беспроводная"),
    (Page::Network, "Сетевые адаптеры", "Адреса, DNS, общий доступ", "dns ip адрес"),
    (Page::Apps, "Приложения", "Установленные программы", "удалить программу удаление установленные"),
    (Page::Startup, "Автозагрузка", "Что запускается со входом", "запуск вход старт"),
    (Page::Power, "Схема питания", "Производительность или экономия", "питание производительность экономия энергия"),
    (Page::Power, "Своя схема", "Копия той, что включена сейчас", "создать настроить процессор турбо буст профиль питания"),
    (Page::Power, "Схема из файла", "Файл .pow", "импорт pow powercfg загрузить"),
    (Page::Power, "Не терять частоту экрана", "Экономия не убавит герцы", "герц гц 240 частота батарея"),
    (Page::Power, "Отключать экран", "Когда компьютер не используется", "экран гаснет монитор выключение"),
    (Page::Power, "Переводить в сон", "Когда компьютер не используется", "сон спящий режим"),
    (Page::Power, "Кнопка питания", "Что делает кнопка на корпусе", "кнопка выключение сон гибернация"),
    (Page::Input, "Скорость указателя", "Как быстро бегает курсор", "мышь курсор чувствительность dpi"),
    (Page::Input, "Повышенная точность", "Ускорение указателя", "мышь акселерация ускорение"),
    (Page::Input, "Основная кнопка — правая", "Для левшей", "мышь левша кнопки"),
    (Page::Input, "Прокрутка колёсиком", "Строк за один щелчок", "колесо скролл прокрутка"),
    (Page::Input, "Скорость двойного щелчка", "Насколько быстро щёлкать дважды", "двойной клик щелчок"),
    (Page::Input, "Задержка перед повтором", "Когда клавиша начинает повторяться", "клавиатура повтор зажатие"),
    (Page::Input, "Скорость повтора", "Как часто повторяется зажатая клавиша", "клавиатура повтор"),
    (Page::Input, "Окно залипания клавиш", "По пяти нажатиям Shift", "shift залипание"),
    (Page::Input, "Языки и раскладки", "Добавить язык, сменить сочетание", "язык раскладка клавиатура alt shift"),
    (Page::Time, "Часовой пояс", "Регион времени", "время пояс utc москва автоматически"),
    (Page::Time, "Синхронизировать время", "Сверить часы с интернетом", "время точное сервер синхронизация"),
    (Page::Time, "Секунды в часах дока", "Показывать секунды", "часы секунды док"),
    (Page::Time, "Формат даты и времени", "Регион, разделители, первый день недели", "формат дата регион"),
    (Page::Privacy, "Уведомления приложений", "Всплывающие сообщения", "уведомления оповещения тосты"),
    (Page::Privacy, "Советы Windows", "Подсказки после обновлений", "реклама советы предложения"),
    (Page::Privacy, "Рекламный идентификатор", "Реклама под вас", "реклама слежка"),
    (Page::Privacy, "Камера", "Доступ приложений", "веб-камера webcam доступ"),
    (Page::Privacy, "Микрофон", "Доступ приложений", "микрофон доступ запись"),
    (Page::Privacy, "Местоположение", "Доступ приложений", "геолокация gps где"),
    (Page::Guard, "Проверка на VirusTotal", "Новые файлы загружаются сами", "virustotal вирустотал ключ api проверить файл"),
    (Page::Guard, "Mimi Guard", "Защита паролей и автозапуска", "защита вирус стилер rat антивирус пароли троян"),
    (Page::Mimi, "Mimi на рабочем столе", "Гуляет, сидит на доке, засыпает", "питомец pet собачка"),
    (Page::Mimi, "Размер", "Маленькая, обычная, большая", "размер питомец"),
    (Page::Mimi, "Как часто болтает", "Реплики без повода", "реплики болтовня тишина"),
    (Page::Mimi, "Громкость голоса", "Тише или громче", "голос звук тише громкость"),
    (Page::Mimi, "Замечать, что происходит", "Флешки, зарядка, интернет", "реакции флешка зарядка"),
    (Page::Mimi, "Искать в интернете через", "Google, Яндекс, DuckDuckGo", "поиск поисковик браузер"),
    (Page::Mimi, "Закреплённые приложения", "Вернуть док и Пуск как были", "док пуск закрепить"),
    (Page::System, "Имя компьютера", "Как компьютер видно в сети", "имя переименовать pc"),
    (Page::System, "Этот компьютер", "Процессор, память, видеокарта", "процессор память ram видеокарта характеристики"),
    (Page::System, "Устройства и драйверы", "Оборудование", "драйвер устройства"),
    (Page::Startup, "Расширенный просмотр", "Службы, драйверы и задания", "autoruns авторанс службы драйверы задания планировщик подпись издатель вирус"),
    (Page::System, "Вернуть как было", "Снимки системы", "откат восстановление точка снимок сломалось вернуть вчера бэкап"),
    (Page::System, "Обновления", "Новые версии MimiOS", "обновление update версия github"),
    (Page::Drivers, "Установить из папки", "Драйверы", "драйвер inf устройство флешка"),
    (Page::Drivers, "Без драйвера или с ошибкой", "Что не работает", "не работает драйвер ошибка неизвестное устройство"),
    (Page::Drivers, "Найти новое оборудование", "Обновить конфигурацию", "сканировать оборудование pnp"),
    (Page::Drivers, "Диспетчер устройств", "Классическое окно", "устройства драйвер devmgmt"),
    (Page::Mimi, "Свой Alt+Tab", "Возможности оболочки", "alt tab переключение окон"),
    (Page::Mimi, "Обзор окон", "Возможности оболочки", "win tab обзор окна представление задач"),
    (Page::Mimi, "Своё «Выполнить»", "Возможности оболочки", "win r выполнить команда run запуск"),
    (Page::Mimi, "Плашка громкости", "Возможности оболочки", "громкость звук клавиши osd"),
    (Page::Mimi, "История буфера обмена", "Возможности оболочки", "win v буфер обмена копировать"),
    (Page::Mimi, "Панель эмодзи", "Возможности оболочки", "win точка смайлы смайлики emoji каомодзи"),
    (Page::Mimi, "Снимок по Print Screen", "Возможности оболочки", "скриншот снимок экрана print screen"),
    (Page::Mimi, "Звук уведомлений", "Возможности оболочки", "уведомления звук"),
    (Page::Mimi, "Тишина в играх", "Возможности оболочки", "игры игровой режим тишина"),
    (Page::Mimi, "Танцевать под музыку", "Возможности оболочки", "музыка танец"),
    (Page::Mimi, "Ночной свет по расписанию", "Возможности оболочки", "ночной свет тёплые глаза вечер"),
    (Page::Mimi, "Не беспокоить", "Возможности оболочки", "не беспокоить тишина уведомления"),
    (Page::Mimi, "Экскурсия по MimiOS", "Mimi покажет, что тут где", "экскурсия тур помощь"),
];

/// какая Mimi на какой странице
fn page_pose(pg: Page) -> art::Pose {
    match pg {
        Page::Look | Page::Sound | Page::Games | Page::Mimi => art::Pose::Happy,
        Page::Display | Page::Startup | Page::Input => art::Pose::Hello,
        Page::Network | Page::Guard | Page::Apps | Page::System | Page::Drivers => art::Pose::Work,
        Page::Power | Page::Time => art::Pose::Sit,
        Page::Features | Page::Privacy | Page::Advanced => art::Pose::Oops,
    }
}

pub(super) fn page_name(pg: Page) -> &'static str { PAGES.iter().find(|p| p.0 == pg).map(|p| p.1).unwrap_or("") }

fn fmt_date(d: &str) -> String {
    if d.len() == 8 && d.chars().all(|c| c.is_ascii_digit()) { format!("{}.{}.{}", &d[6..8], &d[4..6], &d[0..4]) } else { d.to_string() }
}

impl Settings {
    /// шапка: «‹ раздел» на подстраницах, заголовок, пояснение; справа Mimi с подсказкой
    pub(super) fn title(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, t: &str, sub: &str) -> f32 {
        let p = ui.p;
        let art_on = w >= 600.0 && self.sub == Sub::None && self.search.text.is_empty();
        let mut ty = y;
        if self.sub != Sub::None {
            let parent = page_name(self.page);
            let pw = ui.c.text_width(F::Semi, 14.0, parent) + 26.0;
            let hov = ui.hover(x - 4.0, y + 4.0, pw + 8.0, 28.0);
            if hov { ui.c.rrect(x - 4.0, y + 4.0, pw + 8.0, 28.0, 8.0, p.hover); ui.cursor(Cursor::Hand); }
            icon(ui.c, Ic::ChevLeft, x, y + 10.0, 16.0, if hov { p.ink } else { p.muted });
            ui.c.text(F::Semi, 14.0, x + 20.0, y + 23.5, if hov { p.ink } else { p.muted }, parent);
            if ui.clicked(x - 4.0, y + 4.0, pw + 8.0, 28.0) { self.go_back = true; }
            ty += 30.0;
        }
        if self.sub != Sub::None {
            ui.c.text_fit(F::Extra, 28.0, x, ty + 34.0, w, p.ink, t);
            let mut text_h = (ty - y) + 62.0;
            if !sub.is_empty() {
                let lines = ui.c.wrap(F::Medium, 14.5, sub, w.min(620.0));
                for (i, l) in lines.iter().enumerate() { ui.c.text(F::Medium, 14.5, x, ty + 60.0 + i as f32 * 20.0, p.muted, l); }
                text_h = (ty - y) + 68.0 + lines.len() as f32 * 20.0;
            }
            return text_h;
        }
        // карточка-обложка: название страницы, Mimi выглядывает из-за верхнего края
        let img = art::get(page_pose(self.page));
        let mh = 138.0;
        let mw = mh * img.w() as f32 / img.h() as f32;
        let text_w = w - 52.0 - if art_on { mw + 40.0 } else { 0.0 };
        let lines = if sub.is_empty() { Vec::new() } else { ui.c.wrap(F::Semi, 14.5, sub, text_w) };
        let ch = (78.0 + lines.len() as f32 * 20.0).max(if art_on { 116.0 } else { 90.0 });
        let cy = y + 22.0;
        ui.c.rrect(x, cy, w, ch, 26.0, p.hero);
        let th = 34.0 + if lines.is_empty() { 0.0 } else { 6.0 + lines.len() as f32 * 20.0 };
        let t0 = cy + (ch - th) / 2.0;
        ui.c.text_fit(F::Extra, 30.0, x + 26.0, t0 + 27.0, text_w, p.on_hero, t);
        for (i, l) in lines.iter().enumerate() { ui.c.text(F::Semi, 14.5, x + 26.0, t0 + 54.0 + i as f32 * 20.0, p.on_hero.mix(p.hero, 0.18), l); }
        if art_on {
            // наведёшь на Mimi — подскажет, щёлкнешь — подпрыгнет и ответит
            let mx = x + w - mw - 26.0;
            let bottom = cy + ch;
            let hop = ui.anim(0xB0B0 ^ self.page as u64, 0.0, 0.08);
            let t_in = host::ease_out(ui.appear(0x7A11 ^ self.page as u64, 0.32));
            ui.c.push_clip(x, cy - 40.0, w, ch + 40.0);
            ui.c.image(&img, mx, bottom - mh - hop + (1.0 - t_in) * 24.0, mw, mh, 1.0);
            ui.c.pop_clip();
            let hov = ui.hover(mx, bottom - mh, mw, mh);
            if hov { ui.cursor(Cursor::Hand); }
            if ui.clicked(mx, bottom - mh, mw, mh) {
                crate::sounds::play_any("pet_click");
                ui.anim_from(0xB0B0 ^ self.page as u64, 12.0, 12.0, 0.0);
            }
            let k = ui.anim(0x71B0 ^ self.page as u64, if hov { 1.0 } else { 0.0 }, 0.05);
            if k > 0.02 { bubble(ui.c, &p, mx - 240.0, cy + ch - 12.0, 236.0, mx - 24.0, tip(self.page), k); }
        }
        ch + 50.0
    }

    // -------------------------------------------------------------- поиск

    fn index(&self) -> Vec<(Page, String, String, String)> {
        let mut v: Vec<(Page, String, String, String)> = INDEX.iter().map(|e| (e.0, e.1.to_string(), e.2.to_string(), e.3.to_string())).collect();
        for f in features::ALL { v.push((Page::Features, f.title.to_string(), f.desc.to_string(), "функция компонент windows".into())); }
        for (_, items) in ADVANCED { for (t, d, _) in items.iter() { v.push((Page::Advanced, t.to_string(), d.to_string(), "классическое окно".into())); } }
        v
    }

    pub(super) fn page_search(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        let q = self.search.text.trim().to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let hits: Vec<(Page, String, String, String)> = self.index().into_iter().filter(|(pg, t, d, k)| {
            let hay = format!("{} {} {} {}", t, d, k, page_name(*pg)).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        }).take(40).collect();
        y += self.title(ui, x, y, w, "Поиск", &if hits.is_empty() { String::new() } else { format!("Нашлось: {}.", hits.len()) });
        if hits.is_empty() {
            let img = art::get(art::Pose::Oops);
            let mh = 150.0;
            let mw = mh * img.w() as f32 / img.h() as f32;
            ui.c.image(&img, x + (w - mw) / 2.0, y + 10.0, mw, mh, 1.0);
            ui.c.text_center(F::Bold, 16.0, x + w / 2.0, y + mh + 44.0, p.ink, "Такой настройки нет");
            ui.c.text_center(F::Medium, 14.0, x + w / 2.0, y + mh + 68.0, p.muted, "Попробуйте другое слово: «экран», «мышь», «пароль».");
            return y + mh + 100.0;
        }
        group(ui, x, y, w, hits.len() as f32 * ROW);
        let mut go = None;
        for (i, (pg, t, d, _)) in hits.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x, ry, w); }
            let ic = PAGES.iter().find(|e| e.0 == *pg).map(|e| e.2).unwrap_or(Ic::Gear);
            icon(ui.c, ic, x + 20.0, ry + (ROW - 20.0) / 2.0, 20.0, p.accent);
            if link_row(ui, x + 36.0, ry, w - 36.0, ROW, t, &format!("{} — {}", page_name(*pg), d), false) { go = Some((*pg, t.clone())); }
        }
        if let Some((pg, t)) = go {
            self.search.set("");
            ui.inp.focus = 0;
            self.load(pg);
            flash(&t);
            self.reveal_flash = true;
        }
        y + hits.len() as f32 * ROW + 24.0
    }

    // -------------------------------------------------------------- электропитание

    fn timeout_row(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, title: &str, desc: &str, sub: windows_sys::core::GUID, set: windows_sys::core::GUID, battery: bool) {
        row_text(ui, x, y, w, ROW, title, desc, 240.0);
        let cur = so::read(&sub, &set).map(|v| if battery { v.1 } else { v.0 });
        let label = cur.map(so::timeout_label).unwrap_or_else(|| "—".into());
        if select(ui, x + w - 236.0, y + 15.0, 216.0, &label) {
            let items = so::TIMEOUTS.iter().map(|(s, l)| MenuItem::new(l, if Some(*s) == cur { Some(Ic::Check) } else { None })).collect();
            self.menu_for = MenuFor::Timeout(sub, set, battery);
            self.menu.show(x + w - 236.0, y + 57.0, items, 2);
        }
    }

    pub(super) fn page_power(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y += self.title(ui, x, y, w, "Электропитание", "Производительность или экономия, когда гаснет экран и что делает кнопка питания.");
        y = self.schemes_group(ui, x, y, w);
        y = group_title(ui, x, y, "Игры и экран");
        group(ui, x, y, w, ROW * 2.0);
        if link_row(ui, x, y, w, ROW, "Менять схему вместе с игрой", "Во время игры и после неё, для каждой игры отдельно", false) { self.load(Page::Games); }
        hairline(ui, x, y + ROW, w);
        row_text(ui, x, y + ROW, w, ROW, "Не терять частоту экрана", "Экономия не превратит 240 Гц в 60", 90.0);
        let on = flag("KeepHz", true);
        if toggle(ui, x + w - 64.0, y + ROW + 22.0, on) { set_flag("KeepHz", !on); }
        y += ROW * 2.0 + 28.0;

        let batt = so::has_battery();
        for (bat, name) in [(false, "От сети"), (true, "От батареи")] {
            if bat && !batt { continue; }
            y = group_title(ui, x, y, if batt { name } else { "Когда компьютер не используется" });
            group(ui, x, y, w, ROW * 2.0);
            self.timeout_row(ui, x, y, w, "Отключать экран", "Экран погаснет, работа продолжится", so::SUB_VIDEO, so::VIDEO_IDLE, bat);
            hairline(ui, x, y + ROW, w);
            self.timeout_row(ui, x, y + ROW, w, "Переводить в сон", "Всё останется открытым, потребление почти нулевое", so::SUB_SLEEP, so::SLEEP_IDLE, bat);
            y += ROW * 2.0 + 28.0;
        }

        y = group_title(ui, x, y, "Кнопки");
        let rows: Vec<(&str, windows_sys::core::GUID)> = if batt { vec![("Кнопка питания", so::POWER_BUTTON), ("Закрытие крышки", so::LID_ACTION)] } else { vec![("Кнопка питания", so::POWER_BUTTON)] };
        group(ui, x, y, w, rows.len() as f32 * ROW1);
        for (i, (t, set)) in rows.iter().enumerate() {
            let ry = y + i as f32 * ROW1;
            if i > 0 { hairline(ui, x, ry, w); }
            row_text(ui, x, ry, w, ROW1, t, "", 240.0);
            let cur = so::read(&so::SUB_BUTTONS, set).map(|v| v.0);
            let label = cur.and_then(|c| so::BUTTON_ACTIONS.get(c as usize)).copied().unwrap_or("—");
            if select(ui, x + w - 236.0, ry + 8.0, 216.0, label) {
                let items = so::BUTTON_ACTIONS.iter().enumerate().map(|(k, l)| MenuItem::new(l, if Some(k as u32) == cur { Some(Ic::Check) } else { None })).collect();
                self.menu_for = MenuFor::Button(*set);
                self.menu.show(x + w - 236.0, ry + 50.0, items, 2);
            }
        }
        y += rows.len() as f32 * ROW1 + 28.0;
        y = group_title(ui, x, y, "Ещё");
        group(ui, x, y, w, ROW);
        if link_row(ui, x, y, w, ROW, "Классическое окно электропитания", "Все параметры схемы", true) { shell_open("powercfg.cpl", None, None, None); }
        y + ROW + 24.0
    }

    // -------------------------------------------------------------- мышь и клавиатура

    pub(super) fn page_input(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Мышь и клавиатура", "Скорость курсора, колёсико, повтор клавиш.");
        y = group_title(ui, x, y, "Мышь");
        let sw = (w * 0.42).min(300.0);
        group(ui, x, y, w, ROW * 5.0);
        // скорость указателя 1..20
        row_text(ui, x, y, w, ROW, "Скорость указателя", "Как быстро бегает курсор", sw + 60.0);
        if slider(ui, 0x3150, x + w - sw - 56.0, y + 22.0, sw, &mut self.in_speed) { so::set_mouse_speed(1 + (self.in_speed * 19.0).round() as u32); }
        ui.c.text_right(F::Bold, 14.0, x + w - 20.0, y + 39.0, p.ink, &format!("{}", 1 + (self.in_speed * 19.0).round() as u32));
        hairline(ui, x, y + ROW, w);
        let ry = y + ROW;
        row_text(ui, x, ry, w, ROW, "Повышенная точность", "Медленное движение — точнее, быстрое — дальше", 90.0);
        let on = so::mouse_precision();
        if toggle(ui, x + w - 64.0, ry + 22.0, on) { so::set_mouse_precision(!on); }
        hairline(ui, x, ry + ROW, w);
        let ry = ry + ROW;
        row_text(ui, x, ry, w, ROW, "Основная кнопка — правая", "Для тех, кто держит мышь левой рукой", 90.0);
        let on = so::buttons_swapped();
        if toggle(ui, x + w - 64.0, ry + 22.0, on) { so::set_buttons_swapped(!on); }
        hairline(ui, x, ry + ROW, w);
        let ry = ry + ROW;
        row_text(ui, x, ry, w, ROW, "Прокрутка колёсиком", "Сколько строк за один щелчок", 240.0);
        let wl = so::wheel_lines();
        if select(ui, x + w - 236.0, ry + 15.0, 216.0, &if wl == u32::MAX { "Экран целиком".to_string() } else { plural(wl as usize, "строка", "строки", "строк") }) {
            let vals = [1u32, 2, 3, 5, 7, 10, u32::MAX];
            self.menu_vals = vals.to_vec();
            let items = vals.iter().map(|v| MenuItem::new(&if *v == u32::MAX { "Экран целиком".to_string() } else { plural(*v as usize, "строка", "строки", "строк") }, if *v == wl { Some(Ic::Check) } else { None })).collect();
            self.menu_for = MenuFor::Wheel;
            self.menu.show(x + w - 236.0, ry + 57.0, items, 2);
        }
        hairline(ui, x, ry + ROW, w);
        let ry = ry + ROW;
        row_text(ui, x, ry, w, ROW, "Скорость двойного щелчка", "Дважды щёлкните по папке справа, чтобы проверить", sw + 60.0);
        if slider(ui, 0x3151, x + w - sw - 56.0, ry + 22.0, sw, &mut self.in_dbl) { so::set_dbl_click_ms(900 - (self.in_dbl * 700.0) as u32); }
        // проверка двойного щелчка: папка открывается и закрывается
        let (fx, fy) = (x + w - 44.0, ry + 20.0);
        let opened = self.dbl_test;
        icon(ui.c, if opened { Ic::Folder } else { Ic::Folder }, fx, fy, 24.0, if opened { p.accent } else { p.muted });
        if ui.hover(fx - 4.0, fy - 4.0, 32.0, 32.0) { ui.cursor(Cursor::Hand); if ui.inp.dbl { self.dbl_test = !self.dbl_test; ui.inp.dbl = false; } }
        y += ROW * 5.0 + 28.0;

        y = group_title(ui, x, y, "Клавиатура");
        group(ui, x, y, w, ROW * 3.0 + 64.0);
        row_text(ui, x, y, w, ROW, "Задержка перед повтором", "Через сколько зажатая клавиша начнёт повторяться", sw + 60.0);
        if slider(ui, 0x3152, x + w - sw - 56.0, y + 22.0, sw, &mut self.in_delay) { so::set_kbd_delay(3 - (self.in_delay * 3.0).round() as u32); }
        hairline(ui, x, y + ROW, w);
        row_text(ui, x, y + ROW, w, ROW, "Скорость повтора", "Как часто повторяется зажатая клавиша", sw + 60.0);
        if slider(ui, 0x3153, x + w - sw - 56.0, y + ROW + 22.0, sw, &mut self.in_rate) { so::set_kbd_speed((self.in_rate * 31.0).round() as u32); }
        hairline(ui, x, y + ROW * 2.0, w);
        // поле, где можно проверить повтор
        edit(ui, 0x3154, &mut self.kbd_test, x + 20.0, y + ROW * 2.0 + 14.0, w - 40.0, 40.0, "Зажмите клавишу здесь, чтобы проверить", Some(Ic::Keyboard));
        hairline(ui, x, y + ROW * 2.0 + 64.0, w);
        let ry = y + ROW * 2.0 + 64.0;
        row_text(ui, x, ry, w, ROW, "Окно залипания клавиш", "Спрашивать после пяти нажатий Shift", 90.0);
        let on = so::sticky_hotkey();
        if toggle(ui, x + w - 64.0, ry + 22.0, on) { so::set_sticky_hotkey(!on); }
        y += ROW * 3.0 + 64.0 + 28.0;

        y = group_title(ui, x, y, "Ещё");
        group(ui, x, y, w, ROW * 2.0);
        if link_row(ui, x, y, w, ROW, "Языки и раскладки", "Добавить язык, сменить сочетание клавиш", true) { shell_open("control.exe", Some("input.dll"), None, None); }
        hairline(ui, x, y + ROW, w);
        if link_row(ui, x, y + ROW, w, ROW, "Указатели и кнопки мыши", "Классическое окно: вид курсора, след", true) { shell_open("main.cpl", None, None, None); }
        y + ROW * 2.0 + 24.0
    }

    // -------------------------------------------------------------- дата и время

    pub(super) fn page_time(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Дата и время", "Часовой пояс, точное время и часы в доке.");
        // крупные часы
        let st = local_time();
        group(ui, x, y, w, 104.0);
        ui.c.text(F::Extra, 40.0, x + 24.0, y + 58.0, p.ink, &format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond));
        ui.c.text(F::Semi, 14.5, x + 26.0, y + 84.0, p.muted, &format!("{}, {} {} {}", WEEKDAYS[st.wDayOfWeek as usize % 7], st.wDay, MONTHS_GEN[(st.wMonth as usize).clamp(1, 12) - 1], st.wYear));
        if button(ui, x + w - 236.0, y + 33.0, 216.0, 38.0, "Синхронизировать время", Btn::Outline) {
            let h = self.hwnd;
            host::later(move || {
                let r = run_elevated_wait(&windir().join(r"System32\cmd.exe").to_string_lossy(), "/c sc config w32time start= demand >nul & net start w32time >nul 2>&1 & w32tm /resync /force");
                host::with_view(h, |v| { let s = unsafe { &mut *(v as *mut dyn View as *mut Settings) }; s.toast(if r == Some(0) { "Часы сверены с интернетом." } else { "Не получилось: нет интернета или прав." }); });
                host::redraw(h);
            });
        }
        // часы на странице идут
        ui.animate_slow();
        y += 104.0 + 28.0;

        y = group_title(ui, x, y, "Часовой пояс");
        group(ui, x, y, w, ROW * 2.0);
        row_text(ui, x, y, w, ROW, "Определять автоматически", "По месту, где компьютер выходит в интернет", 90.0);
        let auto = flag(zone::FLAG, true);
        if toggle(ui, x + w - 64.0, y + 22.0, auto) {
            set_flag(zone::FLAG, !auto);
            if !auto { self.aside(|| { let (r, z) = (zone::apply(), so::current_zone()); Box::new(move |s| { s.zone_cur = z; s.toast(r.as_ref().err().map_or("Часовой пояс определён.", |e| e)); }) }); }
        }
        hairline(ui, x, y + ROW, w);
        y += ROW;
        let cur = self.zones.iter().find(|z| z.id == self.zone_cur).map(|z| z.name.clone()).unwrap_or_else(|| self.zone_cur.clone());
        if link_row(ui, x, y, w, ROW, "Часовой пояс", &cur, false) { self.open_sub(Sub::Zone); flash(&cur); self.reveal_flash = true; }
        y += ROW + 28.0;

        y = group_title(ui, x, y, "Часы в доке");
        group(ui, x, y, w, ROW * 2.0);
        for (i, (t, d, key, def)) in [("Секунды в часах дока", "Часы будут обновляться каждую секунду", "DockSeconds", false), ("Дата под временем", "Число и месяц мелким шрифтом", "DockDate", true)].iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x, ry, w); }
            row_text(ui, x, ry, w, ROW, t, d, 90.0);
            let on = flag(key, *def);
            if toggle(ui, x + w - 64.0, ry + 22.0, on) { set_flag(key, !on); broadcast_settings(); }
        }
        y += ROW * 2.0 + 28.0;
        y = group_title(ui, x, y, "Ещё");
        group(ui, x, y, w, ROW);
        if link_row(ui, x, y, w, ROW, "Формат даты и времени", "Регион, разделители, первый день недели", true) { shell_open("intl.cpl", None, None, None); }
        y + ROW + 24.0
    }

    pub(super) fn page_zone(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Часовой пояс", "Выберите город рядом с вами.");
        if self.zones.is_empty() { self.zones = so::zones(); }
        edit(ui, 0x2017, &mut self.zone_q, x, y, w.min(360.0), 40.0, "Найти город или UTC+3", Some(Ic::Search));
        y += 56.0;
        let q = self.zone_q.text.to_lowercase();
        let list: Vec<so::Zone> = self.zones.iter().filter(|z| q.is_empty() || z.name.to_lowercase().contains(&q) || z.id.to_lowercase().contains(&q)).cloned().collect();
        group(ui, x, y, w, list.len().max(1) as f32 * ROW1);
        let mut pick = None;
        for (i, z) in list.iter().enumerate() {
            let ry = y + i as f32 * ROW1;
            if ry > ui.h + 60.0 || ry + ROW1 < -60.0 { continue; }
            if i > 0 { hairline(ui, x, ry, w); }
            let on = z.id == self.zone_cur;
            let hov = ui.hover(x, ry, w, ROW1);
            if hov && !on { ui.c.rrect(x + 6.0, ry + 6.0, w - 12.0, ROW1 - 12.0, 14.0, p.hover); ui.cursor(Cursor::Hand); }
            radio_mark(ui, x + 20.0, ry + 17.0, on);
            row_text(ui, x + 32.0, ry, w - 32.0, ROW1, &z.name, "", 0.0);
            if !on && ui.clicked(x, ry, w, ROW1) { pick = Some(z.clone()); }
        }
        if list.is_empty() { row_text(ui, x, y, w, ROW1, "Ничего не нашлось", "", 0.0); }
        if let Some(z) = pick {
            if so::set_zone(&z.id) { set_flag(zone::FLAG, false); self.zone_cur = z.id.clone(); self.toast("Часовой пояс изменён."); }
            else { self.toast("Не получилось сменить пояс."); }
        }
        y + list.len().max(1) as f32 * ROW1 + 24.0
    }

    // -------------------------------------------------------------- конфиденциальность

    fn priv_group(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32, title: &str, items: &[so::Priv]) -> f32 {
        y = group_title(ui, x, y, title);
        group(ui, x, y, w, items.len() as f32 * ROW);
        for (i, it) in items.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x, ry, w); }
            row_text(ui, x, ry, w, ROW, it.title, it.desc, 90.0);
            let on = so::priv_get(it);
            if toggle(ui, x + w - 64.0, ry + 22.0, on) { so::priv_set(it, !on); }
        }
        y + items.len() as f32 * ROW + 28.0
    }

    pub(super) fn page_privacy(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        y += self.title(ui, x, y, w, "Конфиденциальность", "Уведомления, реклама и что могут программы.");
        y = self.priv_group(ui, x, y, w, "Уведомления", so::NOTIFY);
        y = self.priv_group(ui, x, y, w, "Реклама и данные", so::PRIVACY);
        y = self.priv_group(ui, x, y, w, "Доступ приложений", so::ACCESS);
        y - 4.0
    }

    // -------------------------------------------------------------- Mimi

    pub(super) fn page_mimi(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        let p = ui.p;
        y += self.title(ui, x, y, w, "Mimi", "Помощница MimiOS. Персонаж — Mimi от аниматора Typh.");

        y = group_title(ui, x, y, "На рабочем столе");
        let rows: [(&str, &str, &str); 5] = [
            ("Mimi на рабочем столе", "Гуляет, сидит на доке, засыпает, когда вы отошли", "Pet"),
            ("Сидеть на доке", "Иногда забирается на док и сидит там", "PetDock"),
            ("Залезать на окна", "Забирается на верх открытого окна. Можно и посадить туда мышью", "PetWindows"),
            ("Находить себе занятия", "Играет на геймпаде, читает, пьёт какао, спит клубком", "PetScenes"),
            ("Замечать, что происходит", "Игры, зарядка, флешки, интернет, перерывы, праздники", "PetReact"),
        ];
        group(ui, x, y, w, rows.len() as f32 * ROW + ROW * 2.0);
        for (i, (t, d, key)) in rows.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x, ry, w); }
            row_text(ui, x, ry, w, ROW, t, d, 90.0);
            let on = flag(key, true);
            if toggle(ui, x + w - 64.0, ry + 22.0, on) { set_flag(key, !on); broadcast_settings(); }
        }
        let mut ry = y + rows.len() as f32 * ROW;
        hairline(ui, x, ry, w);
        row_text(ui, x, ry, w, ROW, "Размер", "", 330.0);
        let sizes = ["Маленькая", "Обычная", "Большая"];
        let cur = match setting("PetSize").as_deref() { Some("small") => 0, Some("big") => 2, _ => 1 };
        let segw = sizes.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        if let Some(i) = segmented(ui, x + w - 20.0 - segw, ry + 16.0, &sizes, cur) { set_setting("PetSize", ["small", "normal", "big"][i]); }
        ry += ROW;
        hairline(ui, x, ry, w);
        row_text(ui, x, ry, w, ROW, "Как часто болтает", "", 380.0);
        let freq = ["Молчит", "Редко", "Иногда", "Часто"];
        let cur = match setting("PetChat").as_deref() { Some("never") => 0, Some("rare") => 1, Some("often") => 3, _ => 2 };
        let segw = freq.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        if let Some(i) = segmented(ui, x + w - 20.0 - segw, ry + 16.0, &freq, cur) { set_setting("PetChat", ["never", "rare", "sometimes", "often"][i]); }
        y += rows.len() as f32 * ROW + ROW * 2.0 + 28.0;

        y = group_title(ui, x, y, "Голос");
        group(ui, x, y, w, ROW * 4.0);
        row_text(ui, x, y, w, ROW, "Голос Mimi", "Приветствие при входе и реплики", 90.0);
        let on = flag("Voice", true);
        if toggle(ui, x + w - 64.0, y + 22.0, on) { set_flag("Voice", !on); if !on { crate::sounds::play_any("hello"); } broadcast_settings(); }
        hairline(ui, x, y + ROW, w);
        let sw = (w * 0.4).min(280.0);
        row_text(ui, x, y + ROW, w, ROW, "Громкость голоса", "Отпустите ползунок — Mimi скажет, как теперь", sw + 70.0);
        let was = ui.inp.active == 0x7701;
        if slider(ui, 0x7701, x + w - sw - 66.0, y + ROW + 22.0, sw, &mut self.voice_vol) { set_setting("VoiceVolume", &format!("{}", (self.voice_vol * 100.0).round() as u32)); }
        if was && ui.inp.released { crate::sounds::play_any("pet_click"); }
        ui.c.text_right(F::Bold, 14.0, x + w - 20.0, y + ROW + 39.0, p.ink, &format!("{}%", (self.voice_vol * 100.0).round()));
        hairline(ui, x, y + ROW * 2.0, w);
        row_text(ui, x, y + ROW * 2.0, w, ROW, "Говорить голосом на рабочем столе", "Без этого её реплики только текстом", 90.0);
        let on = flag("PetChatVoice", false);
        if toggle(ui, x + w - 64.0, y + ROW * 2.0 + 22.0, on) { set_flag("PetChatVoice", !on); }
        hairline(ui, x, y + ROW * 3.0, w);
        row_text(ui, x, y + ROW * 3.0, w, ROW, "Системные звуки её голосом", "Ошибки, уведомления, флешки, корзина", 90.0);
        let on = crate::sounds::scheme_on();
        if toggle(ui, x + w - 64.0, y + ROW * 3.0 + 22.0, on) { crate::sounds::set_scheme(!on); }
        y += ROW * 4.0 + 28.0;

        // образы: все позы Mimi; щелчок по любой — она отвечает
        y = group_title(ui, x, y, "Образы");
        let poses = [art::Pose::Hello, art::Pose::Happy, art::Pose::Work, art::Pose::Sit, art::Pose::Oops, art::Pose::Head];
        let cols = if w > 700.0 { 6 } else { 3 };
        let tw = (w - 40.0 - (cols - 1) as f32 * 12.0) / cols as f32;
        let th = 150.0;
        let rows_n = poses.len().div_ceil(cols);
        let gh = 20.0 + rows_n as f32 * (th + 12.0) + 8.0;
        group(ui, x, y, w, gh);
        for (i, pose) in poses.iter().enumerate() {
            let tx = x + 20.0 + (i % cols) as f32 * (tw + 12.0);
            let ty = y + 20.0 + (i / cols) as f32 * (th + 12.0);
            let hov = ui.hover(tx, ty, tw, th);
            let k = ui.anim(idn("pose_hov", i), if hov { 1.0 } else { 0.0 }, 0.05);
            ui.c.rrect(tx, ty, tw, th, 12.0, p.chip.mix(p.hover, k));
            let img = art::get(*pose);
            let ih = th - 16.0 + k * 6.0;
            let iw = (ih * img.w() as f32 / img.h() as f32).min(tw - 8.0);
            let ih = iw * img.h() as f32 / img.w() as f32;
            ui.c.push_clip(tx, ty, tw, th);
            ui.c.image(&img, tx + (tw - iw) / 2.0, ty + th - ih - 2.0, iw, ih, 1.0);
            ui.c.pop_clip();
            if hov { ui.cursor(Cursor::Hand); }
            if ui.clicked(tx, ty, tw, th) { crate::sounds::play_any("pet_click"); }
        }
        y += gh + 28.0;

        y = group_title(ui, x, y, "Возможности оболочки");
        let feats: [(&str, &str, &str, bool); 16] = [
            ("Свой Alt+Tab", "Карточки окон с живыми миниатюрами вместо стандартного", "AltTab", true),
            ("Обзор окон", "Win+Tab: открытые окна и рабочие столы на одном экране, с поиском", "Overview", true),
            ("Своё «Выполнить»", "Win+R: подсказки, история и команды прямо в Mimi Terminal", "RunBox", true),
            ("Плашка громкости", "Клавиши громкости показывают уровень звука над доком", "VolumePanel", true),
            ("История буфера обмена", "Win+V: последние тексты и картинки, закреплённое остаётся", "ClipHistory", true),
            ("Панель эмодзи", "Win+точка: эмодзи и каомодзи с поиском, вставляются туда, где курсор", "EmojiPanel", true),
            ("Пипетка", "Win+Shift+C: узнать цвет любой точки экрана, щелчок копирует его код", "ColorPicker", true),
            ("Снимок по Print Screen", "Win+Shift+S работает всегда, это добавляет и Print Screen", "PrintScreenSnip", true),
            ("Виджеты на рабочем столе", "Часы, погода и заметки справа сверху", "Widgets", true),
            ("Своё меню рабочего стола", "Правая кнопка на столе и значках. С Shift — меню Windows", "DeskMenu", true),
            ("Рабочий стол без Проводника (проба)", "Значки и обои держит Mimi. Не работают: несколько столов, живые обои, Win+P, Microsoft Store", "OwnDesk", false),
            ("Звук уведомлений", "Mimi коротко говорит, когда приходит уведомление", "NoteSound", true),
            ("Тишина в играх", "Пока игра на весь экран, уведомления не всплывают и Mimi молчит", "GameQuiet", true),
            ("Танцевать под музыку", "Когда играет музыка, Mimi пританцовывает", "PetDance", true),
            ("Ночной свет по расписанию", "Тёплые тона с 21:00 до 7:00", "NightAuto", false),
            ("Не беспокоить", "Уведомления сразу уходят в список у часов", "DND", false),
        ];
        group(ui, x, y, w, feats.len() as f32 * ROW + ROW);
        for (i, (t, d, key, def)) in feats.iter().enumerate() {
            let ry = y + i as f32 * ROW;
            if i > 0 { hairline(ui, x, ry, w); }
            row_text(ui, x, ry, w, ROW, t, d, 90.0);
            let on = flag(key, *def);
            if toggle(ui, x + w - 64.0, ry + 22.0, on) { set_flag(key, !on); broadcast_settings(); }
        }
        let ry = y + feats.len() as f32 * ROW;
        hairline(ui, x, ry, w);
        row_text(ui, x, ry, w, ROW, "Экскурсия по MimiOS", "Mimi ещё раз покажет, что тут где", 170.0);
        if button(ui, x + w - 150.0, ry + 15.0, 130.0, 38.0, "Показать", Btn::Outline) {
            if !shell_cmd("tour") { self.toast("Оболочка не запущена."); }
        }
        y += feats.len() as f32 * ROW + ROW + 28.0;

        y = group_title(ui, x, y, "Поиск");
        group(ui, x, y, w, ROW);
        row_text(ui, x, y, w, ROW, "Искать в интернете через", "Когда среди программ и файлов ничего нет", 360.0);
        let eng = match setting("SearchEngine").as_deref() { Some("yandex") => 1, Some("ddg") => 2, _ => 0 };
        let sw = ["Google", "Яндекс", "DuckDuckGo"].iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).sum::<f32>() + 8.0;
        if let Some(i) = segmented(ui, x + w - 20.0 - sw, y + 16.0, &["Google", "Яндекс", "DuckDuckGo"], eng) { set_setting("SearchEngine", ["google", "yandex", "ddg"][i]); }
        y += ROW + 28.0;

        y = group_title(ui, x, y, "Док и Пуск");
        group(ui, x, y, w, ROW * 2.0);
        row_text(ui, x, y, w, ROW, "Закреплённые приложения", "Вернуть набор, как после установки", 240.0);
        if button(ui, x + w - 224.0, y + 15.0, 98.0, 38.0, "В доке", Btn::Outline) { reg_delete_value(HKCU, MIMI_KEY, "DockPins"); reg_delete_value(HKCU, MIMI_KEY, "DockPinsSet"); broadcast_settings(); self.toast("Док как после установки."); }
        if button(ui, x + w - 118.0, y + 15.0, 98.0, 38.0, "В Пуске", Btn::Outline) { reg_delete_value(HKCU, MIMI_KEY, "StartPins"); reg_delete_value(HKCU, MIMI_KEY, "StartPinsSet"); broadcast_settings(); self.toast("Пуск как после установки."); }
        hairline(ui, x, y + ROW, w);
        row_text(ui, x, y + ROW, w, ROW, "Перезапустить оболочку", "Если док или Пуск ведут себя странно", 160.0);
        if button(ui, x + w - 150.0, y + ROW + 15.0, 130.0, 38.0, "Перезапустить", Btn::Outline) { restart_shell(); }
        y + ROW * 2.0 + 24.0
    }

    // -------------------------------------------------------------- устройства и драйверы

    pub(super) fn page_drivers(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32) -> f32 {
        use crate::sys::devices::{self as dv, Group};
        let p = ui.p;
        y += self.title(ui, x, y, w, "Устройства и драйверы", "Что подключено к компьютеру и всё ли работает.");
        let (bad, total) = dv::summary(&self.devices);

        // сводка
        group(ui, x, y, w, 96.0);
        let ok = bad == 0;
        ui.c.rrect(x + 20.0, y + 22.0, 52.0, 52.0, 16.0, if ok { p.ok.a(40) } else { p.warn.a(48) });
        icon(ui.c, if ok { Ic::Check } else { Ic::Cpu }, x + 34.0, y + 36.0, 24.0, if ok { p.ok } else { p.warn });
        let t = if ok { "Все устройства работают".to_string() } else { format!("{} без драйвера или с ошибкой", plural(bad, "устройство", "устройства", "устройств")) };
        ui.c.text_fit(F::Extra, 17.0, x + 88.0, y + 44.0, w - 420.0, p.ink, &t);
        ui.c.text_fit(F::Medium, 13.5, x + 88.0, y + 66.0, w - 420.0, p.muted, &if ok { format!("Найдено {}.", plural(total, "устройство", "устройства", "устройств")) } else { "Поставьте драйвер из папки или найдите его по ID.".into() });
        if button(ui, x + w - 336.0, y + 29.0, 150.0, 38.0, "Обновить список", Btn::Outline) { self.devices = dv::list(); self.toast("Список обновлён."); }
        if button(ui, x + w - 178.0, y + 29.0, 158.0, 38.0, "Найти новое", Btn::Soft) { let h = self.hwnd; host::later(move || scan_hardware(h)); }
        y += 96.0 + 28.0;

        // установка
        y = group_title(ui, x, y, "Установить драйверы");
        let n = 2 + self.usb_drivers.len();
        group(ui, x, y, w, n as f32 * ROW);
        row_text(ui, x, y, w, ROW, "Установить из папки", "Mimi найдёт все .inf во вложенных папках", 190.0);
        if button(ui, x + w - 180.0, y + 15.0, 160.0, 38.0, "Выбрать папку…", Btn::Primary) {
            let h = self.hwnd;
            host::later(move || { if let Some(d) = crate::dialogs::pick_folder(h, "Папка с драйверами") { install_drivers(h, d); } });
        }
        let mut ry = y + ROW;
        for d in self.usb_drivers.clone() {
            hairline(ui, x, ry, w);
            row_text(ui, x, ry, w, ROW, "Драйверы на флешке", &d.to_string_lossy(), 190.0);
            if button(ui, x + w - 150.0, ry + 15.0, 130.0, 38.0, "Установить", Btn::Outline) { let h = self.hwnd; host::later(move || install_drivers(h, d.clone())); }
            ry += ROW;
        }
        hairline(ui, x, ry, w);
        if link_row(ui, x, ry, w, ROW, "Диспетчер устройств", "Классическое окно со всеми устройствами", true) { shell_open("devmgmt.msc", None, None, None); }
        y += n as f32 * ROW + 28.0;

        // устройства по группам
        let mut groups: Vec<Group> = Vec::new();
        for d in &self.devices { if !groups.contains(&d.group) { groups.push(d.group); } }
        const SHOW: usize = 4;
        let mut search: Option<String> = None;
        for g in groups {
            let items: Vec<dv::Device> = self.devices.iter().filter(|d| d.group == g).cloned().collect();
            let open = g == Group::Missing || self.dev_open.contains(&g);
            let shown = if open { items.len() } else { items.len().min(SHOW) };
            let more = items.len() > shown;
            y = group_title(ui, x, y, &format!("{} · {}", g.title(), items.len()));
            let gh = shown as f32 * ROW1 + if more { ROW1 } else { 0.0 };
            group(ui, x, y, w, gh);
            for (i, d) in items.iter().take(shown).enumerate() {
                let ry = y + i as f32 * ROW1;
                if i > 0 { hairline(ui, x, ry, w); }
                let sub = if d.problem != 0 { dv::problem_text(d.problem) } else {
                    let mut v: Vec<&str> = Vec::new();
                    if !d.provider.is_empty() { v.push(&d.provider); }
                    if !d.version.is_empty() { v.push(&d.version); }
                    if !d.date.is_empty() { v.push(&d.date); }
                    if v.is_empty() { "Стандартный драйвер Windows".into() } else { v.join(" · ") }
                };
                let right = if d.problem != 0 { 190.0 } else { 24.0 };
                ui.c.text_fit(F::Semi, 14.5, x + 20.0, ry + 23.0, w - 40.0 - right, p.ink, &d.name);
                ui.c.text_fit(F::Medium, 12.5, x + 20.0, ry + 41.0, w - 40.0 - right, if d.problem != 0 { p.danger } else { p.muted }, &sub);
                if d.problem != 0 && !d.hwid.is_empty() && button(ui, x + w - 190.0, ry + 10.0, 170.0, 34.0, "Найти в интернете", Btn::Outline) {
                    search = Some(dv::search_id(&d.hwid));
                }
            }
            if more {
                let ry = y + shown as f32 * ROW1;
                hairline(ui, x, ry, w);
                let hov = ui.hover(x, ry, w, ROW1);
                if hov { ui.cursor(Cursor::Hand); }
                ui.c.text(F::Bold, 13.5, x + 20.0, ry + 33.0, p.accent, &format!("Показать все ({})", items.len()));
                if ui.clicked(x, ry, w, ROW1) { self.dev_open.push(g); }
            }
            y += gh + 28.0;
        }
        if let Some(id) = search {
            shell_open(&crate::shell::search::web_url(&format!("{id} driver")), None, None, None);
        }
        y
    }

    // -------------------------------------------------------------- подстраницы

    pub(super) fn page_app(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32, name: &str) -> f32 {
        let p = ui.p;
        let Some(a) = self.apps.iter().find(|a| a.name == name).cloned() else { self.go_back = true; return y };
        y += self.title(ui, x, y, w, &a.name, &a.publisher);
        let folder = std::path::Path::new(&a.icon).parent().filter(|d| !a.icon.is_empty() && d.is_dir()).map(|d| d.to_string_lossy().to_string());
        let rows: Vec<(&str, String)> = [
            ("Версия", a.version.clone()),
            ("Издатель", a.publisher.clone()),
            ("Размер", if a.size_kb > 0 { fmt_size(a.size_kb * 1024) } else { String::new() }),
            ("Установлена", fmt_date(&a.date)),
            ("Папка", folder.clone().unwrap_or_default()),
        ].into_iter().filter(|r| !r.1.is_empty()).collect();
        y = group_title(ui, x, y, "Сведения");
        let kh = 46.0;
        group(ui, x, y, w, rows.len().max(1) as f32 * kh);
        // значок программы справа в группе
        let ic = if !a.icon.is_empty() && file_exists(&a.icon) { crate::shell::apps::IconSrc::Shell(a.icon.clone()) } else { crate::shell::apps::IconSrc::Glyph(Ic::Apps) };
        crate::shell::apps::draw_icon(ui.c, &mut self.ld, &ic, &a.name, x + w - 84.0, y + 18.0, 64.0, &p);
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = y + i as f32 * kh;
            if i > 0 { hairline(ui, x, ry, w - 110.0); }
            ui.c.text(F::Medium, 14.0, x + 20.0, ry + 28.0, p.muted, k);
            ui.c.text_fit(F::Semi, 14.5, x + 170.0, ry + 28.0, w - 300.0, p.ink, v);
        }
        y += rows.len().max(1) as f32 * kh + 28.0;
        y = group_title(ui, x, y, "Действия");
        let n = if folder.is_some() { 2.0 } else { 1.0 };
        group(ui, x, y, w, ROW * n);
        row_text(ui, x, y, w, ROW, "Удалить программу", "Запустится её собственный установщик", 150.0);
        if button(ui, x + w - 136.0, y + 15.0, 116.0, 38.0, "Удалить", Btn::Danger) { self.modal = Modal::Uninstall(a.clone()); }
        if let Some(f) = folder {
            hairline(ui, x, y + ROW, w);
            if link_row(ui, x, y + ROW, w, ROW, "Открыть папку программы", &f, false) { spawn_mimi(&["--files", &f]); }
        }
        y + ROW * n + 24.0
    }

    pub(super) fn page_wifi(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32, ssid: &str) -> f32 {
        let p = ui.p;
        let Some(nw) = self.wifi.iter().find(|n| n.ssid == ssid).cloned() else { self.go_back = true; return y };
        y += self.title(ui, x, y, w, &nw.ssid, if nw.connected { "Подключено" } else if !nw.profile.is_empty() { "Сохранённая сеть" } else { "Сеть рядом" });
        y = group_title(ui, x, y, "Сведения");
        let bars = match nw.signal { 0..=20 => 1, 21..=45 => 2, 46..=70 => 3, _ => 4 };
        let rows = [
            ("Сигнал", format!("{}%", nw.signal)),
            ("Защита", if nw.secured { "С паролем".to_string() } else { "Открытая сеть, без шифрования".to_string() }),
            ("Пароль", if nw.profile.is_empty() { "Не сохранён".to_string() } else { "Сохранён".to_string() }),
        ];
        let kh = 46.0;
        group(ui, x, y, w, rows.len() as f32 * kh);
        icon(ui.c, Ic::Wifi(bars), x + w - 60.0, y + 30.0, 40.0, if nw.connected { p.accent } else { p.muted });
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = y + i as f32 * kh;
            if i > 0 { hairline(ui, x, ry, w - 90.0); }
            ui.c.text(F::Medium, 14.0, x + 20.0, ry + 28.0, p.muted, k);
            ui.c.text_fit(F::Semi, 14.5, x + 170.0, ry + 28.0, w - 280.0, p.ink, v);
        }
        y += rows.len() as f32 * kh + 28.0;
        y = group_title(ui, x, y, "Подключение");
        let need_pw = !nw.connected && nw.secured && nw.profile.is_empty();
        let gh = if need_pw { 72.0 } else { ROW } + if !nw.profile.is_empty() { ROW } else { 0.0 };
        group(ui, x, y, w, gh);
        if nw.connected {
            row_text(ui, x, y, w, ROW, "Вы подключены к этой сети", "", 160.0);
            if button(ui, x + w - 140.0, y + 15.0, 120.0, 38.0, "Отключить", Btn::Outline) { net::wifi_disconnect(); self.wifi = net::wifi_list(); self.toast("Отключено."); }
        } else if need_pw {
            let r = edit(ui, 0x9A56, &mut self.pw, x + 20.0, y + 16.0, w - 190.0, 40.0, "Пароль сети", Some(Ic::Lock));
            if (button(ui, x + w - 150.0, y + 17.0, 130.0, 38.0, "Подключить", Btn::Primary) || r.submit) && !self.pw.text.is_empty() {
                self.net_msg = match net::wifi_connect(&nw, Some(&self.pw.text)) { Ok(()) => "Подключаюсь…".into(), Err(e) => e };
                let m = self.net_msg.clone();
                self.toast(m);
            }
        } else {
            row_text(ui, x, y, w, ROW, "Подключиться к сети", "", 160.0);
            if button(ui, x + w - 150.0, y + 15.0, 130.0, 38.0, "Подключить", Btn::Primary) {
                self.net_msg = match net::wifi_connect(&nw, None) { Ok(()) => "Подключаюсь…".into(), Err(e) => e };
                let m = self.net_msg.clone();
                self.toast(m);
            }
        }
        if !nw.profile.is_empty() {
            let ry = y + gh - ROW;
            hairline(ui, x, ry, w);
            row_text(ui, x, ry, w, ROW, "Забыть сеть", "Пароль удалится, сеть пропадёт из сохранённых", 140.0);
            if button(ui, x + w - 120.0, ry + 15.0, 100.0, 38.0, "Забыть", Btn::Danger) { net::wifi_forget(&nw.profile); self.wifi = net::wifi_list(); self.go_back = true; self.toast("Сеть забыта."); }
        }
        y + gh + 24.0
    }

    pub(super) fn page_adapter(&mut self, ui: &mut Ui, x: f32, mut y: f32, w: f32, name: &str) -> f32 {
        let p = ui.p;
        let Some(a) = self.adapters.iter().find(|a| a.name == name).cloned() else { self.go_back = true; return y };
        y += self.title(ui, x, y, w, &a.name, &a.desc);
        let rows = [
            ("Состояние", if a.up { if a.gateway { "В интернете".to_string() } else { "Подключено, без выхода в интернет".to_string() } } else { "Не подключено".to_string() }),
            ("Тип", if a.wifi { "Беспроводной".to_string() } else { "Проводной".to_string() }),
            ("IPv4-адрес", if a.ipv4.is_empty() { "—".to_string() } else { a.ipv4.clone() }),
            ("MAC-адрес", if a.mac.is_empty() { "—".to_string() } else { a.mac.clone() }),
            ("Скорость", if a.speed > 0 { format!("{} Мбит/с", a.speed / 1_000_000) } else { "—".to_string() }),
        ];
        y = group_title(ui, x, y, "Сведения");
        let kh = 46.0;
        group(ui, x, y, w, rows.len() as f32 * kh);
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = y + i as f32 * kh;
            if i > 0 { hairline(ui, x, ry, w); }
            ui.c.text(F::Medium, 14.0, x + 20.0, ry + 28.0, p.muted, k);
            ui.c.text_fit(F::Semi, 14.5, x + 170.0, ry + 28.0, w - 300.0, if i == 0 && a.up { p.ok } else { p.ink }, v);
            if (k.starts_with("IPv4") || k.starts_with("MAC")) && v != "—" && button(ui, x + w - 120.0, ry + 7.0, 100.0, 32.0, "Копировать", Btn::Ghost) {
                set_clipboard(v);
                self.toast("Скопировано.");
            }
        }
        y += rows.len() as f32 * kh + 28.0;
        y = group_title(ui, x, y, "Ещё");
        group(ui, x, y, w, ROW);
        if link_row(ui, x, y, w, ROW, "Свойства адаптера", "Адреса, DNS, протоколы", true) { shell_open("ncpa.cpl", None, None, None); }
        y + ROW + 24.0
    }
}
