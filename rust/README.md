# GlassFolders — Rust rebuild

This folder holds the native Rust rebuild described in
[`docs/PLAN-RUST-REBUILD.md`](../docs/PLAN-RUST-REBUILD.md). The C# app on `main` stays the
released product until the owner approves the switch.

## Layout

| Crate | Responsibility |
|---|---|
| `gf-core` | Pure logic: models, storage, layout, foldering, glass maths, backups, updates. No Windows dependency. |
| `gf-win` | Win32/COM/shell interop, capture, single instance and startup. |
| `gf-ui` | Direct2D rendering, layered windows, widgets, animation and theme tokens. |
| `gf-app` | The `GlassFolders.exe` executable: controller, tiles, popup, settings, tray and updater. |

Dependency direction: `gf-app` → `gf-ui` → `gf-win` → `gf-core`, and `gf-app` → `gf-core`.

## Build and test

Run from this folder (`rust/`):

```powershell
cargo build --workspace
cargo test --workspace

# What CI runs
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release -p gf-app
```

Run the development build:

```powershell
cargo run -p gf-app
```

The release executable is written to `target\release\GlassFolders.exe` and is ignored by git
along with `target/` and `shots/`.

## Development data

The development build uses its own names and data folders so it cannot touch an installed
copy or the owner's real data:

| What | Development location |
|---|---|
| Roaming data | `%APPDATA%\GlassFolders\RustDev` |
| Local data | `%LOCALAPPDATA%\GlassFolders\RustDev` |
| Single instance | `Local\GlassFolders.RustDev.SingleInstance` |
| Exit event | `Local\GlassFolders.RustDev.Exit` |
| IPC pipe | `\\.\pipe\GlassFolders.RustDev.IpcPipe` |
| Run key value | `GlassFolders-RustDev` |
| Tray tooltip | `GlassFolders (Rust dev)` |

The final identity (same names and data folders as the C# app) is behind the
`final-identity` cargo feature, off by default and only enabled at the owner's Gate B
cutover.

## Committed images

Only images rendered from the synthetic sample scene (see `--render-samples` in the plan)
may be committed, under `docs/rust/`. Never commit screenshots of the real desktop; `shots/`
stays local.
