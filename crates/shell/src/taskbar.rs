//! Hide the Windows taskbar while dotshell runs, and always put it back.
//! The original auto-hide setting is saved to %APPDATA%\dotshell\taskbar.state before
//! anything changes, so a crash, a kill or `dotshell.exe --restore-taskbar` can undo it.

use std::path::PathBuf;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn state_file() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("dotshell").join("taskbar.state")
}

unsafe fn trays() -> Vec<HWND> {
    let mut v = vec![];
    if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), None) { v.push(h); }
    let mut after = HWND::default();
    while let Ok(h) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
        if h.is_invalid() { break; }
        v.push(h);
        after = h;
    }
    v
}

unsafe fn set_autohide(tray: HWND, on: bool) {
    let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: tray, lParam: LPARAM(if on { ABS_AUTOHIDE as isize } else { ABS_ALWAYSONTOP as isize }), ..Default::default() };
    SHAppBarMessage(ABM_SETSTATE, &mut abd);
}

pub fn is_tray(h: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    let s = String::from_utf16_lossy(&buf[..n]);
    s == "Shell_TrayWnd" || s == "Shell_SecondaryTrayWnd"
}

pub fn hide() {
    unsafe {
        let t = trays();
        let Some(&main) = t.first() else { return };
        let f = state_file();
        if !f.exists() {
            let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: main, ..Default::default() };
            let orig = SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32 & ABS_AUTOHIDE != 0;
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            let _ = std::fs::write(&f, if orig { "1" } else { "0" });
        }
        set_autohide(main, true); // frees the space the taskbar reserved
        for h in t { let _ = ShowWindow(h, SW_HIDE); }
    }
}

/// Re-hide a taskbar that Explorer showed again.
pub fn rehide(h: HWND) {
    if state_file().exists() { unsafe { let _ = ShowWindow(h, SW_HIDE); } }
}

pub fn restore() {
    unsafe {
        let t = trays();
        let f = state_file();
        if let (Some(&main), Ok(s)) = (t.first(), std::fs::read_to_string(&f)) {
            set_autohide(main, s.trim() == "1");
        }
        for h in t { let _ = ShowWindow(h, SW_SHOW); }
        let _ = std::fs::remove_file(f);
    }
}
