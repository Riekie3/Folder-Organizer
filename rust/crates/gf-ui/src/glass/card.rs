//! Rounded frosted glass card, ported from `App/UI/GlassCard.cs`.
//!
//! Draws:
//! 1. Pre-blurred soft drop shadow (3 CPU box-blur passes, cached by size/radius/opacity).
//! 2. Rounded-rect clipped backdrop snapshot aligned to screen position, or
//!    solid fallback panel when no snapshot is available or the card lies
//!    outside the captured monitor.
//! 3. Adaptive scrim + 55-degree tint gradient from [`GlassTint`].
//! 4. Top specular gloss gradient.
//! 5. Caller's card content.
//! 6. 1.2-DIP white light rim around the card edge.

use gf_core::glass::{GlassTint, TintColor};
use gf_core::layout::RectInt;
use gf_core::model::GlassAppearance;

use crate::glass::snapshot::BackdropSnapshot;
use crate::graphics::{Brush, Canvas, Color, GradientStop, Rect};

/// Space, in DIPs, reserved around the card on every side for its soft shadow.
pub const SHADOW_MARGIN: f32 = 40.0;

const SHADOW_OFFSET_Y: f32 = 14.0;
const SHADOW_BLUR_PASS_RADIUS: usize = 12;
const SHADOW_COLOR_RGB: (u8, u8, u8) = (0x0A, 0x1E, 0x78);

const RIM_THICKNESS: f32 = 1.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ShadowKey {
    width: u32,
    height: u32,
    radius_tenths: i32,
    opacity_milli: i32,
}

#[derive(Clone, Debug)]
struct CachedShadow {
    key: ShadowKey,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// A rounded frosted glass panel matching `App/UI/GlassCard.cs`.
#[derive(Clone, Debug)]
pub struct GlassCard {
    corner_radius: f32,
    tint_strength: f64,
    rim_opacity: f32,
    shadow_opacity: f32,
    gloss_opacity_scale: f32,
    light: bool,
    snapshot: Option<BackdropSnapshot>,
    current_tint: Option<GlassTint>,
    shadow_cache: Option<CachedShadow>,
}

impl Default for GlassCard {
    fn default() -> Self {
        Self::new()
    }
}

impl GlassCard {
    /// Creates a dark-theme glass card with default appearance values.
    pub fn new() -> Self {
        let mut card = Self {
            corner_radius: 28.0,
            tint_strength: 1.0,
            rim_opacity: 0.42,
            shadow_opacity: 0.38,
            gloss_opacity_scale: 1.0,
            light: false,
            snapshot: None,
            current_tint: None,
            shadow_cache: None,
        };
        card.apply_appearance(&GlassAppearance::default(), false, false);
        card
    }

    /// Sets the frosted screen snapshot behind the card. `None` switches to the
    /// solid panel (covering high contrast, transparency off, and capture failure).
    pub fn set_backdrop(&mut self, snapshot: Option<BackdropSnapshot>) {
        self.snapshot = snapshot;
        if self.snapshot.is_none() {
            self.current_tint = None;
        }
    }

    /// The snapshot currently attached, if any.
    pub fn backdrop(&self) -> Option<&BackdropSnapshot> {
        self.snapshot.as_ref()
    }

    /// The tint applied on the last paint, or `None` when showing the solid panel.
    pub fn current_tint(&self) -> Option<GlassTint> {
        self.current_tint
    }

    pub fn corner_radius(&self) -> f32 {
        self.corner_radius
    }

    pub fn set_corner_radius(&mut self, radius: f32) {
        self.corner_radius = radius.max(0.0);
    }

    /// Multiplier (`0.0..=1.0`) applied to the top specular gloss highlight
    /// (used by one-shot `Shimmer` animations).
    pub fn gloss_opacity_scale(&self) -> f32 {
        self.gloss_opacity_scale
    }

    /// The gloss opacity as the screen can show it, in 255 steps. A shimmer
    /// only needs a repaint when this changes.
    pub fn gloss_level(&self) -> u8 {
        let base = (GlassTint::TOP_GLOSS_OPACITY * 255.0).round_ties_even() as f32;
        let theme = if self.light { 0.55 } else { 1.0 };
        (base * theme * self.gloss_opacity_scale).round() as u8
    }

    /// Sets the top specular gloss opacity multiplier (`0.0..=1.0`).
    pub fn set_gloss_opacity_scale(&mut self, scale: f32) {
        self.gloss_opacity_scale = scale.clamp(0.0, 1.0);
    }

    /// Applies `GlassAppearance` (tint strength, rim, shadow, corner radius)
    /// and theme mode (`light` = milky light panel).
    pub fn apply_appearance(&mut self, appearance: &GlassAppearance, light: bool, chrome: bool) {
        self.tint_strength = appearance.tint_strength;
        self.light = light;
        self.corner_radius = if chrome {
            appearance.chrome_corner_radius() as f32
        } else {
            appearance.corner_radius as f32
        };
        self.rim_opacity = appearance.rim_opacity as f32;
        self.shadow_opacity = appearance.shadow_opacity as f32;
        if self.snapshot.is_none() {
            self.current_tint = None;
        }
    }

    /// Returns the card rectangle inset by [`SHADOW_MARGIN`] on every side of a
    /// window sized `window_width_dips x window_height_dips`.
    pub fn card_rect(window_width_dips: f32, window_height_dips: f32) -> Rect {
        Rect::from_xywh(
            SHADOW_MARGIN,
            SHADOW_MARGIN,
            (window_width_dips - 2.0 * SHADOW_MARGIN).max(0.0),
            (window_height_dips - 2.0 * SHADOW_MARGIN).max(0.0),
        )
    }

    /// Paints the card (shadow, clipped glass/solid panel, gloss, content, rim).
    ///
    /// `card_rect` is in window DIPs (typically from [`Self::card_rect`]);
    /// `card_on_screen_px` is the card's rectangle in physical screen pixels
    /// used to align the snapshot and sample its adaptive tint.
    pub fn paint(
        &mut self,
        canvas: &mut Canvas<'_>,
        card_rect: Rect,
        card_on_screen_px: RectInt,
        draw_content: impl FnOnce(&mut Canvas<'_>, Rect),
    ) -> Option<GlassTint> {
        if card_rect.width() <= 0.0 || card_rect.height() <= 0.0 {
            return None;
        }

        // 1. Pre-blurred soft drop shadow around the card.
        if self.shadow_opacity > 0.001 {
            let shadow = self.get_or_build_shadow(card_rect.width(), card_rect.height());
            let shadow_dst = Rect::from_xywh(
                card_rect.left - SHADOW_MARGIN,
                card_rect.top - SHADOW_MARGIN,
                card_rect.width() + 2.0 * SHADOW_MARGIN,
                card_rect.height() + 2.0 * SHADOW_MARGIN,
            );
            canvas.draw_bgra_bitmap(
                &shadow.pixels,
                shadow.width,
                shadow.height,
                shadow.width * 4,
                shadow_dst,
                None,
                1.0,
            );
        }

        // Determine whether the snapshot covers this card's screen position.
        let active_glass = self.snapshot.as_ref().and_then(|snap| {
            let area = snap.screen_area();
            if area.width <= 0 || area.height <= 0 {
                return None;
            }
            let cx = f64::from(card_on_screen_px.left) + f64::from(card_on_screen_px.width) / 2.0;
            let cy = f64::from(card_on_screen_px.top) + f64::from(card_on_screen_px.height) / 2.0;
            let outside = cx < f64::from(area.left)
                || cx > f64::from(area.right())
                || cy < f64::from(area.top)
                || cy > f64::from(area.bottom());
            if outside {
                return None;
            }
            let w = (f64::from(card_on_screen_px.width) / f64::from(area.width)).min(1.0);
            let h = (f64::from(card_on_screen_px.height) / f64::from(area.height)).min(1.0);
            let vx = (f64::from(card_on_screen_px.left - area.left) / f64::from(area.width))
                .clamp(0.0, (1.0 - w).max(0.0));
            let vy = (f64::from(card_on_screen_px.top - area.top) / f64::from(area.height))
                .clamp(0.0, (1.0 - h).max(0.0));
            let img = snap.image();
            let src_rect = Rect::from_xywh(
                (vx * f64::from(img.width())) as f32,
                (vy * f64::from(img.height())) as f32,
                (w * f64::from(img.width())) as f32,
                (h * f64::from(img.height())) as f32,
            );
            let tint = snap.tint_for(card_on_screen_px, self.tint_strength, self.light);
            Some((snap, src_rect, tint))
        });

        let radius = self.corner_radius;
        let light = self.light;
        let applied_tint = active_glass.map(|(_, _, tint)| tint);

        // 2–4. Clipped rounded backdrop + scrim + tint gradient + top gloss.
        canvas.with_rounded_clip(card_rect, radius, |c| {
            if let Some((snap, src_rect, tint)) = active_glass {
                let img = snap.image();
                c.draw_bgra_bitmap(
                    img.pixels(),
                    img.width() as u32,
                    img.height() as u32,
                    img.stride() as u32,
                    card_rect,
                    Some(src_rect),
                    1.0,
                );

                if tint.scrim.a > 0 {
                    c.fill_rect(card_rect, tint_to_color(tint.scrim));
                }

                // 55-degree linear gradient matching WPF LinearGradientBrush(top, bottom, 55).
                let angle_rad = 55.0_f32.to_radians();
                let tint_stops = [
                    GradientStop::new(0.0, tint_to_color(tint.top)),
                    GradientStop::new(1.0, tint_to_color(tint.bottom)),
                ];
                c.fill_rect_gradient(
                    card_rect,
                    (card_rect.left, card_rect.top),
                    (
                        card_rect.left + card_rect.width() * angle_rad.cos(),
                        card_rect.top + card_rect.height() * angle_rad.sin(),
                    ),
                    &tint_stops,
                );
            } else {
                // Solid panel fallback matching GlassCard.SolidPanel / LightSolidPanel.
                let stops = if light {
                    [
                        GradientStop::new(0.0, Color::from_rgb8(0xF4, 0xF8, 0xFF)),
                        GradientStop::new(1.0, Color::from_rgb8(0xDC, 0xE8, 0xFA)),
                    ]
                } else {
                    [
                        GradientStop::new(0.0, Color::from_rgb8(0x1A, 0x2B, 0x52)),
                        GradientStop::new(1.0, Color::from_rgb8(0x10, 0x1B, 0x36)),
                    ]
                };
                c.fill_rect_gradient(
                    card_rect,
                    (card_rect.left, card_rect.top),
                    (card_rect.right, card_rect.bottom),
                    &stops,
                );
            }

            // Top specular gloss (GlassTint.TopGlossOpacity = 0.22 fading to 0 at 25% height).
            let gloss_alpha = f32::from(self.gloss_level()) / 255.0;
            let gloss_stops = [
                GradientStop::new(0.0, Color::WHITE.with_alpha(gloss_alpha)),
                GradientStop::new(0.25, Color::WHITE.with_alpha(0.0)),
            ];
            c.fill_rect_gradient(
                card_rect,
                (card_rect.left, card_rect.top),
                (card_rect.left, card_rect.bottom),
                &gloss_stops,
            );

            // 5. Card content clipped to the card's rounded corners, matching
            //    C# GlassCard's rounded ContentPresenter clip.
            draw_content(c, card_rect);
        });

        // 6. Crisp 1.2-DIP white rim around the card edge.
        if self.rim_opacity > 0.001 {
            let half = RIM_THICKNESS / 2.0;
            let rim_rect = Rect::new(
                card_rect.left + half,
                card_rect.top + half,
                card_rect.right - half,
                card_rect.bottom - half,
            );
            canvas.draw_rounded_rect(
                rim_rect,
                (radius - half).max(0.0),
                Color::WHITE.with_alpha(self.rim_opacity),
                RIM_THICKNESS,
            );
        }

        self.current_tint = applied_tint;
        applied_tint
    }

    fn get_or_build_shadow(&mut self, card_w: f32, card_h: f32) -> &CachedShadow {
        let key = ShadowKey {
            width: card_w.round().max(1.0) as u32,
            height: card_h.round().max(1.0) as u32,
            radius_tenths: (self.corner_radius * 10.0).round() as i32,
            opacity_milli: (self.shadow_opacity * 1000.0).round() as i32,
        };
        if self
            .shadow_cache
            .as_ref()
            .is_some_and(|cached| cached.key == key)
        {
            return self.shadow_cache.as_ref().expect("just checked");
        }
        let built = build_shadow_mask(key, self.corner_radius, self.shadow_opacity);
        self.shadow_cache = Some(built);
        self.shadow_cache.as_ref().expect("just stored")
    }
}

trait GradientRectExt {
    fn fill_rect_gradient(
        &mut self,
        rect: Rect,
        start: (f32, f32),
        end: (f32, f32),
        stops: &[GradientStop],
    );
}

impl GradientRectExt for Canvas<'_> {
    fn fill_rect_gradient(
        &mut self,
        rect: Rect,
        start: (f32, f32),
        end: (f32, f32),
        stops: &[GradientStop],
    ) {
        self.fill_rounded_rect_brush(rect, 0.0, &Brush::LinearGradient { start, end, stops });
    }
}

fn tint_to_color(c: TintColor) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

/// Generates a premultiplied BGRA soft shadow bitmap for a rounded rectangle
/// (`key.width x key.height` DIPs) inside a buffer padded by [`SHADOW_MARGIN`]
/// on all four sides, shifted downward by [`SHADOW_OFFSET_Y`] DIPs, and
/// softened with three separable box-blur passes.
fn build_shadow_mask(key: ShadowKey, corner_radius: f32, opacity: f32) -> CachedShadow {
    let margin = SHADOW_MARGIN as u32;
    let total_w = (key.width + 2 * margin) as usize;
    let total_h = (key.height + 2 * margin) as usize;
    let mut alpha = vec![0.0f32; total_w * total_h];

    let rx0 = margin as f32;
    let ry0 = margin as f32 + SHADOW_OFFSET_Y;
    let rx1 = rx0 + key.width as f32;
    let ry1 = ry0 + key.height as f32;
    let r = corner_radius
        .max(0.0)
        .min(key.width as f32 / 2.0)
        .min(key.height as f32 / 2.0);

    // Rasterize the rounded-rectangle silhouette with smooth 1-pixel SDF AA.
    for y in 0..total_h {
        let py = y as f32 + 0.5;
        let row_offset = y * total_w;
        for x in 0..total_w {
            let px = x as f32 + 0.5;
            let cov = rounded_rect_coverage(px, py, rx0, ry0, rx1, ry1, r);
            alpha[row_offset + x] = cov;
        }
    }

    // Three separable horizontal + vertical running-sum box-blur passes.
    let mut scratch = vec![0.0f32; total_w * total_h];
    for _ in 0..3 {
        box_blur_horizontal(
            &alpha,
            &mut scratch,
            total_w,
            total_h,
            SHADOW_BLUR_PASS_RADIUS,
        );
        box_blur_vertical(
            &scratch,
            &mut alpha,
            total_w,
            total_h,
            SHADOW_BLUR_PASS_RADIUS,
        );
    }

    let opacity = opacity.clamp(0.0, 1.0);
    let (sr, sg, sb) = SHADOW_COLOR_RGB;
    let mut pixels = vec![0u8; total_w * total_h * 4];
    for (i, &cov) in alpha.iter().enumerate() {
        let a = (cov * opacity).clamp(0.0, 1.0);
        let a_byte = (a * 255.0).round() as u8;
        let offset = i * 4;
        // Premultiplied BGRA.
        pixels[offset] = (f32::from(sb) * a).round() as u8;
        pixels[offset + 1] = (f32::from(sg) * a).round() as u8;
        pixels[offset + 2] = (f32::from(sr) * a).round() as u8;
        pixels[offset + 3] = a_byte;
    }

    CachedShadow {
        key,
        width: total_w as u32,
        height: total_h as u32,
        pixels,
    }
}

fn rounded_rect_coverage(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5 - r;
    let hy = (y1 - y0) * 0.5 - r;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    let dist = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - r;
    (0.5 - dist).clamp(0.0, 1.0)
}

fn box_blur_horizontal(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let kernel = (2 * radius + 1) as f32;
    let inv = 1.0 / kernel;
    for y in 0..h {
        let row = y * w;
        let mut sum = 0.0f32;
        for dx in 0..=radius {
            let x = dx.min(w - 1);
            sum += src[row + x];
        }
        // Out-of-bounds left pixels are 0 (transparent outside the window).
        for x in 0..w {
            dst[row + x] = sum * inv;
            let add_x = x + radius + 1;
            if add_x < w {
                sum += src[row + add_x];
            }
            if x >= radius {
                sum -= src[row + x - radius];
            }
        }
    }
}

fn box_blur_vertical(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let kernel = (2 * radius + 1) as f32;
    let inv = 1.0 / kernel;
    for x in 0..w {
        let mut sum = 0.0f32;
        for dy in 0..=radius {
            let y = dy.min(h - 1);
            sum += src[y * w + x];
        }
        for y in 0..h {
            dst[y * w + x] = sum * inv;
            let add_y = y + radius + 1;
            if add_y < h {
                sum += src[add_y * w + x];
            }
            if y >= radius {
                sum -= src[(y - radius) * w + x];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gf_core::glass::FrostSettings;
    use gf_core::model::AppSettings;
    use windows::Win32::UI::WindowsAndMessaging::{WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW};

    use super::*;
    use crate::window::{LayeredWindow, WindowHandler, WindowOptions};

    fn solid_bgra(w: i32, h: i32, b: u8, g: u8, r: u8) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for px in buf.as_chunks_mut::<4>().0 {
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 255;
        }
        buf
    }

    struct CardPainter {
        card: GlassCard,
        card_on_screen: RectInt,
        last_tint: Option<GlassTint>,
    }

    impl WindowHandler for CardPainter {
        fn paint(&mut self, canvas: &mut Canvas<'_>) {
            let (w, h) = canvas.size_dips();
            let rect = GlassCard::card_rect(w, h);
            self.last_tint = self
                .card
                .paint(canvas, rect, self.card_on_screen, |_, _| {});
        }
    }

    #[test]
    fn glass_card_draws_frosted_backdrop_gloss_rim_and_soft_shadow() {
        let snap_pixels = solid_bgra(400, 300, 220, 140, 60);
        let snap = BackdropSnapshot::from_pixels(
            &snap_pixels,
            400,
            300,
            RectInt::new(0, 0, 400, 300),
            1.0,
            FrostSettings::DEFAULT_BLUR_RADIUS,
            false,
        );

        let mut card = GlassCard::new();
        card.set_backdrop(Some(snap));

        let win_w = 240.0 + 2.0 * SHADOW_MARGIN;
        let win_h = 180.0 + 2.0 * SHADOW_MARGIN;
        let mut options = WindowOptions::new("glass-card-test", 20_000, 20_000, win_w, win_h);
        options.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let window = LayeredWindow::new(
            options,
            CardPainter {
                card,
                card_on_screen: RectInt::new(50, 50, 240, 180),
                last_tint: None,
            },
        )
        .unwrap();

        let scale = window.dpi() as f32 / 96.0;
        let px = |dip: f32| (dip * scale).round() as u32;

        // Top-left corner of the window is outside the shadow reach -> clear.
        assert_eq!(window.alpha_at(0, 0), Some(0));

        // Shadow exists below the bottom edge of the card.
        let shadow_below = window
            .alpha_at(px(win_w / 2.0), px(SHADOW_MARGIN + 180.0 + 10.0))
            .unwrap();
        assert!(
            shadow_below > 15 && shadow_below < 130,
            "expected soft shadow below card, got alpha {shadow_below}"
        );

        // Inside the card is fully opaque glass (backdrop + scrim + tint + gloss).
        let center = window.pixel_bgra(px(win_w / 2.0), px(win_h / 2.0)).unwrap();
        assert_eq!(center[3], 255);
        // Top of the card is brighter than the centre because of the top gloss.
        let top = window
            .pixel_bgra(px(win_w / 2.0), px(SHADOW_MARGIN + 4.0))
            .unwrap();
        assert_eq!(top[3], 255);
        assert!(
            top[2] > center[2] || top[1] > center[1],
            "top gloss should lift top brightness ({top:?} vs {center:?})"
        );
    }

    #[test]
    fn glass_card_falls_back_to_solid_panel_when_snapshot_absent_or_outside() {
        let mut dark_card = GlassCard::new();
        let appearance = GlassAppearance::from_settings(&AppSettings::default());
        dark_card.apply_appearance(&appearance, false, false);

        let win_w = 200.0 + 2.0 * SHADOW_MARGIN;
        let win_h = 140.0 + 2.0 * SHADOW_MARGIN;
        let mut options = WindowOptions::new("solid-dark-test", 20_000, 20_000, win_w, win_h);
        options.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let dark_win = LayeredWindow::new(
            options,
            CardPainter {
                card: dark_card,
                card_on_screen: RectInt::new(0, 0, 200, 140),
                last_tint: None,
            },
        )
        .unwrap();

        let scale = dark_win.dpi() as f32 / 96.0;
        let px = |dip: f32| (dip * scale).round() as u32;
        let dark_center = dark_win
            .pixel_bgra(px(win_w / 2.0), px(win_h / 2.0))
            .unwrap();
        assert_eq!(dark_center[3], 255);
        // Solid dark panel (#1A2B52 -> #101B36): deep navy blue.
        assert!(
            dark_center[0] > dark_center[2] && dark_center[2] < 45,
            "expected deep navy solid dark panel, got BGRA {dark_center:?}"
        );

        // Light solid panel (#F4F8FF -> #DCE8FA) when card lies outside snapshot area.
        let snap_pixels = solid_bgra(200, 200, 0, 0, 0);
        let snap = BackdropSnapshot::from_pixels(
            &snap_pixels,
            200,
            200,
            RectInt::new(0, 0, 200, 200),
            1.0,
            FrostSettings::DEFAULT_BLUR_RADIUS,
            false,
        );
        let mut light_card = GlassCard::new();
        light_card.apply_appearance(&appearance, true, false);
        light_card.set_backdrop(Some(snap));
        let mut light_opts = WindowOptions::new("solid-light-test", 20_000, 20_000, win_w, win_h);
        light_opts.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let light_win = LayeredWindow::new(
            light_opts,
            CardPainter {
                card: light_card,
                // Outside the 0..200 snapshot -> falls back to light solid panel.
                card_on_screen: RectInt::new(500, 500, 200, 140),
                last_tint: None,
            },
        )
        .unwrap();

        let light_center = light_win
            .pixel_bgra(px(win_w / 2.0), px(win_h / 2.0))
            .unwrap();
        assert_eq!(light_center[3], 255);
        assert!(
            light_center[0] > 230 && light_center[1] > 220 && light_center[2] > 210,
            "expected pale solid light panel, got BGRA {light_center:?}"
        );
    }

    #[test]
    fn shadow_mask_is_cached_and_rebuilt_only_when_parameters_change() {
        let mut card = GlassCard::new();
        let a_ptr = card.get_or_build_shadow(200.0, 160.0).pixels.as_ptr();
        let b_ptr = card.get_or_build_shadow(200.0, 160.0).pixels.as_ptr();
        assert_eq!(
            a_ptr, b_ptr,
            "identical dimensions should reuse cached shadow"
        );

        card.set_corner_radius(16.0);
        let key_after = card.get_or_build_shadow(200.0, 160.0).key;
        assert_eq!(key_after.radius_tenths, 160);
    }
}
