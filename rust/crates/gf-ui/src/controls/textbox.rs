//! Single-line pill text box matching `Themes/Controls.xaml` (`TextBox`):
//! custom DirectWrite layout & hit-testing, caret blink, mouse & keyboard
//! selection, Ctrl+A/C/X/V clipboard, full UTF-8 / emoji / CJK support, and
//! Win32 IMM32 composition window placement at the active caret.

use std::any::Any;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_A, VK_BACK, VK_C, VK_DELETE, VK_END, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_V, VK_X,
};

use crate::graphics::{Color, Rect, Transform2D};
use crate::text::{TextLayout, TextStyle};
use crate::widget::{
    Constraints, Event, EventCtx, EventResponse, PaintCtx, Size, Widget, WidgetId,
};
use crate::window::{CursorKind, MouseButton, WindowContext};

/// Timer ID used for caret blinking on a focused [`TextBox`].
const CARET_BLINK_TIMER_ID: usize = 0x4746_0101;
const CARET_BLINK_MS: u32 = 530;

/// Abstraction over plain-text clipboard access so unit tests never touch the
/// user's live Windows clipboard.
pub trait Clipboard {
    fn get_text(&mut self, owner: Option<HWND>) -> Option<String>;
    fn set_text(&mut self, owner: Option<HWND>, text: &str) -> bool;
}

/// Real Win32 clipboard backed by [`gf_win::clipboard`].
#[derive(Default)]
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn get_text(&mut self, owner: Option<HWND>) -> Option<String> {
        gf_win::clipboard::get_text(owner)
    }

    fn set_text(&mut self, owner: Option<HWND>, text: &str) -> bool {
        gf_win::clipboard::set_text(owner, text)
    }
}

type TextCallback = Box<dyn FnMut(&str)>;

/// Single-line pill `TextBox` matching `Controls.xaml` (`MinHeight=36`,
/// `CornerRadius=18`, `Padding=14,0`, `FontSize=13`).
pub struct TextBox {
    id: WidgetId,
    text: String,
    placeholder: String,
    /// Caret byte offset into `text` (always a UTF-8 char boundary).
    caret: usize,
    /// Selection anchor byte offset (`anchor == caret` means no selection).
    anchor: usize,
    /// Horizontal scroll offset in DIPs for text wider than the inner box.
    scroll_x: f32,
    caret_visible: bool,
    dragging: bool,
    enabled: bool,
    min_height: f32,
    font_size: f32,
    max_chars: Option<usize>,
    clipboard: Box<dyn Clipboard>,
    on_change: Option<TextCallback>,
    on_submit: Option<TextCallback>,
    bounds: Rect,
}

impl TextBox {
    const MIN_HEIGHT: f32 = 36.0;
    const PAD_X: f32 = 14.0;
    const FONT_SIZE: f32 = 13.0;

    pub fn new(initial: impl Into<String>) -> Self {
        let text = initial.into();
        let end = text.len();
        Self {
            id: WidgetId::next(),
            text,
            placeholder: String::new(),
            caret: end,
            anchor: end,
            scroll_x: 0.0,
            caret_visible: true,
            dragging: false,
            enabled: true,
            min_height: Self::MIN_HEIGHT,
            font_size: Self::FONT_SIZE,
            max_chars: None,
            clipboard: Box::new(SystemClipboard),
            on_change: None,
            on_submit: None,
            bounds: Rect::default(),
        }
    }

    pub fn with_placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn with_max_chars(mut self, max_chars: usize) -> Self {
        self.max_chars = Some(max_chars);
        self
    }

    pub fn with_min_height(mut self, min_height: f32) -> Self {
        self.min_height = min_height.max(24.0);
        self
    }

    pub fn with_font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size.max(8.0);
        self
    }

    pub fn with_clipboard(mut self, clipboard: Box<dyn Clipboard>) -> Self {
        self.clipboard = clipboard;
        self
    }

    pub fn with_on_change(mut self, cb: impl FnMut(&str) + 'static) -> Self {
        self.on_change = Some(Box::new(cb));
        self
    }

    pub fn with_on_submit(mut self, cb: impl FnMut(&str) + 'static) -> Self {
        self.on_submit = Some(Box::new(cb));
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.scroll_x = 0.0;
    }

    pub fn selection(&self) -> (usize, usize) {
        if self.anchor <= self.caret {
            (self.anchor, self.caret)
        } else {
            (self.caret, self.anchor)
        }
    }

    pub fn selected_text(&self) -> &str {
        let (lo, hi) = self.selection();
        &self.text[lo..hi]
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    fn text_rect(&self) -> Rect {
        Rect::new(
            self.bounds.left + Self::PAD_X,
            self.bounds.top + 2.0,
            (self.bounds.right - Self::PAD_X).max(self.bounds.left + Self::PAD_X + 1.0),
            (self.bounds.bottom - 2.0).max(self.bounds.top + 3.0),
        )
    }

    fn text_style(&self, color: Color) -> TextStyle {
        TextStyle::body(self.font_size, color)
            .with_ellipsis(false)
            .with_vertical_center(true)
    }

    fn build_layout(&self, color: Color) -> Option<TextLayout> {
        let inner_h = self.text_rect().height().max(20.0);
        TextLayout::new(&self.text, 100_000.0, inner_h, &self.text_style(color)).ok()
    }

    fn ensure_caret_visible(&mut self, window: Option<&WindowContext>) {
        let inner = self.text_rect();
        let inner_w = inner.width().max(1.0);
        let Some(layout) = self.build_layout(Color::WHITE) else {
            return;
        };
        let caret = layout.caret_rect(self.caret);
        if caret.x - self.scroll_x > inner_w - 2.0 {
            self.scroll_x = (caret.x - inner_w + 2.0).max(0.0);
        } else if caret.x - self.scroll_x < 0.0 {
            self.scroll_x = caret.x.max(0.0);
        }
        if let Some(win) = window {
            let ime_x = inner.left + caret.x - self.scroll_x;
            let ime_y = inner.top + caret.y + caret.height;
            win.set_ime_caret_pos(ime_x, ime_y);
        }
    }

    fn notify_change(&mut self) {
        if let Some(cb) = self.on_change.as_mut() {
            cb(&self.text);
        }
    }

    fn delete_selection(&mut self) -> bool {
        let (lo, hi) = self.selection();
        if lo == hi {
            return false;
        }
        self.text.replace_range(lo..hi, "");
        self.caret = lo;
        self.anchor = lo;
        true
    }

    fn insert_str(&mut self, incoming: &str) -> bool {
        let cleaned: String = incoming
            .chars()
            .filter(|&c| c != '\r' && c != '\n' && c != '\0' && (!c.is_control() || c == '\t'))
            .map(|c| if c == '\t' { ' ' } else { c })
            .collect();
        if cleaned.is_empty() && self.anchor == self.caret {
            return false;
        }
        let had_selection = self.delete_selection();
        let to_insert = if let Some(max) = self.max_chars {
            let current_chars = self.text.chars().count();
            let room = max.saturating_sub(current_chars);
            cleaned.chars().take(room).collect::<String>()
        } else {
            cleaned
        };
        if to_insert.is_empty() && !had_selection {
            return false;
        }
        self.text.insert_str(self.caret, &to_insert);
        self.caret += to_insert.len();
        self.anchor = self.caret;
        self.notify_change();
        true
    }

    fn prev_char_boundary(&self, pos: usize) -> usize {
        self.text[..pos]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_char_boundary(&self, pos: usize) -> usize {
        self.text[pos..]
            .chars()
            .next()
            .map(|c| pos + c.len_utf8())
            .unwrap_or(self.text.len())
    }

    fn prev_word_boundary(&self, pos: usize) -> usize {
        let mut idx = pos;
        while idx > 0 {
            let prev = self.prev_char_boundary(idx);
            let ch = self.text[prev..idx].chars().next().unwrap_or(' ');
            if !ch.is_whitespace() {
                break;
            }
            idx = prev;
        }
        while idx > 0 {
            let prev = self.prev_char_boundary(idx);
            let ch = self.text[prev..idx].chars().next().unwrap_or(' ');
            if ch.is_whitespace() {
                break;
            }
            idx = prev;
        }
        idx
    }

    fn next_word_boundary(&self, pos: usize) -> usize {
        let mut idx = pos;
        let len = self.text.len();
        while idx < len {
            let next = self.next_char_boundary(idx);
            let ch = self.text[idx..next].chars().next().unwrap_or(' ');
            if ch.is_whitespace() {
                break;
            }
            idx = next;
        }
        while idx < len {
            let next = self.next_char_boundary(idx);
            let ch = self.text[idx..next].chars().next().unwrap_or(' ');
            if !ch.is_whitespace() {
                break;
            }
            idx = next;
        }
        idx
    }

    fn select_word_at(&mut self, pos: usize) {
        let mut lo = pos;
        while lo > 0 {
            let prev = self.prev_char_boundary(lo);
            let ch = self.text[prev..lo].chars().next().unwrap_or(' ');
            if ch.is_whitespace() {
                break;
            }
            lo = prev;
        }
        let mut hi = pos;
        while hi < self.text.len() {
            let next = self.next_char_boundary(hi);
            let ch = self.text[hi..next].chars().next().unwrap_or(' ');
            if ch.is_whitespace() {
                break;
            }
            hi = next;
        }
        self.anchor = lo;
        self.caret = hi;
    }

    fn hit_test_x(&self, x: f32) -> usize {
        let inner = self.text_rect();
        let local_x = (x - inner.left) + self.scroll_x;
        let Some(layout) = self.build_layout(Color::WHITE) else {
            return self.text.len();
        };
        layout
            .hit_test_point(local_x, inner.height() * 0.5)
            .byte_index
    }

    fn reset_blink(&mut self, window: Option<&WindowContext>) {
        self.caret_visible = true;
        if let Some(win) = window {
            win.set_timer(CARET_BLINK_TIMER_ID, CARET_BLINK_MS);
        }
    }
}

impl Widget for TextBox {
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
            220.0
        };
        constraints.constrain(Size::new(w, self.min_height))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn cursor(&self, _x: f32, _y: f32) -> CursorKind {
        if self.enabled {
            CursorKind::IBeam
        } else {
            CursorKind::Arrow
        }
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let t = ctx.theme;
        let focused = self.enabled && ctx.is_focused(self.id);
        let op = if self.enabled { 1.0 } else { 0.50 };

        let bg = if focused {
            t.chrome_input_focus
        } else {
            t.chrome_input
        };
        let border = if focused {
            t.chrome_accent_hover
        } else {
            t.chrome_control_border
        };

        let radius = (self.bounds.height() * 0.5).max(12.0);
        ctx.canvas
            .fill_rounded_rect(self.bounds, radius, bg.with_alpha(bg.a * op));
        let br = Rect::new(
            self.bounds.left + 0.5,
            self.bounds.top + 0.5,
            self.bounds.right - 0.5,
            self.bounds.bottom - 0.5,
        );
        ctx.canvas
            .draw_rounded_rect(br, radius, border.with_alpha(border.a * op), 1.0);

        let inner = self.text_rect();
        let fg = t.chrome_text.with_alpha(t.chrome_text.a * op);
        let placeholder_fg = t.chrome_text_muted.with_alpha(t.chrome_text_muted.a * op);
        let sel_color = t.chrome_accent.with_alpha(0.42 * op);
        let caret_color = fg;
        let scroll_x = self.scroll_x;
        let caret_pos = self.caret;
        let (sel_lo, sel_hi) = self.selection();
        let show_caret = focused && self.caret_visible;

        if self.text.is_empty() && !self.placeholder.is_empty() && !focused {
            let ph_style = self.text_style(placeholder_fg).with_ellipsis(true);
            ctx.canvas.draw_text(&self.placeholder, inner, &ph_style);
            return;
        }

        let Some(layout) = self.build_layout(fg) else {
            return;
        };
        let sel_rects = if focused && sel_lo < sel_hi {
            layout.selection_rects(sel_lo, sel_hi)
        } else {
            Vec::new()
        };
        let caret_metrics = layout.caret_rect(caret_pos);

        ctx.canvas.with_clip_rect(inner, |canvas| {
            canvas.with_transform(
                Transform2D::translate(inner.left - scroll_x, inner.top),
                |canvas| {
                    for r in &sel_rects {
                        canvas.fill_rounded_rect(*r, 3.0, sel_color);
                    }
                    if !self.text.is_empty() {
                        canvas.draw_text_layout(&layout, 0.0, 0.0, fg, 0.0);
                    } else if !self.placeholder.is_empty() {
                        let ph_style = self.text_style(placeholder_fg);
                        canvas.draw_text(
                            &self.placeholder,
                            Rect::from_xywh(0.0, 0.0, inner.width(), inner.height()),
                            &ph_style,
                        );
                    }
                    if show_caret {
                        let h = caret_metrics.height.min(inner.height() - 4.0).max(12.0);
                        let top = caret_metrics.y.max(2.0);
                        canvas
                            .fill_rect(Rect::from_xywh(caret_metrics.x, top, 1.5, h), caret_color);
                    }
                },
            );
        });
    }

    fn on_event(&mut self, event: &Event, ctx: &mut EventCtx<'_>) -> EventResponse {
        if !self.enabled {
            return EventResponse::IGNORED;
        }
        let owner = ctx.window.map(|w| w.hwnd());
        match *event {
            Event::FocusGained => {
                self.reset_blink(ctx.window);
                self.ensure_caret_visible(ctx.window);
                EventResponse::REPAINT
            }
            Event::FocusLost => {
                self.dragging = false;
                if let Some(win) = ctx.window {
                    win.kill_timer(CARET_BLINK_TIMER_ID);
                }
                EventResponse::REPAINT
            }
            Event::Timer(id) if id == CARET_BLINK_TIMER_ID => {
                self.caret_visible = !self.caret_visible;
                EventResponse::REPAINT
            }
            Event::MouseDown {
                button: MouseButton::Left,
                x,
                modifiers,
                ..
            } => {
                let pos = self.hit_test_x(x);
                self.caret = pos;
                if !modifiers.shift {
                    self.anchor = pos;
                }
                self.dragging = true;
                self.reset_blink(ctx.window);
                self.ensure_caret_visible(ctx.window);
                EventResponse::REPAINT
                    .with_focus(self.id)
                    .with_capture(self.id)
            }
            Event::MouseDoubleClick {
                button: MouseButton::Left,
                x,
                ..
            } => {
                let pos = self.hit_test_x(x);
                self.select_word_at(pos);
                self.dragging = false;
                self.reset_blink(ctx.window);
                self.ensure_caret_visible(ctx.window);
                EventResponse::REPAINT.with_focus(self.id)
            }
            Event::MouseMove { x, .. } if self.dragging => {
                let pos = self.hit_test_x(x);
                if pos != self.caret {
                    self.caret = pos;
                    self.ensure_caret_visible(ctx.window);
                    return EventResponse::REPAINT;
                }
                EventResponse::HANDLED
            }
            Event::MouseUp {
                button: MouseButton::Left,
                ..
            } if self.dragging => {
                self.dragging = false;
                EventResponse::REPAINT.with_release_capture()
            }
            Event::Char(ch) => {
                if ch.is_control() {
                    return EventResponse::IGNORED;
                }
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                if self.insert_str(s) {
                    self.reset_blink(ctx.window);
                    self.ensure_caret_visible(ctx.window);
                    return EventResponse::REPAINT;
                }
                EventResponse::HANDLED
            }
            Event::KeyDown { vk, modifiers } => {
                if modifiers.ctrl && !modifiers.alt {
                    if vk == VK_A.0 as u32 {
                        self.select_all();
                        self.ensure_caret_visible(ctx.window);
                        return EventResponse::REPAINT;
                    }
                    if vk == VK_C.0 as u32 {
                        let sel = self.selected_text().to_owned();
                        if !sel.is_empty() {
                            self.clipboard.set_text(owner, &sel);
                        }
                        return EventResponse::HANDLED;
                    }
                    if vk == VK_X.0 as u32 {
                        let sel = self.selected_text().to_owned();
                        if !sel.is_empty() {
                            self.clipboard.set_text(owner, &sel);
                            if self.delete_selection() {
                                self.notify_change();
                                self.reset_blink(ctx.window);
                                self.ensure_caret_visible(ctx.window);
                                return EventResponse::REPAINT;
                            }
                        }
                        return EventResponse::HANDLED;
                    }
                    if vk == VK_V.0 as u32 {
                        if let Some(clip) = self.clipboard.get_text(owner)
                            && self.insert_str(&clip)
                        {
                            self.reset_blink(ctx.window);
                            self.ensure_caret_visible(ctx.window);
                            return EventResponse::REPAINT;
                        }
                        return EventResponse::HANDLED;
                    }
                }

                if vk == VK_LEFT.0 as u32 {
                    if !modifiers.shift && self.anchor != self.caret {
                        self.caret = self.selection().0;
                        self.anchor = self.caret;
                    } else {
                        self.caret = if modifiers.ctrl {
                            self.prev_word_boundary(self.caret)
                        } else {
                            self.prev_char_boundary(self.caret)
                        };
                        if !modifiers.shift {
                            self.anchor = self.caret;
                        }
                    }
                    self.reset_blink(ctx.window);
                    self.ensure_caret_visible(ctx.window);
                    return EventResponse::REPAINT;
                }
                if vk == VK_RIGHT.0 as u32 {
                    if !modifiers.shift && self.anchor != self.caret {
                        self.caret = self.selection().1;
                        self.anchor = self.caret;
                    } else {
                        self.caret = if modifiers.ctrl {
                            self.next_word_boundary(self.caret)
                        } else {
                            self.next_char_boundary(self.caret)
                        };
                        if !modifiers.shift {
                            self.anchor = self.caret;
                        }
                    }
                    self.reset_blink(ctx.window);
                    self.ensure_caret_visible(ctx.window);
                    return EventResponse::REPAINT;
                }
                if vk == VK_HOME.0 as u32 {
                    self.caret = 0;
                    if !modifiers.shift {
                        self.anchor = 0;
                    }
                    self.reset_blink(ctx.window);
                    self.ensure_caret_visible(ctx.window);
                    return EventResponse::REPAINT;
                }
                if vk == VK_END.0 as u32 {
                    self.caret = self.text.len();
                    if !modifiers.shift {
                        self.anchor = self.caret;
                    }
                    self.reset_blink(ctx.window);
                    self.ensure_caret_visible(ctx.window);
                    return EventResponse::REPAINT;
                }
                if vk == VK_BACK.0 as u32 {
                    let changed = if self.delete_selection() {
                        true
                    } else if self.caret > 0 {
                        let prev = if modifiers.ctrl {
                            self.prev_word_boundary(self.caret)
                        } else {
                            self.prev_char_boundary(self.caret)
                        };
                        self.text.replace_range(prev..self.caret, "");
                        self.caret = prev;
                        self.anchor = prev;
                        true
                    } else {
                        false
                    };
                    if changed {
                        self.notify_change();
                        self.reset_blink(ctx.window);
                        self.ensure_caret_visible(ctx.window);
                        return EventResponse::REPAINT;
                    }
                    return EventResponse::HANDLED;
                }
                if vk == VK_DELETE.0 as u32 {
                    let changed = if self.delete_selection() {
                        true
                    } else if self.caret < self.text.len() {
                        let next = if modifiers.ctrl {
                            self.next_word_boundary(self.caret)
                        } else {
                            self.next_char_boundary(self.caret)
                        };
                        self.text.replace_range(self.caret..next, "");
                        true
                    } else {
                        false
                    };
                    if changed {
                        self.notify_change();
                        self.reset_blink(ctx.window);
                        self.ensure_caret_visible(ctx.window);
                        return EventResponse::REPAINT;
                    }
                    return EventResponse::HANDLED;
                }
                if vk == VK_RETURN.0 as u32 {
                    let snapshot = self.text.clone();
                    if let Some(cb) = self.on_submit.as_mut() {
                        cb(&snapshot);
                    }
                    return EventResponse::HANDLED;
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

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;
    use crate::controls::{
        Button, Hyperlink, Label, NavItem, SegmentedControl, Slider, ToggleSwitch,
    };
    use crate::geometry::icons;
    use crate::graphics::OffscreenSurface;
    use crate::theme::ThemeColors;
    use crate::widget::{Border, Edges, Stack, WidgetHost};
    use crate::window::Modifiers;

    #[derive(Clone, Default)]
    struct FakeClipboard(Rc<RefCell<Option<String>>>);

    impl Clipboard for FakeClipboard {
        fn get_text(&mut self, _owner: Option<HWND>) -> Option<String> {
            self.0.borrow().clone()
        }

        fn set_text(&mut self, _owner: Option<HWND>, text: &str) -> bool {
            *self.0.borrow_mut() = Some(text.to_owned());
            true
        }
    }

    #[test]
    fn textbox_edits_unicode_emoji_cjk_selection_and_clipboard() {
        let clip = FakeClipboard::default();
        let changes = Rc::new(RefCell::new(Vec::<String>::new()));
        let ch_log = changes.clone();

        let tb = TextBox::new("Hello")
            .with_clipboard(Box::new(clip.clone()))
            .with_on_change(move |s| ch_log.borrow_mut().push(s.to_owned()));
        let tb_id = tb.id();
        let mut host = WidgetHost::new(Box::new(tb));
        host.layout(Rect::from_xywh(0.0, 0.0, 240.0, 36.0));
        host.set_focus(Some(tb_id), None, &ThemeColors::DARK, false);

        // Type Chinese + emoji characters via Event::Char.
        for ch in [' ', '中', '文', '🚀'] {
            host.handle_event(Event::Char(ch), None, &ThemeColors::DARK, false);
        }
        let tb_ref = host.root().as_any().downcast_ref::<TextBox>().unwrap();
        assert_eq!(tb_ref.text(), "Hello 中文🚀");

        // Backspace deletes the full 4-byte emoji cleanly.
        host.handle_event(
            Event::KeyDown {
                vk: VK_BACK.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        let tb_ref = host.root().as_any().downcast_ref::<TextBox>().unwrap();
        assert_eq!(tb_ref.text(), "Hello 中文");

        // Shift+Left twice selects "中文", Ctrl+C copies it, Ctrl+X cuts it, Home + Ctrl+V pastes it at start.
        let shift = Modifiers {
            shift: true,
            ctrl: false,
            alt: false,
        };
        let ctrl = Modifiers {
            shift: false,
            ctrl: true,
            alt: false,
        };
        for _ in 0..2 {
            host.handle_event(
                Event::KeyDown {
                    vk: VK_LEFT.0 as u32,
                    modifiers: shift,
                },
                None,
                &ThemeColors::DARK,
                false,
            );
        }
        host.handle_event(
            Event::KeyDown {
                vk: VK_C.0 as u32,
                modifiers: ctrl,
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(clip.0.borrow().as_deref(), Some("中文"));

        host.handle_event(
            Event::KeyDown {
                vk: VK_X.0 as u32,
                modifiers: ctrl,
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(
            host.root()
                .as_any()
                .downcast_ref::<TextBox>()
                .unwrap()
                .text(),
            "Hello "
        );

        host.handle_event(
            Event::KeyDown {
                vk: VK_HOME.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        // Clipboard paste strips newlines for single-line input.
        *clip.0.borrow_mut() = Some("中文\r\n!".to_owned());
        host.handle_event(
            Event::KeyDown {
                vk: VK_V.0 as u32,
                modifiers: ctrl,
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(
            host.root()
                .as_any()
                .downcast_ref::<TextBox>()
                .unwrap()
                .text(),
            "中文!Hello "
        );
        assert!(!changes.borrow().is_empty());
    }

    #[test]
    fn controls_handle_clicks_toggles_segments_and_slider_snapping_and_render_both_themes() {
        let clicked = Rc::new(Cell::new(0usize));
        let toggled = Rc::new(Cell::new(false));
        let seg_val = Rc::new(Cell::new(0usize));
        let slider_val = Rc::new(Cell::new(0.0f64));

        let c1 = clicked.clone();
        let t1 = toggled.clone();
        let s1 = seg_val.clone();
        let sl1 = slider_val.clone();

        let btn = Button::accent("Apply").with_on_click(move || c1.set(c1.get() + 1));
        let toggle = ToggleSwitch::new("Enable glass", false).with_on_change(move |v| t1.set(v));
        let seg = SegmentedControl::new(vec!["System".into(), "Dark".into(), "Light".into()], 0)
            .with_on_change(move |i| s1.set(i));
        let slider = Slider::new(0.0, 100.0, 20.0)
            .with_step(10.0)
            .with_on_change(move |v| sl1.set(v));
        let nav = NavItem::new(icons::APPEARANCE, "Appearance", true);
        let link = Hyperlink::new("Learn more");
        let tb = TextBox::new("Work").with_placeholder("Folder name");

        let btn_id = btn.id();
        let toggle_id = toggle.id();
        let seg_id = seg.id();
        let slider_id = slider.id();

        let root = Border::settings_card(Box::new(
            Stack::vertical()
                .with_spacing(10.0)
                .with_padding(Edges::all(4.0))
                .child(Box::new(Label::card_title("Appearance")))
                .child(Box::new(Label::body("Choose theme and glass strength.")))
                .child(Box::new(Label::hint("Changes apply immediately.")))
                .child(Box::new(nav))
                .child(Box::new(seg))
                .child(Box::new(toggle))
                .child(Box::new(slider))
                .child(Box::new(tb))
                .child(Box::new(btn))
                .child(Box::new(link)),
        ));

        let mut host = WidgetHost::new(Box::new(root));
        host.layout(Rect::from_xywh(0.0, 0.0, 360.0, 480.0));

        // Activate button via focus + Space.
        host.set_focus(Some(btn_id), None, &ThemeColors::DARK, false);
        host.handle_event(
            Event::KeyDown {
                vk: windows::Win32::UI::Input::KeyboardAndMouse::VK_SPACE.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(clicked.get(), 1);

        // Toggle switch via Space.
        host.set_focus(Some(toggle_id), None, &ThemeColors::DARK, false);
        host.handle_event(
            Event::KeyDown {
                vk: windows::Win32::UI::Input::KeyboardAndMouse::VK_SPACE.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert!(toggled.get());

        // SegmentedControl via Right arrow.
        host.set_focus(Some(seg_id), None, &ThemeColors::DARK, false);
        host.handle_event(
            Event::KeyDown {
                vk: VK_RIGHT.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert_eq!(seg_val.get(), 1);

        // Slider snaps by step (10) on Right arrow and jumps to max on End.
        host.set_focus(Some(slider_id), None, &ThemeColors::DARK, false);
        host.handle_event(
            Event::KeyDown {
                vk: VK_RIGHT.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert!((slider_val.get() - 30.0).abs() < 1e-6);
        host.handle_event(
            Event::KeyDown {
                vk: VK_END.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert!((slider_val.get() - 100.0).abs() < 1e-6);

        // Render full stack in both Dark and Light themes off-screen.
        let mut surface = OffscreenSurface::new(360, 480).unwrap();
        for (theme, is_light) in [(&ThemeColors::DARK, false), (&ThemeColors::LIGHT, true)] {
            surface
                .paint(96, |canvas| {
                    host.paint(canvas, theme, is_light);
                })
                .unwrap();
            let lit = surface
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 200)
                .count();
            assert!(
                lit > 10_000,
                "expected controls to paint in light={is_light}"
            );
        }
    }
}
