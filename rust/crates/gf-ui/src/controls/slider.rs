//! Glass slider control matching `Themes/Controls.xaml`:
//! 6-DIP rounded track (`ChromeTrack`), blue fill (`ChromeSliderFill`), and
//! 22×22 white circular knob (`ChromeKnob`) with drag highlight and keyboard support.

use std::any::Any;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP,
};

use crate::graphics::{Color, Rect};
use crate::widget::{
    Constraints, Event, EventCtx, EventResponse, PaintCtx, Size, Widget, WidgetId,
};
use crate::window::{CursorKind, MouseButton};

/// Continuous or stepped horizontal slider.
pub struct Slider {
    id: WidgetId,
    min: f64,
    max: f64,
    value: f64,
    step: Option<f64>,
    small_change: f64,
    large_change: f64,
    enabled: bool,
    dragging: bool,
    tooltip: Option<String>,
    on_change: Option<Box<dyn FnMut(f64)>>,
    bounds: Rect,
}

impl Slider {
    const MIN_HEIGHT: f32 = 26.0;
    const TRACK_HEIGHT: f32 = 6.0;
    const KNOB_DIAMETER: f32 = 22.0;

    pub fn new(min: f64, max: f64, value: f64) -> Self {
        let (min, max) = if max >= min { (min, max) } else { (max, min) };
        let span = (max - min).max(1e-9);
        let mut s = Self {
            id: WidgetId::next(),
            min,
            max,
            value,
            step: None,
            small_change: span / 20.0,
            large_change: span / 5.0,
            enabled: true,
            dragging: false,
            tooltip: None,
            on_change: None,
            bounds: Rect::default(),
        };
        s.value = s.normalize(value);
        s
    }

    pub fn with_step(mut self, step: f64) -> Self {
        if step > 0.0 && step.is_finite() {
            self.step = Some(step);
            self.small_change = step;
            self.large_change = step * 5.0;
            self.value = self.normalize(self.value);
        }
        self
    }

    pub fn with_changes(mut self, small: f64, large: f64) -> Self {
        if small > 0.0 {
            self.small_change = small;
        }
        if large > 0.0 {
            self.large_change = large;
        }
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

    pub fn with_on_change(mut self, cb: impl FnMut(f64) + 'static) -> Self {
        self.on_change = Some(Box::new(cb));
        self
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    pub fn set_value(&mut self, value: f64) {
        self.value = self.normalize(value);
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.dragging = false;
        }
    }

    fn normalize(&self, raw: f64) -> f64 {
        let clamped = raw.clamp(self.min, self.max);
        if let Some(step) = self.step {
            let steps = ((clamped - self.min) / step).round();
            (self.min + steps * step).clamp(self.min, self.max)
        } else {
            clamped
        }
    }

    fn fraction(&self) -> f32 {
        let span = self.max - self.min;
        if span <= 0.0 {
            0.0
        } else {
            ((self.value - self.min) / span).clamp(0.0, 1.0) as f32
        }
    }

    fn value_for_x(&self, x: f32) -> f64 {
        let r = Self::KNOB_DIAMETER * 0.5;
        let left = self.bounds.left + r;
        let usable = (self.bounds.width() - Self::KNOB_DIAMETER).max(1.0);
        let frac = ((x - left) / usable).clamp(0.0, 1.0) as f64;
        self.normalize(self.min + frac * (self.max - self.min))
    }

    fn update_value(&mut self, raw: f64) -> bool {
        let next = self.normalize(raw);
        if (next - self.value).abs() > 1e-9 {
            self.value = next;
            if let Some(cb) = self.on_change.as_mut() {
                cb(self.value);
            }
            true
        } else {
            false
        }
    }
}

impl Widget for Slider {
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
        let w = if constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            180.0
        };
        constraints.constrain(Size::new(w, Self::MIN_HEIGHT))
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
        let t = ctx.theme;
        let op = if self.enabled { 1.0 } else { 0.45 };
        let focused = self.enabled && ctx.is_focused(self.id);
        let r = Self::KNOB_DIAMETER * 0.5;
        let cy = self.bounds.top + self.bounds.height() * 0.5;

        let track_left = self.bounds.left + r * 0.3;
        let track_right = (self.bounds.right - r * 0.3).max(track_left + 1.0);
        let track = Rect::new(
            track_left,
            cy - Self::TRACK_HEIGHT * 0.5,
            track_right,
            cy + Self::TRACK_HEIGHT * 0.5,
        );
        ctx.canvas
            .fill_rounded_rect(track, 3.0, t.chrome_track.with_alpha(t.chrome_track.a * op));

        let usable = (self.bounds.width() - Self::KNOB_DIAMETER).max(0.0);
        let knob_cx = self.bounds.left + r + usable * self.fraction();

        let fill_rect = Rect::new(
            track.left,
            track.top,
            knob_cx.clamp(track.left, track.right),
            track.bottom,
        );
        if fill_rect.width() > 0.5 {
            ctx.canvas.fill_rounded_rect(
                fill_rect,
                3.0,
                t.chrome_slider_fill.with_alpha(t.chrome_slider_fill.a * op),
            );
        }

        // Soft knob shadow (BlurRadius 6, ShadowDepth 1.5, Opacity 0.35, #101828).
        ctx.canvas.fill_ellipse(
            knob_cx,
            cy + 1.5,
            r,
            r,
            Color::from_rgba8(0x10, 0x18, 0x28, (0.35 * op * 255.0) as u8),
        );
        ctx.canvas.fill_ellipse(
            knob_cx,
            cy,
            r,
            r,
            t.chrome_knob.with_alpha(t.chrome_knob.a * op),
        );

        let (stroke_color, stroke_w) = if self.dragging {
            (t.chrome_accent, 2.0)
        } else if focused {
            (t.chrome_focus, 2.0)
        } else {
            (t.chrome_control_border, 1.0)
        };
        ctx.canvas.draw_ellipse(
            knob_cx,
            cy,
            r - stroke_w * 0.5,
            r - stroke_w * 0.5,
            stroke_w,
            stroke_color.with_alpha(stroke_color.a * op),
        );
    }

    fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        if !self.enabled {
            return EventResponse::IGNORED;
        }
        match *event {
            Event::MouseDown {
                button: MouseButton::Left,
                x,
                ..
            } => {
                self.dragging = true;
                let v = self.value_for_x(x);
                let _ = self.update_value(v);
                EventResponse::REPAINT
                    .with_focus(self.id)
                    .with_capture(self.id)
            }
            Event::MouseMove { x, .. } if self.dragging => {
                let v = self.value_for_x(x);
                if self.update_value(v) {
                    EventResponse::REPAINT
                } else {
                    EventResponse::HANDLED
                }
            }
            Event::MouseUp {
                button: MouseButton::Left,
                ..
            } if self.dragging => {
                self.dragging = false;
                EventResponse::REPAINT.with_release_capture()
            }
            Event::KeyDown { vk, .. } => {
                let next = if vk == VK_LEFT.0 as u32 || vk == VK_DOWN.0 as u32 {
                    Some(self.value - self.small_change)
                } else if vk == VK_RIGHT.0 as u32 || vk == VK_UP.0 as u32 {
                    Some(self.value + self.small_change)
                } else if vk == VK_PRIOR.0 as u32 {
                    Some(self.value + self.large_change)
                } else if vk == VK_NEXT.0 as u32 {
                    Some(self.value - self.large_change)
                } else if vk == VK_HOME.0 as u32 {
                    Some(self.min)
                } else if vk == VK_END.0 as u32 {
                    Some(self.max)
                } else {
                    None
                };
                if let Some(target) = next {
                    let _ = self.update_value(target);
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
