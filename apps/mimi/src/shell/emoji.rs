//! Win+точка и Win+; — панель эмодзи: разделы, поиск по-русски и по-английски, недавние, цвет кожи, каомодзи.
//!
//! Свой рендер текста цветных шрифтов не умеет, поэтому картинки готовит DirectWrite в отдельном потоке;
//! окно рисует готовые и получает WM_APP_REDRAW, когда пришли новые. Чего нет в шрифте этой Windows, того нет и в панели.
//! Вставка — вводом Unicode в окно, где стоял курсор: буфер обмена не трогаем.

use crate::gfx::{Canvas, Img, Rgba, F};
use crate::host::{self, Cursor, Spec, Ui, View};
use crate::util::*;
use crate::widgets::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;
use tiny_skia::{PathBuilder, Pixmap};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const W: f32 = 392.0;
const H: f32 = 472.0;
const PAD: f32 = 16.0;
const COLS: usize = 8;
const KCOLS: usize = 3;
const CELL: f32 = 44.0;
const KCELL: f32 = 42.0;
const HEAD: f32 = 34.0;
/// сторона картинки эмодзи
const PIC: f32 = 28.0;
const RECENT: usize = 32;
const FIND: u64 = 0xE301;
const LIST: u64 = 0xE302;
const TONES: [&str; 5] = ["\u{1F3FB}", "\u{1F3FC}", "\u{1F3FD}", "\u{1F3FE}", "\u{1F3FF}"];
const TONE_COLORS: [Rgba; 6] = [Rgba(255, 200, 61, 255), Rgba(250, 220, 188, 255), Rgba(224, 187, 149, 255), Rgba(191, 143, 104, 255), Rgba(155, 100, 61, 255), Rgba(89, 69, 57, 255)];

// ------------------------------------------------------------------ список

struct Emo { s: &'static str, light: &'static str, name: &'static str, ru: &'static str, en: &'static str }
struct Book { list: Vec<Emo>, cats: Vec<(&'static str, usize)>, by: HashMap<String, usize> }

/// эмодзи без цвета кожи и без знака «цветной вид»
fn bare(s: &str) -> String { s.chars().filter(|c| !matches!(*c as u32, 0xFE0F | 0x1F3FB..=0x1F3FF)).collect() }

fn book() -> &'static Book {
    static B: OnceLock<Book> = OnceLock::new();
    B.get_or_init(|| {
        let mut b = Book { list: Vec::new(), cats: Vec::new(), by: HashMap::new() };
        for l in include_str!("../../assets/emoji/emoji.txt").lines() {
            if let Some(n) = l.strip_prefix('@') { b.cats.push((n, b.list.len())); continue; }
            let mut p = l.split('\t');
            let (Some(s), Some(light), Some(name), Some(ru), Some(en)) = (p.next(), p.next(), p.next(), p.next(), p.next()) else { continue };
            b.by.insert(bare(s), b.list.len());
            b.list.push(Emo { s, light, name, ru, en });
        }
        b
    })
}

const KAO: &[(&str, &[(&str, &str)])] = &[
    ("Радость", &[("(＾▽＾)", "радость смех"), ("(◕‿◕)", "улыбка мило"), ("(´▽`)", "радость счастье"), ("ヽ(´▽`)/", "ура радость руки"), ("\\(^o^)/", "ура победа"), ("(≧◡≦)", "улыбка счастье"),
        ("(*^▽^*)", "радость смех"), ("(o^▽^o)", "радость"), ("(¬‿¬)", "хитро ухмылка"), ("( ͡° ͜ʖ ͡°)", "ленни хитро"), ("(⌐■_■)", "круто очки"), ("^_^", "улыбка"), ("(^_~)", "подмигнуть"), ("d(^_^)b", "музыка наушники")]),
    ("Любовь", &[("(♥‿♥)", "любовь влюблен сердце"), ("(´• ω •`) ♡", "любовь мило сердце"), ("(づ｡◕‿‿◕｡)づ", "обнять обнимашки"), ("(っ˘з(˘⌣˘ )", "поцелуй любовь"), ("(*˘︶˘*)", "нежность мило"), ("♡(>ᴗ•)", "сердце подмигнуть"), ("( ˘ ³˘)♥", "поцелуй")]),
    ("Звери", &[("(=^･ω･^=)", "кот кошка"), ("(=^･ｪ･^=)", "кот кошка"), ("ʕ•ᴥ•ʔ", "медведь мишка"), ("U・ᴥ・U", "собака пес"), ("(・⊝・)", "птица пингвин"), ("V●ᴥ●V", "собака пес"), ("/(･ × ･)\\", "кролик заяц"), (">°)))><", "рыба"), ("~(˘▾˘~)", "танец")]),
    ("Грусть", &[("(╥﹏╥)", "плачет слезы грусть"), ("(ಥ﹏ಥ)", "плачет слезы"), ("(T_T)", "плачет слезы"), ("(´･_･`)", "грусть"), ("(︶︹︺)", "обида грусть"), ("(｡•́︿•̀｡)", "грусть обида"), ("(ノ_<。)", "плачет"), (";_;", "плачет слезы"), ("orz", "отчаяние поклон")]),
    ("Злость", &[("(╯°□°)╯︵ ┻━┻", "стол перевернуть злость"), ("┬─┬ノ( º _ ºノ)", "стол вернуть спокойно"), ("(ಠ_ಠ)", "осуждаю взгляд"), ("(¬_¬)", "недоверие взгляд"), ("(>_<)", "злость больно"), ("(ಠ益ಠ)", "ярость злость"), ("(╬ Ò﹏Ó)", "ярость злость"), ("(－_－)", "скука недовольство")]),
    ("Удивление", &[("(⊙_⊙)", "удивление шок"), ("(°ロ°)", "шок удивление"), ("Σ(°△°)", "испуг шок"), ("(O_O)", "шок удивление"), ("w(°o°)w", "ого удивление"), ("(・_・?)", "вопрос непонятно"), ("(・・ ) ?", "вопрос где")]),
    ("Разное", &[("¯\\_(ツ)_/¯", "не знаю пожать плечами"), ("┐(´～`)┌", "не знаю пожать плечами"), ("(•_•)", "ну"), ("(￣ー￣)ゞ", "есть честь"), ("m(_ _)m", "поклон извини спасибо"), ("(－ω－) zzZ", "сон спит"), ("(x_x)", "устал умер"), ("(^_^)ノ", "привет пока"),
        ("ヾ(・ω・*)", "привет"), ("(ง'̀-'́)ง", "драка вперед"), ("ᕦ(ò_óˇ)ᕤ", "сила мышцы"), ("♪(´ε` )", "музыка поет"), ("(＿ ＿*) Z z z", "сон спит"), ("(－‸ლ)", "рукалицо фейспалм")]),
];

fn kao() -> impl Iterator<Item = (&'static str, &'static str)> { KAO.iter().flat_map(|k| k.1.iter().copied()) }

/// тот же эмодзи с выбранным цветом кожи: 0 — обычный жёлтый
fn toned(e: &Emo, tone: usize) -> String {
    if tone == 0 || e.light.is_empty() { e.s.to_string() } else { e.light.replace(TONES[0], TONES[(tone - 1).min(4)]) }
}

/// недавние: новый впереди, без повторов, не больше RECENT
fn remember(v: &mut Vec<String>, s: &str) {
    v.retain(|x| x != s);
    v.insert(0, s.to_string());
    v.truncate(RECENT);
}

// ------------------------------------------------------------------ поиск

fn norm(s: &str) -> String { s.to_lowercase().replace('ё', "е") }

fn score(name: &str, ru: &str, en: &str, words: &[String]) -> u32 {
    let name = norm(name);
    let split = |c: char| !c.is_alphanumeric() && c != '+';
    let mut sum = 0;
    for w in words {
        let in_name = name.split(split).fold(0, |m, t| m.max(if t == w { 100 } else if t.starts_with(w.as_str()) { 70 } else { 0 }));
        let tag = |s: &str, eq: u32, pre: u32| s.split(' ').fold(0, |m, t| m.max(if t == w { eq } else if t.starts_with(w.as_str()) { pre } else { 0 }));
        let long = w.chars().count() > 3 && (name.contains(w.as_str()) || ru.contains(w.as_str()));
        let best = in_name.max(tag(ru, 80, 50)).max(tag(en, 80, 40)).max(if long { 10 } else { 0 });
        if best == 0 { return 0; }
        sum += best;
    }
    sum
}

/// номера подходящих, лучшие впереди; не нашлось — та же строка в другой раскладке, потом без окончаний
fn search<'a>(q: &str, items: impl Iterator<Item = (&'a str, &'a str, &'a str)> + Clone) -> Vec<usize> {
    let run = |q: &str, cut: usize| -> Vec<usize> {
        let words: Vec<String> = norm(q).split_whitespace().map(|w| { let n = w.chars().count(); w.chars().take(if n > cut + 2 { n - cut } else { n }).collect() }).collect();
        if words.is_empty() { return Vec::new(); }
        let mut v: Vec<(u32, usize)> = items.clone().enumerate().map(|(i, (n, ru, en))| (score(n, ru, en, &words), i)).filter(|x| x.0 > 0).collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.0));
        v.into_iter().map(|x| x.1).collect()
    };
    let other = super::search::swap_layout(q);
    let hits = [(q, 0), (other.as_str(), 0), (q, 1), (q, 2)].into_iter().map(|(q, cut)| run(q, cut)).find(|v| !v.is_empty());
    hits.unwrap_or_default()
}

// ------------------------------------------------------------------ раскладка списка

#[derive(Clone)]
struct Item { s: String, name: String }
enum Line { Head(String), Cells(usize, usize) }
struct Row { y: f32, h: f32, line: Line }
#[derive(Default)]
struct Plan { items: Vec<Item>, rows: Vec<Row>, tops: Vec<f32>, h: f32 }

impl Plan {
    fn new(parts: Vec<(String, Vec<Item>)>, cols: usize, cell: f32) -> Plan {
        let mut p = Plan::default();
        for (title, items) in parts {
            p.tops.push(p.h);
            if items.is_empty() { continue; }
            p.rows.push(Row { y: p.h, h: HEAD, line: Line::Head(title) });
            p.h += HEAD;
            let (mut a, end) = (p.items.len(), p.items.len() + items.len());
            p.items.extend(items);
            while a < end {
                let b = (a + cols).min(end);
                p.rows.push(Row { y: p.h, h: cell, line: Line::Cells(a, b) });
                p.h += cell;
                a = b;
            }
        }
        p
    }

    /// ряды с ячейками: (верх, высота, от, до)
    fn cells(&self) -> impl DoubleEndedIterator<Item = (f32, f32, usize, usize)> + '_ {
        self.rows.iter().filter_map(|r| if let Line::Cells(a, b) = r.line { Some((r.y, r.h, a, b)) } else { None })
    }

    /// на n рядов вниз (вверх, если меньше нуля), столбец сохраняется
    fn step(&self, sel: usize, n: i32) -> usize {
        let c: Vec<_> = self.cells().collect();
        let Some(i) = c.iter().position(|r| sel >= r.2 && sel < r.3) else { return 0 };
        let j = (i as i32 + n).clamp(0, c.len() as i32 - 1) as usize;
        if j == i { return sel; }
        (c[j].2 + sel - c[i].2).min(c[j].3 - 1)
    }

    fn place(&self, sel: usize) -> Option<(f32, f32)> { self.cells().find(|r| sel >= r.2 && sel < r.3).map(|r| (r.0, r.0 + r.1)) }

    /// какой раздел виден при такой прокрутке
    fn at(&self, y: f32) -> usize { self.tops.iter().rposition(|&t| t <= y + 1.0).unwrap_or(0) }
}

// ------------------------------------------------------------------ картинки

/// ink: цвет надписи; None — цветной эмодзи
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key { s: String, w: u32, h: u32, ink: Option<(u8, u8, u8)> }

/// что умеет шрифт этой Windows
struct Known { emo: Vec<bool>, tone: Vec<bool>, kao: Vec<bool> }

struct Work { want: Vec<Key>, hwnd: isize, alive: bool }
static WORK: Mutex<Work> = Mutex::new(Work { want: Vec::new(), hwnd: 0, alive: false });
static WAKE: Condvar = Condvar::new();
static DONE: Mutex<Vec<(Key, Option<Pixmap>)>> = Mutex::new(Vec::new());
static KNOWN: OnceLock<Known> = OnceLock::new();
/// DirectWrite не запустился; следующее открытие панели попробует снова
static FAILED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static PICS: RefCell<HashMap<Key, Option<Rc<Img>>>> = RefCell::new(HashMap::new());
    static WIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
}

/// заказать картинки: прежний заказ заменяется, чтобы первым рисовалось то, что на экране
fn order(want: Vec<Key>, hwnd: HWND) {
    if FAILED.load(Ordering::SeqCst) { return; }
    let mut w = WORK.lock().unwrap_or_else(|e| e.into_inner());
    w.want = want;
    w.want.reverse();
    w.hwnd = hwnd as isize;
    if w.alive { WAKE.notify_one(); } else if !w.want.is_empty() || KNOWN.get().is_none() {
        w.alive = true;
        std::thread::spawn(worker);
    }
}

fn worker() {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let pen = ink::Pen::new();
    let tell = |h: isize| if h != 0 { host::redraw(h as HWND); };
    let pen = match pen {
        Ok(p) => p,
        Err(e) => {
            log(&format!("emoji: DirectWrite: {e}"));
            FAILED.store(true, Ordering::SeqCst);
            let h = { let mut w = WORK.lock().unwrap_or_else(|e| e.into_inner()); w.alive = false; w.want.clear(); w.hwnd };
            tell(h);
            return;
        }
    };
    KNOWN.get_or_init(|| {
        let b = book();
        Known { emo: b.list.iter().map(|e| pen.has(e.s)).collect(), tone: b.list.iter().map(|e| !e.light.is_empty() && pen.has(e.light)).collect(), kao: kao().map(|k| pen.has_text(k.0)).collect() }
    });
    let mut n = 0;
    tell(WORK.lock().unwrap_or_else(|e| e.into_inner()).hwnd);
    loop {
        let key = {
            let mut w = WORK.lock().unwrap_or_else(|e| e.into_inner());
            if w.want.is_empty() && n > 0 { n = 0; tell(w.hwnd); }
            if w.want.is_empty() {
                w = WAKE.wait_timeout_while(w, Duration::from_secs(20), |w| w.want.is_empty()).unwrap_or_else(|e| e.into_inner()).0;
                // панелью не пользуются: DirectWrite в памяти держать незачем
                if w.want.is_empty() { w.alive = false; break; }
            }
            let k = w.want.pop();
            if n >= 16 { n = 0; tell(w.hwnd); }
            k
        };
        let Some(key) = key else { continue };
        let pic = pen.draw(&key.s, key.w, key.h, key.ink).ok().flatten();
        DONE.lock().unwrap_or_else(|e| e.into_inner()).push((key, pic));
        n += 1;
    }
}

/// забрать готовые картинки у потока
fn collect() {
    let new = std::mem::take(&mut *DONE.lock().unwrap_or_else(|e| e.into_inner()));
    if new.is_empty() { return; }
    PICS.with(|p| {
        let mut p = p.borrow_mut();
        if p.len() > 3000 { p.clear(); }
        for (k, v) in new { p.insert(k, v.map(|v| Rc::new(Img::new(v)))); }
    });
}

/// рисование цветных и обычных надписей через DirectWrite
mod ink {
    use tiny_skia::Pixmap;
    use windows::core::{implement, w, Interface, Result, PCWSTR};
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::DirectWrite::*;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

    const BOX: f32 = 2000.0;

    pub struct Pen { dw: IDWriteFactory2, d2: ID2D1Factory, wic: IWICImagingFactory, fonts: IDWriteFontCollection, emoji: Option<IDWriteFont>, wide: f32, ink: f32 }

    /// текст для подбора шрифтов
    #[implement(IDWriteTextAnalysisSource)]
    struct Src { t: Vec<u16>, loc: Vec<u16> }

    impl IDWriteTextAnalysisSource_Impl for Src_Impl {
        fn GetTextAtPosition(&self, pos: u32, s: *mut *mut u16, n: *mut u32) -> Result<()> {
            let rest = self.t.get(pos as usize..).unwrap_or(&[]);
            unsafe { *s = if rest.is_empty() { std::ptr::null_mut() } else { rest.as_ptr() as *mut u16 }; *n = rest.len() as u32; }
            Ok(())
        }
        fn GetTextBeforePosition(&self, pos: u32, s: *mut *mut u16, n: *mut u32) -> Result<()> {
            let pos = (pos as usize).min(self.t.len());
            unsafe { *s = if pos == 0 { std::ptr::null_mut() } else { self.t.as_ptr() as *mut u16 }; *n = pos as u32; }
            Ok(())
        }
        fn GetParagraphReadingDirection(&self) -> DWRITE_READING_DIRECTION { DWRITE_READING_DIRECTION_LEFT_TO_RIGHT }
        fn GetLocaleName(&self, pos: u32, n: *mut u32, s: *mut *mut u16) -> Result<()> {
            unsafe { *n = (self.t.len() as u32).saturating_sub(pos); *s = self.loc.as_ptr() as *mut u16; }
            Ok(())
        }
        fn GetNumberSubstitution(&self, pos: u32, n: *mut u32, s: *mut Option<IDWriteNumberSubstitution>) -> Result<()> {
            unsafe { *n = (self.t.len() as u32).saturating_sub(pos); s.write(None); }
            Ok(())
        }
    }

    struct Ink { l: f32, t: f32, w: f32, h: f32 }

    impl Pen {
        pub fn new() -> Result<Pen> {
            unsafe {
                let dw: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
                let d2: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
                let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let mut fonts = None;
                dw.cast::<IDWriteFactory>()?.GetSystemFontCollection(&mut fonts, false)?;
                let fonts = fonts.ok_or_else(windows::core::Error::empty)?;
                let (mut i, mut ok) = (0, BOOL(0));
                fonts.FindFamilyName(w!("Segoe UI Emoji"), &mut i, &mut ok)?;
                let emoji = if ok.as_bool() { fonts.GetFontFamily(i)?.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).ok() } else { None };
                let mut p = Pen { dw, d2, wic, fonts, emoji, wide: 130.0, ink: 120.0 };
                let l = p.layout("\u{1F600}", 100.0, true)?;
                p.wide = p.width(&l)?;
                p.ink = p.ink(&l)?.w.max(50.0);
                Ok(p)
            }
        }

        unsafe fn layout(&self, s: &str, size: f32, color: bool) -> Result<IDWriteTextLayout> {
            let f = self.dw.CreateTextFormat(if color { w!("Segoe UI Emoji") } else { w!("Segoe UI") }, None, if color { DWRITE_FONT_WEIGHT_NORMAL } else { DWRITE_FONT_WEIGHT_SEMI_BOLD }, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("ru-ru"))?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            self.dw.CreateTextLayout(&s.encode_utf16().collect::<Vec<u16>>(), &f, BOX, BOX)
        }

        unsafe fn metrics(&self, l: &IDWriteTextLayout) -> Result<DWRITE_TEXT_METRICS> { let mut m = DWRITE_TEXT_METRICS::default(); l.GetMetrics(&mut m)?; Ok(m) }
        unsafe fn width(&self, l: &IDWriteTextLayout) -> Result<f32> { Ok(self.metrics(l)?.widthIncludingTrailingWhitespace) }

        /// где на самом деле лежит рисунок
        unsafe fn ink(&self, l: &IDWriteTextLayout) -> Result<Ink> {
            let o = l.GetOverhangMetrics()?;
            Ok(Ink { l: -o.left, t: -o.top, w: BOX + o.right + o.left, h: BOX + o.bottom + o.top })
        }

        /// есть ли такой эмодзи в шрифте одним рисунком: составной, которого шрифт не знает, распадается на несколько
        pub fn has(&self, s: &str) -> bool {
            let Some(f) = &self.emoji else { return false };
            unsafe {
                let mut n = 0;
                for c in s.chars() {
                    n += 1;
                    if !matches!(c as u32, 0xFE0F | 0x200D) && !f.HasCharacter(c as u32).map(|b| b.as_bool()).unwrap_or(false) { return false; }
                }
                if n == 1 { return true; }
                let wide = |s: &str| self.layout(s, 100.0, true).and_then(|l| self.width(&l));
                let Ok(w) = wide(s) else { return false };
                // бывают и узкие части (значок пола, бутылочка): тогда распавшийся выдаёт себя тем, что равен их сумме
                let parts: Vec<&str> = s.split('\u{200D}').collect();
                let sum = if parts.len() < 2 { f32::MAX } else { parts.iter().filter_map(|p| wide(p).ok()).sum() };
                w < self.wide * 1.6 && w < sum * 0.9
            }
        }

        /// найдётся ли шрифт для каждого знака надписи
        pub fn has_text(&self, s: &str) -> bool {
            let t: Vec<u16> = s.encode_utf16().collect();
            let n = t.len() as u32;
            let src: IDWriteTextAnalysisSource = Src { t, loc: "ru-ru\0".encode_utf16().collect() }.into();
            unsafe {
                let Ok(fb) = self.dw.GetSystemFontFallback() else { return false };
                let mut pos = 0;
                while pos < n {
                    let (mut len, mut font, mut k) = (0, None, 0.0);
                    if fb.MapCharacters(&src, pos, n - pos, &self.fonts, PCWSTR(w!("Segoe UI").as_ptr()), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, &mut len, &mut font, &mut k).is_err() || font.is_none() || len == 0 { return false; }
                    pos += len;
                }
            }
            true
        }

        /// картинка w×h точек: рисунок по центру, лишнее ужимается
        pub fn draw(&self, s: &str, w: u32, h: u32, col: Option<(u8, u8, u8)>) -> Result<Option<Pixmap>> {
            let (fw, fh) = (w as f32, h as f32);
            unsafe {
                let color = col.is_none();
                let mut size = if color { fh * 100.0 / self.ink } else { fh * 0.5 };
                let mut l = self.layout(s, size, color)?;
                let (mw, mh) = if color { let i = self.ink(&l)?; (i.w, i.h) } else { let m = self.metrics(&l)?; (m.width, m.height) };
                let k = (fw / mw.max(1.0)).min(fh / mh.max(1.0));
                if k < 1.0 { size *= k; l = self.layout(s, size, color)?; }
                let (x, y) = if color { let i = self.ink(&l)?; ((fw - i.w) / 2.0 - i.l, (fh - i.h) / 2.0 - i.t) } else { let m = self.metrics(&l)?; ((fw - m.width) / 2.0, (fh - m.height) / 2.0) };
                let bmp = self.wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
                let props = D2D1_RENDER_TARGET_PROPERTIES { dpiX: 96.0, dpiY: 96.0, ..Default::default() };
                let rt = self.d2.CreateWicBitmapRenderTarget(&bmp, &props)?;
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let c = col.unwrap_or((90, 90, 90));
                let brush = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: 1.0 }, None)?;
                rt.BeginDraw();
                rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                rt.DrawTextLayout(D2D_POINT_2F { x, y }, &l, &brush, if color { D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT } else { D2D1_DRAW_TEXT_OPTIONS_NONE });
                rt.EndDraw(None, None)?;
                drop(rt);
                let Some(mut pm) = Pixmap::new(w, h) else { return Ok(None) };
                bmp.CopyPixels(std::ptr::null(), w * 4, pm.data_mut())?;
                for p in pm.data_mut().chunks_exact_mut(4) { p.swap(0, 2); }
                Ok(if pm.data().iter().skip(3).step_by(4).any(|&a| a > 0) { Some(pm) } else { None })
            }
        }
    }
}

// ------------------------------------------------------------------ вставка

/// нажатия, которыми набирается строка: каждая половина UTF-16 нажимается и отпускается
fn strokes(s: &str) -> Vec<(u16, bool)> { s.encode_utf16().flat_map(|u| [(u, false), (u, true)]).collect() }

fn send(s: &str) -> bool {
    let inp: Vec<INPUT> = strokes(s).into_iter().map(|(u, up)| unsafe {
        let mut i: INPUT = std::mem::zeroed();
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki.wScan = u;
        i.Anonymous.ki.dwFlags = KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 };
        i
    }).collect();
    unsafe { SendInput(inp.len() as u32, inp.as_ptr(), std::mem::size_of::<INPUT>() as i32) > 0 }
}

/// вернуть прежнее окно вперёд и набрать в нём; не вышло — эмодзи остаётся в буфере обмена, о чём Mimi и говорит
fn paste(s: String, prev: isize) {
    back();
    std::thread::spawn(move || {
        let held = || [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| unsafe { GetAsyncKeyState(*k as i32) } < 0);
        let there = || alive(prev) && unsafe { GetForegroundWindow() } as isize == prev;
        for _ in 0..50 { if there() && !held() { break; } std::thread::sleep(Duration::from_millis(10)); }
        // окну нужно время вернуть курсор в поле ввода
        std::thread::sleep(Duration::from_millis(60));
        // с зажатой Win или Ctrl программа приняла бы знак за сочетание клавиш
        if there() && !held() && send(&s) { return; }
        if set_clipboard(&s) { notify("Скопировано", "Вставить сразу не получилось. Нажмите Ctrl+V там, где нужно.", "", None); }
    });
}

// ------------------------------------------------------------------ окно

/// номер вкладки каомодзи: после недавних и разделов
fn kao_tab() -> usize { book().cats.len() + 1 }

pub struct EmojiView {
    q: TextEdit, sc: Scroll, sel: usize, prev: isize, shown_at: f64,
    recent: Vec<String>, tone: usize, tones: bool, kaos: bool,
    /// выбрано клавишей Enter: вставка начнётся, когда её отпустят, иначе она дойдёт до чужого окна
    wait: Option<String>,
    plan: Plan, made: Option<(String, usize, bool, bool)>, jump: Option<usize>,
}

impl EmojiView {
    fn new() -> Self {
        EmojiView { q: TextEdit::default(), sc: Scroll::default(), sel: 0, prev: 0, shown_at: 0.0, recent: Vec::new(), tone: 0, tones: false, kaos: false, plan: Plan::default(), wait: None, made: None, jump: None }
    }

    /// собрать список заново, если поменялись запрос, цвет кожи или вкладка
    fn remake(&mut self) {
        let known = KNOWN.get();
        let failed = FAILED.load(Ordering::SeqCst);
        let key = (self.q.text.trim().to_string(), self.tone, self.kaos, known.is_some() || failed);
        if self.made.as_ref() == Some(&key) { return; }
        let b = book();
        let q = &key.0;
        let parts = if self.kaos {
            let ok = |i: usize| !failed && known.is_none_or(|k| k.kao.get(i) == Some(&true));
            let all: Vec<(&str, &str)> = kao().collect();
            let item = |i: usize| Item { s: all[i].0.into(), name: String::new() };
            if q.is_empty() {
                let mut n = 0;
                KAO.iter().map(|(t, v)| { let a = n; n += v.len(); (t.to_string(), (a..n).filter(|&i| ok(i)).map(item).collect()) }).collect()
            } else { vec![("Нашлось".to_string(), search(q, all.iter().map(|k| (k.0, k.1, ""))).into_iter().filter(|&i| ok(i)).map(item).collect())] }
        } else {
            let ok = |i: usize| !failed && known.is_none_or(|k| k.emo.get(i) == Some(&true));
            let item = |i: usize| { let e = &b.list[i]; let t = if known.is_none_or(|k| k.tone.get(i) == Some(&true)) { self.tone } else { 0 }; Item { s: toned(e, t), name: e.name.into() } };
            if q.is_empty() {
                let rec = self.recent.iter().filter_map(|s| { let i = *b.by.get(&bare(s))?; ok(i).then(|| Item { s: s.clone(), name: b.list[i].name.into() }) }).collect();
                std::iter::once(("Недавние".to_string(), rec)).chain(b.cats.iter().enumerate().map(|(n, (t, a))| {
                    let end = b.cats.get(n + 1).map(|c| c.1).unwrap_or(b.list.len());
                    (t.to_string(), (*a..end).filter(|&i| ok(i)).map(item).collect())
                })).collect()
            } else if let Some(&i) = b.by.get(&bare(q)) { vec![("Нашлось".to_string(), if ok(i) { vec![item(i)] } else { Vec::new() })] }
            else { vec![("Нашлось".to_string(), search(q, b.list.iter().map(|e| (e.name, e.ru, e.en))).into_iter().filter(|&i| ok(i)).map(item).collect())] }
        };
        let (cols, cell) = if self.kaos { (KCOLS, KCELL) } else { (COLS, CELL) };
        let (was, at) = (self.plan.items.get(self.sel).map(|i| bare(&i.s)), self.sel);
        self.plan = Plan::new(parts, cols, cell);
        // цвет кожи и готовность шрифта место в списке не сбивают
        if self.made.as_ref().is_none_or(|m| m.0 != key.0 || m.2 != key.2) { self.sel = 0; self.sc.reset(); }
        // часть эмодзи могла исчезнуть из списка: выбор остаётся на том же знаке, а не на том же месте
        else if let Some(i) = was.and_then(|w| self.plan.items.iter().enumerate().filter(|i| bare(&i.1.s) == w).map(|i| i.0).min_by_key(|i| i.abs_diff(at))) { self.sel = i; }
        self.sc.content = self.plan.h;
        self.sel = self.sel.min(self.plan.items.len().saturating_sub(1));
        self.made = Some(key);
    }

    fn tab(&self) -> usize {
        if self.kaos { return kao_tab(); }
        let t = self.plan.at(self.sc.target);
        // пустые недавние: первым виден раздел со смайлами
        if t == 0 && self.recent.is_empty() { 1 } else { t }
    }

    fn open_tab(&mut self, t: usize) {
        let kaos = t == kao_tab();
        if kaos && self.kaos && self.q.text.is_empty() { self.sel = 0; self.sc.target = 0.0; return; }
        self.q.set("");
        self.kaos = kaos;
        self.jump = Some(if kaos { 0 } else { t });
    }
}

pub fn create() {
    let mut sp = Spec::layered("MimiEmoji");
    sp.noactivate = false;
    let h = host::create(sp, Box::new(EmojiView::new()));
    WIN.with(|w| w.set(h));
}

fn close() {
    host::hide(WIN.with(|w| w.get()));
    // просмотренные картинки занимают десятки мегабайт; первый экран оставляем
    PICS.with(|p| if let Ok(mut p) = p.try_borrow_mut() { if p.len() > 400 { p.clear(); } });
}

/// окно, которому можно вернуть клавиатуру: спрятавшееся («Выполнить», Win+V) уже не считается
fn alive(h: isize) -> bool { h != 0 && unsafe { IsWindowVisible(h as HWND) } != 0 }

/// Закрыть и вернуть клавиатуру туда, где она была. Сначала вернуть: у спрятанного окна Windows это право отбирает
fn back() {
    let h = WIN.with(|w| w.get());
    let prev = host::with_view(h, |v| unsafe { &*(v as *mut dyn View as *mut EmojiView) }.prev).unwrap_or(0);
    if alive(prev) && unsafe { GetForegroundWindow() } == h { super::force_foreground(prev as HWND); }
    close();
}

pub fn toggle() {
    let h = WIN.with(|w| w.get());
    if h.is_null() { return; }
    if host::visible(h) { back(); return; }
    FAILED.store(false, Ordering::SeqCst);
    super::start::hide();
    super::popup::close();
    let prev = unsafe { GetForegroundWindow() } as isize;
    let (ax, ay) = super::clip::anchor();
    host::with_view(h, |v| {
        let v = unsafe { &mut *(v as *mut dyn View as *mut EmojiView) };
        *v = EmojiView { prev, shown_at: host::now(), recent: reg_multi(HKCU, MIMI_KEY, "EmojiRecent"), tone: setting("EmojiTone").and_then(|s| s.parse().ok()).unwrap_or(0usize).min(5), ..EmojiView::new() };
    });
    let s = host::scale_at(h, ax, ay);
    let (pw, ph) = (((W + PAD * 2.0) * s) as i32, ((H + PAD * 2.0) * s) as i32);
    // экран, где стоит курсор ввода, а не обязательно основной
    let wa = unsafe {
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromPoint(POINT { x: ax, y: ay }, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 { mi.rcWork } else { primary_monitor() }
    };
    let x = (ax - (PAD * s) as i32).min(wa.right - pw).max(wa.left);
    let y = if ay + ph > wa.bottom { (ay - ph - (30.0 * s) as i32).max(wa.top) } else { ay - (PAD * s) as i32 };
    unsafe { SetWindowPos(h, HWND_TOPMOST, x, y, pw, ph, SWP_NOACTIVATE); }
    host::show(h, true);
    super::force_foreground(h);
}

/// значок вкладки в квадрате 24×24, растянутом до size
fn tab_icon(c: &mut Canvas, t: usize, x: f32, y: f32, size: f32, col: Rgba) {
    let k = size / 24.0;
    let ic = match t { 0 => Ic::Clock, 2 => Ic::User, 3 => Ic::Paw, 5 => Ic::Globe, 6 => Ic::Star, 7 => Ic::Camera, 8 => Ic::Heart, _ => Ic::Dots };
    let mut pb = PathBuilder::new();
    let at = |a: f32, b: f32| (x + a * k, y + b * k);
    match t {
        1 => {
            let (cx, cy) = at(12.0, 12.0);
            c.ring(cx, cy, 9.0 * k, 1.8 * k, col);
            for a in [9.0, 15.0] { let (ex, ey) = at(a, 10.0); c.circle(ex, ey, 1.4 * k, col); }
            let ((x0, y0), (x1, y1), (x2, y2)) = (at(8.0, 14.0), at(12.0, 18.4), at(16.0, 14.0));
            pb.move_to(x0, y0);
            pb.quad_to(x1, y1, x2, y2);
        }
        4 => {
            // чашка с ручкой и паром
            for (i, (a, b)) in [(4.0, 10.0), (17.0, 10.0), (17.0, 15.0), (12.5, 20.0), (8.5, 20.0), (4.0, 15.0), (4.0, 10.0)].into_iter().enumerate() { let (a, b) = at(a, b); if i == 0 { pb.move_to(a, b) } else { pb.line_to(a, b) } }
            let ((x0, y0), (x1, y1), (x2, y2)) = (at(17.0, 11.0), at(22.5, 13.5), at(16.5, 16.0));
            pb.move_to(x0, y0);
            pb.quad_to(x1, y1, x2, y2);
            for a in [8.5, 12.5] { let ((a0, b0), (a1, b1)) = (at(a, 4.0), at(a, 7.0)); pb.move_to(a0, b0); pb.line_to(a1, b1); }
        }
        _ if t == kao_tab() => { c.text_center(F::Extra, size * 0.72, x + size / 2.0, y + size * 0.72, col, ";-)"); return; }
        _ => { icon(c, ic, x, y, size, col); return; }
    }
    if let Some(p) = pb.finish() { c.path_stroke(&p, 1.8 * k, col); }
}

impl View for EmojiView {
    fn dismiss(&mut self, _hwnd: HWND) { host::later(back); }

    fn frame(&mut self, ui: &mut Ui) {
        // смена темы и разрешения просит кадр у всех окон, а до первого открытия рисовать нечего
        if !ui.hwnd.is_null() && self.shown_at == 0.0 { return; }
        let p = ui.p;
        let (x, y, w, h) = (PAD, PAD, ui.w - PAD * 2.0, ui.h - PAD * 2.0);
        let a = ui.appear(0xE300, 0.16);
        let y = y + (1.0 - a) * 8.0;
        ui.c.shadow(x, y, w, h, 24.0, 14.0, p.shadow, if p.dark { 160 } else { 70 });
        ui.c.rrect(x, y, w, h, 24.0, p.glass);
        ui.c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 24.0, 1.0, if p.dark { Rgba(255, 255, 255, 20) } else { Rgba(74, 47, 40, 24) });
        collect();

        // стрелки водят по эмодзи, поэтому забираем их раньше поля поиска
        let mut mv: Vec<u16> = Vec::new();
        for k in [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_PRIOR, VK_NEXT] { while ui.key_mod(k, false, false) { mv.push(k); } }
        let (enter, esc) = (ui.key(VK_RETURN), ui.key(VK_ESCAPE));
        let turn = if ui.key_mod(VK_TAB, false, false) { 1 } else if ui.key_mod(VK_TAB, false, true) { -1 } else { 0 };
        if esc { if self.tones { self.tones = false; } else { host::later(back); } }
        ui.inp.focus = FIND;
        let mouse = ui.inp.pressed;
        edit(ui, FIND, &mut self.q, x + 12.0, y + 12.0, w - 24.0, 40.0, if self.kaos { "Найти: радость, кот, стол" } else { "Найти: кот, сердце, party" }, Some(Ic::Search));
        self.remake();

        // вкладки
        let n = kao_tab() + 1;
        let cur = self.tab();
        if turn != 0 {
            let first = if self.recent.is_empty() { 1 } else { 0 };
            let m = (n - first) as i32;
            self.open_tab(((cur as i32 - first as i32 + turn).rem_euclid(m)) as usize + first);
        }
        let tw = (w - 24.0) / n as f32;
        let searching = !self.q.text.trim().is_empty();
        if !searching || self.kaos {
            let ax = ui.anim(0xE303, x + 12.0 + cur as f32 * tw, 0.05);
            ui.c.rrect(ax + (tw - 34.0) / 2.0, y + 60.0, 34.0, 32.0, 11.0, p.nav);
        }
        let names = ["Недавние"].into_iter().chain(book().cats.iter().map(|c| c.0)).chain(["Каомодзи"]);
        let mut tip = None;
        for (t, name) in names.enumerate() {
            let tx = x + 12.0 + t as f32 * tw;
            let hov = ui.hover(tx, y + 60.0, tw, 32.0);
            let on = t == cur && (!searching || self.kaos);
            let off = t == 0 && self.recent.is_empty();
            if hov && !off { ui.cursor(Cursor::Hand); if !on { ui.c.rrect(tx + (tw - 34.0) / 2.0, y + 60.0, 34.0, 32.0, 11.0, p.hover); } tip = Some(name); }
            tab_icon(ui.c, t, tx + (tw - 19.0) / 2.0, y + 66.5, 19.0, if on { p.on_nav } else if off { p.faint.a(110) } else if hov { p.ink } else { p.muted });
            if !off && ui.clicked(tx, y + 60.0, tw, 32.0) { self.open_tab(t); }
        }
        self.remake();

        // список
        let (lx, ly, lw, lh) = (x + 8.0, y + 98.0, w - 16.0, h - 98.0 - 58.0);
        self.sc.view = lh;
        if let Some(t) = self.jump.take() {
            let top = self.plan.tops.get(t).copied().unwrap_or(0.0);
            self.sc.target = top.min(self.sc.max());
            self.sel = self.plan.cells().find(|r| r.0 >= top).map(|r| r.2).unwrap_or(0);
        }
        let last = self.plan.items.len().saturating_sub(1);
        for k in &mv {
            self.sel = match *k {
                VK_LEFT => self.sel.saturating_sub(1),
                VK_RIGHT => (self.sel + 1).min(last),
                VK_UP => self.plan.step(self.sel, -1),
                VK_DOWN => self.plan.step(self.sel, 1),
                VK_PRIOR => self.plan.step(self.sel, -5),
                _ => self.plan.step(self.sel, 5),
            };
        }
        if !mv.is_empty() {
            // к первому ряду раздела показываем и заголовок
            if let Some((t, b)) = self.plan.place(self.sel) { let top = if self.plan.tops.contains(&(t - HEAD)) { t - HEAD } else { t }; self.sc.reveal(top, b + 4.0); }
        }
        let off = scroll_begin(ui, LIST, &mut self.sc, lx, ly, lw, lh);
        let (cols, cell) = if self.kaos { (KCOLS, KCELL) } else { (COLS, CELL) };
        let cw = (lw - 16.0) / cols as f32;
        let s = ui.c.s;
        let ink = self.kaos.then_some((p.ink.0, p.ink.1, p.ink.2));
        let size = if self.kaos { (((cw - 18.0) * s).round().max(1.0) as u32, ((cell - 8.0) * s).round().max(1.0) as u32) } else { let n = (PIC * s).round().max(1.0) as u32; (n, n) };
        let key = |i: &Item| Key { s: i.s.clone(), w: size.0, h: size.1, ink };
        let (mut want, mut later) = (Vec::new(), Vec::new());
        let mut hot = None;
        if enter && self.wait.is_none() { self.wait = self.plan.items.get(self.sel).map(|i| i.s.clone()); }
        let mut go = None;
        PICS.with(|pics| {
            let pics = pics.borrow();
            for r in &self.plan.rows {
                let ry = ly + r.y - off;
                if ry > ly + lh * 2.0 { break; }
                if ry + r.h < ly { continue; }
                let seen = ry < ly + lh;
                match &r.line {
                    Line::Head(t) => if seen { ui.c.text(F::Bold, 12.5, lx + 12.0, ry + 22.0, p.muted, t); },
                    Line::Cells(a, b) => for i in *a..*b {
                        let it = &self.plan.items[i];
                        let k = key(it);
                        let pic = pics.get(&k);
                        // следующий экран готовим заранее
                        if !seen { if pic.is_none() { later.push(k); } continue; }
                        let cx = lx + 6.0 + (i - a) as f32 * cw;
                        let (gx, gy, gw, gh) = (cx + 2.0, ry + 2.0, cw - 4.0, cell - 4.0);
                        let hov = ui.hover(lx, ly, lw, lh) && ui.hover(cx, ry, cw, cell);
                        let on = i == self.sel;
                        if hov { hot = Some(i); ui.cursor(Cursor::Hand); }
                        if self.kaos || on || hov { ui.c.rrect(gx, gy, gw, gh, 12.0, if on { p.sel } else if hov { p.press } else { p.hover }); }
                        if on { ui.c.rrect_stroke(gx + 0.5, gy + 0.5, gw - 1.0, gh - 1.0, 12.0, 1.5, p.accent.a(150)); }
                        let (iw, ih) = (size.0 as f32 / s, size.1 as f32 / s);
                        match pic {
                            Some(Some(img)) => ui.c.image(img, cx + (cw - iw) / 2.0, ry + (cell - ih) / 2.0, iw, ih, 1.0),
                            Some(None) => {}
                            None => { if !self.kaos { ui.c.circle(cx + cw / 2.0, ry + cell / 2.0, 11.0, p.hover); } want.push(k); }
                        }
                        if hov && !self.tones && ui.clicked(cx, ry, cw, cell) { go = Some(i); }
                    },
                }
            }
        });
        want.extend(later);
        scroll_end(ui, LIST, &mut self.sc, lx, ly, lw, lh, self.plan.h);
        if self.plan.items.is_empty() {
            let (t, d) = if searching { ("Ничего не нашлось", "Попробуйте другое слово: огонь, праздник, cat") } else { ("Цветных эмодзи тут нет", "В этой Windows не нашёлся их шрифт") };
            let img = crate::art::get(crate::art::Pose::Oops);
            let iw = 120.0 * img.w() as f32 / img.h() as f32;
            ui.c.image(&img, x + (w - iw) / 2.0, ly + 24.0, iw, 120.0, 1.0);
            ui.c.text_center(F::Bold, 14.0, x + w / 2.0, ly + 176.0, p.ink, t);
            ui.c.text_center(F::Medium, 12.5, x + w / 2.0, ly + 198.0, p.muted, d);
        }

        // внизу — что выбрано, справа цвет кожи
        let fy = y + h - 54.0;
        ui.c.rect(x + 16.0, fy, w - 32.0, 1.0, p.line);
        let show = self.plan.items.get(hot.unwrap_or(self.sel));
        let mut nx = x + 20.0;
        if let (false, Some(it)) = (self.kaos, show) {
            let k = key(it);
            PICS.with(|pics| match pics.borrow().get(&k) { Some(Some(img)) => ui.c.image(img, x + 16.0, fy + 13.0, PIC, PIC, 1.0), Some(None) => {} None => want.insert(0, k) });
            nx = x + 54.0;
        }
        let text = tip.map(|t| t.to_string()).or_else(|| if self.kaos { Some("Enter — вставить, Tab — другой раздел".into()) } else { show.map(|i| i.name.clone()) }).unwrap_or_default();
        let mut ch = text.chars();
        let text: String = ch.next().map(|c| c.to_uppercase().collect::<String>() + ch.as_str()).unwrap_or_default();
        ui.c.text_fit(F::Semi, 13.5, nx, fy + 32.0, x + w - 60.0 - nx, if self.kaos && tip.is_none() { p.muted } else { p.ink }, &text);
        if !self.kaos {
            let (bx, by) = (x + w - 48.0, fy + 10.0);
            let hv = ui.hover(bx, by, 34.0, 34.0);
            if hv || self.tones { ui.c.rrect(bx, by, 34.0, 34.0, 11.0, p.hover); ui.cursor(if hv { Cursor::Hand } else { Cursor::Arrow }); }
            ui.c.circle(bx + 17.0, by + 17.0, 9.0, TONE_COLORS[self.tone]);
            ui.c.ring(bx + 17.0, by + 17.0, 8.5, 1.0, p.ink.a(60));
            let (sx, sy, sw, sh) = (x + w - 14.0 - 6.0 * 34.0 - 12.0, fy - 78.0, 6.0 * 34.0 + 12.0, 74.0);
            if self.tones {
                ui.layer = 1;
                ui.overlay(sx, sy, sw, sh);
                ui.c.shadow(sx, sy, sw, sh, 18.0, 10.0, p.shadow, if p.dark { 150 } else { 60 });
                ui.c.rrect(sx, sy, sw, sh, 18.0, if p.dark { p.press } else { p.card });
                ui.c.text(F::Bold, 12.5, sx + 14.0, sy + 23.0, p.muted, "Цвет кожи");
                for (i, c) in TONE_COLORS.iter().enumerate() {
                    let (cx, cy) = (sx + 6.0 + i as f32 * 34.0, sy + 32.0);
                    let hv = ui.hover(cx, cy, 34.0, 34.0);
                    if hv { ui.cursor(Cursor::Hand); }
                    if i == self.tone || hv { ui.c.ring(cx + 17.0, cy + 17.0, 14.0, 2.0, if i == self.tone { p.accent } else { p.faint }); }
                    ui.c.circle(cx + 17.0, cy + 17.0, 10.0, *c);
                    ui.c.ring(cx + 17.0, cy + 17.0, 9.5, 1.0, p.ink.a(60));
                    if ui.clicked(cx, cy, 34.0, 34.0) { self.tone = i; self.tones = false; set_setting("EmojiTone", &i.to_string()); ui.animate(); }
                }
                ui.layer = 0;
                // щелчок мимо только закрывает палитру, эмодзи под ним не вставляется
                if ui.inp.released && !ui.inside(sx, sy, sw, sh) && !ui.inside(bx, by, 34.0, 34.0) { self.tones = false; }
            }
            if ui.clicked(bx, by, 34.0, 34.0) { self.tones = !self.tones; ui.animate(); }
        }
        if !want.is_empty() || KNOWN.get().is_none() { order(want, ui.hwnd); }

        let mut put = go.and_then(|i| self.plan.items.get(i)).map(|i| i.s.clone());
        if put.is_none() && self.wait.is_some() {
            if unsafe { GetAsyncKeyState(VK_RETURN as i32) } >= 0 { put = self.wait.take(); } else { ui.animate(); }
        }
        if let Some(s) = put {
            let prev = self.prev;
            if !self.kaos {
                remember(&mut self.recent, &s);
                reg_set_multi(HKCU, MIMI_KEY, "EmojiRecent", &self.recent);
            }
            host::later(move || paste(s, prev));
        }
        if mouse && !ui.inside(x, y, w, h) { host::later(back); }
    }

    fn activated(&mut self, _hwnd: HWND, active: bool) {
        if active { return; }
        // ушли в другое окно, не отпустив Enter: туда эмодзи не просили
        self.wait = None;
        if host::now() - self.shown_at > 0.3 { host::later(close); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// составной эмодзи, который шрифт рисует двумя картинками рядом, в панель не попадает
    #[test]
    fn joined_ones_are_whole() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let pen = ink::Pen::new().unwrap();
        for s in ["\u{1F469}\u{200D}\u{1F37C}", "\u{1F935}\u{200D}\u{2640}\u{FE0F}", "\u{1F3F3}\u{FE0F}\u{200D}\u{26A7}\u{FE0F}"] { assert!(!pen.has(s), "{s}"); }
        for s in ["\u{1F468}\u{200D}\u{1F4BB}", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}", "\u{1F3F4}\u{200D}\u{2620}\u{FE0F}", "\u{1F415}\u{200D}\u{1F9BA}"] { assert!(pen.has(s), "{s}"); }
    }

    #[test]
    fn choice_stays_on_the_same_sign() {
        let mut v = EmojiView::new();
        v.remake();
        let n = v.plan.items.len();
        v.sel = 40;
        let s = v.plan.items[40].s.clone();
        // список стал короче: ушли те, кого нет в шрифте
        v.made.as_mut().unwrap().3 = !v.made.as_ref().unwrap().3;
        v.plan.items.drain(..5);
        v.sel = 35;
        v.remake();
        assert_eq!((v.plan.items.len(), v.plan.items[v.sel].s.clone()), (n, s));
    }

    fn found(q: &str) -> Vec<&'static str> { search(q, book().list.iter().map(|e| (e.name, e.ru, e.en))).into_iter().map(|i| book().list[i].s).collect() }

    #[test]
    fn list() {
        let b = book();
        assert_eq!(b.cats.len(), 8);
        assert!(b.list.len() > 1500 && b.by.len() == b.list.len());
        assert!(b.list.iter().all(|e| !e.name.is_empty() && !e.en.is_empty()));
        // флаги стран Windows рисует буквами: их тут быть не должно
        assert!(!b.list.iter().any(|e| e.s.chars().any(|c| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c))));
    }

    #[test]
    fn finding() {
        for (q, e) in [("кот", "🐈"), ("сердце", "❤️"), ("Ёлка", "🎄"), ("fire", "🔥"), ("thumbs up", "👍"), ("лайк", "👍"), ("ракета", "🚀"), ("rjn", "🐈"), ("собаками", "🐕"), ("+1", "👍")] {
            let v = found(q);
            assert!(v.iter().take(40).any(|x| *x == e), "{q}: {:?}", &v[..v.len().min(12)]);
        }
        assert!(found("ъъъ").is_empty() && found("  ").is_empty());
    }

    #[test]
    fn skin() {
        let b = book();
        let e = &b.list[b.by["👍"]];
        assert_eq!((toned(e, 0).as_str(), toned(e, 1).as_str(), toned(e, 5).as_str()), ("👍", "👍🏻", "👍🏿"));
        assert_eq!(toned(&b.list[b.by["🔥"]], 3), "🔥");
        assert_eq!(b.by.get(&bare("👍🏿")), b.by.get("👍"));
    }

    #[test]
    fn recent() {
        let mut v = Vec::new();
        for i in 0..40 { remember(&mut v, &i.to_string()); }
        remember(&mut v, "20");
        assert_eq!((v.len(), v[0].as_str(), v[1].as_str()), (RECENT, "20", "39"));
        assert_eq!(v.iter().filter(|s| *s == "20").count(), 1);
    }

    #[test]
    fn moving() {
        let it = |n: usize| (0..n).map(|i| Item { s: i.to_string(), name: String::new() }).collect::<Vec<_>>();
        // 8 + 2, пустой раздел, 5
        let p = Plan::new(vec![("а".into(), it(10)), ("б".into(), it(0)), ("в".into(), it(5))], 8, CELL);
        assert_eq!((p.step(7, 1), p.step(9, 1), p.step(14, 1), p.step(14, -1), p.step(0, -1), p.step(3, 5)), (9, 11, 14, 9, 0, 13));
        assert_eq!((p.at(0.0), p.at(p.tops[2]), p.place(10).unwrap().0), (0, 2, p.tops[2] + HEAD));
        assert_eq!(Plan::default().step(0, 1), 0);
    }

    #[test]
    fn typing() {
        assert_eq!(strokes("🔥"), [(0xD83D, false), (0xD83D, true), (0xDD25, false), (0xDD25, true)]);
        assert_eq!(strokes("я").len(), 2);
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn shots() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        let t = std::time::Instant::now();
        let snap = |v: &mut EmojiView, name: &str, scale: f32, mouse: Option<(f32, f32)>| {
            let path = format!("{dir}/{name}.png");
            // картинки рисует другой поток: повторяем кадр, пока заказ не выполнен
            for i in 0..200 {
                host::snapshot(v, W + PAD * 2.0, H + PAD * 2.0, scale, &path, true, mouse);
                if i > 0 && KNOWN.get().is_some() && WORK.lock().unwrap().want.is_empty() && DONE.lock().unwrap().is_empty() { break; }
                std::thread::sleep(Duration::from_millis(15));
            }
            host::snapshot(v, W + PAD * 2.0, H + PAD * 2.0, scale, &path, true, mouse);
        };
        let recent: Vec<String> = ["🔥", "👍🏼", "❤️", "😂", "🎄", "🐈", "👨‍💻", "🚀", "✨", "🥰"].iter().map(|s| s.to_string()).collect();
        for (dark, th) in [(false, "light"), (true, "dark")] {
            host::set_dark(dark);
            let mut v = EmojiView { recent: recent.clone(), ..EmojiView::new() };
            snap(&mut v, &format!("emoji_{th}"), 1.5, None);
            println!("{th}: {} мс", t.elapsed().as_millis());
            v.tone = 3;
            v.jump = Some(2);
            snap(&mut v, &format!("emoji_people_{th}"), 1.5, None);
            v.tones = true;
            snap(&mut v, &format!("emoji_tones_{th}"), 1.5, None);
            v.tones = false;
            v.q.set("сердце");
            snap(&mut v, &format!("emoji_find_{th}"), 1.5, Some((120.0, 170.0)));
            v.q.set("ъъъ");
            snap(&mut v, &format!("emoji_none_{th}"), 1.5, None);
            v.open_tab(kao_tab());
            snap(&mut v, &format!("emoji_kao_{th}"), 1.5, None);
        }
        let k = KNOWN.get().unwrap();
        let no = |v: &[bool]| v.iter().filter(|x| !**x).count();
        println!("нет в шрифте: {} из {}, каомодзи {} из {}", no(&k.emo), k.emo.len(), no(&k.kao), k.kao.len());
        println!("{}", book().list.iter().zip(&k.emo).filter(|x| !x.1).map(|x| x.0.name).collect::<Vec<_>>().join(", "));
        println!("{}", kao().zip(&k.kao).filter(|x| !x.1).map(|x| x.0 .0).collect::<Vec<_>>().join("   "));
        println!("без цвета кожи: {}", book().list.iter().zip(&k.tone).filter(|x| !x.0.light.is_empty() && !x.1).map(|x| x.0.name).collect::<Vec<_>>().join(", "));
    }

    /// лист со всеми эмодзи раздела: видно пустые и сдвинутые
    #[test]
    fn shot_all() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let pen = ink::Pen::new().unwrap();
        let v: Vec<&Emo> = book().list.iter().filter(|e| pen.has(e.s)).collect();
        let (n, cols) = (36u32, 48usize);
        let mut c = Canvas::new(n * cols as u32, n * v.len().div_ceil(cols) as u32, 1.0);
        c.clear(Rgba(255, 255, 255, 255));
        for (i, e) in v.iter().enumerate() {
            let pic = pen.draw(e.s, 28, 28, None).unwrap();
            assert!(pic.is_some(), "{}", e.name);
            if let Some(pm) = pic { c.image(&Img::new(pm), ((i % cols) as u32 * n + 4) as f32, ((i / cols) as u32 * n + 4) as f32, 28.0, 28.0, 1.0); }
        }
        c.pm.save_png(format!("{dir}/emoji_all.png")).unwrap();
    }
}
