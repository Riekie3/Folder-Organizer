//! Folder editor dialog porting `src/GlassFolders.App/UI/FolderEditorDialog.xaml(.cs)`.
//!
//! Creates a new desktop folder or edits an existing folder's name, glyph,
//! colour preset, style (`Solid` / `Glass`), size (`Small` / `Medium` / `Large`),
//! and optional custom picture, with a live right-hand preview rendered using
//! the exact [`FolderIconView`] art drawn on the desktop.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gf_core::layout::{FolderTileMetrics, RectInt};
use gf_core::model::{FolderDef, FolderPalette, FolderSize, FolderStyle, GlassAppearance};
use gf_ui::appearance::AppearanceService;
use gf_ui::controls::{Button, Label, SegmentedControl, TextBox};
use gf_ui::geometry::{PathData, folder_glyphs, icons};
use gf_ui::glass::snapshot::BackdropSnapshot;
use gf_ui::glass::window::{GlassWindow, GlassWindowOptions};
use gf_ui::graphics::{Brush, Color, GradientStop, Rect, Transform2D};
use gf_ui::text::{TextAlign, TextStyle};
use gf_ui::widget::{
    Align, Border, Constraints, Edges, Event, EventCtx, EventResponse, Grid, GridChild, PaintCtx,
    Size, Spacer, Stack, StackChild, TrackSize, Widget, WidgetId,
};
use gf_ui::window::{CursorKind, MouseButton};
use gf_win::shell::dialogs::{choose_folder_picture_options, pick_open_paths};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LEFT, VK_RIGHT};
use windows::core::Result;

use crate::folder_picture;
use crate::tile::FolderIconView;

const CARD_WIDTH: f32 = 560.0;
const CARD_MAX_HEIGHT: f32 = 640.0;
const BUTTON_MIN_WIDTH: f32 = 92.0;
const NAME_MAX_CHARS: usize = 40;

const EDITOR_GLYPHS: &[&str] = &[
    "Briefcase",
    "Gamepad",
    "Play",
    "Gear",
    "Code",
    "Palette",
    "Document",
    "Folder",
];

// ---------------------------------------------------------------------------
// GlyphPicker (8 circular 32×32 glyph buttons, 6 DIP spacing)
// ---------------------------------------------------------------------------

struct GlyphPicker {
    id: WidgetId,
    preview: Rc<RefCell<FolderDef>>,
    has_picture: Rc<Cell<bool>>,
    parsed: Vec<(&'static str, PathData)>,
    rects: Vec<Rect>,
    hovered_idx: Option<usize>,
    bounds: Rect,
}

impl GlyphPicker {
    const ITEM_SIZE: f32 = 32.0;
    const GAP: f32 = 6.0;
    const ICON_SIZE: f32 = 18.0;

    fn new(preview: Rc<RefCell<FolderDef>>, has_picture: Rc<Cell<bool>>) -> Self {
        let parsed = EDITOR_GLYPHS
            .iter()
            .filter_map(|&name| {
                let src = folder_glyphs::by_name(name)?;
                Some((name, PathData::parse(src).ok()?))
            })
            .collect();
        Self {
            id: WidgetId::next(),
            preview,
            has_picture,
            parsed,
            rects: Vec::new(),
            hovered_idx: None,
            bounds: Rect::default(),
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let state = self.preview.borrow();
        if state
            .custom_icon_path
            .as_deref()
            .is_some_and(|p| !p.is_empty())
        {
            return None;
        }
        self.parsed
            .iter()
            .position(|(name, _)| name.eq_ignore_ascii_case(&state.glyph))
    }

    fn select_index(&self, idx: usize) {
        if let Some((name, _)) = self.parsed.get(idx) {
            let mut state = self.preview.borrow_mut();
            state.glyph = (*name).to_owned();
            state.custom_icon_path = None;
            self.has_picture.set(false);
        }
    }

    fn index_at(&self, x: f32, y: f32) -> Option<usize> {
        self.rects.iter().position(|r| r.contains(x, y))
    }

    fn compute_layout(&self, max_w: f32) -> (f32, f32) {
        let step = Self::ITEM_SIZE + Self::GAP;
        let per_row = ((max_w + Self::GAP) / step).floor().max(1.0) as usize;
        let rows = self.parsed.len().div_ceil(per_row).max(1);
        let cols = self.parsed.len().min(per_row);
        let w = cols as f32 * Self::ITEM_SIZE + cols.saturating_sub(1) as f32 * Self::GAP;
        let h = rows as f32 * Self::ITEM_SIZE + rows.saturating_sub(1) as f32 * Self::GAP;
        (w, h)
    }
}

impl Widget for GlyphPicker {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn focusable(&self) -> bool {
        true
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let max_w = if constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            340.0
        };
        let (w, h) = self.compute_layout(max_w);
        constraints.constrain(Size::new(w, h))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        self.rects.clear();
        let step = Self::ITEM_SIZE + Self::GAP;
        let per_row = ((bounds.width() + Self::GAP) / step).floor().max(1.0) as usize;
        for idx in 0..self.parsed.len() {
            let col = idx % per_row;
            let row = idx / per_row;
            let x = bounds.left + col as f32 * step;
            let y = bounds.top + row as f32 * step;
            self.rects
                .push(Rect::from_xywh(x, y, Self::ITEM_SIZE, Self::ITEM_SIZE));
        }
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn cursor(&self, x: f32, y: f32) -> CursorKind {
        if self.index_at(x, y).is_some() {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        }
    }

    fn tooltip(&self, x: f32, y: f32) -> Option<&str> {
        self.index_at(x, y)
            .and_then(|i| self.parsed.get(i))
            .map(|(name, _)| *name)
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let selected = self.selected_index();
        let focused = ctx.is_focused(self.id);
        let t = ctx.theme;
        let scale = Self::ICON_SIZE / 64.0;

        for (idx, (rect, (_, path))) in self.rects.iter().zip(self.parsed.iter()).enumerate() {
            let is_sel = selected == Some(idx);
            let is_hov = self.hovered_idx == Some(idx);
            let bg = if is_sel {
                t.chrome_control
            } else if is_hov {
                t.chrome_control_hover
            } else {
                Color::TRANSPARENT
            };
            if bg.a > 0.0 {
                ctx.canvas.fill_rounded_rect(*rect, 16.0, bg);
            }
            if is_sel || (focused && idx == selected.unwrap_or(0)) {
                let border = if focused && idx == selected.unwrap_or(0) {
                    t.chrome_focus
                } else {
                    t.chrome_control_border
                };
                let r = Rect::new(
                    rect.left + 0.5,
                    rect.top + 0.5,
                    rect.right - 0.5,
                    rect.bottom - 0.5,
                );
                ctx.canvas.draw_rounded_rect(r, 16.0, border, 1.0);
            }

            let ix = rect.left + (rect.width() - Self::ICON_SIZE) * 0.5;
            let iy = rect.top + (rect.height() - Self::ICON_SIZE) * 0.5;
            let xf = Transform2D::scale(scale, scale).then(Transform2D::translate(ix, iy));
            ctx.canvas.with_transform(xf, |c| {
                c.fill_path(path, &Brush::Solid(t.chrome_text));
            });
        }
    }

    fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        match *event {
            Event::MouseMove { x, y } => {
                let next = self.index_at(x, y);
                if next != self.hovered_idx {
                    self.hovered_idx = next;
                    return EventResponse::REPAINT;
                }
                EventResponse::IGNORED
            }
            Event::MouseLeave => {
                if self.hovered_idx.take().is_some() {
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
                    self.select_index(idx);
                    return EventResponse::REPAINT.with_focus(self.id);
                }
                EventResponse::IGNORED
            }
            Event::KeyDown { vk, .. } if vk == VK_LEFT.0 as u32 => {
                let cur = self.selected_index().unwrap_or(0);
                let next = if cur == 0 {
                    self.parsed.len().saturating_sub(1)
                } else {
                    cur - 1
                };
                self.select_index(next);
                EventResponse::REPAINT
            }
            Event::KeyDown { vk, .. } if vk == VK_RIGHT.0 as u32 => {
                let cur = self.selected_index().unwrap_or(0);
                let next = (cur + 1) % self.parsed.len().max(1);
                self.select_index(next);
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
// ColorPicker (8 circular 28×28 gradient swatches, 8 DIP spacing)
// ---------------------------------------------------------------------------

struct ColorPicker {
    id: WidgetId,
    preview: Rc<RefCell<FolderDef>>,
    rects: Vec<Rect>,
    hovered_idx: Option<usize>,
    bounds: Rect,
}

impl ColorPicker {
    const SWATCH_SIZE: f32 = 28.0;
    const GAP: f32 = 8.0;

    fn new(preview: Rc<RefCell<FolderDef>>) -> Self {
        Self {
            id: WidgetId::next(),
            preview,
            rects: Vec::new(),
            hovered_idx: None,
            bounds: Rect::default(),
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let color_a = &self.preview.borrow().color_a;
        FolderPalette::ALL
            .iter()
            .position(|c| c.front.eq_ignore_ascii_case(color_a))
    }

    fn select_index(&self, idx: usize) {
        if let Some(color) = FolderPalette::ALL.get(idx) {
            let mut state = self.preview.borrow_mut();
            state.color_a = color.front.to_owned();
            state.color_b = color.back.to_owned();
        }
    }

    fn index_at(&self, x: f32, y: f32) -> Option<usize> {
        self.rects.iter().position(|r| r.contains(x, y))
    }

    fn compute_layout(&self, max_w: f32) -> (f32, f32) {
        let n = FolderPalette::ALL.len();
        let step = Self::SWATCH_SIZE + Self::GAP;
        let per_row = ((max_w + Self::GAP) / step).floor().max(1.0) as usize;
        let rows = n.div_ceil(per_row).max(1);
        let cols = n.min(per_row);
        let w = cols as f32 * Self::SWATCH_SIZE + cols.saturating_sub(1) as f32 * Self::GAP;
        let h = rows as f32 * Self::SWATCH_SIZE + rows.saturating_sub(1) as f32 * Self::GAP;
        (w, h)
    }
}

impl Widget for ColorPicker {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn focusable(&self) -> bool {
        true
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        let max_w = if constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            340.0
        };
        let (w, h) = self.compute_layout(max_w);
        constraints.constrain(Size::new(w, h))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
        self.rects.clear();
        let step = Self::SWATCH_SIZE + Self::GAP;
        let per_row = ((bounds.width() + Self::GAP) / step).floor().max(1.0) as usize;
        for idx in 0..FolderPalette::ALL.len() {
            let col = idx % per_row;
            let row = idx / per_row;
            let x = bounds.left + col as f32 * step;
            let y = bounds.top + row as f32 * step;
            self.rects
                .push(Rect::from_xywh(x, y, Self::SWATCH_SIZE, Self::SWATCH_SIZE));
        }
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn cursor(&self, x: f32, y: f32) -> CursorKind {
        if self.index_at(x, y).is_some() {
            CursorKind::Hand
        } else {
            CursorKind::Arrow
        }
    }

    fn tooltip(&self, x: f32, y: f32) -> Option<&str> {
        self.index_at(x, y)
            .and_then(|i| FolderPalette::ALL.get(i))
            .map(|c| c.name)
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let selected = self.selected_index();
        let focused = ctx.is_focused(self.id);
        let t = ctx.theme;

        for (idx, (rect, swatch)) in self.rects.iter().zip(FolderPalette::ALL.iter()).enumerate() {
            let is_sel = selected == Some(idx);
            let is_hov = self.hovered_idx == Some(idx);
            let front = Color::from_hex(swatch.front).unwrap_or(Color::WHITE);
            let back = Color::from_hex(swatch.back).unwrap_or(Color::BLACK);
            let stops = [GradientStop::new(0.0, front), GradientStop::new(1.0, back)];
            let brush = Brush::LinearGradient {
                start: (rect.left, rect.top),
                end: (rect.left, rect.bottom),
                stops: &stops,
            };
            let radius = rect.width() * 0.5;
            ctx.canvas.fill_rounded_rect_brush(*rect, radius, &brush);

            let (stroke_w, border_color) = if is_sel {
                (
                    3.0,
                    if focused {
                        t.chrome_focus
                    } else {
                        t.chrome_text
                    },
                )
            } else if is_hov {
                (1.5, t.chrome_text)
            } else {
                (1.0, t.chrome_control_border)
            };
            let inset = stroke_w * 0.5;
            let br = Rect::new(
                rect.left + inset,
                rect.top + inset,
                rect.right - inset,
                rect.bottom - inset,
            );
            ctx.canvas
                .draw_rounded_rect(br, (radius - inset).max(0.0), border_color, stroke_w);
        }
    }

    fn on_event(&mut self, event: &Event, _ctx: &mut EventCtx<'_>) -> EventResponse {
        match *event {
            Event::MouseMove { x, y } => {
                let next = self.index_at(x, y);
                if next != self.hovered_idx {
                    self.hovered_idx = next;
                    return EventResponse::REPAINT;
                }
                EventResponse::IGNORED
            }
            Event::MouseLeave => {
                if self.hovered_idx.take().is_some() {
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
                    self.select_index(idx);
                    return EventResponse::REPAINT.with_focus(self.id);
                }
                EventResponse::IGNORED
            }
            Event::KeyDown { vk, .. } if vk == VK_LEFT.0 as u32 => {
                let cur = self.selected_index().unwrap_or(0);
                let next = if cur == 0 {
                    FolderPalette::ALL.len() - 1
                } else {
                    cur - 1
                };
                self.select_index(next);
                EventResponse::REPAINT
            }
            Event::KeyDown { vk, .. } if vk == VK_RIGHT.0 as u32 => {
                let cur = self.selected_index().unwrap_or(0);
                let next = (cur + 1) % FolderPalette::ALL.len();
                self.select_index(next);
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
// FolderPreviewWidget (live desktop FolderIconView + truncated label)
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq)]
struct PreviewArtKey {
    color_a: String,
    color_b: String,
    glyph: String,
    style: FolderStyle,
    custom_icon_path: Option<String>,
}

struct FolderPreviewWidget {
    id: WidgetId,
    preview: Rc<RefCell<FolderDef>>,
    cached: RefCell<Option<(PreviewArtKey, FolderIconView)>>,
    bounds: Rect,
}

impl FolderPreviewWidget {
    const STAGE_W: f32 = 116.0;
    const STAGE_H: f32 = 88.0;
    const LABEL_GAP: f32 = 6.0;
    const LABEL_H: f32 = 20.0;

    fn new(preview: Rc<RefCell<FolderDef>>) -> Self {
        Self {
            id: WidgetId::next(),
            preview,
            cached: RefCell::new(None),
            bounds: Rect::default(),
        }
    }
}

impl Widget for FolderPreviewWidget {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn measure(&mut self, constraints: Constraints) -> Size {
        constraints.constrain(Size::new(
            Self::STAGE_W,
            Self::STAGE_H + Self::LABEL_GAP + Self::LABEL_H,
        ))
    }

    fn arrange(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn paint(&self, ctx: &mut PaintCtx<'_, '_>) {
        let state = self.preview.borrow().clone();
        let key = PreviewArtKey {
            color_a: state.color_a.clone(),
            color_b: state.color_b.clone(),
            glyph: state.glyph.clone(),
            style: state.style,
            custom_icon_path: state.custom_icon_path.clone(),
        };

        let mut cache = self.cached.borrow_mut();
        let needs_rebuild = cache.as_ref().is_none_or(|(k, _)| k != &key);
        if needs_rebuild {
            *cache = Some((key, FolderIconView::from_folder(&state)));
        }

        // Drawn at the exact size the desktop will use (`FolderTileMetrics.IconSizeFor`).
        let icon_w = (FolderTileMetrics::icon_size_for(state.size) as f32).min(Self::STAGE_W);
        let icon_h = (icon_w * FolderTileMetrics::ART_ASPECT as f32).min(Self::STAGE_H);
        let art_x = self.bounds.left + (self.bounds.width() - icon_w) * 0.5;
        let art_y = self.bounds.top + (Self::STAGE_H - icon_h) * 0.5;
        if let Some((_, art)) = cache.as_ref() {
            art.paint(ctx.canvas, Rect::from_xywh(art_x, art_y, icon_w, icon_h));
        }

        let label = if state.name.trim().is_empty() {
            "Folder"
        } else {
            state.name.as_str()
        };
        let label_rect = Rect::from_xywh(
            self.bounds.left,
            self.bounds.top + Self::STAGE_H + Self::LABEL_GAP,
            self.bounds.width(),
            Self::LABEL_H,
        );
        let style = TextStyle::body(13.0, ctx.theme.chrome_text)
            .with_align(TextAlign::Center)
            .with_ellipsis(true);
        ctx.canvas.draw_text(label, label_rect, &style);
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
// FolderEditorDialog
// ---------------------------------------------------------------------------

struct BuiltEditor {
    root: Box<dyn Widget>,
    card_height: f32,
    name_id: WidgetId,
    #[cfg(test)]
    glyph_id: WidgetId,
    #[cfg(test)]
    color_id: WidgetId,
    #[cfg(test)]
    style_id: WidgetId,
    #[cfg(test)]
    size_id: WidgetId,
    #[cfg(test)]
    save_id: WidgetId,
    #[cfg(test)]
    cancel_id: WidgetId,
    preview: Rc<RefCell<FolderDef>>,
    accepted: Rc<Cell<bool>>,
    done: Rc<Cell<bool>>,
    pick_picture_requested: Rc<Cell<bool>>,
}

fn initial_preview(existing: Option<&FolderDef>, existing_folders: usize) -> FolderDef {
    match existing {
        Some(f) => f.clone(),
        None => {
            let color = FolderPalette::for_new_folder(existing_folders as i32);
            FolderDef {
                name: "New Folder".to_owned(),
                color_a: color.front.to_owned(),
                color_b: color.back.to_owned(),
                ..FolderDef::default()
            }
        }
    }
}

fn build_editor(is_create: bool, start: &FolderDef) -> BuiltEditor {
    let has_pic_initial = start
        .custom_icon_path
        .as_deref()
        .is_some_and(|p| !p.is_empty());

    let preview = Rc::new(RefCell::new(start.clone()));
    let has_picture = Rc::new(Cell::new(has_pic_initial));
    let accepted = Rc::new(Cell::new(false));
    let done = Rc::new(Cell::new(false));
    let pick_picture_requested = Rc::new(Cell::new(false));

    // Header row: title + circular close icon button.
    let mut header = Stack::horizontal().with_cross_align(Align::Center);
    header.push_flex(
        Box::new(
            Label::card_title(if is_create {
                "Create New Folder"
            } else {
                "Edit Folder"
            })
            .with_font_size(22.0)
            .with_semi_bold(true),
        ),
        1.0,
    );
    let done_x = Rc::clone(&done);
    header.push(Box::new(
        Button::icon(icons::CLOSE)
            .with_tooltip("Close")
            .with_on_click(move || done_x.set(true)),
    ));

    // Left column: form controls.
    let mut form = Stack::vertical();

    form.push_child(
        StackChild::fixed(Box::new(Label::hint("Folder name").with_semi_bold(true)))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 6.0)),
    );
    let prev_name = Rc::clone(&preview);
    let acc_enter = Rc::clone(&accepted);
    let done_enter = Rc::clone(&done);
    let mut name_box = TextBox::new(&start.name)
        .with_max_chars(NAME_MAX_CHARS)
        .with_on_change(move |val| {
            prev_name.borrow_mut().name = val.to_owned();
        })
        .with_on_submit(move |_| {
            acc_enter.set(true);
            done_enter.set(true);
        });
    name_box.select_all();
    let name_id = name_box.id();
    form.push_child(
        StackChild::fixed(Box::new(name_box)).with_margin(Edges::new(0.0, 0.0, 0.0, 16.0)),
    );

    form.push_child(
        StackChild::fixed(Box::new(Label::hint("Icon").with_semi_bold(true)))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 6.0)),
    );
    let glyph_picker = GlyphPicker::new(Rc::clone(&preview), Rc::clone(&has_picture));
    #[cfg_attr(not(test), allow(unused_variables))]
    let glyph_id = glyph_picker.id();
    form.push_child(
        StackChild::fixed(Box::new(glyph_picker)).with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );

    form.push_child(
        StackChild::fixed(Box::new(Label::hint("Colour").with_semi_bold(true)))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 8.0)),
    );
    let color_picker = ColorPicker::new(Rc::clone(&preview));
    #[cfg_attr(not(test), allow(unused_variables))]
    let color_id = color_picker.id();
    form.push_child(
        StackChild::fixed(Box::new(color_picker)).with_margin(Edges::new(0.0, 0.0, 0.0, 12.0)),
    );

    form.push_child(
        StackChild::fixed(Box::new(Label::hint("Style").with_semi_bold(true)))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 6.0)),
    );
    let style_initial = if start.style == FolderStyle::Glass {
        1
    } else {
        0
    };
    let prev_style = Rc::clone(&preview);
    let style_seg =
        SegmentedControl::new(vec!["Solid".to_owned(), "Glass".to_owned()], style_initial)
            .with_on_change(move |idx| {
                prev_style.borrow_mut().style = if idx == 1 {
                    FolderStyle::Glass
                } else {
                    FolderStyle::Solid
                };
            });
    #[cfg_attr(not(test), allow(unused_variables))]
    let style_id = style_seg.id();
    let mut style_row = Stack::horizontal();
    style_row.push(Box::new(style_seg));
    style_row.push_flex(Box::new(Spacer::new(0.0, 0.0)), 1.0);
    form.push_child(
        StackChild::fixed(Box::new(style_row)).with_margin(Edges::new(0.0, 0.0, 0.0, 16.0)),
    );

    form.push_child(
        StackChild::fixed(Box::new(Label::hint("Size").with_semi_bold(true)))
            .with_margin(Edges::new(0.0, 0.0, 0.0, 6.0)),
    );
    let size_initial = match start.size {
        FolderSize::Small => 0,
        FolderSize::Large => 2,
        _ => 1,
    };
    let prev_size = Rc::clone(&preview);
    let size_seg = SegmentedControl::new(
        vec!["Small".to_owned(), "Medium".to_owned(), "Large".to_owned()],
        size_initial,
    )
    .with_on_change(move |idx| {
        prev_size.borrow_mut().size = match idx {
            0 => FolderSize::Small,
            2 => FolderSize::Large,
            _ => FolderSize::Medium,
        };
    });
    #[cfg_attr(not(test), allow(unused_variables))]
    let size_id = size_seg.id();
    let mut size_row = Stack::horizontal();
    size_row.push(Box::new(size_seg));
    size_row.push_flex(Box::new(Spacer::new(0.0, 0.0)), 1.0);
    form.push(Box::new(size_row));

    // Right column: live Preview card + Choose/Remove Picture actions.
    let mut preview_inner = Stack::vertical().with_cross_align(Align::Center);
    preview_inner.push_child(
        StackChild::fixed(Box::new(
            Label::hint("Preview").with_align(TextAlign::Center),
        ))
        .with_margin(Edges::new(0.0, 0.0, 0.0, 10.0)),
    );
    preview_inner.push(Box::new(FolderPreviewWidget::new(Rc::clone(&preview))));

    let preview_card =
        Border::settings_card(Box::new(preview_inner)).with_padding(Edges::xy(12.0, 14.0));

    let mut right_col = Stack::vertical().with_spacing(8.0);
    right_col.push(Box::new(preview_card));

    let pick_flag = Rc::clone(&pick_picture_requested);
    let done_for_pick = Rc::clone(&done);
    right_col.push(Box::new(
        Button::glass("Picture…")
            .with_tooltip("Choose a custom image for this folder")
            .with_on_click(move || {
                pick_flag.set(true);
                done_for_pick.set(true);
            }),
    ));
    let prev_clear = Rc::clone(&preview);
    let has_pic_clear = Rc::clone(&has_picture);
    right_col.push(Box::new(
        Button::glass("Remove")
            .with_tooltip("Return to the drawn folder art")
            .with_enabled_cell(Rc::clone(&has_picture))
            .with_on_click(move || {
                prev_clear.borrow_mut().custom_icon_path = None;
                has_pic_clear.set(false);
            }),
    ));

    let body = Grid::new(
        vec![TrackSize::Auto],
        vec![TrackSize::Star(1.0), TrackSize::Fixed(150.0)],
    )
    .with_gaps(0.0, 20.0)
    .child(GridChild::new(Box::new(form), 0, 0).with_align(Align::Stretch, Align::Start))
    .child(GridChild::new(Box::new(right_col), 0, 1).with_align(Align::Stretch, Align::Start));

    // Footer row: Cancel + Save.
    let mut footer = Stack::horizontal()
        .with_spacing(10.0)
        .with_cross_align(Align::Center);
    footer.push_flex(Box::new(Spacer::new(0.0, 0.0)), 1.0);

    let done_cancel = Rc::clone(&done);
    let cancel_btn = Button::glass("Cancel")
        .with_min_width(BUTTON_MIN_WIDTH)
        .with_on_click(move || done_cancel.set(true));
    #[cfg_attr(not(test), allow(unused_variables))]
    let cancel_id = cancel_btn.id();
    footer.push(Box::new(cancel_btn));

    let acc_save = Rc::clone(&accepted);
    let done_save = Rc::clone(&done);
    let save_btn = Button::accent("Save")
        .with_min_width(BUTTON_MIN_WIDTH)
        .with_on_click(move || {
            acc_save.set(true);
            done_save.set(true);
        });
    #[cfg_attr(not(test), allow(unused_variables))]
    let save_id = save_btn.id();
    footer.push(Box::new(save_btn));

    let mut content = Stack::vertical().with_padding(Edges::new(28.0, 24.0, 28.0, 24.0));
    content.push_child(
        StackChild::fixed(Box::new(header)).with_margin(Edges::new(0.0, 0.0, 0.0, 18.0)),
    );
    content.push(Box::new(body));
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
    let card_height = measured.height.ceil().max(420.0);

    BuiltEditor {
        root,
        card_height,
        name_id,
        #[cfg(test)]
        glyph_id,
        #[cfg(test)]
        color_id,
        #[cfg(test)]
        style_id,
        #[cfg(test)]
        size_id,
        #[cfg(test)]
        save_id,
        #[cfg(test)]
        cancel_id,
        preview,
        accepted,
        done,
        pick_picture_requested,
    }
}

fn finalize_folder(preview: &FolderDef) -> FolderDef {
    let mut out = preview.clone();
    let trimmed = out.name.trim();
    out.name = if trimmed.is_empty() {
        "Folder".to_owned()
    } else {
        trimmed.to_owned()
    };
    out
}

/// Modal frosted-glass folder editor (`FolderEditorDialog.xaml.cs`).
pub struct FolderEditorDialog;

impl FolderEditorDialog {
    /// Shows the folder editor modally. Pass `existing = None` to create a new
    /// folder (auto-picking the next colour from [`FolderPalette::for_new_folder`]),
    /// or `Some(folder)` to edit an existing folder without mutating it on Cancel.
    pub fn show(
        owner: Option<HWND>,
        appearance: &AppearanceService,
        existing: Option<&FolderDef>,
        existing_folders: usize,
    ) -> Option<FolderDef> {
        let mut draft = initial_preview(existing, existing_folders);
        let is_create = existing.is_none();

        loop {
            let built = build_editor(is_create, &draft);
            let title = if is_create {
                "Create New Folder"
            } else {
                "Edit Folder"
            };
            let close_done = Rc::clone(&built.done);
            let enter_acc = Rc::clone(&built.accepted);
            let enter_done = Rc::clone(&built.done);

            let mut win_opts = GlassWindowOptions::new(title, CARD_WIDTH, built.card_height);
            win_opts.owner = owner;
            win_opts.drag_bar_height = 68.0;
            win_opts.on_close = Some(Box::new(move || close_done.set(true)));
            win_opts.on_enter = Some(Box::new(move || {
                enter_acc.set(true);
                enter_done.set(true);
            }));

            let window = GlassWindow::new(win_opts, appearance, built.root).ok()?;
            window.focus_widget(built.name_id);
            window.run_modal(owner, &built.done);

            if built.pick_picture_requested.get() {
                draft = built.preview.borrow().clone();
                let label = if draft.name.trim().is_empty() {
                    "Folder"
                } else {
                    draft.name.as_str()
                };
                if let Ok(picked) =
                    pick_open_paths(Some(window.hwnd()), &choose_folder_picture_options(label))
                    && let Some(src) = picked.first()
                {
                    match folder_picture::check(src) {
                        Ok(()) => {
                            draft.custom_icon_path = Some(src.to_string_lossy().into_owned());
                        }
                        Err(reason) => {
                            let owner = Some(window.hwnd());
                            folder_picture::report_rejected(owner, appearance, None, &reason);
                        }
                    }
                }
                continue;
            }

            return if built.accepted.get() {
                Some(finalize_folder(&built.preview.borrow()))
            } else {
                None
            };
        }
    }

    /// Renders a [`FolderEditorDialog`] off-screen at `dpi` for `--render-samples`
    /// and headless tests without showing any window.
    #[allow(clippy::too_many_arguments, dead_code)]
    pub fn render_offscreen(
        existing: Option<&FolderDef>,
        existing_folders: usize,
        dpi: u32,
        glass: &GlassAppearance,
        is_light: bool,
        backdrop: Option<BackdropSnapshot>,
        card_screen_rect: RectInt,
    ) -> Result<(u32, u32, Vec<u8>)> {
        let start = initial_preview(existing, existing_folders);
        let built = build_editor(existing.is_none(), &start);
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
    use gf_ui::theme::ThemeColors;
    use gf_ui::widget::WidgetHost;
    use gf_ui::window::Modifiers;

    fn find_bounds(widget: &dyn Widget, target: WidgetId, out: &mut Option<Rect>) {
        if widget.id() == target {
            *out = Some(widget.bounds());
            return;
        }
        if let Some(stack) = widget.as_any().downcast_ref::<Stack>() {
            for c in stack.children() {
                find_bounds(c.widget.as_ref(), target, out);
            }
        } else if let Some(grid) = widget.as_any().downcast_ref::<Grid>() {
            for c in grid.children() {
                find_bounds(c.widget.as_ref(), target, out);
            }
        } else if let Some(border) = widget.as_any().downcast_ref::<Border>()
            && let Some(child) = border.child()
        {
            find_bounds(child, target, out);
        }
    }

    fn click_at(host: &mut WidgetHost, x: f32, y: f32) {
        let theme = ThemeColors::DARK;
        host.handle_event(
            Event::MouseDown {
                button: MouseButton::Left,
                x,
                y,
                modifiers: Modifiers::default(),
            },
            None,
            &theme,
            false,
        );
        host.handle_event(
            Event::MouseUp {
                button: MouseButton::Left,
                x,
                y,
                modifiers: Modifiers::default(),
            },
            None,
            &theme,
            false,
        );
    }

    #[test]
    fn new_folder_uses_palette_cycle_and_edits_update_live_preview_before_save() {
        let start = initial_preview(None, 1);
        let built = build_editor(true, &start);
        assert_eq!(built.preview.borrow().name, "New Folder");
        assert_eq!(built.preview.borrow().color_a, FolderPalette::PURPLE.front);
        assert_eq!(built.preview.borrow().color_b, FolderPalette::PURPLE.back);

        let mut host = WidgetHost::new(built.root);
        host.layout(Rect::from_xywh(0.0, 0.0, CARD_WIDTH, built.card_height));

        // Pick second glyph ("Gamepad").
        let mut glyph_r = None;
        find_bounds(host.root(), built.glyph_id, &mut glyph_r);
        let gr = glyph_r.expect("glyph picker present");
        click_at(&mut host, gr.left + 32.0 + 6.0 + 16.0, gr.top + 16.0);
        assert_eq!(built.preview.borrow().glyph, "Gamepad");

        // Pick third colour swatch ("Coral").
        let mut color_r = None;
        find_bounds(host.root(), built.color_id, &mut color_r);
        let cr = color_r.expect("color picker present");
        click_at(
            &mut host,
            cr.left + 2.0 * (28.0 + 8.0) + 14.0,
            cr.top + 14.0,
        );
        assert_eq!(built.preview.borrow().color_a, FolderPalette::CORAL.front);
        assert_eq!(built.preview.borrow().color_b, FolderPalette::CORAL.back);

        // Switch style to Glass (right half of SegmentedControl).
        let mut style_r = None;
        find_bounds(host.root(), built.style_id, &mut style_r);
        let sr = style_r.expect("style segmented control present");
        click_at(&mut host, sr.right - 20.0, (sr.top + sr.bottom) * 0.5);
        assert_eq!(built.preview.borrow().style, FolderStyle::Glass);

        // Switch size to Large (right third of SegmentedControl).
        let mut size_r = None;
        find_bounds(host.root(), built.size_id, &mut size_r);
        let zr = size_r.expect("size segmented control present");
        click_at(&mut host, zr.right - 20.0, (zr.top + zr.bottom) * 0.5);
        assert_eq!(built.preview.borrow().size, FolderSize::Large);

        // Click Save.
        let mut save_r = None;
        find_bounds(host.root(), built.save_id, &mut save_r);
        let svr = save_r.expect("save button present");
        click_at(
            &mut host,
            (svr.left + svr.right) * 0.5,
            (svr.top + svr.bottom) * 0.5,
        );
        assert!(built.accepted.get());
        assert!(built.done.get());
    }

    #[test]
    fn cancel_does_not_mutate_existing_folder_and_empty_name_falls_back_to_folder() {
        let existing = FolderDef {
            id: "work".to_owned(),
            name: "Work".to_owned(),
            color_a: FolderPalette::BLUE.front.to_owned(),
            color_b: FolderPalette::BLUE.back.to_owned(),
            glyph: "Briefcase".to_owned(),
            style: FolderStyle::Solid,
            size: FolderSize::Medium,
            ..FolderDef::default()
        };
        let built = build_editor(false, &existing);
        let mut host = WidgetHost::new(built.root);
        host.layout(Rect::from_xywh(0.0, 0.0, CARD_WIDTH, built.card_height));

        let mut cancel_r = None;
        find_bounds(host.root(), built.cancel_id, &mut cancel_r);
        let cr = cancel_r.expect("cancel button present");
        click_at(
            &mut host,
            (cr.left + cr.right) * 0.5,
            (cr.top + cr.bottom) * 0.5,
        );
        assert!(built.done.get());
        assert!(!built.accepted.get());
        assert_eq!(existing.name, "Work");

        let blank = FolderDef {
            name: "   ".to_owned(),
            ..existing.clone()
        };
        assert_eq!(finalize_folder(&blank).name, "Folder");
    }

    #[test]
    fn renders_offscreen_in_dark_and_light_themes() {
        let sample = FolderDef {
            name: "Design".to_owned(),
            color_a: FolderPalette::PURPLE.front.to_owned(),
            color_b: FolderPalette::PURPLE.back.to_owned(),
            glyph: "Palette".to_owned(),
            style: FolderStyle::Glass,
            size: FolderSize::Medium,
            ..FolderDef::default()
        };
        let glass = GlassAppearance::default();
        for is_light in [false, true] {
            let (w, h, pixels) = FolderEditorDialog::render_offscreen(
                Some(&sample),
                4,
                96,
                &glass,
                is_light,
                None,
                RectInt::new(0, 0, 560, 520),
            )
            .unwrap();
            assert!(w > 560 && h > 420);
            assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        }
    }
}
