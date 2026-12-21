//! Root widget tree host managing layout, focus, hover, pointer capture,
//! keyboard Tab cycling, and themed tooltips.

use windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB;

use crate::graphics::{Brush, Canvas, GradientStop, Rect};
use crate::text::{TextStyle, measure_text};
use crate::theme::ThemeColors;
use crate::window::{CursorKind, Modifiers, MouseButton, WindowContext};

use super::{Constraints, Event, EventCtx, EventResponse, PaintCtx, Size, Widget, WidgetId};

/// Timer ID used by [`WidgetHost`] for hover tooltip appearance.
pub const TOOLTIP_TIMER_ID: usize = 0x4746_0100;
const TOOLTIP_DELAY_MS: u32 = 550;

/// Owns a root [`Widget`] and coordinates layout, input routing, focus,
/// hover, pointer capture, and tooltips.
pub struct WidgetHost {
    root: Box<dyn Widget>,
    viewport: Rect,
    focused: Option<WidgetId>,
    hovered: Option<WidgetId>,
    captured: Option<WidgetId>,
    window_focused: bool,
    tooltip_text: Option<String>,
    tooltip_anchor: (f32, f32),
    tooltip_visible: bool,
}

impl WidgetHost {
    pub fn new(root: Box<dyn Widget>) -> Self {
        Self {
            root,
            viewport: Rect::default(),
            focused: None,
            hovered: None,
            captured: None,
            window_focused: true,
            tooltip_text: None,
            tooltip_anchor: (0.0, 0.0),
            tooltip_visible: false,
        }
    }

    pub fn root(&self) -> &dyn Widget {
        self.root.as_ref()
    }

    pub fn root_mut(&mut self) -> &mut dyn Widget {
        self.root.as_mut()
    }

    pub fn focused(&self) -> Option<WidgetId> {
        self.focused
    }

    pub fn hovered(&self) -> Option<WidgetId> {
        self.hovered
    }

    pub fn captured(&self) -> Option<WidgetId> {
        self.captured
    }

    pub fn tooltip_visible(&self) -> bool {
        self.tooltip_visible
    }

    pub fn tooltip_text(&self) -> Option<&str> {
        self.tooltip_text.as_deref()
    }

    /// Runs `measure` and `arrange` on the root widget inside `rect`.
    pub fn layout(&mut self, rect: Rect) {
        self.viewport = rect;
        let size = Size::new(rect.width().max(0.0), rect.height().max(0.0));
        let _ = self.root.measure(Constraints::tight(size));
        self.root.arrange(rect);
    }

    /// Returns the pointer cursor shape for client point `(x, y)` in DIPs.
    pub fn cursor_at(&self, x: f32, y: f32) -> CursorKind {
        self.root.cursor(x, y)
    }

    /// Paints the widget tree and any visible hover tooltip on top.
    pub fn paint(&self, canvas: &mut Canvas<'_>, theme: &ThemeColors, is_light: bool) {
        let mut ctx = PaintCtx {
            canvas,
            theme,
            is_light,
            focused: self.focused,
            hovered: self.hovered,
            window_focused: self.window_focused,
        };
        self.root.paint(&mut ctx);

        if self.tooltip_visible
            && let Some(tip) = self.tooltip_text.as_deref()
            && !tip.is_empty()
        {
            self.paint_tooltip(canvas, theme, tip);
        }
    }

    fn paint_tooltip(&self, canvas: &mut Canvas<'_>, theme: &ThemeColors, text: &str) {
        // Matches Controls.xaml ToolTip: CornerRadius 10, Padding 10,6, FontSize 12.5,
        // Background ChromeMenu gradient, BorderBrush ChromeMenuBorder.
        let style = TextStyle::body(12.5, theme.chrome_text).with_wrap(true);
        let max_text_w = (self.viewport.width() - 36.0).clamp(80.0, 280.0);
        let metrics = measure_text(text, max_text_w, 200.0, &style);
        let pad_x = 10.0;
        let pad_y = 6.0;
        let w = (metrics.width.ceil() + pad_x * 2.0).max(28.0);
        let h = (metrics.height.ceil() + pad_y * 2.0).max(24.0);

        let mut x = self.tooltip_anchor.0 + 12.0;
        let mut y = self.tooltip_anchor.1 + 18.0;
        if x + w > self.viewport.right - 6.0 {
            x = (self.viewport.right - 6.0 - w).max(self.viewport.left + 6.0);
        }
        if y + h > self.viewport.bottom - 6.0 {
            y = (self.tooltip_anchor.1 - h - 8.0).max(self.viewport.top + 6.0);
        }
        let rect = Rect::from_xywh(x, y, w, h);

        // Soft drop shadow (BlurRadius 14, ShadowDepth 3, Opacity 0.35 in Controls.xaml).
        let shadow = Rect::from_xywh(x, y + 3.0, w, h);
        canvas.fill_rounded_rect(shadow, 10.0, theme.chrome_shadow_color.with_alpha(0.28));

        let stops = [
            GradientStop::new(0.0, theme.chrome_menu_start),
            GradientStop::new(1.0, theme.chrome_menu_end),
        ];
        let bg = Brush::LinearGradient {
            start: (rect.left, rect.top),
            end: (rect.left, rect.bottom),
            stops: &stops,
        };
        canvas.fill_rounded_rect_brush(rect, 10.0, &bg);
        canvas.draw_rounded_rect(
            Rect::new(
                rect.left + 0.5,
                rect.top + 0.5,
                rect.right - 0.5,
                rect.bottom - 0.5,
            ),
            10.0,
            theme.chrome_menu_border,
            1.0,
        );
        canvas.draw_text(
            text,
            Rect::from_xywh(
                rect.left + pad_x,
                rect.top + pad_y,
                w - pad_x * 2.0,
                h - pad_y * 2.0,
            ),
            &style,
        );
    }

    /// Sets keyboard focus explicitly, delivering `FocusLost` / `FocusGained`.
    pub fn set_focus(
        &mut self,
        target: Option<WidgetId>,
        window: Option<&WindowContext>,
        theme: &ThemeColors,
        is_light: bool,
    ) -> bool {
        if self.focused == target {
            return false;
        }
        let old = self.focused;
        self.focused = target;
        let mut ctx = self.event_ctx(window, theme, is_light);
        if let Some(prev) = old {
            let _ = self.root.dispatch_to(prev, &Event::FocusLost, &mut ctx);
        }
        if let Some(next) = target {
            let _ = self.root.dispatch_to(next, &Event::FocusGained, &mut ctx);
        }
        true
    }

    /// Cycles keyboard focus forward (`reverse = false`) or backward (`reverse = true`).
    pub fn cycle_focus(
        &mut self,
        reverse: bool,
        window: Option<&WindowContext>,
        theme: &ThemeColors,
        is_light: bool,
    ) -> bool {
        let mut order = Vec::new();
        self.root.collect_focusable(&mut order);
        if order.is_empty() {
            return false;
        }
        let next = match self
            .focused
            .and_then(|id| order.iter().position(|&w| w == id))
        {
            Some(idx) if reverse => {
                if idx == 0 {
                    order[order.len() - 1]
                } else {
                    order[idx - 1]
                }
            }
            Some(idx) => order[(idx + 1) % order.len()],
            None if reverse => order[order.len() - 1],
            None => order[0],
        };
        self.set_focus(Some(next), window, theme, is_light)
    }

    /// Notifies the host that OS window focus entered or left the host window.
    pub fn set_window_focused(
        &mut self,
        focused: bool,
        window: Option<&WindowContext>,
        theme: &ThemeColors,
        is_light: bool,
    ) -> bool {
        if self.window_focused == focused {
            return false;
        }
        self.window_focused = focused;
        if let Some(id) = self.focused {
            let ev = if focused {
                Event::FocusGained
            } else {
                Event::FocusLost
            };
            let mut ctx = self.event_ctx(window, theme, is_light);
            let _ = self.root.dispatch_to(id, &ev, &mut ctx);
        }
        true
    }

    /// Dispatches one event through the tree. Returns `true` when the window
    /// should be repainted.
    pub fn handle_event(
        &mut self,
        event: Event,
        window: Option<&WindowContext>,
        theme: &ThemeColors,
        is_light: bool,
    ) -> bool {
        let mut needs_repaint = false;

        match event {
            Event::MouseMove { x, y } => {
                needs_repaint |= self.update_hover_and_tooltip(x, y, window, theme, is_light);
                let resp = self.route_pointer(&event, window, theme, is_light);
                needs_repaint |= self.apply_response(resp, window, theme, is_light);
            }
            Event::MouseLeave => {
                if self.tooltip_visible || self.tooltip_text.is_some() {
                    self.tooltip_visible = false;
                    self.tooltip_text = None;
                    if let Some(win) = window {
                        win.kill_timer(TOOLTIP_TIMER_ID);
                    }
                    needs_repaint = true;
                }
                if let Some(prev) = self.hovered.take() {
                    let mut ctx = self.event_ctx(window, theme, is_light);
                    if let Some(resp) = self.root.dispatch_to(prev, &Event::MouseLeave, &mut ctx) {
                        let _ = self.apply_response(resp, window, theme, is_light);
                    }
                    needs_repaint = true;
                }
            }
            Event::MouseDown { x, y, .. } | Event::MouseDoubleClick { x, y, .. } => {
                if self.tooltip_visible {
                    self.tooltip_visible = false;
                    needs_repaint = true;
                }
                if let Some(win) = window {
                    win.kill_timer(TOOLTIP_TIMER_ID);
                }
                let hit = self.root.hit_test(x, y);
                let resp = self.route_pointer(&event, window, theme, is_light);
                let explicit_focus = resp.request_focus;
                let release_focus = resp.release_focus;
                needs_repaint |= self.apply_response(resp, window, theme, is_light);

                // If the widget didn't explicitly request/release focus, clicking
                // non-focusable space clears focus from any previously focused control.
                if explicit_focus.is_none() && !release_focus {
                    let mut focusables = Vec::new();
                    self.root.collect_focusable(&mut focusables);
                    if let Some(hit_id) = hit
                        && focusables.contains(&hit_id)
                    {
                        needs_repaint |= self.set_focus(Some(hit_id), window, theme, is_light);
                    } else if self.focused.is_some() {
                        needs_repaint |= self.set_focus(None, window, theme, is_light);
                    }
                }
            }
            Event::MouseUp { .. } => {
                let resp = self.route_pointer(&event, window, theme, is_light);
                needs_repaint |= self.apply_response(resp, window, theme, is_light);
            }
            Event::MouseWheel { .. } => {
                let mut ctx = self.event_ctx(window, theme, is_light);
                let resp = self.root.on_event(&event, &mut ctx);
                needs_repaint |= self.apply_response(resp, window, theme, is_light);
            }
            Event::KeyDown { vk, modifiers } => {
                let mut handled = false;
                if let Some(target) = self.focused {
                    let mut ctx = self.event_ctx(window, theme, is_light);
                    if let Some(resp) = self.root.dispatch_to(target, &event, &mut ctx) {
                        handled = resp.handled;
                        needs_repaint |= self.apply_response(resp, window, theme, is_light);
                    }
                }
                if !handled && vk == VK_TAB.0 as u32 {
                    needs_repaint |= self.cycle_focus(modifiers.shift, window, theme, is_light);
                }
            }
            Event::KeyUp { .. } | Event::Char(_) => {
                if let Some(target) = self.focused {
                    let mut ctx = self.event_ctx(window, theme, is_light);
                    if let Some(resp) = self.root.dispatch_to(target, &event, &mut ctx) {
                        needs_repaint |= self.apply_response(resp, window, theme, is_light);
                    }
                }
            }
            Event::Timer(id) => {
                if id == TOOLTIP_TIMER_ID {
                    if let Some(win) = window {
                        win.kill_timer(TOOLTIP_TIMER_ID);
                    }
                    if self.tooltip_text.is_some() && !self.tooltip_visible {
                        self.tooltip_visible = true;
                        needs_repaint = true;
                    }
                } else if let Some(target) = self.focused {
                    let mut ctx = self.event_ctx(window, theme, is_light);
                    if let Some(resp) = self.root.dispatch_to(target, &event, &mut ctx) {
                        needs_repaint |= self.apply_response(resp, window, theme, is_light);
                    }
                }
            }
            Event::FocusGained | Event::FocusLost => {}
        }

        needs_repaint
    }

    /// Convenience helper for forwarding `WindowHandler::mouse_down` with live modifiers.
    pub fn on_mouse_down(
        &mut self,
        ctx: &WindowContext,
        button: MouseButton,
        x: f32,
        y: f32,
        theme: &ThemeColors,
        is_light: bool,
    ) {
        let ev = Event::MouseDown {
            button,
            x,
            y,
            modifiers: ctx.modifiers(),
        };
        if self.handle_event(ev, Some(ctx), theme, is_light) {
            ctx.invalidate();
        }
    }

    pub fn on_mouse_double_click(
        &mut self,
        ctx: &WindowContext,
        button: MouseButton,
        x: f32,
        y: f32,
        theme: &ThemeColors,
        is_light: bool,
    ) {
        let ev = Event::MouseDoubleClick {
            button,
            x,
            y,
            modifiers: ctx.modifiers(),
        };
        if self.handle_event(ev, Some(ctx), theme, is_light) {
            ctx.invalidate();
        }
    }

    pub fn on_mouse_up(
        &mut self,
        ctx: &WindowContext,
        button: MouseButton,
        x: f32,
        y: f32,
        theme: &ThemeColors,
        is_light: bool,
    ) {
        let ev = Event::MouseUp {
            button,
            x,
            y,
            modifiers: ctx.modifiers(),
        };
        if self.handle_event(ev, Some(ctx), theme, is_light) {
            ctx.invalidate();
        }
    }

    pub fn on_mouse_move(
        &mut self,
        ctx: &WindowContext,
        x: f32,
        y: f32,
        theme: &ThemeColors,
        is_light: bool,
    ) {
        if self.handle_event(Event::MouseMove { x, y }, Some(ctx), theme, is_light) {
            ctx.invalidate();
        }
    }

    pub fn on_mouse_leave(&mut self, ctx: &WindowContext, theme: &ThemeColors, is_light: bool) {
        if self.handle_event(Event::MouseLeave, Some(ctx), theme, is_light) {
            ctx.invalidate();
        }
    }

    pub fn on_mouse_wheel(
        &mut self,
        ctx: &WindowContext,
        delta: i32,
        x: f32,
        y: f32,
        theme: &ThemeColors,
        is_light: bool,
    ) {
        if self.handle_event(
            Event::MouseWheel { delta, x, y },
            Some(ctx),
            theme,
            is_light,
        ) {
            ctx.invalidate();
        }
    }

    pub fn on_key_down(
        &mut self,
        ctx: &WindowContext,
        vk: u32,
        theme: &ThemeColors,
        is_light: bool,
    ) {
        let _ = self.on_key_down_handled(ctx, vk, theme, is_light);
    }

    /// Dispatches a `KeyDown` event and returns `true` when the focused widget
    /// (or `Tab` focus cycling) handled it.
    pub fn on_key_down_handled(
        &mut self,
        ctx: &WindowContext,
        vk: u32,
        theme: &ThemeColors,
        is_light: bool,
    ) -> bool {
        let modifiers = Modifiers::current();
        let ev = Event::KeyDown { vk, modifiers };
        let mut handled = false;
        let mut needs_repaint = false;
        if let Some(target) = self.focused {
            let mut ectx = self.event_ctx(Some(ctx), theme, is_light);
            if let Some(resp) = self.root.dispatch_to(target, &ev, &mut ectx) {
                handled = resp.handled;
                needs_repaint |= self.apply_response(resp, Some(ctx), theme, is_light);
            }
        }
        if !handled && vk == VK_TAB.0 as u32 {
            needs_repaint |= self.cycle_focus(modifiers.shift, Some(ctx), theme, is_light);
            handled = true;
        }
        if needs_repaint {
            ctx.invalidate();
        }
        handled
    }

    pub fn on_key_up(&mut self, ctx: &WindowContext, vk: u32, theme: &ThemeColors, is_light: bool) {
        let ev = Event::KeyUp {
            vk,
            modifiers: Modifiers::current(),
        };
        if self.handle_event(ev, Some(ctx), theme, is_light) {
            ctx.invalidate();
        }
    }

    pub fn on_char(&mut self, ctx: &WindowContext, ch: char, theme: &ThemeColors, is_light: bool) {
        if self.handle_event(Event::Char(ch), Some(ctx), theme, is_light) {
            ctx.invalidate();
        }
    }

    pub fn on_timer(
        &mut self,
        ctx: &WindowContext,
        id: usize,
        theme: &ThemeColors,
        is_light: bool,
    ) {
        if self.handle_event(Event::Timer(id), Some(ctx), theme, is_light) {
            ctx.invalidate();
        }
    }

    fn route_pointer(
        &mut self,
        event: &Event,
        window: Option<&WindowContext>,
        theme: &ThemeColors,
        is_light: bool,
    ) -> EventResponse {
        let mut ctx = self.event_ctx(window, theme, is_light);
        if let Some(cap) = self.captured {
            self.root
                .dispatch_to(cap, event, &mut ctx)
                .unwrap_or(EventResponse::IGNORED)
        } else {
            self.root.on_event(event, &mut ctx)
        }
    }

    fn update_hover_and_tooltip(
        &mut self,
        x: f32,
        y: f32,
        window: Option<&WindowContext>,
        theme: &ThemeColors,
        is_light: bool,
    ) -> bool {
        let mut repaint = false;
        let next_hover = if self.captured.is_some() {
            self.captured
        } else {
            self.root.hit_test(x, y)
        };
        if next_hover != self.hovered {
            if let Some(prev) = self.hovered {
                let mut ctx = self.event_ctx(window, theme, is_light);
                if let Some(resp) = self.root.dispatch_to(prev, &Event::MouseLeave, &mut ctx) {
                    let _ = resp.needs_repaint;
                }
            }
            self.hovered = next_hover;
            repaint = true;
        }

        let tip = if self.captured.is_none() {
            self.root.tooltip(x, y).map(str::to_owned)
        } else {
            None
        };
        if tip != self.tooltip_text {
            self.tooltip_text = tip;
            if self.tooltip_visible {
                self.tooltip_visible = false;
                repaint = true;
            }
            if let Some(win) = window {
                if self.tooltip_text.is_some() {
                    win.set_timer(TOOLTIP_TIMER_ID, TOOLTIP_DELAY_MS);
                } else {
                    win.kill_timer(TOOLTIP_TIMER_ID);
                }
            }
        }
        self.tooltip_anchor = (x, y);
        repaint
    }

    fn apply_response(
        &mut self,
        resp: EventResponse,
        window: Option<&WindowContext>,
        theme: &ThemeColors,
        is_light: bool,
    ) -> bool {
        let mut repaint = resp.needs_repaint;
        if resp.release_capture {
            if self.captured.take().is_some()
                && let Some(win) = window
            {
                win.release_capture();
            }
        } else if let Some(id) = resp.capture_pointer {
            self.captured = Some(id);
            if let Some(win) = window {
                win.set_capture();
            }
        }
        if resp.release_focus {
            repaint |= self.set_focus(None, window, theme, is_light);
        } else if let Some(id) = resp.request_focus {
            repaint |= self.set_focus(Some(id), window, theme, is_light);
        }
        repaint
    }

    fn event_ctx<'a>(
        &self,
        window: Option<&'a WindowContext>,
        theme: &'a ThemeColors,
        is_light: bool,
    ) -> EventCtx<'a> {
        EventCtx {
            window,
            theme,
            is_light,
            focused: self.focused,
            hovered: self.hovered,
            captured: self.captured,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::graphics::{Color, OffscreenSurface};
    use crate::widget::{
        Align, Border, Edges, Grid, GridChild, ScrollView, Spacer, Stack, TrackSize,
    };

    struct TestLeaf {
        id: WidgetId,
        desired: Size,
        bounds: Rect,
        focusable: bool,
        tooltip: Option<String>,
        log: Rc<RefCell<Vec<String>>>,
        tag: &'static str,
    }

    impl TestLeaf {
        fn new(
            tag: &'static str,
            w: f32,
            h: f32,
            focusable: bool,
            log: Rc<RefCell<Vec<String>>>,
        ) -> Self {
            Self {
                id: WidgetId::next(),
                desired: Size::new(w, h),
                bounds: Rect::default(),
                focusable,
                tooltip: None,
                log,
                tag,
            }
        }

        fn with_tooltip(mut self, tip: &str) -> Self {
            self.tooltip = Some(tip.to_owned());
            self
        }
    }

    impl Widget for TestLeaf {
        fn id(&self) -> WidgetId {
            self.id
        }

        fn measure(&mut self, constraints: Constraints) -> Size {
            constraints.constrain(self.desired)
        }

        fn arrange(&mut self, bounds: Rect) {
            self.bounds = bounds;
        }

        fn bounds(&self) -> Rect {
            self.bounds
        }

        fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
            let color = if ctx.is_focused(self.id) {
                ctx.theme.chrome_accent
            } else {
                ctx.theme.chrome_control
            };
            ctx.canvas.fill_rect(self.bounds, color);
        }

        fn focusable(&self) -> bool {
            self.focusable
        }

        fn tooltip(&self, _x: f32, _y: f32) -> Option<&str> {
            self.tooltip.as_deref()
        }

        fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
            match event {
                Event::MouseDown { .. } => {
                    self.log.borrow_mut().push(format!("{}:down", self.tag));
                    EventResponse::REPAINT
                }
                Event::FocusGained => {
                    self.log.borrow_mut().push(format!("{}:focus+", self.tag));
                    EventResponse::REPAINT
                }
                Event::FocusLost => {
                    self.log.borrow_mut().push(format!("{}:focus-", self.tag));
                    EventResponse::REPAINT
                }
                Event::Char(ch) => {
                    self.log
                        .borrow_mut()
                        .push(format!("{}:char:{ch}", self.tag));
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

    #[test]
    fn stack_and_grid_measure_and_arrange_fixed_auto_and_star_tracks() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut stack = Stack::vertical()
            .with_padding(Edges::all(10.0))
            .with_spacing(8.0)
            .child(Box::new(TestLeaf::new(
                "top",
                100.0,
                30.0,
                false,
                log.clone(),
            )))
            .flex_child(
                Box::new(TestLeaf::new("mid", 50.0, 20.0, false, log.clone())),
                1.0,
            )
            .child(Box::new(TestLeaf::new(
                "bot",
                80.0,
                40.0,
                false,
                log.clone(),
            )));

        let sz = stack.measure(Constraints::tight(Size::new(220.0, 200.0)));
        assert_eq!(sz, Size::new(220.0, 200.0));
        stack.arrange(Rect::from_xywh(0.0, 0.0, 220.0, 200.0));
        // Inner height = 180; fixed = 30 + 40 = 70; gaps = 2*8 = 16 -> flex mid = 94.
        assert_eq!(
            stack.children()[0].widget.bounds(),
            Rect::from_xywh(10.0, 10.0, 200.0, 30.0)
        );
        assert_eq!(
            stack.children()[1].widget.bounds(),
            Rect::from_xywh(10.0, 48.0, 200.0, 94.0)
        );
        assert_eq!(
            stack.children()[2].widget.bounds(),
            Rect::from_xywh(10.0, 150.0, 200.0, 40.0)
        );

        let mut grid = Grid::new(
            vec![TrackSize::Auto, TrackSize::Star(1.0)],
            vec![
                TrackSize::Fixed(60.0),
                TrackSize::Star(1.0),
                TrackSize::Auto,
            ],
        )
        .with_gaps(4.0, 6.0)
        .child(GridChild::new(
            Box::new(TestLeaf::new("a", 20.0, 24.0, false, log.clone())),
            0,
            0,
        ))
        .child(GridChild::new(
            Box::new(TestLeaf::new("b", 40.0, 24.0, false, log.clone())),
            0,
            2,
        ))
        .child(
            GridChild::new(
                Box::new(TestLeaf::new("c", 10.0, 10.0, false, log.clone())),
                1,
                1,
            )
            .with_align(Align::Stretch, Align::Stretch),
        );
        grid.measure(Constraints::tight(Size::new(212.0, 100.0)));
        grid.arrange(Rect::from_xywh(0.0, 0.0, 212.0, 100.0));
        // Columns: 60 + gap(6) + star(100) + gap(6) + auto(40) = 212.
        // Rows: auto(24) + gap(4) + star(72) = 100.
        assert_eq!(
            grid.hit_test(10.0, 10.0),
            Some(grid.children()[0].widget.id())
        );
        assert_eq!(
            grid.children()[2].widget.bounds(),
            Rect::from_xywh(66.0, 28.0, 100.0, 72.0)
        );
    }

    #[test]
    fn host_routes_tab_focus_clicks_and_tooltips() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let first =
            TestLeaf::new("first", 100.0, 30.0, true, log.clone()).with_tooltip("First tip");
        let second = TestLeaf::new("second", 100.0, 30.0, true, log.clone());
        let first_id = first.id();
        let second_id = second.id();

        let root = Border::settings_card(Box::new(
            Stack::vertical()
                .with_spacing(10.0)
                .child(Box::new(first))
                .child(Box::new(second)),
        ));
        let mut host = WidgetHost::new(Box::new(root));
        host.layout(Rect::from_xywh(0.0, 0.0, 200.0, 120.0));

        // Tab focuses first, second Tab focuses second, Shift+Tab returns to first.
        host.handle_event(
            Event::KeyDown {
                vk: VK_TAB.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(host.focused(), Some(first_id));

        host.handle_event(Event::Char('A'), None, &ThemeColors::DARK, false);
        host.handle_event(
            Event::KeyDown {
                vk: VK_TAB.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(host.focused(), Some(second_id));

        host.handle_event(
            Event::KeyDown {
                vk: VK_TAB.0 as u32,
                modifiers: Modifiers {
                    shift: true,
                    ctrl: false,
                    alt: false,
                },
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(host.focused(), Some(first_id));
        assert_eq!(
            *log.borrow(),
            vec![
                "first:focus+",
                "first:char:A",
                "first:focus-",
                "second:focus+",
                "second:focus-",
                "first:focus+",
            ]
        );

        // Hovering first + tooltip timer reveals the tooltip and paints cleanly.
        host.handle_event(
            Event::MouseMove { x: 40.0, y: 25.0 },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(host.tooltip_text(), Some("First tip"));
        assert!(!host.tooltip_visible());
        assert!(host.handle_event(
            Event::Timer(TOOLTIP_TIMER_ID),
            None,
            &ThemeColors::DARK,
            false,
        ));
        assert!(host.tooltip_visible());

        let mut surface = OffscreenSurface::new(200, 120).unwrap();
        surface
            .paint(96, |canvas| {
                host.paint(canvas, &ThemeColors::DARK, false);
            })
            .unwrap();
        assert!(surface.pixels().as_chunks::<4>().0.iter().any(|p| p[3] > 0));
    }

    #[test]
    fn scroll_view_scrolls_with_wheel_and_thumb_drag_and_translates_child_clicks() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut stack = Stack::vertical().with_spacing(0.0);
        stack.push(Box::new(Spacer::new(100.0, 200.0)));
        stack.push(Box::new(TestLeaf::new(
            "bottom",
            100.0,
            40.0,
            true,
            log.clone(),
        )));
        let mut host = WidgetHost::new(Box::new(ScrollView::new(Box::new(stack))));
        host.layout(Rect::from_xywh(0.0, 0.0, 140.0, 100.0));

        // Wheel down by 3 notches (144 DIPs -> clamped to max_scroll = 140).
        host.handle_event(
            Event::MouseWheel {
                delta: -360,
                x: 50.0,
                y: 50.0,
            },
            None,
            &ThemeColors::LIGHT,
            true,
        );
        let sv = host.root().as_any().downcast_ref::<ScrollView>().unwrap();
        assert!((sv.scroll_y() - 140.0).abs() < 0.01);

        // Now "bottom" (at content y 200..240) sits at viewport y 60..100.
        host.handle_event(
            Event::MouseDown {
                button: MouseButton::Left,
                x: 50.0,
                y: 80.0,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::LIGHT,
            true,
        );
        assert_eq!(*log.borrow(), vec!["bottom:down", "bottom:focus+"]);

        // Dragging the scrollbar thumb back up scrolls to top.
        let thumb_x = 135.0;
        let thumb_y = 90.0;
        host.handle_event(
            Event::MouseDown {
                button: MouseButton::Left,
                x: thumb_x,
                y: thumb_y,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::LIGHT,
            true,
        );
        host.handle_event(
            Event::MouseMove { x: thumb_x, y: 5.0 },
            None,
            &ThemeColors::LIGHT,
            true,
        );
        host.handle_event(
            Event::MouseUp {
                button: MouseButton::Left,
                x: thumb_x,
                y: 5.0,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::LIGHT,
            true,
        );
        let sv = host.root().as_any().downcast_ref::<ScrollView>().unwrap();
        assert_eq!(sv.scroll_y(), 0.0);
        assert_eq!(host.captured(), None);

        // Paint clipped scroll view + scrollbar thumb.
        let mut surface = OffscreenSurface::new(140, 100).unwrap();
        surface
            .paint(96, |canvas| {
                canvas.fill_rect(Rect::from_xywh(0.0, 0.0, 140.0, 100.0), Color::TRANSPARENT);
                host.paint(canvas, &ThemeColors::LIGHT, true);
            })
            .unwrap();
        assert!(surface.pixels().as_chunks::<4>().0.iter().any(|p| p[3] > 0));
    }
}
