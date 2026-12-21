//! Off-screen synthetic sample scene renderer (`--render-samples <dir>`).
//!
//! Mirrors `tools/ScreenshotCapture/Program.cs` (section 12 of the plan):
//! - Generated 1920 × 1080 wallpaper at 125% scale (`120 DPI`) with the exact
//!   35° base gradient (`#141E3C → #2A164A`) and four elliptical radial blooms.
//! - Sample folders (`Work`, `Games`, `Media`) starting at `(40, 300)` DIPs
//!   with synthetic geometric icons (never reading any installed app or real
//!   desktop wallpaper on this PC).
//! - Renders every required window off-screen into PNGs via WIC without showing
//!   any window.

use std::fs;
use std::path::Path;

use gf_core::glass::{BackdropAnalyzer, FrostFilter, FrostSettings};
use gf_core::layout::{FolderTileMetrics, MonitorDescriptor, RectInt};
use gf_core::model::{
    AppSettings, AppTheme, FolderDef, FolderItem, FolderItemType, FolderSize, GlassAppearance,
};
use gf_core::popup::PopupGrid;
use gf_ui::dialogs::{
    GlassMessageBox, GlassMessageBoxOptions, GlassMessageButtons, GlassMessageKind,
};
use gf_ui::geometry::{PathData, folder_glyphs};
use gf_ui::glass::card::{GlassCard, SHADOW_MARGIN};
use gf_ui::glass::snapshot::BackdropSnapshot;
use gf_ui::graphics::{Brush, Color, GradientStop, OffscreenSurface, Rect, Transform2D};
use gf_ui::menu::{GlassMenuItem, GlassMenuPanel};
use gf_ui::theme::ThemeColors;
use gf_ui::widget::WidgetHost;
use gf_ui::window::WindowHandler;
use gf_win::wic::encode_png_pbgra;

use crate::folder_editor::FolderEditorDialog;
use crate::gallery::{
    GALLERY_CARD_HEIGHT, GALLERY_CARD_WIDTH, GalleryCallbacks, build_gallery_root,
};
use crate::popup::{FolderPopup, PopupGeometry, PopupItemIcon};
use crate::settings::{
    SETTINGS_CARD_HEIGHT, SETTINGS_CARD_WIDTH, SettingsModel, SettingsPage, SettingsWindow,
};
use crate::tile::FolderTile;
use crate::wallpaper::{TileBackdrop, TilePlateBackdrop};

const SCENE_WIDTH: i32 = 1920;
const SCENE_HEIGHT: i32 = 1080;
const SCENE_WORK_HEIGHT: i32 = 1032; // 1920x1080 minus standard 48px taskbar
const SCENE_SCALE: f64 = 1.25;
const SCENE_DPI: u32 = 120;

/// Filenames emitted by [`render_all_samples`].
#[cfg(test)]
const SAMPLE_FILENAMES: &[&str] = &[
    "hero-desktop.png",
    "folder-popup.png",
    "settings-dark.png",
    "settings-light.png",
    "settings-animations-dark.png",
    "settings-animations-light.png",
    "settings-about-dark.png",
    "settings-about-light.png",
    "folder-editor-dark.png",
    "folder-editor-light.png",
    "message-box-dark.png",
    "message-box-light.png",
    "context-menu-dark.png",
    "context-menu-light.png",
    "gallery-dark.png",
    "gallery-light.png",
];

/// Renders the complete R10.3 synthetic sample suite into `output_dir` without
/// creating or showing any on-screen window.
pub fn render_all_samples(output_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(output_dir)
        .map_err(|e| format!("Could not create sample directory: {e}"))?;

    let wallpaper = generate_wallpaper_bgra(SCENE_WIDTH, SCENE_HEIGHT);
    let monitor_area = RectInt::new(0, 0, SCENE_WIDTH, SCENE_HEIGHT);
    let work_area = RectInt::new(0, 0, SCENE_WIDTH, SCENE_WORK_HEIGHT);

    FolderTileMetrics::set_desktop_icon_size(48.0);
    let folders = sample_folders();
    let work = &folders[0];
    let appearance = GlassAppearance::default();

    // 1 & 2. Hero desktop (3 sample folders + open Work popup) and cropped popup.
    render_hero_and_popup(output_dir, &wallpaper, monitor_area, work_area, &folders)?;

    // 3. Settings pages (General, Animations, About) in Dark and Light themes.
    for (page, dark_name, light_name) in [
        (
            SettingsPage::General,
            "settings-dark.png",
            "settings-light.png",
        ),
        (
            SettingsPage::Animation,
            "settings-animations-dark.png",
            "settings-animations-light.png",
        ),
        (
            SettingsPage::About,
            "settings-about-dark.png",
            "settings-about-light.png",
        ),
    ] {
        for (is_light, filename) in [(false, dark_name), (true, light_name)] {
            render_settings_sample(
                output_dir,
                filename,
                &wallpaper,
                monitor_area,
                page,
                &folders,
                &appearance,
                is_light,
            )?;
        }
    }

    // 4. Folder editor (editing "Work") in Dark and Light themes.
    for (is_light, filename) in [
        (false, "folder-editor-dark.png"),
        (true, "folder-editor-light.png"),
    ] {
        render_folder_editor_sample(
            output_dir,
            filename,
            &wallpaper,
            monitor_area,
            work,
            folders.len(),
            &appearance,
            is_light,
        )?;
    }

    // 5. Message box (Delete Folder confirmation with Danger button) in Dark and Light.
    for (is_light, filename) in [
        (false, "message-box-dark.png"),
        (true, "message-box-light.png"),
    ] {
        render_message_box_sample(
            output_dir,
            filename,
            &wallpaper,
            monitor_area,
            &appearance,
            is_light,
        )?;
    }

    // 6. Glass context menu in Dark and Light themes.
    for (is_light, filename) in [
        (false, "context-menu-dark.png"),
        (true, "context-menu-light.png"),
    ] {
        render_context_menu_sample(output_dir, filename, &wallpaper, is_light)?;
    }

    // 7. Control gallery in Dark and Light themes.
    render_gallery_sample(
        output_dir,
        "gallery-dark.png",
        &wallpaper,
        monitor_area,
        false,
    )?;
    render_gallery_sample(
        output_dir,
        "gallery-light.png",
        &wallpaper,
        monitor_area,
        true,
    )?;

    Ok(())
}

fn render_hero_and_popup(
    output_dir: &Path,
    wallpaper: &[u8],
    monitor_area: RectInt,
    work_area: RectInt,
    folders: &[FolderDef],
) -> Result<(), String> {
    let mut tile_placements: Vec<(FolderTile, f32, f32, RectInt)> = Vec::new();
    let mut y_dip = 300.0_f64;
    for (idx, folder) in folders.iter().enumerate() {
        let metrics = FolderTileMetrics::for_folder_size(folder.size, 76.0, 97.6);
        let tile_rect_px = RectInt::new(
            (40.0 * SCENE_SCALE).round() as i32,
            (y_dip * SCENE_SCALE).round() as i32,
            (metrics.window_width() * SCENE_SCALE).round() as i32,
            (metrics.window_height() * SCENE_SCALE).round() as i32,
        );
        let mut tile = FolderTile::new(folder, metrics);
        tile.set_backdrop(synthetic_tile_backdrop(wallpaper, tile_rect_px));
        if idx == 0 {
            tile.set_open(true, None);
        }
        tile_placements.push((tile, 40.0, y_dip as f32, tile_rect_px));
        y_dip += metrics.window_height().ceil() + 24.0;
    }

    let work = &folders[0];
    let anchor = tile_placements[0].3;
    let appearance = GlassAppearance::default();
    let geometry = PopupGeometry::compute(
        work.items.len(),
        PopupGrid::DEFAULT,
        anchor,
        work_area,
        SCENE_SCALE,
    );

    let snapshot = BackdropSnapshot::from_pixels(
        wallpaper,
        SCENE_WIDTH,
        SCENE_HEIGHT,
        monitor_area,
        SCENE_SCALE,
        FrostSettings::DEFAULT_BLUR_RADIUS,
        false,
    );

    let mut popup = FolderPopup::new(work.clone(), geometry, appearance, Some(snapshot));
    for (idx, item) in work.items.iter().enumerate() {
        let icon = generate_synthetic_icon(idx)?;
        popup.set_item_icon(item.id.clone(), icon);
    }

    // Render full hero desktop (1920 x 1032 work area).
    let mut hero = OffscreenSurface::new(SCENE_WIDTH as u32, SCENE_WORK_HEIGHT as u32)
        .map_err(|e| format!("Hero surface failed: {e}"))?;
    hero.paint(SCENE_DPI, |canvas| {
        let (w_dips, h_dips) = canvas.size_dips();
        canvas.draw_bgra_bitmap(
            wallpaper,
            SCENE_WIDTH as u32,
            SCENE_HEIGHT as u32,
            (SCENE_WIDTH * 4) as u32,
            Rect::from_xywh(0.0, 0.0, w_dips, h_dips),
            Some(Rect::from_xywh(
                0.0,
                0.0,
                SCENE_WIDTH as f32,
                SCENE_WORK_HEIGHT as f32,
            )),
            1.0,
        );

        for (tile, x_dip, y_dip, _) in &mut tile_placements {
            let (tw, th) = tile.window_size_dips();
            let px_w = (tw as f64 * SCENE_SCALE).round().max(1.0) as u32;
            let px_h = (th as f64 * SCENE_SCALE).round().max(1.0) as u32;
            if let Ok(mut tile_surface) = OffscreenSurface::new(px_w, px_h)
                && tile_surface.paint(SCENE_DPI, |c| tile.paint(c)).is_ok()
            {
                canvas.draw_bgra_bitmap(
                    tile_surface.pixels(),
                    tile_surface.width(),
                    tile_surface.height(),
                    tile_surface.width() * 4,
                    Rect::from_xywh(*x_dip, *y_dip, tw, th),
                    None,
                    1.0,
                );
            }
        }

        let card_dips = Rect::from_xywh(
            geometry.card_screen_px.left as f32 / SCENE_SCALE as f32,
            geometry.card_screen_px.top as f32 / SCENE_SCALE as f32,
            geometry.card_dips.width(),
            geometry.card_dips.height(),
        );
        popup.paint_at(canvas, card_dips);
    })
    .map_err(|e| format!("Hero offscreen paint failed: {e}"))?;

    encode_png_pbgra(
        &output_dir.join("hero-desktop.png"),
        hero.pixels(),
        hero.width(),
        hero.height(),
    )
    .map_err(|e| format!("PNG encode failed for hero-desktop.png: {e}"))?;

    // Exact crop from tools/ScreenshotCapture/Program.cs:
    // (card.Left - 48, card.Top - 48, card.Right + 72, card.Bottom + 96).
    let card = geometry.card_screen_px;
    let crop_left = (card.left - 48).max(0);
    let crop_top = (card.top - 48).max(0);
    let crop_right = (card.right() + 72).min(SCENE_WIDTH);
    let crop_bottom = (card.bottom() + 96).min(SCENE_HEIGHT);
    let crop_w = (crop_right - crop_left).max(1) as u32;
    let crop_h = (crop_bottom - crop_top).max(1) as u32;

    let card_in_crop = Rect::from_xywh(
        (card.left - crop_left) as f32 / SCENE_SCALE as f32,
        (card.top - crop_top) as f32 / SCENE_SCALE as f32,
        geometry.card_dips.width(),
        geometry.card_dips.height(),
    );

    let mut surface = OffscreenSurface::new(crop_w, crop_h)
        .map_err(|e| format!("OffscreenSurface failed: {e}"))?;
    surface
        .paint(SCENE_DPI, |canvas| {
            let (w_dips, h_dips) = canvas.size_dips();
            canvas.draw_bgra_bitmap(
                wallpaper,
                SCENE_WIDTH as u32,
                SCENE_HEIGHT as u32,
                (SCENE_WIDTH * 4) as u32,
                Rect::from_xywh(0.0, 0.0, w_dips, h_dips),
                Some(Rect::from_xywh(
                    crop_left as f32,
                    crop_top as f32,
                    crop_w as f32,
                    crop_h as f32,
                )),
                1.0,
            );
            popup.paint_at(canvas, card_in_crop);
        })
        .map_err(|e| format!("Offscreen paint failed: {e}"))?;

    encode_png_pbgra(
        &output_dir.join("folder-popup.png"),
        surface.pixels(),
        surface.width(),
        surface.height(),
    )
    .map_err(|e| format!("PNG encode failed for folder-popup.png: {e}"))?;

    Ok(())
}

fn synthetic_tile_backdrop(wallpaper: &[u8], tile_rect: RectInt) -> TileBackdrop {
    let x0 = tile_rect.left.clamp(0, SCENE_WIDTH - 1);
    let y0 = tile_rect.top.clamp(0, SCENE_HEIGHT - 1);
    let x1 = tile_rect.right().clamp(x0 + 1, SCENE_WIDTH);
    let y1 = tile_rect.bottom().clamp(y0 + 1, SCENE_HEIGHT);
    let w = x1 - x0;
    let h = y1 - y0;
    let mut slice = vec![0u8; (w * h * 4) as usize];
    for row in 0..h {
        let src_off = (((y0 + row) * SCENE_WIDTH + x0) * 4) as usize;
        let dst_off = (row * w * 4) as usize;
        slice[dst_off..dst_off + (w * 4) as usize]
            .copy_from_slice(&wallpaper[src_off..src_off + (w * 4) as usize]);
    }
    let frosted = FrostFilter::apply(
        &slice,
        w,
        h,
        w * 4,
        FrostSettings::for_scale_with_blur(SCENE_SCALE, FrostSettings::DEFAULT_BLUR_RADIUS),
    );
    let light = BackdropAnalyzer::measure(&frosted, 0, 0, frosted.width(), frosted.height());
    TileBackdrop {
        plate: Some(TilePlateBackdrop::Frosted(frosted)),
        label_luminance: light.mean,
    }
}

/// Composites a transparent premultiplied BGRA card render (containing a
/// `SHADOW_MARGIN` border around its card rect) onto the corresponding centered
/// crop of the synthetic wallpaper, and writes the PNG.
fn composite_over_wallpaper(
    output_dir: &Path,
    filename: &str,
    wallpaper: &[u8],
    card_screen_px: RectInt,
    overlay_w: u32,
    overlay_h: u32,
    overlay_pixels: &[u8],
) -> Result<(), String> {
    let margin_px = (SHADOW_MARGIN as f64 * SCENE_SCALE).round() as i32;
    let extra_pad = 12;
    let crop_left = (card_screen_px.left - margin_px - extra_pad).max(0);
    let crop_top = (card_screen_px.top - margin_px - extra_pad).max(0);
    let crop_right = (card_screen_px.right() + margin_px + extra_pad).min(SCENE_WIDTH);
    let crop_bottom = (card_screen_px.bottom() + margin_px + extra_pad).min(SCENE_HEIGHT);
    let crop_w = (crop_right - crop_left).max(1) as u32;
    let crop_h = (crop_bottom - crop_top).max(1) as u32;

    let overlay_left_dips =
        (card_screen_px.left - margin_px - crop_left) as f32 / SCENE_SCALE as f32;
    let overlay_top_dips = (card_screen_px.top - margin_px - crop_top) as f32 / SCENE_SCALE as f32;
    let overlay_w_dips = overlay_w as f32 / SCENE_SCALE as f32;
    let overlay_h_dips = overlay_h as f32 / SCENE_SCALE as f32;

    let mut surface = OffscreenSurface::new(crop_w, crop_h)
        .map_err(|e| format!("OffscreenSurface failed for {filename}: {e}"))?;
    surface
        .paint(SCENE_DPI, |canvas| {
            let (w_dips, h_dips) = canvas.size_dips();
            canvas.draw_bgra_bitmap(
                wallpaper,
                SCENE_WIDTH as u32,
                SCENE_HEIGHT as u32,
                (SCENE_WIDTH * 4) as u32,
                Rect::from_xywh(0.0, 0.0, w_dips, h_dips),
                Some(Rect::from_xywh(
                    crop_left as f32,
                    crop_top as f32,
                    crop_w as f32,
                    crop_h as f32,
                )),
                1.0,
            );
            canvas.draw_bgra_bitmap(
                overlay_pixels,
                overlay_w,
                overlay_h,
                overlay_w * 4,
                Rect::from_xywh(
                    overlay_left_dips,
                    overlay_top_dips,
                    overlay_w_dips,
                    overlay_h_dips,
                ),
                None,
                1.0,
            );
        })
        .map_err(|e| format!("Offscreen composite failed for {filename}: {e}"))?;

    encode_png_pbgra(
        &output_dir.join(filename),
        surface.pixels(),
        surface.width(),
        surface.height(),
    )
    .map_err(|e| format!("PNG encode failed for {filename}: {e}"))?;
    Ok(())
}

fn centered_card_px(card_w_dips: f32, card_h_dips: f32) -> RectInt {
    let w_px = (card_w_dips as f64 * SCENE_SCALE).round() as i32;
    let h_px = (card_h_dips as f64 * SCENE_SCALE).round() as i32;
    RectInt::new(
        (SCENE_WIDTH - w_px) / 2,
        (SCENE_WORK_HEIGHT - h_px) / 2,
        w_px,
        h_px,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_settings_sample(
    output_dir: &Path,
    filename: &str,
    wallpaper: &[u8],
    monitor_area: RectInt,
    page: SettingsPage,
    folders: &[FolderDef],
    appearance: &GlassAppearance,
    is_light: bool,
) -> Result<(), String> {
    let settings = AppSettings {
        theme: if is_light {
            AppTheme::Light
        } else {
            AppTheme::Dark
        },
        ..AppSettings::default()
    };
    let mut model = SettingsModel::new(settings, env!("CARGO_PKG_VERSION"));
    model.start_with_windows = true;
    model.monitors = vec![MonitorDescriptor {
        key: "DISPLAY1".to_owned(),
        name: "Display 1 (Primary)".to_owned(),
        bounds: monitor_area,
        work_area: RectInt::new(0, 0, SCENE_WIDTH, SCENE_WORK_HEIGHT),
        dpi_scale: SCENE_SCALE,
        is_primary: true,
    }];
    model.folders = folders.to_vec();
    model.recovery_last_event = "Desktop attached".to_owned();

    let card_screen_px = centered_card_px(SETTINGS_CARD_WIDTH, SETTINGS_CARD_HEIGHT);
    let snapshot = BackdropSnapshot::from_pixels(
        wallpaper,
        SCENE_WIDTH,
        SCENE_HEIGHT,
        monitor_area,
        SCENE_SCALE,
        appearance.blur_radius,
        false,
    );
    let (w, h, px) = SettingsWindow::render_offscreen(
        page,
        &model,
        SCENE_DPI,
        appearance,
        is_light,
        Some(snapshot),
        card_screen_px,
    )
    .map_err(|e| format!("Settings offscreen failed for {filename}: {e}"))?;

    composite_over_wallpaper(output_dir, filename, wallpaper, card_screen_px, w, h, &px)
}

#[allow(clippy::too_many_arguments)]
fn render_folder_editor_sample(
    output_dir: &Path,
    filename: &str,
    wallpaper: &[u8],
    monitor_area: RectInt,
    folder: &FolderDef,
    folder_count: usize,
    appearance: &GlassAppearance,
    is_light: bool,
) -> Result<(), String> {
    let card_screen_px = centered_card_px(560.0, 560.0);
    let snapshot = BackdropSnapshot::from_pixels(
        wallpaper,
        SCENE_WIDTH,
        SCENE_HEIGHT,
        monitor_area,
        SCENE_SCALE,
        appearance.blur_radius,
        false,
    );
    let (w, h, px) = FolderEditorDialog::render_offscreen(
        Some(folder),
        folder_count,
        SCENE_DPI,
        appearance,
        is_light,
        Some(snapshot),
        card_screen_px,
    )
    .map_err(|e| format!("Folder editor offscreen failed for {filename}: {e}"))?;

    // Adjust centered screen rect to match the actual editor height returned.
    let card_h_dips = (h as f32 / SCENE_SCALE as f32) - SHADOW_MARGIN * 2.0;
    let adjusted_px = centered_card_px(560.0, card_h_dips);
    composite_over_wallpaper(output_dir, filename, wallpaper, adjusted_px, w, h, &px)
}

fn render_message_box_sample(
    output_dir: &Path,
    filename: &str,
    wallpaper: &[u8],
    monitor_area: RectInt,
    appearance: &GlassAppearance,
    is_light: bool,
) -> Result<(), String> {
    let opts = GlassMessageBoxOptions::new(
        "Delete folder",
        "Remove the \"Work\" folder from your desktop?\n\nYour applications, shortcuts, and files will not be deleted.",
    )
    .with_kind(GlassMessageKind::Warning)
    .with_buttons(GlassMessageButtons::YesNo)
    .with_labels("Delete", "Cancel")
    .with_danger_yes(true);

    let card_screen_px = centered_card_px(440.0, 220.0);
    let snapshot = BackdropSnapshot::from_pixels(
        wallpaper,
        SCENE_WIDTH,
        SCENE_HEIGHT,
        monitor_area,
        SCENE_SCALE,
        appearance.blur_radius,
        false,
    );
    let (w, h, px) = GlassMessageBox::render_offscreen(
        &opts,
        SCENE_DPI,
        appearance,
        is_light,
        Some(snapshot),
        card_screen_px,
    )
    .map_err(|e| format!("MessageBox offscreen failed for {filename}: {e}"))?;

    let card_h_dips = (h as f32 / SCENE_SCALE as f32) - SHADOW_MARGIN * 2.0;
    let adjusted_px = centered_card_px(440.0, card_h_dips);
    composite_over_wallpaper(output_dir, filename, wallpaper, adjusted_px, w, h, &px)
}

fn render_context_menu_sample(
    output_dir: &Path,
    filename: &str,
    wallpaper: &[u8],
    is_light: bool,
) -> Result<(), String> {
    let items = vec![
        GlassMenuItem::action(1, "Open"),
        GlassMenuItem::action(2, "Rename..."),
        GlassMenuItem::submenu("Change Icon", vec![GlassMenuItem::action(10, "Briefcase")]),
        GlassMenuItem::Separator,
        GlassMenuItem::action(3, "Add Application..."),
        GlassMenuItem::submenu(
            "Add File or Folder",
            vec![GlassMenuItem::action(11, "Files...")],
        ),
        GlassMenuItem::Separator,
        GlassMenuItem::action(6, "Appearance..."),
        GlassMenuItem::submenu(
            "Size",
            vec![
                GlassMenuItem::checkable(20, "Small", false),
                GlassMenuItem::checkable(21, "Medium", true),
                GlassMenuItem::checkable(22, "Large", false),
            ],
        ),
        GlassMenuItem::submenu(
            "Move to Monitor",
            vec![GlassMenuItem::checkable(30, "Display 1 (Primary)", true)],
        ),
        GlassMenuItem::Separator,
        GlassMenuItem::action(7, "Delete Folder"),
        GlassMenuItem::Separator,
        GlassMenuItem::action(8, "Settings..."),
        GlassMenuItem::action(99, "Exit GlassFolders"),
    ];

    let theme = *ThemeColors::for_light(is_light);
    // Highlight "Appearance..." (index 7) to demonstrate hover pill styling.
    let menu_surface = GlassMenuPanel::render_offscreen(items, theme, Some(7), SCENE_DPI)
        .ok_or_else(|| format!("GlassMenuPanel offscreen failed for {filename}"))?;

    let pad = 32u32;
    let out_w = menu_surface.width() + pad * 2;
    let out_h = menu_surface.height() + pad * 2;
    let crop_left = ((SCENE_WIDTH as u32 - out_w) / 2) as i32;
    let crop_top = ((SCENE_WORK_HEIGHT as u32 - out_h) / 2) as i32;

    let mut surface = OffscreenSurface::new(out_w, out_h)
        .map_err(|e| format!("OffscreenSurface failed for {filename}: {e}"))?;
    surface
        .paint(SCENE_DPI, |canvas| {
            let (w_dips, h_dips) = canvas.size_dips();
            canvas.draw_bgra_bitmap(
                wallpaper,
                SCENE_WIDTH as u32,
                SCENE_HEIGHT as u32,
                (SCENE_WIDTH * 4) as u32,
                Rect::from_xywh(0.0, 0.0, w_dips, h_dips),
                Some(Rect::from_xywh(
                    crop_left as f32,
                    crop_top as f32,
                    out_w as f32,
                    out_h as f32,
                )),
                1.0,
            );
            let pad_dips = pad as f32 / SCENE_SCALE as f32;
            canvas.draw_bgra_bitmap(
                menu_surface.pixels(),
                menu_surface.width(),
                menu_surface.height(),
                menu_surface.width() * 4,
                Rect::from_xywh(
                    pad_dips,
                    pad_dips,
                    menu_surface.width() as f32 / SCENE_SCALE as f32,
                    menu_surface.height() as f32 / SCENE_SCALE as f32,
                ),
                None,
                1.0,
            );
        })
        .map_err(|e| format!("Context menu composite failed for {filename}: {e}"))?;

    encode_png_pbgra(
        &output_dir.join(filename),
        surface.pixels(),
        surface.width(),
        surface.height(),
    )
    .map_err(|e| format!("PNG encode failed for {filename}: {e}"))?;
    Ok(())
}

fn render_gallery_sample(
    output_dir: &Path,
    filename: &str,
    wallpaper: &[u8],
    monitor_area: RectInt,
    is_light: bool,
) -> Result<(), String> {
    let appearance = GlassAppearance::default();
    let card_w_px = (GALLERY_CARD_WIDTH as f64 * SCENE_SCALE).round() as i32;
    let card_h_px = (GALLERY_CARD_HEIGHT as f64 * SCENE_SCALE).round() as i32;
    let card_left = (SCENE_WIDTH - card_w_px) / 2;
    let card_top = (SCENE_WORK_HEIGHT - card_h_px) / 2;
    let card_screen_px = RectInt::new(card_left, card_top, card_w_px, card_h_px);

    let pad_px = (SHADOW_MARGIN as f64 * SCENE_SCALE).round() as i32;
    let crop_left = (card_left - pad_px).max(0);
    let crop_top = (card_top - pad_px).max(0);
    let crop_right = (card_left + card_w_px + pad_px).min(SCENE_WIDTH);
    let crop_bottom = (card_top + card_h_px + pad_px + 16).min(SCENE_HEIGHT);
    let crop_w = (crop_right - crop_left).max(1) as u32;
    let crop_h = (crop_bottom - crop_top).max(1) as u32;

    let snapshot = BackdropSnapshot::from_pixels(
        wallpaper,
        SCENE_WIDTH,
        SCENE_HEIGHT,
        monitor_area,
        SCENE_SCALE,
        appearance.blur_radius,
        false,
    );
    let mut card = GlassCard::new();
    card.set_backdrop(Some(snapshot));
    card.apply_appearance(&appearance, is_light, true);

    let mut host = WidgetHost::new(build_gallery_root(is_light, GalleryCallbacks::default()));
    host.layout(Rect::from_xywh(
        0.0,
        0.0,
        GALLERY_CARD_WIDTH,
        GALLERY_CARD_HEIGHT,
    ));
    let theme = ThemeColors::for_light(is_light);
    let card_in_crop = Rect::from_xywh(
        (card_left - crop_left) as f32 / SCENE_SCALE as f32,
        (card_top - crop_top) as f32 / SCENE_SCALE as f32,
        GALLERY_CARD_WIDTH,
        GALLERY_CARD_HEIGHT,
    );

    let mut surface = OffscreenSurface::new(crop_w, crop_h)
        .map_err(|e| format!("OffscreenSurface failed: {e}"))?;
    surface
        .paint(SCENE_DPI, |canvas| {
            let (w_dips, h_dips) = canvas.size_dips();
            canvas.draw_bgra_bitmap(
                wallpaper,
                SCENE_WIDTH as u32,
                SCENE_HEIGHT as u32,
                (SCENE_WIDTH * 4) as u32,
                Rect::from_xywh(0.0, 0.0, w_dips, h_dips),
                Some(Rect::from_xywh(
                    crop_left as f32,
                    crop_top as f32,
                    crop_w as f32,
                    crop_h as f32,
                )),
                1.0,
            );
            card.paint(canvas, card_in_crop, card_screen_px, |c, _r| {
                c.with_transform(
                    Transform2D::translate(card_in_crop.left, card_in_crop.top),
                    |c| {
                        host.paint(c, theme, is_light);
                    },
                );
            });
        })
        .map_err(|e| format!("Gallery offscreen paint failed: {e}"))?;

    encode_png_pbgra(
        &output_dir.join(filename),
        surface.pixels(),
        surface.width(),
        surface.height(),
    )
    .map_err(|e| format!("PNG encode failed for {filename}: {e}"))?;
    Ok(())
}

/// Generates the exact neutral wallpaper from `tools/ScreenshotCapture/Program.cs`
/// (`CreateWallpaper`) as top-down opaque premultiplied BGRA pixels.
pub fn generate_wallpaper_bgra(width: i32, height: i32) -> Vec<u8> {
    let w = width as f32;
    let h = height as f32;
    let angle = 35.0_f32.to_radians();
    let gx = angle.cos();
    let gy = angle.sin();
    let g_denom = (gx * gx + gy * gy).max(1e-6);

    let blooms: [(f32, f32, f32, f32, [f32; 3]); 4] = [
        (
            w * 0.30,
            h * 0.35,
            w * 0.34,
            h * 0.55,
            [0x3B as f32, 0x82 as f32, 0xF6 as f32],
        ),
        (
            w * 0.72,
            h * 0.30,
            w * 0.30,
            h * 0.50,
            [0xA8 as f32, 0x55 as f32, 0xF7 as f32],
        ),
        (
            w * 0.55,
            h * 0.85,
            w * 0.40,
            h * 0.40,
            [0x06 as f32, 0xB6 as f32, 0xD4 as f32],
        ),
        (
            w * 0.12,
            h * 0.90,
            w * 0.25,
            h * 0.35,
            [0xEC as f32, 0x48 as f32, 0x99 as f32],
        ),
    ];
    let bloom_peak = 0xB0 as f32 / 255.0;

    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        let fy = y as f32 + 0.5;
        let ny = fy / h;
        let row = (y * width) as usize;
        for x in 0..width {
            let fx = x as f32 + 0.5;
            let nx = fx / w;
            let t = ((nx * gx + ny * gy) / g_denom).clamp(0.0, 1.0);
            let mut r = 0x14 as f32 + (0x2A - 0x14) as f32 * t;
            let mut g = 0x1E as f32 + (0x16 - 0x1E) as f32 * t;
            let mut b = 0x3C as f32 + (0x4A - 0x3C) as f32 * t;

            for &(cx, cy, rx, ry, col) in &blooms {
                let dx = (fx - cx) / rx;
                let dy = (fy - cy) / ry;
                let d = (dx * dx + dy * dy).sqrt();
                if d < 1.0 {
                    let a = bloom_peak * (1.0 - d);
                    let inv = 1.0 - a;
                    r = r * inv + col[0] * a;
                    g = g * inv + col[1] * a;
                    b = b * inv + col[2] * a;
                }
            }

            let off = (row + x as usize) * 4;
            pixels[off] = b.round().clamp(0.0, 255.0) as u8;
            pixels[off + 1] = g.round().clamp(0.0, 255.0) as u8;
            pixels[off + 2] = r.round().clamp(0.0, 255.0) as u8;
            pixels[off + 3] = 255;
        }
    }
    pixels
}

fn sample_items(prefix: &str, names: &[&str]) -> Vec<FolderItem> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| FolderItem {
            id: format!("{prefix}-{i}"),
            item_type: FolderItemType::Executable,
            display_name: (*name).to_string(),
            target_path: format!("{prefix}-{i}.exe"),
            ..FolderItem::default()
        })
        .collect()
}

fn sample_folders() -> Vec<FolderDef> {
    let work = FolderDef {
        id: "work".to_string(),
        name: "Work".to_string(),
        color_a: "#7FB2FF".to_string(),
        color_b: "#5B5CF2".to_string(),
        glyph: "Briefcase".to_string(),
        size: FolderSize::Medium,
        items: sample_items(
            "work",
            &[
                "Notepad",
                "Calculator",
                "Command Prompt",
                "Task Manager",
                "Remote Desktop",
                "Character Map",
                "Magnifier",
                "On-Screen Keyboard",
                "File Explorer",
                "System Info",
                "Resource Monitor",
                "Disk Cleanup",
            ],
        ),
        ..FolderDef::default()
    };

    let games = FolderDef {
        id: "games".to_string(),
        name: "Games".to_string(),
        color_a: "#C38BFF".to_string(),
        color_b: "#7B3FE8".to_string(),
        glyph: "Gamepad".to_string(),
        size: FolderSize::Medium,
        items: sample_items("games", &["Steam", "Discord", "Epic Games", "Xbox"]),
        ..FolderDef::default()
    };

    let media = FolderDef {
        id: "media".to_string(),
        name: "Media".to_string(),
        color_a: "#67E8F9".to_string(),
        color_b: "#0891B2".to_string(),
        glyph: "Play".to_string(),
        size: FolderSize::Medium,
        items: sample_items("media", &["Spotify", "VLC Player", "OBS Studio", "Photos"]),
        ..FolderDef::default()
    };

    vec![work, games, media]
}

/// Draws a crisp 96 × 96 synthetic icon using app glyphs and rounded tiles
/// (never reading any program icon from this PC).
fn generate_synthetic_icon(index: usize) -> Result<PopupItemIcon, String> {
    type IconSpec = ((u8, u8, u8), (u8, u8, u8), &'static str);
    let styles: [IconSpec; 8] = [
        (
            (0x38, 0xBD, 0xF8),
            (0x25, 0x63, 0xEB),
            folder_glyphs::DOCUMENT,
        ),
        ((0x47, 0x55, 0x69), (0x1E, 0x29, 0x3B), folder_glyphs::GEAR),
        ((0x1E, 0x29, 0x3B), (0x0F, 0x17, 0x2A), folder_glyphs::CODE),
        ((0x38, 0xBD, 0xF8), (0x02, 0x84, 0xC7), folder_glyphs::PLAY),
        (
            (0x60, 0xA5, 0xFA),
            (0x3B, 0x82, 0xF6),
            folder_glyphs::BRIEFCASE,
        ),
        (
            (0xF4, 0x72, 0xB6),
            (0x93, 0x33, 0xEA),
            folder_glyphs::PALETTE,
        ),
        ((0x2D, 0xD4, 0xBF), (0x0D, 0x94, 0x88), folder_glyphs::GEAR),
        (
            (0x81, 0x8C, 0xF8),
            (0x4F, 0x46, 0xE5),
            folder_glyphs::GAMEPAD,
        ),
    ];
    let (top_rgb, bot_rgb, glyph_str) = styles[index % styles.len()];
    let glyph = PathData::parse(glyph_str).map_err(|e| e.to_string())?;

    let size = 96u32;
    let mut surface =
        OffscreenSurface::new(size, size).map_err(|e| format!("icon surface failed: {e}"))?;
    surface
        .paint(96, |canvas| {
            let rect = Rect::from_xywh(4.0, 4.0, 88.0, 88.0);
            let stops = [
                GradientStop::new(0.0, Color::from_rgb8(top_rgb.0, top_rgb.1, top_rgb.2)),
                GradientStop::new(1.0, Color::from_rgb8(bot_rgb.0, bot_rgb.1, bot_rgb.2)),
            ];
            canvas.fill_rounded_rect_brush(
                rect,
                20.0,
                &Brush::LinearGradient {
                    start: (rect.left, rect.top),
                    end: (rect.right, rect.bottom),
                    stops: &stops,
                },
            );
            canvas.draw_rounded_rect(rect, 20.0, Color::WHITE.with_alpha(0.35), 1.5);
            let scale = 60.0 / 64.0;
            let offset = (96.0 - 60.0) / 2.0;
            canvas.with_transform(
                Transform2D::scale(scale, scale).then(Transform2D::translate(offset, offset)),
                |c| {
                    c.fill_path(&glyph, &Brush::Solid(Color::WHITE.with_alpha(0.95)));
                },
            );
        })
        .map_err(|e| format!("icon paint failed: {e}"))?;

    Ok(PopupItemIcon {
        pixels: surface.pixels().to_vec(),
        width: size,
        height: size,
        is_low_res: false,
    })
}

#[cfg(test)]
mod tests {
    use gf_win::com::ComApartment;

    use super::*;

    #[test]
    fn renders_all_synthetic_sample_pngs_without_showing_a_window() {
        let _com = ComApartment::init_apartment().expect("init STA");
        let dir = std::env::temp_dir().join(format!("gf-samples-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        render_all_samples(&dir).expect("render samples");
        for name in SAMPLE_FILENAMES {
            let png = dir.join(name);
            assert!(png.is_file(), "expected {}", png.display());
            let bytes = fs::read(&png).unwrap();
            assert!(
                bytes.len() > 10_000,
                "{name} should be non-trivial ({} bytes)",
                bytes.len()
            );
            assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n");
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
