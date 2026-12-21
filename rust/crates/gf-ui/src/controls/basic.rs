//! Labels, buttons, hyperlinks, toggle switches, segmented controls, and
//! sidebar navigation items matching `Themes/Controls.xaml`.

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE};

use crate::geometry::icons;
use crate::graphics::{Color, Rect};
use crate::text::{TextAlign, TextStyle, measure_text};
use crate::theme::ThemeColors;
use crate::widget::{
    Constraints, Edges, Event, EventCtx, EventResponse, PaintCtx, Size, Widget, WidgetId,
};
use crate::window::{CursorKind, MouseButton};

fn is_activate_key(vk: u32) -> bool {
    vk == VK_SPACE.0 as u32 || vk == VK_RETURN.0 as u32
}

fn with_opacity(color: Color, opacity: f32) -> Color {
    color.with_alpha(color.a * opacity)
}

// ---------------------------------------------------------------------------
// Label
// ---------------------------------------------------------------------------

/// Typography presets matching `Controls.xaml` (`CardTitle`, `BodyText`, `HintText`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelKind {
    /// `CardTitle`: 15 DIP SemiBold Display, `ChromeText`.
    CardTitle,
    /// Primary control/row text: 13.5 DIP Body, `ChromeText`.
    Primary,
    /// `BodyText`: 13 DIP Body, `ChromeTextSecondary`, wrapping.
    Body,
    /// `HintText`: 12 DIP Body, `ChromeTextMuted`, wrapping.
    Hint,
}

/// Text label widget whose ink follows the active [`ThemeColors`].
pub struct Label {
    id: WidgetId,
    text: String,
    kind: LabelKind,
    align: TextAlign,
    wrap: bool,
    font_size_override: Option<f32>,
    semi_bold_override: Option<bool>,
    color_override: Option<Color>,
    bounds: Rect,
}

impl Label {
    pub fn new(text: impl Into<String>, kind: LabelKind) -> Self {
        let wrap = matches!(kind, LabelKind::Body | LabelKind::Hint);
        Self {
            id: WidgetId::next(),
            text: text.into(),
            kind,
            align: TextAlign::Left,
            wrap,
            font_size_override: None,
            semi_bold_override: None,
            color_override: None,
            bounds: Rect::default(),
        }
    }

    pub fn card_title(text: impl Into<String>) -> Self {
        Self::new(text, LabelKind::CardTitle)
    }

    pub fn primary(text: impl Into<String>) -> Self {
        Self::new(text, LabelKind::Primary)
    }

    pub fn body(text: impl Into<String>) -> Self {
        Self::new(text, LabelKind::Body)
    }

    pub fn hint(text: impl Into<String>) -> Self {
        Self::new(text, LabelKind::Hint)
    }

    pub fn with_align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    pub fn with_wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    pub fn with_font_size(mut self, size: f32) -> Self {
        self.font_size_override = Some(size);
        self
    }

    pub fn with_semi_bold(mut self, semi_bold: bool) -> Self {
        self.semi_bold_override = Some(semi_bold);
        self
    }

    pub fn with_color(mut self, color: Color) -> Self {
        self.color_override = Some(color);
        self
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn text_style(&self, theme: &ThemeColors) -> TextStyle {
        let mut style = match self.kind {
            LabelKind::CardTitle => TextStyle::display(15.0, theme.chrome_text),
            LabelKind::Primary => TextStyle::body(13.5, theme.chrome_text),
            LabelKind::Body => TextStyle::body(13.0, theme.chrome_text_secondary),
            LabelKind::Hint => TextStyle::body(12.0, theme.chrome_text_muted),
        };
        style.align = self.align;
        style.wrap = self.wrap;
        style.ellipsis = !self.wrap;
        if let Some(size) = self.font_size_override {
            style.font_size = size;
        }
        if let Some(sb) = self.semi_bold_override {
            style.semi_bold = sb;
        }
        if let Some(c) = self.color_override {
            style.color = c;
        }
        style
    }
}

impl Widget for Label {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let style = self.text_style(&ThemeColors::DARK);
        let max_w = if constraints.max_width.is_finite() {
            constraints.max_width.max(1.0)
        } else {
            10_000.0
        };
        let max_h = if constraints.max_height.is_finite() {
            constraints.max_height.max(1.0)
        } else {
            10_000.0
        };
        let m = measure_text(&self.text, max_w, max_h, &style);
        constraints.constrain(Size::new(
            m.width.ceil(),
            m.height.ceil().max(style.font_size * 1.25),
        ))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let style = self.text_style(ctx.theme);
        ctx.canvas.draw_text(&self.text, self.bounds, &style);
    }

    fn hit_test(&self, _x: f32, _y: f32) -> Option<WidgetId> {
        None
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// Button
// ---------------------------------------------------------------------------

/// Visual style variants from `Themes/Controls.xaml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// `GlassButton`: soft glass pill.
    Glass,
    /// `AccentButton`: primary blue pill.
    Accent,
    /// `DangerButton`: solid red pill for destructive actions.
    Danger,
    /// `PopupGlassButton`: translucent white button inside the blue glass popup.
    PopupGlass,
    /// `GlassIconButton`: 32×32 circular icon button with a 24-unit `Icons.xaml` path.
    Icon(&'static str),
}

/// Interactive button supporting normal, hover, pressed, focused, and disabled states.
pub struct Button {
    id: WidgetId,
    label: String,
    kind: ButtonKind,
    enabled: bool,
    enabled_cell: Option<Rc<Cell<bool>>>,
    pressed: bool,
    min_width: f32,
    tooltip: Option<String>,
    on_click: Option<Box<dyn FnMut()>>,
    bounds: Rect,
}

impl Button {
    pub fn glass(label: impl Into<String>) -> Self {
        Self::new(label, ButtonKind::Glass)
    }

    pub fn accent(label: impl Into<String>) -> Self {
        Self::new(label, ButtonKind::Accent)
    }

    pub fn danger(label: impl Into<String>) -> Self {
        Self::new(label, ButtonKind::Danger)
    }

    pub fn popup_glass(label: impl Into<String>) -> Self {
        Self::new(label, ButtonKind::PopupGlass)
    }

    pub fn icon(icon_path: &'static str) -> Self {
        Self::new("", ButtonKind::Icon(icon_path))
    }

    pub fn new(label: impl Into<String>, kind: ButtonKind) -> Self {
        Self {
            id: WidgetId::next(),
            label: label.into(),
            kind,
            enabled: true,
            enabled_cell: None,
            pressed: false,
            min_width: 52.0,
            tooltip: None,
            on_click: None,
            bounds: Rect::default(),
        }
    }

    pub fn with_enabled_cell(mut self, cell: Rc<Cell<bool>>) -> Self {
        self.enabled_cell = Some(cell);
        self
    }

    fn is_enabled(&self) -> bool {
        self.enabled && self.enabled_cell.as_ref().is_none_or(|c| c.get())
    }

    pub fn with_min_width(mut self, min_width: f32) -> Self {
        self.min_width = min_width.max(0.0);
        self
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn with_on_click(mut self, cb: impl FnMut() + 'static) -> Self {
        self.on_click = Some(Box::new(cb));
        self
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.pressed = false;
        }
    }

    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    fn invoke(&mut self) {
        if self.is_enabled()
            && let Some(cb) = self.on_click.as_mut()
        {
            cb();
        }
    }
}

impl Widget for Button {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn enabled(&self) -> bool {
        self.is_enabled()
    }

    fn focusable(&self) -> bool {
        self.is_enabled()
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let desired = match self.kind {
            ButtonKind::Icon(_) => Size::new(32.0, 32.0),
            ButtonKind::Glass
            | ButtonKind::Accent
            | ButtonKind::Danger
            | ButtonKind::PopupGlass => {
                let semi_bold = matches!(self.kind, ButtonKind::Accent | ButtonKind::Danger);
                let style = TextStyle::body(13.0, Color::WHITE).with_semi_bold(semi_bold);
                let m = measure_text(&self.label, 1000.0, 60.0, &style);
                let pad = Edges::xy(16.0, 7.0);
                Size::new(
                    (m.width.ceil() + pad.horizontal() + 2.0).max(self.min_width),
                    (m.height.ceil() + pad.vertical() + 2.0).max(32.0),
                )
            }
        };
        constraints.constrain(desired)
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn cursor(&self, _x: f32, _y: f32) -> CursorKind {
        if self.is_enabled() {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        }
    }

    fn tooltip(&self, _x: f32, _y: f32) -> Option<&str> {
        self.tooltip.as_deref()
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let enabled = self.is_enabled();
        let hovered = enabled && ctx.is_hovered(self.id);
        let focused = enabled && ctx.is_focused(self.id);
        let pressed = enabled && self.pressed;
        let t = ctx.theme;
        let opacity = if enabled { 1.0 } else { 0.45 };

        match self.kind {
            ButtonKind::Icon(path_str) => {
                let bg = if pressed {
                    t.chrome_control_pressed
                } else if hovered {
                    t.chrome_control
                } else {
                    Color::TRANSPARENT
                };
                let border = if focused {
                    t.chrome_focus
                } else {
                    Color::TRANSPARENT
                };
                if bg.a > 0.0 {
                    ctx.canvas
                        .fill_rounded_rect(self.bounds, 16.0, with_opacity(bg, opacity));
                }
                if border.a > 0.0 {
                    let r = Rect::new(
                        self.bounds.left + 0.5,
                        self.bounds.top + 0.5,
                        self.bounds.right - 0.5,
                        self.bounds.bottom - 0.5,
                    );
                    ctx.canvas
                        .draw_rounded_rect(r, 16.0, with_opacity(border, opacity), 1.0);
                }
                let icon_size = 16.0;
                let ix = self.bounds.left + (self.bounds.width() - icon_size) * 0.5;
                let iy = self.bounds.top + (self.bounds.height() - icon_size) * 0.5;
                ctx.canvas.draw_line_icon(
                    path_str,
                    Rect::from_xywh(ix, iy, icon_size, icon_size),
                    icons::GRID_SIZE,
                    icons::STROKE_WIDTH,
                    with_opacity(t.chrome_text, opacity),
                );
            }
            ButtonKind::Glass
            | ButtonKind::Accent
            | ButtonKind::Danger
            | ButtonKind::PopupGlass => {
                let (bg, fg, base_border, radius, semi_bold, state_opacity) = match self.kind {
                    ButtonKind::Glass => {
                        let bg = if pressed {
                            t.chrome_control_pressed
                        } else if hovered {
                            t.chrome_control_hover
                        } else {
                            t.chrome_control
                        };
                        (bg, t.chrome_text, t.chrome_control_border, 12.0, false, 1.0)
                    }
                    ButtonKind::Accent => {
                        let bg = if hovered {
                            t.chrome_accent_hover
                        } else {
                            t.chrome_accent
                        };
                        let op = if pressed { 0.85 } else { 1.0 };
                        (
                            bg,
                            t.chrome_accent_text,
                            t.chrome_accent_border,
                            12.0,
                            true,
                            op,
                        )
                    }
                    ButtonKind::Danger => {
                        let op = if pressed {
                            0.75
                        } else if hovered {
                            0.88
                        } else {
                            1.0
                        };
                        (
                            t.chrome_danger_solid,
                            Color::WHITE,
                            t.chrome_accent_border,
                            12.0,
                            true,
                            op,
                        )
                    }
                    ButtonKind::PopupGlass => {
                        let bg = if pressed {
                            Color::from_rgba8(0xFF, 0xFF, 0xFF, 0x1A)
                        } else if hovered {
                            crate::theme::tokens::BRUSH_GLASS_SELECTED
                        } else {
                            crate::theme::tokens::BRUSH_GLASS_HOVER
                        };
                        (
                            bg,
                            Color::WHITE,
                            crate::theme::tokens::BRUSH_GLASS_BORDER,
                            14.0,
                            false,
                            1.0,
                        )
                    }
                    ButtonKind::Icon(_) => unreachable!(),
                };
                let eff_op = opacity * state_opacity;
                let border = if focused { t.chrome_focus } else { base_border };
                ctx.canvas
                    .fill_rounded_rect(self.bounds, radius, with_opacity(bg, eff_op));
                let r = Rect::new(
                    self.bounds.left + 0.5,
                    self.bounds.top + 0.5,
                    self.bounds.right - 0.5,
                    self.bounds.bottom - 0.5,
                );
                ctx.canvas
                    .draw_rounded_rect(r, radius, with_opacity(border, eff_op), 1.0);
                let style = TextStyle::body(13.0, with_opacity(fg, eff_op))
                    .with_semi_bold(semi_bold)
                    .with_align(TextAlign::Center)
                    .with_vertical_center(true);
                let inner = Edges::xy(10.0, 2.0).inset(self.bounds);
                ctx.canvas.draw_text(&self.label, inner, &style);
            }
        }
    }

    fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        if !self.is_enabled() {
            return EventResponse::IGNORED;
        }
        match *event {
            Event::MouseDown {
                button: MouseButton::Left,
                ..
            } => {
                self.pressed = true;
                EventResponse::REPAINT
                    .with_focus(self.id)
                    .with_capture(self.id)
            }
            Event::MouseUp {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                if self.pressed {
                    self.pressed = false;
                    if self.bounds.contains(x, y) {
                        self.invoke();
                    }
                    return EventResponse::REPAINT.with_release_capture();
                }
                EventResponse::IGNORED
            }
            Event::MouseLeave => {
                if self.pressed {
                    // Wait for MouseUp while captured, just repaint.
                    return EventResponse::IGNORED.with_repaint();
                }
                EventResponse::IGNORED.with_repaint()
            }
            Event::KeyDown { vk, .. } if is_activate_key(vk) => {
                self.invoke();
                EventResponse::REPAINT
            }
            _ => EventResponse::IGNORED,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// Hyperlink
// ---------------------------------------------------------------------------

/// Clickable themed hyperlink (`ChromeLink`, underlined on hover, hand cursor).
pub struct Hyperlink {
    id: WidgetId,
    text: String,
    enabled: bool,
    tooltip: Option<String>,
    on_click: Option<Box<dyn FnMut()>>,
    bounds: Rect,
}

impl Hyperlink {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            id: WidgetId::next(),
            text: text.into(),
            enabled: true,
            tooltip: None,
            on_click: None,
            bounds: Rect::default(),
        }
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn with_on_click(mut self, cb: impl FnMut() + 'static) -> Self {
        self.on_click = Some(Box::new(cb));
        self
    }

    fn invoke(&mut self) {
        if self.enabled
            && let Some(cb) = self.on_click.as_mut()
        {
            cb();
        }
    }
}

impl Widget for Hyperlink {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn enabled(&self) -> bool {
        self.enabled
    }

    fn focusable(&self) -> bool {
        self.enabled
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let style = TextStyle::body(13.0, Color::WHITE);
        let m = measure_text(&self.text, 1000.0, 40.0, &style);
        constraints.constrain(Size::new(
            m.width.ceil() + 4.0,
            m.height.ceil().max(18.0) + 4.0,
        ))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn cursor(&self, _x: f32, _y: f32) -> CursorKind {
        if self.enabled {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        }
    }

    fn tooltip(&self, _x: f32, _y: f32) -> Option<&str> {
        self.tooltip.as_deref()
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let hovered = self.enabled && ctx.is_hovered(self.id);
        let focused = self.enabled && ctx.is_focused(self.id);
        let op = if self.enabled { 1.0 } else { 0.45 };
        let style = TextStyle::body(13.0, with_opacity(ctx.theme.chrome_link, op))
            .with_underline(hovered || focused)
            .with_vertical_center(true);
        ctx.canvas.draw_text(
            &self.text,
            Rect::new(
                self.bounds.left + 2.0,
                self.bounds.top,
                self.bounds.right - 2.0,
                self.bounds.bottom,
            ),
            &style,
        );
        if focused {
            ctx.canvas
                .draw_rounded_rect(self.bounds, 4.0, ctx.theme.chrome_focus, 1.0);
        }
    }

    fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        if !self.enabled {
            return EventResponse::IGNORED;
        }
        match *event {
            Event::MouseDown {
                button: MouseButton::Left,
                ..
            } => {
                self.invoke();
                EventResponse::REPAINT.with_focus(self.id)
            }
            Event::KeyDown { vk, .. } if is_activate_key(vk) => {
                self.invoke();
                EventResponse::REPAINT
            }
            _ => EventResponse::IGNORED,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// ToggleSwitch (CheckBox in Controls.xaml)
// ---------------------------------------------------------------------------

/// Toggle switch matching `Controls.xaml`'s `CheckBox` template: label on the
/// left, 46×26 pill track with white 20×20 circular knob on the right.
pub struct ToggleSwitch {
    id: WidgetId,
    label: String,
    checked: bool,
    enabled: bool,
    enabled_cell: Option<Rc<Cell<bool>>>,
    tooltip: Option<String>,
    on_change: Option<Box<dyn FnMut(bool)>>,
    bounds: Rect,
}

impl ToggleSwitch {
    const TRACK_W: f32 = 46.0;
    const TRACK_H: f32 = 26.0;
    const KNOB_D: f32 = 20.0;
    const LABEL_GAP: f32 = 16.0;
    const MIN_HEIGHT: f32 = 34.0;

    pub fn new(label: impl Into<String>, checked: bool) -> Self {
        Self {
            id: WidgetId::next(),
            label: label.into(),
            checked,
            enabled: true,
            enabled_cell: None,
            tooltip: None,
            on_change: None,
            bounds: Rect::default(),
        }
    }

    pub fn with_enabled_cell(mut self, cell: Rc<Cell<bool>>) -> Self {
        self.enabled_cell = Some(cell);
        self
    }

    fn is_enabled(&self) -> bool {
        self.enabled && self.enabled_cell.as_ref().is_none_or(|c| c.get())
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn with_on_change(mut self, cb: impl FnMut(bool) + 'static) -> Self {
        self.on_change = Some(Box::new(cb));
        self
    }

    pub fn is_checked(&self) -> bool {
        self.checked
    }

    pub fn set_checked(&mut self, checked: bool) {
        self.checked = checked;
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    fn toggle(&mut self) {
        if !self.is_enabled() {
            return;
        }
        self.checked = !self.checked;
        if let Some(cb) = self.on_change.as_mut() {
            cb(self.checked);
        }
    }
}

impl Widget for ToggleSwitch {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn enabled(&self) -> bool {
        self.is_enabled()
    }

    fn focusable(&self) -> bool {
        self.is_enabled()
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let style = TextStyle::body(13.5, Color::WHITE).with_wrap(true);
        let reserved = Self::TRACK_W + Self::LABEL_GAP;
        let text_max_w = if constraints.max_width.is_finite() {
            (constraints.max_width - reserved).max(40.0)
        } else {
            1000.0
        };
        let m = measure_text(&self.label, text_max_w, 200.0, &style);
        let w = if constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            m.width.ceil() + reserved
        };
        let h = (m.height.ceil() + 8.0).max(Self::MIN_HEIGHT);
        constraints.constrain(Size::new(w, h))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn cursor(&self, _x: f32, _y: f32) -> CursorKind {
        if self.is_enabled() {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        }
    }

    fn tooltip(&self, _x: f32, _y: f32) -> Option<&str> {
        self.tooltip.as_deref()
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let enabled = self.is_enabled();
        let hovered = enabled && ctx.is_hovered(self.id);
        let focused = enabled && ctx.is_focused(self.id);
        let op = if enabled { 1.0 } else { 0.45 };
        let t = ctx.theme;

        let track_left = (self.bounds.right - Self::TRACK_W).max(self.bounds.left);
        let track_top = self.bounds.top + (self.bounds.height() - Self::TRACK_H) * 0.5;
        let track = Rect::from_xywh(track_left, track_top, Self::TRACK_W, Self::TRACK_H);

        let label_rect = Rect::new(
            self.bounds.left,
            self.bounds.top + 4.0,
            (track_left - Self::LABEL_GAP).max(self.bounds.left),
            self.bounds.bottom - 4.0,
        );
        let label_style = TextStyle::body(13.5, with_opacity(t.chrome_text, op))
            .with_wrap(true)
            .with_ellipsis(false)
            .with_vertical_center(true);
        ctx.canvas.draw_text(&self.label, label_rect, &label_style);

        let track_bg = if self.checked {
            t.chrome_accent
        } else {
            t.chrome_track
        };
        ctx.canvas
            .fill_rounded_rect(track, 13.0, with_opacity(track_bg, op));
        let border = if focused {
            t.chrome_focus
        } else if hovered {
            t.chrome_control_border
        } else {
            Color::TRANSPARENT
        };
        if border.a > 0.0 {
            let br = Rect::new(
                track.left + 0.5,
                track.top + 0.5,
                track.right - 0.5,
                track.bottom - 0.5,
            );
            ctx.canvas
                .draw_rounded_rect(br, 13.0, with_opacity(border, op), 1.0);
        }

        let r = Self::KNOB_D * 0.5;
        let cx = if self.checked {
            track.right - 3.0 - r
        } else {
            track.left + 3.0 + r
        };
        let cy = track.top + Self::TRACK_H * 0.5;
        // Soft drop shadow (BlurRadius 4, ShadowDepth 1, Opacity 0.3, #101828).
        ctx.canvas.fill_ellipse(
            cx,
            cy + 1.0,
            r,
            r,
            Color::from_rgba8(0x10, 0x18, 0x28, (0.30 * op * 255.0) as u8),
        );
        ctx.canvas
            .fill_ellipse(cx, cy, r, r, with_opacity(t.chrome_knob, op));
    }

    fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        if !self.is_enabled() {
            return EventResponse::IGNORED;
        }
        match *event {
            Event::MouseDown {
                button: MouseButton::Left,
                ..
            } => {
                self.toggle();
                EventResponse::REPAINT.with_focus(self.id)
            }
            Event::KeyDown { vk, .. } if is_activate_key(vk) => {
                self.toggle();
                EventResponse::REPAINT
            }
            _ => EventResponse::IGNORED,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// SegmentedControl (SegmentedBar + SegmentedItem in Controls.xaml)
// ---------------------------------------------------------------------------

/// Pill segmented choice bar (`SegmentedBar` + `SegmentedItem` from `Controls.xaml`).
pub struct SegmentedControl {
    id: WidgetId,
    items: Vec<String>,
    selected: usize,
    hovered_index: Option<usize>,
    enabled: bool,
    on_change: Option<Box<dyn FnMut(usize)>>,
    item_rects: Vec<Rect>,
    bounds: Rect,
}

impl SegmentedControl {
    const MIN_ITEM_W: f32 = 70.0;
    const ITEM_PAD_X: f32 = 14.0;
    const ITEM_PAD_Y: f32 = 6.0;
    const BAR_PAD: f32 = 3.0;

    pub fn new(items: Vec<String>, selected: usize) -> Self {
        let clamped = if items.is_empty() {
            0
        } else {
            selected.min(items.len() - 1)
        };
        Self {
            id: WidgetId::next(),
            items,
            selected: clamped,
            hovered_index: None,
            enabled: true,
            on_change: None,
            item_rects: Vec::new(),
            bounds: Rect::default(),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn with_on_change(mut self, cb: impl FnMut(usize) + 'static) -> Self {
        self.on_change = Some(Box::new(cb));
        self
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn set_selected(&mut self, index: usize) {
        if !self.items.is_empty() {
            self.selected = index.min(self.items.len() - 1);
        }
    }

    fn select(&mut self, index: usize) {
        if !self.enabled || self.items.is_empty() {
            return;
        }
        let next = index.min(self.items.len() - 1);
        if next != self.selected {
            self.selected = next;
            if let Some(cb) = self.on_change.as_mut() {
                cb(self.selected);
            }
        }
    }

    fn item_widths(&self) -> (Vec<f32>, f32) {
        let style = TextStyle::body(13.0, Color::WHITE);
        let mut widths = Vec::with_capacity(self.items.len());
        let mut max_h = 30.0f32;
        for label in &self.items {
            let m = measure_text(label, 600.0, 40.0, &style);
            widths.push((m.width.ceil() + Self::ITEM_PAD_X * 2.0).max(Self::MIN_ITEM_W));
            max_h = max_h.max(m.height.ceil() + Self::ITEM_PAD_Y * 2.0);
        }
        (widths, max_h)
    }

    fn index_at(&self, x: f32, y: f32) -> Option<usize> {
        self.item_rects.iter().position(|r| r.contains(x, y))
    }
}

impl Widget for SegmentedControl {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn enabled(&self) -> bool {
        self.enabled
    }

    fn focusable(&self) -> bool {
        self.enabled && !self.items.is_empty()
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let (widths, item_h) = self.item_widths();
        let total_w: f32 = widths.iter().sum::<f32>() + (Self::BAR_PAD + 1.0) * 2.0;
        let total_h = item_h + (Self::BAR_PAD + 1.0) * 2.0;
        constraints.constrain(Size::new(total_w, total_h))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        self.item_rects.clear();
        if self.items.is_empty() {
            return;
        }
        let (widths, _) = self.item_widths();
        let inset = Self::BAR_PAD + 1.0;
        let inner = Edges::all(inset).inset(bounds);
        let natural_sum: f32 = widths.iter().sum();
        let scale = if natural_sum > 0.0 && inner.width() < natural_sum {
            inner.width() / natural_sum
        } else {
            1.0
        };
        let mut x = inner.left;
        for w in widths {
            let iw = w * scale;
            self.item_rects
                .push(Rect::from_xywh(x, inner.top, iw, inner.height()));
            x += iw;
        }
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn cursor(&self, _x: f32, _y: f32) -> CursorKind {
        if self.enabled {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        }
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let t = ctx.theme;
        let op = if self.enabled { 1.0 } else { 0.45 };
        let focused = self.enabled && ctx.is_focused(self.id);

        // Outer SegmentedBar pill (CornerRadius 15, ChromeInput, ChromeControlBorder).
        ctx.canvas
            .fill_rounded_rect(self.bounds, 15.0, with_opacity(t.chrome_input, op));
        let outer_border = if focused {
            t.chrome_focus
        } else {
            t.chrome_control_border
        };
        let br = Rect::new(
            self.bounds.left + 0.5,
            self.bounds.top + 0.5,
            self.bounds.right - 0.5,
            self.bounds.bottom - 0.5,
        );
        ctx.canvas
            .draw_rounded_rect(br, 15.0, with_opacity(outer_border, op), 1.0);

        for (idx, (label, &rect)) in self.items.iter().zip(&self.item_rects).enumerate() {
            let is_selected = idx == self.selected;
            let is_hovered = self.enabled && self.hovered_index == Some(idx);
            let (bg, border, fg) = if is_selected {
                (
                    t.chrome_accent,
                    t.chrome_accent_border,
                    t.chrome_accent_text,
                )
            } else if is_hovered {
                (t.chrome_control, Color::TRANSPARENT, t.chrome_text)
            } else {
                (Color::TRANSPARENT, Color::TRANSPARENT, t.chrome_text)
            };
            if bg.a > 0.0 {
                ctx.canvas
                    .fill_rounded_rect(rect, 12.0, with_opacity(bg, op));
            }
            if border.a > 0.0 {
                let ir = Rect::new(
                    rect.left + 0.5,
                    rect.top + 0.5,
                    rect.right - 0.5,
                    rect.bottom - 0.5,
                );
                ctx.canvas
                    .draw_rounded_rect(ir, 12.0, with_opacity(border, op), 1.0);
            }
            let style = TextStyle::body(13.0, with_opacity(fg, op))
                .with_align(TextAlign::Center)
                .with_vertical_center(true);
            ctx.canvas.draw_text(label, rect, &style);
        }
    }

    fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        if !self.enabled {
            return EventResponse::IGNORED;
        }
        match *event {
            Event::MouseMove { x, y } => {
                let next = self.index_at(x, y);
                if next != self.hovered_index {
                    self.hovered_index = next;
                    return EventResponse::REPAINT;
                }
                EventResponse::IGNORED
            }
            Event::MouseLeave => {
                if self.hovered_index.take().is_some() {
                    return EventResponse::IGNORED.with_repaint();
                }
                EventResponse::IGNORED
            }
            Event::MouseDown {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                if let Some(idx) = self.index_at(x, y) {
                    self.select(idx);
                    return EventResponse::REPAINT.with_focus(self.id);
                }
                EventResponse::IGNORED
            }
            Event::KeyDown { vk, .. } => {
                if vk == VK_LEFT.0 as u32 && self.selected > 0 {
                    self.select(self.selected - 1);
                    return EventResponse::REPAINT;
                }
                if vk == VK_RIGHT.0 as u32 && self.selected + 1 < self.items.len() {
                    self.select(self.selected + 1);
                    return EventResponse::REPAINT;
                }
                EventResponse::IGNORED
            }
            _ => EventResponse::IGNORED,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// NavItem (Sidebar RadioButton in Controls.xaml)
// ---------------------------------------------------------------------------

/// Settings sidebar navigation item matching `Controls.xaml`'s `NavItem`:
/// 42-DIP tall pill (radius 14), 20×20 line icon + 14-DIP label, blue when selected.
pub struct NavItem {
    id: WidgetId,
    icon_path: &'static str,
    label: String,
    selected: bool,
    enabled: bool,
    on_select: Option<Box<dyn FnMut()>>,
    bounds: Rect,
}

impl NavItem {
    pub const HEIGHT: f32 = 42.0;

    pub fn new(icon_path: &'static str, label: impl Into<String>, selected: bool) -> Self {
        Self {
            id: WidgetId::next(),
            icon_path,
            label: label.into(),
            selected,
            enabled: true,
            on_select: None,
            bounds: Rect::default(),
        }
    }

    pub fn with_on_select(mut self, cb: impl FnMut() + 'static) -> Self {
        self.on_select = Some(Box::new(cb));
        self
    }

    pub fn is_selected(&self) -> bool {
        self.selected
    }

    pub fn set_selected(&mut self, selected: bool) {
        self.selected = selected;
    }

    fn invoke(&mut self) {
        if self.enabled {
            self.selected = true;
            if let Some(cb) = self.on_select.as_mut() {
                cb();
            }
        }
    }
}

impl Widget for NavItem {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn enabled(&self) -> bool {
        self.enabled
    }

    fn focusable(&self) -> bool {
        self.enabled
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let style = TextStyle::body(14.0, Color::WHITE);
        let m = measure_text(&self.label, 400.0, 40.0, &style);
        let natural_w = 14.0 + 20.0 + 12.0 + m.width.ceil() + 14.0;
        let w = if constraints.max_width.is_finite() {
            constraints
                .max_width
                .max(natural_w.min(constraints.max_width))
        } else {
            natural_w
        };
        constraints.constrain(Size::new(w, Self::HEIGHT))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn cursor(&self, _x: f32, _y: f32) -> CursorKind {
        if self.enabled {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        }
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let hovered = self.enabled && ctx.is_hovered(self.id);
        let focused = self.enabled && ctx.is_focused(self.id);
        let t = ctx.theme;

        let (bg, border, fg) = if self.selected {
            (
                t.chrome_accent,
                if focused {
                    t.chrome_focus
                } else {
                    t.chrome_accent_border
                },
                t.chrome_accent_text,
            )
        } else {
            (
                if hovered {
                    t.chrome_control
                } else {
                    Color::TRANSPARENT
                },
                if focused {
                    t.chrome_focus
                } else {
                    Color::TRANSPARENT
                },
                t.chrome_text,
            )
        };

        if bg.a > 0.0 {
            ctx.canvas.fill_rounded_rect(self.bounds, 14.0, bg);
        }
        if border.a > 0.0 {
            let r = Rect::new(
                self.bounds.left + 0.5,
                self.bounds.top + 0.5,
                self.bounds.right - 0.5,
                self.bounds.bottom - 0.5,
            );
            ctx.canvas.draw_rounded_rect(r, 14.0, border, 1.0);
        }

        let icon_y = self.bounds.top + (self.bounds.height() - 20.0) * 0.5;
        let icon_rect = Rect::from_xywh(self.bounds.left + 14.0, icon_y, 20.0, 20.0);
        ctx.canvas.draw_line_icon(
            self.icon_path,
            icon_rect,
            icons::GRID_SIZE,
            icons::STROKE_WIDTH,
            fg,
        );

        let text_rect = Rect::new(
            self.bounds.left + 14.0 + 20.0 + 12.0,
            self.bounds.top,
            (self.bounds.right - 12.0).max(self.bounds.left + 46.0),
            self.bounds.bottom,
        );
        let style = TextStyle::body(14.0, fg).with_vertical_center(true);
        ctx.canvas.draw_text(&self.label, text_rect, &style);
    }

    fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        if !self.enabled {
            return EventResponse::IGNORED;
        }
        match *event {
            Event::MouseDown {
                button: MouseButton::Left,
                ..
            } => {
                self.invoke();
                EventResponse::REPAINT.with_focus(self.id)
            }
            Event::KeyDown { vk, .. } if is_activate_key(vk) => {
                self.invoke();
                EventResponse::REPAINT
            }
            _ => EventResponse::IGNORED,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
