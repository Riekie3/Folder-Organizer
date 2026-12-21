//! Desktop folder art (`FolderIconView`) and folder tile (`FolderTile`).
//!
//! Ports `UI/FolderIconView.cs` (Solid style, Glass style, and WIC-decoded
//! custom folder pictures) and `Poc/FolderTile.xaml(.cs)` (all 3 sizes,
//! frosted wallpaper hover/open/drag-over plate with dual cyan/blue glow,
//! `LabelContrast` switching on plate vs wallpaper, item count badge, and
//! hover plate fade animation).

use std::path::Path;

use gf_core::glass::LabelContrast;
use gf_core::layout::FolderTileMetrics;
use gf_core::model::{AnimationCategory, AnimationSettings, FolderDef, FolderPalette, FolderStyle};
use gf_ui::anim::{ANIM_TICK_MS, ANIM_TIMER_ID, AnimationService, Animator};
use gf_ui::geometry::{PathData, folder_glyphs};
use gf_ui::graphics::{Brush, Canvas, Color, GradientStop, Rect, Transform2D};
use gf_ui::text::{OutlinedTextStyle, TextAlign, TextStyle, measure_text};
use gf_ui::theme::ThemeColors;
use gf_ui::tooltip::HoverTip;
use gf_ui::window::{CursorKind, MouseButton, WindowContext, WindowHandler};
use gf_win::wic::{self, DecodedImage};

use crate::wallpaper::{TileBackdrop, TilePlateBackdrop};

/// Design-space dimensions of `FolderIconView` (`64 x 54`).
pub const ICON_DESIGN_WIDTH: f32 = 64.0;
pub const ICON_DESIGN_HEIGHT: f32 = 54.0;

/// Fallback desktop icon grid cell size in DIPs from `PocController.cs`
/// (`FallbackCellWidth = 76`, `FallbackCellHeight = 98`).
pub const FALLBACK_CELL_WIDTH_DIP: f64 = 76.0;
pub const FALLBACK_CELL_HEIGHT_DIP: f64 = 98.0;

/// Hover plate target opacity from `FolderTile.xaml.cs` (`HoverPlateOpacity = 0.7`).
pub const HOVER_PLATE_OPACITY: f32 = 0.7;

/// Maximum decode width for a custom folder picture (`FolderIconView.cs:156`).
const CUSTOM_PICTURE_DECODE_WIDTH: u32 = 192;

/// Animation track key for the frosted hover/open plate fade.
const PLATE_TRACK_KEY: u64 = 1;
/// Animation track key for press / drag-lift box scale (`0.96` / `1.06` / `1.0`).
const SCALE_TRACK_KEY: u64 = 2;
/// Physical screen pixel movement before a mouse press becomes a tile drag
/// (`FolderTile.DragThreshold = 4`).
const DRAG_THRESHOLD_PX: i32 = 4;

type DragCallback = Box<dyn FnMut(i32, i32)>;
type ContextMenuCallback = Box<dyn FnMut(i32, i32)>;

/// Solid folder back shape with tab, verbatim from `UI/FolderIconView.cs`.
const SOLID_BACK_PATH: &str =
    "M0,6 A6,6 0 0 1 6,0 L21,0 A5,5 0 0 1 24.6,1.5 L29,6 L58,6 A6,6 0 0 1 64,12 L64,30 L0,30 Z";
/// Solid folder front face, verbatim from `UI/FolderIconView.cs`.
const SOLID_FRONT_PATH: &str =
    "M0,14 A6,6 0 0 1 6,8 L58,8 A6,6 0 0 1 64,14 L64,47 A7,7 0 0 1 57,54 L7,54 A7,7 0 0 1 0,47 Z";

/// Glass folder back shape with tab, verbatim from `UI/FolderIconView.cs`.
const GLASS_BACK_PATH: &str = "M0,6 A4.2,4.2 0 0 1 4.2,1.8 L21,1.8 A2.5,2.5 0 0 1 23.3,3.3 L25.3,7.4 A2.5,2.5 0 0 0 27.5,8.2 L50.6,8.2 A4.2,4.2 0 0 1 54.8,12.4 L54.8,44.5 A4.2,4.2 0 0 1 50.6,48.7 L4.2,48.7 A4.2,4.2 0 0 1 0,44.5 Z";
/// Glass folder right-leaning frosted front flap, verbatim from `UI/FolderIconView.cs`.
const GLASS_FRONT_PATH: &str = "M17.1,15 L61,15 A3,3 0 0 1 63.9,18.6 L58.3,49.2 A3.6,3.6 0 0 1 54.8,52.2 L8.9,52.2 A2.8,2.8 0 0 1 6.2,48.8 L13.2,18.2 A4,4 0 0 1 17.1,15 Z";

/// Drawn folder icon in the 64 × 54 design space (`UI/FolderIconView.cs`), or
/// a user-chosen picture decoded with WIC.
#[derive(Clone, Debug)]
pub struct FolderIconView {
    solid_back: PathData,
    solid_front: PathData,
    glass_back: PathData,
    glass_front: PathData,
    glyph: Option<PathData>,
    front_color: Color,
    back_color: Color,
    style: FolderStyle,
    picture: Option<DecodedImage>,
}

impl FolderIconView {
    /// Builds the vector paths, style, colours, and optional custom picture for `folder`.
    pub fn from_folder(folder: &FolderDef) -> Self {
        let default_front = Color::from_hex(FolderPalette::DEFAULT.front)
            .expect("FolderPalette::DEFAULT.front is a valid hex colour");
        let default_back = Color::from_hex(FolderPalette::DEFAULT.back)
            .expect("FolderPalette::DEFAULT.back is a valid hex colour");
        let front_color = Color::from_hex(&folder.color_a).unwrap_or(default_front);
        let back_color = Color::from_hex(&folder.color_b).unwrap_or(default_back);

        // C# FolderIconView.Show: "Folder" draws no centre glyph.
        let glyph = if folder.glyph == "Folder" {
            None
        } else {
            folder_glyphs::by_name(&folder.glyph).and_then(|src| PathData::parse(src).ok())
        };

        let picture = try_load_custom_picture(folder.custom_icon_path.as_deref());

        Self {
            solid_back: PathData::parse(SOLID_BACK_PATH)
                .expect("SOLID_BACK_PATH is a valid constant WPF path"),
            solid_front: PathData::parse(SOLID_FRONT_PATH)
                .expect("SOLID_FRONT_PATH is a valid constant WPF path"),
            glass_back: PathData::parse(GLASS_BACK_PATH)
                .expect("GLASS_BACK_PATH is a valid constant WPF path"),
            glass_front: PathData::parse(GLASS_FRONT_PATH)
                .expect("GLASS_FRONT_PATH is a valid constant WPF path"),
            glyph,
            front_color,
            back_color,
            style: folder.style,
            picture,
        }
    }

    /// True when a custom user picture was decoded and replaces the vector art.
    #[allow(dead_code)] // Used by tests and future editor previews.
    pub fn has_custom_picture(&self) -> bool {
        self.picture.is_some()
    }

    /// Paints the folder icon (or custom picture) uniformly scaled and centred
    /// inside `bounds`.
    pub fn paint(&self, canvas: &mut Canvas<'_>, bounds: Rect) {
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return;
        }
        if let Some(pic) = &self.picture
            && pic.width > 0
            && pic.height > 0
        {
            let scale =
                (bounds.width() / pic.width as f32).min(bounds.height() / pic.height as f32);
            let drawn_w = pic.width as f32 * scale;
            let drawn_h = pic.height as f32 * scale;
            let dst = Rect::from_xywh(
                bounds.left + (bounds.width() - drawn_w) / 2.0,
                bounds.top + (bounds.height() - drawn_h) / 2.0,
                drawn_w,
                drawn_h,
            );
            canvas.draw_bgra_bitmap(
                &pic.pixels,
                pic.width,
                pic.height,
                pic.width * 4,
                dst,
                None,
                1.0,
            );
            return;
        }

        let scale = (bounds.width() / ICON_DESIGN_WIDTH).min(bounds.height() / ICON_DESIGN_HEIGHT);
        let drawn_w = ICON_DESIGN_WIDTH * scale;
        let drawn_h = ICON_DESIGN_HEIGHT * scale;
        let offset_x = bounds.left + (bounds.width() - drawn_w) / 2.0;
        let offset_y = bounds.top + (bounds.height() - drawn_h) / 2.0;

        let to_bounds =
            Transform2D::scale(scale, scale).then(Transform2D::translate(offset_x, offset_y));
        canvas.with_transform(to_bounds, |c| {
            if self.style == FolderStyle::Glass {
                self.paint_glass_design_space(c);
            } else {
                self.paint_solid_design_space(c);
            }
        });
    }

    fn paint_solid_design_space(&self, canvas: &mut Canvas<'_>) {
        // Back: LinearGradientBrush(Mix(back, front, 0.22), back, 90) across SolidBack's Y [0..30].
        let back_stops = [
            GradientStop::new(0.0, Color::mix_rgb(self.back_color, self.front_color, 0.22)),
            GradientStop::new(1.0, self.back_color),
        ];
        canvas.fill_path(
            &self.solid_back,
            &Brush::LinearGradient {
                start: (0.0, 0.0),
                end: (0.0, 30.0),
                stops: &back_stops,
            },
        );

        // Front: LinearGradientBrush(Mix(front, White, 0.1), Mix(front, back, 0.06), 90)
        // across SolidFront's Y [8..54].
        let front_stops = [
            GradientStop::new(0.0, Color::mix_rgb(self.front_color, Color::WHITE, 0.1)),
            GradientStop::new(1.0, Color::mix_rgb(self.front_color, self.back_color, 0.06)),
        ];
        canvas.fill_path(
            &self.solid_front,
            &Brush::LinearGradient {
                start: (0.0, 8.0),
                end: (0.0, 54.0),
                stops: &front_stops,
            },
        );

        if let Some(glyph) = &self.glyph {
            // Soft drop shadow matching DropShadowEffect { BlurRadius = 5, ShadowDepth = 1.5,
            // Direction = 270 (+Y), Opacity = 0.3, Color = Mix(back, Black, 0.45) }.
            let shadow_base = Color::mix_rgb(self.back_color, Color::BLACK, 0.45);
            canvas.with_transform(Transform2D::translate(0.0, 1.5), |c| {
                let outer = shadow_base.with_alpha(0.3 * 0.22);
                c.stroke_path(glyph, &Brush::Solid(outer), 3.2, true);
                c.fill_path(glyph, &Brush::Solid(outer));

                let mid = shadow_base.with_alpha(0.3 * 0.33);
                c.stroke_path(glyph, &Brush::Solid(mid), 1.6, true);
                c.fill_path(glyph, &Brush::Solid(mid));

                let core = shadow_base.with_alpha(0.3 * 0.45);
                c.fill_path(glyph, &Brush::Solid(core));
            });

            canvas.fill_path(glyph, &Brush::Solid(Color::WHITE));
        }
    }

    /// Ports `FolderIconView.DrawGlass`: diagonal glowing coloured back +
    /// right-leaning frosted white front flap + smaller deep-tinted glyph.
    fn paint_glass_design_space(&self, canvas: &mut Canvas<'_>) {
        // Soft coloured glow around GlassBack (`BlurRadius = 14, Opacity = 0.65, Color = back`).
        for (stroke_w, alpha_factor) in [(11.0f32, 0.06f32), (6.5, 0.10), (3.2, 0.16)] {
            let glow = self.back_color.with_alpha(0.65 * alpha_factor);
            canvas.stroke_path(&self.glass_back, &Brush::Solid(glow), stroke_w, true);
        }

        // Back: diagonal gradient from (0, 1) -> (1, 0) (bottom-left front to top-right back).
        let back_stops = [
            GradientStop::new(0.0, self.front_color),
            GradientStop::new(1.0, self.back_color),
        ];
        canvas.fill_path(
            &self.glass_back,
            &Brush::LinearGradient {
                start: (0.0, 48.7),
                end: (54.8, 1.8),
                stops: &back_stops,
            },
        );

        // Front flap: horizontal frosted gradient brightest along its right edge.
        let front_stops = [
            GradientStop::new(
                0.0,
                Color::mix_rgb(self.front_color, Color::WHITE, 0.35).with_alpha8(0xA6),
            ),
            GradientStop::new(
                0.72,
                Color::mix_rgb(self.back_color, Color::WHITE, 0.45).with_alpha8(0xA0),
            ),
            GradientStop::new(1.0, Color::from_rgba8(0xF2, 0xF3, 0xFF, 0xF0)),
        ];
        canvas.fill_path(
            &self.glass_front,
            &Brush::LinearGradient {
                start: (6.2, 33.6),
                end: (63.9, 33.6),
                stops: &front_stops,
            },
        );

        // GlassRim: vertical white gradient (#F0FFFFFF -> #70FFFFFF), thickness 0.7.
        let rim_stops = [
            GradientStop::new(0.0, Color::from_rgba8(255, 255, 255, 0xF0)),
            GradientStop::new(1.0, Color::from_rgba8(255, 255, 255, 0x70)),
        ];
        canvas.stroke_path(
            &self.glass_front,
            &Brush::LinearGradient {
                start: (0.0, 15.0),
                end: (0.0, 52.2),
                stops: &rim_stops,
            },
            0.7,
            true,
        );

        // Smaller deep-tinted glyph centred on the frosted flap:
        // ScaleTransform(0.8, 0.8, 32, 34) then TranslateTransform(3, 0).
        if let Some(glyph) = &self.glyph {
            let on_flap = Transform2D::translate(-32.0, -34.0)
                .then(Transform2D::scale(0.8, 0.8))
                .then(Transform2D::translate(35.0, 34.0));
            let tint = Color::mix_rgb(self.back_color, Color::BLACK, 0.1).with_alpha(0.85);
            canvas.with_transform(on_flap, |c| {
                c.fill_path(glyph, &Brush::Solid(tint));
            });
        }
    }
}

fn try_load_custom_picture(path: Option<&str>) -> Option<DecodedImage> {
    let raw = path?.trim();
    if raw.is_empty() {
        return None;
    }
    let file = Path::new(raw);
    if !file.is_file() {
        return None;
    }
    wic::decode_image_pbgra(file, Some(CUSTOM_PICTURE_DECODE_WIDTH)).ok()
}

/// Precomputed layout rectangles for a folder tile in window DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileLayoutRects {
    pub plate_rect: Rect,
    pub box_rect: Rect,
    pub icon_rect: Rect,
    pub label_rect: Rect,
}

impl TileLayoutRects {
    /// Computes the centred `Plate`, `Box`, `Art` and `Label` rectangles inside
    /// a `metrics.window_width() x metrics.window_height()` window, matching
    /// `Poc/FolderTile.xaml` and `FolderTile.Apply`.
    pub fn from_metrics(metrics: &FolderTileMetrics) -> Self {
        let win_w = metrics.window_width() as f32;
        let win_h = metrics.window_height() as f32;
        let plate_w = metrics.plate_width as f32;
        let plate_h = metrics.plate_height as f32;
        let box_w = metrics.box_width as f32;
        let box_h = metrics.box_height as f32;
        let icon_w = metrics.icon_width as f32;
        let icon_h = metrics.icon_height as f32;
        let label_h = metrics.label_line_height as f32;

        let plate_left = (win_w - plate_w) / 2.0;
        let plate_top = (win_h - plate_h) / 2.0;

        let box_left = (win_w - box_w) / 2.0;
        let box_top = (win_h - box_h) / 2.0;

        let icon_left = box_left + (box_w - icon_w) / 2.0;
        let icon_top = box_top + FolderTileMetrics::BOX_TOP_PADDING as f32;
        let label_top = icon_top + icon_h + FolderTileMetrics::ICON_LABEL_GAP as f32;

        Self {
            plate_rect: Rect::from_xywh(plate_left, plate_top, plate_w, plate_h),
            box_rect: Rect::from_xywh(box_left, box_top, box_w, box_h),
            icon_rect: Rect::from_xywh(icon_left, icon_top, icon_w, icon_h),
            label_rect: Rect::from_xywh(box_left, label_top, box_w, label_h),
        }
    }
}

/// Desktop folder tile handler (`Poc/FolderTile.xaml(.cs)`).
///
/// Draws the frosted hover/open/drag-over plate with cyan/blue halo glow,
/// the `#01000000` mouse-target box, the folder art (Solid, Glass, or custom
/// picture), the optional item-count pill badge, and the outlined label with
/// wallpaper/plate-aware contrast from `LabelContrast`.
pub struct FolderTile {
    name: String,
    metrics: FolderTileMetrics,
    icon: FolderIconView,
    item_count: usize,
    show_item_count: bool,
    plate_backdrop: Option<TilePlateBackdrop>,
    luminance: f64,
    label_style: OutlinedTextStyle,
    is_hovered: bool,
    is_open: bool,
    is_drag_over: bool,
    is_lifted: bool,
    plate_opacity: f32,
    box_scale: f32,
    animator: Animator,
    animations: AnimationService,
    pressed: bool,
    dragging: bool,
    press_cursor: (i32, i32),
    press_origin: (i32, i32),
    on_click: Option<Box<dyn FnMut()>>,
    on_drag_move: Option<DragCallback>,
    on_drag_end: Option<DragCallback>,
    on_context_menu: Option<ContextMenuCallback>,
    on_lost: Option<Box<dyn FnMut()>>,
    /// Shows the folder's name, which the label may cut short.
    tip: HoverTip,
    theme: ThemeColors,
}

impl Drop for FolderTile {
    /// The tile lives in its window, so this also runs when something other
    /// than the app destroys that window (`DesktopSurface.Lost`).
    fn drop(&mut self) {
        if let Some(on_lost) = self.on_lost.as_mut() {
            on_lost();
        }
    }
}

impl FolderTile {
    /// Creates a tile for `folder` using `metrics` (item count badge hidden by
    /// default unless enabled via [`FolderTile::with_show_item_count`] or
    /// [`FolderTile::apply`]).
    pub fn new(folder: &FolderDef, metrics: FolderTileMetrics) -> Self {
        let mut tile = Self {
            name: folder.name.clone(),
            metrics,
            icon: FolderIconView::from_folder(folder),
            item_count: folder.items.len(),
            show_item_count: false,
            plate_backdrop: None,
            luminance: 0.0,
            label_style: OutlinedTextStyle::from_label_style(
                metrics.label_font_size as f32,
                LabelContrast::on_wallpaper(0.0),
            ),
            is_hovered: false,
            is_open: false,
            is_drag_over: false,
            is_lifted: false,
            plate_opacity: 0.0,
            box_scale: 1.0,
            animator: Animator::new(),
            animations: AnimationService::new(),
            pressed: false,
            dragging: false,
            press_cursor: (0, 0),
            press_origin: (0, 0),
            on_click: None,
            on_drag_move: None,
            on_drag_end: None,
            on_context_menu: None,
            on_lost: None,
            tip: HoverTip::default(),
            theme: ThemeColors::DARK,
        };
        tile.update_label();
        tile
    }

    /// Configures whether the item-count pill badge is shown (`AppSettings::show_item_count`).
    pub fn with_show_item_count(mut self, show: bool) -> Self {
        self.show_item_count = show;
        self
    }

    /// Configures animation settings (`AppSettings::animation`).
    pub fn with_animations(mut self, settings: AnimationSettings) -> Self {
        self.animations.set_settings(settings);
        self
    }

    /// Registers a callback fired when the user clicks this tile with the left
    /// mouse button.
    pub fn with_on_click(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_click = Some(Box::new(callback));
        self
    }

    /// Registers a callback fired when the tile's window is destroyed.
    pub fn with_on_lost(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_lost = Some(Box::new(callback));
        self
    }

    /// Registers callbacks fired while dragging (`(new_x, new_y)` in physical
    /// screen pixels) and when the drag ends (`(final_x, final_y)`).
    pub fn with_on_drag(
        mut self,
        on_move: impl FnMut(i32, i32) + 'static,
        on_end: impl FnMut(i32, i32) + 'static,
    ) -> Self {
        self.on_drag_move = Some(Box::new(on_move));
        self.on_drag_end = Some(Box::new(on_end));
        self
    }

    /// Registers a callback fired on right-click with physical screen `(x, y)`.
    pub fn with_on_context_menu(mut self, callback: impl FnMut(i32, i32) + 'static) -> Self {
        self.on_context_menu = Some(Box::new(callback));
        self
    }

    /// Re-applies folder data, metrics, and count-badge setting live
    /// (`FolderTile.Apply`).
    pub fn apply(&mut self, folder: &FolderDef, metrics: FolderTileMetrics, show_item_count: bool) {
        self.name = folder.name.clone();
        self.metrics = metrics;
        self.icon = FolderIconView::from_folder(folder);
        self.item_count = folder.items.len();
        self.show_item_count = show_item_count;
        self.update_label();
    }

    /// Applies the wallpaper backdrop and label luminance measured by
    /// `WallpaperService::measure`.
    pub fn set_backdrop(&mut self, backdrop: TileBackdrop) {
        self.plate_backdrop = backdrop.plate;
        self.luminance = if backdrop.label_luminance.is_finite() {
            backdrop.label_luminance.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.update_label();
    }

    /// Sets whether this folder's popup is currently open (pins plate opacity to 1.0).
    pub fn set_open(&mut self, open: bool, ctx: Option<&WindowContext>) {
        if self.is_open == open {
            return;
        }
        self.is_open = open;
        self.update_plate(ctx);
    }

    /// Sets whether an OLE file drag is currently hovering over this tile.
    pub fn set_drag_over(&mut self, drag_over: bool, ctx: Option<&WindowContext>) {
        if self.is_drag_over == drag_over {
            return;
        }
        self.is_drag_over = drag_over;
        self.update_plate(ctx);
    }

    /// Sets hover state directly (used by tests and mouse handlers).
    #[cfg(test)]
    pub fn set_hovered(&mut self, hovered: bool) {
        self.is_hovered = hovered;
        self.update_plate(None);
    }

    /// Updates animation settings live when changed in Settings.
    /// Sets the colours of the tooltip.
    pub fn set_theme(&mut self, theme: ThemeColors) {
        self.theme = theme;
    }

    pub fn set_animations(&mut self, settings: AnimationSettings) {
        self.animations.set_settings(settings);
    }

    /// Returns the tile's layout metrics in DIPs.
    pub fn metrics(&self) -> FolderTileMetrics {
        self.metrics
    }

    /// Window dimensions in DIPs (`FolderTileMetrics::window_width` x
    /// `window_height`).
    pub fn window_size_dips(&self) -> (f32, f32) {
        (
            self.metrics.window_width() as f32,
            self.metrics.window_height() as f32,
        )
    }

    pub fn layout_rects(&self) -> TileLayoutRects {
        TileLayoutRects::from_metrics(&self.metrics)
    }

    /// True when the frosted plate is logically shown (`FolderTile.PlateShown`).
    pub fn plate_shown(&self) -> bool {
        !self.is_lifted && (self.is_open || self.is_drag_over || self.is_hovered)
    }

    /// Current rendered plate opacity (`0.0..=1.0`).
    #[cfg(test)]
    pub fn plate_opacity(&self) -> f32 {
        self.plate_opacity
    }

    fn target_plate_opacity(&self) -> f32 {
        if self.is_lifted {
            0.0
        } else if self.is_open || self.is_drag_over {
            1.0
        } else if self.is_hovered {
            HOVER_PLATE_OPACITY
        } else {
            0.0
        }
    }

    fn update_plate(&mut self, ctx: Option<&WindowContext>) {
        let target = self.target_plate_opacity();
        self.update_label();
        if let Some(ctx) = ctx
            && self.animations.should_animate(AnimationCategory::TileHover)
        {
            self.animator.fade(
                &self.animations,
                PLATE_TRACK_KEY,
                (f64::from(self.plate_opacity), f64::from(target)),
                150.0,
                AnimationCategory::TileHover,
                Some(ctx),
            );
            ctx.invalidate();
        } else {
            self.plate_opacity = target;
            self.animator
                .set_immediate(PLATE_TRACK_KEY, f64::from(target), ctx);
            if let Some(ctx) = ctx {
                ctx.invalidate();
            }
        }
    }

    fn animate_box_scale(
        &mut self,
        target: f32,
        base_ms: f64,
        category: AnimationCategory,
        ctx: Option<&WindowContext>,
    ) {
        if let Some(ctx) = ctx
            && self.animations.should_animate(category)
        {
            self.animator.scale(
                &self.animations,
                SCALE_TRACK_KEY,
                (f64::from(self.box_scale), f64::from(target)),
                base_ms,
                category,
                Some(ctx),
            );
            ctx.invalidate();
        } else {
            self.box_scale = target;
            self.animator
                .set_immediate(SCALE_TRACK_KEY, f64::from(target), ctx);
            if let Some(ctx) = ctx {
                ctx.invalidate();
            }
        }
    }

    /// Lifts the folder off the desktop while dragged (`FolderTile.BeginDragLift`).
    pub fn begin_drag_lift(&mut self, ctx: Option<&WindowContext>) {
        if self.is_lifted {
            return;
        }
        self.is_lifted = true;
        self.update_plate(ctx);
        self.animate_box_scale(1.06, 140.0, AnimationCategory::DragGhost, ctx);
    }

    /// Sets the folder back down after a drag (`FolderTile.EndDragLift`).
    pub fn end_drag_lift(&mut self, ctx: Option<&WindowContext>) {
        if !self.is_lifted {
            return;
        }
        self.is_lifted = false;
        self.update_plate(ctx);
        self.animate_box_scale(1.0, 160.0, AnimationCategory::DragGhost, ctx);
    }

    fn update_label(&mut self) {
        let style = if self.plate_shown() {
            LabelContrast::on_plate(self.luminance)
        } else {
            LabelContrast::on_wallpaper(self.luminance)
        };
        self.label_style =
            OutlinedTextStyle::from_label_style(self.metrics.label_font_size as f32, style);
    }

    fn paint_plate(&self, canvas: &mut Canvas<'_>, plate: Rect) {
        let (win_w, win_h) = canvas.size_dips();
        let full = Rect::from_xywh(0.0, 0.0, win_w, win_h);
        canvas.with_opacity_layer(self.plate_opacity, full, |c| {
            // 1. PlateHalo: wide soft blue outer halo (#B34DA8FF, Margin="-5", CornerRadius="24", Blur 14).
            let halo_base = Color::from_rgba8(0x4D, 0xA8, 0xFF, 0xB3);
            let halo_rect = Rect::new(
                plate.left - 5.0,
                plate.top - 5.0,
                plate.right + 5.0,
                plate.bottom + 5.0,
            );
            for (expand, stroke_w, factor) in [
                (6.0f32, 8.0f32, 0.08f32),
                (3.0, 7.0, 0.15),
                (0.0, 6.0, 0.24),
            ] {
                let r = Rect::new(
                    halo_rect.left - expand,
                    halo_rect.top - expand,
                    halo_rect.right + expand,
                    halo_rect.bottom + expand,
                );
                c.draw_rounded_rect(
                    r,
                    24.0 + expand * 0.5,
                    halo_base.with_alpha(halo_base.a * factor),
                    stroke_w,
                );
            }

            // 2. PlateGlow: brighter cyan rim glow (#8FE3FF, Margin="-1.5", CornerRadius="21", Blur 6).
            let glow_base = Color::from_rgb8(0x8F, 0xE3, 0xFF);
            let glow_rect = Rect::new(
                plate.left - 1.5,
                plate.top - 1.5,
                plate.right + 1.5,
                plate.bottom + 1.5,
            );
            for (expand, stroke_w, factor) in [(2.5f32, 4.5f32, 0.22f32), (0.0, 3.0, 0.55)] {
                let r = Rect::new(
                    glow_rect.left - expand,
                    glow_rect.top - expand,
                    glow_rect.right + expand,
                    glow_rect.bottom + expand,
                );
                c.draw_rounded_rect(
                    r,
                    21.0 + expand * 0.5,
                    glow_base.with_alpha(factor),
                    stroke_w,
                );
            }

            // 3. PlateBackdrop + PlateVeil clipped to CornerRadius="20".
            c.with_rounded_clip(plate, 20.0, |inner| {
                match &self.plate_backdrop {
                    Some(TilePlateBackdrop::Frosted(img)) => {
                        inner.draw_bgra_bitmap(
                            img.pixels(),
                            img.width() as u32,
                            img.height() as u32,
                            img.stride() as u32,
                            plate,
                            None,
                            1.0,
                        );
                    }
                    Some(TilePlateBackdrop::Solid(color)) => {
                        inner.fill_rect(plate, *color);
                    }
                    None => {}
                }

                // PlateVeil: light cyan glass gradient (#70C2EBFF -> #4DBFE9FF).
                let veil_stops = [
                    GradientStop::new(0.0, Color::from_rgba8(0xC2, 0xEB, 0xFF, 0x70)),
                    GradientStop::new(1.0, Color::from_rgba8(0xBF, 0xE9, 0xFF, 0x4D)),
                ];
                inner.fill_rounded_rect_brush(
                    plate,
                    20.0,
                    &Brush::LinearGradient {
                        start: (plate.left, plate.top),
                        end: (plate.left, plate.bottom),
                        stops: &veil_stops,
                    },
                );
            });

            // 4. PlateRim: 1.5-DIP rounded stroke (#F2E6FBFF -> #B3C2F4FE -> #F2E0FAFF).
            let rim_stops = [
                GradientStop::new(0.0, Color::from_rgba8(0xE6, 0xFB, 0xFF, 0xF2)),
                GradientStop::new(0.5, Color::from_rgba8(0xC2, 0xF4, 0xFE, 0xB3)),
                GradientStop::new(1.0, Color::from_rgba8(0xE0, 0xFA, 0xFF, 0xF2)),
            ];
            let rim_rect = Rect::new(
                plate.left + 0.75,
                plate.top + 0.75,
                plate.right - 0.75,
                plate.bottom - 0.75,
            );
            c.draw_rounded_rect_brush(
                rim_rect,
                19.25,
                &Brush::LinearGradient {
                    start: (rim_rect.left, rim_rect.top),
                    end: (rim_rect.left, rim_rect.bottom),
                    stops: &rim_stops,
                },
                1.5,
            );
        });
    }

    fn paint_count_badge(&self, canvas: &mut Canvas<'_>, icon_rect: Rect) {
        if !self.show_item_count || self.item_count == 0 {
            return;
        }
        let text = self.item_count.to_string();
        let style = TextStyle::body(10.5, Color::WHITE)
            .with_semi_bold(true)
            .with_align(TextAlign::Center);
        let measured = measure_text(&text, 80.0, 24.0, &style);
        // FolderTile.xaml: Padding="6,1", BorderThickness="1", CornerRadius="9",
        // HorizontalAlignment="Right", VerticalAlignment="Top", Margin="0,-3,-6,0".
        let pill_w = (measured.width + 14.0).max(18.0);
        let pill_h = (measured.height + 4.0).max(16.0);
        let right = icon_rect.right + 6.0;
        let top = icon_rect.top - 3.0;
        let pill = Rect::from_xywh(right - pill_w, top, pill_w, pill_h);

        canvas.fill_rounded_rect(pill, 9.0, Color::from_rgba8(0x2F, 0x7F, 0xE8, 0xE6));
        canvas.draw_rounded_rect(
            Rect::new(
                pill.left + 0.5,
                pill.top + 0.5,
                pill.right - 0.5,
                pill.bottom - 0.5,
            ),
            8.5,
            Color::from_rgba8(255, 255, 255, 0x99),
            1.0,
        );
        canvas.draw_text(&text, pill, &style);
    }
}

impl WindowHandler for FolderTile {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let rects = self.layout_rects();

        if self.plate_opacity > 0.001 {
            self.paint_plate(canvas, rects.plate_rect);
        }

        // Matching FolderTile.xaml `Box` Background="#01000000": an almost
        // invisible fill makes the whole cell respond to mouse hit-testing
        // while keeping the outer glow margin fully click-through.
        canvas.fill_rect(rects.box_rect, Color::from_rgba8(0, 0, 0, 1));

        let cx = (rects.box_rect.left + rects.box_rect.right) * 0.5;
        let cy = (rects.box_rect.top + rects.box_rect.bottom) * 0.5;
        let draw_box_contents = |c: &mut Canvas<'_>| {
            if self.is_lifted {
                // Soft drop shadow while lifted (`BlurRadius=24, ShadowDepth=8, Opacity=0.42, #020A24`).
                let shadow = Color::from_rgb8(0x02, 0x0A, 0x24);
                let icon = rects.icon_rect;
                for (expand, alpha) in [(9.0f32, 0.06f32), (5.0, 0.11), (1.5, 0.16)] {
                    let r = Rect::new(
                        icon.left - expand,
                        icon.top + 8.0 - expand,
                        icon.right + expand,
                        icon.bottom + 8.0 + expand,
                    );
                    c.fill_rounded_rect(r, 10.0 + expand * 0.5, shadow.with_alpha(alpha));
                }
            }
            self.icon.paint(c, rects.icon_rect);
            self.paint_count_badge(c, rects.icon_rect);
            c.draw_outlined_text(&self.name, rects.label_rect, &self.label_style);
        };

        if (self.box_scale - 1.0).abs() > 0.001 {
            let xform = Transform2D::translate(-cx, -cy)
                .then(Transform2D::scale(self.box_scale, self.box_scale))
                .then(Transform2D::translate(cx, cy));
            canvas.with_transform(xform, draw_box_contents);
        } else {
            draw_box_contents(canvas);
        }
    }

    fn mouse_move(&mut self, ctx: &WindowContext, x: f32, y: f32) {
        if self.pressed {
            let cur = ctx.cursor_pos_screen();
            let dx = cur.0 - self.press_cursor.0;
            let dy = cur.1 - self.press_cursor.1;
            if !self.dragging && (dx.abs() >= DRAG_THRESHOLD_PX || dy.abs() >= DRAG_THRESHOLD_PX) {
                self.dragging = true;
                self.begin_drag_lift(Some(ctx));
            }
            if self.dragging
                && let Some(on_move) = self.on_drag_move.as_mut()
            {
                on_move(self.press_origin.0 + dx, self.press_origin.1 + dy);
            }
            return;
        }
        let inside = self.layout_rects().box_rect.contains(x, y);
        ctx.set_cursor(if inside {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        });
        self.tip.set(ctx, inside.then_some(self.name.as_str()));
        if inside != self.is_hovered {
            self.is_hovered = inside;
            self.update_plate(Some(ctx));
        }
    }

    fn mouse_down(&mut self, ctx: &WindowContext, button: MouseButton, _x: f32, _y: f32) {
        self.tip.dismiss(ctx);
        if button == MouseButton::Left {
            self.press_cursor = ctx.cursor_pos_screen();
            let rect = ctx.window_rect_screen();
            self.press_origin = (rect.0, rect.1);
            self.pressed = true;
            self.dragging = false;
            ctx.set_capture();
            self.animate_box_scale(0.96, 100.0, AnimationCategory::ItemPress, Some(ctx));
        }
    }

    fn mouse_up(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        if button == MouseButton::Right {
            let (sx, sy) = ctx.cursor_pos_screen();
            if let Some(on_menu) = self.on_context_menu.as_mut() {
                on_menu(sx, sy);
            }
            return;
        }
        if button == MouseButton::Left && self.pressed {
            let was_dragging = self.dragging;
            self.pressed = false;
            self.dragging = false;
            ctx.release_capture();

            if was_dragging {
                let cur = ctx.cursor_pos_screen();
                let dx = cur.0 - self.press_cursor.0;
                let dy = cur.1 - self.press_cursor.1;
                if let Some(on_end) = self.on_drag_end.as_mut() {
                    on_end(self.press_origin.0 + dx, self.press_origin.1 + dy);
                }
                self.end_drag_lift(Some(ctx));
            } else {
                self.animate_box_scale(1.0, 100.0, AnimationCategory::ItemPress, Some(ctx));
                if self.layout_rects().box_rect.contains(x, y)
                    && let Some(on_click) = self.on_click.as_mut()
                {
                    on_click();
                }
            }
        }
    }

    fn mouse_leave(&mut self, ctx: &WindowContext) {
        self.tip.set(ctx, None);
        if !self.pressed && self.is_hovered {
            self.is_hovered = false;
            self.update_plate(Some(ctx));
        }
    }

    fn capture_changed(&mut self, ctx: &WindowContext) {
        let settled_by_drag = self.dragging || self.is_lifted;
        self.pressed = false;
        self.dragging = false;
        if settled_by_drag {
            self.end_drag_lift(Some(ctx));
        } else {
            self.animate_box_scale(1.0, 100.0, AnimationCategory::ItemPress, Some(ctx));
        }
    }

    fn timer(&mut self, ctx: &WindowContext, id: usize) {
        if self.tip.timer(ctx, id, &self.theme) {
            return;
        }
        if id == ANIM_TIMER_ID && self.animator.tick(f64::from(ANIM_TICK_MS), Some(ctx)) {
            self.plate_opacity = self
                .animator
                .value(PLATE_TRACK_KEY, f64::from(self.target_plate_opacity()))
                as f32;
            self.box_scale = self
                .animator
                .value(SCALE_TRACK_KEY, if self.is_lifted { 1.06 } else { 1.0 })
                as f32;
            ctx.invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use gf_core::config::ConfigurationManager;
    use gf_core::glass::{FrostedImage, LabelInk};
    use gf_core::model::{FolderItem, FolderSize};
    use gf_ui::graphics::OffscreenSurface;
    use gf_ui::window::{LayeredWindow, WindowOptions};
    use gf_win::com::ComApartment;
    use windows::Win32::UI::WindowsAndMessaging::{WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW};

    use super::*;

    fn work_folder() -> FolderDef {
        ConfigurationManager::create_default_folders()
            .folders
            .into_iter()
            .find(|f| f.id == "work")
            .expect("default folders contain 'work'")
    }

    #[test]
    fn medium_work_tile_matches_folder_tile_metrics_at_48_dip_desktop_icons() {
        FolderTileMetrics::set_desktop_icon_size(48.0);
        let work = work_folder();
        assert_eq!(work.name, "Work");
        assert_eq!(work.glyph, "Briefcase");
        assert_eq!(work.size, FolderSize::Medium);
        assert_eq!(FolderTileMetrics::desktop_icon_size(), 48.0);

        let metrics = FolderTileMetrics::for_folder_size(
            work.size,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        assert_eq!(metrics.icon_width, 48.0);
        assert_eq!(metrics.icon_height, 40.5);
        assert_eq!(metrics.box_width, 72.0);
        assert_eq!(metrics.box_height, 73.5);
        assert_eq!(metrics.plate_width, 106.0);
        assert_eq!(metrics.plate_height, 86.0);
        assert_eq!(metrics.window_width(), 146.0);
        assert_eq!(metrics.window_height(), 126.0);

        let tile = FolderTile::new(&work, metrics);
        assert_eq!(tile.window_size_dips(), (146.0, 126.0));
        let rects = tile.layout_rects();
        assert_eq!(rects.plate_rect, Rect::from_xywh(20.0, 20.0, 106.0, 86.0));
        assert_eq!(rects.box_rect, Rect::from_xywh(37.0, 26.25, 72.0, 73.5));
        assert_eq!(rects.icon_rect, Rect::from_xywh(49.0, 30.25, 48.0, 40.5));
        assert_eq!(rects.label_rect, Rect::from_xywh(37.0, 78.75, 72.0, 17.0));
    }

    #[test]
    fn work_folder_tile_renders_back_front_briefcase_hole_and_outlined_label() {
        FolderTileMetrics::set_desktop_icon_size(48.0);
        let work = work_folder();
        let metrics = FolderTileMetrics::for_folder_size(
            work.size,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        let tile = FolderTile::new(&work, metrics);
        let (width_dips, height_dips) = tile.window_size_dips();
        let rects = tile.layout_rects();

        let mut options =
            WindowOptions::new("work-tile-test", 20_000, 20_000, width_dips, height_dips);
        options.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = LayeredWindow::new(options, tile).unwrap();

        let scale = window.dpi() as f32 / 96.0;
        let px = |dip: f32| (dip * scale).round() as u32;

        // 1. Glow margin outside Box stays fully transparent (click-through).
        assert_eq!(window.alpha_at(2, 2), Some(0));
        assert_eq!(
            window.alpha_at(px(rects.box_rect.left - 10.0), px(rects.box_rect.top)),
            Some(0)
        );

        // 2. Inside Box but outside the icon/label has alpha = 1 (#01000000 hit cell).
        assert_eq!(
            window.alpha_at(px(rects.box_rect.left + 2.0), px(rects.box_rect.top + 2.0)),
            Some(1)
        );

        // 3. Folder back tab (design x=12, y=4 -> scale 0.75 from icon top-left) is deep blue.
        let tab = window
            .pixel_bgra(
                px(rects.icon_rect.left + 12.0 * 0.75),
                px(rects.icon_rect.top + 4.0 * 0.75),
            )
            .expect("tab pixel in bounds");
        assert_eq!(tab[3], 255, "tab must be opaque");
        assert!(
            tab[0] > tab[2] + 60,
            "Work tab should be blue (BGRA={tab:?})"
        );

        // 4. Folder front face away from the briefcase (design x=8, y=34) is brighter blue.
        let front = window
            .pixel_bgra(
                px(rects.icon_rect.left + 8.0 * 0.75),
                px(rects.icon_rect.top + 34.0 * 0.75),
            )
            .expect("front pixel in bounds");
        assert_eq!(front[3], 255, "front face must be opaque");
        assert!(
            front[0] > tab[0] || front[1] > tab[1],
            "front face should be lighter than the back tab (front={front:?}, tab={tab:?})"
        );

        // 5. Briefcase body (design x=20, y=43) is opaque white.
        let briefcase = window
            .pixel_bgra(
                px(rects.icon_rect.left + 20.0 * 0.75),
                px(rects.icon_rect.top + 43.0 * 0.75),
            )
            .expect("briefcase pixel in bounds");
        assert_eq!(briefcase[3], 255);
        assert!(
            briefcase[0] >= 240 && briefcase[1] >= 240 && briefcase[2] >= 240,
            "briefcase glyph should be white (BGRA={briefcase:?})"
        );

        // 6. Briefcase handle cutout (design x=32, y=22.5) must show blue front face, not white.
        let hole = window
            .pixel_bgra(
                px(rects.icon_rect.left + 32.0 * 0.75),
                px(rects.icon_rect.top + 22.5 * 0.75),
            )
            .expect("briefcase hole pixel in bounds");
        assert!(
            hole[0] > hole[2] + 40,
            "even-odd handle cutout must stay blue (BGRA={hole:?})"
        );

        // 7. Outlined label "Work" draws opaque bright white pixels and dark outline pixels.
        let mut white_pixels = 0usize;
        let mut dark_outline_pixels = 0usize;
        let y0 = px(rects.label_rect.top);
        let y1 = px(rects.label_rect.bottom).min(window.size_pixels().1);
        let x0 = px(rects.label_rect.left);
        let x1 = px(rects.label_rect.right).min(window.size_pixels().0);
        for py in y0..y1 {
            for px_x in x0..x1 {
                let p = window.pixel_bgra(px_x, py).unwrap();
                if p[3] >= 220 && p[0] >= 220 && p[1] >= 220 && p[2] >= 220 {
                    white_pixels += 1;
                } else if p[3] >= 120 && p[0] < 90 && p[1] < 90 && p[2] < 90 {
                    dark_outline_pixels += 1;
                }
            }
        }
        assert!(
            white_pixels >= 15,
            "expected white 'Work' label text, got {white_pixels} pixels"
        );
        assert!(
            dark_outline_pixels >= 10,
            "expected dark outline around 'Work' label, got {dark_outline_pixels} pixels"
        );
    }

    #[test]
    fn glass_style_custom_picture_all_sizes_hover_plate_and_count_badge_render() {
        let _com = ComApartment::init_apartment().expect("STA COM");
        FolderTileMetrics::set_desktop_icon_size(48.0);

        // 1. All 3 sizes produce strictly increasing icon/window dimensions.
        let small = FolderTileMetrics::for_folder_size(
            FolderSize::Small,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        let medium = FolderTileMetrics::for_folder_size(
            FolderSize::Medium,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        let large = FolderTileMetrics::for_folder_size(
            FolderSize::Large,
            FALLBACK_CELL_WIDTH_DIP,
            FALLBACK_CELL_HEIGHT_DIP,
        );
        assert!(small.icon_width < medium.icon_width && medium.icon_width < large.icon_width);
        assert!(
            small.window_width() < medium.window_width()
                && medium.window_width() < large.window_width()
        );

        // 2. Glass style renders frosted bright right flap + deep-tinted glyph.
        let mut glass_folder = work_folder();
        glass_folder.style = FolderStyle::Glass;
        glass_folder.items = vec![FolderItem::default(); 5];
        let mut tile = FolderTile::new(&glass_folder, medium).with_show_item_count(true);

        // Bright frosted backdrop + hover plate turns label ink dark (LabelContrast::on_plate).
        let frost_px = vec![240u8; 32 * 32 * 4];
        let backdrop = TileBackdrop {
            plate: Some(TilePlateBackdrop::Frosted(FrostedImage::new(
                frost_px, 32, 32,
            ))),
            label_luminance: 0.92,
        };
        tile.set_backdrop(backdrop);
        assert_eq!(tile.plate_opacity(), 0.0);
        tile.set_hovered(true);
        assert!((tile.plate_opacity() - HOVER_PLATE_OPACITY).abs() < 0.001);
        assert_eq!(LabelContrast::on_plate(0.92).ink, LabelInk::Dark);

        // Open state raises plate opacity to 1.0.
        tile.set_open(true, None);
        assert!((tile.plate_opacity() - 1.0).abs() < 0.001);

        let (w, h) = tile.window_size_dips();
        let mut surface = OffscreenSurface::new(w as u32, h as u32).unwrap();
        surface.paint(96, |c| tile.paint(c)).unwrap();
        let rects = tile.layout_rects();
        let px_at = |x: f32, y: f32| -> [u8; 4] {
            let idx = ((y.round() as usize) * (w as usize) + (x.round() as usize)) * 4;
            let p = surface.pixels();
            [p[idx], p[idx + 1], p[idx + 2], p[idx + 3]]
        };

        // Plate interior outside Box is now painted (frosted backdrop + cyan veil).
        let plate_px = px_at(rects.plate_rect.left + 8.0, rects.plate_rect.top + 8.0);
        assert!(
            plate_px[3] >= 200,
            "open plate must be painted inside plate_rect, got {plate_px:?}"
        );

        // Count badge at top-right of icon_rect paints the #E62F7FE8 blue pill.
        let badge_px = px_at(rects.icon_rect.right + 1.0, rects.icon_rect.top + 2.0);
        assert!(
            badge_px[3] >= 200 && badge_px[0] > badge_px[2] + 60,
            "count badge pill should be bright blue, got {badge_px:?}"
        );

        // 3. Custom folder picture replaces drawn vector art with the decoded PNG.
        let pic_path =
            std::env::temp_dir().join(format!("gf-custom-folder-{}.png", std::process::id()));
        let mut green = vec![0u8; 32 * 32 * 4];
        for p in green.as_chunks_mut::<4>().0 {
            p[0] = 20;
            p[1] = 220;
            p[2] = 30;
            p[3] = 255;
        }
        wic::encode_png_pbgra(&pic_path, &green, 32, 32).unwrap();

        let mut pic_folder = work_folder();
        pic_folder.custom_icon_path = Some(pic_path.to_string_lossy().into_owned());
        let icon = FolderIconView::from_folder(&pic_folder);
        assert!(icon.has_custom_picture());
        let mut pic_surface = OffscreenSurface::new(64, 64).unwrap();
        pic_surface
            .paint(96, |c| icon.paint(c, Rect::from_xywh(0.0, 0.0, 64.0, 64.0)))
            .unwrap();
        let center_idx = (32 * 64 + 32) * 4;
        let center = &pic_surface.pixels()[center_idx..center_idx + 4];
        assert!(
            center[3] == 255 && center[1] > 180 && center[0] < 60 && center[2] < 60,
            "custom picture should render green centre, got {center:?}"
        );
        let _ = std::fs::remove_file(&pic_path);
    }
}
