//! Styled UI controls ported from `src/GlassFolders.App/Themes/Controls.xaml`.
//!
//! Every control reads its palette dynamically from [`crate::theme::ThemeColors`]
//! at paint time so toggling Light / Dark theme updates the entire UI immediately.

mod basic;
mod slider;
mod textbox;

pub use basic::{
    Button, ButtonKind, Hyperlink, Label, LabelKind, NavItem, SegmentedControl, ToggleSwitch,
};
pub use slider::Slider;
pub use textbox::{Clipboard, SystemClipboard, TextBox};
