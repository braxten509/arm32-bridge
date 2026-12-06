//! Core Graphics, Core Animation, and UIKit C bindings for 32-bit iPhone games.
//!
//! Used by `apple::register` and `apple::graphics_tests`. Converts 32-bit `CGFloat` scalars,
//! geometry structs, float arrays, bitmap context buffers, and data provider release callbacks
//! onto the 64-bit drawing and geometry implementations.
//!
//! Uses `crate::apple::graphics::geometry`, `crate::apple::core_data::collections`,
//! `arm32_bridge::engine::runtime`, and `super::{host_fn, host_functions, register_all}`.
//!
//! Main parts, in order: per-context/image guest-copy tables, public `register` (simple C
//! function bindings plus geometry constants), hand-converted `special` handlers, and private
//! helper functions (`release_trampoline`, `guest_floats`, `guest_address`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Handler, Ret};
use arm32_bridge::handler;

use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, Transform3D};

use super::{
    host_fn, host_functions, object_to_guest, object_to_host, register_all, AffinePtr, Bool, Float, GuestStruct, Obj,
    Ptr, Sel, Word, F64, I32, U32,
};

const MAX_DASH_LENGTHS: usize = 64;

/// Guest pixel memory of bitmap contexts created with a null buffer (freed with the context).
static OWN_PIXELS: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);
/// Guest copies of colours' components (`CGColorGetComponents`), keyed by host colour.
static COMPONENTS: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);
/// Guest copies of image masks' decode arrays (`CGImageGetDecode`), keyed by host image.
static DECODES: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);
/// Guest release callbacks of data providers by key: `(callback, info, data, size)`.
static RELEASES: Mutex<Option<HashMap<usize, (u32, u32, u32, u32)>>> = Mutex::new(None);
static NEXT_KEY: AtomicUsize = AtomicUsize::new(1);

/// Registers every 32-bit Core Graphics, Core Animation, and UIKit C function and constant.
pub fn register() {
    register_all(host_functions! {
        // geometry
        "CGRectGetWidth" => fn(rect: Rect) -> Float;
        "CGRectGetHeight" => fn(rect: Rect) -> Float;
        "CGRectGetMinX" => fn(rect: Rect) -> Float;
        "CGRectGetMinY" => fn(rect: Rect) -> Float;
        "CGRectGetMaxX" => fn(rect: Rect) -> Float;
        "CGRectGetMaxY" => fn(rect: Rect) -> Float;
        "CGRectGetMidX" => fn(rect: Rect) -> Float;
        "CGRectGetMidY" => fn(rect: Rect) -> Float;
        "CGRectContainsPoint" => fn(rect: Rect, point: Point) -> Bool;
        "CGRectInset" => fn(rect: Rect, delta_x: Float, delta_y: Float) -> Rect;
        "CGRectOffset" => fn(rect: Rect, delta_x: Float, delta_y: Float) -> Rect;
        "CGRectEqualToRect" => fn(first: Rect, second: Rect) -> Bool;
        "CGRectIsEmpty" => fn(rect: Rect) -> Bool;
        "CGRectIsNull" => fn(rect: Rect) -> Bool;
        "CGRectUnion" => fn(first: Rect, second: Rect) -> Rect;
        "CGRectMake" => fn(x: Float, y: Float, w: Float, h: Float) -> Rect;
        "CGRectApplyAffineTransform" => fn(rect: Rect, transform: Transform) -> Rect;
        "CGPointApplyAffineTransform" => fn(point: Point, transform: Transform) -> Point;
        "CGSizeApplyAffineTransform" => fn(size: Size, transform: Transform) -> Size;
        "CGAffineTransformMakeRotation" => fn(angle: Float) -> Transform;
        "CGAffineTransformMakeScale" => fn(scale_x: Float, scale_y: Float) -> Transform;
        "CGAffineTransformMakeTranslation" => fn(shift_x: Float, shift_y: Float) -> Transform;
        "CGAffineTransformRotate" => fn(transform: Transform, angle: Float) -> Transform;
        "CGAffineTransformScale" => fn(transform: Transform, scale_x: Float, scale_y: Float) -> Transform;
        "CGAffineTransformTranslate" => fn(transform: Transform, shift_x: Float, shift_y: Float) -> Transform;
        "CGAffineTransformConcat" => fn(first: Transform, second: Transform) -> Transform;
        "CGAffineTransformIsIdentity" => fn(transform: Transform) -> Bool;
        "CGAffineTransformInvert" => fn(transform: Transform) -> Transform;
        "CATransform3DMakeScale" => fn(scale_x: Float, scale_y: Float, scale_z: Float) -> Transform3D;
        "CATransform3DMakeTranslation" => fn(shift_x: Float, shift_y: Float, shift_z: Float) -> Transform3D;
        "CATransform3DMakeRotation" => fn(angle: Float, x: Float, y: Float, z: Float) -> Transform3D;
        "CATransform3DMakeAffineTransform" => fn(transform: Transform) -> Transform3D;
        "CATransform3DRotate" => fn(transform: Transform3D, angle: Float, x: Float, y: Float, z: Float) -> Transform3D;
        "CATransform3DScale" => fn(transform: Transform3D, scale_x: Float, scale_y: Float, scale_z: Float) -> Transform3D;
        "CATransform3DTranslate" => fn(transform: Transform3D, shift_x: Float, shift_y: Float, shift_z: Float) -> Transform3D;
        "CATransform3DConcat" => fn(first: Transform3D, second: Transform3D) -> Transform3D;
        "CATransform3DIsIdentity" => fn(transform: Transform3D) -> Bool;
        "CACurrentMediaTime" => fn() -> F64;
        "CGRectIntersectsRect" => fn(first: Rect, second: Rect) -> Bool;
        "CGPointFromString" => fn(text: Obj) -> Point;
        "CGSizeFromString" => fn(text: Obj) -> Size;
        "CGRectFromString" => fn(text: Obj) -> Rect;
        "NSStringFromCGPoint" => fn(point: Point) -> Obj;
        "NSStringFromCGSize" => fn(size: Size) -> Obj;
        "NSStringFromCGRect" => fn(rect: Rect) -> Obj;
        // images, colour spaces, colours, gradients
        "CGImageGetWidth" => fn(image: Obj) -> Word;
        "CGImageGetHeight" => fn(image: Obj) -> Word;
        "CGImageGetBitsPerComponent" => fn(image: Obj) -> Word;
        "CGImageGetBitsPerPixel" => fn(image: Obj) -> Word;
        "CGImageGetBytesPerRow" => fn(image: Obj) -> Word;
        "CGImageGetBitmapInfo" => fn(image: Obj) -> U32;
        "CGImageGetAlphaInfo" => fn(image: Obj) -> U32;
        "CGImageGetColorSpace" => fn(image: Obj) -> Obj;
        "CGImageRetain" => fn(image: Obj) -> Obj;
        "CGImageRelease" => fn(image: Obj);
        "CGImageCreate" => fn(width: Word, height: Word, bits_per_component: Word, bits_per_pixel: Word, bytes_per_row: Word, space: Obj, info: U32, provider: Obj, decode: Ptr, interpolate: Bool, intent: I32) -> Obj;
        "CGImageGetDataProvider" => fn(image: Obj) -> Obj;
        "CGImageIsMask" => fn(image: Obj) -> Bool;
        "CGImageCreateWithMask" => fn(image: Obj, mask: Obj) -> Obj;
        "CGDataProviderCreateWithCFData" => fn(data: Obj) -> Obj;
        "CGDataProviderCopyData" => fn(provider: Obj) -> Obj;
        "CGContextRetain" => fn(context: Obj) -> Obj;
        "CGColorSpaceCreateDeviceRGB" => fn() -> Obj;
        "CGColorSpaceCreateDeviceGray" => fn() -> Obj;
        "CGColorSpaceCreateIndexed" => fn(base: Obj, last: Word, table: Ptr) -> Obj;
        "CGColorSpaceGetNumberOfComponents" => fn(space: Obj) -> Word;
        "CGColorSpaceRelease" => fn(space: Obj);
        "CGColorRelease" => fn(color: Obj);
        "CGColorGetNumberOfComponents" => fn(color: Obj) -> Word;
        "CGColorGetAlpha" => fn(color: Obj) -> Float;
        "CGGradientRelease" => fn(gradient: Obj);
        "CGDataProviderRetain" => fn(provider: Obj) -> Obj;
        // bitmap contexts and drawing
        "CGBitmapContextCreateImage" => fn(context: Obj) -> Obj;
        "CGBitmapContextGetWidth" => fn(context: Obj) -> Word;
        "CGBitmapContextGetHeight" => fn(context: Obj) -> Word;
        "CGBitmapContextGetBytesPerRow" => fn(context: Obj) -> Word;
        "CGBitmapContextGetBitsPerComponent" => fn(context: Obj) -> Word;
        "CGBitmapContextGetBitsPerPixel" => fn(context: Obj) -> Word;
        "CGBitmapContextGetBitmapInfo" => fn(context: Obj) -> U32;
        "CGBitmapContextGetColorSpace" => fn(context: Obj) -> Obj;
        "CGContextConcatCTM" => fn(context: Obj, transform: Transform);
        "CGContextTranslateCTM" => fn(context: Obj, shift_x: Float, shift_y: Float);
        "CGContextScaleCTM" => fn(context: Obj, scale_x: Float, scale_y: Float);
        "CGContextRotateCTM" => fn(context: Obj, angle: Float);
        "CGContextGetCTM" => fn(context: Obj) -> Transform;
        "CGContextSaveGState" => fn(context: Obj);
        "CGContextRestoreGState" => fn(context: Obj);
        "CGContextSetFillColorWithColor" => fn(context: Obj, color: Obj);
        "CGContextSetStrokeColorWithColor" => fn(context: Obj, color: Obj);
        "CGContextSetRGBFillColor" => fn(context: Obj, red: Float, green: Float, blue: Float, alpha: Float);
        "CGContextSetRGBStrokeColor" => fn(context: Obj, red: Float, green: Float, blue: Float, alpha: Float);
        "CGContextSetGrayFillColor" => fn(context: Obj, gray: Float, alpha: Float);
        "CGContextSetGrayStrokeColor" => fn(context: Obj, gray: Float, alpha: Float);
        "CGContextSetFillColorSpace" => fn(context: Obj, space: Obj);
        "CGContextSetStrokeColorSpace" => fn(context: Obj, space: Obj);
        "CGContextSetAlpha" => fn(context: Obj, alpha: Float);
        "CGContextSetLineWidth" => fn(context: Obj, width: Float);
        "CGContextSetLineCap" => fn(context: Obj, cap: I32);
        "CGContextSetLineJoin" => fn(context: Obj, join: I32);
        "CGContextSetMiterLimit" => fn(context: Obj, limit: Float);
        "CGContextSetBlendMode" => fn(context: Obj, mode: I32);
        "CGContextSetShadow" => fn(context: Obj, offset: Size, blur: Float);
        "CGContextSetShadowWithColor" => fn(context: Obj, offset: Size, blur: Float, color: Obj);
        "CGContextSetTextDrawingMode" => fn(context: Obj, mode: I32);
        "CGContextBeginTransparencyLayer" => fn(context: Obj, auxiliary: Obj);
        "CGContextBeginTransparencyLayerWithRect" => fn(context: Obj, rect: Rect, auxiliary: Obj);
        "CGContextEndTransparencyLayer" => fn(context: Obj);
        "CGContextFillRect" => fn(context: Obj, rect: Rect);
        "CGContextClearRect" => fn(context: Obj, rect: Rect);
        "CGContextStrokeRect" => fn(context: Obj, rect: Rect);
        "CGContextFillEllipseInRect" => fn(context: Obj, rect: Rect);
        "CGContextStrokeEllipseInRect" => fn(context: Obj, rect: Rect);
        "CGContextDrawImage" => fn(context: Obj, rect: Rect, image: Obj);
        "CGContextDrawLinearGradient" => fn(context: Obj, gradient: Obj, start: Point, end: Point, options: U32);
        "CGContextDrawRadialGradient" => fn(context: Obj, gradient: Obj, start: Point, start_radius: Float, end: Point, end_radius: Float, options: U32);
        "CGContextBeginPath" => fn(context: Obj);
        "CGContextMoveToPoint" => fn(context: Obj, x: Float, y: Float);
        "CGContextAddLineToPoint" => fn(context: Obj, x: Float, y: Float);
        "CGContextClosePath" => fn(context: Obj);
        "CGContextAddRect" => fn(context: Obj, rect: Rect);
        "CGContextAddEllipseInRect" => fn(context: Obj, rect: Rect);
        "CGContextAddArc" => fn(context: Obj, x: Float, y: Float, radius: Float, start: Float, end: Float, clockwise: I32);
        "CGContextAddArcToPoint" => fn(context: Obj, x1: Float, y1: Float, x2: Float, y2: Float, radius: Float);
        "CGContextAddPath" => fn(context: Obj, path: Obj);
        "CGContextDrawPath" => fn(context: Obj, mode: I32);
        "CGContextFillPath" => fn(context: Obj);
        "CGContextEOFillPath" => fn(context: Obj);
        "CGContextStrokePath" => fn(context: Obj);
        "CGContextClip" => fn(context: Obj);
        "CGContextEOClip" => fn(context: Obj);
        "CGContextClipToRect" => fn(context: Obj, rect: Rect);
        // paths
        "CGPathCreateMutable" => fn() -> Obj;
        "CGPathRetain" => fn(path: Obj) -> Obj;
        "CGPathRelease" => fn(path: Obj);
        "CGPathMoveToPoint" => fn(path: Obj, matrix: AffinePtr, x: Float, y: Float);
        "CGPathAddLineToPoint" => fn(path: Obj, matrix: AffinePtr, x: Float, y: Float);
        "CGPathAddArcToPoint" => fn(path: Obj, matrix: AffinePtr, x1: Float, y1: Float, x2: Float, y2: Float, radius: Float);
        "CGPathAddArc" => fn(path: Obj, matrix: AffinePtr, x: Float, y: Float, radius: Float, start: Float, end: Float, clockwise: Bool);
        "CGPathAddRect" => fn(path: Obj, matrix: AffinePtr, rect: Rect);
        "CGPathAddEllipseInRect" => fn(path: Obj, matrix: AffinePtr, rect: Rect);
        "CGPathCloseSubpath" => fn(path: Obj);
        // UIKit
        "UIGraphicsBeginImageContext" => fn(size: Size);
        "UIGraphicsBeginImageContextWithOptions" => fn(size: Size, opaque: Bool, scale: Float);
        "UIGraphicsGetCurrentContext" => fn() -> Obj;
        "UIGraphicsPushContext" => fn(context: Obj);
        "UIGraphicsPopContext" => fn();
        "UIGraphicsGetImageFromCurrentImageContext" => fn() -> Obj;
        "UIGraphicsEndImageContext" => fn();
        "UIImagePNGRepresentation" => fn(image: Obj) -> Obj;
        "UIImageJPEGRepresentation" => fn(image: Obj, quality: Float) -> Obj;
        "UIImageWriteToSavedPhotosAlbum" => fn(image: Obj, target: Obj, selector: Sel, context: Ptr);
        "UIRectFill" => fn(rect: Rect);
    });
    special();
    for name in ["CGRectZero", "CGRectNull"] {
        super::struct_constant::<Rect>(name);
    }
    super::super::data("CGRectInfinite", || {
        let guest = super::super::alloc_permanent(16, 4);
        Rect::new(
            -(f32::MAX as f64) / 2.0,
            -(f32::MAX as f64) / 2.0,
            f32::MAX as f64,
            f32::MAX as f64,
        )
        .write_guest(guest);
        guest
    });
    super::struct_constant::<Point>("CGPointZero");
    super::struct_constant::<Size>("CGSizeZero");
    super::struct_constant::<[f64; 4]>("UIEdgeInsetsZero");
    super::struct_constant::<Transform>("CGAffineTransformIdentity");
    super::struct_constant::<Transform3D>("CATransform3DIdentity");
}

fn function(name: &str, handler: Option<Handler>) {
    super::super::function(name, handler.expect(name));
}

/// Reads `count` guest 32-bit `CGFloat`s as host 64-bit doubles.
fn guest_floats(address: u32, count: usize) -> Vec<f64> {
    (0..count as u32)
        .map(|i| f32::from_bits(mem().read_u32(address + i * 4)) as f64)
        .collect()
}

/// Host release callback invoked when a `CGDataProvider`'s reference count hits zero.
extern "C" fn release_trampoline(key: usize, _data: usize, _size: usize) {
    let callback = RELEASES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    let Some((callback_address, info, data, size)) = callback else {
        return;
    };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    if let Err(error) = super::super::call(uc, callback_address, &[info, data, size]) {
        runtime::stop_with_fault(uc, format!("CGDataProvider release callback: {error}"));
    }
}

fn special() {
    // CGBitmapContextCreate(data, width, height, bitsPerComponent, bytesPerRow, space, info):
    // with no memory given, the pixels go in guest memory (the game may read them).
    function(
        "CGBitmapContextCreate",
        handler!(|uc, args| {
            let (data, width, height, bits_per_component, bytes_per_row, space, info) = (
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            type Create = unsafe extern "C" fn(*mut u8, usize, usize, usize, usize, usize, u32) -> usize;
            let Some(create) = host_fn!("CGBitmapContextCreate": Create) else {
                return super::no_host_function(uc, "CGBitmapContextCreate");
            };
            let space = object_to_host(space);
            let (width, height, bits_per_component) = (width as usize, height as usize, bits_per_component as usize);
            if data != 0 {
                return Ret::U32(object_to_guest(unsafe {
                    create(
                        mem().host(data),
                        width,
                        height,
                        bits_per_component,
                        bytes_per_row as usize,
                        space,
                        info,
                    )
                }));
            }
            // The host's own choice of row size, then the same context over guest memory.
            let probe = unsafe {
                create(
                    std::ptr::null_mut(),
                    width,
                    height,
                    bits_per_component,
                    bytes_per_row as usize,
                    space,
                    info,
                )
            };
            if probe == 0 {
                return Ret::U32(0);
            }
            type Get = unsafe extern "C" fn(usize) -> usize;
            let row = host_fn!("CGBitmapContextGetBytesPerRow": Get).map_or(0, |get| unsafe { get(probe) });
            if let Some(release) = host_fn!("CGContextRelease": unsafe extern "C" fn(usize)) {
                unsafe { release(probe) };
            }
            let pixels = super::super::alloc((row * height) as u32);
            unsafe { std::ptr::write_bytes(mem().host(pixels), 0, row * height) };
            let context = unsafe { create(mem().host(pixels), width, height, bits_per_component, row, space, info) };
            if context == 0 {
                super::super::free(pixels);
                return Ret::U32(0);
            }
            OWN_PIXELS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(context, pixels);
            Ret::U32(object_to_guest(context))
        }),
    );
    function(
        "CGContextRelease",
        handler!(|_uc, args| {
            let context = object_to_host(args.u32());
            if context == 0 {
                return Ret::Void;
            }
            if let Some(release) = host_fn!("CGContextRelease": unsafe extern "C" fn(usize)) {
                unsafe { release(context) };
            }
            // A context that is gone has no memory any more.
            let gone = host_fn!("CGBitmapContextGetData": unsafe extern "C" fn(usize) -> *mut u8)
                .is_some_and(|get| unsafe { get(context) }.is_null());
            if gone {
                if let Some(pixels) = OWN_PIXELS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&context))
                {
                    super::super::free(pixels);
                }
            }
            Ret::Void
        }),
    );
    function(
        "CGBitmapContextGetData",
        handler!(|_uc, args| {
            let context = object_to_host(args.u32());
            let data = host_fn!("CGBitmapContextGetData": unsafe extern "C" fn(usize) -> *mut u8)
                .map_or(std::ptr::null_mut(), |get| unsafe { get(context) });
            Ret::U32(guest_address(data as usize).unwrap_or_else(|| {
                if !data.is_null() {
                    crate::log!("CGBitmapContextGetData: the context's pixels are outside guest memory");
                }
                0
            }))
        }),
    );
    // CGGradientCreateWithColorComponents(space, components, locations, count).
    function(
        "CGGradientCreateWithColorComponents",
        handler!(|uc, args| {
            let (space, components, locations, count) =
                (object_to_host(args.u32()), args.u32(), args.u32(), args.u32() as usize);
            type Count = unsafe extern "C" fn(usize) -> usize;
            type Create = unsafe extern "C" fn(usize, *const f64, *const f64, usize) -> usize;
            let per = host_fn!("CGColorSpaceGetNumberOfComponents": Count)
                .map_or(0, |get_count| unsafe { get_count(space) })
                + 1;
            let Some(create) = host_fn!("CGGradientCreateWithColorComponents": Create) else {
                return super::no_host_function(uc, "CGGradientCreateWithColorComponents");
            };
            if components == 0 || per < 2 || count == 0 {
                return Ret::U32(0);
            }
            let values = guest_floats(components, per * count);
            let stops = (locations != 0).then(|| guest_floats(locations, count));
            let gradient = unsafe {
                create(
                    space,
                    values.as_ptr(),
                    stops.as_ref().map_or(std::ptr::null(), |slice| slice.as_ptr()),
                    count,
                )
            };
            Ret::U32(object_to_guest(gradient))
        }),
    );
    // CGGradientCreateWithColors(space, colors, locations): one location per colour.
    function(
        "CGGradientCreateWithColors",
        handler!(|uc, args| {
            let (space, colors, locations) = (object_to_host(args.u32()), object_to_host(args.u32()), args.u32());
            type Create = unsafe extern "C" fn(usize, usize, *const f64) -> usize;
            let Some(create) = host_fn!("CGGradientCreateWithColors": Create) else {
                return super::no_host_function(uc, "CGGradientCreateWithColors");
            };
            let stops = (locations != 0 && collections::is_array(colors))
                .then(|| guest_floats(locations, collections::array_items(colors).len()));
            Ret::U32(object_to_guest(unsafe {
                create(
                    space,
                    colors,
                    stops.as_ref().map_or(std::ptr::null(), |slice| slice.as_ptr()),
                )
            }))
        }),
    );
    // CGImageMaskCreate(width, height, bpc, bpp, bytesPerRow, provider, decode, interpolate):
    // the decode array is two CGFloats.
    function(
        "CGImageMaskCreate",
        handler!(|uc, args| {
            let (width, height, bits_per_component, bits_per_pixel, bytes_per_row) = (
                args.u32() as usize,
                args.u32() as usize,
                args.u32() as usize,
                args.u32() as usize,
                args.u32() as usize,
            );
            let (provider, decode, interpolate) = (object_to_host(args.u32()), args.u32(), args.u32() & 0xff != 0);
            type Create = unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, *const f64, bool) -> usize;
            let Some(create) = host_fn!("CGImageMaskCreate": Create) else {
                return super::no_host_function(uc, "CGImageMaskCreate");
            };
            let range = (decode != 0).then(|| guest_floats(decode, 2));
            let mask = unsafe {
                create(
                    width,
                    height,
                    bits_per_component,
                    bits_per_pixel,
                    bytes_per_row,
                    provider,
                    range.as_ref().map_or(std::ptr::null(), |slice| slice.as_ptr()),
                    interpolate,
                )
            };
            Ret::U32(object_to_guest(mask))
        }),
    );
    // CGImageGetDecode: a guest copy of a mask's two decode values as floats, kept per image.
    function(
        "CGImageGetDecode",
        handler!(|_uc, args| {
            let image = object_to_host(args.u32());
            let values = host_fn!("CGImageGetDecode": unsafe extern "C" fn(usize) -> *const f64)
                .map_or(std::ptr::null(), |get| unsafe { get(image) });
            if values.is_null() {
                return Ret::U32(0);
            }
            let guest = *DECODES
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .entry(image)
                .or_insert_with(|| super::super::alloc_permanent(8, 4));
            for i in 0..2 {
                mem().write_u32(guest + i as u32 * 4, (unsafe { *values.add(i) } as f32).to_bits());
            }
            Ret::U32(guest)
        }),
    );
    // CGPointMakeWithDictionaryRepresentation(dict, *point): the point as guest floats.
    function(
        "CGPointMakeWithDictionaryRepresentation",
        handler!(|uc, args| {
            let (dictionary, out) = (object_to_host(args.u32()), args.u32());
            type Make = unsafe extern "C" fn(usize, *mut Point) -> bool;
            let Some(make) = host_fn!("CGPointMakeWithDictionaryRepresentation": Make) else {
                return super::no_host_function(uc, "CGPointMakeWithDictionaryRepresentation");
            };
            let mut point = Point::default();
            let made = out != 0 && unsafe { make(dictionary, &mut point) };
            if made {
                GuestStruct::write_guest(&point, out);
            }
            Ret::U32(made as u32)
        }),
    );
    // CGColorGetComponents: a guest copy as floats, kept per colour.
    function(
        "CGColorGetComponents",
        handler!(|_uc, args| {
            let color = object_to_host(args.u32());
            type Get = unsafe extern "C" fn(usize) -> *const f64;
            type Count = unsafe extern "C" fn(usize) -> usize;
            let values = host_fn!("CGColorGetComponents": Get).map_or(std::ptr::null(), |get| unsafe { get(color) });
            let count =
                host_fn!("CGColorGetNumberOfComponents": Count).map_or(0, |get_count| unsafe { get_count(color) });
            if values.is_null() || count == 0 {
                return Ret::U32(0);
            }
            let guest = *COMPONENTS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .entry(color)
                .or_insert_with(|| super::super::alloc_permanent(count as u32 * 4, 4));
            for i in 0..count {
                mem().write_u32(guest + i as u32 * 4, (unsafe { *values.add(i) } as f32).to_bits());
            }
            Ret::U32(guest)
        }),
    );
    // CGContextStrokeLineSegments(context, points, count).
    function(
        "CGContextStrokeLineSegments",
        handler!(|uc, args| {
            let (context, points, count) = (object_to_host(args.u32()), args.u32(), args.u32() as usize);
            let Some(stroke) =
                host_fn!("CGContextStrokeLineSegments": unsafe extern "C" fn(usize, *const Point, usize))
            else {
                return super::no_host_function(uc, "CGContextStrokeLineSegments");
            };
            let values = guest_floats(points, count * 2);
            let host: Vec<Point> = values
                .chunks_exact(2)
                .map(|pair| Point { x: pair[0], y: pair[1] })
                .collect();
            unsafe { stroke(context, host.as_ptr(), host.len()) };
            Ret::Void
        }),
    );
    // CGContextSetLineDash(context, phase, lengths, count): CGFloat lengths.
    function(
        "CGContextSetLineDash",
        handler!(|uc, args| {
            let (context, phase, lengths, count) = (
                object_to_host(args.u32()),
                f32::from_bits(args.u32()) as f64,
                args.u32(),
                args.u32() as usize,
            );
            let Some(set) = host_fn!("CGContextSetLineDash": unsafe extern "C" fn(usize, f64, *const f64, usize))
            else {
                return super::no_host_function(uc, "CGContextSetLineDash");
            };
            let values = if lengths == 0 {
                Vec::new()
            } else {
                guest_floats(lengths, count.min(MAX_DASH_LENGTHS))
            };
            unsafe {
                set(
                    context,
                    phase,
                    if values.is_empty() {
                        std::ptr::null()
                    } else {
                        values.as_ptr()
                    },
                    values.len(),
                )
            };
            Ret::Void
        }),
    );
    // CGDataProviderCreateWithData(info, data, size, release): the release
    // callback is guest code. The host counts the provider's references and
    // calls `release_trampoline` on the last one, with a key standing in for
    // `info`; the guest callback then runs here, where guest code can.
    function(
        "CGDataProviderCreateWithData",
        handler!(|uc, args| {
            let (info, data, size, release) = (args.u32(), args.u32(), args.u32(), args.u32());
            type Create = unsafe extern "C" fn(usize, *const u8, usize, usize) -> usize;
            let Some(create) = host_fn!("CGDataProviderCreateWithData": Create) else {
                return super::no_host_function(uc, "CGDataProviderCreateWithData");
            };
            let provider = if release == 0 {
                unsafe { create(info as usize, mem().host_or_null(data), size as usize, 0) }
            } else {
                let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
                RELEASES
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get_or_insert_with(HashMap::new)
                    .insert(key, (release, info, data, size));
                unsafe {
                    create(
                        key,
                        mem().host_or_null(data),
                        size as usize,
                        release_trampoline as usize,
                    )
                }
            };
            Ret::U32(object_to_guest(provider))
        }),
    );
    function(
        "CGDataProviderRelease",
        handler!(|_uc, args| {
            let provider = object_to_host(args.u32());
            if provider != 0 {
                if let Some(release) = host_fn!("CGDataProviderRelease": unsafe extern "C" fn(usize)) {
                    unsafe { release(provider) };
                }
            }
            Ret::Void
        }),
    );
}

/// Returns the guest address of a host pointer inside guest memory.
fn guest_address(host: usize) -> Option<u32> {
    let base = mem().host(0) as usize;
    (host >= base && host - base < (1usize << 32)).then(|| (host - base) as u32)
}
