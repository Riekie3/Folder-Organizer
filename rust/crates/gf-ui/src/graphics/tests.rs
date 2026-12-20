use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ, RGBQUAD, SelectObject,
};

use super::*;

/// A DIB section, memory DC and render target for pixel-level checks.
struct TestSurface {
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
    factory: Option<ID2D1Factory>,
    dwrite: Option<IDWriteFactory>,
    target: Option<ID2D1DCRenderTarget>,
    width: u32,
    height: u32,
}

impl TestSurface {
    fn new(width: u32, height: u32) -> Self {
        // SAFETY: NULL requests a memory DC compatible with the screen.
        let dc = unsafe { CreateCompatibleDC(None) };
        assert!(!dc.is_invalid());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD::default()],
        };
        let mut bits: *mut c_void = ptr::null_mut();
        // SAFETY: `info` is initialized and `bits` is a valid out pointer.
        let bitmap =
            unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap() };
        assert!(!bits.is_null());
        // SAFETY: `dc` is a fresh memory DC and `bitmap` is a fresh DIB.
        let old_bitmap = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
        assert!(!old_bitmap.is_invalid());
        let (factory, dwrite, target) = create_dc_render_target().unwrap();
        bind_render_target(&target, dc, width, height).unwrap();
        Self {
            dc,
            bitmap,
            old_bitmap,
            bits: bits as *mut u8,
            factory: Some(factory),
            dwrite: Some(dwrite),
            target: Some(target),
            width,
            height,
        }
    }

    fn target(&self) -> &ID2D1DCRenderTarget {
        self.target.as_ref().unwrap()
    }

    fn paint(&self, dpi: u32, paint: impl FnOnce(&mut Canvas<'_>)) {
        let target = self.target();
        begin_draw(target, dpi).unwrap();
        let mut canvas = Canvas::new(
            self.factory.as_ref().unwrap(),
            self.dwrite.as_ref().unwrap(),
            target,
            self.width,
            self.height,
            dpi,
        );
        paint(&mut canvas);
        end_draw(target).unwrap();
    }

    /// The premultiplied BGRA bytes of one pixel.
    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(x < self.width && y < self.height);
        let offset = ((y * self.width + x) * 4) as usize;
        // SAFETY: the DIB holds `width * height * 4` bytes and `offset` is in it.
        unsafe {
            let pixel = self.bits.add(offset);
            [*pixel, *pixel.add(1), *pixel.add(2), *pixel.add(3)]
        }
    }
}

impl Drop for TestSurface {
    fn drop(&mut self) {
        self.target = None;
        self.dwrite = None;
        self.factory = None;
        // SAFETY: restores the old bitmap, then deletes our own bitmap and DC.
        unsafe {
            SelectObject(self.dc, self.old_bitmap);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

fn assert_channel(actual: u8, expected: u8, pixel: [u8; 4]) {
    assert!(
        i32::from(actual).abs_diff(i32::from(expected)) <= 2,
        "expected channel {expected} in {pixel:?}"
    );
}

#[test]
fn color_constants_and_rgba_conversion() {
    assert_eq!(Color::TRANSPARENT, Color::new(0.0, 0.0, 0.0, 0.0));
    assert_eq!(Color::WHITE, Color::new(1.0, 1.0, 1.0, 1.0));
    assert_eq!(Color::BLACK, Color::new(0.0, 0.0, 0.0, 1.0));

    let red = Color::from_rgba8(255, 0, 0, 255);
    assert_eq!(red, Color::new(1.0, 0.0, 0.0, 1.0));
    let mixed = Color::from_rgba8(0, 128, 255, 64);
    assert_eq!(mixed.r, 0.0);
    assert_eq!(mixed.g, 128.0 / 255.0);
    assert_eq!(mixed.b, 1.0);
    assert_eq!(mixed.a, 64.0 / 255.0);

    let d2d = mixed.to_d2d();
    assert_eq!(
        (d2d.r, d2d.g, d2d.b, d2d.a),
        (mixed.r, mixed.g, mixed.b, mixed.a)
    );
}

#[test]
fn rect_reports_edges_size_and_d2d_layout() {
    let rect = Rect::new(1.0, 2.0, 11.0, 22.0);
    assert_eq!(rect.width(), 10.0);
    assert_eq!(rect.height(), 20.0);
    assert_eq!(Rect::from_xywh(1.0, 2.0, 10.0, 20.0), rect);
    let d2d = rect.to_d2d();
    assert_eq!(
        (d2d.left, d2d.top, d2d.right, d2d.bottom),
        (1.0, 2.0, 11.0, 22.0)
    );
}

#[test]
fn rounded_rect_clamps_the_radius_to_half_the_smaller_side() {
    let rounded = rounded_rect(Rect::from_xywh(0.0, 0.0, 10.0, 20.0), 100.0);
    assert_eq!(rounded.radiusX, 5.0);
    assert_eq!(rounded.radiusY, 5.0);
    let rounded = rounded_rect(Rect::from_xywh(0.0, 0.0, 10.0, 20.0), 3.0);
    assert_eq!(rounded.radiusX, 3.0);
    let rounded = rounded_rect(Rect::from_xywh(0.0, 0.0, 10.0, 20.0), -4.0);
    assert_eq!(rounded.radiusX, 0.0);
    assert_eq!(rounded.radiusY, 0.0);
}

#[test]
fn canvas_reports_dpi_and_sizes() {
    let surface = TestSurface::new(96, 48);
    let canvas = Canvas::new(
        surface.factory.as_ref().unwrap(),
        surface.dwrite.as_ref().unwrap(),
        surface.target(),
        96,
        48,
        96,
    );
    assert_eq!(canvas.dpi(), 96);
    assert_eq!(canvas.size_pixels(), (96, 48));
    assert_eq!(canvas.size_dips(), (96.0, 48.0));
    let canvas = Canvas::new(
        surface.factory.as_ref().unwrap(),
        surface.dwrite.as_ref().unwrap(),
        surface.target(),
        96,
        48,
        192,
    );
    assert_eq!(canvas.dpi(), 192);
    assert_eq!(canvas.size_pixels(), (96, 48));
    assert_eq!(canvas.size_dips(), (48.0, 24.0));
}

#[test]
fn fill_rect_clears_transparent_and_writes_premultiplied_bgra() {
    let surface = TestSurface::new(64, 64);
    surface.paint(96, |canvas| {
        canvas.fill_rect(
            Rect::from_xywh(8.0, 8.0, 32.0, 32.0),
            Color::from_rgba8(200, 80, 40, 128),
        );
        // Fully transparent colours, empty rectangles and zero-width strokes
        // leave the surface untouched.
        canvas.fill_rect(Rect::from_xywh(0.0, 0.0, 64.0, 64.0), Color::TRANSPARENT);
        canvas.fill_rect(Rect::from_xywh(0.0, 0.0, 0.0, 64.0), Color::WHITE);
        canvas.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, -5.0), Color::WHITE);
        canvas.fill_rounded_rect(
            Rect::from_xywh(0.0, 0.0, 64.0, 64.0),
            4.0,
            Color::TRANSPARENT,
        );
        canvas.draw_rounded_rect(
            Rect::from_xywh(0.0, 0.0, 64.0, 64.0),
            4.0,
            Color::WHITE,
            0.0,
        );
    });

    assert_eq!(surface.pixel(0, 0), [0, 0, 0, 0]);
    assert_eq!(surface.pixel(7, 16), [0, 0, 0, 0]);
    assert_eq!(surface.pixel(40, 16), [0, 0, 0, 0]);
    let pixel = surface.pixel(16, 16);
    assert_eq!(pixel[3], 128);
    // Premultiplied red 100, green 40, blue 20 in BGRA memory order.
    assert_channel(pixel[2], 100, pixel);
    assert_channel(pixel[1], 40, pixel);
    assert_channel(pixel[0], 20, pixel);
    assert_eq!(surface.pixel(39, 39)[3], 128);
    assert_eq!(surface.pixel(40, 39)[3], 0);
}

#[test]
fn fill_rounded_rect_rounds_corners_and_clamps_the_radius() {
    let surface = TestSurface::new(64, 64);
    surface.paint(96, |canvas| {
        canvas.fill_rounded_rect(
            Rect::from_xywh(8.0, 8.0, 48.0, 48.0),
            16.0,
            Color::from_rgba8(255, 0, 0, 255),
        );
    });
    assert_eq!(surface.pixel(32, 32), [0, 0, 255, 255]);
    assert_eq!(surface.pixel(8, 8)[3], 0);
    assert_eq!(surface.pixel(8, 32), [0, 0, 255, 255]);
    assert_eq!(surface.pixel(7, 32)[3], 0);

    // A radius larger than half the smaller side turns the rectangle into a
    // circle whose radius is clamped to 16.
    surface.paint(96, |canvas| {
        canvas.fill_rounded_rect(
            Rect::from_xywh(8.0, 8.0, 32.0, 32.0),
            100.0,
            Color::from_rgba8(0, 255, 0, 255),
        );
    });
    assert_eq!(surface.pixel(24, 24), [0, 255, 0, 255]);
    assert_eq!(surface.pixel(24, 9), [0, 255, 0, 255]);
    assert_eq!(surface.pixel(8, 8)[3], 0);

    // A negative radius is clamped to zero and draws square corners.
    surface.paint(96, |canvas| {
        canvas.fill_rounded_rect(
            Rect::from_xywh(8.0, 8.0, 32.0, 32.0),
            -4.0,
            Color::from_rgba8(0, 0, 255, 255),
        );
    });
    assert_eq!(surface.pixel(8, 8), [255, 0, 0, 255]);
    assert_eq!(surface.pixel(39, 39), [255, 0, 0, 255]);
    assert_eq!(surface.pixel(40, 40)[3], 0);
}

#[test]
fn draw_rounded_rect_strokes_only_the_outline() {
    let surface = TestSurface::new(64, 64);
    surface.paint(96, |canvas| {
        canvas.draw_rounded_rect(
            Rect::from_xywh(12.0, 12.0, 40.0, 40.0),
            4.0,
            Color::WHITE,
            4.0,
        );
    });
    // The 4-DIP stroke is centred on the rectangle edges.
    assert_eq!(surface.pixel(32, 12), [255, 255, 255, 255]);
    assert_eq!(surface.pixel(32, 51), [255, 255, 255, 255]);
    assert_eq!(surface.pixel(12, 32), [255, 255, 255, 255]);
    assert_eq!(surface.pixel(51, 32), [255, 255, 255, 255]);
    // Interior and exterior stay transparent.
    assert_eq!(surface.pixel(32, 32), [0, 0, 0, 0]);
    assert_eq!(surface.pixel(32, 6), [0, 0, 0, 0]);
    assert_eq!(surface.pixel(6, 6), [0, 0, 0, 0]);
    assert_eq!(surface.pixel(32, 15), [0, 0, 0, 0]);
    assert_eq!(surface.pixel(32, 49), [0, 0, 0, 0]);

    surface.paint(96, |canvas| {
        canvas.draw_rounded_rect(
            Rect::from_xywh(12.0, 12.0, 40.0, 40.0),
            4.0,
            Color::WHITE,
            0.0,
        );
    });
    assert_eq!(surface.pixel(32, 12), [0, 0, 0, 0]);
}

#[test]
fn canvas_draws_in_dips_at_the_target_dpi() {
    let surface = TestSurface::new(96, 96);
    surface.paint(192, |canvas| {
        assert_eq!(canvas.dpi(), 192);
        assert_eq!(canvas.size_pixels(), (96, 96));
        assert_eq!(canvas.size_dips(), (48.0, 48.0));
        canvas.fill_rect(
            Rect::from_xywh(12.0, 12.0, 24.0, 24.0),
            Color::from_rgba8(0, 0, 255, 255),
        );
    });
    // 12..36 DIPs at 192 DPI is 24..72 pixels.
    assert_eq!(surface.pixel(23, 23), [0, 0, 0, 0]);
    assert_eq!(surface.pixel(24, 24), [255, 0, 0, 255]);
    assert_eq!(surface.pixel(71, 71), [255, 0, 0, 255]);
    assert_eq!(surface.pixel(72, 72), [0, 0, 0, 0]);
}

#[test]
fn color_from_hex_and_mix_match_wpf() {
    assert_eq!(
        Color::from_hex("#64D5FD"),
        Some(Color::from_rgb8(0x64, 0xD5, 0xFD))
    );
    assert_eq!(
        Color::from_hex("#E0242934"),
        Some(Color::from_rgba8(0x24, 0x29, 0x34, 0xE0))
    );
    assert_eq!(
        Color::from_hex("#0f8"),
        Some(Color::from_rgb8(0x00, 0xFF, 0x88))
    );
    assert_eq!(
        Color::from_hex("#8f04"),
        Some(Color::from_rgba8(0xFF, 0x00, 0x44, 0x88))
    );
    assert_eq!(Color::from_hex("64D5FD"), None);
    assert_eq!(Color::from_hex("#12345"), None);
    assert_eq!(Color::from_hex("#GGGGGG"), None);

    // Work folder front/back mix: Mix(#1F9DFB, #64D5FD, 0.22)
    let front = Color::from_hex("#64D5FD").unwrap();
    let back = Color::from_hex("#1F9DFB").unwrap();
    let mixed = Color::mix_rgb(back, front, 0.22);
    // R: 31 + 69*0.22 = 46.18 -> 46; G: 157 + 56*0.22 = 169.32 -> 169; B: 251 + 2*0.22 = 251.44 -> 251
    assert_eq!(mixed, Color::from_rgb8(46, 169, 251));
}

#[test]
fn fill_path_renders_linear_gradient_and_even_odd_holes() {
    let surface = TestSurface::new(40, 40);
    // Outer square (4..36) with inner hole (14..26) cut by F0 (even-odd).
    let donut =
        PathData::parse("F0 M4,4 L36,4 L36,36 L4,36 Z M14,14 L26,14 L26,26 L14,26 Z").unwrap();
    let stops = [
        GradientStop::new(0.0, Color::from_rgb8(255, 0, 0)),
        GradientStop::new(1.0, Color::from_rgb8(0, 0, 255)),
    ];
    let brush = Brush::LinearGradient {
        start: (0.0, 4.0),
        end: (0.0, 36.0),
        stops: &stops,
    };

    surface.paint(96, |canvas| {
        canvas.fill_path(&donut, &brush);
    });

    // Top bar near y=6 is mostly red; bottom bar near y=34 is mostly blue.
    let top = surface.pixel(20, 6);
    let bottom = surface.pixel(20, 34);
    assert_eq!(top[3], 255);
    assert!(top[2] > 200 && top[0] < 40, "expected red top, got {top:?}");
    assert_eq!(bottom[3], 255);
    assert!(
        bottom[0] > 200 && bottom[2] < 40,
        "expected blue bottom, got {bottom:?}"
    );
    // Centre hole (20, 20) and outside corner (1, 1) stay completely transparent.
    assert_eq!(
        surface.pixel(20, 20),
        [0, 0, 0, 0],
        "even-odd hole must be cut"
    );
    assert_eq!(surface.pixel(1, 1), [0, 0, 0, 0], "outside must be clear");
}

#[test]
fn with_transform_scales_translates_and_restores() {
    let surface = TestSurface::new(40, 40);
    let square = PathData::parse("M0,0 L10,0 L10,10 L0,10 Z").unwrap();

    surface.paint(96, |canvas| {
        let xform = Transform2D::scale(2.0, 2.0).then(Transform2D::translate(10.0, 10.0));
        canvas.with_transform(xform, |c| {
            c.fill_path(&square, &Brush::Solid(Color::from_rgb8(0, 255, 0)));
        });
        // After restoring transform, this paints at (0..4, 0..4) unmodified.
        canvas.fill_rect(
            Rect::from_xywh(0.0, 0.0, 4.0, 4.0),
            Color::from_rgb8(255, 0, 0),
        );
    });

    // Transformed square covers [10..30, 10..30].
    assert_eq!(surface.pixel(20, 20), [0, 255, 0, 255]);
    assert_eq!(surface.pixel(8, 20), [0, 0, 0, 0]);
    // Restored rect covers [0..4, 0..4].
    assert_eq!(surface.pixel(2, 2), [0, 0, 255, 255]);
}
