//! Всплывающие уведомления других программ (Steam, Firefox). Они встают на нижний край рабочей области,
//! а он выше экрана на высоту дока. Док занимает только середину, и карточка у края повисает в воздухе.
//! Не пускаем её выше места у нижнего края. Steam двигает карточку сам, снизу вверх и обратно, так что выезд
//! и уход остаются его собственными.

use super::{dock, with};
use crate::host;
use crate::util::*;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Accessibility::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const GAP: f32 = 12.0;

pub fn create() {
    unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, std::ptr::null_mut(), Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS); }
}

unsafe extern "system" fn on_show(_h: HWINEVENTHOOK, _ev: u32, hwnd: HWND, obj: i32, child: i32, _t: u32, _ms: u32) {
    if obj != OBJID_WINDOW || child != 0 || hwnd.is_null() || !is_card(hwnd) { return; }
    if super::try_with(|s| s.fullscreen).unwrap_or(true) { return; }
    let Some((_, _, pill)) = dock::pill_screen() else { return };
    let s = host::dpi_scale(with(|s| s.dock));
    let h = hwnd as isize;
    std::thread::spawn(move || hold(h, pill, s));
}

/// окно поверх всех, не обычное (без заголовка или служебное, как у Steam), не наше и не часть Windows
unsafe fn is_card(h: HWND) -> bool {
    let (st, ex) = (GetWindowLongPtrW(h, GWL_STYLE) as u32, GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
    if st & WS_CHILD != 0 || ex & WS_EX_TOPMOST == 0 || (st & WS_CAPTION == WS_CAPTION && ex & WS_EX_TOOLWINDOW == 0) { return false; }
    let mut b = [0u16; 64];
    GetClassNameW(h, b.as_mut_ptr(), 64);
    let c = from_wide(&b);
    // меню и подсказки (#32768, tooltips_class32) стоят там, где их открыли
    !(c.starts_with("Mimi") || c.starts_with('#') || c.starts_with("tooltips") || c.starts_with("Windows.UI") || c.starts_with("Shell_"))
}

/// выше какого y карточке подниматься не нужно; None — это не уведомление у правого нижнего угла
fn limit(r: (i32, i32, i32, i32), work: (i32, i32, i32, i32), screen_bottom: i32, pill_right: f32, s: f32) -> Option<i32> {
    let (w, h) = (r.2 - r.0, r.3 - r.1);
    let slack = (26.0 * s) as i32;
    let card = w >= 120 && h >= 40 && (w as f32) < 640.0 * s && (h as f32) < 420.0 * s;
    // от своего обычного места до полного ухода за край экрана
    let place = (r.2 - work.2).abs() <= slack && r.3 >= work.3 - slack && r.1 <= screen_bottom + slack;
    let y = screen_bottom - (GAP * s) as i32 - h;
    (card && place && r.0 as f32 >= pill_right + 8.0 && y > work.3 - h).then_some(y)
}

fn hold(h: isize, pill: f32, s: f32) {
    let hw = h as HWND;
    let (work, screen) = (work_area().0, primary_monitor().bottom);
    let mut seen = Instant::now();
    // карточка живёт секунды; дольше минуты не следим ни за чем
    let end = seen + Duration::from_secs(60);
    while Instant::now() < end && seen.elapsed() < Duration::from_secs(2) {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        if unsafe { IsWindowVisible(hw) == 0 || GetWindowRect(hw, &mut r) == 0 } { return; }
        if let Some(y) = limit((r.left, r.top, r.right, r.bottom), work, screen, pill, s) {
            seen = Instant::now();
            if r.top < y { unsafe { SetWindowPos(hw, std::ptr::null_mut(), r.left, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); } }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::limit;

    #[test]
    fn only_cards_in_the_corner() {
        let wa = (0, 0, 2560, 1356);
        // карточка Steam на всём пути: из-под края экрана, у границы рабочей области, обратно
        for top in [1426, 1356, 1286, 1292] { assert_eq!(limit((2277, top, 2560, top + 70), wa, 1440, 1664.0, 1.0), Some(1358)); }
        // слева, большое окно, над доком, высоко
        assert_eq!(limit((100, 1287, 382, 1356), wa, 1440, 1664.0, 1.0), None);
        assert_eq!(limit((1700, 300, 2560, 1356), wa, 1440, 1664.0, 1.0), None);
        assert_eq!(limit((2277, 1286, 2560, 1356), wa, 1440, 2300.0, 1.0), None);
        assert_eq!(limit((2277, 600, 2560, 670), wa, 1440, 1664.0, 1.0), None);
        // дока внизу нет: место уже правильное
        assert_eq!(limit((2277, 1370, 2560, 1440), (0, 0, 2560, 1440), 1440, 1664.0, 1.0), None);
    }
}
