//! Frosted-glass maths (port of `GlassFolders.Core.Glass`).
//!
//! `FrostFilter.cs` (settings, frosted image, filter), `GlassTint.cs`
//! (`TintColor`, `BackdropLight`, `GlassTint`, `BackdropAnalyzer`),
//! `LabelContrast.cs` and `WallpaperMapping.cs`.

mod frost_filter;
mod glass_tint;
mod label_contrast;
mod wallpaper;

pub use frost_filter::{FrostFilter, FrostSettings, FrostedImage};
pub use glass_tint::{BackdropAnalyzer, BackdropLight, GlassTint, TintColor};
pub use label_contrast::{LabelContrast, LabelInk, LabelStyle};
pub use wallpaper::{ImageRegion, WallpaperFit, WallpaperMapping};
