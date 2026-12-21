//! Custom glass context menu window (`Themes/Controls.xaml` `ContextMenu` / `MenuItem`).
//!
//! Renders themed rounded dark/light menu panels with soft drop shadow,
//! checkmarks (`icons::CHECK`), submenu chevrons, separators, hover/keyboard
//! selection (`Up`/`Down`/`Left`/`Right`/`Enter`/`Space`/`Escape`), nested
//! submenus flipped automatically to stay on-screen, and outside-click /
//! deactivation dismissal.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use gf_core::layout::RectInt;
use gf_win::desktop::monitor_for_rect;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostQuitMessage, TranslateMessage, WA_INACTIVE,
    WM_ACTIVATE, WM_CANCELMODE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::geometry::{PathData, icons};
use crate::graphics::{Brush, Canvas, Color, GradientStop, OffscreenSurface, Rect, Transform2D};
use crate::text::{TextStyle, measure_text};
use crate::theme::ThemeColors;
use crate::window::{
    CursorKind, LayeredWindow, MouseButton, WindowContext, WindowHandler, WindowOptions,
};

const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;

// Layout constants matching `Themes/Controls.xaml` lines 548–605.
const SHADOW_LEFT: f32 = 14.0;
const SHADOW_TOP: f32 = 8.0;
const SHADOW_RIGHT: f32 = 14.0;
const SHADOW_BOTTOM: f32 = 20.0;
const PANEL_RADIUS: f32 = 16.0;
const PANEL_PADDING: f32 = 6.0;
const PANEL_MIN_WIDTH: f32 = 200.0;

const ROW_RADIUS: f32 = 10.0;
const ROW_PAD_X: f32 = 10.0;
const ROW_HEIGHT: f32 = 34.0;
const ROW_MARGIN_Y: f32 = 1.0;
const SEP_HEIGHT: f32 = 11.0;
const CHECK_COL_WIDTH: f32 = 24.0;
const CHECK_COL_GAP: f32 = 12.0;
const ARROW_COL_WIDTH: f32 = 23.0;
const FONT_SIZE: f32 = 13.5;

const SUBMENU_ARROW_PATH: &str = "M0,0 L5,5 L0,10";

/// The space a menu picture gets, inside the 24 x 24 icon cell.
const PICTURE_WIDTH: f32 = 20.0;
const PICTURE_HEIGHT: f32 = 17.0;

type PaintPicture = dyn Fn(&mut Canvas<'_>, Rect);

/// Draws a small picture beside a menu entry, into the rectangle it is given.
#[derive(Clone)]
pub struct MenuPicture(Rc<PaintPicture>);

impl MenuPicture {
    pub fn new(paint: impl Fn(&mut Canvas<'_>, Rect) + 'static) -> Self {
        Self(Rc::new(paint))
    }
}

impl std::fmt::Debug for MenuPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MenuPicture")
    }
}

impl PartialEq for MenuPicture {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for MenuPicture {}

/// One entry in a custom glass context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlassMenuItem {
    Action {
        id: u32,
        label: String,
        checkable: bool,
        checked: bool,
        enabled: bool,
        picture: Option<MenuPicture>,
    },
    Submenu {
        label: String,
        items: Vec<GlassMenuItem>,
        enabled: bool,
    },
    Separator,
}

impl GlassMenuItem {
    pub fn action(id: u32, label: impl Into<String>) -> Self {
        Self::Action {
            id,
            label: label.into(),
            checkable: false,
            checked: false,
            enabled: true,
            picture: None,
        }
    }

    pub fn action_enabled(id: u32, label: impl Into<String>, enabled: bool) -> Self {
        Self::Action {
            id,
            label: label.into(),
            checkable: false,
            checked: false,
            enabled,
            picture: None,
        }
    }

    pub fn checkable(id: u32, label: impl Into<String>, checked: bool) -> Self {
        Self::Action {
            id,
            label: label.into(),
            checkable: true,
            checked,
            enabled: true,
            picture: None,
        }
    }

    /// Shows `picture` beside this entry. Only actions have one.
    pub fn with_picture(mut self, picture: MenuPicture) -> Self {
        if let Self::Action { picture: slot, .. } = &mut self {
            *slot = Some(picture);
        }
        self
    }

    pub fn submenu(label: impl Into<String>, items: Vec<GlassMenuItem>) -> Self {
        Self::Submenu {
            label: label.into(),
            items,
            enabled: true,
        }
    }

    fn is_selectable(&self) -> bool {
        match self {
            Self::Action { enabled, .. } | Self::Submenu { enabled, .. } => *enabled,
            Self::Separator => false,
        }
    }

    fn is_submenu(&self) -> bool {
        matches!(self, Self::Submenu { .. })
    }
}

/// Measured geometry of one menu panel in DIPs.
#[derive(Clone, Debug)]
pub struct MenuPanelLayout {
    pub panel_rect: Rect,
    pub window_width: f32,
    pub window_height: f32,
    pub has_check_col: bool,
    pub has_arrow_col: bool,
    pub row_rects: Vec<Rect>,
}

impl MenuPanelLayout {
    pub fn compute(items: &[GlassMenuItem]) -> Self {
        let has_check_col = items.iter().any(|i| {
            matches!(
                i,
                GlassMenuItem::Action {
                    checkable: true,
                    ..
                } | GlassMenuItem::Action { checked: true, .. }
                    | GlassMenuItem::Action {
                        picture: Some(_),
                        ..
                    }
            )
        });
        let has_arrow_col = items.iter().any(GlassMenuItem::is_submenu);

        let text_style = TextStyle::body(FONT_SIZE, Color::WHITE);
        let mut max_text_w = 0.0f32;
        for item in items {
            let label = match item {
                GlassMenuItem::Action { label, .. } | GlassMenuItem::Submenu { label, .. } => {
                    label.as_str()
                }
                GlassMenuItem::Separator => continue,
            };
            let m = measure_text(label, 600.0, 40.0, &text_style);
            max_text_w = max_text_w.max(m.width.ceil());
        }

        let check_w = if has_check_col {
            CHECK_COL_WIDTH + CHECK_COL_GAP
        } else {
            0.0
        };
        let arrow_w = if has_arrow_col { ARROW_COL_WIDTH } else { 0.0 };
        let inner_w = (ROW_PAD_X * 2.0 + check_w + max_text_w + arrow_w + 8.0)
            .max(PANEL_MIN_WIDTH - PANEL_PADDING * 2.0);
        let panel_w = inner_w + PANEL_PADDING * 2.0;

        let mut y = SHADOW_TOP + PANEL_PADDING;
        let mut row_rects = Vec::with_capacity(items.len());
        for item in items {
            match item {
                GlassMenuItem::Separator => {
                    row_rects.push(Rect::from_xywh(
                        SHADOW_LEFT + PANEL_PADDING,
                        y,
                        inner_w,
                        SEP_HEIGHT,
                    ));
                    y += SEP_HEIGHT;
                }
                GlassMenuItem::Action { .. } | GlassMenuItem::Submenu { .. } => {
                    y += ROW_MARGIN_Y;
                    row_rects.push(Rect::from_xywh(
                        SHADOW_LEFT + PANEL_PADDING,
                        y,
                        inner_w,
                        ROW_HEIGHT,
                    ));
                    y += ROW_HEIGHT + ROW_MARGIN_Y;
                }
            }
        }
        let panel_h = (y - SHADOW_TOP + PANEL_PADDING).max(PANEL_PADDING * 2.0 + ROW_HEIGHT);
        let panel_rect = Rect::from_xywh(SHADOW_LEFT, SHADOW_TOP, panel_w, panel_h);
        Self {
            panel_rect,
            window_width: SHADOW_LEFT + panel_w + SHADOW_RIGHT,
            window_height: SHADOW_TOP + panel_h + SHADOW_BOTTOM,
            has_check_col,
            has_arrow_col,
            row_rects,
        }
    }
}

/// Shared state across a menu and any open child submenu panels.
#[derive(Default)]
struct MenuSession {
    chosen: Option<u32>,
    closed: bool,
    open_submenu_req: Option<SubmenuRequest>,
    close_submenus_from: Option<usize>,
    panel_hwnds: Vec<HWND>,
}

struct SubmenuRequest {
    parent_level: usize,
    items: Vec<GlassMenuItem>,
    anchor_row_screen_px: RectInt,
    focus_first: bool,
}

/// Interactive single menu panel (`WindowHandler`) backed by `LayeredWindow`.
pub struct GlassMenuPanel {
    level: usize,
    items: Vec<GlassMenuItem>,
    layout: MenuPanelLayout,
    theme: ThemeColors,
    highlighted: Option<usize>,
    open_submenu_row: Option<usize>,
    arrow_path: PathData,
    session: Rc<RefCell<MenuSession>>,
}

impl GlassMenuPanel {
    pub fn new(
        level: usize,
        items: Vec<GlassMenuItem>,
        theme: ThemeColors,
        initial_highlight: Option<usize>,
    ) -> Self {
        Self::with_session(
            level,
            items,
            theme,
            initial_highlight,
            Rc::new(RefCell::new(MenuSession::default())),
        )
    }

    fn with_session(
        level: usize,
        items: Vec<GlassMenuItem>,
        theme: ThemeColors,
        initial_highlight: Option<usize>,
        session: Rc<RefCell<MenuSession>>,
    ) -> Self {
        let layout = MenuPanelLayout::compute(&items);
        Self {
            level,
            items,
            layout,
            theme,
            highlighted: initial_highlight,
            open_submenu_row: None,
            arrow_path: PathData::parse(SUBMENU_ARROW_PATH).expect("valid submenu arrow path"),
            session,
        }
    }

    pub fn layout(&self) -> &MenuPanelLayout {
        &self.layout
    }

    pub fn highlighted(&self) -> Option<usize> {
        self.highlighted
    }

    /// Renders this menu panel into an off-screen surface (used by `--render-samples`
    /// and pixel tests).
    pub fn render_offscreen(
        items: Vec<GlassMenuItem>,
        theme: ThemeColors,
        highlighted: Option<usize>,
        dpi: u32,
    ) -> Option<OffscreenSurface> {
        let mut panel = Self::new(0, items, theme, highlighted);
        let scale = dpi.max(96) as f32 / 96.0;
        let px_w = (panel.layout.window_width * scale).ceil().max(1.0) as u32;
        let px_h = (panel.layout.window_height * scale).ceil().max(1.0) as u32;
        let mut surface = OffscreenSurface::new(px_w, px_h).ok()?;
        surface.paint(dpi, |c| panel.paint(c)).ok()?;
        Some(surface)
    }

    fn hit_row(&self, x: f32, y: f32) -> Option<usize> {
        self.layout.row_rects.iter().position(|r| r.contains(x, y))
    }

    fn move_highlight(&mut self, delta: i32) {
        let len = self.items.len();
        if len == 0 {
            return;
        }
        let start = match self.highlighted {
            Some(i) => i as i32,
            None => {
                if delta > 0 {
                    -1
                } else {
                    len as i32
                }
            }
        };
        for step in 1..=len {
            let idx = (start + delta.signum() * step as i32).rem_euclid(len as i32) as usize;
            if self.items[idx].is_selectable() {
                self.highlighted = Some(idx);
                return;
            }
        }
    }

    fn request_submenu(&mut self, ctx: &WindowContext, row_index: usize, focus_first: bool) {
        let Some(GlassMenuItem::Submenu {
            items,
            enabled: true,
            ..
        }) = self.items.get(row_index)
        else {
            return;
        };
        if !focus_first && self.open_submenu_row == Some(row_index) {
            return;
        }
        self.open_submenu_row = Some(row_index);
        let row = self.layout.row_rects[row_index];
        let (wl, wt, _, _) = ctx.window_rect_screen();
        let scale = f64::from(ctx.dpi().max(96)) / 96.0;
        let anchor_row_screen_px = RectInt::new(
            wl + (f64::from(row.left) * scale).round() as i32,
            wt + (f64::from(row.top) * scale).round() as i32,
            (f64::from(row.width()) * scale).round() as i32,
            (f64::from(row.height()) * scale).round() as i32,
        );
        let mut session = self.session.borrow_mut();
        session.open_submenu_req = Some(SubmenuRequest {
            parent_level: self.level,
            items: items.clone(),
            anchor_row_screen_px,
            focus_first,
        });
    }

    fn activate_row(&mut self, ctx: &WindowContext, row_index: usize) {
        match self.items.get(row_index) {
            Some(GlassMenuItem::Action {
                id, enabled: true, ..
            }) => {
                let mut session = self.session.borrow_mut();
                session.chosen = Some(*id);
                session.closed = true;
            }
            Some(GlassMenuItem::Submenu { enabled: true, .. }) => {
                self.request_submenu(ctx, row_index, true);
            }
            _ => {}
        }
    }

    fn paint_shadow(&self, canvas: &mut Canvas<'_>) {
        // Soft multi-ring drop shadow approximating Controls.xaml DropShadowEffect
        // (BlurRadius=28, ShadowDepth=8, Opacity=0.4, Color=ChromeShadowColor).
        let p = self.layout.panel_rect;
        let c = self.theme.chrome_shadow_color;
        for (spread, dy, alpha) in [
            (10.0f32, 9.0f32, 0.08f32),
            (6.0, 7.0, 0.12),
            (3.0, 5.0, 0.16),
            (1.0, 3.0, 0.18),
        ] {
            let r = Rect::new(
                p.left - spread,
                p.top - spread * 0.5 + dy,
                p.right + spread,
                p.bottom + spread + dy * 0.5,
            );
            canvas.fill_rounded_rect(r, PANEL_RADIUS + spread * 0.5, c.with_alpha(alpha));
        }
    }
}

impl WindowHandler for GlassMenuPanel {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        self.paint_shadow(canvas);
        let panel = self.layout.panel_rect;
        let bg_stops = [
            GradientStop::new(0.0, self.theme.chrome_menu_start),
            GradientStop::new(1.0, self.theme.chrome_menu_end),
        ];
        canvas.fill_rounded_rect_brush(
            panel,
            PANEL_RADIUS,
            &Brush::LinearGradient {
                start: (panel.left, panel.top),
                end: (panel.left, panel.bottom),
                stops: &bg_stops,
            },
        );
        canvas.draw_rounded_rect(panel, PANEL_RADIUS, self.theme.chrome_menu_border, 1.0);

        let check_x_offset = if self.layout.has_check_col {
            CHECK_COL_WIDTH + CHECK_COL_GAP
        } else {
            0.0
        };

        for (idx, item) in self.items.iter().enumerate() {
            let rect = self.layout.row_rects[idx];
            match item {
                GlassMenuItem::Separator => {
                    let y = (rect.top + rect.bottom) * 0.5;
                    canvas.fill_rect(
                        Rect::from_xywh(rect.left + 10.0, y, (rect.width() - 20.0).max(0.0), 1.0),
                        self.theme.chrome_divider,
                    );
                }
                GlassMenuItem::Action {
                    label,
                    checked,
                    enabled,
                    picture,
                    ..
                } => {
                    let highlighted = *enabled
                        && (self.highlighted == Some(idx) || self.open_submenu_row == Some(idx));
                    if highlighted {
                        canvas.fill_rounded_rect(rect, ROW_RADIUS, self.theme.chrome_menu_hover);
                    }
                    let alpha = if *enabled { 1.0 } else { 0.45 };
                    let ink = self.theme.chrome_text.with_alpha(alpha);
                    if let Some(picture) = picture {
                        let picture_rect = Rect::from_xywh(
                            rect.left + ROW_PAD_X + (CHECK_COL_WIDTH - PICTURE_WIDTH) * 0.5,
                            rect.top + (rect.height() - PICTURE_HEIGHT) * 0.5,
                            PICTURE_WIDTH,
                            PICTURE_HEIGHT,
                        );
                        (picture.0)(canvas, picture_rect);
                    }
                    if self.layout.has_check_col && *checked {
                        let icon_rect = Rect::from_xywh(
                            rect.left + ROW_PAD_X + 4.0,
                            rect.top + (rect.height() - 16.0) * 0.5,
                            16.0,
                            16.0,
                        );
                        canvas.draw_line_icon(icons::CHECK, icon_rect, 24.0, 2.0, ink);
                    }
                    let text_left = rect.left + ROW_PAD_X + check_x_offset;
                    let text_right = rect.right - ROW_PAD_X;
                    let style = TextStyle::body(FONT_SIZE, ink).with_vertical_center(true);
                    canvas.draw_text(
                        label,
                        Rect::new(text_left, rect.top, text_right, rect.bottom),
                        &style,
                    );
                }
                GlassMenuItem::Submenu { label, enabled, .. } => {
                    let highlighted = *enabled
                        && (self.highlighted == Some(idx) || self.open_submenu_row == Some(idx));
                    if highlighted {
                        canvas.fill_rounded_rect(rect, ROW_RADIUS, self.theme.chrome_menu_hover);
                    }
                    let alpha = if *enabled { 1.0 } else { 0.45 };
                    let ink = self.theme.chrome_text.with_alpha(alpha);
                    let text_left = rect.left + ROW_PAD_X + check_x_offset;
                    let text_right = rect.right - ROW_PAD_X - ARROW_COL_WIDTH;
                    let style = TextStyle::body(FONT_SIZE, ink).with_vertical_center(true);
                    canvas.draw_text(
                        label,
                        Rect::new(text_left, rect.top, text_right, rect.bottom),
                        &style,
                    );
                    let ax = rect.right - ROW_PAD_X - 7.0;
                    let ay = rect.top + (rect.height() - 10.0) * 0.5;
                    canvas.with_transform(Transform2D::translate(ax, ay), |c| {
                        c.stroke_path(&self.arrow_path, &Brush::Solid(ink), 1.6, true);
                    });
                }
            }
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> bool {
        self.layout.panel_rect.contains(x, y)
    }

    fn cursor_at(&self, x: f32, y: f32) -> CursorKind {
        if let Some(idx) = self.hit_row(x, y)
            && self.items[idx].is_selectable()
        {
            return CursorKind::Hand;
        }
        CursorKind::Arrow
    }

    fn mouse_move(&mut self, ctx: &WindowContext, x: f32, y: f32) {
        let hit = self
            .hit_row(x, y)
            .filter(|&idx| self.items[idx].is_selectable());
        if hit != self.highlighted {
            self.highlighted = hit;
            if let Some(idx) = hit {
                if self.items[idx].is_submenu() {
                    self.request_submenu(ctx, idx, false);
                } else if self.open_submenu_row.is_some() {
                    self.open_submenu_row = None;
                    self.session.borrow_mut().close_submenus_from = Some(self.level + 1);
                }
            }
            ctx.invalidate();
        }
    }

    fn mouse_leave(&mut self, ctx: &WindowContext) {
        // Keep highlight on the parent row while its child submenu is open.
        if self.open_submenu_row.is_none() && self.highlighted.is_some() {
            self.highlighted = None;
            ctx.invalidate();
        }
    }

    fn mouse_up(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        if button != MouseButton::Left {
            return;
        }
        if let Some(idx) = self.hit_row(x, y)
            && self.items[idx].is_selectable()
        {
            self.activate_row(ctx, idx);
        }
    }

    fn key_down(&mut self, ctx: &WindowContext, vk: u32) {
        match vk {
            VK_ESCAPE => {
                self.session.borrow_mut().closed = true;
            }
            VK_DOWN => {
                self.move_highlight(1);
                ctx.invalidate();
            }
            VK_UP => {
                self.move_highlight(-1);
                ctx.invalidate();
            }
            VK_RIGHT => {
                if let Some(idx) = self.highlighted
                    && self.items[idx].is_submenu()
                {
                    self.request_submenu(ctx, idx, true);
                }
            }
            VK_LEFT => {
                if self.level > 0 {
                    self.session.borrow_mut().close_submenus_from = Some(self.level);
                }
            }
            VK_RETURN | VK_SPACE => {
                if let Some(idx) = self.highlighted {
                    self.activate_row(ctx, idx);
                }
            }
            _ => {}
        }
    }

    fn raw_message(
        &mut self,
        _ctx: &WindowContext,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<windows::Win32::Foundation::LRESULT> {
        if msg == WM_CANCELMODE {
            self.session.borrow_mut().closed = true;
        } else if msg == WM_ACTIVATE && (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
            let activated = HWND(lparam.0 as *mut c_void);
            let mut session = self.session.borrow_mut();
            let stays_in_menu = session.panel_hwnds.contains(&activated);
            if !stays_in_menu {
                session.closed = true;
            }
        }
        None
    }
}

/// Computes the physical top-left `(x, y)` for a root menu panel at `(screen_x, screen_y)`,
/// flipping or clamping inside `work_area` so the menu never clips off-screen.
pub fn place_root_menu(
    screen_x: i32,
    screen_y: i32,
    layout: &MenuPanelLayout,
    work_area: RectInt,
    dpi_scale: f64,
) -> (i32, i32) {
    let margin_l = (f64::from(SHADOW_LEFT) * dpi_scale).round() as i32;
    let margin_t = (f64::from(SHADOW_TOP) * dpi_scale).round() as i32;
    let panel_w = (f64::from(layout.panel_rect.width()) * dpi_scale).round() as i32;
    let panel_h = (f64::from(layout.panel_rect.height()) * dpi_scale).round() as i32;

    let mut px = screen_x;
    if px + panel_w > work_area.right() {
        px = (screen_x - panel_w).max(work_area.left);
    }
    px = px.clamp(
        work_area.left,
        (work_area.right() - panel_w).max(work_area.left),
    );

    let mut py = screen_y;
    if py + panel_h > work_area.bottom() {
        py = (screen_y - panel_h).max(work_area.top);
    }
    py = py.clamp(
        work_area.top,
        (work_area.bottom() - panel_h).max(work_area.top),
    );

    (px - margin_l, py - margin_t)
}

/// Computes the physical top-left `(x, y)` for a submenu beside `anchor_row_px`,
/// flipping to the left if there is not enough room on the right.
pub fn place_submenu(
    anchor_row_px: RectInt,
    layout: &MenuPanelLayout,
    work_area: RectInt,
    dpi_scale: f64,
) -> (i32, i32) {
    let margin_l = (f64::from(SHADOW_LEFT) * dpi_scale).round() as i32;
    let margin_t = (f64::from(SHADOW_TOP) * dpi_scale).round() as i32;
    let panel_w = (f64::from(layout.panel_rect.width()) * dpi_scale).round() as i32;
    let panel_h = (f64::from(layout.panel_rect.height()) * dpi_scale).round() as i32;
    let overlap_x = (4.0 * dpi_scale).round() as i32;
    let offset_y = (f64::from(PANEL_PADDING) * dpi_scale).round() as i32;

    let right_x = anchor_row_px.right() - overlap_x;
    let px = if right_x + panel_w <= work_area.right() {
        right_x
    } else {
        (anchor_row_px.left - panel_w + overlap_x).max(work_area.left)
    };
    let py = (anchor_row_px.top - offset_y).clamp(
        work_area.top,
        (work_area.bottom() - panel_h).max(work_area.top),
    );
    (px - margin_l, py - margin_t)
}

/// Shows a modal glass context menu at `(screen_x, screen_y)` and returns the
/// chosen action ID, or `None` when dismissed.
pub fn show_glass_menu(
    owner: Option<HWND>,
    screen_x: i32,
    screen_y: i32,
    items: &[GlassMenuItem],
    theme: ThemeColors,
) -> Option<u32> {
    if items.is_empty() {
        return None;
    }
    let anchor = RectInt::new(screen_x, screen_y, 1, 1);
    let (work_area, _, dpi_scale) = monitor_for_rect(anchor);

    let session = Rc::new(RefCell::new(MenuSession::default()));
    let root_panel =
        GlassMenuPanel::with_session(0, items.to_vec(), theme, None, Rc::clone(&session));
    let (rx, ry) = place_root_menu(
        screen_x,
        screen_y,
        root_panel.layout(),
        work_area,
        dpi_scale,
    );
    let root_opts = WindowOptions {
        title: "GlassFolders Menu",
        x: rx,
        y: ry,
        width_dips: root_panel.layout().window_width,
        height_dips: root_panel.layout().window_height,
        style: WS_POPUP,
        ex_style: WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        owner,
        message_filter: None,
    };
    let Ok(root_win) = LayeredWindow::new(root_opts, root_panel) else {
        return None;
    };
    session.borrow_mut().panel_hwnds.push(root_win.hwnd());
    root_win.show();

    let mut panels: Vec<LayeredWindow> = vec![root_win];
    let mut msg = MSG::default();

    loop {
        if session.borrow().closed {
            break;
        }
        // SAFETY: standard modal Win32 message loop for the open menu windows.
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            if got.0 == 0 {
                // SAFETY: reposts WM_QUIT so the outer app loop also ends.
                unsafe { PostQuitMessage(msg.wParam.0 as i32) };
            }
            break;
        }
        // SAFETY: translates key events and dispatches to the menu's window procs.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Apply any submenu close / open requests queued by menu handlers.
        let close_from = session.borrow_mut().close_submenus_from.take();
        if let Some(level) = close_from {
            let mut returned_focus = false;
            while panels.len() > level {
                if let Some(win) = panels.pop() {
                    let h = win.hwnd();
                    session.borrow_mut().panel_hwnds.retain(|&p| p != h);
                    returned_focus = true;
                }
            }
            if returned_focus && let Some(parent) = panels.last() {
                let _ = parent.with_handler::<GlassMenuPanel, _>(|p| {
                    p.open_submenu_row = None;
                });
                parent.show();
                parent.invalidate();
            }
        }

        let open_req = session.borrow_mut().open_submenu_req.take();
        if let Some(req) = open_req {
            while panels.len() > req.parent_level + 1 {
                if let Some(win) = panels.pop() {
                    let h = win.hwnd();
                    session.borrow_mut().panel_hwnds.retain(|&p| p != h);
                }
            }
            let first_sel = if req.focus_first {
                req.items.iter().position(GlassMenuItem::is_selectable)
            } else {
                None
            };
            let child_panel = GlassMenuPanel::with_session(
                req.parent_level + 1,
                req.items,
                theme,
                first_sel,
                Rc::clone(&session),
            );
            let (cx, cy) = place_submenu(
                req.anchor_row_screen_px,
                child_panel.layout(),
                work_area,
                dpi_scale,
            );
            let child_opts = WindowOptions {
                title: "GlassFolders Submenu",
                x: cx,
                y: cy,
                width_dips: child_panel.layout().window_width,
                height_dips: child_panel.layout().window_height,
                style: WS_POPUP,
                ex_style: WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | if req.focus_first {
                        windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0)
                    } else {
                        WS_EX_NOACTIVATE
                    },
                owner: panels.last().map(LayeredWindow::hwnd),
                message_filter: None,
            };
            if let Ok(child_win) = LayeredWindow::new(child_opts, child_panel) {
                session.borrow_mut().panel_hwnds.push(child_win.hwnd());
                if req.focus_first {
                    child_win.show();
                } else {
                    child_win.show_no_activate();
                }
                panels.push(child_win);
            }
        }
    }

    let chosen = session.borrow().chosen;
    // Destroy child panels top-down before returning.
    while panels.pop().is_some() {}
    chosen
}

#[cfg(test)]
mod tests {
    use gf_win::message_window::send_message;
    use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;

    use super::*;

    #[test]
    fn menu_layout_keyboard_navigation_selection_and_offscreen_render_work() {
        let items = vec![
            GlassMenuItem::action(1, "Open"),
            GlassMenuItem::action_enabled(2, "Disabled item", false),
            GlassMenuItem::Separator,
            GlassMenuItem::submenu(
                "Size",
                vec![
                    GlassMenuItem::checkable(10, "Small", false),
                    GlassMenuItem::checkable(11, "Medium", true),
                    GlassMenuItem::checkable(12, "Large", false),
                ],
            ),
            GlassMenuItem::action(99, "Exit GlassFolders"),
        ];

        // Root has no checkable items, so check column collapses; submenu has checkable items.
        let root_layout = MenuPanelLayout::compute(&items);
        assert!(!root_layout.has_check_col);
        assert!(root_layout.has_arrow_col);
        assert!(root_layout.panel_rect.width() >= PANEL_MIN_WIDTH);

        if let GlassMenuItem::Submenu { items: sub, .. } = &items[3] {
            let sub_layout = MenuPanelLayout::compute(sub);
            assert!(sub_layout.has_check_col);
            assert!(!sub_layout.has_arrow_col);
        }

        // Placement clamps cleanly inside monitor bounds and flips when near right edge.
        let work = RectInt::new(0, 0, 1920, 1040);
        let (x_near_right, _) = place_root_menu(1900, 100, &root_layout, work, 1.0);
        assert!(
            x_near_right + (SHADOW_LEFT + root_layout.panel_rect.width()) as i32 <= work.right()
        );

        // Keyboard navigation skips disabled item (1) and separator (2): 0 -> 3 -> 4.
        let session = Rc::new(RefCell::new(MenuSession::default()));
        let panel = GlassMenuPanel::with_session(
            0,
            items.clone(),
            ThemeColors::DARK,
            None,
            Rc::clone(&session),
        );
        let mut opts = WindowOptions::new(
            "menu-test",
            20_000,
            20_000,
            panel.layout().window_width,
            panel.layout().window_height,
        );
        opts.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = LayeredWindow::new(opts, panel).unwrap();
        let hwnd = window.hwnd();

        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_DOWN as usize), LPARAM(0));
        assert_eq!(
            window.with_handler::<GlassMenuPanel, _>(|p| p.highlighted()),
            Some(Some(0))
        );
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_DOWN as usize), LPARAM(0));
        assert_eq!(
            window.with_handler::<GlassMenuPanel, _>(|p| p.highlighted()),
            Some(Some(3))
        );
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_DOWN as usize), LPARAM(0));
        assert_eq!(
            window.with_handler::<GlassMenuPanel, _>(|p| p.highlighted()),
            Some(Some(4))
        );
        send_message(hwnd, WM_KEYDOWN, WPARAM(VK_RETURN as usize), LPARAM(0));
        assert_eq!(session.borrow().chosen, Some(99));
        assert!(session.borrow().closed);

        // Offscreen rendering works in both dark and light themes with visible panel pixels.
        let dark = GlassMenuPanel::render_offscreen(items.clone(), ThemeColors::DARK, Some(0), 96)
            .expect("render dark menu");
        let light = GlassMenuPanel::render_offscreen(items, ThemeColors::LIGHT, Some(0), 96)
            .expect("render light menu");
        assert!(dark.pixels().iter().any(|&b| b != 0));
        assert!(light.pixels().iter().any(|&b| b != 0));
        assert_ne!(dark.pixels(), light.pixels());
    }
}
