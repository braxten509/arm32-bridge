//! Tests for 32-bit Core Graphics, Core Animation, and UIKit C bindings.
//!
//! Covers by-value struct arguments and stret return pointers, bitmap contexts over guest pixels,
//! `CGDataProvider` release callbacks, `CATransform3D` matrices, image masks, gradients, point
//! dictionary decoding, and `UIRectFill`.
//!
//! Uses `super::test_support`, `arm32_bridge::engine::runtime::mem`, `crate::apple_objects::runtime`,
//! `crate::apple::core_data::{collections, data, string}`, and `crate::apple::graphics::drawing`.
//!
//! Main parts, in order: matrix constants, test cases (geometry/structs, objects, providers,
//! 3D transforms, images/masks, gradients, UIKit fill), and local test helpers.

use arm32_bridge::engine::runtime::mem;

use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing;
use crate::apple_objects::runtime as objc_runtime;

use super::test_support::{alloc, call, float_bits, floats, setup};

const IDENTITY_MATRIX: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

#[own_test]
fn structs_by_value_straddle_registers_and_stack() {
    // CGRectGetMaxY(CGRect): four floats in r0-r3, a float back in r0.
    let (max_y, _) = call(
        "CGRectGetMaxY",
        [float_bits(1.0), float_bits(2.0), float_bits(10.0), float_bits(20.0)],
        &[],
    );
    assert_eq!(f32::from_bits(max_y), 22.0);
    // CGRectInset(&result, CGRect, dx, dy): the hidden result pointer takes r0,
    // so the rect is r1-r3 plus the first stack word.
    let out = alloc(16);
    call(
        "CGRectInset",
        [out, float_bits(1.0), float_bits(2.0), float_bits(10.0)],
        &[float_bits(20.0), float_bits(1.0), float_bits(2.0)],
    );
    assert_eq!(floats(out, 4), [2.0, 4.0, 8.0, 16.0]);
    // CGAffineTransformScale(&result, CGAffineTransform (6 floats), sx, sy).
    let out = alloc(24);
    call(
        "CGAffineTransformScale",
        [out, float_bits(1.0), float_bits(0.0), float_bits(0.0)],
        &[
            float_bits(1.0),
            float_bits(5.0),
            float_bits(6.0),
            float_bits(2.0),
            float_bits(3.0),
        ],
    );
    assert_eq!(floats(out, 6), [2.0, 0.0, 0.0, 3.0, 5.0, 6.0]);
    // Constants are guest floats, not the host's doubles.
    setup();
    let identity = crate::iphone_32bit::data_address("CGAffineTransformIdentity").expect("CGAffineTransformIdentity");
    assert_eq!(floats(identity, 6), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
}

#[own_test]
fn graphics_objects_cross_as_guest_words() {
    let (space, _) = call("CGColorSpaceCreateDeviceRGB", [0; 4], &[]);
    assert_ne!(space, 0);
    assert_eq!(
        call("CGColorSpaceCreateDeviceRGB", [0; 4], &[]).0,
        space,
        "one guest word per host object"
    );
    assert_eq!(call("CGColorSpaceGetNumberOfComponents", [space, 0, 0, 0], &[]).0, 3);
    // A bitmap context over guest memory: drawing lands in the game's pixels.
    let pixels = alloc(4 * 4 * 4);
    unsafe { std::ptr::write_bytes(mem().host(pixels), 0, 64) };
    let (context, _) = call("CGBitmapContextCreate", [pixels, 4, 4, 8], &[16, space, 1]);
    assert_ne!(context, 0);
    call(
        "CGContextSetRGBFillColor",
        [context, float_bits(1.0), float_bits(0.0), float_bits(0.0)],
        &[float_bits(1.0)],
    );
    call(
        "CGContextFillRect",
        [context, float_bits(0.0), float_bits(0.0), float_bits(4.0)],
        &[float_bits(4.0)],
    );
    assert_eq!(mem().bytes(pixels, 4), [255, 0, 0, 255]);
    call("CGContextRelease", [context, 0, 0, 0], &[]);
}

#[own_test]
fn data_provider_runs_the_games_release_on_the_last_release_only() {
    // Guest code for the release callback: *(int*)info = 1; return.
    let code = alloc(12);
    for (i, word) in [0xE3A0_1001u32, 0xE580_1000, 0xE12F_FF1E].iter().enumerate() {
        mem().write_u32(code + i as u32 * 4, *word);
    }
    let flag = alloc(4);
    mem().write_u32(flag, 0);
    let pixels = alloc(16);
    let (provider, _) = call("CGDataProviderCreateWithData", [flag, pixels, 16, code], &[]);
    call("CGDataProviderRetain", [provider, 0, 0, 0], &[]);
    call("CGDataProviderRelease", [provider, 0, 0, 0], &[]);
    assert_eq!(mem().read_u32(flag), 0, "still held once");
    let (space, _) = call("CGColorSpaceCreateDeviceRGB", [0; 4], &[]);
    let (picture, _) = call("CGImageCreate", [2, 2, 8, 32], &[8, space, 1, provider, 0, 0, 0]);
    assert_ne!(picture, 0);
    call("CGDataProviderRelease", [provider, 0, 0, 0], &[]);
    assert_eq!(mem().read_u32(flag), 1);
    // CFRelease is a last release too.
    mem().write_u32(flag, 0);
    let (provider, _) = call("CGDataProviderCreateWithData", [flag, pixels, 16, code], &[]);
    call("CFRelease", [provider, 0, 0, 0], &[]);
    assert_eq!(mem().read_u32(flag), 1, "CFRelease ran the callback");
    // A release message runs it at once too, with no framework call after it.
    mem().write_u32(flag, 0);
    let (provider, _) = call("CGDataProviderCreateWithData", [flag, pixels, 16, code], &[]);
    objc_runtime::send(super::object_to_host(provider), "release", &[]);
    assert_eq!(mem().read_u32(flag), 1, "release message ran the callback");
}

#[own_test]
fn transform_3d_functions_give_apples_matrices() {
    // Rows m11..m14, ..., m41..m44; a point is a row vector on the left.
    let quarter = std::f32::consts::FRAC_PI_2;
    let turned = transform_3d("CATransform3DRotate", IDENTITY_MATRIX, &[quarter, 0.0, 0.0, 1.0]);
    assert_matrix(
        &turned,
        [
            0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        "90 degrees about z",
    );
    // A zero axis turns nothing.
    assert_matrix(
        &transform_3d("CATransform3DRotate", IDENTITY_MATRIX, &[quarter, 0.0, 0.0, 0.0]),
        IDENTITY_MATRIX,
        "no axis",
    );
    // The new step comes first (in the layer's own space): translating a
    // turned layer moves it along its turned x axis.
    let mut turned_16 = [0.0f32; 16];
    turned_16.copy_from_slice(&turned);
    let moved = transform_3d("CATransform3DTranslate", turned_16, &[5.0, 0.0, 0.0]);
    let mut want = [
        0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 5.0, 0.0, 1.0,
    ];
    assert_matrix(&moved, want, "translate after rotate");
    // Turning a moved layer keeps where it was moved to.
    let mut moved_x = IDENTITY_MATRIX;
    moved_x[12] = 10.0;
    (want[12], want[13]) = (10.0, 0.0);
    assert_matrix(
        &transform_3d("CATransform3DRotate", moved_x, &[quarter, 0.0, 0.0, 1.0]),
        want,
        "rotate after translate",
    );
    let mut shifted = IDENTITY_MATRIX;
    (shifted[12], shifted[13], shifted[14]) = (1.0, 2.0, 3.0);
    let scaled = transform_3d("CATransform3DScale", shifted, &[2.0, 3.0, 4.0]);
    assert_matrix(
        &scaled,
        [
            2.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 1.0, 2.0, 3.0, 1.0,
        ],
        "scale keeps the translation",
    );
    let mut big = IDENTITY_MATRIX;
    (big[0], big[5], big[10]) = (2.0, 3.0, 4.0);
    let translated = transform_3d("CATransform3DTranslate", big, &[1.0, 1.0, 1.0]);
    assert_matrix(
        &translated,
        [
            2.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 2.0, 3.0, 4.0, 1.0,
        ],
        "translate is scaled",
    );
    // CATransform3DMakeAffineTransform(&result, CGAffineTransform): six floats in r1-r3 and the stack.
    let out = alloc(64);
    call(
        "CATransform3DMakeAffineTransform",
        [out, float_bits(1.0), float_bits(2.0), float_bits(3.0)],
        &[float_bits(4.0), float_bits(5.0), float_bits(6.0)],
    );
    assert_matrix(
        &floats(out, 16),
        [
            1.0, 2.0, 0.0, 0.0, 3.0, 4.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 6.0, 0.0, 1.0,
        ],
        "affine to 3D",
    );
    // CGRectIntersectsRect: rectangles that only touch don't intersect.
    let rect = |x: f32, w: f32| [float_bits(x), float_bits(0.0), float_bits(w), float_bits(10.0)];
    let (first, second, third) = (rect(0.0, 10.0), rect(5.0, 10.0), rect(10.0, 10.0));
    assert_eq!(
        call(
            "CGRectIntersectsRect",
            [first[0], first[1], first[2], first[3]],
            &second
        )
        .0,
        1
    );
    assert_eq!(
        call("CGRectIntersectsRect", [first[0], first[1], first[2], first[3]], &third).0,
        0
    );
}

#[own_test]
fn image_providers_give_back_the_pictures_bytes() {
    let bytes = [255, 0, 0, 255, 0, 0, 255, 255];
    let image = picture(&bytes);
    let (provider, _) = call("CGImageGetDataProvider", [image, 0, 0, 0], &[]);
    assert_ne!(provider, 0);
    let (copied, _) = call("CGDataProviderCopyData", [provider, 0, 0, 0], &[]);
    let copied_host = super::object_to_host(copied);
    assert_eq!(data::bytes(copied_host), bytes);
    // A provider over a CFData makes the same picture again.
    let (again, _) = call("CGDataProviderCreateWithCFData", [copied, 0, 0, 0], &[]);
    let (space, _) = call("CGColorSpaceCreateDeviceRGB", [0; 4], &[]);
    let (image2, _) = call("CGImageCreate", [2, 1, 8, 32], &[8, space, 1, again, 0, 0, 0]);
    let (context, pixels) = row_context(2);
    draw(context, 2, image2);
    assert_eq!(mem().bytes(pixels, 8), bytes);
}

#[own_test]
fn image_masks_hide_where_their_samples_are_one() {
    let image = picture(&[255, 0, 0, 255, 0, 0, 255, 255]);
    // An 8-bit image mask: 0 paints, 255 hides.
    let (mask, _) = call("CGImageMaskCreate", [2, 1, 8, 8], &[2, provider_with(&[0, 255]), 0, 0]);
    assert_ne!(mask, 0);
    let (masked, _) = call("CGImageCreateWithMask", [image, mask, 0, 0], &[]);
    assert_ne!(masked, 0);
    let (context, pixels) = row_context(2);
    draw(context, 2, masked);
    assert_eq!(mem().bytes(pixels, 8), [255, 0, 0, 255, 0, 0, 0, 0]);
    // A gray picture as the mask: its samples are the alpha (the other way round).
    let (gray, _) = call("CGColorSpaceCreateDeviceGray", [0; 4], &[]);
    let (gray_image, _) = call(
        "CGImageCreate",
        [2, 1, 8, 8],
        &[2, gray, 0, provider_with(&[0, 255]), 0, 0, 0],
    );
    let (masked, _) = call("CGImageCreateWithMask", [image, gray_image, 0, 0], &[]);
    let (context, pixels) = row_context(2);
    draw(context, 2, masked);
    assert_eq!(mem().bytes(pixels, 8), [0, 0, 0, 0, 0, 0, 255, 255]);
    // Drawing an image mask paints the fill colour where it lets through.
    let (context, pixels) = row_context(2);
    call(
        "CGContextSetRGBFillColor",
        [context, float_bits(0.0), float_bits(1.0), float_bits(0.0)],
        &[float_bits(1.0)],
    );
    draw(context, 2, mask);
    assert_eq!(mem().bytes(pixels, 8), [0, 255, 0, 255, 0, 0, 0, 0]);
    // A 1-bit mask (first pixel in the top bit) with a decode array [1 0]:
    // the samples flip, so the first pixel hides and the second paints.
    let decode = alloc(8);
    mem().write_u32(decode, float_bits(1.0));
    mem().write_u32(decode + 4, float_bits(0.0));
    let bits_provider = provider_with(&[0b0100_0000]);
    let (bits, _) = call("CGImageMaskCreate", [2, 1, 1, 1], &[1, bits_provider, decode, 0]);
    let (context, pixels) = row_context(2);
    call(
        "CGContextSetRGBFillColor",
        [context, float_bits(0.0), float_bits(0.0), float_bits(1.0)],
        &[float_bits(1.0)],
    );
    draw(context, 2, bits);
    assert_eq!(mem().bytes(pixels, 8), [0, 0, 0, 0, 0, 0, 255, 255]);
    // The mask keeps what it was made from: its provider and packed bytes,
    // its format, its decode array, and no colour space.
    let (provider, _) = call("CGImageGetDataProvider", [bits, 0, 0, 0], &[]);
    assert_eq!(provider, bits_provider);
    let (bytes, _) = call("CGDataProviderCopyData", [provider, 0, 0, 0], &[]);
    assert_eq!(data::bytes(super::object_to_host(bytes)), [0b0100_0000]);
    let format: Vec<u32> = [
        "CGImageGetBitsPerComponent",
        "CGImageGetBitsPerPixel",
        "CGImageGetBytesPerRow",
        "CGImageGetColorSpace",
        "CGImageIsMask",
    ]
    .iter()
    .map(|name| call(name, [bits, 0, 0, 0], &[]).0)
    .collect();
    assert_eq!(format, [1, 1, 1, 0, 1]);
    let (kept, _) = call("CGImageGetDecode", [bits, 0, 0, 0], &[]);
    assert_eq!(floats(kept, 2), [1.0, 0.0]);
    // A picture used as the mask must be DeviceGray: an RGB one gives NULL.
    let (rgb, _) = call("CGColorSpaceCreateDeviceRGB", [0; 4], &[]);
    let (rgb_image, _) = call(
        "CGImageCreate",
        [2, 1, 8, 32],
        &[8, rgb, 5, provider_with(&[0; 8]), 0, 0, 0],
    );
    assert_ne!(rgb_image, 0);
    assert_eq!(call("CGImageCreateWithMask", [image, rgb_image, 0, 0], &[]).0, 0);
}

#[own_test]
fn gradients_from_colour_arrays_and_points_from_dictionaries() {
    setup();
    let color = |value: f64| drawing::make_color([value, value, value, 1.0]);
    let colors = super::object_to_guest(collections::array_from(&[color(0.0), color(1.0)]));
    let (space, _) = call("CGColorSpaceCreateDeviceRGB", [0; 4], &[]);
    let locations = alloc(8);
    mem().write_u32(locations, float_bits(0.0));
    mem().write_u32(locations + 4, float_bits(1.0));
    let (gradient, _) = call("CGGradientCreateWithColors", [space, colors, locations, 0], &[]);
    assert_ne!(gradient, 0);
    let (context, pixels) = {
        let pixels = alloc(16);
        unsafe { std::ptr::write_bytes(mem().host(pixels), 0, 16) };
        (
            call("CGBitmapContextCreate", [pixels, 4, 1, 8], &[16, space, 5]).0,
            pixels,
        )
    };
    call(
        "CGContextDrawLinearGradient",
        [context, gradient, float_bits(0.0), float_bits(0.0)],
        &[float_bits(4.0), float_bits(0.0), 0],
    );
    let reds: Vec<u8> = (0..4).map(|i| mem().read_u8(pixels + i * 4)).collect();
    assert_eq!(reds, [32, 96, 159, 223]);
    // CGPointMakeWithDictionaryRepresentation reads "X" and "Y".
    let key = string::make;
    let number = collections::number_float;
    let dictionary = collections::dictionary_from(&[(key("X"), number(3.5)), (key("Y"), number(-2.0))]);
    let point = alloc(8);
    assert_eq!(
        call(
            "CGPointMakeWithDictionaryRepresentation",
            [super::object_to_guest(dictionary), point, 0, 0],
            &[]
        )
        .0 & 0xff,
        1
    );
    assert_eq!(floats(point, 2), [3.5, -2.0]);
    let half = collections::dictionary_from(&[(key("X"), number(1.0))]);
    assert_eq!(
        call(
            "CGPointMakeWithDictionaryRepresentation",
            [super::object_to_guest(half), point, 0, 0],
            &[]
        )
        .0 & 0xff,
        0
    );
}

#[own_test]
fn ui_rect_fill_replaces_the_pixels_with_the_fill_colour() {
    // A 2x1 point image context, then half-transparent red over opaque blue.
    call(
        "UIGraphicsBeginImageContextWithOptions",
        [float_bits(2.0), float_bits(1.0), 0, float_bits(1.0)],
        &[],
    );
    let (context, _) = call("UIGraphicsGetCurrentContext", [0; 4], &[]);
    call(
        "CGContextSetRGBFillColor",
        [context, float_bits(0.0), float_bits(0.0), float_bits(1.0)],
        &[float_bits(1.0)],
    );
    call(
        "UIRectFill",
        [float_bits(0.0), float_bits(0.0), float_bits(2.0), float_bits(1.0)],
        &[],
    );
    call(
        "CGContextSetRGBFillColor",
        [context, float_bits(1.0), float_bits(0.0), float_bits(0.0)],
        &[float_bits(0.5)],
    );
    call(
        "UIRectFill",
        [float_bits(0.0), float_bits(0.0), float_bits(1.0), float_bits(1.0)],
        &[],
    );
    let host = super::object_to_host(context);
    type Get = unsafe extern "C" fn(usize) -> *mut u8;
    let get = super::host_fn!("CGBitmapContextGetData": Get).unwrap();
    // BGRA (premultiplied first, little-endian): copied, not blended over the blue.
    let pixels = unsafe { std::slice::from_raw_parts(get(host), 8) }.to_vec();
    call("UIGraphicsEndImageContext", [0; 4], &[]);
    assert_eq!(pixels, [0, 0, 128, 128, 255, 0, 0, 255]);
}

/// Calls a `CATransform3D` function `name(&result, transform, extra...)` with stret in `r0`.
fn transform_3d(name: &str, transform: [f32; 16], extra: &[f32]) -> Vec<f32> {
    let out = alloc(64);
    let words: Vec<u32> = transform.iter().chain(extra).map(|value| value.to_bits()).collect();
    call(name, [out, words[0], words[1], words[2]], &words[3..]);
    floats(out, 16)
}

fn assert_matrix(got: &[f32], want: [f32; 16], what: &str) {
    assert!(
        got.iter()
            .zip(want)
            .all(|(actual, expected)| (actual - expected).abs() < 1e-5),
        "{what}: {got:?}, expected {want:?}"
    );
}

/// Allocates a guest `CGDataProvider` over a copy of `bytes` with no release callback.
fn provider_with(bytes: &[u8]) -> u32 {
    let data = alloc(bytes.len() as u32);
    mem().write_bytes(data, bytes);
    call("CGDataProviderCreateWithData", [0, data, bytes.len() as u32, 0], &[]).0
}

/// Creates a `width` by 1 RGBA (premultiplied last) `CGImage` from `bytes`.
fn picture(bytes: &[u8]) -> u32 {
    let (space, _) = call("CGColorSpaceCreateDeviceRGB", [0; 4], &[]);
    let width = bytes.len() as u32 / 4;
    call(
        "CGImageCreate",
        [width, 1, 8, 32],
        &[width * 4, space, 1, provider_with(bytes), 0, 0, 0],
    )
    .0
}

/// Creates a `width` by 1 RGBA bitmap context over zeroed guest pixels, returning `(context, pixels)`.
fn row_context(width: u32) -> (u32, u32) {
    let (space, _) = call("CGColorSpaceCreateDeviceRGB", [0; 4], &[]);
    let pixels = alloc(width * 4);
    unsafe { std::ptr::write_bytes(mem().host(pixels), 0, width as usize * 4) };
    (
        call("CGBitmapContextCreate", [pixels, width, 1, 8], &[width * 4, space, 1]).0,
        pixels,
    )
}

fn draw(context: u32, width: u32, image: u32) {
    call(
        "CGContextDrawImage",
        [context, float_bits(0.0), float_bits(0.0), float_bits(width as f32)],
        &[float_bits(1.0), image],
    );
}
