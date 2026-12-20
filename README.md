<p align="center">
  <img src="docs/screens/banner.png" alt="dotshell" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/WINDOWS_11-000000?style=for-the-badge&logo=windows11&logoColor=white">
  <img src="https://img.shields.io/badge/RUST-000000?style=for-the-badge&logo=rust&logoColor=ff2b2b">
  <img src="https://img.shields.io/badge/RAM-~15_MB-ff2b2b?style=for-the-badge&labelColor=000000">
  <img src="https://img.shields.io/badge/IDLE_CPU-~0%25-ff2b2b?style=for-the-badge&labelColor=000000">
</p>

<p align="center"><code>● ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ●</code></p>

**dotshell** swaps the Windows taskbar for three quiet surfaces: a **notch** at the top, a **dock** at the bottom and a **status pill** in the corner. Everything is black, graphite and one red accent, with dot-matrix type. It runs as a single small Rust process with no polling and no GPU load.

<p align="center">
  <img src="docs/screens/demo.gif" alt="dotshell demo: volume in the notch, then the control centre" width="100%">
</p>

<p align="center"><sub>VOLUME SHOWS IN THE NOTCH · THE PILL OPENS THE CONTROL CENTRE</sub></p>

<p align="center">
  <img src="docs/screens/desktop.png" alt="dotshell desktop" width="100%">
</p>

## `●` The notch

<img src="docs/screens/notch.png" alt="notch" align="right" width="330">

- Dot-matrix clock that stays still: no jitter.
- **Now playing** from any app, with ⏮ ⏯ ⏭ and live visualiser bars.
- **Red camera and mic glyphs** that pulse while anything uses them.
- **Red unread dot** for new notifications; hover to read the latest three.
- Volume and brightness changes show here instead of a pop-up.
- Hides itself in full-screen apps.

<br clear="right">

## `●` The dock

<img src="docs/screens/dock.png" alt="dock" align="right" width="330">

- Pinned and running apps on a glass shelf, with a red dot under open ones.
- Hover for window previews.
- Right-click for a matching glass menu: new window, pin, close.
- **Drag to reorder.** The order is saved.
- Tucks away when a window covers it; always there on the desktop.

<br clear="right">

## `●` Pill and control centre

<img src="docs/screens/control-centre.png" alt="control centre" align="right" width="300">

- The pill shows network, volume and battery at a glance.
- Click it for Wi-Fi, Bluetooth, Settings and Lock.
- Dot sliders for **volume** and **brightness**.
- Battery state, with a shortcut to power settings.

The native Windows Start menu stays as it is.

<br clear="right">

## `○` How light is it?

| | |
|---|---|
| Memory | **~15 MB** idle |
| CPU | **~0%** idle |
| Rendering | Direct2D software: no GPU driver loaded |
| Updates | Event-driven: WinRT and COM callbacks, no polling |
| Animation | Timers run only while something moves |

## `○` Build and run

Needs [Rust](https://rustup.rs) (stable).

```powershell
cargo build --release
.\target\release\dotshell.exe
```

| Command | Does |
|---|---|
| `dotshell.exe` | Starts the shell and hides the taskbar |
| `dotshell.exe --quit` | Closes it and brings the taskbar back |
| `dotshell.exe --restore-taskbar` | Brings the taskbar back if it was left hidden |

**Autostart:** add a `dotshell` value pointing at the exe under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

<details>
<summary><b>Notifications in the notch (optional)</b></summary>

<br>

Windows only lets packaged apps read notifications, so dotshell registers as a *sparse* MSIX package that points at your build folder.

1. Make a code-signing certificate with subject `CN=dotshell` and trust it (Local Machine → Trusted People).
2. Pack and sign `package\` as `target\dotshell.msix`.
3. Copy `package\dotshell.exe.manifest` next to `dotshell.exe`.
4. Register it:
   ```powershell
   Add-AppxPackage -Path target\dotshell.msix -ExternalLocation target\release
   ```
5. Start dotshell and allow notification access when Windows asks.

</details>

## `○` Inside

```
crates/shell/src
├─ main.rs       notch, app state, startup
├─ dock.rs       dock, previews, drag to reorder
├─ apps.rs       pinned apps, icons
├─ taskbar.rs    hides and restores the taskbar
├─ pill.rs       pill and control centre
├─ status.rs     Wi-Fi, Bluetooth, network, brightness
├─ media.rs      now playing (GSMTC)
├─ osd.rs        volume, audio meter, device changes
├─ privacy.rs    camera and mic in use
├─ notify.rs     notification listener
├─ menu.rs       glass context menu
└─ dotfont.rs    dot-matrix digits
```

More in the [**PRD**](docs/PRD.md), the [**design notes**](docs/DESIGN.md) and the [**HTML mockup**](docs/mockups/shell-dot.html). Wallpapers are in [`docs/wallpapers`](docs/wallpapers).

<p align="center"><code>● ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ○ ●</code></p>
