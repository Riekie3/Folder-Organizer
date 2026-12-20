//! DirectWrite text layout and outlined-label rendering.
//!
//! Ports the font fallback (`Segoe UI Variable Text`, falling back to
//! `Segoe UI`) and single-line character-ellipsis `OutlinedText` from
//! `UI/OutlinedText.cs` and `Poc/FolderTile.xaml`.

use std::cell::RefCell;
use std::ffi::c_void;

use gf_core::glass::{LabelInk, LabelStyle};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Graphics::Direct2D::Common::ID2D1SimplifiedGeometrySink;
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_LINE_JOIN_ROUND,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1DCRenderTarget, ID2D1Factory, ID2D1PathGeometry,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_GLYPH_RUN,
    DWRITE_GLYPH_RUN_DESCRIPTION, DWRITE_HIT_TEST_METRICS, DWRITE_LINE_SPACING_METHOD_UNIFORM,
    DWRITE_MATRIX, DWRITE_MEASURING_MODE, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_STRIKETHROUGH, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_UNDERLINE,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteFontCollection, IDWriteInlineObject, IDWritePixelSnapping_Impl, IDWriteTextFormat,
    IDWriteTextLayout, IDWriteTextRenderer, IDWriteTextRenderer_Impl,
};
use windows::core::{BOOL, IUnknown, Interface, PCWSTR, Ref, Result, implement, w};

use crate::graphics::{Color, Rect, Transform2D};

/// Body font from `Themes/Tokens.xaml` and `UI/OutlinedText.cs`.
pub const BODY_FONT_PRIMARY: &str = "Segoe UI Variable Text";
pub const BODY_FONT_FALLBACK: &str = "Segoe UI";

/// Display font from `Themes/Tokens.xaml`.
pub const DISPLAY_FONT_PRIMARY: &str = "Segoe UI Variable Display";

/// Horizontal alignment for [`TextStyle`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Style options for [`crate::graphics::Canvas::draw_text`] and [`TextLayout`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub font_size: f32,
    pub semi_bold: bool,
    pub display_font: bool,
    pub color: Color,
    pub align: TextAlign,
    pub vertical_center: bool,
    pub wrap: bool,
    /// When `true` (default), clips overflowing text with a character ellipsis.
    /// Set `false` for editable single-line inputs that scroll horizontally.
    pub ellipsis: bool,
    /// Draws a DirectWrite underline across the full text run (used by hyperlinks).
    pub underline: bool,
    /// Optional explicit uniform line height in DIPs (matching WPF `BlockLineHeight`).
    pub line_height: Option<f32>,
    /// Subtle drop shadow matching `ShadowText` (`Opacity` 0.6, `ShadowDepth` 1) when > 0.
    pub shadow_opacity: f32,
}

impl TextStyle {
    pub fn body(font_size: f32, color: Color) -> Self {
        Self {
            font_size,
            semi_bold: false,
            display_font: false,
            color,
            align: TextAlign::Left,
            vertical_center: false,
            wrap: false,
            ellipsis: true,
            underline: false,
            line_height: None,
            shadow_opacity: 0.0,
        }
    }

    pub fn display(font_size: f32, color: Color) -> Self {
        Self {
            display_font: true,
            semi_bold: true,
            ..Self::body(font_size, color)
        }
    }

    pub fn with_semi_bold(mut self, semi_bold: bool) -> Self {
        self.semi_bold = semi_bold;
        self
    }

    pub fn with_align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    pub fn with_vertical_center(mut self, vertical_center: bool) -> Self {
        self.vertical_center = vertical_center;
        self
    }

    pub fn with_wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    pub fn with_ellipsis(mut self, ellipsis: bool) -> Self {
        self.ellipsis = ellipsis;
        self
    }

    pub fn with_underline(mut self, underline: bool) -> Self {
        self.underline = underline;
        self
    }

    pub fn with_line_height(mut self, line_height: Option<f32>) -> Self {
        self.line_height = line_height;
        self
    }

    pub fn with_shadow_opacity(mut self, shadow_opacity: f32) -> Self {
        self.shadow_opacity = shadow_opacity;
        self
    }
}

/// Measured bounding metrics for a [`TextLayout`] in DIPs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub width: f32,
    pub width_including_trailing_whitespace: f32,
    pub height: f32,
    pub line_count: u32,
}

/// Result of hit-testing a point against a [`TextLayout`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextHitTest {
    /// UTF-16 code-unit index of the hit character (or cluster end when trailing).
    pub utf16_index: u32,
    /// Corresponding UTF-8 byte index in the source string (always a char boundary).
    pub byte_index: usize,
    pub is_trailing_hit: bool,
    pub is_inside: bool,
}

/// Caret position and height in DIPs relative to the [`TextLayout`] origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaretMetrics {
    pub x: f32,
    pub y: f32,
    pub height: f32,
}

/// Styling parameters for [`crate::graphics::Canvas::draw_outlined_text`],
/// matching `OutlinedText` plus `FolderTile`'s `LabelShadow`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlinedTextStyle {
    pub font_size: f32,
    pub fill: Color,
    pub stroke: Color,
    /// Total stroke width; half shows outside each glyph, matching WPF.
    pub stroke_thickness: f32,
    pub shadow_color: Color,
    pub shadow_opacity: f32,
    pub shadow_blur: f32,
    pub shadow_offset_y: f32,
}

impl OutlinedTextStyle {
    /// White desktop label on bare wallpaper, matching `FolderTile.UpdateLabel`
    /// with `LabelContrast::on_wallpaper`.
    pub fn desktop_light(font_size: f32, shadow_opacity: f64, shadow_blur: f64) -> Self {
        let stroke_thickness = if shadow_opacity >= 0.9 { 2.2 } else { 1.6 };
        Self {
            font_size,
            fill: Color::WHITE,
            stroke: Color::from_rgba8(0x24, 0x29, 0x34, 0xE0),
            stroke_thickness,
            shadow_color: Color::BLACK,
            shadow_opacity: (shadow_opacity * 0.4) as f32,
            shadow_blur: shadow_blur as f32,
            shadow_offset_y: 1.0,
        }
    }

    /// Dark desktop label on a light frosted plate, matching
    /// `FolderTile.UpdateLabel` with `LabelInk::Dark`.
    pub fn desktop_dark(font_size: f32) -> Self {
        Self {
            font_size,
            fill: Color::from_rgba8(0x1C, 0x22, 0x30, 0xFF),
            stroke: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0x8C),
            stroke_thickness: 2.4,
            shadow_color: Color::BLACK,
            shadow_opacity: 0.0,
            shadow_blur: 0.0,
            shadow_offset_y: 1.0,
        }
    }

    /// Builds the outline style corresponding to a [`gf_core::glass::LabelStyle`]
    /// from [`gf_core::glass::LabelContrast`].
    pub fn from_label_style(font_size: f32, label: LabelStyle) -> Self {
        match label.ink {
            LabelInk::Light => {
                Self::desktop_light(font_size, label.shadow_opacity, label.shadow_blur)
            }
            LabelInk::Dark => Self::desktop_dark(font_size),
        }
    }
}

thread_local! {
    static SHARED_DWRITE: RefCell<Option<IDWriteFactory>> = const { RefCell::new(None) };
}

/// Returns a cached shared DirectWrite factory on the calling thread.
pub(crate) fn shared_dwrite_factory() -> Result<IDWriteFactory> {
    SHARED_DWRITE.with(|cell| {
        if let Some(factory) = cell.borrow().as_ref() {
            return Ok(factory.clone());
        }
        let factory = create_dwrite_factory()?;
        *cell.borrow_mut() = Some(factory.clone());
        Ok(factory)
    })
}

/// Reusable DirectWrite text layout with measurement, caret placement,
/// hit-testing, and selection geometry for widgets and custom text inputs.
pub struct TextLayout {
    text: String,
    utf16_len: u32,
    layout: IDWriteTextLayout,
}

impl TextLayout {
    /// Builds a DirectWrite layout for `text` constrained to `(max_width, max_height)` DIPs.
    pub fn new(text: &str, max_width: f32, max_height: f32, style: &TextStyle) -> Result<Self> {
        let dwrite = shared_dwrite_factory()?;
        Self::with_factory(&dwrite, text, max_width, max_height, style)
    }

    pub(crate) fn with_factory(
        dwrite: &IDWriteFactory,
        text: &str,
        max_width: f32,
        max_height: f32,
        style: &TextStyle,
    ) -> Result<Self> {
        let layout = build_dwrite_layout(dwrite, text, max_width, max_height, style)?;
        let utf16_len = text.encode_utf16().count() as u32;
        Ok(Self {
            text: text.to_owned(),
            utf16_len,
            layout,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn raw(&self) -> &IDWriteTextLayout {
        &self.layout
    }

    /// Returns layout width, width including trailing whitespace, height, and line count in DIPs.
    pub fn measure(&self) -> TextMetrics {
        let mut raw = DWRITE_TEXT_METRICS::default();
        // SAFETY: `raw` is a valid out buffer for the live DirectWrite layout.
        if unsafe { self.layout.GetMetrics(&mut raw) }.is_ok() {
            TextMetrics {
                width: raw.width,
                width_including_trailing_whitespace: raw.widthIncludingTrailingWhitespace,
                height: raw.height,
                line_count: raw.lineCount,
            }
        } else {
            TextMetrics::default()
        }
    }

    /// Converts a DIP point relative to the layout origin into a character boundary.
    pub fn hit_test_point(&self, x: f32, y: f32) -> TextHitTest {
        let mut trailing = BOOL::from(false);
        let mut inside = BOOL::from(false);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: stack out pointers for the live DirectWrite layout.
        if unsafe {
            self.layout
                .HitTestPoint(x, y, &mut trailing, &mut inside, &mut metrics)
        }
        .is_err()
        {
            return TextHitTest::default();
        }
        let is_trailing = trailing.as_bool();
        let utf16 = if is_trailing {
            metrics
                .textPosition
                .saturating_add(metrics.length)
                .min(self.utf16_len)
        } else {
            metrics.textPosition.min(self.utf16_len)
        };
        let byte_index = utf16_to_byte_index(&self.text, utf16);
        TextHitTest {
            utf16_index: utf16,
            byte_index,
            is_trailing_hit: is_trailing,
            is_inside: inside.as_bool(),
        }
    }

    /// Returns the caret position and line height in DIPs for a UTF-8 `byte_index`.
    pub fn caret_rect(&self, byte_index: usize) -> CaretMetrics {
        let utf16 = byte_to_utf16_index(&self.text, byte_index);
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: stack out pointers for the live DirectWrite layout.
        if unsafe {
            self.layout
                .HitTestTextPosition(utf16, false, &mut x, &mut y, &mut metrics)
        }
        .is_ok()
        {
            CaretMetrics {
                x,
                y: metrics.top,
                height: metrics.height.max(1.0),
            }
        } else {
            CaretMetrics::default()
        }
    }

    /// Returns highlight rectangles covering `[start_byte, end_byte)` in layout DIPs.
    pub fn selection_rects(&self, start_byte: usize, end_byte: usize) -> Vec<Rect> {
        let (lo, hi) = if start_byte <= end_byte {
            (start_byte, end_byte)
        } else {
            (end_byte, start_byte)
        };
        let start_u16 = byte_to_utf16_index(&self.text, lo);
        let end_u16 = byte_to_utf16_index(&self.text, hi);
        let len_u16 = end_u16.saturating_sub(start_u16);
        if len_u16 == 0 {
            return Vec::new();
        }
        let mut count = 0u32;
        // SAFETY: first call queries the required buffer count (`None` buffer).
        let _ = unsafe {
            self.layout
                .HitTestTextRange(start_u16, len_u16, 0.0, 0.0, None, &mut count)
        };
        if count == 0 {
            return Vec::new();
        }
        let mut buf = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
        let mut actual = 0u32;
        // SAFETY: `buf` has `count` elements; `actual` is a valid out pointer.
        if unsafe {
            self.layout
                .HitTestTextRange(start_u16, len_u16, 0.0, 0.0, Some(&mut buf), &mut actual)
        }
        .is_err()
        {
            return Vec::new();
        }
        buf.into_iter()
            .take(actual as usize)
            .map(|m| Rect::from_xywh(m.left, m.top, m.width, m.height))
            .collect()
    }
}

/// Measures `text` under `style` within `(max_width, max_height)` DIPs.
pub fn measure_text(text: &str, max_width: f32, max_height: f32, style: &TextStyle) -> TextMetrics {
    TextLayout::new(text, max_width, max_height, style)
        .map(|l| l.measure())
        .unwrap_or_default()
}

/// Converts a UTF-8 byte offset (clamped to a char boundary) into a UTF-16 code-unit index.
pub fn byte_to_utf16_index(text: &str, byte_index: usize) -> u32 {
    let clamped = clamp_char_boundary(text, byte_index);
    text[..clamped].encode_utf16().count() as u32
}

/// Converts a UTF-16 code-unit index into the nearest valid UTF-8 char boundary.
pub fn utf16_to_byte_index(text: &str, utf16_index: u32) -> usize {
    let mut u16_pos = 0u32;
    for (byte_idx, ch) in text.char_indices() {
        if u16_pos >= utf16_index {
            return byte_idx;
        }
        u16_pos += ch.len_utf16() as u32;
    }
    text.len()
}

fn clamp_char_boundary(text: &str, index: usize) -> usize {
    let mut idx = index.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Creates a shared DirectWrite factory.
pub(crate) fn create_dwrite_factory() -> Result<IDWriteFactory> {
    // SAFETY: DWriteCreateFactory with SHARED returns a ref-counted factory.
    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
}

/// Picks `primary` when installed on this Windows version, otherwise falls
/// back to `Segoe UI`.
pub(crate) fn resolve_font_family(dwrite: &IDWriteFactory, primary: PCWSTR) -> PCWSTR {
    let mut collection: Option<IDWriteFontCollection> = None;
    // SAFETY: `collection` is a valid out pointer for the system font collection.
    if unsafe { dwrite.GetSystemFontCollection(&mut collection, false) }.is_ok()
        && let Some(collection) = collection
    {
        let mut index = 0u32;
        let mut exists = BOOL::from(false);
        // SAFETY: static wide string and valid stack out pointers.
        if unsafe { collection.FindFamilyName(primary, &mut index, &mut exists) }.is_ok()
            && exists.as_bool()
        {
            return primary;
        }
    }
    w!("Segoe UI")
}

/// Picks `Segoe UI Variable Text` when installed on this Windows version,
/// otherwise falls back to `Segoe UI` (matching `OutlinedText.cs`).
pub(crate) fn body_font_family(dwrite: &IDWriteFactory) -> PCWSTR {
    resolve_font_family(dwrite, w!("Segoe UI Variable Text"))
}

fn build_dwrite_layout(
    dwrite: &IDWriteFactory,
    text: &str,
    max_width: f32,
    max_height: f32,
    style: &TextStyle,
) -> Result<IDWriteTextLayout> {
    let family = if style.display_font {
        resolve_font_family(dwrite, w!("Segoe UI Variable Display"))
    } else {
        body_font_family(dwrite)
    };
    let weight = if style.semi_bold {
        DWRITE_FONT_WEIGHT_SEMI_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    // SAFETY: static wide strings; None selects the system font collection.
    let format: IDWriteTextFormat = unsafe {
        dwrite.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            style.font_size.max(1.0),
            w!(""),
        )
    }?;
    // SAFETY: configuring layout alignment, wrapping, line spacing, and trimming.
    unsafe {
        format.SetWordWrapping(if style.wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        })?;
        format.SetTextAlignment(match style.align {
            TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        })?;
        format.SetParagraphAlignment(if style.vertical_center {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        })?;
        if let Some(line_h) = style.line_height {
            let baseline = (line_h * 0.8).max(1.0);
            format.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_h, baseline)?;
        }
        if style.ellipsis {
            let ellipsis = dwrite.CreateEllipsisTrimmingSign(&format)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            format.SetTrimming(&trimming, &ellipsis)?;
        }
    }

    let utf16: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: `utf16` lives for the call; DirectWrite copies the text.
    let layout = unsafe {
        dwrite.CreateTextLayout(&utf16, &format, max_width.max(1.0), max_height.max(1.0))
    }?;
    if style.underline && !utf16.is_empty() {
        let range = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: utf16.len() as u32,
        };
        // SAFETY: `range` covers the text inside `layout`.
        unsafe { layout.SetUnderline(true, range) }?;
    }
    Ok(layout)
}

pub(crate) fn draw_existing_layout(
    target: &ID2D1DCRenderTarget,
    layout: &IDWriteTextLayout,
    left: f32,
    top: f32,
    color: Color,
    shadow_opacity: f32,
) -> Result<()> {
    if color.a <= 0.0 {
        return Ok(());
    }
    if shadow_opacity > 0.0 {
        let shadow_color = Color::BLACK.with_alpha(shadow_opacity).to_d2d();
        // SAFETY: `shadow_color` lives for the call.
        let shadow_brush = unsafe { target.CreateSolidColorBrush(&shadow_color, None) }?;
        // SAFETY: draws subtle downward drop shadow matching ShadowText.
        unsafe {
            target.DrawTextLayout(
                Vector2 {
                    x: left,
                    y: top + 1.0,
                },
                layout,
                &shadow_brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }

    let fill_color = color.to_d2d();
    // SAFETY: `fill_color` lives for the call.
    let fill_brush = unsafe { target.CreateSolidColorBrush(&fill_color, None) }?;
    // SAFETY: `layout` and `fill_brush` are live on this UI thread.
    unsafe {
        target.DrawTextLayout(
            Vector2 { x: left, y: top },
            layout,
            &fill_brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );
    }
    Ok(())
}

/// Draws plain or shadowed DirectWrite text inside `(left, top, width, height)`
/// with optional word wrapping, uniform line height, and character-ellipsis trimming.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text_in_rect(
    dwrite: &IDWriteFactory,
    target: &ID2D1DCRenderTarget,
    text: &str,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    style: &TextStyle,
) -> Result<()> {
    if text.is_empty() || width <= 0.0 || height <= 0.0 || style.color.a <= 0.0 {
        return Ok(());
    }
    let layout = build_dwrite_layout(dwrite, text, width, height, style)?;
    draw_existing_layout(
        target,
        &layout,
        left,
        top,
        style.color,
        style.shadow_opacity,
    )
}

/// Creates a single-line, character-ellipsis-trimmed text layout sized to
/// `(max_width, max_height)` DIPs.
pub(crate) fn create_single_line_layout(
    dwrite: &IDWriteFactory,
    text: &str,
    font_size: f32,
    max_width: f32,
    max_height: f32,
) -> Result<(IDWriteTextLayout, DWRITE_TEXT_METRICS)> {
    let family = body_font_family(dwrite);
    // SAFETY: static wide strings; None selects the system font collection.
    let format: IDWriteTextFormat = unsafe {
        dwrite.CreateTextFormat(
            family,
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            font_size.max(1.0),
            w!(""),
        )
    }?;
    // SAFETY: configuring single-line leading layout with character ellipsis.
    unsafe {
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
        let ellipsis = dwrite.CreateEllipsisTrimmingSign(&format)?;
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        format.SetTrimming(&trimming, &ellipsis)?;
    }

    let utf16: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: `utf16` lives for the call; DirectWrite copies the string.
    let layout = unsafe {
        dwrite.CreateTextLayout(&utf16, &format, max_width.max(1.0), max_height.max(1.0))
    }?;
    let mut metrics = DWRITE_TEXT_METRICS::default();
    // SAFETY: `metrics` is a valid out pointer.
    unsafe { layout.GetMetrics(&mut metrics) }?;
    Ok((layout, metrics))
}

struct OutlineRun {
    geometry: ID2D1PathGeometry,
    baseline_x: f32,
    baseline_y: f32,
}

struct OutlineCollector<'a> {
    factory: &'a ID2D1Factory,
    renderer: &'a IDWriteTextRenderer,
    pixels_per_dip: f32,
    runs: Vec<OutlineRun>,
}

/// Stateless `IDWriteTextRenderer` that captures every glyph run's vector
/// outline (including trimmed ellipsis inline objects) into `OutlineCollector`.
#[implement(IDWriteTextRenderer)]
struct GlyphOutlineRenderer;

impl IDWritePixelSnapping_Impl for GlyphOutlineRenderer_Impl {
    fn IsPixelSnappingDisabled(&self, _clientdrawingcontext: *const c_void) -> Result<BOOL> {
        Ok(BOOL::from(false))
    }

    fn GetCurrentTransform(
        &self,
        _clientdrawingcontext: *const c_void,
        transform: *mut DWRITE_MATRIX,
    ) -> Result<()> {
        if !transform.is_null() {
            // SAFETY: DirectWrite provides a valid writable `DWRITE_MATRIX`.
            unsafe {
                *transform = DWRITE_MATRIX {
                    m11: 1.0,
                    m12: 0.0,
                    m21: 0.0,
                    m22: 1.0,
                    dx: 0.0,
                    dy: 0.0,
                };
            }
        }
        Ok(())
    }

    fn GetPixelsPerDip(&self, clientdrawingcontext: *const c_void) -> Result<f32> {
        if clientdrawingcontext.is_null() {
            return Ok(1.0);
        }
        // SAFETY: `clientdrawingcontext` is our stack-pinned `OutlineCollector`.
        let collector = unsafe { &*(clientdrawingcontext as *const OutlineCollector<'_>) };
        Ok(collector.pixels_per_dip)
    }
}

impl IDWriteTextRenderer_Impl for GlyphOutlineRenderer_Impl {
    fn DrawGlyphRun(
        &self,
        clientdrawingcontext: *const c_void,
        baselineoriginx: f32,
        baselineoriginy: f32,
        _measuringmode: DWRITE_MEASURING_MODE,
        glyphrun: *const DWRITE_GLYPH_RUN,
        _glyphrundescription: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _clientdrawingeffect: Ref<IUnknown>,
    ) -> Result<()> {
        if clientdrawingcontext.is_null() || glyphrun.is_null() {
            return Ok(());
        }
        // SAFETY: `clientdrawingcontext` is our mutable `OutlineCollector`
        // passed exclusively into this synchronous `IDWriteTextLayout::Draw`
        // call, and `glyphrun` is supplied by DirectWrite for this callback.
        let collector = unsafe { &mut *(clientdrawingcontext as *mut OutlineCollector<'_>) };
        // SAFETY: `glyphrun` is non-null and valid for the duration of the callback.
        let run = unsafe { &*glyphrun };
        if run.glyphCount == 0 {
            return Ok(());
        }
        let Some(font_face) = run.fontFace.as_ref() else {
            return Ok(());
        };

        // SAFETY: `factory` is a live single-threaded Direct2D factory.
        let geometry = unsafe { collector.factory.CreatePathGeometry() }?;
        // SAFETY: opens the fresh path geometry for DirectWrite to populate.
        let sink = unsafe { geometry.Open() }?;
        let simplified: ID2D1SimplifiedGeometrySink = sink.cast()?;
        // SAFETY: all glyph arrays in `run` have length `run.glyphCount`.
        unsafe {
            font_face.GetGlyphRunOutline(
                run.fontEmSize,
                run.glyphIndices,
                (!run.glyphAdvances.is_null()).then_some(run.glyphAdvances),
                (!run.glyphOffsets.is_null()).then_some(run.glyphOffsets),
                run.glyphCount,
                run.isSideways.as_bool(),
                (run.bidiLevel & 1) != 0,
                &simplified,
            )?;
            sink.Close()?;
        }
        collector.runs.push(OutlineRun {
            geometry,
            baseline_x: baselineoriginx,
            baseline_y: baselineoriginy,
        });
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _clientdrawingcontext: *const c_void,
        _baselineoriginx: f32,
        _baselineoriginy: f32,
        _underline: *const DWRITE_UNDERLINE,
        _clientdrawingeffect: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _clientdrawingcontext: *const c_void,
        _baselineoriginx: f32,
        _baselineoriginy: f32,
        _strikethrough: *const DWRITE_STRIKETHROUGH,
        _clientdrawingeffect: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        clientdrawingcontext: *const c_void,
        originx: f32,
        originy: f32,
        inlineobject: Ref<IDWriteInlineObject>,
        issideways: BOOL,
        isrighttoleft: BOOL,
        clientdrawingeffect: Ref<IUnknown>,
    ) -> Result<()> {
        if clientdrawingcontext.is_null() {
            return Ok(());
        }
        let Some(object) = inlineobject.as_ref() else {
            return Ok(());
        };
        // SAFETY: `clientdrawingcontext` is our live `OutlineCollector`, whose
        // `renderer` forwards the inline object (such as the ellipsis sign)
        // back to `DrawGlyphRun`.
        let renderer = unsafe { (*(clientdrawingcontext as *const OutlineCollector<'_>)).renderer };
        // SAFETY: forwards the ellipsis or inline object draw on the same thread.
        unsafe {
            object.Draw(
                Some(clientdrawingcontext),
                renderer,
                originx,
                originy,
                issideways.as_bool(),
                isrighttoleft.as_bool(),
                clientdrawingeffect.as_ref(),
            )
        }
    }
}

/// Draws single-line outlined text centred horizontally inside a box of width
/// `box_width` starting at `(box_left, top)` with height `max_height`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_outlined_centered(
    factory: &ID2D1Factory,
    dwrite: &IDWriteFactory,
    target: &ID2D1DCRenderTarget,
    dpi: u32,
    text: &str,
    box_left: f32,
    top: f32,
    box_width: f32,
    max_height: f32,
    style: &OutlinedTextStyle,
) -> Result<()> {
    if text.is_empty() || box_width <= 0.0 || max_height <= 0.0 {
        return Ok(());
    }

    let pad = (style.stroke_thickness.max(0.0)) / 2.0;
    let text_limit = (box_width - 2.0 * pad).max(1.0);
    let (layout, metrics) =
        create_single_line_layout(dwrite, text, style.font_size, text_limit, max_height)?;

    let text_width = metrics.widthIncludingTrailingWhitespace.min(text_limit);
    let total_width = text_width + 2.0 * pad;
    let origin_x = box_left + ((box_width - total_width) / 2.0).max(0.0) + pad;
    let origin_y = top;

    let renderer: IDWriteTextRenderer = GlyphOutlineRenderer.into();
    let mut collector = OutlineCollector {
        factory,
        renderer: &renderer,
        pixels_per_dip: dpi.max(1) as f32 / 96.0,
        runs: Vec::new(),
    };
    // SAFETY: `collector` lives on the stack for the synchronous `Draw` call.
    unsafe {
        layout.Draw(
            Some(&mut collector as *mut OutlineCollector<'_> as *const c_void),
            &renderer,
            origin_x,
            origin_y,
        )?;
    }

    let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        dashStyle: D2D1_DASH_STYLE_SOLID,
        dashOffset: 0.0,
    };
    // SAFETY: `stroke_props` lives for the call; no dashes.
    let round_stroke = unsafe { factory.CreateStrokeStyle(&stroke_props, None) }?;

    let mut saved_transform = Transform2D::IDENTITY.to_d2d();
    // SAFETY: `saved_transform` is a valid out pointer.
    unsafe { target.GetTransform(&mut saved_transform) };

    // 1. Soft drop shadow behind the outline, matching FolderTile's LabelShadow.
    if style.shadow_opacity > 0.0 && style.shadow_color.a > 0.0 {
        let base_stroke = style.stroke_thickness.max(1.0);
        let blur = style.shadow_blur.max(0.0);
        let passes = [
            (base_stroke + blur * 0.9, style.shadow_opacity * 0.35),
            (base_stroke + blur * 0.4, style.shadow_opacity * 0.55),
        ];
        for (width, alpha) in passes {
            let color = style.shadow_color.with_alpha(style.shadow_color.a * alpha);
            let d2d_color = color.to_d2d();
            // SAFETY: `d2d_color` lives for the call.
            let brush = unsafe { target.CreateSolidColorBrush(&d2d_color, None) }?;
            for run in &collector.runs {
                let xform =
                    Transform2D::translate(run.baseline_x, run.baseline_y + style.shadow_offset_y)
                        .to_d2d();
                let combined = multiply_d2d(xform, saved_transform);
                // SAFETY: draws each collected glyph outline run with round join.
                unsafe {
                    target.SetTransform(&combined);
                    target.DrawGeometry(&run.geometry, &brush, width, &round_stroke);
                }
            }
        }
    }

    // 2. Crisp outline around every letter, matching OutlinedText.OnRender.
    if style.stroke_thickness > 0.0 && style.stroke.a > 0.0 {
        let d2d_color = style.stroke.to_d2d();
        // SAFETY: `d2d_color` lives for the call.
        let brush = unsafe { target.CreateSolidColorBrush(&d2d_color, None) }?;
        for run in &collector.runs {
            let xform = Transform2D::translate(run.baseline_x, run.baseline_y).to_d2d();
            let combined = multiply_d2d(xform, saved_transform);
            // SAFETY: draws each collected glyph outline run with round join.
            unsafe {
                target.SetTransform(&combined);
                target.DrawGeometry(&run.geometry, &brush, style.stroke_thickness, &round_stroke);
            }
        }
    }

    // Restore original transform before drawing crisp DirectWrite text fill.
    // SAFETY: restores the transform saved before the outline loop.
    unsafe { target.SetTransform(&saved_transform) };

    // 3. Real DirectWrite text fill on top keeps glyphs crisp, as in C#.
    if style.fill.a > 0.0 {
        let d2d_color = style.fill.to_d2d();
        // SAFETY: `d2d_color` lives for the call.
        let brush = unsafe { target.CreateSolidColorBrush(&d2d_color, None) }?;
        // SAFETY: `layout` and `brush` are live on this UI thread.
        unsafe {
            target.DrawTextLayout(
                Vector2 {
                    x: origin_x,
                    y: origin_y,
                },
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }

    Ok(())
}

fn multiply_d2d(
    a: windows::Foundation::Numerics::Matrix3x2,
    b: windows::Foundation::Numerics::Matrix3x2,
) -> windows::Foundation::Numerics::Matrix3x2 {
    windows::Foundation::Numerics::Matrix3x2 {
        m11: a.m11 * b.m11 + a.m12 * b.m21,
        m12: a.m11 * b.m12 + a.m12 * b.m22,
        m21: a.m21 * b.m11 + a.m22 * b.m21,
        m22: a.m21 * b.m12 + a.m22 * b.m22,
        m31: a.m31 * b.m11 + a.m32 * b.m21 + b.m31,
        m32: a.m31 * b.m12 + a.m32 * b.m22 + b.m32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::{Canvas, Rect};
    use crate::window::{LayeredWindow, WindowHandler, WindowOptions};

    #[test]
    fn desktop_light_style_matches_folder_tile_update_label() {
        let dark_bg = OutlinedTextStyle::desktop_light(12.0, 0.65, 4.0);
        assert_eq!(dark_bg.fill, Color::WHITE);
        assert_eq!(dark_bg.stroke, Color::from_rgba8(0x24, 0x29, 0x34, 0xE0));
        assert!((dark_bg.stroke_thickness - 1.6).abs() < 1e-6);
        assert!((dark_bg.shadow_opacity - 0.26).abs() < 1e-6);
        assert!((dark_bg.shadow_blur - 4.0).abs() < 1e-6);
        assert!((dark_bg.shadow_offset_y - 1.0).abs() < 1e-6);

        let bright_bg = OutlinedTextStyle::desktop_light(12.0, 0.95, 2.5);
        assert!((bright_bg.stroke_thickness - 2.2).abs() < 1e-6);
        assert!((bright_bg.shadow_opacity - 0.38).abs() < 1e-6);
    }

    #[test]
    fn single_line_layout_measures_and_trims_to_one_line() {
        let dwrite = create_dwrite_factory().unwrap();
        let (_, short_metrics) =
            create_single_line_layout(&dwrite, "Work", 12.0, 72.0, 17.0).unwrap();
        assert_eq!(short_metrics.lineCount, 1);
        assert!(short_metrics.width > 10.0 && short_metrics.width < 72.0);
        assert!(short_metrics.height > 8.0);

        let (_, long_metrics) = create_single_line_layout(
            &dwrite,
            "A Very Long Desktop Folder Name That Must Ellipsize",
            12.0,
            60.0,
            17.0,
        )
        .unwrap();
        assert_eq!(long_metrics.lineCount, 1);
        assert!(long_metrics.width <= 61.0);
    }

    struct LabelPainter {
        text: &'static str,
        style: OutlinedTextStyle,
    }

    impl WindowHandler for LabelPainter {
        fn paint(&mut self, canvas: &mut Canvas<'_>) {
            let (width, height) = canvas.size_dips();
            canvas.draw_outlined_text(
                self.text,
                Rect::from_xywh(0.0, 4.0, width, height - 4.0),
                &self.style,
            );
        }
    }

    #[test]
    fn outlined_text_draws_bright_letters_with_dark_outline_and_transparent_margin() {
        let style = OutlinedTextStyle::desktop_light(12.0, 0.65, 4.0);
        let window = LayeredWindow::new(
            WindowOptions::new("outlined-text-test", 20_000, 20_000, 80.0, 28.0),
            LabelPainter {
                text: "Work",
                style,
            },
        )
        .unwrap();

        let (w, h) = window.size_pixels();
        assert_eq!(
            window.alpha_at(0, 0),
            Some(0),
            "top-left margin stays clear"
        );
        assert_eq!(
            window.alpha_at(w - 1, h - 1),
            Some(0),
            "bottom-right margin stays clear"
        );

        let mut bright_white = 0usize;
        let mut dark_outline = 0usize;
        for y in 0..h {
            for x in 0..w {
                let [b, g, r, a] = window.pixel_bgra(x, y).unwrap();
                if a > 200 && r > 200 && g > 200 && b > 200 {
                    bright_white += 1;
                } else if a > 60 && r < 90 && g < 90 && b < 110 {
                    dark_outline += 1;
                }
            }
        }
        assert!(
            bright_white > 10,
            "expected white letter pixels, got {bright_white}"
        );
        assert!(
            dark_outline > 10,
            "expected dark outline/shadow pixels, got {dark_outline}"
        );
    }

    #[test]
    fn text_layout_wraps_measures_and_hit_tests_ascii_and_emoji() {
        let wrap_style = TextStyle::body(13.0, Color::WHITE).with_wrap(true);
        let wrapped = TextLayout::new(
            "GlassFolders keeps your desktop tidy across monitors.",
            90.0,
            200.0,
            &wrap_style,
        )
        .unwrap();
        let m = wrapped.measure();
        assert!(
            m.line_count >= 2,
            "expected wrapping, got {} lines",
            m.line_count
        );
        assert!(m.width <= 92.0);
        assert!(m.height > 24.0);

        // Single-line input with a surrogate-pair emoji (4 UTF-8 bytes, 2 UTF-16 code units).
        let input_style = TextStyle::body(13.0, Color::WHITE).with_ellipsis(false);
        let text = "Hi😀!";
        let layout = TextLayout::new(text, 400.0, 40.0, &input_style).unwrap();
        let c0 = layout.caret_rect(0);
        let c_hi = layout.caret_rect(2);
        let c_after_emoji = layout.caret_rect(2 + '😀'.len_utf8());
        let c_end = layout.caret_rect(text.len());
        assert!(c0.x < c_hi.x && c_hi.x < c_after_emoji.x && c_after_emoji.x < c_end.x);
        assert!(c0.height > 10.0);

        // Hit-testing before start and past end clamps to valid char boundaries.
        let hit_start = layout.hit_test_point(-5.0, 5.0);
        assert_eq!(hit_start.byte_index, 0);
        let hit_end = layout.hit_test_point(c_end.x + 50.0, 5.0);
        assert_eq!(hit_end.byte_index, text.len());

        // Hit-testing the middle of the emoji lands on a char boundary.
        let hit_mid = layout.hit_test_point((c_hi.x + c_after_emoji.x) * 0.5, 5.0);
        assert!(text.is_char_boundary(hit_mid.byte_index));

        // Selection rects cover the emoji cleanly regardless of argument order.
        let sel_fwd = layout.selection_rects(2, 2 + '😀'.len_utf8());
        let sel_rev = layout.selection_rects(2 + '😀'.len_utf8(), 2);
        assert_eq!(sel_fwd.len(), 1);
        assert_eq!(sel_fwd, sel_rev);
        assert!(sel_fwd[0].width() > 4.0);
        assert!(layout.selection_rects(2, 2).is_empty());
    }

    #[test]
    fn outlined_text_from_label_style_supports_light_and_dark_ink() {
        let dark_style =
            OutlinedTextStyle::from_label_style(12.0, gf_core::glass::LabelContrast::on_plate(0.8));
        assert_eq!(dark_style, OutlinedTextStyle::desktop_dark(12.0));

        let mut surface = crate::graphics::OffscreenSurface::new(96, 32).unwrap();
        surface
            .paint(96, |canvas| {
                canvas.draw_outlined_text(
                    "Work",
                    Rect::from_xywh(0.0, 4.0, 96.0, 24.0),
                    &dark_style,
                );
            })
            .unwrap();
        let dark_ink = surface
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 200 && px[0] < 80 && px[1] < 80 && px[2] < 80)
            .count();
        let light_halo = surface
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| {
                px[3] >= 40
                    && px[0] >= px[3].saturating_sub(15)
                    && px[1] >= px[3].saturating_sub(15)
                    && px[2] >= px[3].saturating_sub(15)
            })
            .count();
        assert!(dark_ink > 10, "expected dark letter pixels, got {dark_ink}");
        assert!(
            light_halo > 10,
            "expected white halo pixels, got {light_halo}"
        );
    }
}
