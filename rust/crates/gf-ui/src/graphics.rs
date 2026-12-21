//! Direct2D drawing primitives for the glass UI.
//!
//! Everything is drawn in device-independent pixels (DIPs) into a 32-bit
//! premultiplied BGRA DIB section through an `ID2D1DCRenderTarget`, so the
//! result can be handed straight to `UpdateLayeredWindow` with `ULW_ALPHA`.

use std::ffi::c_void;
use std::mem::{ManuallyDrop, size_of};
use std::ptr;

use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    D2D1_LINE_JOIN_MITER, D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Brush, ID2D1DCRenderTarget, ID2D1Factory, ID2D1Geometry,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::IDWriteFactory;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ, RGBQUAD, SelectObject,
};
use windows::core::{Interface, Result};

use crate::geometry::PathData;
use crate::text::{self, OutlinedTextStyle, TextLayout, TextStyle};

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

    /// Creates an opaque colour from 8-bit RGB components.
    pub fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        Self::from_rgba8(r, g, b, 255)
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

    /// Parses a WPF hex colour (`#RGB`, `#ARGB`, `#RRGGBB`, or `#AARRGGBB`).
    pub fn from_hex(hex: &str) -> Option<Self> {
        let s = hex.trim().strip_prefix('#')?;
        match s.len() {
            3 => {
                let r = parse_hex_nibble(s.as_bytes()[0])? * 17;
                let g = parse_hex_nibble(s.as_bytes()[1])? * 17;
                let b = parse_hex_nibble(s.as_bytes()[2])? * 17;
                Some(Self::from_rgb8(r, g, b))
            }
            4 => {
                let a = parse_hex_nibble(s.as_bytes()[0])? * 17;
                let r = parse_hex_nibble(s.as_bytes()[1])? * 17;
                let g = parse_hex_nibble(s.as_bytes()[2])? * 17;
                let b = parse_hex_nibble(s.as_bytes()[3])? * 17;
                Some(Self::from_rgba8(r, g, b, a))
            }
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::from_rgb8(r, g, b))
            }
            8 => {
                let a = u8::from_str_radix(&s[0..2], 16).ok()?;
                let r = u8::from_str_radix(&s[2..4], 16).ok()?;
                let g = u8::from_str_radix(&s[4..6], 16).ok()?;
                let b = u8::from_str_radix(&s[6..8], 16).ok()?;
                Some(Self::from_rgba8(r, g, b, a))
            }
            _ => None,
        }
    }

    /// Returns this colour with its alpha replaced (clamped to `0.0..=1.0`).
    pub fn with_alpha(self, a: f32) -> Self {
        Self::new(self.r, self.g, self.b, a.clamp(0.0, 1.0))
    }

    /// Returns this colour with an 8-bit alpha channel.
    pub fn with_alpha8(self, a: u8) -> Self {
        self.with_alpha(f32::from(a) / 255.0)
    }

    /// Linearly mixes two opaque RGB colours, matching C#'s `FolderIconView.Mix`
    /// (`(byte)Math.Round(a + (b - a) * t)` with ties-to-even rounding).
    pub fn mix_rgb(a: Self, b: Self, t: f64) -> Self {
        let mix_ch = |ca: f32, cb: f32| -> u8 {
            let va = (f64::from(ca) * 255.0).round_ties_even();
            let vb = (f64::from(cb) * 255.0).round_ties_even();
            (va + (vb - va) * t).round_ties_even().clamp(0.0, 255.0) as u8
        };
        Self::from_rgb8(mix_ch(a.r, b.r), mix_ch(a.g, b.g), mix_ch(a.b, b.b))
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

fn parse_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// One colour stop in a linear gradient (`offset` in `0.0..=1.0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Color,
}

impl GradientStop {
    pub const fn new(offset: f32, color: Color) -> Self {
        Self { offset, color }
    }
}

/// Fill or stroke brush for vector paths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Brush<'a> {
    Solid(Color),
    LinearGradient {
        start: (f32, f32),
        end: (f32, f32),
        stops: &'a [GradientStop],
    },
}

/// 2D affine transform (`m11, m12, m21, m22, tx, ty`) applied to vector paths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform2D {
    pub m11: f32,
    pub m12: f32,
    pub m21: f32,
    pub m22: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Transform2D {
    pub const IDENTITY: Self = Self {
        m11: 1.0,
        m12: 0.0,
        m21: 0.0,
        m22: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub const fn translate(tx: f32, ty: f32) -> Self {
        Self {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            tx,
            ty,
        }
    }

    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            m11: sx,
            m12: 0.0,
            m21: 0.0,
            m22: sy,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Composes `self` followed by `next` (`p * self * next`, Direct2D row-vector order).
    pub fn then(self, next: Self) -> Self {
        Self {
            m11: self.m11 * next.m11 + self.m12 * next.m21,
            m12: self.m11 * next.m12 + self.m12 * next.m22,
            m21: self.m21 * next.m11 + self.m22 * next.m21,
            m22: self.m21 * next.m12 + self.m22 * next.m22,
            tx: self.tx * next.m11 + self.ty * next.m21 + next.tx,
            ty: self.tx * next.m12 + self.ty * next.m22 + next.ty,
        }
    }

    pub(crate) fn to_d2d(self) -> Matrix3x2 {
        Matrix3x2 {
            m11: self.m11,
            m12: self.m12,
            m21: self.m21,
            m22: self.m22,
            m31: self.tx,
            m32: self.ty,
        }
    }

    fn from_d2d(m: Matrix3x2) -> Self {
        Self {
            m11: m.m11,
            m12: m.m12,
            m21: m.m21,
            m22: m.m22,
            tx: m.m31,
            ty: m.m32,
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

    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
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

/// Creates the single-threaded Direct2D factory, shared DirectWrite factory,
/// and DC render target for a 32-bit premultiplied BGRA DIB.
pub(crate) fn create_dc_render_target()
-> Result<(ID2D1Factory, IDWriteFactory, ID2D1DCRenderTarget)> {
    // SAFETY: no factory options are passed; the single-threaded factory is
    // only used on the UI thread that created it.
    let factory: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?;
    let dwrite = text::create_dwrite_factory()?;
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
    let target = unsafe { factory.CreateDCRenderTarget(&properties) }?;
    Ok((factory, dwrite, target))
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
    factory: &'a ID2D1Factory,
    dwrite: &'a IDWriteFactory,
    target: &'a ID2D1DCRenderTarget,
    width_px: u32,
    height_px: u32,
    dpi: u32,
}

impl<'a> Canvas<'a> {
    pub(crate) fn new(
        factory: &'a ID2D1Factory,
        dwrite: &'a IDWriteFactory,
        target: &'a ID2D1DCRenderTarget,
        width_px: u32,
        height_px: u32,
        dpi: u32,
    ) -> Self {
        Self {
            factory,
            dwrite,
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

    fn create_brush(&self, brush: &Brush<'_>) -> Result<ID2D1Brush> {
        match *brush {
            Brush::Solid(color) => self.solid_brush(color)?.cast(),
            Brush::LinearGradient { start, end, stops } => {
                let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops
                    .iter()
                    .map(|stop| D2D1_GRADIENT_STOP {
                        position: stop.offset,
                        color: stop.color.to_d2d(),
                    })
                    .collect();
                // SAFETY: `d2d_stops` lives for the call; gamma 2.2 matches WPF sRGB interpolation.
                let collection = unsafe {
                    self.target.CreateGradientStopCollection(
                        &d2d_stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    )
                }?;
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 {
                        x: start.0,
                        y: start.1,
                    },
                    endPoint: Vector2 { x: end.0, y: end.1 },
                };
                // SAFETY: `props` and `collection` live for the call.
                let gradient = unsafe {
                    self.target
                        .CreateLinearGradientBrush(&props, None, &collection)
                }?;
                gradient.cast()
            }
        }
    }

    /// Runs `draw` with `transform` prepended to the current transform, then
    /// restores the previous transform.
    pub fn with_transform(&mut self, transform: Transform2D, draw: impl FnOnce(&mut Canvas<'_>)) {
        let mut previous = Matrix3x2::default();
        // SAFETY: `previous` is a valid out pointer for GetTransform.
        unsafe { self.target.GetTransform(&mut previous) };
        let combined = transform.then(Transform2D::from_d2d(previous)).to_d2d();
        // SAFETY: sets the combined 2D affine transform for the nested draw calls.
        unsafe { self.target.SetTransform(&combined) };
        draw(self);
        // SAFETY: restores the transform saved above.
        unsafe { self.target.SetTransform(&previous) };
    }

    /// Fills a parsed vector path using the given solid or gradient brush.
    pub fn fill_path(&mut self, path: &PathData, brush: &Brush<'_>) {
        if path.commands().is_empty() {
            return;
        }
        if let Brush::Solid(color) = brush
            && color.a <= 0.0
        {
            return;
        }
        if let Brush::LinearGradient { stops, .. } = brush
            && stops.is_empty()
        {
            return;
        }
        let Ok(geometry) = path.to_d2d(self.factory) else {
            return;
        };
        let Ok(d2d_brush) = self.create_brush(brush) else {
            return;
        };
        // SAFETY: `geometry` and `d2d_brush` are live on this UI thread.
        unsafe { self.target.FillGeometry(&geometry, &d2d_brush, None) };
    }

    /// Strokes a parsed vector path with the given width and optional round
    /// caps/joins.
    pub fn stroke_path(
        &mut self,
        path: &PathData,
        brush: &Brush<'_>,
        stroke_width: f32,
        round_join: bool,
    ) {
        if path.commands().is_empty() || stroke_width <= 0.0 {
            return;
        }
        if let Brush::Solid(color) = brush
            && color.a <= 0.0
        {
            return;
        }
        if let Brush::LinearGradient { stops, .. } = brush
            && stops.is_empty()
        {
            return;
        }
        let Ok(geometry) = path.to_d2d(self.factory) else {
            return;
        };
        let Ok(d2d_brush) = self.create_brush(brush) else {
            return;
        };
        let style = if round_join {
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            // SAFETY: `props` lives for the call; no dashes.
            unsafe { self.factory.CreateStrokeStyle(&props, None) }.ok()
        } else {
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_FLAT,
                endCap: D2D1_CAP_STYLE_FLAT,
                dashCap: D2D1_CAP_STYLE_FLAT,
                lineJoin: D2D1_LINE_JOIN_MITER,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            // SAFETY: `props` lives for the call; no dashes.
            unsafe { self.factory.CreateStrokeStyle(&props, None) }.ok()
        };
        // SAFETY: `geometry`, `d2d_brush`, and optional `style` are live.
        unsafe {
            self.target
                .DrawGeometry(&geometry, &d2d_brush, stroke_width, style.as_ref());
        }
    }

    /// Strokes a WPF path string defined on a `grid_size × grid_size` coordinate
    /// grid (such as [`crate::geometry::icons`]) uniformly scaled to fit inside
    /// `bounds` with round caps and joins.
    pub fn draw_line_icon(
        &mut self,
        path_str: &str,
        bounds: Rect,
        grid_size: f32,
        stroke_width: f32,
        color: Color,
    ) {
        if grid_size <= 0.0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 || color.a <= 0.0 {
            return;
        }
        let Ok(path) = PathData::parse(path_str) else {
            return;
        };
        let scale = (bounds.width() / grid_size).min(bounds.height() / grid_size);
        let dx = bounds.left + (bounds.width() - grid_size * scale) * 0.5;
        let dy = bounds.top + (bounds.height() - grid_size * scale) * 0.5;
        let transform = Transform2D::scale(scale, scale).then(Transform2D::translate(dx, dy));
        // WPF's `Path` with `Stretch="Uniform"` scales the geometry while keeping
        // `StrokeThickness` in destination DIPs; dividing by `scale` preserves
        // the exact DIP stroke width under the uniform transform.
        let scaled_stroke = if scale > 0.0 {
            stroke_width / scale
        } else {
            stroke_width
        };
        let brush = Brush::Solid(color);
        self.with_transform(transform, |canvas| {
            canvas.stroke_path(&path, &brush, scaled_stroke, true);
        });
    }

    /// Draws DirectWrite text inside `bounds` with optional wrapping, alignment,
    /// ellipsis trimming, and drop shadow.
    pub fn draw_text(&mut self, text: &str, bounds: Rect, style: &TextStyle) {
        let _ = text::draw_text_in_rect(
            self.dwrite,
            self.target,
            text,
            bounds.left,
            bounds.top,
            bounds.width(),
            bounds.height(),
            style,
        );
    }

    /// Draws a pre-built [`TextLayout`] at `(origin_x, origin_y)` DIPs.
    pub fn draw_text_layout(
        &mut self,
        layout: &TextLayout,
        origin_x: f32,
        origin_y: f32,
        color: Color,
        shadow_opacity: f32,
    ) {
        let _ = text::draw_existing_layout(
            self.target,
            layout.raw(),
            origin_x,
            origin_y,
            color,
            shadow_opacity,
        );
    }

    /// Draws single-line outlined text centred horizontally inside `bounds`
    /// with character-ellipsis trimming and optional drop shadow.
    pub fn draw_outlined_text(&mut self, text: &str, bounds: Rect, style: &OutlinedTextStyle) {
        let _ = text::draw_outlined_centered(
            self.factory,
            self.dwrite,
            self.target,
            self.dpi,
            text,
            bounds.left,
            bounds.top,
            bounds.width(),
            bounds.height(),
            style,
        );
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

    /// Fills a rounded rectangle using a solid or linear-gradient brush.
    pub fn fill_rounded_rect_brush(&mut self, rect: Rect, radius: f32, brush: &Brush<'_>) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        if let Brush::Solid(color) = brush
            && color.a <= 0.0
        {
            return;
        }
        if let Brush::LinearGradient { stops, .. } = brush
            && stops.is_empty()
        {
            return;
        }
        let Ok(d2d_brush) = self.create_brush(brush) else {
            return;
        };
        let rounded = rounded_rect(rect, radius);
        // SAFETY: `rounded` and `d2d_brush` live for the call.
        unsafe { self.target.FillRoundedRectangle(&rounded, &d2d_brush) };
    }

    /// Clips all drawing inside `draw` to the axis-aligned rectangle `rect`.
    pub fn with_clip_rect(&mut self, rect: Rect, draw: impl FnOnce(&mut Canvas<'_>)) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let d2d = rect.to_d2d();
        // SAFETY: `d2d` lives for PushAxisAlignedClip and is paired with PopAxisAlignedClip.
        unsafe {
            self.target
                .PushAxisAlignedClip(&d2d, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        draw(self);
        // SAFETY: matches PushAxisAlignedClip above.
        unsafe { self.target.PopAxisAlignedClip() };
    }

    /// Fills an ellipse centred at `(cx, cy)` with radii `(rx, ry)` DIPs.
    pub fn fill_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, color: Color) {
        if color.a <= 0.0 || rx <= 0.0 || ry <= 0.0 {
            return;
        }
        let Ok(brush) = self.solid_brush(color) else {
            return;
        };
        let ellipse = D2D1_ELLIPSE {
            point: Vector2 { x: cx, y: cy },
            radiusX: rx,
            radiusY: ry,
        };
        // SAFETY: `ellipse` and `brush` live for the call.
        unsafe { self.target.FillEllipse(&ellipse, &brush) };
    }

    /// Strokes an ellipse centred at `(cx, cy)` with radii `(rx, ry)` DIPs.
    pub fn draw_ellipse(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        stroke_width: f32,
        color: Color,
    ) {
        if color.a <= 0.0 || rx <= 0.0 || ry <= 0.0 || stroke_width <= 0.0 {
            return;
        }
        let Ok(brush) = self.solid_brush(color) else {
            return;
        };
        let ellipse = D2D1_ELLIPSE {
            point: Vector2 { x: cx, y: cy },
            radiusX: rx,
            radiusY: ry,
        };
        // SAFETY: `ellipse` and `brush` live for the call.
        unsafe {
            self.target
                .DrawEllipse(&ellipse, &brush, stroke_width, None);
        }
    }

    /// Draws an in-memory premultiplied BGRA bitmap into `dst` (optionally
    /// sampling only `src` in bitmap pixels) with bilinear interpolation.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_bgra_bitmap(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
        stride: u32,
        dst: Rect,
        src: Option<Rect>,
        opacity: f32,
    ) {
        if width == 0 || height == 0 || opacity <= 0.0 || dst.width() <= 0.0 || dst.height() <= 0.0
        {
            return;
        }
        let needed = (stride as usize).saturating_mul(height as usize);
        if pixels.len() < needed {
            return;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let size = D2D_SIZE_U { width, height };
        // SAFETY: `pixels` holds at least `stride * height` readable bytes;
        // CreateBitmap copies the pixel data before returning.
        let Ok(bitmap) = (unsafe {
            self.target
                .CreateBitmap(size, Some(pixels.as_ptr() as *const c_void), stride, &props)
        }) else {
            return;
        };
        let dst_d2d = dst.to_d2d();
        let src_d2d = src.map(Rect::to_d2d);
        // SAFETY: `bitmap`, `dst_d2d`, and optional `src_d2d` live for the call.
        unsafe {
            self.target.DrawBitmap(
                &bitmap,
                Some(&dst_d2d),
                opacity.clamp(0.0, 1.0),
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                src_d2d.as_ref().map(|r| r as *const D2D_RECT_F),
            );
        }
    }

    /// Clips drawing inside `draw` to a rounded rectangle using an anti-aliased
    /// Direct2D layer mask.
    pub fn with_rounded_clip(
        &mut self,
        rect: Rect,
        radius: f32,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let rounded = rounded_rect(rect, radius);
        // SAFETY: `rounded` lives for the call on this UI thread's factory.
        let Ok(rounded_geom) = (unsafe { self.factory.CreateRoundedRectangleGeometry(&rounded) })
        else {
            return;
        };
        let Ok(mask): Result<ID2D1Geometry> = rounded_geom.cast() else {
            return;
        };
        // SAFETY: creates a layer sized automatically to the render target.
        let Ok(layer) = (unsafe { self.target.CreateLayer(None) }) else {
            return;
        };
        let mut params = D2D1_LAYER_PARAMETERS {
            contentBounds: rect.to_d2d(),
            geometricMask: ManuallyDrop::new(Some(mask)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Transform2D::IDENTITY.to_d2d(),
            opacity: 1.0,
            opacityBrush: ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        // SAFETY: pushes a balanced layer paired with PopLayer below; the
        // ManuallyDrop COM pointer is dropped after PopLayer finishes.
        unsafe { self.target.PushLayer(&params, &layer) };
        draw(self);
        // SAFETY: balances PushLayer above.
        unsafe { self.target.PopLayer() };
        // SAFETY: `params.geometricMask` is no longer referenced by Direct2D.
        unsafe { ManuallyDrop::drop(&mut params.geometricMask) };
    }

    /// Renders `draw` into an isolated Direct2D layer with overall `opacity`
    /// (`0.0..=1.0`), matching WPF's element `Opacity` on a composite subtree.
    pub fn with_opacity_layer(
        &mut self,
        opacity: f32,
        bounds: Rect,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) {
        let opacity = opacity.clamp(0.0, 1.0);
        if opacity <= 0.0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return;
        }
        if opacity >= 0.999 {
            draw(self);
            return;
        }
        // SAFETY: creates a layer sized automatically to the render target.
        let Ok(layer) = (unsafe { self.target.CreateLayer(None) }) else {
            return;
        };
        let params = D2D1_LAYER_PARAMETERS {
            contentBounds: bounds.to_d2d(),
            geometricMask: ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Transform2D::IDENTITY.to_d2d(),
            opacity,
            opacityBrush: ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        // SAFETY: pushes a balanced layer paired with PopLayer below.
        unsafe { self.target.PushLayer(&params, &layer) };
        draw(self);
        // SAFETY: balances PushLayer above.
        unsafe { self.target.PopLayer() };
    }

    /// Draws the outline of a rounded rectangle using any [`Brush`] (solid or
    /// linear gradient).
    pub fn draw_rounded_rect_brush(
        &mut self,
        rect: Rect,
        radius: f32,
        brush: &Brush<'_>,
        stroke_width: f32,
    ) {
        if stroke_width <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let Ok(d2d_brush) = self.create_brush(brush) else {
            return;
        };
        let rounded = rounded_rect(rect, radius);
        // SAFETY: `rounded` lives for the call and `d2d_brush` is live on `self.target`.
        unsafe {
            self.target
                .DrawRoundedRectangle(&rounded, &d2d_brush, stroke_width, None);
        }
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

/// An off-screen 32-bit premultiplied BGRA DIB + Direct2D render target for
/// headless rendering (such as `--render-samples` and synthetic icons).
pub struct OffscreenSurface {
    width: u32,
    height: u32,
    memory_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
    factory: Option<ID2D1Factory>,
    dwrite: Option<IDWriteFactory>,
    target: Option<ID2D1DCRenderTarget>,
}

impl OffscreenSurface {
    /// Creates an off-screen surface of `width x height` physical pixels.
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        // SAFETY: NULL creates a memory DC compatible with the screen.
        let memory_dc = unsafe { CreateCompatibleDC(None) };
        if memory_dc.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD::default()],
        };
        let mut bits: *mut c_void = ptr::null_mut();
        // SAFETY: `info` is initialized and `bits` is a valid out pointer.
        let bitmap =
            match unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) } {
                Ok(bitmap) if !bits.is_null() => bitmap,
                Ok(bitmap) => {
                    // SAFETY: `bitmap` was just created and not selected.
                    let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
                    // SAFETY: `memory_dc` was created above.
                    let _ = unsafe { DeleteDC(memory_dc) };
                    return Err(windows::core::Error::from_thread());
                }
                Err(error) => {
                    // SAFETY: `memory_dc` was created above.
                    let _ = unsafe { DeleteDC(memory_dc) };
                    return Err(error);
                }
            };
        // SAFETY: `memory_dc` and `bitmap` are live; restored in Drop.
        let old_bitmap = unsafe { SelectObject(memory_dc, HGDIOBJ(bitmap.0)) };
        if old_bitmap.is_invalid() {
            // SAFETY: cleanup on failure.
            let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
            // SAFETY: cleanup on failure.
            let _ = unsafe { DeleteDC(memory_dc) };
            return Err(windows::core::Error::from_thread());
        }
        let mut surface = Self {
            width,
            height,
            memory_dc,
            bitmap,
            old_bitmap,
            bits: bits as *mut u8,
            factory: None,
            dwrite: None,
            target: None,
        };
        let (factory, dwrite, target) = create_dc_render_target()?;
        bind_render_target(&target, surface.memory_dc, width, height)?;
        surface.factory = Some(factory);
        surface.dwrite = Some(dwrite);
        surface.target = Some(target);
        Ok(surface)
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Clears the surface to transparent and runs `draw` in DIPs at `dpi`.
    pub fn paint(&mut self, dpi: u32, draw: impl FnOnce(&mut Canvas<'_>)) -> Result<()> {
        let (Some(factory), Some(dwrite), Some(target)) = (
            self.factory.as_ref(),
            self.dwrite.as_ref(),
            self.target.as_ref(),
        ) else {
            return Err(windows::core::Error::from_thread());
        };
        begin_draw(target, dpi)?;
        let mut canvas = Canvas::new(factory, dwrite, target, self.width, self.height, dpi);
        draw(&mut canvas);
        end_draw(target)
    }

    /// Top-down 32-bit premultiplied BGRA pixel slice (`width * height * 4` bytes).
    pub fn pixels(&self) -> &[u8] {
        let len = (self.width as usize) * (self.height as usize) * 4;
        // SAFETY: `self.bits` owns `width * height * 4` valid bytes while `self.bitmap` is alive.
        unsafe { std::slice::from_raw_parts(self.bits as *const u8, len) }
    }
}

impl Drop for OffscreenSurface {
    fn drop(&mut self) {
        self.target = None;
        self.dwrite = None;
        self.factory = None;
        // SAFETY: restores the original bitmap, then frees our DIB and memory DC.
        unsafe {
            let _ = SelectObject(self.memory_dc, self.old_bitmap);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.memory_dc);
        }
    }
}

#[cfg(test)]
mod tests;
