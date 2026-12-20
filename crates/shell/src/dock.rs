//! The dock: pinned apps, then other running apps. Real icons from the shell,
//! a red dot under running apps (a short red bar under the active one), click to launch /
//! switch / minimise, hover for live window previews. Updates only on window events.

use crate::backdrop::Backdrop;
use crate::{alpha, apps, c, glass, taskbar, Gfx, WHITE};
use std::cell::RefCell;
use std::time::Instant;
use std::collections::HashMap;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// layout in DIPs
const ICON: f32 = 32.0;
const SLOT: f32 = 48.0;
const PADX: f32 = 8.0;
const TOP: f32 = 7.0;
const H: f32 = 50.0;
const ROUND: f32 = 20.0; // corner radius
const SLIDE_MS: f32 = 220.0;
const WM_SLIDE: u32 = WM_APP + 20;
const MARGIN: f32 = 8.0; // gap between dock and the screen bottom
// preview popup
const TH_W: f32 = 200.0;
const TH_H: f32 = 120.0;
const PV_PAD: f32 = 10.0;
const PV_TITLE: f32 = 22.0;

const T_REFRESH: usize = 1;
const T_HOVER: usize = 2;
const T_LEAVE: usize = 3;
const WM_APPBAR: u32 = WM_APP + 1;

struct Group { path: String, pinned: bool, wins: Vec<HWND> }

struct Preview { group: String, items: Vec<(HWND, isize, String)>, gfx: Option<Gfx> }

struct Dock {
    hwnd: HWND,
    pv_hwnd: HWND,
    d2d: ID2D1Factory,
    title_fmt: IDWriteTextFormat,
    gfx: Option<Layer>,
    bg: Backdrop,
    bitmaps: HashMap<String, ID2D1Bitmap>,
    pixels: HashMap<String, Option<(u32, u32, Vec<u8>)>>,
    pins: Vec<String>,
    groups: Vec<Group>,
    extra_order: Vec<String>,
    fg: HWND,
    hover: Option<usize>, // 0 = Start, i + 1 = groups[i]
    dpi: f32,
    preview: Option<Preview>,
    edge: HWND,      // invisible 2 px strip at the screen bottom: touching it reveals the dock
    shown: f32,      // 0 = slid away, 1 = visible
    show_target: f32,
    home: bool,      // the desktop is what you're looking at
    fs: bool,        // a full-screen app is in front
    sliding: bool,
    last: Instant,
    press: Option<(usize, f32)>, // slot and x where the left button went down
    dragging: bool,
}

/// Icons are drawn into a 32-bit bitmap and handed to Windows as a per-pixel-alpha layer,
/// so the rounded glass window below shows through everywhere we don't draw.
struct Layer { rt: ID2D1DCRenderTarget, br: ID2D1SolidColorBrush, dc: HDC, bmp: HBITMAP, w: i32, h: i32 }

impl Drop for Layer {
    fn drop(&mut self) { unsafe { let _ = DeleteDC(self.dc); let _ = DeleteObject(self.bmp); } }
}

unsafe fn make_layer(d2d: &ID2D1Factory, w: i32, h: i32, dpi: f32) -> Option<Layer> {
    let dc = CreateCompatibleDC(None);
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    SelectObject(dc, bmp);
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: dpi, dpiY: dpi,
        ..Default::default()
    };
    let rt = d2d.CreateDCRenderTarget(&props).ok()?;
    rt.BindDC(dc, &RECT { left: 0, top: 0, right: w, bottom: h }).ok()?;
    let br = rt.CreateSolidColorBrush(&WHITE, None).ok()?;
    Some(Layer { rt, br, dc, bmp, w, h })
}

thread_local! { static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) }; }
fn with<R>(f: impl FnOnce(&mut Dock) -> R) -> Option<R> { DOCK.with(|d| d.borrow_mut().as_mut().map(f)) }

pub unsafe fn create(hinst: HINSTANCE, d2d: ID2D1Factory, dw: &IDWriteFactory) -> Result<()> {
    type Proc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
    for (name, proc_) in [(w!("dotshell.dock"), Some(dock_proc as Proc)), (w!("dotshell.preview"), Some(pv_proc as Proc)), (w!("dotshell.edge"), Some(edge_proc as Proc))] {
        let wc = WNDCLASSW { lpfnWndProc: proc_, hInstance: hinst, lpszClassName: name, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&wc);
    }
    let title_fmt = dw.CreateTextFormat(w!("Segoe UI Variable Text"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 11.5, w!("en-us"))?;
    title_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
    let sign = dw.CreateEllipsisTrimmingSign(&title_fmt)?;
    title_fmt.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &sign)?;

    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let bg = Backdrop::new(hinst, 105)?;
    // Owned by the glass window, so it always sits just above it.
    let hwnd = CreateWindowExW(ex | WS_EX_LAYERED, w!("dotshell.dock"), w!("dotshell dock"), WS_POPUP, 0, 0, 10, 10, bg.hwnd, None, hinst, None)?;
    let pv_hwnd = CreateWindowExW(ex, w!("dotshell.preview"), w!("dotshell preview"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None)?;
    let edge = CreateWindowExW(ex | WS_EX_LAYERED, w!("dotshell.edge"), w!("dotshell edge"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None)?;
    // Alpha 1 of 255: invisible, but still receives the mouse.
    let _ = SetLayeredWindowAttributes(edge, COLORREF(0), 1, LWA_ALPHA);
    glass(pv_hwnd);
    DOCK.with(|d| *d.borrow_mut() = Some(Dock {
        hwnd, pv_hwnd, d2d, title_fmt, gfx: None, bg, bitmaps: HashMap::new(), pixels: HashMap::new(),
        pins: apps::pins(), groups: vec![], extra_order: vec![], fg: HWND::default(), hover: None, dpi: 96.0, preview: None,
        edge, shown: 1.0, show_target: 1.0, home: true, fs: false, sliding: false, last: Instant::now(), press: None, dragging: false,
    }));

    taskbar::hide();
    appbar(hwnd, true);
    refresh();
    show(true);

    // Window events, delivered through this thread's message loop. No polling.
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_event), 0, 0, flags);
    SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, None, Some(on_event), 0, 0, flags);
    SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(on_event), 0, 0, flags);
    SetWinEventHook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(on_event), 0, 0, flags);
    Ok(())
}

pub unsafe fn destroy() {
    if let Some(h) = with(|d| d.hwnd) { appbar(h, false); }
    taskbar::restore();
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != 0 || h.is_invalid() { return; }
    if ev == EVENT_OBJECT_SHOW && taskbar::is_tray(h) { taskbar::rehide(h); return; }
    // Coalesce bursts of events into one refresh.
    if let Some(dh) = with(|d| d.hwnd) { SetTimer(dh, T_REFRESH, 60, None); }
}

/// Hide the dock and the notch while a full-screen app is in front; bring them back after.
unsafe fn fullscreen(hwnd: HWND, on: bool) {
    hide_preview();
    let notch = FindWindowW(w!("dotshell.notch"), None).unwrap_or_default();
    if !notch.is_invalid() {
        let _ = SendMessageW(notch, crate::WM_FULLSCREEN, WPARAM(on as usize), LPARAM(0));
    }
    with(|d| d.fs = on);
    let _ = hwnd;
    show(!on);
    update_visibility();
}

/// Show or hide the glass and the icon layer together.
unsafe fn show(on: bool) {
    let Some((a, b)) = with(|d| (d.bg.hwnd, d.hwnd)) else { return };
    let cmd = if on { SW_SHOWNOACTIVATE } else { SW_HIDE };
    let _ = ShowWindow(a, cmd);
    let _ = ShowWindow(b, cmd);
}

/// The desktop counts as "home" when it is in front, or when every app window is minimised.
unsafe fn is_home(fg: HWND, wins: &[(HWND, String)]) -> bool {
    let mut buf = [0u16; 32];
    let n = GetClassNameW(fg, &mut buf) as usize;
    let cls = String::from_utf16_lossy(&buf[..n]);
    matches!(cls.as_str(), "Progman" | "WorkerW") || wins.iter().all(|(h, _)| IsIconic(*h).as_bool())
}

/// Visible on the desktop or while the mouse is on it; slid away otherwise.
unsafe fn update_visibility() {
    let Some((hwnd, edge, home, fs)) = with(|d| (d.hwnd, d.edge, d.home, d.fs)) else { return };
    let want = !fs && (home || cursor_inside());
    let target = if want { 1.0 } else { 0.0 };
    // The reveal strip is only needed while the dock can be hidden.
    if fs || home {
        let _ = ShowWindow(edge, SW_HIDE);
    } else {
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let _ = SetWindowPos(edge, HWND_TOPMOST, 0, sh - 2, sw, 2, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    if !want { hide_preview(); }
    let start = with(|d| {
        if d.show_target == target { return false; }
        d.show_target = target;
        let s = !d.sliding; d.sliding = true; if s { d.last = Instant::now(); } s
    }).unwrap_or(false);
    if start { let _ = PostMessageW(hwnd, WM_SLIDE, WPARAM(0), LPARAM(0)); }
}

unsafe fn slide_step(hwnd: HWND) {
    let done = with(|d| {
        let now = Instant::now();
        let dt = now.duration_since(d.last).as_secs_f32() * 1000.0 / SLIDE_MS;
        d.last = now;
        d.shown = if d.show_target > d.shown { (d.shown + dt).min(1.0) } else { (d.shown - dt).max(0.0) };
        let done = d.shown == d.show_target;
        if done { d.sliding = false; }
        done
    }).unwrap_or(true);
    place(hwnd);
    let _ = DwmFlush();
    if !done { let _ = PostMessageW(hwnd, WM_SLIDE, WPARAM(0), LPARAM(0)); }
}

/// Register as an app bar (without reserving space) so Windows tells us about full-screen apps.
unsafe fn appbar(hwnd: HWND, on: bool) {
    let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, uCallbackMessage: WM_APPBAR, ..Default::default() };
    if !on { SHAppBarMessage(ABM_REMOVE, &mut abd); return; }
    SHAppBarMessage(ABM_NEW, &mut abd);
}

/// Rebuild the app groups from the current windows.
unsafe fn refresh() {
    let wins = apps::windows();
    let fg = GetForegroundWindow();
    let hwnd = with(|d| {
        let mut groups: Vec<Group> = d.pins.iter().map(|p| Group { path: p.clone(), pinned: true, wins: vec![] }).collect();
        for (h, p) in &wins {
            if let Some(g) = groups.iter_mut().find(|g| &g.path == p) { g.wins.push(*h); continue; }
            if !d.extra_order.contains(p) { d.extra_order.push(p.clone()); }
        }
        d.extra_order.retain(|p| wins.iter().any(|(_, q)| q == p));
        for p in &d.extra_order {
            groups.push(Group { path: p.clone(), pinned: false, wins: wins.iter().filter(|(_, q)| q == p).map(|(h, _)| *h).collect() });
        }
        d.groups = groups;
        d.fg = fg;
        d.home = is_home(fg, &wins);
        d.hwnd
    });
    if let Some(h) = hwnd { place(h); paint(); }
    update_visibility();
}

// Slot i + 1 = groups[i]; there is no Start slot (Windows' own Start is used).
fn dock_w(n: usize) -> f32 { PADX * 2.0 + SLOT * n.max(1) as f32 }
fn slot_x(i: usize) -> f32 { PADX + SLOT * i.saturating_sub(1) as f32 }

unsafe fn place(hwnd: HWND) {
    let dpi = GetDpiForWindow(hwnd).max(96) as f32;
    let (n, shown) = with(|d| { d.dpi = dpi; (d.groups.len(), d.shown) }).unwrap_or((0, 1.0));
    let s = dpi / 96.0;
    let w = (dock_w(n) * s).round() as i32;
    let h = (H * s).round() as i32;
    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let up = (sh - h - (MARGIN * s).round() as i32) as f32;
    let down = (sh + 4) as f32;
    let e = 1.0 - (1.0 - shown).powi(3); // ease out
    let y = (down + (up - down) * e).round() as i32;
    let mut old = RECT::default();
    let _ = GetWindowRect(hwnd, &mut old);
    let resized = old.right - old.left != w || old.bottom - old.top != h;
    let x = (sw - w) / 2;
    let Some(bg) = with(|d| d.bg.hwnd) else { return };
    // Move both windows in one go so they never drift apart while sliding.
    if let Ok(dw) = BeginDeferWindowPos(2) {
        let dw = DeferWindowPos(dw, bg, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE).unwrap_or(dw);
        let dw = DeferWindowPos(dw, hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE).unwrap_or(dw);
        let _ = EndDeferWindowPos(dw);
    }
    if resized {
        with(|d| { let _ = d.bg.set_shape(w as f32, h as f32, ROUND * s); });
        paint();
    }
}

unsafe fn make_gfx(d2d: &ID2D1Factory, hwnd: HWND, dpi: f32) -> Option<Gfx> {
    let mut rc = RECT::default();
    GetClientRect(hwnd, &mut rc).ok()?;
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: dpi, dpiY: dpi,
        ..Default::default()
    };
    let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: D2D_SIZE_U { width: (rc.right - rc.left) as u32, height: (rc.bottom - rc.top) as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
    let rt = d2d.CreateHwndRenderTarget(&props, &hp).ok()?;
    let br = rt.CreateSolidColorBrush(&WHITE, None).ok()?;
    Some(Gfx { rt, br })
}

unsafe fn paint() {
    DOCK.with(|cell| {
        let mut b = cell.borrow_mut();
        let Some(d) = b.as_mut() else { return };
        let mut wr = RECT::default();
        let _ = GetWindowRect(d.hwnd, &mut wr);
        let (ww, wh) = (wr.right - wr.left, wr.bottom - wr.top);
        if ww <= 0 || wh <= 0 { return; }
        if d.gfx.as_ref().map(|g| (g.w, g.h)) != Some((ww, wh)) { d.gfx = make_layer(&d.d2d, ww, wh, d.dpi); d.bitmaps.clear(); }
        let px = (ICON * d.dpi / 96.0).round() as i32;
        // load icons (cached per program path)
        for g in &d.groups {
            if !d.pixels.contains_key(&g.path) { d.pixels.insert(g.path.clone(), apps::icon(&g.path, px)); }
        }
        let Some(gfx) = d.gfx.as_ref() else { return };
        for g in &d.groups {
            if d.bitmaps.contains_key(&g.path) { continue; }
            if let Some(Some((w, h, buf))) = d.pixels.get(&g.path) {
                let props = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
                if let Ok(bm) = gfx.rt.CreateBitmap(D2D_SIZE_U { width: *w, height: *h }, Some(buf.as_ptr() as _), w * 4, &props) { d.bitmaps.insert(g.path.clone(), bm); }
            }
        }

        let rt = &gfx.rt;
        rt.BeginDraw();
        rt.Clear(Some(&c(0.0, 0.0, 0.0, 0.0)));
        // Nearly invisible fill over the whole dock, so clicks between icons still land here.
        let s = d.dpi / 96.0;
        gfx.br.SetColor(&c(0.0, 0.0, 0.0, 0.01));
        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: 0.0, top: 0.0, right: ww as f32 / s, bottom: wh as f32 / s }, radiusX: ROUND, radiusY: ROUND }, &gfx.br);
        let iy = TOP;
        // hover highlight
        if let Some(i) = d.hover {
            let x = slot_x(i) + (SLOT - ICON) / 2.0 - 4.0;
            let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: iy - 4.0, right: x + ICON + 8.0, bottom: iy + ICON + 4.0 }, radiusX: 11.0, radiusY: 11.0 };
            gfx.br.SetColor(&c(1.0, 1.0, 1.0, 0.09));
            rt.FillRoundedRectangle(&rr, &gfx.br);
        }
        // apps
        for (i, g) in d.groups.iter().enumerate() {
            let x = slot_x(i + 1) + (SLOT - ICON) / 2.0;
            let dest = D2D_RECT_F { left: x, top: iy, right: x + ICON, bottom: iy + ICON };
            if let Some(bm) = d.bitmaps.get(&g.path) {
                rt.DrawBitmap(bm, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            } else {
                gfx.br.SetColor(&c(1.0, 1.0, 1.0, 0.15));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: dest, radiusX: 10.0, radiusY: 10.0 }, &gfx.br);
            }
            if !g.wins.is_empty() {
                let cx = x + ICON / 2.0;
                let y = iy + ICON + 5.5;
                gfx.br.SetColor(&crate::RED);
                if g.wins.contains(&d.fg) {
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - 6.0, top: y - 1.75, right: cx + 6.0, bottom: y + 1.75 }, radiusX: 1.75, radiusY: 1.75 }, &gfx.br);
                } else {
                    rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y }, radiusX: 1.9, radiusY: 1.9 }, &gfx.br);
                }
            }
            let _ = g.pinned;
        }
        if rt.EndDraw(None, None).is_err() { d.gfx = None; return; }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(d.hwnd, None, None, Some(&SIZE { cx: ww, cy: wh }), gfx.dc, Some(&POINT { x: 0, y: 0 }), COLORREF(0), Some(&blend), ULW_ALPHA);
    });
}

fn slot_at(x: f32, n: usize) -> Option<usize> {
    (1..=n).find(|&i| x >= slot_x(i) && x < slot_x(i) + SLOT)
}

unsafe fn mouse_xy(lp: LPARAM, dpi: f32) -> (f32, f32) {
    let s = dpi / 96.0;
    ((lp.0 & 0xffff) as i16 as f32 / s, ((lp.0 >> 16) & 0xffff) as i16 as f32 / s)
}

unsafe fn click(slot: usize) {
    let Some((path, wins, fg)) = with(|d| d.groups.get(slot - 1).map(|g| (g.path.clone(), g.wins.clone(), d.fg))).flatten() else { return };
    hide_preview();
    if wins.is_empty() { apps::launch(&path); return; }
    if wins.contains(&fg) && wins.len() == 1 { let _ = ShowWindow(fg, SW_MINIMIZE); return; }
    if wins.contains(&fg) {
        // cycle through this app's windows
        let i = wins.iter().position(|w| *w == fg).unwrap_or(0);
        apps::activate(wins[(i + 1) % wins.len()]);
    } else {
        apps::activate(wins[0]);
    }
}

/// Right-click menu: new window, pin/unpin, close, quit dotshell.
unsafe fn menu(hwnd: HWND, slot: usize) {
    const NEW: usize = 1; const PIN: usize = 2; const CLOSE: usize = 3; 
    hide_preview();
    let g = if slot > 0 { with(|d| d.groups.get(slot - 1).map(|g| (g.path.clone(), g.pinned, g.wins.clone()))).flatten() } else { None };
    use crate::menu::Item;
    let mut items = vec![];
    if let Some((_, pinned, wins)) = &g {
        items.push(Item::Cmd(NEW, "New window"));
        items.push(Item::Cmd(PIN, if *pinned { "Unpin from dock" } else { "Pin to dock" }));
        if !wins.is_empty() { items.push(Item::Cmd(CLOSE, if wins.len() > 1 { "Close all windows" } else { "Close window" })); }
    }
    if items.is_empty() { return; }
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let mut dr = RECT::default();
    let _ = GetWindowRect(hwnd, &mut dr);
    let s = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
    let cmd = crate::menu::popup(&items, pt.x, dr.top - (8.0 * s) as i32);
    match (cmd, g) {
        (NEW, Some((path, _, _))) => apps::launch(&path),
        (CLOSE, Some((_, _, wins))) => for w in wins { let _ = PostMessageW(w, WM_CLOSE, WPARAM(0), LPARAM(0)); },
        (PIN, Some((path, pinned, _))) => {
            with(|d| { if pinned { d.pins.retain(|p| *p != path); } else { d.pins.push(path.clone()); } apps::save_pins(&d.pins); });
            refresh();
        }
        _ => {}
    }
}

/// Drag to reorder: once the pressed icon moves 6 px it follows the cursor, swapping places
/// with its neighbours. Pinned apps reorder among the pinned, running ones among the running.
unsafe fn drag_move(hwnd: HWND, x: f32) -> bool {
    let Some((Some((from, x0)), dragging, n)) = with(|d| (d.press, d.dragging, d.groups.len())) else { return false };
    if !dragging {
        if (x - x0).abs() < 6.0 { return true; }
        with(|d| d.dragging = true);
        let _ = KillTimer(hwnd, T_HOVER);
        hide_preview();
    }
    let to = (((x - slot_x(1)) / SLOT).floor() as i64 + 1).clamp(1, n as i64) as usize;
    if to == from { return true; }
    let moved = with(|d| {
        let np = d.pins.len();
        let (f, t) = (from - 1, to - 1);
        if f < np {
            let t = t.min(np - 1);
            if t == f { return None; }
            let p = d.pins.remove(f); d.pins.insert(t, p);
            Some(t + 1)
        } else {
            let (f, t) = (f - np, t.max(np) - np);
            if t == f || t >= d.extra_order.len() { return None; }
            let p = d.extra_order.remove(f); d.extra_order.insert(t, p);
            Some(t + np + 1)
        }
    }).flatten();
    if let Some(slot) = moved {
        with(|d| { d.press = Some((slot, x)); d.hover = Some(slot); });
        refresh();
    }
    true
}

// ---------------- previews ----------------

unsafe fn show_preview(slot: usize) {
    let Some((group, wins, dock, dpi)) = with(|d| d.groups.get(slot.wrapping_sub(1)).map(|g| (g.path.clone(), g.wins.clone(), d.hwnd, d.dpi))).flatten() else { hide_preview(); return };
    if wins.is_empty() { hide_preview(); return; }
    if with(|d| d.preview.as_ref().map(|p| p.group == group)).flatten() == Some(true) { return; }
    hide_preview();
    let pv = with(|d| d.pv_hwnd).unwrap();
    let s = dpi / 96.0;
    let n = wins.len().min(4);
    let w = PV_PAD + n as f32 * (TH_W + PV_PAD);
    let h = PV_PAD + PV_TITLE + TH_H + PV_PAD;
    let mut dr = RECT::default();
    let _ = GetWindowRect(dock, &mut dr);
    let cx = dr.left as f32 + (slot_x(slot) + SLOT / 2.0) * s;
    let (pw, ph) = ((w * s).round() as i32, (h * s).round() as i32);
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let x = ((cx - pw as f32 / 2.0).round() as i32).clamp(8, sw - pw - 8);
    let _ = SetWindowPos(pv, HWND_TOPMOST, x, dr.top - ph - (8.0 * s) as i32, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW);

    let mut items = vec![];
    for (i, &wnd) in wins.iter().take(n).enumerate() {
        let Ok(th) = DwmRegisterThumbnail(pv, wnd) else { continue };
        let src = DwmQueryThumbnailSourceSize(th).unwrap_or(SIZE { cx: 16, cy: 9 });
        let k = (TH_W / src.cx.max(1) as f32).min(TH_H / src.cy.max(1) as f32);
        let (tw, tht) = (src.cx as f32 * k, src.cy as f32 * k);
        let bx = PV_PAD + i as f32 * (TH_W + PV_PAD) + (TH_W - tw) / 2.0;
        let by = PV_PAD + PV_TITLE + (TH_H - tht) / 2.0;
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT { left: (bx * s) as i32, top: (by * s) as i32, right: ((bx + tw) * s) as i32, bottom: ((by + tht) * s) as i32 },
            opacity: 255, fVisible: true.into(), fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        let _ = DwmUpdateThumbnailProperties(th, &props);
        items.push((wnd, th, apps::title(wnd)));
    }
    with(|d| d.preview = Some(Preview { group, items, gfx: None }));
    let _ = InvalidateRect(pv, None, false);
}

pub unsafe fn hide_preview() {
    let Some(Some(p)) = with(|d| d.preview.take()) else { return };
    for (_, th, _) in p.items { let _ = DwmUnregisterThumbnail(th); }
    if let Some(pv) = with(|d| d.pv_hwnd) { let _ = ShowWindow(pv, SW_HIDE); }
}

unsafe fn paint_preview() {
    DOCK.with(|cell| {
        let mut b = cell.borrow_mut();
        let Some(d) = b.as_mut() else { return };
        let (d2d, pv, dpi) = (d.d2d.clone(), d.pv_hwnd, d.dpi);
        let fmt = d.title_fmt.clone();
        let Some(p) = d.preview.as_mut() else { return };
        if p.gfx.is_none() { p.gfx = make_gfx(&d2d, pv, dpi); }
        let Some(g) = p.gfx.as_ref() else { return };
        g.rt.BeginDraw();
        g.rt.Clear(Some(&c(0.0, 0.0, 0.0, 0.0)));
        for (i, (_, _, title)) in p.items.iter().enumerate() {
            let x = PV_PAD + i as f32 * (TH_W + PV_PAD);
            let u: Vec<u16> = title.encode_utf16().collect();
            g.br.SetColor(&alpha(WHITE, 0.85));
            g.rt.DrawText(&u, &fmt, &D2D_RECT_F { left: x + 2.0, top: PV_PAD, right: x + TH_W - 2.0, bottom: PV_PAD + 16.0 }, &g.br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            g.br.SetColor(&c(1.0, 1.0, 1.0, 0.04));
            g.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: PV_PAD + PV_TITLE, right: x + TH_W, bottom: PV_PAD + PV_TITLE + TH_H }, radiusX: 8.0, radiusY: 8.0 }, &g.br);
        }
        if g.rt.EndDraw(None, None).is_err() { p.gfx = None; }
    });
}

/// Cursor still over the dock or the preview?
unsafe fn cursor_inside() -> bool {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let Some((a, b, shown)) = with(|d| (d.hwnd, d.pv_hwnd, d.preview.is_some())) else { return false };
    let mut r = RECT::default();
    let _ = GetWindowRect(a, &mut r);
    r.bottom = GetSystemMetrics(SM_CYSCREEN); // the gap below the dock, down to the screen edge
    if PtInRect(&r, pt).as_bool() { return true; }
    if shown {
        let _ = GetWindowRect(b, &mut r);
        // include the gap between dock and preview
        r.bottom += 12;
        if PtInRect(&r, pt).as_bool() { return true; }
    }
    false
}

unsafe extern "system" fn dock_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            paint();
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                T_REFRESH => { let _ = KillTimer(hwnd, T_REFRESH); refresh(); }
                T_HOVER => {
                    let _ = KillTimer(hwnd, T_HOVER);
                    if let Some(Some(i)) = with(|d| d.hover) { if i > 0 { show_preview(i); } }
                }
                T_LEAVE => {
                    if !cursor_inside() && !with(|d| d.dragging).unwrap_or(false) {
                        let _ = KillTimer(hwnd, T_LEAVE);
                        let _ = KillTimer(hwnd, T_HOVER);
                        hide_preview();
                        with(|d| d.hover = None);
                        paint();
                        update_visibility();
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (dpi, n, cur, shown) = with(|d| (d.dpi, d.groups.len(), d.hover, d.preview.is_some())).unwrap();
            let (x, _) = mouse_xy(lp, dpi);
            if drag_move(hwnd, x) { return LRESULT(0); }
            let slot = slot_at(x, n);
            if slot != cur {
                with(|d| d.hover = slot);
                paint();
                match slot {
                    // a preview is already open: follow the cursor right away
                    Some(i) if shown && i > 0 => show_preview(i),
                    Some(i) if i > 0 => { SetTimer(hwnd, T_HOVER, 350, None); }
                    _ => { let _ = KillTimer(hwnd, T_HOVER); if shown && slot.is_none() { hide_preview(); } }
                }
            }
            SetTimer(hwnd, T_LEAVE, 120, None);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (dpi, n) = with(|d| (d.dpi, d.groups.len())).unwrap();
            let x = mouse_xy(lp, dpi).0;
            if let Some(i) = slot_at(x, n) { with(|d| { d.press = Some((i, x)); d.dragging = false; }); windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd); }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            let (press, dragging) = with(|d| (d.press.take(), std::mem::replace(&mut d.dragging, false))).unwrap();
            if dragging {
                with(|d| apps::save_pins(&d.pins));
                paint();
                return LRESULT(0);
            }
            let (dpi, n) = with(|d| (d.dpi, d.groups.len())).unwrap();
            if let (Some(i), Some(_)) = (slot_at(mouse_xy(lp, dpi).0, n), press) { click(i); }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_RBUTTONUP => {
            let (dpi, n) = with(|d| (d.dpi, d.groups.len())).unwrap();
            if let Some(i) = slot_at(mouse_xy(lp, dpi).0, n) { menu(hwnd, i); }
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            with(|d| d.gfx = None);
            place(hwnd);
            update_visibility();
            LRESULT(0)
        }
        WM_APPBAR => {
            match wp.0 as u32 {
                ABN_POSCHANGED => {}
                // Windows tells app bars when a full-screen app takes over (games, video, F11).
                ABN_FULLSCREENAPP => fullscreen(hwnd, lp.0 != 0),
                _ => {}
            }
            LRESULT(0)
        }
        WM_ENDSESSION => { destroy(); LRESULT(0) }
        WM_SLIDE => { slide_step(hwnd); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// The bottom-edge strip: touching it slides the dock in.
unsafe extern "system" fn edge_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let start = with(|d| {
                if d.fs || d.show_target == 1.0 { return None; }
                d.show_target = 1.0;
                let s = !d.sliding; d.sliding = true; if s { d.last = Instant::now(); }
                Some((d.hwnd, s))
            }).flatten();
            if let Some((dh, s)) = start {
                if s { let _ = PostMessageW(dh, WM_SLIDE, WPARAM(0), LPARAM(0)); }
                SetTimer(dh, T_LEAVE, 250, None);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn pv_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            paint_preview();
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let dpi = with(|d| d.dpi).unwrap_or(96.0);
            let (x, _) = mouse_xy(lp, dpi);
            let i = ((x - PV_PAD / 2.0) / (TH_W + PV_PAD)).floor().max(0.0) as usize;
            let target = with(|d| d.preview.as_ref().and_then(|p| p.items.get(i).map(|t| t.0))).flatten();
            hide_preview();
            if let Some(w) = target { apps::activate(w); }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Some(h) = with(|d| d.hwnd) { SetTimer(h, T_LEAVE, 120, None); }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

