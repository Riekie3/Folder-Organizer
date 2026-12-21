//! Desktop folder tile placement, grid snapping, v1→v2 layout migration,
//! smooth settle glide, and "Move to Monitor".
//!
//! Ports the placement and drag-settle logic of `App/Poc/PocController.cs`.

use std::time::Instant;

use gf_core::folders::FolderManager;
use gf_core::layout::{
    DesktopGrid, FolderTileMetrics, MonitorDescriptor, MonitorDisplacementManager, PositionMath,
    RectInt, TileLayout, TileLayoutStore,
};
use gf_core::log::DiagnosticService;
use gf_core::model::{AnimationCategory, FolderDef, FolderSize};
use gf_ui::anim::AnimationService;
use gf_win::message_window::{kill_timer, set_timer};
use windows::Win32::Foundation::HWND;

use crate::desktop::{DesktopHost, DesktopSurface};
use crate::tile::FolderTile;

/// Folder window size before Stage 3, in DIPs (`PocController.V1TileWidth/Height`).
pub const V1_TILE_WIDTH_DIP: f64 = 104.0;
pub const V1_TILE_HEIGHT_DIP: f64 = 112.0;

/// Win32 timer ID on the hidden message window driving the smooth drop settle.
pub const TILE_SETTLE_TIMER_ID: usize = 0x4746_0204;

/// Win32 timer ID for fitting the folders to the icon grid after a scale change.
pub const RESCALE_TIMER_ID: usize = 0x4746_0205;

/// Explorer lays its icons out again a moment after a scale change
/// (`PocController._rescaleTimer`).
pub const RESCALE_SETTLE_MS: u32 = 1800;

/// How long a dropped folder takes to glide into its snapped cell (`200 ms`).
const TILE_SETTLE_BASE_MS: f64 = 200.0;

/// Frame cadence for moving the native tile window during settle (`16 ms`).
const TILE_SETTLE_TICK_MS: u32 = 16;

/// Physical window pixel dimensions for `metrics` at `scale`.
pub fn window_px(metrics: FolderTileMetrics, scale: f64) -> (i32, i32) {
    (
        (metrics.window_width() * scale).round_ties_even() as i32,
        (metrics.window_height() * scale).round_ties_even() as i32,
    )
}

/// The folder's plate, which is its window without the glow around it, in
/// physical screen pixels (`PocController.PlateAt`).
pub fn plate_at(x: i32, y: i32, metrics: FolderTileMetrics, scale: f64) -> RectInt {
    let (ww, wh) = window_px(metrics, scale);
    let pw = (metrics.plate_width * scale).round_ties_even() as i32;
    let ph = (metrics.plate_height * scale).round_ties_even() as i32;
    RectInt::new(x + (ww - pw) / 2, y + (wh - ph) / 2, pw, ph)
}

/// The folder's `Box` (art + label) in physical screen pixels for a window
/// whose top-left is at `(x, y)` (`PocController.BoxAt`).
pub fn box_at(x: i32, y: i32, metrics: FolderTileMetrics, scale: f64) -> RectInt {
    let (ww, wh) = window_px(metrics, scale);
    let bw = (metrics.box_width * scale).round_ties_even() as i32;
    let bh = (metrics.box_height * scale).round_ties_even() as i32;
    RectInt::new(x + (ww - bw) / 2, y + (wh - bh) / 2, bw, bh)
}

/// Window top-left in physical screen pixels that centres `Box` horizontally
/// across `block` with its top aligned to `block.top` (`PocController.PositionFor`).
pub fn position_for(block: RectInt, metrics: FolderTileMetrics, scale: f64) -> (i32, i32) {
    let (ww, wh) = window_px(metrics, scale);
    let bh = (metrics.box_height * scale).round_ties_even() as i32;
    (
        block.left + block.width / 2 - ww / 2,
        block.top + bh / 2 - wh / 2,
    )
}

/// A position in `folders.json` without a matching entry in the layout file
/// comes from a restored backup. `(0, 0)` and `(100, 100)` are legacy defaults
/// that do not count (`PocController.HasRestoredPosition`).
pub fn has_restored_position(folder: &FolderDef) -> bool {
    !(folder.x == 0 && folder.y == 0) && !(folder.x == 100 && folder.y == 100)
}

/// Moves v1 saved tile positions once so each folder keeps its centre on the
/// larger Stage 3 window (`PocController.MigrateLayoutToV2`).
pub fn migrate_layout_to_v2(
    layout: &mut TileLayout,
    folder_manager: &FolderManager,
    cell_width_dip: f64,
    cell_height_dip: f64,
    scale: f64,
    store: &TileLayoutStore,
    log: &DiagnosticService,
) {
    if layout.schema_version >= TileLayout::CURRENT_SCHEMA_VERSION {
        return;
    }

    let old_w = (V1_TILE_WIDTH_DIP * scale).round_ties_even() as i32;
    let old_h = (V1_TILE_HEIGHT_DIP * scale).round_ties_even() as i32;
    for placement in &mut layout.tiles {
        let size = folder_manager
            .get_folder(&placement.id)
            .map_or(FolderSize::Medium, |f| f.size);
        let metrics = FolderTileMetrics::for_folder_size(size, cell_width_dip, cell_height_dip);
        let (new_w, new_h) = window_px(metrics, scale);
        placement.x += (old_w - new_w) / 2;
        placement.y += (old_h - new_h) / 2;
    }
    layout.schema_version = TileLayout::CURRENT_SCHEMA_VERSION;
    let _ = store.save(layout);
    log.log_info(&format!(
        "Moved {} saved folder positions to the larger folder window, keeping their centres",
        layout.tiles.len()
    ));
}

/// Collects screen-pixel obstacle boxes from desktop icons and all alive
/// desktop folder tiles except `except_id` (`PocController.Obstacles`).
pub fn collect_obstacles(
    icon_cells: &[RectInt],
    surfaces: &[DesktopSurface],
    scale: f64,
    except_id: Option<&str>,
) -> Vec<RectInt> {
    let mut all = Vec::with_capacity(icon_cells.len() + surfaces.len());
    all.extend_from_slice(icon_cells);
    for surface in surfaces {
        if except_id.is_some_and(|ex| ex == surface.id()) || !surface.is_alive() {
            continue;
        }
        let metrics = surface
            .window()
            .and_then(|w| w.with_handler::<FolderTile, _>(|t| t.metrics()));
        if let Some(m) = metrics {
            let r = surface.screen_rect();
            all.push(box_at(r.left, r.top, m, scale));
        }
    }
    all
}

/// Finds a free grid block on `grid` (down each column from the left) that
/// avoids `obstacles`, falling back to block `(0, 0)` when the grid is full
/// (`PocController.FindFreeSpot`).
pub fn find_free_spot(
    folder_name: &str,
    metrics: FolderTileMetrics,
    scale: f64,
    grid: &DesktopGrid,
    obstacles: &[RectInt],
    log: &DiagnosticService,
) -> (i32, i32) {
    let box_rect = box_at(0, 0, metrics, scale);
    let (columns, rows) = grid.span_for(box_rect.width, box_rect.height);
    let block = match grid.find_free_block(columns, rows, obstacles) {
        Some(block) => block,
        None => {
            log.log_warn(
                &format!(
                    "No free desktop cell for folder '{folder_name}'; placing it in the first cell"
                ),
                None,
            );
            grid.block(0, 0, columns, rows)
        }
    };
    let spot = position_for(block, metrics, scale);
    log.log_info(&format!(
        "Placed folder '{folder_name}' in free desktop cell {block} -> window ({}, {})",
        spot.0, spot.1
    ));
    spot
}

/// Snaps a dropped tile window top-left `(nx, ny)` to the nearest free block on
/// `grid`, never overlapping desktop icons or other folders
/// (`PocController.OnTileDragEnded`).
pub fn snap_dropped_position(
    nx: i32,
    ny: i32,
    metrics: FolderTileMetrics,
    scale: f64,
    grid: &DesktopGrid,
    obstacles: &[RectInt],
) -> (i32, i32) {
    let box_rect = box_at(nx, ny, metrics, scale);
    let cx = box_rect.left + box_rect.width / 2;
    let cy = box_rect.top + box_rect.height / 2;
    let (columns, rows) = grid.span_for(box_rect.width, box_rect.height);
    if grid.columns() < columns || grid.rows() < rows {
        return (nx, ny);
    }
    let block = grid.nearest_free_block(cx, cy, columns, rows, obstacles);
    position_for(block, metrics, scale)
}

/// Where a folder goes when `primary`'s scale changes: its centre keeps its
/// place on screen, scaled with everything else (`PocController.RescaleTiles`).
/// `None` when the folder is not on `primary`.
///
/// Unlike C#, the folder's box stays inside the work area. A folder near the
/// right or bottom edge would otherwise end up off the screen, and stay there.
pub fn rescaled_position(
    (x, y): (i32, i32),
    metrics: FolderTileMetrics,
    old_scale: f64,
    new_scale: f64,
    primary: &MonitorDescriptor,
) -> Option<(i32, i32)> {
    let (old_w, old_h) = window_px(metrics, old_scale);
    let (cx, cy) = (x + old_w / 2, y + old_h / 2);
    if !primary.bounds.contains(cx, cy) {
        return None;
    }
    let ratio = new_scale / old_scale;
    let scaled = |centre: i32, origin: i32| {
        (f64::from(origin) + f64::from(centre - origin) * ratio).round_ties_even() as i32
    };
    let (new_w, new_h) = window_px(metrics, new_scale);
    let x = scaled(cx, primary.bounds.left) - new_w / 2;
    let y = scaled(cy, primary.bounds.top) - new_h / 2;

    let boxed = box_at(x, y, metrics, new_scale);
    let (box_x, box_y) = PositionMath::clamp_to_work_area(
        boxed.left,
        boxed.top,
        boxed.width,
        boxed.height,
        primary.work_area,
    );
    Some((x + box_x - boxed.left, y + box_y - boxed.top))
}

/// Persists a folder's position to both `TileLayoutStore` (`poc-layout-*.json`)
/// and `FolderManager` (`folders.json`), matching `PocController.SavePosition`.
pub fn save_position(
    layout: &mut TileLayout,
    store: &TileLayoutStore,
    folder_manager: &mut FolderManager,
    id: &str,
    x: i32,
    y: i32,
) {
    layout.set(id, x, y);
    let _ = store.save(layout);
    let _ = folder_manager.set_folder_position(id, x, y);
}

/// Moves `folder_id` to `target_monitor_key` via `MonitorDisplacementManager`,
/// persists the new position, and returns the new `(x, y)` on success.
#[allow(clippy::too_many_arguments)]
pub fn move_folder_to_monitor(
    displacement: &mut MonitorDisplacementManager,
    layout: &mut TileLayout,
    store: &TileLayoutStore,
    folder_manager: &mut FolderManager,
    monitors: &[MonitorDescriptor],
    folder_id: &str,
    target_monitor_key: &str,
    metrics: FolderTileMetrics,
    scale: f64,
) -> Option<(i32, i32)> {
    let (tile_w, tile_h) = window_px(metrics, scale);
    if !displacement.move_to_monitor(folder_id, target_monitor_key, monitors, tile_w, tile_h) {
        return None;
    }
    let placement = displacement.get_placement(folder_id)?;
    let pos = (placement.absolute_x, placement.absolute_y);
    save_position(layout, store, folder_manager, folder_id, pos.0, pos.1);
    Some(pos)
}

/// Active cubic-out settle glide for a recently dropped desktop tile
/// (`PocController.SettleTile`).
pub struct TileSettle {
    tile_index: usize,
    from: (i32, i32),
    to: (i32, i32),
    started: Instant,
    duration_ms: f64,
    timer_hwnd: Option<HWND>,
}

impl TileSettle {
    /// Starts a smooth cubic-out glide to `to` when `DragGhost` animations are
    /// enabled; otherwise moves the surface immediately and returns `None`
    /// (caller should refresh the backdrop immediately).
    pub fn start(
        tile_index: usize,
        surface: &DesktopSurface,
        to: (i32, i32),
        host: &dyn DesktopHost,
        animations: &AnimationService,
        timer_hwnd: Option<HWND>,
    ) -> Option<Self> {
        let rc = surface.screen_rect();
        let from = (rc.left, rc.top);
        if from == to {
            return None;
        }
        if !animations.should_animate(AnimationCategory::DragGhost) {
            host.move_surface(surface, to.0, to.1);
            return None;
        }
        let duration_ms = animations
            .duration_ms(TILE_SETTLE_BASE_MS, AnimationCategory::DragGhost)
            .max(1.0);
        if let Some(hwnd) = timer_hwnd {
            set_timer(hwnd, TILE_SETTLE_TIMER_ID, TILE_SETTLE_TICK_MS);
        }
        Some(Self {
            tile_index,
            from,
            to,
            started: Instant::now(),
            duration_ms,
            timer_hwnd,
        })
    }

    /// Steps the glide by one timer tick; returns `Some(tile_index)` when the
    /// settle has finished (so the caller can refresh that tile's backdrop).
    pub fn step(&mut self, surfaces: &[DesktopSurface], host: &dyn DesktopHost) -> Option<usize> {
        let Some(surface) = surfaces.get(self.tile_index) else {
            self.cancel_timer();
            return Some(self.tile_index);
        };
        if !surface.is_alive() {
            self.cancel_timer();
            return Some(self.tile_index);
        }

        let elapsed = self.started.elapsed().as_secs_f64() * 1000.0;
        let progress = (elapsed / self.duration_ms).min(1.0);
        let eased = 1.0 - (1.0 - progress).powi(3);
        let x = self.from.0 + ((self.to.0 - self.from.0) as f64 * eased).round_ties_even() as i32;
        let y = self.from.1 + ((self.to.1 - self.from.1) as f64 * eased).round_ties_even() as i32;
        host.move_surface(surface, x, y);

        if progress >= 1.0 {
            self.cancel_timer();
            host.move_surface(surface, self.to.0, self.to.1);
            Some(self.tile_index)
        } else {
            None
        }
    }

    /// Immediately finishes the settle at its destination and returns `tile_index`.
    pub fn finish(mut self, surfaces: &[DesktopSurface], host: &dyn DesktopHost) -> usize {
        self.cancel_timer();
        if let Some(surface) = surfaces.get(self.tile_index)
            && surface.is_alive()
        {
            host.move_surface(surface, self.to.0, self.to.1);
        }
        self.tile_index
    }

    fn cancel_timer(&mut self) {
        if let Some(hwnd) = self.timer_hwnd.take() {
            kill_timer(hwnd, TILE_SETTLE_TIMER_ID);
        }
    }
}

impl Drop for TileSettle {
    fn drop(&mut self) {
        self.cancel_timer();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use gf_core::config::ConfigurationManager;
    use gf_core::layout::TilePlacement;
    use gf_core::log::TimestampClock;

    use crate::tile::{FALLBACK_CELL_HEIGHT_DIP, FALLBACK_CELL_WIDTH_DIP};

    struct FixedClock;
    impl TimestampClock for FixedClock {
        fn timestamp(&self) -> String {
            "2026-01-01 00:00:00.000".to_owned()
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gf-place-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_plate_is_the_window_without_its_glow() {
        let metrics = FolderTileMetrics::for_folder_size(
            gf_core::model::FolderSize::Medium,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        let (width, height) = window_px(metrics, 1.0);
        let plate = plate_at(100, 200, metrics, 1.0);
        assert_eq!((plate.left, plate.top), (120, 220));
        assert_eq!((plate.width, plate.height), (width - 40, height - 40));
    }

    #[test]
    fn has_restored_position_rejects_legacy_defaults_only() {
        let mut f = FolderDef {
            x: 0,
            y: 0,
            ..Default::default()
        };
        assert!(!has_restored_position(&f));
        f.x = 100;
        f.y = 100;
        assert!(!has_restored_position(&f));
        f.x = 100;
        f.y = 200;
        assert!(has_restored_position(&f));
    }

    #[test]
    fn migrate_layout_to_v2_preserves_centres_and_upgrades_schema() {
        FolderTileMetrics::set_desktop_icon_size(48.0);
        let dir = temp_dir("v1v2");
        let cfg = Arc::new(ConfigurationManager::new(Some(&dir)));
        let mgr = FolderManager::new(cfg);
        let log = DiagnosticService::new(&dir, FixedClock);
        let store = TileLayoutStore::new(dir.join("layout.json"));

        let mut layout = TileLayout {
            schema_version: 1,
            tiles: vec![TilePlacement {
                id: "work".to_owned(),
                x: 200,
                y: 300,
                ..Default::default()
            }],
            ..Default::default()
        };
        let scale = 1.0;
        let old_cx = 200 + (V1_TILE_WIDTH_DIP as i32) / 2;
        let old_cy = 300 + (V1_TILE_HEIGHT_DIP as i32) / 2;

        migrate_layout_to_v2(
            &mut layout,
            &mgr,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
            scale,
            &store,
            &log,
        );

        assert_eq!(layout.schema_version, TileLayout::CURRENT_SCHEMA_VERSION);
        let moved = layout.find("work").unwrap();
        let metrics = FolderTileMetrics::for_folder_size(
            FolderSize::Medium,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        let (new_w, new_h) = window_px(metrics, scale);
        assert_eq!(moved.x + new_w / 2, old_cx);
        assert_eq!(moved.y + new_h / 2, old_cy);

        // Re-running on v2 is a no-op.
        let before = (moved.x, moved.y);
        migrate_layout_to_v2(
            &mut layout,
            &mgr,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
            scale,
            &store,
            &log,
        );
        let after = layout.find("work").unwrap();
        assert_eq!((after.x, after.y), before);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snap_dropped_position_avoids_desktop_icons_and_other_folders() {
        FolderTileMetrics::set_desktop_icon_size(48.0);
        let work_area = RectInt::new(0, 0, 1920, 1040);
        let cell_w = 76;
        let cell_h = 98;
        let metrics = FolderTileMetrics::for_folder_size(
            FolderSize::Medium,
            f64::from(cell_w),
            f64::from(cell_h),
        );
        // Desktop icon at cell (0, 0) and another folder at cell (0, 1).
        let icon_obstacle = RectInt::new(0, 0, cell_w, cell_h);
        let other_folder_obstacle = RectInt::new(0, cell_h, cell_w, cell_h);
        let obstacles = vec![icon_obstacle, other_folder_obstacle];
        let grid = DesktopGrid::create(work_area, cell_w, cell_h, &[icon_obstacle]);

        // Drop right on top of the desktop icon at (0, 0).
        let (drop_x, drop_y) = position_for(grid.block(0, 0, 1, 1), metrics, 1.0);
        let (snapped_x, snapped_y) =
            snap_dropped_position(drop_x, drop_y, metrics, 1.0, &grid, &obstacles);
        let snapped_box = box_at(snapped_x, snapped_y, metrics, 1.0);
        for obstacle in &obstacles {
            assert!(
                !snapped_box.intersects(*obstacle),
                "snapped box {snapped_box} must not overlap obstacle {obstacle}"
            );
        }
    }

    #[test]
    fn rescaled_folders_keep_their_place_and_stay_on_screen() {
        FolderTileMetrics::set_desktop_icon_size(48.0);
        let primary = MonitorDescriptor {
            bounds: RectInt::new(0, 0, 1920, 1080),
            work_area: RectInt::new(0, 0, 1920, 1020),
            is_primary: true,
            ..Default::default()
        };
        let m = FolderTileMetrics::for_folder_size(
            FolderSize::Medium,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        let centre = |(x, y): (i32, i32), scale: f64| {
            let (w, h) = window_px(m, scale);
            (x + w / 2, y + h / 2)
        };

        // 125 % to 150 %: the centre moves by the same ratio, and back again.
        let start = (600, 300);
        let up = rescaled_position(start, m, 1.25, 1.5, &primary).unwrap();
        let (cx, cy) = centre(start, 1.25);
        let (ux, uy) = centre(up, 1.5);
        assert!((f64::from(cx) * 1.2 - f64::from(ux)).abs() <= 1.0);
        assert!((f64::from(cy) * 1.2 - f64::from(uy)).abs() <= 1.0);
        let back = rescaled_position(up, m, 1.5, 1.25, &primary).unwrap();
        assert!((back.0 - start.0).abs() <= 1 && (back.1 - start.1).abs() <= 1);

        // Near the right and bottom edges it stops at the edge.
        for scale in [1.5, 2.0] {
            let spot = rescaled_position((1666, 800), m, 1.25, scale, &primary).unwrap();
            let boxed = box_at(spot.0, spot.1, m, scale);
            assert_eq!(boxed.right(), 1920);
            assert!(boxed.bottom() <= 1020);
        }

        // A folder on another monitor is left alone.
        assert!(rescaled_position((2200, 300), m, 1.25, 1.5, &primary).is_none());
    }

    #[test]
    fn move_to_monitor_updates_displacement_layout_and_folder_position() {
        FolderTileMetrics::set_desktop_icon_size(48.0);
        let dir = temp_dir("movemon");
        let cfg = Arc::new(ConfigurationManager::new(Some(&dir)));
        let mut mgr = FolderManager::new(cfg);
        let store = TileLayoutStore::new(dir.join("layout.json"));
        let mut layout = TileLayout::default();

        let mon1 = MonitorDescriptor {
            key: "DISPLAY1".to_owned(),
            name: "Display 1 (Primary)".to_owned(),
            bounds: RectInt::new(0, 0, 1920, 1080),
            work_area: RectInt::new(0, 0, 1920, 1040),
            is_primary: true,
            dpi_scale: 1.0,
        };
        let mon2 = MonitorDescriptor {
            key: "DISPLAY2".to_owned(),
            name: "Display 2".to_owned(),
            bounds: RectInt::new(1920, 0, 1920, 1080),
            work_area: RectInt::new(1920, 0, 1920, 1040),
            is_primary: false,
            dpi_scale: 1.0,
        };
        let monitors = vec![mon1, mon2];
        let metrics = FolderTileMetrics::for_folder_size(
            FolderSize::Medium,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        let (tw, th) = window_px(metrics, 1.0);
        let mut displacement = MonitorDisplacementManager::new();
        displacement.register_folder("work", Some("DISPLAY1"), 0.1, 0.2, &monitors, tw, th);

        let moved = move_folder_to_monitor(
            &mut displacement,
            &mut layout,
            &store,
            &mut mgr,
            &monitors,
            "work",
            "DISPLAY2",
            metrics,
            1.0,
        )
        .expect("moved to DISPLAY2");
        assert!(moved.0 >= 1920, "expected x on DISPLAY2, got {}", moved.0);
        assert_eq!(
            displacement.get_placement("work").unwrap().home_monitor_key,
            "DISPLAY2"
        );
        assert_eq!(layout.find("work").map(|p| (p.x, p.y)), Some(moved));
        assert_eq!(mgr.get_folder("work").map(|f| (f.x, f.y)), Some(moved));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
