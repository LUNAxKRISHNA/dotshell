//! dotshell — stage 3: notch + dock.
//! Notch:
//! Mini: glass pill at the top centre with the dot clock, seconds in red above AM/PM.
//! Click it: the window grows into the full view (the clock grows to the top centre,
//! two columns below, CPU/RAM/network line at the bottom). Click outside or Esc closes it.
//! Idle cost: one wake-up per second. Animation frames only while it moves.
//! Right-click the notch to quit (temporary, until the control centre exists).

#![windows_subsystem = "windows"]

mod apps;
mod backdrop;
mod dock;
mod dotfont;
mod media;
mod menu;
mod notify;
mod osd;
mod pill;
mod status;
mod privacy;
mod stats;
mod taskbar;

use std::cell::RefCell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use std::time::Instant;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---- mini layout (DIPs) ----
const DOT: f32 = 2.2;
const GAP: f32 = 1.2;
const PAD_X: f32 = 18.0;
const PAD_TOP: f32 = 7.0;
const PAD_BOTTOM: f32 = 9.0;
const COL_GAP: f32 = 7.0;
const SIDE_W: f32 = 15.0;
const RADIUS: f32 = 8.0; // window sits this far above the screen: only the bottom corners show round

// ---- full layout (DIPs) ----
const FULL_W: f32 = 640.0;
const PAD: f32 = 18.0;
const BIG_DOT: f32 = 4.2;
const BIG_GAP: f32 = 2.2;
const TOP_H: f32 = 70.0;
const COL_W: f32 = (FULL_W - PAD * 2.0 - 14.0) / 2.0;
const CAL_H: f32 = 274.0;
const STATS_H: f32 = 40.0;
const FULL_H: f32 = PAD + TOP_H + 8.0 + CAL_H + 12.0 + STATS_H + PAD;
const ANIM_MS: f32 = 420.0;
const IND_W: f32 = 22.0; // camera / mic glyph width
const VIS_W: f32 = 20.0; // visualiser space on each side of the mini clock

pub(crate) const fn c(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F { D2D1_COLOR_F { r, g, b, a } }
pub(crate) const WHITE: D2D1_COLOR_F = c(0.95, 0.95, 0.95, 1.0);
pub(crate) const RED: D2D1_COLOR_F = c(1.0, 0.176, 0.176, 1.0);
const DIM: D2D1_COLOR_F = c(0.6, 0.6, 0.6, 1.0);
const FAINT: D2D1_COLOR_F = c(1.0, 1.0, 1.0, 0.13);
pub(crate) fn alpha(mut k: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F { k.a *= a; k }
fn lerp(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }
fn ease(t: f32) -> f32 { if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 } }

pub(crate) struct Gfx { pub(crate) rt: ID2D1HwndRenderTarget, pub(crate) br: ID2D1SolidColorBrush }

struct Fonts { sec: IDWriteTextFormat, ap: IDWriteTextFormat, caps: IDWriteTextFormat, capsc: IDWriteTextFormat, body: IDWriteTextFormat, bold: IDWriteTextFormat, cal: IDWriteTextFormat, num: IDWriteTextFormat }

#[derive(Clone, Copy)]
enum Hit { Prev, Next, Collapse, MPrev, MToggle, MNext, Clear }

struct App {
    d2d: ID2D1Factory,
    f: Fonts,
    gfx: Option<Gfx>,
    dpi: f32,
    p: f32,       // 0 = mini, 1 = full
    target: f32,
    last_tick: Instant,
    cal_off: i32,
    stats: stats::Stats,
    hits: Vec<(D2D_RECT_F, Hit)>,
    // volume / brightness pop-up
    q: f32,          // 0 = clock, 1 = pop-up
    q_target: f32,
    osd_sun: bool,   // brightness (true) or volume (false)
    osd_val: f32,
    osd_muted: bool,
    seen_brightness: bool,
    fullscreen: bool,
    animating: bool,
    media: media::Info,
    mv: f32,         // 0 = no visualiser, 1 = bars beside the time
    mv_target: f32,
    bars: [f32; 9],
    vis_t: f32,
    gain: f32,
    pmask: usize,    // privacy::CAM | privacy::MIC in use
    pshow: usize,    // what the indicator shows (kept while it shrinks away)
    pv: f32,
    pv_target: f32,
    pulse: f32,
    notes: Vec<notify::Note>,
    seen_max: i64,   // newest notification time already seen in the open notch
    unread: bool,
    upulse: f32,     // unread marker pulse: 3 beats, then a steady dot
    _listen: Option<osd::Listeners>,
}

thread_local! { static APP: RefCell<Option<App>> = const { RefCell::new(None) }; }
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> { APP.with(|a| a.borrow_mut().as_mut().map(f)) }

fn main() -> Result<()> {
    if std::env::args().any(|a| a == "--restore-taskbar") { taskbar::restore(); return Ok(()); }
    // `dotshell.exe --quit` closes the running dotshell (it restores the taskbar on the way out).
    if std::env::args().any(|a| a == "--quit") {
        unsafe { if let Ok(h) = FindWindowW(w!("dotshell.notch"), None) { let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0)); } }
        return Ok(());
    }
    // Whatever happens, give the taskbar back.
    std::panic::set_hook(Box::new(|_| taskbar::restore()));
    unsafe {
        unsafe extern "system" fn on_crash(_: *const windows::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS) -> i32 { taskbar::restore(); 0 }
        windows::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter(Some(on_crash));
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None)?;
        let class = w!("dotshell.notch");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_HAND)?, ..Default::default() };
        RegisterClassW(&wc);

        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mk = |size: f32, weight, center: bool| -> Result<IDWriteTextFormat> {
            let f = dw.CreateTextFormat(w!("Segoe UI Variable Text"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
            if center { f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?; f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?; }
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            Ok(f)
        };
        let f = Fonts {
            sec: mk(9.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?,
            ap: mk(9.0, DWRITE_FONT_WEIGHT_NORMAL, false)?,
            caps: mk(10.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?,
            capsc: mk(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, true)?,
            body: mk(11.5, DWRITE_FONT_WEIGHT_NORMAL, false)?,
            bold: mk(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?,
            cal: mk(12.0, DWRITE_FONT_WEIGHT_NORMAL, true)?,
            num: mk(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?,
        };
        APP.with(|a| *a.borrow_mut() = Some(App { d2d: d2d.clone(), f, gfx: None, dpi: 96.0, p: 0.0, target: 0.0, last_tick: Instant::now(), cal_off: 0, stats: Default::default(), hits: vec![], q: 0.0, q_target: 0.0, osd_sun: false, osd_val: 0.0, osd_muted: false, seen_brightness: false, fullscreen: false, animating: false, media: Default::default(), mv: 0.0, mv_target: 0.0, bars: [0.0; 9], vis_t: 0.0, gain: 0.05, pmask: 0, pshow: 0, pv: 0.0, pv_target: 0.0, pulse: 0.0, notes: vec![], seen_max: media::now_ft(), unread: false, upulse: 0.0, _listen: None }));

        let hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, w!("dotshell notch"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None)?;
        glass(hwnd);
        place(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        arm_clock(hwnd);
        let l = osd::listen(hwnd);
        with(|a| a._listen = Some(l));
        media::start(hwnd);
        privacy::start(hwnd);
        notify::start(hwnd);
        dock::create(hinst.into(), d2d.clone(), &dw)?;
        pill::create(hinst.into(), d2d, &dw)?;

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        dock::destroy();
    }
    Ok(())
}

/// Acrylic blur behind the window with a dark tint, plus rounded DWM corners.
pub(crate) unsafe fn glass(hwnd: HWND) {
    let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    accent(hwnd);
}

/// Acrylic blur with a dark tint (undocumented SetWindowCompositionAttribute, used by many shell mods).
pub(crate) unsafe fn accent(hwnd: HWND) {
    #[repr(C)] struct AccentPolicy { state: u32, flags: u32, color: u32, anim: u32 }
    #[repr(C)] struct WinCompAttrData { attr: u32, data: *mut core::ffi::c_void, size: usize }
    type SetWca = unsafe extern "system" fn(HWND, *mut WinCompAttrData) -> BOOL;
    if let Ok(user32) = GetModuleHandleW(w!("user32.dll")) {
        if let Some(p) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) {
            let set: SetWca = std::mem::transmute(p);
            let mut accent = AccentPolicy { state: 4, flags: 2, color: 0x8C121212, anim: 0 }; // acrylic, tint 0xAABBGGRR
            let mut data = WinCompAttrData { attr: 19, data: &mut accent as *mut _ as _, size: std::mem::size_of::<AccentPolicy>() };
            let _ = set(hwnd, &mut data);
        }
    }
}

pub(crate) fn volume() -> (f32, bool) { with(|a| a._listen.as_ref().map(|l| unsafe { l.volume() })).flatten().unwrap_or((0.0, false)) }
pub(crate) fn set_volume(f: f32) { with(|a| if let Some(l) = &a._listen { unsafe { l.set_volume(f) } }); }
pub(crate) fn toggle_mute() { with(|a| if let Some(l) = &a._listen { unsafe { l.toggle_mute() } }); }

struct Now { t: String, sec: String, ap: &'static str, y: i32, m: i32, d: i32, date: String }
fn now() -> Now {
    let t = unsafe { GetLocalTime() };
    let h12 = match t.wHour % 12 { 0 => 12, h => h };
    const WD: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    const MO: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
    Now {
        t: format!("{:02}:{:02}", h12, t.wMinute),
        sec: format!("{:02}", t.wSecond),
        ap: if t.wHour < 12 { "AM" } else { "PM" },
        y: t.wYear as i32, m: t.wMonth as i32, d: t.wDay as i32,
        date: format!("{}, {} {}", WD[t.wDayOfWeek as usize], MO[t.wMonth as usize - 1], t.wDay),
    }
}

fn mini_size() -> (f32, f32) {
    let (tw, th) = dotfont::size(&now().t, DOT, GAP);
    (PAD_X * 2.0 + tw + COL_GAP + SIDE_W, PAD_TOP + th + PAD_BOTTOM)
}

/// Size and centre the window for the current animation progress.
unsafe fn place(hwnd: HWND) {
    let dpi = GetDpiForWindow(hwnd).max(96) as f32;
    let (e, eq, em, iw) = with(|a| { a.dpi = dpi; (ease(a.p), ease(a.q), ease(a.mv), ind_w(a)) }).unwrap_or((0.0, 0.0, 0.0, 0.0));
    let s = dpi / 96.0;
    let (mw, mh) = mini_size();
    let mw = lerp(mw + 2.0 * VIS_W * em + iw, OSD_W, eq);
    let even = |v: f32| ((v / 2.0).round() * 2.0) as i32;
    let w = even(lerp(mw, FULL_W, e) * s);
    let h = ((lerp(mh, FULL_H, e) + RADIUS) * s).round() as i32;
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, (sw - w) / 2, -(RADIUS * s).round() as i32, w, h, SWP_NOACTIVATE);
}

const T_CLOCK: usize = 1;
const WM_ANIM: u32 = WM_APP + 5;
const T_OSD: usize = 3;
const OSD_W: f32 = 236.0;
const OSD_MS: f32 = 260.0;
pub(crate) const WM_FULLSCREEN: u32 = WM_APP + 6;

/// Fire just after the next whole second: one wake-up per second.
unsafe fn arm_clock(hwnd: HWND) {
    let t = GetLocalTime();
    SetTimer(hwnd, T_CLOCK, 1000 - t.wMilliseconds as u32 + 5, None);
}

unsafe fn set_target(hwnd: HWND, open: bool) {
    let changed = with(|a| {
        let t = if open { 1.0 } else { 0.0 };
        if a.target == t { return false; }
        a.target = t;
        a.last_tick = Instant::now();
        if open { a.cal_off = 0; a.stats.reset(); a.stats.sample(); a.unread = false; a.seen_max = a.notes.iter().map(|n| n.time).max().unwrap_or(a.seen_max).max(a.seen_max); }
        true
    }).unwrap_or(false);
    if !changed { return; }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
    if open {
        // Let the expanded notch take focus, so a click elsewhere (deactivation) or Esc closes it.
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as i32));
        let _ = SetForegroundWindow(hwnd);
    } else {
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as i32);
    }
    with(|a| a.q_target = 0.0); // opening the notch ends any pop-up
    kick(hwnd);
}

/// Start the animation loop unless it is already running.
unsafe fn kick(hwnd: HWND) {
    let start = with(|a| { let s = !a.animating; a.animating = true; if s { a.last_tick = Instant::now(); } s }).unwrap_or(false);
    if start { let _ = PostMessageW(hwnd, WM_ANIM, WPARAM(0), LPARAM(0)); }
}

/// Show the volume or brightness pop-up; it closes itself 1.5 s after the last change.
unsafe fn show_osd(hwnd: HWND, sun: bool, val: f32, muted: bool) {
    let ok = with(|a| {
        if a.target == 1.0 || pill::is_open() { return false; } // the expanded notch / control centre already shows it
        a.osd_sun = sun; a.osd_val = val; a.osd_muted = muted; a.q_target = 1.0;
        true
    }).unwrap_or(false);
    if !ok { return; }
    if with(|a| a.fullscreen).unwrap_or(false) { let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
    SetTimer(hwnd, T_OSD, 1500, None);
    let _ = InvalidateRect(hwnd, None, false);
    kick(hwnd);
}

const T_VIS: usize = 4;
const T_PULSE: usize = 5;
const T_UNREAD: usize = 6;

fn ind_w(a: &App) -> f32 { IND_W * (a.pshow.count_ones() as f32) * ease(a.pv) }

/// New media state: show or hide the bars beside the time.
unsafe fn on_media(hwnd: HWND) {
    let m = media::info();
    with(|a| { a.mv_target = if m.playing { 1.0 } else { 0.0 }; a.media = m; });
    vis_arm(hwnd);
    let _ = InvalidateRect(hwnd, None, false);
    kick(hwnd);
}

/// The visualiser ticks (~30 fps) only while something plays and the notch is on screen.
unsafe fn vis_arm(hwnd: HWND) {
    if with(|a| a.media.playing && !a.fullscreen).unwrap_or(false) { SetTimer(hwnd, T_VIS, 33, None); }
    else { let _ = KillTimer(hwnd, T_VIS); with(|a| a.bars = [0.0; 9]); }
}

unsafe fn vis_step(hwnd: HWND) {
    with(|a| {
        let raw = a._listen.as_ref().map(|l| l.peak()).unwrap_or(0.0);
        // Auto-gain: quiet and loud content both fill the bars; the reference decays over ~5 s.
        a.gain = (a.gain * 0.993).max(raw).max(0.02);
        let pk = (raw / a.gain).powf(0.8);
        a.vis_t += 0.033;
        for (i, b) in a.bars.iter_mut().enumerate() {
            let w = 0.35 + 0.65 * (a.vis_t * (5.0 + i as f32 * 1.7) + i as f32 * 2.1).sin().abs();
            let t = (pk * w).min(1.0);
            *b = if t > *b { t } else { *b * 0.8 + t * 0.2 };
        }
    });
    let _ = InvalidateRect(hwnd, None, false);
}

unsafe fn anim_step(hwnd: HWND) {
    let done = with(|a| {
        let now = Instant::now(); // high-resolution, unlike the 16 ms tick count
        let dt = now.duration_since(a.last_tick).as_secs_f32() * 1000.0 / ANIM_MS;
        a.last_tick = now;
        a.p = if a.target > a.p { (a.p + dt).min(1.0) } else { (a.p - dt).max(0.0) };
        let dq = dt * ANIM_MS / OSD_MS;
        a.q = if a.q_target > a.q { (a.q + dq).min(1.0) } else { (a.q - dq).max(0.0) };
        a.pv = if a.pv_target > a.pv { (a.pv + dq).min(1.0) } else { (a.pv - dq).max(0.0) };
        if a.pv == 0.0 { a.pshow = a.pmask; }
        a.mv = if a.mv_target > a.mv { (a.mv + dq).min(1.0) } else { (a.mv - dq).max(0.0) };
        let done = a.p == a.target && a.q == a.q_target && a.mv == a.mv_target && a.pv == a.pv_target;
        if done { a.animating = false; }
        done
    }).unwrap_or(true);
    // In full screen the notch only appears for the pop-up; hide it again afterwards.
    if done && with(|a| a.fullscreen && a.q == 0.0 && a.p == 0.0).unwrap_or(false) { let _ = ShowWindow(hwnd, SW_HIDE); }
    place(hwnd);
    let _ = InvalidateRect(hwnd, None, false);
    let _ = UpdateWindow(hwnd);
    // Wait for the compositor's next frame, then step again: one step per screen refresh.
    let _ = DwmFlush();
    if !done { let _ = PostMessageW(hwnd, WM_ANIM, WPARAM(0), LPARAM(0)); }
}

unsafe fn ensure_gfx(app: &mut App, hwnd: HWND) -> Result<()> {
    if app.gfx.is_some() { return Ok(()); }
    let mut rc = RECT::default();
    GetClientRect(hwnd, &mut rc)?;
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        // Software drawing: tiny surfaces, and it keeps the GPU driver (~25 MB) out of the process.
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: app.dpi, dpiY: app.dpi,
        ..Default::default()
    };
    let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: D2D_SIZE_U { width: (rc.right - rc.left) as u32, height: (rc.bottom - rc.top) as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
    let rt = app.d2d.CreateHwndRenderTarget(&props, &hp)?;
    let br = rt.CreateSolidColorBrush(&WHITE, None)?;
    app.gfx = Some(Gfx { rt, br });
    Ok(())
}

// ---- drawing helpers ----
impl Gfx {
    unsafe fn dot(&self, x: f32, y: f32, r: f32, k: D2D1_COLOR_F) {
        self.br.SetColor(&k);
        self.rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x, y }, radiusX: r, radiusY: r }, &self.br);
    }
    unsafe fn card(&self, l: f32, t: f32, w: f32, h: f32, a: f32) {
        let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }, radiusX: 14.0, radiusY: 14.0 };
        self.br.SetColor(&c(1.0, 1.0, 1.0, 0.045 * a));
        self.rt.FillRoundedRectangle(&rr, &self.br);
        self.br.SetColor(&c(1.0, 1.0, 1.0, 0.08 * a));
        self.rt.DrawRoundedRectangle(&rr, &self.br, 1.0, None);
    }
    unsafe fn text(&self, s: &str, f: &IDWriteTextFormat, l: f32, t: f32, w: f32, h: f32, k: D2D1_COLOR_F) {
        let u: Vec<u16> = s.encode_utf16().collect();
        self.br.SetColor(&k);
        self.rt.DrawText(&u, f, &D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }, &self.br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
    unsafe fn text_clip(&self, s: &str, f: &IDWriteTextFormat, l: f32, t: f32, w: f32, h: f32, k: D2D1_COLOR_F) {
        let u: Vec<u16> = s.encode_utf16().collect();
        self.br.SetColor(&k);
        self.rt.DrawText(&u, f, &D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }, &self.br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
    unsafe fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, k: D2D1_COLOR_F) {
        self.br.SetColor(&k);
        self.rt.DrawLine(D2D_POINT_2F { x: x0, y: y0 }, D2D_POINT_2F { x: x1, y: y1 }, &self.br, 2.0, None);
    }
    /// Dot-matrix string; returns its width.
    unsafe fn dots(&self, s: &str, x: f32, y: f32, d: f32, gap: f32, k: D2D1_COLOR_F) -> f32 {
        dotfont::layout(s, d, gap, |cx, cy| self.dot(x + cx, y + cy, d / 2.0, k)).0
    }
    /// Row of small dots filled to `v` (0..1), red in the top 20%.
    unsafe fn bar(&self, x: f32, y: f32, v: f32, n: usize, a: f32) -> f32 {
        let lit = (v * n as f32).round() as usize;
        for i in 0..n {
            let k = if i >= lit { FAINT } else if i as f32 >= n as f32 * 0.8 { RED } else { WHITE };
            self.dot(x + i as f32 * 7.0 + 2.0, y, 2.0, alpha(k, a));
        }
        n as f32 * 7.0
    }
}

fn days_in(y: i32, m: i32) -> i32 {
    match m { 2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 }, 4 | 6 | 9 | 11 => 30, _ => 31 }
}
/// 0 = Sunday (Sakamoto).
fn weekday(mut y: i32, m: i32, d: i32) -> i32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    if m < 3 { y -= 1; }
    (y + y / 4 - y / 100 + y / 400 + T[m as usize - 1] + d) % 7
}

unsafe fn paint(hwnd: HWND) {
    APP.with(|cell| {
        let mut b = cell.borrow_mut();
        let Some(app) = b.as_mut() else { return };
        if ensure_gfx(app, hwnd).is_err() { return; }
        let g = app.gfx.as_ref().unwrap();
        let f = &app.f;
        let n = now();
        let e = ease(app.p);
        let em = ease(app.mv);
        let (mw, _) = mini_size();
        let iw = ind_w(app);
        let mw = mw + 2.0 * VIS_W * em + iw;
        let s = app.dpi / 96.0;
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let cur_w = (rc.right - rc.left) as f32 / s;
        let snap = |v: f32| (v * s).round() / s;
        let mx = (cur_w - mw) / 2.0; // mini canvas origin
        let fx = (cur_w - FULL_W) / 2.0; // full canvas origin
        let mut hits = vec![];

        g.rt.BeginDraw();
        g.rt.Clear(Some(&c(0.0, 0.0, 0.0, 0.0)));

        // --- clock: grows from the mini position/size to the top centre ---
        let full_str = format!("{}:{}", n.t, n.sec);
        let (fw, _) = dotfont::size(&full_str, BIG_DOT, BIG_GAP);
        let k = lerp(DOT, BIG_DOT, e) / BIG_DOT;
        let cx = snap(lerp(mx + PAD_X + VIS_W * em + iw, fx + (FULL_W - fw) / 2.0, e));
        let cy = snap(lerp(RADIUS + PAD_TOP, RADIUS + PAD, e));
        let m = windows::Foundation::Numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: cx, M32: cy };
        g.rt.SetTransform(&m);
        let eq = ease(app.q);
        let ca = 1.0 - eq;
        let tw = g.dots(&n.t, 0.0, 0.0, BIG_DOT, BIG_GAP, alpha(WHITE, ca));
        if e > 0.0 {
            let step = BIG_GAP + BIG_DOT + BIG_GAP; // one blank column between glyphs
            let x2 = tw + step;
            let w2 = g.dots(":", x2, 0.0, BIG_DOT, BIG_GAP, alpha(WHITE, e));
            g.dots(&n.sec, x2 + w2 + step, 0.0, BIG_DOT, BIG_GAP, alpha(RED, e));
        }
        g.rt.SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
        let tw = tw * k;
        let ma = (1.0 - e * 2.5).clamp(0.0, 1.0) * ca;
        if ma > 0.0 {
            let (_, th) = dotfont::size(&n.t, DOT, GAP);
            let sx = snap(cx + tw + COL_GAP);
            let mid = cy + th / 2.0;
            g.text(&n.sec, &f.sec, sx, mid - 12.0, 30.0, 12.0, alpha(RED, ma));
            g.text(n.ap, &f.ap, sx, mid + 0.5, 30.0, 12.5, alpha(DIM, ma));
        }

        // --- visualiser: dot columns on both sides of the mini clock, red on peaks ---
        let va = em * (1.0 - e * 2.5).clamp(0.0, 1.0) * ca;
        if va > 0.0 {
            let (_, th) = dotfont::size(&n.t, DOT, GAP);
            let mid = RADIUS + PAD_TOP + th / 2.0;
            let col = |x: f32, v: f32| {
                let lv = ((v * 4.0).round() as i32).clamp(1, 4);
                for j in 0..lv {
                    let k = if lv == 4 && j == 3 { RED } else { WHITE };
                    let off = ((lv - 1) as f32 / 2.0 - j as f32) * 3.2; // red peak on top
                    g.dot(snap(x), snap(mid + off), 1.1, alpha(k, va));
                }
            };
            for i in 0..4 {
                col(mx + iw + PAD_X - 4.0 + i as f32 * 4.0, app.bars[i]);
                col(mx + mw - PAD_X - VIS_W + 8.0 + i as f32 * 4.0, app.bars[8 - i]);
            }
        }

        // --- camera / mic in use: red pulsing dot glyphs left of the clock ---
        let pa = ease(app.pv) * (1.0 - e * 2.5).clamp(0.0, 1.0) * ca;
        if pa > 0.0 {
            const CAMG: [&str; 4] = ["111101", "111111", "111111", "111101"];
            const MICG: [&str; 6] = ["01110", "01110", "01110", "10001", "01110", "00100"];
            let (_, th) = dotfont::size(&n.t, DOT, GAP);
            let mid = RADIUS + PAD_TOP + th / 2.0;
            let pk = alpha(RED, pa * (0.55 + 0.45 * (app.pulse * 5.0).sin().abs()));
            let mut x = mx + PAD_X - 2.0;
            for (bit, glyph) in [(privacy::CAM, &CAMG[..]), (privacy::MIC, &MICG[..])] {
                if app.pshow & bit == 0 { continue; }
                let top = mid - (glyph.len() as f32 - 1.0) * 1.3;
                for (rr, row) in glyph.iter().enumerate() {
                    for (cc, b) in row.bytes().enumerate() {
                        if b == b'1' { g.dot(snap(x + cc as f32 * 2.6), snap(top + rr as f32 * 2.6), 0.95, pk); }
                    }
                }
                x += IND_W;
            }
        }

        // --- unread notifications: small red dot at the right edge, pulsing 3 times then steady ---
        if app.unread {
            let ua = (1.0 - e * 2.5).clamp(0.0, 1.0) * ca;
            if ua > 0.0 {
                let beat = if app.upulse < 3.0 { (app.upulse * std::f32::consts::PI).sin().abs() } else { 0.0 };
                let (_, th) = dotfont::size(&n.t, DOT, GAP);
                g.dot(snap(mx + mw - PAD_X / 2.0 - 1.0), RADIUS + PAD_TOP + th / 2.0, 2.4 + beat * 1.4, alpha(RED, ua * (1.0 - beat * 0.35)));
            }
        }

        // --- volume / brightness pop-up: icon, dot bar, percent ---
        if eq > 0.0 {
            let ox = (cur_w - OSD_W) / 2.0 + PAD_X;
            let mid = RADIUS + PAD_TOP + 11.3;
            let icon: [&str; 7] = if app.osd_sun {
                ["0001000", "1000001", "0011100", "1011101", "0011100", "1000001", "0001000"]
            } else {
                ["0001000", "0011000", "1111010", "1111001", "1111010", "0011000", "0001000"]
            };
            let ik = if app.osd_muted { RED } else { WHITE };
            for (r, row) in icon.iter().enumerate() {
                for (k, b) in row.bytes().enumerate() {
                    if b == b'1' { g.dot(snap(ox + k as f32 * 3.0 + 1.1), snap(mid - 9.0 + r as f32 * 3.0 + 1.1), 1.1, alpha(ik, eq)); }
                }
            }
            let bx = ox + 32.0;
            let v = if app.osd_muted { 0.0 } else { app.osd_val };
            let lit = (v * 18.0).round() as usize;
            for i in 0..18 {
                let k = if i < lit { WHITE } else { FAINT };
                g.dot(snap(bx + i as f32 * 7.0 + 2.0), snap(mid), 2.0, alpha(k, eq));
            }
            let pct = if app.osd_muted { "MUTE".to_string() } else { format!("{:.0}%", app.osd_val * 100.0) };
            g.text(&pct, &f.num, bx + 18.0 * 7.0 + 8.0, mid - 8.5, 46.0, 17.0, alpha(if app.osd_muted { RED } else { WHITE }, eq));
        }

        // --- expanded content: fades and slides in after the clock starts growing ---
        let a = ((e - 0.35) / 0.65).clamp(0.0, 1.0);
        if a > 0.0 {
            let dy = (1.0 - a) * -8.0;
            let top = RADIUS + PAD;
            if app.pmask != 0 {
                let (cu, mu) = privacy::users();
                let mut parts = vec![];
                if app.pmask & privacy::CAM != 0 { parts.push(format!("CAMERA · {}", cu.to_uppercase())); }
                if app.pmask & privacy::MIC != 0 { parts.push(format!("MIC · {}", mu.to_uppercase())); }
                g.dot(fx + PAD + 4.0, top + 8.0, 3.5, alpha(RED, a * (0.55 + 0.45 * (app.pulse * 5.0).sin().abs())));
                g.text(&parts.join("   "), &f.caps, fx + PAD + 14.0, top + 1.0, 260.0, 14.0, alpha(RED, a));
            }
            g.text(&format!("{}  ·  {}", n.ap, n.date), &f.capsc, fx, top + 48.0 + dy, FULL_W, 16.0, alpha(c(0.81, 0.81, 0.81, 1.0), a));
            hits.push((D2D_RECT_F { left: fx, top: 0.0, right: fx + FULL_W, bottom: top + 64.0 }, Hit::Collapse));

            let y0 = top + TOP_H + 8.0 + dy;
            let lx = fx + PAD;
            let rx = lx + COL_W + 14.0;

            // now playing: live dot waveform, title, artist · app, progress, controls
            g.card(lx, y0, COL_W, 64.0, a);
            let md = &app.media;
            for i in 0..9 {
                let k = if md.playing { (app.bars[i] * 3.0).round() as i32 } else { 0 };
                for j in -k..=k { g.dot(lx + 18.0 + i as f32 * 4.2, y0 + 32.0 + j as f32 * 3.6, 1.1, alpha(if k == 3 && j.abs() == 3 { RED } else { c(0.74, 0.74, 0.74, 1.0) }, a * 0.85)); }
            }
            let tx = lx + 66.0;
            let twid = COL_W - 66.0 - 96.0;
            if md.present {
                let sub = match (md.artist.is_empty(), md.app.is_empty()) { (false, false) => format!("{}  ·  {}", md.artist, md.app), (false, true) => md.artist.clone(), _ => md.app.clone() };
                g.text_clip(&sub.to_uppercase(), &f.caps, tx, y0 + 13.0, twid, 14.0, alpha(DIM, a));
                g.text_clip(if md.title.is_empty() { "Unknown" } else { &md.title }, &f.bold, tx, y0 + 28.0, twid, 18.0, alpha(WHITE, a));
                if md.dur > 0.0 {
                    let el = if md.playing { (media::now_ft() - md.stamp) as f64 / 1e7 } else { 0.0 };
                    let fr = (((md.pos + el.max(0.0)) / md.dur) as f32).clamp(0.0, 1.0);
                    let py = y0 + 52.0;
                    g.line(tx, py, tx + twid, py, alpha(FAINT, a));
                    g.line(tx, py, tx + twid * fr, py, alpha(RED, a));
                }
                let bx = lx + COL_W - 96.0;
                let glyph = if md.playing { "⏸" } else { "▶" };
                for (i, (t, h)) in [("⏮", Hit::MPrev), (glyph, Hit::MToggle), ("⏭", Hit::MNext)].into_iter().enumerate() {
                    let x = bx + i as f32 * 28.0;
                    g.text(t, &f.cal, x, y0 + 17.0, 28.0, 30.0, alpha(if i == 1 { WHITE } else { DIM }, a));
                    hits.push((D2D_RECT_F { left: x, top: y0 + 12.0, right: x + 28.0, bottom: y0 + 52.0 }, h));
                }
            } else {
                g.text("NOW PLAYING", &f.caps, tx, y0 + 15.0, 200.0, 14.0, alpha(DIM, a));
                g.text("Nothing playing", &f.bold, tx, y0 + 31.0, 200.0, 18.0, alpha(WHITE, a));
            }

            // notifications: newest three, Clear in red
            let ny = y0 + 74.0;
            let nh = CAL_H - 74.0;
            g.card(lx, ny, COL_W, nh, a);
            g.text("NOTIFICATIONS", &f.caps, lx + 14.0, ny + 13.0, 200.0, 14.0, alpha(DIM, a));
            if app.notes.is_empty() {
                let pb = notify::problem();
                g.text("All caught up.", &f.body, lx + 14.0, ny + 38.0, 200.0, 16.0, alpha(c(0.45, 0.45, 0.45, 1.0), a));
                if !pb.is_empty() { g.text_clip(&pb, &f.caps, lx + 14.0, ny + 60.0, COL_W - 28.0, 14.0, alpha(c(0.45, 0.45, 0.45, 1.0), a)); }
            } else {
                g.text("Clear", &f.caps, lx + COL_W - 48.0, ny + 13.0, 40.0, 14.0, alpha(RED, a));
                hits.push((D2D_RECT_F { left: lx + COL_W - 56.0, top: ny + 6.0, right: lx + COL_W - 4.0, bottom: ny + 32.0 }, Hit::Clear));
                let now_ft = media::now_ft();
                for (i, nt) in app.notes.iter().take(3).enumerate() {
                    let y = ny + 36.0 + i as f32 * 54.0;
                    if i > 0 { g.line(lx + 14.0, y - 5.0, lx + COL_W - 14.0, y - 5.0, alpha(c(1.0, 1.0, 1.0, 0.06), a)); }
                    let age = ((now_ft - nt.time) / 10_000_000).max(0);
                    let ago = if age < 60 { "now".to_string() } else if age < 3600 { format!("{}m", age / 60) } else if age < 86400 { format!("{}h", age / 3600) } else { format!("{}d", age / 86400) };
                    if nt.time > app.seen_max { g.dot(lx + 10.0, y + 7.0, 2.2, alpha(RED, a)); }
                    g.text_clip(&nt.app.to_uppercase(), &f.caps, lx + 16.0, y, COL_W - 70.0, 14.0, alpha(DIM, a));
                    g.text(&ago, &f.caps, lx + COL_W - 46.0, y, 34.0, 14.0, alpha(DIM, a));
                    g.text_clip(&nt.title, &f.num, lx + 16.0, y + 14.0, COL_W - 30.0, 17.0, alpha(WHITE, a));
                    g.text_clip(&nt.body, &f.body, lx + 16.0, y + 30.0, COL_W - 30.0, 16.0, alpha(c(0.7, 0.7, 0.7, 1.0), a));
                }
            }

            // calendar, Monday first, today as a red circle
            g.card(rx, y0, COL_W, CAL_H, a);
            let mi = n.y * 12 + (n.m - 1) + app.cal_off;
            let (cyr, cmo) = (mi.div_euclid(12), mi.rem_euclid(12) + 1);
            const MONTHS: [&str; 12] = ["JANUARY", "FEBRUARY", "MARCH", "APRIL", "MAY", "JUNE", "JULY", "AUGUST", "SEPTEMBER", "OCTOBER", "NOVEMBER", "DECEMBER"];
            g.text(&format!("{} {}", MONTHS[cmo as usize - 1], cyr), &f.capsc, rx, y0 + 12.0, COL_W, 22.0, alpha(WHITE, a));
            g.text("‹", &f.cal, rx + 8.0, y0 + 10.0, 30.0, 24.0, alpha(DIM, a));
            g.text("›", &f.cal, rx + COL_W - 38.0, y0 + 10.0, 30.0, 24.0, alpha(DIM, a));
            hits.push((D2D_RECT_F { left: rx + 4.0, top: y0 + 6.0, right: rx + 44.0, bottom: y0 + 38.0 }, Hit::Prev));
            hits.push((D2D_RECT_F { left: rx + COL_W - 44.0, top: y0 + 6.0, right: rx + COL_W - 4.0, bottom: y0 + 38.0 }, Hit::Next));

            let cw = (COL_W - 20.0) / 7.0;
            let gx = rx + 10.0;
            let gy = y0 + 42.0;
            for (i, w) in ["M", "T", "W", "T", "F", "S", "S"].iter().enumerate() {
                g.text(w, &f.cal, gx + i as f32 * cw, gy, cw, 30.0, alpha(c(0.42, 0.42, 0.42, 1.0), a));
            }
            let first = (weekday(cyr, cmo, 1) + 6) % 7;
            let days = days_in(cyr, cmo);
            let pm = if cmo == 1 { 12 } else { cmo - 1 };
            let pdays = days_in(if cmo == 1 { cyr - 1 } else { cyr }, pm);
            let cells = ((first + days + 6) / 7) * 7;
            for i in 0..cells {
                let (col, row) = (i % 7, i / 7 + 1);
                let (num, inside) = if i < first { (pdays - first + i + 1, false) } else if i - first < days { (i - first + 1, true) } else { (i - first - days + 1, false) };
                let x = gx + col as f32 * cw;
                let y = gy + row as f32 * 32.0;
                let today = inside && app.cal_off == 0 && num == n.d;
                if today { g.dot(x + cw / 2.0, y + 15.0, 14.0, alpha(RED, a)); }
                let k = if today { c(1.0, 1.0, 1.0, 1.0) } else if inside { c(0.9, 0.9, 0.9, 1.0) } else { c(1.0, 1.0, 1.0, 0.22) };
                g.text(&num.to_string(), &f.cal, x, y, cw, 30.0, alpha(k, a));
            }

            // stats line: CPU · RAM · NET
            let sy = y0 + CAL_H + 12.0;
            g.card(lx, sy, FULL_W - PAD * 2.0, STATS_H, a);
            let my = sy + STATS_H / 2.0;
            let st = &app.stats;
            let mut x = lx + 16.0;
            g.text("CPU", &f.caps, x, my - 7.0, 30.0, 14.0, alpha(DIM, a)); x += 30.0;
            x += g.bar(x, my, st.cpu, 14, a) + 8.0;
            g.text(&format!("{:.0}%", st.cpu * 100.0), &f.num, x, my - 8.0, 40.0, 16.0, alpha(WHITE, a)); x += 50.0;
            g.text("RAM", &f.caps, x, my - 7.0, 30.0, 14.0, alpha(DIM, a)); x += 30.0;
            x += g.bar(x, my, if st.ram_total > 0.0 { st.ram_used / st.ram_total } else { 0.0 }, 14, a) + 8.0;
            g.text(&format!("{:.1}/{:.0} GB", st.ram_used, st.ram_total.round()), &f.num, x, my - 8.0, 80.0, 16.0, alpha(WHITE, a));
            let nx = lx + FULL_W - PAD * 2.0 - 176.0;
            g.text("NET", &f.caps, nx, my - 7.0, 30.0, 14.0, alpha(DIM, a));
            g.text("↓", &f.num, nx + 30.0, my - 8.0, 12.0, 16.0, alpha(DIM, a));
            g.text(&stats::rate(st.down), &f.num, nx + 42.0, my - 8.0, 70.0, 16.0, alpha(WHITE, a));
            g.text("↑", &f.num, nx + 104.0, my - 8.0, 12.0, 16.0, alpha(RED, a));
            g.text(&stats::rate(st.up), &f.num, nx + 116.0, my - 8.0, 70.0, 16.0, alpha(WHITE, a));
        }

        if g.rt.EndDraw(None, None).is_err() { app.gfx = None; }
        app.hits = hits;
    });
}

unsafe fn click(hwnd: HWND, lp: LPARAM) {
    let open = with(|a| a.target == 1.0).unwrap_or(false);
    if !open { set_target(hwnd, true); return; }
    let s = with(|a| a.dpi / 96.0).unwrap_or(1.0);
    let x = (lp.0 & 0xffff) as i16 as f32 / s;
    let y = ((lp.0 >> 16) & 0xffff) as i16 as f32 / s;
    let hit = with(|a| a.hits.iter().find(|(r, _)| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom).map(|h| h.1)).flatten();
    match hit {
        Some(Hit::Prev) => { with(|a| a.cal_off -= 1); }
        Some(Hit::Next) => { with(|a| a.cal_off += 1); }
        Some(Hit::Collapse) => { set_target(hwnd, false); return; }
        Some(Hit::Clear) => { notify::clear_all(); return; }
        Some(Hit::MPrev) => { media::cmd(media::Cmd::Prev); return; }
        Some(Hit::MToggle) => { media::cmd(media::Cmd::Toggle); return; }
        Some(Hit::MNext) => { media::cmd(media::Cmd::Next); return; }
        None => return,
    }
    let _ = InvalidateRect(hwnd, None, false);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            paint(hwnd);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == T_CLOCK => {
            arm_clock(hwnd);
            with(|a| if a.target == 1.0 { a.stats.sample() });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_ANIM => { anim_step(hwnd); LRESULT(0) }
        media::WM_MEDIA => { on_media(hwnd); LRESULT(0) }
        notify::WM_NOTIFY_CHANGED => {
            let fresh = with(|a| {
                a.notes = notify::list();
                let new = a.target != 1.0 && a.notes.iter().any(|n| n.time > a.seen_max);
                if new && !a.unread { a.unread = true; a.upulse = 0.0; }
                if a.target == 1.0 { a.seen_max = a.notes.iter().map(|n| n.time).max().unwrap_or(a.seen_max).max(a.seen_max); }
                if a.notes.is_empty() { a.unread = false; }
                new
            }).unwrap_or(false);
            if fresh { SetTimer(hwnd, T_UNREAD, 40, None); }
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == T_UNREAD => {
            if with(|a| { a.upulse += 0.04 / 0.8; a.upulse >= 3.0 }).unwrap_or(true) { let _ = KillTimer(hwnd, T_UNREAD); }
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        privacy::WM_PRIVACY => {
            let m = wp.0;
            with(|a| { a.pmask = m; if m != 0 { a.pshow = m; } a.pv_target = if m != 0 { 1.0 } else { 0.0 }; });
            if m != 0 { SetTimer(hwnd, T_PULSE, 50, None); } else { let _ = KillTimer(hwnd, T_PULSE); }
            kick(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == T_PULSE => { with(|a| a.pulse += 0.05); let _ = InvalidateRect(hwnd, None, false); LRESULT(0) }
        WM_TIMER if wp.0 == T_VIS => { vis_step(hwnd); LRESULT(0) }
        osd::WM_AUDIODEV => { with(|a| if let Some(l) = a._listen.as_mut() { l.bind() }); LRESULT(0) }
        osd::WM_VOLUME => { pill::refresh(); show_osd(hwnd, false, wp.0 as f32 / 1000.0, lp.0 != 0); LRESULT(0) }
        WM_POWERBROADCAST => {
            if let Some(pc) = osd::brightness_from(wp, lp) {
                pill::note_brightness(pc);
                // Windows sends the current value once on registration: don't pop up for that.
                if with(|a| std::mem::replace(&mut a.seen_brightness, true)).unwrap_or(true) { show_osd(hwnd, true, pc as f32 / 100.0, false); }
            }
            LRESULT(1)
        }
        WM_TIMER if wp.0 == T_OSD => {
            let _ = KillTimer(hwnd, T_OSD);
            with(|a| a.q_target = 0.0);
            kick(hwnd);
            LRESULT(0)
        }
        WM_FULLSCREEN => {
            // Collapse first so it comes back as the small notch.
            with(|a| a.fullscreen = wp.0 != 0);
            pill::fullscreen(wp.0 != 0);
            vis_arm(hwnd);
            if wp.0 != 0 { with(|a| { a.p = 0.0; a.target = 0.0; a.q = 0.0; a.q_target = 0.0 }); place(hwnd); }
            let _ = ShowWindow(hwnd, if wp.0 != 0 { SW_HIDE } else { SW_SHOWNOACTIVATE });
            LRESULT(0)
        }
        WM_SIZE => {
            with(|a| if let Some(g) = &a.gfx {
                let _ = g.rt.Resize(&D2D_SIZE_U { width: (lp.0 & 0xffff) as u32, height: ((lp.0 >> 16) & 0xffff) as u32 });
            });
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            with(|a| a.gfx = None);
            place(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_LBUTTONUP => { click(hwnd, lp); LRESULT(0) }
        WM_CLOSE => { PostQuitMessage(0); LRESULT(0) }
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) as u32 == WA_INACTIVE { set_target(hwnd, false); }
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => { set_target(hwnd, false); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
