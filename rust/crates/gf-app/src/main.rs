//! GlassFolders application entry point for the Rust rebuild.
//!
//! R2.1–R2.4: one UI thread in a single-threaded COM apartment, one hidden
//! message window, a Win32 message loop that exits cleanly on `WM_QUIT`,
//! diagnostic logging in the build identity's log folder, and the prototype
//! "Work" folder tile hosted on the desktop layer through `ProgmanOwnedHost`.
//!
//! The manifest (PerMonitorV2 DPI) and the app icon are embedded by
//! `build.rs` from `app.rc`. Release builds use the Windows GUI subsystem
//! like the C# `WinExe`; debug builds stay console-subsystem so Ctrl+C can
//! be sent from a terminal.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod args;
mod desktop;
mod tile;

use std::process::ExitCode;

use args::CommandLine;
use desktop::{DesktopHost, DesktopSurface, ProgmanOwnedHost};
use gf_core::config::{AppPaths, ConfigurationManager};
use gf_core::layout::FolderTileMetrics;
use gf_core::log::DiagnosticService;
use gf_core::model::FolderDef;
use gf_win::clock::LocalTimeClock;
use gf_win::com::ComApartment;
use gf_win::desktop::primary_work_area;
use gf_win::message_window::{ConsoleCloseHandler, MessageWindow, run_message_loop};
use tile::{FALLBACK_CELL_HEIGHT_DIP, FALLBACK_CELL_WIDTH_DIP, FolderTile};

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

    let mut host = ProgmanOwnedHost::new();
    let mut tile_surface = create_prototype_work_tile(&mut host, paths, log);

    log.log_info("Hidden message window created; entering the message loop");
    let code = run_message_loop();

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

/// Loads the "Work" folder from the dev data folder and hosts its tile on the
/// desktop layer when Explorer is running.
fn create_prototype_work_tile(
    host: &mut ProgmanOwnedHost,
    paths: &AppPaths,
    log: &DiagnosticService,
) -> Option<DesktopSurface> {
    if !host.refresh_desktop() {
        log.log_warn(
            "Desktop shell is not available; running without the prototype folder tile",
            None,
        );
        return None;
    }

    let config = ConfigurationManager::new(Some(paths.base_app_data_dir()));
    let folder = select_work_folder(&config);
    FolderTileMetrics::set_desktop_icon_size(48.0);
    let metrics = FolderTileMetrics::for_folder_size(
        folder.size,
        FALLBACK_CELL_WIDTH_DIP,
        FALLBACK_CELL_HEIGHT_DIP,
    );
    let tile = FolderTile::new(&folder, metrics);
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
