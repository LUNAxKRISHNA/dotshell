# dotshell — Product Requirements

## 1. Summary
dotshell is a lightweight replacement shell layer for Windows 11, written in Rust. It replaces the taskbar with a top **notch**, a macOS-style **dock** and a bottom-right **status pill** with a control centre, in a Nothing-OS look: black, graphite and red with dot-matrix type. It keeps the native Windows Start menu.

## 2. Goals
- **Own look:** a coherent dot-matrix aesthetic across every surface.
- **Minimal cost:** ~15 MB RAM idle, ~0% CPU idle, no GPU driver load, no polling loops.
- **Useful at a glance:** time, media, privacy indicators and unread notifications in the notch.
- **Safe to remove:** quitting restores the Windows taskbar.

## 3. Non-goals
- Replacing the Start menu, system tray, or Explorer itself.
- Theming other apps.
- Multi-monitor layouts (v1 targets the primary display).

## 4. Users
One power user on a laptop (1920×1200, 125% scale) who wants a distinctive, battery-friendly desktop.

## 5. Features
| Area | Requirement | Status |
|---|---|---|
| Notch | Clock; expands on hover with stats, media, notifications | Done |
| Notch | Hidden in full-screen apps | Done |
| Media | Now playing (GSMTC), prev/play/next, progress, visualiser bars | Done |
| Privacy | Red camera / mic glyphs with pulse while in use; lists apps | Done |
| OSD | Volume and brightness changes shown in the notch | Done |
| Notifications | Red unread dot; newest 3 in expanded notch; Clear | Done |
| Dock | Pinned + running apps, previews, auto-hide except on desktop | Done |
| Dock | Glass right-click menu: new window, pin/unpin, close | Done |
| Dock | Drag to reorder, saved to `%APPDATA%\dotshell\dock.txt` | Done |
| Pill | Network, volume, battery; opens control centre | Done |
| Control centre | Wi-Fi, Bluetooth, Settings, Lock; volume and brightness sliders; battery | Done |
| System | Autostart at sign-in; `--quit`, `--restore-taskbar` | Done |
| Wallpaper | Matching dot-matrix wallpapers | Done |

## 6. Non-functional requirements
- Idle RAM ≤ 25 MB; idle CPU < 0.5%.
- Animation timers run only while something animates.
- Event-driven data sources only (WinRT/COM callbacks, window messages).
- Software Direct2D rendering.

## 7. Open items
- Hide Windows' native volume flyout.
- Setting to turn off notch stats.
- Verify brightness slider and autostart across reboots.
- Multi-monitor support.
