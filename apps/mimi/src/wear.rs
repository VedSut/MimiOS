//! Наряды Mimi. Рисуются прямо на её картинке до того, как та начинает двигаться: поэтому бантик качается вместе с головой.

use crate::puppet::{self, Kind};
use tiny_skia::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wear { Bow, Flower, Star, Heart, Crown }

pub struct Item { pub wear: Wear, pub id: &'static str, pub name: &'static str, pub level: u32 }

pub const ALL: [Item; 5] = [
    Item { wear: Wear::Bow, id: "bow", name: "Бантик", level: 2 },
    Item { wear: Wear::Flower, id: "flower", name: "Ромашка", level: 3 },
    Item { wear: Wear::Star, id: "star", name: "Звёздочка", level: 5 },
    Item { wear: Wear::Heart, id: "heart", name: "Сердечко", level: 7 },
    Item { wear: Wear::Crown, id: "crown", name: "Корона", level: 10 },
];

/// что надето сейчас; None — ничего
pub fn current() -> Option<Wear> { let s = crate::util::setting("PetWear")?; ALL.iter().find(|i| i.id == s).map(|i| i.wear) }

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

/// надеть на рисунок. Вещь рисуется в квадрате от -1 до 1
pub fn dress(pm: &mut Pixmap, kind: Kind, w: Wear) {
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
    }
}
