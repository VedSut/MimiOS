//! Погода поверх обычных обоев: снег, дождь, туман, лепестки. Рисует видеокарта (Direct2D), одним вызовом на все частицы.
//! Место каждой частицы — функция времени: ничего не копится, а на паузе время просто стоит.

use super::Scene;
use crate::util::wide;
use crate::video::cover;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};
use windows::core::{w, Interface, Result, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{GENERIC_READ, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// белые заготовки в одной картинке; цвет и прозрачность у каждой частицы свои
const ATLAS: (u32, u32) = (512, 320);
const SMALL: [u32; 4] = [0, 0, 16, 16];
const FLAKE: [u32; 4] = [16, 0, 48, 32];
const SOFT: [u32; 4] = [48, 0, 112, 64];
const DROP: [u32; 4] = [112, 0, 120, 64];
const PETAL: [u32; 4] = [128, 0, 192, 64];
const CLOUD: [u32; 4] = [0, 64, 512, 320];

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sprite { dst: [f32; 4], src: [u32; 4], color: [f32; 4], m: Matrix3x2 }

/// w×h с центром в (x, y), повёрнуто на a
fn sprite(x: f32, y: f32, w: f32, h: f32, a: f32, src: [u32; 4], color: [f32; 4]) -> Sprite {
    let (s, c) = a.sin_cos();
    Sprite { dst: [-w / 2.0, -h / 2.0, w / 2.0, h / 2.0], src, color, m: Matrix3x2 { M11: c, M12: s, M21: -s, M22: c, M31: x, M32: y } }
}

/// постоянное «случайное» число 0..1: k-е свойство частицы i
fn rnd(i: usize, k: u32) -> f32 {
    let mut v = (i as u32).wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B).wrapping_add(0x5bd1);
    for m in [0x7FEB_352Du32, 0x846C_A68B] { v = (v ^ (v >> 15)).wrapping_mul(m); }
    (v ^ (v >> 16)) as f32 / u32::MAX as f32
}

/// частицы в момент t (секунды) на поле w×h
fn sprites(scene: Scene, t: f64, w: f32, h: f32, out: &mut Vec<Sprite>) {
    out.clear();
    let s = (h / 1080.0).max(0.5);
    let n = |per_hd: f32, max: usize| ((w * h / (s * s) / (1920.0 * 1080.0) * per_hd) as usize).clamp(4, max);
    // пройденный путь по кругу: ушло за край — вернулось с другой стороны
    let lap = |from: f32, v: f32, size: f32, pad: f32| (from as f64 * (size + pad * 2.0) as f64 + v as f64 * t).rem_euclid((size + pad * 2.0) as f64) as f32 - pad;
    let wave = |f: f32, ph: f32| ((t * f as f64 + ph as f64 * std::f64::consts::TAU) % std::f64::consts::TAU).sin() as f32;
    match scene {
        Scene::Snow => for i in 0..n(420.0, 1600) {
            // далёких много, они мельче, бледнее и медленнее
            let z = rnd(i, 1).powi(3);
            let d = s * (4.0 + 16.0 * z);
            let x = lap(rnd(i, 2), -s * (6.0 + 16.0 * z), w, 40.0 * s) + s * (6.0 + 20.0 * z) * wave(0.35 + 0.5 * rnd(i, 3), rnd(i, 4));
            let y = lap(rnd(i, 5), s * (26.0 + 80.0 * z + 14.0 * rnd(i, 6)), h, 40.0 * s);
            let src = if d < 7.0 { SMALL } else if z < 0.75 { FLAKE } else { SOFT };
            out.push(sprite(x, y, d, d, 0.0, src, [1.0, 1.0, 1.0, 0.62 + 0.3 * z]));
        },
        Scene::Rain => for i in 0..n(340.0, 1400) {
            let z = rnd(i, 1).powi(2);
            let (v, lean) = (s * (760.0 + 780.0 * z), 0.10);
            let len = s * (34.0 + 56.0 * z);
            let y = lap(rnd(i, 5), v, h, 80.0 * s);
            let x = lap(rnd(i, 2), -v * lean, w, 80.0 * s);
            out.push(sprite(x, y, s * (2.4 + 2.2 * z), len, lean, DROP, [0.86, 0.92, 1.0, 0.34 + 0.36 * z]));
        },
        Scene::Fog => for i in 0..4 {
            // широкие полосы, ниже — гуще; каждая чуть дышит
            let (cw, ch) = (w.max(h) * (0.95 + 0.35 * rnd(i, 1)), h * (0.55 + 0.16 * rnd(i, 2)));
            let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
            let x = lap(i as f32 * 0.37 + 0.1 * rnd(i, 3), dir * s * (9.0 + 9.0 * rnd(i, 4)), w, cw / 2.0);
            let y = h * (0.30 + 0.19 * i as f32) + s * 14.0 * wave(0.07, rnd(i, 5));
            out.push(sprite(x, y, cw, ch, 0.0, CLOUD, [0.95, 0.96, 0.98, 0.62 + 0.07 * i as f32 + 0.06 * wave(0.11, rnd(i, 6))]));
        },
        Scene::Calm => {
            for i in 0..n(60.0, 240) {
                let z = rnd(i, 1);
                let x = lap(rnd(i, 2), s * (5.0 + 7.0 * z), w, 30.0 * s) + s * 18.0 * wave(0.16 + 0.2 * rnd(i, 3), rnd(i, 4));
                let y = lap(rnd(i, 5), -s * (3.0 + 6.0 * z), h, 30.0 * s) + s * 12.0 * wave(0.21, rnd(i, 6));
                let a = 0.55 + 0.35 * wave(0.5 + 0.6 * rnd(i, 7), rnd(i, 8));
                let d = s * (4.0 + 5.0 * z);
                out.push(sprite(x, y, d, d, 0.0, if d < 6.0 { SMALL } else { FLAKE }, [1.0, 0.95, 0.84, a]));
            }
            for i in 1000..1000 + n(18.0, 70) {
                let z = rnd(i, 1);
                let x = lap(rnd(i, 2), s * (16.0 + 22.0 * z), w, 60.0 * s) + s * 34.0 * wave(0.5 + 0.3 * rnd(i, 3), rnd(i, 4));
                let y = lap(rnd(i, 5), s * (22.0 + 26.0 * z), h, 60.0 * s);
                let d = s * (16.0 + 16.0 * z);
                // лепесток кувыркается: то широкий, то почти ребром
                let flip = 0.35 + 0.65 * wave(0.7 + 0.5 * rnd(i, 6), rnd(i, 7)).abs();
                let turn = rnd(i, 8) * 6.28 + 0.9 * wave(0.45, rnd(i, 9));
                let k = 0.5 + 0.5 * rnd(i, 10);
                out.push(sprite(x, y, d * flip, d, turn, PETAL, [1.0, 0.72 + 0.12 * k, 0.78 + 0.10 * k, 0.92]));
            }
        }
    }
}

/// белые заготовки; форма — в прозрачности
fn atlas() -> Option<Pixmap> {
    let mut pm = Pixmap::new(ATLAS.0, ATLAS.1)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    let mut fill = |p: Option<tiny_skia::Path>| if let Some(p) = p { pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None); };
    fill(PathBuilder::from_circle(8.0, 8.0, 6.5));
    fill(PathBuilder::from_circle(32.0, 16.0, 14.0));
    let mut b = PathBuilder::new();
    b.move_to(116.0, 3.0);
    b.quad_to(118.2, 44.0, 118.0, 58.0);
    b.quad_to(116.0, 63.0, 114.0, 58.0);
    b.quad_to(113.8, 44.0, 116.0, 3.0);
    fill(b.finish());
    // лепесток вишни: узкое основание и выемка на конце
    let mut b = PathBuilder::new();
    b.move_to(160.0, 61.0);
    b.cubic_to(140.0, 50.0, 134.0, 22.0, 150.0, 4.0);
    b.line_to(160.0, 14.0);
    b.line_to(170.0, 4.0);
    b.cubic_to(186.0, 22.0, 180.0, 50.0, 160.0, 61.0);
    b.close();
    fill(b.finish());
    let (aw, px) = (ATLAS.0 as usize, pm.pixels_mut());
    let mut put = |x: usize, y: usize, a: f32| { let v = (a.clamp(0.0, 1.0) * 255.0) as u8; if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(v, v, v, v) { px[y * aw + x] = c; } };
    let ease = |v: f32| { let v = v.clamp(0.0, 1.0); v * v * (3.0 - 2.0 * v) };
    // близкая снежинка не в фокусе
    for y in 0..64 { for x in 0..64 { let r = (x as f32 - 31.5).hypot(y as f32 - 31.5); put(48 + x, y, ease((31.0 - r) / 14.0)); } }
    // клок тумана: много мягких пятен, к краям сходит на нет
    let (cw, ch) = ((CLOUD[2] - CLOUD[0]) as usize, (CLOUD[3] - CLOUD[1]) as usize);
    let blobs: Vec<[f32; 4]> = (0..46).map(|i| {
        let (u, v) = (rnd(i, 21) * 2.0 - 1.0, rnd(i, 22) * 2.0 - 1.0);
        [cw as f32 * (0.5 + 0.36 * u), ch as f32 * (0.5 + 0.26 * v * (1.0 - 0.5 * u.abs())), 26.0 + 46.0 * rnd(i, 23), 0.14 + 0.20 * rnd(i, 24)]
    }).collect();
    for y in 0..ch { for x in 0..cw {
        let mut thin = 1.0f32;
        for [bx, by, r, a] in &blobs { let d = ((x as f32 - bx) / 1.7).hypot(y as f32 - by); if d < *r { thin *= 1.0 - a * ease(1.0 - d / r); } }
        put(x, 64 + y, 1.0 - thin);
    } }
    Some(pm)
}

pub struct Sky { ctx: ID2D1DeviceContext3, out: ID2D1Bitmap1, atlas: ID2D1Bitmap1, batch: ID2D1SpriteBatch, base: Option<ID2D1Bitmap1>, scene: Scene, size: (f32, f32), list: Vec<Sprite> }

fn props(options: D2D1_BITMAP_OPTIONS, alpha: D2D1_ALPHA_MODE) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: alpha }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: options, colorContext: Default::default() }
}

impl Sky {
    /// рисовать в эту текстуру: буфер окна или, в тестах, картинку
    pub fn new(dev: &ID3D11Device, to: &ID3D11Texture2D) -> Result<Sky> {
        unsafe {
            let f: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let ctx: ID2D1DeviceContext3 = f.CreateDevice(&dev.cast::<IDXGIDevice>()?)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?.cast()?;
            let out = ctx.CreateBitmapFromDxgiSurface(&to.cast::<IDXGISurface>()?, Some(&props(D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_ALPHA_MODE_IGNORE)))?;
            // цвета одинаковы по всем каналам, поэтому порядок RGBA и BGRA не важен
            let pm = atlas().ok_or_else(windows::core::Error::empty)?;
            let atlas = ctx.CreateBitmap(D2D_SIZE_U { width: ATLAS.0, height: ATLAS.1 }, Some(pm.data().as_ptr() as _), ATLAS.0 * 4, &props(D2D1_BITMAP_OPTIONS_NONE, D2D1_ALPHA_MODE_PREMULTIPLIED))?;
            let z = out.GetSize();
            // набор частиц Direct2D рисует только без своего сглаживания: края сглажены в самих заготовках
            ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            Ok(Sky { batch: ctx.CreateSpriteBatch()?, ctx, out, atlas, base: None, scene: Scene::Calm, size: (z.width, z.height), list: Vec::new() })
        }
    }

    /// обычные обои под погодой: каждому монитору своя обрезка. В дождь и снег чуть темнее, чтобы частицы было видно и на светлой картинке
    pub fn backdrop(&mut self, path: &str, screens: &[RECT], scene: Scene) -> Result<()> {
        self.scene = scene;
        let dim = match scene { Scene::Rain => 0.22, Scene::Snow => 0.14, Scene::Fog => 0.06, Scene::Calm => 0.0 };
        unsafe {
            let base = self.ctx.CreateBitmap(D2D_SIZE_U { width: self.size.0 as u32, height: self.size.1 as u32 }, None, 0, &props(D2D1_BITMAP_OPTIONS_TARGET, D2D1_ALPHA_MODE_IGNORE))?;
            self.ctx.SetTarget(&base);
            self.ctx.BeginDraw();
            // картинки нет или она не читается: на столе в это время сплошной цвет
            let c = windows::Win32::Graphics::Gdi::GetSysColor(windows::Win32::Graphics::Gdi::COLOR_BACKGROUND);
            let c = [c & 255, c >> 8 & 255, c >> 16 & 255].map(|v| v as f32 / 255.0);
            self.ctx.Clear(Some(&D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: 1.0 }));
            if !path.is_empty() {
                // сам файл могли удалить: Windows показывает свою копию
                let copy = crate::util::env("APPDATA") + r"\Microsoft\Windows\Themes\TranscodedWallpaper";
                for r in screens {
                    let (w, h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
                    match self.picture(path, w, h).or_else(|_| self.picture(&copy, w, h)) {
                        Ok(b) => self.ctx.DrawBitmap(&b, Some(&D2D_RECT_F { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 }), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None),
                        Err(e) => crate::util::log(&format!("wall picture: {e}")),
                    }
                }
            }
            if dim > 0.0 {
                let b = self.ctx.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.05, g: 0.08, b: 0.14, a: dim }, None)?;
                self.ctx.FillRectangle(&D2D_RECT_F { left: 0.0, top: 0.0, right: self.size.0, bottom: self.size.1 }, &b);
            }
            self.ctx.EndDraw(None, None)?;
            self.ctx.SetTarget(None);
            self.base = Some(base);
        }
        Ok(())
    }

    /// картинка ровно w×h: лишнее обрезано, как в расположении «Заполнение».
    /// shortcut: другие расположения из Параметров Windows не повторяются, Mimi ставит обои только так
    unsafe fn picture(&self, path: &str, w: u32, h: u32) -> Result<ID2D1Bitmap1> {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let frame = f.CreateDecoderFromFilename(PCWSTR(wide(path).as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let mut pic: IWICBitmapSource = frame.cast()?;
        // фото с телефона лежит на боку, а как его повернуть, записано рядом
        let mut turn = Default::default();
        if let Ok(q) = frame.GetMetadataQueryReader() { let _ = q.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut turn); }
        let turn = match u32::try_from(&turn).unwrap_or(1) { 3 => WICBitmapTransformRotate180, 6 => WICBitmapTransformRotate90, 8 => WICBitmapTransformRotate270, _ => WICBitmapTransformRotate0 };
        if turn != WICBitmapTransformRotate0 {
            // поворот читает картинку не по порядку: без копии в памяти он раскодировал бы файл снова и снова
            let whole = f.CreateBitmapFromSource(&pic, WICBitmapCacheOnLoad)?;
            let r = f.CreateBitmapFlipRotator()?;
            r.Initialize(&whole, turn)?;
            pic = r.cast()?;
        }
        let (mut pw, mut ph) = (0, 0);
        pic.GetSize(&mut pw, &mut ph)?;
        let c = cover(pw as f32, ph as f32, w as f32, h as f32);
        let (x, y) = ((c[0] * pw as f32) as i32, (c[1] * ph as f32) as i32);
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(&pic, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let clip = f.CreateBitmapClipper()?;
        clip.Initialize(&conv, &WICRect { X: x, Y: y, Width: (pw as i32 - x * 2).max(1), Height: (ph as i32 - y * 2).max(1) })?;
        let fit = f.CreateBitmapScaler()?;
        fit.Initialize(&clip, w, h, WICBitmapInterpolationModeFant)?;
        self.ctx.CreateBitmapFromWicBitmap(&fit, None)
    }

    /// нарисовать кадр для момента t
    pub fn draw(&mut self, t: f64) -> Result<()> {
        let Some(base) = &self.base else { return Ok(()) };
        sprites(self.scene, t, self.size.0, self.size.1, &mut self.list);
        let (l, step) = (&self.list, std::mem::size_of::<Sprite>() as u32);
        if l.is_empty() { return Ok(()); }
        unsafe {
            let a = l.as_ptr();
            self.out.CopyFromBitmap(None, base, None)?;
            self.batch.Clear();
            self.batch.AddSprites(l.len() as u32, &raw const (*a).dst as _, Some(&raw const (*a).src as _), Some(&raw const (*a).color as _), Some(&raw const (*a).m), step, step, step, step)?;
            self.ctx.SetTarget(&self.out);
            self.ctx.BeginDraw();
            self.ctx.DrawSpriteBatch(&self.batch, 0, l.len() as u32, &self.atlas, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_SPRITE_OPTIONS_NONE);
            self.ctx.EndDraw(None, None)
        }
    }
}
