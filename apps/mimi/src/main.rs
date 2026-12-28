#![windows_subsystem = "windows"]
//! MimiOS: оболочка (док, Пуск, поиск, питомец), Mimi Files, Mimi Settings, Mimi Monitor — одно приложение.

mod gfx;
mod host;
#[macro_use]
mod link;
mod icons;
mod look;
mod util;
mod video;
mod wall;
mod widgets;
mod admin;
mod art;
mod care;
mod clipcut;
mod dialogs;
mod draw;
mod files;
mod monitor;
mod settings;
mod pet;
mod puppet;
mod room;
mod crawl;
mod scene;
mod replay;
mod greet;
mod shell;
mod sounds;
mod store;
mod sys;
mod term;
mod wear;


fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let low: Vec<String> = args.iter().map(|a| a.to_lowercase()).collect();
    let mode = low.first().cloned().unwrap_or_else(|| "--shell".into());
    // раньше остальных: в словах помощника бывает имя набора, а назвать его можно и «taskmgr.exe»
    if mode == "--looks" { std::process::exit(settings::packs::helper(&args[1..])); }
    // вызов через «Debugger» для taskmgr.exe: Mimi.exe --monitor C:\Windows\System32\Taskmgr.exe
    if low.iter().any(|a| a.ends_with("taskmgr.exe")) || mode == "--monitor" {
        monitor::run();
        return;
    }
    match mode.as_str() {
        "--shell" => shell::run(),
        "--open" => { let a = |i: usize| args.get(i).map(|s| s.as_str()).filter(|s| !s.is_empty()); if let (Some(t), false) = (a(1), util::is_admin()) { util::shell_open(t, a(2), a(3), a(4)); } }
        "--files" => files::run(&args[1..]),
        "--props" => files::props::run(&args[1..]),
        "--clip" => clipcut::run(&args[1..]),
        "--settings" => settings::run(&args[1..]),
        "--pet" => { host::init_process(); pet::create(); host::run(); }
        "--terminal" => term::run(&args[1..]),
        "--virustotal" => sys::virustotal::run(&args[1..]),
        "--care" => care::run(&args[1..]),
        "--phone-link" => std::process::exit(link::server::run()),
        "--draw" => draw::run(&args[1..]),
        "--pin" => draw::run_pin(&args[1..]),
        "--store" => store::run(&args[1..]),
        "--room" => room::run(&args[1..]),
        "--room-ui" => room::run_panel(&args[1..]),
        "--room-run" => std::process::exit(args.get(1).map_or(2, |f| room::keep::run_inside(f))),
        "--undo" => std::process::exit(sys::undo::run(&args[1..])),
        "--update-run" => std::process::exit(sys::update::run_task()),
        "--restart-shell" => settings::restart_shell(),
        "--store-install" => std::process::exit(store::install_cli(args.get(1).map(|s| s.as_str()).unwrap_or(""), low.iter().any(|a| a == "--first"))),
        "--store-pending" => std::process::exit(store::install_pending()),
        "--store-check" => std::process::exit(store::check()),
        "--greet-service" => greet::service(),
        "--greet" => greet::run(&args[1..], false),
        "--greet-desk" => greet::run(&[], true),
        "--do" => greet::perform(args.get(1).map(|s| s.as_str()).unwrap_or("")),
        "--apply-look" => std::process::exit(settings::persona::apply_look(&args[1..])),
        "--replay" => replay::run(&args[1..]),
        "--wall" => wall::run(),
        "--tour" => { util::shell_cmd("tour"); }
        "--admin" => std::process::exit(admin::run(&args[1..])),
        _ => util::log(&format!("unknown mode {mode}")),
    }
}
