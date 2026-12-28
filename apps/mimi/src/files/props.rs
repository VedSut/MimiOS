//! Окно «Свойства» программы: чья она, какой версии, подписана ли, сколько занимает и где лежит.
//! Разбирает чужие файлы, поэтому идёт отдельным процессом без прав администратора (`--props файл`).

use crate::gfx::F;
use crate::host::{self, Spec, Ui, View};
use crate::icons::Loader;
use crate::util::*;
use crate::widgets::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

fn is_exe(p: &Path) -> bool { p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && p.is_file() }

/// программа, на которую ведёт ярлык, или она сама
fn program(p: &Path) -> Option<PathBuf> {
    if is_exe(p) { return Some(p.to_path_buf()); }
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) { return None; }
    crate::shell::apps::lnk_target(p).map(|t| PathBuf::from(t.0)).filter(|t| is_exe(t))
}

pub fn fits(p: &Path) -> bool { program(p).is_some() }

/// то, что читается из файла не мгновенно; sign: None — подписи нет
struct Facts { title: Option<String>, version: Option<String>, company: Option<String>, sign: Option<String> }

fn facts(p: &Path) -> Facts {
    let s = p.to_string_lossy();
    let v = |k| crate::monitor::version_text(&s, k);
    Facts { title: v("FileDescription"), version: v("ProductVersion").or_else(|| v("FileVersion")), company: v("CompanyName"), sign: crate::sys::guard::signer(&s).map(|x| x.name) }
}

struct Props { path: PathBuf, link: Option<PathBuf>, size: u64, made: u64, changed: u64, facts: Arc<Mutex<Option<Facts>>>, icons: Loader, toast: Option<(String, f64)> }

const ROW: f32 = 46.0;

impl Props {
    fn new(asked: &Path) -> Option<Self> {
        use std::os::windows::fs::MetadataExt;
        let path = program(asked)?;
        let m = path.metadata().ok()?;
        Some(Props { link: (path != asked).then(|| asked.to_path_buf()), size: m.len(), made: m.creation_time(), changed: m.last_write_time(), path, facts: Default::default(), icons: Loader::new(std::ptr::null_mut()), toast: None })
    }
}

fn file_name(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into_owned() }

pub fn run(args: &[String]) {
    host::init_process();
    let Some(v) = args.first().and_then(|a| Props::new(Path::new(a))) else { notify("Программа не нашлась", "Возможно, её переместили или удалили.", "", None); return };
    let (path, found) = (v.path.clone(), v.facts.clone());
    let h = host::create(Spec::app("MimiProps", &format!("{} — свойства", file_name(&path)), 560.0, 590.0), Box::new(v));
    host::with_view(h, |v| unsafe { &mut *(v as *mut dyn View as *mut Props) }.icons.set_hwnd(h));
    let at = h as isize;
    // подпись большой программы проверяется секунды
    std::thread::spawn(move || { let f = facts(&path); if let Ok(mut g) = found.lock() { *g = Some(f); } host::redraw(at as HWND); });
    host::render(h);
    host::run();
}

impl View for Props {
    fn min_size(&self) -> (f32, f32) { (520.0, 590.0) }

    fn frame(&mut self, ui: &mut Ui) {
        let p = ui.p;
        ui.c.rect(0.0, 0.0, ui.w, ui.h, p.bg);
        let path = self.path.to_string_lossy().into_owned();
        let (x, w) = (24.0, ui.w - 48.0);
        if let Some(i) = self.icons.get(&path, 96, false) { ui.c.image(&i, x + 4.0, 52.0, 56.0, 56.0, 1.0); }
        let g = self.facts.clone();
        let Ok(g) = g.lock() else { return };
        let f = g.as_ref();
        let name = file_name(&self.path);
        ui.c.text_fit(F::Extra, 20.0, x + 76.0, 78.0, w - 80.0, p.ink, f.and_then(|f| f.title.as_deref()).unwrap_or(&name));
        ui.c.text_fit(F::Medium, 13.5, x + 76.0, 100.0, w - 80.0, p.muted, &match &self.link { Some(l) => format!("{name}, открыта через ярлык «{}»", l.file_stem().unwrap_or_default().to_string_lossy()), None => name.clone() });

        // пока файл читается, на месте ответа троеточие
        let ask = |v: Option<&Option<String>>| match v { None => "…".to_string(), Some(None) => "не указано".into(), Some(Some(s)) => s.clone() };
        let sign = match f { None => "…".into(), Some(Facts { sign: Some(s), .. }) => format!("есть, {s}"), _ => "нет".to_string() };
        let rows = [("Версия", ask(f.map(|f| &f.version))), ("Издатель", ask(f.map(|f| &f.company))), ("Цифровая подпись", sign), ("Размер файла", fmt_size(self.size)), ("Создан", fmt_filetime(self.made)), ("Изменён", fmt_filetime(self.changed))];
        let y = 128.0;
        group(ui, x, y, w, ROW * rows.len() as f32);
        for (i, (k, v)) in rows.iter().enumerate() {
            let ry = y + ROW * i as f32;
            if i > 0 { hairline(ui, x, ry, w); }
            ui.c.text(F::Medium, 14.0, x + 20.0, ry + 28.0, p.muted, k);
            let room = w - 200.0;
            let t = ui.c.ellipsize(F::Semi, 14.0, v, room);
            let bad = i == 2 && f.is_some_and(|f| f.sign.is_none());
            ui.c.text_right(F::Semi, 14.0, x + w - 20.0, ry + 28.0, if bad { p.warn } else { p.ink }, &t);
        }

        let y = y + ROW * rows.len() as f32 + 14.0;
        group(ui, x, y, w, 72.0);
        ui.c.text(F::Medium, 13.0, x + 20.0, y + 28.0, p.muted, "Где лежит");
        ui.c.text_fit(F::Semi, 14.0, x + 20.0, y + 51.0, w - 80.0, p.ink, &path);
        if icon_button(ui, x + w - 52.0, y + 18.0, 36.0, Ic::Copy, p.accent) { clipboard_set_text(&path); self.toast = Some(("Путь скопирован".into(), ui.now)); }

        let by = ui.h - 64.0;
        if button(ui, x, by, 150.0, 42.0, "Открыть папку", Btn::Primary) { spawn_mimi(&["--files", &path, "--select", &path]); }
        if button(ui, x + 160.0, by, 130.0, 42.0, "VirusTotal", Btn::Soft) { crate::sys::virustotal::check(&[&self.path]); self.toast = Some(("Проверяю, отчёт откроется в браузере".into(), ui.now)); }
        // совместимость и права доступа остаются у Windows
        if button(ui, x + w - 170.0, by, 170.0, 42.0, "Окно Windows", Btn::Ghost) { let l = self.link.clone().unwrap_or_else(|| self.path.clone()); host::later(move || super::fs::windows_properties(&[l])); }
        chrome(ui, 0.0);
        if ui.key(VK_ESCAPE) { let h = ui.hwnd; host::later(move || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(h); }); }
        if let Some((t, at)) = self.toast.clone() {
            if ui.now - at > 3.0 { self.toast = None; } else {
                let tw = ui.c.text_width(F::Semi, 14.0, &t) + 40.0;
                ui.c.rrect((ui.w - tw) / 2.0, by - 54.0, tw, 42.0, 21.0, p.voice);
                ui.c.text(F::Semi, 14.0, (ui.w - tw) / 2.0 + 20.0, by - 27.5, p.on_voice, &t);
                ui.animate();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_program() {
        let exe = windir().join("explorer.exe");
        assert!(fits(&exe) && !fits(&windir().join("win.ini")) && !fits(&windir()) && !fits(Path::new(r"C:\нет.exe")));
        let f = facts(&exe);
        assert!(f.version.is_some_and(|v| v.starts_with("10.")) && f.company.is_some_and(|c| c.contains("Microsoft")) && f.sign.is_some());
        // Mimi.exe своей подписи не имеет, как и эта программа с тестами
        assert!(facts(&std::env::current_exe().unwrap()).sign.is_none());
    }

    /// картинки для глаз: MIMI_SHOTS=папка
    #[test]
    fn props_shot() {
        let Ok(dir) = std::env::var("MIMI_SHOTS") else { return };
        for (n, exe) in [("sys", windir().join("explorer.exe")), ("own", std::env::current_exe().unwrap())] {
            for dark in [false, true] {
                host::set_dark(dark);
                let mut v = Props::new(&exe).unwrap();
                *v.facts.lock().unwrap() = Some(facts(&exe));
                let _ = v.icons.get(&exe.to_string_lossy(), 96, false);
                std::thread::sleep(std::time::Duration::from_millis(600));
                host::snapshot(&mut v, 560.0, 590.0, 1.5, &format!("{dir}/props_{n}_{}.png", if dark { "dark" } else { "light" }), false, None);
            }
        }
    }
}
