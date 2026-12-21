//! Themed tooltips (`Themes/Controls.xaml`, `ToolTip`): the panel itself, and
//! [`HoverTip`] for windows too small to draw one inside, such as a desktop
//! folder.

use gf_core::layout::RectInt;
use gf_win::desktop::monitor_for_rect;
use windows::Win32::UI::WindowsAndMessaging::{
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::graphics::{Brush, Canvas, GradientStop, Rect};
use crate::text::{TextStyle, measure_text};
use crate::theme::ThemeColors;
use crate::widget::TOOLTIP_TIMER_ID;
use crate::window::{LayeredWindow, WindowContext, WindowHandler, WindowOptions};

const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 6.0;
const RADIUS: f32 = 10.0;
/// WPF's own delay before a tooltip appears.
const HOVER_DELAY_MS: u32 = 1000;
const HOVER_MAX_TEXT_WIDTH: f32 = 520.0;
/// `Controls.xaml` ToolTip margin: room for the shadow around the panel.
const MARGIN_X: f32 = 8.0;
const MARGIN_TOP: f32 = 4.0;
const MARGIN_BOTTOM: f32 = 12.0;
/// How far below the pointer the panel starts, so the pointer never covers it.
const POINTER_GAP: f32 = 20.0;

fn style(theme: &ThemeColors) -> TextStyle {
    TextStyle::body(12.5, theme.chrome_text).with_wrap(true)
}

/// The panel size for `text`, wrapped at `max_text_width`, in DIPs.
pub fn tooltip_size(text: &str, max_text_width: f32) -> (f32, f32) {
    let metrics = measure_text(text, max_text_width, 200.0, &style(&ThemeColors::DARK));
    (
        (metrics.width.ceil() + PAD_X * 2.0).max(28.0),
        (metrics.height.ceil() + PAD_Y * 2.0).max(24.0),
    )
}

/// Paints the tooltip panel with `text` into `rect`.
pub fn paint_tooltip(canvas: &mut Canvas<'_>, theme: &ThemeColors, text: &str, rect: Rect) {
    // Soft drop shadow (BlurRadius 14, ShadowDepth 3, Opacity 0.35 in Controls.xaml).
    let shadow = Rect::from_xywh(rect.left, rect.top + 3.0, rect.width(), rect.height());
    canvas.fill_rounded_rect(shadow, RADIUS, theme.chrome_shadow_color.with_alpha(0.28));

    let stops = [
        GradientStop::new(0.0, theme.chrome_menu_start),
        GradientStop::new(1.0, theme.chrome_menu_end),
    ];
    let background = Brush::LinearGradient {
        start: (rect.left, rect.top),
        end: (rect.left, rect.bottom),
        stops: &stops,
    };
    canvas.fill_rounded_rect_brush(rect, RADIUS, &background);
    canvas.draw_rounded_rect(
        Rect::new(
            rect.left + 0.5,
            rect.top + 0.5,
            rect.right - 0.5,
            rect.bottom - 0.5,
        ),
        RADIUS,
        theme.chrome_menu_border,
        1.0,
    );
    canvas.draw_text(
        text,
        Rect::new(
            rect.left + PAD_X,
            rect.top + PAD_Y,
            rect.right - PAD_X,
            rect.bottom - PAD_Y,
        ),
        &style(theme),
    );
}

/// Where the tooltip window goes for a pointer at `(x, y)`: below it, or above
/// it at the bottom of the screen, and never past the sides.
fn place(x: i32, y: i32, width: i32, height: i32, gap: i32, area: RectInt) -> (i32, i32) {
    let left = x.clamp(area.left, (area.right() - width).max(area.left));
    let below = y + gap;
    let top = if below + height <= area.bottom() {
        below
    } else {
        (y - height - gap / 4).max(area.top)
    };
    (left, top)
}

struct TipPanel {
    text: String,
    theme: ThemeColors,
    rect: Rect,
}

impl WindowHandler for TipPanel {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        paint_tooltip(canvas, &self.theme, &self.text, self.rect);
    }

    fn hit_test(&self, _x: f32, _y: f32) -> bool {
        false
    }
}

/// A tooltip in a window of its own. The window under the pointer feeds it the
/// text for the spot the pointer is on and forwards its timer.
#[derive(Default)]
pub struct HoverTip {
    text: Option<String>,
    window: Option<LayeredWindow>,
}

impl HoverTip {
    /// Sets what the pointer is on. A new text shows after the usual delay,
    /// and `None` hides the tooltip.
    pub fn set(&mut self, ctx: &WindowContext, text: Option<&str>) {
        let text = text.filter(|t| !t.is_empty());
        if self.text.as_deref() == text {
            return;
        }
        self.window = None;
        self.text = text.map(str::to_owned);
        if self.text.is_some() {
            ctx.set_timer(TOOLTIP_TIMER_ID, HOVER_DELAY_MS);
        } else {
            ctx.kill_timer(TOOLTIP_TIMER_ID);
        }
    }

    /// Hides the tooltip until the pointer moves on to something else, as a
    /// click does.
    pub fn dismiss(&mut self, ctx: &WindowContext) {
        self.window = None;
        ctx.kill_timer(TOOLTIP_TIMER_ID);
    }

    /// Shows the tooltip if `id` is its timer. Returns whether it was.
    pub fn timer(&mut self, ctx: &WindowContext, id: usize, theme: &ThemeColors) -> bool {
        if id != TOOLTIP_TIMER_ID {
            return false;
        }
        ctx.kill_timer(TOOLTIP_TIMER_ID);
        if let Some(text) = self.text.clone() {
            self.window = open(ctx, text, theme);
        }
        true
    }

    pub fn is_visible(&self) -> bool {
        self.window.is_some()
    }
}

fn open(ctx: &WindowContext, text: String, theme: &ThemeColors) -> Option<LayeredWindow> {
    let (x, y) = ctx.cursor_pos_screen();
    let (_, screen, scale) = monitor_for_rect(RectInt::new(x, y, 1, 1));
    let (panel_w, panel_h) = tooltip_size(&text, HOVER_MAX_TEXT_WIDTH);
    let width = panel_w + MARGIN_X * 2.0;
    let height = panel_h + MARGIN_TOP + MARGIN_BOTTOM;
    let px = |dips: f32| (f64::from(dips) * scale).round() as i32;
    let (left, top) = place(x, y, px(width), px(height), px(POINTER_GAP), screen);
    let options = WindowOptions {
        title: "GlassFolders Tooltip",
        x: left,
        y: top,
        width_dips: width,
        height_dips: height,
        style: WS_POPUP,
        ex_style: WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        owner: None,
        message_filter: None,
    };
    let panel = TipPanel {
        text,
        theme: *theme,
        rect: Rect::from_xywh(MARGIN_X, MARGIN_TOP, panel_w, panel_h),
    };
    let window = LayeredWindow::new(options, panel).ok()?;
    window.show_no_activate();
    Some(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectInt = RectInt {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    };

    #[test]
    fn tooltip_sits_below_the_pointer_and_stays_on_the_screen() {
        assert_eq!(place(100, 100, 200, 40, 20, SCREEN), (100, 120));
        assert_eq!(place(1900, 100, 200, 40, 20, SCREEN), (1720, 120));
        assert_eq!(place(100, 1070, 200, 40, 20, SCREEN), (100, 1025));
    }

    #[test]
    fn long_paths_wrap_instead_of_running_off_the_screen() {
        let (short, one_line) = tooltip_size("Work", HOVER_MAX_TEXT_WIDTH);
        let path = r"C:\Users\someone\AppData\Local\Programs\".repeat(6);
        let (long, wrapped) = tooltip_size(&path, HOVER_MAX_TEXT_WIDTH);
        assert!(short < 80.0, "{short}");
        assert!(long <= HOVER_MAX_TEXT_WIDTH + PAD_X * 2.0 + 1.0, "{long}");
        assert!(wrapped > one_line, "{wrapped} vs {one_line}");
    }

    struct Owner(HoverTip);

    impl WindowHandler for Owner {
        fn paint(&mut self, _canvas: &mut Canvas<'_>) {}
    }

    #[test]
    fn a_tooltip_opens_after_the_delay_and_closes_with_a_click_or_when_the_pointer_leaves() {
        let window = LayeredWindow::new(
            WindowOptions::new("tip-test", 20_000, 20_000, 40.0, 40.0),
            Owner(HoverTip::default()),
        )
        .unwrap();
        let visible = window
            .with_handler_ctx::<Owner, _>(|Owner(tip), ctx| {
                let mut seen = Vec::new();
                tip.set(ctx, Some("Work"));
                seen.push(tip.is_visible());
                assert!(!tip.timer(ctx, TOOLTIP_TIMER_ID + 1, &ThemeColors::DARK));
                assert!(tip.timer(ctx, TOOLTIP_TIMER_ID, &ThemeColors::DARK));
                seen.push(tip.is_visible());
                tip.dismiss(ctx);
                // Still on the same spot, so it stays away.
                tip.set(ctx, Some("Work"));
                seen.push(tip.is_visible());
                tip.set(ctx, Some("Games"));
                tip.timer(ctx, TOOLTIP_TIMER_ID, &ThemeColors::LIGHT);
                seen.push(tip.is_visible());
                tip.set(ctx, None);
                seen.push(tip.is_visible());
                seen
            })
            .unwrap();
        assert_eq!(visible, [false, true, false, true, false]);
    }
}
