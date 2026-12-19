//! Popup layout maths (port of `GlassFolders.Core.Popup`).
//!
//! R1.1 only needs the cell height constant referenced by `GlassAppearanceTests`;
//! the rest of the module arrives in R1.5.

pub struct PopupMetrics;

impl PopupMetrics {
    /// Height of one popup grid cell in device-independent pixels.
    pub const CELL_HEIGHT: f64 = 176.0;
}
