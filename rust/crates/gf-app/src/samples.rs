//! Off-screen synthetic sample scene renderer (`--render-samples <dir>`).
//!
//! Mirrors `tools/ScreenshotCapture/Program.cs` (section 12 of the plan):
//! - Generated 1920 × 1080 wallpaper at 125% scale (`120 DPI`) with the exact
//!   35° base gradient (`#141E3C → #2A164A`) and four elliptical radial blooms.
//! - Sample "Work" folder (`#7FB2FF` / `#5B5CF2`, `Briefcase`) positioned at
//!   `(40, 300)` DIPs with 8 sample items and synthetic geometric icons (never
//!   reading any installed app on this PC).
//! - Renders into an off-screen DIB and writes `gate-a-popup.png` via WIC.

use std::fs;
use std::path::Path;

use gf_core::glass::FrostSettings;
use gf_core::layout::{FolderTileMetrics, RectInt};
use gf_core::model::{FolderDef, FolderItem, FolderItemType, FolderSize, GlassAppearance};
use gf_core::popup::PopupGrid;
use gf_ui::geometry::{PathData, folder_glyphs};
use gf_ui::glass::card::{GlassCard, SHADOW_MARGIN};
use gf_ui::glass::snapshot::BackdropSnapshot;
use gf_ui::graphics::{Brush, Color, GradientStop, OffscreenSurface, Rect, Transform2D};
use gf_ui::theme::ThemeColors;
use gf_ui::widget::WidgetHost;
use gf_win::wic::encode_png_pbgra;

use crate::gallery::{
    GALLERY_CARD_HEIGHT, GALLERY_CARD_WIDTH, GalleryCallbacks, build_gallery_root,
};
use crate::popup::{FolderPopup, PopupGeometry, PopupItemIcon};

const SCENE_WIDTH: i32 = 1920;
const SCENE_HEIGHT: i32 = 1080;
const SCENE_WORK_HEIGHT: i32 = 1032; // 1920x1080 minus standard 48px taskbar
const SCENE_SCALE: f64 = 1.25;
const SCENE_DPI: u32 = 120;

/// Renders the Gate A synthetic popup sample into `output_dir\gate-a-popup.png`.
pub fn render_gate_a_samples(output_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(output_dir)
        .map_err(|e| format!("Could not create sample directory: {e}"))?;

    let wallpaper = generate_wallpaper_bgra(SCENE_WIDTH, SCENE_HEIGHT);
    let monitor_area = RectInt::new(0, 0, SCENE_WIDTH, SCENE_HEIGHT);
    let work_area = RectInt::new(0, 0, SCENE_WIDTH, SCENE_WORK_HEIGHT);

    // Work tile anchor at (40, 300) DIPs, matching tools/ScreenshotCapture/Program.cs.
    FolderTileMetrics::set_desktop_icon_size(48.0);
    let tile_metrics = FolderTileMetrics::for_folder_size(FolderSize::Medium, 76.0, 97.6);
    let anchor = RectInt::new(
        (40.0 * SCENE_SCALE).round() as i32,
        (300.0 * SCENE_SCALE).round() as i32,
        (tile_metrics.window_width() * SCENE_SCALE).round() as i32,
        (tile_metrics.window_height() * SCENE_SCALE).round() as i32,
    );

    let folder = sample_work_folder();
    let appearance = GlassAppearance::default();
    let geometry = PopupGeometry::compute(
        folder.items.len(),
        PopupGrid::DEFAULT,
        anchor,
        work_area,
        SCENE_SCALE,
    );

    let snapshot = BackdropSnapshot::from_pixels(
        &wallpaper,
        SCENE_WIDTH,
        SCENE_HEIGHT,
        monitor_area,
        SCENE_SCALE,
        FrostSettings::DEFAULT_BLUR_RADIUS,
        false,
    );

    let mut popup = FolderPopup::new(folder.clone(), geometry, appearance, Some(snapshot));
    for (idx, item) in folder.items.iter().enumerate() {
        let icon = generate_synthetic_icon(idx)?;
        popup.set_item_icon(item.id.clone(), icon);
    }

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
                &wallpaper,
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

    let out_path = output_dir.join("gate-a-popup.png");
    encode_png_pbgra(
        &out_path,
        surface.pixels(),
        surface.width(),
        surface.height(),
    )
    .map_err(|e| format!("PNG encode failed: {e}"))?;

    // R3.8: render dark and light control gallery windows over the same synthetic wallpaper.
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

fn sample_work_folder() -> FolderDef {
    let names = [
        "Notepad",
        "Calculator",
        "Command Prompt",
        "Task Manager",
        "Remote Desktop",
        "Character Map",
        "Magnifier",
        "On-Screen Keyboard",
    ];
    let items = names
        .iter()
        .enumerate()
        .map(|(i, name)| FolderItem {
            id: format!("sample-{i}"),
            item_type: FolderItemType::Executable,
            display_name: (*name).to_string(),
            target_path: format!("sample-{i}.exe"),
            ..FolderItem::default()
        })
        .collect();

    FolderDef {
        id: "work".to_string(),
        name: "Work".to_string(),
        color_a: "#7FB2FF".to_string(),
        color_b: "#5B5CF2".to_string(),
        glyph: "Briefcase".to_string(),
        size: FolderSize::Medium,
        items,
        ..FolderDef::default()
    }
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
        (
            (0x2D, 0xD4, 0xBF),
            (0x0D, 0x94, 0x88),
            folder_glyphs::FOLDER,
        ),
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
    fn renders_synthetic_gate_a_popup_png_without_showing_a_window() {
        let _com = ComApartment::init_apartment().expect("init STA");
        let dir = std::env::temp_dir().join(format!("gf-samples-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        render_gate_a_samples(&dir).expect("render samples");
        for name in ["gate-a-popup.png", "gallery-dark.png", "gallery-light.png"] {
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
