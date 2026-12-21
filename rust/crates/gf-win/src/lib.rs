//! Windows interop for the Rust rebuild: Win32, COM, shell, capture and single-instance services.
//!
//! All `unsafe` Windows calls in the workspace live in this crate and in
//! `gf-ui`; each block carries a `// SAFETY:` comment.

pub mod capture;
pub mod clipboard;
pub mod clock;
pub mod com;
pub mod desktop;
pub mod drop_target;
pub mod file_replace;
pub mod http;
pub mod ime;
pub mod message_window;
pub mod monitors;
pub mod native_menu;
pub mod shell;
pub mod shell_watcher;
pub mod single_instance;
pub mod startup;
pub mod tray;
pub mod wic;
