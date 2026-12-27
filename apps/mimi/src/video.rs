//! Проигрыватель видео и звука для окон Mimi: кадры приходят картинкой нужного размера, звук Windows играет сама.
//! Расшифровывает видеокарта (Media Foundation), поэтому годятся и окна-слои оболочки.

use crate::gfx::Img;
use windows::core::{implement, Interface, BSTR};
use windows::Win32::Foundation::{HMODULE, RECT, S_OK};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::{Common::*, IDXGIDevice};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

/// wParam сообщения окну
pub const READY: usize = 1;
pub const ENDED: usize = 2;
pub const FAILED: usize = 3;
/// перемотка закончена: на паузе пора взять новый кадр
pub const SEEKED: usize = 4;

#[implement(IMFMediaEngineNotify)]
struct Notify { hwnd: isize, msg: u32 }

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _a: usize, _b: u32) -> windows::core::Result<()> {
        let e = match MF_MEDIA_ENGINE_EVENT(event as i32) {
            MF_MEDIA_ENGINE_EVENT_LOADEDDATA => READY,
            MF_MEDIA_ENGINE_EVENT_ENDED => ENDED,
            MF_MEDIA_ENGINE_EVENT_ERROR => FAILED,
            MF_MEDIA_ENGINE_EVENT_SEEKED => SEEKED,
            _ => return Ok(()),
        };
        if self.hwnd != 0 { unsafe { PostMessageW(self.hwnd as HWND, self.msg, e, 0); } }
        Ok(())
    }
}

struct Target { w: u32, h: u32, gpu: ID3D11Texture2D, cpu: ID3D11Texture2D }

pub struct Player { engine: IMFMediaEngine, dev: ID3D11Device, ctx: ID3D11DeviceContext, target: Option<Target>, img: Option<Img>, shown: bool, soft: bool }

/// устройство видеокарты; без неё (виртуальная машина) — программный WARP
pub fn device() -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut dev, mut ctx) = (None, None);
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    let make = |kind, flags, dev: &mut _, ctx: &mut _| unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(dev), None, Some(ctx)) };
    if make(D3D_DRIVER_TYPE_HARDWARE, flags, &mut dev, &mut ctx).is_err() { make(D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT, &mut dev, &mut ctx)?; }
    dev.zip(ctx).ok_or_else(windows::core::Error::empty)
}

impl Player {
    /// Открыть файл. Окно получит сообщение msg с READY, ENDED, FAILED или SEEKED. Сам не начинает: звать play
    pub fn open(path: &str, hwnd: HWND, msg: u32) -> Option<Player> { Self::open_with(path, hwnd, msg, 0) }
    /// то же, но без звука совсем
    pub fn open_silent(path: &str, hwnd: HWND, msg: u32) -> Option<Player> { Self::open_with(path, hwnd, msg, MF_MEDIA_ENGINE_FORCEMUTE.0 as u32) }
    fn open_with(path: &str, hwnd: HWND, msg: u32, flags: u32) -> Option<Player> { unsafe { Self::start(path, hwnd, msg, flags) }.map_err(|e| crate::util::log(&format!("video: {e}"))).ok() }

    unsafe fn start(path: &str, hwnd: HWND, msg: u32, flags: u32) -> windows::core::Result<Player> {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let (dev, ctx) = device()?;
        let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let (mut token, mut man) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut man)?;
        let man: IMFDXGIDeviceManager = man.unwrap();
        man.ResetDevice(&dev, token)?;
        let mut at = None;
        MFCreateAttributes(&mut at, 3)?;
        let at: IMFAttributes = at.unwrap();
        let note: IMFMediaEngineNotify = Notify { hwnd: hwnd as isize, msg }.into();
        at.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &note)?;
        at.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &man)?;
        at.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
        let f: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_ALL)?;
        let engine = f.CreateInstance(flags, &at)?;
        engine.SetSource(&BSTR::from(path))?;
        // 0x1414 — Microsoft: видеокарты нет, рисует процессор
        let soft = dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.VendorId == 0x1414;
        Ok(Player { engine, dev, ctx, target: None, img: None, shown: false, soft })
    }

    pub fn play(&self) { unsafe { let _ = self.engine.Play(); } }
    pub fn pause(&self) { unsafe { let _ = self.engine.Pause(); } }
    pub fn playing(&self) -> bool { unsafe { !self.engine.IsPaused().as_bool() && !self.engine.IsEnded().as_bool() } }
    pub fn time(&self) -> f64 { unsafe { self.engine.GetCurrentTime() } }
    /// 0 — ещё не известна
    pub fn duration(&self) -> f64 { let d = unsafe { self.engine.GetDuration() }; if d.is_finite() { d } else { 0.0 } }
    pub fn seek(&self, t: f64) {
        unsafe {
            let _ = self.engine.SetCurrentTime(t.max(0.0));
            // без видеокарты плеер на паузе не отдаёт кадр после перемотки, пока не попросишь шагнуть
            if self.soft && self.engine.IsPaused().as_bool() { if let Ok(e) = self.engine.cast::<IMFMediaEngineEx>() { let _ = e.FrameStep(true); } }
        }
    }
    pub fn volume(&self, v: f32) { unsafe { let _ = self.engine.SetVolume(v.clamp(0.0, 1.0) as f64); } }
    pub fn mute(&self, on: bool) { unsafe { let _ = self.engine.SetMuted(on); } }
    /// Убрать звуковые дорожки совсем: иначе и немое видео держит открытым устройство звука и не даёт компьютеру уснуть.
    /// Звать до play, когда размер видео уже известен
    pub fn drop_sound(&self) {
        unsafe {
            let Ok(e) = self.engine.cast::<IMFMediaEngineEx>() else { return };
            for i in 0..e.GetNumberOfStreams().unwrap_or(0) { if e.GetStreamAttribute(i, &MF_MT_AUDIO_NUM_CHANNELS).is_ok() { let _ = e.SetStreamSelection(i, false); } }
            // новый набор дорожек вступает в силу с перемотки, а перемотку на то же место (ноль) плеер пропускает
            if e.ApplyStreamSelections().is_ok() { let _ = e.SetCurrentTime(0.1); }
        }
    }
    pub fn repeat(&self, on: bool) { unsafe { let _ = self.engine.SetLoop(on); } }
    /// размер видео; None — ещё не известен или это только звук
    pub fn size(&self) -> Option<(u32, u32)> {
        let (mut w, mut h) = (0, 0);
        unsafe { self.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)).ok()?; }
        (w > 0 && h > 0).then_some((w, h))
    }

    /// Пришёл ли новый кадр. S_FALSE «нового кадра нет» обёртка windows-rs не отличает от успеха
    pub fn fresh(&self) -> bool { let mut pts = 0i64; unsafe { (Interface::vtable(&self.engine).OnVideoStreamTick)(self.engine.as_raw(), &mut pts) == S_OK } }
    pub fn dev(&self) -> &ID3D11Device { &self.dev }
    /// Кадр сразу в текстуру видеокарты, минуя память; from — какая часть кадра, в долях (см. cover)
    pub fn blit(&self, to: &ID3D11Texture2D, from: [f32; 4], dst: RECT) -> windows::core::Result<()> {
        let src = MFVideoNormalizedRect { left: from[0], top: from[1], right: from[2], bottom: from[3] };
        unsafe { self.engine.TransferVideoFrame(to, Some(&src), &dst, None) }
    }

    /// Взять кадр размером w×h точек экрана (пропорции — забота окна: см. fit). true — картинка сменилась
    pub fn frame(&mut self, w: u32, h: u32) -> bool {
        if w == 0 || h == 0 || self.size().is_none() { return false; }
        unsafe {
            let fresh = self.fresh();
            // размер известен раньше первого кадра: до него скопировалась бы чернота
            self.shown |= fresh;
            if !self.shown { return false; }
            let same = self.target.as_ref().is_some_and(|t| (t.w, t.h) == (w, h));
            if !fresh && same { return false; }
            self.copy(w, h, same).is_ok()
        }
    }

    unsafe fn copy(&mut self, w: u32, h: u32, same: bool) -> windows::core::Result<()> {
        if !same {
            let tex = |usage, bind, cpu| {
                let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: usage, BindFlags: bind, CPUAccessFlags: cpu, MiscFlags: 0 };
                let mut t = None;
                self.dev.CreateTexture2D(&d, None, Some(&mut t)).map(|_| t.unwrap())
            };
            self.target = Some(Target { w, h, gpu: tex(D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0)?, cpu: tex(D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32)? });
        }
        let t = self.target.as_ref().unwrap();
        self.engine.TransferVideoFrame(&t.gpu, None, &RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }, None)?;
        self.ctx.CopyResource(&t.cpu, &t.gpu);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        self.ctx.Map(&t.cpu, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        if let Some(mut pm) = tiny_skia::Pixmap::new(w, h) {
            for (y, row) in pm.data_mut().chunks_exact_mut(w as usize * 4).enumerate() {
                let src = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), row.len());
                for (d, s) in row.chunks_exact_mut(4).zip(src.chunks_exact(4)) { d.copy_from_slice(&[s[2], s[1], s[0], 255]); }
            }
            self.img = Some(Img::new(pm));
        }
        self.ctx.Unmap(&t.cpu, 0);
        Ok(())
    }

    /// последний взятый кадр
    pub fn img(&self) -> Option<&Img> { self.img.as_ref() }
}

impl Drop for Player { fn drop(&mut self) { unsafe { let _ = self.engine.Shutdown(); } } }

/// вписать (w, h) в (bw, bh) с сохранением пропорций
pub fn fit(w: f32, h: f32, bw: f32, bh: f32) -> (f32, f32) {
    let k = (bw / w.max(1.0)).min(bh / h.max(1.0));
    (w * k, h * k)
}

/// Какую часть картинки w×h показать, чтобы закрыть bw×bh целиком: лишнее срезается поровну с двух сторон. Доли: слева, сверху, справа, снизу
pub fn cover(w: f32, h: f32, bw: f32, bh: f32) -> [f32; 4] {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let k = (bw / w).max(bh / h).max(1e-6);
    let (x, y) = ((1.0 - bw / (w * k)) / 2.0, (1.0 - bh / (h * k)) / 2.0);
    [x, y, 1.0 - x, 1.0 - y]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits() {
        assert_eq!(fit(1920.0, 1080.0, 800.0, 800.0), (800.0, 450.0));
        assert_eq!(fit(100.0, 200.0, 800.0, 400.0), (200.0, 400.0));
    }

    #[test]
    fn covers() {
        assert_eq!(cover(1920.0, 1080.0, 2560.0, 1440.0), [0.0, 0.0, 1.0, 1.0]);
        // широкое теряет бока, вертикальное — верх и низ
        assert_eq!(cover(200.0, 100.0, 100.0, 100.0), [0.25, 0.0, 0.75, 1.0]);
        assert_eq!(cover(100.0, 200.0, 100.0, 100.0), [0.0, 0.25, 1.0, 0.75]);
        assert!(cover(0.0, 0.0, 0.0, 0.0).iter().all(|v| v.is_finite()));
    }

    /// настоящий файл без звука и окон: MIMI_VIDEO=файл.mp4 cargo test --release plays_a_file -- --ignored --nocapture
    #[test]
    #[ignore]
    fn plays_a_file() {
        let path = std::env::var("MIMI_VIDEO").expect("MIMI_VIDEO");
        let t = std::time::Instant::now();
        let mut p = Player::open(&path, std::ptr::null_mut(), 0).expect("open");
        println!("открытие {:.0} мс", t.elapsed().as_secs_f64() * 1000.0);
        p.mute(true);
        p.play();
        let t = std::time::Instant::now();
        let mut n = 0;
        while t.elapsed().as_secs() < 4 { if p.frame(800, 450) { n += 1; } std::thread::sleep(std::time::Duration::from_millis(5)); }
        println!("кадров {n}, время {:.2} из {:.2}, размер {:?}", p.time(), p.duration(), p.size());
        assert!(n > 10 && p.time() > 1.0);
        p.pause();
        p.seek(p.duration() / 2.0);
        // без видеокарты кадр приходит почти через две секунды
        let t = std::time::Instant::now();
        while !p.frame(800, 450) { assert!(t.elapsed().as_secs() < 4, "кадр после перемотки на паузе"); std::thread::sleep(std::time::Duration::from_millis(5)); }
        assert!((p.time() - p.duration() / 2.0).abs() < 1.0);
        let d = p.img().unwrap();
        assert_eq!((d.w(), d.h()), (800, 450));
        if let Ok(dir) = std::env::var("MIMI_SHOTS") { std::fs::write(format!("{dir}/video.png"), d.pm.encode_png().unwrap()).unwrap(); }
    }
}
