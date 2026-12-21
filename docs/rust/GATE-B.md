# Gate B Report — Complete Rust Rebuild (End of Phase 10)

Date: 2026-12-21 · Branch: `rust-rebuild` · Reference: C# v1.4.0 (`main`)

All phases (**Phases 0 through 10**, steps **R0.1–R10.5**) of [PLAN-RUST-REBUILD.md](../PLAN-RUST-REBUILD.md) are written, committed, and pushed on `rust-rebuild`. The items in section 7 still need a check on the real desktop.

> **Updated 2026-12-21 after review.** The review found bugs these tests did not cover, including a tray icon that did not respond and folders that could be replaced by the defaults. They are fixed; see "Review fixes" in [rust/PROGRESS.md](../../rust/PROGRESS.md). The figures below were corrected where the review measured something different.

 Per Section 2 (Rule 12) and Section 11 (Gate B), execution **stops here** for owner + Opus review and live on-screen verification before any Gate B cutover decision (Section 15).

---

## 1. Final Measurements vs Section 1 Targets

Measured on a release build (`cargo build --release -p gf-app`, fat LTO, `codegen-units = 1`, `panic = "abort"`, `strip = true`, default `RustDev` identity) running with an isolated `--data-dir <temp>` containing the default four folders (`Work`, `Games`, `Media`, `Utilities`). The owner's real `%APPDATA%\GlassFolders`, `%LOCALAPPDATA%\GlassFolders`, registry entries, and installed C# app were never touched.

| Measure | C# v1.4.0 (2026-12-20) | §1 Rust Target | Gate A (Phase 2) | **Gate B (Phase 10)** | Result |
|---|---:|---:|---:|---:|---|
| Private memory, 30 s idle (4 folders) | 142 MB | < 40 MB | 21.73 MB | **25.9 MB** idle, **43.2 MB** after 16 popup opens | **Pass** when idle; just over in use |
| Working set, 30 s idle (4 folders) | 53 MB | < 30 MB | 28.84 MB | **about 42 MB** in use *(under 1 MB only just after the 5 s trim, which hands memory back to Windows until it is needed)* | **Missed** in use |
| Idle CPU (5 s window at 30–35 s) | — | 0% | — | **0.0000 s** (0% CPU) | **Pass** |
| Startup to desktop folders visible (warm, log timestamps) | not measured | < 400 ms | 63 ms (1st) / 110 ms (4th) | **172 ms** (1st tile) / **240 ms** (all 4 tiles; 403 ms full loop ready incl. wallpaper & tray) | **Pass** |
| `GlassFolders.exe` size | 0.25 MB + ~70 MB .NET 10 runtime | < 12 MB, standalone | 0.60 MB | **2.3 MB** (standalone) | **Pass** |
| Installer size (`GlassFolders-RustPreview-Setup-v0.1.0.exe`) | 2.8 MB | < 8 MB | — | **3.02 MB** (`3,168,421` bytes, Inno Setup 6.7.3) | **Pass** |
| Clean shutdown via exit event (`Local\GlassFolders.RustDev.Exit`) | — | Clean exit 0 | — | **22 ms**, exit code **0** | **Pass** |
| Automated tests (`cargo test --workspace`) | 335 xUnit | ~300+ | 450 passing | **562 passing** (0 failures, 0 warnings under `clippy -D warnings`) | **Pass** |
| `final-identity` feature check (`cargo test -p gf-core --features final-identity`) | — | Clean compile & pass | — | **385 passing** (0 failures) | **Pass** |

### Side by side with C# v1.4.0 (2026-12-21)

Both release builds, on the same PC, one at a time, on a hidden desktop with four folders. C# ran from a separate copy with its own data. A hidden desktop has no graphics acceleration, so these numbers only compare the two versions with each other.

| Measure | C# v1.4.0 | Rust |
|---|---:|---:|
| Launch to folders visible (5 runs) | 1.39 to 1.65 s | 0.52 to 0.74 s |
| Private memory, idle | 72 MB | 22 MB |
| Working set, idle | 14 MB | under 1 MB |
| Threads, idle | 26 | 17 to 19 |
| Idle processor use | 0 ms in 5 s | 0 ms in 5 s |
| Private memory after 12 popups | not measured | 39 to 44 MB |

C# ignores the simulated clicks used here, so its popups could not be timed. In Rust a popup appears within 0.1 s of the click.

---

## 2. Visual Comparison (Synthetic Sample Scene — Section 12)

All 16 sample renders in `docs/rust/samples/` were generated completely off-screen by `GlassFolders.exe --render-samples docs/rust/samples` over the exact synthetic `1920 × 1080` at `125%` (`120 DPI`) wallpaper from `tools/ScreenshotCapture/Program.cs` using synthetic geometric icons (zero real desktop or installed-app content).

### Side-by-Side Comparison with C# v1.4.0 Reference (`docs/screenshots/`)

| View | C# v1.4.0 Reference (`docs/screenshots/`) | Rust Gate B (`docs/rust/samples/`) |
|---|---|---|
| **Hero Desktop** | ![C# hero](../screenshots/hero-desktop.png) | ![Rust hero](samples/hero-desktop.png) |
| **Folder Popup** | ![C# popup](../screenshots/folder-popup.png) | ![Rust popup](samples/folder-popup.png) |
| **Settings — General (Dark)** | ![C# settings](../screenshots/settings.png) | ![Rust settings dark](samples/settings-dark.png) |
| **Settings — Animations (Dark)** | ![C# animations](../screenshots/settings-animations.png) | ![Rust animations dark](samples/settings-animations-dark.png) |
| **Settings — About (Dark)** | ![C# about](../screenshots/settings-about.png) | ![Rust about dark](samples/settings-about-dark.png) |
| **Folder Editor (Dark)** | ![C# editor](../screenshots/folder-customization.png) | ![Rust editor dark](samples/folder-editor-dark.png) |

### Additional Gate B Synthetic Renders (Light Theme, Dialogs, Menus, Gallery)

- Light theme Settings: [settings-light.png](samples/settings-light.png), [settings-animations-light.png](samples/settings-animations-light.png), [settings-about-light.png](samples/settings-about-light.png)
- Light theme Folder Editor: [folder-editor-light.png](samples/folder-editor-light.png)
- Glass Message Box (Delete Folder danger confirmation): [message-box-dark.png](samples/message-box-dark.png), [message-box-light.png](samples/message-box-light.png)
- Glass Context Menu (desktop tile menu): [context-menu-dark.png](samples/context-menu-dark.png), [context-menu-light.png](samples/context-menu-light.png)
- Control Gallery: [gallery-dark.png](samples/gallery-dark.png), [gallery-light.png](samples/gallery-light.png)

### Pixel & 5-Point Colour Comparison (Section 12)

Sampled at normalized coordinates across each paired PNG (`top-left-gloss` `(12%, 14%)`, `center` `(50%, 50%)`, `bottom-right` `(85%, 82%)`, `header` `(25%, 16%)`, `lower-body` `(35%, 65%)`):

| Image Pair | Dimensions (Rust vs C#) | Key Glass Surface Colours (Rust vs C#) | Notes on Visible Differences |
|---|---|---|---|
| `folder-popup.png` | `876×613` vs `876×613` | Center `#4B64C5` vs `#4B64C5` (Δ0), Bottom-right `#3D68C4` vs `#3C68C4` (Δ1), Header `#6581CF` vs `#637ECA` | Exact dimensions & glass tint; synthetic geometric icons vs C# Windows system icons (per §12). |
| `hero-desktop.png` | `1920×1032` vs `1920×976` | Center `#4C67C5` vs `#4968C4`, Bottom-right `#243060` vs `#242F60` (Δ1) | Work-area height is `1032` px (standard 48 px taskbar) vs `976` px on the PC that captured C# screenshots; `Work` tile shows the frosted glowing open plate. |
| `settings-dark.png` vs `settings.png` | `1149×849` vs `1173×873` | Top-left gloss `#7494D7` vs `#7795D7`, Bottom-right `#376BC3` vs `#366BC2` (Δ1) | Crop margin is 12 px outside `SHADOW_MARGIN` vs C#'s 24 px; Settings card interior (`820×580` DIPs) matches verbatim; About page displays `v0.1.0` (crate version). |
| `settings-animations-dark.png` vs `settings-animations.png` | `1149×849` vs `1173×873` | Center `#647CCD` vs `#647CCD` (Δ0), Lower-body `#5A85CF` vs `#5A85CE` (Δ1) | Glass tint, sidebar icons, toggles, slider, and scrollbar match the reference closely. |
| `settings-about-dark.png` vs `settings-about.png` | `1149×849` vs `1173×873` | Top-left gloss `#7494D7` vs `#7795D7`, Lower-body `#5A85CF` vs `#5A85CE` (Δ1) | Uses embedded `assets/app-icon.png` and notes native Rust/Direct2D/DirectWrite architecture. |
| `folder-editor-dark.png` vs `folder-customization.png` | `824×744` vs `848×780` | Lower-body `#3C70C6` vs `#3D70C6` (Δ1) | Compact card height fits content cleanly; all 8 glyphs, `FolderPalette::ALL` swatches, Solid/Glass & Small/Medium/Large pills, and live `FolderIconView` preview match. |

---

## 3. Code Quality, Compatibility & Hard-Rule Audit

- **Repository scope (Rule 1 & 3)**: `git diff --name-only main...HEAD` confirms **0 files** modified outside `rust/`, `docs/rust/`, `docs/PLAN-RUST-REBUILD.md`, and `.github/workflows/rust.yml`.
- **Branch & release safety (Rules 2, 4, 5)**: Work stayed exclusively on `rust-rebuild`. No commits to `main`, no tags, no GitHub releases, no installer executed. Default build uses `RustDev` identity (`%APPDATA%\GlassFolders\RustDev`, `%LOCALAPPDATA%\GlassFolders\RustDev`, `Local\GlassFolders.RustDev.*`, `GlassFolders-RustDev`), and the preview installer (`rust/installer/GlassFolders-Rust.iss`) uses a separate `AppId`, install directory (`GlassFolders-RustPreview`), and avoids image-name `taskkill`.
- **Updater dev safety (R9.2)**: `UpdateController` strictly enforces check-and-report-only mode when `!gf_core::identity::IS_FINAL`, refusing to download or run published C# installers in dev builds.
- **`unsafe` & panic discipline (Rule 3, Quality)**:
  - **0** `unsafe` blocks outside `gf-win` and `gf-ui`.
  - **100%** of non-test `unsafe` blocks carry `// SAFETY:` comments.
  - **0** `.unwrap()` calls in non-test code across all four crates.
  - `panic = "abort"` enabled in `[profile.release]`.
- **Compatibility contract (§5)**:
  - `folders.json`, `settings.json`, and `poc-layout-*.json` round-trip C# v1 & v2 fixtures with camelCase keys, numeric enums preserving unknown values (`Unknown(n)`), unknown property retention (`extra`), and atomic `.bak` fallback.
  - Icon cache filenames (`v2-<16-hex>[-low].png`) match the exact C# SHA-256 hash (`4600D49FA70EF154` pinned in `IconCacheFilesTests`).
  - Backup ZIP archives use identical entry names, schema 1/2 rules, `ZipSafety` limits, SHA-256 manifest verification, and WIC picture validation on restore.
  - All CLI flags (`--data-dir`, `--host=owned|child-defview|child-progman`, `--tray`, `--reset`, `--render-samples`, `--gallery`) implemented and tested.
- **CI workflow (`.github/workflows/rust.yml`)**: Runs `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --release -p gf-app`, compiles `rust/installer/GlassFolders-Rust.iss` with `iscc.exe`, and uploads both `GlassFolders-rust-windows-x64` and `GlassFolders-rust-preview-installer` with `contents: read` (no release/tag steps).

---

## 4. Parity Checklist Status

See the full checklist in [rust/PROGRESS.md](../../rust/PROGRESS.md#parity-checklist-section-13-of-the-plan):
- **Automated `(A)` & Quality items**: All **11** automated/objective items are ticked `[x]` and backed by 562 passing workspace tests (plus 385 `final-identity` tests) and release measurements. The memory item is ticked because its gaps are explained, not because every target is met.
- **Visual / Interactive / Hardware / Live-OS items**: Marked `needs-owner-check` (never falsely claimed without human eyes on screen).

---

## 5. Deviations from the Plan / C# Implementation

All deviations are documented in detail in [rust/PROGRESS.md](../../rust/PROGRESS.md#deviations-from-the-plan). Key points:
1. **Dev data directories (R0.5, owner-requested)**: `%APPDATA%\GlassFolders\RustDev` and `%LOCALAPPDATA%\GlassFolders\RustDev` (subfolders instead of sibling `-RustDev` folders).
2. **CPU box-blurred shadows & Direct2D approximations (R2.4, R2.6)**: Per §4.1, WPF's GPU `DropShadowEffect` is replaced with a cached 3-pass separable box-blurred shadow mask on `GlassCard` and concentric translucent Direct2D passes on tile glyphs/labels.
3. **Animation timer driver (R3.6)**: Uses a 16 ms Win32 `SetTimer` armed only while at least one track is active and killed immediately when idle (yielding verified 0% idle CPU without a background vsync thread).
4. **Rust preview installer safety (R10.1)**: `GlassFolders-Rust.iss` omits C#'s blind `taskkill /f /im GlassFolders.exe` fallback so running the preview installer can never kill an active C# `GlassFolders.exe` process; graceful shutdown uses `Local\GlassFolders.RustDev.Exit`.
5. **Crate version string**: `Cargo.toml` currently carries `0.1.0` (displayed on the About page and written into backup manifests); cutover bumps this to `2.0.0`.
6. **Skipped C# test**: `MemoryTrimmingTests` (1 test) only called `.NET`'s `GC.Collect` and tested no GlassFolders logic; Rust working-set trimming (`SetProcessWorkingSetSizeEx`) is unit-tested in `gf-win::startup::tests::trim_working_set_succeeds_for_current_process` and verified live in R10.4.
7. **HTTPS client**: WinHTTP instead of the plan's `ureq`.
8. **Folder editor**: has "Picture…" and "Remove" buttons that C#'s editor does not have.
9. **Unreadable folders file**: copied to `folders.json.unreadable` before the defaults replace it; C# does not do this.
10. **Display scale change**: folders move with it and are fitted to the icon grid, as in C#. An open popup closes instead of being laid out again.

---

## 6. Known Caveats & Blocked Steps

- **Blocked steps**: **None** (0 steps marked `blocked`).
- **Known test caveat**: `gf-ui::window::tests::transparent_pixels_pass_clicks_to_the_window_behind` uses live `SendInput` against two real layered windows and can occasionally experience desktop-focus interference if another window steals foreground during the test run (passed cleanly in R8.5, R9.1, R9.2, R9.3, R10.3, and R10.4).
- **1080p full-screen `BitBlt(CAPTUREBLT)` readback**: Measured 30.6–33.2 ms on this PC (identical DWM readback cost as C# `ScreenCapture.TryRead`; `FrostFilter` itself takes ~1–2 ms, and popup-sized captures are smaller and faster).

---

## 7. Owner Verification Checklist (`needs-owner-check`)

Before approving Gate B cutover, please run the release build (`rust\target\release\GlassFolders.exe`, which uses `RustDev` and will not touch your C# setup) and verify:

1. **Explorer icon & console exit (R2.1)**: Check `rust\target\release\GlassFolders.exe` shows the GlassFolders icon in Explorer; run `rust\target\debug\GlassFolders.exe` from a terminal and press Ctrl+C → clean exit code 0.
2. **Desktop layer & tiles (R2.3, R2.4, R10.5)**: Tiles sit on the desktop below app windows, absent from Alt+Tab and taskbar, do not activate on click; verify Small/Medium/Large sizes, Solid/Glass styles, custom folder pictures, hover/open frosted plates, label contrast on bright & dark wallpapers, item-count badge, drag-with-lift snapping around Explorer icons, and dropping files onto a tile.
3. **Popup & launch (R2.7, R2.9, R10.5)**: Verify frosted glass fidelity and live Appearance sliders, open/close/shimmer/press/expand/page-slide animations and speed multiplier, drag-to-reorder + edge/dot auto-paging, Explorer file drop, empty state, keyboard navigation, glass context menus with submenus, item actions (`Open` launches real app and closes popup, `Open file location`, `Rename…`, `Change icon…` with `< 128 px` warning, `Reset icon`, `Remove from folder`), and missing-target badge.
4. **Settings, dialogs, tray & IME (R3.8, R10.5)**: Walk all 7 Settings pages in Dark & Light themes, test live Windows theme / High Contrast / Transparency effects / Animation effects changes, test Folder Editor, Rename Prompt (including live Chinese IME candidate positioning and emoji), Delete confirmation, second-instance launch opening Settings, tray menu + paused greyscale icon, and About → "Check for updates" (confirm dev build only checks and reports).
5. **Multi-monitor, Explorer recovery & startup (R10.5)**: Test Move to Monitor, unplug/reconnect secondary monitor, DPI/resolution change, restarting `explorer.exe` / lock-unlock / sleep-resume, Recover Now, Hide All / Pause, and Start with Windows (`--tray`).
6. **Cross-app backup compatibility (R1.8)**: Export a backup (with and without item icons) from installed C# v1.4.0 and restore it in the Rust dev build (Replace and Merge); export from Rust dev build and restore in C# v1.4.0.

---

## 8. Cutover Notes (Section 15 — Owner / Separate PR Only)

*Not performed by the executor.* Once Gate B and the `needs-owner-check` walkthrough above are approved:
1. Bump workspace version in `rust/Cargo.toml` to `2.0.0`.
2. Build release with `--features final-identity` (switches mutex, pipe, exit event, Run key, tray tooltip, and `%APPDATA%`/`%LOCALAPPDATA%\GlassFolders` paths to the production names, and enables in-place updater downloads).
3. Update the production installer (`installer/GlassFolders.iss`) to package `rust/target/release/GlassFolders.exe` while keeping the production `AppId` `{8F4B891A-2D85-4E7B-9E39-C462C09247E1}` and updating `.github/workflows/release.yml` + `CHANGELOG.md`.
