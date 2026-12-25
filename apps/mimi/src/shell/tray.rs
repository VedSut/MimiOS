//! Значки программ из области уведомлений Windows (панель задач скрыта, док показывает их сам).
//! Читаем кнопки панели уведомлений проводника и пересылаем щелчки владельцу значка.

use crate::icons::Raw;
use crate::util::wide;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct TrayIcon { pub owner: isize, pub uid: u32, pub msg: u32, pub tip: String, pub icon: Option<Raw>, pub pid: u32 }

unsafe fn find(parent: HWND, class: &str) -> HWND {
    let c = wide(class);
    FindWindowExW(parent, std::ptr::null_mut(), c.as_ptr(), std::ptr::null())
}

fn toolbars() -> Vec<HWND> {
    let mut v = Vec::new();
    unsafe {
        let tray = find(std::ptr::null_mut(), "Shell_TrayWnd");
        if !tray.is_null() {
            let n = find(tray, "TrayNotifyWnd");
            let p = if n.is_null() { n } else { find(n, "SysPager") };
            let tb = if p.is_null() { p } else { find(p, "ToolbarWindow32") };
            if !tb.is_null() { v.push(tb); }
        }
        let ov = find(std::ptr::null_mut(), "NotifyIconOverflowWindow");
        if !ov.is_null() {
            let tb = find(ov, "ToolbarWindow32");
            if !tb.is_null() { v.push(tb); }
        }
    }
    v
}

/// есть ли вообще значки программ (дёшево, без чтения памяти проводника)
pub fn any() -> bool {
    // спрашиваем каждые две секунды: зависший Проводник не должен останавливать док
    toolbars().iter().any(|&tb| unsafe { let mut n = 0; SendMessageTimeoutW(tb, 0x418, 0, 0, SMTO_ABORTIFHUNG, 200, &mut n) != 0 && n > 0 })
}

pub fn list() -> Vec<TrayIcon> {
    let mut out = Vec::new();
    unsafe {
        for tb in toolbars() {
            if IsHungAppWindow(tb) != 0 { continue; }
            let mut pid = 0u32;
            GetWindowThreadProcessId(tb, &mut pid);
            let hp = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_QUERY_INFORMATION, 0, pid);
            if hp.is_null() { continue; }
            let remote = VirtualAllocEx(hp, std::ptr::null(), 4096, MEM_COMMIT, PAGE_READWRITE);
            if remote.is_null() { CloseHandle(hp); continue; }
            let count = SendMessageW(tb, 0x418, 0, 0) as i32; // TB_BUTTONCOUNT
            for i in 0..count {
                if SendMessageW(tb, 0x417, i as usize, remote as isize) == 0 { continue; } // TB_GETBUTTON
                let mut btn = [0u8; 32];
                let mut rd = 0usize;
                if ReadProcessMemory(hp, remote, btn.as_mut_ptr() as _, 32, &mut rd) == 0 { continue; }
                let id_cmd = i32::from_le_bytes([btn[4], btn[5], btn[6], btn[7]]);
                let state = btn[8];
                if state & 8 != 0 { continue; } // скрытая кнопка
                let data = u64::from_le_bytes(btn[16..24].try_into().unwrap()) as usize;
                if data == 0 { continue; }
                let mut td = [0u8; 40];
                if ReadProcessMemory(hp, data as _, td.as_mut_ptr() as _, 40, &mut rd) == 0 { continue; }
                let owner = u64::from_le_bytes(td[0..8].try_into().unwrap()) as isize;
                let uid = u32::from_le_bytes(td[8..12].try_into().unwrap());
                let msg = u32::from_le_bytes(td[12..16].try_into().unwrap());
                let hicon = u64::from_le_bytes(td[24..32].try_into().unwrap()) as isize;
                if owner == 0 || IsWindow(owner as HWND) == 0 { continue; }
                // подсказка
                let n = SendMessageW(tb, 0x44B, id_cmd as usize, remote as isize); // TB_GETBUTTONTEXTW
                let mut tip = String::new();
                if n > 0 {
                    let mut tbuf = vec![0u16; (n as usize + 1).min(1000)];
                    if ReadProcessMemory(hp, remote, tbuf.as_mut_ptr() as _, tbuf.len() * 2, &mut rd) != 0 {
                        tip = crate::util::from_wide(&tbuf);
                    }
                }
                let mut opid = 0u32;
                GetWindowThreadProcessId(owner as HWND, &mut opid);
                let icon = if hicon != 0 { crate::icons::hicon_to_raw(hicon as HICON) } else { None };
                out.push(TrayIcon { owner, uid, msg, tip, icon, pid: opid });
            }
            VirtualFreeEx(hp, remote, 0, MEM_RELEASE);
            CloseHandle(hp);
        }
    }
    out
}

pub fn click(t: &TrayIcon, right: bool) {
    unsafe {
        AllowSetForegroundWindow(t.pid);
        let h = t.owner as HWND;
        let w = t.uid as usize;
        if right {
            PostMessageW(h, t.msg, w, WM_RBUTTONDOWN as isize);
            PostMessageW(h, t.msg, w, WM_RBUTTONUP as isize);
            PostMessageW(h, t.msg, w, WM_CONTEXTMENU as isize);
        } else {
            PostMessageW(h, t.msg, w, WM_LBUTTONDOWN as isize);
            PostMessageW(h, t.msg, w, WM_LBUTTONUP as isize);
            PostMessageW(h, t.msg, w, 0x400); // NIN_SELECT для значков версии 4
        }
    }
}
