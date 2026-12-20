//! Desktop clock widget: a glass card that sits on the desktop (bottom of the z-order, under
//! every window). Big dot clock, seconds in red above AM/PM, the date below, and a row of
//! 60 small dots that fills through the minute. Drag it anywhere; the spot is remembered.
//! Right-click resets it to the top-left corner. Idle cost: one wake-up per second.

use crate::dotfont;
use crate::{alpha, c, glass, RED, WHITE};
use std::cell::RefCell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const DOT: f32 = 5.0;
const GAP: f32 = 2.4;
const P: f32 = 22.0;
const SIDE_GAP: f32 = 12.0;
const SIDE_W: f32 = 26.0;
const DATE_H: f32 = 22.0;
const ROW_H: f32 = 10.0;
const MARGIN: f32 = 40.0;
const DIM: D2D1_COLOR_F = c(0.6, 0.6, 0.6, 1.0);
const FAINT: D2D1_COLOR_F = c(1.0, 1.0, 1.0, 0.13);
const T_TICK: usize = 1;

struct Clock {
    d2d: ID2D1Factory,
    hwnd: HWND,
    rt: Option<ID2D1HwndRenderTarget>,
    sec: IDWriteTextFormat,
    ap: IDWriteTextFormat,
    date: IDWriteTextFormat,
    dpi: f32,
}

thread_local! { static CLOCK: RefCell<Option<Clock>> = const { RefCell::new(None) }; }
fn with<R>(f: impl FnOnce(&mut Clock) -> R) -> Option<R> { CLOCK.with(|p| p.borrow_mut().as_mut().map(f)) }

/// Card size in DIPs. "88:88" keeps the width steady as the digits change.
fn size() -> (f32, f32) {
    let (tw, th) = dotfont::size("88:88", DOT, GAP);
    (P * 2.0 + tw + SIDE_GAP + SIDE_W, P + th + 12.0 + DATE_H + 8.0 + ROW_H + P - 4.0)
}

pub unsafe fn create(hinst: HINSTANCE, d2d: ID2D1Factory, dw: &IDWriteFactory) -> Result<()> {
    let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hinst, lpszClassName: w!("dotshell.clock"), hCursor: LoadCursorW(None, IDC_SIZEALL)?, ..Default::default() };
    RegisterClassW(&wc);
    let font = |size: f32, weight| -> Result<IDWriteTextFormat> {
        let f = dw.CreateTextFormat(w!("Segoe UI Variable Text"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        Ok(f)
    };
    let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("dotshell.clock"), w!("dotshell clock"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None)?;
    glass(hwnd);
    let (sec, ap, date) = (font(17.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?, font(14.0, DWRITE_FONT_WEIGHT_NORMAL)?, font(15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?);
    CLOCK.with(|p| *p.borrow_mut() = Some(Clock {
        d2d, hwnd, rt: None, sec, ap, date,
        dpi: 96.0,
    }));
    place(load_pos());
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    arm(hwnd);
    Ok(())
}

/// Fire just after the next whole second.
unsafe fn arm(hwnd: HWND) {
    let t = GetLocalTime();
    SetTimer(hwnd, T_TICK, 1000 - t.wMilliseconds as u32 + 5, None);
}

/// Size the card and put its top-left at `pos` (physical pixels), kept on screen, at the bottom.
unsafe fn place(pos: Option<(i32, i32)>) {
    let Some(hwnd) = with(|k| k.hwnd) else { return };
    let dpi = GetDpiForWindow(hwnd).max(96) as f32;
    with(|k| k.dpi = dpi);
    let s = dpi / 96.0;
    let (w, h) = size();
    let (w, h) = ((w * s).round() as i32, (h * s).round() as i32);
    let m = (MARGIN * s).round() as i32;
    let (x, y) = pos.unwrap_or((m, m));
    let (vx, vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
    let (vw, vh) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
    let x = x.clamp(vx, (vx + vw - w).max(vx));
    let y = y.clamp(vy, (vy + vh - h).max(vy));
    let _ = SetWindowPos(hwnd, HWND_BOTTOM, x, y, w, h, SWP_NOACTIVATE);
}

// ---- remembered position: HKCU\Software\dotshell\ClockX / ClockY ----
const KEY: PCWSTR = w!("Software\\dotshell");

unsafe fn load_pos() -> Option<(i32, i32)> {
    let get = |name: PCWSTR| -> Option<i32> {
        let mut v = 0u32;
        let mut n = 4u32;
        RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)).ok().ok()?;
        Some(v as i32)
    };
    Some((get(w!("ClockX"))?, get(w!("ClockY"))?))
}

unsafe fn save_pos(hwnd: HWND) {
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() { return; }
    let mut key = HKEY::default();
    if RegCreateKeyW(HKEY_CURRENT_USER, KEY, &mut key).is_err() { return; }
    for (name, v) in [(w!("ClockX"), r.left), (w!("ClockY"), r.top)] {
        let b = (v as u32).to_le_bytes();
        let _ = RegSetValueExW(key, name, 0, REG_DWORD, Some(&b));
    }
    let _ = RegCloseKey(key);
}

unsafe fn forget_pos() {
    if let Ok(()) = RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, w!("ClockX")).ok() { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, w!("ClockY")); }
}

unsafe fn paint() {
    with(|k| {
        if k.rt.is_none() {
            let mut rc = RECT::default();
            let _ = GetClientRect(k.hwnd, &mut rc);
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                // Software drawing, like the rest of dotshell: keeps the GPU driver (~25 MB) out.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: k.dpi, dpiY: k.dpi, ..Default::default()
            };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: k.hwnd, pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            k.rt = k.d2d.CreateHwndRenderTarget(&props, &hp).ok();
        }
        let Some(rt) = k.rt.clone() else { return };
        let Ok(br) = rt.CreateSolidColorBrush(&WHITE, None) else { return };
        let dot = |x: f32, y: f32, r: f32, col: D2D1_COLOR_F| {
            br.SetColor(&col);
            rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x, y }, radiusX: r, radiusY: r }, &br);
        };
        let text = |s: &str, f: &IDWriteTextFormat, l: f32, t: f32, w: f32, h: f32, col: D2D1_COLOR_F| {
            br.SetColor(&col);
            let u: Vec<u16> = s.encode_utf16().collect();
            rt.DrawText(&u, f, &D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        };

        let t = GetLocalTime();
        let h12 = match t.wHour % 12 { 0 => 12, h => h };
        let hm = format!("{:02}:{:02}", h12, t.wMinute);
        const WD: [&str; 7] = ["SUNDAY", "MONDAY", "TUESDAY", "WEDNESDAY", "THURSDAY", "FRIDAY", "SATURDAY"];
        const MO: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

        rt.BeginDraw();
        rt.Clear(Some(&c(0.0, 0.0, 0.0, 0.0)));

        // time, with unlit dots of "88:88" behind it like an LED panel
        let (fw, th) = dotfont::size("88:88", DOT, GAP);
        dotfont::layout("88:88", DOT, GAP, |cx, cy| dot(P + cx, P + cy, DOT / 2.0, FAINT));
        let tw = dotfont::size(&hm, DOT, GAP).0;
        let x0 = P + fw - tw;
        dotfont::layout(&hm, DOT, GAP, |cx, cy| dot(x0 + cx, P + cy, DOT / 2.0, WHITE));

        // seconds in red above AM/PM
        let sx = P + fw + SIDE_GAP;
        text(&format!("{:02}", t.wSecond), &k.sec, sx, P - 3.0, 40.0, 22.0, RED);
        text(if t.wHour < 12 { "AM" } else { "PM" }, &k.ap, sx, P + th - 18.0, 40.0, 20.0, DIM);

        // date
        let dy = P + th + 12.0;
        let date = format!("{} · {} {}, {}", WD[t.wDayOfWeek as usize], MO[t.wMonth as usize - 1], t.wDay, t.wYear);
        text(&date, &k.date, P, dy, 400.0, DATE_H, alpha(WHITE, 0.85));

        // 60 dots filling through the minute, every fifth slightly larger
        let ry = dy + DATE_H + 8.0 + ROW_H / 2.0;
        let span = size().0 - P * 2.0;
        let step = span / 59.0;
        for i in 0..60u16 {
            let r = if i % 5 == 0 { 2.0 } else { 1.3 };
            let col = if i < t.wSecond { alpha(WHITE, 0.8) } else if i == t.wSecond { RED } else { FAINT };
            dot(P + i as f32 * step, ry, r, col);
        }

        if rt.EndDraw(None, None).is_err() { k.rt = None; }
    });
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => { let mut ps = PAINTSTRUCT::default(); BeginPaint(hwnd, &mut ps); paint(); let _ = EndPaint(hwnd, &ps); LRESULT(0) }
        WM_TIMER if wp.0 == T_TICK => { arm(hwnd); let _ = InvalidateRect(hwnd, None, false); LRESULT(0) }
        // the whole card is a drag handle
        WM_NCHITTEST => LRESULT(HTCAPTION as isize),
        WM_EXITSIZEMOVE => { save_pos(hwnd); LRESULT(0) }
        WM_NCRBUTTONUP => { forget_pos(); place(None); LRESULT(0) }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // stay under every other window
        WM_WINDOWPOSCHANGING => {
            let p = &mut *(lp.0 as *mut WINDOWPOS);
            p.hwndInsertAfter = HWND_BOTTOM;
            p.flags &= !SWP_NOZORDER;
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            with(|k| k.rt = None);
            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            place(Some((r.left, r.top)));
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_SIZE => { with(|k| k.rt = None); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
