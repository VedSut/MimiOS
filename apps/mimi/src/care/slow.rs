//! «Почему тормозит?»: раз в секунду смотрит нагрузку, температуру, память и диск и объясняет словами, что мешает.

use crate::sys::{gpu, procs};
use crate::util::*;
use std::collections::HashMap;

#[derive(Clone, Default, Debug)]
pub struct Snap {
    pub cpu: f32,
    /// частота процессора в процентах от обычной
    pub perf: f32,
    pub mem: (u64, u64),
    /// занято и доступно вместе с файлом подкачки
    pub commit: (u64, u64),
    pub disk: f32,
    pub gpu: gpu::Gpu,
    /// программы: имя, доля процессора, память
    pub procs: Vec<(String, f32, u64)>,
}

#[derive(Clone, Default, Debug)]
pub struct Env { pub free: u64, pub total: u64, pub battery: bool, pub saver: bool, pub days_up: u32 }

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level { Bad, Warn, Note }

#[derive(Clone, Debug, PartialEq)]
pub struct Finding { pub level: Level, pub title: String, pub text: String, pub fix: Option<(&'static str, &'static str)> }

struct Counters { q: isize, disk: isize, perf: isize }
impl Counters {
    fn new() -> Option<Self> {
        use windows_sys::Win32::System::Performance::*;
        unsafe {
            let mut q = 0isize;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 { return None; }
            let add = |p: &str| { let mut c = 0isize; PdhAddEnglishCounterW(q, wide(p).as_ptr(), 0, &mut c); c };
            let c = Counters { q, disk: add(r"\PhysicalDisk(_Total)\% Idle Time"), perf: add(r"\Processor Information(_Total)\% Processor Performance") };
            PdhCollectQueryData(q);
            Some(c)
        }
    }
    fn get(&self, c: isize) -> Option<f32> {
        use windows_sys::Win32::System::Performance::*;
        unsafe { let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed(); (PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE | 0x8000, std::ptr::null_mut(), &mut v) == 0).then(|| v.Anonymous.doubleValue as f32) }
    }
}
impl Drop for Counters { fn drop(&mut self) { unsafe { windows_sys::Win32::System::Performance::PdhCloseQuery(self.q); } } }

pub struct Watch { s: procs::Sampler, t: procs::CpuTotal, c: Option<Counters> }

impl Watch {
    pub fn new() -> Self { let mut w = Watch { s: procs::Sampler::new(), t: procs::CpuTotal::new(), c: Counters::new() }; w.s.sample(); w.t.sample(); w }

    pub fn snap(&mut self) -> Snap {
        let mut by: HashMap<String, (f32, u64)> = HashMap::new();
        let me = std::process::id();
        for p in self.s.sample() {
            if p.pid <= 4 || p.pid == me || p.name.eq_ignore_ascii_case("memory compression") { continue; }
            let e = by.entry(p.name.trim_end_matches(".exe").trim_end_matches(".EXE").to_string()).or_default();
            e.0 += p.cpu;
            e.1 += p.mem;
        }
        let commit = unsafe {
            let mut m: windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = std::mem::size_of_val(&m) as u32;
            windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut m);
            (m.ullTotalPageFile - m.ullAvailPageFile, m.ullTotalPageFile)
        };
        let (mut disk, mut perf) = (0.0, 100.0);
        if let Some(c) = &self.c {
            unsafe { windows_sys::Win32::System::Performance::PdhCollectQueryData(c.q); }
            // с несколькими дисками «_Total» — среднее по ним
            disk = c.get(c.disk).map(|v| (100.0 - v).clamp(0.0, 100.0)).unwrap_or(0.0);
            perf = c.get(c.perf).unwrap_or(100.0);
        }
        Snap { cpu: self.t.sample(), perf, mem: procs::memory(), commit, disk, gpu: gpu::sample(), procs: by.into_iter().map(|(n, (c, m))| (n, c, m)).collect() }
    }
}

pub fn env() -> Env {
    let mut e = Env::default();
    unsafe {
        use windows_sys::Win32::System::Power::*;
        let r = wide(&format!("{}\\", &windir().to_string_lossy()[..2]));
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(r.as_ptr(), std::ptr::null_mut(), &mut e.total, &mut e.free);
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        e.battery = GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 0;
        let mut g: *mut windows_sys::core::GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(std::ptr::null_mut(), &mut g) == 0 && !g.is_null() { e.saver = (*g).data1 == 0xa1841308; LocalFree(g as _); }
        e.days_up = (windows_sys::Win32::System::SystemInformation::GetTickCount64() / 86_400_000) as u32;
    }
    e
}
use windows_sys::Win32::Foundation::LocalFree;

/// понятные имена того, что нельзя просто закрыть
fn human(n: &str) -> String {
    match n.to_lowercase().as_str() {
        "msmpeng" => "Защитник Windows".into(), "dwm" => "отрисовка окон Windows".into(), "svchost" => "службы Windows".into(), "tiworker" | "trustedinstaller" => "установка обновлений Windows".into(),
        "mimi" => "Mimi".into(), _ => n.to_string(),
    }
}

/// объяснение по накопленным секундам. Случайный всплеск не считается: условие должно держаться заметную часть времени
pub fn explain(v: &[Snap], e: &Env) -> Vec<Finding> {
    let mut out = Vec::new();
    let n = v.len().max(1) as f32;
    let part = |f: &dyn Fn(&Snap) -> bool| v.iter().filter(|s| f(s)).count() as f32 / n;
    let mut add = |level, title: &str, text: String, fix| out.push(Finding { level, title: title.into(), text, fix });
    let gb = |b: u64| format!("{:.1} ГБ", b as f64 / 1073741824.0).replace('.', ",");
    let temp = v.iter().filter_map(|s| s.gpu.temp).max();
    let load = |s: &Snap| s.gpu.load.unwrap_or(0.0);

    // видеокарта
    let hot = part(&|s| s.gpu.limits.unwrap_or(0) & 0x68 != 0);
    if hot > 0.15 {
        add(Level::Bad, "Видеокарта перегревается", format!("Она нагрелась{} и сама снижает частоту, чтобы остыть. Проверь, не закрыты ли решётки, и почисти от пыли. В игре поможет ограничение FPS.", temp.map(|t| format!(" до {t}°")).unwrap_or_default()), None);
    } else if let Some(t) = temp.filter(|t| *t >= 86) {
        add(Level::Warn, "Видеокарта горячая", format!("Сейчас до {t}°. Частоту она пока держит, но запаса почти нет."), None);
    }
    let vram = part(&|s| matches!((s.gpu.used, s.gpu.total), (Some(u), Some(t)) if t > 0 && u as f64 > t as f64 * 0.95));
    if vram > 0.3 { add(Level::Bad, "Кончилась память видеокарты", "Текстуры не помещаются и подгружаются рывками. Снизь качество текстур в игре на одну ступень.".into(), None); }
    if part(&|s| load(s) >= 95.0) > 0.5 && hot <= 0.15 {
        add(Level::Note, "Видеокарта занята полностью", "Для игры это нормально: она рисует столько кадров, сколько может. Больше FPS дадут тени пониже, DLSS или FSR.".into(), None);
    }

    // процессор
    let mut sum: HashMap<&str, (f32, u64)> = HashMap::new();
    for s in v { for (p, c, m) in &s.procs { let x = sum.entry(p).or_default(); x.0 += c / n; x.1 = x.1.max(*m); } }
    let mut by: Vec<(&str, f32, u64)> = sum.into_iter().map(|(a, b)| (a, b.0, b.1)).collect();
    by.sort_by(|a, b| b.1.total_cmp(&a.1));
    let busy = part(&|s| s.cpu >= 90.0);
    if busy > 0.25 {
        let who: Vec<String> = by.iter().take(2).filter(|p| p.1 > 5.0).map(|p| format!("{} ({:.0}%)", human(p.0), p.1)).collect();
        add(Level::Bad, "Процессор не успевает", format!("Он загружен почти полностью. Больше всего занимают: {}.", if who.is_empty() { "много мелких программ".into() } else { who.join(", ") }), Some(("Открыть Монитор", "monitor")));
    } else if let Some(p) = by.first().filter(|p| p.1 >= 25.0) {
        add(Level::Note, "Больше всех работает одна программа", format!("{} занимает {:.0}% процессора. Если это не игра и она тебе сейчас не нужна, закрой её.", human(p.0), p.1), Some(("Открыть Монитор", "monitor")));
    }
    if part(&|s| s.cpu >= 40.0 && s.perf < 70.0) > 0.25 {
        let why = if e.battery { "Ноутбук работает от батареи: подключи зарядку." } else if e.saver { "Включена экономия энергии: выбери схему побыстрее." } else { "Обычно так бывает от перегрева: проверь решётки и пыль." };
        add(Level::Bad, "Процессор сбросил частоту", format!("Под нагрузкой он работает заметно медленнее обычного. {why}"), e.saver.then_some(("Электропитание", "power")));
    } else if e.saver {
        add(Level::Warn, "Включена экономия энергии", "Компьютер нарочно работает медленнее. Для игр выбери другую схему.".into(), Some(("Электропитание", "power")));
    } else if e.battery {
        add(Level::Warn, "Ноутбук работает от батареи", "Без зарядки процессор и видеокарта отдают только часть скорости.".into(), None);
    }

    // память
    if part(&|s| s.mem.1 > 0 && s.mem.0 as f64 > s.mem.1 as f64 * 0.9) > 0.3 {
        let mut m = by.clone();
        m.sort_by(|a, b| b.2.cmp(&a.2));
        let who: Vec<String> = m.iter().take(3).map(|p| format!("{} ({})", human(p.0), gb(p.2))).collect();
        add(Level::Bad, "Заканчивается память", format!("Windows перекладывает часть данных на диск, отсюда рывки. Самые тяжёлые: {}.", who.join(", ")), Some(("Открыть Монитор", "monitor")));
    } else if part(&|s| s.commit.1 > 0 && s.commit.0 as f64 > s.commit.1 as f64 * 0.93) > 0.3 {
        add(Level::Bad, "Программам не хватает памяти", "Файл подкачки почти кончился: игры могут вылетать. Закрой лишнее или дай Windows самой выбирать его размер.".into(), None);
    }

    // диск
    if part(&|s| s.disk >= 90.0) > 0.3 { add(Level::Warn, "Диск занят почти всё время", "Программы ждут, пока он прочитает данные. Подожди, если идёт установка или загрузка игры.".into(), Some(("Открыть Монитор", "monitor"))); }
    if e.total > 0 && (e.free < 10 << 30 || (e.free as f64) < e.total as f64 * 0.05) { add(Level::Warn, "На системном диске мало места", format!("Свободно {}. Windows и играм нужно место для временных файлов.", gb(e.free)), Some(("Куда делось место", "disk"))); }
    if e.days_up >= 10 { add(Level::Note, "Давно не было перезагрузки", format!("Компьютер работает {}. Перезагрузка освободит то, что программы забыли вернуть.", plural(e.days_up as usize, "день", "дня", "дней")), None); }
    out.sort_by_key(|f| f.level);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn calm() -> Snap { Snap { cpu: 20.0, perf: 110.0, mem: (8 << 30, 32 << 30), commit: (10 << 30, 40 << 30), disk: 3.0, gpu: gpu::Gpu { load: Some(30.0), temp: Some(60), used: Some(2 << 30), total: Some(8 << 30), limits: Some(0), ..Default::default() }, procs: vec![("game".into(), 12.0, 4 << 30)] } }
    fn env() -> Env { Env { free: 100 << 30, total: 500 << 30, ..Default::default() } }
    fn titles(v: &[Snap], e: &Env) -> Vec<String> { explain(v, e).into_iter().map(|f| f.title).collect() }

    #[test]
    fn says_what_is_wrong() {
        let v = vec![calm(); 20];
        assert!(explain(&v, &env()).is_empty());
        // один всплеск — не причина
        let mut one = v.clone(); one[3].cpu = 100.0; one[3].disk = 100.0;
        assert!(explain(&one, &env()).is_empty());
        let all = |f: &dyn Fn(&mut Snap)| { let mut v = v.clone(); v.iter_mut().for_each(f); v };
        let hot = explain(&all(&|s| { s.gpu.temp = Some(87); s.gpu.limits = Some(0x20); s.gpu.load = Some(99.0); }), &env());
        assert_eq!(hot.len(), 1);
        assert!(hot[0].text.contains("87°") && hot[0].level == Level::Bad);
        // лимит питания — обычное дело, не поломка
        assert!(explain(&all(&|s| s.gpu.limits = Some(0x4)), &env()).is_empty());
        assert_eq!(titles(&all(&|s| s.mem.0 = 31 << 30), &env()), ["Заканчивается память"]);
        assert!(explain(&all(&|s| { s.cpu = 97.0; s.procs[0].1 = 80.0; }), &env())[0].text.contains("game (80%)"));
        assert_eq!(titles(&all(&|s| { s.cpu = 60.0; s.perf = 45.0; }), &Env { battery: true, ..env() }), ["Процессор сбросил частоту"]);
        assert_eq!(titles(&v, &Env { free: 3 << 30, ..env() }), ["На системном диске мало места"]);
        assert!(explain(&[], &env()).is_empty());
    }

    #[test]
    #[ignore = "смотрит на этот компьютер"]
    fn this_computer() {
        let mut w = Watch::new();
        let v: Vec<Snap> = (0..5).map(|_| { std::thread::sleep(std::time::Duration::from_secs(1)); w.snap() }).collect();
        let s = v.last().unwrap();
        println!("цп {} частота {} диск {} карта {:?}\n{:?}\n{:#?}", s.cpu, s.perf, s.disk, s.gpu, super::env(), explain(&v, &super::env()));
        assert!(s.perf > 1.0 && s.mem.1 > 0);
    }
}
