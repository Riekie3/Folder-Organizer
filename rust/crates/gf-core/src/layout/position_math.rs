//! Port of `Layout/PositionMath.cs`.
//!
//! Mathematical utilities for multi-monitor positioning, work-area relative
//! projections, coordinate clamping, grid snapping, and collision avoidance.

use super::RectInt;

pub struct PositionMath;

impl PositionMath {
    /// Converts absolute screen coordinates to relative fractions (0.0 .. 1.0)
    /// within the given work area.
    pub fn to_relative(
        pixel_x: i32,
        pixel_y: i32,
        work_area: RectInt,
        tile_width: i32,
        tile_height: i32,
    ) -> (f64, f64) {
        let available_w = (work_area.width - tile_width).max(1);
        let available_h = (work_area.height - tile_height).max(1);

        let rel_x = (pixel_x - work_area.left) as f64 / available_w as f64;
        let rel_y = (pixel_y - work_area.top) as f64 / available_h as f64;

        (rel_x.clamp(0.0, 1.0), rel_y.clamp(0.0, 1.0))
    }

    /// Converts relative fractions (0.0 .. 1.0) to absolute screen coordinates
    /// within the given work area.
    pub fn to_absolute(
        rel_x: f64,
        rel_y: f64,
        work_area: RectInt,
        tile_width: i32,
        tile_height: i32,
    ) -> (i32, i32) {
        let available_w = (work_area.width - tile_width).max(0);
        let available_h = (work_area.height - tile_height).max(0);

        let px =
            work_area.left + (rel_x.clamp(0.0, 1.0) * available_w as f64).round_ties_even() as i32;
        let py =
            work_area.top + (rel_y.clamp(0.0, 1.0) * available_h as f64).round_ties_even() as i32;

        Self::clamp_to_work_area(px, py, tile_width, tile_height, work_area)
    }

    /// Snaps pixel coordinates to the nearest grid cell aligned to the work area.
    pub fn snap_to_grid(
        pixel_x: i32,
        pixel_y: i32,
        grid_size: i32,
        work_area: RectInt,
    ) -> (i32, i32) {
        if grid_size <= 1 {
            return (pixel_x, pixel_y);
        }

        let offset_x = pixel_x - work_area.left;
        let offset_y = pixel_y - work_area.top;

        let snapped_offset_x =
            (offset_x as f64 / grid_size as f64).round_ties_even() as i32 * grid_size;
        let snapped_offset_y =
            (offset_y as f64 / grid_size as f64).round_ties_even() as i32 * grid_size;

        (
            work_area.left + snapped_offset_x,
            work_area.top + snapped_offset_y,
        )
    }

    /// Clamps tile coordinates strictly inside the monitor's work area
    /// boundaries. Handles multi-monitor negative coordinates (e.g. monitors
    /// placed to the left or above primary).
    pub fn clamp_to_work_area(
        pixel_x: i32,
        pixel_y: i32,
        tile_width: i32,
        tile_height: i32,
        work_area: RectInt,
    ) -> (i32, i32) {
        let max_x = work_area.left.max(work_area.right() - tile_width);
        let max_y = work_area.top.max(work_area.bottom() - tile_height);

        let cx = pixel_x.clamp(work_area.left, max_x);
        let cy = pixel_y.clamp(work_area.top, max_y);

        (cx, cy)
    }

    /// Finds the nearest non-overlapping position within the work area if the
    /// target position collides with occupied tiles.
    pub fn find_nearest_free_cell(
        start_x: i32,
        start_y: i32,
        tile_width: i32,
        tile_height: i32,
        work_area: RectInt,
        occupied: &[RectInt],
        step: i32,
    ) -> (i32, i32) {
        let target_rect = RectInt::new(start_x, start_y, tile_width, tile_height);

        if !occupied.iter().any(|o| o.intersects(target_rect)) {
            return Self::clamp_to_work_area(start_x, start_y, tile_width, tile_height, work_area);
        }

        // Spiral search in grid steps.
        let max_radius = work_area.width.max(work_area.height);
        let mut radius = step;
        while radius < max_radius {
            // Check the two horizontal sides around the concentric square.
            let mut dx = -radius;
            while dx <= radius {
                for dy in [-radius, radius] {
                    let candidate_x = start_x + dx;
                    let candidate_y = start_y + dy;
                    let (clamped_x, clamped_y) = Self::clamp_to_work_area(
                        candidate_x,
                        candidate_y,
                        tile_width,
                        tile_height,
                        work_area,
                    );
                    let candidate_rect =
                        RectInt::new(clamped_x, clamped_y, tile_width, tile_height);

                    if !occupied.iter().any(|o| o.intersects(candidate_rect)) {
                        return (clamped_x, clamped_y);
                    }
                }
                dx += step;
            }
            // And the two vertical sides, without the corners already checked.
            let mut dy = -radius + step;
            while dy <= radius - step {
                for dx in [-radius, radius] {
                    let candidate_x = start_x + dx;
                    let candidate_y = start_y + dy;
                    let (clamped_x, clamped_y) = Self::clamp_to_work_area(
                        candidate_x,
                        candidate_y,
                        tile_width,
                        tile_height,
                        work_area,
                    );
                    let candidate_rect =
                        RectInt::new(clamped_x, clamped_y, tile_width, tile_height);

                    if !occupied.iter().any(|o| o.intersects(candidate_rect)) {
                        return (clamped_x, clamped_y);
                    }
                }
                dy += step;
            }
            radius += step;
        }

        (start_x, start_y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY_WORK: RectInt = RectInt::new(0, 0, 1920, 1040);
    const LEFT_SECONDARY_WORK: RectInt = RectInt::new(-1920, 0, 1920, 1080);
    const TILE_W: i32 = 104;
    const TILE_H: i32 = 112;

    #[test]
    fn to_relative_and_to_absolute_round_trip() {
        let original_x = 500;
        let original_y = 400;

        let (rel_x, rel_y) =
            PositionMath::to_relative(original_x, original_y, PRIMARY_WORK, TILE_W, TILE_H);
        let (px, py) = PositionMath::to_absolute(rel_x, rel_y, PRIMARY_WORK, TILE_W, TILE_H);

        assert_eq!(px, original_x);
        assert_eq!(py, original_y);
    }

    #[test]
    fn to_relative_clamps_out_of_bounds() {
        let (rel_x, rel_y) = PositionMath::to_relative(-500, 2500, PRIMARY_WORK, TILE_W, TILE_H);
        assert_eq!(rel_x, 0.0);
        assert_eq!(rel_y, 1.0);
    }

    #[test]
    fn to_absolute_handles_negative_coordinates() {
        // Monitor placed to the left of primary (-1920 to 0).
        let rel_x = 0.5;
        let rel_y = 0.5;

        let (px, py) = PositionMath::to_absolute(rel_x, rel_y, LEFT_SECONDARY_WORK, TILE_W, TILE_H);

        assert!(px >= LEFT_SECONDARY_WORK.left && px <= LEFT_SECONDARY_WORK.right() - TILE_W);
        assert!(py >= LEFT_SECONDARY_WORK.top && py <= LEFT_SECONDARY_WORK.bottom() - TILE_H);
    }

    #[test]
    fn snap_to_grid_aligns_to_grid_boundary() {
        let grid_size = 20;
        let (sx, sy) = PositionMath::snap_to_grid(123, 237, grid_size, PRIMARY_WORK);

        assert_eq!(sx, 120);
        assert_eq!(sy, 240);
    }

    #[test]
    fn clamp_to_work_area_restricts_inside_edges() {
        let (cx, cy) = PositionMath::clamp_to_work_area(5000, -100, TILE_W, TILE_H, PRIMARY_WORK);

        assert_eq!(cx, PRIMARY_WORK.right() - TILE_W);
        assert_eq!(cy, PRIMARY_WORK.top);
    }

    #[test]
    fn find_nearest_free_cell_avoids_occupied_space() {
        let occupied = [RectInt::new(100, 100, TILE_W, TILE_H)];

        // Target exact occupied cell.
        let (free_x, free_y) = PositionMath::find_nearest_free_cell(
            100,
            100,
            TILE_W,
            TILE_H,
            PRIMARY_WORK,
            &occupied,
            20,
        );

        let candidate = RectInt::new(free_x, free_y, TILE_W, TILE_H);
        assert!(!candidate.intersects(occupied[0]));
    }

    #[test]
    fn find_nearest_free_cell_returns_the_clamped_start_when_free() {
        let (free_x, free_y) =
            PositionMath::find_nearest_free_cell(500, 400, TILE_W, TILE_H, PRIMARY_WORK, &[], 20);
        assert_eq!((free_x, free_y), (500, 400));

        let (free_x, free_y) =
            PositionMath::find_nearest_free_cell(5000, -50, TILE_W, TILE_H, PRIMARY_WORK, &[], 20);
        assert_eq!((free_x, free_y), (1920 - TILE_W, 0));
    }

    #[test]
    fn find_nearest_free_cell_gives_up_unclamped_when_everything_collides() {
        let full = [PRIMARY_WORK];
        let (x, y) =
            PositionMath::find_nearest_free_cell(100, 100, TILE_W, TILE_H, PRIMARY_WORK, &full, 20);
        assert_eq!((x, y), (100, 100));
    }

    #[test]
    fn snap_to_grid_is_a_no_op_for_a_grid_of_one_or_less() {
        assert_eq!(
            PositionMath::snap_to_grid(123, 237, 1, PRIMARY_WORK),
            (123, 237)
        );
        assert_eq!(
            PositionMath::snap_to_grid(123, 237, 0, PRIMARY_WORK),
            (123, 237)
        );
    }

    #[test]
    fn snap_to_grid_rounds_ties_to_even() {
        // 10 / 20 = 0.5 -> 0; 30 / 20 = 1.5 -> 2.
        assert_eq!(
            PositionMath::snap_to_grid(10, 30, 20, PRIMARY_WORK),
            (0, 40)
        );
    }
}
