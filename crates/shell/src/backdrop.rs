//! Rounded frosted glass behind a window, drawn by Windows' compositor.
//! The system's blurred backdrop (the one acrylic uses) is clipped to a rounded rectangle,
//! tinted dark, with a hairline border. The compositor does all of it on the GPU in its own
//! process; this window never draws anything itself.

use windows::core::*;
use windows::Foundation::Numerics::Vector2;
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Backdrop {
    pub hwnd: HWND,
    _queue: DispatcherQueueController,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    clip: CompositionRoundedRectangleGeometry,
    edge: CompositionRoundedRectangleGeometry,
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_NCHITTEST { return LRESULT(HTTRANSPARENT as isize); }
    DefWindowProcW(h, m, w, l)
}

impl Backdrop {
    pub unsafe fn new(hinst: HINSTANCE, tint_alpha: u8) -> Result<Self> {
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hinst, lpszClassName: w!("dotshell.glass"), ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("dotshell.glass"), w!("dotshell glass"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None,
        )?;
        // Lets the compositor's host backdrop brush see what is behind this window.
        let on = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(17) /* DWMWA_USE_HOSTBACKDROPBRUSH */, &on as *const _ as _, 4);
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);

        let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?;
        let comp = Compositor::new()?;
        let interop: ICompositorDesktopInterop = comp.cast()?;
        let target = interop.CreateDesktopWindowTarget(hwnd, false)?;

        let root = comp.CreateContainerVisual()?;
        let full = Vector2 { X: 1.0, Y: 1.0 };

        let blur = comp.CreateSpriteVisual()?;
        blur.SetBrush(&comp.CreateHostBackdropBrush()?)?;
        blur.SetRelativeSizeAdjustment(full)?;

        let tint = comp.CreateSpriteVisual()?;
        tint.SetBrush(&comp.CreateColorBrushWithColor(Color { A: tint_alpha, R: 16, G: 16, B: 16 })?)?;
        tint.SetRelativeSizeAdjustment(full)?;

        let clip = comp.CreateRoundedRectangleGeometry()?;
        root.SetClip(&comp.CreateGeometricClipWithGeometry(&clip)?)?;

        // hairline border, drawn just inside the edge
        let edge = comp.CreateRoundedRectangleGeometry()?;
        let shape = comp.CreateSpriteShapeWithGeometry(&edge)?;
        shape.SetStrokeBrush(&comp.CreateColorBrushWithColor(Color { A: 38, R: 255, G: 255, B: 255 })?)?;
        shape.SetStrokeThickness(1.0)?;
        let border = comp.CreateShapeVisual()?;
        border.Shapes()?.Append(&shape)?;
        border.SetRelativeSizeAdjustment(full)?;

        let kids = root.Children()?;
        kids.InsertAtTop(&blur)?;
        kids.InsertAtTop(&tint)?;
        kids.InsertAtTop(&border)?;
        target.SetRoot(&root)?;

        Ok(Self { hwnd, _queue: queue, _target: target, root, clip, edge })
    }

    /// Size in pixels and corner radius in pixels.
    pub fn set_shape(&self, w: f32, h: f32, r: f32) -> Result<()> {
        self.root.SetSize(Vector2 { X: w, Y: h })?;
        self.clip.SetSize(Vector2 { X: w, Y: h })?;
        self.clip.SetCornerRadius(Vector2 { X: r, Y: r })?;
        self.edge.SetOffset(Vector2 { X: 0.5, Y: 0.5 })?;
        self.edge.SetSize(Vector2 { X: w - 1.0, Y: h - 1.0 })?;
        self.edge.SetCornerRadius(Vector2 { X: r - 0.5, Y: r - 0.5 })?;
        Ok(())
    }
}
