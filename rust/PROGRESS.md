# Rust rebuild progress

Branch: rust-rebuild · Plan: docs/PLAN-RUST-REBUILD.md

## Status
| Step | Status | Commit | Tests (total) | Notes |
|------|--------|--------|---------------|-------|
| R0.1 | done | 4c6f052 | 0 | Four-crate workspace under `rust/`, release profile from §4.3, `rust/.gitignore`, `rust/README.md`. Crate dependencies are added as phases first use them (Cargo 1.100 warns on unused manifest dependencies). |
| R0.2 | done | 784f2bd | 0 | `rust/rust-toolchain.toml` pins `stable-x86_64-pc-windows-msvc` (rustc 1.100.1 on this PC) with `rustfmt` and `clippy`. |
| R0.3 | done | f149c79 | 0 | `.github/workflows/rust.yml`: fmt, clippy, test, release build, upload `GlassFolders.exe`; `contents: read`, no release/tag steps. Run 50517205349 passed; artifact `GlassFolders-rust-windows-x64`. |
| R0.4 | done | 46927cf | 0 | This progress log. |
| R0.5 | done | 34c2671 | 1 | `gf-core::identity` with the names from §5.4 behind the `final-identity` feature (off by default). Default test checks the RustDev names; `--features final-identity` checks the C# names. Dev data folders sit inside the app folders as subfolders (see Deviations). |
| R1.1 | done | (this commit) | 21 | `gf-core::model`: all seven `Models/*.cs` files. Enums are numbers and keep unknown integers as `Unknown(n)` like C# accepts; structs default like C# and keep unknown properties in `extra`. Fixtures `folders_v2`, `settings_v2`, `folders_v1`, `settings_v1` + 7 fixture tests (round trips, defaults, unknown fields, numeric enums). `PopupMetrics::CELL_HEIGHT` and `FrostSettings::DEFAULT_BLUR_RADIUS` live in their planned modules early because `GlassAppearanceTests` refers to them; those modules are filled in R1.5 / R1.6. |
| R1.2 | todo |  | 0 |  |
| R1.3 | todo |  | 0 |  |
| R1.4 | todo |  | 0 |  |
| R1.5 | todo |  | 0 |  |
| R1.6 | todo |  | 0 |  |
| R1.7 | todo |  | 0 |  |
| R1.8 | todo |  | 0 |  |
| R1.9 | todo |  | 0 |  |
| R1.10 | todo |  | 0 |  |
| R1.11 | todo |  | 0 |  |
| R2.1 | todo |  | 0 |  |
| R2.2 | todo |  | 0 |  |
| R2.3 | todo |  | 0 |  |
| R2.4 | todo |  | 0 |  |
| R2.5 | todo |  | 0 |  |
| R2.6 | todo |  | 0 |  |
| R2.7 | todo |  | 0 |  |
| R2.8 | todo |  | 0 |  |
| R2.9 | todo |  | 0 |  |
| R2.10 | todo |  | 0 |  |
| Gate A | todo |  | 0 |  |
| R3.1 | todo |  | 0 |  |
| R3.2 | todo |  | 0 |  |
| R3.3 | todo |  | 0 |  |
| R3.4 | todo |  | 0 |  |
| R3.5 | todo |  | 0 |  |
| R3.6 | todo |  | 0 |  |
| R3.7 | todo |  | 0 |  |
| R3.8 | todo |  | 0 |  |
| R4.1 | todo |  | 0 |  |
| R4.2 | todo |  | 0 |  |
| R4.3 | todo |  | 0 |  |
| R4.4 | todo |  | 0 |  |
| R4.5 | todo |  | 0 |  |
| R4.6 | todo |  | 0 |  |
| R4.7 | todo |  | 0 |  |
| R4.8 | todo |  | 0 |  |
| R5.1 | todo |  | 0 |  |
| R5.2 | todo |  | 0 |  |
| R5.3 | todo |  | 0 |  |
| R5.4 | todo |  | 0 |  |
| R5.5 | todo |  | 0 |  |
| R5.6 | todo |  | 0 |  |
| R5.7 | todo |  | 0 |  |
| R6.1 | todo |  | 0 |  |
| R6.2 | todo |  | 0 |  |
| R6.3 | todo |  | 0 |  |
| R6.4 | todo |  | 0 |  |
| R7.1 | todo |  | 0 |  |
| R7.2 | todo |  | 0 |  |
| R7.3 | todo |  | 0 |  |
| R7.4 | todo |  | 0 |  |
| R8.1 | todo |  | 0 |  |
| R8.2 | todo |  | 0 |  |
| R8.3 | todo |  | 0 |  |
| R8.4 | todo |  | 0 |  |
| R8.5 | todo |  | 0 |  |
| R9.1 | todo |  | 0 |  |
| R9.2 | todo |  | 0 |  |
| R9.3 | todo |  | 0 |  |
| R10.1 | todo |  | 0 |  |
| R10.2 | todo |  | 0 |  |
| R10.3 | todo |  | 0 |  |
| R10.4 | todo |  | 0 |  |
| R10.5 | todo |  | 0 |  |
| Gate B | todo |  | 0 |  |

Status values: todo · in-progress · done · needs-owner-check · blocked · waiting-for-owner

## Phase 1 test port
Each C# test class, how many of its tests are ported, and where they live. Theories become one Rust test that loops over the same inline cases, so the number of Rust `#[test]` functions is smaller than the xUnit case count.

| C# test class | Ported | Rust location | Notes |
|---------------|--------|---------------|-------|
| `GlassAppearanceTests` | 7 of 7 tests (16 xUnit cases) | `gf-core::model::glass_appearance::tests` | Five facts and two theories (5 + 3 cases). |
| `LogLevelSettingTests` | 3 of 3 tests (11 xUnit cases) | `gf-core::model::glass_appearance::tests` | Same C# file as `GlassAppearanceTests`; two theories (7 + 3 cases) and one fact. |
| `AnimationSettingsTests` | 3 of 3 tests | `gf-core::model::animation_settings::tests` | |

New tests that are not ports: 7 fixture tests in `crates/gf-core/tests/model_fixtures.rs` (R1.1 acceptance).

## Deviations from the plan
- **R0.5 — development data folders are subfolders of the app folders.** At the owner's request (2026-12-20), the development build uses `%APPDATA%\GlassFolders\RustDev` and `%LOCALAPPDATA%\GlassFolders\RustDev` instead of the sibling folders `%APPDATA%\GlassFolders-RustDev` and `%LOCALAPPDATA%\GlassFolders-RustDev` in §5.4. The subfolders are still separate from the owner's real files in the parent folders.

## Blocked
(none)

## Needs owner check
(none yet)

## Answers to questions the plan asked
(none yet)

## Ideas for later
(none)

## Measurements
| When | Private MB | Working set MB | Startup ms | Exe MB | Installer MB |
|------|-----------|----------------|------------|--------|--------------|

## Parity checklist (section 13 of the plan)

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
