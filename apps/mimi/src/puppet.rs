//! Живая Mimi: рисунок гнётся по частям (голова, уши, волосы, хвост, рука, ноги, веки, зрачки, рот).
//! Кадр считается одним проходом: для каждой точки холста ищется точка рисунка, из которой её взять.
//! Все координаты частей — в единицах, где высота рисунка равна 500. Модуль общий с установщиком.

use std::arch::x86_64::*;
use tiny_skia::{Pixmap, Transform};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind { Stand, Work, Sit, Happy, Oops }

/// глаз: центр, полуоси области века, где линия закрытого глаза (вниз от центра), насколько подвижен зрачок
struct Eye { c: (f32, f32), r: (f32, f32), shut: f32, bow: f32, tilt: f32, look: f32 }
/// часть, которая качается вокруг точки: опора, центр области, полуоси
struct Part { pivot: (f32, f32), c: (f32, f32), r: (f32, f32) }
/// прядь: центр области и полуоси
struct Lock { c: (f32, f32), r: (f32, f32) }

/// хвост или рука: гнётся от опоры к концу; reach — где область кончается (в длинах), swing — размах; edge — край тела (две точки), по левую сторону от него ничего не двигается
struct Limb { pivot: (f32, f32), end: (f32, f32), wide: f32, reach: f32, swing: f32, edge: ((f32, f32), (f32, f32)) }

struct Rig {
    skin: [f32; 3],
    ink: [f32; 3],
    neck: (f32, f32),
    /// ниже этой линии голова уже не двигает рисунок
    head_end: f32,
    face: Lock,
    eyes: &'static [Eye],
    /// рот: центр, полуоси, нарисован ли открытым
    mouth: ((f32, f32), (f32, f32), bool),
    ears: [Part; 2],
    curl: Option<Part>,
    locks: &'static [Lock],
    tail: Option<Limb>,
    arm: Option<Part>,
    paw: Option<Limb>,
    chest: Lock,
    /// руки для шага: плечо, центр рукава, полуоси
    sleeves: Option<[Part; 2]>,
    /// ноги: с какой высоты начинаются, граница между ними вверху и внизу
    legs: Option<(f32, f32, f32)>,
}

const fn eye(cx: f32, cy: f32, rx: f32, ry: f32, shut: f32, bow: f32, tilt: f32, look: f32) -> Eye { Eye { c: (cx, cy), r: (rx, ry), shut, bow, tilt, look } }
const fn part(px: f32, py: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> Part { Part { pivot: (px, py), c: (cx, cy), r: (rx, ry) } }
const fn lock(cx: f32, cy: f32, rx: f32, ry: f32) -> Lock { Lock { c: (cx, cy), r: (rx, ry) } }

static STAND: Rig = Rig {
    skin: [236.0, 191.0, 157.0], ink: [8.0, 6.0, 8.0], neck: (86.0, 116.0), head_end: 136.0,
    face: lock(80.0, 85.0, 44.0, 36.0),
    eyes: &[eye(58.8, 82.0, 13.8, 12.6, 4.5, 5.0, 0.0, 3.0), eye(96.2, 78.0, 15.4, 13.6, 4.5, 5.0, 0.0, 3.2)],
    mouth: ((78.0, 102.0), (8.5, 6.0), false),
    ears: [part(42.0, 18.0, 32.0, 32.0, 20.0, 27.0), part(103.0, 8.0, 115.0, 22.0, 26.0, 24.0)],
    curl: None,
    locks: &[lock(8.0, 72.0, 30.0, 34.0), lock(28.0, 112.0, 36.0, 26.0), lock(166.0, 58.0, 30.0, 26.0), lock(50.0, 126.0, 20.0, 16.0)],
    tail: Some(Limb { pivot: (143.0, 258.0), end: (162.0, 210.0), wide: 34.0, reach: 1.4, swing: 1.0, edge: ((144.0, 264.0), (128.0, 205.0)) }),
    arm: None,
    paw: None,
    chest: lock(80.0, 175.0, 95.0, 80.0),
    sleeves: None,
    legs: None,
};
static WORK: Rig = Rig {
    skin: [237.0, 192.0, 157.0], ink: [8.0, 6.0, 8.0], neck: (108.0, 134.0), head_end: 158.0,
    face: lock(98.0, 100.0, 48.0, 34.0),
    eyes: &[eye(73.0, 98.5, 17.0, 10.0, 3.0, 4.0, 0.06, 2.2), eye(121.0, 97.0, 17.5, 11.0, 3.0, 4.0, -0.04, 2.2)],
    mouth: ((100.0, 121.5), (10.0, 8.0), true),
    ears: [part(62.0, 32.0, 49.0, 50.0, 20.0, 27.0), part(114.0, 26.0, 128.0, 44.0, 28.0, 25.0)],
    curl: Some(part(97.0, 24.0, 90.0, 8.0, 24.0, 20.0)),
    locks: &[lock(12.0, 68.0, 26.0, 26.0), lock(16.0, 124.0, 32.0, 28.0), lock(30.0, 30.0, 20.0, 20.0), lock(174.0, 30.0, 22.0, 22.0), lock(190.0, 116.0, 32.0, 30.0), lock(182.0, 60.0, 20.0, 20.0)],
    tail: Some(Limb { pivot: (127.0, 281.0), end: (180.0, 279.0), wide: 36.0, reach: 1.4, swing: 1.0, edge: ((126.0, 266.0), (152.0, 266.0)) }),
    arm: Some(part(38.0, 178.0, 42.0, 160.0, 22.0, 24.0)),
    paw: None,
    chest: lock(95.0, 200.0, 105.0, 80.0),
    sleeves: Some([part(62.0, 160.0, 28.0, 194.0, 44.0, 56.0), part(146.0, 166.0, 146.0, 218.0, 48.0, 64.0)]),
    legs: Some((286.0, 71.0, 97.0)),
};
static SIT: Rig = Rig {
    skin: [238.0, 191.0, 165.0], ink: [12.0, 6.0, 16.0], neck: (266.0, 256.0), head_end: 292.0,
    face: lock(265.0, 195.0, 110.0, 80.0),
    eyes: &[eye(217.0, 195.0, 34.0, 27.0, 7.0, 10.0, 0.48, 5.0), eye(312.0, 181.0, 30.0, 30.0, 11.0, 9.0, -0.12, 5.0)],
    mouth: ((266.0, 238.0), (19.0, 10.0), false),
    ears: [part(190.0, 60.0, 172.0, 96.0, 48.0, 58.0), part(300.0, 44.0, 326.0, 90.0, 60.0, 62.0)],
    curl: Some(part(232.0, 30.0, 216.0, 12.0, 34.0, 26.0)),
    locks: &[lock(72.0, 186.0, 70.0, 50.0), lock(120.0, 60.0, 34.0, 34.0), lock(112.0, 240.0, 50.0, 34.0), lock(466.0, 140.0, 80.0, 60.0), lock(430.0, 246.0, 60.0, 40.0), lock(366.0, 24.0, 34.0, 34.0)],
    tail: Some(Limb { pivot: (308.0, 424.0), end: (416.0, 372.0), wide: 56.0, reach: 1.4, swing: 0.6, edge: ((300.0, 420.0), (376.0, 388.0)) }),
    arm: None,
    paw: None,
    chest: lock(270.0, 330.0, 170.0, 90.0),
    sleeves: None,
    legs: None,
};
static HAPPY: Rig = Rig {
    skin: [250.0, 196.0, 158.0], ink: [74.0, 40.0, 40.0], neck: (160.0, 228.0), head_end: 262.0,
    face: lock(155.0, 165.0, 80.0, 66.0),
    eyes: &[eye(117.0, 152.0, 25.5, 30.5, 8.0, 9.0, 0.0, 5.0)],
    mouth: ((152.0, 206.0), (12.0, 12.0), true),
    ears: [part(110.0, 22.0, 88.0, 46.0, 42.0, 40.0), part(206.0, 22.0, 236.0, 46.0, 42.0, 42.0)],
    curl: None,
    locks: &[lock(12.0, 125.0, 36.0, 40.0), lock(14.0, 196.0, 50.0, 34.0), lock(60.0, 246.0, 44.0, 26.0), lock(42.0, 32.0, 26.0, 26.0), lock(300.0, 60.0, 34.0, 32.0), lock(318.0, 160.0, 40.0, 30.0), lock(298.0, 238.0, 40.0, 30.0), lock(236.0, 262.0, 26.0, 22.0)],
    tail: None,
    arm: None,
    paw: Some(Limb { pivot: (212.0, 322.0), end: (296.0, 410.0), wide: 46.0, reach: 1.8, swing: 1.0, edge: ((232.0, 440.0), (206.0, 318.0)) }),
    chest: lock(155.0, 340.0, 130.0, 90.0),
    sleeves: None,
    legs: None,
};
static OOPS: Rig = Rig {
    skin: [246.0, 195.0, 155.0], ink: [10.0, 7.0, 8.0], neck: (231.9, 265.1), head_end: 296.3,
    face: lock(231.9, 182.6, 87.2, 72.0),
    eyes: &[eye(186.4, 170.3, 31.3, 29.4, 10.4, 7.6, 0.0, 4.7), eye(277.4, 170.3, 31.3, 29.4, 10.4, 7.6, 0.0, 4.7)],
    mouth: ((231.9, 232.8), (19.9, 15.2), true),
    ears: [part(182.6, 43.4, 160.8, 69.9, 37.9, 39.8), part(284.0, 43.4, 305.8, 69.9, 37.9, 39.8)],
    curl: None,
    locks: &[lock(68.9, 160.8, 47.4, 32.2), lock(92.6, 83.2, 32.2, 26.5), lock(102.1, 236.6, 37.9, 28.4), lock(376.8, 71.8, 28.4, 32.2), lock(386.3, 168.4, 41.7, 37.9), lock(357.9, 240.4, 37.9, 32.2)],
    tail: None,
    arm: None,
    paw: None,
    chest: lock(230.0, 376.8, 142.1, 85.3),
    sleeves: None,
    legs: None,
};

/// откуда растут уши: между ними надевают наряды
#[allow(dead_code)]
pub fn ears(k: Kind) -> [(f32, f32); 2] { let r = rig(k); [r.ears[0].pivot, r.ears[1].pivot] }

/// где сидит шапка: середина её края и половина ширины, левая сторона, правая
fn brim(k: Kind) -> [(f32, f32); 2] {
    match k {
        Kind::Stand => [(38.0, 25.0), (108.0, 14.0)], Kind::Work => [(54.0, 33.0), (128.0, 27.0)], Kind::Sit => [(160.0, 74.0), (330.0, 54.0)],
        Kind::Happy => [(92.0, 38.0), (224.0, 38.0)], Kind::Oops => [(166.0, 46.0), (300.0, 46.0)],
    }
}
/// где шея: по этим двум точкам ложится шарф
fn throat(k: Kind) -> [(f32, f32); 2] {
    match k {
        Kind::Stand => [(62.0, 123.0), (112.0, 119.0)], Kind::Work => [(78.0, 142.0), (130.0, 142.0)], Kind::Sit => [(214.0, 268.0), (330.0, 264.0)],
        Kind::Happy => [(108.0, 246.0), (196.0, 246.0)], Kind::Oops => [(186.0, 272.0), (278.0, 272.0)],
    }
}

/// вещь поверх рисунка (шапка, шарф): своя функция рисования и номер вещи для неё.
/// Рисует в квадрате от -1 до 1: ноль — середина края шапки или шеи, единица — половина её ширины
#[derive(Clone, Copy)]
pub struct Top { pub neck: bool, pub id: u8, pub draw: fn(&mut Pixmap, Transform, u8) }

fn rig(k: Kind) -> &'static Rig { match k { Kind::Stand => &STAND, Kind::Work => &WORK, Kind::Sit => &SIT, Kind::Happy => &HAPPY, Kind::Oops => &OOPS } }

/// положение всех частей на один кадр (углы в градусах, сдвиги в единицах рисунка)
#[derive(Clone, Copy, Default, Debug)]
pub struct Motion {
    pub head: f32,
    pub nod: (f32, f32),
    pub look: (f32, f32),
    /// 0 — открыты, 1 — закрыты
    pub lids: [f32; 2],
    /// закрытые глаза дугой вверх (радость), иначе вниз (сон, моргание)
    pub joy: bool,
    pub ears: [f32; 2],
    pub hair: (f32, f32),
    pub tail: f32,
    pub breath: f32,
    pub talk: f32,
    pub arm: f32,
    /// шаг: фаза в радианах и размах
    pub step: (f32, f32),
}

impl Motion {
    /// насколько (в единицах рисунка) сместилась самая заметная из частей с прошлого кадра
    pub fn moved(&self, o: &Motion) -> f32 {
        // угол в градусах умножен на длину части: столько проходит её край
        let d = |a: f32, b: f32, k: f32| (a - b).abs() * k;
        [
            d(self.head, o.head, 1.8), d(self.nod.0, o.nod.0, 1.0), d(self.nod.1, o.nod.1, 1.0), d(self.look.0, o.look.0, 3.2), d(self.look.1, o.look.1, 3.2),
            d(self.lids[0], o.lids[0], 26.0), d(self.lids[1], o.lids[1], 26.0), d(self.ears[0], o.ears[0], 0.7), d(self.ears[1], o.ears[1], 0.7),
            d(self.hair.0, o.hair.0, 1.0), d(self.hair.1, o.hair.1, 1.0), d(self.tail, o.tail, 1.0), d(self.breath, o.breath, 2.0), d(self.talk, o.talk, 12.0), d(self.arm, o.arm, 0.9),
        ].into_iter().fold(0.0, f32::max)
    }
}

#[derive(Clone, Copy, Default)]
struct Spring { x: f32, v: f32 }
impl Spring {
    fn go(&mut self, to: f32, k: f32, damp: f32, dt: f32) -> f32 {
        let n = (dt / 0.008).ceil().clamp(1.0, 16.0);
        let h = dt / n;
        for _ in 0..n as i32 { self.v += ((to - self.x) * k - self.v * damp) * h; self.x += self.v * h; }
        self.x
    }
}

/// что сейчас происходит с Mimi: из этого получаются движения
#[derive(Clone, Copy)]
pub struct Input {
    /// куда смотреть, -1..1 по каждой оси (в системе рисунка); None — смотрит по сторонам сама
    pub look: Option<(f32, f32)>,
    pub talk: bool,
    /// 0 — хвост почти спокоен, 1 — виляет изо всех сил
    pub joy: f32,
    pub asleep: bool,
    /// счастливо зажмурилась
    pub squint: bool,
    pub wave: bool,
    /// идёт: фаза шага в радианах
    pub walk: Option<f32>,
    /// скорость перемещения Mimi, единиц рисунка в секунду (волосы и уши отстают)
    pub vel: (f32, f32),
    pub dance: Option<f32>,
}
impl Default for Input {
    fn default() -> Self { Input { look: None, talk: false, joy: 0.2, asleep: false, squint: false, wave: false, walk: None, vel: (0.0, 0.0), dance: None } }
}

/// пружины и ритм: переживают смену позы, поэтому движения не обрываются
pub struct Life {
    t: f32,
    rnd: u32,
    head: Spring, nodx: Spring, nody: Spring, lx: Spring, ly: Spring,
    ear: [Spring; 2], hx: Spring, hy: Spring, tail: Spring, arm: Spring, lid: [Spring; 2], stepk: Spring,
    blink_at: f32, blink_t: f32, twice: bool, wink: bool,
    twitch_at: f32, twitch: usize,
    glance_at: f32, glance: (f32, f32),
    tilt_at: f32, tilt: f32,
    joy: f32, wag: f32,
    talk: f32,
}

/// путь за полный цикл шага, в единицах рисунка: на столько ступня уходит назад, поэтому не скользит
pub const STRIDE: f32 = 104.0;

impl Life {
    pub fn new(seed: u32) -> Self {
        Life {
            t: 0.0, rnd: seed | 1, head: Default::default(), nodx: Default::default(), nody: Default::default(), lx: Default::default(), ly: Default::default(),
            ear: Default::default(), hx: Default::default(), hy: Default::default(), tail: Default::default(), arm: Default::default(), lid: Default::default(), stepk: Default::default(),
            blink_at: 1.6, blink_t: -1.0, twice: false, wink: false, twitch_at: 3.0, twitch: 0, glance_at: 2.5, glance: (0.0, 0.0), tilt_at: 4.0, tilt: 0.0, joy: 0.0, wag: 0.0, talk: 0.0,
        }
    }

    fn r(&mut self) -> f32 {
        self.rnd ^= self.rnd << 13; self.rnd ^= self.rnd >> 17; self.rnd ^= self.rnd << 5;
        (self.rnd % 10007) as f32 / 10007.0
    }

    /// подмигнуть
    pub fn wink(&mut self) { self.blink_t = 0.0; self.wink = true; }
    /// толчок: приземление, прыжок — волосы и уши подпрыгивают
    pub fn bump(&mut self, k: f32) { self.hy.v += 220.0 * k; self.ear[0].v += 260.0 * k; self.ear[1].v -= 260.0 * k; self.nody.v += 60.0 * k; }

    pub fn step(&mut self, dt: f32, i: &Input) -> Motion {
        let dt = dt.clamp(0.0, 0.12);
        self.t += dt;
        let t = self.t;
        // взгляд: за курсором, а без него — по сторонам
        if t > self.glance_at {
            self.glance = if self.r() < 0.45 { (0.0, 0.0) } else { (self.r() * 1.6 - 0.8, self.r() * 0.9 - 0.45) };
            self.glance_at = t + 1.4 + self.r() * 3.6;
        }
        let look = if i.asleep { (0.0, 0.4) } else { i.look.unwrap_or(self.glance) };
        // глаза прыгают быстро, голова догоняет
        let lx = self.lx.go(look.0, 420.0, 34.0, dt);
        let ly = self.ly.go(look.1, 420.0, 34.0, dt);
        if t > self.tilt_at { self.tilt = if self.r() < 0.5 { 0.0 } else { self.r() * 7.0 - 3.5 }; self.tilt_at = t + 4.0 + self.r() * 6.0; }
        let mut head_to = look.0 * 2.6 + (t * 0.9).sin() * 0.7 + if i.asleep { 5.0 + (t * 1.1).sin() * 1.5 } else { self.tilt };
        if i.talk { head_to += (t * 5.1).sin() * 1.4; }
        if let Some(b) = i.dance { head_to = (b * 0.5).sin() * 7.0; }
        if let Some(w) = i.walk { head_to = 1.5 + (w - 0.5).cos() * 2.4; }
        let head = self.head.go(head_to, 60.0, 9.0, dt);
        let nx = self.nodx.go(look.0 * 2.0, 70.0, 12.0, dt);
        let ny = self.nody.go(look.1 * 2.2 + if i.asleep { 4.0 } else { 0.0 } + if i.talk { (t * 9.7).sin() * 0.7 } else { 0.0 } + i.walk.map_or(0.0, |w| (w * 2.0 - 0.8).cos() * 1.8), 90.0, 12.0, dt);
        // волосы отстают от головы и от самой Mimi
        let vx = i.vel.0.clamp(-900.0, 900.0);
        let vy = i.vel.1.clamp(-1400.0, 1400.0);
        let hx = self.hx.go(-self.head.v * 0.10 - vx * 0.020 + (t * 1.3).sin() * 0.9, 95.0, 6.0, dt).clamp(-14.0, 14.0);
        let hy = self.hy.go(-vy * 0.016 + (t * 1.7).sin() * 0.6 - i.walk.map_or(0.0, |w| (w * 2.0).cos() * 4.5), 110.0, 6.5, dt).clamp(-16.0, 14.0);
        // уши: пружинят и иногда подёргиваются
        if t > self.twitch_at && !i.asleep {
            self.twitch = if self.r() < 0.5 { 0 } else { 1 };
            let kick = 170.0 + self.r() * 120.0;
            let both = self.r() < 0.25;
            for k in 0..2 { if both || k == self.twitch { self.ear[k].v += if k == 0 { kick } else { -kick }; } }
            self.twitch_at = t + 3.0 + self.r() * 6.0;
        }
        let up = i.joy * 4.0 - vy * 0.012;
        let droop = if i.asleep { -5.0 } else { 0.0 };
        let e0 = self.ear[0].go(up + droop - self.head.v * 0.05 - vx * 0.008, 230.0, 11.0, dt).clamp(-13.0, 14.0);
        let e1 = self.ear[1].go(-up - droop - self.head.v * 0.05 - vx * 0.008, 230.0, 11.0, dt).clamp(-14.0, 13.0);
        // хвост: чем радостнее, тем быстрее и шире
        self.joy += (i.joy - self.joy) * (1.0 - (-dt * 3.0).exp());
        self.wag += dt * (2.0 + 13.0 * self.joy);
        let amp = if i.asleep { 2.0 } else { 6.0 + 15.0 * self.joy };
        let tail = self.tail.go(self.wag.sin() * amp - vx * 0.03, 260.0, 18.0, dt).clamp(-30.0, 30.0);
        // веки
        if t > self.blink_at && self.blink_t < 0.0 && !i.asleep { self.blink_t = 0.0; self.wink = false; self.twice = self.r() < 0.2; }
        let mut lid = 0.0;
        if self.blink_t >= 0.0 {
            self.blink_t += dt;
            let b = self.blink_t;
            let hold = if self.wink { 0.55 } else { 0.045 };
            lid = if b < 0.075 { b / 0.075 } else if b < 0.075 + hold { 1.0 } else { 1.0 - (b - 0.075 - hold) / 0.13 };
            if lid <= 0.0 {
                lid = 0.0; self.blink_t = -1.0;
                self.blink_at = if self.twice { self.twice = false; t + 0.12 } else { t + 1.8 + self.r() * 3.8 };
            }
        }
        let base = if i.asleep || i.squint { 1.0 } else { 0.0 };
        let sl = [self.lid[0].go(base, 260.0, 30.0, dt), self.lid[1].go(base, 260.0, 30.0, dt)];
        let lids = [sl[0].max(lid).clamp(0.0, 1.0), sl[1].max(if self.wink { 0.0 } else { lid }).clamp(0.0, 1.0)];
        // рот: слоги разной силы
        let syl = ((t * 11.0).sin() * 0.5 + 0.5) * (0.55 + 0.45 * (t * 3.7).sin().abs());
        self.talk += (if i.talk { syl } else { 0.0 } - self.talk) * (1.0 - (-dt * 26.0).exp());
        let arm = self.arm.go(if i.walk.is_some() { 0.0 } else if i.wave { (t * 11.0).sin() * 13.0 } else if let Some(b) = i.dance { b.sin() * 6.0 } else { (t * 1.5).sin() * 0.8 }, 210.0, 15.0, dt);
        let sk = self.stepk.go(if i.walk.is_some() { 1.0 } else { 0.0 }, 120.0, 20.0, dt).clamp(0.0, 1.0);
        let breath = (t * if i.asleep { 1.3 } else { 2.1 + 1.4 * i.joy }).sin();
        Motion {
            head, nod: (nx, ny), look: (lx, ly), lids, joy: (i.squint || self.wink) && !i.asleep, ears: [e0, e1], hair: (hx, hy), tail,
            breath: breath * if i.asleep { 1.5 } else { 1.0 }, talk: self.talk, arm, step: (i.walk.unwrap_or(0.0), sk),
        }
    }
}

pub struct Puppet { pub kind: Kind, rig: &'static Rig, w: f32, src: Pixmap, tex: Pixmap, k: f32, occ: Vec<bool>, ow: usize,
    /// рука: исходный рисунок и уменьшенный
    hand: Option<(Pixmap, Pixmap)>,
    pub top: Option<Top>,
}

fn smooth(x: f32) -> f32 { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) }
/// 1 в центре эллипса, 0 на краю
fn bell(p: (f32, f32), c: (f32, f32), r: (f32, f32)) -> f32 {
    let (a, b) = ((p.0 - c.0) / r.0, (p.1 - c.1) / r.1);
    let d = a * a + b * b;
    if d >= 1.0 { 0.0 } else { (1.0 - d) * (1.0 - d) }
}
/// 1 внутри области, мягкий спад у края
fn plate(p: (f32, f32), c: (f32, f32), r: (f32, f32)) -> f32 {
    let (a, b) = ((p.0 - c.0) / r.0, (p.1 - c.1) / r.1);
    smooth((1.0 - (a * a + b * b).sqrt()) / 0.5)
}
fn unrot(p: (f32, f32), o: (f32, f32), deg: f32) -> (f32, f32) {
    let (s, c) = (-deg.to_radians()).sin_cos();
    let (x, y) = (p.0 - o.0, p.1 - o.1);
    (o.0 + x * c - y * s, o.1 + x * s + y * c)
}

const CELL: f32 = 8.0;
/// клетка карты непустых мест рисунка
const OCC: f32 = 10.0;

/// большое уменьшение — усреднением, чтобы тонкие линии не рвались
fn shrink(src: &Pixmap, want: f32) -> Pixmap {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let k = sh as f32 / want;
    let (dw, dh) = (((sw as f32 / k).ceil() as usize).max(1), want.max(1.0) as usize);
    let s = src.data();
    let mut out = Pixmap::new(dw as u32, dh as u32).unwrap();
    let d = out.data_mut();
    for y in 0..dh { for x in 0..dw {
        let (x0, x1) = (x as f32 * k, (x + 1) as f32 * k);
        let (y0, y1) = (y as f32 * k, (y + 1) as f32 * k);
        let mut a = [0.0f32; 4]; let mut n = 0.0;
        for yy in y0 as usize..(y1.ceil() as usize).min(sh) { for xx in x0 as usize..(x1.ceil() as usize) {
            let f = ((x1.min(xx as f32 + 1.0) - x0.max(xx as f32)) * (y1.min(yy as f32 + 1.0) - y0.max(yy as f32))).max(0.0);
            n += f;
            if xx < sw { let i = (yy * sw + xx) * 4; for c in 0..4 { a[c] += s[i + c] as f32 * f; } }
        } }
        let i = (y * dw + x) * 4;
        for c in 0..4 { d[i + c] = (a[c] / n.max(1e-4) + 0.5) as u8; }
    } }
    out
}

/// запястье, вокруг которого машет рука отдельным слоем
const WRIST: (f32, f32) = (140.0, 91.0);

impl Puppet {
    pub fn new(kind: Kind, png: &[u8]) -> Option<Puppet> {
        Some(Self::from_pixmap(kind, Pixmap::decode_png(png).ok()?))
    }

    pub fn from_pixmap(kind: Kind, src: Pixmap) -> Puppet {
        let w = src.width() as f32 * 500.0 / src.height() as f32;
        // где в рисунке вообще что-то есть (с запасом в клетку): пустое место не считаем
        let (ow, oh) = ((w / OCC) as usize + 3, (500.0 / OCC) as usize + 3);
        let mut occ = vec![false; ow * oh];
        let k = 500.0 / src.height() as f32;
        for (i, px) in src.data().chunks_exact(4).enumerate() {
            if px[3] < 8 { continue; }
            let (x, y) = ((((i as u32 % src.width()) as f32 * k) / OCC) as usize + 1, (((i as u32 / src.width()) as f32 * k) / OCC) as usize + 1);
            for yy in y - 1..=(y + 1).min(oh - 1) { for xx in x - 1..=(x + 1).min(ow - 1) { occ[yy * ow + xx] = true; } }
        }
        Puppet { kind, rig: rig(kind), w, tex: src.clone(), src, k: 0.0, occ, ow, hand: None, top: None }
    }

    /// рука отдельным рисунком того же размера: машет, не задевая волос за ней
    pub fn with_hand(mut self, png: &[u8]) -> Puppet {
        self.hand = Pixmap::decode_png(png).ok().map(|p| (p.clone(), p));
        self
    }

    fn draw_hand(&self, pm: &mut Pixmap, tf: Transform, m: &Motion, opacity: f32, c: (i32, i32, i32, i32)) {
        let Some((_, tex)) = &self.hand else { return };
        // запястье едет вместе с рукавом
        let q = self.back(WRIST, m);
        let t = tf.pre_translate(WRIST.0 * 2.0 - q.0, WRIST.1 * 2.0 - q.1).pre_concat(Transform::from_rotate(m.arm)).pre_translate(-WRIST.0, -WRIST.1);
        let Some(inv) = t.invert() else { return };
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (a, b) in [(112.0, 46.0), (156.0, 46.0), (112.0, 102.0), (156.0, 102.0)] {
            let (x, y) = (t.sx * a + t.kx * b + t.tx, t.ky * a + t.sy * b + t.ty);
            x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y);
        }
        let (x0, y0, x1, y1) = ((x0 as i32 - 1).max(c.0), (y0 as i32 - 1).max(c.1), (x1 as i32 + 2).min(c.2), (y1 as i32 + 2).min(c.3));
        let (tw, th) = (tex.width() as i32, tex.height() as i32);
        let k = th as f32 / 500.0;
        let (w, src) = (pm.width() as i32, tex.data());
        let d = pm.data_mut();
        for y in y0..y1 { for x in x0..x1 {
            let mut a = [0.0f32; 4];
            for (dx, dy) in [(0.28, 0.3), (0.72, 0.7)] {
                let (fx, fy) = (x as f32 + dx, y as f32 + dy);
                let (u, v) = ((inv.sx * fx + inv.kx * fy + inv.tx) * k - 0.5, (inv.ky * fx + inv.sy * fy + inv.ty) * k - 0.5);
                let (iu, iv) = (u.floor(), v.floor());
                let (au, av) = (u - iu, v - iv);
                for (ox, oy, f) in [(0, 0, (1.0 - au) * (1.0 - av)), (1, 0, au * (1.0 - av)), (0, 1, (1.0 - au) * av), (1, 1, au * av)] {
                    let (px, py) = (iu as i32 + ox, iv as i32 + oy);
                    if px < 0 || py < 0 || px >= tw || py >= th { continue; }
                    let i = ((py * tw + px) * 4) as usize;
                    for n in 0..4 { a[n] += src[i + n] as f32 * f * 0.5; }
                }
            }
            if a[3] < 0.5 { continue; }
            let i = ((y * w + x) * 4) as usize;
            let rest = 1.0 - a[3] * opacity / 255.0;
            for n in 0..4 { d[i + n] = (a[n] * opacity + d[i + n] as f32 * rest + 0.5).min(255.0) as u8; }
            let ma = d[i + 3];
            for n in 0..3 { d[i + n] = d[i + n].min(ma); }
        } }
    }

    fn solid(&self, p: (f32, f32)) -> bool {
        let (x, y) = (p.0 / OCC + 1.0, p.1 / OCC + 1.0);
        if x < 0.0 || y < 0.0 { return false; }
        let (x, y) = (x as usize, y as usize);
        x < self.ow && self.occ.get(y * self.ow + x).copied().unwrap_or(false)
    }

    /// ширина и высота в единицах рисунка
    pub fn size(&self) -> (f32, f32) { (self.w, 500.0) }

    /// какой высоты в пикселях будет рисунок: под неё готовится уменьшенная копия
    pub fn prepare(&mut self, h_px: f32) {
        let want = (h_px * 1.5).round();
        if (self.k - want).abs() < 1.0 { return; }
        self.k = want;
        if want >= self.src.height() as f32 * 0.92 {
            self.tex = self.src.clone();
            if let Some(h) = &mut self.hand { h.1 = h.0.clone(); }
            return;
        }
        self.tex = shrink(&self.src, want);
        if let Some(h) = &mut self.hand { h.1 = shrink(&h.0, want); }
    }

    /// точка рисунка, которая видна в точке p
    fn back(&self, p: (f32, f32), m: &Motion) -> (f32, f32) {
        let r = self.rig;
        let mut p = p;
        // Шаг всем телом. Фаза: sin > 0 — первая нога впереди. Таз ходит за опорной ногой, плечи и руки — навстречу ногам,
        // корпус приседает, когда ноги врозь, и поднимается на прямой ноге.
        if let (Some((y0, x0, x1)), true) = (r.legs, m.step.1 > 0.0) {
            let (sn, cs) = m.step.0.sin_cos();
            let k = m.step.1;
            // 0 у ступней, 1 от бёдер и выше
            let up = smooth((500.0 - p.1) / (500.0 - y0));
            p.1 -= sn.abs() * 10.0 * k * up;
            // таз и плечи: наклоны в разные стороны вокруг талии
            let waist = (100.0, 236.0);
            let hip = bell(p, (92.0, 272.0), (130.0, 74.0));
            if hip > 0.0 { p.0 -= cs * 7.0 * k * hip; p.1 -= (p.0 - 92.0) * 0.075 * cs * k * hip; }
            let top = smooth((waist.1 - p.1) / 70.0);
            if top > 0.0 { p = unrot(p, waist, -cs * 4.6 * k * top); p.0 -= (p.0 - 98.0) * 0.045 * sn * k * top * smooth((p.1 - 120.0) / 50.0); }
            if let Some(arms) = &r.sleeves {
                for (i, a) in arms.iter().enumerate() {
                    let w = plate(p, a.c, a.r);
                    if w > 0.0 { p = unrot(p, a.pivot, if i == 0 { sn * 24.0 } else { sn * 11.0 } * k * w); }
                }
            }
            if p.1 > y0 {
                let f = ((p.1 - y0) / (500.0 - y0)).min(1.0);
                let edge = x0 + (x1 - x0) * f;
                let first = p.0 < edge;
                let (s1, c1) = if first { (sn, cs) } else { (-sn, -cs) };
                // нога в воздухе, пока идёт вперёд: колено сгибается, ступня поднимается
                let lift = c1.max(0.0);
                let knee = (f * std::f32::consts::PI).sin();
                let q = (p.0 - (s1 * 26.0 * f + lift * 11.0 * knee) * k, p.1 + lift * 34.0 * f * f * k);
                // соседняя нога сюда попасть не должна
                p = if (q.0 < x0 + (x1 - x0) * ((q.1 - y0) / (500.0 - y0)).clamp(0.0, 1.0)) == first { q } else { (edge, 560.0) };
            }
        }
        // хвост и лапа
        for (l, deg) in [(&r.tail, m.tail), (&r.paw, m.arm * 1.3)] {
            let Some(t) = l else { continue };
            let (dx, dy) = (t.end.0 - t.pivot.0, t.end.1 - t.pivot.1);
            let l = (dx * dx + dy * dy).sqrt();
            let (ux, uy) = (dx / l, dy / l);
            let (a, b) = ((p.0 - t.pivot.0) * ux + (p.1 - t.pivot.1) * uy, (p.0 - t.pivot.0) * uy - (p.1 - t.pivot.1) * ux);
            if a <= 0.0 { continue; }
            let (e0, e1) = t.edge;
            let (ex, ey) = (e1.0 - e0.0, e1.1 - e0.1);
            let el = (ex * ex + ey * ey).sqrt();
            let side = ((p.1 - e0.1) * ex - (p.0 - e0.0) * ey) / el;
            let w = smooth(a / l) * smooth((t.wide * 1.2 - b.abs()) / (t.wide * 0.2)) * smooth((l * t.reach - a) / (l * 0.25)) * smooth(side / (l * 0.16));
            if w > 0.0 {
                p = unrot(p, t.pivot, deg * t.swing * w);
                // поворот не должен захватить кусок тела: возвращаем точку за его край
                let s = ((p.1 - e0.1) * ex - (p.0 - e0.0) * ey) / el;
                let min = (side * 0.4).min(l * 0.06);
                if s < min { p = (p.0 - ey / el * (min - s), p.1 + ex / el * (min - s)); }
            }
        }
        // дыхание: грудь и плечи
        let c = &r.chest;
        let b = bell(p, c.c, c.r);
        if b > 0.0 { p = (p.0 - (p.0 - c.c.0) * 0.022 * m.breath * b, p.1); }
        let hip = c.c.1 + c.r.1;
        if p.1 < hip { p.1 += m.breath * 1.7 * smooth((hip - p.1) / c.r.1); }
        // рука
        if let Some(a) = &r.arm {
            let w = plate(p, a.c, a.r);
            if w > 0.0 { p = unrot(p, a.pivot, m.arm * w); }
        }
        // голова: наклон вокруг шеи
        let hw = smooth((r.head_end - p.1) / (r.head_end - r.neck.1) * 0.75);
        if hw > 0.0 {
            p = unrot(p, r.neck, m.head * hw);
            p = (p.0 - m.nod.0 * hw, p.1 - m.nod.1 * hw);
            // лицо сдвигается сильнее волос: голова будто поворачивается
            let f = bell(p, r.face.c, r.face.r);
            let g = r.face.r.0 / 44.0;
            if f > 0.0 { p = (p.0 - m.look.0 * 1.6 * g * f, p.1 - m.look.1 * 1.3 * g * f); }
            for (i, e) in r.ears.iter().enumerate() {
                let w = plate(p, e.c, e.r);
                if w > 0.0 { p = unrot(p, e.pivot, m.ears[i] * w); }
            }
            if let Some(q) = &r.curl { let w = plate(p, q.c, q.r); if w > 0.0 { p = unrot(p, q.pivot, m.hair.0 * 2.2 * w); } }
        }
        for (i, l) in r.locks.iter().enumerate() {
            let w = bell(p, l.c, l.r);
            if w > 0.0 {
                let g = l.r.0 / 30.0;
                let s = if i % 2 == 0 { 1.0 } else { 0.8 };
                p = (p.0 - m.hair.0 * g * s * w * 0.9, p.1 - m.hair.1 * g * s * w * 0.9);
            }
        }
        p
    }

    fn tex_at(&self, x: f32, y: f32, k: f32) -> [f32; 4] {
        let mut o = [0.0f32; 4];
        // SSE2 есть у любого 64-битного процессора
        unsafe { _mm_storeu_ps(o.as_mut_ptr(), self.tex4(x, y, k)); }
        o
    }

    /// цвет рисунка в точке, все четыре канала сразу: это самая частая операция кадра
    #[inline(always)]
    fn tex4(&self, x: f32, y: f32, k: f32) -> __m128 {
        let (w, h) = (self.tex.width() as i32, self.tex.height() as i32);
        // сдвиг на 8 вместо floor: координаты не меньше -1, а приведение к целому просто отбрасывает дробь
        let (fx, fy) = (x * k + 7.5, y * k + 7.5);
        if !(fx >= 7.0 && fy >= 7.0 && fx <= w as f32 + 8.0 && fy <= h as f32 + 8.0) { return unsafe { _mm_setzero_ps() }; }
        let (ix, iy) = (fx as i32, fy as i32);
        let (ax, ay) = (fx - ix as f32, fy - iy as f32);
        let (ix, iy) = (ix - 8, iy - 8);
        if ix < 0 || iy < 0 || ix + 1 >= w || iy + 1 >= h { return self.rim(ix, iy, ax, ay); }
        let i = ((iy * w + ix) * 4) as usize;
        let j = i + w as usize * 4;
        let d = self.tex.data();
        let (a, b): (&[u8; 8], &[u8; 8]) = (d[i..i + 8].try_into().unwrap(), d[j..j + 8].try_into().unwrap());
        unsafe {
            let z = _mm_setzero_si128();
            let (a, b) = (_mm_loadl_epi64(a.as_ptr() as _), _mm_loadl_epi64(b.as_ptr() as _));
            let (a, b) = (_mm_unpacklo_epi8(a, z), _mm_unpacklo_epi8(b, z));
            let f = |v: __m128i, k: f32| _mm_mul_ps(_mm_cvtepi32_ps(v), _mm_set1_ps(k));
            _mm_add_ps(
                _mm_add_ps(f(_mm_unpacklo_epi16(a, z), (1.0 - ax) * (1.0 - ay)), f(_mm_unpackhi_epi16(a, z), ax * (1.0 - ay))),
                _mm_add_ps(f(_mm_unpacklo_epi16(b, z), (1.0 - ax) * ay), f(_mm_unpackhi_epi16(b, z), ax * ay)),
            )
        }
    }

    /// то же у края рисунка: часть соседних точек уже за ним
    #[cold]
    fn rim(&self, ix: i32, iy: i32, ax: f32, ay: f32) -> __m128 {
        let (w, h) = (self.tex.width() as i32, self.tex.height() as i32);
        let d = self.tex.data();
        let mut o = [0.0f32; 4];
        for (dx, dy, f) in [(0, 0, (1.0 - ax) * (1.0 - ay)), (1, 0, ax * (1.0 - ay)), (0, 1, (1.0 - ax) * ay), (1, 1, ax * ay)] {
            let (xx, yy) = (ix + dx, iy + dy);
            if xx < 0 || yy < 0 || xx >= w || yy >= h { continue; }
            let i = ((yy * w + xx) * 4) as usize;
            for c in 0..4 { o[c] += d[i + c] as f32 * f; }
        }
        unsafe { _mm_loadu_ps(o.as_ptr()) }
    }

    /// цвет точки рисунка с учётом век, зрачков и рта
    fn shade(&self, p: (f32, f32), m: &Motion, k: f32) -> [f32; 4] {
        let r = self.rig;
        for (i, e) in r.eyes.iter().enumerate() {
            let (dx, dy) = (p.0 - e.c.0, p.1 - e.c.1);
            if dx.abs() > e.r.0 * 1.15 || dy.abs() > e.r.1 * 1.15 { continue; }
            let shut = m.lids[i];
            if shut < 0.02 && m.look.0.abs() + m.look.1.abs() < 0.02 { break; }
            let (s, c) = e.tilt.sin_cos();
            let (u, v) = ((dx * c + dy * s) / e.r.0, (-dx * s + dy * c) / e.r.1);
            let d = (u.abs().powi(3) + v.abs().powi(3)).cbrt();
            // зрачок
            let g = smooth((1.0 - d) / 0.55) * e.look;
            let mut q = (p.0 - m.look.0 * g, p.1 - m.look.1 * g * 0.7);
            let mut above = 0.0;
            // веко опускается: рисунок глаза сжимается к нижней линии
            let open = 1.0 - shut * 0.82;
            let side = smooth((0.97 - u.abs()) / 0.16);
            let op = 1.0 - (1.0 - open) * side;
            let (lo, top) = (e.c.1 + e.shut, e.c.1 - e.r.1 * 1.1);
            if q.1 < lo && q.1 > top && shut > 0.0 {
                let lid = lo - (lo - top - 1.5) * op;
                if q.1 > lid { q.1 = lo - (lo - q.1) / op; above = smooth((top + 4.0 - q.1) / 3.0) * smooth((1.0 - d) / 0.12); } else { above = smooth((1.0 - d) / 0.12); q = p; }
            }
            let mut o = self.tex_at(q.0, q.1, k);
            if above > 0.0 && o[3] > 1.0 { for n in 0..3 { o[n] += (r.skin[n] - o[n]) * above; } }
            if shut > 0.55 && o[3] > 1.0 {
                let f = smooth((shut - 0.55) / 0.35);
                let patch = f * smooth((1.0 - d) / 0.12);
                for n in 0..3 { o[n] += (r.skin[n] - o[n]) * patch; }
                o[3] += (255.0 - o[3]) * patch;
                // линия закрытого глаза
                let bow = if m.joy { -e.bow } else { e.bow * 0.8 };
                let uu = u * 1.12;
                if uu.abs() < 1.0 {
                    let y0 = e.shut * 0.5 + bow * (0.5 - uu * uu);
                    let th = e.r.1 * 0.115 * (1.0 - uu.abs().powi(3) * 0.7) + 0.35;
                    let a = smooth(((th - (v * e.r.1 - y0).abs()) * k.max(1.0) + 0.9) / 1.8) * f;
                    for n in 0..3 { o[n] += (r.ink[n] - o[n]) * a; }
                }
            }
            return o;
        }
        let ((mx, my), (rx, ry), open) = r.mouth;
        let (dx, dy) = (p.0 - mx, p.1 - my);
        if m.talk > 0.03 && dx.abs() < rx * 1.3 && dy.abs() < ry * 1.3 {
            if open {
                // нарисован открытым: челюсть ходит вверх-вниз
                let side = smooth((1.3 - (dx / rx).abs()) / 0.4);
                let f = 1.0 + (0.55 + m.talk * 0.58 - 1.0) * side * (m.talk * 5.0).min(1.0);
                let top = my - ry;
                let lim = my + ry * 1.3;
                let y1 = top + 2.0 * ry * f;
                let y = if p.1 < top { p.1 } else if p.1 < y1 { top + (p.1 - top) / f } else { let w = (p.1 - y1) / (lim - y1).max(0.1); top + 2.0 * ry + w * (lim - top - 2.0 * ry) };
                return self.tex_at(p.0, y, k);
            }
            let mut o = self.tex_at(p.0, p.1, k);
            // на тихих слогах остаётся нарисованная улыбка
            let f = smooth((m.talk - 0.12) / 0.10);
            if f <= 0.0 { return o; }
            let patch = f * smooth((1.25 - ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt()) / 0.25);
            for n in 0..3 { o[n] += (r.skin[n] - o[n]) * patch; }
            let (ax, ay) = (rx * 0.62, ry * (0.42 + 0.78 * m.talk));
            // улыбка: верх плоский, низ круглый
            let yy = dy + ry * 0.35;
            let e = ((dx / ax).powi(2) + (if yy < 0.0 { yy / (ay * 0.45) } else { yy / ay }).powi(2)).sqrt();
            let px = ax.min(ay);
            let line = (rx * 0.16).max(0.9);
            let out = smooth(((1.0 - e) * px + line) * k.max(1.0) + 0.5) * f;
            let inn = smooth((1.0 - e) * px * k.max(1.0) + 0.5) * f;
            for n in 0..3 { o[n] += (r.ink[n] - o[n]) * out; o[n] += ([214.0, 96.0, 92.0][n] - o[n]) * inn; }
            return o;
        }
        self.tex_at(p.0, p.1, k)
    }

    /// Нарисовать. tf переводит единицы рисунка (ширина size().0, высота 500) в пиксели холста.
    /// clip — прямоугольник в пикселях холста.
    /// без шапки и шарфа
    pub fn draw_bare(&self, pm: &mut Pixmap, tf: Transform, m: &Motion, opacity: f32, clip: Option<(i32, i32, i32, i32)>) {
        self.draw_body(pm, tf, m, opacity, clip);
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        let c = clip.unwrap_or((0, 0, w, h));
        self.draw_hand(pm, tf, m, opacity, (c.0.max(0), c.1.max(0), c.2.min(w), c.3.min(h)));
    }

    pub fn draw(&self, pm: &mut Pixmap, tf: Transform, m: &Motion, opacity: f32, clip: Option<(i32, i32, i32, i32)>) {
        self.draw_bare(pm, tf, m, opacity, clip);
        if let Some(t) = &self.top {
            let [a, b] = if t.neck { throat(self.kind) } else { brim(self.kind) }.map(|p| self.front(p, m));
            let (dx, dy) = ((b.0 - a.0) / 2.0, (b.1 - a.1) / 2.0);
            (t.draw)(pm, tf.pre_concat(Transform::from_row(dx, dy, -dy, dx, a.0 + dx, a.1 + dy)), t.id);
        }
    }

    /// куда на холсте уехала точка рисунка: обратное к back, подбором (сдвиги плавные, сходится за несколько шагов)
    fn front(&self, p: (f32, f32), m: &Motion) -> (f32, f32) {
        // уши и пряди шевелятся сами, вещь за ними не прыгает
        let m = Motion { ears: [0.0; 2], hair: (0.0, 0.0), look: (0.0, 0.0), ..*m };
        let mut q = p;
        for _ in 0..8 { let b = self.back(q, &m); q = (q.0 + p.0 - b.0, q.1 + p.1 - b.1); }
        q
    }

    fn draw_body(&self, pm: &mut Pixmap, tf: Transform, m: &Motion, opacity: f32, clip: Option<(i32, i32, i32, i32)>) {
        let Some(inv) = tf.invert() else { return };
        let (cw, ch) = (pm.width() as i32, pm.height() as i32);
        // с запасом: хвост, уши и волосы выходят за край рисунка
        let pad = 26.0;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (a, b) in [(-pad, -pad), (self.w + pad, -pad), (-pad, 500.0 + 4.0), (self.w + pad, 500.0 + 4.0)] {
            let (x, y) = (tf.sx * a + tf.kx * b + tf.tx, tf.ky * a + tf.sy * b + tf.ty);
            x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y);
        }
        let c = clip.unwrap_or((0, 0, cw, ch));
        let (x0, y0) = ((x0.floor() as i32).max(c.0).max(0), (y0.floor() as i32).max(c.1).max(0));
        let (x1, y1) = ((x1.ceil() as i32).min(c.2).min(cw), (y1.ceil() as i32).min(c.3).min(ch));
        if x1 <= x0 || y1 <= y0 { return; }
        // сетка сдвигов: части плавные, поэтому считать их в каждой точке незачем
        let (gw, gh) = (((self.w + 2.0 * pad) / CELL) as usize + 2, ((500.0 + 2.0 * pad) / CELL) as usize + 2);
        let grid: Vec<(f32, f32)> = (0..gw * gh).map(|i| {
            let p = ((i % gw) as f32 * CELL - pad, (i / gw) as f32 * CELL - pad);
            let q = self.back(p, m);
            (q.0 - p.0, q.1 - p.1)
        }).collect();
        let cells: Vec<bool> = (0..gw * gh).map(|i| {
            let (x, y) = (i % gw, i / gw);
            if x + 1 >= gw || y + 1 >= gh { return false; }
            let at = |x: usize, y: usize| { let g = grid[y * gw + x]; (x as f32 * CELL - pad + g.0, y as f32 * CELL - pad + g.1) };
            let q = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)];
            q.iter().any(|p| self.solid(*p)) || (m.step.1 > 0.0 && y as f32 * CELL - pad > 250.0)
        }).collect();
        let k = self.tex.height() as f32 / 500.0;
        let unit = (tf.sx * tf.sx + tf.ky * tf.ky).sqrt();
        // уменьшаем — два отсчёта на пиксель наискосок, иначе хватает одного
        let tap = |x: f32, y: f32| (inv.sx * x + inv.kx * y, inv.ky * x + inv.sy * y);
        let two = [tap(-0.22, -0.2), tap(0.22, 0.2)];
        let taps: &[(f32, f32)] = if unit < k * 0.8 { &two } else { &[(0.0, 0.0)] };
        let legs = self.rig.legs.is_some() && m.step.1 > 0.0;
        let face = &self.rig.face;
        let f = opacity / taps.len() as f32;
        let stride = cw as usize * 4;
        let rows = &mut pm.data_mut()[y0 as usize * stride..y1 as usize * stride];
        let one = |y: i32, row: &mut [u8]| {
            for x in x0..x1 {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let p = (inv.sx * fx + inv.kx * fy + inv.tx, inv.ky * fx + inv.sy * fy + inv.ty);
                let (gx, gy) = ((p.0 + pad) / CELL, (p.1 + pad) / CELL);
                if gx < 0.0 || gy < 0.0 { continue; }
                let (ix, iy) = (gx as usize, gy as usize);
                if ix + 1 >= gw || iy + 1 >= gh || !cells[iy * gw + ix] { continue; }
                // между ногами сдвиг меняется скачком: там сетка не годится, и каждый отсчёт считается сам
                let exact = legs && p.1 > self.rig.legs.unwrap().0 - 2.0 * CELL;
                // в остальных местах сдвиг в пределах точки один и тот же
                let mid = if exact { p } else {
                    let (ax, ay) = (gx - ix as f32, gy - iy as f32);
                    let (g0, g1, g2, g3) = (grid[iy * gw + ix], grid[iy * gw + ix + 1], grid[(iy + 1) * gw + ix], grid[(iy + 1) * gw + ix + 1]);
                    let mix = |a: f32, b: f32, c: f32, d: f32| (a * (1.0 - ax) + b * ax) * (1.0 - ay) + (c * (1.0 - ax) + d * ax) * ay;
                    (p.0 + mix(g0.0, g1.0, g2.0, g3.0), p.1 + mix(g0.1, g1.1, g2.1, g3.1))
                };
                let mut a = unsafe { _mm_setzero_ps() };
                for t in taps {
                    let q = (mid.0 + t.0, mid.1 + t.1);
                    let q = if exact { self.back(q, m) } else { q };
                    // глаза и рот есть только на лице, остальное — просто рисунок
                    let o = if (q.0 - face.c.0).abs() > face.r.0 * 1.1 || (q.1 - face.c.1).abs() > face.r.1 { self.tex4(q.0, q.1, k) } else { let o = self.shade(q, m, k); unsafe { _mm_loadu_ps(o.as_ptr()) } };
                    a = unsafe { _mm_add_ps(a, o) };
                }
                let px: &mut [u8; 4] = (&mut row[x as usize * 4..][..4]).try_into().unwrap();
                unsafe {
                    let a = _mm_mul_ps(a, _mm_set1_ps(f));
                    let al = _mm_cvtss_f32(_mm_shuffle_ps(a, a, 0xFF));
                    if al < 0.5 { continue; }
                    let z = _mm_setzero_si128();
                    let under = _mm_cvtepi32_ps(_mm_unpacklo_epi16(_mm_unpacklo_epi8(_mm_cvtsi32_si128(i32::from_le_bytes(*px)), z), z));
                    let sum = _mm_add_ps(_mm_add_ps(a, _mm_mul_ps(under, _mm_set1_ps(1.0 - al / 255.0))), _mm_set1_ps(0.5));
                    // предумноженный цвет не может быть больше прозрачности
                    let v = _mm_cvttps_epi32(_mm_min_ps(sum, _mm_min_ps(_mm_shuffle_ps(sum, sum, 0xFF), _mm_set1_ps(255.0))));
                    let v = _mm_packs_epi32(v, v);
                    *px = _mm_cvtsi128_si32(_mm_packus_epi16(v, v)).to_le_bytes();
                }
            }
        };
        let area = (x1 - x0) as usize * (y1 - y0) as usize * taps.len();
        let n = if area > 150_000 { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 4) } else { 1 };
        if n == 1 { for (j, row) in rows.chunks_mut(stride).enumerate() { one(y0 + j as i32, row); } return; }
        let part = ((y1 - y0) as usize).div_ceil(n);
        std::thread::scope(|s| {
            for (b, band) in rows.chunks_mut(stride * part).enumerate() {
                let one = &one;
                s.spawn(move || for (j, row) in band.chunks_mut(stride).enumerate() { one(y0 + (b * part + j) as i32, row); });
            }
        });
    }
}
