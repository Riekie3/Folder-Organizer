//! Frosted-glass modal dialogs (`GlassMessageBox`, `GlassPromptDialog`, …).

pub mod message_box;

pub use message_box::{
    GlassMessageBox, GlassMessageBoxOptions, GlassMessageButtons, GlassMessageKind,
    GlassMessageResult,
};
