//! Desktop folder art (`FolderIconView`) and folder tile (`FolderTile`).
//!
//! Ports the solid folder style from `UI/FolderIconView.cs` and the tile
//! layout + label rendering from `Poc/FolderTile.xaml(.cs)` for R2.4.
//! Wallpaper frosted plate, hover/open states, dragging, count badge, custom
//! pictures and Glass style arrive in Phase 4 (R4.5–R4.7).

use gf_core::glass::LabelContrast;
use gf_core::layout::FolderTileMetrics;
use gf_core::model::{FolderDef, FolderPalette};
use gf_ui::geometry::{PathData, folder_glyphs};
use gf_ui::graphics::{Brush, Canvas, Color, GradientStop, Rect, Transform2D};
use gf_ui::text::OutlinedTextStyle;
use gf_ui::window::{MouseButton, WindowContext, WindowHandler};

use crate::wallpaper::{TileBackdrop, TilePlateBackdrop};

/// Design-space dimensions of `FolderIconView` (`64 x 54`).
pub const ICON_DESIGN_WIDTH: f32 = 64.0;
pub const ICON_DESIGN_HEIGHT: f32 = 54.0;

/// Fallback desktop icon grid cell size in DIPs from `PocController.cs`
/// (`FallbackCellWidth = 76`, `FallbackCellHeight = 98`).
pub const FALLBACK_CELL_WIDTH_DIP: f64 = 76.0;
pub const FALLBACK_CELL_HEIGHT_DIP: f64 = 98.0;

/// Solid folder back shape with tab, verbatim from `UI/FolderIconView.cs`.
const SOLID_BACK_PATH: &str =
    "M0,6 A6,6 0 0 1 6,0 L21,0 A5,5 0 0 1 24.6,1.5 L29,6 L58,6 A6,6 0 0 1 64,12 L64,30 L0,30 Z";
/// Solid folder front face, verbatim from `UI/FolderIconView.cs`.
const SOLID_FRONT_PATH: &str =
    "M0,14 A6,6 0 0 1 6,8 L58,8 A6,6 0 0 1 64,14 L64,47 A7,7 0 0 1 57,54 L7,54 A7,7 0 0 1 0,47 Z";

/// Drawn folder icon in the 64 × 54 design space (`UI/FolderIconView.cs`).
#[derive(Clone, Debug)]
pub struct FolderIconView {
    solid_back: PathData,
    solid_front: PathData,
    glyph: Option<PathData>,
    front_color: Color,
    back_color: Color,
}

impl FolderIconView {
    /// Builds the vector paths and colours for `folder` (solid style).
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

        Self {
            solid_back: PathData::parse(SOLID_BACK_PATH)
                .expect("SOLID_BACK_PATH is a valid constant WPF path"),
            solid_front: PathData::parse(SOLID_FRONT_PATH)
                .expect("SOLID_FRONT_PATH is a valid constant WPF path"),
            glyph,
            front_color,
            back_color,
        }
    }

    /// Paints the folder icon uniformly scaled and centred inside `bounds`.
    pub fn paint(&self, canvas: &mut Canvas<'_>, bounds: Rect) {
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return;
        }
        let scale = (bounds.width() / ICON_DESIGN_WIDTH).min(bounds.height() / ICON_DESIGN_HEIGHT);
        let drawn_w = ICON_DESIGN_WIDTH * scale;
        let drawn_h = ICON_DESIGN_HEIGHT * scale;
        let offset_x = bounds.left + (bounds.width() - drawn_w) / 2.0;
        let offset_y = bounds.top + (bounds.height() - drawn_h) / 2.0;

        let to_bounds =
            Transform2D::scale(scale, scale).then(Transform2D::translate(offset_x, offset_y));
        canvas.with_transform(to_bounds, |c| self.paint_solid_design_space(c));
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
/// Draws the `#01000000` mouse-target box, the vector folder art, and the
/// outlined label below it with wallpaper-aware contrast from `LabelContrast`.
pub struct FolderTile {
    name: String,
    metrics: FolderTileMetrics,
    icon: FolderIconView,
    #[allow(dead_code)] // Painted behind the cyan glass veil in R4.6.
    plate_backdrop: Option<TilePlateBackdrop>,
    luminance: f64,
    label_style: OutlinedTextStyle,
    pressed: bool,
    on_click: Option<Box<dyn FnMut()>>,
}

impl FolderTile {
    /// Creates a tile for `folder` using `metrics` and bare-wallpaper label
    /// contrast (updated once [`FolderTile::set_backdrop`] supplies the
    /// sampled wallpaper).
    pub fn new(folder: &FolderDef, metrics: FolderTileMetrics) -> Self {
        let mut tile = Self {
            name: folder.name.clone(),
            metrics,
            icon: FolderIconView::from_folder(folder),
            plate_backdrop: None,
            luminance: 0.0,
            label_style: OutlinedTextStyle::from_label_style(
                metrics.label_font_size as f32,
                LabelContrast::on_wallpaper(0.0),
            ),
            pressed: false,
            on_click: None,
        };
        tile.update_label();
        tile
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

    /// Returns the tile's layout metrics in DIPs.
    pub fn metrics(&self) -> FolderTileMetrics {
        self.metrics
    }

    fn update_label(&mut self) {
        let style = LabelContrast::on_wallpaper(self.luminance);
        self.label_style =
            OutlinedTextStyle::from_label_style(self.metrics.label_font_size as f32, style);
    }

    /// Registers a callback fired when the user clicks this tile with the left
    /// mouse button.
    pub fn with_on_click(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_click = Some(Box::new(callback));
        self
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
}

impl WindowHandler for FolderTile {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let rects = self.layout_rects();

        // Matching FolderTile.xaml `Box` Background="#01000000": an almost
        // invisible fill makes the whole cell respond to mouse hit-testing
        // while keeping the outer glow margin fully click-through.
        canvas.fill_rect(rects.box_rect, Color::from_rgba8(0, 0, 0, 1));

        self.icon.paint(canvas, rects.icon_rect);
        canvas.draw_outlined_text(&self.name, rects.label_rect, &self.label_style);
    }

    fn mouse_down(&mut self, _ctx: &WindowContext, button: MouseButton, _x: f32, _y: f32) {
        if button == MouseButton::Left {
            self.pressed = true;
        }
    }

    fn mouse_up(&mut self, _ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        if button == MouseButton::Left && self.pressed {
            self.pressed = false;
            let b = self.layout_rects().box_rect;
            if x >= b.left
                && x <= b.right
                && y >= b.top
                && y <= b.bottom
                && let Some(on_click) = self.on_click.as_mut()
            {
                on_click();
            }
        }
    }

    fn mouse_leave(&mut self, _ctx: &WindowContext) {
        self.pressed = false;
    }
}

#[cfg(test)]
mod tests {
    use gf_core::config::ConfigurationManager;
    use gf_core::model::FolderSize;
    use gf_ui::window::{LayeredWindow, WindowOptions};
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
        assert_eq!(rects.box_rect, Rect::from_xywh(37.0, 26.25, 72.0, 73.5));
        assert_eq!(rects.icon_rect, Rect::from_xywh(49.0, 30.25, 48.0, 40.5));
        assert_eq!(rects.label_rect, Rect::from_xywh(37.0, 78.75, 72.0, 17.0));
    }

    #[test]
    fn work_folder_tile_renders_back_front_briefcase_hole_and_outlined_label() {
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
        let icon_scale = rects.icon_rect.width() / ICON_DESIGN_WIDTH;
        let design_px = |dx: f32, dy: f32| {
            (
                px(rects.icon_rect.left + dx * icon_scale),
                px(rects.icon_rect.top + dy * icon_scale),
            )
        };
        let (tx, ty) = design_px(12.0, 4.0);
        let tab = window.pixel_bgra(tx, ty).unwrap();
        assert_eq!(tab[3], 255, "tab must be opaque");
        assert!(
            tab[0] > 230 && tab[1] > 140 && tab[1] < 185 && tab[2] < 65,
            "expected deep blue folder tab, got BGRA {tab:?}"
        );

        // 4. Folder front face away from the glyph (design x=8, y=28) is lighter sky blue.
        let (fx, fy) = design_px(8.0, 28.0);
        let front = window.pixel_bgra(fx, fy).unwrap();
        assert_eq!(front[3], 255, "front must be opaque");
        assert!(
            front[0] > 235 && front[1] > 200 && front[2] > 90 && front[2] < 130,
            "expected sky blue folder front, got BGRA {front:?}"
        );

        // 5. Briefcase glyph body (design x=20, y=43) is crisp white.
        let (gx, gy) = design_px(20.0, 43.0);
        let glyph = window.pixel_bgra(gx, gy).unwrap();
        assert_eq!(glyph, [255, 255, 255, 255], "briefcase glyph must be white");

        // 6. Briefcase handle cutout (design x=32, y=22.5) is cut out by F0 even-odd
        //    so the sky-blue folder front shows through (not solid white).
        let (hx, hy) = design_px(32.0, 22.5);
        let hole = window.pixel_bgra(hx, hy).unwrap();
        assert_eq!(hole[3], 255);
        assert!(
            hole[0] > 220 && hole[2] < 140,
            "briefcase handle hole should show blue folder front, got BGRA {hole:?}"
        );

        // 7. Label area below the icon has both white glyph fill and dark outline/shadow.
        let x0 = px(rects.label_rect.left);
        let x1 = px(rects.label_rect.right);
        let y0 = px(rects.label_rect.top);
        let y1 = px(rects.label_rect.bottom);
        let mut white_label = 0usize;
        let mut dark_edge = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let [b, g, r, a] = window.pixel_bgra(x, y).unwrap();
                if a > 200 && r > 200 && g > 200 && b > 200 {
                    white_label += 1;
                } else if a > 50 && r < 90 && g < 90 && b < 110 {
                    dark_edge += 1;
                }
            }
        }
        assert!(
            white_label > 10,
            "expected white 'Work' label pixels, got {white_label}"
        );
        assert!(
            dark_edge > 10,
            "expected dark label outline/shadow pixels, got {dark_edge}"
        );
    }
}
