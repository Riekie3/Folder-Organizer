//! Dev-only Control Gallery (`--gallery`) and off-screen dark/light gallery
//! tree builder for `--render-samples <dir>`.
//!
//! Displays every R3.5 control inside a `GlassWindow` layout modelled after
//! GlassFolders' Settings window so visual parity can be checked in both Dark
//! and Light themes.

use gf_ui::controls::{
    Button, Hyperlink, Label, NavItem, SegmentedControl, Slider, TextBox, ToggleSwitch,
};
use gf_ui::geometry::icons;
use gf_ui::widget::{
    Align, Border, BorderStyle, Edges, Grid, GridChild, ScrollView, Spacer, Stack, TrackSize,
    Widget,
};

/// Logical card dimensions (DIPs) used by both `--gallery` and sample renders.
pub const GALLERY_CARD_WIDTH: f32 = 820.0;
pub const GALLERY_CARD_HEIGHT: f32 = 648.0;

/// Callbacks wired by the live `--gallery` window (no-ops during off-screen renders).
#[derive(Default)]
pub struct GalleryCallbacks {
    pub on_theme_change: Option<Box<dyn FnMut(bool)>>,
    pub on_close: Option<Box<dyn FnMut()>>,
}

/// Builds the full control gallery widget tree for `is_light` theme.
pub fn build_gallery_root(is_light: bool, callbacks: GalleryCallbacks) -> Box<dyn Widget> {
    let GalleryCallbacks {
        on_theme_change,
        on_close,
    } = callbacks;

    // Left sidebar mimicking Settings navigation (`NavItem` + `Icons.xaml`).
    let sidebar = Border::new(Box::new(
        Stack::vertical()
            .with_padding(Edges::new(14.0, 20.0, 14.0, 16.0))
            .with_spacing(4.0)
            .child(Box::new(
                Label::card_title("GlassFolders").with_font_size(18.0),
            ))
            .child(Box::new(Label::hint("Control Gallery · Phase 3")))
            .child(Box::new(Spacer::new(0.0, 12.0)))
            .child(Box::new(NavItem::new(icons::GENERAL, "General", false)))
            .child(Box::new(NavItem::new(
                icons::APPEARANCE,
                "Appearance",
                true,
            )))
            .child(Box::new(NavItem::new(icons::LAYOUT, "Layout", false)))
            .child(Box::new(NavItem::new(icons::ANIMATION, "Animation", false)))
            .child(Box::new(NavItem::new(icons::RECOVERY, "Recovery", false)))
            .child(Box::new(NavItem::new(icons::BACKUP, "Backup", false)))
            .child(Box::new(NavItem::new(icons::ABOUT, "About", false))),
    ))
    .with_style(BorderStyle::Sidebar);

    // Header row inside right content area.
    let mut close_btn = Button::icon(icons::CLOSE).with_tooltip("Close gallery (Esc)");
    if let Some(cb) = on_close {
        close_btn = close_btn.with_on_click(cb);
    }
    let header = Grid::new(
        vec![TrackSize::Auto],
        vec![TrackSize::Star(1.0), TrackSize::Auto],
    )
    .with_padding(Edges::new(24.0, 18.0, 18.0, 10.0))
    .child(GridChild::new(
        Box::new(Label::card_title("Appearance & Controls").with_font_size(20.0)),
        0,
        0,
    ))
    .child(GridChild::new(Box::new(close_btn), 0, 1).with_align(Align::End, Align::Center));

    // Card 1: Theme segmented control, toggles, and sliders.
    let mut theme_seg =
        SegmentedControl::new(vec!["Dark".into(), "Light".into()], usize::from(is_light));
    if let Some(mut cb) = on_theme_change {
        theme_seg = theme_seg.with_on_change(move |idx| cb(idx == 1));
    }

    let card_appearance = Border::settings_card(Box::new(
        Stack::vertical()
            .with_spacing(10.0)
            .child(Box::new(Label::card_title("Theme & Glass")))
            .child(Box::new(Label::body(
                "Switch between Dark and Light chrome palettes and adjust sliders.",
            )))
            .child(Box::new(
                Stack::horizontal()
                    .with_spacing(12.0)
                    .child(Box::new(theme_seg))
                    .child(Box::new(Label::hint("Follows Tokens.xaml + Theme*.xaml"))),
            ))
            .child(Box::new(ToggleSwitch::new(
                "Enable frosted glass backdrop",
                true,
            )))
            .child(Box::new(ToggleSwitch::new(
                "Show missing-target badge on folders",
                false,
            )))
            .child(Box::new(
                ToggleSwitch::new("Disabled toggle switch example", true).with_enabled(false),
            ))
            .child(Box::new(
                Grid::new(
                    vec![TrackSize::Auto],
                    vec![TrackSize::Fixed(130.0), TrackSize::Star(1.0)],
                )
                .with_gaps(0.0, 12.0)
                .child(
                    GridChild::new(Box::new(Label::primary("Glass strength")), 0, 0)
                        .with_align(Align::Start, Align::Center),
                )
                .child(GridChild::new(
                    Box::new(Slider::new(0.0, 100.0, 62.0).with_step(1.0)),
                    0,
                    1,
                )),
            ))
            .child(Box::new(
                Grid::new(
                    vec![TrackSize::Auto],
                    vec![TrackSize::Fixed(130.0), TrackSize::Star(1.0)],
                )
                .with_gaps(0.0, 12.0)
                .child(
                    GridChild::new(Box::new(Label::primary("Corner radius")), 0, 0)
                        .with_align(Align::Start, Align::Center),
                )
                .child(GridChild::new(
                    Box::new(Slider::new(8.0, 40.0, 22.0).with_step(2.0)),
                    0,
                    1,
                )),
            )),
    ));

    // Card 2: Text inputs, button variants, icon buttons, and hyperlink.
    let actions_row = Stack::horizontal()
        .with_spacing(10.0)
        .child(Box::new(Button::accent("Save changes")))
        .child(Box::new(Button::glass("Reset defaults")))
        .child(Box::new(Button::danger("Delete")))
        .child(Box::new(Button::glass("Disabled").with_enabled(false)))
        .child(Box::new(Button::icon(icons::PLUS).with_tooltip("Add item")));

    let card_inputs = Border::settings_card(Box::new(
        Stack::vertical()
            .with_spacing(10.0)
            .child(Box::new(Label::card_title("Inputs & Actions")))
            .child(Box::new(
                TextBox::new("Work 中文 🚀").with_placeholder("Folder name"),
            ))
            .child(Box::new(TextBox::new("").with_placeholder(
                "Placeholder text (type, select, Ctrl+C/V)…",
            )))
            .child(Box::new(actions_row))
            .child(Box::new(
                Stack::horizontal()
                    .with_spacing(12.0)
                    .child(Box::new(
                        Hyperlink::new("Open documentation on GitHub")
                            .with_tooltip("https://github.com/Riekie3/Folder-Organizer"),
                    ))
                    .child(Box::new(Label::hint(
                        "Tab cycles focus · Hover shows tooltips",
                    ))),
            )),
    ));

    let body_scroll = ScrollView::new(Box::new(
        Stack::vertical()
            .with_padding(Edges::new(24.0, 4.0, 18.0, 20.0))
            .with_spacing(14.0)
            .child(Box::new(card_appearance))
            .child(Box::new(card_inputs)),
    ));

    let right_col = Grid::new(
        vec![TrackSize::Auto, TrackSize::Star(1.0)],
        vec![TrackSize::Star(1.0)],
    )
    .child(GridChild::new(Box::new(header), 0, 0))
    .child(GridChild::new(Box::new(body_scroll), 1, 0));

    let root = Grid::new(
        vec![TrackSize::Star(1.0)],
        vec![TrackSize::Fixed(216.0), TrackSize::Star(1.0)],
    )
    .child(GridChild::new(Box::new(sidebar), 0, 0))
    .child(GridChild::new(Box::new(right_col), 0, 1));

    Box::new(root)
}
