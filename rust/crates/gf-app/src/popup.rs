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

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gf_core::layout::RectInt;
use gf_core::model::{
    AnimationCategory, AnimationSettings, FolderDef, FolderItem, FolderItemType, GlassAppearance,
};
use gf_core::popup::{
    PopupGrid, PopupMetrics, PopupMove, PopupNavigation, PopupPaging, PopupPlacement,
};
use gf_ui::anim::{ANIM_TICK_MS, ANIM_TIMER_ID, AnimationService, Animator, Ease, Track};
use gf_ui::geometry::{PathData, folder_glyphs, icons};
use gf_ui::glass::card::{GlassCard, SHADOW_MARGIN};
use gf_ui::glass::snapshot::BackdropSnapshot;
use gf_ui::graphics::{Brush, Canvas, Color, GradientStop, Rect, Transform2D};
use gf_ui::text::{TextAlign, TextStyle};
use gf_ui::window::{
    CursorKind, LayeredWindow, MouseButton, WindowContext, WindowHandler, WindowOptions,
};
use gf_win::desktop::monitor_for_rect;
use gf_win::native_menu::{NativeMenuItem, show_popup_menu};
use windows::Win32::UI::WindowsAndMessaging::{WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP};
use windows::core::Result as WinResult;

use crate::tile::FolderIconView;

/// Virtual-key codes handled by `FolderPopup::key_down`.
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_PRIOR: u32 = 0x21; // PageUp
const VK_NEXT: u32 = 0x22; // PageDown
const VK_END: u32 = 0x23;
const VK_HOME: u32 = 0x24;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;

/// Mouse wheel delta per page turn (`FolderPopup.WheelNotch = 120`).
const WHEEL_NOTCH: i32 = 120;

/// Animation track keys for `FolderPopup`.
const MORE_BTN_TRACK_KEY: u64 = 10;
const PAGE_OFFSET_TRACK_KEY: u64 = 11;
const PAGE_OPACITY_TRACK_KEY: u64 = 12;
const CARD_TOP_TRACK_KEY: u64 = 13;
const CARD_HEIGHT_TRACK_KEY: u64 = 14;
const CARD_SCALE_TRACK_KEY: u64 = 15;
const CARD_OPACITY_TRACK_KEY: u64 = 16;
const SHIMMER_TRACK_KEY: u64 = 17;
const ITEM_PRESS_TRACK_BASE: u64 = 1_000;

/// Scale applied to an item icon while pressed (`FolderPopup.xaml.cs` line 482).
const ITEM_PRESS_SCALE: f64 = 0.94;
const ITEM_PRESS_DURATION_MS: f64 = 90.0;

/// Native card-menu command IDs (temporary until R7.1's glass context menu).
const CARD_MENU_ADD_ITEMS: u32 = 1;
const CARD_MENU_TOGGLE_EXPAND: u32 = 2;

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

    /// Computes stage window and card geometry for a popup that may expand from
    /// `base_grid` to `base_grid.expanded()`, sizing the layered window once so
    /// expand/collapse animations glide smoothly without recapturing the backdrop.
    pub fn compute_for_stage(
        item_count: usize,
        base_grid: PopupGrid,
        expanded: bool,
        anchor_px: RectInt,
        work_area_px: RectInt,
        monitor_bounds_px: RectInt,
        dpi_scale: f64,
    ) -> Self {
        let active_grid = if expanded {
            base_grid.expanded()
        } else {
            base_grid
        };
        let visible_rows = PopupPaging::visible_rows(item_count as i32, active_grid);
        let (card_screen_px, design_w, design_h, fit) = Self::place_card_for_grid(
            visible_rows,
            active_grid,
            anchor_px,
            work_area_px,
            dpi_scale,
        );

        let largest_grid = if item_count as i32 > base_grid.page_size() {
            base_grid.expanded()
        } else {
            base_grid
        };
        let largest_rows = PopupPaging::visible_rows(item_count as i32, largest_grid);
        let (largest_card_px, _, _, _) = Self::place_card_for_grid(
            largest_rows,
            largest_grid,
            anchor_px,
            work_area_px,
            dpi_scale,
        );

        let content = rect_union(rect_union(card_screen_px, largest_card_px), anchor_px);
        let margin_px = (f64::from(SHADOW_MARGIN) * dpi_scale).round_ties_even() as i32;
        let left = (content.left - margin_px).max(monitor_bounds_px.left);
        let mut top = (content.top - margin_px).max(monitor_bounds_px.top);
        let right = (content.right() + margin_px).min(monitor_bounds_px.right());
        let bottom = (content.bottom() + margin_px).min(monitor_bounds_px.bottom());

        // Windows treats a topmost window that fills a monitor as full-screen
        // and hides the taskbar (`FolderPopup.PlaceWindow`).
        if left == monitor_bounds_px.left
            && top == monitor_bounds_px.top
            && right == monitor_bounds_px.right()
            && bottom == monitor_bounds_px.bottom()
        {
            top += 1;
        }

        let win_w_px = (right - left).max(1);
        let win_h_px = (bottom - top).max(1);
        let card_dips = Rect::from_xywh(
            (card_screen_px.left - left) as f32 / dpi_scale as f32,
            (card_screen_px.top - top) as f32 / dpi_scale as f32,
            card_screen_px.width as f32 / dpi_scale as f32,
            card_screen_px.height as f32 / dpi_scale as f32,
        );

        Self {
            grid: active_grid,
            visible_rows,
            fit_scale: fit as f32,
            dpi_scale,
            design_width: design_w as f32,
            design_height: design_h as f32,
            card_screen_px,
            window_x: left,
            window_y: top,
            window_width_dips: win_w_px as f32 / dpi_scale as f32,
            window_height_dips: win_h_px as f32 / dpi_scale as f32,
            card_dips,
        }
    }

    fn place_card_for_grid(
        rows: i32,
        grid: PopupGrid,
        anchor_px: RectInt,
        work_area_px: RectInt,
        dpi_scale: f64,
    ) -> (RectInt, f64, f64, f64) {
        let design_w = PopupMetrics::card_width(grid.columns);
        let design_h = PopupMetrics::card_height(rows);
        let fit = PopupMetrics::fit_scale(design_w, design_h, work_area_px, dpi_scale);
        let card_w_px = (design_w * fit * dpi_scale).round_ties_even().max(1.0) as i32;
        let card_h_px = (design_h * fit * dpi_scale).round_ties_even().max(1.0) as i32;
        let card_px =
            PopupPlacement::place(anchor_px, work_area_px, card_w_px, card_h_px, dpi_scale);
        (card_px, design_w, design_h, fit)
    }

    /// Physical screen area to capture for the frosted backdrop, covering both
    /// the current card and the expanded card (plus 24 DIPs overscan) clamped to
    /// `monitor_bounds_px`.
    pub fn capture_area_for_stage(
        &self,
        item_count: usize,
        base_grid: PopupGrid,
        anchor_px: RectInt,
        work_area_px: RectInt,
        monitor_bounds_px: RectInt,
    ) -> RectInt {
        let largest_grid = if item_count as i32 > base_grid.page_size() {
            base_grid.expanded()
        } else {
            base_grid
        };
        let largest_rows = PopupPaging::visible_rows(item_count as i32, largest_grid);
        let (largest_px, _, _, _) = Self::place_card_for_grid(
            largest_rows,
            largest_grid,
            anchor_px,
            work_area_px,
            self.dpi_scale,
        );
        let area = rect_union(largest_px, self.card_screen_px);
        let overscan = (CAPTURE_OVERSCAN_DIP * self.dpi_scale).round_ties_even() as i32;
        let left = (area.left - overscan).max(monitor_bounds_px.left);
        let top = (area.top - overscan).max(monitor_bounds_px.top);
        let right = (area.right() + overscan).min(monitor_bounds_px.right());
        let bottom = (area.bottom() + overscan).min(monitor_bounds_px.bottom());
        RectInt::new(left, top, (right - left).max(1), (bottom - top).max(1))
    }

    /// Physical screen area to capture for the frosted backdrop, expanding
    /// [`Self::card_screen_px`] by 24 DIPs and clamping to `monitor_bounds_px`.
    #[allow(dead_code)]
    pub fn capture_area(&self, monitor_bounds_px: RectInt) -> RectInt {
        let overscan = (CAPTURE_OVERSCAN_DIP * self.dpi_scale).round_ties_even() as i32;
        let left = (self.card_screen_px.left - overscan).max(monitor_bounds_px.left);
        let top = (self.card_screen_px.top - overscan).max(monitor_bounds_px.top);
        let right = (self.card_screen_px.right() + overscan).min(monitor_bounds_px.right());
        let bottom = (self.card_screen_px.bottom() + overscan).min(monitor_bounds_px.bottom());
        RectInt::new(left, top, (right - left).max(1), (bottom - top).max(1))
    }

    /// Close button rectangle in `PopupMetrics` design space (`44 x 44` at top-right,
    /// `Margin="0,5,31,0"` vertically centred inside `HeaderRow`).
    pub fn close_button_design_rect(&self) -> Rect {
        let top = (PopupMetrics::HEADER_HEIGHT as f32 + 5.0 - 44.0) / 2.0;
        Rect::from_xywh(self.design_width - 31.0 - 44.0, top, 44.0, 44.0)
    }

    /// Expand/collapse button rectangle in `PopupMetrics` design space (`44 x 44`,
    /// `20`-unit right margin before Close).
    pub fn expand_button_design_rect(&self) -> Rect {
        let close = self.close_button_design_rect();
        Rect::from_xywh(close.left - 20.0 - 44.0, close.top, 44.0, 44.0)
    }

    /// Vertical 1 × 30 header divider between `BtnMore` and `BtnExpand`
    /// (`Margin="0,0,29,0"` before Expand).
    pub fn header_divider_design_rect(&self) -> Rect {
        let expand = self.expand_button_design_rect();
        let top = (PopupMetrics::HEADER_HEIGHT as f32 + 5.0 - 30.0) / 2.0;
        Rect::from_xywh(expand.left - 29.0 - 1.0, top, 1.0, 30.0)
    }

    /// "…" (`BtnMore`) menu button rectangle in `PopupMetrics` design space
    /// (`44 x 44`, `12`-unit right margin before the vertical divider).
    pub fn more_button_design_rect(&self) -> Rect {
        let divider = self.header_divider_design_rect();
        let close = self.close_button_design_rect();
        Rect::from_xywh(divider.left - 12.0 - 44.0, close.top, 44.0, 44.0)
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

    /// Page-dot hit rectangle in `PopupMetrics` design space (`21 x 22` around
    /// each 10-unit dot, matching `Padding(5.5, 6, 5.5, 6)` in `FolderPopup.xaml.cs`).
    pub fn page_dot_design_rect(&self, page: usize, total_pages: usize) -> Rect {
        let dot_w = 21.0f32;
        let dot_h = 22.0f32;
        let total_w = dot_w * total_pages as f32;
        let start_x = (self.design_width - total_w) * 0.5;
        let footer_top = self.design_height - PopupMetrics::FOOTER_HEIGHT as f32;
        Rect::from_xywh(
            start_x + page as f32 * dot_w,
            footer_top + 10.0,
            dot_w,
            dot_h,
        )
    }

    /// Design-space bounding rectangle of `GridHost` (clipped during page slides).
    pub fn grid_host_design_rect(&self) -> Rect {
        let left = PopupMetrics::GRID_LEFT as f32;
        let top = (PopupMetrics::HEADER_HEIGHT + PopupMetrics::GRID_TOP_GAP) as f32;
        let width = self.grid.columns.max(1) as f32 * PopupMetrics::CELL_WIDTH as f32;
        let height = self.visible_rows.max(1) as f32 * PopupMetrics::CELL_HEIGHT as f32;
        Rect::from_xywh(left, top, width, height)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderButton {
    More,
    Expand,
    Close,
}

/// Interactive folder popup handler (`WindowHandler`).
pub struct FolderPopup {
    folder: FolderDef,
    base_grid: PopupGrid,
    anchor_px: RectInt,
    work_area_px: RectInt,
    monitor_bounds_px: RectInt,
    expanded: bool,
    current_page: i32,
    wheel_delta: i32,
    geometry: PopupGeometry,
    /// Animated card top & height in window DIPs during expand/collapse (`WindowTransition`).
    anim_card_top_dips: f32,
    anim_card_height_dips: f32,
    /// Page slide X offset in design units and fade opacity (`PageTransition`).
    page_offset_x: f32,
    page_opacity: f32,
    /// Open/close card scale & opacity (`FolderOpenClose`).
    card_scale: f32,
    card_opacity: f32,
    /// Per-slot icon press scale (`ItemPress`, 0.94 when pressed, 1.0 at rest).
    item_press_scales: HashMap<usize, f32>,
    is_closing: bool,
    close_done: Rc<Cell<bool>>,
    appearance: GlassAppearance,
    card: GlassCard,
    header_icon: FolderIconView,
    close_path: PathData,
    expand_path: PathData,
    collapse_path: PathData,
    fallback_doc_path: PathData,
    fallback_folder_path: PathData,
    fallback_globe_path: PathData,
    icons: HashMap<String, PopupItemIcon>,
    header_hovered: bool,
    more_opacity: f32,
    animator: Animator,
    animations: AnimationService,
    hovered_header: Option<HeaderButton>,
    pressed_header: Option<HeaderButton>,
    hovered_item: Option<usize>,
    pressed_item: Option<usize>,
    focused_item: Option<usize>,
    hovered_dot: Option<usize>,
    pressed_dot: Option<usize>,
    is_showing_dialog: bool,
    closing_signaled: bool,
    on_close: Option<Box<dyn FnMut()>>,
    on_item_click: Option<Box<dyn FnMut(FolderItem)>>,
    on_add_items: Option<Box<dyn FnMut()>>,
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
        let default_work = RectInt::new(0, 0, 1920, 1040);
        let default_mon = RectInt::new(0, 0, 1920, 1080);
        Self {
            folder,
            base_grid: geometry.grid,
            anchor_px: geometry.card_screen_px,
            work_area_px: default_work,
            monitor_bounds_px: default_mon,
            expanded: false,
            current_page: 0,
            wheel_delta: 0,
            anim_card_top_dips: geometry.card_dips.top,
            anim_card_height_dips: geometry.card_dips.height(),
            page_offset_x: 0.0,
            page_opacity: 1.0,
            card_scale: 1.0,
            card_opacity: 1.0,
            item_press_scales: HashMap::new(),
            is_closing: false,
            close_done: Rc::new(Cell::new(false)),
            geometry,
            appearance,
            card,
            header_icon,
            close_path: PathData::parse(CLOSE_ICON_PATH).expect("valid close icon path"),
            expand_path: PathData::parse(icons::EXPAND).expect("valid expand icon path"),
            collapse_path: PathData::parse(icons::COLLAPSE).expect("valid collapse icon path"),
            fallback_doc_path: PathData::parse(folder_glyphs::DOCUMENT)
                .expect("valid document glyph path"),
            fallback_folder_path: PathData::parse(folder_glyphs::FOLDER)
                .expect("valid folder glyph path"),
            fallback_globe_path: PathData::parse(GLOBE_ICON_PATH).expect("valid globe icon path"),
            icons: HashMap::new(),
            header_hovered: false,
            more_opacity: 0.0,
            animator: Animator::new(),
            animations: AnimationService::new(),
            hovered_header: None,
            pressed_header: None,
            hovered_item: None,
            pressed_item: None,
            focused_item: None,
            hovered_dot: None,
            pressed_dot: None,
            is_showing_dialog: false,
            closing_signaled: false,
            on_close: None,
            on_item_click: None,
            on_add_items: None,
        }
    }

    /// Sets the anchor and monitor bounds used to recompute card layout on
    /// expand/collapse (`WindowTransition`).
    pub fn with_stage_bounds(
        mut self,
        anchor_px: RectInt,
        work_area_px: RectInt,
        monitor_bounds_px: RectInt,
    ) -> Self {
        self.anchor_px = anchor_px;
        self.work_area_px = work_area_px;
        self.monitor_bounds_px = monitor_bounds_px;
        self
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

    /// Configures animation settings (`AppSettings::animation`).
    pub fn with_animations(mut self, settings: AnimationSettings) -> Self {
        self.animations.set_settings(settings);
        self
    }

    /// Starts the popup open animation (`PopupOpen` from the anchor tile's
    /// centre) and the one-shot glass gloss `Shimmer` pulse.
    pub fn play_open(&mut self, ctx: &WindowContext) {
        self.animator.popup_open(
            &self.animations,
            CARD_SCALE_TRACK_KEY,
            CARD_OPACITY_TRACK_KEY,
            Some(ctx),
            None,
        );
        self.animator
            .shimmer(&self.animations, SHIMMER_TRACK_KEY, Some(ctx));
        self.card_scale = self.animator.value(CARD_SCALE_TRACK_KEY, 1.0) as f32;
        self.card_opacity = self.animator.value(CARD_OPACITY_TRACK_KEY, 1.0) as f32;
        self.card
            .set_gloss_opacity_scale(self.animator.value(SHIMMER_TRACK_KEY, 1.0) as f32);
        ctx.invalidate();
    }

    /// Closes the popup with the `PopupClose` shrink animation (or immediately
    /// when `FolderOpenClose` animations are off), ignoring further hits while
    /// shrinking.
    pub fn dismiss(&mut self, ctx: &WindowContext) {
        if self.is_closing || self.closing_signaled {
            return;
        }
        self.is_closing = true;
        self.hovered_header = None;
        self.pressed_header = None;
        self.hovered_item = None;
        self.pressed_item = None;
        self.hovered_dot = None;
        self.pressed_dot = None;

        if !self
            .animations
            .should_animate(AnimationCategory::FolderOpenClose)
        {
            self.signal_close();
            return;
        }

        self.close_done.set(false);
        let done = Rc::clone(&self.close_done);
        self.animator.popup_close(
            &self.animations,
            CARD_SCALE_TRACK_KEY,
            CARD_OPACITY_TRACK_KEY,
            Some(ctx),
            Some(Box::new(move || done.set(true))),
        );
        self.card_scale = self.animator.value(CARD_SCALE_TRACK_KEY, 1.0) as f32;
        self.card_opacity = self.animator.value(CARD_OPACITY_TRACK_KEY, 1.0) as f32;
        ctx.invalidate();
        if self.close_done.get() {
            self.signal_close();
        }
    }

    /// Anchor tile centre in window DIPs — the origin around which the card
    /// scales during `PopupOpen` / `PopupClose` (`FolderPopup.AnimationOrigin`).
    fn animation_origin_dips(&self) -> (f32, f32) {
        let scale = self.geometry.dpi_scale.max(0.01) as f32;
        let ax = (self.anchor_px.left as f32 + self.anchor_px.width as f32 * 0.5
            - self.geometry.window_x as f32)
            / scale;
        let ay = (self.anchor_px.top as f32 + self.anchor_px.height as f32 * 0.5
            - self.geometry.window_y as f32)
            / scale;
        (ax, ay)
    }

    fn set_item_press_scale(&mut self, local_idx: usize, pressed: bool, ctx: &WindowContext) {
        let key = ITEM_PRESS_TRACK_BASE + local_idx as u64;
        let current = self
            .item_press_scales
            .get(&local_idx)
            .copied()
            .unwrap_or(1.0);
        let target = if pressed { ITEM_PRESS_SCALE } else { 1.0 };
        self.animator.scale(
            &self.animations,
            key,
            (f64::from(current), target),
            ITEM_PRESS_DURATION_MS,
            AnimationCategory::ItemPress,
            Some(ctx),
        );
        let next = self.animator.value(key, target) as f32;
        if (next - 1.0).abs() < 0.0005 && !pressed {
            self.item_press_scales.remove(&local_idx);
        } else {
            self.item_press_scales.insert(local_idx, next);
        }
        ctx.invalidate();
    }

    #[cfg(test)]
    pub fn card_scale(&self) -> f32 {
        self.card_scale
    }

    #[cfg(test)]
    pub fn card_opacity(&self) -> f32 {
        self.card_opacity
    }

    #[cfg(test)]
    pub fn gloss_opacity_scale(&self) -> f32 {
        self.card.gloss_opacity_scale()
    }

    #[cfg(test)]
    pub fn item_press_scale(&self, local_idx: usize) -> f32 {
        self.item_press_scales
            .get(&local_idx)
            .copied()
            .unwrap_or(1.0)
    }

    #[cfg(test)]
    pub fn is_closing(&self) -> bool {
        self.is_closing
    }

    /// Registers a callback invoked when the user chooses "Add items…" from
    /// the header "…" menu or card context menu.
    #[allow(dead_code)] // Wired in Phase 6 pickers and tests.
    pub fn with_on_add_items(mut self, callback: impl FnMut() + 'static) -> Self {
        self.on_add_items = Some(Box::new(callback));
        self
    }

    /// Active grid (base or expanded +1 row).
    pub fn active_grid(&self) -> PopupGrid {
        if self.expanded {
            self.base_grid.expanded()
        } else {
            self.base_grid
        }
    }

    /// Total number of pages for the current grid.
    pub fn total_pages(&self) -> i32 {
        PopupPaging::total_pages(
            self.folder.items.len() as i32,
            self.active_grid().page_size(),
        )
    }

    /// Current zero-based page index.
    #[cfg(test)]
    pub fn current_page(&self) -> i32 {
        self.current_page
    }

    /// Currently keyboard-focused local item index on the active page.
    #[cfg(test)]
    pub fn focused_item(&self) -> Option<usize> {
        self.focused_item
    }

    /// Current rendered card rectangle in window DIPs (animated during expand/collapse).
    fn current_card_dips(&self) -> Rect {
        Rect::from_xywh(
            self.geometry.card_dips.left,
            self.anim_card_top_dips,
            self.geometry.card_dips.width(),
            self.anim_card_height_dips,
        )
    }

    /// Screen rectangle matching [`Self::current_card_dips`] so `GlassCard`
    /// keeps the frosted backdrop aligned during expand/collapse animations.
    fn current_card_screen_px(&self) -> RectInt {
        let scale = self.geometry.dpi_scale;
        let card = self.current_card_dips();
        RectInt::new(
            self.geometry.window_x + (f64::from(card.left) * scale).round_ties_even() as i32,
            self.geometry.window_y + (f64::from(card.top) * scale).round_ties_even() as i32,
            (f64::from(card.width()) * scale).round_ties_even().max(1.0) as i32,
            (f64::from(card.height()) * scale)
                .round_ties_even()
                .max(1.0) as i32,
        )
    }

    /// First global item index on the active page and number of visible items.
    fn page_slice(&self) -> (usize, usize) {
        let total = self.folder.items.len();
        if total == 0 {
            return (0, 0);
        }
        let page_size = self.active_grid().page_size().max(1) as usize;
        let page = PopupPaging::clamp_page(self.current_page, total as i32, page_size as i32).max(0)
            as usize;
        let start = page * page_size;
        let count = total.saturating_sub(start).min(page_size);
        (start, count)
    }

    /// True when the folder has more items than fit on one unexpanded page
    /// (`FolderPopup.CanExpand`).
    pub fn can_expand(&self) -> bool {
        self.folder.items.len() as i32 > self.base_grid.page_size()
    }

    /// True when the popup is currently showing the expanded extra row.
    #[cfg(test)]
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    /// Current rendered opacity of the header "…" (`BtnMore`) button (`0.0..=1.0`).
    #[cfg(test)]
    pub fn more_button_opacity(&self) -> f32 {
        self.more_opacity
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
        let can_expand = self.can_expand();
        let total_pages = self.total_pages().max(1) as usize;
        let current_page = self.current_page.max(0) as usize;
        let (page_start, page_count) = self.page_slice();
        let card = &mut self.card;
        let view = PopupContentView {
            folder: &self.folder,
            geometry: self.geometry,
            appearance: &self.appearance,
            header_icon: &self.header_icon,
            close_path: &self.close_path,
            expand_path: &self.expand_path,
            collapse_path: &self.collapse_path,
            fallback_doc_path: &self.fallback_doc_path,
            fallback_folder_path: &self.fallback_folder_path,
            fallback_globe_path: &self.fallback_globe_path,
            icons: &self.icons,
            expanded: self.expanded,
            can_expand,
            page_start,
            page_count,
            current_page,
            total_pages,
            page_offset_x: self.page_offset_x,
            page_opacity: self.page_opacity,
            more_opacity: self.more_opacity,
            hovered_header: self.hovered_header,
            pressed_header: self.pressed_header,
            hovered_item: self.hovered_item,
            pressed_item: self.pressed_item,
            focused_item: self.focused_item,
            item_press_scales: &self.item_press_scales,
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
        animations: AnimationSettings,
        anchor_px: RectInt,
        on_close: impl FnMut() + 'static,
        on_item_click: impl FnMut(FolderItem) + 'static,
    ) -> WinResult<LayeredWindow> {
        let (work_area, monitor_bounds, dpi_scale) = monitor_for_rect(anchor_px);
        let geometry = PopupGeometry::compute_for_stage(
            folder.items.len(),
            grid,
            false,
            anchor_px,
            work_area,
            monitor_bounds,
            dpi_scale,
        );

        let snapshot = if BackdropSnapshot::is_glass_allowed() {
            BackdropSnapshot::capture(
                geometry.capture_area_for_stage(
                    folder.items.len(),
                    grid,
                    anchor_px,
                    work_area,
                    monitor_bounds,
                ),
                dpi_scale,
                appearance.blur_radius,
                false,
            )
        } else {
            None
        };

        let title = format!("GlassFolders – {}", folder.name);
        let popup = Self::new(folder, geometry, appearance, snapshot)
            .with_stage_bounds(anchor_px, work_area, monitor_bounds)
            .with_animations(animations)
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
        let _ = window.with_handler_ctx::<Self, _>(|p, ctx| p.play_open(ctx));
        Ok(window)
    }

    fn visible_item_count(&self) -> usize {
        self.page_slice().1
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

    fn hit_header_button(&self, dx: f32, dy: f32) -> Option<HeaderButton> {
        if rect_contains(self.geometry.close_button_design_rect(), dx, dy) {
            Some(HeaderButton::Close)
        } else if rect_contains(self.geometry.expand_button_design_rect(), dx, dy) {
            (self.can_expand() || self.expanded).then_some(HeaderButton::Expand)
        } else if rect_contains(self.geometry.more_button_design_rect(), dx, dy) {
            Some(HeaderButton::More)
        } else {
            None
        }
    }

    fn set_header_hovered(&mut self, hovered: bool, ctx: &WindowContext) {
        if self.header_hovered == hovered {
            return;
        }
        self.header_hovered = hovered;
        let target = if hovered { 1.0 } else { 0.0 };
        if self.animations.should_animate(AnimationCategory::TileHover) {
            self.animator.fade(
                &self.animations,
                MORE_BTN_TRACK_KEY,
                (f64::from(self.more_opacity), f64::from(target)),
                120.0,
                AnimationCategory::TileHover,
                Some(ctx),
            );
        } else {
            self.more_opacity = target;
            self.animator
                .set_immediate(MORE_BTN_TRACK_KEY, f64::from(target), Some(ctx));
        }
        ctx.invalidate();
    }

    fn go_to_page(&mut self, page: i32, animate: bool, ctx: &WindowContext) {
        let target = PopupPaging::clamp_page(
            page,
            self.folder.items.len() as i32,
            self.active_grid().page_size(),
        );
        if target == self.current_page {
            return;
        }
        let direction = (target - self.current_page).signum();
        self.current_page = target;
        self.hovered_item = None;
        self.pressed_item = None;
        self.item_press_scales.clear();
        if let Some(focused) = self.focused_item {
            let count = self.visible_item_count();
            self.focused_item = if count == 0 {
                None
            } else {
                Some(focused.min(count - 1))
            };
        }
        if animate {
            self.animator.page_in(
                &self.animations,
                PAGE_OFFSET_TRACK_KEY,
                PAGE_OPACITY_TRACK_KEY,
                direction,
                Some(ctx),
            );
            self.page_offset_x = self.animator.value(PAGE_OFFSET_TRACK_KEY, 0.0) as f32;
            self.page_opacity = self.animator.value(PAGE_OPACITY_TRACK_KEY, 1.0) as f32;
        } else {
            self.page_offset_x = 0.0;
            self.page_opacity = 1.0;
            self.animator
                .set_immediate(PAGE_OFFSET_TRACK_KEY, 0.0, Some(ctx));
            self.animator
                .set_immediate(PAGE_OPACITY_TRACK_KEY, 1.0, Some(ctx));
        }
        ctx.invalidate();
    }

    fn toggle_expanded(&mut self, ctx: &WindowContext) {
        if !self.can_expand() && !self.expanded {
            return;
        }
        let first_visible = self.current_page * self.active_grid().page_size();
        self.expanded = !self.expanded;
        let new_grid = self.active_grid();
        self.current_page = PopupPaging::page_of_item(first_visible, new_grid.page_size());
        self.apply_layout_change(true, ctx);
    }

    fn apply_layout_change(&mut self, animate: bool, ctx: &WindowContext) {
        let from_top = self.anim_card_top_dips;
        let from_height = self.anim_card_height_dips;

        let new_geom = PopupGeometry::compute_for_stage(
            self.folder.items.len(),
            self.base_grid,
            self.expanded,
            self.anchor_px,
            self.work_area_px,
            self.monitor_bounds_px,
            self.geometry.dpi_scale,
        );
        // Keep the existing stage window origin so card_dips aligns cleanly inside it.
        let card_left = (new_geom.card_screen_px.left - self.geometry.window_x) as f32
            / self.geometry.dpi_scale as f32;
        let card_top = (new_geom.card_screen_px.top - self.geometry.window_y) as f32
            / self.geometry.dpi_scale as f32;
        let card_w = new_geom.card_screen_px.width as f32 / self.geometry.dpi_scale as f32;
        let card_h = new_geom.card_screen_px.height as f32 / self.geometry.dpi_scale as f32;

        self.geometry.grid = new_geom.grid;
        self.geometry.visible_rows = new_geom.visible_rows;
        self.geometry.fit_scale = new_geom.fit_scale;
        self.geometry.design_width = new_geom.design_width;
        self.geometry.design_height = new_geom.design_height;
        self.geometry.card_screen_px = new_geom.card_screen_px;
        self.geometry.card_dips = Rect::from_xywh(card_left, card_top, card_w, card_h);

        let count = self.visible_item_count();
        if let Some(focused) = self.focused_item {
            self.focused_item = if count == 0 {
                None
            } else {
                Some(focused.min(count - 1))
            };
        }

        if animate
            && self
                .animations
                .should_animate(AnimationCategory::WindowTransition)
        {
            let dur = self
                .animations
                .duration_ms(200.0, AnimationCategory::WindowTransition);
            self.animator.start(
                CARD_TOP_TRACK_KEY,
                Track::new(
                    f64::from(from_top),
                    f64::from(card_top),
                    dur,
                    Ease::CubicOut,
                ),
                Some(ctx),
            );
            self.animator.start(
                CARD_HEIGHT_TRACK_KEY,
                Track::new(
                    f64::from(from_height),
                    f64::from(card_h),
                    dur,
                    Ease::CubicOut,
                ),
                Some(ctx),
            );
        } else {
            self.anim_card_top_dips = card_top;
            self.anim_card_height_dips = card_h;
            self.animator
                .set_immediate(CARD_TOP_TRACK_KEY, f64::from(card_top), Some(ctx));
            self.animator
                .set_immediate(CARD_HEIGHT_TRACK_KEY, f64::from(card_h), Some(ctx));
        }
        ctx.invalidate();
    }

    fn hit_page_dot(&self, dx: f32, dy: f32) -> Option<usize> {
        let total = self.total_pages();
        if total <= 1 {
            return None;
        }
        let total_u = total as usize;
        (0..total_u)
            .find(|&p| rect_contains(self.geometry.page_dot_design_rect(p, total_u), dx, dy))
    }

    fn try_move_item_focus(&mut self, vk: u32, ctx: &WindowContext) -> bool {
        let Some(local_idx) = self.focused_item else {
            return false;
        };
        let mv = match vk {
            VK_LEFT => PopupMove::Left,
            VK_RIGHT => PopupMove::Right,
            VK_UP => PopupMove::Up,
            VK_DOWN => PopupMove::Down,
            VK_HOME => PopupMove::Home,
            VK_END => PopupMove::End,
            _ => return false,
        };
        let page_size = self.active_grid().page_size();
        let page_start = self.current_page * page_size;
        let target = PopupNavigation::move_focus(
            page_start + local_idx as i32,
            mv,
            self.active_grid().columns,
            page_size,
            self.folder.items.len() as i32,
            page_start,
        );
        let target_local = (target - page_start) as usize;
        let count = self.visible_item_count();
        if target_local != local_idx && target_local < count {
            self.focused_item = Some(target_local);
            ctx.invalidate();
        }
        true
    }

    fn show_card_menu(&mut self, ctx: &WindowContext, screen_x: i32, screen_y: i32) {
        let expand_label = if self.expanded {
            "Show fewer"
        } else {
            "Show more"
        };
        let expand_enabled = self.can_expand() || self.expanded;
        let items = vec![
            NativeMenuItem::action(CARD_MENU_ADD_ITEMS, "Add items…"),
            NativeMenuItem::Action {
                id: CARD_MENU_TOGGLE_EXPAND,
                label: expand_label.to_owned(),
                checked: false,
                enabled: expand_enabled,
            },
        ];
        self.is_showing_dialog = true;
        let chosen = show_popup_menu(ctx.hwnd(), screen_x, screen_y, &items);
        self.is_showing_dialog = false;
        match chosen {
            Some(CARD_MENU_ADD_ITEMS) => {
                if let Some(cb) = self.on_add_items.as_mut() {
                    cb();
                }
            }
            Some(CARD_MENU_TOGGLE_EXPAND) => self.toggle_expanded(ctx),
            _ => {}
        }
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

fn rect_union(a: RectInt, b: RectInt) -> RectInt {
    let left = a.left.min(b.left);
    let top = a.top.min(b.top);
    let right = a.right().max(b.right());
    let bottom = a.bottom().max(b.bottom());
    RectInt::new(left, top, right - left, bottom - top)
}

impl WindowHandler for FolderPopup {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        if self.card_opacity <= 0.001 {
            return;
        }
        let card_rect = self.current_card_dips();
        let card_screen_px = self.current_card_screen_px();
        let (ax, ay) = self.animation_origin_dips();
        let card_scale = self.card_scale;
        let card_opacity = self.card_opacity;
        let can_expand = self.can_expand();
        let total_pages = self.total_pages().max(1) as usize;
        let current_page = self.current_page.max(0) as usize;
        let (page_start, page_count) = self.page_slice();
        let (win_w, win_h) = canvas.size_dips();
        let full_bounds = Rect::from_xywh(0.0, 0.0, win_w, win_h);
        // Split borrow so `self.card.paint` can invoke our content painter.
        let card = &mut self.card;
        let view = PopupContentView {
            folder: &self.folder,
            geometry: self.geometry,
            appearance: &self.appearance,
            header_icon: &self.header_icon,
            close_path: &self.close_path,
            expand_path: &self.expand_path,
            collapse_path: &self.collapse_path,
            fallback_doc_path: &self.fallback_doc_path,
            fallback_folder_path: &self.fallback_folder_path,
            fallback_globe_path: &self.fallback_globe_path,
            icons: &self.icons,
            expanded: self.expanded,
            can_expand,
            page_start,
            page_count,
            current_page,
            total_pages,
            page_offset_x: self.page_offset_x,
            page_opacity: self.page_opacity,
            more_opacity: self.more_opacity,
            hovered_header: self.hovered_header,
            pressed_header: self.pressed_header,
            hovered_item: self.hovered_item,
            pressed_item: self.pressed_item,
            focused_item: self.focused_item,
            item_press_scales: &self.item_press_scales,
        };
        let mut draw_card = |c: &mut Canvas<'_>| {
            if (card_scale - 1.0).abs() > 0.001 {
                let xform = Transform2D::translate(-ax, -ay)
                    .then(Transform2D::scale(card_scale, card_scale))
                    .then(Transform2D::translate(ax, ay));
                c.with_transform(xform, |scaled| {
                    let _ = card.paint(scaled, card_rect, card_screen_px, |cc, rect| {
                        view.paint(cc, rect);
                    });
                });
            } else {
                let _ = card.paint(c, card_rect, card_screen_px, |cc, rect| {
                    view.paint(cc, rect);
                });
            }
        };
        if card_opacity < 0.999 {
            canvas.with_opacity_layer(card_opacity, full_bounds, draw_card);
        } else {
            draw_card(canvas);
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> bool {
        if self.is_closing {
            return false;
        }
        // Only the rounded card itself catches clicks; the soft shadow margin
        // around it lets clicks pass through (and deactivate the popup).
        rect_contains(self.current_card_dips(), x, y)
    }

    fn cursor_at(&self, x: f32, y: f32) -> CursorKind {
        if let Some((dx, dy)) = self.geometry.dip_to_design(x, y)
            && (self.hit_header_button(dx, dy).is_some()
                || self.hit_item(dx, dy).is_some()
                || self.hit_page_dot(dx, dy).is_some())
        {
            return CursorKind::Hand;
        }
        CursorKind::Arrow
    }

    fn mouse_move(&mut self, ctx: &WindowContext, x: f32, y: f32) {
        let (in_header, new_header, new_item, new_dot) = match self.geometry.dip_to_design(x, y) {
            Some((dx, dy)) => {
                let in_header = dy >= 0.0 && dy < PopupMetrics::HEADER_HEIGHT as f32;
                if let Some(btn) = self.hit_header_button(dx, dy) {
                    (in_header, Some(btn), None, None)
                } else if let Some(dot) = self.hit_page_dot(dx, dy) {
                    (in_header, None, None, Some(dot))
                } else {
                    (in_header, None, self.hit_item(dx, dy), None)
                }
            }
            None => (false, None, None, None),
        };
        self.set_header_hovered(in_header, ctx);
        if let Some(pressed) = self.pressed_item
            && new_item != Some(pressed)
        {
            self.set_item_press_scale(pressed, false, ctx);
        }
        if new_header != self.hovered_header
            || new_item != self.hovered_item
            || new_dot != self.hovered_dot
        {
            self.hovered_header = new_header;
            self.hovered_item = new_item;
            self.hovered_dot = new_dot;
            ctx.invalidate();
        }
    }

    fn mouse_leave(&mut self, ctx: &WindowContext) {
        self.set_header_hovered(false, ctx);
        if let Some(pressed) = self.pressed_item {
            self.set_item_press_scale(pressed, false, ctx);
        }
        if self.hovered_header.is_some()
            || self.pressed_header.is_some()
            || self.hovered_item.is_some()
            || self.pressed_item.is_some()
            || self.hovered_dot.is_some()
            || self.pressed_dot.is_some()
        {
            self.hovered_header = None;
            self.pressed_header = None;
            self.hovered_item = None;
            self.pressed_item = None;
            self.hovered_dot = None;
            self.pressed_dot = None;
            ctx.invalidate();
        }
    }

    fn mouse_down(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        if self.is_closing || button != MouseButton::Left {
            return;
        }
        if let Some((dx, dy)) = self.geometry.dip_to_design(x, y) {
            if let Some(btn) = self.hit_header_button(dx, dy) {
                self.pressed_header = Some(btn);
                ctx.invalidate();
            } else if let Some(dot) = self.hit_page_dot(dx, dy) {
                self.pressed_dot = Some(dot);
                ctx.invalidate();
            } else if let Some(idx) = self.hit_item(dx, dy) {
                self.pressed_item = Some(idx);
                self.set_item_press_scale(idx, true, ctx);
            }
        }
    }

    fn mouse_up(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        if self.is_closing {
            return;
        }
        if button == MouseButton::Right {
            if let Some((dx, dy)) = self.geometry.dip_to_design(x, y)
                && self.hit_item(dx, dy).is_none()
            {
                let (sx, sy) = ctx.cursor_pos_screen();
                self.show_card_menu(ctx, sx, sy);
            }
            return;
        }
        if button != MouseButton::Left {
            return;
        }
        let was_header = self.pressed_header.take();
        let was_item = self.pressed_item.take();
        let was_dot = self.pressed_dot.take();
        if let Some(idx) = was_item {
            self.set_item_press_scale(idx, false, ctx);
        }
        ctx.invalidate();

        let Some((dx, dy)) = self.geometry.dip_to_design(x, y) else {
            return;
        };
        if let Some(btn) = was_header
            && self.hit_header_button(dx, dy) == Some(btn)
        {
            match btn {
                HeaderButton::Close => self.dismiss(ctx),
                HeaderButton::Expand => self.toggle_expanded(ctx),
                HeaderButton::More => {
                    let more = self.geometry.more_button_design_rect();
                    let scale = ctx.dpi().max(96) as f32 / 96.0;
                    let (wl, wt, _, _) = ctx.window_rect_screen();
                    let sx = wl
                        + ((self.geometry.card_dips.left + more.left * self.geometry.fit_scale)
                            * scale)
                            .round() as i32;
                    let sy = wt
                        + ((self.geometry.card_dips.top + more.bottom * self.geometry.fit_scale)
                            * scale)
                            .round() as i32;
                    self.show_card_menu(ctx, sx, sy);
                }
            }
            return;
        }
        if let Some(dot) = was_dot
            && self.hit_page_dot(dx, dy) == Some(dot)
        {
            self.go_to_page(dot as i32, true, ctx);
            return;
        }
        if let Some(local_idx) = was_item
            && self.hit_item(dx, dy) == Some(local_idx)
        {
            let (page_start, _) = self.page_slice();
            if let Some(item) = self.folder.items.get(page_start + local_idx).cloned() {
                if let Some(cb) = self.on_item_click.as_mut() {
                    cb(item);
                }
                self.dismiss(ctx);
            }
        }
    }

    fn mouse_wheel(&mut self, ctx: &WindowContext, delta: i32, _x: f32, _y: f32) {
        if self.is_closing {
            return;
        }
        self.wheel_delta += delta;
        if self.wheel_delta.abs() < WHEEL_NOTCH {
            return;
        }
        let step = -self.wheel_delta.signum();
        self.wheel_delta = 0;
        self.go_to_page(self.current_page + step, true, ctx);
    }

    fn key_down(&mut self, ctx: &WindowContext, vk: u32) {
        if self.is_closing {
            return;
        }
        if vk == VK_TAB {
            let count = self.visible_item_count();
            if count > 0 {
                let shift = ctx.modifiers().shift;
                self.focused_item = Some(match self.focused_item {
                    None => {
                        if shift {
                            count - 1
                        } else {
                            0
                        }
                    }
                    Some(i) => {
                        if shift {
                            (i + count - 1) % count
                        } else {
                            (i + 1) % count
                        }
                    }
                });
                ctx.invalidate();
            }
            return;
        }
        if (vk == VK_RETURN || vk == VK_SPACE)
            && let Some(local_idx) = self.focused_item
        {
            let (page_start, _) = self.page_slice();
            if let Some(item) = self.folder.items.get(page_start + local_idx).cloned() {
                if let Some(cb) = self.on_item_click.as_mut() {
                    cb(item);
                }
                self.dismiss(ctx);
            }
            return;
        }
        if self.try_move_item_focus(vk, ctx) {
            return;
        }
        match vk {
            VK_ESCAPE => self.dismiss(ctx),
            VK_LEFT | VK_PRIOR => self.go_to_page(self.current_page - 1, true, ctx),
            VK_RIGHT | VK_NEXT => self.go_to_page(self.current_page + 1, true, ctx),
            VK_HOME => self.go_to_page(0, true, ctx),
            VK_END => self.go_to_page(self.total_pages() - 1, true, ctx),
            _ => {}
        }
    }

    fn deactivated(&mut self, ctx: &WindowContext) {
        if !self.is_showing_dialog {
            self.dismiss(ctx);
        }
    }

    fn timer(&mut self, ctx: &WindowContext, id: usize) {
        if id == ANIM_TIMER_ID && self.animator.tick(f64::from(ANIM_TICK_MS), Some(ctx)) {
            self.more_opacity = self.animator.value(
                MORE_BTN_TRACK_KEY,
                if self.header_hovered { 1.0 } else { 0.0 },
            ) as f32;
            self.page_offset_x = self.animator.value(PAGE_OFFSET_TRACK_KEY, 0.0) as f32;
            self.page_opacity = self.animator.value(PAGE_OPACITY_TRACK_KEY, 1.0) as f32;
            self.anim_card_top_dips = self
                .animator
                .value(CARD_TOP_TRACK_KEY, f64::from(self.geometry.card_dips.top))
                as f32;
            self.anim_card_height_dips = self.animator.value(
                CARD_HEIGHT_TRACK_KEY,
                f64::from(self.geometry.card_dips.height()),
            ) as f32;
            self.card_scale = self.animator.value(CARD_SCALE_TRACK_KEY, 1.0) as f32;
            self.card_opacity = self.animator.value(CARD_OPACITY_TRACK_KEY, 1.0) as f32;
            self.card
                .set_gloss_opacity_scale(self.animator.value(SHIMMER_TRACK_KEY, 1.0) as f32);
            let active_slots: Vec<usize> = self.item_press_scales.keys().copied().collect();
            for slot in active_slots {
                let val =
                    self.animator
                        .value(ITEM_PRESS_TRACK_BASE + slot as u64, 1.0) as f32;
                if (val - 1.0).abs() < 0.0005 && self.pressed_item != Some(slot) {
                    self.item_press_scales.remove(&slot);
                } else {
                    self.item_press_scales.insert(slot, val);
                }
            }
            ctx.invalidate();
            if self.is_closing && self.close_done.get() {
                self.signal_close();
            }
        }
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
    expand_path: &'a PathData,
    collapse_path: &'a PathData,
    fallback_doc_path: &'a PathData,
    fallback_folder_path: &'a PathData,
    fallback_globe_path: &'a PathData,
    icons: &'a HashMap<String, PopupItemIcon>,
    expanded: bool,
    can_expand: bool,
    page_start: usize,
    page_count: usize,
    current_page: usize,
    total_pages: usize,
    page_offset_x: f32,
    page_opacity: f32,
    more_opacity: f32,
    hovered_header: Option<HeaderButton>,
    pressed_header: Option<HeaderButton>,
    hovered_item: Option<usize>,
    pressed_item: Option<usize>,
    focused_item: Option<usize>,
    item_press_scales: &'a HashMap<usize, f32>,
}

impl PopupContentView<'_> {
    fn paint(&self, canvas: &mut Canvas<'_>, card_rect: Rect) {
        let fit = self.geometry.fit_scale;
        let to_card = Transform2D::scale(fit, fit)
            .then(Transform2D::translate(card_rect.left, card_rect.top));

        canvas.with_transform(to_card, |c| {
            self.paint_header(c);
            self.paint_items(c);
            self.paint_page_dots(c);
        });
    }

    fn paint_page_dots(&self, canvas: &mut Canvas<'_>) {
        if self.total_pages <= 1 {
            return;
        }
        let active_color = Color::WHITE;
        let inactive_color = Color::from_rgba8(255, 255, 255, 0x4D);
        for page in 0..self.total_pages {
            let dot_rect = self.geometry.page_dot_design_rect(page, self.total_pages);
            let cx = (dot_rect.left + dot_rect.right) * 0.5;
            let cy = (dot_rect.top + dot_rect.bottom) * 0.5;
            let color = if page == self.current_page {
                active_color
            } else {
                inactive_color
            };
            canvas.fill_ellipse(cx, cy, 5.0, 5.0, color);
        }
    }

    fn paint_header_button_plate(&self, canvas: &mut Canvas<'_>, rect: Rect, which: HeaderButton) {
        if self.pressed_header == Some(which) {
            canvas.fill_rounded_rect(rect, 12.0, Color::from_rgba8(255, 255, 255, 0x1A));
        } else if self.hovered_header == Some(which) {
            canvas.fill_rounded_rect(rect, 12.0, Color::from_rgba8(255, 255, 255, 0x2E));
        }
    }

    fn paint_header(&self, canvas: &mut Canvas<'_>) {
        let header_h = PopupMetrics::HEADER_HEIGHT as f32;
        let card_w = self.geometry.design_width;

        let icon_rect = Rect::from_xywh(37.0, (header_h - 58.0 + 5.0) / 2.0, 68.0, 58.0);
        self.header_icon.paint(canvas, icon_rect);

        let more_rect = self.geometry.more_button_design_rect();
        let divider_rect = self.geometry.header_divider_design_rect();
        let expand_rect = self.geometry.expand_button_design_rect();
        let close_rect = self.geometry.close_button_design_rect();

        // BtnMore ("…"): appears while the pointer is on the header (FolderPopup.xaml:108).
        if self.more_opacity > 0.001 {
            canvas.with_opacity_layer(self.more_opacity, more_rect, |c| {
                self.paint_header_button_plate(c, more_rect, HeaderButton::More);
                let cy = (more_rect.top + more_rect.bottom) * 0.5;
                let cx = (more_rect.left + more_rect.right) * 0.5;
                for dx in [-9.5f32, 0.0, 9.5] {
                    c.fill_ellipse(cx + dx, cy, 2.25, 2.25, Color::WHITE);
                }
            });
        }

        // Vertical divider (#66FFFFFF, 1 x 30).
        canvas.fill_rect(divider_rect, Color::from_rgba8(255, 255, 255, 0x66));

        // BtnExpand (IconExpand / IconCollapse, 30 x 30, opacity 0.35 when disabled).
        let expand_enabled = self.can_expand || self.expanded;
        let expand_alpha = if expand_enabled { 1.0 } else { 0.35 };
        if expand_enabled {
            self.paint_header_button_plate(canvas, expand_rect, HeaderButton::Expand);
        }
        let ex_left = expand_rect.left + (expand_rect.width() - 30.0) / 2.0;
        let ex_top = expand_rect.top + (expand_rect.height() - 30.0) / 2.0;
        let expand_glyph = if self.expanded {
            self.collapse_path
        } else {
            self.expand_path
        };
        canvas.with_transform(Transform2D::translate(ex_left, ex_top), |c| {
            c.stroke_path(
                expand_glyph,
                &Brush::Solid(Color::WHITE.with_alpha(expand_alpha)),
                2.0,
                true,
            );
        });

        // BtnClose (26 x 26 "✕").
        self.paint_header_button_plate(canvas, close_rect, HeaderButton::Close);
        let x_left = close_rect.left + (close_rect.width() - 26.0) / 2.0;
        let x_top = close_rect.top + (close_rect.height() - 26.0) / 2.0;
        canvas.with_transform(Transform2D::translate(x_left, x_top), |c| {
            c.stroke_path(self.close_path, &Brush::Solid(Color::WHITE), 2.0, true);
        });

        let title_left = 37.0 + 68.0 + 27.0;
        let title_right = more_rect.left - 16.0;
        let title_style = TextStyle::display(33.5, Color::WHITE)
            .with_vertical_center(true)
            .with_shadow_opacity(0.6);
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
        if self.folder.items.is_empty() {
            let grid_top = (PopupMetrics::HEADER_HEIGHT + PopupMetrics::GRID_TOP_GAP) as f32;
            let grid_h = self.geometry.visible_rows as f32 * PopupMetrics::CELL_HEIGHT as f32;
            let title_style = TextStyle::body(22.0, Color::WHITE)
                .with_semi_bold(true)
                .with_align(TextAlign::Center)
                .with_shadow_opacity(0.6);
            let body_style = TextStyle::body(16.0, Color::WHITE)
                .with_align(TextAlign::Center)
                .with_wrap(true)
                .with_shadow_opacity(0.6);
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

        let grid_clip = self.geometry.grid_host_design_rect();
        let draw_grid = |c: &mut Canvas<'_>| {
            let icon_size = self.appearance.icon_size as f32;
            let low_res_size = self.appearance.low_resolution_icon_size as f32;
            let label_style = TextStyle::body(20.0, Color::WHITE)
                .with_align(TextAlign::Center)
                .with_wrap(true)
                .with_line_height(Some(LABEL_LINE_HEIGHT))
                .with_shadow_opacity(0.55);

            for local_idx in 0..self.page_count {
                let Some(item) = self.folder.items.get(self.page_start + local_idx) else {
                    break;
                };
                let cell = self.geometry.item_cell_design_rect(local_idx);
                let plate = Rect::new(
                    cell.left + 10.0,
                    cell.top,
                    cell.right - 10.0,
                    cell.bottom - 4.0,
                );

                if self.pressed_item == Some(local_idx) {
                    c.fill_rounded_rect(plate, 24.0, Color::from_rgba8(255, 255, 255, 0x1A));
                    c.draw_rounded_rect(plate, 24.0, Color::from_rgba8(255, 255, 255, 0x52), 1.0);
                } else if self.hovered_item == Some(local_idx)
                    || self.focused_item == Some(local_idx)
                {
                    c.fill_rounded_rect(plate, 24.0, Color::from_rgba8(255, 255, 255, 0x2E));
                    c.draw_rounded_rect(plate, 24.0, Color::from_rgba8(255, 255, 255, 0x52), 1.0);
                }

                let icon_left = cell.left + (cell.width() - icon_size) / 2.0;
                let icon_top = cell.top + 10.0;
                let icon_host = Rect::from_xywh(icon_left, icon_top, icon_size, icon_size);
                let press_scale = self
                    .item_press_scales
                    .get(&local_idx)
                    .copied()
                    .unwrap_or(1.0);
                let draw_icon = |ic: &mut Canvas<'_>| {
                    if let Some(icon) = self.icons.get(&item.id) {
                        if icon.is_low_res {
                            paint_icon_tile_backdrop(ic, icon_host);
                            let inset = (icon_size - low_res_size) / 2.0;
                            let small = Rect::from_xywh(
                                icon_host.left + inset,
                                icon_host.top + inset,
                                low_res_size,
                                low_res_size,
                            );
                            ic.draw_bgra_bitmap(
                                &icon.pixels,
                                icon.width,
                                icon.height,
                                icon.width * 4,
                                small,
                                None,
                                1.0,
                            );
                        } else {
                            ic.draw_bgra_bitmap(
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
                        self.paint_generic_icon(ic, icon_host, item.item_type);
                    }
                };
                if (press_scale - 1.0).abs() > 0.001 {
                    let cx = (icon_host.left + icon_host.right) * 0.5;
                    let cy = (icon_host.top + icon_host.bottom) * 0.5;
                    let xform = Transform2D::translate(-cx, -cy)
                        .then(Transform2D::scale(press_scale, press_scale))
                        .then(Transform2D::translate(cx, cy));
                    c.with_transform(xform, draw_icon);
                } else {
                    draw_icon(c);
                }

                let label_left = cell.left + (cell.width() - LABEL_WIDTH) / 2.0;
                let label_top = icon_top + icon_size + 9.0;
                let label_rect =
                    Rect::from_xywh(label_left, label_top, LABEL_WIDTH, LABEL_LINE_HEIGHT * 2.0);
                c.draw_text(&item.display_name, label_rect, &label_style);
            }
        };

        canvas.with_clip_rect(grid_clip, |clipped| {
            let draw_shifted = |c: &mut Canvas<'_>| {
                if self.page_offset_x.abs() > 0.01 {
                    c.with_transform(Transform2D::translate(self.page_offset_x, 0.0), draw_grid);
                } else {
                    draw_grid(c);
                }
            };
            if self.page_opacity < 0.999 {
                clipped.with_opacity_layer(self.page_opacity, grid_clip, draw_shifted);
            } else {
                draw_shifted(clipped);
            }
        });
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

        let no_anim = AnimationSettings {
            global_enabled: false,
            ..Default::default()
        };
        let closes = Arc::new(AtomicUsize::new(0));
        let closes_cb = Arc::clone(&closes);
        let popup = FolderPopup::new(work.clone(), geom, GlassAppearance::default(), Some(snap))
            .with_animations(no_anim.clone())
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
        let popup2 = FolderPopup::new(work, geom, GlassAppearance::default(), None)
            .with_animations(no_anim)
            .with_callbacks(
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
            .with_animations(AnimationSettings {
                global_enabled: false,
                ..Default::default()
            })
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

    #[test]
    fn header_controls_layout_more_hover_fade_and_expand_button_state() {
        use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE;

        let mut folder = work_folder();
        // 10 items exceeds the default 4x2 (8) page size so Expand is enabled.
        while folder.items.len() < 10 {
            folder.items.push(FolderItem {
                display_name: format!("Item {}", folder.items.len() + 1),
                ..Default::default()
            });
        }
        let work_area = RectInt::new(0, 0, 1920, 1040);
        let anchor = RectInt::new(120, 120, 146, 126);
        let geom = PopupGeometry::compute(
            folder.items.len(),
            PopupGrid::DEFAULT,
            anchor,
            work_area,
            1.0,
        );

        let more = geom.more_button_design_rect();
        let divider = geom.header_divider_design_rect();
        let expand = geom.expand_button_design_rect();
        let close = geom.close_button_design_rect();
        assert!(more.right < divider.left);
        assert!(divider.right < expand.left);
        assert!(expand.right < close.left);
        assert!((geom.design_width - close.right - 31.0).abs() < 0.01);

        let anim = AnimationSettings {
            global_enabled: false,
            ..Default::default()
        }; // snap opacity immediately for deterministic check
        let popup =
            FolderPopup::new(folder, geom, GlassAppearance::default(), None).with_animations(anim);
        assert!(popup.can_expand());
        assert!(!popup.is_expanded());
        assert_eq!(popup.more_button_opacity(), 0.0);

        let mut opts = WindowOptions::new(
            "popup-header-test",
            20_000,
            20_000,
            geom.window_width_dips,
            geom.window_height_dips,
        );
        opts.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = LayeredWindow::new(opts, popup).unwrap();
        let scale = window.dpi() as f32 / 96.0;

        // Moving into the header fades BtnMore to 1.0.
        let hx = ((geom.card_dips.left + 200.0 * geom.fit_scale) * scale).round() as i32;
        let hy = ((geom.card_dips.top + 40.0 * geom.fit_scale) * scale).round() as i32;
        send_message(window.hwnd(), WM_MOUSEMOVE, WPARAM(0), pack_xy(hx, hy));
        let more_op = window
            .with_handler::<FolderPopup, _>(|p| p.more_button_opacity())
            .unwrap();
        assert!((more_op - 1.0).abs() < 0.001);

        // Clicking Expand toggles expanded state.
        let ex = ((geom.card_dips.left + (expand.left + expand.right) * 0.5 * geom.fit_scale)
            * scale)
            .round() as i32;
        let ey = ((geom.card_dips.top + (expand.top + expand.bottom) * 0.5 * geom.fit_scale)
            * scale)
            .round() as i32;
        send_message(window.hwnd(), WM_LBUTTONDOWN, WPARAM(0), pack_xy(ex, ey));
        send_message(window.hwnd(), WM_LBUTTONUP, WPARAM(0), pack_xy(ex, ey));
        assert!(
            window
                .with_handler::<FolderPopup, _>(|p| p.is_expanded())
                .unwrap()
        );
    }

    #[test]
    fn paging_dots_wheel_expand_and_keyboard_navigation_launch_work() {
        use std::sync::Mutex;
        use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEWHEEL;

        let mut folder = work_folder();
        folder.items.clear();
        for i in 0..18 {
            folder.items.push(FolderItem {
                id: format!("item-{i}"),
                display_name: format!("App {i}"),
                target_path: format!("app{i}.exe"),
                ..Default::default()
            });
        }
        let work_area = RectInt::new(0, 0, 1920, 1040);
        let mon = RectInt::new(0, 0, 1920, 1080);
        let anchor = RectInt::new(120, 120, 146, 126);
        let geom = PopupGeometry::compute_for_stage(
            folder.items.len(),
            PopupGrid::DEFAULT,
            false,
            anchor,
            work_area,
            mon,
            1.0,
        );
        let launched = Arc::new(Mutex::new(Vec::<String>::new()));
        let launched_cb = Arc::clone(&launched);
        let anim = AnimationSettings {
            global_enabled: false,
            ..Default::default()
        };
        let popup = FolderPopup::new(folder, geom, GlassAppearance::default(), None)
            .with_stage_bounds(anchor, work_area, mon)
            .with_animations(anim)
            .with_callbacks(|| {}, move |item| launched_cb.lock().unwrap().push(item.id));

        let mut opts = WindowOptions::new(
            "popup-paging-test",
            20_000,
            20_000,
            geom.window_width_dips,
            geom.window_height_dips,
        );
        opts.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = LayeredWindow::new(opts, popup).unwrap();
        let hwnd = window.hwnd();

        // 18 items on 4x2 (page size 8) => 3 pages.
        assert_eq!(
            window
                .with_handler::<FolderPopup, _>(|p| (p.total_pages(), p.current_page()))
                .unwrap(),
            (3, 0)
        );

        // Right / End / Home / PageUp / PageDown change pages when no item is focused.
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_RIGHT as usize), LPARAM(0));
        assert_eq!(
            window
                .with_handler::<FolderPopup, _>(|p| p.current_page())
                .unwrap(),
            1
        );
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_END as usize), LPARAM(0));
        assert_eq!(
            window
                .with_handler::<FolderPopup, _>(|p| p.current_page())
                .unwrap(),
            2
        );
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_HOME as usize), LPARAM(0));
        assert_eq!(
            window
                .with_handler::<FolderPopup, _>(|p| p.current_page())
                .unwrap(),
            0
        );

        // Touchpad-style small wheel steps accumulate until WHEEL_NOTCH (120).
        let wheel_down_60 = WPARAM(((-60i16) as u16 as usize) << 16);
        send_message(hwnd, WM_MOUSEWHEEL, wheel_down_60, pack_xy(100, 100));
        assert_eq!(
            window
                .with_handler::<FolderPopup, _>(|p| p.current_page())
                .unwrap(),
            0
        );
        send_message(hwnd, WM_MOUSEWHEEL, wheel_down_60, pack_xy(100, 100));
        assert_eq!(
            window
                .with_handler::<FolderPopup, _>(|p| p.current_page())
                .unwrap(),
            1
        );

        // Expanding from page 1 (first visible item 8) keeps item 8 on screen:
        // expanded 4x3 (page size 12) => item 8 is on page 0 (0..12), total pages 2.
        let unexpanded_h = window
            .with_handler::<FolderPopup, _>(|p| p.geometry().card_dips.height())
            .unwrap();
        let expand = geom.expand_button_design_rect();
        let scale = window.dpi() as f32 / 96.0;
        let ex = ((geom.card_dips.left + (expand.left + expand.right) * 0.5 * geom.fit_scale)
            * scale)
            .round() as i32;
        let ey = ((geom.card_dips.top + (expand.top + expand.bottom) * 0.5 * geom.fit_scale)
            * scale)
            .round() as i32;
        send_message(hwnd, WM_LBUTTONDOWN, WPARAM(0), pack_xy(ex, ey));
        send_message(hwnd, WM_LBUTTONUP, WPARAM(0), pack_xy(ex, ey));
        let (expanded, total_pages, cur_page, expanded_h) = window
            .with_handler::<FolderPopup, _>(|p| {
                (
                    p.is_expanded(),
                    p.total_pages(),
                    p.current_page(),
                    p.geometry().card_dips.height(),
                )
            })
            .unwrap();
        assert!(expanded);
        assert_eq!(total_pages, 2);
        assert_eq!(cur_page, 0);
        assert!(expanded_h > unexpanded_h);

        // Tab enters item focus (0), Right moves to 1, Down moves to 5 (row 1, col 1),
        // Enter launches "item-5".
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_TAB as usize), LPARAM(0));
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_RIGHT as usize), LPARAM(0));
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_DOWN as usize), LPARAM(0));
        assert_eq!(
            window
                .with_handler::<FolderPopup, _>(|p| p.focused_item())
                .unwrap(),
            Some(5)
        );
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_RETURN as usize), LPARAM(0));
        assert_eq!(*launched.lock().unwrap(), vec!["item-5".to_owned()]);
    }

    #[test]
    fn open_close_shimmer_and_item_press_animations_run_and_complete() {
        use gf_ui::anim::POPUP_START_SCALE;
        use windows::Win32::UI::WindowsAndMessaging::WM_TIMER;

        let work = work_folder();
        let work_area = RectInt::new(0, 0, 1920, 1040);
        let mon = RectInt::new(0, 0, 1920, 1080);
        let anchor = RectInt::new(120, 120, 146, 126);
        let geom = PopupGeometry::compute_for_stage(
            work.items.len(),
            PopupGrid::DEFAULT,
            false,
            anchor,
            work_area,
            mon,
            1.0,
        );
        let closes = Arc::new(AtomicUsize::new(0));
        let closes_cb = Arc::clone(&closes);
        let anim = AnimationSettings {
            global_enabled: true,
            follow_windows: false,
            ..Default::default()
        };
        let popup = FolderPopup::new(work, geom, GlassAppearance::default(), None)
            .with_stage_bounds(anchor, work_area, mon)
            .with_animations(anim)
            .with_callbacks(
                move || {
                    closes_cb.fetch_add(1, Ordering::SeqCst);
                },
                |_| {},
            );

        let mut opts = WindowOptions::new(
            "popup-anim-test",
            20_000,
            20_000,
            geom.window_width_dips,
            geom.window_height_dips,
        );
        opts.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = LayeredWindow::new(opts, popup).unwrap();
        let hwnd = window.hwnd();

        // Trigger PopupOpen + Shimmer.
        window
            .with_handler_ctx::<FolderPopup, _>(|p, ctx| p.play_open(ctx))
            .unwrap();
        let (s0, o0) = window
            .with_handler::<FolderPopup, _>(|p| (p.card_scale(), p.card_opacity()))
            .unwrap();
        assert!((s0 - POPUP_START_SCALE as f32).abs() < 0.01);
        assert!(o0 < 0.01);

        // Mid-open: scale grows, shimmer dips gloss below 1.0 around 400 ms.
        for _ in 0..25 {
            send_message(hwnd, WM_TIMER, WPARAM(ANIM_TIMER_ID), LPARAM(0));
        }
        let gloss_mid = window
            .with_handler::<FolderPopup, _>(|p| p.gloss_opacity_scale())
            .unwrap();
        assert!(
            gloss_mid < 0.95,
            "shimmer should dip gloss opacity around 400 ms, got {gloss_mid}"
        );

        // Finish open + shimmer (~850 ms total).
        for _ in 0..40 {
            send_message(hwnd, WM_TIMER, WPARAM(ANIM_TIMER_ID), LPARAM(0));
        }
        let (s_open, o_open, gloss_end) = window
            .with_handler::<FolderPopup, _>(|p| {
                (p.card_scale(), p.card_opacity(), p.gloss_opacity_scale())
            })
            .unwrap();
        assert!((s_open - 1.0).abs() < 0.001);
        assert!((o_open - 1.0).abs() < 0.001);
        assert!((gloss_end - 1.0).abs() < 0.001);

        // ItemPress: mouse down shrinks item 0 icon toward 0.94 over 90 ms.
        let scale = window.dpi() as f32 / 96.0;
        let cell = geom.item_cell_design_rect(0);
        let ix = ((geom.card_dips.left + (cell.left + cell.right) * 0.5 * geom.fit_scale) * scale)
            .round() as i32;
        let iy = ((geom.card_dips.top + (cell.top + cell.bottom) * 0.5 * geom.fit_scale) * scale)
            .round() as i32;
        send_message(hwnd, WM_LBUTTONDOWN, WPARAM(0), pack_xy(ix, iy));
        for _ in 0..8 {
            send_message(hwnd, WM_TIMER, WPARAM(ANIM_TIMER_ID), LPARAM(0));
        }
        let pressed_scale = window
            .with_handler::<FolderPopup, _>(|p| p.item_press_scale(0))
            .unwrap();
        assert!(
            (pressed_scale - 0.94).abs() < 0.01,
            "pressed item scale should settle at 0.94, got {pressed_scale}"
        );

        // Escape triggers animated dismiss: hit_test off, on_close deferred until 170 ms finishes.
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_ESCAPE as usize), LPARAM(0));
        assert!(
            window
                .with_handler::<FolderPopup, _>(|p| p.is_closing())
                .unwrap()
        );
        assert_eq!(closes.load(Ordering::SeqCst), 0);
        for _ in 0..15 {
            send_message(hwnd, WM_TIMER, WPARAM(ANIM_TIMER_ID), LPARAM(0));
        }
        assert_eq!(closes.load(Ordering::SeqCst), 1);
    }
}
