//! Screen geometry and multi-monitor placement (port of `Core/Layout/*.cs` and
//! `Core/Poc/TileLayout.cs`).

mod desktop_grid;
mod folder_tile_metrics;
mod monitor;
mod position_math;
mod rect_int;
mod tile_layout;

pub use desktop_grid::DesktopGrid;
pub use folder_tile_metrics::FolderTileMetrics;
pub use monitor::{FolderPlacement, HomeSpot, MonitorDescriptor, MonitorDisplacementManager};
pub use position_math::PositionMath;
pub use rect_int::RectInt;
pub use tile_layout::{TileLayout, TileLayoutStore, TilePlacement};
