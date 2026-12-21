//! Frosted-glass Settings window porting `src/GlassFolders.App/UI/SettingsWindow.xaml(.cs)`.
//!
//! Renders the 820×580 glass card with a 232 DIP sidebar and all seven pages:
//! General, Appearance, Desktop Layout, Animations, Explorer Recovery,
//! Backup & Restore, and About. Appearance sliders and theme changes update the
//! open window live while a 300 ms debounce timer coalesces disk saves.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use gf_core::layout::{MonitorDescriptor, RectInt};
use gf_core::model::{
    AnimationCategory, AnimationSettings, AppSettings, AppTheme, FolderDef, GlassAppearance,
    LogLevelSetting, PopupIconSize,
};
use gf_core::recovery::RecoveryState;
use gf_ui::anim::{AnimationService, Ease, FRAME_TIMER_MS};
use gf_ui::appearance::AppearanceService;
use gf_ui::controls::{
    Button, Hyperlink, Label, LabelKind, NavItem, SegmentedControl, Slider, ToggleSwitch,
};
use gf_ui::geometry::icons;
use gf_ui::glass::snapshot::BackdropSnapshot;
use gf_ui::glass::window::{GlassWindow, GlassWindowOptions};
use gf_ui::graphics::{Rect, Transform2D};
use gf_ui::text::{TextAlign, TextStyle};
use gf_ui::widget::{
    Align, Border, BorderStyle, Constraints, Edges, Event, EventCtx, EventResponse, Grid,
    GridChild, PaintCtx, ScrollView, Size, Spacer, Stack, StackChild, TrackSize, Widget, WidgetId,
};
use gf_ui::window::CursorKind;
use gf_win::wic::{DecodedImage, decode_image_bytes_pbgra};
use windows::Win32::Foundation::HWND;
use windows::core::Result;

pub const SETTINGS_CARD_WIDTH: f32 = 820.0;
pub const SETTINGS_CARD_HEIGHT: f32 = 580.0;

const SIDEBAR_WIDTH: f32 = 232.0;
const SAVE_TIMER_ID: usize = 0x4746_0201;
const NAV_ANIM_TIMER_ID: usize = 0x4746_0202;
const SAVE_DELAY_MS: u32 = 300;
const NAV_ANIM_BASE_MS: u32 = 160;
const NAV_SLIDE_START_DIPS: f32 = 12.0;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../../assets/app-icon.png");

fn app_icon_image() -> Option<&'static DecodedImage> {
    static CACHE: OnceLock<Option<DecodedImage>> = OnceLock::new();
    CACHE
        .get_or_init(|| decode_image_bytes_pbgra(APP_ICON_PNG, Some(128)).ok())
        .as_ref()
}

/// The seven navigation pages in [`SettingsWindow`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    General,
    Appearance,
    Layout,
    Animation,
    Recovery,
    Backup,
    About,
}

impl SettingsPage {
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Appearance,
        Self::Layout,
        Self::Animation,
        Self::Recovery,
        Self::Backup,
        Self::About,
    ];

    pub fn from_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "appearance" => Self::Appearance,
            "layout" => Self::Layout,
            "animation" | "animations" => Self::Animation,
            "recovery" => Self::Recovery,
            "backup" => Self::Backup,
            "about" => Self::About,
            _ => Self::General,
        }
    }

    pub fn nav_label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Layout => "Desktop Layout",
            Self::Animation => "Animations",
            Self::Recovery => "Explorer Recovery",
            Self::Backup => "Backup & Restore",
            Self::About => "About",
        }
    }

    pub fn page_title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Layout => "Desktop layout",
            Self::Animation => "Animations",
            Self::Recovery => "Explorer recovery",
            Self::Backup => "Backup and restore",
            Self::About => "About",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::General => icons::GENERAL,
            Self::Appearance => icons::APPEARANCE,
            Self::Layout => icons::LAYOUT,
            Self::Animation => icons::ANIMATION,
            Self::Recovery => icons::RECOVERY,
            Self::Backup => icons::BACKUP,
            Self::About => icons::ABOUT,
        }
    }
}

/// Live data shown inside [`SettingsWindow`].
#[derive(Clone, Debug)]
pub struct SettingsModel {
    pub settings: AppSettings,
    pub start_with_windows: bool,
    pub monitors: Vec<MonitorDescriptor>,
    pub folders: Vec<FolderDef>,
    pub recovery_state: RecoveryState,
    pub recovery_last_event: String,
    pub reattach_count: u32,
    pub version: String,
    pub active_page: SettingsPage,
}

impl SettingsModel {
    pub fn new(settings: AppSettings, version: impl Into<String>) -> Self {
        Self {
            settings,
            start_with_windows: false,
            monitors: Vec::new(),
            folders: Vec::new(),
            recovery_state: RecoveryState::Healthy,
            recovery_last_event: "Initialized".to_owned(),
            reattach_count: 0,
            version: version.into(),
            active_page: SettingsPage::General,
        }
    }
}

/// Events emitted by [`SettingsWindow`] back to the main controller.
#[derive(Clone, Debug)]
pub enum SettingsEvent {
    /// Immediate live visual preview on appearance/theme slider changes.
    LivePreview(AppSettings),
    /// Debounced (or flush-on-close) save & full apply of `AppSettings`.
    SaveSettings(AppSettings),
    /// Immediate startup registry toggle (`HKCU\...\Run`).
    ToggleStartup(bool),
    /// "New folder" button on Desktop Layout page.
    NewFolder,
    /// "Recover now" button on Explorer Recovery page.
    RecoverNow,
    /// "Open logs folder" button on Explorer Recovery page.
    OpenLogs,
    /// "Export backup…" button on Backup & Restore page.
    ExportBackup,
    /// "Restore from backup…" button on Backup & Restore page.
    ImportBackup,
    /// "Reset to defaults…" button on Backup & Restore page.
    ResetDefaults,
    /// "Check for updates" button on About page.
    CheckUpdates,
    /// External URL hyperlink clicked (`https://rie-sources.com/`).
    OpenUrl(&'static str),
    /// Settings window closed by the user (Escape / `✕` / `WM_CLOSE`).
    Closed,
}

// ---------------------------------------------------------------------------
// Small helper widgets (Divider, AppIconWidget, LineIconWidget, DynamicLabel,
// StatusBadgeWidget, SidebarSurface, PageSlideWidget)
// ---------------------------------------------------------------------------

struct Divider {
    id: WidgetId,
    bounds: Rect,
}

impl Divider {
    fn new() -> Self {
        Self {
            id: WidgetId::next(),
            bounds: Rect::default(),
        }
    }
}

impl Widget for Divider {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let w = if constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            200.0
        };
        constraints.constrain(Size::new(w, 13.0))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let y = (self.bounds.top + self.bounds.bottom) * 0.5;
        ctx.canvas.fill_rect(
            Rect::from_xywh(self.bounds.left, y, self.bounds.width(), 1.0),
            ctx.theme.chrome_divider,
        );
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

struct AppIconWidget {
    id: WidgetId,
    size: f32,
    bounds: Rect,
}

impl AppIconWidget {
    fn new(size: f32) -> Self {
        Self {
            id: WidgetId::next(),
            size,
            bounds: Rect::default(),
        }
    }
}

impl Widget for AppIconWidget {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        constraints.constrain(Size::new(self.size, self.size))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        if let Some(img) = app_icon_image() {
            ctx.canvas.draw_bgra_bitmap(
                &img.pixels,
                img.width,
                img.height,
                img.width * 4,
                self.bounds,
                None,
                1.0,
            );
        } else {
            ctx.canvas
                .fill_rounded_rect(self.bounds, self.size * 0.25, ctx.theme.chrome_accent);
        }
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

struct LineIconWidget {
    id: WidgetId,
    path: &'static str,
    size: f32,
    bounds: Rect,
}

impl LineIconWidget {
    fn new(path: &'static str, size: f32) -> Self {
        Self {
            id: WidgetId::next(),
            path,
            size,
            bounds: Rect::default(),
        }
    }
}

impl Widget for LineIconWidget {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        constraints.constrain(Size::new(self.size, self.size))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        ctx.canvas.draw_line_icon(
            self.path,
            self.bounds,
            icons::GRID_SIZE,
            icons::STROKE_WIDTH,
            ctx.theme.chrome_text,
        );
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

/// Right-aligned live value label backed by `Rc<RefCell<String>>` so slider
/// drags update text immediately without rebuilding the widget tree.
struct DynamicValueLabel {
    id: WidgetId,
    text: Rc<RefCell<String>>,
    bounds: Rect,
}

impl DynamicValueLabel {
    fn new(text: Rc<RefCell<String>>) -> Self {
        Self {
            id: WidgetId::next(),
            text,
            bounds: Rect::default(),
        }
    }
}

impl Widget for DynamicValueLabel {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        constraints.constrain(Size::new(44.0, 22.0))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let style = TextStyle::body(13.0, ctx.theme.chrome_text_secondary)
            .with_align(TextAlign::Right)
            .with_vertical_center(true);
        ctx.canvas
            .draw_text(&self.text.borrow(), self.bounds, &style);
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

/// Tinted pill badge for `RecoveryState` (`SettingsWindow.xaml` lines 359–362).
struct StatusBadge {
    id: WidgetId,
    state: RecoveryState,
    bounds: Rect,
}

impl StatusBadge {
    fn new(state: RecoveryState) -> Self {
        Self {
            id: WidgetId::next(),
            state,
            bounds: Rect::default(),
        }
    }
}

impl Widget for StatusBadge {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let label = self.state.name();
        let w = (label.len() as f32 * 7.8 + 22.0).max(68.0);
        constraints.constrain(Size::new(w, 24.0))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let ink = match self.state {
            RecoveryState::Healthy => ctx.theme.chrome_ok,
            RecoveryState::Failed => ctx.theme.chrome_danger,
            RecoveryState::Paused => ctx.theme.chrome_warn,
            _ => ctx.theme.chrome_link,
        };
        let bg = ink.with_alpha(0x2E as f32 / 255.0);
        ctx.canvas.fill_rounded_rect(self.bounds, 10.0, bg);
        let style = TextStyle::body(12.5, ink)
            .with_semi_bold(true)
            .with_align(TextAlign::Center)
            .with_vertical_center(true);
        ctx.canvas.draw_text(self.state.name(), self.bounds, &style);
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

/// Left sidebar surface painted with `ChromeSidebar` and a 1 DIP right divider.
struct SidebarSurface {
    id: WidgetId,
    child: Box<dyn Widget>,
    bounds: Rect,
}

impl SidebarSurface {
    fn new(child: Box<dyn Widget>) -> Self {
        Self {
            id: WidgetId::next(),
            child,
            bounds: Rect::default(),
        }
    }
}

impl Widget for SidebarSurface {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let sz = self.child.measure(constraints);
        constraints.constrain(sz)
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        self.child.arrange(bounds);
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        ctx.canvas.fill_rect(self.bounds, ctx.theme.chrome_sidebar);
        ctx.canvas.fill_rect(
            Rect::from_xywh(
                self.bounds.right - 1.0,
                self.bounds.top,
                1.0,
                self.bounds.height(),
            ),
            ctx.theme.chrome_divider,
        );
        self.child.paint(ctx);
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<WidgetId> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        self.child.hit_test(x, y)
    }

    fn cursor(&self, x: f32, y: f32) -> CursorKind {
        self.child.cursor(x, y)
    }

    fn tooltip(&self, x: f32, y: f32) -> Option<&str> {
        self.child.tooltip(x, y)
    }

    fn collect_focusable(&self, out: &mut Vec<WidgetId>) {
        self.child.collect_focusable(out);
    }

    fn on_event(&mut self, event: &Event, ctx: &mut EventCtx<'_>) -> EventResponse {
        self.child.on_event(event, ctx)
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
        self.child.dispatch_to(target, event, ctx)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Applies the `SettingsNav` vertical glide offset during a page switch.
struct PageSlideWrapper {
    id: WidgetId,
    child: Box<dyn Widget>,
    offset_y: Rc<Cell<f32>>,
    bounds: Rect,
}

impl PageSlideWrapper {
    fn new(child: Box<dyn Widget>, offset_y: Rc<Cell<f32>>) -> Self {
        Self {
            id: WidgetId::next(),
            child,
            offset_y,
            bounds: Rect::default(),
        }
    }
}

impl Widget for PageSlideWrapper {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        self.child.measure(constraints)
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        self.child.arrange(bounds);
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let dy = self.offset_y.get();
        if dy.abs() <= 0.1 {
            self.child.paint(ctx);
        } else {
            let child = &self.child;
            let theme = ctx.theme;
            let is_light = ctx.is_light;
            let focused = ctx.focused;
            let hovered = ctx.hovered;
            let window_focused = ctx.window_focused;
            ctx.canvas
                .with_transform(Transform2D::translate(0.0, dy), |canvas| {
                    let mut sub = PaintCtx {
                        canvas,
                        theme,
                        is_light,
                        focused,
                        hovered,
                        window_focused,
                    };
                    child.paint(&mut sub);
                });
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<WidgetId> {
        self.child.hit_test(x, y)
    }

    fn cursor(&self, x: f32, y: f32) -> CursorKind {
        self.child.cursor(x, y)
    }

    fn tooltip(&self, x: f32, y: f32) -> Option<&str> {
        self.child.tooltip(x, y)
    }

    fn collect_focusable(&self, out: &mut Vec<WidgetId>) {
        self.child.collect_focusable(out);
    }

    fn on_event(&mut self, event: &Event, ctx: &mut EventCtx<'_>) -> EventResponse {
        self.child.on_event(event, ctx)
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
        self.child.dispatch_to(target, event, ctx)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// Internal shared callbacks / widget tree builder
// ---------------------------------------------------------------------------

type SettingsMutator = Box<dyn FnOnce(&mut AppSettings)>;
type SettingsMutatedCallback = Rc<dyn Fn(SettingsMutator, bool)>;
type AnimSetter = fn(&mut AnimationSettings, bool);

struct BuildCallbacks {
    on_select_page: Rc<dyn Fn(SettingsPage)>,
    on_settings_mutated: SettingsMutatedCallback,
    on_toggle_startup: Rc<dyn Fn(bool)>,
    on_reset_appearance: Rc<dyn Fn()>,
    on_reset_animations: Rc<dyn Fn()>,
    on_event: Rc<dyn Fn(SettingsEvent)>,
}

fn left_aligned(widget: Box<dyn Widget>) -> Box<dyn Widget> {
    let mut row = Stack::horizontal();
    row.push(widget);
    row.push_flex(Box::new(Spacer::new(0.0, 0.0)), 1.0);
    Box::new(row)
}

#[allow(clippy::too_many_arguments)]
fn slider_row(
    label: &str,
    min: f64,
    max: f64,
    value: f64,
    step: f64,
    large: f64,
    format_val: impl Fn(f64) -> String + 'static,
    on_change: impl FnMut(f64) + 'static,
) -> Box<dyn Widget> {
    let text_cell = Rc::new(RefCell::new(format_val(value)));
    let text_upd = Rc::clone(&text_cell);
    let mut on_change = on_change;
    let slider = Slider::new(min, max, value)
        .with_step(step)
        .with_changes(step, large)
        .with_on_change(move |v| {
            *text_upd.borrow_mut() = format_val(v);
            on_change(v);
        });
    let grid = Grid::new(
        vec![TrackSize::Auto],
        vec![
            TrackSize::Fixed(130.0),
            TrackSize::Star(1.0),
            TrackSize::Fixed(44.0),
        ],
    )
    .child(
        GridChild::new(Box::new(Label::primary(label)), 0, 0)
            .with_align(Align::Start, Align::Center),
    )
    .child(GridChild::new(Box::new(slider), 0, 1).with_align(Align::Stretch, Align::Center))
    .child(
        GridChild::new(Box::new(DynamicValueLabel::new(text_cell)), 0, 2)
            .with_align(Align::End, Align::Center),
    );
    Box::new(grid)
}

fn card(inner: Stack) -> Box<dyn Widget> {
    Box::new(Border::settings_card(Box::new(inner)))
}

fn build_general_page(model: &SettingsModel, cb: &BuildCallbacks) -> Box<dyn Widget> {
    let mut page = Stack::vertical().with_spacing(14.0);

    let mut c1 = Stack::vertical();
    c1.push_child(
        StackChild::fixed(Box::new(Label::card_title("Startup and behaviour")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    let toggle_startup = Rc::clone(&cb.on_toggle_startup);
    c1.push(Box::new(
        ToggleSwitch::new(
            "Start GlassFolders when Windows starts",
            model.start_with_windows,
        )
        .with_on_change(move |v| toggle_startup(v)),
    ));
    c1.push(Box::new(Divider::new()));
    let mut_missing = Rc::clone(&cb.on_settings_mutated);
    c1.push(Box::new(
        ToggleSwitch::new(
            "Show a warning badge on shortcuts whose target is missing",
            model.settings.check_missing_targets,
        )
        .with_on_change(move |v| {
            mut_missing(Box::new(move |s| s.check_missing_targets = v), false);
        }),
    ));
    c1.push(Box::new(Divider::new()));
    let mut_updates = Rc::clone(&cb.on_settings_mutated);
    c1.push(Box::new(
        ToggleSwitch::new(
            "Check for new versions once a day (installing always asks first)",
            model.settings.check_for_updates,
        )
        .with_on_change(move |v| {
            mut_updates(Box::new(move |s| s.check_for_updates = v), false);
        }),
    ));
    page.push(card(c1));

    let mut c2 = Stack::vertical();
    c2.push_child(
        StackChild::fixed(Box::new(Label::card_title("Desktop folders")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    let mut_snap = Rc::clone(&cb.on_settings_mutated);
    c2.push(Box::new(
        ToggleSwitch::new(
            "Snap folders to the desktop icon grid when dragging",
            model.settings.snap_to_grid,
        )
        .with_on_change(move |v| {
            mut_snap(Box::new(move |s| s.snap_to_grid = v), false);
        }),
    ));
    c2.push(Box::new(Divider::new()));
    let mut_count = Rc::clone(&cb.on_settings_mutated);
    c2.push(Box::new(
        ToggleSwitch::new(
            "Show how many items each folder holds",
            model.settings.show_item_count,
        )
        .with_on_change(move |v| {
            mut_count(Box::new(move |s| s.show_item_count = v), false);
        }),
    ));
    page.push(card(c2));

    Box::new(page)
}

fn build_appearance_page(model: &SettingsModel, cb: &BuildCallbacks) -> Box<dyn Widget> {
    let mut page = Stack::vertical().with_spacing(14.0);

    // Theme card
    let mut c_theme = Stack::vertical();
    c_theme.push_child(
        StackChild::fixed(Box::new(Label::card_title("Theme")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    let theme_idx = match model.settings.theme {
        AppTheme::Light => 1,
        AppTheme::Dark => 2,
        _ => 0,
    };
    let mut_theme = Rc::clone(&cb.on_settings_mutated);
    let theme_seg = SegmentedControl::new(
        vec![
            "Follow Windows".to_owned(),
            "Light".to_owned(),
            "Dark".to_owned(),
        ],
        theme_idx,
    )
    .with_on_change(move |idx| {
        let next = match idx {
            1 => AppTheme::Light,
            2 => AppTheme::Dark,
            _ => AppTheme::System,
        };
        mut_theme(Box::new(move |s| s.theme = next), true);
    });
    c_theme.push(left_aligned(Box::new(theme_seg)));
    c_theme.push_child(
        StackChild::fixed(Box::new(Label::hint(
            "Sets the colours of Settings, menus and dialogs. The folder popup keeps its blue glass in both.",
        )))
        .with_margin(Edges::new(0.0, 10.0, 0.0, 0.0)),
    );
    page.push(card(c_theme));

    // Glass card
    let mut c_glass = Stack::vertical().with_spacing(6.0);
    c_glass.push_child(
        StackChild::fixed(Box::new(Label::card_title("Glass")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 6.0)),
    );
    let mut_tr = Rc::clone(&cb.on_settings_mutated);
    c_glass.push(slider_row(
        "Transparency",
        0.0,
        100.0,
        f64::from(model.settings.glass_transparency),
        1.0,
        10.0,
        |v| format!("{}%", v.round() as i32),
        move |v| {
            let iv = v.round() as i32;
            mut_tr(Box::new(move |s| s.glass_transparency = iv), true);
        },
    ));
    let mut_blur = Rc::clone(&cb.on_settings_mutated);
    c_glass.push(slider_row(
        "Blur",
        0.0,
        100.0,
        f64::from(model.settings.glass_blur),
        1.0,
        10.0,
        |v| format!("{}%", v.round() as i32),
        move |v| {
            let iv = v.round() as i32;
            mut_blur(Box::new(move |s| s.glass_blur = iv), true);
        },
    ));
    let mut_border = Rc::clone(&cb.on_settings_mutated);
    c_glass.push(slider_row(
        "Border",
        0.0,
        100.0,
        f64::from(model.settings.glass_border),
        1.0,
        10.0,
        |v| format!("{}%", v.round() as i32),
        move |v| {
            let iv = v.round() as i32;
            mut_border(Box::new(move |s| s.glass_border = iv), true);
        },
    ));
    let mut_shadow = Rc::clone(&cb.on_settings_mutated);
    c_glass.push(slider_row(
        "Shadow",
        0.0,
        100.0,
        f64::from(model.settings.glass_shadow),
        1.0,
        10.0,
        |v| format!("{}%", v.round() as i32),
        move |v| {
            let iv = v.round() as i32;
            mut_shadow(Box::new(move |s| s.glass_shadow = iv), true);
        },
    ));
    let mut_corner = Rc::clone(&cb.on_settings_mutated);
    let corner_val = model.settings.corner_radius.clamp(
        GlassAppearance::MIN_CORNER_RADIUS,
        GlassAppearance::MAX_CORNER_RADIUS,
    );
    c_glass.push(slider_row(
        "Corner radius",
        f64::from(GlassAppearance::MIN_CORNER_RADIUS),
        f64::from(GlassAppearance::MAX_CORNER_RADIUS),
        f64::from(corner_val),
        1.0,
        4.0,
        |v| format!("{}", v.round() as i32),
        move |v| {
            let iv = v.round() as i32;
            mut_corner(Box::new(move |s| s.corner_radius = iv), true);
        },
    ));
    c_glass.push_child(
        StackChild::fixed(Box::new(Label::hint(
            "Changes show here at once and apply to the folder popup the next time it opens. If Windows has transparency effects off, or high contrast is on, the glass becomes a solid panel.",
        )))
        .with_margin(Edges::new(0.0, 4.0, 0.0, 6.0)),
    );
    let reset_app = Rc::clone(&cb.on_reset_appearance);
    c_glass.push(left_aligned(Box::new(
        Button::glass("Reset glass settings").with_on_click(move || reset_app()),
    )));
    page.push(card(c_glass));

    // Folder popup card
    let mut c_popup = Stack::vertical().with_spacing(6.0);
    c_popup.push_child(
        StackChild::fixed(Box::new(Label::card_title("Folder popup")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 6.0)),
    );
    c_popup.push(Box::new(Label::primary("App icon size")));
    let icon_idx = match model.settings.popup_icon_size {
        PopupIconSize::Small => 0,
        PopupIconSize::Large => 2,
        _ => 1,
    };
    let mut_icon = Rc::clone(&cb.on_settings_mutated);
    let icon_seg = SegmentedControl::new(
        vec!["Small".to_owned(), "Medium".to_owned(), "Large".to_owned()],
        icon_idx,
    )
    .with_on_change(move |idx| {
        let next = match idx {
            0 => PopupIconSize::Small,
            2 => PopupIconSize::Large,
            _ => PopupIconSize::Medium,
        };
        mut_icon(Box::new(move |s| s.popup_icon_size = next), false);
    });
    c_popup.push_child(
        StackChild::fixed(left_aligned(Box::new(icon_seg)))
            .with_margin(Edges::new(0.0, 2.0, 0.0, 8.0)),
    );
    let mut_cols = Rc::clone(&cb.on_settings_mutated);
    c_popup.push(slider_row(
        "Columns",
        3.0,
        6.0,
        f64::from(model.settings.popup_columns.clamp(3, 6)),
        1.0,
        1.0,
        |v| format!("{}", v.round() as i32),
        move |v| {
            let iv = v.round() as i32;
            mut_cols(Box::new(move |s| s.popup_columns = iv), false);
        },
    ));
    let mut_rows = Rc::clone(&cb.on_settings_mutated);
    c_popup.push(slider_row(
        "Rows",
        2.0,
        5.0,
        f64::from(model.settings.popup_rows.clamp(2, 5)),
        1.0,
        1.0,
        |v| format!("{}", v.round() as i32),
        move |v| {
            let iv = v.round() as i32;
            mut_rows(Box::new(move |s| s.popup_rows = iv), false);
        },
    ));
    page.push(card(c_popup));

    Box::new(page)
}

fn build_layout_page(model: &SettingsModel, cb: &BuildCallbacks) -> Box<dyn Widget> {
    let mut page = Stack::vertical().with_spacing(14.0);

    // Connected displays
    let mut c_mon = Stack::vertical();
    c_mon.push_child(
        StackChild::fixed(Box::new(Label::card_title("Connected displays")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 8.0)),
    );
    c_mon.push_child(
        StackChild::fixed(Box::new(Label::body(
            "Each folder stays on its own display. If a display is unplugged, its folders move to the main display for now and go back when it returns.",
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    if model.monitors.is_empty() {
        c_mon.push(Box::new(Label::hint("No displays detected.")));
    } else {
        for mon in &model.monitors {
            let mut row = Stack::horizontal().with_cross_align(Align::Center);
            row.push_child(
                StackChild::fixed(Box::new(LineIconWidget::new(icons::LAYOUT, 20.0)))
                    .with_margin(Edges::new(0.0, 0.0, 12.0, 0.0)),
            );
            let mut info = Stack::vertical().with_spacing(2.0);
            info.push(Box::new(Label::primary(&mon.name).with_semi_bold(true)));
            info.push(Box::new(Label::hint(format!(
                "Work area: {}, {}, {}×{}",
                mon.work_area.left, mon.work_area.top, mon.work_area.width, mon.work_area.height
            ))));
            row.push_flex(Box::new(info), 1.0);
            let item = Border::new(Box::new(row))
                .with_style(BorderStyle::Row)
                .with_corner_radius(12.0)
                .with_padding(Edges::xy(14.0, 10.0));
            c_mon.push_child(
                StackChild::fixed(Box::new(item)).with_margin(Edges::new(0.0, 0.0, 0.0, 6.0)),
            );
        }
    }
    page.push(card(c_mon));

    // Desktop folders
    let mut c_folders = Stack::vertical();
    let mut hdr = Stack::horizontal().with_cross_align(Align::Center);
    hdr.push_flex(Box::new(Label::card_title("Desktop folders")), 1.0);
    let ev_new = Rc::clone(&cb.on_event);
    hdr.push(Box::new(
        Button::accent("New folder").with_on_click(move || ev_new(SettingsEvent::NewFolder)),
    ));
    c_folders
        .push_child(StackChild::fixed(Box::new(hdr)).with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)));
    if model.folders.is_empty() {
        c_folders.push(Box::new(Label::hint("No desktop folders yet.")));
    } else {
        for folder in &model.folders {
            let mut row = Stack::horizontal()
                .with_spacing(10.0)
                .with_cross_align(Align::Center);
            row.push(Box::new(Label::primary(&folder.name).with_semi_bold(true)));
            row.push(Box::new(Label::hint(format!(
                "{} items",
                folder.items.len()
            ))));
            row.push_flex(Box::new(Spacer::new(0.0, 0.0)), 1.0);
            let item = Border::new(Box::new(row))
                .with_style(BorderStyle::Row)
                .with_corner_radius(12.0)
                .with_padding(Edges::xy(14.0, 10.0));
            c_folders.push_child(
                StackChild::fixed(Box::new(item)).with_margin(Edges::new(0.0, 0.0, 0.0, 6.0)),
            );
        }
    }
    page.push(card(c_folders));

    Box::new(page)
}

fn build_animation_page(model: &SettingsModel, cb: &BuildCallbacks) -> Box<dyn Widget> {
    let mut page = Stack::vertical().with_spacing(14.0);
    let anim = &model.settings.animation;
    let categories_enabled = Rc::new(Cell::new(anim.global_enabled));

    // Animation controls card
    let mut c1 = Stack::vertical();
    c1.push_child(
        StackChild::fixed(Box::new(Label::card_title("Animation controls")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    let mut_global = Rc::clone(&cb.on_settings_mutated);
    let cat_cell = Rc::clone(&categories_enabled);
    c1.push(Box::new(
        ToggleSwitch::new("Use animations", anim.global_enabled).with_on_change(move |v| {
            cat_cell.set(v);
            mut_global(Box::new(move |s| s.animation.global_enabled = v), false);
        }),
    ));
    c1.push(Box::new(Divider::new()));
    let mut_fw = Rc::clone(&cb.on_settings_mutated);
    c1.push(Box::new(
        ToggleSwitch::new(
            "Follow the Windows \"Animation effects\" setting",
            anim.follow_windows,
        )
        .with_on_change(move |v| {
            mut_fw(Box::new(move |s| s.animation.follow_windows = v), false);
        }),
    ));
    c1.push(Box::new(Divider::new()));
    let mut_spd = Rc::clone(&cb.on_settings_mutated);
    c1.push_child(
        StackChild::fixed(slider_row(
            "Speed",
            0.5,
            2.0,
            anim.speed_multiplier.clamp(0.5, 2.0),
            0.25,
            0.25,
            |v| format!("{v:.1}x"),
            move |v| {
                let speed = (v * 100.0).round() / 100.0;
                mut_spd(
                    Box::new(move |s| s.animation.speed_multiplier = speed),
                    false,
                );
            },
        ))
        .with_margin(Edges::new(0.0, 4.0, 0.0, 0.0)),
    );
    page.push(card(c1));

    // What animates card
    let mut c2 = Stack::vertical();
    c2.push_child(
        StackChild::fixed(Box::new(Label::card_title("What animates")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );

    let rows: [(&str, bool, AnimSetter); 8] = [
        (
            "Folder popup opening and closing",
            anim.folder_open_close,
            |a, v| a.folder_open_close = v,
        ),
        ("Desktop folder hover glow", anim.tile_hover, |a, v| {
            a.tile_hover = v
        }),
        ("Press feedback on items", anim.item_press, |a, v| {
            a.item_press = v
        }),
        (
            "Sliding between popup pages",
            anim.page_transition,
            |a, v| a.page_transition = v,
        ),
        (
            "Popup growing and shrinking",
            anim.window_transition,
            |a, v| a.window_transition = v,
        ),
        ("Dragging folders and icons", anim.drag_ghost, |a, v| {
            a.drag_ghost = v
        }),
        (
            "A soft glint when the popup opens (plays once)",
            anim.shimmer,
            |a, v| a.shimmer = v,
        ),
        (
            "Moving between Settings pages",
            anim.settings_nav,
            |a, v| a.settings_nav = v,
        ),
    ];

    for (idx, (label, checked, setter)) in rows.into_iter().enumerate() {
        if idx > 0 {
            c2.push(Box::new(Divider::new()));
        }
        let mut_cat = Rc::clone(&cb.on_settings_mutated);
        c2.push(Box::new(
            ToggleSwitch::new(label, checked)
                .with_enabled_cell(Rc::clone(&categories_enabled))
                .with_on_change(move |v| {
                    mut_cat(Box::new(move |s| setter(&mut s.animation, v)), false);
                }),
        ));
    }

    let reset_anim = Rc::clone(&cb.on_reset_animations);
    c2.push_child(
        StackChild::fixed(left_aligned(Box::new(
            Button::glass("Reset animation settings").with_on_click(move || reset_anim()),
        )))
        .with_margin(Edges::new(0.0, 14.0, 0.0, 0.0)),
    );
    page.push(card(c2));

    Box::new(page)
}

fn build_recovery_page(model: &SettingsModel, cb: &BuildCallbacks) -> Box<dyn Widget> {
    let mut page = Stack::vertical().with_spacing(14.0);

    // Explorer recovery card
    let mut c1 = Stack::vertical();
    c1.push_child(
        StackChild::fixed(Box::new(Label::card_title("Explorer recovery")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 8.0)),
    );
    c1.push_child(
        StackChild::fixed(Box::new(Label::body(
            "GlassFolders watches Explorer for crashes, restarts and wake-ups, and puts the desktop folders back by itself.",
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 14.0)),
    );

    let info = Grid::new(
        vec![
            TrackSize::Fixed(30.0),
            TrackSize::Fixed(30.0),
            TrackSize::Fixed(30.0),
        ],
        vec![TrackSize::Fixed(130.0), TrackSize::Star(1.0)],
    )
    .child(
        GridChild::new(Box::new(Label::hint("State").with_font_size(13.5)), 0, 0)
            .with_align(Align::Start, Align::Center),
    )
    .child(
        GridChild::new(Box::new(StatusBadge::new(model.recovery_state)), 0, 1)
            .with_align(Align::Start, Align::Center),
    )
    .child(
        GridChild::new(
            Box::new(Label::hint("Last event").with_font_size(13.5)),
            1,
            0,
        )
        .with_align(Align::Start, Align::Center),
    )
    .child(
        GridChild::new(
            Box::new(Label::body(&model.recovery_last_event).with_font_size(13.5)),
            1,
            1,
        )
        .with_align(Align::Start, Align::Center),
    )
    .child(
        GridChild::new(
            Box::new(Label::hint("Reattach count").with_font_size(13.5)),
            2,
            0,
        )
        .with_align(Align::Start, Align::Center),
    )
    .child(
        GridChild::new(
            Box::new(Label::body(model.reattach_count.to_string()).with_font_size(13.5)),
            2,
            1,
        )
        .with_align(Align::Start, Align::Center),
    );
    c1.push_child(StackChild::fixed(Box::new(info)).with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)));

    let ev_rec = Rc::clone(&cb.on_event);
    c1.push(left_aligned(Box::new(
        Button::glass("Recover now").with_on_click(move || ev_rec(SettingsEvent::RecoverNow)),
    )));
    page.push(card(c1));

    // Diagnostics card
    let mut c2 = Stack::vertical();
    c2.push_child(
        StackChild::fixed(Box::new(Label::card_title("Diagnostics")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 8.0)),
    );
    c2.push_child(
        StackChild::fixed(Box::new(Label::body(
            "Logs roll over at 1 MB, and the five newest are kept in your local app data. A lower level writes more.",
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    c2.push_child(
        StackChild::fixed(Box::new(Label::primary("Log level")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 8.0)),
    );

    let log_idx = match LogLevelSetting::normalize(Some(&model.settings.log_level)) {
        LogLevelSetting::ERROR => 0,
        LogLevelSetting::WARNING => 1,
        LogLevelSetting::DEBUG => 3,
        _ => 2,
    };
    let mut_log = Rc::clone(&cb.on_settings_mutated);
    let log_seg = SegmentedControl::new(
        vec![
            "Errors".to_owned(),
            "Warnings".to_owned(),
            "Info".to_owned(),
            "Debug".to_owned(),
        ],
        log_idx,
    )
    .with_on_change(move |idx| {
        let lvl = match idx {
            0 => LogLevelSetting::ERROR,
            1 => LogLevelSetting::WARNING,
            3 => LogLevelSetting::DEBUG,
            _ => LogLevelSetting::INFO,
        };
        mut_log(Box::new(move |s| s.log_level = lvl.to_owned()), false);
    });
    c2.push_child(
        StackChild::fixed(left_aligned(Box::new(log_seg)))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 14.0)),
    );

    let ev_logs = Rc::clone(&cb.on_event);
    c2.push(left_aligned(Box::new(
        Button::glass("Open logs folder").with_on_click(move || ev_logs(SettingsEvent::OpenLogs)),
    )));
    page.push(card(c2));

    Box::new(page)
}

fn build_backup_page(cb: &BuildCallbacks) -> Box<dyn Widget> {
    let mut page = Stack::vertical().with_spacing(14.0);

    let mut c1 = Stack::vertical();
    c1.push_child(
        StackChild::fixed(Box::new(Label::card_title("Export a backup")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 8.0)),
    );
    c1.push_child(
        StackChild::fixed(Box::new(Label::body(
            "Saves your folders, layout, settings and icon cache in one ZIP that you can move to another PC.",
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    let ev_exp = Rc::clone(&cb.on_event);
    c1.push(left_aligned(Box::new(
        Button::glass("Export backup…").with_on_click(move || ev_exp(SettingsEvent::ExportBackup)),
    )));
    page.push(card(c1));

    let mut c2 = Stack::vertical();
    c2.push_child(
        StackChild::fixed(Box::new(Label::card_title("Restore a backup")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 8.0)),
    );
    c2.push_child(
        StackChild::fixed(Box::new(Label::body(
            "Choose a backup ZIP, then replace your setup or merge its folders into it. A safety backup of your current setup is made first.",
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    let ev_imp = Rc::clone(&cb.on_event);
    c2.push(left_aligned(Box::new(
        Button::glass("Restore from backup…")
            .with_on_click(move || ev_imp(SettingsEvent::ImportBackup)),
    )));
    page.push(card(c2));

    let mut c3 = Stack::vertical();
    c3.push_child(
        StackChild::fixed(Box::new(Label::card_title("Start over")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 8.0)),
    );
    c3.push_child(
        StackChild::fixed(Box::new(Label::body(
            "Puts folders and settings back to the defaults. Your files and applications are never deleted.",
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    let ev_rst = Rc::clone(&cb.on_event);
    c3.push(left_aligned(Box::new(
        Button::danger("Reset to defaults…")
            .with_on_click(move || ev_rst(SettingsEvent::ResetDefaults)),
    )));
    page.push(card(c3));

    Box::new(page)
}

fn build_about_page(model: &SettingsModel, cb: &BuildCallbacks) -> Box<dyn Widget> {
    let mut c = Stack::vertical();
    c.push_child(
        StackChild::fixed(left_aligned(Box::new(AppIconWidget::new(64.0))))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );
    c.push(Box::new(
        Label::card_title("GlassFolders")
            .with_font_size(22.0)
            .with_semi_bold(true),
    ));
    c.push_child(
        StackChild::fixed(Box::new(
            Label::new(format!("Version {}", model.version), LabelKind::Body).with_font_size(13.0),
        ))
        .with_margin(Edges::new(0.0, 2.0, 0.0, 12.0)),
    );
    let ev_upd = Rc::clone(&cb.on_event);
    c.push_child(
        StackChild::fixed(left_aligned(Box::new(
            Button::glass("Check for updates")
                .with_on_click(move || ev_upd(SettingsEvent::CheckUpdates)),
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 14.0)),
    );
    c.push_child(
        StackChild::fixed(Box::new(Label::body(
            "Phone-style app folders on your real Windows 11 desktop, with a Liquid Glass popup.",
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 16.0)),
    );

    let mut pub_row = Stack::horizontal().with_cross_align(Align::Center);
    pub_row.push_child(
        StackChild::fixed(Box::new(LineIconWidget::new(icons::GLOBE, 24.0)))
            .with_margin(Edges::new(0.0, 0.0, 14.0, 0.0)),
    );
    let mut pub_text = Stack::vertical().with_spacing(2.0);
    pub_text.push(Box::new(
        Label::primary("Developed by Rie-Sources")
            .with_font_size(13.0)
            .with_semi_bold(true),
    ));
    let ev_url = Rc::clone(&cb.on_event);
    pub_text.push(left_aligned(Box::new(
        Hyperlink::new("https://rie-sources.com/")
            .with_on_click(move || ev_url(SettingsEvent::OpenUrl("https://rie-sources.com/"))),
    )));
    pub_row.push_flex(Box::new(pub_text), 1.0);
    let pub_card = Border::new(Box::new(pub_row))
        .with_style(BorderStyle::RowCard)
        .with_border_width(1.0)
        .with_corner_radius(14.0)
        .with_padding(Edges::xy(16.0, 12.0));
    c.push_child(
        StackChild::fixed(Box::new(pub_card)).with_margin(Edges::new(0.0, 0.0, 0.0, 18.0)),
    );

    c.push_child(
        StackChild::fixed(Box::new(Label::hint(
            "Native Rust with Direct2D and DirectWrite. The glass is a one-time snapshot of the screen behind each window, blurred and tinted. Per-monitor DPI aware.",
        )))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 4.0)),
    );
    c.push_child(
        StackChild::fixed(Box::new(Label::hint("Made for Windows 11.")))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 16.0)),
    );
    c.push(Box::new(Label::hint(
        "Copyright © 2026 Rie-Sources (https://rie-sources.com/). Released under the MIT License.",
    )));

    card(c)
}

fn build_settings_root(
    model: &SettingsModel,
    slide_offset: Rc<Cell<f32>>,
    cb: &BuildCallbacks,
) -> Box<dyn Widget> {
    // Sidebar
    let mut brand_row = Stack::horizontal().with_cross_align(Align::Center);
    brand_row.push_child(
        StackChild::fixed(Box::new(AppIconWidget::new(34.0)))
            .with_margin(Edges::new(6.0, 0.0, 10.0, 0.0)),
    );
    let mut brand_text = Stack::vertical().with_spacing(2.0);
    brand_text.push(Box::new(
        Label::card_title("GlassFolders")
            .with_font_size(18.0)
            .with_semi_bold(true),
    ));
    brand_text.push(Box::new(
        Label::hint("Desktop Organizer").with_font_size(11.5),
    ));
    brand_row.push_flex(Box::new(brand_text), 1.0);

    let mut nav_list = Stack::vertical().with_spacing(2.0);
    for page in SettingsPage::ALL {
        let on_sel = Rc::clone(&cb.on_select_page);
        let item = NavItem::new(page.icon(), page.nav_label(), model.active_page == page)
            .with_on_select(move || on_sel(page));
        nav_list.push(Box::new(item));
    }

    let mut sidebar_footer = Stack::vertical()
        .with_cross_align(Align::Center)
        .with_spacing(3.0);
    sidebar_footer.push(Box::new(
        Label::hint(format!("v{}", model.version))
            .with_font_size(11.0)
            .with_align(TextAlign::Center),
    ));
    let ev_brand = Rc::clone(&cb.on_event);
    sidebar_footer.push(Box::new(Hyperlink::new("rie-sources.com").with_on_click(
        move || ev_brand(SettingsEvent::OpenUrl("https://rie-sources.com/")),
    )));

    let mut sidebar_inner = Stack::vertical().with_padding(Edges::new(16.0, 24.0, 16.0, 20.0));
    sidebar_inner.push_child(
        StackChild::fixed(Box::new(brand_row)).with_margin(Edges::new(0.0, 0.0, 0.0, 22.0)),
    );
    sidebar_inner.push_flex(Box::new(nav_list), 1.0);
    sidebar_inner.push(Box::new(sidebar_footer));

    let sidebar = SidebarSurface::new(Box::new(sidebar_inner));

    // Content column
    let mut header = Stack::horizontal().with_cross_align(Align::Center);
    header.push_flex(
        Box::new(
            Label::card_title(model.active_page.page_title())
                .with_font_size(24.0)
                .with_semi_bold(true),
        ),
        1.0,
    );
    let ev_close = Rc::clone(&cb.on_event);
    header.push(Box::new(
        Button::icon(icons::CLOSE)
            .with_tooltip("Close")
            .with_on_click(move || ev_close(SettingsEvent::Closed)),
    ));

    let page_widget = match model.active_page {
        SettingsPage::General => build_general_page(model, cb),
        SettingsPage::Appearance => build_appearance_page(model, cb),
        SettingsPage::Layout => build_layout_page(model, cb),
        SettingsPage::Animation => build_animation_page(model, cb),
        SettingsPage::Recovery => build_recovery_page(model, cb),
        SettingsPage::Backup => build_backup_page(cb),
        SettingsPage::About => build_about_page(model, cb),
    };
    let page_padded = Stack::vertical()
        .with_padding(Edges::new(0.0, 0.0, 12.0, 4.0))
        .child(Box::new(PageSlideWrapper::new(page_widget, slide_offset)));
    let scroll = ScrollView::new(Box::new(page_padded));

    let mut content = Stack::vertical().with_padding(Edges::new(30.0, 24.0, 24.0, 24.0));
    content.push_child(
        StackChild::fixed(Box::new(header)).with_margin(Edges::new(0.0, 0.0, 0.0, 16.0)),
    );
    content.push_flex(Box::new(scroll), 1.0);

    let root = Grid::new(
        vec![TrackSize::Star(1.0)],
        vec![TrackSize::Fixed(SIDEBAR_WIDTH), TrackSize::Star(1.0)],
    )
    .child(GridChild::new(Box::new(sidebar), 0, 0).with_align(Align::Stretch, Align::Stretch))
    .child(GridChild::new(Box::new(content), 0, 1).with_align(Align::Stretch, Align::Stretch));

    Box::new(root)
}

// ---------------------------------------------------------------------------
// SettingsWindow
// ---------------------------------------------------------------------------

struct LiveState {
    model: SettingsModel,
    dirty: bool,
    pending_page_switch: Option<SettingsPage>,
    pending_rebuild: bool,
    nav_anim_start: Option<(Instant, u32)>,
}

/// Live non-modal Settings window (`SettingsWindow.xaml.cs`).
pub struct SettingsWindow {
    window: GlassWindow,
    state: Rc<RefCell<LiveState>>,
    slide_offset: Rc<Cell<f32>>,
    events: Arc<Mutex<Vec<SettingsEvent>>>,
    notify_hwnd: HWND,
    notify_msg: u32,
}

impl SettingsWindow {
    /// Opens a new `SettingsWindow` centred on the current monitor.
    pub fn open(
        initial: SettingsModel,
        appearance: &AppearanceService,
        notify_hwnd: HWND,
        notify_msg: u32,
    ) -> Result<Self> {
        let events: Arc<Mutex<Vec<SettingsEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let slide_offset = Rc::new(Cell::new(0.0f32));
        let state = Rc::new(RefCell::new(LiveState {
            model: initial.clone(),
            dirty: false,
            pending_page_switch: None,
            pending_rebuild: false,
            nav_anim_start: None,
        }));

        let cb = make_callbacks(
            Rc::clone(&state),
            Arc::clone(&events),
            notify_hwnd,
            notify_msg,
        );
        let root = build_settings_root(&initial, Rc::clone(&slide_offset), &cb);

        let close_events = Arc::clone(&events);
        let close_state = Rc::clone(&state);
        let mut opts = GlassWindowOptions::new(
            "GlassFolders Settings",
            SETTINGS_CARD_WIDTH,
            SETTINGS_CARD_HEIGHT,
        );
        opts.tool_window = false;
        opts.drag_bar_height = 68.0;
        opts.on_close = Some(Box::new(move || {
            let pending_save = {
                let mut st = close_state.borrow_mut();
                if st.dirty {
                    st.dirty = false;
                    Some(st.model.settings.clone())
                } else {
                    None
                }
            };
            if let Ok(mut q) = close_events.lock() {
                if let Some(s) = pending_save {
                    q.push(SettingsEvent::SaveSettings(s));
                }
                q.push(SettingsEvent::Closed);
            }
            let _ = gf_win::message_window::post_message(
                notify_hwnd,
                notify_msg,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }));

        let window = GlassWindow::new(opts, appearance, root)?;

        // Forward window timers (300 ms debounced save + 16 ms SettingsNav slide).
        let timer_state = Rc::clone(&state);
        let timer_events = Arc::clone(&events);
        let timer_slide = Rc::clone(&slide_offset);
        let win_hwnd = window.hwnd();
        window.set_on_timer(move |id| match id {
            SAVE_TIMER_ID => {
                gf_win::message_window::kill_timer(win_hwnd, SAVE_TIMER_ID);
                let to_save = {
                    let mut st = timer_state.borrow_mut();
                    if st.dirty {
                        st.dirty = false;
                        Some(st.model.settings.clone())
                    } else {
                        None
                    }
                };
                if let Some(s) = to_save {
                    if let Ok(mut q) = timer_events.lock() {
                        q.push(SettingsEvent::SaveSettings(s));
                    }
                    let _ = gf_win::message_window::post_message(
                        notify_hwnd,
                        notify_msg,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            }
            NAV_ANIM_TIMER_ID => {
                let mut done = true;
                if let Some((start, dur_ms)) = timer_state.borrow().nav_anim_start {
                    let elapsed = start.elapsed().as_secs_f32() * 1000.0;
                    let t = (elapsed / dur_ms.max(1) as f32).clamp(0.0, 1.0);
                    let eased = Ease::CubicOut.sample(f64::from(t)) as f32;
                    timer_slide.set(NAV_SLIDE_START_DIPS * (1.0 - eased));
                    done = t >= 1.0;
                }
                if done {
                    timer_slide.set(0.0);
                    timer_state.borrow_mut().nav_anim_start = None;
                    gf_win::message_window::kill_timer(win_hwnd, NAV_ANIM_TIMER_ID);
                }
                let _ = gf_win::message_window::post_message(
                    notify_hwnd,
                    notify_msg,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
            _ => {}
        });

        window.bring_to_front();
        Ok(Self {
            window,
            state,
            slide_offset,
            events,
            notify_hwnd,
            notify_msg,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub fn bring_to_front(&self) {
        self.window.bring_to_front();
    }

    pub fn apply_appearance(&self, glass: GlassAppearance, is_light: bool, glass_allowed: bool) {
        self.window.apply_appearance(glass, is_light, glass_allowed);
    }

    /// Switches to `page` immediately and rebuilds the active page tree.
    pub fn show_page(&self, page: SettingsPage, anim_service: &AnimationService) {
        {
            let mut st = self.state.borrow_mut();
            st.model.active_page = page;
            st.pending_page_switch = None;
            st.pending_rebuild = false;
            let dur = anim_service
                .duration_ms(f64::from(NAV_ANIM_BASE_MS), AnimationCategory::SettingsNav)
                .round() as u32;
            if dur > 0 {
                self.slide_offset.set(NAV_SLIDE_START_DIPS);
                st.nav_anim_start = Some((Instant::now(), dur));
                self.window.set_timer(NAV_ANIM_TIMER_ID, FRAME_TIMER_MS);
            } else {
                self.slide_offset.set(0.0);
                st.nav_anim_start = None;
                self.window.kill_timer(NAV_ANIM_TIMER_ID);
            }
        }
        self.rebuild_tree();
    }

    /// Updates live model data (monitors, folders, recovery status, settings)
    /// and refreshes the visible page.
    pub fn sync_model(&self, update: impl FnOnce(&mut SettingsModel)) {
        update(&mut self.state.borrow_mut().model);
        self.rebuild_tree();
    }

    /// Updates live data that only `page` shows. The page is rebuilt when
    /// `update` says something changed and the page is on screen.
    fn update_page(&self, page: SettingsPage, update: impl FnOnce(&mut SettingsModel) -> bool) {
        let visible = {
            let mut state = self.state.borrow_mut();
            update(&mut state.model) && state.model.active_page == page
        };
        if visible {
            self.rebuild_tree();
        }
    }

    pub fn show_folders(&self, folders: &[FolderDef]) {
        self.update_page(SettingsPage::Layout, |model| {
            let changed = model.folders != folders;
            if changed {
                model.folders = folders.to_vec();
            }
            changed
        });
    }

    pub fn show_monitors(&self, monitors: &[MonitorDescriptor]) {
        self.update_page(SettingsPage::Layout, |model| {
            let changed = model.monitors != monitors;
            if changed {
                model.monitors = monitors.to_vec();
            }
            changed
        });
    }

    pub fn show_recovery(&self, state: RecoveryState, last_event: String, reattach_count: u32) {
        self.update_page(SettingsPage::Recovery, |model| {
            let changed = model.recovery_state != state
                || model.recovery_last_event != last_event
                || model.reattach_count != reattach_count;
            model.recovery_state = state;
            model.recovery_last_event = last_event;
            model.reattach_count = reattach_count;
            changed
        });
    }

    /// Drains queued [`SettingsEvent`] items and processes any deferred page
    /// switches, timer arms, or tree rebuilds requested by widget callbacks.
    pub fn drain_events(&self, anim_service: &AnimationService) -> Vec<SettingsEvent> {
        let (switch_page, rebuild, needs_save_timer, anim_active) = {
            let mut st = self.state.borrow_mut();
            let switch = st.pending_page_switch.take();
            let reb = st.pending_rebuild;
            st.pending_rebuild = false;
            (switch, reb, st.dirty, st.nav_anim_start.is_some())
        };

        if let Some(page) = switch_page {
            self.show_page(page, anim_service);
        } else if rebuild {
            self.rebuild_tree();
        }
        if anim_active {
            self.window.invalidate();
        }
        if needs_save_timer {
            self.window.set_timer(SAVE_TIMER_ID, SAVE_DELAY_MS);
        }

        self.events
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    /// Flushes any unsaved debounced settings immediately (used before closing).
    pub fn flush_pending_save(&self) -> Option<AppSettings> {
        self.window.kill_timer(SAVE_TIMER_ID);
        let mut st = self.state.borrow_mut();
        if st.dirty {
            st.dirty = false;
            Some(st.model.settings.clone())
        } else {
            None
        }
    }

    fn rebuild_tree(&self) {
        let model = self.state.borrow().model.clone();
        let cb = make_callbacks(
            Rc::clone(&self.state),
            Arc::clone(&self.events),
            self.notify_hwnd,
            self.notify_msg,
        );
        let root = build_settings_root(&model, Rc::clone(&self.slide_offset), &cb);
        self.window.replace_root(root);
    }

    /// Renders any [`SettingsPage`] off-screen at `dpi` for `--render-samples`
    /// and headless tests without showing any window.
    #[allow(clippy::too_many_arguments, dead_code)]
    pub fn render_offscreen(
        page: SettingsPage,
        model: &SettingsModel,
        dpi: u32,
        glass: &GlassAppearance,
        is_light: bool,
        backdrop: Option<BackdropSnapshot>,
        card_screen_rect: RectInt,
    ) -> Result<(u32, u32, Vec<u8>)> {
        let mut m = model.clone();
        m.active_page = page;
        let noop_cb = BuildCallbacks {
            on_select_page: Rc::new(|_| {}),
            on_settings_mutated: Rc::new(|_, _| {}),
            on_toggle_startup: Rc::new(|_| {}),
            on_reset_appearance: Rc::new(|| {}),
            on_reset_animations: Rc::new(|| {}),
            on_event: Rc::new(|_| {}),
        };
        let root = build_settings_root(&m, Rc::new(Cell::new(0.0)), &noop_cb);
        GlassWindow::render_offscreen(
            SETTINGS_CARD_WIDTH,
            SETTINGS_CARD_HEIGHT,
            dpi,
            glass,
            is_light,
            true,
            backdrop,
            card_screen_rect,
            root,
        )
    }
}

fn make_callbacks(
    state: Rc<RefCell<LiveState>>,
    events: Arc<Mutex<Vec<SettingsEvent>>>,
    notify_hwnd: HWND,
    notify_msg: u32,
) -> BuildCallbacks {
    let ping = move || {
        let _ = gf_win::message_window::post_message(
            notify_hwnd,
            notify_msg,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(0),
        );
    };

    let st_nav = Rc::clone(&state);
    let on_select_page: Rc<dyn Fn(SettingsPage)> = Rc::new(move |page| {
        let mut st = st_nav.borrow_mut();
        if st.model.active_page != page {
            st.pending_page_switch = Some(page);
            ping();
        }
    });

    let st_mut = Rc::clone(&state);
    let ev_mut = Arc::clone(&events);
    let on_settings_mutated: SettingsMutatedCallback = Rc::new(move |mutate, live_preview| {
        let snapshot = {
            let mut st = st_mut.borrow_mut();
            mutate(&mut st.model.settings);
            st.dirty = true;
            st.model.settings.clone()
        };
        if live_preview && let Ok(mut q) = ev_mut.lock() {
            q.push(SettingsEvent::LivePreview(snapshot));
        }
        ping();
    });

    let st_start = Rc::clone(&state);
    let ev_start = Arc::clone(&events);
    let on_toggle_startup: Rc<dyn Fn(bool)> = Rc::new(move |enable| {
        {
            let mut st = st_start.borrow_mut();
            st.model.start_with_windows = enable;
            st.model.settings.start_with_windows = enable;
        }
        if let Ok(mut q) = ev_start.lock() {
            q.push(SettingsEvent::ToggleStartup(enable));
        }
        ping();
    });

    let st_ra = Rc::clone(&state);
    let ev_ra = Arc::clone(&events);
    let on_reset_appearance: Rc<dyn Fn()> = Rc::new(move || {
        let snapshot = {
            let mut st = st_ra.borrow_mut();
            st.model.settings.glass_transparency = GlassAppearance::DEFAULT_TRANSPARENCY;
            st.model.settings.glass_blur = GlassAppearance::DEFAULT_BLUR;
            st.model.settings.glass_border = GlassAppearance::DEFAULT_BORDER;
            st.model.settings.glass_shadow = GlassAppearance::DEFAULT_SHADOW;
            st.model.settings.corner_radius = GlassAppearance::DEFAULT_CORNER_RADIUS;
            st.dirty = true;
            st.pending_rebuild = true;
            st.model.settings.clone()
        };
        if let Ok(mut q) = ev_ra.lock() {
            q.push(SettingsEvent::LivePreview(snapshot));
        }
        ping();
    });

    let st_ranim = Rc::clone(&state);
    let on_reset_animations: Rc<dyn Fn()> = Rc::new(move || {
        let mut st = st_ranim.borrow_mut();
        st.model.settings.animation = AnimationSettings::default();
        st.dirty = true;
        st.pending_rebuild = true;
        ping();
    });

    let ev_plain = Arc::clone(&events);
    let on_event: Rc<dyn Fn(SettingsEvent)> = Rc::new(move |ev| {
        if let Ok(mut q) = ev_plain.lock() {
            q.push(ev);
        }
        ping();
    });

    BuildCallbacks {
        on_select_page,
        on_settings_mutated,
        on_toggle_startup,
        on_reset_appearance,
        on_reset_animations,
        on_event,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gf_core::config::ConfigurationManager;

    fn sample_model() -> SettingsModel {
        let mut m = SettingsModel::new(AppSettings::default(), "1.4.0");
        m.monitors = vec![MonitorDescriptor {
            key: "DISPLAY1".to_owned(),
            name: "Primary Display (1920×1080)".to_owned(),
            bounds: RectInt::new(0, 0, 1920, 1080),
            work_area: RectInt::new(0, 0, 1920, 1040),
            is_primary: true,
            dpi_scale: 1.0,
        }];
        m.folders = ConfigurationManager::create_default_folders().folders;
        m.recovery_state = RecoveryState::Healthy;
        m.recovery_last_event = "Initialized (12:00:00)".to_owned();
        m.reattach_count = 2;
        m
    }

    #[test]
    fn page_names_and_aliases_match_csharp() {
        assert_eq!(
            SettingsPage::from_name("Animations"),
            SettingsPage::Animation
        );
        assert_eq!(
            SettingsPage::from_name("Animation"),
            SettingsPage::Animation
        );
        assert_eq!(
            SettingsPage::from_name("Layout").page_title(),
            "Desktop layout"
        );
        assert_eq!(
            SettingsPage::from_name("Backup").page_title(),
            "Backup and restore"
        );
        assert_eq!(SettingsPage::from_name("unknown"), SettingsPage::General);
    }

    #[test]
    fn all_seven_pages_render_offscreen_in_dark_and_light_themes() {
        let model = sample_model();
        let glass = GlassAppearance::default();
        for page in SettingsPage::ALL {
            for is_light in [false, true] {
                let (w, h, pixels) = SettingsWindow::render_offscreen(
                    page,
                    &model,
                    96,
                    &glass,
                    is_light,
                    None,
                    RectInt::new(0, 0, 820, 580),
                )
                .unwrap();
                assert_eq!((w, h), (900, 660));
                assert!(
                    pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255),
                    "page {:?} (light={is_light}) produced blank render",
                    page
                );
            }
        }
    }
}
