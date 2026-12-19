# <img src="assets/app-icon.png" width="36" height="36" align="center" alt="GlassFolders Icon"/> GlassFolders

Phone-style app folders on your real Windows 11 desktop, with a Liquid Glass popup.  
Created & maintained by **[Rie-Sources](https://rie-sources.com/)**.

> **Status: `v1.4.0`.** Built for Windows 11 (tested on 25H2). 335/335 automated tests pass, Explorer recovery is event-driven, and there are no runtime dependencies beyond .NET 10. See [docs/VISUAL-PARITY-PLAN.md](docs/VISUAL-PARITY-PLAN.md) for how the look was matched to the design target and [docs/KNOWN-ISSUES.md](docs/KNOWN-ISSUES.md) for what hasn't been tested.

![GlassFolders Desktop Experience](docs/screenshots/hero-desktop.png)

---

## Screenshots

> These are real captures of the running app. `tools/ScreenshotCapture` fills the screen with a neutral wallpaper it draws itself (no personal or third-party picture), opens the real windows on it and reads the pixels back from the screen, so the glass is the real glass. The folders and items are Windows' own programs on a throw-away config. Nothing is drawn to imitate the app, and the taskbar is left out of the first image.

| Liquid Glass Folder Popup | Settings Dashboard |
|:---:|:---:|
| ![Liquid Glass Folder Popup](docs/screenshots/folder-popup.png) | ![Settings Dashboard](docs/screenshots/settings.png) |
| *Folder popup with app icons, pagination, and category glyph * | *Glass sidebar navigation with full personalization, layout, and recovery controls* |

| Folder Appearance Customization | Granular Animation Controls |
|:---:|:---:|
| ![Folder Customization Dialog](docs/screenshots/folder-customization.png) | ![Animation Controls](docs/screenshots/settings-animations.png) |
| *Real-time vector preview, dual-stop color gradients, and category glyph picker* | *8 independent category toggles, speed slider, and Windows reduced-motion sync* |

---

## Overview

**GlassFolders** brings the mobile home-screen folder experience to Windows 11 without hacky overlays or third-party bloat. Folders like *Work*, *Games*, *Media*, and *Utilities* sit directly on your desktop layer alongside standard icons. Clicking a folder opens a frosted glass panel displaying real application icons, shortcuts, and files.

- **Native Desktop Integration:** Each folder is a small, borderless Progman-owned window pinned below normal applications. Desktop rubber-band selection, desktop icons, and Win+D ("Show Desktop") continue to work seamlessly.
- **Liquid Glass Interface:** Frosted popup with smooth rounded corners, a tint that adapts to your wallpaper, light rims and customizable vector category glyphs. Settings, menus and dialogs use the same glass, with a light and a dark theme and Appearance sliders for transparency, blur, border, shadow and corners. The popup takes its glass from the wallpaper behind it, so it is bright and milky blue over light or blue wallpapers and deeper over dark ones. It follows the design target closely in layout and size; the parity plan lists where it differs.
- **Automated Explorer Recovery:** Event-driven state machine (`Healthy → ShellLost → WaitingForShell → Reattaching → Verifying`) automatically recovers desktop surfaces with exponential backoff on Explorer crashes, taskbar recreation, session locks, and power resumes.
- **Multi-Monitor Layouts:** Position math uses work-area relative fractions and persistent monitor identities. When a secondary screen is unplugged, folders gracefully displace to the primary monitor and return to their home screen when reconnected.
- **Portable Backup & Restore:** Self-contained `.zip` backup format holding your folders, settings, cached icons and custom folder pictures, with SHA-256 manifests, automated rolling pre-restore backups (max 10), collision-free merge mode, and intelligent path relinking for cross-PC migration.
- **Desktop Folders:** solid coloured folders with white glyphs, or a Glass style, in three sizes, or with your own picture. New folders take free cells of the desktop icon grid, never an icon's spot, and a frosted plate made from your wallpaper lights up the open folder. Dragging a folder lifts it with a soft shadow and lets it settle into its grid cell on release.
- **Large Popup:** A 4 × 2 grid with page dots, an expand button, and configurable columns and rows. It is drawn at 70 % of the reference size (about 605 × 375 DIP) and shrinks further on small screens. It grows out of the clicked folder. Transparency, blur and border in Settings change its glass. Arrow keys move focus between icons (Home/End jump to the first and last), and with no icon focused Left/Right and Home/End still turn pages; Enter opens the focused icon.
- **Drag to Reorder:** Press and drag an icon inside a folder popup to move it. The icon lifts under the pointer, the other icons slide aside to show where it will land, and it settles into the cell on release; the order is saved. Holding the icon at the left or right edge of the grid, or over a page dot, turns the page after a moment so items can move between pages. You can also drag files in from Explorer or the desktop to add them.
- **Custom Item Icons:** Right-click an item in a folder and choose **Change icon...** to show your own picture instead of the icon Windows gives it, or **Reset icon** to go back. **Recommended: a square PNG, 256 x 256 px, with a transparent background** (128 x 128 px is the smallest that looks good; PNG, ICO, JPG, BMP, GIF and TIFF up to 2 MB are accepted). GlassFolders keeps its own copy, so moving the original does not break the icon, and chosen icons are included in backups. Picking an icon out of an `.exe` or `.dll` is not available yet.
- **Updates:** GlassFolders checks GitHub once a day for a newer version and, only when you agree, downloads it, verifies its checksum and installs it. This is the one time the app uses the network; you can turn the check off in Settings.
- **Animation Controls:** Master toggle, Windows reduced-motion (`SPI_GETCLIENTAREAANIMATION`) compliance, speed slider (0.5×–2.0×), and 8 category switches. Folder tiles and the popup both animate.
- **Ultra-Lightweight & Zero-Polling:** 0.00% idle CPU overhead, no periodic timer wakeups, and automated working set memory trimming (~50–65 MB typical).
- **System Tray Integration:** Runs quietly in the notification area; no taskbar button.

> **Safety Guarantee:** Removing an item or deleting a folder from GlassFolders **never** deletes the original application or file from your computer.

---

## Technical Architecture

- **Runtime:** .NET 10 (LTS) WPF with Per-Monitor-V2 DPI awareness.
- **Platform:** Windows 11 (22H2, 23H2, 24H2, 25H2+) and Windows 10 64-bit.
- **Glass:** Each time a popup opens, the area behind it is captured once, blurred and painted into the card. The capture stays in memory until the popup closes and is never saved. There is no continuous screen capture.
- **Packaging:** Inno Setup per-user installer (`{localappdata}\Programs\GlassFolders`, no administrator privileges required) and standalone portable ZIP distribution. New versions install over the existing copy, close the running app cleanly, and keep your folders and settings; no uninstall is needed first.

---

## Planned: Rust Rebuild

A native Rust version is **planned, not started**. The full plan is in [docs/PLAN-RUST-REBUILD.md](docs/PLAN-RUST-REBUILD.md).

- **Why:** lower memory use (target under 40 MB private memory, against about 142 MB today), faster start, and one small `GlassFolders.exe` with no .NET runtime to install.
- **How:** direct Windows APIs with Direct2D drawing. The frosted glass is ported from the current code line by line, so the look stays the same.
- **Your data carries over:** the Rust version reads and writes the same folders, settings, layout, icon cache and backup files.
- **Where:** the work happens in a `rust/` folder on the `rust-rebuild` branch. Until the Rust version has been reviewed and approved, the C# app on `main` stays the released product, and the Rust builds use their own names and data folders so they cannot touch an installed copy.
- **Progress:** tracked in `rust/PROGRESS.md` on that branch, with two review stops: after a small working version (one folder and its popup), and when everything is built.

---

## Building from Source

Requires Windows 11 and the **.NET 10 SDK**.

```powershell
# Clone the repository
git clone https://github.com/Riekie3/Folder-Organizer.git
cd "Folder-Organizer"

# Build solution in Release mode
dotnet build GlassFolders.sln --configuration Release -warnaserror

# Run the test suite (335 tests)
dotnet test GlassFolders.sln --configuration Release

# Launch GlassFolders
.\src\GlassFolders.App\bin\Release\r\net10.0-windows\GlassFolders.exe
```

---

## Documentation

- [User Guide](docs/USER-GUIDE.md) — Shortcut management, appearance customization, and settings.
- [Architecture Documentation](docs/ARCHITECTURE.md) — Window hierarchy, Progman ownership, and DWM composition details.
- [Backup & Restore Guide](docs/BACKUP-RESTORE.md) — Portable ZIP schema, zip safety, and path relinking.
- [Performance & Stability Report](docs/PERFORMANCE.md) — Benchmarks, working set metrics, and idle CPU analysis.
- [Plan: change an item's icon](docs/PLAN-ITEM-ICONS.md) — How custom item icons were planned and built, the recommended size, and what is left.
- [Plan: rebuild in Rust](docs/PLAN-RUST-REBUILD.md) — Step-by-step plan for a native Rust version, the data it must stay compatible with, and the review stops.
- [Known Issues & Quirks](docs/KNOWN-ISSUES.md) — Windows 11 25H2 desktop behavior and workarounds.
- [Changelog](CHANGELOG.md) — Complete milestone release history.
- [Development Log](DEVLOG.md) — Phase-by-phase implementation journal.

---

## Credits & Publisher

- **Publisher / Creator**: [Rie-Sources](https://rie-sources.com/)
- **Website**: [https://rie-sources.com/](https://rie-sources.com/)

<p align="center">
  <img src="docs/screenshots/settings-about.png" width="700" alt="About GlassFolders - Developed by Rie-Sources"/>
</p>

---

## License

GlassFolders is open-source software licensed under the [MIT License](LICENSE). Copyright © 2026 [Rie-Sources](https://rie-sources.com/).
