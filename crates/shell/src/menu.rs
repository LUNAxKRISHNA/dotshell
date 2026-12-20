//! Context menu in dotshell's style: dark acrylic glass, rounded corners, white text,
//! soft hover highlight, destructive items in red. Runs its own small modal loop and
//! returns the chosen id (0 = dismissed), like TrackPopupMenu with TPM_RETURNCMD.

use crate::{alpha, c, glass, RED, WHITE};
use std::cell::RefCell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[allow(dead_code)]
pub enum Item<'a> { Cmd(usize, &'a str), Danger(usize, &'a str), Sep }

const W: f32 = 196.0;
const PAD: f32 = 6.0;
const ROW: f32 = 32.0;
const SEP: f32 = 9.0;

struct St { rows: Vec<(f32, f32, usize, String, bool)>, hover: Option<usize>, pick: usize, done: bool, dpi: f32,
            rt: Option<ID2D1HwndRenderTarget>, d2d: ID2D1Factory, tf: IDWriteTextFormat }

thread_local! { static ST: RefCell<Option<St>> = const { RefCell::new(None) }; }
fn with<R>(f: impl FnOnce(&mut St) -> R) -> Option<R> { ST.with(|s| s.borrow_mut().as_mut().map(f)) }

/// Show the menu centred on `cx`, its bottom edge at `bottom` (screen pixels).
pub unsafe fn popup(items: &[Item], cx: i32, bottom: i32) -> usize {
    let Ok(hinst) = GetModuleHandleW(None) else { return 0 };
    let class = w!("dotshell.menu");
    let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
    RegisterClassW(&wc); // fails harmlessly after the first time
    let (Ok(d2d), Ok(dw)) = (D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None), DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED)) else { return 0 };
    let Ok(tf) = dw.CreateTextFormat(w!("Segoe UI Variable Text"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 12.5, w!("en-us")) else { return 0 };
    let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

    let mut rows = vec![];
    let mut y = PAD;
    for it in items {
        match it {
            Item::Cmd(id, t) => { rows.push((y, ROW, *id, t.to_string(), false)); y += ROW; }
            Item::Danger(id, t) => { rows.push((y, ROW, *id, t.to_string(), true)); y += ROW; }
            Item::Sep => { rows.push((y, SEP, 0, String::new(), false)); y += SEP; }
        }
    }
    let h = y + PAD;
    let Ok(hwnd) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class, w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None) else { return 0 };
    let dpi = GetDpiForWindow(hwnd).max(96) as f32;
    let s = dpi / 96.0;
    let (pw, ph) = ((W * s).round() as i32, (h * s).round() as i32);
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let x = (cx - pw / 2).clamp(8, sw - pw - 8);
    ST.with(|st| *st.borrow_mut() = Some(St { rows, hover: None, pick: 0, done: false, dpi, rt: None, d2d, tf }));
    glass(hwnd);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, bottom - ph, pw, ph, SWP_SHOWWINDOW);
    let _ = SetForegroundWindow(hwnd);

    let mut msg = MSG::default();
    while !with(|s| s.done).unwrap_or(true) && GetMessageW(&mut msg, None, 0, 0).into() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    let pick = with(|s| s.pick).unwrap_or(0);
    let _ = DestroyWindow(hwnd);
    ST.with(|st| *st.borrow_mut() = None);
    pick
}

unsafe fn row_at(lp: LPARAM) -> Option<usize> {
    let s = with(|s| s.dpi / 96.0)?;
    let y = ((lp.0 >> 16) & 0xffff) as i16 as f32 / s;
    with(|st| st.rows.iter().position(|r| r.2 != 0 && y >= r.0 && y < r.0 + r.1)).flatten()
}

unsafe fn paint(hwnd: HWND) {
    with(|st| {
        if st.rt.is_none() {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: st.dpi, dpiY: st.dpi, ..Default::default()
            };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            st.rt = st.d2d.CreateHwndRenderTarget(&props, &hp).ok();
        }
        let Some(rt) = &st.rt else { return };
        let Ok(br) = rt.CreateSolidColorBrush(&WHITE, None) else { return };
        rt.BeginDraw();
        rt.Clear(Some(&c(0.0, 0.0, 0.0, 0.0)));
        for (i, (y, h, id, t, danger)) in st.rows.iter().enumerate() {
            if *id == 0 {
                br.SetColor(&c(1.0, 1.0, 1.0, 0.1));
                rt.FillRectangle(&D2D_RECT_F { left: 14.0, top: y + h / 2.0 - 0.5, right: W - 14.0, bottom: y + h / 2.0 + 0.5 }, &br);
                continue;
            }
            if st.hover == Some(i) {
                br.SetColor(&if *danger { alpha(RED, 0.18) } else { c(1.0, 1.0, 1.0, 0.1) });
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: PAD, top: *y, right: W - PAD, bottom: y + h }, radiusX: 8.0, radiusY: 8.0 }, &br);
            }
            br.SetColor(&if *danger { RED } else { WHITE });
            let u: Vec<u16> = t.encode_utf16().collect();
            rt.DrawText(&u, &st.tf, &D2D_RECT_F { left: PAD + 12.0, top: *y, right: W - PAD, bottom: y + h }, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        if rt.EndDraw(None, None).is_err() { st.rt = None; }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => { let mut ps = PAINTSTRUCT::default(); BeginPaint(hwnd, &mut ps); paint(hwnd); let _ = EndPaint(hwnd, &ps); LRESULT(0) }
        WM_MOUSEMOVE => {
            let r = row_at(lp);
            if with(|s| std::mem::replace(&mut s.hover, r) != r).unwrap_or(false) { let _ = InvalidateRect(hwnd, None, false); }
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
            LRESULT(0)
        }
        0x02A3 /* WM_MOUSELEAVE */ => { with(|s| s.hover = None); let _ = InvalidateRect(hwnd, None, false); LRESULT(0) }
        WM_LBUTTONUP => {
            if let Some(i) = row_at(lp) { with(|s| { s.pick = s.rows[i].2; s.done = true; }); }
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => { with(|s| s.done = true); LRESULT(0) }
        WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => { with(|s| s.done = true); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
