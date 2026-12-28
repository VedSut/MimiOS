//! Горячие клавиши оболочки через низкоуровневый перехват клавиатуры:
//! Win — Пуск, Alt+Пробел и Win+S — поиск, Win+E — Mimi Files, Win+I — Mimi Settings, Ctrl+Esc — Пуск,
//! Alt+Tab — свой переключатель окон, Win+V — история буфера, Win+точка — эмодзи, Win+Shift+S и Print Screen — снимок экрана,
//! Win+Shift+C — пипетка.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const MSG_START: u32 = WM_APP + 20;
pub const MSG_SEARCH: u32 = WM_APP + 21;
pub const MSG_FILES: u32 = WM_APP + 22;
pub const MSG_SETTINGS: u32 = WM_APP + 23;
/// wParam: 1 — вперёд, 2 — назад
pub const MSG_ALTTAB: u32 = WM_APP + 24;
/// wParam: 0 — переключиться, 1 — отмена
pub const MSG_ALTTAB_END: u32 = WM_APP + 25;
pub const MSG_CLIP: u32 = WM_APP + 26;
pub const MSG_SNIP: u32 = WM_APP + 27;
/// правый щелчок по рабочему столу: lParam — точка экрана (x в младших 16 битах, y в старших)
pub const MSG_DESKMENU: u32 = WM_APP + 28;

/// включены ли свои Alt+Tab, Win+V и Print Screen (меняется из Настроек)
pub static ALTTAB_ON: AtomicBool = AtomicBool::new(true);
pub static CLIP_ON: AtomicBool = AtomicBool::new(true);
pub static PRTSC_ON: AtomicBool = AtomicBool::new(true);
pub static DESK_ON: AtomicBool = AtomicBool::new(true);
pub static GAME_ON: AtomicBool = AtomicBool::new(true);
pub const MSG_GAME: u32 = WM_APP + 29;
pub const MSG_RUN: u32 = WM_APP + 31;
/// Win+Alt+G — сохранить откат, Win+Alt+F — показатели поверх игры
pub const MSG_REPLAY: u32 = WM_APP + 34;
pub const MSG_STATS: u32 = WM_APP + 35;
/// Win+Alt+R — начать или закончить запись экрана
pub const MSG_RECORD: u32 = WM_APP + 44;
/// Win+точка и Win+; — панель эмодзи
pub const MSG_EMOJI: u32 = WM_APP + 36;
pub static EMOJI_ON: AtomicBool = AtomicBool::new(true);
/// Win+Shift+C — пипетка
pub const MSG_PICK: u32 = WM_APP + 37;
pub static PICK_ON: AtomicBool = AtomicBool::new(true);
pub const MSG_OVERVIEW: u32 = WM_APP + 32;
/// wParam: 0 — без звука, 1 — тише, 2 — громче
pub const MSG_VOLUME: u32 = WM_APP + 33;
pub static RUN_ON: AtomicBool = AtomicBool::new(true);
pub static OVERVIEW_ON: AtomicBool = AtomicBool::new(true);
pub static OSD_ON: AtomicBool = AtomicBool::new(true);
static RDOWN: AtomicBool = AtomicBool::new(false);
static SWITCHING: AtomicBool = AtomicBool::new(false);

static TARGET: AtomicIsize = AtomicIsize::new(0);
static WIN_DOWN: AtomicBool = AtomicBool::new(false);
static OTHER: AtomicBool = AtomicBool::new(false);
static ALT_USED: AtomicBool = AtomicBool::new(false);
/// зажатая сейчас клавиша: повторы от удержания не открывают окно за окном
static HELD: AtomicU32 = AtomicU32::new(0);
const MAGIC: usize = 0x4D494D49;

fn post(m: u32) { post_w(m, 0) }
fn post_w(m: u32, wp: usize) { unsafe { PostMessageW(TARGET.load(Ordering::Relaxed) as HWND, m, wp, 0); } }

/// экран блокировки забирает отпускания клавиш себе: после входа считаем, что ничего не зажато
pub fn reset() {
    for f in [&WIN_DOWN, &OTHER, &ALT_USED, &SWITCHING, &RDOWN] { f.store(false, Ordering::Relaxed); }
    HELD.store(0, Ordering::Relaxed);
}

fn held(vk: u16) -> bool { unsafe { GetAsyncKeyState(vk as i32) < 0 } }

pub fn load_flags() {
    use crate::util::flag;
    ALTTAB_ON.store(flag("AltTab", true), Ordering::Relaxed);
    CLIP_ON.store(flag("ClipHistory", true), Ordering::Relaxed);
    PRTSC_ON.store(flag("PrintScreenSnip", true), Ordering::Relaxed);
    DESK_ON.store(flag("DeskMenu", true), Ordering::Relaxed);
    GAME_ON.store(flag("GamePanel", true), Ordering::Relaxed);
    RUN_ON.store(flag("RunBox", true), Ordering::Relaxed);
    EMOJI_ON.store(flag("EmojiPanel", true), Ordering::Relaxed);
    PICK_ON.store(flag("ColorPicker", true), Ordering::Relaxed);
    OVERVIEW_ON.store(flag("Overview", true), Ordering::Relaxed);
    OSD_ON.store(flag("VolumePanel", true), Ordering::Relaxed);
}

/// «пустое» нажатие, чтобы система не считала Win/Alt одиночным (иначе откроется её Пуск или меню окна)
fn dummy() {
    unsafe {
        let mut inp: [INPUT; 2] = std::mem::zeroed();
        for (i, up) in [(0, false), (1, true)] {
            inp[i].r#type = INPUT_KEYBOARD;
            inp[i].Anonymous.ki.wVk = 0xE8;
            inp[i].Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
            inp[i].Anonymous.ki.dwExtraInfo = MAGIC;
        }
        SendInput(2, inp.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo == MAGIC { return CallNextHookEx(std::ptr::null_mut(), code, wp, lp); }
        let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
        let up = wp as u32 == WM_KEYUP || wp as u32 == WM_SYSKEYUP;
        let vk = k.vkCode as u16;
        let repeat = down && HELD.swap(k.vkCode, Ordering::Relaxed) == k.vkCode;
        if up { let _ = HELD.compare_exchange(k.vkCode, 0, Ordering::Relaxed, Ordering::Relaxed); }
        // отпускание могло пройти мимо нас (экран блокировки, окно администратора): сверяемся с системой
        if vk != VK_LWIN && vk != VK_RWIN && WIN_DOWN.load(Ordering::Relaxed) && !held(VK_LWIN) && !held(VK_RWIN) { WIN_DOWN.store(false, Ordering::Relaxed); }
        if SWITCHING.load(Ordering::Relaxed) && down && k.flags & LLKHF_ALTDOWN == 0 && !held(VK_MENU) { SWITCHING.store(false, Ordering::Relaxed); post_w(MSG_ALTTAB_END, 1); }
        if vk == VK_LWIN || vk == VK_RWIN {
            if down {
                if !WIN_DOWN.swap(true, Ordering::Relaxed) { OTHER.store(false, Ordering::Relaxed); }
            } else if up {
                WIN_DOWN.store(false, Ordering::Relaxed);
                // и после Win+E, Win+R и прочих: буква до системы не дошла, для неё это одиночный Win
                dummy();
                if !OTHER.load(Ordering::Relaxed) { post(MSG_START); }
            }
            return CallNextHookEx(std::ptr::null_mut(), code, wp, lp);
        }
        if WIN_DOWN.load(Ordering::Relaxed) && down {
            OTHER.store(true, Ordering::Relaxed);
            let shift = GetAsyncKeyState(VK_SHIFT as i32) < 0;
            if repeat && matches!(vk, 0x45 | 0x47 | 0x49 | 0x53 | 0x51 | 0x56 | 0x52 | VK_TAB) { return 1; }
            let alt = k.flags & LLKHF_ALTDOWN != 0 || held(VK_MENU);
            match vk {
                0x47 if alt => { post(MSG_REPLAY); return 1; }  // Win+Alt+G
                0x52 if alt => { post(MSG_RECORD); return 1; }  // Win+Alt+R
                0x46 if alt => { if !repeat { post(MSG_STATS); } return 1; } // Win+Alt+F
                0x45 => { post(MSG_FILES); return 1; }      // E
                0x49 => { post(MSG_SETTINGS); return 1; }   // I
                0x47 if !shift && GAME_ON.load(Ordering::Relaxed) => { post(MSG_GAME); return 1; } // G
                0x52 if !shift && RUN_ON.load(Ordering::Relaxed) => { post(MSG_RUN); return 1; } // R
                VK_TAB if OVERVIEW_ON.load(Ordering::Relaxed) => { post(MSG_OVERVIEW); return 1; }
                0x53 if shift => { post(MSG_SNIP); return 1; }  // Win+Shift+S
                0x43 if shift && !alt && PICK_ON.load(Ordering::Relaxed) => { if !repeat { post(MSG_PICK); } return 1; } // Win+Shift+C
                0x53 | 0x51 if !shift => { post(MSG_SEARCH); return 1; }
                0x56 if !shift && CLIP_ON.load(Ordering::Relaxed) => { post(MSG_CLIP); return 1; } // V
                VK_OEM_PERIOD | VK_OEM_1 if !shift && !alt && EMOJI_ON.load(Ordering::Relaxed) => { if !repeat { post(MSG_EMOJI); } return 1; }
                _ => {}
            }
        }
        if matches!(vk, VK_VOLUME_MUTE | VK_VOLUME_DOWN | VK_VOLUME_UP) && OSD_ON.load(Ordering::Relaxed) {
            if down && !(repeat && vk == VK_VOLUME_MUTE) { post_w(MSG_VOLUME, (vk - VK_VOLUME_MUTE) as usize); }
            return 1;
        }
        let alt = k.flags & LLKHF_ALTDOWN != 0;
        // Print Screen без модификаторов — свой снимок (Alt+PrtSc остаётся системным)
        if vk == VK_SNAPSHOT && PRTSC_ON.load(Ordering::Relaxed) && !alt && GetAsyncKeyState(VK_CONTROL as i32) >= 0 {
            if down && !repeat { post(MSG_SNIP); }
            return 1;
        }
        // Alt+Tab: пока Alt зажат, Tab листает, Esc отменяет, отпустили Alt — переключиться
        if SWITCHING.load(Ordering::Relaxed) {
            match vk {
                VK_TAB => { if down { post_w(MSG_ALTTAB, if GetAsyncKeyState(VK_SHIFT as i32) < 0 { 2 } else { 1 }); } return 1; }
                VK_RIGHT | VK_DOWN => { if down { post_w(MSG_ALTTAB, 1); } return 1; }
                VK_LEFT | VK_UP => { if down { post_w(MSG_ALTTAB, 2); } return 1; }
                VK_ESCAPE => { if down { SWITCHING.store(false, Ordering::Relaxed); post_w(MSG_ALTTAB_END, 1); } return 1; }
                VK_RETURN => { if down { SWITCHING.store(false, Ordering::Relaxed); post_w(MSG_ALTTAB_END, 0); } return 1; }
                VK_LMENU | VK_RMENU | VK_MENU if up => {
                    SWITCHING.store(false, Ordering::Relaxed);
                    dummy();
                    post_w(MSG_ALTTAB_END, 0);
                }
                _ => {}
            }
        } else if vk == VK_TAB && down && alt && ALTTAB_ON.load(Ordering::Relaxed) && !WIN_DOWN.load(Ordering::Relaxed) && GetAsyncKeyState(VK_CONTROL as i32) >= 0 {
            SWITCHING.store(true, Ordering::Relaxed);
            post_w(MSG_ALTTAB, if GetAsyncKeyState(VK_SHIFT as i32) < 0 { 2 } else { 1 });
            return 1;
        }
        if vk == VK_SPACE && down && alt && !WIN_DOWN.load(Ordering::Relaxed) && GetAsyncKeyState(VK_CONTROL as i32) >= 0 {
            ALT_USED.store(true, Ordering::Relaxed);
            if !repeat { post(MSG_SEARCH); }
            return 1;
        }
        if vk == VK_SPACE && up && ALT_USED.load(Ordering::Relaxed) { return 1; }
        if (vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU) && up && ALT_USED.swap(false, Ordering::Relaxed) {
            dummy();
        }
        if vk == VK_ESCAPE && down && GetAsyncKeyState(VK_CONTROL as i32) < 0 && GetAsyncKeyState(VK_SHIFT as i32) >= 0 && !alt {
            if !repeat { post(MSG_START); }
            return 1;
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
}

pub(crate) fn class_is(h: HWND, name: &str) -> bool {
    let mut b = [0u16; 32];
    let n = unsafe { GetClassNameW(h, b.as_mut_ptr(), 32) } as usize;
    String::from_utf16_lossy(&b[..n]) == name
}

/// окно под точкой — значки рабочего стола Проводника
fn on_desktop(pt: POINT) -> bool {
    unsafe {
        let h = WindowFromPoint(pt);
        if h.is_null() || !class_is(h, "SysListView32") { return false; }
        let dv = GetParent(h);
        if dv.is_null() || !class_is(dv, "SHELLDLL_DefView") { return false; }
        let top = GetParent(dv);
        !top.is_null() && (class_is(top, "Progman") || class_is(top, "WorkerW"))
    }
}

/// Правая кнопка над рабочим столом: нажатие и отпускание глотаем, оболочка показывает своё меню.
/// С Shift — меню Windows, как раньше.
unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && (wp as u32 == WM_RBUTTONDOWN || wp as u32 == WM_RBUTTONUP) {
        let m = &*(lp as *const MSLLHOOKSTRUCT);
        if m.flags & LLMHF_INJECTED == 0 || m.dwExtraInfo != MAGIC {
            if wp as u32 == WM_RBUTTONDOWN {
                if DESK_ON.load(Ordering::Relaxed) && GetAsyncKeyState(VK_SHIFT as i32) >= 0 && on_desktop(m.pt) {
                    RDOWN.store(true, Ordering::Relaxed);
                    return 1;
                }
            } else if RDOWN.swap(false, Ordering::Relaxed) {
                let lp = ((m.pt.x as u16 as u32) | ((m.pt.y as u16 as u32) << 16)) as LPARAM;
                PostMessageW(TARGET.load(Ordering::Relaxed) as HWND, MSG_DESKMENU, 0, lp);
                return 1;
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
}

pub fn install(target: HWND) {
    TARGET.store(target as isize, Ordering::Relaxed);
    load_flags();
    // оба перехвата — в своём потоке: пока оболочка рисует или ждёт систему, ввод не должен ждать её,
    // а слишком медленный перехват Windows отключает
    std::thread::spawn(|| unsafe {
        use windows_sys::Win32::System::Threading::*;
        // игра на старте занимает все ядра: ответить надо раньше неё. Работы здесь на микросекунды
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut hooks = catch();
        SetTimer(std::ptr::null_mut(), 0, RENEW, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 { if msg.message == WM_TIMER { hooks = renew(hooks); } }
    });
}

/// как часто ставить перехват заново, мс
const RENEW: u32 = 2000;

unsafe fn catch() -> [HHOOK; 2] {
    let h = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
    [SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), h, 0), SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), h, 0)]
}

/// Перехват теряется молча: не успели ответить под нагрузкой — Windows его снимает, а программа, поставившая свой позже
/// (Rockstar Launcher вместе с GTA 5), может не передать клавиши дальше. Тогда Win открывает Пуск Windows, а Win+G молчит.
/// Узнать об этом нельзя, поэтому ставим заново: новый перехват всегда первый в очереди.
/// Пока поток здесь, клавиши ждут его, поэтому двойного нажатия не бывает
unsafe fn renew(old: [HHOOK; 2]) -> [HHOOK; 2] {
    let mut new = catch();
    for i in 0..2 {
        // не поставился — остаётся прежний
        if new[i].is_null() { new[i] = old[i]; continue; }
        if !old[i].is_null() && UnhookWindowsHookEx(old[i]) == 0 && i == 0 { crate::util::log("hook: the keyboard hook was gone"); reset(); }
    }
    new
}
