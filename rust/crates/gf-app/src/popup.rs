//! Minimal folder popup for R2.7 (`App/UI/FolderPopup.xaml(.cs)`).
//!
//! Placed beside the folder tile with [`PopupPlacement`], sized from
//! [`PopupMetrics`] at [`PopupMetrics::SIZE_SCALE`] (0.7) (shrunk further only
//! on small screens via [`PopupMetrics::fit_scale`]), rendered on a
//! [`GlassCard`] with a live [`BackdropSnapshot`], showing the header (folder
//! icon, name, close button) and item grid (icons from R2.8 or generic
//! fallback tile, two-line centred labels). Closes on `✕`, `Escape`, or
//! clicking outside (`WM_ACTIVATE` deactivation).
//!
//! Paging, expand/collapse, animations, drag-reorder, context menus and
//! Explorer drop arrive in Phase 5.

use std::collections::HashMap;

use gf_core::layout::RectInt;
use gf_core::model::{FolderDef, FolderItem, FolderItemType, GlassAppearance};
use gf_core::popup::{PopupGrid, PopupMetrics, PopupPaging, PopupPlacement};
use gf_ui::geometry::{PathData, folder_glyphs};
use gf_ui::glass::card::{GlassCard, SHADOW_MARGIN};
use gf_ui::glass::snapshot::BackdropSnapshot;
use gf_ui::graphics::{Brush, Canvas, Color, GradientStop, Rect, Transform2D};
use gf_ui::text::{TextAlign, TextStyle};
use gf_ui::window::{LayeredWindow, MouseButton, WindowContext, WindowHandler, WindowOptions};
use gf_win::desktop::monitor_for_rect;
use windows::Win32::UI::WindowsAndMessaging::{WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP};
use windows::core::Result as WinResult;

use crate::tile::FolderIconView;

/// Virtual-key code for Escape (`VK_ESCAPE`).
const VK_ESCAPE: u32 = 0x1B;

/// Extra pixels around the card captured into the backdrop snapshot so the
/// blur pulls in real pixels at the card edges (`FolderPopup.CaptureOverscan`).
const CAPTURE_OVERSCAN_DIP: f64 = 24.0;

/// Item label geometry in `PopupMetrics` design space (`FolderPopup.xaml.cs`).
const LABEL_WIDTH: f32 = 128.0;
const LABEL_LINE_HEIGHT: f32 = 23.5;

/// Close button `✕` path from `FolderPopup.xaml` (`26 x 26` grid).
const CLOSE_ICON_PATH: &str = "M2,2 L24,24 M24,2 L2,24";
/// Generic globe icon path from `Themes/Icons.xaml` (`24 x 24` grid) for URL fallback.
const GLOBE_ICON_PATH: &str = "M12,3 A9,9 0 1 0 12,21 A9,9 0 1 0 12,3 M3,12 L21,12 M12,3 C8,7 8,17 12,21 M12,3 C16,7 16,17 12,21";

/// Premultiplied BGRA item icon ready for [`FolderPopup`] to paint.
#[derive(Clone, Debug)]
pub struct PopupItemIcon {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub is_low_res: bool,
}

/// Geometry of a minimal popup in both physical screen pixels and DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupGeometry {
    pub grid: PopupGrid,
    pub visible_rows: i32,
    pub fit_scale: f32,
    pub dpi_scale: f64,
    /// Card size in design-space units before `fit_scale`.
    pub design_width: f32,
    pub design_height: f32,
    /// Card rectangle in physical screen pixels.
    pub card_screen_px: RectInt,
    /// Window top-left in physical screen pixels (card minus shadow margin).
    pub window_x: i32,
    pub window_y: i32,
    /// Window dimensions in DIPs (card DIPs + `2 * SHADOW_MARGIN`).
    pub window_width_dips: f32,
    pub window_height_dips: f32,
    /// Card rectangle in window DIPs (`SHADOW_MARGIN` inset on every side).
    pub card_dips: Rect,
}

impl PopupGeometry {
    /// Computes placement and dimensions for `item_count` items anchored at
    /// `anchor_px` on a monitor with `work_area_px` and `dpi_scale`.
    pub fn compute(
        item_count: usize,
        grid: PopupGrid,
        anchor_px: RectInt,
        work_area_px: RectInt,
        dpi_scale: f64,
    ) -> Self {
        let visible_rows = PopupPaging::visible_rows(item_count as i32, grid);
        let design_w = PopupMetrics::card_width(grid.columns);
        let design_h = PopupMetrics::card_height(visible_rows);
        let fit = PopupMetrics::fit_scale(design_w, design_h, work_area_px, dpi_scale);

        let card_w_px = (design_w * fit * dpi_scale).round_ties_even().max(1.0) as i32;
        let card_h_px = (design_h * fit * dpi_scale).round_ties_even().max(1.0) as i32;
        let card_screen_px =
            PopupPlacement::place(anchor_px, work_area_px, card_w_px, card_h_px, dpi_scale);

        let margin_px = (f64::from(SHADOW_MARGIN) * dpi_scale).round_ties_even() as i32;
        let card_w_dips = (design_w * fit) as f32;
        let card_h_dips = (design_h * fit) as f32;
        let window_width_dips = card_w_dips + 2.0 * SHADOW_MARGIN;
        let window_height_dips = card_h_dips + 2.0 * SHADOW_MARGIN;

        Self {
            grid,
            visible_rows,
            fit_scale: fit as f32,
            dpi_scale,
            design_width: design_w as f32,
            design_height: design_h as f32,
            card_screen_px,
            window_x: card_screen_px.left - margin_px,
            window_y: card_screen_px.top - margin_px,
            window_width_dips,
            window_height_dips,
            card_dips: Rect::from_xywh(SHADOW_MARGIN, SHADOW_MARGIN, card_w_dips, card_h_dips),
        }
    }

    /// Physical screen area to capture for the frosted backdrop, expanding
    /// [`Self::card_screen_px`] by 24 DIPs and clamping to `monitor_bounds_px`.
    pub fn capture_area(&self, monitor_bounds_px: RectInt) -> RectInt {
        let overscan = (CAPTURE_OVERSCAN_DIP * self.dpi_scale).round_ties_even() as i32;
        let left = (self.card_screen_px.left - overscan).max(monitor_bounds_px.left);
        let top = (self.card_screen_px.top - overscan).max(monitor_bounds_px.top);
        let right = (self.card_screen_px.right() + overscan).min(monitor_bounds_px.right());
        let bottom = (self.card_screen_px.bottom() + overscan).min(monitor_bounds_px.bottom());
        RectInt::new(left, top, (right - left).max(1), (bottom - top).max(1))
    }

    /// Close button rectangle in `PopupMetrics` design space (`44 x 44` at top-right).
    pub fn close_button_design_rect(&self) -> Rect {
        Rect::from_xywh(self.design_width - 31.0 - 44.0, 29.5, 44.0, 44.0)
    }

    /// Cell rectangle in `PopupMetrics` design space for visible item index `index`.
    pub fn item_cell_design_rect(&self, index: usize) -> Rect {
        let cols = self.grid.columns.max(1) as usize;
        let col = index % cols;
        let row = index / cols;
        Rect::from_xywh(
            PopupMetrics::GRID_LEFT as f32 + col as f32 * PopupMetrics::CELL_WIDTH as f32,
            (PopupMetrics::HEADER_HEIGHT + PopupMetrics::GRID_TOP_GAP) as f32
                + row as f32 * PopupMetrics::CELL_HEIGHT as f32,
            PopupMetrics::CELL_WIDTH as f32,
            PopupMetrics::CELL_HEIGHT as f32,
        )
    }

    /// Converts window DIPs `(x, y)` to `PopupMetrics` design-space coordinates,
    /// returning `None` if outside the card.
    pub fn dip_to_design(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        if x < self.card_dips.left
            || x > self.card_dips.right
            || y < self.card_dips.top
            || y > self.card_dips.bottom
        {
            return None;
        }
        let inv = 1.0 / self.fit_scale.max(0.01);
        Some((
            (x - self.card_dips.left) * inv,
            (y - self.card_dips.top) * inv,
        ))
    }
}

/// Interactive minimal popup handler (`WindowHandler`).
pub struct FolderPopup {
    folder: FolderDef,
    geometry: PopupGeometry,
    appearance: GlassAppearance,
    card: GlassCard,
    header_icon: FolderIconView,
    close_path: PathData,
    fallback_doc_path: PathData,
    fallback_folder_path: PathData,
    fallback_globe_path: PathData,
    icons: HashMap<String, PopupItemIcon>,
    hovered_close: bool,
    pressed_close: bool,
    hovered_item: Option<usize>,
    pressed_item: Option<usize>,
    closing_signaled: bool,
    on_close: Option<Box<dyn FnMut()>>,
    on_item_click: Option<Box<dyn FnMut(FolderItem)>>,
}

impl FolderPopup {
    /// Builds a popup handler with the given `appearance` and optional
    /// pre-captured `snapshot`.
    pub fn new(
        folder: FolderDef,
        geometry: PopupGeometry,
        appearance: GlassAppearance,
        snapshot: Option<BackdropSnapshot>,
    ) -> Self {
        let mut card = GlassCard::new();
        // Popup stays blue glass in both light and dark mode (FolderPopup.xaml.cs line 95).
        card.apply_appearance(&appearance, false, false);
        card.set_backdrop(snapshot);

        let header_icon = FolderIconView::from_folder(&folder);
        Self {
            folder,
            geometry,
            appearance,
            card,
            header_icon,
            close_path: PathData::parse(CLOSE_ICON_PATH).expect("valid close icon path"),
            fallback_doc_path: PathData::parse(folder_glyphs::DOCUMENT)
                .expect("valid document glyph path"),
            fallback_folder_path: PathData::parse(folder_glyphs::FOLDER)
                .expect("valid folder glyph path"),
            fallback_globe_path: PathData::parse(GLOBE_ICON_PATH).expect("valid globe icon path"),
            icons: HashMap::new(),
            hovered_close: false,
            pressed_close: false,
            hovered_item: None,
            pressed_item: None,
            closing_signaled: false,
            on_close: None,
            on_item_click: None,
        }
    }

    pub fn with_callbacks(
        mut self,
        on_close: impl FnMut() + 'static,
        on_item_click: impl FnMut(FolderItem) + 'static,
    ) -> Self {
        self.on_close = Some(Box::new(on_close));
        self.on_item_click = Some(Box::new(on_item_click));
        self
    }

    /// Supplies or replaces a decoded icon bitmap for one item (used by R2.8
    /// and synthetic rendering in R2.10).
    pub fn set_item_icon(&mut self, item_id: String, icon: PopupItemIcon) {
        self.icons.insert(item_id, icon);
    }

    /// Paints this popup's glass card and contents at an explicit `card_rect`
    /// (used by `--render-samples` to composite into an off-screen scene).
    pub fn paint_at(&mut self, canvas: &mut Canvas<'_>, card_rect: Rect) {
        let card_screen_px = self.geometry.card_screen_px;
        let card = &mut self.card;
        let view = PopupContentView {
            folder: &self.folder,
            geometry: self.geometry,
            appearance: &self.appearance,
            header_icon: &self.header_icon,
            close_path: &self.close_path,
            fallback_doc_path: &self.fallback_doc_path,
            fallback_folder_path: &self.fallback_folder_path,
            fallback_globe_path: &self.fallback_globe_path,
            icons: &self.icons,
            hovered_close: self.hovered_close,
            pressed_close: self.pressed_close,
            hovered_item: self.hovered_item,
            pressed_item: self.pressed_item,
        };
        let _ = card.paint(canvas, card_rect, card_screen_px, |c, rect| {
            view.paint(c, rect);
        });
    }

    #[allow(dead_code)] // Used by controller in Phase 5.
    pub fn folder_id(&self) -> &str {
        &self.folder.id
    }

    #[allow(dead_code)] // Used by synthetic renderer in R2.10.
    pub fn geometry(&self) -> PopupGeometry {
        self.geometry
    }

    /// Captures the backdrop on `anchor_px`'s monitor (when glass is allowed)
    /// and opens a topmost layered popup window ready for input.
    pub fn open(
        folder: FolderDef,
        grid: PopupGrid,
        appearance: GlassAppearance,
        anchor_px: RectInt,
        on_close: impl FnMut() + 'static,
        on_item_click: impl FnMut(FolderItem) + 'static,
    ) -> WinResult<LayeredWindow> {
        let (work_area, monitor_bounds, dpi_scale) = monitor_for_rect(anchor_px);
        let geometry =
            PopupGeometry::compute(folder.items.len(), grid, anchor_px, work_area, dpi_scale);

        let snapshot = if BackdropSnapshot::is_glass_allowed() {
            BackdropSnapshot::capture(
                geometry.capture_area(monitor_bounds),
                dpi_scale,
                appearance.blur_radius,
                false,
            )
        } else {
            None
        };

        let title = format!("GlassFolders – {}", folder.name);
        let popup = Self::new(folder, geometry, appearance, snapshot)
            .with_callbacks(on_close, on_item_click);
        let options = WindowOptions {
            title: &title,
            x: geometry.window_x,
            y: geometry.window_y,
            width_dips: geometry.window_width_dips,
            height_dips: geometry.window_height_dips,
            style: WS_POPUP,
            ex_style: WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            owner: None,
            message_filter: None,
        };
        let window = LayeredWindow::new(options, popup)?;
        window.show();
        Ok(window)
    }

    fn visible_item_count(&self) -> usize {
        self.folder
            .items
            .len()
            .min(self.geometry.grid.page_size().max(0) as usize)
    }

    fn signal_close(&mut self) {
        if self.closing_signaled {
            return;
        }
        self.closing_signaled = true;
        if let Some(cb) = self.on_close.as_mut() {
            cb();
        }
    }

    fn hit_close_button(&self, dx: f32, dy: f32) -> bool {
        rect_contains(self.geometry.close_button_design_rect(), dx, dy)
    }

    fn hit_item(&self, dx: f32, dy: f32) -> Option<usize> {
        let count = self.visible_item_count();
        for idx in 0..count {
            let cell = self.geometry.item_cell_design_rect(idx);
            let plate = Rect::new(
                cell.left + 10.0,
                cell.top,
                cell.right - 10.0,
                cell.bottom - 4.0,
            );
            if rect_contains(plate, dx, dy) {
                return Some(idx);
            }
        }
        None
    }
}

/// Soft translucent rounded square behind low-resolution and generic icons
/// (`FolderPopup.CreateTile`).
fn paint_icon_tile_backdrop(canvas: &mut Canvas<'_>, rect: Rect) {
    let stops = [
        GradientStop::new(0.0, Color::from_rgba8(255, 255, 255, 0x38)),
        GradientStop::new(1.0, Color::from_rgba8(255, 255, 255, 0x16)),
    ];
    canvas.fill_rounded_rect_brush(
        rect,
        22.0,
        &Brush::LinearGradient {
            start: (rect.left, rect.top),
            end: (rect.left, rect.bottom),
            stops: &stops,
        },
    );
    canvas.draw_rounded_rect(rect, 22.0, Color::from_rgba8(255, 255, 255, 0x40), 1.0);
}

fn rect_contains(rect: Rect, x: f32, y: f32) -> bool {
    x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom
}

impl WindowHandler for FolderPopup {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let card_rect = self.geometry.card_dips;
        let card_screen_px = self.geometry.card_screen_px;
        // Split borrow so `self.card.paint` can invoke our content painter.
        let card = &mut self.card;
        let folder = &self.folder;
        let geometry = self.geometry;
        let appearance = &self.appearance;
        let header_icon = &self.header_icon;
        let close_path = &self.close_path;
        let fallback_doc_path = &self.fallback_doc_path;
        let fallback_folder_path = &self.fallback_folder_path;
        let fallback_globe_path = &self.fallback_globe_path;
        let icons = &self.icons;
        let hovered_close = self.hovered_close;
        let pressed_close = self.pressed_close;
        let hovered_item = self.hovered_item;
        let pressed_item = self.pressed_item;

        let view = PopupContentView {
            folder,
            geometry,
            appearance,
            header_icon,
            close_path,
            fallback_doc_path,
            fallback_folder_path,
            fallback_globe_path,
            icons,
            hovered_close,
            pressed_close,
            hovered_item,
            pressed_item,
        };
        let _ = card.paint(canvas, card_rect, card_screen_px, |c, rect| {
            view.paint(c, rect);
        });
    }

    fn hit_test(&self, x: f32, y: f32) -> bool {
        // Only the rounded card itself catches clicks; the soft shadow margin
        // around it lets clicks pass through (and deactivate the popup).
        rect_contains(self.geometry.card_dips, x, y)
    }

    fn mouse_move(&mut self, ctx: &WindowContext, x: f32, y: f32) {
        let (new_close, new_item) = match self.geometry.dip_to_design(x, y) {
            Some((dx, dy)) => {
                if self.hit_close_button(dx, dy) {
                    (true, None)
                } else {
                    (false, self.hit_item(dx, dy))
                }
            }
            None => (false, None),
        };
        if new_close != self.hovered_close || new_item != self.hovered_item {
            self.hovered_close = new_close;
            self.hovered_item = new_item;
            ctx.invalidate();
        }
    }

    fn mouse_leave(&mut self, ctx: &WindowContext) {
        if self.hovered_close
            || self.pressed_close
            || self.hovered_item.is_some()
            || self.pressed_item.is_some()
        {
            self.hovered_close = false;
            self.pressed_close = false;
            self.hovered_item = None;
            self.pressed_item = None;
            ctx.invalidate();
        }
    }

    fn mouse_down(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        if button != MouseButton::Left {
            return;
        }
        if let Some((dx, dy)) = self.geometry.dip_to_design(x, y) {
            if self.hit_close_button(dx, dy) {
                self.pressed_close = true;
                ctx.invalidate();
            } else if let Some(idx) = self.hit_item(dx, dy) {
                self.pressed_item = Some(idx);
                ctx.invalidate();
            }
        }
    }

    fn mouse_up(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        if button != MouseButton::Left {
            return;
        }
        let was_close = self.pressed_close;
        let was_item = self.pressed_item;
        self.pressed_close = false;
        self.pressed_item = None;
        ctx.invalidate();

        let Some((dx, dy)) = self.geometry.dip_to_design(x, y) else {
            return;
        };
        if was_close && self.hit_close_button(dx, dy) {
            self.signal_close();
            return;
        }
        if let Some(idx) = was_item
            && self.hit_item(dx, dy) == Some(idx)
            && let Some(item) = self.folder.items.get(idx).cloned()
        {
            if let Some(cb) = self.on_item_click.as_mut() {
                cb(item);
            }
            self.signal_close();
        }
    }

    fn key_down(&mut self, _ctx: &WindowContext, vk: u32) {
        if vk == VK_ESCAPE {
            self.signal_close();
        }
    }

    fn deactivated(&mut self, _ctx: &WindowContext) {
        self.signal_close();
    }
}

/// Borrowed view used inside `GlassCard::paint`'s closure so `GlassCard` and
/// `FolderPopup` fields can be borrowed disjointly.
struct PopupContentView<'a> {
    folder: &'a FolderDef,
    geometry: PopupGeometry,
    appearance: &'a GlassAppearance,
    header_icon: &'a FolderIconView,
    close_path: &'a PathData,
    fallback_doc_path: &'a PathData,
    fallback_folder_path: &'a PathData,
    fallback_globe_path: &'a PathData,
    icons: &'a HashMap<String, PopupItemIcon>,
    hovered_close: bool,
    pressed_close: bool,
    hovered_item: Option<usize>,
    pressed_item: Option<usize>,
}

impl PopupContentView<'_> {
    fn paint(&self, canvas: &mut Canvas<'_>, card_rect: Rect) {
        let fit = self.geometry.fit_scale;
        let to_card = Transform2D::scale(fit, fit)
            .then(Transform2D::translate(card_rect.left, card_rect.top));

        canvas.with_transform(to_card, |c| {
            self.paint_header(c);
            self.paint_items(c);
        });
    }

    fn paint_header(&self, canvas: &mut Canvas<'_>) {
        let header_h = PopupMetrics::HEADER_HEIGHT as f32;
        let card_w = self.geometry.design_width;

        let icon_rect = Rect::from_xywh(37.0, (header_h - 58.0 + 5.0) / 2.0, 68.0, 58.0);
        self.header_icon.paint(canvas, icon_rect);

        let close_rect = self.geometry.close_button_design_rect();
        if self.pressed_close {
            canvas.fill_rounded_rect(close_rect, 12.0, Color::from_rgba8(255, 255, 255, 0x1A));
        } else if self.hovered_close {
            canvas.fill_rounded_rect(close_rect, 12.0, Color::from_rgba8(255, 255, 255, 0x2E));
        }
        let x_left = close_rect.left + (close_rect.width() - 26.0) / 2.0;
        let x_top = close_rect.top + (close_rect.height() - 26.0) / 2.0;
        canvas.with_transform(Transform2D::translate(x_left, x_top), |c| {
            c.stroke_path(self.close_path, &Brush::Solid(Color::WHITE), 2.0, true);
        });

        let title_left = 37.0 + 68.0 + 27.0;
        let title_right = close_rect.left - 16.0;
        let title_style = TextStyle {
            font_size: 33.5,
            semi_bold: true,
            display_font: true,
            color: Color::WHITE,
            align: TextAlign::Left,
            vertical_center: true,
            wrap: false,
            line_height: None,
            shadow_opacity: 0.6,
        };
        canvas.draw_text(
            &self.folder.name,
            Rect::new(title_left, 5.0, title_right, header_h),
            &title_style,
        );

        canvas.fill_rect(
            Rect::from_xywh(0.0, header_h - 1.0, card_w, 1.0),
            Color::from_rgba8(255, 255, 255, 0x33),
        );
    }

    fn paint_items(&self, canvas: &mut Canvas<'_>) {
        let count = self
            .folder
            .items
            .len()
            .min(self.geometry.grid.page_size().max(0) as usize);
        if count == 0 {
            let grid_top = (PopupMetrics::HEADER_HEIGHT + PopupMetrics::GRID_TOP_GAP) as f32;
            let grid_h = self.geometry.visible_rows as f32 * PopupMetrics::CELL_HEIGHT as f32;
            let title_style = TextStyle {
                font_size: 22.0,
                semi_bold: true,
                display_font: false,
                color: Color::WHITE,
                align: TextAlign::Center,
                vertical_center: false,
                wrap: false,
                line_height: None,
                shadow_opacity: 0.6,
            };
            let body_style = TextStyle {
                font_size: 16.0,
                semi_bold: false,
                display_font: false,
                color: Color::WHITE,
                align: TextAlign::Center,
                vertical_center: false,
                wrap: true,
                line_height: None,
                shadow_opacity: 0.6,
            };
            let center_y = grid_top + (grid_h - 60.0) / 2.0;
            canvas.draw_text(
                "This folder is empty",
                Rect::from_xywh(24.0, center_y, self.geometry.design_width - 48.0, 32.0),
                &title_style,
            );
            canvas.draw_text(
                "Drop shortcuts or files here, or add them from a menu.",
                Rect::from_xywh(
                    24.0,
                    center_y + 34.0,
                    self.geometry.design_width - 48.0,
                    48.0,
                ),
                &body_style,
            );
            return;
        }

        let icon_size = self.appearance.icon_size as f32;
        let low_res_size = self.appearance.low_resolution_icon_size as f32;
        let label_style = TextStyle {
            font_size: 20.0,
            semi_bold: false,
            display_font: false,
            color: Color::WHITE,
            align: TextAlign::Center,
            vertical_center: false,
            wrap: true,
            line_height: Some(LABEL_LINE_HEIGHT),
            shadow_opacity: 0.55,
        };

        for idx in 0..count {
            let item = &self.folder.items[idx];
            let cell = self.geometry.item_cell_design_rect(idx);
            let plate = Rect::new(
                cell.left + 10.0,
                cell.top,
                cell.right - 10.0,
                cell.bottom - 4.0,
            );

            if self.pressed_item == Some(idx) {
                canvas.fill_rounded_rect(plate, 24.0, Color::from_rgba8(255, 255, 255, 0x1A));
                canvas.draw_rounded_rect(plate, 24.0, Color::from_rgba8(255, 255, 255, 0x52), 1.0);
            } else if self.hovered_item == Some(idx) {
                canvas.fill_rounded_rect(plate, 24.0, Color::from_rgba8(255, 255, 255, 0x2E));
                canvas.draw_rounded_rect(plate, 24.0, Color::from_rgba8(255, 255, 255, 0x52), 1.0);
            }

            let icon_left = cell.left + (cell.width() - icon_size) / 2.0;
            let icon_top = cell.top + 10.0;
            let icon_host = Rect::from_xywh(icon_left, icon_top, icon_size, icon_size);

            if let Some(icon) = self.icons.get(&item.id) {
                if icon.is_low_res {
                    paint_icon_tile_backdrop(canvas, icon_host);
                    let inset = (icon_size - low_res_size) / 2.0;
                    let small = Rect::from_xywh(
                        icon_host.left + inset,
                        icon_host.top + inset,
                        low_res_size,
                        low_res_size,
                    );
                    canvas.draw_bgra_bitmap(
                        &icon.pixels,
                        icon.width,
                        icon.height,
                        icon.width * 4,
                        small,
                        None,
                        1.0,
                    );
                } else {
                    canvas.draw_bgra_bitmap(
                        &icon.pixels,
                        icon.width,
                        icon.height,
                        icon.width * 4,
                        icon_host,
                        None,
                        1.0,
                    );
                }
            } else {
                self.paint_generic_icon(canvas, icon_host, item.item_type);
            }

            let label_left = cell.left + (cell.width() - LABEL_WIDTH) / 2.0;
            let label_top = icon_top + icon_size + 9.0;
            let label_rect =
                Rect::from_xywh(label_left, label_top, LABEL_WIDTH, LABEL_LINE_HEIGHT * 2.0);
            canvas.draw_text(&item.display_name, label_rect, &label_style);
        }
    }

    fn paint_generic_icon(&self, canvas: &mut Canvas<'_>, host: Rect, kind: FolderItemType) {
        paint_icon_tile_backdrop(canvas, host);
        match kind {
            FolderItemType::Url => {
                let s = (host.width() * 0.48) / 24.0;
                let tx = host.left + (host.width() - 24.0 * s) / 2.0;
                let ty = host.top + (host.height() - 24.0 * s) / 2.0;
                canvas.with_transform(
                    Transform2D::scale(s, s).then(Transform2D::translate(tx, ty)),
                    |c| {
                        c.stroke_path(
                            self.fallback_globe_path,
                            &Brush::Solid(Color::WHITE.with_alpha(0.9)),
                            1.8,
                            true,
                        );
                    },
                );
            }
            FolderItemType::Folder => {
                let s = (host.width() * 0.85) / 64.0;
                let tx = host.left + (host.width() - 64.0 * s) / 2.0;
                let ty = host.top + (host.height() - 64.0 * s) / 2.0;
                canvas.with_transform(
                    Transform2D::scale(s, s).then(Transform2D::translate(tx, ty)),
                    |c| {
                        c.fill_path(
                            self.fallback_folder_path,
                            &Brush::Solid(Color::WHITE.with_alpha(0.9)),
                        );
                    },
                );
            }
            _ => {
                let s = (host.width() * 0.85) / 64.0;
                let tx = host.left + (host.width() - 64.0 * s) / 2.0;
                let ty = host.top + (host.height() - 64.0 * s) / 2.0;
                canvas.with_transform(
                    Transform2D::scale(s, s).then(Transform2D::translate(tx, ty)),
                    |c| {
                        c.fill_path(
                            self.fallback_doc_path,
                            &Brush::Solid(Color::WHITE.with_alpha(0.9)),
                        );
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gf_core::config::ConfigurationManager;
    use gf_core::glass::FrostSettings;
    use gf_win::message_window::send_message;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };

    use super::*;

    fn work_folder() -> FolderDef {
        ConfigurationManager::create_default_folders()
            .folders
            .into_iter()
            .find(|f| f.id == "work")
            .unwrap()
    }

    fn pack_xy(x: i32, y: i32) -> LPARAM {
        LPARAM(((y as isize & 0xFFFF) << 16) | (x as isize & 0xFFFF))
    }

    #[test]
    fn popup_geometry_uses_size_scale_0_7_and_places_beside_anchor() {
        let work_area = RectInt::new(0, 0, 1920, 1040);
        let anchor = RectInt::new(120, 120, 146, 126);
        let geom = PopupGeometry::compute(3, PopupGrid::DEFAULT, anchor, work_area, 1.0);

        assert_eq!(geom.visible_rows, 1);
        assert!((geom.fit_scale - 0.7).abs() < 1e-6);
        assert_eq!(geom.design_width, 864.0);
        assert_eq!(geom.design_height, 360.0);
        assert!(geom.card_screen_px.left >= anchor.right());
        assert_eq!(
            geom.window_x,
            geom.card_screen_px.left - SHADOW_MARGIN as i32
        );
        assert_eq!(
            geom.window_y,
            geom.card_screen_px.top - SHADOW_MARGIN as i32
        );
    }

    #[test]
    fn minimal_popup_renders_and_closes_on_escape_deactivate_and_close_button() {
        let work = work_folder();
        let work_area = RectInt::new(0, 0, 1920, 1040);
        let anchor = RectInt::new(120, 120, 146, 126);
        let geom =
            PopupGeometry::compute(work.items.len(), PopupGrid::DEFAULT, anchor, work_area, 1.0);

        let bg = vec![180u8; 640 * 400 * 4];
        let snap = BackdropSnapshot::from_pixels(
            &bg,
            640,
            400,
            geom.card_screen_px,
            1.0,
            FrostSettings::DEFAULT_BLUR_RADIUS,
            false,
        );

        let closes = Arc::new(AtomicUsize::new(0));
        let closes_cb = Arc::clone(&closes);
        let popup = FolderPopup::new(work.clone(), geom, GlassAppearance::default(), Some(snap))
            .with_callbacks(
                move || {
                    closes_cb.fetch_add(1, Ordering::SeqCst);
                },
                |_| {},
            );

        let mut opts = WindowOptions::new(
            "popup-test",
            20_000,
            20_000,
            geom.window_width_dips,
            geom.window_height_dips,
        );
        opts.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = LayeredWindow::new(opts, popup).unwrap();

        let (pw, ph) = window.size_pixels();
        assert_eq!(
            window.alpha_at(0, 0),
            Some(0),
            "corner outside shadow is clear"
        );
        assert_eq!(
            window.alpha_at(pw / 2, ph / 2),
            Some(255),
            "popup glass card centre is opaque"
        );

        // Escape triggers close callback once.
        send_message(
            window.hwnd(),
            WM_KEYDOWN,
            WPARAM(VK_ESCAPE as usize),
            LPARAM(0),
        );
        assert_eq!(closes.load(Ordering::SeqCst), 1);

        // Second close event (deactivation) is idempotent.
        send_message(
            window.hwnd(),
            WM_ACTIVATE,
            WPARAM(WA_INACTIVE as usize),
            LPARAM(0),
        );
        assert_eq!(closes.load(Ordering::SeqCst), 1);

        // Separate popup verifies clicking the close button triggers close.
        let closes2 = Arc::new(AtomicUsize::new(0));
        let closes2_cb = Arc::clone(&closes2);
        let popup2 = FolderPopup::new(work, geom, GlassAppearance::default(), None).with_callbacks(
            move || {
                closes2_cb.fetch_add(1, Ordering::SeqCst);
            },
            |_| {},
        );
        let window2 = LayeredWindow::new(opts, popup2).unwrap();
        let scale = window2.dpi() as f32 / 96.0;
        let close_rect = geom.close_button_design_rect();
        let cx = ((geom.card_dips.left
            + (close_rect.left + close_rect.right) * 0.5 * geom.fit_scale)
            * scale)
            .round() as i32;
        let cy = ((geom.card_dips.top
            + (close_rect.top + close_rect.bottom) * 0.5 * geom.fit_scale)
            * scale)
            .round() as i32;
        send_message(window2.hwnd(), WM_LBUTTONDOWN, WPARAM(0), pack_xy(cx, cy));
        send_message(window2.hwnd(), WM_LBUTTONUP, WPARAM(0), pack_xy(cx, cy));
        assert_eq!(closes2.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn clicking_an_item_records_launch_with_fake_launcher_and_closes_popup() {
        use std::sync::Mutex;

        use gf_core::launch::{FakeLauncher, launch_item};

        let work = work_folder();
        let work_area = RectInt::new(0, 0, 1920, 1040);
        let anchor = RectInt::new(120, 120, 146, 126);
        let geom =
            PopupGeometry::compute(work.items.len(), PopupGrid::DEFAULT, anchor, work_area, 1.0);

        let closes = Arc::new(AtomicUsize::new(0));
        let fake = Arc::new(Mutex::new(FakeLauncher::new()));
        let closes_cb = Arc::clone(&closes);
        let fake_cb = Arc::clone(&fake);

        let popup = FolderPopup::new(work.clone(), geom, GlassAppearance::default(), None)
            .with_callbacks(
                move || {
                    closes_cb.fetch_add(1, Ordering::SeqCst);
                },
                move |item| {
                    let mut launcher = fake_cb.lock().unwrap();
                    launch_item(&mut *launcher, &item);
                },
            );

        let mut opts = WindowOptions::new(
            "popup-launch-test",
            20_000,
            20_000,
            geom.window_width_dips,
            geom.window_height_dips,
        );
        opts.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = LayeredWindow::new(opts, popup).unwrap();
        let scale = window.dpi() as f32 / 96.0;

        // Click the first item cell ("File Explorer").
        let cell = geom.item_cell_design_rect(0);
        let ix = ((geom.card_dips.left + (cell.left + cell.right) * 0.5 * geom.fit_scale) * scale)
            .round() as i32;
        let iy = ((geom.card_dips.top + (cell.top + cell.bottom) * 0.5 * geom.fit_scale) * scale)
            .round() as i32;
        send_message(window.hwnd(), WM_LBUTTONDOWN, WPARAM(0), pack_xy(ix, iy));
        send_message(window.hwnd(), WM_LBUTTONUP, WPARAM(0), pack_xy(ix, iy));

        assert_eq!(closes.load(Ordering::SeqCst), 1);
        let recorded = fake.lock().unwrap();
        assert_eq!(recorded.requests().len(), 1);
        assert_eq!(recorded.requests()[0].file_name, "explorer.exe");
    }
}
