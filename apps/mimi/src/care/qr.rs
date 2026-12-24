//! QR-код для адреса: версия 4, уровень L — до 78 байт. Больше адресу в домашней сети не нужно.

pub const SIDE: usize = 33;

fn mul(a: u8, b: u8) -> u8 { let (mut a, mut b, mut r) = (a as u16, b, 0u16); while b > 0 { if b & 1 == 1 { r ^= a; } a <<= 1; if a & 256 != 0 { a ^= 0x11D; } b >>= 1; } r as u8 }

/// 20 проверочных байт (Рид — Соломон)
fn check(data: &[u8]) -> Vec<u8> {
    let mut g = vec![1u8];
    let mut root = 1u8;
    for _ in 0..20 {
        let mut n = vec![0u8; g.len() + 1];
        for (i, c) in g.iter().enumerate() { n[i] ^= *c; n[i + 1] ^= mul(*c, root); }
        g = n;
        root = mul(root, 2);
    }
    let mut r = vec![0u8; 20];
    for d in data { let f = d ^ r[0]; r.remove(0); r.push(0); for i in 0..20 { r[i] ^= mul(g[i + 1], f); } }
    r
}

pub fn make(text: &str) -> Option<Vec<bool>> {
    let b = text.as_bytes();
    if b.len() > 78 { return None; }
    let mut bits: Vec<bool> = Vec::new();
    let mut push = |v: u32, n: u32| for i in (0..n).rev() { bits.push(v >> i & 1 == 1); };
    push(4, 4);
    push(b.len() as u32, 8);
    for c in b { push(*c as u32, 8); }
    push(0, 4);
    let mut data: Vec<u8> = bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |a, (i, b)| a | (*b as u8) << (7 - i))).collect();
    let mut pad = [0xEC, 0x11].iter().cycle();
    while data.len() < 80 { data.push(*pad.next().unwrap()); }
    let e = check(&data);
    data.extend(e);

    let mut m = vec![false; SIDE * SIDE];
    let mut used = vec![false; SIDE * SIDE];
    let mut set = |m: &mut Vec<bool>, x: usize, y: usize, v: bool| { m[y * SIDE + x] = v; used[y * SIDE + x] = true; };
    for (cx, cy) in [(3i32, 3i32), (29, 3), (3, 29)] {
        for y in -4..=4i32 { for x in -4..=4i32 {
            let (px, py) = (cx + x, cy + y);
            if !(0..33).contains(&px) || !(0..33).contains(&py) { continue; }
            let r = x.abs().max(y.abs());
            set(&mut m, px as usize, py as usize, r != 2 && r != 4);
        } }
    }
    for i in 8..25 { set(&mut m, i, 6, i % 2 == 0); set(&mut m, 6, i, i % 2 == 0); }
    for y in 0..5usize { for x in 0..5usize { let r = (x as i32 - 2).abs().max((y as i32 - 2).abs()); set(&mut m, 24 + x, 24 + y, r != 1); } }
    // уровень L, маска 0
    let f = 0b111011111000100u32;
    let bit = |i: usize| f >> i & 1 == 1;
    for i in 0..6 { set(&mut m, 8, i, bit(i)); }
    set(&mut m, 8, 7, bit(6));
    set(&mut m, 8, 8, bit(7));
    set(&mut m, 7, 8, bit(8));
    for i in 9..15 { set(&mut m, 14 - i, 8, bit(i)); }
    for i in 0..8 { set(&mut m, SIDE - 1 - i, 8, bit(i)); }
    for i in 8..15 { set(&mut m, 8, SIDE - 15 + i, bit(i)); }
    set(&mut m, 8, SIDE - 8, true);

    let mut it = data.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1));
    let (mut x, mut up) = (SIDE as i32 - 1, true);
    while x > 0 {
        if x == 6 { x -= 1; }
        for i in 0..SIDE {
            let y = if up { SIDE - 1 - i } else { i };
            for c in [x as usize, x as usize - 1] {
                if used[y * SIDE + c] { continue; }
                m[y * SIDE + c] = it.next().unwrap_or(false) ^ ((c + y) % 2 == 0);
            }
        }
        up = !up;
        x -= 2;
    }
    Some(m)
}
