# dotshell

A tiny Nothing-OS-style shell for Windows 11, written in Rust: a top **notch**, a macOS-style **dock** and a **status pill** with a control centre. Black, graphite and red, with dot-matrix type. About 15 MB of RAM and ~0% CPU when idle.

![wallpaper](docs/wallpapers/main.png)

## Features
- **Notch:** clock, now playing with visualiser, camera/mic indicators, unread notifications, volume/brightness OSD. Hides in full screen.
- **Dock:** pinned and running apps, window previews, right-click menu, drag to reorder.
- **Control centre:** Wi-Fi, Bluetooth, volume, brightness, battery, Settings, Lock.
- Keeps the native Windows Start menu.

## Build
Requires Rust (stable, `x86_64-pc-windows-gnu` or `-msvc`).
```powershell
cargo build --release
```
Output: `target\release\dotshell.exe`.

## Run
```powershell
.\target\release\dotshell.exe
```
- `dotshell.exe --quit` closes it and restores the taskbar.
- `dotshell.exe --restore-taskbar` restores the taskbar if it was left hidden.

### Notifications (optional)
Reading notifications needs package identity. Sign `package\` as an MSIX with your own certificate, trust that certificate, copy `package\dotshell.exe.manifest` next to the exe, then:
```powershell
Add-AppxPackage -Path target\dotshell.msix -ExternalLocation target\release
```

### Autostart
Add a `dotshell` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` pointing to the exe.

## Docs
- [PRD](docs/PRD.md)
- [Design](docs/DESIGN.md)
- [Mockup](docs/mockups/shell-dot.html)

## Layout
```
crates/shell/src   the shell
package/           sparse MSIX manifest and assets
attic/             removed experiments and helper scripts
docs/              PRD, design, mockup, wallpapers
```
