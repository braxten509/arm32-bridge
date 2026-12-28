//! Unit tests for pixel formats, PNG/JPEG decoding, gradients, UIKit contexts, and layers.
//!
//! Used by `cargo test` inside `super` (`apple::graphics::drawing`) and re-exported as `tests`
//! so `shapes` tests can share the `png_of` and `header` PNG fixture helpers.
//!
//! Uses `super` types and functions, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, `crate::apple::screens::views`,
//! and `crate::loader::run::setup`.
//!
//! Main parts, in order: shared PNG and canvas fixture helpers, pixel-format and layout tests,
//! PNG/EXIF decode tests, and UIKit context/layer/shadow tests.

use super::*;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

/// Builds a PNG byte stream from `(chunk_type, body)` pairs with signature and CRCs.
pub(super) fn png_of(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let crc = |bytes: &[u8]| {
        let mut checksum = !0u32;
        for &byte in bytes {
            checksum ^= byte as u32;
            for _ in 0..8 {
                checksum = if checksum & 1 != 0 {
                    0xEDB8_8320 ^ (checksum >> 1)
                } else {
                    checksum >> 1
                };
            }
        }
        !checksum
    };
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, body) in chunks {
        png.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend_from_slice(*kind);
        png.extend_from_slice(body);
        let sum = crc(&png[start..]);
        png.extend_from_slice(&sum.to_be_bytes());
    }
    png
}

pub(super) fn header(width: u32, height: u32, depth: u8, kind: u8) -> Vec<u8> {
    [&width.to_be_bytes()[..], &height.to_be_bytes(), &[depth, kind, 0, 0, 0]].concat()
}

pub(super) fn test_canvas(width: usize, height: usize, info: u32) -> Canvas {
    Canvas::new(std::ptr::null_mut(), width, height, 8, 0, Space::Rgb, info).unwrap()
}

pub(super) fn bytes_at(canvas_mut: &mut Canvas, x: usize, row: usize) -> Vec<u8> {
    let (at, count) = (
        row * canvas_mut.bytes_per_row + x * canvas_mut.layout.bytes,
        canvas_mut.layout.bytes,
    );
    canvas_mut.memory()[at..at + count].to_vec()
}

fn setup() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
}

fn pixel_at(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    pixels[(y * width + x) * 4..(y * width + x) * 4 + 4].try_into().unwrap()
}

#[own_test]
fn four_byte_pixels_read_and_write_like_the_slot_by_slot_way() {
    // RGB 4-byte pixels use fixed byte offsets that must match slot-by-slot reads and writes.
    let infos = [
        PREMULTIPLIED_LAST,
        PREMULTIPLIED_FIRST,
        ALPHA_LAST,
        ALPHA_FIRST,
        NONE_SKIP_LAST,
        NONE_SKIP_FIRST,
    ];
    let orders = [0, ORDER_32_BIG, ORDER_32_LITTLE];
    let values = [0u8, 1, 37, 128, 200, 254, 255];
    for info in infos.into_iter().flat_map(|alpha| orders.map(|order| alpha | order)) {
        let layout = layout(Space::Rgb, 8, 32, info).unwrap();
        assert!(layout.fast.is_some(), "{info:#x} has fixed byte places");
        for (i, &first) in values.iter().enumerate() {
            for &second in &values {
                let pixel = [second, first, values[(i + 3) % values.len()], second ^ first];
                assert_eq!(
                    layout.unpack(&pixel),
                    layout.unpack_slots(&pixel),
                    "{info:#x} {pixel:?}"
                );
                let color = layout.read(&pixel);
                let (mut fast, mut slots) = ([9u8; 4], [9u8; 4]);
                layout.write(&mut fast, color);
                layout.write_slots(&mut slots, color);
                assert_eq!(fast, slots, "{info:#x} {color:?}");
            }
        }
    }
}

#[own_test]
fn formats_put_components_where_apple_does() {
    let premultiplied_first_little = layout(Space::Rgb, 8, 32, PREMULTIPLIED_FIRST | ORDER_32_LITTLE).unwrap();
    let mut pixel = [0u8; 4];
    premultiplied_first_little.write(&mut pixel, [0.5, 0.25, 0.0, 0.5]);
    assert_eq!(pixel, [0, 64, 128, 128]); // B G R A in memory
    let last = layout(Space::Rgb, 8, 32, PREMULTIPLIED_LAST).unwrap();
    last.write(&mut pixel, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(pixel, [255, 0, 0, 255]);
    let straight = layout(Space::Rgb, 8, 32, ALPHA_LAST).unwrap();
    assert_eq!(straight.read(&[255, 0, 0, 128]).map(to_byte), [128, 0, 0, 128]);
    assert_eq!(
        layout(Space::Rgb, 8, 32, NONE_SKIP_FIRST | ORDER_32_LITTLE)
            .unwrap()
            .read(&[1, 2, 3, 0])
            .map(to_byte),
        [3, 2, 1, 255]
    );
    // Formats Core Graphics refuses for drawing.
    assert!(!context_supported(Space::Rgb, 32, ALPHA_LAST));
    assert!(Canvas::new(std::ptr::null_mut(), 4, 4, 8, 0, Space::Rgb, ALPHA_FIRST).is_err());
    assert!(Canvas::new(std::ptr::null_mut(), 4, 4, 8, 8, Space::Rgb, PREMULTIPLIED_LAST).is_err());
    assert_eq!(test_canvas(5, 1, PREMULTIPLIED_LAST).bytes_per_row, 32);
}

#[own_test]
fn origin_is_bottom_left_and_uikit_flip_puts_it_top_left() {
    let mut canvas_mut = test_canvas(4, 4, PREMULTIPLIED_LAST);
    canvas_mut.state.fill = [1.0, 0.0, 0.0, 1.0];
    canvas_mut.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0));
    assert_eq!(bytes_at(&mut canvas_mut, 0, 3), [255, 0, 0, 255]); // last row in memory
    assert_eq!(bytes_at(&mut canvas_mut, 0, 0), [0, 0, 0, 0]);
    // Half a pixel covered produces half the color.
    canvas_mut.fill_rect(Rect::new(3.0, 0.0, 0.5, 1.0));
    assert_eq!(bytes_at(&mut canvas_mut, 3, 3), [128, 0, 0, 128]);
    let mut flipped = test_canvas(4, 4, PREMULTIPLIED_LAST);
    flipped.state.ctm = Transform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: -1.0,
        tx: 0.0,
        ty: 4.0,
    };
    flipped.state.fill = [0.0, 0.0, 1.0, 0.5];
    flipped.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0));
    assert_eq!(bytes_at(&mut flipped, 0, 0), [0, 0, 128, 128]); // first row in memory
}

#[own_test]
fn images_draw_upright_and_blend_over() {
    // 1x2 picture: red on top, green below.
    let picture = Bitmap {
        width: 1,
        height: 2,
        bits_per_pixel: 32,
        bytes_per_row: 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: vec![255, 0, 0, 255, 0, 255, 0, 255],
    };
    let mut canvas_mut = test_canvas(1, 2, PREMULTIPLIED_FIRST | ORDER_32_LITTLE);
    canvas_mut.draw_bitmap(Rect::new(0.0, 0.0, 1.0, 2.0), &picture, &|across, down| (across, down));
    assert_eq!(bytes_at(&mut canvas_mut, 0, 0), [0, 0, 255, 255]); // red stays on top
    assert_eq!(bytes_at(&mut canvas_mut, 0, 1), [0, 255, 0, 255]);
    // Half-transparent white blended over it.
    canvas_mut.state.fill = [1.0, 1.0, 1.0, 0.5];
    canvas_mut.fill_rect(Rect::new(0.0, 0.0, 1.0, 2.0));
    assert_eq!(bytes_at(&mut canvas_mut, 0, 0), [128, 128, 255, 255]);
    // Quarter-turn clockwise (UIImageOrientationRight): stored bottom-left shows at top-left.
    assert_eq!(orient(3, 0.0, 0.0), (0.0, 1.0));
    assert_eq!(orient(2, 0.0, 0.0), (1.0, 0.0));
    // Left mirrored: stored first row runs down the left side.
    assert_eq!(orient(6, 0.0, 1.0), (1.0, 0.0));
    assert_eq!(orient(7, 0.0, 0.0), (1.0, 1.0));
}

#[own_test]
fn gradients_follow_their_stops() {
    let gradient = Gradient {
        stops: vec![(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0, 1.0, 1.0, 1.0])],
    };
    let mut canvas_mut = test_canvas(4, 1, NONE_SKIP_LAST);
    canvas_mut.draw_linear_gradient(&gradient, Point { x: 0.0, y: 0.0 }, Point { x: 4.0, y: 0.0 }, 0);
    let row: Vec<u8> = (0..4).map(|x| bytes_at(&mut canvas_mut, x, 0)[0]).collect();
    assert_eq!(row, [32, 96, 159, 223]);
}

#[own_test]
fn crushed_png_rows_unfilter() {
    // Two rows of one RGBA pixel: "sub" does nothing, "up" adds the row above.
    let raw = [0, 10, 20, 30, 40, 2, 1, 1, 1, 1];
    assert_eq!(unfilter_rows(&raw, 4, 2, 4).unwrap(), [10, 20, 30, 40, 11, 21, 31, 41]);
    // A truncated crushed PNG returns None rather than panicking.
    let mut broken = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, body) in [(b"CgBI", [0u8; 4]), (b"IHDR", [0, 0, 0, 1])] {
        broken.extend_from_slice(&4u32.to_be_bytes());
        broken.extend_from_slice(kind);
        broken.extend_from_slice(&body);
        broken.extend_from_slice(&[0; 4]);
    }
    assert!(decode(&broken).is_none());
}

/// Table-based straight RGBA conversion matches pixel-by-pixel conversion for all 4-byte layouts.
#[own_test]
fn four_byte_pictures_become_straight_rgba_as_pixel_by_pixel() {
    let (width, height) = (256usize, 256usize);
    for info in [
        PREMULTIPLIED_LAST,
        PREMULTIPLIED_FIRST,
        ALPHA_LAST,
        ALPHA_FIRST,
        NONE_SKIP_LAST,
        NONE_SKIP_FIRST,
        PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
        PREMULTIPLIED_LAST | ORDER_32_BIG,
    ] {
        let bytes_per_row = width * 4 + 8;
        let mut data = vec![0u8; bytes_per_row * height];
        for alpha_row in 0..height {
            for value_col in 0..width {
                let at = alpha_row * bytes_per_row + value_col * 4;
                data[at..at + 4].copy_from_slice(&[
                    value_col as u8,
                    (255 - value_col) as u8,
                    (value_col / 2) as u8,
                    alpha_row as u8,
                ]);
                data[at..at + 4].rotate_left(alpha_row % 4);
            }
        }
        let bitmap = Bitmap {
            width,
            height,
            bits_per_pixel: 32,
            bytes_per_row,
            info,
            space: Space::Rgb,
            data,
        };
        let layout = bitmap.layout().expect("a readable layout");
        assert!(layout.fast.is_some(), "info {info:#x} is a four-byte layout");
        assert!(
            bitmap.straight_rgba() == bitmap.straight_rgba_each(&layout),
            "info {info:#x}: table and pixel-by-pixel bytes differ"
        );
    }
}

/// Crushed 24-bit RGB PNGs decode with blue/green/red channels swapped back to RGB.
#[own_test]
fn crushed_rgb_pngs_are_read() {
    let idat = miniz_oxide::deflate::compress_to_vec(&[0, 3, 2, 1, 6, 5, 4], 6);
    let png = png_of(&[
        (b"CgBI", vec![0x50, 0, 0x20, 6]),
        (b"IHDR", header(2, 1, 8, 2)),
        (b"IDAT", idat),
        (b"IEND", Vec::new()),
    ]);
    let (bitmap, _) = decode(&png).expect("read");
    assert_eq!(bitmap.straight_rgba().unwrap(), [1, 2, 3, 255, 4, 5, 6, 255]);
}

/// Stretchable images draw in nine slices using their own alpha (ignoring context alpha).
#[own_test]
fn stretchable_images_draw_in_nine_parts_at_their_own_alpha() {
    setup();
    let (red, blue) = ([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]);
    test_begin_context(3.0, 3.0);
    test_fill(Rect::new(0.0, 0.0, 3.0, 3.0), blue);
    for (x, y) in [(0.0, 0.0), (2.0, 0.0), (0.0, 2.0), (2.0, 2.0)] {
        test_fill(Rect::new(x, y, 1.0, 1.0), red);
    }
    let corners = counted::retain(graphics_get_image_from_current_image_context());
    graphics_end_image_context();
    let stretchy = runtime::send(corners, "stretchableImageWithLeftCapWidth:topCapHeight:", &[1, 1]);
    let context = test_begin_context(9.0, 10.0);
    context_set_alpha(context, 0.5);
    views::send_rect(stretchy, "drawInRect:", Rect::new(0.0, 0.0, 9.0, 9.0));
    let selector = runtime::sel("drawInRect:blendMode:alpha:");
    let implementation = runtime::imp_for(corners, selector).expect("drawInRect:blendMode:alpha:");
    let draw: extern "C" fn(Id, Sel, Rect, i32, f64) = unsafe { std::mem::transmute(implementation) };
    draw(corners, selector, Rect::new(0.0, 9.0, 3.0, 1.0), 0, 0.5);
    let pixels = test_end_context();
    assert_eq!(pixel_at(&pixels, 9, 0, 0), [255, 0, 0, 255], "a corner, at full alpha");
    assert_eq!(pixel_at(&pixels, 9, 8, 8), [255, 0, 0, 255]);
    assert_eq!(pixel_at(&pixels, 9, 1, 1), [0, 0, 255, 255], "the middle stretched");
    assert_eq!(pixel_at(&pixels, 9, 4, 0), [0, 0, 255, 255], "the top edge stretched");
    assert!(
        pixel_at(&pixels, 9, 1, 9)[3].abs_diff(128) <= 1,
        "its own alpha: {:?}",
        pixel_at(&pixels, 9, 1, 9)
    );
}

/// Shadowed layers size strictly to their drawing and fall back to direct draws past budget.
#[own_test]
fn layers_cover_only_their_drawing_and_stop_at_budget() {
    let mut canvas_mut = Canvas::new(std::ptr::null_mut(), 2000, 2000, 8, 0, Space::Rgb, PREMULTIPLIED_LAST).unwrap();
    let read_pixel = |canvas_ref: &mut Canvas, x: usize, y: usize| -> [u8; 4] {
        canvas_ref.memory()[((1999 - y) * 2000 + x) * 4..][..4]
            .try_into()
            .unwrap()
    };
    canvas_mut.state.shadow = Some(Shadow {
        offset: (0.0, 0.0),
        blur: 2.0,
        color: [0.0, 0.0, 0.0, 1.0],
    });
    let rect = Rect::new(10.0, 20.0, 4.0, 3.0);
    let mut seen = None;
    canvas_mut.shadowed(
        |canvas_ref| canvas_ref.rect_area(rect),
        |canvas_inner, _| {
            seen = canvas_inner
                .layers
                .last()
                .map(|under| (under.area, canvas_inner.width, canvas_inner.height));
            canvas_inner.fill_rect(rect);
        },
    );
    // x 10..14, y 20..23 expanded by 1 pixel on every side.
    assert_eq!(
        seen,
        Some((
            Area {
                x0: 9,
                y0: 19,
                x1: 15,
                y1: 24
            },
            6,
            5
        ))
    );
    assert_eq!(read_pixel(&mut canvas_mut, 11, 21)[3], 255);
    assert!(
        read_pixel(&mut canvas_mut, 11, 24)[3] > 0,
        "the shadow reaches past the drawing"
    );
    canvas_mut.state.shadow = None;
    canvas_mut.state.fill = [1.0, 0.0, 0.0, 1.0];
    for _ in 0..4 {
        canvas_mut.begin_layer(None, false);
    }
    assert!(canvas_mut.layers.iter().all(|under| !under.direct));
    canvas_mut.state.alpha = 0.5;
    canvas_mut.begin_layer(None, false);
    assert!(canvas_mut.layers.last().unwrap().direct, "past the budget");
    canvas_mut.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0));
    for _ in 0..5 {
        canvas_mut.end_layer();
    }
    let red = read_pixel(&mut canvas_mut, 0, 0);
    assert!(
        red[0].abs_diff(128) <= 1 && red[1] == 0 && red[3].abs_diff(128) <= 1,
        "{red:?}"
    );
}

/// Off-canvas shapes still cast their shifted shadows onto visible canvas pixels.
#[own_test]
fn shapes_off_the_canvas_cast_their_shadows_onto_it() {
    let mut canvas_mut = Canvas::new(std::ptr::null_mut(), 20, 20, 8, 0, Space::Rgb, PREMULTIPLIED_LAST).unwrap();
    canvas_mut.state.shadow = Some(Shadow {
        offset: (8.0, -4.0),
        blur: 0.0,
        color: [0.0, 0.0, 0.0, 1.0],
    });
    // Left of and above the canvas: x -6..-2, y 22..25; its shadow lands at x 2..6, y 18..21.
    let rect = Rect::new(-6.0, 22.0, 4.0, 3.0);
    canvas_mut.shadowed(
        |canvas_ref| canvas_ref.rect_area(rect),
        |canvas_inner, _| canvas_inner.fill_rect(rect),
    );
    let alpha_at = |canvas_ref: &mut Canvas, x: usize, y: usize| {
        let row = (19 - y) * canvas_ref.bytes_per_row;
        canvas_ref.memory()[row + x * 4 + 3]
    };
    assert_eq!(
        (alpha_at(&mut canvas_mut, 3, 18), alpha_at(&mut canvas_mut, 5, 19)),
        (255, 255),
        "the shadow lands"
    );
    assert_eq!(
        (alpha_at(&mut canvas_mut, 7, 18), alpha_at(&mut canvas_mut, 3, 17)),
        (0, 0),
        "nothing past it"
    );
}

/// UIKit image contexts align row strides up to 32 bytes (`CGBitmapGetAlignedBytesPerRow`).
#[own_test]
fn image_context_rows_are_padded_to_32_bytes() {
    setup();
    graphics_begin_image_context_with_options(
        Size {
            width: 9.0,
            height: 1.0,
        },
        false,
        1.0,
    );
    assert_eq!(bitmap_context_get_bytes_per_row(current_context()), 64);
    graphics_end_image_context();
}

/// `UIGraphicsPushContext` retains pushed contexts and `UIGraphicsPopContext` releases any top item.
#[own_test]
fn push_holds_and_pop_takes_any_context() {
    setup();
    let own = bitmap_context_create(std::ptr::null_mut(), 2, 2, 8, 0, space_create_rgb(), PREMULTIPLIED_LAST);
    graphics_push_context(own);
    assert_eq!(counted::count(own), Some(2), "pushing holds it");
    let image_context = counted::retain(test_begin_context(1.0, 1.0));
    graphics_pop_context();
    assert_eq!(
        (current_context(), counted::count(image_context)),
        (own, Some(1)),
        "the image context popped and let go of"
    );
    graphics_pop_context();
    assert_eq!((current_context(), counted::count(own)), (0, Some(1)));
    counted::release(image_context);
    counted::release(own);
}

#[own_test]
fn jpeg_exif_orientation_turns_the_image_like_uikit() {
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode(&[255, 0, 0, 0, 0, 255], 2, 1, image::ExtendedColorType::Rgb8)
        .unwrap();
    // EXIF APP1 block declaring orientation 6 (quarter-turn clockwise) right after SOI.
    let exif = [
        b"Exif\0\0MM\0*\0\0\0\x08\0\x01".as_slice(),
        &[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0],
    ]
    .concat();
    let segment = [&[0xFF, 0xE1][..], &((exif.len() + 2) as u16).to_be_bytes(), &exif].concat();
    jpeg.splice(2..2, segment);
    let (bitmap, orientation) = decode(&jpeg).unwrap();
    // UIImageOrientationRight while CGImage retains raw stored dimensions (2x1).
    assert_eq!((orientation, bitmap.width, bitmap.height), (3, 2, 1));
    assert_eq!(orientation_from_exif(8), 2);
}
