//! Frosted-glass maths (port of `GlassFolders.Core.Glass`).
//!
//! R1.1 only needs the blur radius default referenced by `GlassAppearanceTests`;
//! the rest of the module arrives in R1.6.

pub struct FrostSettings;

impl FrostSettings {
    /// The blur radius the reference look was tuned with.
    pub const DEFAULT_BLUR_RADIUS: i32 = 3;
}
