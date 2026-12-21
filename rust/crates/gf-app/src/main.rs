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
mod gallery;
mod icon_cache;
mod monitors;
mod popup;
mod recovery;
mod samples;
mod tile;
mod wallpaper;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use args::CommandLine;
use desktop::{DesktopHost, DesktopSurface, ProgmanOwnedHost};
use gf_core::config::{AppPaths, ConfigurationManager};
use gf_core::folders::FolderManager;
use gf_core::layout::{DesktopGrid, FolderTileMetrics, MonitorDisplacementManager, RectInt};
use gf_core::log::DiagnosticService;
use gf_core::model::{
    AppSettings, AppTheme, FolderDef, FolderItem, FolderItemType, FolderSize, GlassAppearance,
};
use gf_core::popup::PopupGrid;
use gf_ui::appearance::AppearanceService;
use gf_ui::glass::window::{GlassWindow, GlassWindowOptions};
use gf_ui::window::LayeredWindow;
use gf_win::clock::LocalTimeClock;
use gf_win::com::{ComApartment, OleApartment};
use gf_win::desktop::primary_work_area;
use gf_win::drop_target::{FileDropEvent, FileDropRegistration, register_file_drop};
use gf_win::message_window::{
    ConsoleCloseHandler, MessageWindow, kill_timer, post_message, run_message_loop_with, set_timer,
};
use gf_win::shell::icon_grid;
use gf_win::shell::launch::ShellLauncher;
use gf_win::shell_watcher::{ShellEvent, ShellWatcher};
use icon_cache::{IconCacheService, LoadedItemIcon};
use monitors::{
    MONITOR_DEBOUNCE_TIMER_ID, MonitorService, apply_monitors_changed, register_folder_placement,
};
use popup::FolderPopup;
use recovery::{ExplorerRecoveryDriver, RECOVERY_TIMER_ID, verify_all_surfaces};
use tile::{FALLBACK_CELL_HEIGHT_DIP, FALLBACK_CELL_WIDTH_DIP, FolderTile};
use wallpaper::{BACKDROP_REFRESH_DELAY_MS, BACKDROP_REFRESH_TIMER_ID, WallpaperService};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{WM_APP, WM_TIMER};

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

type PendingDrops = Arc<Mutex<Vec<(usize, Vec<PathBuf>)>>>;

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
        return match samples::render_gate_a_samples(dir) {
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

    match run_ui(&paths, Arc::clone(&log)) {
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
fn run_ui(paths: &AppPaths, log: Arc<DiagnosticService>) -> Result<u8, String> {
    let apartment = OleApartment::init()
        .map_err(|error| format!("OLE apartment initialisation failed: {error}"))?;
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

    let config = Arc::new(ConfigurationManager::new(Some(paths.base_app_data_dir())));
    let mut folder_manager = FolderManager::new(Arc::clone(&config));
    folder_manager.set_item_icons_directory(paths.item_icons_dir());
    let settings = config.load_settings();
    let folders = select_visible_folders(&folder_manager);
    let grid = PopupGrid::from_settings(&settings);
    let appearance = GlassAppearance::from_settings(&settings);
    let mut icon_cache = IconCacheService::new(paths.icon_cache_dir().to_path_buf());
    let pending_icons: Arc<Mutex<Vec<LoadedItemIcon>>> = Arc::new(Mutex::new(Vec::new()));
    let pending_drops: PendingDrops = Arc::new(Mutex::new(Vec::new()));

    let dispatch_hwnd = window.hwnd();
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
    let mut host = ProgmanOwnedHost::new();
    let (mut tile_surfaces, drop_registrations) = create_prototype_tiles(
        &mut host,
        &folders,
        &settings,
        &monitor_service,
        &mut displacement,
        dispatch_hwnd,
        Arc::clone(&pending_drops),
        &log,
    );
    refresh_all_tile_backdrops(
        &mut wallpaper_service,
        &tile_surfaces,
        monitor_service.primary_monitor().dpi_scale,
    );
    if let (Some(watcher), Some(desktop)) = (shell_watcher.as_mut(), host.desktop()) {
        watcher.watch(desktop.progman);
    }
    let mut recovery = ExplorerRecoveryDriver::new(Arc::clone(&log), Some(dispatch_hwnd), None);
    let mut active_popup: Option<(usize, LayeredWindow)> = None;
    let mut last_popup_closed: Option<(usize, Instant)> = None;

    log.log_info("Hidden message window created; entering the message loop");
    let code = run_message_loop_with(dispatch_hwnd, |msg, wparam, _lparam| match msg {
        WM_APP_TILE_CLICKED => {
            let index = wparam.0;
            if let Some((open_idx, _)) = active_popup.take() {
                set_tile_open(&tile_surfaces, open_idx, false);
                last_popup_closed = Some((open_idx, Instant::now()));
                return;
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
            match FolderPopup::open(
                folder.clone(),
                grid,
                appearance,
                anchor,
                move || {
                    let _ = post_message(close_hwnd, WM_APP_POPUP_CLOSE, WPARAM(index), LPARAM(0));
                },
                |item| {
                    ShellLauncher::launch_item(&item);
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
                    log.log_info(&format!("Opened prototype popup for '{}'", folder.name));
                    active_popup = Some((index, popup_window));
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
                if let Some((_, popup_window)) = active_popup.as_ref() {
                    let _ = popup_window.with_handler::<FolderPopup, _>(|p| {
                        p.set_item_icon(loaded.item_id, loaded.icon);
                    });
                }
            }
            if let Some((_, popup_window)) = active_popup.as_ref() {
                popup_window.invalidate();
            }
        }
        WM_APP_POPUP_CLOSE => {
            if let Some((open_idx, _)) = active_popup.take() {
                set_tile_open(&tile_surfaces, open_idx, false);
                last_popup_closed = Some((wparam.0, Instant::now()));
                log.log_info("Closed prototype popup");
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
                if let Some(updated) = folder_manager.get_folder(&folder_id) {
                    if let Some(win) = surface.window() {
                        let _ = win.with_handler::<FolderTile, _>(|tile| {
                            let m = tile.metrics();
                            tile.apply(updated, m, settings.show_item_count);
                        });
                        win.invalidate();
                    }
                    log.log_info(&format!(
                        "Dropped {count} files into folder '{}'",
                        updated.name
                    ));
                }
            }
        }
        WM_APP_SHELL_LOST => {
            if let Some((open_idx, _)) = active_popup.take() {
                set_tile_open(&tile_surfaces, open_idx, false);
            }
            recovery.notify_shell_lost();
        }
        WM_APP_SHELL_READY => {
            recovery.notify_shell_ready();
        }
        WM_APP_SYSTEM_RESUMED => {
            recovery.notify_system_resume(|| verify_all_surfaces(&host, &tile_surfaces));
        }
        WM_APP_DISPLAY_CHANGED => {
            monitor_service.notify_display_changed();
            schedule_backdrop_refresh(dispatch_hwnd);
            recovery.verify_or_recover(|| verify_all_surfaces(&host, &tile_surfaces));
        }
        WM_APP_SETTING_CHANGED => {
            monitor_service.notify_display_changed();
            schedule_backdrop_refresh(dispatch_hwnd);
        }
        WM_TIMER if wparam.0 == RECOVERY_TIMER_ID => {
            recovery.on_timer_desktop(&mut host, &tile_surfaces, shell_watcher.as_mut(), &log);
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
                &host,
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
        }
        _ => {}
    });

    kill_timer(dispatch_hwnd, BACKDROP_REFRESH_TIMER_ID);
    monitor_service.dispose();
    recovery.dispose();
    drop(shell_watcher);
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

/// Hosts all visible folders (the default four on a fresh dev data dir) on the
/// desktop layer when Explorer is running and registers OLE `IDropTarget` on
/// each tile surface.
#[allow(clippy::too_many_arguments)]
fn create_prototype_tiles(
    host: &mut ProgmanOwnedHost,
    folders: &[FolderDef],
    settings: &AppSettings,
    monitor_service: &MonitorService,
    displacement: &mut MonitorDisplacementManager,
    dispatch_hwnd: HWND,
    pending_drops: PendingDrops,
    log: &DiagnosticService,
) -> (Vec<DesktopSurface>, Vec<FileDropRegistration>) {
    if !host.refresh_desktop() {
        log.log_warn(
            "Desktop shell is not available; running without prototype folder tiles",
            None,
        );
        return (Vec::new(), Vec::new());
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
    let (cell_width_dip, cell_height_dip, _grid, _icon_cells) =
        read_desktop_grid(work_area, scale, log);
    let mut surfaces = Vec::with_capacity(folders.len());
    let mut drop_regs = Vec::with_capacity(folders.len());
    let mut default_y = work_area.top + 120;

    for (index, folder) in folders.iter().enumerate() {
        let metrics =
            FolderTileMetrics::for_folder_size(folder.size, cell_width_dip, cell_height_dip);
        let tile = FolderTile::new(folder, metrics)
            .with_show_item_count(settings.show_item_count)
            .with_animations(settings.animation.clone())
            .with_on_click(move || {
                let _ = post_message(dispatch_hwnd, WM_APP_TILE_CLICKED, WPARAM(index), LPARAM(0));
            });
        let size_dips = tile.window_size_dips();
        let tile_w = (f64::from(size_dips.0) * scale).round() as i32;
        let tile_h = (f64::from(size_dips.1) * scale).round() as i32;
        let default_x = work_area.left + 120;
        let placement = register_folder_placement(
            displacement,
            &folder.id,
            default_x,
            default_y,
            (tile_w, tile_h),
            monitors,
            &primary,
        );
        let x = placement.absolute_x;
        let y = placement.absolute_y;

        match host.create_surface(&folder.id, Box::new(tile), x, y, size_dips) {
            Ok(surface) => {
                if let Some(hwnd) = surface.hwnd() {
                    let drop_hwnd_raw = dispatch_hwnd.0 as usize;
                    let drop_queue = Arc::clone(&pending_drops);
                    match register_file_drop(hwnd, move |event| {
                        let target_hwnd = HWND(drop_hwnd_raw as *mut core::ffi::c_void);
                        match event {
                            FileDropEvent::DragEnter => {
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_TILE_DROP_ENTER,
                                    WPARAM(index),
                                    LPARAM(0),
                                );
                            }
                            FileDropEvent::DragLeave => {
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_TILE_DROP_LEAVE,
                                    WPARAM(index),
                                    LPARAM(0),
                                );
                            }
                            FileDropEvent::DropFiles(paths) => {
                                if let Ok(mut guard) = drop_queue.lock() {
                                    guard.push((index, paths));
                                }
                                let _ = post_message(
                                    target_hwnd,
                                    WM_APP_TILE_FILES_DROPPED,
                                    WPARAM(index),
                                    LPARAM(0),
                                );
                            }
                        }
                    }) {
                        Ok(reg) => drop_regs.push(reg),
                        Err(error) => log.log_warn(
                            &format!(
                                "Could not register file drop for '{}': {error}",
                                folder.name
                            ),
                            None,
                        ),
                    }
                }
                log.log_info(&format!(
                    "Created prototype folder tile '{}' (id={}, host={}, pos=({}, {}))",
                    folder.name,
                    surface.id(),
                    host.name(),
                    x,
                    y
                ));
                surfaces.push(surface);
                default_y += 140;
            }
            Err(error) => {
                log.log_error(
                    &format!("Could not create prototype folder tile '{}'", folder.name),
                    Some(&error.to_string()),
                );
            }
        }
    }
    (surfaces, drop_regs)
}

fn set_tile_open(surfaces: &[DesktopSurface], index: usize, open: bool) {
    if let Some(window) = surfaces.get(index).and_then(DesktopSurface::window) {
        let _ = window.with_handler::<FolderTile, _>(|tile| tile.set_open(open, None));
        window.invalidate();
    }
}

fn set_tile_drag_over(surfaces: &[DesktopSurface], index: usize, drag_over: bool) {
    if let Some(window) = surfaces.get(index).and_then(DesktopSurface::window) {
        let _ = window.with_handler::<FolderTile, _>(|tile| tile.set_drag_over(drag_over, None));
        window.invalidate();
    }
}

/// Basic path-to-`FolderItem` conversion used for tile drops until R6.1's full
/// `ShellShortcutResolver` lands.
pub(crate) fn folder_item_from_path(path: &Path) -> FolderItem {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let is_dir = path.is_dir();
    let display_name = if is_dir {
        path.file_name()
    } else {
        path.file_stem().or_else(|| path.file_name())
    }
    .map(|s| s.to_string_lossy().into_owned())
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let path_str = path.to_string_lossy().into_owned();

    let (item_type, shortcut_path) = if is_dir {
        (FolderItemType::Folder, None)
    } else if ext == "lnk" {
        (FolderItemType::Shortcut, Some(path_str.clone()))
    } else if ext == "url" {
        (FolderItemType::Url, Some(path_str.clone()))
    } else if matches!(ext.as_str(), "exe" | "bat" | "cmd" | "com" | "msc") {
        (FolderItemType::Executable, None)
    } else {
        (FolderItemType::File, None)
    };

    FolderItem {
        item_type,
        display_name,
        target_path: path_str,
        shortcut_path,
        ..Default::default()
    }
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
