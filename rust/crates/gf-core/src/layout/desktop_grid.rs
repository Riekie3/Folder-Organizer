//! Port of `Layout/DesktopGrid.cs`.
//!
//! Windows' desktop icon grid on one work area, in screen pixels. Folders use it
//! so they line up with the desktop's own icons and never land on one.

use std::collections::BTreeMap;

use super::RectInt;

/// Overlap, in pixels, that still counts as touching rather than covering.
const TOLERANCE: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopGrid {
    pub area: RectInt,
    pub origin_x: i32,
    pub origin_y: i32,
    pub cell_width: i32,
    pub cell_height: i32,
}

impl DesktopGrid {
    /// Builds the grid from the cells the desktop's icons fill. Their offset
    /// from the work area gives the grid's origin; without icons inside the
    /// area the grid starts at the area's corner.
    ///
    /// # Panics
    ///
    /// Panics when a cell has no size, like C#'s `ArgumentOutOfRangeException`.
    pub fn create(
        area: RectInt,
        cell_width: i32,
        cell_height: i32,
        icon_cells: &[RectInt],
    ) -> Self {
        assert!(cell_width > 0 && cell_height > 0, "Cells need a size.");

        let inside: Vec<RectInt> = icon_cells
            .iter()
            .copied()
            .filter(|cell| area.contains(cell.left + cell.width / 2, cell.top + cell.height / 2))
            .collect();
        let phase_x = most_common(
            inside
                .iter()
                .map(|cell| mod_(cell.left - area.left, cell_width)),
        );
        let phase_y = most_common(
            inside
                .iter()
                .map(|cell| mod_(cell.top - area.top, cell_height)),
        );
        Self {
            area,
            origin_x: area.left + phase_x,
            origin_y: area.top + phase_y,
            cell_width,
            cell_height,
        }
    }

    pub fn columns(&self) -> i32 {
        ((self.area.right() - self.origin_x) / self.cell_width).max(0)
    }

    pub fn rows(&self) -> i32 {
        ((self.area.bottom() - self.origin_y) / self.cell_height).max(0)
    }

    /// A block of whole cells, with its top-left cell at the given column and row.
    pub fn block(&self, column: i32, row: i32, columns: i32, rows: i32) -> RectInt {
        RectInt::new(
            self.origin_x + column * self.cell_width,
            self.origin_y + row * self.cell_height,
            columns * self.cell_width,
            rows * self.cell_height,
        )
    }

    /// How many cells across and down something of this size needs.
    pub fn span_for(&self, width: i32, height: i32) -> (i32, i32) {
        (
            ((width + self.cell_width - 1 - TOLERANCE) / self.cell_width).max(1),
            ((height + self.cell_height - 1 - TOLERANCE) / self.cell_height).max(1),
        )
    }

    /// The first block of free cells, searched down each column from the left,
    /// as Windows fills the desktop. Returns `None` when the work area has no
    /// room.
    pub fn find_free_block(
        &self,
        columns: i32,
        rows: i32,
        obstacles: &[RectInt],
    ) -> Option<RectInt> {
        let mut column = 0;
        while column + columns <= self.columns() {
            let mut row = 0;
            while row + rows <= self.rows() {
                let block = self.block(column, row, columns, rows);
                if !obstacles
                    .iter()
                    .any(|obstacle| Self::covers(*obstacle, block))
                {
                    return Some(block);
                }
                row += 1;
            }
            column += 1;
        }
        None
    }

    /// The block whose centre is closest to a point, kept inside the grid.
    /// Used to snap a dragged folder.
    pub fn nearest_block(&self, center_x: i32, center_y: i32, columns: i32, rows: i32) -> RectInt {
        let max_column = (self.columns() - columns).max(0);
        let max_row = (self.rows() - rows).max(0);
        let column = (((center_x - self.origin_x) as f64
            - (columns * self.cell_width) as f64 / 2.0)
            / self.cell_width as f64)
            .round_ties_even() as i32;
        let row = (((center_y - self.origin_y) as f64 - (rows * self.cell_height) as f64 / 2.0)
            / self.cell_height as f64)
            .round_ties_even() as i32;
        self.block(
            column.clamp(0, max_column),
            row.clamp(0, max_row),
            columns,
            rows,
        )
    }

    /// The free block closest to a point, as Windows snaps a dropped icon to
    /// the nearest empty cell. Falls back to [`DesktopGrid::nearest_block`]
    /// when every block is taken.
    pub fn nearest_free_block(
        &self,
        center_x: i32,
        center_y: i32,
        columns: i32,
        rows: i32,
        obstacles: &[RectInt],
    ) -> RectInt {
        let mut best: Option<RectInt> = None;
        let mut best_distance = f64::MAX;
        let mut column = 0;
        while column + columns <= self.columns() {
            let mut row = 0;
            while row + rows <= self.rows() {
                let block = self.block(column, row, columns, rows);
                let dx = block.left as f64 + block.width as f64 / 2.0 - center_x as f64;
                let dy = block.top as f64 + block.height as f64 / 2.0 - center_y as f64;
                let distance = dx * dx + dy * dy;
                if distance >= best_distance
                    || obstacles
                        .iter()
                        .any(|obstacle| Self::covers(*obstacle, block))
                {
                    row += 1;
                    continue;
                }
                best = Some(block);
                best_distance = distance;
                row += 1;
            }
            column += 1;
        }
        best.unwrap_or_else(|| self.nearest_block(center_x, center_y, columns, rows))
    }

    /// True when the two overlap by more than a rounding error.
    pub fn covers(a: RectInt, b: RectInt) -> bool {
        let width = a.right().min(b.right()) - a.left.max(b.left);
        let height = a.bottom().min(b.bottom()) - a.top.max(b.top);
        width > TOLERANCE && height > TOLERANCE
    }
}

fn mod_(value: i32, modulus: i32) -> i32 {
    ((value % modulus) + modulus) % modulus
}

fn most_common(values: impl IntoIterator<Item = i32>) -> i32 {
    let mut counts = BTreeMap::new();
    for value in values {
        *counts.entry(value).or_insert(0usize) += 1;
    }
    // BTreeMap visits keys ascending, so a strict `>` keeps the smallest key on a tie.
    let mut best = (0, 0);
    for (value, count) in counts {
        if count > best.1 {
            best = (value, count);
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;

    // The dev PC: 1920 x 1080 at 125 %, work area above a 48 px taskbar, 95 x 122 px cells starting at (0, 2).
    const WORK: RectInt = RectInt::new(0, 0, 1920, 1032);

    fn cell(column: i32, row: i32) -> RectInt {
        RectInt::new(column * 95, 2 + row * 122, 95, 122)
    }

    #[test]
    fn origin_comes_from_the_icons_offset() {
        let grid = DesktopGrid::create(WORK, 95, 122, &[cell(0, 0), cell(0, 1), cell(3, 4)]);

        assert_eq!((grid.origin_x, grid.origin_y), (0, 2));
        assert_eq!(grid.columns(), 20);
        assert_eq!(grid.rows(), 8);
        assert_eq!(grid.block(2, 3, 1, 1), cell(2, 3));
    }

    #[test]
    fn without_icons_the_grid_starts_at_the_work_area_corner() {
        let area = RectInt::new(-1920, 40, 1920, 1000);
        let grid = DesktopGrid::create(area, 95, 122, &[RectInt::new(5, 5, 95, 122)]);

        assert_eq!((grid.origin_x, grid.origin_y), (-1920, 40));
    }

    #[test]
    fn first_free_cell_is_under_the_icons_in_the_left_column() {
        // This PC and Recycle Bin, as in the reference: the first folder goes right under them.
        let icons = [cell(0, 0), cell(0, 1)];
        let grid = DesktopGrid::create(WORK, 95, 122, &icons);

        assert_eq!(grid.find_free_block(1, 1, &icons), Some(cell(0, 2)));
    }

    #[test]
    fn a_full_column_moves_the_search_to_the_next_column() {
        let mut icons: Vec<RectInt> = (0..8).map(|row| cell(0, row)).collect();
        icons.push(cell(1, 0));
        let grid = DesktopGrid::create(WORK, 95, 122, &icons);

        assert_eq!(grid.find_free_block(1, 1, &icons), Some(cell(1, 1)));
    }

    #[test]
    fn folders_already_placed_are_obstacles_too() {
        let icons = [cell(0, 0)];
        let grid = DesktopGrid::create(WORK, 95, 122, &icons);
        // An existing folder's box, a little narrower than its cell and drawn 3 px lower.
        let folder = RectInt::new(5, 2 + 122 + 3, 85, 110);
        let obstacles = [cell(0, 0), folder];

        assert_eq!(grid.find_free_block(1, 1, &obstacles), Some(cell(0, 2)));
    }

    #[test]
    fn tall_folders_need_two_free_cells_in_a_column() {
        let icons = [cell(0, 0), cell(0, 2)];
        let grid = DesktopGrid::create(WORK, 95, 122, &icons);

        assert_eq!(
            grid.find_free_block(1, 2, &icons),
            Some(RectInt::new(0, 2 + 3 * 122, 95, 244))
        );
    }

    #[test]
    fn touching_edges_do_not_count_as_overlap() {
        assert!(!DesktopGrid::covers(
            RectInt::new(0, 0, 95, 122),
            RectInt::new(95, 0, 95, 122)
        ));
        assert!(!DesktopGrid::covers(
            RectInt::new(0, 0, 96, 122),
            RectInt::new(95, 0, 95, 122)
        ));
        assert!(DesktopGrid::covers(
            RectInt::new(0, 0, 100, 122),
            RectInt::new(95, 0, 95, 122)
        ));
    }

    #[test]
    fn no_room_returns_none() {
        let grid = DesktopGrid::create(RectInt::new(0, 0, 190, 244), 95, 122, &[]);
        let all = [RectInt::new(0, 0, 190, 244)];

        assert_eq!(grid.find_free_block(1, 1, &all), None);
        assert_eq!(grid.find_free_block(3, 1, &[]), None);
    }

    #[test]
    fn span_rounds_up_past_a_few_pixels() {
        let grid = DesktopGrid::create(WORK, 95, 122, &[]);
        for (width, height, columns, rows) in [
            (80, 100, 1, 1),
            (95, 122, 1, 1),
            (97, 122, 1, 1),
            (110, 131, 2, 2),
        ] {
            assert_eq!(
                grid.span_for(width, height),
                (columns, rows),
                "{width}x{height}"
            );
        }
    }

    #[test]
    fn snap_picks_the_nearest_cell_and_stays_on_screen() {
        let grid = DesktopGrid::create(WORK, 95, 122, &[cell(0, 0)]);

        assert_eq!(
            grid.nearest_block(2 * 95 + 60, 2 + 122 + 50, 1, 1),
            cell(2, 1)
        );
        assert_eq!(grid.nearest_block(-500, -500, 1, 1), cell(0, 0));
        assert_eq!(grid.nearest_block(5000, 5000, 1, 1), cell(19, 7));
    }

    #[test]
    fn snap_skips_cells_that_are_taken() {
        let icons = [cell(2, 1), cell(3, 1)];
        let grid = DesktopGrid::create(WORK, 95, 122, &icons);

        // Dropped on the upper half of the icon at (2, 1): the free cell above is nearest.
        assert_eq!(
            grid.nearest_free_block(2 * 95 + 50, 2 + 122 + 20, 1, 1, &icons),
            cell(2, 0)
        );
        // Nothing free at all: snap to the nearest cell anyway rather than lose the drop.
        assert_eq!(
            grid.nearest_free_block(2 * 95 + 50, 2 + 122 + 61, 1, 1, &[WORK]),
            cell(2, 1)
        );
    }

    #[test]
    fn phase_uses_the_most_common_offset_and_the_smallest_on_a_tie() {
        // Icons at x offsets 0 and 5 with cell width 95: one each, so the smaller (0) wins.
        let area = RectInt::new(0, 0, 500, 500);
        let cells = [RectInt::new(0, 0, 50, 50), RectInt::new(5 + 95, 0, 50, 50)];
        let grid = DesktopGrid::create(area, 95, 122, &cells);
        assert_eq!(grid.origin_x, 0);

        // Two icons at offset 5 beat one at offset 0.
        let cells = [
            RectInt::new(5, 0, 50, 50),
            RectInt::new(5 + 95, 0, 50, 50),
            RectInt::new(0, 122, 50, 50),
        ];
        let grid = DesktopGrid::create(area, 95, 122, &cells);
        assert_eq!(grid.origin_x, 5);
    }

    #[test]
    fn negative_icon_offsets_wrap_into_a_positive_phase() {
        // A wide cell that starts left of the area but has its centre inside:
        // 80 - 100 = -20; -20 mod 95 = 75.
        let area = RectInt::new(100, 0, 500, 500);
        let cells = [RectInt::new(80, 0, 80, 80), RectInt::new(80, 10, 80, 80)];
        let grid = DesktopGrid::create(area, 95, 122, &cells);
        assert_eq!(grid.origin_x, 100 + 75);
    }
}
