//! Стандартные окна выбора файла и папки.

use std::path::PathBuf;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;

fn pick(hwnd: windows_sys::Win32::Foundation::HWND, folder: bool, filter: Option<(&str, &str)>, title: &str) -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut opt = d.GetOptions().ok()?;
        opt |= FOS_FORCEFILESYSTEM;
        if folder { opt |= FOS_PICKFOLDERS; }
        d.SetOptions(opt).ok()?;
        let t = HSTRING::from(title);
        let _ = d.SetTitle(&t);
        let (n, s);
        if let Some((name, spec)) = filter {
            n = HSTRING::from(name);
            s = HSTRING::from(spec);
            let f = [COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) }];
            d.SetFileTypes(&f).ok()?;
        }
        d.Show(HWND(hwnd as _)).ok()?;
        let item = d.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let r = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as _));
        r
    }
}

pub fn pick_file(hwnd: windows_sys::Win32::Foundation::HWND, title: &str, name: &str, spec: &str) -> Option<PathBuf> { pick(hwnd, false, Some((name, spec)), title) }
pub fn pick_folder(hwnd: windows_sys::Win32::Foundation::HWND, title: &str) -> Option<PathBuf> { pick(hwnd, true, None, title) }

/// куда сохранить файл с расширением ext; о замене существующего Windows спросит сама
pub fn save_file(hwnd: windows_sys::Win32::Foundation::HWND, title: &str, name: &str, ext: &str, file: &str) -> Option<PathBuf> {
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetOptions(d.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT).ok()?;
        let (t, n, s, e, f) = (HSTRING::from(title), HSTRING::from(name), HSTRING::from(format!("*.{ext}")), HSTRING::from(ext), HSTRING::from(file));
        let _ = d.SetTitle(&t);
        d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) }]).ok()?;
        let _ = d.SetDefaultExtension(&e);
        let _ = d.SetFileName(&f);
        d.Show(HWND(hwnd as _)).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let r = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as _));
        r
    }
}
