//! GlassFolders application entry point for the Rust rebuild.
//!
//! R2.1: one UI thread in a single-threaded COM apartment, one hidden
//! message window, a Win32 message loop that exits cleanly on `WM_QUIT`,
//! and diagnostic logging in the build identity's log folder.
//!
//! The manifest (PerMonitorV2 DPI) and the app icon are embedded by
//! `build.rs` from `app.rc`. Release builds use the Windows GUI subsystem
//! like the C# `WinExe`; debug builds stay console-subsystem so Ctrl+C can
//! be sent from a terminal.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod args;
// Wired into the controller in R2.4; the host API is exercised by this
// crate's unit tests until then.
#[allow(dead_code)]
mod desktop;

use std::process::ExitCode;

use args::CommandLine;
use gf_core::config::AppPaths;
use gf_core::log::DiagnosticService;
use gf_win::clock::LocalTimeClock;
use gf_win::com::ComApartment;
use gf_win::message_window::{ConsoleCloseHandler, MessageWindow, run_message_loop};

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
        "Starting GlassFolders (Rust rebuild, pid={})",
        std::process::id()
    ));

    match run_ui(&log) {
        Ok(code) => code,
        Err(message) => {
            log.log_error(&message, None);
            1
        }
    }
}

/// Creates the apartment, hidden window and console handler, then runs the
/// message loop until `WM_QUIT`. On error the caller logs it and exits 1.
fn run_ui(log: &DiagnosticService) -> Result<u8, String> {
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

    log.log_info("Hidden message window created; entering the message loop");
    let code = run_message_loop();

    drop(console_handler);
    drop(window);
    drop(apartment);
    log.log_info(&format!("GlassFolders exiting (code {code})"));
    Ok(u8::try_from(code).unwrap_or(1))
}
