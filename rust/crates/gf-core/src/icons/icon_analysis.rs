//! Port of `Icons/IconAnalysis.cs`.
//!
//! Works out what a 256 px icon from the shell really contains: whether its
//! alpha is straight or premultiplied, the solid part worth keeping, how soft
//! its edge is, and whether the shell had to pad or upscale a small picture.

use crate::layout::RectInt;

/// What a 256 px icon from the shell really contains. Pure pixel maths, so it
/// can be unit tested.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconAnalysis {
    /// True when colour isn't premultiplied. The shell returns both kinds.
    pub is_straight_alpha: bool,
    /// The solid part of the icon, ignoring faint frames and shadows. Empty if
    /// nothing is solid.
    pub content: RectInt,
    /// Typical width in pixels of the icon's soft edge. Crisp artwork is 1 or 2.
    pub edge_softness: f64,
    /// True when the art is small and sits in the middle of an empty canvas.
    pub is_padded: bool,
    /// True when the app ships no large artwork, so the shell had to pad or
    /// upscale it.
    pub is_low_resolution: bool,
}

impl IconAnalysis {
    const SOLID_ALPHA: u8 = 128;
    const EDGE_ALPHA_LOW: u8 = 24;
    const EDGE_ALPHA_HIGH: u8 = 232;
    const EDGE_ROW_STEP: i32 = 4;

    // Measured on 76 real icons: every 256 px original scored under 4, every
    // upscaled one 5 or more.
    const SOFT_EDGE_THRESHOLD: f64 = 4.0;
    const PADDED_FRACTION: f64 = 0.45;

    /// Analyses top-down BGRA pixels with no padding between rows.
    ///
    /// # Panics
    ///
    /// Panics when the width or height is not positive or `bgra` is smaller
    /// than `width * height * 4`, like C#'s `ArgumentOutOfRangeException` /
    /// `ArgumentException`.
    pub fn analyze(bgra: &[u8], width: i32, height: i32) -> Self {
        assert!(width > 0, "width must be positive");
        assert!(height > 0, "height must be positive");
        assert!(
            bgra.len() >= width as usize * height as usize * 4,
            "Pixel buffer is smaller than the stated size."
        );

        let mut straight = false;
        let mut min_x = width;
        let mut min_y = height;
        let mut max_x = -1i32;
        let mut max_y = -1i32;

        let mut i = 0usize;
        for y in 0..height {
            for x in 0..width {
                let a = bgra[i + 3];
                if bgra[i] > a || bgra[i + 1] > a || bgra[i + 2] > a {
                    straight = true;
                }
                if a >= Self::SOLID_ALPHA {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
                i += 4;
            }
        }

        let content = if max_x < 0 {
            RectInt::default()
        } else {
            RectInt::new(min_x, min_y, max_x - min_x + 1, max_y - min_y + 1)
        };
        let softness = median_edge_width(bgra, width, height);
        let padded = max_x >= 0
            && f64::from(content.width.max(content.height))
                <= f64::from(width.max(height)) * Self::PADDED_FRACTION;

        Self {
            is_straight_alpha: straight,
            content,
            edge_softness: softness,
            is_padded: padded,
            is_low_resolution: padded || softness >= Self::SOFT_EDGE_THRESHOLD,
        }
    }
}

fn median_edge_width(bgra: &[u8], width: i32, height: i32) -> f64 {
    let mut widths: Vec<i32> = Vec::new();
    let mut y = 0;
    while y < height {
        let mut start = -1i32;
        for x in 0..width {
            let a = bgra[((y * width + x) * 4 + 3) as usize];
            let on_edge =
                (IconAnalysis::EDGE_ALPHA_LOW..=IconAnalysis::EDGE_ALPHA_HIGH).contains(&a);
            if on_edge && start < 0 {
                start = x;
            } else if !on_edge && start >= 0 {
                widths.push(x - start);
                start = -1;
            }
        }
        y += IconAnalysis::EDGE_ROW_STEP;
    }

    if widths.is_empty() {
        return 0.0;
    }
    widths.sort_unstable();
    widths[widths.len() / 2] as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: i32 = 64;

    fn canvas(pixel: impl Fn(i32, i32) -> (u8, u8)) -> Vec<u8> {
        let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let (c, a) = pixel(x, y);
                let i = ((y * SIZE + x) * 4) as usize;
                px[i] = c;
                px[i + 1] = c;
                px[i + 2] = c;
                px[i + 3] = a;
            }
        }
        px
    }

    fn analyze(px: &[u8]) -> IconAnalysis {
        IconAnalysis::analyze(px, SIZE, SIZE)
    }

    // A square whose edge fades from clear to solid over the given number of pixels.
    fn square(margin: i32, fade: i32) -> Vec<u8> {
        canvas(|x, y| {
            let inset = x.min(y).min(SIZE - 1 - x).min(SIZE - 1 - y) - margin;
            if inset < 0 {
                return (0, 0);
            }
            let a = if inset >= fade {
                255
            } else {
                (255 * (inset + 1) / (fade + 1)) as u8
            };
            (a, a)
        })
    }

    // ----- IconAnalysisTests -----

    #[test]
    fn crisp_full_size_artwork_is_not_low_resolution() {
        let result = analyze(&square(2, 1));
        assert!(!result.is_padded);
        assert!(!result.is_low_resolution);
        assert!((0.0..=2.0).contains(&result.edge_softness));
    }

    #[test]
    fn upscaled_artwork_with_soft_edges_is_low_resolution() {
        let result = analyze(&square(2, 6));
        assert!(!result.is_padded);
        assert!(result.is_low_resolution);
    }

    #[test]
    fn small_art_in_an_empty_canvas_is_padded_and_low_resolution() {
        let result = analyze(&square(22, 1));
        assert!(result.is_padded);
        assert!(result.is_low_resolution);
    }

    #[test]
    fn content_ignores_a_faint_frame_around_the_art() {
        // This is what the shell returns for some small icons: art in the middle, faint square around it.
        let px = canvas(|x, y| {
            let frame = x == 0 || y == 0 || x == SIZE - 1 || y == SIZE - 1;
            let art = (26..38).contains(&x) && (26..38).contains(&y);
            if art {
                (200, 255)
            } else if frame {
                (20, 30)
            } else {
                (0, 0)
            }
        });

        let result = analyze(&px);
        assert_eq!(result.content.left, 26);
        assert_eq!(result.content.top, 26);
        assert_eq!(result.content.width, 12);
        assert_eq!(result.content.height, 12);
        assert!(result.is_padded);
    }

    #[test]
    fn colour_above_alpha_means_straight_alpha() {
        assert!(analyze(&canvas(|_, _| (200, 100))).is_straight_alpha);
    }

    #[test]
    fn colour_at_or_below_alpha_is_treated_as_premultiplied() {
        assert!(!analyze(&canvas(|_, _| (100, 100))).is_straight_alpha);
        assert!(!analyze(&canvas(|_, _| (0, 0))).is_straight_alpha);
    }

    #[test]
    fn fully_opaque_image_is_not_padded_or_soft() {
        let result = analyze(&canvas(|x, _| ((x * 4) as u8, 255)));
        assert_eq!(result.content.width, SIZE);
        assert_eq!(result.edge_softness, 0.0);
        assert!(!result.is_low_resolution);
    }

    #[test]
    fn empty_image_has_no_content() {
        let result = analyze(&canvas(|_, _| (0, 0)));
        assert_eq!(result.content, RectInt::default());
        assert!(!result.is_padded);
    }

    #[test]
    #[should_panic(expected = "Pixel buffer is smaller")]
    fn buffer_too_small_is_rejected() {
        IconAnalysis::analyze(&[0u8; 10], SIZE, SIZE);
    }

    // ----- Extras -----

    #[test]
    #[should_panic(expected = "width must be positive")]
    fn non_positive_dimensions_are_rejected() {
        IconAnalysis::analyze(&[], 0, SIZE);
    }
}
