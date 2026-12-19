//! Port of `Popup/PopupLayout.cs`.

use crate::layout::RectInt;
use crate::model::AppSettings;

/// How many item cells a popup shows per page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PopupGrid {
    pub columns: i32,
    pub rows: i32,
}

impl PopupGrid {
    pub const MIN_COLUMNS: i32 = 3;
    pub const MAX_COLUMNS: i32 = 6;
    pub const MIN_ROWS: i32 = 2;
    pub const MAX_ROWS: i32 = 5;

    pub const DEFAULT: PopupGrid = PopupGrid {
        columns: 4,
        rows: 2,
    };

    pub const fn new(columns: i32, rows: i32) -> Self {
        Self { columns, rows }
    }

    pub const fn page_size(&self) -> i32 {
        self.columns * self.rows
    }

    /// The larger view behind the expand button: one more row.
    pub const fn expanded(&self) -> PopupGrid {
        PopupGrid {
            columns: self.columns,
            rows: self.rows + 1,
        }
    }

    /// Reads the grid from settings, repairing values a hand-edited file could
    /// put out of range.
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            columns: settings
                .popup_columns
                .clamp(Self::MIN_COLUMNS, Self::MAX_COLUMNS),
            rows: settings.popup_rows.clamp(Self::MIN_ROWS, Self::MAX_ROWS),
        }
    }
}

/// Popup sizes in DIPs, measured from the reference image. They add up to its
/// 864 x 536 card.
pub struct PopupMetrics;

impl PopupMetrics {
    pub const HEADER_HEIGHT: f64 = 98.0;
    pub const GRID_TOP_GAP: f64 = 32.0;
    pub const FOOTER_HEIGHT: f64 = 54.0;
    pub const GRID_LEFT: f64 = 30.0;
    pub const GRID_RIGHT: f64 = 14.0;
    pub const CELL_WIDTH: f64 = 205.0;

    /// Height of one popup grid cell in device-independent pixels.
    pub const CELL_HEIGHT: f64 = 176.0;

    /// The popup is drawn this much of the reference size, so it sits more lightly on the desktop.
    pub const SIZE_SCALE: f64 = 0.7;

    pub fn card_width(columns: i32) -> f64 {
        Self::GRID_LEFT + columns as f64 * Self::CELL_WIDTH + Self::GRID_RIGHT
    }

    pub fn card_height(rows: i32) -> f64 {
        Self::HEADER_HEIGHT
            + Self::GRID_TOP_GAP
            + rows as f64 * Self::CELL_HEIGHT
            + Self::FOOTER_HEIGHT
    }

    /// Scale that fits a card on a small screen. [`PopupMetrics::SIZE_SCALE`]
    /// when it fits; smaller when the screen is tight. It never grows past that.
    pub fn fit_scale(
        card_width_dips: f64,
        card_height_dips: f64,
        work: RectInt,
        dpi_scale: f64,
    ) -> f64 {
        let edge = PopupPlacement::EDGE_MARGIN * dpi_scale * 2.0;
        Self::SIZE_SCALE.min(
            ((work.width as f64 - edge) / (card_width_dips * dpi_scale))
                .min((work.height as f64 - edge) / (card_height_dips * dpi_scale)),
        )
    }
}

/// Which items are on which page, and how many rows they need.
pub struct PopupPaging;

impl PopupPaging {
    pub fn total_pages(item_count: i32, page_size: i32) -> i32 {
        ((item_count as f64 / page_size as f64).ceil() as i32).max(1)
    }

    pub fn clamp_page(page: i32, item_count: i32, page_size: i32) -> i32 {
        page.clamp(0, Self::total_pages(item_count, page_size) - 1)
    }

    /// The page showing an item, used to keep the same items in view when the
    /// page size changes.
    pub fn page_of_item(item_index: i32, page_size: i32) -> i32 {
        item_index.max(0) / page_size
    }

    /// The item index a drop at a point on the grid lands on. The point is
    /// measured from the grid's top-left in the same units as the grid size. A
    /// point past the last item on the page lands on the last one.
    #[allow(clippy::too_many_arguments)] // C# parity: nine parameters.
    pub fn drop_index(
        x: f64,
        y: f64,
        grid_width: f64,
        grid_height: f64,
        columns: i32,
        rows: i32,
        page: i32,
        page_size: i32,
        item_count: i32,
    ) -> i32 {
        if item_count <= 0 || columns <= 0 || rows <= 0 || grid_width <= 0.0 || grid_height <= 0.0 {
            return 0;
        }
        let column = (x / (grid_width / columns as f64)) as i32;
        let column = column.clamp(0, columns - 1);
        let row = (y / (grid_height / rows as f64)) as i32;
        let row = row.clamp(0, rows - 1);
        let index = page * page_size + row * columns + column;
        index.clamp(0, item_count - 1)
    }

    /// Rows the card draws: only as many as the items use, so there is never an
    /// empty row.
    pub fn visible_rows(item_count: i32, grid: PopupGrid) -> i32 {
        ((item_count as f64 / grid.columns as f64).ceil() as i32).clamp(1, grid.rows)
    }
}

/// Works out where the card goes, in physical screen pixels.
pub struct PopupPlacement;

impl PopupPlacement {
    pub const PREFERRED_GAP: f64 = 350.0;
    pub const MIN_GAP: f64 = 12.0;
    pub const EDGE_MARGIN: f64 = 12.0;

    // The reference's card sits a little below the folder's centre.
    pub const VERTICAL_BIAS: f64 = 50.0;

    /// Beside the folder, on the right when it fits. The gap shrinks before the
    /// card changes side, and the card overlaps the folder only when neither
    /// side has room. The card always stays in the work area.
    pub fn place(
        anchor: RectInt,
        work: RectInt,
        card_width: i32,
        card_height: i32,
        dpi_scale: f64,
    ) -> RectInt {
        let edge = px(Self::EDGE_MARGIN, dpi_scale);
        let min_gap = px(Self::MIN_GAP, dpi_scale);
        let want_gap = px(Self::PREFERRED_GAP, dpi_scale);

        let spare_right = work.right() - edge - anchor.right() - card_width;
        let spare_left = anchor.left - work.left - edge - card_width;

        let x = if spare_right >= min_gap {
            anchor.right() + want_gap.min(spare_right)
        } else if spare_left >= min_gap {
            anchor.left - want_gap.min(spare_left) - card_width
        } else if spare_right >= spare_left {
            work.right() - edge - card_width
        } else {
            work.left + edge
        };

        let y =
            anchor.top + anchor.height / 2 + px(Self::VERTICAL_BIAS, dpi_scale) - card_height / 2;

        RectInt::new(
            clamp_to_span(x, work.left, work.right(), card_width, edge),
            clamp_to_span(y, work.top, work.bottom(), card_height, edge),
            card_width,
            card_height,
        )
    }
}

fn clamp_to_span(value: i32, start: i32, end: i32, size: i32, edge: i32) -> i32 {
    let max = end - edge - size;
    let min = start + edge;
    if max < min {
        start + ((end - start - size) / 2).max(0)
    } else {
        value.clamp(min, max)
    }
}

fn px(dips: f64, dpi_scale: f64) -> i32 {
    (dips * dpi_scale).round_ties_even() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    // ----- PopupDropIndexTests -----

    // A 4 x 2 grid, 400 x 200 units: each cell is 100 x 100.
    #[test]
    fn point_maps_to_the_cell_under_it() {
        for (x, y, page, expected) in [
            (10.0, 10.0, 0, 0),
            (150.0, 10.0, 0, 1),
            (350.0, 150.0, 0, 7),
            (10.0, 150.0, 0, 4),
            (10.0, 10.0, 1, 8),   // second page starts at item 8
            (999.0, 999.0, 0, 7), // past the grid lands on the last cell
            (-5.0, -5.0, 0, 0),
        ] {
            assert_eq!(
                PopupPaging::drop_index(x, y, 400.0, 200.0, 4, 2, page, 8, 20),
                expected,
                "({x},{y}) page {page}"
            );
        }
    }

    #[test]
    fn empty_cells_after_the_last_item_land_on_the_last_item() {
        // 5 items on one page: dropping on the 8th cell puts the item last.
        assert_eq!(
            PopupPaging::drop_index(350.0, 150.0, 400.0, 200.0, 4, 2, 0, 8, 5),
            4
        );
    }

    #[test]
    fn drop_index_returns_zero_for_empty_or_invalid_inputs() {
        for (x, y, w, h, columns, rows, items) in [
            (10.0, 10.0, 400.0, 200.0, 4, 2, 0),
            (10.0, 10.0, 400.0, 200.0, 0, 2, 20),
            (10.0, 10.0, 400.0, 200.0, 4, 0, 20),
            (10.0, 10.0, 0.0, 200.0, 4, 2, 20),
            (10.0, 10.0, 400.0, 0.0, 4, 2, 20),
        ] {
            assert_eq!(
                PopupPaging::drop_index(x, y, w, h, columns, rows, 0, 8, items),
                0
            );
        }
        // Dropping on a page past the last item clamps to the last item.
        assert_eq!(
            PopupPaging::drop_index(10.0, 10.0, 400.0, 200.0, 4, 2, 5, 8, 5),
            4
        );
    }

    // ----- PopupGridTests -----

    #[test]
    fn default_is_four_by_two_and_expands_to_four_by_three() {
        assert_eq!(PopupGrid::DEFAULT, PopupGrid::new(4, 2));
        assert_eq!(PopupGrid::DEFAULT.expanded(), PopupGrid::new(4, 3));
        assert_eq!(PopupGrid::DEFAULT.page_size(), 8);
        assert_eq!(PopupGrid::new(6, 5).expanded(), PopupGrid::new(6, 6));
    }

    #[test]
    fn settings_out_of_range_are_repaired() {
        for (columns, rows, want_columns, want_rows) in [(0, 0, 3, 2), (99, 99, 6, 5), (5, 4, 5, 4)]
        {
            let grid = PopupGrid::from_settings(&AppSettings {
                popup_columns: columns,
                popup_rows: rows,
                ..AppSettings::default()
            });
            assert_eq!(grid, PopupGrid::new(want_columns, want_rows));
        }
    }

    // ----- PopupMetricsTests -----

    #[test]
    fn default_card_matches_the_reference_size() {
        assert_eq!(PopupMetrics::card_width(4), 864.0);
        assert_eq!(PopupMetrics::card_height(2), 536.0);
    }

    #[test]
    fn card_height_grows_by_exactly_one_row() {
        assert_eq!(
            PopupMetrics::CELL_HEIGHT,
            PopupMetrics::card_height(3) - PopupMetrics::card_height(2)
        );
    }

    #[test]
    fn card_that_fits_is_drawn_at_the_size_scale() {
        let work = RectInt::new(0, 0, 1920, 1032);
        assert_eq!(
            PopupMetrics::fit_scale(864.0, 536.0, work, 1.25),
            PopupMetrics::SIZE_SCALE
        );
    }

    #[test]
    fn card_on_a_small_screen_shrinks_to_fit_inside_the_edge_margins() {
        let work = RectInt::new(0, 0, 1366, 720);
        let fit = PopupMetrics::fit_scale(864.0, 715.0, work, 1.0);
        assert!(fit < 1.0);
        let scaled = 715.0 * fit;
        assert!((0.0..=720.0 - PopupPlacement::EDGE_MARGIN * 2.0 + 0.001).contains(&scaled));
    }

    // ----- PopupPagingTests -----

    #[test]
    fn total_pages_cover_every_item() {
        for (items, page_size, pages) in [(0, 8, 1), (1, 8, 1), (8, 8, 1), (9, 8, 2), (33, 8, 5)] {
            assert_eq!(
                PopupPaging::total_pages(items, page_size),
                pages,
                "{items} items"
            );
        }
    }

    #[test]
    fn page_is_always_one_that_exists() {
        for (page, items, page_size, expected) in
            [(-3, 20, 8, 0), (1, 20, 8, 1), (9, 20, 8, 2), (4, 0, 8, 0)]
        {
            assert_eq!(
                PopupPaging::clamp_page(page, items, page_size),
                expected,
                "page {page} of {items}"
            );
        }
    }

    #[test]
    fn expanding_keeps_the_first_visible_item_on_screen() {
        // Page 2 of the 8-per-page view starts at item 16. In the 12-per-page view, that's page 1.
        assert_eq!(PopupPaging::page_of_item(2 * 8, 12), 1);
        // Back again, item 12 is on page 1 of the smaller view.
        assert_eq!(PopupPaging::page_of_item(12, 8), 1);
        assert_eq!(PopupPaging::page_of_item(-4, 8), 0);
    }

    #[test]
    fn card_draws_only_the_rows_its_items_use() {
        for (items, rows) in [(0, 1), (1, 1), (4, 1), (5, 2), (8, 2), (40, 2)] {
            assert_eq!(
                PopupPaging::visible_rows(items, PopupGrid::DEFAULT),
                rows,
                "{items} items"
            );
        }
        assert_eq!(PopupPaging::visible_rows(40, PopupGrid::new(4, 3)), 3);
    }

    // ----- PopupPlacementTests -----

    const WORK: RectInt = RectInt::new(0, 0, 1920, 1032);
    const SCALE: f64 = 1.25;
    const W: i32 = 1080;
    const H: i32 = 670; // the default card at 125 %

    fn folder(x: i32, y: i32) -> RectInt {
        RectInt::new(x, y, 130, 140)
    }

    fn assert_inside_work(card: RectInt, work: RectInt) {
        assert!(
            card.left >= work.left && card.left <= work.right() - card.width,
            "left {} not in {}..{}",
            card.left,
            work.left,
            work.right() - card.width
        );
        assert!(
            card.top >= work.top && card.top <= work.bottom() - card.height,
            "top {} not in {}..{}",
            card.top,
            work.top,
            work.bottom() - card.height
        );
    }

    #[test]
    fn reference_scene_lands_where_the_reference_has_it() {
        // The reference's Work folder, scaled from its 1672 px image to a 1920 px screen.
        let k = 1920.0 / 1672.0;
        let folder = RectInt::new(
            (25.0 * k) as i32,
            (328.0 * k) as i32,
            (155.0 * k) as i32,
            (124.0 * k) as i32,
        );
        let card = PopupPlacement::place(folder, WORK, W, H, SCALE);

        let left = card.left as f64;
        assert!(
            left >= 564.0 * k - 1920.0 * 0.04 && left <= 564.0 * k + 1920.0 * 0.04,
            "left {left}"
        );
        let top = card.top as f64;
        assert!(
            top >= 153.0 * k - 1080.0 * 0.04 && top <= 153.0 * k + 1080.0 * 0.04,
            "top {top}"
        );
    }

    #[test]
    fn folder_on_the_left_opens_to_the_right_with_the_full_gap() {
        let folder = folder(20, 300);
        let card = PopupPlacement::place(folder, WORK, W, H, SCALE);
        assert_eq!(
            card.left,
            folder.right() + (350.0 * SCALE).round_ties_even() as i32
        );
    }

    #[test]
    fn gap_shrinks_before_the_card_changes_side() {
        let folder = folder(500, 300);
        let card = PopupPlacement::place(folder, WORK, W, H, SCALE);
        assert!(card.left > folder.right());
        assert!(((card.left - folder.right()) as f64) < 350.0 * SCALE);
        assert_eq!(
            card.right(),
            WORK.right() - (PopupPlacement::EDGE_MARGIN * SCALE).round_ties_even() as i32
        );
    }

    #[test]
    fn folder_on_the_right_opens_to_the_left() {
        let folder = folder(1780, 300);
        let card = PopupPlacement::place(folder, WORK, W, H, SCALE);
        assert!(card.right() < folder.left);
        assert_eq!(
            folder.left - card.right(),
            (350.0 * SCALE).round_ties_even() as i32
        );
    }

    #[test]
    fn card_overlaps_the_folder_only_when_neither_side_has_room() {
        let folder = folder(895, 300);
        let card = PopupPlacement::place(folder, WORK, W, H, SCALE);
        assert_inside_work(card, WORK);
        assert!(card.left < folder.right() && card.right() > folder.left);
    }

    #[test]
    fn card_stays_in_the_work_area_from_every_corner() {
        for (x, y) in [(0, 0), (1790, 0), (0, 892), (1790, 892)] {
            assert_inside_work(PopupPlacement::place(folder(x, y), WORK, W, H, SCALE), WORK);
        }
    }

    #[test]
    fn work_area_on_a_second_monitor_is_respected() {
        let work = RectInt::new(-1920, -200, 1920, 1040);
        let card = PopupPlacement::place(RectInt::new(-1900, 100, 130, 140), work, W, H, SCALE);
        assert_inside_work(card, work);
        assert!(card.left > -1900 + 130);
    }

    #[test]
    fn card_larger_than_the_work_area_starts_at_its_edge_instead_of_throwing() {
        let work = RectInt::new(0, 0, 800, 600);
        let card = PopupPlacement::place(RectInt::new(10, 10, 50, 50), work, 900, 700, 1.0);
        assert_eq!(card.left, 0);
        assert_eq!(card.top, 0);
    }

    #[test]
    fn taller_card_stays_centred_on_the_same_point() {
        let folder = folder(20, 400);
        let small = PopupPlacement::place(folder, WORK, W, H, SCALE);
        let tall = PopupPlacement::place(folder, WORK, W, H + 200, SCALE);
        assert_eq!(small.top + H / 2, tall.top + (H + 200) / 2);
    }
}
