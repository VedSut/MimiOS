use super::*;

/// экран с примерными данными, как у --shot, и его редкие состояния
fn scene(name: &str) -> App {
    let screen = match name.split('_').next().unwrap() {
        "drivers" => Screen::Drivers, "check" => Screen::Check, "disk" => Screen::Disk, "account" => Screen::Account, "apps" => Screen::Apps, "look" => Screen::Look,
        "confirm" => Screen::Confirm, "installing" => Screen::Installing, "done" => Screen::Done, "repair" => Screen::Repair, "error" => Screen::Error,
        "post" => Screen::Post, "extras" => Screen::Extras, "wifi" => Screen::Wifi, "postdone" => Screen::PostDone, _ => Screen::Welcome,
    };
    crate::audio::MUTE.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut a = App::new(if matches!(screen, Screen::Post | Screen::PostDone | Screen::Wifi) { Mode::FirstLogon } else { Mode::Demo });
    // показ первого входа меняет ход работы сам: картинке он не нужен
    a.prog = Default::default();
    a.sound = false;
    a.debug_goto(screen);
    let mon = |n: &str, x, w, h| Mon { dev: n.into(), name: "GIGABYTE GO27Q24A".into(), x, y: 0, w, h, primary: x == 0,
        modes: vec![(w as u32, h as u32), (1920, 1080), (1680, 1050), (1600, 900), (1440, 900), (1366, 768), (1280, 1024), (1280, 800)] };
    let many = vec![mon("a", 0, 2560, 1440), mon("b", 2560, 1920, 1080)];
    let two = |a: &mut App| a.set_screens(many.clone(), "a");
    let disk = |a: &mut App, d: usize, p: usize| a.sel = Some((a.disks[d].num, a.disks[d].parts[p].start));
    let gap = |a: &mut App| { let g = parts::gaps(&a.disks[1])[0].0; a.sel = Some((1, g)); };
    match name {
        "welcome_repair" => a.want_focus = Some(Act::Repair),
        "welcome_screens" => { two(&mut a); a.act(Act::Screens); }
        "welcome_screens1" => { a.set_screens(vec![many[0].clone()], "a"); a.act(Act::Screens); a.want_focus = Some(Act::Res(2)); a.panel_msg = "Драйвер загружен, второго экрана не видно".into(); }
        "welcome_trial" => { two(&mut a); a.act(Act::Screens); a.act(Act::Res(1)); }
        "drivers_none" => a.drivers.clear(),
        "drivers_msg" => { a.msg = "Добавлено драйверов: 12".into(); a.want_focus = Some(Act::Driver(1)); a.drivers[0].load = LoadState::Loading; }
        "check_wait" => *a.report.lock().unwrap() = None,
        "disk_none" => a.disks.clear(),
        "disk_gap" => { gap(&mut a); a.want_focus = Some(Act::PCreate); }
        "disk_long" => { let d = &mut a.disks[0]; d.model = "Samsung SSD 990 PRO with Heatsink 4TB Special Edition".into(); d.parts[2].label = "Очень длинное название раздела с фотографиями".into(); a.want_focus = Some(Act::Row(3)); }
        "disk_msg" => { disk(&mut a, 0, 0); a.msg = "Компьютер загружен в режиме BIOS, а диск размечен под UEFI".into(); a.want_focus = Some(Act::Row(4)); }
        "disk_busy" => a.djob.lock().unwrap().busy = true,
        "disk_format" => a.act(Act::PFormat),
        "disk_delete" => a.act(Act::PDelete),
        "disk_efi" => { disk(&mut a, 0, 0); a.act(Act::PDelete); }
        "disk_clean" => { a.disks[0].model = "Samsung SSD 980 PRO with Heatsink 1TB".into(); a.act(Act::PClean); }
        "disk_create" => { gap(&mut a); a.act(Act::PCreate); }
        "disk_createbad" => { gap(&mut a); a.act(Act::PCreate); a.size.clear(); a.act(Act::AskYes); }
        "disk_bye" => a.debug_bye(),
        "account_msg" => { a.fields = ["Александра Константиновна".into(), "0123456789012345678901234567890!".into(), "WWWWWWWWWWWWWWW".into()]; a.field = 1; a.msg = "Имя пользователя и имя компьютера должны отличаться".into(); a.want_focus = Some(Act::Layout); }
        "apps_all" => { a.apps = [true; 18]; a.want_focus = Some(Act::App(3)); }
        "look_pack" => { a.act(Act::Pack(2)); a.want_focus = Some(Act::Pack(4)); }
        "extras_all" => { a.extras = [true; EXTRAS.len()]; a.want_focus = Some(Act::Extra(1)); }
        "wifi_bad" => { a.debug_wifi_bad(); a.want_focus = Some(Act::NetPw); }
        "error_saved" => a.saved = Some(Ok("Отчёт лежит в E:\\MimiReport\\1".into())),
        "look_two" => { a.theme = 2; a.avatar = 1; a.wall = 3; a.rotate = true; a.want_focus = Some(Act::Wall(1)); }
        "confirm_bad" => { a.fields[0] = "Александра Конст".into(); a.apps = [true; 18]; a.report.lock().unwrap().replace(Report { items: vec![], bad: vec![0] }); }
        "confirm_gap" => { gap(&mut a); a.want_focus = Some(Act::Install); }
        "repair_none" => a.repair = None,
        "repair_busy" => a.rstate.lock().unwrap().busy = Some("Копирую фото: 124 из 2048".into()),
        "repair_wait" => { a.rstate.lock().unwrap().busy = Some("Копирую фото: 124 из 2048".into()); a.msg = "Подожди, работа ещё идёт".into(); }
        "repair_off" => { if let Some(i) = &mut a.repair { i.shell_on = false; } let mut s = a.rstate.lock().unwrap(); s.ok = true; s.msg = "Готово, оболочка выключена".into(); drop(s); a.want_focus = Some(Act::RReset); }
        "done_fail" | "postdone_fail" => a.debug_failed(),
        "error_bye" => a.debug_bye(),
        "error_long" => a.msg = "Папка Drivers лежит на разделе, который будет стёрт, и слишком большая, чтобы её сохранить. Перенеси её на флешку или сними галочки с драйверов. Диск не изменён".into(),
        _ => {}
    }
    a
}

const SCENES: [&str; 50] = [
    "welcome", "welcome_repair", "welcome_screens", "welcome_screens1", "welcome_trial", "drivers", "drivers_none", "drivers_msg", "check", "check_wait",
    "disk", "disk_none", "disk_gap", "disk_long", "disk_msg", "disk_busy", "disk_format", "disk_delete", "disk_efi", "disk_clean", "disk_create", "disk_createbad", "disk_bye",
    "account", "account_msg", "apps", "apps_all", "look", "look_two", "look_pack", "extras", "extras_all", "wifi", "wifi_bad", "confirm", "confirm_bad", "confirm_gap", "installing", "done", "done_fail",
    "repair", "repair_none", "repair_busy", "repair_off", "error", "error_long", "error_saved", "repair_wait", "post", "postdone",
];

/// картинки для глаз: MIMI_SHOTS=папка, при желании MIMI_SIZES=1280x720,1024x768
#[test]
fn shots() {
    let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
    for s in std::env::var("MIMI_SIZES").unwrap_or("1280x720".into()).split(',') {
        let (w, h) = s.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).unwrap();
        for n in SCENES.iter().chain(&["postdone_fail"]) {
            let (mut a, mut c) = (scene(n), Canvas::new(w, h));
            a.draw(&mut c);
            a.draw(&mut c);
            c.pm.save_png(format!("{dir}/{n}_{s}.png")).unwrap();
        }
        let mut c = Canvas::new(w, h);
        draw_side(&mut c);
        c.pm.save_png(format!("{dir}/side_{s}.png")).unwrap();
    }
}

/// цена кадра каждого экрана: cargo test --release frame_cost -- --ignored --nocapture
#[test]
#[ignore]
fn frame_cost() {
    let sizes = [(1280, 720), (1920, 1080), (2560, 1440)];
    println!("мс: рисование / перевод в BGRA, {sizes:?}");
    for n in ["welcome", "welcome_screens", "drivers", "check", "disk", "disk_format", "account", "apps", "look", "confirm", "installing", "done", "repair", "error", "post", "postdone"] {
        let mut line = format!("{n:16}");
        for (w, h) in sizes {
            let (mut a, mut c, mut b) = (scene(n), Canvas::new(w, h), Vec::new());
            let (mut draw, mut out) = (0.0, 0.0);
            for i in 0..34 {
                let t = Instant::now();
                a.draw(&mut c);
                let d = t.elapsed().as_secs_f32();
                c.to_bgra(&mut b);
                // первые кадры готовят картинки и память
                if i >= 4 { draw += d / 0.03; out += (t.elapsed().as_secs_f32() - d) / 0.03; }
            }
            line += &format!(" | {draw:5.1} / {out:4.1}");
        }
        println!("{line}");
    }
}
