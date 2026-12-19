//! Popup layout maths (port of `GlassFolders.Core.Popup`).
//!
//! `PopupLayout.cs` (`PopupGrid`, `PopupMetrics`, `PopupPaging`,
//! `PopupPlacement`), `PopupNavigation.cs` (`PopupMove`, `PopupNavigation`) and
//! `PopupDragPaging.cs` (`PopupDragPaging`, `Turn`).

mod drag_paging;
mod layout;
mod navigation;

pub use drag_paging::{PopupDragPaging, Turn};
pub use layout::{PopupGrid, PopupMetrics, PopupPaging, PopupPlacement};
pub use navigation::{PopupMove, PopupNavigation};
