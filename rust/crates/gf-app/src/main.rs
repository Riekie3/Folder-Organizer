//! GlassFolders application entry point for the Rust rebuild.
//!
//! R2.1–R2.7: one UI thread in a single-threaded COM apartment, one hidden
//! message window, a Win32 message loop that exits cleanly on `WM_QUIT`,
//! diagnostic logging in the build identity's log folder, the prototype
//! "Work" folder tile hosted on the desktop layer through `ProgmanOwnedHost`,
//! and clicking the tile opens the glass `FolderPopup` placed via
//! `PopupPlacement`.
//!
//! The manifest (PerMonitorV2 DPI) and the app icon are embedded by
//! `build.rs` from `app.rc`. Release builds use the Windows GUI subsystem
//! like the C# `WinExe`; debug builds stay console-subsystem so Ctrl+C can
//! be sent from a terminal.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod args;
mod desktop;
mod icon_cache;
mod popup;
mod tile;

use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use args::CommandLine;
use desktop::{DesktopHost, DesktopSurface, ProgmanOwnedHost};
use gf_core::config::{AppPaths, ConfigurationManager};
use gf_core::layout::{FolderTileMetrics, RectInt};
use gf_core::log::DiagnosticService;
use gf_core::model::{FolderDef, GlassAppearance};
use gf_core::popup::PopupGrid;
use gf_ui::window::LayeredWindow;
use gf_win::clock::LocalTimeClock;
use gf_win::com::ComApartment;
use gf_win::desktop::primary_work_area;
use gf_win::message_window::{
    ConsoleCloseHandler, MessageWindow, post_message, run_message_loop_with,
};
use icon_cache::{IconCacheService, LoadedItemIcon};
use popup::FolderPopup;
use tile::{FALLBACK_CELL_HEIGHT_DIP, FALLBACK_CELL_WIDTH_DIP, FolderTile};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

const WM_APP_TILE_CLICKED: u32 = WM_APP + 0x10;
const WM_APP_POPUP_CLOSE: u32 = WM_APP + 0x11;
const WM_APP_ICON_READY: u32 = WM_APP + 0x12;

fn main() -> ExitCode {
    ExitCode::from(run())
}

fn run() -> u8 {
    let command_line = match CommandLine::parse(std::env::args_os().skip(1)) {
        Ok(command_line) => command_line,
        Err(message) => {
            eprintln!("GlassFolders: {message}");
            return 2;
        }
    };

    let paths = match command_line.data_dir.as_deref() {
        Some(dir) => AppPaths::with_data_dir(dir),
        None => AppPaths::resolve(),
    };
    let log = DiagnosticService::new(paths.logs_dir(), LocalTimeClock);
    log.log_info(&format!(
        "Starting GlassFolders (host={:?}, pid={})",
        command_line.host_kind,
        std::process::id()
    ));

    match run_ui(&paths, &log) {
        Ok(code) => code,
        Err(message) => {
            log.log_error(&message, None);
            1
        }
    }
}

/// Creates the apartment, hidden window, console handler and prototype "Work"
/// desktop tile, then runs the message loop until `WM_QUIT`.
fn run_ui(paths: &AppPaths, log: &DiagnosticService) -> Result<u8, String> {
    let apartment = ComApartment::init_apartment()
        .map_err(|error| format!("COM apartment initialisation failed: {error}"))?;
    let window = MessageWindow::create()
        .map_err(|error| format!("Could not create the hidden message window: {error}"))?;
    let console_handler = match ConsoleCloseHandler::install(window.hwnd()) {
        Ok(handler) => Some(handler),
        Err(error) => {
            log.log_warn(
                &format!("Could not install the console close handler: {error}"),
                None,
            );
            None
        }
    };

    let config = ConfigurationManager::new(Some(paths.base_app_data_dir()));
    let settings = config.load_settings();
    let work_folder = select_work_folder(&config);
    let grid = PopupGrid::from_settings(&settings);
    let appearance = GlassAppearance::from_settings(&settings);
    let mut icon_cache = IconCacheService::new(paths.icon_cache_dir().to_path_buf());
    let pending_icons: Arc<Mutex<Vec<LoadedItemIcon>>> = Arc::new(Mutex::new(Vec::new()));

    let mut host = ProgmanOwnedHost::new();
    let mut tile_surface = create_prototype_work_tile(&mut host, &work_folder, window.hwnd(), log);
    let mut active_popup: Option<LayeredWindow> = None;
    let mut last_popup_closed: Option<Instant> = None;

    log.log_info("Hidden message window created; entering the message loop");
    let dispatch_hwnd = window.hwnd();
    let code = run_message_loop_with(dispatch_hwnd, |msg, _wparam, _lparam| match msg {
        WM_APP_TILE_CLICKED => {
            if active_popup.take().is_some() {
                last_popup_closed = Some(Instant::now());
                return;
            }
            if last_popup_closed.is_some_and(|closed| closed.elapsed() < Duration::from_millis(250))
            {
                return;
            }
            let Some(surface) = tile_surface.as_ref() else {
                return;
            };
            let rect = surface.screen_rect();
            let anchor = RectInt::new(
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
            );
            let close_hwnd = dispatch_hwnd;
            match FolderPopup::open(
                work_folder.clone(),
                grid,
                appearance,
                anchor,
                move || {
                    let _ = post_message(close_hwnd, WM_APP_POPUP_CLOSE, WPARAM(0), LPARAM(0));
                },
                |item| {
                    // Launch wiring lands in R2.9; popup already closes itself.
                    let _ = item;
                },
            ) {
                Ok(popup_window) => {
                    let dpi_scale = f64::from(popup_window.dpi().max(96)) / 96.0;
                    let icon_px = (appearance.icon_size * dpi_scale).round().max(16.0) as u32;
                    let mut missing = Vec::new();
                    let mut cached_any = false;
                    for item in &work_folder.items {
                        if let Some(icon) = icon_cache.try_get_cached(item, icon_px) {
                            let _ = popup_window.with_handler::<FolderPopup, _>(|p| {
                                p.set_item_icon(item.id.clone(), icon);
                            });
                            cached_any = true;
                        } else {
                            missing.push(item.clone());
                        }
                    }
                    if cached_any {
                        popup_window.invalidate();
                    }
                    if !missing.is_empty() {
                        icon_cache.load_missing(
                            missing,
                            icon_px,
                            dispatch_hwnd,
                            WM_APP_ICON_READY,
                            Arc::clone(&pending_icons),
                        );
                    }
                    log.log_info(&format!(
                        "Opened prototype popup for '{}'",
                        work_folder.name
                    ));
                    active_popup = Some(popup_window);
                }
                Err(error) => {
                    log.log_error(
                        &format!("Could not open popup for '{}'", work_folder.name),
                        Some(&error.to_string()),
                    );
                }
            }
        }
        WM_APP_ICON_READY => {
            let batch: Vec<LoadedItemIcon> = pending_icons
                .lock()
                .map(|mut guard| std::mem::take(&mut *guard))
                .unwrap_or_default();
            if batch.is_empty() {
                return;
            }
            for loaded in batch {
                icon_cache.remember(loaded.memory_key, loaded.icon.clone());
                if let Some(popup_window) = active_popup.as_ref() {
                    let _ = popup_window.with_handler::<FolderPopup, _>(|p| {
                        p.set_item_icon(loaded.item_id, loaded.icon);
                    });
                }
            }
            if let Some(popup_window) = active_popup.as_ref() {
                popup_window.invalidate();
            }
        }
        WM_APP_POPUP_CLOSE if active_popup.take().is_some() => {
            last_popup_closed = Some(Instant::now());
            log.log_info("Closed prototype popup");
        }
        _ => {}
    });

    drop(active_popup);
    if let Some(surface) = tile_surface.as_mut() {
        surface.dispose();
    }
    drop(tile_surface);
    drop(console_handler);
    drop(window);
    drop(apartment);
    log.log_info(&format!("GlassFolders exiting (code {code})"));
    Ok(u8::try_from(code).unwrap_or(1))
}

/// Hosts the "Work" folder tile on the desktop layer when Explorer is running.
fn create_prototype_work_tile(
    host: &mut ProgmanOwnedHost,
    folder: &FolderDef,
    dispatch_hwnd: HWND,
    log: &DiagnosticService,
) -> Option<DesktopSurface> {
    if !host.refresh_desktop() {
        log.log_warn(
            "Desktop shell is not available; running without the prototype folder tile",
            None,
        );
        return None;
    }

    FolderTileMetrics::set_desktop_icon_size(48.0);
    let metrics = FolderTileMetrics::for_folder_size(
        folder.size,
        FALLBACK_CELL_WIDTH_DIP,
        FALLBACK_CELL_HEIGHT_DIP,
    );
    let tile = FolderTile::new(folder, metrics).with_on_click(move || {
        let _ = post_message(dispatch_hwnd, WM_APP_TILE_CLICKED, WPARAM(0), LPARAM(0));
    });
    let size_dips = tile.window_size_dips();

    let work_area = primary_work_area();
    let x = work_area.left + 120;
    let y = work_area.top + 120;

    match host.create_surface(&folder.id, Box::new(tile), x, y, size_dips) {
        Ok(surface) => {
            log.log_info(&format!(
                "Created prototype folder tile '{}' (id={}, host={}, pos=({}, {}))",
                folder.name,
                surface.id(),
                host.name(),
                x,
                y
            ));
            Some(surface)
        }
        Err(error) => {
            log.log_error(
                &format!("Could not create prototype folder tile '{}'", folder.name),
                Some(&error.to_string()),
            );
            None
        }
    }
}

fn select_work_folder(config: &ConfigurationManager) -> FolderDef {
    let loaded = config.load_folders();
    if let Some(work) = loaded
        .folders
        .iter()
        .find(|f| f.id.eq_ignore_ascii_case("work") && f.is_visible)
    {
        return work.clone();
    }
    if let Some(first) = loaded.folders.iter().find(|f| f.is_visible) {
        return first.clone();
    }
    ConfigurationManager::create_default_folders()
        .folders
        .into_iter()
        .next()
        .expect("default folders always contain at least one folder")
}
