//! GlassFolders application entry point for the Rust rebuild.
//!
//! R2.1–R2.10: one UI thread in a single-threaded COM apartment, one hidden
//! message window, a Win32 message loop that exits cleanly on `WM_QUIT`,
//! diagnostic logging in the build identity's log folder, the default desktop
//! folder tiles hosted on `ProgmanOwnedHost`, clicking a tile opens the glass
//! `FolderPopup` with background STA icon loading and `ShellExecuteExW` launch,
//! and `--render-samples <dir>` produces the Gate A synthetic popup PNG.
//!
//! The manifest (PerMonitorV2 DPI) and the app icon are embedded by
//! `build.rs` from `app.rc`. Release builds use the Windows GUI subsystem
//! like the C# `WinExe`; debug builds stay console-subsystem so Ctrl+C can
//! be sent from a terminal.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod args;
mod desktop;
mod folder_editor;
mod gallery;
mod icon_cache;
mod monitors;
mod placement;
mod popup;
mod recovery;
mod samples;
mod settings;
mod tile;
mod tray;
mod updater;
mod wallpaper;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use args::CommandLine;
use desktop::{DesktopHost, DesktopHostKind, DesktopSurface, create_desktop_host};
use folder_editor::FolderEditorDialog;
use gf_core::backup::{BackupService, ImportMode, ImportPlan, ImportPlanner};
use gf_core::config::{AppPaths, ConfigurationManager};
use gf_core::folders::FolderManager;
use gf_core::icons::ItemIconFiles;
use gf_core::launch::{LaunchRequest, Launcher};
use gf_core::layout::{
    DesktopGrid, FolderTileMetrics, MonitorDisplacementManager, RectInt, TileLayout,
    TileLayoutStore,
};
use gf_core::log::DiagnosticService;
use gf_core::model::{
    AppSettings, AppTheme, FolderDef, FolderItem, FolderItemType, FolderSize, GlassAppearance,
};
use gf_core::popup::PopupGrid;
use gf_ui::anim::AnimationService;
use gf_ui::appearance::AppearanceService;
use gf_ui::dialogs::{
    GlassMessageBox, GlassMessageBoxOptions, GlassMessageButtons, GlassMessageKind,
    GlassMessageResult, GlassPromptDialog,
};
use gf_ui::glass::window::{GlassWindow, GlassWindowOptions};
use gf_ui::menu::{GlassMenuItem, show_glass_menu};
use gf_ui::window::LayeredWindow;
use gf_win::clock::LocalTimeClock;
use gf_win::com::{ComApartment, OleApartment};
use gf_win::desktop::primary_work_area;
use gf_win::drop_target::{FileDropEvent, FileDropRegistration, register_file_drop};
use gf_win::message_window::{
    ConsoleCloseHandler, MessageWindow, kill_timer, post_message, run_message_loop_with, set_timer,
};
use gf_win::shell::dialogs::{
    add_applications_options, add_files_options, add_folders_options, change_item_icon_options,
    choose_folder_picture_options, export_backup_options, pick_open_paths, pick_save_path,
    popup_add_items_options, restore_backup_options,
};
use gf_win::shell::icon_grid;
use gf_win::shell::launch::ShellLauncher;
use gf_win::shell::shortcut::ShellShortcutResolver;
use gf_win::shell_watcher::{ShellEvent, ShellWatcher};
use gf_win::single_instance::{
    CMD_SHOW_SETTINGS, SingleInstanceGuard, SingleInstanceNames, send_command,
};
use gf_win::startup::{
    is_startup_enabled, repair_startup_path, set_startup, trim_working_set, wait_for_shell_ready,
};
use gf_win::tray::{
    TrayIcon, WM_TRAY_CALLBACK, cursor_screen_pos, set_foreground as set_tray_foreground,
};
use gf_win::wic::{decode_image_bytes_pbgra, max_frame_dimension};
use icon_cache::{IconCacheService, LoadedItemIcon};
use monitors::{
    MONITOR_DEBOUNCE_TIMER_ID, MonitorService, apply_monitors_changed, register_folder_placement,
};
use placement::{
    TILE_SETTLE_TIMER_ID, TileSettle, collect_obstacles, find_free_spot, has_restored_position,
    migrate_layout_to_v2, move_folder_to_monitor, save_position, snap_dropped_position, window_px,
};
use popup::{FolderPopup, PopupItemAction};
use recovery::{ExplorerRecoveryDriver, RECOVERY_TIMER_ID, verify_all_surfaces};
use settings::{SettingsEvent, SettingsModel, SettingsPage, SettingsWindow};
use tile::{FALLBACK_CELL_HEIGHT_DIP, FALLBACK_CELL_WIDTH_DIP, FolderTile};
use tray::{
    TRAY_CMD_ABOUT, TRAY_CMD_EXIT, TRAY_CMD_NEW_FOLDER, TRAY_CMD_RECOVER_NOW, TRAY_CMD_SETTINGS,
    TRAY_CMD_TOGGLE_HIDE, TRAY_CMD_TOGGLE_PAUSE, build_tray_menu,
};
use updater::{UPDATE_FIRST_CHECK_MS, UPDATE_INTERVAL_MS, UPDATE_TIMER_ID, UpdateController};
use wallpaper::{BACKDROP_REFRESH_DELAY_MS, BACKDROP_REFRESH_TIMER_ID, WallpaperService};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    WM_APP, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER,
};

const APP_ICO_BYTES: &[u8] = include_bytes!("../../../../assets/app.ico");

const WM_APP_TILE_CLICKED: u32 = WM_APP + 0x10;
const WM_APP_POPUP_CLOSE: u32 = WM_APP + 0x11;
const WM_APP_ICON_READY: u32 = WM_APP + 0x12;
const WM_APP_GALLERY_THEME: u32 = WM_APP + 0x13;
const WM_APP_GALLERY_CLOSE: u32 = WM_APP + 0x14;
const WM_APP_SHELL_LOST: u32 = WM_APP + 0x15;
const WM_APP_SHELL_READY: u32 = WM_APP + 0x16;
const WM_APP_SYSTEM_RESUMED: u32 = WM_APP + 0x17;
const WM_APP_DISPLAY_CHANGED: u32 = WM_APP + 0x18;
const WM_APP_SETTING_CHANGED: u32 = WM_APP + 0x19;
const WM_APP_TILE_DROP_ENTER: u32 = WM_APP + 0x1A;
const WM_APP_TILE_DROP_LEAVE: u32 = WM_APP + 0x1B;
const WM_APP_TILE_FILES_DROPPED: u32 = WM_APP + 0x1C;
const WM_APP_TILE_DRAG_MOVE: u32 = WM_APP + 0x1D;
const WM_APP_TILE_DRAG_END: u32 = WM_APP + 0x1E;
const WM_APP_TILE_CONTEXT_MENU: u32 = WM_APP + 0x1F;
const WM_APP_POPUP_REORDER: u32 = WM_APP + 0x20;
const WM_APP_POPUP_DROP_ENTER: u32 = WM_APP + 0x21;
const WM_APP_POPUP_DROP_LEAVE: u32 = WM_APP + 0x22;
const WM_APP_POPUP_FILES_DROPPED: u32 = WM_APP + 0x23;
const WM_APP_POPUP_ADD_ITEMS: u32 = WM_APP + 0x24;
const WM_APP_POPUP_ITEM_ACTION: u32 = WM_APP + 0x25;
const WM_APP_SETTINGS_EVENT: u32 = WM_APP + 0x26;
const WM_APP_OPEN_SETTINGS: u32 = WM_APP + 0x27;
const WM_APP_IPC_COMMAND: u32 = WM_APP + 0x28;
const WM_APP_IPC_EXIT: u32 = WM_APP + 0x29;
const WM_APP_UPDATE_RESULT: u32 = WM_APP + 0x2A;

const MEMORY_TRIM_TIMER_ID: usize = 0x4746_0301;
const MEMORY_TRIM_DELAY_MS: u32 = 5_000;

const MENU_CMD_OPEN: u32 = 1;
const MENU_CMD_RENAME: u32 = 2;
const MENU_CMD_ADD_APPLICATION: u32 = 3;
const MENU_CMD_ADD_FILES: u32 = 4;
const MENU_CMD_ADD_FOLDERS: u32 = 5;
const MENU_CMD_APPEARANCE: u32 = 6;
const MENU_CMD_DELETE: u32 = 7;
const MENU_CMD_SETTINGS: u32 = 8;
const MENU_CMD_SIZE_SMALL: u32 = 10;
const MENU_CMD_SIZE_MEDIUM: u32 = 11;
const MENU_CMD_SIZE_LARGE: u32 = 12;
const MENU_CMD_CHOOSE_PICTURE: u32 = 20;
const MENU_CMD_REMOVE_PICTURE: u32 = 21;
const MENU_CMD_EXIT: u32 = 99;
const MENU_CMD_GLYPH_BASE: u32 = 500;
const MENU_CMD_MOVE_MONITOR_BASE: u32 = 1000;

const FOLDER_GLYPHS: &[&str] = &[
    "Briefcase",
    "Gamepad",
    "Play",
    "Gear",
    "Code",
    "Palette",
    "Document",
    "Folder",
];

type PendingDrops = Arc<Mutex<Vec<(usize, Vec<PathBuf>)>>>;
type PendingTilePoint = Arc<Mutex<Option<(usize, i32, i32)>>>;
type PendingReorders = Arc<Mutex<Vec<(String, usize, usize)>>>;
type PendingPopupDrops = Arc<Mutex<Vec<Vec<PathBuf>>>>;
type PendingItemActions = Arc<Mutex<Vec<PopupItemAction>>>;

/// Open popup state: `_drop_reg` is declared before `window` so `RevokeDragDrop`
/// runs while the popup HWND is still alive.
struct ActivePopup {
    tile_index: usize,
    _drop_reg: Option<FileDropRegistration>,
    window: LayeredWindow,
}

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

    if let Some(dir) = command_line.render_samples.as_deref() {
        let Ok(_com) = ComApartment::init_apartment() else {
            eprintln!("GlassFolders: COM apartment initialisation failed");
            return 1;
        };
        return match samples::render_all_samples(dir) {
            Ok(()) => 0,
            Err(message) => {
                eprintln!("GlassFolders: {message}");
                1
            }
        };
    }

    if command_line.gallery {
        return match run_gallery() {
            Ok(code) => code,
            Err(message) => {
                eprintln!("GlassFolders: {message}");
                1
            }
        };
    }

    let paths = match command_line.data_dir.as_deref() {
        Some(dir) => AppPaths::with_data_dir(dir),
        None => AppPaths::resolve(),
    };
    let log = Arc::new(DiagnosticService::new(paths.logs_dir(), LocalTimeClock));
    log.log_info(&format!(
        "Starting GlassFolders (host={:?}, pid={})",
        command_line.host_kind,
        std::process::id()
    ));

    match run_ui(
        &paths,
        command_line.host_kind,
        command_line.tray,
        command_line.reset,
        Arc::clone(&log),
    ) {
        Ok(code) => code,
        Err(message) => {
            log.log_error(&message, None);
            1
        }
    }
}

fn run_gallery() -> Result<u8, String> {
    let _apartment = ComApartment::init_apartment()
        .map_err(|e| format!("COM apartment initialisation failed: {e}"))?;
    let msg_win = MessageWindow::create()
        .map_err(|e| format!("Could not create hidden message window: {e}"))?;
    let _ctrl = ConsoleCloseHandler::install(msg_win.hwnd()).ok();

    let mut appearance = AppearanceService::new();
    let mut settings = AppSettings {
        theme: AppTheme::Dark,
        ..Default::default()
    };
    appearance.apply(&settings);

    let dispatch_hwnd = msg_win.hwnd();
    let close_hwnd = dispatch_hwnd;
    let theme_hwnd = dispatch_hwnd;
    let root = gallery::build_gallery_root(
        appearance.is_light(),
        gallery::GalleryCallbacks {
            on_theme_change: Some(Box::new(move |is_light| {
                let _ = post_message(
                    theme_hwnd,
                    WM_APP_GALLERY_THEME,
                    WPARAM(usize::from(is_light)),
                    LPARAM(0),
                );
            })),
            on_close: Some(Box::new(move || {
                let _ = post_message(close_hwnd, WM_APP_GALLERY_CLOSE, WPARAM(0), LPARAM(0));
            })),
        },
    );

    let mut opts = GlassWindowOptions::new(
        "GlassFolders Control Gallery",
        gallery::GALLERY_CARD_WIDTH,
        gallery::GALLERY_CARD_HEIGHT,
    );
    opts.tool_window = false;
    opts.on_close = Some(Box::new(move || {
        let _ = post_message(dispatch_hwnd, WM_APP_GALLERY_CLOSE, WPARAM(0), LPARAM(0));
    }));

    let gallery_win = GlassWindow::new(opts, &appearance, root)
        .map_err(|e| format!("Could not create gallery window: {e}"))?;
    gallery_win.show();

    let code = run_message_loop_with(dispatch_hwnd, |msg, wparam, _lparam| match msg {
        WM_APP_GALLERY_THEME => {
            let is_light = wparam.0 != 0;
            settings.theme = if is_light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            };
            appearance.apply(&settings);
            gallery_win.apply_appearance(
                appearance.glass(),
                appearance.is_light(),
                appearance.is_glass_allowed(),
            );
        }
        WM_APP_GALLERY_CLOSE => {
            let _ = post_message(
                dispatch_hwnd,
                windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        _ => {}
    });
    drop(gallery_win);
    Ok(u8::try_from(code).unwrap_or(1))
}

/// Creates the OLE apartment, hidden window, console handler and desktop folder
/// tiles, then runs the message loop until `WM_QUIT`.
fn run_ui(
    paths: &AppPaths,
    host_kind: DesktopHostKind,
    tray_mode: bool,
    reset_layout: bool,
    log: Arc<DiagnosticService>,
) -> Result<u8, String> {
    let apartment = OleApartment::init()
        .map_err(|error| format!("OLE apartment initialisation failed: {error}"))?;
    let window = MessageWindow::create()
        .map_err(|error| format!("Could not create the hidden message window: {error}"))?;
    let dispatch_hwnd = window.hwnd();

    let ipc_commands: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let ipc_cmd_q = Arc::clone(&ipc_commands);
    let ipc_hwnd_raw = dispatch_hwnd.0 as usize;
    let ipc_exit_hwnd_raw = dispatch_hwnd.0 as usize;
    let single_instance = match SingleInstanceGuard::acquire(
        SingleInstanceNames::current_identity(),
        move |cmd| {
            if let Ok(mut q) = ipc_cmd_q.lock() {
                q.push(cmd);
            }
            let target = HWND(ipc_hwnd_raw as *mut core::ffi::c_void);
            let _ = post_message(target, WM_APP_IPC_COMMAND, WPARAM(0), LPARAM(0));
        },
        move || {
            let target = HWND(ipc_exit_hwnd_raw as *mut core::ffi::c_void);
            let _ = post_message(target, WM_APP_IPC_EXIT, WPARAM(0), LPARAM(0));
        },
    ) {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => {
            let sent = send_command(gf_core::identity::IPC_PIPE_NAME, CMD_SHOW_SETTINGS, 2000);
            log.log_info(&format!(
                "Another instance is already running; sent {CMD_SHOW_SETTINGS} (ok={sent})"
            ));
            drop(window);
            drop(apartment);
            return Ok(0);
        }
        Err(error) => {
            log.log_warn(
                &format!("Could not acquire single-instance mutex: {error}"),
                None,
            );
            None
        }
    };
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

    let config = Arc::new(ConfigurationManager::new(Some(paths.base_app_data_dir())));
    let mut folder_manager = FolderManager::new(Arc::clone(&config));
    folder_manager.set_item_icons_directory(paths.item_icons_dir());
    let mut settings = config.load_settings();
    log.set_current_log_level(DiagnosticService::level_for(Some(&settings.log_level)));

    if !paths.is_portable()
        && let Some(previous) = repair_startup_path()
    {
        log.log_info(&format!("Repaired startup entry (was: {previous})"));
    }

    if tray_mode {
        log.log_info("GlassFolders started in --tray mode. Waiting for Windows shell...");
        let delay = settings.startup_delay_seconds.max(0) as u32;
        if !wait_for_shell_ready(Duration::from_secs(30), delay) {
            log.log_warn(
                "Timed out waiting for Windows shell window to be ready.",
                None,
            );
        }
    }
    let folders = select_visible_folders(&folder_manager);
    let mut grid = PopupGrid::from_settings(&settings);
    let mut appearance = GlassAppearance::from_settings(&settings);
    let mut appearance_service = AppearanceService::new();
    appearance_service.apply(&settings);
    let mut anim_service = AnimationService::new();
    anim_service.set_settings(settings.animation.clone());
    let mut icon_cache = IconCacheService::new(paths.icon_cache_dir().to_path_buf());
    let pending_icons: Arc<Mutex<Vec<LoadedItemIcon>>> = Arc::new(Mutex::new(Vec::new()));
    let pending_drops: PendingDrops = Arc::new(Mutex::new(Vec::new()));
    let pending_drag_move: PendingTilePoint = Arc::new(Mutex::new(None));
    let pending_drag_end: PendingTilePoint = Arc::new(Mutex::new(None));
    let pending_context_menu: PendingTilePoint = Arc::new(Mutex::new(None));
    let pending_reorders: PendingReorders = Arc::new(Mutex::new(Vec::new()));
    let pending_popup_drops: PendingPopupDrops = Arc::new(Mutex::new(Vec::new()));
    let pending_item_actions: PendingItemActions = Arc::new(Mutex::new(Vec::new()));

    let layout_path = paths
        .base_app_data_dir()
        .join(format!("poc-layout-{}.json", host_kind.layout_suffix()));
    if reset_layout && layout_path.exists() {
        let _ = std::fs::remove_file(&layout_path);
        log.log_info(&format!(
            "Reset layout requested (--reset); deleted {}",
            layout_path.display()
        ));
    }
    let layout_store = TileLayoutStore::new(layout_path);
    let mut tile_layout = layout_store.load();

    let watch_hwnd = dispatch_hwnd;
    let mut shell_watcher = match ShellWatcher::new(move |event| {
        let msg = match event {
            ShellEvent::ShellLost => WM_APP_SHELL_LOST,
            ShellEvent::ShellReady => WM_APP_SHELL_READY,
            ShellEvent::SystemResumed => WM_APP_SYSTEM_RESUMED,
            ShellEvent::DisplayChanged | ShellEvent::DpiChanged => WM_APP_DISPLAY_CHANGED,
            ShellEvent::SettingChanged(_) => WM_APP_SETTING_CHANGED,
        };
        let _ = post_message(watch_hwnd, msg, WPARAM(0), LPARAM(0));
    }) {
        Ok(watcher) => Some(watcher),
        Err(error) => {
            log.log_warn(&format!("Could not start ShellWatcher: {error}"), None);
            None
        }
    };

    let mut monitor_service = MonitorService::new(Some(dispatch_hwnd), Arc::clone(&log));
    let mut displacement = MonitorDisplacementManager::new();
    let mut wallpaper_service = WallpaperService::new(Arc::clone(&log));
    let mut host = create_desktop_host(host_kind);
    let (mut tile_surfaces, mut drop_registrations, mut cell_dip) = create_desktop_tiles(
        host.as_mut(),
        &folders,
        &settings,
        &mut folder_manager,
        &mut tile_layout,
        &layout_store,
        &monitor_service,
        &mut displacement,
        dispatch_hwnd,
        TileEventQueues {
            pending_drops: Arc::clone(&pending_drops),
            pending_drag_move: Arc::clone(&pending_drag_move),
            pending_drag_end: Arc::clone(&pending_drag_end),
            pending_context_menu: Arc::clone(&pending_context_menu),
        },
        &log,
    );
    let mut active_settle: Option<TileSettle> = None;
    refresh_all_tile_backdrops(
        &mut wallpaper_service,
        &tile_surfaces,
        monitor_service.primary_monitor().dpi_scale,
    );
    set_timer(dispatch_hwnd, MEMORY_TRIM_TIMER_ID, MEMORY_TRIM_DELAY_MS);
    if let (Some(watcher), Some(desktop)) = (shell_watcher.as_mut(), host.desktop()) {
        watcher.watch(desktop.progman);
    }
    let mut recovery = ExplorerRecoveryDriver::new(Arc::clone(&log), Some(dispatch_hwnd), None);
    let mut update_controller = UpdateController::new();
    set_timer(dispatch_hwnd, UPDATE_TIMER_ID, UPDATE_FIRST_CHECK_MS);
    let mut tray_icon = match TrayIcon::new(dispatch_hwnd, 1, APP_ICO_BYTES) {
        Ok(icon) => Some(icon),
        Err(err) => {
            log.log_warn(&format!("Could not create tray icon: {err}"), None);
            None
        }
    };
    let mut folders_hidden = false;
    let mut is_paused = false;
    let mut active_popup: Option<ActivePopup> = None;
    let mut active_settings: Option<SettingsWindow> = None;
    let mut pending_settings_page: Option<SettingsPage> = None;
    let mut last_popup_closed: Option<(usize, Instant)> = None;

    log.log_info("Hidden message window created; entering the message loop");
    let code = run_message_loop_with(dispatch_hwnd, |msg, wparam, lparam| match msg {
        WM_APP_TILE_CLICKED => {
            let index = wparam.0;
            if let Some(open) = active_popup.as_ref() {
                if open.tile_index == index {
                    let _ = open.window.with_handler_ctx::<FolderPopup, _>(|p, ctx| {
                        p.dismiss(ctx);
                    });
                    return;
                }
                if let Some(old) = active_popup.take() {
                    set_tile_open(&tile_surfaces, old.tile_index, false);
                    last_popup_closed = Some((old.tile_index, Instant::now()));
                }
            }
            if last_popup_closed.is_some_and(|(last_idx, closed)| {
                last_idx == index && closed.elapsed() < Duration::from_millis(250)
            }) {
                return;
            }
            let Some(surface) = tile_surfaces.get(index) else {
                return;
            };
            let folder = folder_manager
                .get_folder(surface.id())
                .cloned()
                .or_else(|| folders.get(index).cloned());
            let Some(folder) = folder else {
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
            let reorder_hwnd = dispatch_hwnd;
            let add_hwnd = dispatch_hwnd;
            let action_hwnd = dispatch_hwnd;
            let reorder_folder_id = folder.id.clone();
            let reorder_queue = Arc::clone(&pending_reorders);
            let action_queue = Arc::clone(&pending_item_actions);
            match FolderPopup::open(
                folder.clone(),
                grid,
                appearance,
                *appearance_service.colors(),
                settings.animation.clone(),
                settings.check_missing_targets,
                anchor,
                move || {
                    let _ = post_message(close_hwnd, WM_APP_POPUP_CLOSE, WPARAM(index), LPARAM(0));
                },
                |item| {
                    ShellLauncher::launch_item(&item);
                },
                move |from, to| {
                    if let Ok(mut guard) = reorder_queue.lock() {
                        guard.push((reorder_folder_id.clone(), from, to));
                    }
                    let _ = post_message(reorder_hwnd, WM_APP_POPUP_REORDER, WPARAM(0), LPARAM(0));
                },
                move || {
                    let _ = post_message(add_hwnd, WM_APP_POPUP_ADD_ITEMS, WPARAM(0), LPARAM(0));
                },
                move |action| {
                    if let Ok(mut guard) = action_queue.lock() {
                        guard.push(action);
                    }
                    let _ =
                        post_message(action_hwnd, WM_APP_POPUP_ITEM_ACTION, WPARAM(0), LPARAM(0));
                },
            ) {
                Ok(popup_window) => {
                    set_tile_open(&tile_surfaces, index, true);
                    let dpi_scale = f64::from(popup_window.dpi().max(96)) / 96.0;
                    let icon_px = (appearance.icon_size * dpi_scale).round().max(16.0) as u32;
                    let mut missing = Vec::new();
                    let mut cached_any = false;
                    for item in &folder.items {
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
                    let drop_hwnd_raw = dispatch_hwnd.0 as usize;
                    let drop_queue = Arc::clone(&pending_popup_drops);
                    let drop_reg = register_file_drop(popup_window.hwnd(), move |event| {
                        let target_hwnd = HWND(drop_hwnd_raw as *mut core::ffi::c_void);
                        match event {
                            FileDropEvent::DragEnter => {
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_POPUP_DROP_ENTER,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                            FileDropEvent::DragLeave => {
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_POPUP_DROP_LEAVE,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                            FileDropEvent::DropFiles(paths) => {
                                if let Ok(mut guard) = drop_queue.lock() {
                                    guard.push(paths);
                                }
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_POPUP_FILES_DROPPED,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                    })
                    .ok();
                    log.log_info(&format!("Opened prototype popup for '{}'", folder.name));
                    active_popup = Some(ActivePopup {
                        tile_index: index,
                        _drop_reg: drop_reg,
                        window: popup_window,
                    });
                }
                Err(error) => {
                    log.log_error(
                        &format!("Could not open popup for '{}'", folder.name),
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
                if let Some(open) = active_popup.as_ref() {
                    let _ = open.window.with_handler::<FolderPopup, _>(|p| {
                        p.set_item_icon(loaded.item_id, loaded.icon);
                    });
                }
            }
            if let Some(open) = active_popup.as_ref() {
                open.window.invalidate();
            }
        }
        WM_APP_POPUP_CLOSE => {
            if let Some(old) = active_popup.take() {
                set_tile_open(&tile_surfaces, old.tile_index, false);
                last_popup_closed = Some((wparam.0, Instant::now()));
                set_timer(dispatch_hwnd, MEMORY_TRIM_TIMER_ID, MEMORY_TRIM_DELAY_MS);
                log.log_info("Closed prototype popup");
            }
        }
        WM_APP_POPUP_REORDER => {
            let batch: Vec<(String, usize, usize)> = pending_reorders
                .lock()
                .map(|mut guard| std::mem::take(&mut *guard))
                .unwrap_or_default();
            for (folder_id, from, to) in batch {
                if folder_manager.reorder_item(&folder_id, from, to) {
                    log.log_info(&format!(
                        "Reordered item in folder '{folder_id}' from {from} to {to}"
                    ));
                }
            }
        }
        WM_APP_POPUP_DROP_ENTER => {
            if let Some(open) = active_popup.as_ref() {
                let _ = open
                    .window
                    .with_handler_ctx::<FolderPopup, _>(|p, ctx| p.set_file_drag_over(true, ctx));
            }
        }
        WM_APP_POPUP_DROP_LEAVE => {
            if let Some(open) = active_popup.as_ref() {
                let _ = open
                    .window
                    .with_handler_ctx::<FolderPopup, _>(|p, ctx| p.set_file_drag_over(false, ctx));
            }
        }
        WM_APP_POPUP_FILES_DROPPED => {
            let batches: Vec<Vec<PathBuf>> = pending_popup_drops
                .lock()
                .map(|mut guard| std::mem::take(&mut *guard))
                .unwrap_or_default();
            if let Some(open) = active_popup.as_ref() {
                let _ = open
                    .window
                    .with_handler_ctx::<FolderPopup, _>(|p, ctx| p.set_file_drag_over(false, ctx));
                if let Some(surface) = tile_surfaces.get(open.tile_index) {
                    let folder_id = surface.id().to_owned();
                    let mut added = Vec::new();
                    for paths in batches {
                        for path in paths {
                            let item = folder_item_from_path(&path);
                            if folder_manager.add_item(&folder_id, item.clone()) {
                                added.push(item);
                            }
                        }
                    }
                    if !added.is_empty()
                        && let Some(updated) = folder_manager.get_folder(&folder_id).cloned()
                    {
                        let _ = open.window.with_handler_ctx::<FolderPopup, _>(|p, ctx| {
                            p.refresh_folder(updated.clone(), ctx);
                        });
                        let dpi_scale = f64::from(open.window.dpi().max(96)) / 96.0;
                        let icon_px = (appearance.icon_size * dpi_scale).round().max(16.0) as u32;
                        let mut missing = Vec::new();
                        for item in &added {
                            if let Some(icon) = icon_cache.try_get_cached(item, icon_px) {
                                let _ = open.window.with_handler::<FolderPopup, _>(|p| {
                                    p.set_item_icon(item.id.clone(), icon);
                                });
                            } else {
                                missing.push(item.clone());
                            }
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
                        open.window.invalidate();
                        if let Some(win) = surface.window() {
                            let _ = win.with_handler::<FolderTile, _>(|tile| {
                                let m = tile.metrics();
                                tile.apply(&updated, m, settings.show_item_count);
                            });
                            win.invalidate();
                        }
                        log.log_info(&format!(
                            "Dropped {} files into open popup '{}'",
                            added.len(),
                            updated.name
                        ));
                    }
                }
            }
        }
        WM_APP_POPUP_ADD_ITEMS => {
            if let Some(open) = active_popup.as_ref()
                && let Some(surface) = tile_surfaces.get(open.tile_index)
            {
                let folder_id = surface.id().to_owned();
                let folder_name = folder_manager
                    .get_folder(&folder_id)
                    .map(|f| f.name.clone())
                    .unwrap_or_else(|| folder_id.clone());
                let _ = open
                    .window
                    .with_handler::<FolderPopup, _>(|p| p.set_showing_dialog(true));
                let picked = pick_open_paths(
                    Some(open.window.hwnd()),
                    &popup_add_items_options(&folder_name),
                );
                let _ = open
                    .window
                    .with_handler::<FolderPopup, _>(|p| p.set_showing_dialog(false));
                open.window.show();
                if let Ok(paths) = picked
                    && !paths.is_empty()
                {
                    let mut added = Vec::new();
                    for path in paths {
                        let item = folder_item_from_path(&path);
                        if folder_manager.add_item(&folder_id, item.clone()) {
                            added.push(item);
                        }
                    }
                    if !added.is_empty()
                        && let Some(updated) = folder_manager.get_folder(&folder_id).cloned()
                    {
                        let _ = open.window.with_handler_ctx::<FolderPopup, _>(|p, ctx| {
                            p.refresh_folder(updated.clone(), ctx);
                        });
                        let dpi_scale = f64::from(open.window.dpi().max(96)) / 96.0;
                        let icon_px = (appearance.icon_size * dpi_scale).round().max(16.0) as u32;
                        let mut missing = Vec::new();
                        for item in &added {
                            if let Some(icon) = icon_cache.try_get_cached(item, icon_px) {
                                let _ = open.window.with_handler::<FolderPopup, _>(|p| {
                                    p.set_item_icon(item.id.clone(), icon);
                                });
                            } else {
                                missing.push(item.clone());
                            }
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
                        open.window.invalidate();
                        if let Some(win) = surface.window() {
                            let _ = win.with_handler::<FolderTile, _>(|tile| {
                                let m = tile.metrics();
                                tile.apply(&updated, m, settings.show_item_count);
                            });
                            win.invalidate();
                        }
                        log.log_info(&format!(
                            "Added {} items to '{}'",
                            added.len(),
                            updated.name
                        ));
                    }
                }
            }
        }
        WM_APP_POPUP_ITEM_ACTION => {
            let actions: Vec<PopupItemAction> = pending_item_actions
                .lock()
                .map(|mut guard| std::mem::take(&mut *guard))
                .unwrap_or_default();
            for action in actions {
                match action {
                    PopupItemAction::OpenLocation(item) => {
                        let _ = ShellLauncher::open_location(&item);
                    }
                    PopupItemAction::Rename(item) => {
                        if let Some(open) = active_popup.as_ref()
                            && let Some(surface) = tile_surfaces.get(open.tile_index)
                        {
                            let folder_id = surface.id().to_owned();
                            let _ = open
                                .window
                                .with_handler::<FolderPopup, _>(|p| p.set_showing_dialog(true));
                            let new_name = GlassPromptDialog::show(
                                Some(open.window.hwnd()),
                                &appearance_service,
                                "Rename Item",
                                &item.display_name,
                                None,
                            );
                            let _ = open
                                .window
                                .with_handler::<FolderPopup, _>(|p| p.set_showing_dialog(false));
                            open.window.show();
                            if let Some(name) = new_name
                                && name != item.display_name
                                && folder_manager.rename_item(&folder_id, &item.id, Some(&name))
                                && let Some(updated) =
                                    folder_manager.get_folder(&folder_id).cloned()
                            {
                                let _ = open.window.with_handler_ctx::<FolderPopup, _>(|p, ctx| {
                                    p.refresh_folder(updated.clone(), ctx);
                                });
                                open.window.invalidate();
                                log.log_info(&format!(
                                    "Renamed item '{}' to '{name}'",
                                    item.display_name
                                ));
                            }
                        }
                    }
                    PopupItemAction::ChangeIcon(item) => {
                        if let Some(open) = active_popup.as_ref()
                            && let Some(surface) = tile_surfaces.get(open.tile_index)
                        {
                            let folder_id = surface.id().to_owned();
                            let _ = open
                                .window
                                .with_handler::<FolderPopup, _>(|p| p.set_showing_dialog(true));
                            let picked = pick_open_paths(
                                Some(open.window.hwnd()),
                                &change_item_icon_options(&item.display_name),
                            );
                            let _ = open
                                .window
                                .with_handler::<FolderPopup, _>(|p| p.set_showing_dialog(false));
                            open.window.show();
                            if let Ok(chosen) = picked
                                && let Some(src) = chosen.first()
                            {
                                let item_icons_dir = paths.item_icons_dir();
                                match ItemIconFiles::store(src, &item.id, &item_icons_dir) {
                                    Ok(copy) => {
                                        let dim = max_frame_dimension(&copy);
                                        let approved = match dim {
                                            Ok(px)
                                                if px
                                                    < ItemIconFiles::MIN_RECOMMENDED_PIXELS
                                                        as u32 =>
                                            {
                                                let warn_msg = format!(
                                                    "This picture is {px} px wide, which may look blurry in the folder popup.\n\n{}",
                                                    ItemIconFiles::RECOMMENDATION_TEXT
                                                );
                                                let _ = open.window.with_handler::<FolderPopup, _>(
                                                    |p| p.set_showing_dialog(true),
                                                );
                                                let ans = GlassMessageBox::show(
                                                    Some(open.window.hwnd()),
                                                    &appearance_service,
                                                    &GlassMessageBoxOptions::new(
                                                        "Low-resolution icon",
                                                        &warn_msg,
                                                    )
                                                    .with_buttons(GlassMessageButtons::YesNo)
                                                    .with_kind(GlassMessageKind::Warning)
                                                    .with_labels("Use Anyway", "Cancel"),
                                                );
                                                let _ = open.window.with_handler::<FolderPopup, _>(
                                                    |p| p.set_showing_dialog(false),
                                                );
                                                open.window.show();
                                                ans == GlassMessageResult::Yes
                                            }
                                            Ok(_) => true,
                                            Err(_) => {
                                                let _ = open.window.with_handler::<FolderPopup, _>(
                                                    |p| p.set_showing_dialog(true),
                                                );
                                                GlassMessageBox::show(
                                                    Some(open.window.hwnd()),
                                                    &appearance_service,
                                                    &GlassMessageBoxOptions::new(
                                                        "Could not read image",
                                                        "That file could not be decoded as an image.",
                                                    )
                                                    .with_kind(GlassMessageKind::Error),
                                                );
                                                let _ = open.window.with_handler::<FolderPopup, _>(
                                                    |p| p.set_showing_dialog(false),
                                                );
                                                open.window.show();
                                                false
                                            }
                                        };
                                        if approved
                                            && folder_manager.set_item_icon(
                                                &folder_id,
                                                &item.id,
                                                Some(copy.to_string_lossy().as_ref()),
                                            )
                                        {
                                            icon_cache.trim_memory_cache();
                                            if let Some(updated) =
                                                folder_manager.get_folder(&folder_id).cloned()
                                            {
                                                let _ =
                                                    open.window.with_handler_ctx::<FolderPopup, _>(
                                                        |p, ctx| {
                                                            p.refresh_folder(updated.clone(), ctx);
                                                        },
                                                    );
                                                let dpi_scale =
                                                    f64::from(open.window.dpi().max(96)) / 96.0;
                                                let icon_px = (appearance.icon_size * dpi_scale)
                                                    .round()
                                                    .max(16.0)
                                                    as u32;
                                                if let Some(updated_item) =
                                                    updated.items.iter().find(|i| i.id == item.id)
                                                    && let Some(icon) = icon_cache
                                                        .try_get_cached(updated_item, icon_px)
                                                {
                                                    let _ = open
                                                        .window
                                                        .with_handler::<FolderPopup, _>(|p| {
                                                            p.set_item_icon(item.id.clone(), icon)
                                                        });
                                                }
                                                open.window.invalidate();
                                            }
                                            log.log_info(&format!(
                                                "Item '{}' now shows a chosen icon",
                                                item.display_name
                                            ));
                                        } else {
                                            ItemIconFiles::delete_copy(
                                                Some(copy.to_string_lossy().as_ref()),
                                                &item_icons_dir,
                                            );
                                        }
                                    }
                                    Err(err) => {
                                        log.log_warn(
                                            &format!(
                                                "Icon for '{}' rejected: {err}",
                                                item.display_name
                                            ),
                                            None,
                                        );
                                        let _ = open.window.with_handler::<FolderPopup, _>(|p| {
                                            p.set_showing_dialog(true)
                                        });
                                        GlassMessageBox::show(
                                            Some(open.window.hwnd()),
                                            &appearance_service,
                                            &GlassMessageBoxOptions::new(
                                                "Could not change icon",
                                                &err.to_string(),
                                            )
                                            .with_kind(GlassMessageKind::Error),
                                        );
                                        let _ = open.window.with_handler::<FolderPopup, _>(|p| {
                                            p.set_showing_dialog(false)
                                        });
                                        open.window.show();
                                    }
                                }
                            }
                        }
                    }
                    PopupItemAction::ResetIcon(item) => {
                        if let Some(open) = active_popup.as_ref()
                            && let Some(surface) = tile_surfaces.get(open.tile_index)
                        {
                            let folder_id = surface.id().to_owned();
                            if folder_manager.set_item_icon(&folder_id, &item.id, None) {
                                icon_cache.trim_memory_cache();
                                if let Some(updated) =
                                    folder_manager.get_folder(&folder_id).cloned()
                                {
                                    let _ =
                                        open.window.with_handler_ctx::<FolderPopup, _>(|p, ctx| {
                                            p.refresh_folder(updated.clone(), ctx);
                                        });
                                    let dpi_scale = f64::from(open.window.dpi().max(96)) / 96.0;
                                    let icon_px =
                                        (appearance.icon_size * dpi_scale).round().max(16.0) as u32;
                                    if let Some(updated_item) =
                                        updated.items.iter().find(|i| i.id == item.id)
                                    {
                                        if let Some(icon) =
                                            icon_cache.try_get_cached(updated_item, icon_px)
                                        {
                                            let _ =
                                                open.window.with_handler::<FolderPopup, _>(|p| {
                                                    p.set_item_icon(item.id.clone(), icon);
                                                });
                                        } else {
                                            icon_cache.load_missing(
                                                vec![updated_item.clone()],
                                                icon_px,
                                                dispatch_hwnd,
                                                WM_APP_ICON_READY,
                                                Arc::clone(&pending_icons),
                                            );
                                        }
                                    }
                                    open.window.invalidate();
                                }
                            }
                        }
                    }
                    PopupItemAction::Remove(item) => {
                        if let Some(open) = active_popup.as_ref()
                            && let Some(surface) = tile_surfaces.get(open.tile_index)
                        {
                            let folder_id = surface.id().to_owned();
                            if folder_manager.remove_item(&folder_id, &item.id)
                                && let Some(updated) =
                                    folder_manager.get_folder(&folder_id).cloned()
                            {
                                let _ = open.window.with_handler_ctx::<FolderPopup, _>(|p, ctx| {
                                    p.refresh_folder(updated.clone(), ctx);
                                });
                                open.window.invalidate();
                                if let Some(win) = surface.window() {
                                    let _ = win.with_handler::<FolderTile, _>(|tile| {
                                        let m = tile.metrics();
                                        tile.apply(&updated, m, settings.show_item_count);
                                    });
                                    win.invalidate();
                                }
                                log.log_info(&format!(
                                    "Removed '{}' from '{}'",
                                    item.display_name, updated.name
                                ));
                            }
                        }
                    }
                }
            }
        }
        WM_APP_TILE_DROP_ENTER => {
            set_tile_drag_over(&tile_surfaces, wparam.0, true);
        }
        WM_APP_TILE_DROP_LEAVE => {
            set_tile_drag_over(&tile_surfaces, wparam.0, false);
        }
        WM_APP_TILE_FILES_DROPPED => {
            let drops: Vec<(usize, Vec<PathBuf>)> = pending_drops
                .lock()
                .map(|mut guard| std::mem::take(&mut *guard))
                .unwrap_or_default();
            for (index, paths) in drops {
                let Some(surface) = tile_surfaces.get(index) else {
                    continue;
                };
                let folder_id = surface.id().to_owned();
                let count = paths.len();
                for path in paths {
                    let item = folder_item_from_path(&path);
                    let _ = folder_manager.add_item(&folder_id, item);
                }
                if let Some(updated) = folder_manager.get_folder(&folder_id).cloned() {
                    if let Some(win) = surface.window() {
                        let _ = win.with_handler::<FolderTile, _>(|tile| {
                            let m = tile.metrics();
                            tile.apply(&updated, m, settings.show_item_count);
                        });
                        win.invalidate();
                    }
                    if let Some(open) = active_popup.as_ref()
                        && open.tile_index == index
                    {
                        let _ = open.window.with_handler_ctx::<FolderPopup, _>(|p, ctx| {
                            p.refresh_folder(updated.clone(), ctx);
                        });
                    }
                    log.log_info(&format!(
                        "Dropped {count} files into folder '{}'",
                        updated.name
                    ));
                }
            }
        }
        WM_APP_TILE_DRAG_MOVE => {
            if let Some((index, nx, ny)) = pending_drag_move.lock().ok().and_then(|mut g| g.take())
            {
                if let Some(settle) = active_settle.take() {
                    let finished = settle.finish(&tile_surfaces, host.as_ref());
                    if let Some(s) = tile_surfaces.get(finished) {
                        refresh_tile_backdrop(
                            &mut wallpaper_service,
                            s,
                            monitor_service.primary_monitor().dpi_scale,
                        );
                    }
                }
                if let Some(surface) = tile_surfaces.get(index) {
                    host.move_surface(surface, nx, ny);
                }
            }
        }
        WM_APP_TILE_DRAG_END => {
            if let Some((index, mut nx, mut ny)) =
                pending_drag_end.lock().ok().and_then(|mut g| g.take())
                && let Some(surface) = tile_surfaces.get(index)
                && let Some(metrics) = surface
                    .window()
                    .and_then(|w| w.with_handler::<FolderTile, _>(|t| t.metrics()))
            {
                let folder_id = surface.id().to_owned();
                let primary = monitor_service.primary_monitor();
                let scale = primary.dpi_scale.max(0.5);
                if settings.snap_to_grid {
                    let box_rect = placement::box_at(nx, ny, metrics, scale);
                    let cx = box_rect.left + box_rect.width / 2;
                    let cy = box_rect.top + box_rect.height / 2;
                    let target_mon = monitor_service
                        .monitors()
                        .iter()
                        .find(|m| {
                            cx >= m.bounds.left
                                && cx < m.bounds.right()
                                && cy >= m.bounds.top
                                && cy < m.bounds.bottom()
                        })
                        .unwrap_or(&primary);
                    let (cw, ch, desktop_grid, icon_cells) =
                        read_desktop_grid(target_mon.work_area, scale, &log);
                    cell_dip = (cw, ch);
                    let obstacles =
                        collect_obstacles(&icon_cells, &tile_surfaces, scale, Some(&folder_id));
                    (nx, ny) =
                        snap_dropped_position(nx, ny, metrics, scale, &desktop_grid, &obstacles);
                }
                let (tile_w, tile_h) = window_px(metrics, scale);
                displacement.set_position(
                    &folder_id,
                    nx,
                    ny,
                    monitor_service.monitors(),
                    tile_w,
                    tile_h,
                    true,
                );
                save_position(
                    &mut tile_layout,
                    &layout_store,
                    &mut folder_manager,
                    &folder_id,
                    nx,
                    ny,
                );
                if let Some(old) = active_settle.take() {
                    let _ = old.finish(&tile_surfaces, host.as_ref());
                }
                active_settle = TileSettle::start(
                    index,
                    surface,
                    (nx, ny),
                    host.as_ref(),
                    &anim_service,
                    Some(dispatch_hwnd),
                );
                if active_settle.is_none() {
                    refresh_tile_backdrop(&mut wallpaper_service, surface, scale);
                }
                log.log_debug(&format!("Tile moved: {folder_id} -> ({nx}, {ny})"));
            }
        }
        WM_APP_TILE_CONTEXT_MENU => {
            if let Some((index, sx, sy)) =
                pending_context_menu.lock().ok().and_then(|mut g| g.take())
                && let Some(folder_id) = tile_surfaces.get(index).map(|s| s.id().to_owned())
            {
                let tile_hwnd = tile_surfaces.get(index).and_then(DesktopSurface::hwnd);
                if let Some(folder) = folder_manager.get_folder(&folder_id).cloned() {
                    let current_home = displacement
                        .get_placement(&folder_id)
                        .map(|p| p.home_monitor_key.clone());
                    let monitors_list: Vec<_> = monitor_service.monitors().to_vec();
                    let has_picture = folder
                        .custom_icon_path
                        .as_deref()
                        .is_some_and(|p| !p.is_empty());
                    let mut change_icon_items: Vec<GlassMenuItem> = FOLDER_GLYPHS
                        .iter()
                        .enumerate()
                        .map(|(gi, &glyph)| {
                            let label = if glyph == "Folder" {
                                "Plain folder"
                            } else {
                                glyph
                            };
                            GlassMenuItem::checkable(
                                MENU_CMD_GLYPH_BASE + gi as u32,
                                label,
                                !has_picture && folder.glyph == glyph,
                            )
                        })
                        .collect();
                    change_icon_items.push(GlassMenuItem::Separator);
                    change_icon_items.push(GlassMenuItem::action(
                        MENU_CMD_CHOOSE_PICTURE,
                        "Choose Picture...",
                    ));
                    change_icon_items.push(GlassMenuItem::action_enabled(
                        MENU_CMD_REMOVE_PICTURE,
                        "Remove Picture",
                        has_picture,
                    ));
                    let monitor_items = monitors_list
                        .iter()
                        .enumerate()
                        .map(|(mi, mon)| {
                            let checked = current_home
                                .as_deref()
                                .is_some_and(|k| k.eq_ignore_ascii_case(&mon.key));
                            GlassMenuItem::checkable(
                                MENU_CMD_MOVE_MONITOR_BASE + mi as u32,
                                &mon.name,
                                checked,
                            )
                        })
                        .collect();
                    let size_items = vec![
                        GlassMenuItem::checkable(
                            MENU_CMD_SIZE_SMALL,
                            "Small",
                            folder.size == FolderSize::Small,
                        ),
                        GlassMenuItem::checkable(
                            MENU_CMD_SIZE_MEDIUM,
                            "Medium",
                            folder.size == FolderSize::Medium,
                        ),
                        GlassMenuItem::checkable(
                            MENU_CMD_SIZE_LARGE,
                            "Large",
                            folder.size == FolderSize::Large,
                        ),
                    ];
                    let add_file_folder_items = vec![
                        GlassMenuItem::action(MENU_CMD_ADD_FILES, "Files..."),
                        GlassMenuItem::action(MENU_CMD_ADD_FOLDERS, "Folder..."),
                    ];
                    let menu = vec![
                        GlassMenuItem::action(MENU_CMD_OPEN, "Open"),
                        GlassMenuItem::action(MENU_CMD_RENAME, "Rename..."),
                        GlassMenuItem::submenu("Change Icon", change_icon_items),
                        GlassMenuItem::action(MENU_CMD_ADD_APPLICATION, "Add Application..."),
                        GlassMenuItem::submenu("Add File or Folder", add_file_folder_items),
                        GlassMenuItem::action(MENU_CMD_APPEARANCE, "Appearance..."),
                        GlassMenuItem::submenu("Size", size_items),
                        GlassMenuItem::submenu("Move to Monitor", monitor_items),
                        GlassMenuItem::action(MENU_CMD_DELETE, "Delete Folder"),
                        GlassMenuItem::Separator,
                        GlassMenuItem::action(MENU_CMD_SETTINGS, "Settings..."),
                        GlassMenuItem::action(MENU_CMD_EXIT, "Exit GlassFolders"),
                    ];

                    if let Some(cmd) = show_glass_menu(
                        Some(dispatch_hwnd),
                        sx,
                        sy,
                        &menu,
                        *appearance_service.colors(),
                    ) {
                        match cmd {
                            MENU_CMD_OPEN => {
                                let _ = post_message(
                                    dispatch_hwnd,
                                    WM_APP_TILE_CLICKED,
                                    WPARAM(index),
                                    LPARAM(0),
                                );
                            }
                            MENU_CMD_RENAME => {
                                if let Some(new_name) = GlassPromptDialog::show(
                                    tile_hwnd,
                                    &appearance_service,
                                    "Rename Folder",
                                    &folder.name,
                                    None,
                                ) && new_name != folder.name
                                    && folder_manager.rename_folder(&folder_id, &new_name)
                                    && let Some(updated) =
                                        folder_manager.get_folder(&folder_id).cloned()
                                {
                                    if let Some(win) =
                                        tile_surfaces.get(index).and_then(DesktopSurface::window)
                                    {
                                        let _ = win.with_handler::<FolderTile, _>(|t| {
                                            let m = t.metrics();
                                            t.apply(&updated, m, settings.show_item_count);
                                        });
                                        win.invalidate();
                                    }
                                    if let Some(open) = active_popup.as_ref()
                                        && open.tile_index == index
                                    {
                                        let _ = open.window.with_handler_ctx::<FolderPopup, _>(
                                            |p, ctx| p.refresh_folder(updated.clone(), ctx),
                                        );
                                        open.window.invalidate();
                                    }
                                    log.log_info(&format!(
                                        "Renamed folder '{folder_id}' to '{new_name}'"
                                    ));
                                }
                            }
                            MENU_CMD_APPEARANCE => {
                                if let Some(edited) = FolderEditorDialog::show(
                                    tile_hwnd,
                                    &appearance_service,
                                    Some(&folder),
                                    folder_manager.folders().len(),
                                ) {
                                    let old_size = folder.size;
                                    let old_pic = folder.custom_icon_path.clone();
                                    let _ = folder_manager.rename_folder(&folder_id, &edited.name);
                                    let _ = folder_manager.set_folder_appearance(
                                        &folder_id,
                                        &edited.color_a,
                                        &edited.color_b,
                                        &edited.glyph,
                                    );
                                    let _ =
                                        folder_manager.set_folder_style(&folder_id, edited.style);
                                    let _ = folder_manager.set_folder_size(&folder_id, edited.size);

                                    if edited.custom_icon_path != old_pic {
                                        let dir = paths.folder_icons_dir();
                                        match edited.custom_icon_path.as_deref() {
                                            Some(src_str) if !src_str.is_empty() => {
                                                let src = Path::new(src_str);
                                                let _ = std::fs::create_dir_all(&dir);
                                                let ext = src
                                                    .extension()
                                                    .and_then(|s| s.to_str())
                                                    .map(|s| format!(".{}", s.to_ascii_lowercase()))
                                                    .unwrap_or_else(|| ".png".to_owned());
                                                let stamp = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .map(|d| d.as_nanos())
                                                    .unwrap_or(0);
                                                let dst =
                                                    dir.join(format!("{folder_id}-{stamp}{ext}"));
                                                if std::fs::copy(src, &dst).is_ok()
                                                    && folder_manager.set_custom_icon(
                                                        &folder_id,
                                                        Some(dst.to_string_lossy().as_ref()),
                                                    )
                                                    && let Some(prev) = old_pic.as_deref()
                                                {
                                                    ItemIconFiles::delete_copy(Some(prev), &dir);
                                                }
                                            }
                                            _ => {
                                                if folder_manager.set_custom_icon(&folder_id, None)
                                                    && let Some(prev) = old_pic.as_deref()
                                                {
                                                    ItemIconFiles::delete_copy(Some(prev), &dir);
                                                }
                                            }
                                        }
                                    }

                                    if let Some(updated) =
                                        folder_manager.get_folder(&folder_id).cloned()
                                    {
                                        if let Some(surface) = tile_surfaces.get(index)
                                            && let Some(win) = surface.window()
                                        {
                                            if updated.size != old_size {
                                                let scale = monitor_service
                                                    .primary_monitor()
                                                    .dpi_scale
                                                    .max(0.5);
                                                let before = win
                                                    .with_handler::<FolderTile, _>(|t| t.metrics())
                                                    .unwrap_or_else(|| {
                                                        FolderTileMetrics::for_folder_size(
                                                            old_size, cell_dip.0, cell_dip.1,
                                                        )
                                                    });
                                                let after = FolderTileMetrics::for_folder_size(
                                                    updated.size,
                                                    cell_dip.0,
                                                    cell_dip.1,
                                                );
                                                let _ = win.with_handler::<FolderTile, _>(|t| {
                                                    t.apply(
                                                        &updated,
                                                        after,
                                                        settings.show_item_count,
                                                    );
                                                });
                                                let _ = win.set_size_dips(
                                                    after.window_width() as f32,
                                                    after.window_height() as f32,
                                                );
                                                let r = surface.screen_rect();
                                                let (old_w, old_h) = window_px(before, scale);
                                                let (new_w, new_h) = window_px(after, scale);
                                                let nx = r.left + (old_w - new_w) / 2;
                                                let ny = r.top + (old_h - new_h) / 2;
                                                host.move_surface(surface, nx, ny);
                                                displacement.set_position(
                                                    &folder_id,
                                                    nx,
                                                    ny,
                                                    monitor_service.monitors(),
                                                    new_w,
                                                    new_h,
                                                    true,
                                                );
                                                save_position(
                                                    &mut tile_layout,
                                                    &layout_store,
                                                    &mut folder_manager,
                                                    &folder_id,
                                                    nx,
                                                    ny,
                                                );
                                                refresh_tile_backdrop(
                                                    &mut wallpaper_service,
                                                    surface,
                                                    scale,
                                                );
                                            } else {
                                                let _ = win.with_handler::<FolderTile, _>(|t| {
                                                    let m = t.metrics();
                                                    t.apply(&updated, m, settings.show_item_count);
                                                });
                                                win.invalidate();
                                            }
                                        }
                                        if let Some(open) = active_popup.as_ref()
                                            && open.tile_index == index
                                        {
                                            let _ = open.window.with_handler_ctx::<FolderPopup, _>(
                                                |p, ctx| p.refresh_folder(updated.clone(), ctx),
                                            );
                                            open.window.invalidate();
                                        }
                                        log.log_info(&format!(
                                            "Updated appearance for '{}'",
                                            updated.name
                                        ));
                                    }
                                }
                            }
                            MENU_CMD_SETTINGS => {
                                pending_settings_page = Some(SettingsPage::General);
                                let _ = post_message(
                                    dispatch_hwnd,
                                    WM_APP_OPEN_SETTINGS,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                            MENU_CMD_DELETE => {
                                let msg = format!(
                                    "Remove \"{}\" from GlassFolders?\n\nYour files and applications are not deleted.",
                                    folder.name
                                );
                                let answer = GlassMessageBox::show(
                                    tile_hwnd,
                                    &appearance_service,
                                    &GlassMessageBoxOptions::new("Delete folder", &msg)
                                        .with_buttons(GlassMessageButtons::YesNo)
                                        .with_kind(GlassMessageKind::Warning)
                                        .with_labels("Delete", "Cancel")
                                        .with_danger_yes(true),
                                );
                                if answer == GlassMessageResult::Yes {
                                    if active_popup
                                        .as_ref()
                                        .is_some_and(|open| open.tile_index == index)
                                    {
                                        active_popup = None;
                                    }
                                    if let Some(old_pic) = folder.custom_icon_path.as_deref() {
                                        ItemIconFiles::delete_copy(
                                            Some(old_pic),
                                            &paths.folder_icons_dir(),
                                        );
                                    }
                                    let _ = folder_manager.delete_folder(&folder_id);
                                    displacement.unregister_folder(&folder_id);
                                    if tile_layout.remove(&folder_id) {
                                        let _ = layout_store.save(&tile_layout);
                                    }
                                    if let Some(slot) = drop_registrations.get_mut(index) {
                                        *slot = None;
                                    }
                                    if let Some(surface) = tile_surfaces.get_mut(index) {
                                        surface.dispose();
                                    }
                                    log.log_info(&format!(
                                        "Deleted folder '{}' (id={folder_id})",
                                        folder.name
                                    ));
                                }
                            }
                            MENU_CMD_CHOOSE_PICTURE => {
                                if let Ok(picked) = pick_open_paths(
                                    None,
                                    &choose_folder_picture_options(&folder.name),
                                ) && let Some(src) = picked.first()
                                    && max_frame_dimension(src).is_ok()
                                {
                                    let dir = paths.folder_icons_dir();
                                    let _ = std::fs::create_dir_all(&dir);
                                    let ext = src
                                        .extension()
                                        .and_then(|s| s.to_str())
                                        .map(|s| format!(".{}", s.to_ascii_lowercase()))
                                        .unwrap_or_else(|| ".png".to_owned());
                                    let stamp = std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_nanos())
                                        .unwrap_or(0);
                                    let dst = dir.join(format!("{folder_id}-{stamp}{ext}"));
                                    if std::fs::copy(src, &dst).is_ok() {
                                        let old = folder.custom_icon_path.clone();
                                        if folder_manager.set_custom_icon(
                                            &folder_id,
                                            Some(dst.to_string_lossy().as_ref()),
                                        ) && let Some(updated) =
                                            folder_manager.get_folder(&folder_id)
                                        {
                                            if let Some(old_path) = old {
                                                ItemIconFiles::delete_copy(Some(&old_path), &dir);
                                            }
                                            if let Some(win) = tile_surfaces
                                                .get(index)
                                                .and_then(DesktopSurface::window)
                                            {
                                                let _ = win.with_handler::<FolderTile, _>(|t| {
                                                    let m = t.metrics();
                                                    t.apply(updated, m, settings.show_item_count);
                                                });
                                                win.invalidate();
                                            }
                                            log.log_info(&format!(
                                                "Folder '{}' now shows a picture",
                                                updated.name
                                            ));
                                        }
                                    }
                                }
                            }
                            MENU_CMD_REMOVE_PICTURE => {
                                let old = folder.custom_icon_path.clone();
                                if folder_manager.set_custom_icon(&folder_id, None)
                                    && let Some(updated) = folder_manager.get_folder(&folder_id)
                                {
                                    if let Some(old_path) = old {
                                        ItemIconFiles::delete_copy(
                                            Some(&old_path),
                                            &paths.folder_icons_dir(),
                                        );
                                    }
                                    if let Some(win) =
                                        tile_surfaces.get(index).and_then(DesktopSurface::window)
                                    {
                                        let _ = win.with_handler::<FolderTile, _>(|t| {
                                            let m = t.metrics();
                                            t.apply(updated, m, settings.show_item_count);
                                        });
                                        win.invalidate();
                                    }
                                }
                            }
                            g if (MENU_CMD_GLYPH_BASE
                                ..MENU_CMD_GLYPH_BASE + FOLDER_GLYPHS.len() as u32)
                                .contains(&g) =>
                            {
                                let glyph = FOLDER_GLYPHS[(g - MENU_CMD_GLYPH_BASE) as usize];
                                let old = folder.custom_icon_path.clone();
                                if folder_manager.set_folder_glyph(&folder_id, glyph)
                                    && let Some(updated) = folder_manager.get_folder(&folder_id)
                                {
                                    if let Some(old_path) = old {
                                        ItemIconFiles::delete_copy(
                                            Some(&old_path),
                                            &paths.folder_icons_dir(),
                                        );
                                    }
                                    if let Some(win) =
                                        tile_surfaces.get(index).and_then(DesktopSurface::window)
                                    {
                                        let _ = win.with_handler::<FolderTile, _>(|t| {
                                            let m = t.metrics();
                                            t.apply(updated, m, settings.show_item_count);
                                        });
                                        win.invalidate();
                                    }
                                }
                            }
                            MENU_CMD_ADD_APPLICATION
                            | MENU_CMD_ADD_FILES
                            | MENU_CMD_ADD_FOLDERS => {
                                let opts = match cmd {
                                    MENU_CMD_ADD_APPLICATION => {
                                        add_applications_options(&folder.name)
                                    }
                                    MENU_CMD_ADD_FOLDERS => add_folders_options(&folder.name),
                                    _ => add_files_options(&folder.name),
                                };
                                if let Ok(paths) = pick_open_paths(None, &opts)
                                    && !paths.is_empty()
                                {
                                    let added = add_paths_to_folder(
                                        &mut folder_manager,
                                        &folder_id,
                                        &paths,
                                    );
                                    if !added.is_empty()
                                        && let Some(updated) =
                                            folder_manager.get_folder(&folder_id).cloned()
                                    {
                                        if let Some(win) = tile_surfaces
                                            .get(index)
                                            .and_then(DesktopSurface::window)
                                        {
                                            let _ = win.with_handler::<FolderTile, _>(|tile| {
                                                let m = tile.metrics();
                                                tile.apply(&updated, m, settings.show_item_count);
                                            });
                                            win.invalidate();
                                        }
                                        if let Some(open) = active_popup.as_ref()
                                            && open.tile_index == index
                                        {
                                            let _ = open.window.with_handler_ctx::<FolderPopup, _>(
                                                |p, ctx| p.refresh_folder(updated.clone(), ctx),
                                            );
                                            let dpi_scale =
                                                f64::from(open.window.dpi().max(96)) / 96.0;
                                            let icon_px = (appearance.icon_size * dpi_scale)
                                                .round()
                                                .max(16.0)
                                                as u32;
                                            let mut missing = Vec::new();
                                            for item in &added {
                                                if let Some(icon) =
                                                    icon_cache.try_get_cached(item, icon_px)
                                                {
                                                    let _ = open
                                                        .window
                                                        .with_handler::<FolderPopup, _>(|p| {
                                                            p.set_item_icon(item.id.clone(), icon)
                                                        });
                                                } else {
                                                    missing.push(item.clone());
                                                }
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
                                            open.window.invalidate();
                                        }
                                        log.log_info(&format!(
                                            "Added {} items to '{}'",
                                            added.len(),
                                            updated.name
                                        ));
                                    }
                                }
                            }
                            MENU_CMD_SIZE_SMALL | MENU_CMD_SIZE_MEDIUM | MENU_CMD_SIZE_LARGE => {
                                let new_size = match cmd {
                                    MENU_CMD_SIZE_SMALL => FolderSize::Small,
                                    MENU_CMD_SIZE_LARGE => FolderSize::Large,
                                    _ => FolderSize::Medium,
                                };
                                if folder_manager.set_folder_size(&folder_id, new_size)
                                    && let Some(updated) = folder_manager.get_folder(&folder_id)
                                    && let Some(surface) = tile_surfaces.get(index)
                                    && let Some(win) = surface.window()
                                {
                                    let scale =
                                        monitor_service.primary_monitor().dpi_scale.max(0.5);
                                    let before = win
                                        .with_handler::<FolderTile, _>(|t| t.metrics())
                                        .unwrap_or_else(|| {
                                            FolderTileMetrics::for_folder_size(
                                                folder.size,
                                                cell_dip.0,
                                                cell_dip.1,
                                            )
                                        });
                                    let after = FolderTileMetrics::for_folder_size(
                                        new_size, cell_dip.0, cell_dip.1,
                                    );
                                    let _ = win.with_handler::<FolderTile, _>(|t| {
                                        t.apply(updated, after, settings.show_item_count);
                                    });
                                    let _ = win.set_size_dips(
                                        after.window_width() as f32,
                                        after.window_height() as f32,
                                    );
                                    let r = surface.screen_rect();
                                    let (old_w, old_h) = window_px(before, scale);
                                    let (new_w, new_h) = window_px(after, scale);
                                    let nx = r.left + (old_w - new_w) / 2;
                                    let ny = r.top + (old_h - new_h) / 2;
                                    host.move_surface(surface, nx, ny);
                                    displacement.set_position(
                                        &folder_id,
                                        nx,
                                        ny,
                                        monitor_service.monitors(),
                                        new_w,
                                        new_h,
                                        true,
                                    );
                                    save_position(
                                        &mut tile_layout,
                                        &layout_store,
                                        &mut folder_manager,
                                        &folder_id,
                                        nx,
                                        ny,
                                    );
                                    refresh_tile_backdrop(&mut wallpaper_service, surface, scale);
                                }
                            }
                            MENU_CMD_EXIT => {
                                let _ = post_message(
                                    dispatch_hwnd,
                                    windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                            other if other >= MENU_CMD_MOVE_MONITOR_BASE => {
                                let mon_idx = (other - MENU_CMD_MOVE_MONITOR_BASE) as usize;
                                if let Some(target_mon) = monitors_list.get(mon_idx)
                                    && let Some(metrics) = tile_surfaces
                                        .get(index)
                                        .and_then(DesktopSurface::window)
                                        .and_then(|w| {
                                            w.with_handler::<FolderTile, _>(|t| t.metrics())
                                        })
                                {
                                    let scale =
                                        monitor_service.primary_monitor().dpi_scale.max(0.5);
                                    if let Some(old) = active_settle.take() {
                                        let _ = old.finish(&tile_surfaces, host.as_ref());
                                    }
                                    if let Some((nx, ny)) = move_folder_to_monitor(
                                        &mut displacement,
                                        &mut tile_layout,
                                        &layout_store,
                                        &mut folder_manager,
                                        &monitors_list,
                                        &folder_id,
                                        &target_mon.key,
                                        metrics,
                                        scale,
                                    ) && let Some(surface) = tile_surfaces.get(index)
                                    {
                                        host.move_surface(surface, nx, ny);
                                        refresh_tile_backdrop(
                                            &mut wallpaper_service,
                                            surface,
                                            scale,
                                        );
                                        log.log_info(&format!(
                                            "Moved folder '{}' to monitor '{}' at ({}, {})",
                                            folder.name, target_mon.name, nx, ny
                                        ));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        WM_APP_OPEN_SETTINGS => {
            let target_page = pending_settings_page
                .take()
                .unwrap_or(SettingsPage::General);
            if let Some(win) = active_settings.as_ref() {
                win.show_page(target_page, &anim_service);
                win.bring_to_front();
            } else {
                let mut model = SettingsModel::new(settings.clone(), env!("CARGO_PKG_VERSION"));
                model.start_with_windows = is_startup_enabled();
                model.monitors = monitor_service.monitors().to_vec();
                model.folders = folder_manager.folders().to_vec();
                model.recovery_state = recovery.state();
                model.recovery_last_event = recovery.last_event_message().to_owned();
                model.reattach_count = recovery.reattach_count();
                model.active_page = target_page;
                match SettingsWindow::open(
                    model,
                    &appearance_service,
                    dispatch_hwnd,
                    WM_APP_SETTINGS_EVENT,
                ) {
                    Ok(win) => active_settings = Some(win),
                    Err(err) => {
                        log.log_error("Could not open Settings window", Some(&err.to_string()))
                    }
                }
            }
        }
        WM_APP_SETTINGS_EVENT => {
            let events = active_settings
                .as_ref()
                .map(|w| w.drain_events(&anim_service))
                .unwrap_or_default();
            for ev in events {
                match ev {
                    SettingsEvent::LivePreview(preview) => {
                        appearance_service.apply(&preview);
                        if let Some(w) = active_settings.as_ref() {
                            w.apply_appearance(
                                appearance_service.glass(),
                                appearance_service.is_light(),
                                appearance_service.is_glass_allowed(),
                            );
                        }
                    }
                    SettingsEvent::SaveSettings(updated) => {
                        settings = updated;
                        let _ = config.save_settings(&settings);
                        grid = PopupGrid::from_settings(&settings);
                        appearance = GlassAppearance::from_settings(&settings);
                        appearance_service.apply(&settings);
                        anim_service.set_settings(settings.animation.clone());
                        log.set_current_log_level(DiagnosticService::level_for(Some(
                            &settings.log_level,
                        )));
                        if let Some(w) = active_settings.as_ref() {
                            w.apply_appearance(
                                appearance_service.glass(),
                                appearance_service.is_light(),
                                appearance_service.is_glass_allowed(),
                            );
                        }
                        for surface in &tile_surfaces {
                            if let Some(win) = surface.window()
                                && let Some(folder) = folder_manager.get_folder(surface.id())
                            {
                                let _ = win.with_handler::<FolderTile, _>(|t| {
                                    let m = t.metrics();
                                    t.set_animations(settings.animation.clone());
                                    t.apply(folder, m, settings.show_item_count);
                                });
                                win.invalidate();
                            }
                        }
                    }
                    SettingsEvent::ToggleStartup(enable) => {
                        let _ = set_startup(enable);
                        settings.start_with_windows = enable;
                        let _ = config.save_settings(&settings);
                        log.log_info(&format!("Start with Windows set to {enable}"));
                    }
                    SettingsEvent::NewFolder => {
                        let owner = active_settings.as_ref().map(SettingsWindow::hwnd);
                        if let Some(res) = FolderEditorDialog::show(
                            owner,
                            &appearance_service,
                            None,
                            folder_manager.folders().len(),
                        ) {
                            let created = folder_manager.create_folder(
                                &res.name,
                                Some(&res.color_a),
                                Some(&res.color_b),
                                &res.glyph,
                                0,
                                0,
                            );
                            let _ = folder_manager.set_folder_size(&created.id, res.size);
                            let _ = folder_manager.set_folder_style(&created.id, res.style);
                            if let Some(src_str) = res.custom_icon_path.as_deref()
                                && !src_str.is_empty()
                            {
                                let src = Path::new(src_str);
                                let dir = paths.folder_icons_dir();
                                let _ = std::fs::create_dir_all(&dir);
                                let ext = src
                                    .extension()
                                    .and_then(|s| s.to_str())
                                    .map(|s| format!(".{}", s.to_ascii_lowercase()))
                                    .unwrap_or_else(|| ".png".to_owned());
                                let stamp = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_nanos())
                                    .unwrap_or(0);
                                let dst = dir.join(format!("{}-{stamp}{ext}", created.id));
                                if std::fs::copy(src, &dst).is_ok() {
                                    let _ = folder_manager.set_custom_icon(
                                        &created.id,
                                        Some(dst.to_string_lossy().as_ref()),
                                    );
                                }
                            }
                            if let Some(updated) = folder_manager.get_folder(&created.id).cloned() {
                                add_single_desktop_tile(
                                    host.as_mut(),
                                    &updated,
                                    &settings,
                                    &mut folder_manager,
                                    &mut tile_layout,
                                    &layout_store,
                                    &monitor_service,
                                    &mut displacement,
                                    &mut wallpaper_service,
                                    &mut tile_surfaces,
                                    &mut drop_registrations,
                                    &mut cell_dip,
                                    dispatch_hwnd,
                                    TileEventQueues {
                                        pending_drops: Arc::clone(&pending_drops),
                                        pending_drag_move: Arc::clone(&pending_drag_move),
                                        pending_drag_end: Arc::clone(&pending_drag_end),
                                        pending_context_menu: Arc::clone(&pending_context_menu),
                                    },
                                    &log,
                                );
                            }
                            if let Some(w) = active_settings.as_ref() {
                                let list = folder_manager.folders().to_vec();
                                w.sync_model(|m| m.folders = list);
                            }
                        }
                    }
                    SettingsEvent::RecoverNow => {
                        recovery.recover_now();
                        if let Some(w) = active_settings.as_ref() {
                            let st = recovery.state();
                            let msg = recovery.last_event_message().to_owned();
                            let count = recovery.reattach_count();
                            w.sync_model(|m| {
                                m.recovery_state = st;
                                m.recovery_last_event = msg;
                                m.reattach_count = count;
                            });
                        }
                    }
                    SettingsEvent::OpenLogs => {
                        let req = LaunchRequest {
                            file_name: "explorer.exe".to_owned(),
                            arguments: Some(paths.logs_dir().to_string_lossy().into_owned()),
                            working_directory: None,
                        };
                        let _ = ShellLauncher.launch(&req);
                    }
                    SettingsEvent::ExportBackup => {
                        let owner = active_settings.as_ref().map(SettingsWindow::hwnd);
                        let today = format!(
                            "GlassFolders-Backup-{}.zip",
                            LocalTimeClock::today_compact()
                        );
                        if let Ok(Some(dest)) = pick_save_path(owner, &export_backup_options(today))
                        {
                            let keys: Vec<String> = monitor_service
                                .monitors()
                                .iter()
                                .map(|m| m.key.clone())
                                .collect();
                            let svc = BackupService::new(Some(paths.base_app_data_dir()));
                            match svc.export(
                                &dest,
                                &config,
                                Some(&keys),
                                Some(&paths.icon_cache_dir()),
                            ) {
                                Ok(()) => {
                                    GlassMessageBox::show(
                                        owner,
                                        &appearance_service,
                                        &GlassMessageBoxOptions::new(
                                            "Export complete",
                                            "Your backup was saved.",
                                        )
                                        .with_kind(GlassMessageKind::Success),
                                    );
                                }
                                Err(err) => {
                                    log.log_error("Export backup failed", Some(&err.to_string()));
                                    let msg = format!("The backup could not be saved.\n\n{err}");
                                    GlassMessageBox::show(
                                        owner,
                                        &appearance_service,
                                        &GlassMessageBoxOptions::new("Export failed", &msg)
                                            .with_kind(GlassMessageKind::Error),
                                    );
                                }
                            }
                        }
                    }
                    SettingsEvent::ImportBackup => {
                        let owner = active_settings.as_ref().map(SettingsWindow::hwnd);
                        if let Ok(picked) = pick_open_paths(owner, &restore_backup_options())
                            && let Some(zip_path) = picked.first()
                        {
                            match ImportPlanner::create_plan(zip_path, &folder_manager) {
                                Ok(mut plan) => {
                                    let skipped = validate_import_plan_pictures(&mut plan, &log);
                                    if skipped > 0 {
                                        log.log_warn(
                                            &format!(
                                                "Skipped {skipped} unreadable picture(s) from backup archive"
                                            ),
                                            None,
                                        );
                                    }
                                    let created_short = plan
                                        .manifest
                                        .created_at
                                        .get(..16)
                                        .unwrap_or(&plan.manifest.created_at)
                                        .replace('T', " ");
                                    let message = format!(
                                        "This backup holds {} folders and {} items, made on {} on {}.\n\nReplace swaps your current folders for these. Merge adds these next to your current ones.\n\nA safety backup of your current setup is made first.",
                                        plan.total_folders(),
                                        plan.total_items(),
                                        plan.manifest.machine_name,
                                        created_short
                                    );
                                    let answer = GlassMessageBox::show(
                                        owner,
                                        &appearance_service,
                                        &GlassMessageBoxOptions::new("Restore backup", &message)
                                            .with_buttons(GlassMessageButtons::YesNoCancel)
                                            .with_kind(GlassMessageKind::Question)
                                            .with_labels("Replace", "Merge"),
                                    );
                                    if matches!(
                                        answer,
                                        GlassMessageResult::Yes | GlassMessageResult::No
                                    ) {
                                        let mode = if answer == GlassMessageResult::Yes {
                                            ImportMode::Replace
                                        } else {
                                            ImportMode::Merge
                                        };
                                        let svc =
                                            BackupService::new(Some(paths.base_app_data_dir()));
                                        match svc.apply_import(
                                            &mut plan,
                                            mode,
                                            &config,
                                            &mut folder_manager,
                                        ) {
                                            Ok(()) => {
                                                settings = config.load_settings();
                                                grid = PopupGrid::from_settings(&settings);
                                                appearance =
                                                    GlassAppearance::from_settings(&settings);
                                                appearance_service.apply(&settings);
                                                anim_service
                                                    .set_settings(settings.animation.clone());
                                                active_popup = None;
                                                drop_registrations.clear();
                                                for s in &mut tile_surfaces {
                                                    s.dispose();
                                                }
                                                displacement = MonitorDisplacementManager::new();
                                                let vis = select_visible_folders(&folder_manager);
                                                let (new_s, new_d, new_cell) = create_desktop_tiles(
                                                    host.as_mut(),
                                                    &vis,
                                                    &settings,
                                                    &mut folder_manager,
                                                    &mut tile_layout,
                                                    &layout_store,
                                                    &monitor_service,
                                                    &mut displacement,
                                                    dispatch_hwnd,
                                                    TileEventQueues {
                                                        pending_drops: Arc::clone(&pending_drops),
                                                        pending_drag_move: Arc::clone(
                                                            &pending_drag_move,
                                                        ),
                                                        pending_drag_end: Arc::clone(
                                                            &pending_drag_end,
                                                        ),
                                                        pending_context_menu: Arc::clone(
                                                            &pending_context_menu,
                                                        ),
                                                    },
                                                    &log,
                                                );
                                                tile_surfaces = new_s;
                                                drop_registrations = new_d;
                                                cell_dip = new_cell;
                                                refresh_all_tile_backdrops(
                                                    &mut wallpaper_service,
                                                    &tile_surfaces,
                                                    monitor_service.primary_monitor().dpi_scale,
                                                );
                                                if let Some(w) = active_settings.as_ref() {
                                                    let s_copy = settings.clone();
                                                    let f_copy = folder_manager.folders().to_vec();
                                                    w.sync_model(|m| {
                                                        m.settings = s_copy;
                                                        m.folders = f_copy;
                                                    });
                                                }
                                                GlassMessageBox::show(
                                                    owner,
                                                    &appearance_service,
                                                    &GlassMessageBoxOptions::new(
                                                        "Restore complete",
                                                        "Your backup was restored.",
                                                    )
                                                    .with_kind(GlassMessageKind::Success),
                                                );
                                            }
                                            Err(err) => {
                                                log.log_error(
                                                    "Import backup failed",
                                                    Some(&err.to_string()),
                                                );
                                                let msg = format!(
                                                    "The backup could not be restored.\n\n{err}"
                                                );
                                                GlassMessageBox::show(
                                                    owner,
                                                    &appearance_service,
                                                    &GlassMessageBoxOptions::new(
                                                        "Restore failed",
                                                        &msg,
                                                    )
                                                    .with_kind(GlassMessageKind::Error),
                                                );
                                            }
                                        }
                                    }
                                }
                                Err(err) => {
                                    log.log_error("Import backup failed", Some(&err.to_string()));
                                    let msg = format!("The backup could not be restored.\n\n{err}");
                                    GlassMessageBox::show(
                                        owner,
                                        &appearance_service,
                                        &GlassMessageBoxOptions::new("Restore failed", &msg)
                                            .with_kind(GlassMessageKind::Error),
                                    );
                                }
                            }
                        }
                    }
                    SettingsEvent::ResetDefaults => {
                        let owner = active_settings.as_ref().map(SettingsWindow::hwnd);
                        let ans = GlassMessageBox::show(
                            owner,
                            &appearance_service,
                            &GlassMessageBoxOptions::new(
                                "Reset to defaults",
                                "Put all folders and settings back to the defaults?\n\nA safety backup is made first. Your files and applications are not touched.",
                            )
                            .with_buttons(GlassMessageButtons::YesNo)
                            .with_kind(GlassMessageKind::Warning)
                            .with_labels("Reset", "Cancel")
                            .with_danger_yes(true),
                        );
                        if ans == GlassMessageResult::Yes {
                            let svc = BackupService::new(Some(paths.base_app_data_dir()));
                            let _ = svc.create_auto_backup(&config, "reset");
                            let defaults = ConfigurationManager::create_default_folders();
                            let _ = config.save_folders(&defaults);
                            let fresh = AppSettings::default();
                            let _ = config.save_settings(&fresh);
                            folder_manager.reload();
                            settings = fresh;
                            grid = PopupGrid::from_settings(&settings);
                            appearance = GlassAppearance::from_settings(&settings);
                            appearance_service.apply(&settings);
                            anim_service.set_settings(settings.animation.clone());
                            active_popup = None;
                            drop_registrations.clear();
                            for s in &mut tile_surfaces {
                                s.dispose();
                            }
                            tile_layout = TileLayout::default();
                            let _ = layout_store.save(&tile_layout);
                            displacement = MonitorDisplacementManager::new();
                            let vis = select_visible_folders(&folder_manager);
                            let (new_s, new_d, new_cell) = create_desktop_tiles(
                                host.as_mut(),
                                &vis,
                                &settings,
                                &mut folder_manager,
                                &mut tile_layout,
                                &layout_store,
                                &monitor_service,
                                &mut displacement,
                                dispatch_hwnd,
                                TileEventQueues {
                                    pending_drops: Arc::clone(&pending_drops),
                                    pending_drag_move: Arc::clone(&pending_drag_move),
                                    pending_drag_end: Arc::clone(&pending_drag_end),
                                    pending_context_menu: Arc::clone(&pending_context_menu),
                                },
                                &log,
                            );
                            tile_surfaces = new_s;
                            drop_registrations = new_d;
                            cell_dip = new_cell;
                            refresh_all_tile_backdrops(
                                &mut wallpaper_service,
                                &tile_surfaces,
                                monitor_service.primary_monitor().dpi_scale,
                            );
                            if let Some(w) = active_settings.as_ref() {
                                w.apply_appearance(
                                    appearance_service.glass(),
                                    appearance_service.is_light(),
                                    appearance_service.is_glass_allowed(),
                                );
                                let s_copy = settings.clone();
                                let f_copy = folder_manager.folders().to_vec();
                                w.sync_model(|m| {
                                    m.settings = s_copy;
                                    m.folders = f_copy;
                                });
                            }
                            GlassMessageBox::show(
                                owner,
                                &appearance_service,
                                &GlassMessageBoxOptions::new(
                                    "Reset complete",
                                    "Folders and settings are back to the defaults.",
                                )
                                .with_kind(GlassMessageKind::Success),
                            );
                        }
                    }
                    SettingsEvent::CheckUpdates => {
                        update_controller.start_check(true, dispatch_hwnd, WM_APP_UPDATE_RESULT);
                    }
                    SettingsEvent::OpenUrl(url) => {
                        let req = LaunchRequest {
                            file_name: url.to_owned(),
                            arguments: None,
                            working_directory: None,
                        };
                        let _ = ShellLauncher.launch(&req);
                    }
                    SettingsEvent::Closed => {
                        if let Some(w) = active_settings.take()
                            && let Some(unsaved) = w.flush_pending_save()
                        {
                            settings = unsaved;
                            let _ = config.save_settings(&settings);
                        }
                        wallpaper_service.release_cache();
                        icon_cache.trim_memory_cache();
                        let _ = trim_working_set();
                    }
                }
            }
        }
        WM_TRAY_CALLBACK => {
            let mouse_msg = (lparam.0 as u32) & 0xFFFF;
            if mouse_msg == WM_LBUTTONUP || mouse_msg == WM_LBUTTONDBLCLK {
                pending_settings_page = Some(SettingsPage::General);
                let _ = post_message(dispatch_hwnd, WM_APP_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
            } else if mouse_msg == WM_RBUTTONUP {
                set_tray_foreground(dispatch_hwnd);
                let (cx, cy) = cursor_screen_pos();
                let menu = build_tray_menu(folders_hidden, is_paused);
                if let Some(cmd) = show_glass_menu(
                    Some(dispatch_hwnd),
                    cx,
                    cy,
                    &menu,
                    *appearance_service.colors(),
                ) {
                    match cmd {
                        TRAY_CMD_NEW_FOLDER => {
                            if let Some(res) = FolderEditorDialog::show(
                                None,
                                &appearance_service,
                                None,
                                folder_manager.folders().len(),
                            ) {
                                let created = folder_manager.create_folder(
                                    &res.name,
                                    Some(&res.color_a),
                                    Some(&res.color_b),
                                    &res.glyph,
                                    0,
                                    0,
                                );
                                let _ = folder_manager.set_folder_size(&created.id, res.size);
                                let _ = folder_manager.set_folder_style(&created.id, res.style);
                                if let Some(src_str) = res.custom_icon_path.as_deref()
                                    && !src_str.is_empty()
                                {
                                    let src = Path::new(src_str);
                                    let dir = paths.folder_icons_dir();
                                    let _ = std::fs::create_dir_all(&dir);
                                    let ext = src
                                        .extension()
                                        .and_then(|s| s.to_str())
                                        .map(|s| format!(".{}", s.to_ascii_lowercase()))
                                        .unwrap_or_else(|| ".png".to_owned());
                                    let stamp = std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_nanos())
                                        .unwrap_or(0);
                                    let dst = dir.join(format!("{}-{stamp}{ext}", created.id));
                                    if std::fs::copy(src, &dst).is_ok() {
                                        let _ = folder_manager.set_custom_icon(
                                            &created.id,
                                            Some(dst.to_string_lossy().as_ref()),
                                        );
                                    }
                                }
                                if let Some(updated) =
                                    folder_manager.get_folder(&created.id).cloned()
                                {
                                    add_single_desktop_tile(
                                        host.as_mut(),
                                        &updated,
                                        &settings,
                                        &mut folder_manager,
                                        &mut tile_layout,
                                        &layout_store,
                                        &monitor_service,
                                        &mut displacement,
                                        &mut wallpaper_service,
                                        &mut tile_surfaces,
                                        &mut drop_registrations,
                                        &mut cell_dip,
                                        dispatch_hwnd,
                                        TileEventQueues {
                                            pending_drops: Arc::clone(&pending_drops),
                                            pending_drag_move: Arc::clone(&pending_drag_move),
                                            pending_drag_end: Arc::clone(&pending_drag_end),
                                            pending_context_menu: Arc::clone(&pending_context_menu),
                                        },
                                        &log,
                                    );
                                    if folders_hidden || is_paused {
                                        set_all_tiles_visible(&tile_surfaces, false);
                                    }
                                }
                                if let Some(w) = active_settings.as_ref() {
                                    let list = folder_manager.folders().to_vec();
                                    w.sync_model(|m| m.folders = list);
                                }
                            }
                        }
                        TRAY_CMD_TOGGLE_HIDE => {
                            folders_hidden = !folders_hidden;
                            let visible = tiles_should_be_visible(folders_hidden, is_paused);
                            if !visible && let Some(old) = active_popup.take() {
                                set_tile_open(&tile_surfaces, old.tile_index, false);
                            }
                            set_all_tiles_visible(&tile_surfaces, visible);
                            log.log_info(&format!("Desktop folders hidden={folders_hidden}"));
                        }
                        TRAY_CMD_TOGGLE_PAUSE => {
                            is_paused = !is_paused;
                            if let Some(icon) = tray_icon.as_mut() {
                                icon.set_paused(is_paused);
                            }
                            recovery.set_paused(is_paused);
                            let visible = tiles_should_be_visible(folders_hidden, is_paused);
                            if !visible && let Some(old) = active_popup.take() {
                                set_tile_open(&tile_surfaces, old.tile_index, false);
                            }
                            set_all_tiles_visible(&tile_surfaces, visible);
                            if let Some(w) = active_settings.as_ref() {
                                let st = recovery.state();
                                let msg = recovery.last_event_message().to_owned();
                                w.sync_model(|m| {
                                    m.recovery_state = st;
                                    m.recovery_last_event = msg;
                                });
                            }
                            log.log_info(&format!("GlassFolders paused={is_paused}"));
                        }
                        TRAY_CMD_SETTINGS => {
                            pending_settings_page = Some(SettingsPage::General);
                            let _ = post_message(
                                dispatch_hwnd,
                                WM_APP_OPEN_SETTINGS,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        TRAY_CMD_RECOVER_NOW => {
                            recovery.recover_now();
                        }
                        TRAY_CMD_ABOUT => {
                            pending_settings_page = Some(SettingsPage::About);
                            let _ = post_message(
                                dispatch_hwnd,
                                WM_APP_OPEN_SETTINGS,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        TRAY_CMD_EXIT => {
                            let _ = post_message(
                                dispatch_hwnd,
                                windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
        WM_APP_IPC_COMMAND => {
            let cmds: Vec<String> = ipc_commands
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            for cmd in cmds {
                if cmd.eq_ignore_ascii_case(CMD_SHOW_SETTINGS) {
                    pending_settings_page = Some(SettingsPage::General);
                    let _ = post_message(dispatch_hwnd, WM_APP_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
                } else if let Some(page_name) = cmd.strip_prefix("PAGE:") {
                    pending_settings_page = Some(SettingsPage::from_name(page_name));
                    let _ = post_message(dispatch_hwnd, WM_APP_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
                }
            }
        }
        WM_APP_IPC_EXIT => {
            log.log_info("Received external exit signal; shutting down cleanly");
            let _ = post_message(
                dispatch_hwnd,
                windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        WM_APP_UPDATE_RESULT => {
            let owner = active_settings.as_ref().map(SettingsWindow::hwnd);
            update_controller.handle_result(
                owner,
                &appearance_service,
                paths.is_portable(),
                &paths.updates_dir(),
                &log,
            );
        }
        WM_APP_SHELL_LOST => {
            if let Some(old) = active_popup.take() {
                set_tile_open(&tile_surfaces, old.tile_index, false);
            }
            recovery.notify_shell_lost();
        }
        WM_APP_SHELL_READY => {
            if let Some(icon) = tray_icon.as_mut() {
                icon.recreate();
            }
            recovery.notify_shell_ready();
        }
        WM_APP_SYSTEM_RESUMED => {
            recovery.notify_system_resume(|| verify_all_surfaces(host.as_ref(), &tile_surfaces));
        }
        WM_APP_DISPLAY_CHANGED => {
            monitor_service.notify_display_changed();
            schedule_backdrop_refresh(dispatch_hwnd);
            recovery.verify_or_recover(|| verify_all_surfaces(host.as_ref(), &tile_surfaces));
        }
        WM_APP_SETTING_CHANGED => {
            appearance_service.apply(&settings);
            if let Some(w) = active_settings.as_ref() {
                w.apply_appearance(
                    appearance_service.glass(),
                    appearance_service.is_light(),
                    appearance_service.is_glass_allowed(),
                );
            }
            monitor_service.notify_display_changed();
            schedule_backdrop_refresh(dispatch_hwnd);
        }
        WM_TIMER if wparam.0 == RECOVERY_TIMER_ID => {
            recovery.on_timer_desktop(host.as_mut(), &tile_surfaces, shell_watcher.as_mut(), &log);
        }
        WM_TIMER
            if wparam.0 == MONITOR_DEBOUNCE_TIMER_ID
                && monitor_service.on_timer(wparam.0).is_some() =>
        {
            let medium = FolderTileMetrics::for_folder_size(
                FolderSize::Medium,
                FALLBACK_CELL_WIDTH_DIP,
                FALLBACK_CELL_HEIGHT_DIP,
            );
            let scale = monitor_service.primary_monitor().dpi_scale.max(0.5);
            let tile_w = (medium.window_width() * scale).round() as i32;
            let tile_h = (medium.window_height() * scale).round() as i32;
            apply_monitors_changed(
                &mut displacement,
                monitor_service.monitors(),
                tile_w,
                tile_h,
                host.as_ref(),
                &tile_surfaces,
            );
            schedule_backdrop_refresh(dispatch_hwnd);
        }
        WM_TIMER if wparam.0 == BACKDROP_REFRESH_TIMER_ID => {
            kill_timer(dispatch_hwnd, BACKDROP_REFRESH_TIMER_ID);
            refresh_all_tile_backdrops(
                &mut wallpaper_service,
                &tile_surfaces,
                monitor_service.primary_monitor().dpi_scale,
            );
            set_timer(dispatch_hwnd, MEMORY_TRIM_TIMER_ID, MEMORY_TRIM_DELAY_MS);
        }
        WM_TIMER if wparam.0 == MEMORY_TRIM_TIMER_ID => {
            kill_timer(dispatch_hwnd, MEMORY_TRIM_TIMER_ID);
            wallpaper_service.release_cache();
            icon_cache.trim_memory_cache();
            let _ = trim_working_set();
        }
        WM_TIMER if wparam.0 == UPDATE_TIMER_ID => {
            set_timer(dispatch_hwnd, UPDATE_TIMER_ID, UPDATE_INTERVAL_MS);
            if settings.check_for_updates {
                update_controller.start_check(false, dispatch_hwnd, WM_APP_UPDATE_RESULT);
            }
        }
        WM_TIMER if wparam.0 == TILE_SETTLE_TIMER_ID => {
            if let Some(ref mut settle) = active_settle
                && let Some(finished_index) = settle.step(&tile_surfaces, host.as_ref())
            {
                active_settle = None;
                if let Some(surface) = tile_surfaces.get(finished_index) {
                    refresh_tile_backdrop(
                        &mut wallpaper_service,
                        surface,
                        monitor_service.primary_monitor().dpi_scale,
                    );
                }
            }
        }
        _ => {}
    });

    drop(active_settle);
    kill_timer(dispatch_hwnd, BACKDROP_REFRESH_TIMER_ID);
    kill_timer(dispatch_hwnd, MEMORY_TRIM_TIMER_ID);
    kill_timer(dispatch_hwnd, UPDATE_TIMER_ID);
    monitor_service.dispose();
    recovery.dispose();
    if let Some(w) = active_settings.take()
        && let Some(unsaved) = w.flush_pending_save()
    {
        let _ = config.save_settings(&unsaved);
    }
    drop(tray_icon);
    drop(shell_watcher);
    drop(single_instance);
    drop(active_popup);
    drop(drop_registrations);
    for surface in &mut tile_surfaces {
        surface.dispose();
    }
    drop(tile_surfaces);
    drop(console_handler);
    drop(window);
    drop(apartment);
    log.log_info(&format!("GlassFolders exiting (code {code})"));
    Ok(u8::try_from(code).unwrap_or(1))
}

struct TileEventQueues {
    pending_drops: PendingDrops,
    pending_drag_move: PendingTilePoint,
    pending_drag_end: PendingTilePoint,
    pending_context_menu: PendingTilePoint,
}

/// Hosts all visible folders on the desktop layer using saved layout positions
/// (migrating v1 → v2 once), restored backup positions, or free desktop grid
/// cells avoiding desktop icons and other folders.
#[allow(clippy::too_many_arguments)]
fn create_desktop_tiles(
    host: &mut dyn DesktopHost,
    folders: &[FolderDef],
    settings: &AppSettings,
    folder_manager: &mut FolderManager,
    tile_layout: &mut TileLayout,
    layout_store: &TileLayoutStore,
    monitor_service: &MonitorService,
    displacement: &mut MonitorDisplacementManager,
    dispatch_hwnd: HWND,
    queues: TileEventQueues,
    log: &DiagnosticService,
) -> (
    Vec<DesktopSurface>,
    Vec<Option<FileDropRegistration>>,
    (f64, f64),
) {
    if !host.refresh_desktop() {
        log.log_warn(
            "Desktop shell is not available; running without desktop folder tiles",
            None,
        );
        return (
            Vec::new(),
            Vec::new(),
            (FALLBACK_CELL_WIDTH_DIP, FALLBACK_CELL_HEIGHT_DIP),
        );
    }

    let primary = monitor_service.primary_monitor();
    let monitors = monitor_service.monitors();
    let work_area = if primary.work_area.width > 0 && primary.work_area.height > 0 {
        primary.work_area
    } else {
        let rc = primary_work_area();
        RectInt::new(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
    };
    let scale = if primary.dpi_scale > 0.0 {
        primary.dpi_scale
    } else {
        1.0
    };
    let (cell_width_dip, cell_height_dip, desktop_grid, icon_cells) =
        read_desktop_grid(work_area, scale, log);
    migrate_layout_to_v2(
        tile_layout,
        folder_manager,
        cell_width_dip,
        cell_height_dip,
        scale,
        layout_store,
        log,
    );

    let mut surfaces = Vec::with_capacity(folders.len());
    let mut drop_regs = Vec::with_capacity(folders.len());

    // Split into already-positioned folders (placed first so unplaced ones avoid them)
    // and unplaced folders (placed into free grid cells), matching `PocController.CreateAllTiles`.
    let mut placed_order: Vec<(&FolderDef, Option<(i32, i32)>)> = Vec::with_capacity(folders.len());
    let mut unplaced: Vec<&FolderDef> = Vec::new();
    for folder in folders {
        if let Some(saved) = tile_layout.find(&folder.id) {
            placed_order.push((folder, Some((saved.x, saved.y))));
        } else if has_restored_position(folder) {
            placed_order.push((folder, Some((folder.x, folder.y))));
        } else {
            unplaced.push(folder);
        }
    }
    for folder in unplaced {
        placed_order.push((folder, None));
    }

    for (folder, saved_pos) in placed_order {
        let surface_index = surfaces.len();
        let metrics =
            FolderTileMetrics::for_folder_size(folder.size, cell_width_dip, cell_height_dip);
        let (x, y) = if let Some(pos) = saved_pos {
            pos
        } else {
            let obstacles = collect_obstacles(&icon_cells, &surfaces, scale, None);
            let spot = find_free_spot(&folder.name, metrics, scale, &desktop_grid, &obstacles, log);
            save_position(
                tile_layout,
                layout_store,
                folder_manager,
                &folder.id,
                spot.0,
                spot.1,
            );
            spot
        };

        let click_hwnd = dispatch_hwnd;
        let move_hwnd = dispatch_hwnd;
        let end_hwnd = dispatch_hwnd;
        let menu_hwnd = dispatch_hwnd;
        let move_q = Arc::clone(&queues.pending_drag_move);
        let end_q = Arc::clone(&queues.pending_drag_end);
        let menu_q = Arc::clone(&queues.pending_context_menu);

        let tile = FolderTile::new(folder, metrics)
            .with_show_item_count(settings.show_item_count)
            .with_animations(settings.animation.clone())
            .with_on_click(move || {
                let _ = post_message(
                    click_hwnd,
                    WM_APP_TILE_CLICKED,
                    WPARAM(surface_index),
                    LPARAM(0),
                );
            })
            .with_on_drag(
                move |nx, ny| {
                    if let Ok(mut g) = move_q.lock() {
                        *g = Some((surface_index, nx, ny));
                    }
                    let _ = post_message(
                        move_hwnd,
                        WM_APP_TILE_DRAG_MOVE,
                        WPARAM(surface_index),
                        LPARAM(0),
                    );
                },
                move |nx, ny| {
                    if let Ok(mut g) = end_q.lock() {
                        *g = Some((surface_index, nx, ny));
                    }
                    let _ = post_message(
                        end_hwnd,
                        WM_APP_TILE_DRAG_END,
                        WPARAM(surface_index),
                        LPARAM(0),
                    );
                },
            )
            .with_on_context_menu(move |sx, sy| {
                if let Ok(mut g) = menu_q.lock() {
                    *g = Some((surface_index, sx, sy));
                }
                let _ = post_message(
                    menu_hwnd,
                    WM_APP_TILE_CONTEXT_MENU,
                    WPARAM(surface_index),
                    LPARAM(0),
                );
            });
        let size_dips = tile.window_size_dips();
        let (tile_w, tile_h) = window_px(metrics, scale);
        let placement = register_folder_placement(
            displacement,
            &folder.id,
            x,
            y,
            (tile_w, tile_h),
            monitors,
            &primary,
        );
        let px = placement.absolute_x;
        let py = placement.absolute_y;

        match host.create_surface(&folder.id, Box::new(tile), px, py, size_dips) {
            Ok(surface) => {
                let mut drop_reg = None;
                if let Some(hwnd) = surface.hwnd() {
                    let drop_hwnd_raw = dispatch_hwnd.0 as usize;
                    let drop_queue = Arc::clone(&queues.pending_drops);
                    match register_file_drop(hwnd, move |event| {
                        let target_hwnd = HWND(drop_hwnd_raw as *mut core::ffi::c_void);
                        match event {
                            FileDropEvent::DragEnter => {
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_TILE_DROP_ENTER,
                                    WPARAM(surface_index),
                                    LPARAM(0),
                                );
                            }
                            FileDropEvent::DragLeave => {
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_TILE_DROP_LEAVE,
                                    WPARAM(surface_index),
                                    LPARAM(0),
                                );
                            }
                            FileDropEvent::DropFiles(paths) => {
                                if let Ok(mut guard) = drop_queue.lock() {
                                    guard.push((surface_index, paths));
                                }
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_TILE_FILES_DROPPED,
                                    WPARAM(surface_index),
                                    LPARAM(0),
                                );
                            }
                        }
                    }) {
                        Ok(reg) => drop_reg = Some(reg),
                        Err(error) => log.log_warn(
                            &format!(
                                "Could not register file drop for '{}': {error}",
                                folder.name
                            ),
                            None,
                        ),
                    }
                }
                drop_regs.push(drop_reg);
                log.log_info(&format!(
                    "Created desktop folder tile '{}' (id={}, host={}, pos=({}, {}))",
                    folder.name,
                    surface.id(),
                    host.name(),
                    px,
                    py
                ));
                surfaces.push(surface);
            }
            Err(error) => {
                log.log_error(
                    &format!("Could not create desktop folder tile '{}'", folder.name),
                    Some(&error.to_string()),
                );
            }
        }
    }
    (surfaces, drop_regs, (cell_width_dip, cell_height_dip))
}

/// Creates and hosts one newly added desktop folder tile on a free desktop
/// grid cell, appending it to `surfaces` and `drop_regs`.
#[allow(clippy::too_many_arguments)]
fn add_single_desktop_tile(
    host: &mut dyn DesktopHost,
    folder: &FolderDef,
    settings: &AppSettings,
    folder_manager: &mut FolderManager,
    tile_layout: &mut TileLayout,
    layout_store: &TileLayoutStore,
    monitor_service: &MonitorService,
    displacement: &mut MonitorDisplacementManager,
    wallpaper_service: &mut WallpaperService,
    surfaces: &mut Vec<DesktopSurface>,
    drop_regs: &mut Vec<Option<FileDropRegistration>>,
    cell_dip: &mut (f64, f64),
    dispatch_hwnd: HWND,
    queues: TileEventQueues,
    log: &DiagnosticService,
) {
    if host.desktop().is_none() && !host.refresh_desktop() {
        return;
    }
    let primary = monitor_service.primary_monitor();
    let monitors = monitor_service.monitors();
    let work_area = if primary.work_area.width > 0 && primary.work_area.height > 0 {
        primary.work_area
    } else {
        let rc = primary_work_area();
        RectInt::new(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
    };
    let scale = if primary.dpi_scale > 0.0 {
        primary.dpi_scale
    } else {
        1.0
    };
    let (cw, ch, desktop_grid, icon_cells) = read_desktop_grid(work_area, scale, log);
    *cell_dip = (cw, ch);
    let metrics = FolderTileMetrics::for_folder_size(folder.size, cw, ch);
    let obstacles = collect_obstacles(&icon_cells, surfaces, scale, None);
    let (x, y) = find_free_spot(&folder.name, metrics, scale, &desktop_grid, &obstacles, log);
    save_position(tile_layout, layout_store, folder_manager, &folder.id, x, y);

    let surface_index = surfaces.len();
    let click_hwnd = dispatch_hwnd;
    let move_hwnd = dispatch_hwnd;
    let end_hwnd = dispatch_hwnd;
    let menu_hwnd = dispatch_hwnd;
    let move_q = Arc::clone(&queues.pending_drag_move);
    let end_q = Arc::clone(&queues.pending_drag_end);
    let menu_q = Arc::clone(&queues.pending_context_menu);

    let tile = FolderTile::new(folder, metrics)
        .with_show_item_count(settings.show_item_count)
        .with_animations(settings.animation.clone())
        .with_on_click(move || {
            let _ = post_message(
                click_hwnd,
                WM_APP_TILE_CLICKED,
                WPARAM(surface_index),
                LPARAM(0),
            );
        })
        .with_on_drag(
            move |nx, ny| {
                if let Ok(mut g) = move_q.lock() {
                    *g = Some((surface_index, nx, ny));
                }
                let _ = post_message(
                    move_hwnd,
                    WM_APP_TILE_DRAG_MOVE,
                    WPARAM(surface_index),
                    LPARAM(0),
                );
            },
            move |nx, ny| {
                if let Ok(mut g) = end_q.lock() {
                    *g = Some((surface_index, nx, ny));
                }
                let _ = post_message(
                    end_hwnd,
                    WM_APP_TILE_DRAG_END,
                    WPARAM(surface_index),
                    LPARAM(0),
                );
            },
        )
        .with_on_context_menu(move |sx, sy| {
            if let Ok(mut g) = menu_q.lock() {
                *g = Some((surface_index, sx, sy));
            }
            let _ = post_message(
                menu_hwnd,
                WM_APP_TILE_CONTEXT_MENU,
                WPARAM(surface_index),
                LPARAM(0),
            );
        });
    let size_dips = tile.window_size_dips();
    let (tile_w, tile_h) = window_px(metrics, scale);
    let placement = register_folder_placement(
        displacement,
        &folder.id,
        x,
        y,
        (tile_w, tile_h),
        monitors,
        &primary,
    );
    let px = placement.absolute_x;
    let py = placement.absolute_y;
    if let Ok(surface) = host.create_surface(&folder.id, Box::new(tile), px, py, size_dips) {
        let mut drop_reg = None;
        if let Some(hwnd) = surface.hwnd() {
            let drop_hwnd_raw = dispatch_hwnd.0 as usize;
            let drop_queue = Arc::clone(&queues.pending_drops);
            if let Ok(reg) = register_file_drop(hwnd, move |event| {
                let target_hwnd = HWND(drop_hwnd_raw as *mut core::ffi::c_void);
                match event {
                    FileDropEvent::DragEnter => {
                        let _ = post_message(
                            target_hwnd,
                            WM_APP_TILE_DROP_ENTER,
                            WPARAM(surface_index),
                            LPARAM(0),
                        );
                    }
                    FileDropEvent::DragLeave => {
                        let _ = post_message(
                            target_hwnd,
                            WM_APP_TILE_DROP_LEAVE,
                            WPARAM(surface_index),
                            LPARAM(0),
                        );
                    }
                    FileDropEvent::DropFiles(paths) => {
                        if let Ok(mut guard) = drop_queue.lock() {
                            guard.push((surface_index, paths));
                        }
                        let _ = post_message(
                            target_hwnd,
                            WM_APP_TILE_FILES_DROPPED,
                            WPARAM(surface_index),
                            LPARAM(0),
                        );
                    }
                }
            }) {
                drop_reg = Some(reg);
            }
        }
        refresh_tile_backdrop(wallpaper_service, &surface, scale);
        drop_regs.push(drop_reg);
        surfaces.push(surface);
    }
}

fn set_tile_open(surfaces: &[DesktopSurface], index: usize, open: bool) {
    if let Some(window) = surfaces.get(index).and_then(DesktopSurface::window) {
        let _ = window.with_handler::<FolderTile, _>(|tile| tile.set_open(open, None));
        window.invalidate();
    }
}

fn tiles_should_be_visible(folders_hidden: bool, is_paused: bool) -> bool {
    !folders_hidden && !is_paused
}

/// Validates every folder and item picture payload in `plan` by decoding it
/// with WIC, stripping any unreadable or empty image entries so corrupt bytes
/// are never written to disk during restore. Returns the count of dropped entries.
fn validate_import_plan_pictures(plan: &mut ImportPlan, log: &DiagnosticService) -> usize {
    let mut dropped = 0usize;
    plan.folder_pictures
        .retain(|id, pic| match decode_image_bytes_pbgra(&pic.bytes, None) {
            Ok(img) if img.width > 0 && img.height > 0 => true,
            _ => {
                log.log_warn(
                    &format!("Backup folder picture for '{id}' failed WIC decode; skipping"),
                    None,
                );
                dropped += 1;
                false
            }
        });
    plan.item_pictures
        .retain(|id, pic| match decode_image_bytes_pbgra(&pic.bytes, None) {
            Ok(img) if img.width > 0 && img.height > 0 => true,
            _ => {
                log.log_warn(
                    &format!("Backup item picture for '{id}' failed WIC decode; skipping"),
                    None,
                );
                dropped += 1;
                false
            }
        });
    dropped
}

fn set_all_tiles_visible(surfaces: &[DesktopSurface], visible: bool) {
    for surface in surfaces {
        if let Some(win) = surface.window() {
            if visible {
                win.show_no_activate();
            } else {
                win.hide();
            }
        }
    }
}

fn set_tile_drag_over(surfaces: &[DesktopSurface], index: usize, drag_over: bool) {
    if let Some(window) = surfaces.get(index).and_then(DesktopSurface::window) {
        let _ = window.with_handler::<FolderTile, _>(|tile| tile.set_drag_over(drag_over, None));
        window.invalidate();
    }
}

/// Resolves `paths` through [`ShellShortcutResolver`] and appends each item to
/// `folder_id`, returning the newly added items.
pub(crate) fn add_paths_to_folder(
    folder_manager: &mut FolderManager,
    folder_id: &str,
    paths: &[PathBuf],
) -> Vec<FolderItem> {
    let mut added = Vec::with_capacity(paths.len());
    for path in paths {
        let item = folder_item_from_path(path);
        if folder_manager.add_item(folder_id, item.clone()) {
            added.push(item);
        }
    }
    added
}

/// Resolves a dropped or picked filesystem path into a [`FolderItem`] via
/// [`ShellShortcutResolver`] (handling `.lnk`, `.url`, folders, executables,
/// files, and Store app AUMIDs).
pub(crate) fn folder_item_from_path(path: &Path) -> FolderItem {
    let raw = path.to_string_lossy();
    ShellShortcutResolver::resolve(&raw).unwrap_or_else(|| FolderItem {
        item_type: FolderItemType::File,
        display_name: raw.clone().into_owned(),
        target_path: raw.into_owned(),
        ..Default::default()
    })
}

fn schedule_backdrop_refresh(hwnd: HWND) {
    kill_timer(hwnd, BACKDROP_REFRESH_TIMER_ID);
    set_timer(hwnd, BACKDROP_REFRESH_TIMER_ID, BACKDROP_REFRESH_DELAY_MS);
}

fn refresh_tile_backdrop(
    wallpaper_service: &mut WallpaperService,
    surface: &DesktopSurface,
    fallback_scale: f64,
) {
    if !surface.is_alive() {
        return;
    }
    let Some(window) = surface.window() else {
        return;
    };
    let Some(metrics) = window.with_handler::<FolderTile, _>(|tile| tile.metrics()) else {
        return;
    };
    let dpi = window.dpi();
    let scale = if dpi > 0 {
        f64::from(dpi) / 96.0
    } else {
        fallback_scale.max(0.5)
    };
    let rect = surface.screen_rect();
    let ww = (metrics.window_width() * scale).round_ties_even() as i32;
    let wh = (metrics.window_height() * scale).round_ties_even() as i32;
    let pw = (metrics.plate_width * scale).round_ties_even() as i32;
    let ph = (metrics.plate_height * scale).round_ties_even() as i32;
    let plate = RectInt::new(rect.left + (ww - pw) / 2, rect.top + (wh - ph) / 2, pw, ph);
    let bw = (metrics.box_width * scale).round_ties_even() as i32;
    let bh = (metrics.box_height * scale).round_ties_even() as i32;
    let box_rect = RectInt::new(rect.left + (ww - bw) / 2, rect.top + (wh - bh) / 2, bw, bh);
    let line = (metrics.label_line_height * scale).round_ties_even() as i32;
    let bottom_pad = (FolderTileMetrics::BOX_BOTTOM_PADDING * scale).round_ties_even() as i32;
    let label = RectInt::new(
        box_rect.left,
        box_rect.bottom() - bottom_pad - line,
        box_rect.width,
        line,
    );

    let backdrop = wallpaper_service.measure(plate, label);
    let _ = window.with_handler::<FolderTile, _>(|tile| tile.set_backdrop(backdrop));
    window.invalidate();
}

fn refresh_all_tile_backdrops(
    wallpaper_service: &mut WallpaperService,
    surfaces: &[DesktopSurface],
    fallback_scale: f64,
) {
    for surface in surfaces {
        refresh_tile_backdrop(wallpaper_service, surface, fallback_scale);
    }
}

fn read_desktop_grid(
    work_area: RectInt,
    scale: f64,
    log: &DiagnosticService,
) -> (f64, f64, DesktopGrid, Vec<RectInt>) {
    let (cell_w, cell_h, icon_cells) = match icon_grid::try_read() {
        Ok(snapshot) => {
            FolderTileMetrics::set_desktop_icon_size(f64::from(snapshot.icon_size.clamp(16, 256)));
            if snapshot.auto_arrange {
                log.log_info(
                    "Desktop 'Auto arrange icons' is on: Windows may later move its icons under a folder",
                );
            }
            (snapshot.cell_width, snapshot.cell_height, snapshot.cells)
        }
        Err(failure) => {
            log.log_warn(
                &format!(
                    "Desktop icon grid unavailable ({failure}); assuming the default grid with no icons"
                ),
                None,
            );
            let fallback_w = (FALLBACK_CELL_WIDTH_DIP * scale).round_ties_even() as i32;
            let fallback_h = (FALLBACK_CELL_HEIGHT_DIP * scale).round_ties_even() as i32;
            (fallback_w, fallback_h, Vec::new())
        }
    };
    let cell_width_dip = f64::from(cell_w) / scale;
    let cell_height_dip = f64::from(cell_h) / scale;
    let grid = DesktopGrid::create(work_area, cell_w, cell_h, &icon_cells);
    (cell_width_dip, cell_height_dip, grid, icon_cells)
}

fn select_visible_folders(manager: &FolderManager) -> Vec<FolderDef> {
    let visible: Vec<FolderDef> = manager
        .folders()
        .iter()
        .filter(|f| f.is_visible)
        .cloned()
        .collect();
    if !visible.is_empty() {
        return visible;
    }
    ConfigurationManager::create_default_folders().folders
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_paths_to_folder_resolves_files_folders_and_urls() {
        let root = std::env::temp_dir().join(format!("gf-add-items-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_dir = root.join("data");
        let sub_dir = root.join("DocsFolder");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let txt_file = root.join("readme.txt");
        std::fs::write(&txt_file, b"hello").unwrap();
        let url_file = root.join("Repo.url");
        std::fs::write(
            &url_file,
            "[InternetShortcut]\r\nURL=https://example.com\r\n",
        )
        .unwrap();

        let cfg = Arc::new(ConfigurationManager::new(Some(&data_dir)));
        let mut manager = FolderManager::new(cfg);
        let folder_id = manager.folders()[0].id.clone();
        let before = manager.get_folder(&folder_id).unwrap().items.len();

        let added = add_paths_to_folder(
            &mut manager,
            &folder_id,
            &[txt_file.clone(), sub_dir.clone(), url_file.clone()],
        );
        assert_eq!(added.len(), 3);
        assert_eq!(added[0].item_type, FolderItemType::File);
        assert_eq!(added[1].item_type, FolderItemType::Folder);
        assert_eq!(added[2].item_type, FolderItemType::Url);
        assert_eq!(added[2].target_path, "https://example.com");
        assert_eq!(
            manager.get_folder(&folder_id).unwrap().items.len(),
            before + 3
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hide_all_and_pause_visibility_rules_combine_safely() {
        assert!(tiles_should_be_visible(false, false));
        assert!(!tiles_should_be_visible(true, false));
        assert!(!tiles_should_be_visible(false, true));
        assert!(!tiles_should_be_visible(true, true));
    }

    #[test]
    fn backup_restore_wic_validation_keeps_valid_png_and_strips_corrupt_pictures() {
        use gf_core::backup::FolderPicture;
        let _com = ComApartment::init_apartment().unwrap();
        let root = std::env::temp_dir().join(format!("gf-r91-wic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let log = DiagnosticService::new(root.join("logs"), LocalTimeClock);

        // Encode a valid 4x4 PNG via WIC.
        let png_path = root.join("valid.png");
        let pixels = vec![0xFFu8; 4 * 4 * 4];
        gf_win::wic::encode_png_pbgra(&png_path, &pixels, 4, 4).unwrap();
        let valid_bytes = std::fs::read(&png_path).unwrap();

        let mut plan = ImportPlan::default();
        plan.folder_pictures.insert(
            "good-folder",
            FolderPicture {
                bytes: valid_bytes.clone(),
                extension: ".png".to_owned(),
            },
        );
        plan.folder_pictures.insert(
            "bad-folder",
            FolderPicture {
                bytes: b"not a real png image".to_vec(),
                extension: ".png".to_owned(),
            },
        );
        plan.item_pictures.insert(
            "good-item",
            FolderPicture {
                bytes: valid_bytes,
                extension: ".png".to_owned(),
            },
        );
        plan.item_pictures.insert(
            "bad-item",
            FolderPicture {
                bytes: vec![0, 1, 2, 3],
                extension: ".ico".to_owned(),
            },
        );

        let dropped = validate_import_plan_pictures(&mut plan, &log);
        assert_eq!(dropped, 2);
        assert!(plan.folder_pictures.contains_key("good-folder"));
        assert!(!plan.folder_pictures.contains_key("bad-folder"));
        assert!(plan.item_pictures.contains_key("good-item"));
        assert!(!plan.item_pictures.contains_key("bad-item"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn portable_flag_isolates_all_data_backups_and_updater_under_exe_data_dir() {
        let _com = ComApartment::init_apartment().unwrap();
        let root = std::env::temp_dir().join(format!("gf-r93-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let exe_dir = root.join("portable-app");
        let fake_roaming = root.join("roaming");
        let fake_local = root.join("local");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&fake_roaming).unwrap();
        std::fs::create_dir_all(&fake_local).unwrap();
        std::fs::write(exe_dir.join("portable.flag"), "").unwrap();

        let paths = AppPaths::resolve_for(&exe_dir, &fake_roaming, &fake_local);
        assert!(paths.is_portable());
        assert_eq!(paths.base_app_data_dir(), exe_dir.join("data"));
        assert_eq!(
            paths.base_local_app_data_dir(),
            exe_dir.join("data").join("local")
        );

        let log = DiagnosticService::new(paths.logs_dir(), LocalTimeClock);
        log.log_info("Portable startup check");

        let config = Arc::new(ConfigurationManager::new(Some(paths.base_app_data_dir())));
        let mut manager = FolderManager::new(Arc::clone(&config));
        assert_eq!(manager.item_icons_directory(), paths.item_icons_dir());

        let folder = manager.create_folder("Portable Folder", None, None, "Briefcase", 200, 300);
        let sample_png = root.join("sample-icon.png");
        let pixels = vec![0xFFu8; 4 * 4 * 4];
        gf_win::wic::encode_png_pbgra(&sample_png, &pixels, 4, 4).unwrap();
        let item = FolderItem {
            id: "portitem1".to_owned(),
            display_name: "Notes".to_owned(),
            target_path: r"C:\Windows\notepad.exe".to_owned(),
            item_type: FolderItemType::Executable,
            ..Default::default()
        };
        manager.add_item(&folder.id, item);
        let stored_icon =
            ItemIconFiles::store(&sample_png, "portitem1", &paths.item_icons_dir()).unwrap();
        assert!(stored_icon.starts_with(exe_dir.join("data").join("item-icons")));
        let stored_icon_str = stored_icon.to_string_lossy().into_owned();
        manager.set_item_icon(&folder.id, "portitem1", Some(&stored_icon_str));

        let layout_store = TileLayoutStore::new(paths.layout_path("Owned"));
        let mut layout = TileLayout::default();
        layout.set(&folder.id, 200, 300);
        layout_store.save(&layout).unwrap();

        let _icon_cache = IconCacheService::new(paths.icon_cache_dir());

        let backup_svc = BackupService::new(Some(paths.base_app_data_dir()));
        let export_zip = paths.backups_dir().join("portable-export.zip");
        backup_svc
            .export(&export_zip, &config, Some(&["DISPLAY1".to_owned()]), None)
            .unwrap();
        assert!(export_zip.is_file());

        let auto_zip = backup_svc
            .create_auto_backup(&config, "portable-test")
            .unwrap();
        assert!(auto_zip.starts_with(exe_dir.join("data")));

        let mut plan = ImportPlanner::create_plan(&export_zip, &manager).unwrap();
        assert_eq!(validate_import_plan_pictures(&mut plan, &log), 0);
        backup_svc
            .apply_import(&mut plan, ImportMode::Replace, &config, &mut manager)
            .unwrap();
        let restored = manager.get_folder(&folder.id).unwrap();
        let restored_icon = restored.items[0].custom_icon_path.as_deref().unwrap();
        assert!(Path::new(restored_icon).starts_with(exe_dir.join("data").join("item-icons")));

        // Portable mode never runs in-place installers (even in final builds with unins000.exe).
        std::fs::write(exe_dir.join("unins000.exe"), b"").unwrap();
        assert!(!updater::can_install_in_place(
            true,
            paths.is_portable(),
            &exe_dir
        ));

        // Zero footprint in simulated roaming/local AppData folders.
        assert_eq!(std::fs::read_dir(&fake_roaming).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(&fake_local).unwrap().count(), 0);
        assert!(paths.logs_dir().join("glassfolders.log").is_file());
        assert!(paths.folders_path().is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn data_dir_cli_flag_isolates_configuration_layout_logs_and_backups() {
        let root = std::env::temp_dir().join(format!("gf-r93-datadir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_dir = root.join("custom-data");

        let cli = CommandLine::parse([
            std::ffi::OsString::from("--data-dir"),
            data_dir.clone().into_os_string(),
            std::ffi::OsString::from("--reset"),
            std::ffi::OsString::from("--host=owned"),
        ])
        .unwrap();
        assert_eq!(cli.data_dir.as_deref(), Some(data_dir.as_path()));
        assert!(cli.reset);

        let paths = AppPaths::with_data_dir(cli.data_dir.as_deref().unwrap());
        assert!(!paths.is_portable());
        assert_eq!(paths.base_app_data_dir(), data_dir);
        assert_eq!(paths.base_local_app_data_dir(), data_dir.join("local"));

        let log = DiagnosticService::new(paths.logs_dir(), LocalTimeClock);
        log.log_info("Custom data-dir check");

        let config = Arc::new(ConfigurationManager::new(Some(paths.base_app_data_dir())));
        let settings = config.load_settings();
        config.save_settings(&settings).unwrap();
        let manager = FolderManager::new(Arc::clone(&config));
        assert_eq!(manager.folders().len(), 4);
        assert_eq!(manager.item_icons_directory(), data_dir.join("item-icons"));

        let layout_path = paths
            .base_app_data_dir()
            .join(format!("poc-layout-{}.json", cli.host_kind.layout_suffix()));
        let store = TileLayoutStore::new(layout_path.clone());
        let mut layout = TileLayout::default();
        layout.set(&manager.folders()[0].id, 120, 240);
        store.save(&layout).unwrap();
        assert!(layout_path.is_file());

        // Simulate --reset removing only the layout file inside --data-dir.
        if cli.reset && layout_path.exists() {
            std::fs::remove_file(&layout_path).unwrap();
        }
        assert!(!layout_path.exists());
        assert!(paths.folders_path().is_file());
        assert!(paths.settings_path().is_file());
        assert!(paths.logs_dir().join("glassfolders.log").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }
}
