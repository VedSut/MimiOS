//! Сценки Mimi: сидит по-турецки с геймпадом, какао или книгой, лежит и болтает ногами, спит клубком, радуется с хлопушками.
//!
//! Как и в crawl.rs, голова — из рисунка (моргает, шевелит ушами), остальное рисуется здесь плоской заливкой с чёрным контуром.
//! Координаты — в единицах рисунка: опора в (0, 0), вверх — минус.

use crate::crawl::{line, mix, paint, shape, CLOTH, CLOTH_FAR, FUR, INK, LINE, P, SKIN, SKIN_FAR, WHITE};
use crate::puppet::{Input, Motion, Puppet};
use tiny_skia::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    /// играет на геймпаде
    Pad,
    /// пьёт какао
    Cocoa,
    Book,
    /// держит батарейку: сколько процентов
    Battery(u8),
    /// держит щит: Mimi Guard кого-то остановил
    Shield,
    /// лежит на животе и болтает ногами
    Lie,
    /// спит клубком
    Curl,
    /// прыгает от радости, сыплется конфетти
    Cheer,
    /// с бенгальским огнём
    Sparkler,
}

impl Scene {
    /// рост сценки в единицах рисунка: над ней облачко с репликой
    pub fn tall(self) -> f32 { match self { Scene::Lie => 190.0, Scene::Curl => 172.0, Scene::Cheer | Scene::Sparkler => 470.0, _ => 262.0 } }
    /// половина ширины тени
    pub fn wide(self) -> f32 { match self { Scene::Lie => 150.0, Scene::Curl => 105.0, Scene::Cheer | Scene::Sparkler => 56.0, _ => 104.0 } }
    /// во сколько раз крупнее стоящей Mimi
    pub fn zoom(self) -> f32 { match self { Scene::Cheer | Scene::Sparkler => 1.0, _ => 1.2 } }

    /// что в это время делают глаза, уши и хвост; t — секунд от начала
    pub fn input(self, t: f32, i: &mut Input) {
        match self {
            Scene::Pad => { i.look = Some(((t * 1.7).sin() * 0.3, 0.75)); i.joy = 0.6; }
            Scene::Cocoa => { i.joy = 0.4; if sip(t) > 0.5 { i.squint = true; i.look = None; } }
            Scene::Book => { let r = (t * 0.45).fract(); i.look = Some((if r < 0.85 { r * 1.4 - 0.6 } else { 0.6 - (r - 0.85) * 8.0 }, 0.8)); i.joy = 0.25; }
            Scene::Battery(_) => { i.look = Some((0.0, 0.6)); i.joy = 0.0; }
            Scene::Shield => { i.joy = 0.5; }
            Scene::Lie => i.joy = 0.5,
            Scene::Curl => i.asleep = true,
            Scene::Cheer => { i.squint = (t * 0.8).fract() < 0.6; i.joy = 1.0; i.look = None; }
            Scene::Sparkler => { i.look = Some((0.7, -0.8)); i.joy = 1.0; }
        }
    }
}

/// глоток: 0 — кружка внизу, 1 — у рта
fn sip(t: f32) -> f32 { let c = (t / 5.0).fract() * 5.0; soft((c - 2.6) / 0.5) * (1.0 - soft((c - 4.1) / 0.5)) }
/// постоянное случайное число 0..1 для частицы i
fn noise(i: u32, k: u32) -> f32 { let mut h = (i + 1).wrapping_mul(0x9E37_79B1) ^ (k + 1).wrapping_mul(0x85EB_CA77); h ^= h >> 15; h = h.wrapping_mul(0x2C1B_3C6D); h ^= h >> 12; (h % 10_000) as f32 / 10_000.0 }
fn soft(x: f32) -> f32 { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) }

fn path(f: impl FnOnce(&mut PathBuilder)) -> Option<Path> { let mut b = PathBuilder::new(); f(&mut b); b.close(); b.finish() }
fn blob(pm: &mut Pixmap, tf: Transform, c: [u8; 3], f: impl FnOnce(&mut PathBuilder)) { if let Some(p) = path(f) { shape(pm, tf, &p, c); } }
fn flat(pm: &mut Pixmap, tf: Transform, c: [u8; 3], f: impl FnOnce(&mut PathBuilder)) { if let Some(p) = path(f) { pm.fill_path(&p, &paint(c), FillRule::Winding, tf, None); } }
fn dot(pm: &mut Pixmap, tf: Transform, at: P, r: f32, c: [u8; 3]) { if let Some(p) = PathBuilder::from_circle(at.0, at.1, r) { pm.fill_path(&p, &paint(c), FillRule::Winding, tf, None); } }
fn round(b: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let k = r * 0.45;
    b.move_to(x + r, y);
    b.line_to(x + w - r, y); b.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    b.line_to(x + w, y + h - r); b.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    b.line_to(x + r, y + h); b.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    b.line_to(x, y + r); b.cubic_to(x, y + k, x + k, y, x + r, y);
}

/// мягкая кривая через опорную точку: сначала контур, потом цвет
fn tube(pm: &mut Pixmap, tf: Transform, pts: &[P], w: f32, c: [u8; 3]) {
    line(pm, tf, pts, w + LINE * 2.0, INK, LineCap::Round);
    line(pm, tf, pts, w, c, LineCap::Round);
}

/// рука в широком рукаве: плечо, локоть, ладонь
fn arm(pm: &mut Pixmap, tf: Transform, sh: P, el: P, hand: P, far: bool) {
    let (skin, cloth) = if far { (SKIN_FAR, CLOTH_FAR) } else { (SKIN, CLOTH) };
    let cuff = mix(el, hand, 0.66);
    tube(pm, tf, &[mix(el, hand, 0.8), hand], 19.0, skin);
    // рукав к запястью шире: два отрезка разной толщины одним контуром
    line(pm, tf, &[sh, el, cuff], 33.0 + LINE * 2.0, INK, LineCap::Round);
    line(pm, tf, &[mix(el, cuff, 0.45), cuff], 38.0 + LINE * 2.0, INK, LineCap::Round);
    line(pm, tf, &[sh, el, cuff], 33.0, cloth, LineCap::Round);
    line(pm, tf, &[mix(el, cuff, 0.45), cuff], 38.0, cloth, LineCap::Round);
}

/// полоска чулка поперёк ноги
fn band(pm: &mut Pixmap, tf: Transform, a: P, b: P, t: f32, half: f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = (dx * dx + dy * dy).sqrt().max(1.0);
    let n = (-dy / l * half, dx / l * half);
    for (d, w, c) in [(0.0, 4.0, INK), (7.0, 6.0, WHITE)] {
        let q = (a.0 + dx * t + dx / l * d, a.1 + dy * t + dy / l * d);
        line(pm, tf, &[(q.0 - n.0, q.1 - n.1), (q.0 + n.0, q.1 + n.1)], w, c, LineCap::Butt);
    }
}

/// чулок от полоски до колена
fn sock_up(pm: &mut Pixmap, tf: Transform, hip: P, knee: P, t: f32, w: f32, c: [u8; 3]) {
    line(pm, tf, &[mix(hip, knee, t), knee], w + 0.8, c, LineCap::Butt);
    dot(pm, tf, knee, w / 2.0 + 0.4, c);
    band(pm, tf, hip, knee, t, w / 2.0);
}

/// нога стоя: сужается к щиколотке, на конце лапка
fn leg(pm: &mut Pixmap, tf: Transform, s: f32, hip: P, knee: P, foot: P) {
    let edge = |b: &mut PathBuilder| {
        b.move_to(hip.0 - s * 19.0, hip.1);
        b.cubic_to(hip.0 - s * 19.0, hip.1 + 50.0, knee.0 - s * 15.0, knee.1 - 30.0, knee.0 - s * 14.0, knee.1);
        b.cubic_to(knee.0 - s * 13.0, knee.1 + 34.0, foot.0 - s * 10.0, foot.1 - 40.0, foot.0 - s * 10.0, foot.1 - 10.0);
        b.cubic_to(foot.0 - s * 12.0, foot.1 + 12.0, foot.0 + s * 20.0, foot.1 + 14.0, foot.0 + s * 19.0, foot.1 + 2.0);
        b.cubic_to(foot.0 + s * 18.0, foot.1 - 8.0, foot.0 + s * 10.0, foot.1 - 8.0, foot.0 + s * 10.0, foot.1 - 16.0);
        b.cubic_to(foot.0 + s * 12.0, foot.1 - 50.0, knee.0 + s * 20.0, knee.1 + 30.0, knee.0 + s * 17.0, knee.1);
        b.cubic_to(knee.0 + s * 18.0, knee.1 - 30.0, hip.0 + s * 24.0, hip.1 + 50.0, hip.0 + s * 23.0, hip.1);
    };
    blob(pm, tf, SKIN, edge);
    // чулок — та же форма, обрезанная сверху
    let top = mix(hip, knee, 0.5);
    let Some(shape_) = path(edge) else { return };
    let Some(mut mask) = Mask::new(pm.width(), pm.height()) else { return };
    let dir = (knee.0 - hip.0, knee.1 - hip.1);
    let l = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1.0);
    let n = (-dir.1 / l * 80.0, dir.0 / l * 80.0);
    let (d, e) = ((dir.0 / l * 400.0, dir.1 / l * 400.0), (top.0, top.1));
    if let Some(cut) = path(|b| { b.move_to(e.0 - n.0, e.1 - n.1); b.line_to(e.0 + n.0, e.1 + n.1); b.line_to(e.0 + n.0 + d.0, e.1 + n.1 + d.1); b.line_to(e.0 - n.0 + d.0, e.1 - n.1 + d.1); }) { mask.fill_path(&cut, FillRule::Winding, true, tf); }
    pm.fill_path(&shape_, &paint(CLOTH), FillRule::Winding, tf, Some(&mask));
    band(pm, tf, hip, knee, 0.5, 18.6);
    pm.stroke_path(&shape_, &paint(INK), &Stroke { width: LINE, line_join: LineJoin::Round, ..Default::default() }, tf, None);
    for k in [2.0, 9.0] { line(pm, tf, &[(foot.0 + s * k, foot.1 + 4.0), (foot.0 + s * (k + 1.0), foot.1 + 9.0)], 2.0, INK, LineCap::Round); }
}

fn tail(pm: &mut Pixmap, tf: Transform, at: P, deg: f32, k: f32) {
    let t = tf.pre_concat(Transform::from_translate(at.0, at.1)).pre_concat(Transform::from_rotate(deg)).pre_scale(k, 1.0);
    blob(pm, t, FUR, |b| {
        b.move_to(-10.0, 12.0);
        b.cubic_to(22.0, 16.0, 56.0, 2.0, 62.0, -46.0);
        b.cubic_to(42.0, -36.0, 12.0, -40.0, -14.0, -10.0);
    });
}

/// голова: шея рисунка в точке at
fn head_at(pm: &mut Pixmap, tf: Transform, head: &Puppet, m: &Motion, at: P, deg: f32) {
    let t = tf.pre_concat(Transform::from_translate(at.0, at.1)).pre_concat(Transform::from_rotate(deg)).pre_translate(-104.0, -138.0);
    let m = Motion { step: (0.0, 0.0), breath: 0.0, arm: 0.0, tail: 0.0, ..*m };
    // голова на полу: шарф под ней не виден, а концы ушли бы ниже пола
    let low = at.1 > -40.0 && head.top.as_ref().is_some_and(|t| t.neck);
    if low { head.draw_bare(pm, t, &m, 1.0, None) } else { head.draw(pm, t, &m, 1.0, None) }
}

/// ошейник с косточкой
fn collar(pm: &mut Pixmap, tf: Transform, y: f32) {
    tube(pm, tf, &[(0.0, y - 16.0), (0.0, y)], 26.0, SKIN);
    line(pm, tf, &[(-15.0, y - 5.0), (0.0, y), (15.0, y - 5.0)], 10.0, INK, LineCap::Butt);
    for (r, c) in [(2.2, INK), (0.0, WHITE)] {
        for (x, d) in [(-7.0, -2.6), (-7.0, 2.6), (7.0, -2.6), (7.0, 2.6)] { dot(pm, tf, (x, y + 7.0 + d), 3.4 + r, c); }
        line(pm, tf, &[(-7.0, y + 7.0), (7.0, y + 7.0)], 4.6 + r * 2.0, c, LineCap::Butt);
    }
}

/// толстовка спереди: плечи на высоте top, низ на bottom
fn hoodie(pm: &mut Pixmap, tf: Transform, top: f32, bottom: f32, half: f32) {
    blob(pm, tf, CLOTH, |b| {
        b.move_to(-26.0, top - 4.0);
        b.cubic_to(-52.0, top + 2.0, -56.0, top + 22.0, -half * 0.86, (top + bottom) / 2.0);
        b.cubic_to(-half * 1.06, bottom - 18.0, -half, bottom, -half * 0.8, bottom);
        b.line_to(half * 0.8, bottom);
        b.cubic_to(half, bottom, half * 1.06, bottom - 18.0, half * 0.86, (top + bottom) / 2.0);
        b.cubic_to(56.0, top + 22.0, 52.0, top + 2.0, 26.0, top - 4.0);
        b.cubic_to(14.0, top + 14.0, -14.0, top + 14.0, -26.0, top - 4.0);
    });
    // вырез и шнурки
    flat(pm, tf, SKIN, |b| { b.move_to(-24.0, top - 5.0); b.cubic_to(-12.0, top + 11.0, 12.0, top + 11.0, 24.0, top - 5.0); });
    line(pm, tf, &[(-26.0, top - 4.0), (0.0, top + 22.0), (26.0, top - 4.0)], LINE, INK, LineCap::Round);
    for x in [-9.0, 10.0] { line(pm, tf, &[(x, top + 10.0), (x * 1.2, top + 40.0)], 2.6, INK, LineCap::Round); }
}

fn seated(pm: &mut Pixmap, tf: Transform, head: &Puppet, m: &Motion, sc: Scene, t: f32) {
    let br = m.breath * 1.4;
    let bob = if sc == Scene::Pad { (t * 7.0).sin() * 0.8 } else { 0.0 };
    tail(pm, tf, (46.0, -26.0), m.tail * 0.9, 1.0);
    // ноги по-турецки: дальняя, потом ближняя
    for (s, far) in [(1.0f32, true), (-1.0, false)] {
        let (hip, knee, foot) = ((s * 26.0, -34.0), (s * 90.0, -29.0), (-s * 20.0, -14.0));
        let (skin, sock) = if far { (SKIN_FAR, CLOTH_FAR) } else { (SKIN, CLOTH) };
        line(pm, tf, &[hip, knee], 40.0 + LINE * 2.0, INK, LineCap::Round);
        line(pm, tf, &[knee, foot], 27.0 + LINE * 2.0, INK, LineCap::Round);
        line(pm, tf, &[hip, knee], 40.0, skin, LineCap::Round);
        line(pm, tf, &[knee, foot], 27.0, sock, LineCap::Round);
        sock_up(pm, tf, hip, knee, 0.66, 40.0, sock);
        // пальцы лапки
        for k in 0..2 { let x = foot.0 - s * 6.0 + s * k as f32 * 7.0; line(pm, tf, &[(x - s * 3.0, foot.1 + 3.0), (x - s * 5.0, foot.1 + 9.0)], 2.2, INK, LineCap::Round); }
    }
    hoodie(pm, tf, -122.0 - br, -30.0, 58.0);
    line(pm, tf, &[(-46.0, -39.0), (0.0, -33.0), (46.0, -39.0)], 2.4, INK, LineCap::Round);
    collar(pm, tf, -120.0 - br);
    let sh = |s: f32| (s * 42.0, -100.0 - br);
    let el = |s: f32| (s * 66.0, -62.0);
    let up = sip(t);
    let nod = if sc == Scene::Cocoa { -up * 5.0 } else { 0.0 };
    // кружку подносит ко рту: она поверх лица
    let first = sc != Scene::Cocoa || up < 0.02;
    if !first { head_at(pm, tf, head, m, (0.0, -128.0 - br), nod); }
    match sc {
        Scene::Pad => {
            let tilt = tf.pre_concat(Transform::from_translate(0.0, -62.0 + bob)).pre_concat(Transform::from_rotate((t * 1.3).sin() * 5.0));
            for s in [1.0, -1.0] { arm(pm, tf, sh(s), el(s), (s * 33.0, -56.0 + bob), false); }
            blob(pm, tilt, [226, 220, 228], |b| {
                b.move_to(-24.0, -17.0);
                b.cubic_to(-10.0, -13.0, 10.0, -13.0, 24.0, -17.0);
                b.cubic_to(44.0, -20.0, 50.0, 18.0, 42.0, 24.0);
                b.cubic_to(32.0, 29.0, 26.0, 9.0, 16.0, 9.0);
                b.line_to(-16.0, 9.0);
                b.cubic_to(-26.0, 9.0, -32.0, 29.0, -42.0, 24.0);
                b.cubic_to(-50.0, 18.0, -44.0, -20.0, -24.0, -17.0);
            });
            line(pm, tilt, &[(-30.0, -3.0), (-18.0, -3.0)], 4.4, INK, LineCap::Butt);
            line(pm, tilt, &[(-24.0, -9.0), (-24.0, 3.0)], 4.4, INK, LineCap::Butt);
            for (x, y, c) in [(24.0, -8.0, [240u8, 96, 140]), (29.0, -3.0, [250, 196, 72]), (24.0, 2.0, [96, 176, 226]), (19.0, -3.0, [120, 196, 130])] { dot(pm, tilt, (x, y), 2.9, c); }
            // большие пальцы жмут по очереди
            for (s, k) in [(-1.0f32, (t * 9.0).sin()), (1.0, (t * 11.3 + 1.0).sin())] {
                tube(pm, tilt, &[(s * 43.0, 1.0), (s * 31.0, -1.0 + k.max(0.0) * 4.0)], 9.0, SKIN);
            }
        }
        Scene::Cocoa => {
            let my = -66.0 - up * 62.0;
            let mt = tf.pre_concat(Transform::from_translate(0.0, my)).pre_concat(Transform::from_rotate(-up * 4.0));
            for s in [1.0, -1.0] { arm(pm, tf, sh(s), (s * (66.0 - up * 4.0), -62.0 - up * 18.0), (s * 24.0, my + 3.0), false); }
            line(pm, mt, &[(20.0, -8.0), (38.0, 0.0), (20.0, 12.0)], 6.0 + LINE * 2.0, INK, LineCap::Round);
            line(pm, mt, &[(20.0, -8.0), (38.0, 0.0), (20.0, 12.0)], 6.0, [240, 96, 140], LineCap::Round);
            blob(pm, mt, [240, 96, 140], |b| { b.move_to(-22.0, -17.0); b.line_to(22.0, -17.0); b.cubic_to(22.0, 8.0, 20.0, 20.0, 10.0, 20.0); b.line_to(-10.0, 20.0); b.cubic_to(-20.0, 20.0, -22.0, 8.0, -22.0, -17.0); });
            if let Some(p) = PathBuilder::from_oval(Rect::from_xywh(-22.0, -23.0, 44.0, 12.0).unwrap_or(Rect::from_ltrb(0.0, 0.0, 1.0, 1.0).unwrap())) { shape(pm, mt, &p, [122, 74, 52]); }
            for (x, y) in [(-7.0, -18.0), (5.0, -16.5)] { dot(pm, mt, (x, y), 4.0, WHITE); }
            for s in [-1.0, 1.0] { tube(pm, mt, &[(s * 25.0, 2.0), (s * 15.0, 5.0)], 11.0, SKIN); }
            if up < 0.3 { for i in 0..3 {
                let ph = (t * 0.45 + i as f32 / 3.0).fract();
                let (x, y) = ((i as f32 - 1.0) * 9.0 + (ph * 6.0 + i as f32 * 2.0).sin() * 4.0, my - 28.0 - ph * 26.0);
                let mut a = paint(WHITE);
                a.set_color_rgba8(255, 250, 246, (170.0 * (1.0 - ph) * (ph * 5.0).min(1.0) * (1.0 - up / 0.3)) as u8);
                if let Some(c) = PathBuilder::from_circle(x, y, 3.0 + ph * 3.5) { pm.fill_path(&c, &a, FillRule::Winding, tf, None); }
            } }
        }
        Scene::Book => {
            for s in [1.0, -1.0] { arm(pm, tf, sh(s), el(s), (s * 40.0, -50.0), false); }
            let bt = tf.pre_concat(Transform::from_translate(0.0, -62.0));
            // обложка, страницы чуть выглядывают сверху
            blob(pm, bt, WHITE, |b| { b.move_to(-40.0, -29.0); b.cubic_to(-20.0, -36.0, -6.0, -32.0, 0.0, -26.0); b.cubic_to(6.0, -32.0, 20.0, -36.0, 40.0, -29.0); b.line_to(40.0, 18.0); b.line_to(-40.0, 18.0); });
            let turn = ((t / 6.0).fract() * 6.0 - 5.2).max(0.0) / 0.8;
            if turn > 0.0 && turn < 1.0 { let x = 38.0 * (turn * std::f32::consts::PI).cos(); blob(pm, bt, [250, 244, 236], |b| { b.move_to(0.0, -26.0); b.quad_to(x * 0.5, -52.0 * (turn * std::f32::consts::PI).sin() - 26.0, x, -38.0); b.line_to(x, -10.0); b.line_to(0.0, -4.0); }); }
            for s in [-1.0f32, 1.0] { blob(pm, bt, [96, 150, 190], |b| { b.move_to(0.0, -20.0); b.line_to(s * 43.0, -25.0); b.line_to(s * 43.0, 20.0); b.line_to(0.0, 26.0); }); }
            // лапка на обложке
            let c = [226, 240, 248];
            dot(pm, bt, (21.0, 4.0), 6.5, c);
            for (x, y) in [(12.0, -3.0), (18.0, -8.0), (25.0, -8.5), (31.0, -4.0)] { dot(pm, bt, (x, y), 3.0, c); }
            for s in [-1.0, 1.0] { tube(pm, bt, &[(s * 47.0, 8.0), (s * 36.0, 6.0)], 11.0, SKIN); }
        }
        Scene::Battery(n) => {
            for s in [1.0, -1.0] { arm(pm, tf, sh(s), el(s), (s * 40.0, -52.0), false); }
            let bt = tf.pre_concat(Transform::from_translate(0.0, -58.0)).pre_concat(Transform::from_rotate((t * 1.6).sin() * 2.5));
            let c = if n <= 20 { [226, 76, 84] } else { [104, 184, 120] };
            blob(pm, bt, [176, 168, 174], |b| round(b, 36.0, -8.0, 9.0, 16.0, 4.0));
            blob(pm, bt, WHITE, |b| round(b, -38.0, -19.0, 76.0, 38.0, 10.0));
            let w = 64.0 * (n as f32 / 100.0).clamp(0.1, 1.0);
            // почти пустая мигает
            if n > 20 || (t * 1.2).fract() < 0.65 { flat(pm, bt, c, |b| round(b, -32.0, -13.0, w, 26.0, (w / 2.0).min(6.0))); }
            for s in [-1.0, 1.0] { tube(pm, bt, &[(s * 46.0, 11.0), (s * 33.0, 12.0)], 11.0, SKIN); }
        }
        Scene::Shield => {
            for s in [1.0, -1.0] { arm(pm, tf, sh(s), el(s), (s * 36.0, -54.0), false); }
            let bt = tf.pre_concat(Transform::from_translate(0.0, -60.0)).pre_scale(1.0, 1.0);
            blob(pm, bt, [96, 150, 190], |b| { b.move_to(0.0, -40.0); b.cubic_to(14.0, -30.0, 28.0, -27.0, 40.0, -27.0); b.cubic_to(42.0, 8.0, 26.0, 32.0, 0.0, 44.0); b.cubic_to(-26.0, 32.0, -42.0, 8.0, -40.0, -27.0); b.cubic_to(-28.0, -27.0, -14.0, -30.0, 0.0, -40.0); });
            let c = WHITE;
            dot(pm, bt, (0.0, 9.0), 11.0, c);
            for (x, y) in [(-15.0, -3.0), (-5.5, -12.0), (5.5, -12.0), (15.0, -3.0)] { dot(pm, bt, (x, y), 5.0, c); }
            for s in [-1.0, 1.0] { tube(pm, bt, &[(s * 44.0, 6.0), (s * 34.0, 5.0)], 11.0, SKIN); }
        }
        _ => {}
    }
    if first { head_at(pm, tf, head, m, (0.0, -128.0 - br), if sc == Scene::Pad { (t * 1.3).sin() * 3.0 } else { nod }); }
}

/// лежит на животе, щёки в ладонях, голени болтаются в воздухе
fn lie(pm: &mut Pixmap, tf: Transform, head: &Puppet, m: &Motion, t: f32) {
    let br = m.breath * 1.2;
    for (far, ph) in [(true, 1.6f32), (false, 0.0)] {
        let (skin, sock) = if far { (SKIN_FAR, CLOTH_FAR) } else { (SKIN, CLOTH) };
        let dx = if far { 8.0 } else { 0.0 };
        let (hip, knee) = ((-52.0 + dx, -30.0), (-124.0 + dx, -21.0));
        let a = -1.25 + (t * 2.1 + ph).sin() * 0.42;
        let foot = (knee.0 + a.cos() * 62.0, knee.1 + a.sin() * 62.0);
        let toe = (foot.0 - 10.0, foot.1 - 7.0);
        line(pm, tf, &[knee, foot], 26.0 + LINE * 2.0, INK, LineCap::Round);
        line(pm, tf, &[foot, toe], 22.0 + LINE * 2.0, INK, LineCap::Round);
        line(pm, tf, &[hip, knee], 38.0 + LINE * 2.0, INK, LineCap::Round);
        line(pm, tf, &[hip, knee], 38.0, skin, LineCap::Round);
        sock_up(pm, tf, hip, knee, 0.55, 38.0, sock);
        line(pm, tf, &[knee, foot], 26.0, sock, LineCap::Round);
        line(pm, tf, &[foot, toe], 22.0, sock, LineCap::Round);
    }
    tail(pm, tf, (-62.0, -56.0), -46.0 + m.tail * 0.8, 0.86);
    let sh = (48.0, -62.0 - br);
    arm(pm, tf, (sh.0 + 12.0, sh.1), (98.0, -16.0), (92.0, -52.0), true);
    blob(pm, tf, CLOTH, |b| {
        b.move_to(-78.0, -12.0);
        b.cubic_to(-92.0, -34.0, -80.0, -64.0 - br, -48.0, -64.0 - br);
        b.cubic_to(-12.0, -62.0 - br, 22.0, -84.0 - br, 56.0, -84.0 - br);
        b.cubic_to(82.0, -80.0, 78.0, -26.0, 56.0, -12.0);
    });
    line(pm, tf, &[(-66.0, -13.0), (-78.0, -36.0), (-62.0, -61.0 - br)], 2.4, INK, LineCap::Round);
    head_at(pm, tf, head, m, (58.0, -76.0 - br), 4.0 + (t * 1.05).sin() * 2.5);
    arm(pm, tf, (sh.0 - 6.0, sh.1 + 8.0), (20.0, -16.0), (17.0, -86.0 - br), false);
}

/// спит клубком: спина дугой, хвост накрывает лапки
fn curl(pm: &mut Pixmap, tf: Transform, head: &Puppet, m: &Motion, _t: f32) {
    let br = m.breath * 1.8;
    blob(pm, tf, CLOTH, |b| {
        b.move_to(-60.0, -4.0);
        b.cubic_to(-122.0, -8.0, -116.0, -96.0 - br, -34.0, -104.0 - br);
        b.cubic_to(36.0, -110.0 - br, 100.0, -74.0, 92.0, -24.0);
        b.cubic_to(88.0, -4.0, 60.0, -3.0, 30.0, -3.0);
    });
    line(pm, tf, &[(-84.0, -30.0), (-74.0, -62.0), (-46.0, -78.0 - br)], 2.4, INK, LineCap::Round);
    // подобранные ноги
    let (hip, knee, foot) = ((-46.0, -34.0), (22.0, -26.0), (-34.0, -15.0));
    line(pm, tf, &[hip, knee], 38.0 + LINE * 2.0, INK, LineCap::Round);
    line(pm, tf, &[hip, knee], 38.0, SKIN, LineCap::Round);
    sock_up(pm, tf, hip, knee, 0.5, 38.0, CLOTH);
    tube(pm, tf, &[knee, foot], 25.0, CLOTH);
    head_at(pm, tf, head, m, (50.0, -26.0 - br * 0.4), 9.0);
    // хвост вокруг лап
    let t = tf.pre_concat(Transform::from_translate(-84.0, -14.0)).pre_concat(Transform::from_rotate(m.tail * 0.25));
    blob(pm, t, FUR, |b| {
        b.move_to(-10.0, -22.0);
        b.cubic_to(-24.0, 6.0, -4.0, 17.0, 34.0, 13.0);
        b.cubic_to(62.0, 11.0, 84.0, 4.0, 96.0, -14.0);
        b.cubic_to(66.0, -18.0, 44.0, -26.0, 22.0, -20.0);
        b.cubic_to(8.0, -17.0, 0.0, -20.0, -10.0, -22.0);
    });
}

/// стоит, руки вверх
fn cheer(pm: &mut Pixmap, tf: Transform, head: &Puppet, m: &Motion, sc: Scene, t: f32) {
    let br = m.breath * 1.5;
    let beat = t * 7.0;
    tail(pm, tf, (40.0, -214.0), m.tail, 1.0);
    for (s, k) in [(1.0f32, beat.sin()), (-1.0, -beat.sin())] {
        // пятка подпрыгивает по очереди
        let up = if sc == Scene::Cheer { k.max(0.0) * 16.0 } else { 0.0 };
        let (hip, knee, foot) = ((s * 25.0, -216.0), (s * (30.0 + up * 0.5), -112.0 - up * 0.4), (s * 27.0, -13.0 - up));
        leg(pm, tf, s, hip, knee, foot);
    }
    hoodie(pm, tf, -352.0 - br, -206.0, 62.0);
    line(pm, tf, &[(-50.0, -217.0), (0.0, -210.0), (50.0, -217.0)], 2.4, INK, LineCap::Round);
    line(pm, tf, &[(-34.0, -226.0), (-24.0, -258.0), (0.0, -260.0)], 2.4, INK, LineCap::Round);
    line(pm, tf, &[(34.0, -226.0), (24.0, -258.0), (0.0, -260.0)], 2.4, INK, LineCap::Round);
    collar(pm, tf, -350.0 - br);
    let sway = (beat * 0.5).sin() * 9.0;
    if sc == Scene::Cheer {
        for s in [1.0f32, -1.0] { arm(pm, tf, (s * 44.0, -332.0 - br), (s * 92.0, -350.0), (s * 116.0 + sway, -424.0 + (beat + s).sin() * 6.0), false); }
        head_at(pm, tf, head, m, (0.0, -358.0 - br), sway * 0.5);
        const C: [[u8; 3]; 5] = [[240, 96, 140], [250, 196, 72], [96, 176, 226], [120, 196, 130], [170, 136, 226]];
        for i in 0..26u32 {
            let r = |k: u32| noise(i, k);
            let ph = (t * (0.32 + r(1) * 0.22) + r(2)).fract();
            let (x, y) = ((r(3) - 0.5) * 380.0 + (ph * 9.0 + r(4) * 6.0).sin() * 14.0, -560.0 + ph * 540.0);
            let q = tf.pre_concat(Transform::from_translate(x, y)).pre_concat(Transform::from_rotate(ph * 720.0 + r(5) * 360.0));
            flat(pm, q, C[i as usize % 5], |b| { let h = 5.5 * (0.35 + 0.65 * (ph * 20.0 + r(6) * 6.0).cos().abs()); b.move_to(-7.0, -h); b.line_to(7.0, -h); b.line_to(7.0, h); b.line_to(-7.0, h); });
        }
    } else {
        arm(pm, tf, (-44.0, -332.0 - br), (-78.0, -286.0), (-30.0, -250.0), false);
        let hand = (104.0 + sway * 0.6, -404.0);
        let tip = (hand.0 + 22.0, hand.1 - 66.0);
        line(pm, tf, &[hand, tip], 4.0, [120, 110, 116], LineCap::Round);
        arm(pm, tf, (44.0, -332.0 - br), (88.0, -340.0), hand, false);
        head_at(pm, tf, head, m, (0.0, -358.0 - br), 3.0);
        // искры: каждая живёт долю секунды и летит от огонька
        for i in 0..18u32 {
            let r = |k: u32| noise(i, k + 9);
            let ph = (t * (2.2 + r(1)) + r(2)).fract();
            let a = r(3) * std::f32::consts::TAU + (t * 2.0).floor() * 0.7;
            let (d0, d1) = (8.0 + ph * 34.0, 14.0 + ph * 46.0);
            let mut q = paint([255, 214, 110]);
            q.set_color_rgba8(255, if i % 3 == 0 { 240 } else { 196 }, if i % 3 == 0 { 200 } else { 84 }, (255.0 * (1.0 - ph)) as u8);
            let mut b = PathBuilder::new();
            b.move_to(tip.0 + a.cos() * d0, tip.1 + a.sin() * d0);
            b.line_to(tip.0 + a.cos() * d1, tip.1 + a.sin() * d1 + ph * 8.0);
            if let Some(p) = b.finish() { pm.stroke_path(&p, &q, &Stroke { width: 4.0, line_cap: LineCap::Round, ..Default::default() }, tf, None); }
        }
        dot(pm, tf, tip, 9.0, [255, 206, 96]);
        dot(pm, tf, tip, 5.0, [255, 250, 226]);
    }
}

/// Нарисовать. tf переводит единицы рисунка в пиксели холста, опора — в (0, 0). t — секунд от начала сценки.
pub fn draw(pm: &mut Pixmap, tf: Transform, head: &Puppet, m: &Motion, sc: Scene, t: f32) {
    match sc {
        Scene::Lie => lie(pm, tf, head, m, t),
        Scene::Curl => curl(pm, tf, head, m, t),
        Scene::Cheer | Scene::Sparkler => cheer(pm, tf, head, m, sc, t),
        _ => seated(pm, tf, head, m, sc, t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::puppet::{Kind, Life};

    /// все сценки крупно и в настоящем размере: MIMI_SHOTS=папка
    #[test]
    fn shot() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let mut h = Puppet::new(Kind::Work, include_bytes!("../assets/img/mimi_crawl_head.png")).unwrap();
        h.top = std::env::var("MIMI_WEAR").ok().and_then(|n| crate::wear::ALL.iter().find(|i| i.id == n)).and_then(|i| crate::wear::top(i.wear));
        let all = [Scene::Pad, Scene::Cocoa, Scene::Book, Scene::Battery(12), Scene::Shield, Scene::Lie, Scene::Curl, Scene::Cheer, Scene::Sparkler];
        let mut pm = Pixmap::new(2000, 1500).unwrap();
        pm.fill(Color::from_rgba8(196, 210, 222, 255));
        for (n, sc) in all.into_iter().enumerate() {
            let mut life = Life::new(7);
            let at = if n < 5 { (200.0 + n as f32 * 400.0, 330.0) } else { ([230.0, 640.0, 1080.0, 1600.0][n - 5], if n < 7 { 700.0 } else { 960.0 }) };
            for (k, dx, dy, t) in [(1.0f32, 0.0f32, 0.0f32, 1.3f32), (0.36 / sc.zoom() * 1.2, 0.0, 0.0, 3.4)] {
                let small = k < 1.0;
                h.prepare(500.0 * k);
                let mut m = Motion::default();
                for i in 0..40 { let mut inp = Input::default(); sc.input(t - 1.0 + i as f32 / 40.0, &mut inp); m = life.step(0.025, &inp); }
                let p = if small { (120.0 + n as f32 * 210.0, 1440.0) } else { (at.0 + dx, at.1 + dy) };
                draw(&mut pm, Transform::from_translate(p.0, p.1).pre_scale(k, k), &h, &m, sc, t);
            }
        }
        pm.save_png(format!("{dir}/scenes.png")).unwrap();
    }

    #[test]
    fn mug_goes_up_and_back() { assert!(sip(0.0) == 0.0 && sip(3.5) > 0.99 && sip(4.9) < 0.01); }
}
