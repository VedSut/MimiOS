//! Mimi на четвереньках: ползёт по верху окна и карабкается по его боку.
//!
//! Голова — из рисунка (моргает, шевелит ушами), тело и лапы рисуются здесь той же плоской заливкой с чёрным контуром.
//! Координаты — в единицах рисунка: опора в (0, 0), Mimi смотрит вправо, вверх — минус.

use crate::puppet::{Motion, Puppet};
use tiny_skia::*;

/// путь за полный цикл, в единицах рисунка: лапа на опоре уходит назад ровно на столько же и не скользит
pub const STRIDE: f32 = 100.0;
/// доля цикла, когда лапа на опоре
const STANCE: f32 = 0.6;
pub const LINE: f32 = 3.2;

pub const INK: [u8; 3] = [14, 9, 11];
pub const CLOTH: [u8; 3] = [58, 36, 36];
pub const CLOTH_FAR: [u8; 3] = [44, 27, 28];
pub const SKIN: [u8; 3] = [237, 192, 157];
pub const SKIN_FAR: [u8; 3] = [212, 163, 131];
pub const FUR: [u8; 3] = [112, 77, 64];
pub const WHITE: [u8; 3] = [244, 238, 232];

pub type P = (f32, f32);

pub fn paint(c: [u8; 3]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], 255);
    p.anti_alias = true;
    p
}

pub fn line(pm: &mut Pixmap, tf: Transform, pts: &[P], w: f32, c: [u8; 3], cap: LineCap) {
    let mut b = PathBuilder::new();
    b.move_to(pts[0].0, pts[0].1);
    match pts {
        [_, m, e] => b.quad_to(m.0, m.1, e.0, e.1),
        _ => for p in &pts[1..] { b.line_to(p.0, p.1); },
    }
    let Some(path) = b.finish() else { return };
    pm.stroke_path(&path, &paint(c), &Stroke { width: w, line_cap: cap, line_join: LineJoin::Round, ..Default::default() }, tf, None);
}

pub fn shape(pm: &mut Pixmap, tf: Transform, path: &Path, c: [u8; 3]) {
    pm.fill_path(path, &paint(c), FillRule::Winding, tf, None);
    pm.stroke_path(path, &paint(INK), &Stroke { width: LINE, line_join: LineJoin::Round, ..Default::default() }, tf, None);
}

/// где лапа в этой доле цикла: сдвиг вперёд -1..1 и высота 0..1
fn paw(phase: f32) -> (f32, f32) {
    let f = phase.rem_euclid(1.0);
    if f < STANCE { return (1.0 - 2.0 * f / STANCE, 0.0); }
    let t = (f - STANCE) / (1.0 - STANCE);
    (-1.0 + 2.0 * t * t * (3.0 - 2.0 * t), (t * std::f32::consts::PI).sin())
}

pub fn mix(a: P, b: P, t: f32) -> P { (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t) }

/// нога: бедро, колено на опоре, голень с лапкой позади
fn leg(pm: &mut Pixmap, tf: Transform, hip: P, phase: f32, far: bool) {
    let (x, up) = paw(phase);
    let reach = STRIDE * STANCE / 2.0;
    let knee = (hip.0 + 14.0 + x * reach, -14.0 - up * 13.0);
    let foot = (knee.0 - 50.0 - up * 4.0, -12.0 - up * 24.0);
    let (skin, sock) = if far { (SKIN_FAR, CLOTH_FAR) } else { (SKIN, CLOTH) };
    let top = mix(hip, knee, 0.68);
    line(pm, tf, &[hip, knee], 40.0 + LINE * 2.0, INK, LineCap::Round);
    line(pm, tf, &[knee, foot], 25.0 + LINE * 2.0, INK, LineCap::Round);
    line(pm, tf, &[hip, top], 40.0, skin, LineCap::Butt);
    line(pm, tf, &[knee, foot], 25.0, sock, LineCap::Round);
    line(pm, tf, &[top, knee], 40.0 * 0.9, sock, LineCap::Round);
    // край чулка с белой полоской
    let (dx, dy) = (knee.0 - hip.0, knee.1 - hip.1);
    let l = (dx * dx + dy * dy).sqrt().max(1.0);
    let n = (-dy / l * 19.0, dx / l * 19.0);
    for (t, w, c) in [(0.55, 4.0, INK), (0.63, 5.5, WHITE)] {
        let q = mix(hip, knee, t);
        line(pm, tf, &[(q.0 - n.0, q.1 - n.1), (q.0 + n.0, q.1 + n.1)], w, c, LineCap::Butt);
    }
}

/// рука в широком рукаве, на конце ладошка
fn arm(pm: &mut Pixmap, tf: Transform, sh: P, phase: f32, far: bool) {
    let (x, up) = paw(phase);
    let hand = (sh.0 + 18.0 + x * STRIDE * STANCE / 2.0, -11.0 - up * 24.0);
    let elbow = ((sh.0 + hand.0) / 2.0 - 13.0 + up * 6.0, (sh.1 + hand.1) / 2.0 + 2.0);
    let cuff = mix(elbow, hand, 0.70);
    let (skin, cloth) = if far { (SKIN_FAR, CLOTH_FAR) } else { (SKIN, CLOTH) };
    // ладошка чуть вытянута вперёд
    let tip = (hand.0 + 9.0, hand.1 + 1.0);
    line(pm, tf, &[hand, tip], 19.0 + LINE * 2.0, INK, LineCap::Round);
    line(pm, tf, &[hand, tip], 19.0, skin, LineCap::Round);
    line(pm, tf, &[(tip.0 + 3.0, tip.1 - 1.0), (tip.0 + 8.5, tip.1 + 1.0)], 2.0, [120, 74, 56], LineCap::Round);
    line(pm, tf, &[sh, elbow, cuff], 35.0 + LINE * 2.0, INK, LineCap::Round);
    line(pm, tf, &[sh, elbow, cuff], 35.0, cloth, LineCap::Round);
}

/// Нарисовать. tf переводит единицы рисунка в пиксели холста, опора — в (0, 0) и повёрнута вместе с телом.
/// lean — на сколько градусов повёрнуто тело (на боку окна -90): голова держится почти прямо.
pub fn draw(pm: &mut Pixmap, tf: Transform, head: &Puppet, m: &Motion, gait: f32, lean: f32) {
    let ph = gait / std::f32::consts::TAU;
    // плечи и таз покачиваются навстречу друг другу
    let (sn, cs) = (gait * 2.0).sin_cos();
    let (front, back) = (sn * 2.6 - m.breath, cs * 2.6 - m.breath);
    let hip = (-68.0, -72.0 + back);
    let sh = (44.0, -88.0 + front);
    leg(pm, tf, (hip.0 + 12.0, hip.1), ph + 0.5, true);
    arm(pm, tf, (sh.0 + 14.0, sh.1), ph, true);
    // хвост
    let t = tf.pre_concat(Transform::from_translate(-94.0, -108.0 + back)).pre_concat(Transform::from_rotate(m.tail * 0.9 - 8.0));
    let mut b = PathBuilder::new();
    b.move_to(12.0, 12.0);
    b.cubic_to(-18.0, 14.0, -46.0, -2.0, -50.0, -46.0);
    b.cubic_to(-32.0, -34.0, -10.0, -38.0, 14.0, -10.0);
    b.close();
    if let Some(p) = b.finish() { shape(pm, t, &p, FUR); }
    leg(pm, tf, hip, ph, false);
    // толстовка
    let mut b = PathBuilder::new();
    b.move_to(-90.0, -52.0 + back);
    b.cubic_to(-110.0, -78.0 + back, -104.0, -122.0 + back, -62.0, -127.0 + back);
    b.cubic_to(-20.0, -131.0, 26.0, -134.0 + front, 66.0, -128.0 + front);
    b.cubic_to(96.0, -116.0 + front, 92.0, -72.0 + front, 62.0, -60.0 + front);
    b.cubic_to(26.0, -47.0, -40.0, -42.0, -90.0, -52.0 + back);
    b.close();
    if let Some(p) = b.finish() { shape(pm, tf, &p, CLOTH); }
    // резинка по низу и карман
    line(pm, tf, &[(-78.0, -51.0 + back), (-95.0, -88.0 + back), (-73.0, -125.0 + back)], 2.4, INK, LineCap::Round);
    line(pm, tf, &[(-34.0, -60.0), (-20.0, -78.0), (8.0, -80.0 + front)], 2.4, INK, LineCap::Round);
    arm(pm, tf, sh, ph + 0.5, false);
    // голова: шея рисунка в точке шеи тела
    let up = -lean * 0.78;
    let t = tf.pre_concat(Transform::from_translate(72.0, -104.0 + front)).pre_concat(Transform::from_rotate(up)).pre_translate(-104.0, -138.0);
    let m = Motion { step: (0.0, 0.0), breath: 0.0, arm: 0.0, tail: 0.0, ..*m };
    head.draw(pm, t, &m, 1.0, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::puppet::Kind;

    fn head() -> Puppet { Puppet::new(Kind::Work, include_bytes!("../assets/img/mimi_crawl_head.png")).unwrap() }

    /// лапа на опоре уходит назад с той же скоростью, с какой Mimi едет вперёд
    #[test]
    fn paws_do_not_slide() {
        let half = STRIDE * STANCE / 2.0;
        let spot = |f: f32| f * STRIDE + paw(f).0 * half;
        for i in 0..=10 { let f = i as f32 / 10.0 * (STANCE - 0.001); assert!((spot(f) - spot(0.0)).abs() < 0.5, "{f}"); }
    }

    #[test]
    fn shot() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let mut h = head();
        let k = 0.8;
        h.prepare(500.0 * k);
        let mut pm = Pixmap::new(1600, 900).unwrap();
        pm.fill(Color::from_rgba8(196, 210, 222, 255));
        for i in 0..5 {
            let m = Motion { tail: (i as f32 * 1.3).sin() * 16.0, ..Default::default() };
            let tf = Transform::from_translate(140.0 + i as f32 * 310.0, 260.0).pre_scale(k, k);
            draw(&mut pm, tf, &h, &m, i as f32 / 5.0 * std::f32::consts::TAU, 0.0);
        }
        for (i, a) in [-90.0f32, -90.0, -45.0].into_iter().enumerate() {
            let tf = Transform::from_translate(260.0 + i as f32 * 400.0, 620.0).pre_rotate(a).pre_scale(k, k);
            draw(&mut pm, tf, &h, &Motion::default(), 1.0 + i as f32 * 2.0, a);
        }
        h.prepare(180.0);
        for (i, a) in [0.0f32, -45.0, -90.0].into_iter().enumerate() {
            draw(&mut pm, Transform::from_translate(1290.0, 520.0 + i as f32 * 130.0).pre_rotate(a).pre_scale(0.36, 0.36), &h, &Motion::default(), 2.0, a);
            draw(&mut pm, Transform::from_translate(1440.0, 520.0 + i as f32 * 130.0).pre_scale(-1.0, 1.0).pre_rotate(a).pre_scale(0.36, 0.36), &h, &Motion::default(), 4.0, a);
        }
        pm.save_png(format!("{dir}/crawl.png")).unwrap();
    }
}
