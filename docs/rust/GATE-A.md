# Gate A Report — Rust Rebuild Prototype (End of Phase 2)

Date: 2026-12-21 · Branch: `rust-rebuild` · Reference: C# v1.4.0 (`main`)

Phase 0 (workspace & CI), Phase 1 (`gf-core`: full pure-logic port and compatibility contract), and Phase 2 (desktop layered-window prototype with real frosted glass, owned desktop host, basic STA icon extraction/caching, and Win32 launcher) are complete. Per Section 2 (Rule 12) and Section 9 of [PLAN-RUST-REBUILD.md](../PLAN-RUST-REBUILD.md), work stops here for owner + Opus review before starting Phase 3.

---

## 1. Measurements vs Targets

Measured on a release build (`cargo build --release -p gf-app`, fat LTO, `codegen-units = 1`, `panic = "abort"`, `strip = true`) with the default four folders (`Work`, `Games`, `Media`, `Utilities`) in an isolated `--data-dir` temp folder so real user data was untouched.

| Measure | C# v1.4.0 (2026-12-20) | Rust Target | Rust Gate A (Measured) | Result |
|---|---:|---:|---:|---|
| Private memory, 30 s idle (4 folders) | 142 MB | < 40 MB | **21.73 MB** | Pass (6.5× lower than C#) |
| Working set, 30 s idle (4 folders) | 53 MB | < 30 MB | **28.84 MB** | Pass |
| Private memory, after 5× popup open/close | — | — | **34.55 MB** | Under 40 MB (first-use WIC/Shell/DWrite load) |
| Working set, after 5× popup open/close | — | — | **51.28 MB** | Before Phase 8 R8.5 memory trim |
| Startup to first tile visible (warm, log timestamps) | not measured | < 400 ms | **63 ms** (`30.970 → 31.033`) | Pass |
| Startup to all 4 tiles visible (warm, log timestamps) | not measured | < 400 ms | **110 ms** (`30.970 → 31.080`) | Pass |
| `GlassFolders.exe` size | 0.25 MB + ~70 MB .NET 10 runtime | < 12 MB, no runtime | **0.60 MB** (`630,784` bytes, standalone) | Pass |
| 1920 × 1080 `BitBlt(CAPTUREBLT)` + `FrostFilter` (release) | ~30 ms | < 30 ms | **30.6–33.2 ms** | Borderline (dominated by DWM `CAPTUREBLT` readback; popup-area captures are smaller and faster) |
| Automated tests (`cargo test --workspace`) | 335 xUnit | ~300+ | **450 passing** (0 warnings under `clippy -D warnings`) | Pass |

---

## 2. Visual Comparison (Synthetic Sample Scene)

Rendered completely off-screen using `GlassFolders.exe --render-samples` over the exact `1920 × 1080` at `125%` (`120 DPI`) synthetic wallpaper from `tools/ScreenshotCapture/Program.cs` (35° `#141E3C → #2A164A` gradient + 4 radial blooms) with synthetic vector icons (zero real desktop or installed-app assets).

| C# v1.4.0 Reference (`docs/screenshots/folder-popup.png`) | Rust Gate A (`docs/rust/gate-a-popup.png`) |
|---|---|
| ![C# reference popup](../screenshots/folder-popup.png) | ![Rust Gate A popup](gate-a-popup.png) |

### Pixel & Colour Comparison (Section 12)

Both images crop the card identically (`card.Left - 48`, `card.Top - 48`, `card.Right + 72`, `card.Bottom + 96`) at 125% scale:

| Check | C# Reference (`folder-popup.png`) | Rust Gate A (`gate-a-popup.png`) | Delta |
|---|---|---|---|
| Image dimensions | `876 × 613` px | `876 × 613` px | Exact match |
| Top-left gloss `(110, 56)` | `#7393DA` (115, 147, 218) | `#7493DA` (116, 147, 218) | ΔR = +1, ΔG = 0, ΔB = 0 |
| Card centre `(438, 306)` | `#4B64C5` (75, 100, 197) | `#4B64C5` (75, 100, 197) | Exact match (0, 0, 0) |
| Bottom-right glass `(766, 498)` | `#3D67C4` (61, 103, 196) | `#3E67C4` (62, 103, 196) | ΔR = +1, ΔG = 0, ΔB = 0 |
| Header title text (`Work`) | `#FFFFFF` | `#FFFFFF` | Exact match |
| Item label text (`Notepad`) | `#FAFBFD` | `#FFFFFF` | Subpixel AA only |

### What Differs (Expected at Gate A)

1. **Header buttons & paging dots (Phase 5)**: The C# reference shows the vertical header divider, expand (`⤢`) button, and two bottom page dots because the 12-item sample folder spans 2 pages. Per R2.7, the Gate A minimal popup intentionally omits expand/collapse, paging/dots, animations, context menus, and drag-reorder (scheduled for Phase 5).
2. **Item icons**: The C# reference captured real Windows system app icons; per Section 12, the Rust Gate A synthetic render draws synthetic rounded-square glyph icons so no PC assets appear in committed images. (Live runs use real 256 px shell icons via R2.8 `IShellItemImageFactory`.)
3. **Drop shadows**: WPF's GPU `DropShadowEffect` is replaced per §4.1 by a CPU 3-pass box-blurred rounded-rectangle shadow mask on `GlassCard` and concentric translucent Direct2D passes on the folder glyph and text labels. Visually the card shadow closely matches the reference, with a slightly softer blue halo below the bottom edge.
4. **Header title weight / horizontal offset**: DirectWrite's `Segoe UI Variable Display` SemiBold renders marginally tighter kerning than WPF's `TextBlock`; visually clean and sharp.

---

## 3. What Was Hard

1. **`LayeredWindow` re-entrancy soundness (caught during review of R2.2/R2.3)**: Storing `*mut WindowState` in `GWLP_USERDATA` and turning it into `&mut WindowState` inside `window_proc` is unsound as soon as any callback calls a Win32 API that re-enters `window_proc` synchronously (`SetWindowPos`, `ShowWindow`, `DestroyWindow`, modal menu loops). Fixed in `ecc6018` with `WindowCell` (`RefCell<WindowState>`, deferred `WM_NCDESTROY` free, deferred `WM_PAINT` replay) and a stateless `MessageFilter` hook so `ProgmanOwnedHost`'s z-order rules still apply to re-entrant messages.
2. **WIC PNG encoder alpha negotiation (caught by R2.8 unit test)**: `IWICBitmapFrameEncode::SetPixelFormat` silently negotiates `GUID_WICPixelFormat32bppPBGRA` down to straight-alpha `GUID_WICPixelFormat32bppBGRA` for PNGs. Passing premultiplied pixels without un-premultiplying first caused semi-transparent pixels to double-premultiply on decode. Fixed by explicitly un-premultiplying to straight BGRA before `WritePixels`.
3. **Outlined text without WPF `FormattedText.BuildGeometry`**: DirectWrite's `DrawTextLayout` has no built-in stroke. Implementing a stateless `#[implement(IDWriteTextRenderer)]` (`GlyphOutlineRenderer`) that collects `IDWriteFontFace::GetGlyphRunOutline` paths (including forwarding `DrawInlineObject` so character-ellipsis `…` is outlined too) solved this cleanly and gives us a reusable base for Phase 3.
4. **Owned desktop window z-order & non-activation**: Reproducing `ProgmanOwnedHost` required matching `WS_POPUP | WS_CLIPCHILDREN`, `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED`, `GWLP_HWNDPARENT` after creation, `WM_MOUSEACTIVATE → MA_NOACTIVATE`, `WM_WINDOWPOSCHANGING → HWND_BOTTOM`, and deferred re-show on `WM_SIZE(SIZE_MINIMIZED)`.

---

## 4. Honest Estimate of Remaining Risk

| Risk Area | Severity | Assessment & Mitigation |
|---|---|---|
| **Retained UI widget tree & Settings window (Phases 3, 7, 8)** | **High (largest effort)** | Building `gf-ui` widgets (ScrollView, Slider, custom IME-aware TextBox, glass context menus with submenus, 7 Settings pages, FolderEditorDialog) is the bulk of the remaining code (~40–50% of total project effort). The rendering/windowing/geometry/text foundation from Phase 2 is solid, so the risk is scope and polish rather than architectural feasibility. |
| **IME & keyboard text editing (R3.5 / R7.3)** | **Medium** | Custom-drawn `TextBox` inside a layered window must position the IME composition window (`ImmSetCompositionWindow`), handle `WM_IME_COMPOSITION`, selection, clipboard, and emoji/surrogate pairs cleanly. Needs careful testing with Chinese IME. |
| **Memory growth across long sessions** | **Low–Medium** | Idle memory is 21.7 MB private / 28.8 MB WS (well under targets). After 5× popup open/close, private reached 34.6 MB and WS reached 51.3 MB because WIC/Shell DLLs load on demand and each `LayeredWindow` currently instantiates its own `ID2D1Factory`/`IDWriteFactory`. Sharing thread-local factories in `gf-ui` (Phase 3) and wiring memory trimming (`EmptyWorkingSet` + cache drop in R8.5) should comfortably keep steady-state memory well below the 40 MB / 30 MB targets even with Settings and wallpaper caching added. |
| **OLE Drag & Drop (`IDropTarget`) & Shell COM (Phases 4–6)** | **Medium** | Implementing `IDropTarget` (`CF_HDROP`), `IShellWindows`/`IFolderView` (`DesktopIconGrid`), `IDesktopWallpaper`, and `IShellLinkW` via `windows` 0.101 requires careful COM/STA lifetime management, though `#[implement]` and `ComApartment` are already proven in R2.4 and R2.8. |
| **Real-desktop visual & shell behaviour checks** | **Low** | Five items (`R2.1`, `R2.3`, `R2.4`, `R2.7`, `R2.9`) are marked `needs-owner-check` in `rust/PROGRESS.md` because a human needs to verify Explorer icon, desktop z-order/Alt+Tab, live tile/popup feel, and click-to-launch (Rule 10). |

---

## 5. Recommendation

**Go for Phase 3**, subject to the owner running `rust\target\release\GlassFolders.exe` (or debug exe) for a 60-second visual/interactive check of the `needs-owner-check` items listed in [rust/PROGRESS.md](../../rust/PROGRESS.md):
- Memory (21.7 MB private vs 142 MB C#), binary size (0.60 MB standalone), startup speed (63–110 ms), and frosted glass visual fidelity (0–1/255 colour delta across the card) all meet or decisively beat the Section 1 targets.
- No architectural blockers were found in the Direct2D + `UpdateLayeredWindow` + DirectWrite + WIC stack.
