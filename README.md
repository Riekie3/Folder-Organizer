# <img src="assets/app-icon.png" width="36" height="36" align="center" alt="GlassFolders Icon"/> GlassFolders

Phone-style app folders on your real Windows 11 desktop, with a Liquid Glass popup.  
Created & maintained by **[Rie-Sources](https://rie-sources.com/)**.

> **Status: `v2.0.1`.** Rebuilt in Rust. Built for Windows 11 (tested on 25H2). 563 automated tests pass, Explorer recovery is event-driven, and there is nothing else to install. See [docs/VISUAL-PARITY-PLAN.md](docs/VISUAL-PARITY-PLAN.md) for how the look was matched to the design target and [docs/KNOWN-ISSUES.md](docs/KNOWN-ISSUES.md) for what hasn't been tested.

![GlassFolders Desktop Experience](docs/screenshots/hero-desktop.png)

---

## Install

1. Download `GlassFolders-Setup-v<version>.exe` from the [latest release](https://github.com/Riekie3/Folder-Organizer/releases/latest).
2. Run it. It installs for your account only and needs no administrator rights or other software.
3. Tick **Start GlassFolders when Windows starts** if you want it to run after sign-in.

**Updating:** GlassFolders checks GitHub once a day and asks before updating. You can also run **Settings > About > Check for updates**, or run the new setup over the old one. Your folders, settings and icons are kept, and 2.0 installs over 1.4.0 and earlier.

**Portable use:** put an empty file named `portable.flag` next to `GlassFolders.exe`. It then keeps all its data in a `data` folder beside it.

---

## Screenshots

> These are pictures of version 2.0.1 made by the app itself: `GlassFolders.exe --render-samples <folder>` draws each window with the app's own code, over a neutral wallpaper it draws itself (no personal or third-party picture). They are not captures of a live screen. The folders and items are Windows' own programs on a throw-away config. The captures taken from 1.4.0 are in `docs/screenshots/dotnet-1.4.0/`.

| Liquid Glass Folder Popup | Settings Dashboard |
|:---:|:---:|
| ![Liquid Glass Folder Popup](docs/screenshots/folder-popup.png) | ![Settings Dashboard](docs/screenshots/settings.png) |
| *Folder popup with app icons, pagination, and category glyph* | *Glass sidebar navigation with full personalization, layout, and recovery controls* |

| Folder Appearance Customization | Granular Animation Controls |
|:---:|:---:|
| ![Folder Customization Dialog](docs/screenshots/folder-customization.png) | ![Animation Controls](docs/screenshots/settings-animations.png) |
| *Real-time vector preview, dual-stop color gradients, and category glyph picker* | *8 independent category toggles, speed slider, and Windows reduced-motion sync* |

| Change Icon Menu | About |
|:---:|:---:|
| ![Change Icon Menu](docs/screenshots/change-icon-menu.png) | ![About](docs/screenshots/settings-about.png) |
| *A picture beside each folder glyph, with the plain folder first* | *Version, update check and publisher* |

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
- **Ultra-Lightweight & Zero-Polling:** no processor use when idle, and about 22 MB of private memory with four folders (about 40 MB after opening popups).
- **System Tray Integration:** Runs quietly in the notification area; no taskbar button.

> **Safety Guarantee:** Removing an item or deleting a folder from GlassFolders **never** deletes the original application or file from your computer.

---

## Technical Architecture

- **App:** one native `GlassFolders.exe` in Rust, drawn with Direct2D and DirectWrite, with Per-Monitor-V2 DPI awareness. It needs no runtime.
- **Platform:** Windows 11 (22H2, 23H2, 24H2, 25H2+) and Windows 10 64-bit.
- **Glass:** Each time a popup opens, the area behind it is captured once, blurred and painted into the card. The capture stays in memory until the popup closes and is never saved. There is no continuous screen capture.
- **Packaging:** Inno Setup per-user installer (`{localappdata}\Programs\GlassFolders`, no administrator privileges required), or a portable copy with a `portable.flag` file. New versions install over the existing copy, close the running app cleanly, remove the files of older versions, and keep your folders and settings; no uninstall is needed first.

---

## Rebuilt in Rust

Version 2.0 replaces the .NET app with a native one. It looks and works the same.

| Same PC, four folders | 1.4.0 (.NET) | 2.0 (Rust) |
|---|---:|---:|
| Private memory, idle | 72 MB | 22 MB |
| Start until folders appear | 1.4–1.6 s | 0.5–0.7 s |
| Handles, idle | 805 | 340 |
| Needs | .NET 10 | nothing |

How this was measured, and the rest of the numbers, are in the [Performance Report](docs/PERFORMANCE.md).

**To update from 1.4.0**, choose **Update now** in the app or run the new setup over the old version. Your folders, settings, positions, icons and backups are kept.

The .NET source stays in `src/` for reference. Releases are built from `rust/`.

---

## Building from Source

Requires Windows 11, [Rust](https://rustup.rs/) and the Visual Studio C++ build tools.

```powershell
# Clone the repository
git clone https://github.com/Riekie3/Folder-Organizer.git
cd "Folder-Organizer\rust"

# Run the tests (one of them moves the mouse for a moment)
cargo test --workspace

# Build and start a development copy, which keeps its own folders and settings
cargo build --release -p gf-app
.\target\release\GlassFolders.exe

# Build the released app, which uses your real folders and settings
cargo build --release -p gf-app --features final-identity
```

---

## Documentation

- [User Guide](docs/USER-GUIDE.md) — Shortcut management, appearance customization, and settings.
- [Architecture Documentation](docs/ARCHITECTURE.md) — Window hierarchy, Progman ownership, and DWM composition details (written for the .NET app; the Rust parts are in [rust/README.md](rust/README.md)).
- [Backup & Restore Guide](docs/BACKUP-RESTORE.md) — Portable ZIP schema, zip safety, and path relinking.
- [Performance Report](docs/PERFORMANCE.md) — 2.0.0 against 1.4.0: start time, memory, handles, popup speed and idle use. The 1.4.0 report is [here](docs/PERFORMANCE-DOTNET-1.4.0.md).
- [Plan: change an item's icon](docs/PLAN-ITEM-ICONS.md) — How custom item icons were planned and built, the recommended size, and what is left.
- [Rust rebuild](rust/PROGRESS.md) — What was built, how it was compared with 1.4.0, and what differs. The original plan is in [docs/PLAN-RUST-REBUILD.md](docs/PLAN-RUST-REBUILD.md).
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
