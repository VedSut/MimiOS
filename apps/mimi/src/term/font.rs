//! Моноширинный шрифт терминала: знаки по сетке, запасные шрифты Windows для редких символов.

use crate::gfx::{Canvas, Rgba};
use ab_glyph::{Font, FontRef, FontVec, PxScale, ScaleFont};
use std::cell::RefCell;
use std::collections::HashMap;

struct Glyph { w: i32, h: i32, ox: i32, oy: i32, cov: Vec<u8> }

thread_local! {
    static CACHE: RefCell<HashMap<(char, bool, u32), Option<Glyph>>> = RefCell::new(HashMap::new());
    static SPARE: RefCell<Option<Vec<FontVec>>> = const { RefCell::new(None) };
}

fn face(bold: bool) -> &'static FontRef<'static> {
    static R: std::sync::OnceLock<FontRef<'static>> = std::sync::OnceLock::new();
    static B: std::sync::OnceLock<FontRef<'static>> = std::sync::OnceLock::new();
    if bold { B.get_or_init(|| FontRef::try_from_slice(include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf")).expect("font")) }
    else { R.get_or_init(|| FontRef::try_from_slice(include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf")).expect("font")) }
}

/// размер ячейки в точках для высоты строки px
pub fn cell(px: f32) -> (i32, i32) {
    let f = face(false).as_scaled(PxScale::from(px));
    (f.h_advance(f.glyph_id('M')).round().max(1.0) as i32, px.round() as i32)
}

fn outline<T: Font>(f: &T, c: char, px: f32, fit: Option<f32>) -> Option<Option<Glyph>> {
    let id = f.glyph_id(c);
    if id.0 == 0 { return None; }
    let s = f.as_scaled(PxScale::from(px));
    let asc = s.ascent().round();
    // запасной шрифт шире ячейки: ужимаем
    let k = fit.map(|w| (w / s.h_advance(id).max(1.0)).min(1.0)).unwrap_or(1.0);
    let g = id.with_scale_and_position(PxScale::from(px * k), ab_glyph::point(0.0, asc));
    Some(f.outline_glyph(g).map(|o| {
        let b = o.px_bounds();
        let (w, h) = (b.width() as i32, b.height() as i32);
        let mut cov = vec![0u8; (w * h).max(0) as usize];
        o.draw(|x, y, v| { let i = y as usize * w as usize + x as usize; if i < cov.len() { cov[i] = (v.min(1.0) * 255.0) as u8; } });
        Glyph { w, h, ox: b.min.x as i32, oy: b.min.y as i32, cov }
    }))
}

/// половинка круга: ею скруглены края плашек в приглашении
fn cap(cw: i32, ch: i32, left: bool) -> Glyph {
    let r = ch as f32 / 2.0;
    let mut cov = vec![0u8; (cw * ch) as usize];
    for y in 0..ch { for x in 0..cw {
        let dx = if left { cw as f32 - x as f32 - 0.5 } else { x as f32 + 0.5 } * (r / cw as f32);
        let dy = y as f32 + 0.5 - r;
        cov[(y * cw + x) as usize] = ((r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
    } }
    Glyph { w: cw, h: ch, ox: 0, oy: 0, cov }
}

/// Знаки-блоки (U+2580…U+259F) точно по клетке: из них собирают картинки, и щелей между соседями быть не должно.
fn block(ch: char, cw: i32, h: i32) -> Option<Glyph> {
    let n = ch as u32;
    if !(0x2580..=0x259F).contains(&n) { return None; }
    let mut cov = vec![0u8; (cw * h) as usize];
    let mut put = |x0: i32, y0: i32, x1: i32, y1: i32, v: u8| for y in y0..y1 { for x in x0..x1 { cov[(y * cw + x) as usize] = v; } };
    // доля клетки в восьмых
    let part = |all: i32, k: i32| ((all * k) as f32 / 8.0).round() as i32;
    let (mx, my) = (part(cw, 4), part(h, 4));
    match n {
        0x2580 => put(0, 0, cw, my, 255),
        0x2581..=0x2588 => put(0, part(h, 0x2588 - n as i32), cw, h, 255),
        0x2589..=0x258F => put(0, 0, part(cw, 0x2590 - n as i32).max(1), h, 255),
        0x2590 => put(mx, 0, cw, h, 255),
        0x2591..=0x2593 => put(0, 0, cw, h, [64, 128, 191][n as usize - 0x2591]),
        0x2594 => put(0, 0, cw, part(h, 1).max(1), 255),
        0x2595 => put(cw - part(cw, 1).max(1), 0, cw, h, 255),
        _ => {
            // четверти: слева сверху, справа сверху, слева снизу, справа снизу
            let q = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][n as usize - 0x2596];
            if q & 1 != 0 { put(0, 0, mx, my, 255); }
            if q & 2 != 0 { put(mx, 0, cw, my, 255); }
            if q & 4 != 0 { put(0, my, mx, h, 255); }
            if q & 8 != 0 { put(mx, my, cw, h, 255); }
        }
    }
    Some(Glyph { w: cw, h, ox: 0, oy: 0, cov })
}

pub fn fill(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, col: Rgba) {
    let (pw, ph) = (c.pw() as i32, c.ph() as i32);
    let (x0, y0, x1, y1) = (x.max(0), y.max(0), (x + w).min(pw), (y + h).min(ph));
    if x1 <= x0 { return; }
    let d = c.pm.data_mut();
    let a = col.3 as u32;
    for yy in y0..y1 {
        for p in d[((yy * pw + x0) * 4) as usize..((yy * pw + x1) * 4) as usize].chunks_exact_mut(4) {
            for (v, s) in p.iter_mut().zip([col.0, col.1, col.2, 255]) { *v = ((s as u32 * a + *v as u32 * (255 - a)) / 255) as u8; }
        }
    }
}

pub fn draw(c: &mut Canvas, ch: char, bold: bool, px: f32, x: i32, y: i32, wide: bool, col: Rgba) {
    CACHE.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 5000 { m.clear(); }
        let g = m.entry((ch, bold, (px * 4.0) as u32)).or_insert_with(|| {
            let (cw, chh) = cell(px);
            if ch == '\u{E0B6}' || ch == '\u{E0B4}' { return Some(cap(cw, chh, ch == '\u{E0B6}')); }
            if let Some(g) = block(ch, cw, chh) { return Some(g); }
            if let Some(g) = outline(face(bold), ch, px, None) { return g; }
            SPARE.with(|s| {
                let mut s = s.borrow_mut();
                let v = s.get_or_insert_with(|| {
                    let d = crate::util::windir().join("Fonts");
                    ["consola.ttf", "seguisym.ttf", "segoeui.ttf", "simsunb.ttf"].iter().filter_map(|n| std::fs::read(d.join(n)).ok().and_then(|b| FontVec::try_from_vec(b).ok())).collect()
                });
                v.iter().find_map(|f| outline(f, ch, px, Some((cw * if wide { 2 } else { 1 }) as f32))).flatten()
            })
        });
        let Some(g) = g else { return };
        let pw = c.pw() as i32;
        let (x0, y0, x1, y1) = c.clip_rect_phys();
        let (x0, y0, x1, y1) = (x0.max(0), y0.max(0), x1.min(pw), y1.min(c.ph() as i32));
        let d = c.pm.data_mut();
        for gy in 0..g.h {
            let yy = y + g.oy + gy;
            if yy < y0 || yy >= y1 { continue; }
            for gx in 0..g.w {
                let xx = x + g.ox + gx;
                if xx < x0 || xx >= x1 { continue; }
                let a = g.cov[(gy * g.w + gx) as usize] as u32 * col.3 as u32 / 255;
                if a == 0 { continue; }
                let i = ((yy * pw + xx) * 4) as usize;
                for (v, s) in d[i..i + 4].iter_mut().zip([col.0, col.1, col.2, 255]) { *v = ((s as u32 * a + *v as u32 * (255 - a)) / 255) as u8; }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_fill_cells() {
        for (cw, h) in [(8, 17), (9, 20), (11, 23)] {
            let on = |c: char, x: i32, y: i32| block(c, cw, h).unwrap().cov[(y * cw + x) as usize] == 255;
            for y in 0..h { for x in 0..cw {
                assert!(on('█', x, y));
                // половинки и четверти сходятся без щели и нахлёста
                assert!(on('▀', x, y) != on('▄', x, y));
                assert!(on('▌', x, y) != on('▐', x, y));
                assert!(on('▛', x, y) != on('▗', x, y));
                assert!(on('▜', x, y) != on('▖', x, y));
                assert!(on('▙', x, y) != on('▝', x, y));
                assert!(on('▟', x, y) != on('▘', x, y));
                assert!(on('▚', x, y) != on('▞', x, y));
            } }
            assert!(on('▘', 0, 0) && on('▝', cw - 1, 0) && on('▖', 0, h - 1) && on('▗', cw - 1, h - 1) && on('▚', 0, 0));
        }
    }

    /// картинка для глаз: MIMI_SHOTS=папка
    #[test]
    fn shot() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let px = 20.0;
        let (cw, h) = cell(px);
        let mut c = Canvas::new(260, 120, 1.0);
        c.clear(Rgba::rgb(28, 18, 16));
        for (j, l) in [" ▐▛███▜▌ Ab", "▝▜█████▛▘ ░▒▓", "  ▘▘ ▝▝  ▁▂▃▄▅▆▇█"].iter().enumerate() {
            for (i, ch) in l.chars().enumerate() { draw(&mut c, ch, false, px, 10 + i as i32 * cw, 20 + j as i32 * h, false, Rgba::rgb(215, 119, 87)); }
        }
        let _ = c.pm.save_png(std::path::Path::new(&dir).join("blocks.png"));
    }
}
