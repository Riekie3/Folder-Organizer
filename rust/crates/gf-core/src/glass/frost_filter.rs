//! Port of `Glass/FrostFilter.cs`.
//!
//! Controls how a screen capture is turned into frosted glass: shrink to a
//! small copy, box-blur it and saturate it. Pure image maths; touches no
//! Windows API.

/// Controls how a screen capture is turned into frosted glass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrostSettings {
    /// Source pixels per output pixel. Larger is faster and softer.
    pub downsample: i32,
    /// Box blur radius, in output pixels.
    pub blur_radius: i32,
    /// Box blur passes. Three passes look close to a Gaussian.
    pub blur_passes: i32,
    /// 1 keeps colours as they are; above 1 makes them stronger.
    pub saturation: f64,
}

impl FrostSettings {
    /// The blur radius the reference look was tuned with.
    pub const DEFAULT_BLUR_RADIUS: i32 = 3;

    pub const fn new(downsample: i32, blur_radius: i32, blur_passes: i32, saturation: f64) -> Self {
        Self {
            downsample,
            blur_radius,
            blur_passes,
            saturation,
        }
    }

    /// The default look, scaled so the blur has the same on-screen size at any
    /// display scale. At 125 % this is a downsample of 8, the value tuned
    /// against the reference image.
    ///
    /// C#'s optional `blurRadius = DefaultBlurRadius` is passed through
    /// [`FrostSettings::for_scale_with_blur`], which this calls with the default.
    pub fn for_scale(dpi_scale: f64) -> Self {
        Self::for_scale_with_blur(dpi_scale, Self::DEFAULT_BLUR_RADIUS)
    }

    /// [`FrostSettings::for_scale`] with a chosen blur radius (C#'
    /// `ForScale(dpiScale, blurRadius)`).
    pub fn for_scale_with_blur(dpi_scale: f64, blur_radius: i32) -> Self {
        Self {
            downsample: ((6.4 * dpi_scale).round_ties_even() as i32).max(2),
            blur_radius: blur_radius.max(0),
            blur_passes: 3,
            saturation: 1.25,
        }
    }
}

/// A small, blurred copy of part of the screen. Pixels are BGRA, top-down,
/// alpha 255.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrostedImage {
    pixels: Vec<u8>,
    width: i32,
    height: i32,
}

impl FrostedImage {
    pub fn new(pixels: Vec<u8>, width: i32, height: i32) -> Self {
        Self {
            pixels,
            width,
            height,
        }
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn stride(&self) -> i32 {
        self.width * 4
    }

    /// True when every pixel is black. A failed or protected capture looks
    /// like this, so callers use the solid panel instead of showing a black
    /// card.
    pub fn is_blank(&self) -> bool {
        self.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[0] <= 1 && px[1] <= 1 && px[2] <= 1)
    }
}

/// Pure image maths for snapshot glass: shrink, blur, saturate. Touches no
/// Windows API.
pub struct FrostFilter;

impl FrostFilter {
    const SPARSE_SAMPLING_FROM: i32 = 6;

    /// Blurs a BGRA capture. `bgra` rows are `stride` bytes apart and each row
    /// holds `width` pixels.
    ///
    /// # Panics
    ///
    /// Panics when the width, height or stride is invalid or `bgra` is smaller
    /// than the stated size, like C#'s `ArgumentOutOfRangeException` /
    /// `ArgumentException`.
    pub fn apply(
        bgra: &[u8],
        width: i32,
        height: i32,
        stride: i32,
        settings: FrostSettings,
    ) -> FrostedImage {
        assert!(width > 0, "width must be positive");
        assert!(height > 0, "height must be positive");
        assert!(stride >= width * 4, "stride must hold a whole row");
        assert!(
            bgra.len() >= stride as usize * (height as usize - 1) + width as usize * 4,
            "Pixel buffer is smaller than the stated size."
        );

        let factor = settings.downsample.max(1);
        let out_w = (width / factor).max(1);
        let out_h = (height / factor).max(1);

        // Interleaved BGR while filtering; alpha is only needed in the result.
        let mut bgr = vec![0u8; out_w as usize * out_h as usize * 3];
        downsample(bgra, width, height, stride, &mut bgr, out_w, out_h);

        if settings.blur_radius > 0 && settings.blur_passes > 0 {
            let mut scratch = vec![0u8; bgr.len()];
            for _ in 0..settings.blur_passes {
                box_blur_horizontal(&bgr, &mut scratch, out_w, out_h, settings.blur_radius);
                box_blur_vertical(&scratch, &mut bgr, out_w, out_h, settings.blur_radius);
            }
        }

        let mut result = vec![0u8; out_w as usize * out_h as usize * 4];
        write_saturated(&bgr, &mut result, settings.saturation);
        FrostedImage::new(result, out_w, out_h)
    }
}

fn downsample(
    src: &[u8],
    width: i32,
    height: i32,
    stride: i32,
    dst: &mut [u8],
    out_w: i32,
    out_h: i32,
) {
    // Above this size, every second pixel each way gives the same result once
    // blurred, in a quarter of the reads.
    let step = if width / out_w >= FrostFilter::SPARSE_SAMPLING_FROM {
        2
    } else {
        1
    };

    // Each output pixel averages its share of the source, so no edge pixels are
    // dropped when the size doesn't divide evenly and the image still lines up
    // with the screen.
    let mut x_edges = vec![0i32; out_w as usize + 1];
    for (x, edge) in x_edges.iter_mut().enumerate() {
        *edge = (x as i64 * width as i64 / out_w as i64) as i32;
    }

    let mut d = 0usize;
    for oy in 0..out_h {
        let y0 = (oy as i64 * height as i64 / out_h as i64) as i32;
        let y1 = ((oy + 1) as i64 * height as i64 / out_h as i64) as i32;
        for ox in 0..out_w {
            let x0 = x_edges[ox as usize] as usize;
            let x1 = x_edges[ox as usize + 1] as usize;
            let mut b = 0i32;
            let mut g = 0i32;
            let mut r = 0i32;
            let mut count = 0i32;
            let mut y = y0;
            while y < y1 {
                let row_start = y as usize * stride as usize + x0 * 4;
                let row_len = (x1 - x0) * 4;
                let row = &src[row_start..row_start + row_len];
                let mut i = 0usize;
                while i < row.len() {
                    b += row[i] as i32;
                    g += row[i + 1] as i32;
                    r += row[i + 2] as i32;
                    count += 1;
                    i += 4 * step as usize;
                }
                y += step;
            }
            let half = count / 2;
            dst[d] = ((b + half) / count) as u8;
            d += 1;
            dst[d] = ((g + half) / count) as u8;
            d += 1;
            dst[d] = ((r + half) / count) as u8;
            d += 1;
        }
    }
}

// Running-sum box blur. Cost doesn't grow with the radius; edge pixels repeat
// outward.
fn box_blur_horizontal(src: &[u8], dst: &mut [u8], w: i32, h: i32, radius: i32) {
    let window = radius * 2 + 1;
    let half = window / 2;
    for y in 0..h {
        let row_start = y * w * 3;
        for c in 0..3 {
            let first = row_start + c;
            let last = first + (w - 1) * 3;
            let mut sum = src[first as usize] as i32 * (radius + 1);
            for i in 1..=radius {
                sum += src[(first + i * 3).min(last) as usize] as i32;
            }

            let mut o = first;
            for x in 0..w {
                dst[o as usize] = ((sum + half) / window) as u8;
                sum += src[(first + (x + radius + 1) * 3).min(last) as usize] as i32;
                sum -= src[(first + (x - radius) * 3).max(first) as usize] as i32;
                o += 3;
            }
        }
    }
}

fn box_blur_vertical(src: &[u8], dst: &mut [u8], w: i32, h: i32, radius: i32) {
    let window = radius * 2 + 1;
    let half = window / 2;
    let row_bytes = w * 3;
    for x in 0..row_bytes {
        let first = x;
        let last = x + (h - 1) * row_bytes;
        let mut sum = src[first as usize] as i32 * (radius + 1);
        for i in 1..=radius {
            sum += src[(first + i * row_bytes).min(last) as usize] as i32;
        }

        let mut o = first;
        for y in 0..h {
            dst[o as usize] = ((sum + half) / window) as u8;
            sum += src[(first + (y + radius + 1) * row_bytes).min(last) as usize] as i32;
            sum -= src[(first + (y - radius) * row_bytes).max(first) as usize] as i32;
            o += row_bytes;
        }
    }
}

fn write_saturated(bgr: &[u8], bgra: &mut [u8], saturation: f64) {
    let sat = (saturation * 256.0).round_ties_even() as i32;
    let mut o = 0usize;
    let mut i = 0usize;
    while i < bgr.len() {
        let b = bgr[i] as i32;
        let g = bgr[i + 1] as i32;
        let r = bgr[i + 2] as i32;
        let luma = (114 * b + 587 * g + 299 * r + 500) / 1000;
        bgra[o] = clamp_byte(luma + (((b - luma) * sat) >> 8));
        bgra[o + 1] = clamp_byte(luma + (((g - luma) * sat) >> 8));
        bgra[o + 2] = clamp_byte(luma + (((r - luma) * sat) >> 8));
        bgra[o + 3] = 255;
        i += 3;
        o += 4;
    }
}

fn clamp_byte(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_BLUR: FrostSettings = FrostSettings::new(4, 0, 0, 1.0);

    fn solid_with_stride(w: i32, h: i32, b: u8, g: u8, r: u8, stride: i32) -> Vec<u8> {
        let mut px = vec![0u8; (stride * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = (y * stride + x * 4) as usize;
                px[i] = b;
                px[i + 1] = g;
                px[i + 2] = r;
                px[i + 3] = 0; // alpha is undefined in a capture
            }
        }
        px
    }

    fn solid(w: i32, h: i32, b: u8, g: u8, r: u8) -> Vec<u8> {
        solid_with_stride(w, h, b, g, r, w * 4)
    }

    fn blue(img: &FrostedImage, x: i32, y: i32) -> u8 {
        img.pixels()[((y * img.width() + x) * 4) as usize]
    }

    fn mean_blue(img: &FrostedImage) -> f64 {
        let sum: u32 = img.pixels().iter().step_by(4).map(|&v| v as u32).sum();
        sum as f64 / (img.width() * img.height()) as f64
    }

    #[test]
    fn output_size_is_the_source_divided_by_the_downsample() {
        let img = FrostFilter::apply(
            &solid(1920, 1080, 10, 20, 30),
            1920,
            1080,
            1920 * 4,
            FrostSettings::for_scale(1.25),
        );
        assert_eq!(img.width(), 240);
        assert_eq!(img.height(), 135);
        assert_eq!(img.pixels().len(), 240 * 135 * 4);
    }

    #[test]
    fn image_smaller_than_the_downsample_still_produces_a_pixel() {
        let img = FrostFilter::apply(
            &solid(3, 2, 10, 20, 30),
            3,
            2,
            12,
            FrostSettings::new(8, 3, 3, 1.0),
        );
        assert_eq!(img.width(), 1);
        assert_eq!(img.height(), 1);
        assert_eq!(img.pixels()[0], 10);
    }

    #[test]
    fn solid_colour_stays_exactly_the_same_through_blur() {
        let img = FrostFilter::apply(
            &solid(160, 90, 37, 121, 201),
            160,
            90,
            640,
            FrostSettings::new(8, 3, 3, 1.0),
        );
        for px in img.pixels().as_chunks::<4>().0 {
            assert_eq!(px[0], 37);
            assert_eq!(px[1], 121);
            assert_eq!(px[2], 201);
            assert_eq!(px[3], 255);
        }
    }

    #[test]
    fn downsample_averages_each_block() {
        // Left half of each 4 px block is 0, right half is 200.
        let mut px = solid(8, 4, 0, 0, 0);
        for y in 0..4 {
            for x in 0..8 {
                px[((y * 8 + x) * 4) as usize] = if x % 4 >= 2 { 200 } else { 0 };
            }
        }

        let img = FrostFilter::apply(&px, 8, 4, 32, NO_BLUR);
        assert_eq!(blue(&img, 0, 0), 100);
        assert_eq!(blue(&img, 1, 0), 100);
    }

    #[test]
    fn stride_larger_than_the_row_is_respected() {
        let (w, h, stride) = (8, 8, 8 * 4 + 16);
        let mut px = solid_with_stride(w, h, 50, 60, 70, stride);
        // Padding bytes hold junk that must not reach the output.
        for y in 0..h {
            for i in (w * 4)..stride {
                px[(y * stride + i) as usize] = 255;
            }
        }

        let img = FrostFilter::apply(&px, w, h, stride, NO_BLUR);
        for px in img.pixels().as_chunks::<4>().0 {
            assert_eq!(px[0], 50);
        }
    }

    #[test]
    fn edges_that_do_not_divide_evenly_are_still_counted() {
        // 10 px wide at a downsample of 4 gives 2 output pixels covering 5 px each.
        let mut px = solid(10, 4, 0, 0, 0);
        for y in 0..4 {
            px[((y * 10 + 9) * 4) as usize] = 250;
        }

        let img = FrostFilter::apply(&px, 10, 4, 40, NO_BLUR);
        assert_eq!(img.width(), 2);
        assert_eq!(blue(&img, 0, 0), 0);
        assert_eq!(blue(&img, 1, 0), 50);
    }

    #[test]
    fn blur_spreads_a_bright_spot_and_keeps_its_total_brightness() {
        let (w, h) = (41, 41);
        let mut px = solid(w, h, 0, 0, 0);
        px[((20 * w + 20) * 4) as usize] = 255;

        let settings = FrostSettings::new(1, 2, 1, 1.0);
        let blurred = FrostFilter::apply(&px, w, h, w * 4, settings);

        assert!(blue(&blurred, 20, 20) < 255);
        assert!(blue(&blurred, 22, 22) > 0);
        assert_eq!(blue(&blurred, 26, 20), 0);

        // 255 spread over a 5x5 box is 10.2 per pixel.
        assert_eq!(blue(&blurred, 20, 20), 10);
    }

    #[test]
    fn blur_does_not_darken_or_brighten_a_gradient_on_average() {
        let (w, h) = (200, 100);
        let mut px = solid(w, h, 0, 0, 0);
        for y in 0..h {
            for x in 0..w {
                px[((y * w + x) * 4) as usize] = (x * 255 / (w - 1)) as u8;
            }
        }

        let img = FrostFilter::apply(&px, w, h, w * 4, FrostSettings::new(4, 3, 3, 1.0));
        let mean = mean_blue(&img);
        assert!((126.5..=128.5).contains(&mean), "mean {mean}");
    }

    #[test]
    fn saturation_of_one_changes_nothing() {
        let img = FrostFilter::apply(&solid(8, 8, 40, 90, 210), 8, 8, 32, NO_BLUR);
        let px = img.pixels();
        assert_eq!(px[0], 40);
        assert_eq!(px[1], 90);
        assert_eq!(px[2], 210);
    }

    #[test]
    fn saturation_leaves_greys_alone() {
        let img = FrostFilter::apply(
            &solid(8, 8, 128, 128, 128),
            8,
            8,
            32,
            FrostSettings {
                saturation: 1.5,
                ..NO_BLUR
            },
        );
        let px = img.pixels();
        assert_eq!(px[0], 128);
        assert_eq!(px[1], 128);
        assert_eq!(px[2], 128);
    }

    #[test]
    fn saturation_pushes_colours_apart_and_clamps() {
        let img = FrostFilter::apply(
            &solid(8, 8, 40, 90, 250),
            8,
            8,
            32,
            FrostSettings {
                saturation: 1.5,
                ..NO_BLUR
            },
        );
        let px = img.pixels();
        assert!(px[0] < 40);
        assert_eq!(px[2], 255);
    }

    #[test]
    fn large_downsample_matches_a_full_average_once_blurred() {
        // Above a downsample of 6 only every second source pixel is read.
        // Text-like detail must not show through.
        let (w, h) = (320, 200);
        let mut px = solid(w, h, 0, 0, 0);
        for y in 0..h {
            for x in 0..w {
                let bump = if x % 7 == 0 && y % 5 == 0 { 60 } else { 0 };
                px[((y * w + x) * 4) as usize] = ((x * 255 / (w - 1) + bump) % 256) as u8;
            }
        }

        let sparse = FrostFilter::apply(&px, w, h, w * 4, FrostSettings::new(8, 3, 3, 1.0));
        let full = FrostFilter::apply(&px, w, h, w * 4, FrostSettings::new(5, 3, 3, 1.0));

        let sparse_mean = mean_blue(&sparse);
        let full_mean = mean_blue(&full);
        assert!(
            (full_mean - 3.0..=full_mean + 3.0).contains(&sparse_mean),
            "sparse {sparse_mean}, full {full_mean}"
        );
    }

    #[test]
    #[should_panic(expected = "Pixel buffer is smaller")]
    fn buffer_too_small_is_rejected() {
        FrostFilter::apply(&[0u8; 10], 8, 8, 32, NO_BLUR);
    }

    #[test]
    fn downsample_scales_with_the_display() {
        for (scale, expected) in [(1.0, 6), (1.25, 8), (1.5, 10), (2.0, 13)] {
            assert_eq!(
                FrostSettings::for_scale(scale).downsample,
                expected,
                "scale {scale}"
            );
        }
    }

    #[test]
    fn black_capture_counts_as_blank() {
        let black = FrostFilter::apply(&solid(16, 16, 0, 0, 0), 16, 16, 64, NO_BLUR);
        let dark = FrostFilter::apply(&solid(16, 16, 8, 8, 8), 16, 16, 64, NO_BLUR);
        assert!(black.is_blank());
        assert!(!dark.is_blank());
    }

    #[test]
    fn blur_radius_can_be_chosen_and_the_default_is_unchanged() {
        assert_eq!(
            FrostSettings::DEFAULT_BLUR_RADIUS,
            FrostSettings::for_scale(1.25).blur_radius
        );
        assert_eq!(5, FrostSettings::for_scale_with_blur(1.25, 5).blur_radius);
        assert_eq!(0, FrostSettings::for_scale_with_blur(1.25, -2).blur_radius);
        assert_eq!(
            FrostSettings::for_scale(1.25).downsample,
            FrostSettings::for_scale_with_blur(1.25, 5).downsample
        );
    }

    #[test]
    fn finishing_from_a_half_size_copy_gives_the_same_size_as_one_step() {
        // Settings keeps a half-size copy so the blur can change while the
        // window is open.
        let mut px = vec![0u8; 640 * 360 * 4];
        for i in (0..px.len()).step_by(4) {
            px[i] = (i % 251) as u8;
            px[i + 1] = 90;
            px[i + 2] = 200;
            px[i + 3] = 255;
        }

        let direct = FrostFilter::apply(&px, 640, 360, 640 * 4, FrostSettings::new(8, 3, 3, 1.25));
        let half = FrostFilter::apply(&px, 640, 360, 640 * 4, FrostSettings::new(4, 0, 0, 1.0));
        let finished = FrostFilter::apply(
            half.pixels(),
            half.width(),
            half.height(),
            half.stride(),
            FrostSettings::new(2, 3, 3, 1.25),
        );

        assert_eq!(direct.width(), finished.width());
        assert_eq!(direct.height(), finished.height());
    }

    #[test]
    fn blank_ignores_dark_pixels_above_the_capture_noise_floor() {
        // Pixels up to 1 are treated as black, like a failed capture.
        let img = FrostedImage::new(vec![1, 1, 1, 0, 0, 1, 0, 0], 2, 1);
        assert!(img.is_blank());
        let img = FrostedImage::new(vec![2, 0, 0, 0, 0, 0, 0, 0], 2, 1);
        assert!(!img.is_blank());
    }
}
