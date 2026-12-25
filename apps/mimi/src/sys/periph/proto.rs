//! Разбор ответов о заряде: только байты, без устройств, поэтому всё проверяется тестами.
//!
//! Команды здесь исключительно «прочитать». Форматы — по открытым описаниям: HID++ 2.0 (Logitech),
//! отчёты Razer с командами класса 7, стандартные величины HID и три приёмника недорогих мышей,
//! клавиатур и наушников, где производители шлют процент обычным байтом.

/// откуда берётся энергия прямо сейчас
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Power { Battery, Charging, Full, /** приёмник о зарядке не говорит */ Unsaid }

/// уровень без процентов: так отвечают часть мышей Logitech и геймпады
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rough { Critical, Low, Mid, High }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Percent(u8),
    /// процент посчитан по напряжению батареи: он приблизительный
    About(u8),
    Rough(Rough),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reading { pub level: Option<Level>, pub power: Power }

#[derive(Clone, Copy, PartialEq, Debug, PartialOrd, Eq, Ord)]
pub enum Kind { Keyboard, Mouse, Headset, Gamepad, Other }

fn percent(v: u8) -> Option<Level> { (v <= 100).then_some(Level::Percent(v)) }

// ------------------------------------------------------------------ Bluetooth и стандартный HID

/// свойство Windows «заряд Bluetooth-устройства»: один байт
pub fn bt_percent(ty: u32, b: &[u8]) -> Option<u8> { (ty == 3 && b.len() == 1 && b[0] <= 100).then(|| b[0]) }

/// класс устройства Bluetooth: телефоны и компьютеры не показываем — это не периферия
pub fn bt_kind(cod: u32) -> Option<Kind> {
    match (cod >> 8) & 0x1F {
        1 | 2 => None,
        4 => Some(Kind::Headset),
        5 => Some(match ((cod >> 6) & 3, (cod >> 2) & 15) { (_, 1 | 2) => Kind::Gamepad, (1 | 3, _) => Kind::Keyboard, (2, _) => Kind::Mouse, _ => Kind::Other }),
        _ => Some(Kind::Other),
    }
}

/// величина заряда из отчёта HID в проценты. Ноль — не показание: им отвечают, когда заряд ещё неизвестен
pub fn hid_percent(v: u32, min: i32, max: i32) -> Option<u8> {
    let (v, lo, hi) = (v as i64, min as i64, max as i64);
    if hi <= lo || v <= lo || v > hi { return None; }
    Some((((v - lo) * 100 + (hi - lo) / 2) / (hi - lo)).clamp(1, 100) as u8)
}

// ------------------------------------------------------------------ Logitech HID++ 2.0

/// наша метка в запросах: по ней отличаем свои ответы от ответов программе Logitech
const SW: u8 = 0x0D;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Answer { Ok([u8; 16]), Err(u8), Silent }

pub fn hpp_req(dev: u8, feature: u8, func: u8, args: &[u8]) -> [u8; 20] {
    let mut r = [0u8; 20];
    r[0] = 0x11;
    r[1] = dev;
    r[2] = feature;
    r[3] = func << 4 | SW;
    for (d, s) in r[4..].iter_mut().zip(args) { *d = *s; }
    r
}

/// None — отчёт не про наш запрос: мышь сама рассказывает о себе или отвечает другой программе
pub fn hpp_match(req: &[u8; 20], r: &[u8]) -> Option<Answer> {
    if r.len() < 7 || !(r[0] == 0x10 || r[0] == 0x11) || (r[1] != req[1] && r[1] != req[1] ^ 0xFF) { return None; }
    if (r[2] == 0x8F || r[2] == 0xFF) && r[3] == req[2] && r[4] == req[3] { return Some(Answer::Err(r[5])); }
    if r[2] != req[2] || r[3] != req[3] { return None; }
    let mut out = [0u8; 16];
    for (d, s) in out.iter_mut().zip(&r[4..]) { *d = *s; }
    Some(Answer::Ok(out))
}

type Ask<'a> = &'a mut dyn FnMut(&[u8; 20]) -> Answer;

fn call(ask: Ask, dev: u8, feature: u8, func: u8, args: &[u8]) -> Option<[u8; 16]> {
    match ask(&hpp_req(dev, feature, func, args)) { Answer::Ok(r) => Some(r), _ => None }
}

/// кто по этому номеру: устройство HID++ 2.0 (Ok), приёмник или спящее устройство (Err), никого (Silent)
pub fn hpp_ping(ask: Ask, dev: u8) -> Answer {
    match ask(&hpp_req(dev, 0, 1, &[0, 0, 0x5A])) { Answer::Ok(r) if r[0] < 2 || r[2] != 0x5A => Answer::Err(0), a => a }
}

fn feature(ask: Ask, dev: u8, id: u16) -> Option<u8> { call(ask, dev, 0, 0, &id.to_be_bytes()).map(|r| r[0]).filter(|&i| i != 0) }

/// каким способом устройство рассказывает о заряде; номер функции у каждой модели свой
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Gauge { how: u16, index: u8, exact: bool }

/// от точного способа к грубому
pub fn hpp_gauge(ask: Ask, dev: u8) -> Option<Gauge> {
    for how in [0x1004u16, 0x1001, 0x1F20, 0x1000] {
        let Some(index) = feature(ask, dev, how) else { continue };
        let exact = match how {
            0x1004 => call(ask, dev, index, 0, &[])?[1] & 2 != 0,
            // меньше десяти делений — это уровни, а не проценты
            0x1000 => { let r = call(ask, dev, index, 1, &[])?; r[0] >= 10 && r[1] & 2 != 0 }
            _ => false,
        };
        return Some(Gauge { how, index, exact });
    }
    None
}

pub fn hpp_battery(ask: Ask, dev: u8, g: Gauge) -> Option<Reading> {
    let r = call(ask, dev, g.index, if g.how == 0x1004 { 1 } else { 0 }, &[])?;
    let mv = u16::from_be_bytes([r[0], r[1]]);
    Some(match g.how {
        0x1004 => Reading {
            level: if g.exact { percent(r[0]) } else { [(8, Rough::High), (4, Rough::Mid), (2, Rough::Low), (1, Rough::Critical)].iter().find(|b| r[1] & b.0 != 0).map(|b| Level::Rough(b.1)) },
            power: match r[2] { 1 | 2 => Power::Charging, 3 => Power::Full, _ => Power::Battery },
        },
        0x1001 => {
            let power = match (r[2] & 0x80 != 0, r[2] & 7) { (true, 0) => Power::Charging, (true, 1) => Power::Full, _ => Power::Battery };
            Reading { level: volts(mv), power }
        }
        0x1F20 => Reading { level: volts(mv), power: match r[2] { 1 => Power::Battery, 3 => Power::Charging, 7 => Power::Full, _ => return None } },
        _ => {
            let power = match r[2] { 1 | 2 | 4 => Power::Charging, 3 => Power::Full, _ => Power::Battery };
            let level = match r[0] {
                // во время зарядки часть мышей вместо уровня шлёт ноль
                0 => None,
                v if g.exact => percent(v),
                v => Some(Level::Rough(if v < 11 { Rough::Critical } else if v < 30 { Rough::Low } else if v < 81 { Rough::Mid } else { Rough::High })),
            };
            Reading { level, power }
        }
    })
}

/// обычная кривая разряда литиевой банки: напряжение в милливольтах → процент
fn volts(mv: u16) -> Option<Level> {
    const CURVE: [(u16, u8); 12] = [(4180, 100), (4070, 90), (3990, 80), (3920, 70), (3860, 60), (3810, 50), (3780, 40), (3755, 30), (3720, 20), (3670, 10), (3600, 4), (3500, 1)];
    if !(3000..5000).contains(&mv) { return None; }
    if mv >= CURVE[0].0 { return Some(Level::About(100)); }
    for w in CURVE.windows(2) {
        let ((a, pa), (b, pb)) = (w[0], w[1]);
        if mv >= b { return Some(Level::About((pb as f32 + (pa - pb) as f32 * (mv - b) as f32 / (a - b) as f32).round() as u8)); }
    }
    Some(Level::About(1))
}

/// название и вид устройства
pub fn hpp_name(ask: Ask, dev: u8) -> Option<(String, Kind)> {
    let f = feature(ask, dev, 0x0005)?;
    let len = call(ask, dev, f, 0, &[])?[0].min(48) as usize;
    let mut b: Vec<u8> = Vec::new();
    while b.len() < len {
        let part = call(ask, dev, f, 1, &[b.len() as u8])?;
        b.extend(&part[..(len - b.len()).min(16)]);
    }
    let kind = match call(ask, dev, f, 2, &[]).map(|r| r[0]) { Some(0 | 2) => Kind::Keyboard, Some(3 | 4 | 5) => Kind::Mouse, Some(8) => Kind::Headset, Some(11 | 12) => Kind::Gamepad, _ => Kind::Other };
    let name: String = String::from_utf8_lossy(&b).chars().filter(|c| !c.is_control()).collect();
    Some((name.trim().to_string(), kind))
}

// ------------------------------------------------------------------ Razer

/// отчёт из 90 байт, перед ним номер отчёта 0. Команды 0x80 (заряд) и 0x84 (зарядка): старший бит — «прочитать»
pub fn razer_req(tid: u8, cmd: u8) -> [u8; 91] {
    let mut r = [0u8; 91];
    r[2] = tid;
    r[6] = 2;
    r[7] = 7;
    r[8] = cmd;
    r[89] = r[3..89].iter().fold(0, |a, b| a ^ b);
    r
}

/// Some(None) — мышь ещё думает, спросить снова
pub fn razer_reply(cmd: u8, r: &[u8]) -> Option<Option<u8>> {
    if r.len() < 91 || r[7] != 7 || r[8] != cmd { return None; }
    match r[1] { 2 => Some(Some(r[10])), 0 | 1 => Some(None), _ => None }
}

// ------------------------------------------------------------------ приёмники других фирм

/// мыши ATK и VXE: команда 07 — процент, 0F — стоит ли на зарядке
pub fn atk_req(cmd: u8) -> [u8; 64] {
    let mut r = [0u8; 64];
    r[0] = 0x08;
    r[2..8].copy_from_slice(&[0x72, 2, 0, 1, cmd, 1]);
    r[1] = r[2..].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    r
}

pub fn atk_reply(cmd: u8, r: &[u8]) -> Option<Result<u8, ()>> {
    if r.len() < 8 || r[0] != 0x08 || r[1] != 0x72 || r[5] != cmd { return None; }
    Some(if r[2] == 0xFF { Err(()) } else { Ok(r[7]) })
}

/// наушники MCHOSE первого поколения; Err — выключены
pub fn blk_reply(r: &[u8]) -> Option<Result<Reading, ()>> {
    if r.len() < 4 || r[0] != 0x55 { return None; }
    if r[1] == 0x0A || (r[1] == 0x65 && r[3] == 26) { return Some(Err(())); }
    if r[1] != 0x65 || r[2] > 100 { return None; }
    let power = match r[3] { 2 => Power::Battery, 0 if r[2] > 0 => Power::Battery, 3 => Power::Charging, 4 => Power::Full, _ => return None };
    Some(Ok(Reading { level: percent(r[2]), power }))
}

/// клавиатуры на приёмнике SONiX: номер отчёта 0 и 32 байта, последний — сумма
pub fn sonix_req() -> [u8; 33] {
    let mut r = [0u8; 33];
    r[1] = 0x20;
    r[2] = 0x01;
    r[32] = 0x21;
    r
}

/// стоит ли клавиатура на зарядке, этот приёмник не говорит
pub fn sonix_reply(r: &[u8]) -> Option<u8> { (r.len() >= 5 && r[..4] == [0, 0x20, 0x01, 0] && (1..=100).contains(&r[4])).then(|| r[4]) }

#[cfg(test)]
mod tests {
    use super::*;

    /// устройство HID++ из таблицы: (номер функции, вызов) → ответ
    fn fake(features: &'static [(u16, u8)], data: &'static [(u8, u8, &'static [u8])]) -> impl FnMut(&[u8; 20]) -> Answer {
        move |q| {
            let mut out = [0u8; 16];
            let func = q[3] >> 4;
            if q[2] == 0 && func == 0 {
                out[0] = features.iter().find(|f| f.0 == u16::from_be_bytes([q[4], q[5]])).map(|f| f.1).unwrap_or(0);
                return Answer::Ok(out);
            }
            let Some(d) = data.iter().find(|d| d.0 == q[2] && d.1 == func) else { return Answer::Err(7) };
            let from = if d.2.len() > 16 { q[4] as usize } else { 0 };
            for (o, s) in out.iter_mut().zip(&d.2[from..]) { *o = *s; }
            Answer::Ok(out)
        }
    }

    #[test]
    fn hpp_frames() {
        let q = hpp_req(1, 6, 1, &[9]);
        assert_eq!(q[..6], [0x11, 1, 6, 0x1D, 9, 0]);
        let mut a = [0u8; 20];
        a[..7].copy_from_slice(&[0x11, 1, 6, 0x1D, 55, 4, 0]);
        assert!(matches!(hpp_match(&q, &a), Some(Answer::Ok(r)) if r[0] == 55));
        // чужая метка, другое устройство, обрывок
        a[3] = 0x1A;
        assert_eq!(hpp_match(&q, &a), None);
        a[3] = 0x1D; a[1] = 2;
        assert_eq!(hpp_match(&q, &a), None);
        assert_eq!(hpp_match(&q, &[0x11, 1, 6]), None);
        // мышь спит: приёмник отвечает сам; ошибка второй версии протокола
        assert_eq!(hpp_match(&q, &[0x10, 1, 0x8F, 6, 0x1D, 9, 0]), Some(Answer::Err(9)));
        assert_eq!(hpp_match(&q, &[0x11, 1, 0xFF, 6, 0x1D, 6, 0]), Some(Answer::Err(6)));
        // приёмник старого протокола на «ты здесь?» отвечает ошибкой, новое устройство — версией
        assert_eq!(hpp_ping(&mut |_| Answer::Err(1), 0xFF), Answer::Err(1));
        assert!(matches!(hpp_ping(&mut |_| { let mut r = [0; 16]; r[0] = 4; r[2] = 0x5A; Answer::Ok(r) }, 0xFF), Answer::Ok(_)));
    }

    fn read(mut f: impl FnMut(&[u8; 20]) -> Answer) -> Option<Reading> { let g = hpp_gauge(&mut f, 1)?; hpp_battery(&mut f, 1, g) }

    #[test]
    fn hpp_ways() {
        let r = |level, power| Some(Reading { level: Some(level), power });
        // единый способ с процентами
        assert_eq!(read(fake(&[(0x1004, 8)], &[(8, 0, &[15, 3]), (8, 1, &[73, 4, 0, 0])])), r(Level::Percent(73), Power::Battery));
        assert_eq!(read(fake(&[(0x1004, 8)], &[(8, 0, &[15, 3]), (8, 1, &[73, 4, 1, 1])])), r(Level::Percent(73), Power::Charging));
        // он же, но только уровни
        assert_eq!(read(fake(&[(0x1004, 8)], &[(8, 0, &[15, 1]), (8, 1, &[0, 2, 0, 0])])), r(Level::Rough(Rough::Low), Power::Battery));
        // напряжение: 3900 мВ
        assert_eq!(read(fake(&[(0x1001, 6)], &[(6, 0, &[0x0F, 0x3C, 0])])), r(Level::About(67), Power::Battery));
        assert_eq!(read(fake(&[(0x1001, 6)], &[(6, 0, &[0x10, 0x68, 0x81])])), r(Level::About(100), Power::Full));
        // старые мыши: четыре уровня вместо процентов
        assert_eq!(read(fake(&[(0x1000, 5)], &[(5, 1, &[4, 0]), (5, 0, &[50, 20, 0])])), r(Level::Rough(Rough::Mid), Power::Battery));
        assert_eq!(read(fake(&[(0x1000, 5)], &[(5, 1, &[100, 2]), (5, 0, &[50, 49, 0])])), r(Level::Percent(50), Power::Battery));
        assert_eq!(read(fake(&[(0x1000, 5)], &[(5, 1, &[4, 0]), (5, 0, &[0, 0, 1])])), Some(Reading { level: None, power: Power::Charging }));
        // способа узнать заряд нет
        assert_eq!(read(fake(&[], &[])), None);
    }

    #[test]
    fn hpp_names() {
        let mut f = fake(&[(5, 3)], &[(3, 0, &[21]), (3, 1, b"G502 LIGHTSPEED Mouse"), (3, 2, &[3])]);
        assert_eq!(hpp_name(&mut f, 1), Some(("G502 LIGHTSPEED Mouse".into(), Kind::Mouse)));
    }

    #[test]
    fn voltage_goes_down() {
        let mut last = 101;
        for mv in (3400..4300).rev() { let Some(Level::About(v)) = volts(mv) else { panic!() }; assert!(v <= last && v >= 1); last = v; }
        assert_eq!(volts(0), None);
        assert_eq!(volts(9000), None);
    }

    #[test]
    fn windows_and_hid() {
        assert_eq!(bt_percent(3, &[80]), Some(80));
        assert_eq!(bt_percent(3, &[200]), None);
        assert_eq!(bt_percent(7, &[80, 0, 0, 0]), None);
        assert_eq!(bt_percent(3, &[]), None);
        assert_eq!(bt_kind(0x240404), Some(Kind::Headset));
        assert_eq!(bt_kind(0x002540), Some(Kind::Keyboard));
        assert_eq!(bt_kind(0x002580), Some(Kind::Mouse));
        assert_eq!(bt_kind(0x002508), Some(Kind::Gamepad));
        assert_eq!(bt_kind(0x5A020C), None); // телефон
        assert_eq!(hid_percent(128, 0, 255), Some(50));
        assert_eq!(hid_percent(77, 0, 100), Some(77));
        assert_eq!(hid_percent(0, 0, 100), None);
        assert_eq!(hid_percent(5, 0, 0), None);
        assert_eq!(hid_percent(101, 0, 100), None);
    }

    #[test]
    fn razer() {
        let q = razer_req(0x1F, 0x80);
        assert_eq!((q[2], q[6], q[7], q[8], q[89]), (0x1F, 2, 7, 0x80, 2 ^ 7 ^ 0x80));
        let mut a = q;
        a[1] = 2; a[10] = 191;
        assert_eq!(razer_reply(0x80, &a), Some(Some(191)));
        a[1] = 1;
        assert_eq!(razer_reply(0x80, &a), Some(None));
        a[1] = 4; // мышь выключена
        assert_eq!(razer_reply(0x80, &a), None);
        assert_eq!(razer_reply(0x84, &a), None);
        assert_eq!(razer_reply(0x80, &a[..40]), None);
    }

    #[test]
    fn other_receivers() {
        assert_eq!(atk_req(7)[..9], [0x08, 0x7D, 0x72, 2, 0, 1, 7, 1, 0]);
        assert_eq!(atk_reply(7, &[8, 0x72, 0, 1, 0, 7, 1, 64, 0]), Some(Ok(64)));
        assert_eq!(atk_reply(7, &[8, 0x72, 0xFF, 1, 0, 7, 1, 0]), Some(Err(())));
        assert_eq!(atk_reply(7, &[8, 0x72, 0, 1, 0, 15, 1, 1]), None);
        let r = |v, power| Some(Ok(Reading { level: Some(Level::Percent(v)), power }));
        assert_eq!(blk_reply(&[0x55, 0x65, 40, 2]), r(40, Power::Battery));
        assert_eq!(blk_reply(&[0x55, 0x65, 40, 0]), r(40, Power::Battery));
        assert_eq!(blk_reply(&[0x55, 0x65, 40, 3]), r(40, Power::Charging));
        assert_eq!(blk_reply(&[0x55, 0x65, 0, 26]), Some(Err(())));
        assert_eq!(blk_reply(&[0x55, 0x0A]), None);
        assert_eq!(blk_reply(&[0x55, 0x0A, 0, 0]), Some(Err(())));
        assert_eq!(blk_reply(&[0x55, 0x65, 120, 2]), None);
        assert_eq!(sonix_req().iter().take(32).map(|b| *b as u32).sum::<u32>(), sonix_req()[32] as u32);
        assert_eq!(sonix_reply(&[0, 0x20, 1, 0, 88]), Some(88));
        assert_eq!(sonix_reply(&[0, 0x20, 1, 0, 0]), None);
        assert_eq!(sonix_reply(&[0, 0x55, 1, 0, 88]), None);
    }
}
