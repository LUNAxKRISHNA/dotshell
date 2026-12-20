//! Bottom-right status pill (Wi-Fi · sound · battery, plain line icons) and the control centre
//! that opens above it: Wi-Fi / Bluetooth / Settings / Lock tiles, volume and brightness dot
//! sliders, battery line. Everything redraws only on events (radio, network, power, volume).

use crate::status;
use crate::{alpha, c, glass, RED, WHITE};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::core::*;
use windows::Devices::Radios::RadioKind;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Power::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const PH: f32 = 34.0;   // pill height
const MARGIN: f32 = 10.0;
const CW: f32 = 300.0;  // control centre width
const P: f32 = 14.0;
const TILE_H: f32 = 58.0;
const SL_H: f32 = 40.0;
const CH: f32 = P + TILE_H * 2.0 + 8.0 + 12.0 + SL_H * 2.0 + 6.0 + 34.0 + P;
const DIM: D2D1_COLOR_F = c(0.6, 0.6, 0.6, 1.0);
const FAINT: D2D1_COLOR_F = c(1.0, 1.0, 1.0, 0.13);

static BRIGHT: AtomicU32 = AtomicU32::new(u32::MAX);
/// Latest display brightness (percent) seen by the notch.
pub fn note_brightness(pc: u32) { BRIGHT.store(pc, Ordering::Relaxed); refresh(); }

#[derive(Clone, Copy, PartialEq)]
enum Hit { Wifi, Bt, Settings, Lock, Vol, Bright, Mute, Battery }

struct Win { hwnd: HWND, rt: Option<ID2D1HwndRenderTarget> }

struct Pill {
    d2d: ID2D1Factory,
    icons: IDWriteTextFormat,
    icons_big: IDWriteTextFormat,
    text: IDWriteTextFormat,
    bold: IDWriteTextFormat,
    small: IDWriteTextFormat,
    pill: Win,
    cc: Win,
    open: bool,
    fs: bool,
    hits: Vec<(D2D_RECT_F, Hit)>,
    drag: Option<Hit>,
    hover: Option<Hit>,
    dpi: f32,
}

thread_local! { static PILL: RefCell<Option<Pill>> = const { RefCell::new(None) }; }
fn with<R>(f: impl FnOnce(&mut Pill) -> R) -> Option<R> { PILL.with(|p| p.borrow_mut().as_mut().map(f)) }

pub unsafe fn create(hinst: HINSTANCE, d2d: ID2D1Factory, dw: &IDWriteFactory) -> Result<()> {
    type Proc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
    for (name, p) in [(w!("dotshell.pill"), pill_proc as Proc), (w!("dotshell.cc"), cc_proc as Proc)] {
        let wc = WNDCLASSW { lpfnWndProc: Some(p), hInstance: hinst, lpszClassName: name, hCursor: LoadCursorW(None, IDC_HAND)?, ..Default::default() };
        RegisterClassW(&wc);
    }
    let font = |fam: PCWSTR, size: f32, weight, center: bool| -> Result<IDWriteTextFormat> {
        let f = dw.CreateTextFormat(fam, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
        if center { f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?; }
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        Ok(f)
    };
    let ic = |size| font(w!("Segoe Fluent Icons"), size, DWRITE_FONT_WEIGHT_NORMAL, true).or_else(|_| font(w!("Segoe MDL2 Assets"), size, DWRITE_FONT_WEIGHT_NORMAL, true));
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    let pill = CreateWindowExW(ex | WS_EX_NOACTIVATE, w!("dotshell.pill"), w!("dotshell pill"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None)?;
    let cc = CreateWindowExW(ex, w!("dotshell.cc"), w!("dotshell control centre"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None)?;
    glass(pill);
    glass(cc);
    let (icons, icons_big) = (ic(15.0)?, ic(18.0)?);
    let text = font(w!("Segoe UI Variable Text"), 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?;
    let bold = font(w!("Segoe UI Variable Text"), 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?;
    let small = font(w!("Segoe UI Variable Text"), 10.5, DWRITE_FONT_WEIGHT_NORMAL, false)?;
    PILL.with(|p| *p.borrow_mut() = Some(Pill {
        d2d, icons, icons_big, text, bold, small,
        pill: Win { hwnd: pill, rt: None }, cc: Win { hwnd: cc, rt: None },
        open: false, fs: false, hits: vec![], drag: None, hover: None, dpi: 96.0,
    }));
    place();
    let _ = ShowWindow(pill, SW_SHOWNOACTIVATE);
    status::start(pill);
    Ok(())
}

pub fn is_open() -> bool { with(|p| p.open).unwrap_or(false) }

/// Something changed (volume, brightness, power): redraw what's on screen.
pub fn refresh() {
    with(|p| unsafe {
        let _ = InvalidateRect(p.pill.hwnd, None, false);
        if p.open { let _ = InvalidateRect(p.cc.hwnd, None, false); }
    });
}

pub unsafe fn fullscreen(on: bool) {
    let Some((pill, open)) = with(|p| { p.fs = on; (p.pill.hwnd, p.open) }) else { return };
    if on && open { set_open(false); }
    let _ = ShowWindow(pill, if on { SW_HIDE } else { SW_SHOWNOACTIVATE });
}

fn pill_w() -> f32 { 118.0 }

unsafe fn place() {
    let Some((pill, cc)) = with(|p| (p.pill.hwnd, p.cc.hwnd)) else { return };
    let dpi = GetDpiForWindow(pill).max(96) as f32;
    with(|p| p.dpi = dpi);
    let s = dpi / 96.0;
    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let (w, h, m) = ((pill_w() * s).round() as i32, (PH * s).round() as i32, (MARGIN * s).round() as i32);
    let _ = SetWindowPos(pill, HWND_TOPMOST, sw - w - m, sh - h - m, w, h, SWP_NOACTIVATE);
    let (cw, ch) = ((CW * s).round() as i32, (CH * s).round() as i32);
    let _ = SetWindowPos(cc, HWND_TOPMOST, sw - cw - m, sh - h - m - ch - (8.0 * s) as i32, cw, ch, SWP_NOACTIVATE);
}

unsafe fn set_open(open: bool) {
    let Some((cc, was)) = with(|p| (p.cc.hwnd, std::mem::replace(&mut p.open, open))) else { return };
    if was == open { return; }
    if open {
        place();
        let _ = ShowWindow(cc, SW_SHOW);
        let _ = SetForegroundWindow(cc);
    } else {
        let _ = ShowWindow(cc, SW_HIDE);
        with(|p| { p.rt_drop_cc(); p.drag = None; });
    }
    refresh();
}

impl Pill {
    fn rt_drop_cc(&mut self) { self.cc.rt = None; }
}

unsafe fn rt_for(d2d: &ID2D1Factory, win: &mut Win, dpi: f32) -> Option<ID2D1HwndRenderTarget> {
    if win.rt.is_none() {
        let mut rc = RECT::default();
        let _ = GetClientRect(win.hwnd, &mut rc);
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: dpi, dpiY: dpi, ..Default::default()
        };
        let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: win.hwnd, pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
        win.rt = d2d.CreateHwndRenderTarget(&props, &hp).ok();
    }
    win.rt.clone()
}

struct Batt { pc: u32, ac: bool, secs: i64 }
fn battery() -> Option<Batt> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()?; }
    if s.BatteryLifePercent == 255 || s.BatteryFlag & 128 != 0 { return None; } // no battery
    Some(Batt { pc: s.BatteryLifePercent as u32, ac: s.ACLineStatus == 1, secs: if s.BatteryLifeTime == u32::MAX { -1 } else { s.BatteryLifeTime as i64 } })
}

fn batt_glyph(b: &Batt) -> char {
    let i = (b.pc / 10).min(10);
    let code = if b.ac { if i == 10 { 0xEA93 } else { 0xE85A + i } } else if i == 10 { 0xE83F } else { 0xE850 + i };
    char::from_u32(code).unwrap_or(' ')
}
fn vol_glyph(v: f32, muted: bool) -> char {
    char::from_u32(if muted { 0xE74F } else if v < 0.01 { 0xE992 } else if v < 0.34 { 0xE993 } else if v < 0.67 { 0xE994 } else { 0xE995 }).unwrap()
}
fn net_glyph(s: &status::Status) -> (char, bool) {
    if s.wired { return ('\u{E839}', true); }
    if !s.ssid.is_empty() { return ('\u{E701}', true); }
    ('\u{E701}', false) // dimmed when not connected
}

unsafe fn text(rt: &ID2D1HwndRenderTarget, br: &ID2D1SolidColorBrush, s: &str, f: &IDWriteTextFormat, l: f32, t: f32, w: f32, h: f32, k: D2D1_COLOR_F) {
    let u: Vec<u16> = s.encode_utf16().collect();
    br.SetColor(&k);
    rt.DrawText(&u, f, &D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}

unsafe fn paint_pill() {
    with(|p| {
        let Some(rt) = rt_for(&p.d2d, &mut p.pill, p.dpi) else { return };
        let Ok(br) = rt.CreateSolidColorBrush(&WHITE, None) else { return };
        let st = status::get();
        let (v, muted) = crate::volume();
        rt.BeginDraw();
        rt.Clear(Some(&c(0.0, 0.0, 0.0, 0.0)));
        if p.open { br.SetColor(&c(1.0, 1.0, 1.0, 0.08)); rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: 0.0, right: pill_w(), bottom: PH }, &br); }
        let (ng, on) = net_glyph(&st);
        let mut x = 12.0;
        text(&rt, &br, &ng.to_string(), &p.icons, x, 0.0, 22.0, PH, if on { WHITE } else { alpha(WHITE, 0.35) }); x += 26.0;
        text(&rt, &br, &vol_glyph(v, muted).to_string(), &p.icons, x, 0.0, 22.0, PH, if muted { RED } else { WHITE }); x += 26.0;
        if let Some(b) = battery() {
            let k = if b.pc <= 15 && !b.ac { RED } else { WHITE };
            text(&rt, &br, &batt_glyph(&b).to_string(), &p.icons, x, 0.0, 22.0, PH, k);
            text(&rt, &br, &format!("{}", b.pc), &p.text, x + 23.0, 0.0, 30.0, PH, k);
        }
        let _ = rt.EndDraw(None, None).map_err(|_| p.pill.rt = None);
    });
}

unsafe fn paint_cc() {
    with(|p| {
        let Some(rt) = rt_for(&p.d2d, &mut p.cc, p.dpi) else { return };
        let Ok(br) = rt.CreateSolidColorBrush(&WHITE, None) else { return };
        let st = status::get();
        let (v, muted) = crate::volume();
        let mut hits = vec![];
        rt.BeginDraw();
        rt.Clear(Some(&c(0.0, 0.0, 0.0, 0.0)));
        let rr = |l: f32, t: f32, w: f32, h: f32, r: f32| D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }, radiusX: r, radiusY: r };

        // tiles
        let tw = (CW - P * 2.0 - 8.0) / 2.0;
        let wifi_sub = match st.wifi { None => "Unavailable".to_string(), Some(false) => "Off".into(), Some(true) if !st.ssid.is_empty() => st.ssid.clone(), Some(true) => if st.wired { "Ethernet".into() } else { "Not connected".into() } };
        let bt_sub = match st.bt { None => "Unavailable", Some(true) => "On", Some(false) => "Off" };
        let tiles = [
            (Hit::Wifi, '\u{E701}', "Wi-Fi", wifi_sub, st.wifi == Some(true)),
            (Hit::Bt, '\u{E702}', "Bluetooth", bt_sub.to_string(), st.bt == Some(true)),
            (Hit::Settings, '\u{E713}', "Settings", "All settings".to_string(), false),
            (Hit::Lock, '\u{E72E}', "Lock", "Lock this PC".to_string(), false),
        ];
        for (i, (h, g, t, sub, on)) in tiles.iter().enumerate() {
            let (l, top) = (P + (i % 2) as f32 * (tw + 8.0), P + (i / 2) as f32 * (TILE_H + 8.0));
            let hov = p.hover == Some(*h);
            br.SetColor(&if *on { RED } else { c(1.0, 1.0, 1.0, if hov { 0.12 } else { 0.07 }) });
            rt.FillRoundedRectangle(&rr(l, top, tw, TILE_H, 14.0), &br);
            text(&rt, &br, &g.to_string(), &p.icons_big, l + 8.0, top, 32.0, TILE_H, WHITE);
            text(&rt, &br, t, &p.bold, l + 44.0, top + 10.0, tw - 50.0, 18.0, WHITE);
            text(&rt, &br, sub, &p.small, l + 44.0, top + 29.0, tw - 50.0, 16.0, if *on { c(1.0, 1.0, 1.0, 0.85) } else { DIM });
            hits.push((D2D_RECT_F { left: l, top, right: l + tw, bottom: top + TILE_H }, *h));
        }

        // sliders: volume, brightness (dot bars like the notch pop-up)
        let mut y = P + TILE_H * 2.0 + 8.0 + 12.0;
        let bright = BRIGHT.load(Ordering::Relaxed);
        let rows = [
            (Hit::Vol, vol_glyph(v, muted), if muted { 0.0 } else { v }, if muted { "MUTE".to_string() } else { format!("{:.0}%", v * 100.0) }, muted),
            (Hit::Bright, '\u{E706}', if bright == u32::MAX { 0.0 } else { bright as f32 / 100.0 }, if bright == u32::MAX { "–".to_string() } else { format!("{bright}%") }, false),
        ];
        for (h, g, val, label, red) in rows {
            br.SetColor(&c(1.0, 1.0, 1.0, 0.045));
            rt.FillRoundedRectangle(&rr(P, y, CW - P * 2.0, SL_H - 6.0, 12.0), &br);
            text(&rt, &br, &g.to_string(), &p.icons, P + 4.0, y, 30.0, SL_H - 6.0, if red { RED } else { WHITE });
            if h == Hit::Vol { hits.push((D2D_RECT_F { left: P, top: y, right: P + 36.0, bottom: y + SL_H - 6.0 }, Hit::Mute)); }
            let (bx, n) = (P + 40.0, 26usize);
            let lit = (val * n as f32).round() as usize;
            let mid = y + (SL_H - 6.0) / 2.0;
            for i in 0..n {
                let k = if i < lit { WHITE } else { FAINT };
                br.SetColor(&k);
                rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: bx + i as f32 * 7.0 + 2.0, y: mid }, radiusX: 2.0, radiusY: 2.0 }, &br);
            }
            text(&rt, &br, &label, &p.text, bx + n as f32 * 7.0 + 6.0, y, 48.0, SL_H - 6.0, if red { RED } else { WHITE });
            hits.push((D2D_RECT_F { left: bx - 4.0, top: y, right: bx + n as f32 * 7.0 + 2.0, bottom: y + SL_H - 6.0 }, h));
            y += SL_H;
        }

        // battery line
        y += 6.0;
        if let Some(b) = battery() {
            let k = if b.pc <= 15 && !b.ac { RED } else { WHITE };
            text(&rt, &br, &batt_glyph(&b).to_string(), &p.icons, P + 4.0, y, 30.0, 30.0, k);
            let rest = if b.ac { if b.pc >= 100 { "Fully charged".to_string() } else { "Charging".into() } }
                else if b.secs > 0 { format!("{}h {:02}m left", b.secs / 3600, b.secs % 3600 / 60) } else { "On battery".into() };
            text(&rt, &br, &format!("{}%", b.pc), &p.bold, P + 40.0, y, 50.0, 30.0, k);
            text(&rt, &br, &rest, &p.small, P + 84.0, y, 150.0, 30.0, DIM);
        } else {
            text(&rt, &br, "Plugged in", &p.small, P + 8.0, y, 150.0, 30.0, DIM);
        }
        text(&rt, &br, "Power ›", &p.small, CW - P - 60.0, y, 60.0, 30.0, DIM);
        hits.push((D2D_RECT_F { left: CW - P - 70.0, top: y, right: CW - P, bottom: y + 30.0 }, Hit::Battery));

        let _ = rt.EndDraw(None, None).map_err(|_| p.cc.rt = None);
        p.hits = hits;
    });
}

unsafe fn hit_at(lp: LPARAM) -> Option<(Hit, f32)> {
    with(|p| {
        let s = p.dpi / 96.0;
        let (x, y) = ((lp.0 & 0xffff) as i16 as f32 / s, ((lp.0 >> 16) & 0xffff) as i16 as f32 / s);
        p.hits.iter().find(|(r, _)| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom).map(|(r, h)| (*h, ((x - r.left - 4.0) / (r.right - r.left - 6.0)).clamp(0.0, 1.0)))
    }).flatten()
}

unsafe fn slider_x(lp: LPARAM, h: Hit) -> f32 {
    with(|p| {
        let s = p.dpi / 96.0;
        let x = (lp.0 & 0xffff) as i16 as f32 / s;
        p.hits.iter().find(|(_, k)| *k == h).map(|(r, _)| ((x - r.left - 4.0) / (r.right - r.left - 6.0)).clamp(0.0, 1.0)).unwrap_or(0.0)
    }).unwrap_or(0.0)
}

fn set_slider(h: Hit, f: f32) {
    match h {
        Hit::Vol => crate::set_volume(f),
        Hit::Bright => {
            let pc = (f * 100.0).round() as u32;
            if BRIGHT.swap(pc, Ordering::Relaxed) != pc { status::set_brightness(pc); }
        }
        _ => {}
    }
    refresh();
}

fn open_uri(u: PCWSTR) { unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), u, None, None, SW_SHOWNORMAL); } }

unsafe extern "system" fn pill_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => { let mut ps = PAINTSTRUCT::default(); BeginPaint(hwnd, &mut ps); paint_pill(); let _ = EndPaint(hwnd, &ps); LRESULT(0) }
        WM_LBUTTONUP => { let o = is_open(); set_open(!o); LRESULT(0) }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        status::WM_STATUS => { refresh(); LRESULT(0) }
        WM_POWERBROADCAST => { if wp.0 as u32 == PBT_APMPOWERSTATUSCHANGE { refresh(); } LRESULT(1) }
        WM_DPICHANGED | WM_DISPLAYCHANGE => { with(|p| { p.pill.rt = None; p.cc.rt = None; }); place(); refresh(); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn cc_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => { let mut ps = PAINTSTRUCT::default(); BeginPaint(hwnd, &mut ps); paint_cc(); let _ = EndPaint(hwnd, &ps); LRESULT(0) }
        WM_LBUTTONDOWN => {
            if let Some((h @ (Hit::Vol | Hit::Bright), f)) = hit_at(lp) { with(|p| p.drag = Some(h)); SetCapture(hwnd); set_slider(h, f); }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Some(h) = with(|p| p.drag).flatten() { set_slider(h, slider_x(lp, h)); return LRESULT(0); }
            let h = hit_at(lp).map(|x| x.0);
            if with(|p| std::mem::replace(&mut p.hover, h) != h).unwrap_or(false) { refresh(); }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if with(|p| p.drag.take()).flatten().is_some() { let _ = ReleaseCapture(); return LRESULT(0); }
            match hit_at(lp).map(|x| x.0) {
                Some(Hit::Wifi) => status::toggle(RadioKind::WiFi),
                Some(Hit::Bt) => status::toggle(RadioKind::Bluetooth),
                Some(Hit::Mute) => crate::toggle_mute(),
                Some(Hit::Settings) => { set_open(false); open_uri(w!("ms-settings:")); }
                Some(Hit::Battery) => { set_open(false); open_uri(w!("ms-settings:batterysaver")); }
                Some(Hit::Lock) => { set_open(false); let _ = windows::Win32::System::Shutdown::LockWorkStation(); }
                _ => {}
            }
            refresh();
            LRESULT(0)
        }
        WM_ACTIVATE => { if (wp.0 & 0xffff) as u32 == WA_INACTIVE && with(|p| p.drag.is_none()).unwrap_or(true) { set_open(false); } LRESULT(0) }
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => { set_open(false); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
