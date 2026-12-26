use super::*;
use windows::Win32::Graphics::Direct3D11::*;

#[test]
fn plays_only_when_seen() {
    let ok = Now { told: true, ..Default::default() };
    assert!(plays(&ok, true) && plays(&ok, false));
    // оболочка ещё не ответила — ждём
    assert!(!plays(&Now::default(), false));
    for n in [Now { full: true, ..ok }, Now { covered: true, ..ok }, Now { dark: true, ..ok }, Now { locked: true, ..ok }, Now { saver: true, ..ok }] {
        assert!(!plays(&n, true) && !plays(&n, false), "{n:?}");
    }
    let bat = Now { battery: true, ..ok };
    assert!(!plays(&bat, true) && plays(&bat, false));
}

#[test]
fn weather_becomes_scene() {
    assert_eq!([0, 1, 2, 3, 4, 5, 6, NO].map(scene_for), [Scene::Calm, Scene::Calm, Scene::Calm, Scene::Fog, Scene::Rain, Scene::Snow, Scene::Rain, Scene::Calm]);
}

#[test]
fn restarts_slow_down() {
    assert_eq!(pause_after(0), 0);
    assert_eq!(pause_after(1), 8000);
    assert_eq!(pause_after(200), pause_after(8));
}

#[test]
fn monitors_make_one_field() { assert_eq!(union(&[[0, 0, 2560, 1440], [-1920, 200, 0, 1280]]), [-1920, 0, 2560, 1440]); }

/// текстура, в которую рисуют вместо окна
fn canvas(dev: &ID3D11Device, w: u32, h: u32, cpu: bool) -> ID3D11Texture2D {
    let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if cpu { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT }, BindFlags: if cpu { 0 } else { D3D11_BIND_RENDER_TARGET.0 as u32 }, CPUAccessFlags: if cpu { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 }, MiscFlags: 0 };
    let mut t = None;
    unsafe { dev.CreateTexture2D(&d, None, Some(&mut t)).unwrap(); }
    t.unwrap()
}

fn pixels(dev: &ID3D11Device, t: &ID3D11Texture2D, w: u32, h: u32) -> tiny_skia::Pixmap {
    unsafe {
        let (ctx, cpu) = (dev.GetImmediateContext().unwrap(), canvas(dev, w, h, true));
        ctx.CopyResource(&cpu, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&cpu, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
        for (y, row) in pm.data_mut().chunks_exact_mut(w as usize * 4).enumerate() {
            let src = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), row.len());
            for (d, s) in row.chunks_exact_mut(4).zip(src.chunks_exact(4)) { d.copy_from_slice(&[s[2], s[1], s[0], 255]); }
        }
        ctx.Unmap(&cpu, 0);
        pm
    }
}

fn warp() -> ID3D11Device {
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    let mut d = None;
    unsafe { D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, windows::Win32::Foundation::HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, None).unwrap(); }
    d.unwrap()
}

fn full(w: u32, h: u32) -> WRECT { WRECT { left: 0, top: 0, right: w as i32, bottom: h as i32 } }

/// подложка: своя картинка или та, что есть в каждой Windows
fn paper() -> String { std::env::var("MIMI_WALL").unwrap_or_else(|_| windir().join(r"Web\Wallpaper\Windows\img0.jpg").to_string_lossy().into()) }

/// Кадры погоды: без окна, программной видеокартой, как в виртуальной машине. MIMI_SHOTS=папка
#[test]
fn shots() {
    let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let (w, h, dev) = (1920, 1080, warp());
    let t = canvas(&dev, w, h, false);
    let mut s = sky::Sky::new(&dev, &t).unwrap();
    for (scene, name) in [(Scene::Snow, "snow"), (Scene::Rain, "rain"), (Scene::Fog, "fog"), (Scene::Calm, "calm")] {
        s.backdrop(&paper(), &[full(w, h)], scene).unwrap();
        s.draw(100.0).unwrap();
        let a = pixels(&dev, &t, w, h);
        s.draw(100.5).unwrap();
        let b = pixels(&dev, &t, w, h);
        assert!(a.data() != b.data(), "{name} стоит на месте");
        std::fs::write(format!("{dir}/wall_{name}.png"), a.encode_png().unwrap()).unwrap();
    }
}

fn cpu() -> f64 {
    unsafe {
        let mut t: [FILETIME; 4] = std::mem::zeroed();
        let [a, b, k, u] = &mut t;
        GetProcessTimes(GetCurrentProcess(), a, b, k, u);
        [t[2], t[3]].iter().map(|f| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7).sum()
    }
}

/// Сколько стоит погода: cargo test --release wall::tests::price -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "меряет время на этом компьютере"]
fn price() {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    for (name, dev, w, h) in [("видеокарта 2560x1440", video::device().unwrap().0, 2560, 1440), ("программная 1920x1080", warp(), 1920, 1080)] {
        let t = canvas(&dev, w, h, false);
        let ctx = unsafe { dev.GetImmediateContext().unwrap() };
        let mut s = sky::Sky::new(&dev, &t).unwrap();
        let query = |k| { let mut q = None; unsafe { dev.CreateQuery(&D3D11_QUERY_DESC { Query: k, MiscFlags: 0 }, Some(&mut q)).unwrap(); } q.unwrap() };
        for scene in [Scene::Snow, Scene::Rain, Scene::Fog, Scene::Calm] {
            s.backdrop(&paper(), &[full(w, h)], scene).unwrap();
            let (dis, a, b): (ID3D11Query, ID3D11Query, ID3D11Query) = (query(D3D11_QUERY_TIMESTAMP_DISJOINT), query(D3D11_QUERY_TIMESTAMP), query(D3D11_QUERY_TIMESTAMP));
            let (mut gpu, c0, t0) = (0.0, cpu(), Instant::now());
            for i in 0..60 {
                let f = Instant::now();
                unsafe {
                    ctx.Begin(&dis); ctx.End(&a);
                    s.draw(i as f64 / 30.0).unwrap();
                    ctx.End(&b); ctx.End(&dis); ctx.Flush();
                    std::thread::sleep((if scene == Scene::Fog { FRAME * 2 } else { FRAME }).saturating_sub(f.elapsed()));
                    let (mut x, mut y, mut d) = (0u64, 0u64, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default());
                    let get = |q: &ID3D11Query, p: *mut core::ffi::c_void, n: u32| { while (Interface::vtable(&ctx).GetData)(ctx.as_raw(), q.as_raw(), p, n, 0).0 == 1 { std::thread::sleep(Duration::from_micros(200)); } };
                    get(&dis, &mut d as *mut _ as _, std::mem::size_of_val(&d) as u32);
                    get(&a, &mut x as *mut _ as _, 8);
                    get(&b, &mut y as *mut _ as _, 8);
                    if !d.Disjoint.as_bool() && d.Frequency > 0 { gpu += y.saturating_sub(x) as f64 / d.Frequency as f64; }
                }
            }
            println!("{name} {scene:?}: видеокарта {:.2} мс на кадр, процессор {:.1} % одного ядра, кадров в секунду {:.0}", gpu * 1000.0 / 60.0, (cpu() - c0) / t0.elapsed().as_secs_f64() * 100.0, 60.0 / t0.elapsed().as_secs_f64());
        }
    }
}

/// Своё видео без окна и звука: MIMI_VIDEO=файл.mp4 cargo test --release wall::tests::film -- --ignored --nocapture
#[test]
#[ignore = "нужен файл"]
fn film() {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let p = Player::open_silent(&std::env::var("MIMI_VIDEO").expect("MIMI_VIDEO"), std::ptr::null_mut(), 0).expect("open");
    while p.size().is_none() { std::thread::sleep(Duration::from_millis(20)); }
    p.drop_sound();
    p.repeat(true);
    p.play();
    let (w, h) = (1600, 900);
    let t = canvas(p.dev(), w, h, false);
    // два монитора сразу: горизонтальный и вертикальный
    let at = [WRECT { left: 0, top: 0, right: 1000, bottom: 562 }, WRECT { left: 1000, top: 0, right: 1506, bottom: 900 }];
    let run = |secs: f64| {
        let (mut n, mut polls, c0, t0, mut gap, mut last) = (0, 0, cpu(), Instant::now(), 0.04f32, Instant::now());
        while t0.elapsed().as_secs_f64() < secs {
            polls += 1;
            if !p.fresh() { std::thread::sleep(Duration::from_millis(3)); continue; }
            let (fw, fh) = p.size().unwrap();
            for r in &at { p.blit(&t, video::cover(fw as f32, fh as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32), *r).unwrap(); }
            n += 1;
            gap = last.elapsed().as_secs_f32().clamp(0.004, gap * 1.02);
            last = Instant::now();
            std::thread::sleep(Duration::from_secs_f32(gap * 0.7));
        }
        (n as f64 / secs, polls as f64 / secs, (cpu() - c0) / secs * 100.0)
    };
    run(2.0);
    let (n, polls, c) = run(6.0);
    println!("видео {:?}: {n:.0} кадров/с, проверок {polls:.0}/с, процессор {c:.1} % одного ядра", p.size());
    if let Ok(dir) = std::env::var("MIMI_SHOTS") { std::fs::write(format!("{dir}/wall_film.png"), pixels(p.dev(), &t, w, h).encode_png().unwrap()).unwrap(); }
    p.pause();
    std::thread::sleep(Duration::from_millis(500));
    let (at0, c0) = (p.time(), cpu());
    std::thread::sleep(Duration::from_secs(4));
    println!("пауза: процессор {:.2} % одного ядра, время стоит: {}", (cpu() - c0) / 4.0 * 100.0, p.time() == at0);
    assert!(n > 10.0 && p.time() == at0);
    // по кругу, и на втором круге звук не вернулся
    p.seek(p.duration() - 1.0);
    p.play();
    run(3.0);
    assert!(p.time() > 0.5 && p.time() < 10.0, "{}", p.time());
    assert!(!sounds());
}

/// играет ли этот процесс звук на основном устройстве, хотя бы беззвучный
fn sounds() -> bool {
    use windows::Win32::{Media::Audio::*, System::Com::*};
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let m: IAudioSessionManager2 = en.GetDefaultAudioEndpoint(eRender, eConsole).unwrap().Activate(CLSCTX_ALL, None).unwrap();
        let all = m.GetSessionEnumerator().unwrap();
        (0..all.GetCount().unwrap()).any(|i| all.GetSession(i).unwrap().cast::<IAudioSessionControl2>().unwrap().GetProcessId().is_ok_and(|p| p == std::process::id()) && all.GetSession(i).unwrap().GetState().unwrap() == AudioSessionStateActive)
    }
}

/// Весь путь кадра в настоящем процессе обоев, только окно скрыто и ни разу не показывается. С MIMI_VIDEO — видео, без него — погода:
/// cargo test --release wall::tests::hidden -- --ignored --nocapture
#[test]
#[ignore = "меряет время на этом компьютере"]
fn hidden() {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let video = std::env::var("MIMI_VIDEO").ok();
    let c = Cfg { kind: if video.is_some() { Kind::Video } else { Kind::Weather }, scene: Some(Scene::Snow), file: video.unwrap_or_default(), battery: false };
    let h = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, wide("STATIC").as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 2560, 1440, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) } as isize;
    std::thread::spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        panic!("{:?}", paint(h, h, &c, &[[0, 0, 2560, 1440]]));
    });
    let shown = |secs: f64| {
        let (t, mut m): (_, MSG) = (Instant::now(), unsafe { std::mem::zeroed() });
        while t.elapsed().as_secs_f64() < secs {
            while unsafe { PeekMessageW(&mut m, h as HWND, 0, 0, PM_REMOVE) } != 0 { if m.message == MSG_SHOW { return Some(m.wParam); } assert!(m.message != MSG_VIDEO || m.wParam != video::FAILED); }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    };
    assert_eq!(shown(1.0), None, "пока оболочка не ответила, стоим");
    tell(|i| i.now.told = true);
    assert_eq!(shown(8.0), Some(1));
    let load = |secs: u64| { std::thread::sleep(Duration::from_millis(700)); let c = cpu(); std::thread::sleep(Duration::from_secs(secs)); (cpu() - c) / secs as f64 * 100.0 };
    let play = load(5);
    // играющий звук, даже беззвучный, показался бы в громкости приложений и не дал бы компьютеру уснуть
    assert!(!sounds(), "видео открыло звук");
    tell(|i| i.now.full = true);
    let stand = load(4);
    tell(|i| { i.now.full = false; i.pic = 2; });
    // у видео своя картинка, но кадр после паузы должен прийти в обоих случаях
    assert_eq!(shown(3.0), Some(2));
    println!("играет: {play:.1} % одного ядра, на паузе: {stand:.2} %");
    assert!(stand < 0.5);
}
