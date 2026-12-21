//! One-line frosted-glass text prompt porting
//! `src/GlassFolders.App/UI/GlassPromptDialog.xaml(.cs)`.
//!
//! Used to rename desktop folders (`"Rename Folder"`) and items inside a popup
//! (`"Rename Item"`). Focuses and selects all initial text on open, disables
//! `Save` while the input is empty or whitespace, submits on `Enter` when valid,
//! and cancels on `Escape` or `Cancel`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gf_core::layout::RectInt;
use gf_core::model::GlassAppearance;
use windows::Win32::Foundation::HWND;
use windows::core::Result;

use crate::appearance::AppearanceService;
use crate::controls::{Button, Label, TextBox};
use crate::glass::snapshot::BackdropSnapshot;
use crate::glass::window::{GlassWindow, GlassWindowOptions};
use crate::widget::{Align, Constraints, Edges, Spacer, Stack, StackChild, Widget, WidgetId};

const CARD_WIDTH: f32 = 440.0;
const CARD_MAX_HEIGHT: f32 = 340.0;
const BUTTON_MIN_WIDTH: f32 = 88.0;
const MAX_LENGTH: usize = 80;

struct BuiltPrompt {
    root: Box<dyn Widget>,
    card_height: f32,
    textbox_id: WidgetId,
    #[cfg(test)]
    save_id: WidgetId,
    #[cfg(test)]
    cancel_id: WidgetId,
    text: Rc<RefCell<String>>,
    can_save: Rc<Cell<bool>>,
    accepted: Rc<Cell<bool>>,
    done: Rc<Cell<bool>>,
}

fn build_prompt(title: &str, initial: &str, label: Option<&str>) -> BuiltPrompt {
    let text = Rc::new(RefCell::new(initial.to_owned()));
    let can_save = Rc::new(Cell::new(!initial.trim().is_empty()));
    let accepted = Rc::new(Cell::new(false));
    let done = Rc::new(Cell::new(false));

    let mut content = Stack::vertical().with_padding(Edges::new(28.0, 26.0, 28.0, 24.0));
    content.push(Box::new(
        Label::card_title(title)
            .with_font_size(20.0)
            .with_semi_bold(true)
            .with_wrap(true),
    ));

    if let Some(hint) = label
        && !hint.trim().is_empty()
    {
        content.push_child(
            StackChild::fixed(Box::new(Label::hint(hint)))
                .with_margin(Edges::new(0.0, 6.0, 0.0, 0.0)),
        );
    }

    let text_change = Rc::clone(&text);
    let can_save_change = Rc::clone(&can_save);
    let accepted_submit = Rc::clone(&accepted);
    let done_submit = Rc::clone(&done);
    let mut tb = TextBox::new(initial)
        .with_min_height(40.0)
        .with_font_size(14.0)
        .with_max_chars(MAX_LENGTH)
        .with_on_change(move |val| {
            *text_change.borrow_mut() = val.to_owned();
            can_save_change.set(!val.trim().is_empty());
        })
        .with_on_submit(move |val| {
            if !val.trim().is_empty() {
                accepted_submit.set(true);
                done_submit.set(true);
            }
        });
    tb.select_all();
    let textbox_id = tb.id();
    content
        .push_child(StackChild::fixed(Box::new(tb)).with_margin(Edges::new(0.0, 16.0, 0.0, 0.0)));

    let mut footer = Stack::horizontal()
        .with_spacing(10.0)
        .with_cross_align(Align::Center);
    footer.push_flex(Box::new(Spacer::new(0.0, 0.0)), 1.0);

    let done_cancel = Rc::clone(&done);
    let cancel_btn = Button::glass("Cancel")
        .with_min_width(BUTTON_MIN_WIDTH)
        .with_on_click(move || {
            done_cancel.set(true);
        });
    #[cfg_attr(not(test), allow(unused_variables))]
    let cancel_id = cancel_btn.id();
    footer.push(Box::new(cancel_btn));

    let accepted_ok = Rc::clone(&accepted);
    let done_ok = Rc::clone(&done);
    let can_save_ok = Rc::clone(&can_save);
    let save_btn = Button::accent("Save")
        .with_min_width(BUTTON_MIN_WIDTH)
        .with_enabled_cell(Rc::clone(&can_save))
        .with_on_click(move || {
            if can_save_ok.get() {
                accepted_ok.set(true);
                done_ok.set(true);
            }
        });
    #[cfg_attr(not(test), allow(unused_variables))]
    let save_id = save_btn.id();
    footer.push(Box::new(save_btn));

    content.push_child(
        StackChild::fixed(Box::new(footer)).with_margin(Edges::new(0.0, 24.0, 0.0, 0.0)),
    );

    let mut root: Box<dyn Widget> = Box::new(content);
    let measured = root.measure(Constraints {
        min_width: CARD_WIDTH,
        max_width: CARD_WIDTH,
        min_height: 0.0,
        max_height: CARD_MAX_HEIGHT,
    });
    let card_height = measured.height.ceil().max(168.0);

    BuiltPrompt {
        root,
        card_height,
        textbox_id,
        #[cfg(test)]
        save_id,
        #[cfg(test)]
        cancel_id,
        text,
        can_save,
        accepted,
        done,
    }
}

/// Modal one-line text prompt on frosted glass (`GlassPromptDialog.xaml.cs`).
pub struct GlassPromptDialog;

impl GlassPromptDialog {
    /// Shows the prompt modally and returns the trimmed text the user saved, or
    /// `None` if cancelled via Escape, Cancel, or closing the window.
    pub fn show(
        owner: Option<HWND>,
        appearance: &AppearanceService,
        title: &str,
        initial: &str,
        label: Option<&str>,
    ) -> Option<String> {
        let built = build_prompt(title, initial, label);

        let close_done = Rc::clone(&built.done);
        let enter_can_save = Rc::clone(&built.can_save);
        let enter_accepted = Rc::clone(&built.accepted);
        let enter_done = Rc::clone(&built.done);

        let mut win_opts = GlassWindowOptions::new(title, CARD_WIDTH, built.card_height);
        win_opts.owner = owner;
        win_opts.drag_bar_height = built.card_height;
        win_opts.on_close = Some(Box::new(move || {
            close_done.set(true);
        }));
        win_opts.on_enter = Some(Box::new(move || {
            if enter_can_save.get() {
                enter_accepted.set(true);
                enter_done.set(true);
            }
        }));

        let window = GlassWindow::new(win_opts, appearance, built.root).ok()?;
        window.focus_widget(built.textbox_id);
        window.run_modal(owner, &built.done);

        if built.accepted.get() {
            let trimmed = built.text.borrow().trim().to_owned();
            (!trimmed.is_empty()).then_some(trimmed)
        } else {
            None
        }
    }

    /// Renders a [`GlassPromptDialog`] off-screen at `dpi` for samples and tests.
    #[allow(clippy::too_many_arguments)]
    pub fn render_offscreen(
        title: &str,
        initial: &str,
        label: Option<&str>,
        dpi: u32,
        glass: &GlassAppearance,
        is_light: bool,
        backdrop: Option<BackdropSnapshot>,
        card_screen_rect: RectInt,
    ) -> Result<(u32, u32, Vec<u8>)> {
        let built = build_prompt(title, initial, label);
        GlassWindow::render_offscreen(
            CARD_WIDTH,
            built.card_height,
            dpi,
            glass,
            is_light,
            true,
            backdrop,
            card_screen_rect,
            built.root,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::Rect;
    use crate::theme::ThemeColors;
    use crate::widget::{Event, WidgetHost};
    use crate::window::{Modifiers, MouseButton};
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_RETURN};

    fn find_textbox(widget: &dyn Widget, target: WidgetId) -> Option<&TextBox> {
        if widget.id() == target {
            return widget.as_any().downcast_ref::<TextBox>();
        }
        if let Some(stack) = widget.as_any().downcast_ref::<Stack>() {
            for c in stack.children() {
                if let Some(found) = find_textbox(c.widget.as_ref(), target) {
                    return Some(found);
                }
            }
        }
        None
    }

    fn find_bounds(widget: &dyn Widget, target: WidgetId, out: &mut Option<Rect>) {
        if widget.id() == target {
            *out = Some(widget.bounds());
            return;
        }
        if let Some(stack) = widget.as_any().downcast_ref::<Stack>() {
            for c in stack.children() {
                find_bounds(c.widget.as_ref(), target, out);
            }
        }
    }

    #[test]
    fn prompt_selects_initial_text_validates_empty_and_submits_trimmed_on_enter() {
        let built = build_prompt("Rename Folder", "Work", Some("Choose a new name"));
        assert!(built.can_save.get());

        let mut host = WidgetHost::new(built.root);
        host.layout(Rect::from_xywh(0.0, 0.0, CARD_WIDTH, built.card_height));
        host.set_focus(Some(built.textbox_id), None, &ThemeColors::DARK, false);

        // Initial text is selected in full.
        let tb = find_textbox(host.root(), built.textbox_id).expect("textbox present");
        assert_eq!(tb.selected_text(), "Work");

        // Backspace clears the entire selected initial text -> Save disabled, Enter blocked.
        host.handle_event(
            Event::KeyDown {
                vk: VK_BACK.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert!(!built.can_save.get());

        // Whitespace only keeps Save disabled and Enter does not accept.
        host.handle_event(Event::Char(' '), None, &ThemeColors::DARK, false);
        assert!(!built.can_save.get());
        host.handle_event(
            Event::KeyDown {
                vk: VK_RETURN.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert!(!built.accepted.get());
        assert!(!built.done.get());

        // Typing real characters enables Save and Enter accepts.
        for ch in "Apps  ".chars() {
            host.handle_event(Event::Char(ch), None, &ThemeColors::DARK, false);
        }
        assert!(built.can_save.get());
        host.handle_event(
            Event::KeyDown {
                vk: VK_RETURN.0 as u32,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert!(built.accepted.get());
        assert!(built.done.get());
        assert_eq!(built.text.borrow().trim(), "Apps");
    }

    #[test]
    fn cancel_button_closes_without_accepting_and_offscreen_renders_both_themes() {
        let built = build_prompt("Rename Item", "Notepad", None);
        let mut host = WidgetHost::new(built.root);
        host.layout(Rect::from_xywh(0.0, 0.0, CARD_WIDTH, built.card_height));

        let mut cancel_rect = None;
        find_bounds(host.root(), built.cancel_id, &mut cancel_rect);
        let r = cancel_rect.expect("cancel button present");
        let cx = (r.left + r.right) * 0.5;
        let cy = (r.top + r.bottom) * 0.5;
        host.handle_event(
            Event::MouseDown {
                button: MouseButton::Left,
                x: cx,
                y: cy,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        host.handle_event(
            Event::MouseUp {
                button: MouseButton::Left,
                x: cx,
                y: cy,
                modifiers: Modifiers::default(),
            },
            None,
            &ThemeColors::DARK,
            false,
        );
        assert!(built.done.get());
        assert!(!built.accepted.get());
        assert_ne!(built.save_id, built.cancel_id);

        let glass = GlassAppearance::default();
        for is_light in [false, true] {
            let (w, h, pixels) = GlassPromptDialog::render_offscreen(
                "Rename Folder",
                "Work",
                Some("Displayed under the desktop icon"),
                96,
                &glass,
                is_light,
                None,
                RectInt::new(0, 0, 440, 220),
            )
            .unwrap();
            assert!(w > 440 && h > 160);
            assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        }
    }
}
