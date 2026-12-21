//! Layout containers for the retained widget tree: [`Stack`], [`Grid`],
//! [`Border`], [`ScrollView`], and [`Spacer`].

use std::any::Any;

use crate::graphics::{Color, Rect, Transform2D};
use crate::theme::ThemeColors;
use crate::window::{CursorKind, MouseButton};

use super::{
    Align, Constraints, Edges, Event, EventCtx, EventResponse, Orientation, PaintCtx, Size,
    TrackSize, Widget, WidgetId,
};

fn offset_pointer_event(event: &Event, dx: f32, dy: f32) -> Event {
    match *event {
        Event::MouseMove { x, y } => Event::MouseMove {
            x: x + dx,
            y: y + dy,
        },
        Event::MouseDown {
            button,
            x,
            y,
            modifiers,
        } => Event::MouseDown {
            button,
            x: x + dx,
            y: y + dy,
            modifiers,
        },
        Event::MouseDoubleClick {
            button,
            x,
            y,
            modifiers,
        } => Event::MouseDoubleClick {
            button,
            x: x + dx,
            y: y + dy,
            modifiers,
        },
        Event::MouseUp {
            button,
            x,
            y,
            modifiers,
        } => Event::MouseUp {
            button,
            x: x + dx,
            y: y + dy,
            modifiers,
        },
        Event::MouseWheel { delta, x, y } => Event::MouseWheel {
            delta,
            x: x + dx,
            y: y + dy,
        },
        other => other,
    }
}

fn event_point(event: &Event) -> Option<(f32, f32)> {
    match *event {
        Event::MouseMove { x, y }
        | Event::MouseDown { x, y, .. }
        | Event::MouseDoubleClick { x, y, .. }
        | Event::MouseUp { x, y, .. }
        | Event::MouseWheel { x, y, .. } => Some((x, y)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Spacer
// ---------------------------------------------------------------------------

/// Fixed-size empty layout spacer.
pub struct Spacer {
    id: WidgetId,
    size: Size,
    bounds: Rect,
}

impl Spacer {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            id: WidgetId::next(),
            size: Size::new(width.max(0.0), height.max(0.0)),
            bounds: Rect::default(),
        }
    }
}

impl Widget for Spacer {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        constraints.constrain(self.size)
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, _ctx: &mut PaintCtx<'_, '_>) {}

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
// Stack
// ---------------------------------------------------------------------------

/// One child entry inside a [`Stack`].
pub struct StackChild {
    pub widget: Box<dyn Widget>,
    /// Flex weight along the main axis (`0.0` = intrinsic size).
    pub flex: f32,
    pub margin: Edges,
    measured: Size,
}

impl StackChild {
    pub fn fixed(widget: Box<dyn Widget>) -> Self {
        Self {
            widget,
            flex: 0.0,
            margin: Edges::ZERO,
            measured: Size::ZERO,
        }
    }

    pub fn flex(widget: Box<dyn Widget>, flex: f32) -> Self {
        Self {
            widget,
            flex: flex.max(0.0),
            margin: Edges::ZERO,
            measured: Size::ZERO,
        }
    }

    pub fn with_margin(mut self, margin: Edges) -> Self {
        self.margin = margin;
        self
    }
}

/// Vertical or horizontal linear layout container with optional spacing,
/// padding, cross-axis alignment, and flex children.
pub struct Stack {
    id: WidgetId,
    orientation: Orientation,
    spacing: f32,
    cross_align: Align,
    padding: Edges,
    children: Vec<StackChild>,
    bounds: Rect,
}

impl Stack {
    pub fn vertical() -> Self {
        Self {
            id: WidgetId::next(),
            orientation: Orientation::Vertical,
            spacing: 0.0,
            cross_align: Align::Stretch,
            padding: Edges::ZERO,
            children: Vec::new(),
            bounds: Rect::default(),
        }
    }

    pub fn horizontal() -> Self {
        Self {
            orientation: Orientation::Horizontal,
            cross_align: Align::Center,
            ..Self::vertical()
        }
    }

    pub fn with_spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.max(0.0);
        self
    }

    pub fn with_cross_align(mut self, align: Align) -> Self {
        self.cross_align = align;
        self
    }

    pub fn with_padding(mut self, padding: Edges) -> Self {
        self.padding = padding;
        self
    }

    pub fn push(&mut self, widget: Box<dyn Widget>) {
        self.children.push(StackChild::fixed(widget));
    }

    pub fn push_flex(&mut self, widget: Box<dyn Widget>, flex: f32) {
        self.children.push(StackChild::flex(widget, flex));
    }

    pub fn push_child(&mut self, child: StackChild) {
        self.children.push(child);
    }

    pub fn child(mut self, widget: Box<dyn Widget>) -> Self {
        self.push(widget);
        self
    }

    pub fn flex_child(mut self, widget: Box<dyn Widget>, flex: f32) -> Self {
        self.push_flex(widget, flex);
        self
    }

    pub fn children(&self) -> &[StackChild] {
        &self.children
    }

    pub fn children_mut(&mut self) -> &mut [StackChild] {
        &mut self.children
    }
}

impl Widget for Stack {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let inner = constraints.deflate(self.padding);
        let n = self.children.len();
        let total_gap = if n > 1 {
            self.spacing * (n - 1) as f32
        } else {
            0.0
        };

        let mut fixed_main = 0.0f32;
        let mut max_cross = 0.0f32;
        let mut total_flex = 0.0f32;

        // Pass 1: measure non-flex children.
        for child in &mut self.children {
            if child.flex > 0.0 {
                total_flex += child.flex;
                continue;
            }
            let c = match self.orientation {
                Orientation::Vertical => Constraints {
                    min_width: if self.cross_align == Align::Stretch && inner.max_width.is_finite()
                    {
                        (inner.max_width - child.margin.horizontal()).max(0.0)
                    } else {
                        0.0
                    },
                    min_height: 0.0,
                    max_width: if inner.max_width.is_finite() {
                        (inner.max_width - child.margin.horizontal()).max(0.0)
                    } else {
                        f32::INFINITY
                    },
                    max_height: f32::INFINITY,
                },
                Orientation::Horizontal => Constraints {
                    min_width: 0.0,
                    min_height: if self.cross_align == Align::Stretch
                        && inner.max_height.is_finite()
                    {
                        (inner.max_height - child.margin.vertical()).max(0.0)
                    } else {
                        0.0
                    },
                    max_width: f32::INFINITY,
                    max_height: if inner.max_height.is_finite() {
                        (inner.max_height - child.margin.vertical()).max(0.0)
                    } else {
                        f32::INFINITY
                    },
                },
            };
            let sz = child.widget.measure(c);
            child.measured = sz;
            match self.orientation {
                Orientation::Vertical => {
                    fixed_main += sz.height + child.margin.vertical();
                    max_cross = max_cross.max(sz.width + child.margin.horizontal());
                }
                Orientation::Horizontal => {
                    fixed_main += sz.width + child.margin.horizontal();
                    max_cross = max_cross.max(sz.height + child.margin.vertical());
                }
            }
        }

        // Pass 2: measure flex children with remaining main-axis space.
        let main_limit = match self.orientation {
            Orientation::Vertical => inner.max_height,
            Orientation::Horizontal => inner.max_width,
        };
        let remaining = if main_limit.is_finite() {
            (main_limit - fixed_main - total_gap).max(0.0)
        } else {
            f32::INFINITY
        };
        let mut flex_main = 0.0f32;
        if total_flex > 0.0 {
            for child in &mut self.children {
                if child.flex <= 0.0 {
                    continue;
                }
                let share = if remaining.is_finite() {
                    remaining * (child.flex / total_flex)
                } else {
                    f32::INFINITY
                };
                let c = match self.orientation {
                    Orientation::Vertical => Constraints {
                        min_width: if self.cross_align == Align::Stretch
                            && inner.max_width.is_finite()
                        {
                            (inner.max_width - child.margin.horizontal()).max(0.0)
                        } else {
                            0.0
                        },
                        min_height: if share.is_finite() {
                            (share - child.margin.vertical()).max(0.0)
                        } else {
                            0.0
                        },
                        max_width: if inner.max_width.is_finite() {
                            (inner.max_width - child.margin.horizontal()).max(0.0)
                        } else {
                            f32::INFINITY
                        },
                        max_height: if share.is_finite() {
                            (share - child.margin.vertical()).max(0.0)
                        } else {
                            f32::INFINITY
                        },
                    },
                    Orientation::Horizontal => Constraints {
                        min_width: if share.is_finite() {
                            (share - child.margin.horizontal()).max(0.0)
                        } else {
                            0.0
                        },
                        min_height: if self.cross_align == Align::Stretch
                            && inner.max_height.is_finite()
                        {
                            (inner.max_height - child.margin.vertical()).max(0.0)
                        } else {
                            0.0
                        },
                        max_width: if share.is_finite() {
                            (share - child.margin.horizontal()).max(0.0)
                        } else {
                            f32::INFINITY
                        },
                        max_height: if inner.max_height.is_finite() {
                            (inner.max_height - child.margin.vertical()).max(0.0)
                        } else {
                            f32::INFINITY
                        },
                    },
                };
                let sz = child.widget.measure(c);
                child.measured = sz;
                match self.orientation {
                    Orientation::Vertical => {
                        flex_main += sz.height + child.margin.vertical();
                        max_cross = max_cross.max(sz.width + child.margin.horizontal());
                    }
                    Orientation::Horizontal => {
                        flex_main += sz.width + child.margin.horizontal();
                        max_cross = max_cross.max(sz.height + child.margin.vertical());
                    }
                }
            }
        }

        let total_main = fixed_main + flex_main + total_gap;
        let desired = match self.orientation {
            Orientation::Vertical => Size::new(
                max_cross + self.padding.horizontal(),
                total_main + self.padding.vertical(),
            ),
            Orientation::Horizontal => Size::new(
                total_main + self.padding.horizontal(),
                max_cross + self.padding.vertical(),
            ),
        };
        constraints.constrain(desired)
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        let inner = self.padding.inset(bounds);
        let n = self.children.len();
        let total_gap = if n > 1 {
            self.spacing * (n - 1) as f32
        } else {
            0.0
        };
        let mut fixed_main = 0.0f32;
        let mut total_flex = 0.0f32;
        for child in &self.children {
            if child.flex > 0.0 {
                total_flex += child.flex;
            } else {
                fixed_main += match self.orientation {
                    Orientation::Vertical => child.measured.height + child.margin.vertical(),
                    Orientation::Horizontal => child.measured.width + child.margin.horizontal(),
                };
            }
        }
        let avail_main = match self.orientation {
            Orientation::Vertical => inner.height(),
            Orientation::Horizontal => inner.width(),
        };
        let rem_flex = (avail_main - fixed_main - total_gap).max(0.0);

        let mut cursor = match self.orientation {
            Orientation::Vertical => inner.top,
            Orientation::Horizontal => inner.left,
        };
        for child in &mut self.children {
            let main_span = if child.flex > 0.0 && total_flex > 0.0 {
                rem_flex * (child.flex / total_flex)
            } else {
                match self.orientation {
                    Orientation::Vertical => child.measured.height + child.margin.vertical(),
                    Orientation::Horizontal => child.measured.width + child.margin.horizontal(),
                }
            };
            let rect = match self.orientation {
                Orientation::Vertical => {
                    let avail_w = (inner.width() - child.margin.horizontal()).max(0.0);
                    let w = match self.cross_align {
                        Align::Stretch => avail_w,
                        _ => child.measured.width.min(avail_w),
                    };
                    let x = match self.cross_align {
                        Align::Start | Align::Stretch => inner.left + child.margin.left,
                        Align::Center => inner.left + child.margin.left + (avail_w - w) * 0.5,
                        Align::End => inner.right - child.margin.right - w,
                    };
                    let h = (main_span - child.margin.vertical()).max(0.0);
                    Rect::from_xywh(x, cursor + child.margin.top, w, h)
                }
                Orientation::Horizontal => {
                    let avail_h = (inner.height() - child.margin.vertical()).max(0.0);
                    let h = match self.cross_align {
                        Align::Stretch => avail_h,
                        _ => child.measured.height.min(avail_h),
                    };
                    let y = match self.cross_align {
                        Align::Start | Align::Stretch => inner.top + child.margin.top,
                        Align::Center => inner.top + child.margin.top + (avail_h - h) * 0.5,
                        Align::End => inner.bottom - child.margin.bottom - h,
                    };
                    let w = (main_span - child.margin.horizontal()).max(0.0);
                    Rect::from_xywh(cursor + child.margin.left, y, w, h)
                }
            };
            child.widget.arrange(rect);
            cursor += main_span + self.spacing;
        }
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        for child in &self.children {
            child.widget.paint(ctx);
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<WidgetId> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        for child in self.children.iter().rev() {
            if let Some(hit) = child.widget.hit_test(x, y) {
                return Some(hit);
            }
        }
        None
    }

    fn cursor(&self, x: f32, y: f32) -> CursorKind {
        for child in self.children.iter().rev() {
            if child.widget.bounds().contains(x, y) {
                return child.widget.cursor(x, y);
            }
        }
        CursorKind::Arrow
    }

    fn tooltip(&self, x: f32, y: f32) -> Option<&str> {
        for child in self.children.iter().rev() {
            if child.widget.bounds().contains(x, y)
                && let Some(tip) = child.widget.tooltip(x, y)
            {
                return Some(tip);
            }
        }
        None
    }

    fn collect_focusable(&self, out: &mut Vec<WidgetId>) {
        for child in &self.children {
            child.widget.collect_focusable(out);
        }
    }

    fn on_event(&mut self, event: &Event, ctx: &mut EventCtx<'_>) -> EventResponse {
        if let Some((x, y)) = event_point(event) {
            for child in self.children.iter_mut().rev() {
                if child.widget.bounds().contains(x, y) {
                    let resp = child.widget.on_event(event, ctx);
                    if resp.handled {
                        return resp;
                    }
                }
            }
        }
        EventResponse::IGNORED
    }

    fn dispatch_to(
        &mut self,
        target: WidgetId,
        event: &Event,
        ctx: &mut EventCtx<'_>,
    ) -> Option<EventResponse> {
        if self.id == target {
            return Some(self.on_event(event, ctx));
        }
        for child in &mut self.children {
            if let Some(resp) = child.widget.dispatch_to(target, event, ctx) {
                return Some(resp);
            }
        }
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
// Grid
// ---------------------------------------------------------------------------

/// One placed child inside a [`Grid`].
pub struct GridChild {
    pub widget: Box<dyn Widget>,
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
    pub h_align: Align,
    pub v_align: Align,
    measured: Size,
}

impl GridChild {
    pub fn new(widget: Box<dyn Widget>, row: usize, col: usize) -> Self {
        Self {
            widget,
            row,
            col,
            row_span: 1,
            col_span: 1,
            h_align: Align::Stretch,
            v_align: Align::Stretch,
            measured: Size::ZERO,
        }
    }

    pub fn with_span(mut self, row_span: usize, col_span: usize) -> Self {
        self.row_span = row_span.max(1);
        self.col_span = col_span.max(1);
        self
    }

    pub fn with_align(mut self, h_align: Align, v_align: Align) -> Self {
        self.h_align = h_align;
        self.v_align = v_align;
        self
    }
}

/// 2D table layout supporting `Fixed`, `Auto`, and `Star` rows and columns.
pub struct Grid {
    id: WidgetId,
    rows: Vec<TrackSize>,
    columns: Vec<TrackSize>,
    row_gap: f32,
    col_gap: f32,
    padding: Edges,
    children: Vec<GridChild>,
    resolved_rows: Vec<f32>,
    resolved_cols: Vec<f32>,
    bounds: Rect,
}

impl Grid {
    pub fn new(rows: Vec<TrackSize>, columns: Vec<TrackSize>) -> Self {
        Self {
            id: WidgetId::next(),
            rows,
            columns,
            row_gap: 0.0,
            col_gap: 0.0,
            padding: Edges::ZERO,
            children: Vec::new(),
            resolved_rows: Vec::new(),
            resolved_cols: Vec::new(),
            bounds: Rect::default(),
        }
    }

    pub fn with_gaps(mut self, row_gap: f32, col_gap: f32) -> Self {
        self.row_gap = row_gap.max(0.0);
        self.col_gap = col_gap.max(0.0);
        self
    }

    pub fn with_padding(mut self, padding: Edges) -> Self {
        self.padding = padding;
        self
    }

    pub fn push(&mut self, child: GridChild) {
        self.children.push(child);
    }

    pub fn child(mut self, child: GridChild) -> Self {
        self.push(child);
        self
    }

    pub fn children(&self) -> &[GridChild] {
        &self.children
    }

    fn resolve_tracks(&mut self, max_w: f32, max_h: f32) {
        let num_cols = self.columns.len().max(1);
        let num_rows = self.rows.len().max(1);
        let mut col_sizes = vec![0.0f32; num_cols];
        let mut row_sizes = vec![0.0f32; num_rows];

        for (i, &t) in self.columns.iter().enumerate() {
            if let TrackSize::Fixed(v) = t {
                col_sizes[i] = v.max(0.0);
            }
        }
        for (i, &t) in self.rows.iter().enumerate() {
            if let TrackSize::Fixed(v) = t {
                row_sizes[i] = v.max(0.0);
            }
        }

        // Measure Auto columns using single-column children.
        for child in &mut self.children {
            let col = child.col.min(num_cols - 1);
            if child.col_span == 1 && matches!(self.columns.get(col), Some(TrackSize::Auto)) {
                let sz = child.widget.measure(Constraints::UNBOUNDED);
                child.measured = sz;
                col_sizes[col] = col_sizes[col].max(sz.width);
            }
        }

        // Distribute remaining width across Star columns.
        let total_col_gaps = if num_cols > 1 {
            self.col_gap * (num_cols - 1) as f32
        } else {
            0.0
        };
        let fixed_and_auto_w: f32 = col_sizes.iter().sum();
        let total_col_stars: f32 = self
            .columns
            .iter()
            .filter_map(|t| match *t {
                TrackSize::Star(w) => Some(w.max(0.0)),
                _ => None,
            })
            .sum();
        if total_col_stars > 0.0 && max_w.is_finite() {
            let rem_w = (max_w - fixed_and_auto_w - total_col_gaps).max(0.0);
            for (i, &t) in self.columns.iter().enumerate() {
                if let TrackSize::Star(w) = t {
                    col_sizes[i] = rem_w * (w.max(0.0) / total_col_stars);
                }
            }
        }

        // Measure all children with their resolved column widths to size Auto rows.
        for child in &mut self.children {
            let col = child.col.min(num_cols - 1);
            let col_end = (col + child.col_span).min(num_cols);
            let cell_w: f32 = col_sizes[col..col_end].iter().sum::<f32>()
                + self.col_gap * (col_end - col).saturating_sub(1) as f32;
            let row = child.row.min(num_rows - 1);
            let max_cell_h = if child.row_span == 1 {
                match self.rows.get(row) {
                    Some(TrackSize::Fixed(h)) => h.max(0.0),
                    _ => f32::INFINITY,
                }
            } else {
                f32::INFINITY
            };
            let c = Constraints {
                min_width: if child.h_align == Align::Stretch {
                    cell_w
                } else {
                    0.0
                },
                min_height: 0.0,
                max_width: if cell_w > 0.0 { cell_w } else { f32::INFINITY },
                max_height: max_cell_h,
            };
            let sz = child.widget.measure(c);
            child.measured = sz;
            if child.row_span == 1 && matches!(self.rows.get(row), Some(TrackSize::Auto)) {
                row_sizes[row] = row_sizes[row].max(sz.height);
            }
            if child.col_span == 1
                && matches!(self.columns.get(col), Some(TrackSize::Star(_)))
                && !max_w.is_finite()
            {
                col_sizes[col] = col_sizes[col].max(sz.width);
            }
        }

        // Distribute remaining height across Star rows.
        let total_row_gaps = if num_rows > 1 {
            self.row_gap * (num_rows - 1) as f32
        } else {
            0.0
        };
        let fixed_and_auto_h: f32 = row_sizes.iter().sum();
        let total_row_stars: f32 = self
            .rows
            .iter()
            .filter_map(|t| match *t {
                TrackSize::Star(w) => Some(w.max(0.0)),
                _ => None,
            })
            .sum();
        if total_row_stars > 0.0 {
            if max_h.is_finite() {
                let rem_h = (max_h - fixed_and_auto_h - total_row_gaps).max(0.0);
                for (i, &t) in self.rows.iter().enumerate() {
                    if let TrackSize::Star(w) = t {
                        row_sizes[i] = rem_h * (w.max(0.0) / total_row_stars);
                    }
                }
            } else {
                for child in &self.children {
                    let row = child.row.min(num_rows - 1);
                    if child.row_span == 1 && matches!(self.rows.get(row), Some(TrackSize::Star(_)))
                    {
                        row_sizes[row] = row_sizes[row].max(child.measured.height);
                    }
                }
            }
        }

        self.resolved_cols = col_sizes;
        self.resolved_rows = row_sizes;
    }
}

impl Widget for Grid {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let inner = constraints.deflate(self.padding);
        self.resolve_tracks(inner.max_width, inner.max_height);
        let total_w: f32 = self.resolved_cols.iter().sum::<f32>()
            + self.col_gap * self.resolved_cols.len().saturating_sub(1) as f32;
        let total_h: f32 = self.resolved_rows.iter().sum::<f32>()
            + self.row_gap * self.resolved_rows.len().saturating_sub(1) as f32;
        constraints.constrain(Size::new(
            total_w + self.padding.horizontal(),
            total_h + self.padding.vertical(),
        ))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        let inner = self.padding.inset(bounds);
        self.resolve_tracks(inner.width(), inner.height());

        let mut col_x = Vec::with_capacity(self.resolved_cols.len());
        let mut x = inner.left;
        for &w in &self.resolved_cols {
            col_x.push(x);
            x += w + self.col_gap;
        }
        let mut row_y = Vec::with_capacity(self.resolved_rows.len());
        let mut y = inner.top;
        for &h in &self.resolved_rows {
            row_y.push(y);
            y += h + self.row_gap;
        }

        let num_cols = self.resolved_cols.len();
        let num_rows = self.resolved_rows.len();
        for child in &mut self.children {
            let col = child.col.min(num_cols - 1);
            let col_end = (col + child.col_span).min(num_cols);
            let row = child.row.min(num_rows - 1);
            let row_end = (row + child.row_span).min(num_rows);

            let cell_x = col_x[col];
            let cell_y = row_y[row];
            let cell_w: f32 = self.resolved_cols[col..col_end].iter().sum::<f32>()
                + self.col_gap * (col_end - col).saturating_sub(1) as f32;
            let cell_h: f32 = self.resolved_rows[row..row_end].iter().sum::<f32>()
                + self.row_gap * (row_end - row).saturating_sub(1) as f32;

            let w = match child.h_align {
                Align::Stretch => cell_w,
                _ => child.measured.width.min(cell_w),
            };
            let h = match child.v_align {
                Align::Stretch => cell_h,
                _ => child.measured.height.min(cell_h),
            };
            let cx = match child.h_align {
                Align::Start | Align::Stretch => cell_x,
                Align::Center => cell_x + (cell_w - w) * 0.5,
                Align::End => cell_x + (cell_w - w),
            };
            let cy = match child.v_align {
                Align::Start | Align::Stretch => cell_y,
                Align::Center => cell_y + (cell_h - h) * 0.5,
                Align::End => cell_y + (cell_h - h),
            };
            child.widget.arrange(Rect::from_xywh(cx, cy, w, h));
        }
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        for child in &self.children {
            child.widget.paint(ctx);
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<WidgetId> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        for child in self.children.iter().rev() {
            if let Some(hit) = child.widget.hit_test(x, y) {
                return Some(hit);
            }
        }
        None
    }

    fn cursor(&self, x: f32, y: f32) -> CursorKind {
        for child in self.children.iter().rev() {
            if child.widget.bounds().contains(x, y) {
                return child.widget.cursor(x, y);
            }
        }
        CursorKind::Arrow
    }

    fn tooltip(&self, x: f32, y: f32) -> Option<&str> {
        for child in self.children.iter().rev() {
            if child.widget.bounds().contains(x, y)
                && let Some(tip) = child.widget.tooltip(x, y)
            {
                return Some(tip);
            }
        }
        None
    }

    fn collect_focusable(&self, out: &mut Vec<WidgetId>) {
        for child in &self.children {
            child.widget.collect_focusable(out);
        }
    }

    fn on_event(&mut self, event: &Event, ctx: &mut EventCtx<'_>) -> EventResponse {
        if let Some((x, y)) = event_point(event) {
            for child in self.children.iter_mut().rev() {
                if child.widget.bounds().contains(x, y) {
                    let resp = child.widget.on_event(event, ctx);
                    if resp.handled {
                        return resp;
                    }
                }
            }
        }
        EventResponse::IGNORED
    }

    fn dispatch_to(
        &mut self,
        target: WidgetId,
        event: &Event,
        ctx: &mut EventCtx<'_>,
    ) -> Option<EventResponse> {
        if self.id == target {
            return Some(self.on_event(event, ctx));
        }
        for child in &mut self.children {
            if let Some(resp) = child.widget.dispatch_to(target, event, ctx) {
                return Some(resp);
            }
        }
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
// Border
// ---------------------------------------------------------------------------

/// Visual style preset or custom colours for [`Border`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BorderStyle {
    /// Custom fixed fill and border colours.
    Custom {
        background: Option<Color>,
        border: Option<Color>,
    },
    /// `GlassCard` border from `Controls.xaml` (`ChromeCard`, `ChromeCardBorder`).
    SettingsCard,
    /// `SegmentedBar` container from `Controls.xaml` (`ChromeInput`, `ChromeControlBorder`).
    SegmentedBar,
    /// Sidebar panel fill (`ChromeSidebar`).
    Sidebar,
    /// List row surface (`ChromeRow`, no border).
    Row,
    /// List row card (`ChromeRow` + `ChromeCardBorder`, e.g. About publisher card).
    RowCard,
}

impl BorderStyle {
    fn resolve(self, theme: &ThemeColors) -> (Option<Color>, Option<Color>) {
        match self {
            Self::Custom { background, border } => (background, border),
            Self::SettingsCard => (Some(theme.chrome_card), Some(theme.chrome_card_border)),
            Self::SegmentedBar => (Some(theme.chrome_input), Some(theme.chrome_control_border)),
            Self::Sidebar => (Some(theme.chrome_sidebar), None),
            Self::Row => (Some(theme.chrome_row), None),
            Self::RowCard => (Some(theme.chrome_row), Some(theme.chrome_card_border)),
        }
    }
}

/// Decorative container with optional rounded background, border stroke,
/// padding, and size constraints around a single child.
pub struct Border {
    id: WidgetId,
    style: BorderStyle,
    border_width: f32,
    corner_radius: f32,
    padding: Edges,
    min_width: f32,
    min_height: f32,
    fixed_width: Option<f32>,
    fixed_height: Option<f32>,
    child: Option<Box<dyn Widget>>,
    bounds: Rect,
}

impl Border {
    pub fn new(child: Box<dyn Widget>) -> Self {
        Self {
            id: WidgetId::next(),
            style: BorderStyle::Custom {
                background: None,
                border: None,
            },
            border_width: 0.0,
            corner_radius: 0.0,
            padding: Edges::ZERO,
            min_width: 0.0,
            min_height: 0.0,
            fixed_width: None,
            fixed_height: None,
            child: Some(child),
            bounds: Rect::default(),
        }
    }

    pub fn empty() -> Self {
        Self {
            id: WidgetId::next(),
            style: BorderStyle::Custom {
                background: None,
                border: None,
            },
            border_width: 0.0,
            corner_radius: 0.0,
            padding: Edges::ZERO,
            min_width: 0.0,
            min_height: 0.0,
            fixed_width: None,
            fixed_height: None,
            child: None,
            bounds: Rect::default(),
        }
    }

    /// Settings card style matching `Controls.xaml`'s `GlassCard` border
    /// (`CornerRadius=18`, `Padding=20,16`, `BorderThickness=1`).
    pub fn settings_card(child: Box<dyn Widget>) -> Self {
        Self::new(child)
            .with_style(BorderStyle::SettingsCard)
            .with_border_width(1.0)
            .with_corner_radius(18.0)
            .with_padding(Edges::xy(20.0, 16.0))
    }

    /// Segmented bar container matching `Controls.xaml`'s `SegmentedBar`
    /// (`CornerRadius=15`, `Padding=3`, `BorderThickness=1`).
    pub fn segmented_bar(child: Box<dyn Widget>) -> Self {
        Self::new(child)
            .with_style(BorderStyle::SegmentedBar)
            .with_border_width(1.0)
            .with_corner_radius(15.0)
            .with_padding(Edges::all(3.0))
    }

    pub fn with_style(mut self, style: BorderStyle) -> Self {
        self.style = style;
        self
    }

    pub fn with_background(mut self, color: Color) -> Self {
        let border = match self.style {
            BorderStyle::Custom { border, .. } => border,
            _ => None,
        };
        self.style = BorderStyle::Custom {
            background: Some(color),
            border,
        };
        self
    }

    pub fn with_border(mut self, color: Color, width: f32) -> Self {
        let background = match self.style {
            BorderStyle::Custom { background, .. } => background,
            _ => None,
        };
        self.style = BorderStyle::Custom {
            background,
            border: Some(color),
        };
        self.border_width = width.max(0.0);
        self
    }

    pub fn with_border_width(mut self, width: f32) -> Self {
        self.border_width = width.max(0.0);
        self
    }

    pub fn with_corner_radius(mut self, radius: f32) -> Self {
        self.corner_radius = radius.max(0.0);
        self
    }

    pub fn with_padding(mut self, padding: Edges) -> Self {
        self.padding = padding;
        self
    }

    pub fn with_min_size(mut self, min_width: f32, min_height: f32) -> Self {
        self.min_width = min_width.max(0.0);
        self.min_height = min_height.max(0.0);
        self
    }

    pub fn with_fixed_size(mut self, width: Option<f32>, height: Option<f32>) -> Self {
        self.fixed_width = width.map(|v| v.max(0.0));
        self.fixed_height = height.map(|v| v.max(0.0));
        self
    }

    pub fn child(&self) -> Option<&dyn Widget> {
        self.child.as_deref()
    }

    pub fn child_mut(&mut self) -> Option<&mut Box<dyn Widget>> {
        self.child.as_mut()
    }

    fn total_insets(&self) -> Edges {
        let b = self.border_width;
        Edges::new(
            self.padding.left + b,
            self.padding.top + b,
            self.padding.right + b,
            self.padding.bottom + b,
        )
    }
}

impl Widget for Border {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let insets = self.total_insets();
        let mut own = constraints;
        if let Some(w) = self.fixed_width {
            own.min_width = w;
            own.max_width = w;
        }
        if let Some(h) = self.fixed_height {
            own.min_height = h;
            own.max_height = h;
        }
        let inner = own.deflate(insets);
        let child_size = if let Some(child) = &mut self.child {
            child.measure(inner)
        } else {
            Size::ZERO
        };
        let desired = Size::new(
            (child_size.width + insets.horizontal()).max(self.min_width),
            (child_size.height + insets.vertical()).max(self.min_height),
        );
        constraints.constrain(own.constrain(desired))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        let insets = self.total_insets();
        if let Some(child) = &mut self.child {
            child.arrange(insets.inset(bounds));
        }
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let (bg, border) = self.style.resolve(ctx.theme);
        if let Some(bg) = bg {
            if self.corner_radius > 0.0 {
                ctx.canvas
                    .fill_rounded_rect(self.bounds, self.corner_radius, bg);
            } else {
                ctx.canvas.fill_rect(self.bounds, bg);
            }
        }
        if let Some(child) = &self.child {
            child.paint(ctx);
        }
        if let Some(border) = border
            && self.border_width > 0.0
        {
            let inset = self.border_width * 0.5;
            let r = Rect::new(
                self.bounds.left + inset,
                self.bounds.top + inset,
                self.bounds.right - inset,
                self.bounds.bottom - inset,
            );
            ctx.canvas
                .draw_rounded_rect(r, self.corner_radius, border, self.border_width);
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<WidgetId> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        if let Some(child) = &self.child
            && let Some(hit) = child.hit_test(x, y)
        {
            return Some(hit);
        }
        None
    }

    fn cursor(&self, x: f32, y: f32) -> CursorKind {
        if let Some(child) = &self.child
            && child.bounds().contains(x, y)
        {
            return child.cursor(x, y);
        }
        CursorKind::Arrow
    }

    fn tooltip(&self, x: f32, y: f32) -> Option<&str> {
        if let Some(child) = &self.child
            && child.bounds().contains(x, y)
        {
            return child.tooltip(x, y);
        }
        None
    }

    fn collect_focusable(&self, out: &mut Vec<WidgetId>) {
        if let Some(child) = &self.child {
            child.collect_focusable(out);
        }
    }

    fn on_event(&mut self, event: &Event, ctx: &mut EventCtx<'_>) -> EventResponse {
        if let Some(child) = &mut self.child {
            child.on_event(event, ctx)
        } else {
            EventResponse::IGNORED
        }
    }

    fn dispatch_to(
        &mut self,
        target: WidgetId,
        event: &Event,
        ctx: &mut EventCtx<'_>,
    ) -> Option<EventResponse> {
        if self.id == target {
            return Some(self.on_event(event, ctx));
        }
        self.child
            .as_mut()
            .and_then(|c| c.dispatch_to(target, event, ctx))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// ScrollView
// ---------------------------------------------------------------------------

/// Vertical scroll container with a thin `Controls.xaml`-styled scrollbar
/// (`Width=10`, rounded `CornerRadius=4` thumb, wheel scrolling, and thumb drag).
pub struct ScrollView {
    id: WidgetId,
    child: Box<dyn Widget>,
    bounds: Rect,
    max_height: Option<f32>,
    content_height: f32,
    scroll_y: f32,
    thumb_hovered: bool,
    dragging_thumb: bool,
    drag_start_y: f32,
    drag_start_scroll: f32,
}

impl ScrollView {
    /// Width of the vertical scrollbar track in DIPs (`Controls.xaml` line 489).
    pub const SCROLLBAR_WIDTH: f32 = 10.0;
    const MIN_THUMB_HEIGHT: f32 = 28.0;
    const WHEEL_STEP_DIPS: f32 = 48.0;

    pub fn new(child: Box<dyn Widget>) -> Self {
        Self {
            id: WidgetId::next(),
            child,
            bounds: Rect::default(),
            max_height: None,
            content_height: 0.0,
            scroll_y: 0.0,
            thumb_hovered: false,
            dragging_thumb: false,
            drag_start_y: 0.0,
            drag_start_scroll: 0.0,
        }
    }

    pub fn with_max_height(mut self, max_height: f32) -> Self {
        self.max_height = Some(max_height.max(0.0));
        self
    }

    pub fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    pub fn max_scroll(&self) -> f32 {
        (self.content_height - self.bounds.height()).max(0.0)
    }

    pub fn set_scroll_y(&mut self, y: f32) {
        self.scroll_y = y.clamp(0.0, self.max_scroll());
    }

    fn scrollbar_track_rect(&self) -> Option<Rect> {
        if self.max_scroll() <= 0.5 {
            return None;
        }
        Some(Rect::new(
            (self.bounds.right - Self::SCROLLBAR_WIDTH).max(self.bounds.left),
            self.bounds.top,
            self.bounds.right,
            self.bounds.bottom,
        ))
    }

    fn thumb_rect(&self) -> Option<Rect> {
        let track = self.scrollbar_track_rect()?;
        let view_h = self.bounds.height().max(1.0);
        let content_h = self.content_height.max(view_h);
        let ratio = (view_h / content_h).clamp(0.0, 1.0);
        let thumb_h = (track.height() * ratio)
            .max(Self::MIN_THUMB_HEIGHT)
            .min(track.height());
        let max_scroll = self.max_scroll().max(1.0);
        let frac = (self.scroll_y / max_scroll).clamp(0.0, 1.0);
        let top = track.top + (track.height() - thumb_h) * frac;
        Some(Rect::new(
            track.left + 1.0,
            top + 1.0,
            track.right - 1.0,
            (top + thumb_h - 1.0).max(top + 2.0),
        ))
    }

    fn content_viewport(&self) -> Rect {
        if self.max_scroll() > 0.5 {
            Rect::new(
                self.bounds.left,
                self.bounds.top,
                (self.bounds.right - Self::SCROLLBAR_WIDTH).max(self.bounds.left),
                self.bounds.bottom,
            )
        } else {
            self.bounds
        }
    }
}

impl Widget for ScrollView {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let child_max_w = if constraints.max_width.is_finite() {
            (constraints.max_width - Self::SCROLLBAR_WIDTH).max(0.0)
        } else {
            f32::INFINITY
        };
        let child_constraints = Constraints {
            min_width: 0.0,
            min_height: 0.0,
            max_width: child_max_w,
            max_height: f32::INFINITY,
        };
        let sz = self.child.measure(child_constraints);
        self.content_height = sz.height;
        let capped_h = match self.max_height {
            Some(max_h) => sz.height.min(max_h),
            None => sz.height,
        };
        constraints.constrain(Size::new(sz.width + Self::SCROLLBAR_WIDTH, capped_h))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        let avail_w = (bounds.width() - Self::SCROLLBAR_WIDTH).max(0.0);
        let child_sz = self.child.measure(Constraints {
            min_width: avail_w,
            min_height: 0.0,
            max_width: avail_w,
            max_height: f32::INFINITY,
        });
        self.content_height = child_sz.height;
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
        let content_w = if self.max_scroll() > 0.5 {
            avail_w
        } else {
            bounds.width()
        };
        self.child.arrange(Rect::from_xywh(
            bounds.left,
            bounds.top,
            content_w,
            self.content_height.max(bounds.height()),
        ));
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let viewport = self.content_viewport();
        let scroll_y = self.scroll_y;
        let child = &self.child;
        let theme = ctx.theme;
        let is_light = ctx.is_light;
        let focused = ctx.focused;
        let hovered = ctx.hovered;
        let window_focused = ctx.window_focused;
        ctx.canvas.with_clip_rect(viewport, |canvas| {
            canvas.with_transform(Transform2D::translate(0.0, -scroll_y), |canvas| {
                let mut child_ctx = PaintCtx {
                    canvas,
                    theme,
                    is_light,
                    focused,
                    hovered,
                    window_focused,
                };
                child.paint(&mut child_ctx);
            });
        });

        if let Some(thumb) = self.thumb_rect() {
            let color = if self.thumb_hovered || self.dragging_thumb {
                ctx.theme.chrome_control_border
            } else {
                ctx.theme.chrome_track
            };
            ctx.canvas.fill_rounded_rect(thumb, 4.0, color);
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<WidgetId> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        if let Some(track) = self.scrollbar_track_rect()
            && track.contains(x, y)
        {
            return Some(self.id);
        }
        if let Some(hit) = self.child.hit_test(x, y + self.scroll_y) {
            return Some(hit);
        }
        Some(self.id)
    }

    fn cursor(&self, x: f32, y: f32) -> CursorKind {
        if let Some(track) = self.scrollbar_track_rect()
            && track.contains(x, y)
        {
            return CursorKind::Arrow;
        }
        self.child.cursor(x, y + self.scroll_y)
    }

    fn tooltip(&self, x: f32, y: f32) -> Option<&str> {
        if let Some(track) = self.scrollbar_track_rect()
            && track.contains(x, y)
        {
            return None;
        }
        self.child.tooltip(x, y + self.scroll_y)
    }

    fn collect_focusable(&self, out: &mut Vec<WidgetId>) {
        self.child.collect_focusable(out);
    }

    fn on_event(&mut self, event: &Event, ctx: &mut EventCtx<'_>) -> EventResponse {
        match *event {
            Event::MouseWheel { delta, x, y } => {
                // Let child handle wheel first (e.g. nested scroll); otherwise scroll self.
                let child_ev = Event::MouseWheel {
                    delta,
                    x,
                    y: y + self.scroll_y,
                };
                let child_resp = self.child.on_event(&child_ev, ctx);
                if child_resp.handled {
                    return child_resp;
                }
                let max = self.max_scroll();
                if max > 0.0 {
                    let notches = delta as f32 / 120.0;
                    let next = (self.scroll_y - notches * Self::WHEEL_STEP_DIPS).clamp(0.0, max);
                    if (next - self.scroll_y).abs() > 0.01 {
                        self.scroll_y = next;
                        return EventResponse::REPAINT;
                    }
                }
                EventResponse::IGNORED
            }
            Event::MouseDown {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                if let Some(thumb) = self.thumb_rect()
                    && thumb.contains(x, y)
                {
                    self.dragging_thumb = true;
                    self.drag_start_y = y;
                    self.drag_start_scroll = self.scroll_y;
                    return EventResponse::REPAINT.with_capture(self.id);
                }
                if let Some(track) = self.scrollbar_track_rect()
                    && track.contains(x, y)
                {
                    let page = (self.bounds.height() * 0.85).max(Self::WHEEL_STEP_DIPS);
                    if let Some(thumb) = self.thumb_rect() {
                        if y < thumb.top {
                            self.set_scroll_y(self.scroll_y - page);
                        } else if y > thumb.bottom {
                            self.set_scroll_y(self.scroll_y + page);
                        }
                    }
                    return EventResponse::REPAINT;
                }
                let child_ev = offset_pointer_event(event, 0.0, self.scroll_y);
                self.child.on_event(&child_ev, ctx)
            }
            Event::MouseMove { x, y } => {
                if self.dragging_thumb {
                    if let (Some(track), Some(thumb)) =
                        (self.scrollbar_track_rect(), self.thumb_rect())
                    {
                        let travel = (track.height() - thumb.height()).max(1.0);
                        let dy = y - self.drag_start_y;
                        let delta_scroll = (dy / travel) * self.max_scroll();
                        let next =
                            (self.drag_start_scroll + delta_scroll).clamp(0.0, self.max_scroll());
                        if (next - self.scroll_y).abs() > 0.01 {
                            self.scroll_y = next;
                            return EventResponse::REPAINT;
                        }
                    }
                    return EventResponse::HANDLED;
                }
                let hovered_now = self.thumb_rect().is_some_and(|t| t.contains(x, y));
                let mut resp = if hovered_now != self.thumb_hovered {
                    self.thumb_hovered = hovered_now;
                    EventResponse::IGNORED.with_repaint()
                } else {
                    EventResponse::IGNORED
                };
                if !hovered_now {
                    let child_ev = offset_pointer_event(event, 0.0, self.scroll_y);
                    resp = resp.merge(self.child.on_event(&child_ev, ctx));
                }
                resp
            }
            Event::MouseUp {
                button: MouseButton::Left,
                ..
            } => {
                if self.dragging_thumb {
                    self.dragging_thumb = false;
                    return EventResponse::REPAINT.with_release_capture();
                }
                let child_ev = offset_pointer_event(event, 0.0, self.scroll_y);
                self.child.on_event(&child_ev, ctx)
            }
            Event::MouseLeave => {
                if self.thumb_hovered {
                    self.thumb_hovered = false;
                    EventResponse::IGNORED.with_repaint()
                } else {
                    EventResponse::IGNORED
                }
            }
            _ => {
                let child_ev = offset_pointer_event(event, 0.0, self.scroll_y);
                self.child.on_event(&child_ev, ctx)
            }
        }
    }

    fn dispatch_to(
        &mut self,
        target: WidgetId,
        event: &Event,
        ctx: &mut EventCtx<'_>,
    ) -> Option<EventResponse> {
        if self.id == target {
            return Some(self.on_event(event, ctx));
        }
        let child_ev = offset_pointer_event(event, 0.0, self.scroll_y);
        self.child.dispatch_to(target, &child_ev, ctx)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
