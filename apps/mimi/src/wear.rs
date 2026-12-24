//! Наряды Mimi. Рисуются прямо на её картинке до того, как та начинает двигаться: поэтому бантик качается вместе с головой.

use crate::puppet::{self, Kind};
use tiny_skia::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wear { Bow, Flower, Star, Heart, Crown, Scarf, Beret, Phones, Party, Santa, Witch, Wreath, Straw, Leaves }

/// season — с какого дня по какой (месяц, день) вещь надевают без уровня: и сама по себе, и в режиме «По сезону»
pub struct Item { pub wear: Wear, pub id: &'static str, pub name: &'static str, pub level: u32, pub season: Option<((u32, u32), (u32, u32))> }

const fn it(wear: Wear, id: &'static str, name: &'static str, level: u32) -> Item { Item { wear, id, name, level, season: None } }
const fn se(wear: Wear, id: &'static str, name: &'static str, level: u32, a: (u32, u32), b: (u32, u32)) -> Item { Item { wear, id, name, level, season: Some((a, b)) } }

/// праздничные вещи — раньше обычных сезонных: в режиме «По сезону» берётся первая подходящая
pub const ALL: [Item; 14] = [
    it(Wear::Bow, "bow", "Бантик", 2),
    it(Wear::Flower, "flower", "Ромашка", 3),
    it(Wear::Beret, "beret", "Берет", 4),
    it(Wear::Star, "star", "Звёздочка", 5),
    it(Wear::Phones, "phones", "Наушники", 6),
    it(Wear::Heart, "heart", "Сердечко", 7),
    it(Wear::Party, "party", "Праздничный колпак", 8),
    it(Wear::Crown, "crown", "Корона", 10),
    se(Wear::Santa, "santa", "Новогодний колпак", 12, (12, 15), (1, 14)),
    se(Wear::Witch, "witch", "Шляпа ведьмы", 12, (10, 20), (11, 2)),
    se(Wear::Scarf, "scarf", "Тёплый шарф", 9, (12, 1), (2, 29)),
    se(Wear::Wreath, "wreath", "Венок из цветов", 9, (3, 1), (5, 31)),
    se(Wear::Straw, "straw", "Соломенная шляпа", 9, (6, 1), (8, 31)),
    se(Wear::Leaves, "leaves", "Венок из листьев", 9, (9, 1), (11, 30)),
];

/// значение настройки, при котором наряд меняется сам
pub const SEASON: &str = "season";

fn within(d: (u32, u32), s: ((u32, u32), (u32, u32))) -> bool { if s.0 <= s.1 { d >= s.0 && d <= s.1 } else { d >= s.0 || d <= s.1 } }

/// (месяц, день) сегодня
fn today() -> (u32, u32) { let t = crate::util::local_time(); (t.wMonth as u32, t.wDay as u32) }

fn seasonal(d: (u32, u32)) -> Option<Wear> { ALL.iter().find(|i| i.season.is_some_and(|s| within(d, s))).map(|i| i.wear) }

impl Item {
    /// сейчас её сезон: уровень не нужен
    pub fn in_season(&self) -> bool { self.season.is_some_and(|s| within(today(), s)) }
    pub fn open(&self, level: u32) -> bool { level >= self.level || self.in_season() }
}

/// что надето сейчас; None — ничего
pub fn current() -> Option<Wear> {
    let s = crate::util::setting("PetWear")?;
    if s == SEASON { return seasonal(today()); }
    // сезон прошёл, а до уровня ещё далеко: наряд снова ждёт в гардеробе
    ALL.iter().find(|i| i.id == s).filter(|i| i.season.is_none() || i.open(crate::sys::diary::level(crate::sys::diary::xp()).0)).map(|i| i.wear)
}

fn fill(pm: &mut Pixmap, p: &Path, t: Transform, c: (u8, u8, u8)) {
    let mut a = Paint { anti_alias: true, ..Default::default() };
    a.set_color_rgba8(c.0, c.1, c.2, 255);
    pm.fill_path(p, &a, FillRule::Winding, t, None);
}
fn both(pm: &mut Pixmap, p: &Path, t: Transform, c: (u8, u8, u8), w: f32) {
    fill(pm, p, t, c);
    let mut a = Paint { anti_alias: true, ..Default::default() };
    a.set_color_rgba8(44, 24, 26, 255);
    pm.stroke_path(p, &a, &Stroke { width: w, line_join: LineJoin::Round, ..Default::default() }, t, None);
}
fn poly(v: &[(f32, f32)]) -> Path { let mut b = PathBuilder::new(); for (i, p) in v.iter().enumerate() { if i == 0 { b.move_to(p.0, p.1) } else { b.line_to(p.0, p.1) } } b.close(); b.finish().unwrap() }

/// Шапки и шарф не помещаются в рисунок: они ложатся поверх него отдельным слоем и едут за головой
pub fn top(w: Wear) -> Option<puppet::Top> {
    let neck = w == Wear::Scarf;
    matches!(w, Wear::Scarf | Wear::Beret | Wear::Phones | Wear::Party | Wear::Santa | Wear::Witch | Wear::Wreath | Wear::Straw | Wear::Leaves)
        .then(|| puppet::Top { neck, id: ALL.iter().position(|i| i.wear == w).unwrap_or(0) as u8, draw: over })
}

/// на сколько вещь выше макушки, в долях роста: на столько поднимается облачко с репликой
pub fn above(w: Option<Wear>) -> f32 { match w { Some(Wear::Santa | Wear::Party) => 0.13, Some(Wear::Witch) => 0.17, Some(Wear::Straw | Wear::Beret) => 0.05, _ => 0.0 } }

/// Mimi в наряде для страницы с нарядами; сверху запас под шапку
pub fn picture(kind: Kind, png: &[u8], w: Option<Wear>) -> Option<Pixmap> {
    let mut art = Pixmap::decode_png(png).ok()?;
    if let Some(w) = w { dress(&mut art, kind, w); }
    let k = art.height() as f32 / 500.0;
    let pad = (110.0 * k).ceil();
    let mut p = puppet::Puppet::from_pixmap(kind, art);
    p.top = w.and_then(top);
    let mut out = Pixmap::new((p.size().0 * k).ceil() as u32, (500.0 * k + pad) as u32)?;
    p.draw(&mut out, Transform::from_translate(0.0, pad).pre_scale(k, k), &Default::default(), 1.0, None);
    Some(out)
}

fn curve(f: impl FnOnce(&mut PathBuilder)) -> Option<Path> { let mut b = PathBuilder::new(); f(&mut b); b.finish() }
fn ink(pm: &mut Pixmap, p: Option<Path>, t: Transform, c: (u8, u8, u8), w: f32) {
    let Some(p) = p else { return };
    let mut a = Paint { anti_alias: true, ..Default::default() };
    a.set_color_rgba8(c.0, c.1, c.2, 255);
    pm.stroke_path(&p, &a, &Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, t, None);
}
fn oval(x: f32, y: f32, rx: f32, ry: f32) -> Option<Path> { PathBuilder::from_oval(Rect::from_xywh(x - rx, y - ry, rx * 2.0, ry * 2.0)?) }
fn puff(pm: &mut Pixmap, t: Transform, v: &[(f32, f32, f32)], c: (u8, u8, u8), l: f32) {
    for (d, c) in [(l / 2.0, DARK), (-l / 2.0, c)] { for &(x, y, r) in v { if let Some(p) = PathBuilder::from_circle(x, y, r + d) { fill(pm, &p, t, c); } } }
}

const DARK: (u8, u8, u8) = (44, 24, 26);

fn over(pm: &mut Pixmap, t: Transform, id: u8) {
    let Some(it) = ALL.get(id as usize) else { return };
    let l = 0.075;
    match it.wear {
        Wear::Santa => {
            if let Some(p) = curve(|b| {
                b.move_to(-0.74, 0.02);
                b.cubic_to(-0.72, -0.75, -0.28, -1.28, 0.22, -1.22);
                b.cubic_to(0.72, -1.16, 1.02, -0.86, 1.14, -0.46);
                b.cubic_to(0.98, -0.62, 0.80, -0.68, 0.62, -0.62);
                b.cubic_to(0.74, -0.42, 0.76, -0.2, 0.74, 0.02);
                b.close();
            }) { both(pm, &p, t, (214, 62, 74), l); }
            ink(pm, curve(|b| { b.move_to(0.62, -0.62); b.quad_to(0.48, -0.78, 0.26, -0.8); }), t, DARK, l * 0.8);
            puff(pm, t, &[(1.14, -0.38, 0.2)], (255, 250, 246), l);
            puff(pm, t, &[(-0.76, 0.02, 0.18), (-0.5, 0.08, 0.2), (-0.2, 0.11, 0.21), (0.12, 0.12, 0.21), (0.44, 0.09, 0.2), (0.74, 0.03, 0.18)], (255, 250, 246), l);
        }
        Wear::Witch => {
            if let Some(p) = oval(0.0, 0.04, 1.32, 0.27) { both(pm, &p, t, (74, 56, 104), l); }
            if let Some(p) = curve(|b| {
                b.move_to(-0.7, 0.0);
                b.cubic_to(-0.5, -0.7, -0.3, -1.1, -0.06, -1.42);
                b.cubic_to(0.2, -1.72, 0.52, -1.66, 0.82, -1.44);
                b.cubic_to(0.56, -1.42, 0.4, -1.3, 0.38, -1.12);
                b.cubic_to(0.5, -0.8, 0.62, -0.4, 0.7, 0.0);
                b.cubic_to(0.4, 0.16, -0.4, 0.16, -0.7, 0.0);
                b.close();
            }) { both(pm, &p, t, (92, 70, 128), l); }
            if let Some(p) = curve(|b| { b.move_to(-0.7, 0.0); b.line_to(-0.6, -0.27); b.cubic_to(-0.3, -0.13, 0.3, -0.13, 0.62, -0.27); b.line_to(0.7, 0.0); b.cubic_to(0.4, 0.16, -0.4, 0.16, -0.7, 0.0); b.close(); }) { both(pm, &p, t, (240, 140, 60), l); }
            ink(pm, curve(|b| { b.move_to(-0.13, -0.13); b.line_to(0.13, -0.13); b.line_to(0.13, 0.07); b.line_to(-0.13, 0.07); b.close(); }), t, (255, 214, 96), 0.08);
        }
        Wear::Party => {
            if let Some(p) = curve(|b| { b.move_to(-0.52, 0.02); b.line_to(0.06, -1.34); b.line_to(0.56, 0.02); b.quad_to(0.0, 0.2, -0.52, 0.02); b.close(); }) {
                both(pm, &p, t, (96, 176, 226), l);
                for (a, b, c) in [(0.26f32, 0.44f32, (250, 196, 72)), (0.62, 0.78, (240, 96, 140))] {
                    let e = |k: f32, s: f32| if s < 0.0 { (-0.52 + 0.58 * k, 0.02 - 1.36 * k) } else { (0.56 - 0.5 * k, 0.02 - 1.36 * k) };
                    let v = [e(a, -1.0), e(b, -1.0), e(b, 1.0), e(a, 1.0)];
                    if let Some(q) = curve(|p| { p.move_to(v[0].0, v[0].1); p.line_to(v[1].0, v[1].1); p.quad_to(0.03, v[1].1 + 0.1, v[2].0, v[2].1); p.line_to(v[3].0, v[3].1); p.quad_to(0.03, v[0].1 + 0.14, v[0].0, v[0].1); p.close(); }) { fill(pm, &q, t, c); }
                }
                ink(pm, Some(p), t, DARK, l);
            }
            puff(pm, t, &[(-0.06, -1.38, 0.13), (0.16, -1.4, 0.13), (0.05, -1.5, 0.13)], (255, 214, 96), l);
        }
        Wear::Beret => {
            ink(pm, curve(|b| { b.move_to(-0.12, -0.6); b.quad_to(-0.14, -0.74, -0.04, -0.82); }), t, DARK, 0.17);
            if let Some(p) = curve(|b| {
                b.move_to(-0.66, 0.1);
                b.cubic_to(-1.24, 0.06, -1.3, -0.36, -0.76, -0.54);
                b.cubic_to(-0.2, -0.74, 0.66, -0.62, 0.86, -0.22);
                b.cubic_to(0.94, -0.02, 0.8, 0.08, 0.62, 0.08);
                b.cubic_to(0.2, 0.2, -0.3, 0.2, -0.66, 0.1);
                b.close();
            }) { both(pm, &p, t, (206, 70, 92), l); }
            ink(pm, curve(|b| { b.move_to(-0.64, 0.06); b.cubic_to(-0.3, -0.06, 0.3, -0.06, 0.62, 0.04); }), t, DARK, l * 0.8);
        }
        Wear::Phones => {
            let arc = || curve(|b| { b.move_to(-1.42, 0.62); b.cubic_to(-1.36, -0.72, 1.36, -0.72, 1.42, 0.62); });
            ink(pm, arc(), t, DARK, 0.3);
            ink(pm, arc(), t, (240, 96, 140), 0.17);
            for s in [-1.0f32, 1.0] {
                if let Some(p) = oval(s * 1.4, 0.86, 0.27, 0.42) { both(pm, &p, t, (255, 150, 182), l); }
                if let Some(p) = oval(s * 1.47, 0.86, 0.14, 0.26) { fill(pm, &p, t, (240, 96, 140)); }
            }
        }
        Wear::Straw => {
            if let Some(p) = oval(0.0, 0.02, 1.5, 0.3) { both(pm, &p, t, (238, 200, 122), l); }
            if let Some(p) = curve(|b| { b.move_to(-0.76, 0.0); b.cubic_to(-0.8, -0.78, -0.4, -0.92, 0.0, -0.92); b.cubic_to(0.4, -0.92, 0.8, -0.78, 0.76, 0.0); b.cubic_to(0.4, 0.16, -0.4, 0.16, -0.76, 0.0); b.close(); }) { both(pm, &p, t, (246, 214, 142), l); }
            if let Some(p) = curve(|b| { b.move_to(-0.76, 0.0); b.line_to(-0.76, -0.27); b.cubic_to(-0.4, -0.12, 0.4, -0.12, 0.76, -0.27); b.line_to(0.76, 0.0); b.cubic_to(0.4, 0.16, -0.4, 0.16, -0.76, 0.0); b.close(); }) { both(pm, &p, t, (224, 84, 96), l); }
            for (x, y) in [(-1.12, 0.05), (1.1, 0.04), (-0.4, -0.6), (0.24, -0.7), (0.46, -0.42)] { ink(pm, curve(|b| { b.move_to(x - 0.11, y); b.line_to(x + 0.11, y + 0.02); }), t, (206, 160, 84), 0.05); }
        }
        Wear::Wreath | Wear::Leaves => {
            let bloom = it.wear == Wear::Wreath;
            let at = |k: f32| { let x = -1.0 + 2.0 * k; (x * 1.02, 0.2 - 0.34 * (1.0 - x * x)) };
            ink(pm, curve(|b| { b.move_to(-1.02, 0.2); b.quad_to(0.0, -0.48, 1.02, 0.2); }), t, DARK, 0.2);
            ink(pm, curve(|b| { b.move_to(-1.02, 0.2); b.quad_to(0.0, -0.48, 1.02, 0.2); }), t, if bloom { (96, 156, 90) } else { (128, 88, 56) }, 0.1);
            let leaf = |pm: &mut Pixmap, k: f32, deg: f32, s: f32, c| {
                let (x, y) = at(k);
                let q = t.pre_concat(Transform::from_translate(x, y)).pre_concat(Transform::from_rotate(deg)).pre_scale(s, s);
                if let Some(p) = curve(|b| { b.move_to(0.0, 0.1); b.cubic_to(-0.3, -0.1, -0.22, -0.42, 0.0, -0.62); b.cubic_to(0.22, -0.42, 0.3, -0.1, 0.0, 0.1); b.close(); }) { both(pm, &p, q, c, l * 0.9); }
                ink(pm, curve(|b| { b.move_to(0.0, 0.0); b.line_to(0.0, -0.36); }), q, DARK, l * 0.5);
            };
            if bloom {
                for (i, k) in [0.1f32, 0.36, 0.64, 0.9].into_iter().enumerate() { leaf(pm, k, if i % 2 == 0 { -38.0 } else { 38.0 }, 0.62, (120, 186, 108)); }
                for (k, r, c) in [(0.0f32, 0.17f32, (250, 196, 72)), (0.22, 0.2, (255, 250, 244)), (0.5, 0.24, (240, 120, 156)), (0.78, 0.2, (170, 150, 230)), (1.0, 0.17, (250, 196, 72))] {
                    let (x, y) = at(k);
                    let v: Vec<_> = (0..5).map(|i| { let a = i as f32 * std::f32::consts::TAU / 5.0 - 1.57; (x + a.cos() * r * 0.85, y + a.sin() * r * 0.85, r * 0.62) }).collect();
                    puff(pm, t, &v, c, l * 0.9);
                    if let Some(p) = PathBuilder::from_circle(x, y, r * 0.42) { fill(pm, &p, t, if c.0 == 250 { (206, 110, 60) } else { (250, 196, 72) }); }
                }
            } else {
                for (i, (k, c)) in [(0.02f32, (214, 92, 52)), (0.2, (236, 160, 60)), (0.36, (190, 62, 56)), (0.5, (240, 180, 76)), (0.65, (214, 92, 52)), (0.81, (236, 160, 60)), (0.98, (190, 62, 56))].into_iter().enumerate() {
                    leaf(pm, k, (k - 0.5) * 90.0 + if i % 2 == 0 { -16.0 } else { 16.0 }, 0.78, c);
                }
                puff(pm, t, &[(-0.3, 0.0, 0.09), (-0.17, 0.04, 0.09), (0.33, 0.0, 0.09)], (206, 48, 58), l * 0.8);
            }
        }
        Wear::Scarf => {
            let (c, d) = ((206, 78, 88), (250, 236, 220));
            // свисающий конец — под петлёй
            if let Some(p) = curve(|b| { b.move_to(0.34, 0.1); b.line_to(0.86, 0.06); b.cubic_to(0.9, 0.7, 0.98, 1.1, 1.0, 1.44); b.line_to(0.42, 1.5); b.cubic_to(0.44, 1.0, 0.4, 0.5, 0.34, 0.1); b.close(); }) { both(pm, &p, t, c, l); }
            for y in [0.86f32, 1.14] { ink(pm, curve(|b| { b.move_to(0.48, y + 0.02); b.line_to(0.88, y - 0.02); }), t, d, 0.12); }
            for x in [0.5f32, 0.7, 0.9] { ink(pm, curve(|b| { b.move_to(x, 1.5); b.line_to(x + 0.02, 1.64); }), t, c, 0.09); }
            if let Some(p) = curve(|b| {
                b.move_to(-1.08, -0.18);
                b.cubic_to(-0.6, 0.1, 0.6, 0.1, 1.08, -0.2);
                b.cubic_to(1.34, 0.02, 1.24, 0.36, 0.9, 0.46);
                b.cubic_to(0.4, 0.62, -0.4, 0.62, -0.9, 0.46);
                b.cubic_to(-1.24, 0.34, -1.32, 0.02, -1.08, -0.18);
                b.close();
            }) { both(pm, &p, t, c, l); }
            for (x, k) in [(-0.62f32, -0.1f32), (0.0, 0.0), (0.62, 0.1)] { ink(pm, curve(|b| { b.move_to(x, 0.12 - x.abs() * 0.08); b.line_to(x + k, 0.46 - x.abs() * 0.08); }), t, d, 0.13); }
        }
        _ => {}
    }
}

/// приколоть к рисунку. Вещь рисуется в квадрате от -1 до 1. Шапки и шарф рисует over
pub fn dress(pm: &mut Pixmap, kind: Kind, w: Wear) {
    if top(w).is_some() { return; }
    let [a, b] = puppet::ears(kind);
    let u = pm.height() as f32 / 500.0;
    let d = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let tilt = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
    // корона — посередине, остальное — у уха справа
    let (k, s, drop) = if w == Wear::Crown { (0.5, 0.42, 0.06) } else { (0.88, 0.36, 0.26) };
    let (x, y) = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k + d * drop);
    let y = y.max(d * s * 1.05);
    let t = Transform::from_translate(x * u, y * u).pre_concat(Transform::from_rotate(tilt + if w == Wear::Crown { 0.0 } else { 14.0 })).pre_scale(d * s * u, d * s * u);
    let line = 0.15;
    match w {
        Wear::Bow => {
            for k in [-1.0f32, 1.0] {
                let mut p = PathBuilder::new();
                p.move_to(0.0, 0.0);
                p.cubic_to(0.35 * k, -0.75, 1.05 * k, -0.85, 1.05 * k, -0.45);
                p.cubic_to(1.15 * k, 0.0, 1.15 * k, 0.45, 0.95 * k, 0.62);
                p.cubic_to(0.7 * k, 0.75, 0.3 * k, 0.4, 0.0, 0.0);
                both(pm, &p.finish().unwrap(), t, (240, 96, 140), line);
            }
            both(pm, &PathBuilder::from_circle(0.0, 0.0, 0.27).unwrap(), t, (255, 150, 182), line);
        }
        Wear::Flower => {
            for outline in [true, false] { for i in 0..6 {
                let r = i as f32 * std::f32::consts::TAU / 6.0;
                let c = PathBuilder::from_circle(r.cos() * 0.55, r.sin() * 0.55, if outline { 0.42 } else { 0.33 }).unwrap();
                fill(pm, &c, t, if outline { (44, 24, 26) } else { (255, 250, 244) });
            } }
            both(pm, &PathBuilder::from_circle(0.0, 0.0, 0.33).unwrap(), t, (250, 196, 72), line * 0.7);
        }
        Wear::Star => {
            let v: Vec<(f32, f32)> = (0..10).map(|i| { let (a, r) = (i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2, if i % 2 == 0 { 1.0 } else { 0.5 }); (a.cos() * r, a.sin() * r) }).collect();
            both(pm, &poly(&v), t, (255, 208, 84), line);
        }
        Wear::Heart => {
            let mut p = PathBuilder::new();
            p.move_to(0.0, 0.85);
            p.cubic_to(-1.35, -0.1, -0.85, -1.05, 0.0, -0.4);
            p.cubic_to(0.85, -1.05, 1.35, -0.1, 0.0, 0.85);
            p.close();
            both(pm, &p.finish().unwrap(), t, (232, 72, 92), line);
        }
        Wear::Crown => {
            both(pm, &poly(&[(-1.0, 0.55), (-1.05, -0.45), (-0.5, 0.0), (0.0, -0.8), (0.5, 0.0), (1.05, -0.45), (1.0, 0.55)]), t, (252, 200, 74), line * 0.8);
            for (x, c) in [(-0.55, (240, 96, 140)), (0.0, (110, 190, 220)), (0.55, (240, 96, 140))] { fill(pm, &PathBuilder::from_circle(x, 0.27, 0.13).unwrap(), t, c); }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seasons() {
        assert_eq!(seasonal((12, 24)), Some(Wear::Santa));
        assert_eq!(seasonal((1, 14)), Some(Wear::Santa));
        assert_eq!(seasonal((1, 15)), Some(Wear::Scarf));
        assert_eq!(seasonal((2, 29)), Some(Wear::Scarf));
        assert_eq!(seasonal((10, 31)), Some(Wear::Witch));
        assert_eq!(seasonal((11, 3)), Some(Wear::Leaves));
        // без вещи ни один день не остаётся
        for m in 1..=12 { for d in 1..=29 { assert!(seasonal((m, d)).is_some(), "{m}.{d}"); } }
        let mut ids: Vec<_> = ALL.iter().map(|i| i.id).collect();
        ids.sort(); ids.dedup();
        assert_eq!(ids.len(), ALL.len());
        assert!(!ids.contains(&SEASON));
    }
}
