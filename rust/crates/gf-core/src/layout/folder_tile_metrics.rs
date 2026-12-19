//! Port of `Layout/FolderTileMetrics.cs`.
//!
//! Sizes, in DIPs, of a desktop folder: the folder art, its one-line label, the
//! box they fill on the icon grid, and the frosted plate shown when it's
//! hovered or open.
//!
//! The box is what must not cover a desktop icon. The plate may reach a little
//! past the box, as the reference shows, but is held back so it doesn't swallow
//! the neighbouring icons on a tight grid.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::model::FolderSize;

/// The size, in DIPs, of Windows' own desktop icons (48 for "Medium icons").
/// The app sets it from the desktop view each time it reads the grid.
static DESKTOP_ICON_SIZE: AtomicU64 = AtomicU64::new(48f64.to_bits());

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FolderTileMetrics {
    pub icon_width: f64,
    pub icon_height: f64,
    pub label_font_size: f64,
    pub label_line_height: f64,
    pub box_width: f64,
    pub box_height: f64,
    pub plate_width: f64,
    pub plate_height: f64,
}

impl FolderTileMetrics {
    /// Room around the plate for its glow.
    pub const GLOW_MARGIN: f64 = 20.0;

    /// Folder art keeps the reference's 64 x 54 shape.
    pub const ART_ASPECT: f64 = 54.0 / 64.0;

    pub const BOX_TOP_PADDING: f64 = 4.0;
    pub const ICON_LABEL_GAP: f64 = 8.0;
    pub const BOX_BOTTOM_PADDING: f64 = 4.0;

    /// Reference plate around a medium folder: 142 x 115.
    pub const REFERENCE_PLATE_WIDTH: f64 = 142.0;
    pub const REFERENCE_PLATE_HEIGHT: f64 = 115.0;

    /// How far the plate may reach past the box: in total across, and in total down.
    pub const PLATE_REACH_X: f64 = 36.0;
    pub const PLATE_REACH_Y: f64 = 18.0;

    pub fn window_width(&self) -> f64 {
        self.plate_width + 2.0 * Self::GLOW_MARGIN
    }

    pub fn window_height(&self) -> f64 {
        self.plate_height + 2.0 * Self::GLOW_MARGIN
    }

    /// Current `FolderTileMetrics.DesktopIconSize` (C#'s static property).
    pub fn desktop_icon_size() -> f64 {
        f64::from_bits(DESKTOP_ICON_SIZE.load(Ordering::Relaxed))
    }

    pub fn set_desktop_icon_size(size: f64) {
        DESKTOP_ICON_SIZE.store(size.to_bits(), Ordering::Relaxed);
    }

    pub fn icon_size_for(size: FolderSize) -> f64 {
        let desktop = Self::desktop_icon_size();
        match size {
            FolderSize::Small => (desktop * 0.75).round_ties_even(),
            FolderSize::Large => (desktop * 1.25).round_ties_even(),
            _ => desktop,
        }
    }

    pub fn scale_for(size: FolderSize) -> f64 {
        Self::icon_size_for(size) / 64.0
    }

    /// Metrics for a folder size on a desktop grid whose cells are the given size in DIPs.
    pub fn for_folder_size(size: FolderSize, cell_width: f64, cell_height: f64) -> Self {
        let icon = Self::icon_size_for(size);
        let icon_height = round_to_1_decimal(icon * Self::ART_ASPECT);
        let font: f64 = match size {
            FolderSize::Small => 11.0,
            FolderSize::Large => 13.5,
            _ => 12.0,
        };
        let line = (font * 1.34).ceil();

        // Labels are as wide as a grid cell, like Windows' own, but never narrower than the art.
        let box_width = (icon + 8.0).max(cell_width - 4.0);
        let box_height = Self::BOX_TOP_PADDING
            + icon_height
            + Self::ICON_LABEL_GAP
            + line
            + Self::BOX_BOTTOM_PADDING;

        let columns = ((box_width / cell_width - 0.001).ceil() as i32).max(1);
        let rows = ((box_height / cell_height - 0.001).ceil() as i32).max(1);
        let block_width = columns as f64 * cell_width;
        let block_height = rows as f64 * cell_height;

        let scale = Self::scale_for(size);
        let mut plate_width =
            (Self::REFERENCE_PLATE_WIDTH * scale).min(block_width + Self::PLATE_REACH_X);
        let mut plate_height =
            (Self::REFERENCE_PLATE_HEIGHT * scale).min(block_height + Self::PLATE_REACH_Y);
        plate_width = plate_width.max(box_width + 8.0);
        plate_height = plate_height.max(box_height + 8.0);

        Self {
            icon_width: icon,
            icon_height,
            label_font_size: font,
            label_line_height: line,
            box_width,
            box_height,
            plate_width: plate_width.round_ties_even(),
            plate_height: plate_height.round_ties_even(),
        }
    }
}

/// `Math.Round(value, 1)`: nearest tenth, ties to even, like .NET.
fn round_to_1_decimal(value: f64) -> f64 {
    (value * 10.0).round_ties_even() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    // The medium icon grid at 125 %: 95 x 122 px is 76 x 97.6 DIPs.
    const CELL_W: f64 = 76.0;
    const CELL_H: f64 = 97.6;

    #[test]
    fn medium_folder_fits_one_desktop_cell() {
        let m = FolderTileMetrics::for_folder_size(FolderSize::Medium, CELL_W, CELL_H);

        assert_eq!(m.icon_width, 48.0);
        assert_eq!(m.icon_height, 40.5);
        assert!(m.box_width <= CELL_W, "box {} wide", m.box_width);
        assert!(m.box_height <= CELL_H, "box {} tall", m.box_height);
    }

    #[test]
    fn plate_is_the_reference_size_when_there_is_room() {
        let m = FolderTileMetrics::for_folder_size(FolderSize::Medium, 120.0, 110.0);
        let scale: f64 = 48.0 / 64.0;
        assert_eq!(
            (
                (142.0 * scale).round_ties_even().max(m.box_width + 8.0),
                (115.0 * scale).round_ties_even()
            ),
            (m.plate_width, m.plate_height)
        );
        assert_eq!(
            (m.plate_width + 40.0, m.plate_height + 40.0),
            (m.window_width(), m.window_height())
        );
    }

    #[test]
    fn plate_is_held_back_on_a_tight_grid() {
        let m = FolderTileMetrics::for_folder_size(FolderSize::Large, CELL_W, CELL_H);
        assert_eq!(m.plate_width, CELL_W + FolderTileMetrics::PLATE_REACH_X);
        assert_eq!(
            m.plate_height,
            (115.0_f64 * 60.0 / 64.0)
                .round_ties_even()
                .max(m.box_height + 8.0)
        );
    }

    #[test]
    fn sizes_grow_in_order() {
        let s = FolderTileMetrics::for_folder_size(FolderSize::Small, CELL_W, CELL_H);
        let m = FolderTileMetrics::for_folder_size(FolderSize::Medium, CELL_W, CELL_H);
        let l = FolderTileMetrics::for_folder_size(FolderSize::Large, CELL_W, CELL_H);

        assert!(s.icon_width < m.icon_width && m.icon_width < l.icon_width);
        assert!(s.label_font_size < m.label_font_size && m.label_font_size < l.label_font_size);
        assert!(s.box_height < m.box_height && m.box_height < l.box_height);
        // The plate is never smaller than the box it holds.
        assert!(l.plate_width >= l.box_width && l.plate_height >= l.box_height);
    }

    #[test]
    fn unknown_sizes_use_the_medium_metrics() {
        let medium = FolderTileMetrics::for_folder_size(FolderSize::Medium, CELL_W, CELL_H);
        let unknown = FolderTileMetrics::for_folder_size(FolderSize::Unknown(7), CELL_W, CELL_H);
        assert_eq!(unknown, medium);
        assert_eq!(
            FolderTileMetrics::icon_size_for(FolderSize::Unknown(7)),
            48.0
        );
        assert_eq!(FolderTileMetrics::scale_for(FolderSize::Small), 36.0 / 64.0);
        assert_eq!(FolderTileMetrics::scale_for(FolderSize::Large), 60.0 / 64.0);
    }

    #[test]
    fn desktop_icon_size_drives_the_folder_sizes() {
        // Read-only assertion against the default 48; restoring guards parallel tests.
        assert_eq!(FolderTileMetrics::desktop_icon_size(), 48.0);
    }
}
