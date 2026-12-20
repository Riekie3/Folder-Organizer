//! Direct2D drawing primitives for the glass UI.
//!
//! Everything is drawn in device-independent pixels (DIPs) into a 32-bit
//! premultiplied BGRA DIB section through an `ID2D1DCRenderTarget`, so the
//! result can be handed straight to `UpdateLayeredWindow` with `ULW_ALPHA`.

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HDC;
use windows::core::Result;

/// A straight-alpha RGBA colour in the range `0.0..=1.0`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    /// Fully transparent black, the clear colour of every layered window.
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);

    /// Creates a colour from straight components in `0.0..=1.0`.
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Creates a colour from 8-bit straight RGBA components.
    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::new(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            f32::from(a) / 255.0,
        )
    }

    pub(crate) fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }
}

/// A rectangle in DIPs, relative to the window's top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    /// Creates a rectangle from its edges.
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Creates a rectangle from its top-left corner and size.
    pub const fn from_xywh(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        }
    }

    pub fn width(self) -> f32 {
        self.right - self.left
    }

    pub fn height(self) -> f32 {
        self.bottom - self.top
    }

    pub(crate) fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

/// Creates the single-threaded Direct2D factory's DC render target for a
/// 32-bit premultiplied BGRA DIB.
pub(crate) fn create_dc_render_target() -> Result<ID2D1DCRenderTarget> {
    // SAFETY: no factory options are passed; the single-threaded factory is
    // only used on the UI thread that created it.
    let factory: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?;
    let properties = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    // SAFETY: `properties` is fully initialised and lives for the call.
    unsafe { factory.CreateDCRenderTarget(&properties) }
}

/// Binds a DC render target to a memory DC holding a DIB section of
/// `width` x `height` pixels.
pub(crate) fn bind_render_target(
    target: &ID2D1DCRenderTarget,
    memory_dc: HDC,
    width: u32,
    height: u32,
) -> Result<()> {
    let rect = windows::Win32::Foundation::RECT {
        left: 0,
        top: 0,
        right: width as i32,
        bottom: height as i32,
    };
    // SAFETY: `memory_dc` is a live memory DC holding a DIB at least
    // `width` x `height` pixels; `rect` lives for the call.
    unsafe { target.BindDC(memory_dc, &rect) }
}

fn rounded_rect(rect: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius
        .max(0.0)
        .min(rect.width().max(0.0) / 2.0)
        .min(rect.height().max(0.0) / 2.0);
    D2D1_ROUNDED_RECT {
        rect: rect.to_d2d(),
        radiusX: radius,
        radiusY: radius,
    }
}

/// The drawing surface passed to a window's paint callback. Coordinates and
/// sizes are DIPs; Direct2D maps them to the window's DPI.
pub struct Canvas<'a> {
    target: &'a ID2D1DCRenderTarget,
    width_px: u32,
    height_px: u32,
    dpi: u32,
}

impl<'a> Canvas<'a> {
    pub(crate) fn new(
        target: &'a ID2D1DCRenderTarget,
        width_px: u32,
        height_px: u32,
        dpi: u32,
    ) -> Self {
        Self {
            target,
            width_px,
            height_px,
            dpi,
        }
    }

    /// The DPI the canvas is scaled for (96 = 100%).
    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// The window size in DIPs.
    pub fn size_dips(&self) -> (f32, f32) {
        let scale = 96.0 / self.dpi.max(1) as f32;
        (self.width_px as f32 * scale, self.height_px as f32 * scale)
    }

    /// The backing surface size in physical pixels.
    pub fn size_pixels(&self) -> (u32, u32) {
        (self.width_px, self.height_px)
    }

    fn solid_brush(&self, color: Color) -> Result<ID2D1SolidColorBrush> {
        let d2d = color.to_d2d();
        // SAFETY: `d2d` lives for the call; no brush properties means defaults.
        unsafe { self.target.CreateSolidColorBrush(&d2d, None) }
    }

    /// Fills an axis-aligned rectangle.
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        if color.a <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let Ok(brush) = self.solid_brush(color) else {
            return;
        };
        let d2d = rect.to_d2d();
        // SAFETY: `d2d` lives for the call and `brush` is a live solid brush.
        unsafe { self.target.FillRectangle(&d2d, &brush) };
    }

    /// Fills a rounded rectangle. `radius` is clamped to half the smaller side.
    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color) {
        if color.a <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let Ok(brush) = self.solid_brush(color) else {
            return;
        };
        let rounded = rounded_rect(rect, radius);
        // SAFETY: `rounded` lives for the call and `brush` is a live solid brush.
        unsafe { self.target.FillRoundedRectangle(&rounded, &brush) };
    }

    /// Draws the outline of a rounded rectangle with the given stroke width.
    pub fn draw_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color, stroke_width: f32) {
        if color.a <= 0.0 || stroke_width <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let Ok(brush) = self.solid_brush(color) else {
            return;
        };
        let rounded = rounded_rect(rect, radius);
        // SAFETY: `rounded` lives for the call, `brush` is a live solid brush
        // and a null stroke style selects the default stroke style.
        unsafe {
            self.target.DrawRoundedRectangle(
                &rounded,
                &brush,
                stroke_width,
                None::<&ID2D1StrokeStyle>,
            )
        };
    }
}

/// Sets the render target's DPI and grey-scale text antialiasing (which
/// keeps glyph edges from punching holes in the premultiplied alpha), then
/// clears it to transparent black. The caller must call [`end_draw`].
pub(crate) fn begin_draw(target: &ID2D1DCRenderTarget, dpi: u32) -> Result<()> {
    let dpi = dpi.max(1) as f32;
    let clear = Color::TRANSPARENT.to_d2d();
    // SAFETY: the target is bound to a live DIB and no draw batch is open;
    // `clear` lives for the call.
    unsafe {
        target.SetDpi(dpi, dpi);
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        target.BeginDraw();
        target.Clear(Some(&clear));
    }
    Ok(())
}

/// Closes the Direct2D draw batch opened by [`begin_draw`].
pub(crate) fn end_draw(target: &ID2D1DCRenderTarget) -> Result<()> {
    // SAFETY: closes the batch opened by `begin_draw`.
    unsafe { target.EndDraw(None, None) }
}

#[cfg(test)]
mod tests;
