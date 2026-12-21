//! Retained layout and input-routing widget tree for `gf-ui`.
//!
//! All coordinates and sizes are in DIPs. Layout uses a two-pass
//! [`Widget::measure`] → [`Widget::arrange`] cycle, and input events flow
//! through [`WidgetHost`] for hit-testing, hover, pointer capture, focus
//! (`Tab` / `Shift+Tab`), and themed tooltips.

mod containers;
mod host;

use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};

pub use containers::{Border, BorderStyle, Grid, GridChild, ScrollView, Spacer, Stack, StackChild};
pub(crate) use host::TOOLTIP_TIMER_ID;
pub use host::WidgetHost;

use crate::graphics::{Canvas, Rect};
use crate::theme::ThemeColors;
use crate::window::{CursorKind, Modifiers, MouseButton, WindowContext};

/// Unique identifier assigned to every widget instance in a tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WidgetId(u64);

static NEXT_WIDGET_ID: AtomicU64 = AtomicU64::new(1);

impl WidgetId {
    /// Allocates a fresh unique widget ID.
    pub fn next() -> Self {
        Self(NEXT_WIDGET_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub fn raw(self) -> u64 {
        self.0
    }
}

/// Width and height in DIPs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// Padding or margin insets in DIPs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Edges {
    pub const ZERO: Self = Self {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn all(v: f32) -> Self {
        Self {
            left: v,
            top: v,
            right: v,
            bottom: v,
        }
    }

    pub const fn xy(horizontal: f32, vertical: f32) -> Self {
        Self {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }

    pub fn horizontal(self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(self) -> f32 {
        self.top + self.bottom
    }

    pub fn inset(self, rect: Rect) -> Rect {
        Rect::new(
            rect.left + self.left,
            rect.top + self.top,
            (rect.right - self.right).max(rect.left + self.left),
            (rect.bottom - self.bottom).max(rect.top + self.top),
        )
    }
}

/// Box layout constraints passed during [`Widget::measure`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraints {
    pub min_width: f32,
    pub min_height: f32,
    pub max_width: f32,
    pub max_height: f32,
}

impl Constraints {
    pub const UNBOUNDED: Self = Self {
        min_width: 0.0,
        min_height: 0.0,
        max_width: f32::INFINITY,
        max_height: f32::INFINITY,
    };

    pub fn tight(size: Size) -> Self {
        let w = size.width.max(0.0);
        let h = size.height.max(0.0);
        Self {
            min_width: w,
            min_height: h,
            max_width: w,
            max_height: h,
        }
    }

    pub fn loose(size: Size) -> Self {
        Self {
            min_width: 0.0,
            min_height: 0.0,
            max_width: size.width.max(0.0),
            max_height: size.height.max(0.0),
        }
    }

    pub fn constrain(self, size: Size) -> Size {
        Size {
            width: size
                .width
                .clamp(self.min_width, self.max_width.max(self.min_width)),
            height: size
                .height
                .clamp(self.min_height, self.max_height.max(self.min_height)),
        }
    }

    pub fn deflate(self, edges: Edges) -> Self {
        let h = edges.horizontal();
        let v = edges.vertical();
        let max_w = if self.max_width.is_finite() {
            (self.max_width - h).max(0.0)
        } else {
            f32::INFINITY
        };
        let max_h = if self.max_height.is_finite() {
            (self.max_height - v).max(0.0)
        } else {
            f32::INFINITY
        };
        Self {
            min_width: (self.min_width - h).clamp(0.0, max_w),
            min_height: (self.min_height - v).clamp(0.0, max_h),
            max_width: max_w,
            max_height: max_h,
        }
    }
}

/// Cross-axis alignment used by [`Stack`] and [`Grid`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    #[default]
    Stretch,
}

/// Axis orientation for [`Stack`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    #[default]
    Vertical,
    Horizontal,
}

/// Row or column sizing rule for [`Grid`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrackSize {
    Fixed(f32),
    Auto,
    Star(f32),
}

/// Input event dispatched through the widget tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    MouseMove {
        x: f32,
        y: f32,
    },
    MouseLeave,
    MouseDown {
        button: MouseButton,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    },
    MouseDoubleClick {
        button: MouseButton,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    },
    MouseUp {
        button: MouseButton,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    },
    MouseWheel {
        delta: i32,
        x: f32,
        y: f32,
    },
    KeyDown {
        vk: u32,
        modifiers: Modifiers,
    },
    KeyUp {
        vk: u32,
        modifiers: Modifiers,
    },
    Char(char),
    FocusGained,
    FocusLost,
    Timer(usize),
}

/// Outcome returned by [`Widget::on_event`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventResponse {
    pub handled: bool,
    pub needs_repaint: bool,
    pub request_focus: Option<WidgetId>,
    pub release_focus: bool,
    pub capture_pointer: Option<WidgetId>,
    pub release_capture: bool,
}

impl EventResponse {
    pub const IGNORED: Self = Self {
        handled: false,
        needs_repaint: false,
        request_focus: None,
        release_focus: false,
        capture_pointer: None,
        release_capture: false,
    };

    pub const HANDLED: Self = Self {
        handled: true,
        ..Self::IGNORED
    };

    pub const REPAINT: Self = Self {
        handled: true,
        needs_repaint: true,
        ..Self::IGNORED
    };

    pub fn with_repaint(mut self) -> Self {
        self.needs_repaint = true;
        self
    }

    pub fn with_focus(mut self, id: WidgetId) -> Self {
        self.request_focus = Some(id);
        self
    }

    pub fn with_capture(mut self, id: WidgetId) -> Self {
        self.capture_pointer = Some(id);
        self
    }

    pub fn with_release_capture(mut self) -> Self {
        self.release_capture = true;
        self
    }

    /// Merges a child's response into this one.
    pub fn merge(self, other: Self) -> Self {
        Self {
            handled: self.handled || other.handled,
            needs_repaint: self.needs_repaint || other.needs_repaint,
            request_focus: other.request_focus.or(self.request_focus),
            release_focus: self.release_focus || other.release_focus,
            capture_pointer: other.capture_pointer.or(self.capture_pointer),
            release_capture: self.release_capture || other.release_capture,
        }
    }
}

/// Shared state passed to [`Widget::paint`].
pub struct PaintCtx<'a, 'c> {
    pub canvas: &'a mut Canvas<'c>,
    pub theme: &'a ThemeColors,
    pub is_light: bool,
    pub focused: Option<WidgetId>,
    pub hovered: Option<WidgetId>,
    pub window_focused: bool,
}

impl PaintCtx<'_, '_> {
    pub fn is_focused(&self, id: WidgetId) -> bool {
        self.window_focused && self.focused == Some(id)
    }

    pub fn is_hovered(&self, id: WidgetId) -> bool {
        self.hovered == Some(id)
    }
}

/// Shared state passed to [`Widget::on_event`].
pub struct EventCtx<'a> {
    pub window: Option<&'a WindowContext>,
    pub theme: &'a ThemeColors,
    pub is_light: bool,
    pub focused: Option<WidgetId>,
    pub hovered: Option<WidgetId>,
    pub captured: Option<WidgetId>,
}

impl EventCtx<'_> {
    pub fn is_focused(&self, id: WidgetId) -> bool {
        self.focused == Some(id)
    }

    pub fn is_captured(&self, id: WidgetId) -> bool {
        self.captured == Some(id)
    }
}

/// Retained UI element participating in layout, painting, and event routing.
pub trait Widget: Any {
    fn id(&self) -> WidgetId;
    fn measure(&mut self, constraints: Constraints) -> Size;
    fn arrange(&mut self, bounds: Rect);
    fn bounds(&self) -> Rect;
    fn paint(&self, ctx: &mut PaintCtx<'_, '_>);

    fn enabled(&self) -> bool {
        true
    }

    fn focusable(&self) -> bool {
        false
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<WidgetId> {
        self.bounds().contains(x, y).then(|| self.id())
    }

    fn cursor(&self, _x: f32, _y: f32) -> CursorKind {
        CursorKind::Arrow
    }

    fn tooltip(&self, _x: f32, _y: f32) -> Option<&str> {
        None
    }

    fn collect_focusable(&self, out: &mut Vec<WidgetId>) {
        if self.enabled() && self.focusable() {
            out.push(self.id());
        }
    }

    fn on_event(&mut self, _event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        EventResponse::IGNORED
    }

    /// Delivers a targeted event directly to the widget matching `target` (used
    /// for focus, capture, and targeted mouse leave). Containers forward to
    /// their children until one matches.
    fn dispatch_to(
        &mut self,
        target: WidgetId,
        event: &Event,
        ctx: &mut EventCtx<'_>,
    ) -> Option<EventResponse> {
        if self.id() == target {
            Some(self.on_event(event, ctx))
        } else {
            None
        }
    }

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}
