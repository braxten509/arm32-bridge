//! Unit tests for paths, stroking, blend modes, transparency layers, and data providers.
//!
//! Used by `cargo test` via `shapes/mod.rs`. Exercises `Outline`, `coverage`, `stroke_polygons`,
//! `CGContext` path/state/blend/layer APIs, palette PNG masks, and `CGDataProvider` lifetimes.
//!
//! Main parts, in order: imports, geometry and rasterization tests, context and blend tests,
//! provider lifetime test, and bitmap context test helpers.

use std::f64::consts::FRAC_PI_2;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};

use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::run;

use super::super::clip::Clip;
use super::super::tests::{header, png_of};
use super::super::{
    bitmap_context_create, bitmap_context_create_image, bitmap_context_get_bytes_per_row, bitmap_context_get_data,
    bitmap_context_get_height, context_draw_image, context_fill_rect, context_scale_ctm, context_set_alpha,
    context_set_rgb_fill_color, current_context, decode, draw_picture, drawable, image_get_bits_per_component,
    image_get_bits_per_pixel, image_get_color_space, image_get_data_provider, locked, make_color, make_image,
    space_create_rgb, space_get_number_of_components, straight_pixels, Canvas, Space, PREMULTIPLIED_LAST,
};
use super::canvas_drawing::{add_line_to_point, add_rect, fill_path, move_to_point, stroke_line_segments, stroke_path};
use super::context_state::{
    begin_transparency_layer, end_transparency_layer, set_blend_mode, set_fill_color, set_line_cap, set_line_dash,
    set_line_width, set_shadow_with_color,
};
use super::coverage::coverage;
use super::outline::Outline;
use super::paths::{fill_path_in, new_path, path_rect};
use super::providers::{
    data_provider_create_with_data, data_provider_release, data_provider_retain, image_create, image_mask_create,
};
use super::stroke::{oriented_edges, stroke_polygons, Pen};

#[own_test]
fn filled_and_stroked_shapes_cover_the_right_pixels() {
    // A unit-free square from (2, 2) to (6, 6): inside fully, outside not at all.
    let mut square = Outline::default();
    square.rect(Rect::new(2.0, 2.0, 4.0, 4.0), &|point| point);
    let mask = coverage(&square.edges(), false, 8, 8).whole(8, 8);
    assert_eq!(mask[3 * 8 + 3], 1.0);
    assert_eq!(mask[8 + 1], 0.0);
    assert_eq!(mask.iter().sum::<f32>(), 16.0);
    // A horizontal line 2 wide along y = 4 from x = 1 to 7 (butt ends).
    let mut line = Outline::default();
    line.move_to((1.0, 4.0));
    line.line_to((7.0, 4.0));
    let pen = Pen {
        half: 1.0,
        cap: 0,
        join: 0,
        miter_limit: 10.0,
        dash: None,
    };
    let mask = coverage(&oriented_edges(&stroke_polygons(&line, &pen)), false, 8, 8).whole(8, 8);
    assert_eq!(mask.iter().sum::<f32>(), 12.0);
    assert_eq!(mask[3 * 8 + 4], 1.0);
    // A clockwise arc a quarter turn round: from angle 0 down to -90 degrees.
    let mut arc = Outline::default();
    arc.arc((0.0, 0.0), 1.0, 0.0, -FRAC_PI_2, true, &|point| point);
    let end = arc.current().unwrap();
    assert!(end.0.abs() < 1e-9 && (end.1 + 1.0).abs() < 1e-9);
}

#[own_test]
fn rectangle_clip_covers_interior_edge_and_outside() {
    // A clip rectangle from (2, 2) to (6, 5) on an 8x8 canvas: whole
    // pixels inside are 1, outside 0.
    let mut outline = Outline::default();
    outline.rect(Rect::new(2.0, 2.0, 4.0, 3.0), &|point| point);
    let mask = outline.cover(false, 8, 8);
    assert_eq!(mask[3 * 8 + 3], 1.0, "an inside pixel");
    assert_eq!(mask[8 + 1], 0.0, "an outside pixel");
    assert_eq!(mask.iter().sum::<f32>(), 12.0, "4 by 3 fully-covered pixels");
    // A rectangle whose left edge lands mid-pixel: that pixel is a
    // fraction of 1 (partly in), never 0 or 1.
    let mut fractional = Outline::default();
    fractional.rect(Rect::new(2.5, 2.0, 3.5, 3.0), &|point| point);
    let mask = fractional.cover(false, 8, 8);
    let edge = mask[2 * 8 + 2];
    assert!(edge > 0.0 && edge < 1.0, "edge pixel is a fraction, got {edge}");
}

#[own_test]
fn closed_context_lets_go_of_its_clip_saved_states_and_path() {
    let mut surface = Canvas::new(std::ptr::null_mut(), 64, 64, 8, 0, Space::Rgb, PREMULTIPLIED_LAST).unwrap();
    surface.state.clip = Some(Clip::default());
    surface.saved.push(surface.state.clone());
    surface.path.move_to((1.0, 1.0));
    surface.close();
    assert!(surface.state.clip.is_none());
    assert!(surface.saved.is_empty());
    assert!(surface.path.figures.is_empty());
}

/// A palette PNG without transparency stays 8 bits of palette indices
/// per pixel, as ImageIO gives it, so its bytes make an image mask (the
/// dungeon map's fog of war); with transparency it is RGBA.
#[own_test]
fn palette_pngs_keep_their_indices_and_make_masks() {
    setup();
    let palette: Vec<u8> = (0..4u8).flat_map(|i| [i * 80; 3]).collect();
    let idat = miniz_oxide::deflate::compress_to_vec_zlib(&[0, 0, 1, 2, 3], 6);
    let png = png_of(&[
        (b"IHDR", header(4, 1, 8, 3)),
        (b"PLTE", palette.clone()),
        (b"IDAT", idat.clone()),
        (b"IEND", Vec::new()),
    ]);
    let (bitmap, _) = decode(&png).expect("read");
    assert_eq!(
        (bitmap.bits_per_pixel, bitmap.bytes_per_row, &bitmap.data[..]),
        (8, 4, &[0u8, 1, 2, 3][..])
    );
    assert_eq!(bitmap.straight_rgba().unwrap()[4..8], [80, 80, 80, 255]);
    let picture = make_image(bitmap);
    assert_eq!(
        (image_get_bits_per_component(picture), image_get_bits_per_pixel(picture)),
        (8, 8)
    );
    assert_eq!(space_get_number_of_components(image_get_color_space(picture)), 1);
    let mask = image_mask_create(4, 1, 8, 8, 4, image_get_data_provider(picture), std::ptr::null(), false);
    assert_ne!(mask, 0, "its bytes make a mask");
    // Drawn again and again, it is turned into colours only once.
    let (first, again) = (drawable(picture).unwrap(), drawable(picture).unwrap());
    assert!(
        matches!(first.space, Space::Rgb) && Arc::ptr_eq(&first, &again),
        "one colour copy"
    );
    let with_alpha = png_of(&[
        (b"IHDR", header(4, 1, 8, 3)),
        (b"PLTE", palette),
        (b"tRNS", vec![0, 255]),
        (b"IDAT", idat),
        (b"IEND", Vec::new()),
    ]);
    let (bitmap, _) = decode(&with_alpha).expect("read");
    assert_eq!(
        (bitmap.bits_per_pixel, bitmap.straight_rgba().unwrap()[..8].to_vec()),
        (32, vec![0, 0, 0, 0, 80, 80, 80, 255])
    );
}

/// A bitmap context's fill colour space is DeviceGray until set
/// (CGContextSetFillColor reads gray and alpha); a drawRect: context's
/// is DeviceRGB (UIKit sets it).
#[own_test]
fn fill_colours_are_gray_until_space_is_set() {
    setup();
    let surface = context(1, 1);
    set_fill_color(surface, [0.5, 1.0, 0.0, 0.0].as_ptr());
    context_fill_rect(surface, Rect::new(0.0, 0.0, 1.0, 1.0));
    assert_eq!(pixel(surface, 0, 0), [128, 128, 128, 255]);
    let picture = draw_picture(
        Size {
            width: 1.0,
            height: 1.0,
        },
        1.0,
        Point::default(),
        || {
            let here = current_context();
            set_fill_color(here, [1.0, 0.0, 0.0, 1.0].as_ptr());
            context_fill_rect(here, Rect::new(0.0, 0.0, 1.0, 1.0));
        },
    );
    assert_eq!(straight_pixels(picture).unwrap(), [255, 0, 0, 255]);
}

/// A transparency layer is drawn on its own and put down as one picture
/// with the context's alpha and shadow; a shadow set on the context
/// falls under each shape (offset in device space, y up).
#[own_test]
fn transparency_layers_and_shadows_draw_as_one_picture() {
    setup();
    let surface = context(1, 1);
    context_set_alpha(surface, 0.5);
    begin_transparency_layer(surface, 0);
    context_set_rgb_fill_color(surface, 1.0, 0.0, 0.0, 1.0);
    context_fill_rect(surface, Rect::new(0.0, 0.0, 1.0, 1.0));
    context_set_rgb_fill_color(surface, 0.0, 0.0, 1.0, 1.0);
    context_fill_rect(surface, Rect::new(0.0, 0.0, 1.0, 1.0));
    end_transparency_layer(surface);
    assert!(
        pixel(surface, 0, 0)
            .iter()
            .zip([0, 0, 128, 128])
            .all(|(&actual, expected)| actual.abs_diff(expected) <= 1),
        "{:?}",
        pixel(surface, 0, 0)
    );
    let surface = context(10, 10);
    set_shadow_with_color(
        surface,
        Size {
            width: 4.0,
            height: 4.0,
        },
        0.0,
        make_color([1.0, 0.0, 0.0, 1.0]),
    );
    context_set_rgb_fill_color(surface, 0.0, 0.0, 1.0, 1.0);
    context_fill_rect(surface, Rect::new(0.0, 0.0, 3.0, 3.0));
    assert_eq!(
        (pixel(surface, 1, 1), pixel(surface, 5, 5), pixel(surface, 8, 8)[3]),
        ([0, 0, 255, 255], [255, 0, 0, 255], 0)
    );
}

/// Strokes as Core Graphics draws them: miter joins and butt caps until
/// set, round caps past the end, dashes, and the width in user space
/// (stretched by the CTM).
#[own_test]
fn strokes_follow_joins_caps_dashes_and_the_ctm() {
    setup();
    let surface = context(16, 16);
    set_line_width(surface, 4.0);
    move_to_point(surface, 2.0, 2.0);
    add_line_to_point(surface, 10.0, 2.0);
    add_line_to_point(surface, 10.0, 10.0);
    stroke_path(surface);
    assert_eq!(pixel(surface, 11, 0)[3], 255, "a miter corner");
    move_to_point(surface, 2.0, 13.0);
    add_line_to_point(surface, 6.0, 13.0);
    stroke_path(surface);
    assert_eq!(pixel(surface, 7, 13)[3], 0, "a butt end");
    set_line_cap(surface, 1);
    move_to_point(surface, 2.0, 13.0);
    add_line_to_point(surface, 6.0, 13.0);
    stroke_path(surface);
    assert!(
        pixel(surface, 7, 13)[3] > 128,
        "a round end: {:?}",
        pixel(surface, 7, 13)
    );
    let dashed = context(16, 4);
    set_line_width(dashed, 2.0);
    set_line_dash(dashed, 0.0, [4.0, 4.0].as_ptr(), 2);
    move_to_point(dashed, 0.0, 2.0);
    add_line_to_point(dashed, 16.0, 2.0);
    stroke_path(dashed);
    assert_eq!(
        (pixel(dashed, 2, 2)[3], pixel(dashed, 6, 2)[3]),
        (255, 0),
        "on, then off"
    );
    let wide = context(8, 8);
    context_scale_ctm(wide, 2.0, 1.0);
    move_to_point(wide, 2.0, 0.0);
    add_line_to_point(wide, 2.0, 8.0);
    stroke_path(wide);
    assert_eq!(
        (pixel(wide, 3, 4)[3], pixel(wide, 4, 4)[3]),
        (255, 255),
        "1 unit wide is 2 pixels across"
    );
}

/// Blend modes as Quartz composites them (premultiplied, the PDF
/// formulas): the separable and non-separable ones mix with what is
/// there; the Porter-Duff ones replace it where the drawing covers and
/// leave the rest. Pictures (whole-pixel and scaled) blend the same way.
#[own_test]
fn blend_modes_mix_colours_as_quartz_does() {
    setup();
    let near = |first: [u8; 4], second: [u8; 4]| {
        first
            .iter()
            .zip(second)
            .all(|(&actual, expected)| actual.abs_diff(expected) <= 1)
    };
    let under = |surface: Id, color: [f64; 4]| {
        context_set_rgb_fill_color(surface, color[0], color[1], color[2], color[3]);
        context_fill_rect(surface, Rect::new(0.0, 0.0, 2.0, 2.0));
    };
    // Grey 0.5 (or the given colour) drawn with `mode` over opaque (0.8, 0.4, 0.2).
    let mixed = |mode: i32, color: [f64; 4]| {
        let surface = context(1, 1);
        under(surface, [0.8, 0.4, 0.2, 1.0]);
        set_blend_mode(surface, mode);
        under(surface, color);
        pixel(surface, 0, 0)
    };
    let grey = [0.5, 0.5, 0.5, 1.0];
    for (mode, color, want) in [
        (1, grey, [102, 51, 26, 255]),                // multiply
        (2, grey, [230, 179, 153, 255]),              // screen
        (4, grey, [128, 102, 51, 255]),               // darken
        (5, grey, [204, 128, 128, 255]),              // lighten
        (7, grey, [153, 0, 0, 255]),                  // colour burn
        (10, grey, [77, 26, 77, 255]),                // difference
        (13, grey, [127, 127, 127, 255]),             // saturation: grey keeps the luminosity
        (15, grey, [205, 103, 52, 255]),              // luminosity
        (17, [0.0, 0.0, 1.0, 0.5], [0, 0, 128, 128]), // copy
        (18, grey, [128, 128, 128, 255]),             // source in
        (23, grey, [0, 0, 0, 0]),                     // destination out
        (25, grey, [0, 0, 0, 0]),                     // xor
        (27, grey, [255, 230, 179, 255]),             // plus lighter
    ] {
        assert!(
            near(mixed(mode, color), want),
            "mode {mode}: {:?}, want {want:?}",
            mixed(mode, color)
        );
    }
    // Over nothing, multiply is the source; source in leaves nothing.
    let surface = context(1, 1);
    set_blend_mode(surface, 1);
    under(surface, grey);
    assert!(
        near(pixel(surface, 0, 0), [128, 128, 128, 255]),
        "{:?}",
        pixel(surface, 0, 0)
    );
    // Destination in only where the shape lands.
    let surface = context(2, 1);
    under(surface, [1.0, 0.0, 0.0, 1.0]);
    set_blend_mode(surface, 22);
    context_set_rgb_fill_color(surface, 0.0, 0.0, 0.0, 0.0);
    context_fill_rect(surface, Rect::new(0.0, 0.0, 1.0, 1.0));
    assert_eq!(
        (pixel(surface, 0, 0), pixel(surface, 1, 0)),
        ([0, 0, 0, 0], [255, 0, 0, 255])
    );
    // A grey picture multiplied, pixel for pixel and stretched.
    let source = context(1, 1);
    under(source, grey);
    let picture = bitmap_context_create_image(source);
    for size in [1.0, 2.0] {
        let surface = context(2, 2);
        under(surface, [0.8, 0.4, 0.2, 1.0]);
        set_blend_mode(surface, 1);
        context_draw_image(surface, Rect::new(0.0, 0.0, size, size), picture);
        assert!(
            near(pixel(surface, 0, 0), [102, 51, 26, 255]),
            "{size}: {:?}",
            pixel(surface, 0, 0)
        );
    }
}

/// Clear source pixels count for blend modes where transparency alters the backdrop.
///
/// A clear picture drawn destination-in (with a shadow, through a layer of its own) clears only
/// what it covers; an explicit transparency layer drawn destination-in clears unpainted areas.
#[own_test]
fn clear_pixels_clear_under_destination_in_layers() {
    setup();
    let red = |surface: Id| {
        context_set_rgb_fill_color(surface, 1.0, 0.0, 0.0, 1.0);
        context_fill_rect(surface, Rect::new(0.0, 0.0, 4.0, 4.0));
    };
    let clear = bitmap_context_create_image(context(2, 2));
    let surface = context(4, 4);
    red(surface);
    set_shadow_with_color(
        surface,
        Size {
            width: 0.0,
            height: 0.0,
        },
        0.0,
        make_color([0.0, 0.0, 0.0, 1.0]),
    );
    set_blend_mode(surface, 22);
    context_draw_image(surface, Rect::new(0.0, 0.0, 2.0, 2.0), clear);
    assert_eq!(
        (pixel(surface, 1, 1), pixel(surface, 3, 3)),
        ([0, 0, 0, 0], [255, 0, 0, 255]),
        "cleared under the picture only"
    );
    let surface = context(4, 4);
    red(surface);
    set_blend_mode(surface, 22);
    begin_transparency_layer(surface, 0);
    set_blend_mode(surface, 0);
    context_set_rgb_fill_color(surface, 0.0, 0.0, 1.0, 1.0);
    context_fill_rect(surface, Rect::new(0.0, 0.0, 1.0, 1.0));
    end_transparency_layer(surface);
    assert_eq!(
        (pixel(surface, 0, 0), pixel(surface, 3, 3)),
        ([255, 0, 0, 255], [0, 0, 0, 0]),
        "kept where drawn, cleared elsewhere"
    );
}

/// CGContextStrokeLineSegments uses up the context's path; a
/// UIBezierPath fill draws the context's path with its own and uses it
/// up; CGContextAddArcToPoint with no current point adds nothing.
#[own_test]
fn line_segments_and_bezier_fills_use_up_the_context_path() {
    setup();
    let surface = context(8, 8);
    add_rect(surface, Rect::new(0.0, 0.0, 4.0, 4.0));
    let points = [Point { x: 6.0, y: 6.0 }, Point { x: 7.0, y: 7.0 }];
    stroke_line_segments(surface, points.as_ptr(), 2);
    fill_path(surface);
    assert_eq!(pixel(surface, 1, 1)[3], 0);
    add_rect(surface, Rect::new(0.0, 0.0, 2.0, 2.0));
    let path = new_path();
    path_rect(path, Rect::new(4.0, 4.0, 2.0, 2.0));
    fill_path_in(surface, path, false);
    assert_eq!((pixel(surface, 1, 1)[3], pixel(surface, 5, 5)[3]), (255, 255));
    assert!(locked(surface).unwrap().path.figures.is_empty());
    let mut outline = Outline::default();
    outline.arc_to_point((1.0, 1.0), (2.0, 0.0), 1.0, &|point| point, &|point| point);
    assert!(outline.figures.is_empty());
}

#[own_test]
fn data_provider_gives_its_bytes_back_on_the_last_release_only() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static RELEASED: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn on_release(_info: usize, _data: usize, _size: usize) {
        RELEASED.fetch_add(1, Ordering::Relaxed);
    }
    let bytes = [255u8; 16];
    let provider = data_provider_create_with_data(0, bytes.as_ptr(), 16, on_release as usize);
    assert_eq!(counted::count(provider), Some(1));
    // CFRetain, an ARC retain and a release message share the one count.
    data_provider_retain(provider);
    counted::retain(provider);
    assert_eq!(counted::count(provider), Some(3));
    data_provider_release(provider);
    runtime::send(provider, "release", &[]);
    assert_eq!(counted::count(provider), Some(1));
    let picture = image_create(
        2,
        2,
        8,
        32,
        8,
        space_create_rgb(),
        PREMULTIPLIED_LAST,
        provider,
        std::ptr::null(),
        false,
        0,
    );
    assert_ne!(picture, 0);
    data_provider_release(provider);
    assert_eq!(RELEASED.load(Ordering::Relaxed), 1);
    data_provider_release(provider);
    assert_eq!(RELEASED.load(Ordering::Relaxed), 1, "once only");
    // An autorelease pool releases it like any other counted object.
    RELEASED.store(0, Ordering::Relaxed);
    let pooled = data_provider_create_with_data(0, bytes.as_ptr(), 16, on_release as usize);
    let mark = counted::pool_mark();
    counted::autorelease(pooled);
    counted::pool_drain(mark);
    assert_eq!(RELEASED.load(Ordering::Relaxed), 1);
}

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

fn context(width: usize, height: usize) -> Id {
    bitmap_context_create(
        std::ptr::null_mut(),
        width,
        height,
        8,
        0,
        space_create_rgb(),
        PREMULTIPLIED_LAST,
    )
}

/// Device pixel (x, y from the bottom) as stored (premultiplied RGBA).
fn pixel(surface: Id, x: usize, y: usize) -> [u8; 4] {
    let (height, bytes_per_row) = (
        bitmap_context_get_height(surface),
        bitmap_context_get_bytes_per_row(surface),
    );
    let at = (height - 1 - y) * bytes_per_row + x * 4;
    unsafe { std::slice::from_raw_parts(bitmap_context_get_data(surface).add(at), 4) }
        .try_into()
        .unwrap()
}
