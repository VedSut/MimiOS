//! Рабочие столы Windows: список, новый, переход, закрытие и перенос окон между ними.
//!
//! Столы держит Проводник. Открытого способа создать стол у Windows 10 нет, поэтому берём внутренний, которым пользуется
//! она сама; его вид постоянен для сборок 19041–19045, а MimiOS собрана на 19045. На другой сборке столов просто не будет видно.
//! Проводник может не отвечать, поэтому все вопросы к нему — в своём потоке, по очереди.

use crate::util::*;
use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::core::{Interface, GUID, HRESULT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER as HKCU;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// столы переспрошены: wParam 1 — после перехода на другой стол
pub const MSG_DESKS: u32 = WM_APP + 64;
/// больше на полосе не помещается
pub const MAX: usize = 12;

const SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
const SERVICES: GUID = GUID::from_u128(0x6d5140c1_7436_11ce_8034_00aa006009fa);
const MANAGER_SID: GUID = GUID::from_u128(0xc5e0cdca_7b6e_41b2_9fc4_d93975cc467b);
const MANAGER: GUID = GUID::from_u128(0xf31574d6_b682_4cdc_bd56_1827860abec6);
const VIEWS: GUID = GUID::from_u128(0x1841c6d7_4f9d_42c0_af41_8747538f10e5);
const DESK: GUID = GUID::from_u128(0xff72ffdd_be7e_43fc_9c03_ad81681e88e4);

/// номер стола у Windows
pub type Id = u128;

#[derive(Clone, PartialEq, Debug)]
pub struct Desk { pub id: Id, pub name: String, /** окна, если стол не текущий */ pub wins: Vec<isize> }
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Desks { pub all: Vec<Desk>, pub cur: usize }

pub enum Do {
    Look,
    /// новый стол: сразу перейти на него, перенести туда окно
    New { go: bool, win: Option<isize> },
    Go(Id),
    /// закрыть стол: его окна переходят на соседний
    Remove(Id),
    Move(isize, Id),
}

struct Job { what: Do, tell: isize, back: Option<Sender<()>> }

static LAST: Mutex<Option<Desks>> = Mutex::new(None);
static LINE: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();

/// что известно с прошлого раза
pub fn known() -> Desks { LAST.lock().ok().and_then(|l| l.clone()).unwrap_or_default() }

fn send(j: Job) {
    let line = LINE.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            for j in rx {
                let went = matches!(j.what, Do::Go(_) | Do::New { go: true, .. });
                if let Err(e) = work(j.what) { log(&format!("desktops: {e:08x}")); }
                let now = look().unwrap_or_default();
                if let Ok(mut l) = LAST.lock() { *l = Some(now); }
                if let Some(b) = j.back { let _ = b.send(()); }
                if j.tell != 0 { unsafe { PostMessageW(j.tell as HWND, MSG_DESKS, went as usize, 0); } }
            }
        });
        Mutex::new(tx)
    });
    if let Ok(l) = line.lock() { let _ = l.send(j); }
}

/// сделать и сообщить окну
pub fn ask(what: Do, tell: HWND) { send(Job { what, tell: tell as isize, back: None }); }

/// свежий список; Проводник занят — тот, что был
pub fn fresh() -> Desks {
    let (tx, rx) = channel();
    send(Job { what: Do::Look, tell: 0, back: Some(tx) });
    let _ = rx.recv_timeout(Duration::from_millis(120));
    known()
}

// ------------------------------------------------------------------ Проводник

/// чужой интерфейс без описания: вызываем по номеру в таблице
struct Com(*mut c_void);
impl Drop for Com { fn drop(&mut self) { unsafe { let f: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(self.slot(2)); f(self.0); } } }
impl Com {
    fn slot(&self, i: usize) -> *const c_void { unsafe { *(*(self.0 as *const *const *const c_void)).add(i) } }
    fn got(r: HRESULT, p: *mut c_void) -> Res<Com> { if r.is_err() { Err(r.0) } else if p.is_null() { Err(NOTHING) } else { Ok(Com(p)) } }
    /// вызов «отдай объект» без других параметров
    fn give(&self, i: usize) -> Res<Com> {
        let mut p = std::ptr::null_mut();
        let f: extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = unsafe { std::mem::transmute(self.slot(i)) };
        Com::got(f(self.0, &mut p), p)
    }
    fn one(&self, i: usize, a: &Com) -> Res<()> {
        let f: extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = unsafe { std::mem::transmute(self.slot(i)) };
        ok(f(self.0, a.0))
    }
    fn two(&self, i: usize, a: &Com, b: &Com) -> Res<()> {
        let f: extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT = unsafe { std::mem::transmute(self.slot(i)) };
        ok(f(self.0, a.0, b.0))
    }
}
type Res<T> = Result<T, i32>;
/// E_POINTER: Windows сказала «готово», но ничего не отдала
const NOTHING: i32 = 0x80004003u32 as i32;
/// такого стола или окна уже нет
const GONE: i32 = 0x80070490u32 as i32;
fn ok(r: HRESULT) -> Res<()> { if r.is_err() { Err(r.0) } else { Ok(()) } }

/// служба Проводника. Прошлую не храним: он мог перезапуститься
fn service(sid: &GUID, iid: &GUID) -> Res<Com> {
    unsafe {
        let unk: windows::core::IUnknown = CoCreateInstance(&SHELL, None, CLSCTX_LOCAL_SERVER).map_err(|e| e.code().0)?;
        let mut p = std::ptr::null_mut();
        let r = unk.query(&SERVICES, &mut p);
        let sp = Com::got(r, p)?;
        let mut p = std::ptr::null_mut();
        let f: extern "system" fn(*mut c_void, *const GUID, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(sp.slot(3));
        Com::got(f(sp.0, sid, iid, &mut p), p)
    }
}

// места в таблицах IVirtualDesktopManagerInternal, IVirtualDesktop и IApplicationViewCollection
const M_MOVE: usize = 4;
const M_CURRENT: usize = 6;
const M_ALL: usize = 7;
const M_SWITCH: usize = 9;
const M_CREATE: usize = 10;
const M_REMOVE: usize = 11;
const D_ID: usize = 4;
const V_FOR_HWND: usize = 6;

fn id_of(d: &Com) -> Res<Id> {
    let mut g = GUID::zeroed();
    let f: extern "system" fn(*mut c_void, *mut GUID) -> HRESULT = unsafe { std::mem::transmute(d.slot(D_ID)) };
    ok(f(d.0, &mut g))?;
    Ok(g.to_u128())
}

fn desks(m: &Com) -> Res<Vec<(Id, Com)>> {
    let arr = m.give(M_ALL)?;
    let count: extern "system" fn(*mut c_void, *mut u32) -> HRESULT = unsafe { std::mem::transmute(arr.slot(3)) };
    let at: extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> HRESULT = unsafe { std::mem::transmute(arr.slot(4)) };
    let mut n = 0u32;
    ok(count(arr.0, &mut n))?;
    let mut v = Vec::new();
    for i in 0..n.min(64) {
        let mut p = std::ptr::null_mut();
        let d = Com::got(at(arr.0, i, &DESK, &mut p), p)?;
        v.push((id_of(&d)?, d));
    }
    Ok(v)
}

fn move_to(m: &Com, win: isize, d: &Com) -> Res<()> {
    let views = service(&VIEWS, &VIEWS)?;
    let mut p = std::ptr::null_mut();
    let f: extern "system" fn(*mut c_void, isize, *mut *mut c_void) -> HRESULT = unsafe { std::mem::transmute(views.slot(V_FOR_HWND)) };
    let view = Com::got(f(views.0, win, &mut p), p)?;
    m.two(M_MOVE, &view, d)
}

fn work(what: Do) -> Res<()> {
    if matches!(what, Do::Look) { return Ok(()); }
    let m = service(&MANAGER_SID, &MANAGER)?;
    let all = desks(&m)?;
    let find = |id: Id| all.iter().position(|d| d.0 == id).ok_or(GONE);
    match what {
        Do::Look => Ok(()),
        Do::New { go, win } => {
            if all.len() >= MAX { return Ok(()); }
            let d = m.give(M_CREATE)?;
            if let Some(w) = win { move_to(&m, w, &d)?; }
            if go { m.one(M_SWITCH, &d) } else { Ok(()) }
        }
        Do::Go(id) => m.one(M_SWITCH, &all[find(id)?].1),
        Do::Remove(id) => {
            let i = find(id)?;
            // последний стол остаётся; окна уходят на стол слева, а с первого — на второй
            let Some(to) = neighbour(i, all.len()) else { return Ok(()) };
            m.two(M_REMOVE, &all[i].1, &all[to].1)
        }
        Do::Move(win, id) => move_to(&m, win, &all[find(id)?].1),
    }
}

fn neighbour(i: usize, n: usize) -> Option<usize> { if n < 2 { None } else if i > 0 { Some(i - 1) } else { Some(1) } }

/// имя, которое дал человек, иначе по порядку
fn title(id: Id, i: usize) -> String {
    let s = reg_str(HKCU, &format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops\Desktops\{{{:?}}}", GUID::from_u128(id)), "Name");
    s.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| format!("Стол {}", i + 1))
}

fn look() -> Option<Desks> {
    let m = service(&MANAGER_SID, &MANAGER).ok()?;
    let ids: Vec<Id> = desks(&m).ok()?.into_iter().map(|d| d.0).collect();
    let cur = id_of(&m.give(M_CURRENT).ok()?).ok()?;
    let mut all: Vec<Desk> = ids.iter().enumerate().map(|(i, id)| Desk { id: *id, name: title(*id, i), wins: Vec::new() }).collect();
    if all.len() > 1 {
        if let Ok(o) = unsafe { CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER) } {
            for w in crate::shell::wins::elsewhere() {
                let Ok(g) = (unsafe { o.GetWindowDesktopId(windows::Win32::Foundation::HWND(w as *mut c_void)) }) else { continue };
                if let Some(d) = all.iter_mut().find(|d| d.id == g.to_u128() && d.id != cur) { d.wins.push(w); }
            }
        }
    }
    Some(Desks { cur: ids.iter().position(|i| *i == cur)?, all })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_desk_stays() {
        assert_eq!([neighbour(0, 1), neighbour(0, 3), neighbour(2, 3)], [None, Some(1), Some(1)]);
    }

    /// в виртуалке: создать, перейти, закрыть
    #[test]
    #[ignore = "меняет рабочие столы"]
    fn there_and_back() {
        let a = fresh();
        println!("{a:?}");
        assert!(!a.all.is_empty());
        ask(Do::New { go: true, win: None }, std::ptr::null_mut());
        let b = fresh();
        assert_eq!((b.all.len(), b.cur), (a.all.len() + 1, a.all.len()));
        ask(Do::Remove(b.all[b.cur].id), std::ptr::null_mut());
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(fresh().all.len(), a.all.len());
    }
}
