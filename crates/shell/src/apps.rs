//! Which app windows exist, grouped by the program that owns them, plus app icons.

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Full exe path of a process, lowercase.
fn pid_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..n as usize]).to_lowercase())
    }
}

fn win_pid(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// Exe path behind a window. Store apps live inside ApplicationFrameHost: use the child's process.
pub fn window_path(h: HWND) -> Option<String> {
    let pid = win_pid(h);
    let p = pid_path(pid)?;
    if p.ends_with("\\applicationframehost.exe") {
        struct S { host: u32, found: u32 }
        unsafe extern "system" fn cb(c: HWND, l: LPARAM) -> BOOL {
            let s = &mut *(l.0 as *mut S);
            let p = win_pid(c);
            if p != s.host { s.found = p; return false.into(); }
            true.into()
        }
        let mut s = S { host: pid, found: 0 };
        unsafe { let _ = EnumChildWindows(h, Some(cb), LPARAM(&mut s as *mut _ as isize)); }
        if s.found != 0 { return pid_path(s.found); }
    }
    Some(p)
}

/// The same test the taskbar uses, roughly: visible, unowned, not a tool window, not cloaked, has a title.
fn is_app_window(h: HWND, me: u32) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() { return false; }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
        let app = ex & WS_EX_APPWINDOW.0 != 0;
        if !app && (!owner.is_invalid() || ex & WS_EX_TOOLWINDOW.0 != 0) { return false; }
        if ex & WS_EX_NOACTIVATE.0 != 0 && !app { return false; }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 { return false; }
        if GetWindowTextLengthW(h) == 0 { return false; }
        if win_pid(h) == me { return false; }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, &mut buf) as usize;
        let cls = String::from_utf16_lossy(&buf[..n]);
        !matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
    }
}

/// App windows in z-order (most recently used first), with their exe paths.
pub fn windows() -> Vec<(HWND, String)> {
    struct S { me: u32, out: Vec<(HWND, String)> }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let s = &mut *(l.0 as *mut S);
        if is_app_window(h, s.me) { if let Some(p) = window_path(h) { s.out.push((h, p)); } }
        true.into()
    }
    let mut s = S { me: unsafe { GetCurrentProcessId() }, out: vec![] };
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(&mut s as *mut _ as isize)); }
    s.out
}

pub fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// App icon as premultiplied BGRA pixels, `px` square, via the shell (same icons Explorer shows).
pub fn icon(path: &str, px: i32) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let hbm = f.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(HGDIOBJ::from(hbm), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let ok = GetDIBits(dc, hbm, 0, h as u32, Some(buf.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(hbm);
        if ok == 0 { return None; }
        // Some icons have no alpha at all; some arrive straight (not premultiplied).
        if buf.chunks(4).all(|p| p[3] == 0) { for p in buf.chunks_mut(4) { p[3] = 255; } }
        else if buf.chunks(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]) {
            for p in buf.chunks_mut(4) { let a = p[3] as u32; for i in 0..3 { p[i] = (p[i] as u32 * a / 255) as u8; } }
        }
        Some((w as u32, h as u32, buf))
    }
}

/// Pinned apps: %APPDATA%\dotshell\dock.txt, one exe path per line. Created on first run.
pub fn pins() -> Vec<String> {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    let f = std::path::PathBuf::from(base).join("dotshell").join("dock.txt");
    if let Ok(s) = std::fs::read_to_string(&f) {
        return s.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.to_lowercase()).collect();
    }
    let la = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let ad = std::env::var("APPDATA").unwrap_or_default();
    let cands = [
        "C:\\Windows\\explorer.exe".to_string(),
        "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe".into(),
        "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe".into(),
        format!("{la}\\Programs\\Microsoft VS Code\\Code.exe"),
        format!("{ad}\\Spotify\\Spotify.exe"),
    ];
    let found: Vec<String> = cands.into_iter().filter(|p| std::path::Path::new(p).exists()).collect();
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let _ = std::fs::write(&f, format!("# dotshell dock: one program path per line, in order\n{}\n", found.join("\n")));
    found.into_iter().map(|p| p.to_lowercase()).collect()
}

pub fn save_pins(pins: &[String]) {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    let f = std::path::PathBuf::from(base).join("dotshell").join("dock.txt");
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let _ = std::fs::write(&f, format!("# dotshell dock: one program path per line, in order\n{}\n", pins.join("\n")));
}

pub fn launch(path: &str) {
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL); }
}

/// Bring a window forward (restoring it if minimised).
pub fn activate(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let _ = SetForegroundWindow(h);
    }
}
