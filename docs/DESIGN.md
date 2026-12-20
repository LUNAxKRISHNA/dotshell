# dotshell — Design

## Visual language
- **Palette:** black `#000`, graphite `#1a1a1a`–`#2a2a2a`, white text, red `#ff2b2b` accent for "on", alerts and live state.
- **Type:** custom dot-matrix font (`dotfont.rs`) for the clock and numbers; Segoe UI / Segoe Fluent Icons for labels and glyphs.
- **Surfaces:** acrylic glass, large radii, thin graphite borders.
- **Mockup:** [`mockups/shell-dot.html`](mockups/shell-dot.html). Wallpapers in [`wallpapers/`](wallpapers/).

## Surfaces
### Notch (top centre)
- **Mini:** clock, with camera/mic glyphs on the left, visualiser bars on each side while media plays and a red unread dot on the right.
- **Expanded (hover):** CPU/RAM/network stats, a Now Playing card with controls, the 3 newest notifications with Clear, and the apps using the camera/mic.
- Volume and brightness changes briefly show as an OSD.

### Dock (bottom centre)
Pinned apps, then running ones. Hover shows window previews; right-click opens a glass menu; drag reorders. Auto-hides except on the desktop.

### Pill and control centre (bottom right)
The pill shows network, volume and battery. Click to open the control centre: Wi-Fi, Bluetooth, Settings and Lock tiles, dot sliders for volume and brightness, and battery status.

## Architecture
One Rust process (`crates/shell`), Win32 popup windows, Direct2D **software** render targets + DirectWrite.

| Module | Role |
|---|---|
| `main.rs` | Notch window, app state, timers, startup |
| `dock.rs`, `apps.rs`, `taskbar.rs` | Dock, pinned list, window tracking, hiding the taskbar |
| `pill.rs`, `status.rs` | Pill, control centre, radios/network/brightness |
| `media.rs` | GSMTC media sessions |
| `osd.rs` | Volume endpoint, peak meter, device changes |
| `privacy.rs` | Camera (MF sensor monitor) and mic (capture sessions) |
| `notify.rs` | UserNotificationListener |
| `menu.rs` | Glass context menu |
| `backdrop.rs`, `dotfont.rs`, `stats.rs` | Glass backdrop, dot font, stats |

Background threads post `WM_APP+n` messages to the notch; there is no polling. Animation timers (visualiser 33 ms, pulse 50 ms) run only while active.

## Package identity
Notifications need package identity, so dotshell is registered as a sparse MSIX package (`package/AppxManifest.xml`) pointing at `target/release`, signed with a self-signed certificate trusted locally.
