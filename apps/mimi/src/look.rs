//! Внешний вид: цвет по обоям и тема по времени суток. Считает оболочка, остальные приложения читают готовое.

use crate::gfx::{Pal, Rgba};
use crate::util::*;

/// цвет худи и бантика Mimi: он же, когда обои серые
pub const BRAND: Rgba = Rgba::rgb(203, 70, 115);

/// готовые цвета для ручного выбора: название и цвет
pub const SWATCHES: &[(&str, Rgba)] = &[
    ("Малина", BRAND), ("Мандарин", Rgba::rgb(214, 104, 40)), ("Мёд", Rgba::rgb(190, 134, 20)), ("Шалфей", Rgba::rgb(76, 146, 96)),
    ("Мята", Rgba::rgb(30, 146, 138)), ("Небо", Rgba::rgb(48, 128, 200)), ("Лаванда", Rgba::rgb(128, 104, 206)),
];

pub(crate) fn hex(s: &str) -> Option<Rgba> {
    let v = u32::from_str_radix(s.trim_start_matches('#'), 16).ok()?;
    Some(Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}
pub(crate) fn to_hex(c: Rgba) -> String { format!("{:02x}{:02x}{:02x}", c.0, c.1, c.2) }

pub fn from_wallpaper() -> bool { setting("AccentMode").as_deref() != Some("custom") }

/// цвет, выбранный пользователем или подобранный по обоям
pub fn accent() -> Rgba {
    let key = if from_wallpaper() { "AccentWall" } else { "AccentCustom" };
    setting(key).and_then(|s| hex(&s)).unwrap_or(BRAND)
}

pub fn set_custom(c: Rgba) { set_setting("AccentMode", "custom"); set_setting("AccentCustom", &to_hex(c)); changed(); }
pub fn set_from_wallpaper() { set_setting("AccentMode", "wall"); changed(); }

fn changed() { windows_accent(); broadcast_theme(); std::thread::spawn(tell_windows); }

/// заголовки окон перечитывают цвет только по этому сообщению
pub fn tell_windows() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let s = wide("ImmersiveColorSet");
    let mut r = 0usize;
    unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, s.as_ptr() as isize, SMTO_ABORTIFHUNG, 500, &mut r); }
}

/// Окна других программ в тон: заголовки какао, выделение и кнопки Windows — цвет от обоев, консоль — палитра Mimi Terminal
pub fn windows_accent() {
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER as CU;
    let bgr = |c: Rgba| 0xFF00_0000u32 | (c.2 as u32) << 16 | (c.1 as u32) << 8 | c.0 as u32;
    let p = palette(theme_dark());
    let side = if p.dark { p.card } else { p.side };
    let dwm = r"Software\Microsoft\Windows\DWM";
    reg_set_dword(CU, dwm, "AccentColor", bgr(side));
    reg_set_dword(CU, dwm, "AccentColorInactive", bgr(side.mix(p.bg, if p.dark { 0.4 } else { 0.18 })));
    reg_set_dword(CU, dwm, "ColorizationColor", 0xC400_0000u32 | (side.0 as u32) << 16 | (side.1 as u32) << 8 | side.2 as u32);
    let ac = accent();
    let ex = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
    // Проводник копирует AccentColorMenu в цвет заголовков
    reg_set_dword(CU, ex, "AccentColorMenu", bgr(side));
    reg_set_dword(CU, ex, "StartColorMenu", bgr(tone(ac, 0.48, 0.08, 0.14)));
    let mut pal = Vec::new();
    for l in [0.90, 0.80, 0.70, 0.58, 0.48, 0.38, 0.28, 0.58] { let c = tone(ac, l, 0.05, 0.15); pal.extend_from_slice(&[c.0, c.1, c.2, 255]); }
    reg_set_bin(CU, ex, "AccentPalette", &pal);
    console(&p);
    crate::sys::apptheme::refresh();
}

/// обычные окна консоли (их открывают другие программы): цвета, шрифт и курсор как в Mimi Terminal
fn console(p: &crate::gfx::Pal) {
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER as CU;
    let cr = |c: Rgba| (c.2 as u32) << 16 | (c.1 as u32) << 8 | c.0 as u32;
    let (bg, pal) = crate::term::colors(p);
    for k in ["Console", r"Console\%SystemRoot%_System32_WindowsPowerShell_v1.0_powershell.exe", r"Console\%SystemRoot%_System32_cmd.exe"] {
        for (i, c) in pal.iter().enumerate() { reg_set_dword(CU, k, &format!("ColorTable{i:02}"), cr(if i == 0 { bg } else { *c })); }
        reg_set_dword(CU, k, "ScreenColors", 0x07);
        reg_set_dword(CU, k, "PopupColors", 0xF5);
        reg_set_str(CU, k, "FaceName", "Consolas");
        reg_set_dword(CU, k, "FontFamily", 0x36);
        reg_set_dword(CU, k, "FontWeight", 400);
        reg_set_dword(CU, k, "FontSize", 18 << 16);
        reg_set_dword(CU, k, "CursorType", 1);
        reg_set_dword(CU, k, "CursorColor", cr(p.glow));
        reg_set_dword(CU, k, "WindowAlpha", 245);
        reg_set_dword(CU, k, "VirtualTerminalLevel", 1);
    }
}

// ------------------------------------------------------------------ OKLCH: одинаковая на глаз яркость у любого оттенка

fn lin(v: u8) -> f32 { let x = v as f32 / 255.0; if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) } }
fn gam(x: f32) -> f32 { if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 } }

pub fn oklch(c: Rgba) -> (f32, f32, f32) {
    let (r, g, b) = (lin(c.0), lin(c.1), lin(c.2));
    let l = (0.41222147 * r + 0.53633254 * g + 0.051445995 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171884 * g + 0.6299787 * b).cbrt();
    let (ll, a, bb) = (0.21045426 * l + 0.7936178 * m - 0.004072047 * s, 1.9779985 * l - 2.4285922 * m + 0.4505937 * s, 0.025904037 * l + 0.78277177 * m - 0.80867577 * s);
    (ll, (a * a + bb * bb).sqrt(), bb.atan2(a))
}

pub fn from_oklch(ll: f32, c: f32, h: f32) -> Rgba {
    let mut c = c;
    loop {
        let (a, b) = (c * h.cos(), c * h.sin());
        let l = (ll + 0.39633778 * a + 0.21580376 * b).powi(3);
        let m = (ll - 0.105561346 * a - 0.06385417 * b).powi(3);
        let s = (ll - 0.08948418 * a - 1.2914856 * b).powi(3);
        let r = 4.0767417 * l - 3.3077116 * m + 0.23096994 * s;
        let g = -1.268438 * l + 2.6097574 * m - 0.34131938 * s;
        let bb = -0.0041960863 * l - 0.7034186 * m + 1.7076147 * s;
        let inside = [r, g, bb].iter().all(|v| (-0.002..=1.002).contains(v));
        if inside || c <= 0.0 {
            let q = |v: f32| (gam(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
            return Rgba::rgb(q(r), q(g), q(bb));
        }
        c = (c - 0.006).max(0.0);
    }
}

/// тот же оттенок с заданной светлотой и насыщенностью в пределах
pub fn tone(c: Rgba, l: f32, cmin: f32, cmax: f32) -> Rgba {
    let (_, ch, h) = oklch(c);
    from_oklch(l, ch.clamp(cmin, cmax), h)
}

/// палитра темы с учётом выбранного цвета
pub fn palette(dark: bool) -> Pal { crate::gfx::palette(dark, accent()) }

// ------------------------------------------------------------------ цвет обоев

/// главный цветной оттенок картинки; None — картинка почти без цвета
pub fn dominant(rgba: &[u8]) -> Option<Rgba> {
    const N: usize = 36;
    let mut w = [0f32; N];
    let mut acc = [(0f32, 0f32); N];
    let mut n = 0f32;
    for p in rgba.chunks_exact(4) {
        if p[3] < 200 { continue; }
        n += 1.0;
        let (l, c, h) = oklch(Rgba::rgb(p[0], p[1], p[2]));
        // тени, блики и серое про цвет картинки не говорят
        if !(0.22..=0.94).contains(&l) || c < 0.035 { continue; }
        // оттенки кожи и коричневого на рисунках есть почти всегда: им меньше веса
        let deg = h.to_degrees().rem_euclid(360.0);
        let skin = if (35.0..=85.0).contains(&deg) && c < 0.11 { 0.35 } else { 1.0 };
        let k = c.min(0.2) * skin;
        let i = ((deg / 360.0 * N as f32) as usize).min(N - 1);
        w[i] += k;
        acc[i].0 += k * c * h.cos();
        acc[i].1 += k * c * h.sin();
    }
    if n == 0.0 || w.iter().sum::<f32>() / n < 0.004 { return None; }
    let sum3 = |i: usize| w[(i + N - 1) % N] * 0.6 + w[i] + w[(i + 1) % N] * 0.6;
    let best = (0..N).max_by(|&a, &b| sum3(a).total_cmp(&sum3(b)))?;
    let (mut a, mut b, mut t) = (0.0, 0.0, 0.0);
    for d in [N - 1, 0, 1] { let i = (best + d) % N; a += acc[i].0; b += acc[i].1; t += w[i]; }
    if t <= 0.0 { return None; }
    let c = ((a * a + b * b).sqrt() / t).clamp(0.10, 0.16);
    Some(from_oklch(0.58, c, b.atan2(a)))
}

/// обои сменились: пересчитать цвет в стороне и разослать, если он другой
pub fn wallpaper_changed() {
    crate::shell::overview::prepare_primary();
    let path = crate::settings::current_wallpaper();
    let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let key = format!("{path}|{stamp}");
    if setting("AccentWallFor").as_deref() == Some(key.as_str()) { return; }
    std::thread::spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let c = crate::icons::shell_image(&path, 96, true).and_then(|r| dominant(&r.rgba)).unwrap_or(BRAND);
        set_setting("AccentWallFor", &key);
        if setting("AccentWall").as_deref() != Some(to_hex(c).as_str()) {
            set_setting("AccentWall", &to_hex(c));
            if from_wallpaper() { changed(); }
        }
    });
}

// ------------------------------------------------------------------ тема по времени суток

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Auto, Light, Dark }

pub fn mode() -> Mode {
    match setting("ThemeMode").as_deref() { Some("light") => Mode::Light, Some("dark") => Mode::Dark, _ => Mode::Auto }
}

/// часы, с которых темнеет и светлеет
pub fn hours() -> (u16, u16) {
    let h = |k: &str, d: u16| setting(k).and_then(|s| s.parse().ok()).filter(|h| *h < 24).unwrap_or(d);
    (h("ThemeEvening", 19), h("ThemeMorning", 7))
}

pub fn dark_now(evening: u16, morning: u16, hour: u16) -> bool {
    if evening == morning { false } else if evening > morning { hour >= evening || hour < morning } else { hour >= evening && hour < morning }
}

fn wanted() -> bool { let (e, m) = hours(); dark_now(e, m, local_time().wHour) }

pub fn set_mode(m: Mode) {
    set_setting("ThemeMode", match m { Mode::Auto => "auto", Mode::Light => "light", Mode::Dark => "dark" });
    let dark = match m { Mode::Auto => wanted(), Mode::Light => false, Mode::Dark => true };
    set_setting("ThemeAuto", if dark { "1" } else { "0" });
    if dark != theme_dark() || setting("Theme").is_none() { crate::settings::apply_theme(dark); }
}

/// раз в минуту: переключить тему, когда наступил вечер или утро.
/// Тему, выбранную вручную посреди дня, до следующей границы не трогаем.
pub fn tick() {
    if mode() != Mode::Auto { return; }
    let d = wanted();
    let now = if d { "1" } else { "0" };
    if setting("ThemeAuto").as_deref() == Some(now) { return; }
    set_setting("ThemeAuto", now);
    if d != theme_dark() { std::thread::spawn(move || crate::settings::apply_theme(d)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// текст читается на своём фоне при любом акценте, в обеих темах и на какао
    #[test]
    fn readable() {
        let lum = |c: Rgba| 0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2);
        let con = |a: Rgba, b: Rgba| { let (a, b) = (lum(a), lum(b)); (a.max(b) + 0.05) / (a.min(b) + 0.05) };
        let mut bad = std::collections::BTreeMap::<String, f32>::new();
        for (_, ac) in SWATCHES { for dark in [false, true] {
            let m = crate::gfx::palette(dark, *ac);
            for (n, p) in [("окно", m), ("какао", m.on_cocoa())] {
                let ok = p.surface.mix(p.ok, 40.0 / 255.0);
                for (what, fg, bg, min) in [
                    ("ink/bg", p.ink, p.bg, 7.0), ("ink/surface", p.ink, p.surface, 7.0), ("muted/bg", p.muted, p.bg, 4.5), ("muted/surface", p.muted, p.surface, 4.5), ("muted/hover", p.muted, p.hover, 4.5),
                    ("faint/bg", p.faint, p.bg, 3.5), ("faint/surface", p.faint, p.surface, 3.5), ("faint/hover", p.faint, p.hover, 3.5),
                    ("on_accent/accent", p.on_accent, p.accent, 4.5), ("accent/chip", p.accent, p.chip, 4.0), ("accent/surface", p.accent, p.surface, 4.0),
                    ("on_hero/hero", p.on_hero, p.hero, 4.5), ("danger/surface", p.danger, p.surface, 4.5), ("warn/surface", p.warn, p.surface, 4.5), ("ok/плашка", p.ok, ok, 4.0), ("on_accent/danger", p.on_accent, p.danger, 4.5),
                    ("on_nav/nav", p.on_nav, p.nav, 7.0), ("on_voice/voice", p.on_voice, p.voice, 7.0),
                ] {
                    let k = con(fg, bg);
                    if k < min { let e = bad.entry(format!("{n} {} {what}", if dark { "тёмная" } else { "светлая" })).or_insert(k); *e = e.min(k); }
                }
            }
        } }
        assert!(bad.is_empty(), "{bad:#.2?}");
    }
}
