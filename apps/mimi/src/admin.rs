//! Mimi.exe --admin …: действия, которым нужны права администратора (запускается через UAC из Mimi Settings).

use crate::util::*;

pub fn run(args: &[String]) -> i32 {
    if !is_admin() { return 5; }
    let op = args.first().map(|s| s.as_str()).unwrap_or("");
    match op {
        "features" => {
            let mut code = 0;
            for a in &args[1..] {
                if let Some((id, v)) = a.split_once('=') { if !crate::settings::features::admin_apply(id, v == "on") { code = 3; } }
            }
            code
        }
        "approve" => {
            let (Some(src), Some(name), Some(v)) = (args.get(1), args.get(2), args.get(3)) else { return 2 };
            match crate::sys::startup::Src::from_id(src) { Some(s) => if crate::sys::startup::admin_approve(s, name, v == "on") { 0 } else { 1 }, None => 2 }
        }
        "autorun" => {
            let (Some(id), Some(v)) = (args.get(1), args.get(2)) else { return 2 };
            if crate::sys::autoruns::change(id, v == "on") { 0 } else { 1 }
        }
        "rename" => {
            let Some(n) = args.get(1) else { return 2 };
            let w = wide(n);
            let ok = unsafe { windows_sys::Win32::System::SystemInformation::SetComputerNameExW(windows_sys::Win32::System::SystemInformation::ComputerNamePhysicalDnsHostname, w.as_ptr()) } != 0;
            if ok { 0 } else { 1 }
        }
        "drivers" => {
            let (Some(dir), Some(out)) = (args.get(1), args.get(2)) else { return 2 };
            let pattern = format!("{}\\*.inf", dir.trim_end_matches('\\'));
            let r = run_capture("pnputil.exe", &["/add-driver", &pattern, "/subdirs", "/install"]);
            let text = r.as_ref().map(|r| r.1.clone()).unwrap_or_else(|| "pnputil не запустился".into());
            let _ = std::fs::write(out, text);
            r.map(|r| r.0).unwrap_or(1)
        }
        "scan" => run_capture("pnputil.exe", &["/scan-devices"]).map(|r| r.0).unwrap_or(1),
        "avatar" => args.get(1).map(|a| crate::settings::persona::admin_avatar(a)).unwrap_or(2),
        "lock" => args.get(1).map(|a| crate::settings::persona::admin_lock(a)).unwrap_or(2),
        "font" => args.get(1).map(|a| crate::sys::sysfont::admin(a != "off")).unwrap_or(2),
        "greet" => crate::greet::admin_set(args.get(1).map(|a| a != "off").unwrap_or(true)),
        "update" => args.get(1).map(|a| crate::sys::update::admin_replace(a)).unwrap_or(2),
        "update-setup" => crate::sys::update::admin_setup(),
        "update-back" => crate::sys::update::admin_back(),
        "shortcut" => crate::files::props::admin_save(&args[1..]),
        "uninstall-quiet" => 0,
        _ => 2,
    }
}
