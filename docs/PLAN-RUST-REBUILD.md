# Plan: rebuild GlassFolders in Rust

Status: **planned, not started.** Written 2026-12-20 against `main` at v1.4.0 (C# / .NET 10 / WPF).

This plan is written for an AI coding agent to carry out step by step (the owner intends to use DeepSeek v4.1 Flash), and for the result to be reviewed afterwards with Claude Opus 5.5. It is deliberately explicit. **Read sections 1 to 6 completely before writing any code.** When the plan and the C# source disagree about behaviour, the C# source wins; when the plan and the C# source disagree about *process* (branches, folders, what may be touched), the plan wins.

---

## 1. Goal and non-goals

**Goal:** a native Rust version of GlassFolders that looks and behaves the same as the C# app v1.4.0, reads the same data files, and uses less memory.

| Measure | C# v1.4.0 (measured 2026-12-20) | Rust target |
|---|---|---|
| Private memory, idle with 4 folders | 142 MB | under 40 MB |
| Working set, idle | 53 MB | under 30 MB |
| Time from start to desktop folders visible (warm) | not measured | under 400 ms |
| `GlassFolders.exe` size | 0.25 MB + .NET 10 runtime (~70 MB, separate install) | under 12 MB, no runtime needed |
| Installer size | 2.8 MB | under 8 MB |

**Non-goals (do not do these):**
- No new features. Parity only. If something seems to be missing in the C# app, write it in `rust/PROGRESS.md` under "Ideas for later" and move on.
- No change to the look. Every size, colour, radius, duration and easing comes from the C# source.
- No replacement of the C# app. The C# app stays the released product until the owner approves the switch at Gate B (section 15). The executor never performs the switch.

---

## 2. Hard rules for the executor

Breaking any of these is worse than leaving a step unfinished.

1. **Stay inside the repository.** The only places you may create or change files are `rust\` (code), `docs\rust\` (gate reports and sample renders) and the new file `.github\workflows\rust.yml`. Scratch files go in `rust\target\` or the system temp folder, never elsewhere.
2. **Work on the branch `rust-rebuild` only.** Never commit to `main`. Never merge. Never rebase `main`.
3. **Do not modify** anything under `src\`, `tests\`, `tools\`, `installer\`, `assets\`, `.github\workflows\build.yml`, `.github\workflows\release.yml`, `Directory.Build.props`, `GlassFolders.sln`, `README.md`, `CHANGELOG.md`. Reading them is expected and encouraged.
4. **Never create a git tag, a GitHub release, or run any installer.** Never run `gh release`. Never push tags.
5. **Never touch the owner's real data or installed app.** Real data lives in `%APPDATA%\GlassFolders` and `%LOCALAPPDATA%\GlassFolders`; the installed app is in `%LOCALAPPDATA%\Programs\GlassFolders`. Do not read, copy, write, delete or move anything there. Do not kill or signal the running `GlassFolders.exe`. The Rust dev build uses its own folders and names (section 5.4).
6. **Never commit:** `target\`, build output, screenshots of the real desktop, `.env` files, tokens, passwords, API keys, machine-specific settings. The only images that may be committed are ones rendered from the synthetic sample scene (section 12).
7. **Never claim something works unless the acceptance check in that step passed**, and say how you checked. If a check could not be run (for example it needs a human to look at the screen), mark the step `needs-owner-check` in `rust/PROGRESS.md`, not `done`.
8. **Never run anything from untrusted downloads.** Only crates from crates.io listed in section 4.2, or ones you add with a written reason in `PROGRESS.md`.
9. **Do not change Windows settings** (theme, scale, transparency, high contrast, wallpaper, Explorer settings). If a test needs a different setting, write it as a `needs-owner-check` item.
10. **Never launch the items inside folders during automated tests.** Opening apps and shortcuts happens only when a human clicks. Tests use a fake launcher (section 7, R1.9).
11. **Push after every step** (`git push origin rust-rebuild`) so progress can be followed and reviewed.
12. **Stop at the two gates** (Gate A after Phase 2, Gate B after Phase 10). At a gate, write the gate report, push, and stop working until the owner says to continue.
13. When unsure how a Windows API is called from Rust, look it up in the `windows` crate documentation (docs.rs/windows) or in the crate source under `%USERPROFILE%\.cargo\registry`. **Never guess a signature**, and never write raw `extern "system"` declarations for something the `windows` crate already provides.
14. If you are stuck on one step for more than three attempts, write what you tried under "Blocked" in `PROGRESS.md`, mark the step `blocked`, and continue with the next step that does not depend on it.

---

## 3. How to work (the loop for every step)

For each step `Rx.y` in order:

1. `git fetch origin` and `git status`. Make sure you are on `rust-rebuild` and the tree is clean.
2. Read the C# files the step names. Read their tests too: they are the specification.
3. Write the Rust code. Keep functions short. Put `unsafe` only in `gf-win` and `gf-ui`, each `unsafe` block with a `// SAFETY:` comment.
4. Port the C# tests named in the step to Rust tests with the same names in snake_case and the same inputs and expected values.
5. Run, from `rust\`:
   ```powershell
   cargo fmt --all
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
   All three must pass with no warnings.
6. Do the step's own acceptance check.
7. Update `rust/PROGRESS.md`: set the step's status, the commit, the test count, and anything you changed from the plan and why.
8. Commit with the message `rust: Rx.y <short description>` and push.

Commit only the files the step needed. Commit messages carry no AI co-author line unless the owner asks for one.

---

## 4. Architecture decisions (already made, do not revisit)

### 4.1 Stack

| Concern | Decision | Why |
|---|---|---|
| Windows API | `windows` crate (Microsoft's official bindings) | Covers Win32, COM, Direct2D, DirectWrite, WIC, Shell. |
| Drawing | Direct2D 1.1 + DirectWrite, drawn into a 32-bit premultiplied DIB section, shown with `UpdateLayeredWindow(ULW_ALPHA)` | Matches WPF's `AllowsTransparency` windows: per-pixel alpha, rounded glass, soft shadow outside the card. Simpler than DirectComposition. |
| Images | WIC (`IWICImagingFactory`) for PNG, ICO, JPG, BMP, GIF, TIFF decode and PNG encode | Built into Windows; handles `.ico` frames; no image crate needed. |
| Frosted glass | CPU, a direct port of `FrostFilter` / `GlassTint` / `BackdropSnapshot` | Must match the tuned look exactly; already pure maths with tests. |
| Shadows | Pre-blurred rounded-rectangle alpha mask made on the CPU (three box-blur passes), cached per size and radius | Deterministic and cheap; avoids Direct2D effects that a DC render target may not support. |
| UI framework | A small retained widget tree written for this app (`gf-ui`), no third-party GUI crate | Third-party Rust GUI crates do not do this glass look; WPF's behaviour must be reproduced by hand anyway. |
| Text input | A custom-drawn single-line text box (caret, selection, clipboard, IME composition window positioned at the caret) | Child `EDIT` controls do not draw inside layered windows. |
| Drag and drop from Explorer | OLE `IDropTarget` implemented with `windows::core::implement`, `CF_HDROP` | Same as WPF's `AllowDrop`. |
| JSON | `serde` + `serde_json` | Data files stay byte-compatible in meaning with the C# app. |
| Zip | `zip` crate, deflate only | Backups. |
| Hashes | `sha2` | Backup checksums, icon cache names, update checksums. |
| HTTPS (updater only) | `ureq` with its default rustls TLS | Small and synchronous; run on a worker thread. |
| IDs | `uuid` (v4) | Same shape as C#'s `Guid.ToString("N")`. |
| Logging | Port of `DiagnosticService` (own code, no `log` framework needed) | Same file names, rolling and levels. |
| Manifest and icon | `embed-resource` build dependency + a `.rc` file embedding `app.manifest` (PerMonitorV2 DPI, Common Controls 6 not required) and `assets\app.ico` | Same DPI behaviour and icon as the C# exe. |
| Threads | One UI thread with a Win32 message loop; worker threads only for icon loading, update checks and backup I/O; results posted back with `PostMessageW` to a hidden message window | Mirrors WPF's dispatcher. |

### 4.2 Crates allowed (use the newest stable versions at the time you start; record them in `Cargo.lock`)

`windows`, `windows-core`, `serde` (derive), `serde_json`, `sha2`, `zip` (default-features off, feature `deflate`), `ureq`, `uuid` (feature `v4`), `embed-resource` (build), and for tests only `tempfile`. Anything else needs a reason in `PROGRESS.md` before it is added.

### 4.3 Workspace layout

```
rust/
  Cargo.toml              workspace, members below, [profile.release] opt-level=3, lto="fat", codegen-units=1, panic="abort", strip=true
  PROGRESS.md             the executor's log (section 14)
  README.md               how to build, run in dev mode, test
  crates/
    gf-core/              pure logic. No `windows` dependency. Port of src/GlassFolders.Core. All unit tests live here.
    gf-win/               Win32/COM/shell interop. Port of src/GlassFolders.Native plus the native parts of App/Services and App/Desktop.
    gf-ui/                Direct2D renderer, layered-window host, widget tree, layout, input, animation, glass card, theme tokens.
    gf-app/               the executable ([[bin]] name = "GlassFolders"). Controller, desktop tiles, popup, settings, dialogs, tray, updater.
  installer/
    GlassFolders-Rust.iss Inno Setup script for the Rust build (Phase 10)
  assets/                 nothing copied here: build.rs points at ..\..\assets\app.ico
```

Dependency direction: `gf-app → gf-ui → gf-win → gf-core`, and `gf-app → gf-core`. `gf-core` never depends on the others.

---

## 5. Compatibility contract (must match the C# app exactly)

The Rust app must be able to take over the owner's existing data with no conversion. Everything in this section is tested in Phase 1.

### 5.1 Data files and folders

Same locations as `src/GlassFolders.Core/Config/AppPaths.cs`:

| What | Normal | Portable (`portable.flag` next to the exe) |
|---|---|---|
| Base data dir | `%APPDATA%\GlassFolders` | `<exe dir>\data` |
| Local dir | `%LOCALAPPDATA%\GlassFolders` | `<exe dir>\data\local` |
| `folders.json`, `settings.json` | base dir | base dir |
| Desktop positions | `<base>\poc-layout-Owned.json` (name is `poc-layout-{hostKind}.json`, see `PocController.cs` line ~87) | same |
| Folder pictures | `<base>\folder-icons\` | same |
| Item pictures | `<base>\item-icons\` | same |
| Backups | `<base>\backups\` | same |
| Logs | `<local>\logs\glassfolders.log` (+ rolled files) | same |
| Icon cache | `<local>\IconCache\v2-*.png` | same |
| Update downloads | `<local>\Updates\` | same |

Writes use the same crash-safe method as `Storage/AtomicFile.cs`: write `<name>.tmp` with write-through, flush, then replace the file keeping the old one as `<name>.bak` (`ReplaceFileW`), or move into place if there was no file. Reads fall back to `.bak` when the main file is missing or invalid.

### 5.2 JSON shape

- UTF-8 **without** BOM, indented, property names in **camelCase**.
- **Enums are written as numbers**, not names (the C# serializer context has no string-enum converter).
- Missing properties take the C# defaults. Unknown properties must survive a load and save: give every serialized struct a `#[serde(flatten)] extra: serde_json::Map<String, Value>` field.
- `null` is written for empty optional strings exactly where C# writes it (C# writes `null` for null `string?`). Do not skip nulls.

Enum values:

| Enum | Values |
|---|---|
| `FolderItemType` | Shortcut=0, Executable=1, StoreApp=2, File=3, Folder=4, Url=5 |
| `FolderSize` | Small=0, Medium=1, Large=2 |
| `FolderStyle` | Solid=0, Glass=1 |
| `AppTheme` | System=0, Light=1, Dark=2 |
| `PopupIconSize` | Small=0, Medium=1, Large=2 |

`folders.json`: `{ schemaVersion: 2, folders: [FolderDef] }`
`FolderDef`: `id, name, colorA, colorB, glyph, size, style, customIconPath, x, y, isVisible, items`
`FolderItem`: `id, type, displayName, targetPath, shortcutPath, arguments, workingDirectory, iconLocation, iconIndex, aumid, customIconPath`
`settings.json` (`AppSettings`, schemaVersion 2): `schemaVersion, popupColumns, popupRows, snapToGrid, gridSize, startWithWindows, startupDelaySeconds, logLevel, checkMissingTargets, checkForUpdates, showItemCount, theme, glassTransparency, glassBlur, glassBorder, glassShadow, cornerRadius, popupIconSize, animation`
`animation`: `globalEnabled, followWindows, speedMultiplier, folderOpenClose, tileHover, itemPress, pageTransition, windowTransition, dragGhost, shimmer, settingsNav`
`poc-layout-*.json`: `{ schemaVersion: 2, tiles: [{ id, x, y }] }`

Port the migrations as they are: folders v1→v2 colour remap, settings v1→v2 (`popupRows` 3 → 2), layout v1→v2 (see `PocController` / `TileLayout`).

**Check in R1.2 which of `FolderDef.x/y` and `poc-layout` is authoritative for desktop positions by reading `PocController.cs`, and write the answer in `PROGRESS.md`.** Keep writing both the way C# does.

### 5.3 Icon cache names (critical)

From `src/GlassFolders.Core/Icons/IconCacheFiles.cs`. A saved icon can be the only copy left of an app's picture, so the name must match byte for byte:

```
source = "{TypeName}:{targetPath}:{shortcutPath}:{aumid}:{iconLocation}:{iconIndex}"
         where TypeName is the enum NAME ("Shortcut", "Executable", ...), not its number,
         a null string becomes "" and iconIndex is the decimal integer.
if customIconPath is non-empty: source += ":" + customIconPath
key  = first 16 characters of UPPERCASE hex SHA-256 of the UTF-8 bytes of source
file = "v2-" + key + ("-low" if low resolution) + ".png"
```

Port `AdoptVersion130Icon` too, and the test `Key_WithoutAChosenPicture_KeepsTheNamingUsedBefore130` with its exact expected value.

### 5.4 Process names (dev build versus final build)

| Name | C# app and final Rust build | Rust dev build (all of Phases 0–10) |
|---|---|---|
| Single-instance mutex | `Local\GlassFolders.SingleInstance` | `Local\GlassFolders.RustDev.SingleInstance` |
| Exit event | `Local\GlassFolders.Exit` | `Local\GlassFolders.RustDev.Exit` |
| IPC pipe | `\\.\pipe\GlassFolders.IpcPipe` | `\\.\pipe\GlassFolders.RustDev.IpcPipe` |
| Data dirs | as 5.1 | `%APPDATA%\GlassFolders-RustDev`, `%LOCALAPPDATA%\GlassFolders-RustDev` |
| Run key value | `GlassFolders` | `GlassFolders-RustDev` |
| Tray tooltip | `GlassFolders` | `GlassFolders (Rust dev)` |

Put all of these in one module (`gf-core::identity`) selected by a cargo feature `final-identity` that is **off by default**. Only the Gate B cutover (done by the owner with Opus) turns it on. The IPC commands are the same text as C#: `SHOW_SETTINGS` and `PAGE:<name>` (read `SingleInstance.cs` for framing and encoding).

### 5.5 Command line

Same as `App.xaml.cs`: `--tray` (start quietly, wait for the shell), `--reset`, `--host=owned|child-defview|child-progman`. Dev-only additions: `--render-samples <dir>` (section 12) and `--data-dir <dir>` (overrides the base and local dirs, for tests).

### 5.6 Backups

Same zip layout as `Backup/BackupService.cs`: `manifest.json`, `folders.json`, `settings.json`, `icons/*`, `folder-icons/<key><ext>`, `item-icons/<key><ext>`; schema 1 unless item icons are present (then 2); SHA-256 checksums in the manifest; every limit in `Backup/ZipSafety.cs`. A backup made by the Rust app must restore in C# v1.4.0 and the other way round (test with fixture zips in R1.8).

### 5.7 Installer identity

The final installer must use the same Inno Setup `AppId` as `installer/GlassFolders.iss`, so it upgrades the C# install in place. **Until Gate B the Rust installer uses a different AppId and the name "GlassFolders (Rust preview)"**, so it can never replace the owner's install by accident. (This exact mistake happened once with a test build; do not repeat it.)

---

## 6. File mapping (C# → Rust)

Every C# file has a home. Line counts are from v1.4.0 and show how much there is to port.

| C# file | Lines | Rust location | Phase |
|---|---|---|---|
| Core/Models/*.cs (AppSettings, FolderDef, FolderItem, FolderPalette, AnimationSettings, GlassAppearance, LogLevelSetting) | 350 | `gf-core::model` | 1 |
| Core/Config/AppPaths.cs, ConfigurationManager.cs, FoldersConfiguration.cs | 280 | `gf-core::config` | 1 |
| Core/Storage/AtomicFile.cs | 49 | `gf-core::storage` (uses `std::fs`; `ReplaceFileW` via a small trait implemented in `gf-win`) | 1 |
| Core/Folders/FolderManager.cs, IShortcutResolver.cs | 226 | `gf-core::folders` | 1 |
| Core/Layout/*.cs | 476 | `gf-core::layout` | 1 |
| Core/Popup/*.cs | 258 | `gf-core::popup` | 1 |
| Core/Poc/TileLayout.cs | 64 | `gf-core::layout::tile_layout` | 1 |
| Core/Glass/*.cs (FrostFilter, GlassTint, LabelContrast, WallpaperMapping) | 578 | `gf-core::glass` | 1 |
| Core/Icons/*.cs | 218 | `gf-core::icons` | 1 |
| Core/Backup/*.cs | 721 | `gf-core::backup` | 1 |
| Core/Updates/ReleaseInfo.cs | 94 | `gf-core::updates` | 1 |
| Native/NativeMethods.cs, Win32.cs, DwmHelpers.cs, DisplayConfigNative.cs | 406 | not ported as such: use the `windows` crate directly | – |
| Native/DesktopWindows.cs | 52 | `gf-win::desktop` | 2 |
| Native/ScreenCapture.cs | 122 | `gf-win::capture` | 2 |
| Native/TrayNative.cs | 101 | `gf-win::tray` | 8 |
| Native/Shell/ShellImage.cs | 136 | `gf-win::shell::image` | 2 |
| Native/Shell/ShellLauncher.cs | 172 | `gf-win::shell::launch` | 2 |
| Native/Shell/ShellShortcutResolver.cs | 309 | `gf-win::shell::resolve` | 6 |
| Native/Shell/DesktopIconGrid.cs | 237 | `gf-win::shell::icon_grid` | 4 |
| Native/Shell/DesktopWallpaper.cs | 69 | `gf-win::shell::wallpaper` | 4 |
| App/Desktop/*.cs (hosts, surface, ShellWatcher) | 389 | `gf-win::desktop` + `gf-app::desktop` | 2 (owned host), 4 (rest) |
| App/Services/SingleInstance.cs | 138 | `gf-win::single_instance` | 8 |
| App/Services/ExplorerRecoveryService.cs | 266 | `gf-app::recovery` (state machine logic testable in `gf-core::recovery`) | 4 |
| App/Services/MonitorService.cs | 107 | `gf-win::monitors` | 4 |
| App/Services/StartupService.cs | 125 | `gf-win::startup` | 8 |
| App/Services/DiagnosticService.cs | 114 | `gf-core::log` | 1 |
| App/Services/AppearanceService.cs | 139 | `gf-ui::appearance` | 3 |
| App/Services/AnimationService.cs, Themes/AnimationHelper.cs | 267 | `gf-ui::anim` | 3 |
| App/Services/BackdropSnapshot.cs | 162 | `gf-ui::glass::snapshot` | 2 |
| App/Services/WallpaperService.cs | 154 | `gf-app::wallpaper` | 4 |
| App/Services/IconCacheService.cs | 306 | `gf-app::icon_cache` | 2 (basic), 5 (full) |
| App/Services/TrayService.cs | 285 | `gf-app::tray` | 8 |
| App/Services/UpdateService.cs | 166 | `gf-app::updater` | 9 |
| App/Themes/Tokens.xaml, ThemeDark.xaml, ThemeLight.xaml, Controls.xaml, Icons.xaml, FolderGlyphs.xaml | 882 | `gf-ui::theme` (colours, sizes, control looks) and `gf-ui::geometry` (path data for icons and glyphs) | 3 |
| App/UI/GlassCard.cs, GlassWindow.cs | 368 | `gf-ui::glass::card`, `gf-ui::window` | 2 (card), 3 (window) |
| App/UI/OutlinedText.cs | 67 | `gf-ui::widgets::outlined_text` | 3 |
| App/Poc/FolderTile.xaml(.cs), App/UI/FolderIconView.cs | 543 | `gf-app::tile` | 2 (basic), 4 (full) |
| App/Poc/PocController.cs | 1270 | `gf-app::controller` | 2 (minimal), 4–8 (full) |
| App/Poc/PocPopup.cs, App/UI/FolderPopup.xaml(.cs) | 1616 | `gf-app::popup` | 2 (basic), 5 (full) |
| App/UI/GlassMessageBox, GlassPromptDialog, FolderEditorDialog | 507 | `gf-app::dialogs` | 7 |
| App/UI/SettingsWindow.xaml(.cs) | 1062 | `gf-app::settings` | 8 |
| App/App.xaml(.cs) | 130 | `gf-app::main` | 2 (minimal), 8 (full) |
| tools/ScreenshotCapture | 319 | `gf-app --render-samples` | 3, extended later |
| tools/PocVerifier, DesktopProbe, IconPacker | 608 | not ported | – |
| tests/GlassFolders.Core.Tests (all files) | 2 872 | `gf-core` unit tests (and `gf-win` tests for shell resolver/launcher) | 1 onwards |

---

## 7. Phase 0 — set-up (no product code)

**R0.1 Branch and workspace.**
`git checkout -b rust-rebuild origin/main`. Create the workspace layout from 4.3 with empty crates that build. `rust/.gitignore` contains `target/` and `shots/`. Add `rust/README.md` with the build and test commands.
*Accept:* `cargo build --workspace` and `cargo test --workspace` pass; `git status` shows no `target` files.

**R0.2 Toolchain record.**
The PC has `stable-x86_64-pc-windows-msvc`, rustc 1.100.1. Add `rust/rust-toolchain.toml` pinning that channel with components `rustfmt` and `clippy`.
*Accept:* `cargo fmt --all --check` and `cargo clippy --workspace -- -D warnings` pass.

**R0.3 CI for the Rust branch.**
Add `.github/workflows/rust.yml` (a new file; the existing workflows stay untouched): runs on `push` to `rust-rebuild` and on `workflow_dispatch`, on `windows-latest`, `working-directory: rust`, steps: checkout (`actions/checkout@v7`), `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --release -p gf-app`, and uploads `GlassFolders.exe` as a build artifact. It must have **no** release, tag or publish step, and `permissions: contents: read`.
*Accept:* after pushing, `gh run list --workflow rust.yml -L 1` shows success.

**R0.4 Progress log.**
Create `rust/PROGRESS.md` from the template in section 14, listing every step in this plan with status `todo`.

**R0.5 Identity module.**
`gf-core::identity` with the dev and final names from 5.4, chosen by feature `final-identity` (off by default). Test that the default build gives the dev names.

---

## 8. Phase 1 — `gf-core`: pure logic and the compatibility contract

Port each C# file faithfully, then its tests. Expected outcome: about 300 Rust tests matching the C# ones (the C# suite has 335; a few belong to App/Native code and move to later phases).

| Step | Port | Tests to port | Extra acceptance |
|---|---|---|---|
| R1.1 | `model` (all Models/*.cs), with serde exactly as section 5.2 | `GlassAppearanceTests`, `AnimationSettingsTests` | Round-trip fixtures: create `crates/gf-core/tests/fixtures/folders_v2.json`, `settings_v2.json`, `folders_v1.json`, `settings_v1.json` by hand from the C# models with **made-up** items (no real paths from this PC). Load → save → load gives equal values; unknown fields survive; enums are numbers. |
| R1.2 | `config` (AppPaths, ConfigurationManager, FoldersConfiguration, default folders), `storage` (AtomicFile) | `ConfigurationManagerTests`, `AppPathsTests`, `StorageTests` | `--data-dir` override works. Answer the x/y question from 5.2 in `PROGRESS.md`. |
| R1.3 | `folders::FolderManager` with a change-callback list in place of the C# event | `FolderManagerTests` | – |
| R1.4 | `layout` (RectInt, DesktopGrid, FolderTileMetrics, PositionMath, MonitorDisplacementManager, TileLayout + store) | `DesktopGridTests`, `PositionMathTests`, `MonitorDisplacementTests`, `TileLayoutTests` | – |
| R1.5 | `popup` (PopupGrid, PopupMetrics, PopupPaging, PopupPlacement, PopupNavigation, PopupDragPaging) | `PopupLayoutTests`, `PopupNavigationTests`, `PopupDragPagingTests` | – |
| R1.6 | `glass` (FrostFilter, GlassTint, LabelContrast, WallpaperMapping) | `FrostFilterTests`, `GlassTintTests`, `WallpaperTests` | Use the same arithmetic order and rounding as C# (`Math.Round` in C# rounds half to even by default unless `MidpointRounding` is given: check each call and match it). |
| R1.7 | `icons` (IconAnalysis, IconCacheFiles, ItemIconFiles) | `IconAnalysisTests`, `IconCacheFilesTests`, `ItemIconTests` (the parts that do not need WPF image decoding; picture decoding moves to `gf-win` behind a trait and is tested in Phase 5) | Section 5.3 key test passes with the exact C# value. |
| R1.8 | `backup` (BackupManifest, BackupService, ImportPlanner, PathRelinker, ZipSafety) | `BackupRestoreTests` | Build fixture zips by hand in a test (schema 1 and 2), and add a test that a Rust-made zip has exactly the entry names and manifest keys C# writes. Record in `PROGRESS.md` that cross-app restore is a `needs-owner-check` for Gate B. |
| R1.9 | `launch` model: the decision part of `ShellLauncher` (which path or verb to use for each item type) as pure functions, plus a `Launcher` trait with a `FakeLauncher` for tests | `ShellLauncherTests` (decision parts) | No test may start a real process. |
| R1.10 | `updates::ReleaseInfo` | `ReleaseInfoTests` | – |
| R1.11 | `log` (rolling log: 1 MB files, 5 kept, level names via `LogLevelSetting`) and `recovery` state machine logic from `ExplorerRecoveryService` (backoff 250 ms → 8 s, give up after 2 min) with an injectable clock | `MemoryTrimmingTests` if still relevant; new tests for the backoff sequence | – |

*Phase 1 accept:* `cargo test -p gf-core` passes; `PROGRESS.md` lists each C# test class and the number of tests ported from it, and names any test not ported with the reason.

---

## 9. Phase 2 — prototype (ends at Gate A)

The smallest real thing: one desktop folder on the desktop layer and its popup with real glass. Use native Win32 menus here if needed (they are replaced in Phase 7). Everything still in the dev identity.

**R2.1 App skeleton.** `gf-app` main: per-monitor-v2 DPI from the embedded manifest, `CoInitializeEx` (apartment-threaded), single hidden message window, message loop, clean exit on `WM_QUIT`. Logging to the dev log folder. Embed `assets\app.ico` and the manifest via `build.rs` + `.rc`.
*Accept:* `GlassFolders.exe` starts, logs a start line, exits on Ctrl+C or when its hidden window gets `WM_CLOSE`; Explorer shows the app icon on the exe.

**R2.2 Layered-window host (`gf-ui::window`).** A window type that owns a DIB section and an `ID2D1DCRenderTarget` (premultiplied BGRA), redraws on demand and pushes pixels with `UpdateLayeredWindow`. Handles `WM_DPICHANGED`, mouse messages, `WM_MOUSELEAVE` via `TrackMouseEvent`, and returns hit-test results so fully transparent pixels can pass clicks through (match WPF: transparent areas of a layered window do not take clicks).
*Accept:* a test window draws a semi-transparent rounded rectangle; clicking outside the rectangle reaches the window behind.

**R2.3 Desktop handles and the owned host.** Port `DesktopWindows` and `ProgmanOwnedHost`: top-level popup, `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, owner set to Progman with `SetWindowLongPtrW(GWLP_HWNDPARENT)`, shown with `SW_SHOWNOACTIVATE`, never in the taskbar or Alt+Tab, stays below app windows.
*Accept (needs-owner-check):* the tile sits on the desktop, under other windows, and does not appear in Alt+Tab.

**R2.4 One folder tile.** Draw the "Work" folder from `FolderIconView` / `FolderTile.xaml` (solid style, briefcase glyph from `FolderGlyphs.xaml`, label below) at Medium size using `FolderTileMetrics` with `DesktopIconSize = 48`. No wallpaper glass yet: plain label with the white-text shadow from `LabelContrast`.

**R2.5 Screen capture + frost.** Port `ScreenCapture` (GDI `BitBlt` with `SRCCOPY | CAPTUREBLT`, pixels only in memory) and `BackdropSnapshot` (capture → `FrostFilter` → tint choice).
*Accept:* a unit test runs `FrostFilter` on a generated image (already in Phase 1); a manual run logs capture time under 30 ms for a 1080p area.

**R2.6 Glass card.** Port `GlassCard`: snapshot layer aligned to screen position, tint scrim + gradient (`GlassTint`), top gloss, light rim, shadow (`ShadowMargin` 40 DIP), solid panel when transparency effects are off or high contrast is on.

**R2.7 Minimal popup.** Click the tile → popup placed with `PopupPlacement`, sized from `PopupMetrics` at `SizeScale` 0.7, header with folder icon and name, a grid of the folder's items (icons from R2.8, labels), close button, Escape closes, clicking outside closes. No paging, menus or animation yet.

**R2.8 Item icons (basic).** Port `ShellImage` (`IShellItemImageFactory::GetImage`, 256 px, `SIIGBF_ICONONLY`) and the shell-path order from `IconCacheService.ShellPaths`. Load on a worker thread (STA, `CoInitializeEx`), post results back. Read and write the cache with the names in 5.3, in the **dev** local folder.

**R2.9 Launch.** Port the Win32 side of `ShellLauncher` (`ShellExecuteExW`, `shell:AppsFolder\<AUMID>` for Store apps, `.lnk`/`.url` preferred when present). Clicking an item launches it and closes the popup. (Manual only: rule 10.)

**R2.10 Measurements and Gate A report.** Build release. With the default four folders and the dev data folder, measure: private bytes and working set after 30 s idle (`Get-Process GlassFolders | Select PrivateMemorySize64, WorkingSet64`), the same after opening and closing the popup five times, startup time to tile visible (log timestamps), exe size. Render the popup over the synthetic scene (section 12, minimal version) and save it to `rust/shots/` (not committed) and to `docs/rust/gate-a-popup.png` (committed; synthetic scene only).

### Gate A — STOP

Write `docs/rust/GATE-A.md` with: the measurements next to the targets in section 1, the rendered popup next to `docs/screenshots/folder-popup.png`, what differs, what was hard, and an honest estimate of remaining risk. Push, mark Gate A `waiting-for-owner` in `PROGRESS.md`, and **stop**. The owner reviews with Opus and decides whether to continue.

---

## 10. Phase 3 — UI foundation (`gf-ui`)

**R3.1 Theme tokens.** Port every colour, brush, size, font and corner value from `Themes/Tokens.xaml`, `ThemeDark.xaml`, `ThemeLight.xaml` into `gf-ui::theme` as Rust constants, keeping the XAML key names as comments. Port `AppearanceService`: follow Windows light/dark (`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`, watch `WM_SETTINGCHANGE` "ImmersiveColorSet"), transparency effects on/off (`EnableTransparency` in the same key), high contrast (`SystemParametersInfoW(SPI_GETHIGHCONTRAST)`).
*Accept:* unit tests check a sample of token values against the XAML (parse the XAML files in the test with simple string search; they are in the repo).

**R3.2 Geometry.** Port the path data in `Icons.xaml` and `FolderGlyphs.xaml` to Direct2D path geometries (write a parser for the WPF path mini-language subset those files use: M, L, H, V, C, S, Q, A, Z, relative forms). Unit-test the parser.

**R3.3 Text.** DirectWrite text layout with the fonts named in `Tokens.xaml` (Segoe UI Variable / Segoe UI fallbacks as there), wrapping, trimming with ellipsis, centre alignment. Port `OutlinedText` (label with shadow or glow per `LabelContrast`).

**R3.4 Widget tree.** A minimal retained tree: `Widget` trait with `measure`, `arrange`, `paint`, `hit_test`, `on_event`; containers `Stack` (vertical/horizontal), `Grid` (rows/columns, fixed and star sizes), `Border` (background, corner radius, padding), `ScrollView` (wheel, thumb drag); focus and keyboard routing; tooltips. Layout units are DIPs; the host scales by the window's DPI.

**R3.5 Controls.** From `Controls.xaml`, port the looks and behaviour of: `GlassButton`, `AccentButton`, `DangerButton`, `GlassIconButton`, `CheckBox` (as styled there), `RadioButton` as `NavItem` and `SegmentedItem`, `Slider` (track, thumb, keyboard Small/LargeChange, snap to ticks), `TextBox` (section 4.1 text input), `HintText`/`BodyText`/`CardTitle` text styles, `GlassCard` panel style for settings cards, hyperlink. Hover, pressed, focused and disabled states as in the XAML triggers.

**R3.6 Animation engine.** Port `AnimationService` and `AnimationHelper`: fade, scale, glide, shift; cubic ease-out; duration × `SpeedMultiplier`; per-category switch; "follow Windows" reads `SPI_GETCLIENTAREAANIMATION`. Drive frames with a timer at the monitor refresh rate (use `DwmFlush` or a 16 ms `SetTimer`; pick one and note it) only while something animates.

**R3.7 Glass window base.** Port `GlassWindow`: centre on the owner's monitor (or the one under the pointer), capture that monitor once before showing, keep the snapshot fixed while the card is dragged, follow appearance changes live.

**R3.8 Render-to-file.** `--render-samples <dir>`: builds the synthetic scene (section 12) and renders windows into PNGs without showing them, like `tools/ScreenshotCapture`. Start with the popup; each later phase adds its window.

*Phase 3 accept:* a gallery window (dev-only flag `--gallery`) shows every control in both themes; `--render-samples` writes `gallery-dark.png` and `gallery-light.png`. Mark visual parity `needs-owner-check`.

---

## 11. Phases 4 to 10 — features

Each step lists the C# source to port. Port behaviour completely, including edge cases handled in the C# code and the log messages.

### Phase 4 — desktop layer
- **R4.1** `ShellWatcher`: hidden top-level window for the `TaskbarCreated` broadcast, `SetWinEventHook(EVENT_OBJECT_DESTROY)` scoped to Explorer's process watching Progman, `WTSRegisterSessionNotification`, `WM_POWERBROADCAST`, and forwarding `WM_DISPLAYCHANGE`/`WM_DPICHANGED`/`WM_SETTINGCHANGE`.
- **R4.2** Recovery: wire the Phase 1 state machine to reattach every tile (idempotent, no duplicates) and verify owners; same events in the log; "Recover now".
- **R4.3** `MonitorService` (enumerate with `EnumDisplayMonitors`/`GetMonitorInfoW`, stable keys as C# makes them, 300 ms debounce) + `MonitorDisplacementManager` wiring.
- **R4.4** `DesktopIconGrid` via `IShellWindows::FindWindowSW(SWC_DESKTOP)` → `IFolderView`, read-only; sets `FolderTileMetrics::DesktopIconSize`.
- **R4.5** Wallpaper backdrop: `IDesktopWallpaper` + `WallpaperMapping` + `WallpaperService` (decode at 640 px wide with WIC), giving each tile's plate glass and label contrast.
- **R4.6** Full tile: all sizes and both styles, custom folder picture, hover plate and glow, open-state plate, item count badge, missing-target badge rules, drop of files onto a tile adds them.
- **R4.7** Dragging tiles: move with the mouse, lift effect, snap to the free grid block on release (`NearestFreeBlock`), never cover desktop icons or other folders, save positions as C# does; "Move to Monitor" menu entry (native menu for now).
- **R4.8** The two child hosts (`DesktopChildHost` DefView/Progman) behind `--host=`.

### Phase 5 — the full popup
Port `FolderPopup.xaml(.cs)` (1 383 lines) completely:
- **R5.1** Header: folder icon, name, "…" menu button, expand/collapse button, close button, divider; drag the card by its header if C# allows it.
- **R5.2** Grid with paging, page dots, slide between pages (PageTransition), visible-rows rule, expand adds a row with the grow/shrink animation (WindowTransition), keyboard: Escape, Left/Right/PageUp/PageDown, Home/End, arrow focus moves via `PopupNavigation`, Enter launches.
- **R5.3** Opening and closing animation (FolderOpenClose) and the one-time glint (Shimmer); item press feedback (ItemPress).
- **R5.4** Drag to reorder: lift, ghost (DragGhost), reflow with `ReflowSlots`, page turn at edges and over dots (`PopupDragPaging`), drop saves order with `ReorderItem`.
- **R5.5** Drop from Explorer (`IDropTarget`, `CF_HDROP`) adds items through the shortcut resolver (R6.1); the "Drop shortcuts or files here, or add them from a menu." empty state.
- **R5.6** Full icon service: `IconAnalysis` (crop padding, low-resolution tile background), custom item pictures (largest frame, fitted in a square, never low-res), memory cache keyed by pixel size, `AdoptVersion130Icon`, the old `ExtractIconEx`/`SHGetFileInfo` fallback.
- **R5.7** Missing-target badge (when the setting is on) using the resolver's `TargetExists`.

### Phase 6 — shell services
- **R6.1** `ShellShortcutResolver`: `.lnk` via `IShellLinkW` + `IPersistFile` (target, arguments, working dir, icon location/index), `.url` parsing (URL and IconFile/IconIndex), folders, executables, files, Store apps (AUMID). Port `ShellShortcutResolverTests` that do not need real shortcuts; create temporary `.lnk` files in tests with `IShellLinkW` where the C# tests did the same.
- **R6.2** Pickers: `IFileOpenDialog` for Files…, Folder…, Choose Picture…, Change icon… (title carries `ItemIconFiles::RecommendationText`), restore backup; `IFileSaveDialog` for export.
- **R6.3** "Add Application…": port whatever list C# shows (read `FolderPopup.xaml.cs` and its helpers) exactly.
- **R6.4** "Open file location" (`SHOpenFolderAndSelectItems`).

### Phase 7 — menus and dialogs
- **R7.1** Glass context menu window (styled per `Controls.xaml` ContextMenu/MenuItem): keyboard navigation, submenus (Size, Move to Monitor, Add items…), check marks, separators, closes on outside click/Escape/deactivate. Replace every native menu from earlier phases. Menus to reproduce exactly (labels from the C# source): desktop tile menu, popup "…" menu, popup item menu (Open, Open file location, Rename…, Change icon…, Reset icon, Remove from folder), tray menu (Phase 8).
- **R7.2** `GlassMessageBox` (kinds Info/Success/Warning/Error/Question, OK / Yes-No / Yes-No-Cancel, custom labels, danger button, Escape = safest answer, default focus rules).
- **R7.3** `GlassPromptDialog` (rename item, rename folder) with the text box.
- **R7.4** `FolderEditorDialog`: name, colour palette (`FolderPalette.All`), glyph picker, size, style (Solid/Glass), Choose Picture… / Remove Picture, live preview, Save/Cancel.

### Phase 8 — settings, tray, process
- **R8.1** `SettingsWindow` all seven pages with every control, text and behaviour from `SettingsWindow.xaml(.cs)`: General, Appearance (theme, five glass sliders with live preview, reset; popup icon size, columns, rows), Desktop Layout (displays list, folders list, New folder), Animations (all switches, speed, reset), Explorer Recovery (state badge, last event, reattach count, Recover now, log level, Open logs folder), Backup & Restore (export, restore with Replace/Merge choice and safety backup, Reset to defaults with danger confirm), About (version, Check for updates, publisher link, licence text). Delayed save timer as in C#. Page switch animation (SettingsNav).
- **R8.2** Tray icon (`Shell_NotifyIconW`, icon made from the app icon's small frame at the tray size for the DPI, greyed when paused), recreated on `TaskbarCreated`; menu: New Folder…, Show/Hide Desktop Folders, Pause/Resume, Settings…, Explorer Recovery ▸ Recover Now (Reattach), About GlassFolders, Exit GlassFolders; left click opens Settings.
- **R8.3** Single instance: mutex, pipe server on a worker thread, second launch sends `SHOW_SETTINGS` and exits, exit event triggers a clean shutdown (save, remove windows and tray icon). Names from `gf-core::identity`.
- **R8.4** Startup: Run key value with `"<exe>" --tray`, `RepairStartupPath`, `--tray` waits for the shell plus `startupDelaySeconds`, `--reset`.
- **R8.5** Hide all / pause, memory trim after Settings closes (drop decoded wallpaper and icon memory caches).

### Phase 9 — backup, updater, portable
- **R9.1** Wire Phase 1 backup logic to the UI with the same messages; picture bytes decoded and checked with WIC.
- **R9.2** Updater: port `UpdateService` exactly (first check after 1 minute, then every 24 h if `checkForUpdates`; manual check always answers; download to `<local>\Updates`, size cap, SHA-256 check against `SHA256SUMS.txt`, run installer with `/SILENT /SUPPRESSMSGBOXES /NORESTART /relaunch=1`; portable copy opens the release page). **In the dev identity the updater must only check and report, never download or run anything**, because the published installers are the C# app.
- **R9.3** Portable mode (`portable.flag`) end to end with `--data-dir` tests.

### Phase 10 — packaging and parity check (ends at Gate B)
- **R10.1** `rust/installer/GlassFolders-Rust.iss`: copy the structure of `installer/GlassFolders.iss` (per-user install, close-running-app code, Run-key task, uninstall data question, `/relaunch` support) but with a **different AppId**, app name "GlassFolders (Rust preview)", install folder `{localappdata}\Programs\GlassFolders-RustPreview`, and the dev identity. Compile it locally with Inno Setup (`%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe`) to `rust\target\installer\`. Do not run the installer.
- **R10.2** CI: extend `rust.yml` to compile that installer and upload it as a build artifact (still no release).
- **R10.3** Complete `--render-samples`: hero desktop, popup, settings General, settings Animations, settings About, folder editor, message box, context menu, both themes where the C# app has both. Commit the synthetic renders to `docs/rust/samples/`.
- **R10.4** Measurements again (section 1 table) on a release build.
- **R10.5** Parity checklist (section 13): tick every item that has an automated check; list the rest as `needs-owner-check`.

### Gate B — STOP

Write `docs/rust/GATE-B.md`: final measurements against the targets, parity checklist status, every deviation from the C# behaviour, every `needs-owner-check` item with how to check it, known bugs, and the list of steps marked `blocked`. Push and **stop**. The review with Opus happens here.

---

## 12. The synthetic sample scene

Used for every committed image, so no screenshot of the real desktop is ever committed. Copy the approach of `tools/ScreenshotCapture/Program.cs`:
- the same generated wallpaper (`CreateWallpaper`) at 1920 × 1080, scale 1.25;
- the same sample folders, names, colours, glyphs and positions (folders start at y = 300);
- sample item icons drawn from the app's own assets or generated shapes, never from the PC's installed apps;
- render windows into an off-screen DIB and save with WIC as PNG.

Compare each Rust image with the matching file in `docs/screenshots/`. Pixel-exact equality is not expected. Write the comparison in the gate report: sizes in pixels, colours sampled at the same five points of the card (top-left gloss, centre, bottom-right, header text, an item label), and anything visibly different.

---

## 13. Parity checklist (Definition of Done)

Copy into `PROGRESS.md` and tick as each is verified. "(A)" means an automated test can cover it; others need the owner's eyes.

**Data and process**
- [ ] (A) Reads C#-written `folders.json`, `settings.json`, layout file; writes files C# v1.4.0 reads back unchanged.
- [ ] (A) Migrations v1→v2 for folders, settings, layout.
- [ ] (A) `.bak` fallback on a corrupt main file.
- [ ] (A) Icon cache names identical (section 5.3).
- [ ] (A) Backup zips interchangeable with C# in both directions; all ZipSafety limits.
- [ ] Single instance; second launch opens Settings; installer-style exit event closes cleanly.
- [ ] Start with Windows, `--tray` waits for the shell, startup delay.
- [ ] Portable mode.
- [ ] Rolling logs with levels.

**Desktop folders**
- [ ] On the desktop layer, below app windows, not in taskbar or Alt+Tab, not activated by clicks.
- [ ] Sizes Small/Medium/Large follow the desktop icon size; Solid and Glass styles; custom picture.
- [ ] Frosted plate on hover and while open; label contrast on bright and dark wallpapers.
- [ ] Item count badge setting; missing-target badge setting.
- [ ] Drag with lift, snap to free grid cell, never over desktop icons.
- [ ] Multi-monitor: home monitor, displacement to primary when unplugged, return when plugged back; Move to Monitor.
- [ ] Explorer restart and crash recovery; sleep/resume; lock/unlock; Recover now.
- [ ] Display scale and resolution changes without restart.
- [ ] Hide all, pause.
- [ ] Files dropped on a tile are added.

**Popup**
- [ ] Glass matches the reference (tint, gloss, rim, shadow, corners) at default settings; transparency, blur, border, shadow and corner sliders take effect.
- [ ] Solid panel under high contrast or transparency effects off.
- [ ] Placement beside the folder, fits small screens.
- [ ] Paging, dots, slide animation; expand/collapse with animation.
- [ ] Keyboard navigation and launch.
- [ ] Drag to reorder with reflow, page turn while dragging.
- [ ] Drop from Explorer; empty state text.
- [ ] Item menu: Open, Open file location, Rename…, Change icon… (warning under 128 px), Reset icon, Remove from folder.
- [ ] 256 px icons, padded-icon crop, low-res tile, custom icons.
- [ ] Open/close animation, glint, press feedback; every animation switch and speed works; "follow Windows" works.

**Dialogs, settings, tray**
- [ ] Folder editor: name, colours, glyphs, size, style, picture, preview.
- [ ] Message boxes and prompt with correct default/Escape behaviour.
- [ ] Glass context menus with submenus and keyboard.
- [ ] Settings: every control on all seven pages, light and dark theme, follow Windows theme live.
- [ ] Tray menu complete; greyed icon when paused; survives Explorer restart.
- [ ] Update check (dev identity: check and report only).
- [ ] Text input handles IME (Chinese input) and emoji.

**Quality**
- [ ] Memory, startup, size targets met (section 1) or the gap explained.
- [ ] No panics in normal use (`panic = "abort"` in release; any `unwrap()` in non-test code needs a comment saying why it cannot fail).
- [ ] `cargo clippy -D warnings` clean; all tests pass in CI.

---

## 14. `rust/PROGRESS.md` template

```markdown
# Rust rebuild progress

Branch: rust-rebuild · Plan: docs/PLAN-RUST-REBUILD.md

## Status
| Step | Status | Commit | Tests (total) | Notes |
|------|--------|--------|---------------|-------|
| R0.1 | todo |  |  |  |
...

Status values: todo · in-progress · done · needs-owner-check · blocked · waiting-for-owner

## Deviations from the plan
(what was changed, why, and which step)

## Blocked
(step, what was tried, error text)

## Needs owner check
(item, how to check it, expected result)

## Answers to questions the plan asked
(e.g. R1.2: which of FolderDef.x/y and poc-layout is authoritative)

## Ideas for later
(not in scope; never implemented during this plan)

## Measurements
| When | Private MB | Working set MB | Startup ms | Exe MB | Installer MB |
```

---

## 15. After Gate B (not for the executor)

The owner and Opus review the branch, run the `needs-owner-check` list on screen, and decide. If approved, the cutover is a separate piece of work: turn on `final-identity`, give the Rust installer the original AppId, change the release workflow to package the Rust build, and release as a new major version (2.0.0) with a changelog entry. Until then the C# app remains the product and `main` is untouched.

---

## 16. Starting prompt for the executor

Paste this to the agent at the start of each session:

> You are working in `D:\Rie\Claude\Folder Organizer` on the git branch `rust-rebuild`. Read `docs/PLAN-RUST-REBUILD.md` sections 1 to 6 completely, then `rust/PROGRESS.md` (if it exists). Continue with the first step whose status is `todo` or `in-progress`, following the loop in section 3 exactly. Obey every rule in section 2; never touch the owner's real GlassFolders data or the installed app, never commit to main, never tag or release. Port behaviour from the C# source named in each step and port its tests. After each step: fmt, clippy with `-D warnings`, test, update `rust/PROGRESS.md`, commit `rust: Rx.y <description>`, push. Stop at Gate A and Gate B and wait for the owner.

## 17. Review prompt for Opus (after Gate A or Gate B)

> Review the `rust-rebuild` branch of `D:\Rie\Claude\Folder Organizer` against `docs/PLAN-RUST-REBUILD.md`. Read `rust/PROGRESS.md` and the gate report. Check: the compatibility contract in section 5 (run the fixture tests, inspect serde attributes and the icon cache key), that nothing outside `rust/`, `docs/rust/`, `docs/PLAN-RUST-REBUILD.md` and `.github/workflows/rust.yml` changed versus `main`, that tests really port the C# tests (spot-check five), unsafe blocks have SAFETY comments, the dev identity is the default, and the measurements. Then list what needs the owner's eyes on screen.
