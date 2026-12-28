//! The `CIContext` class: renders images into `CGImage`s, memory, pixel buffers and screens.
//!
//! Used by `super::register`; `super::image` renders through it. Uses
//! `super::{recipe, raster, image, pixels, gl_draw}`, `drawing`, `core_data` objects and the
//! object runtime. Rendering happens on the processor.
//!
//! Main parts, in order: `ContextState`, public rendering helpers, `register`, the makers and
//! the drawing and rendering methods.

use super::image::recipe_of;
use super::pixels::write_buffer;
use super::raster::{to_encoded, Area};
use super::recipe::{covering, intersection, is_empty, is_endless, Recipe};
use super::{adopt, counted_class, gl_draw, make, payload, release_object, retain_object, Payload};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{
    draw_image_in, make_image, space_create_rgb, uikit_image_from_cg, Bitmap, Space, PREMULTIPLIED_LAST,
};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols;
use std::sync::OnceLock;

/// Small enough a file without visible loss.
const JPEG_QUALITY: f64 = 0.9;
/// `kCIFormatARGB8`, `kCIFormatRGBA8` and `kCIFormatBGRA8`.
const FORMAT_ARGB8: i32 = 265;
const FORMAT_RGBA8: i32 = 264;
const FORMAT_BGRA8: i32 = 266;
/// `kEAGLRenderingAPIOpenGLES1`, which Core Image can't draw with.
const OPENGL_ES_1: usize = 1;
/// The largest input and output images a context takes.
const LARGEST_SIZE: Size = Size {
    width: 16_384.0,
    height: 16_384.0,
};

/// Where a context draws.
#[derive(Clone, Copy)]
enum Target {
    /// Only images and buffers asked for by name.
    Offscreen,
    /// A `CGContext`, kept.
    Picture(Id),
    /// An `EAGLContext`, kept.
    Screen(Id),
}

#[derive(Clone, Copy)]
pub(super) struct ContextState {
    /// Filters work in linear light unless the game turned color management off.
    linear: bool,
    target: Target,
}

impl ContextState {
    pub(super) fn release(self) {
        if let Target::Picture(object) | Target::Screen(object) = self.target {
            release_object(object);
        }
    }
}

/// The area rendered as premultiplied 8-bit sRGB (working values when `linear` is off or
/// `encode` is), top row first.
fn rendered(recipe: &Recipe, area: Area, linear: bool, encode: bool) -> Option<Vec<u8>> {
    let raster = recipe.render(area, linear)?;
    let mut bytes = Vec::with_capacity(raster.pixels.len() * 4);
    if area.width == 0 {
        return Some(bytes);
    }
    for row in raster.pixels.chunks_exact(area.width).rev() {
        for &pixel in row {
            let alpha = pixel[3].clamp(0.0, 1.0);
            let channel = |value: f32| {
                let value = if linear && encode && alpha > 0.0 {
                    to_encoded((value / alpha).clamp(0.0, 1.0)) * alpha
                } else {
                    value.clamp(0.0, alpha)
                };
                (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            };
            bytes.extend_from_slice(&[
                channel(pixel[0]),
                channel(pixel[1]),
                channel(pixel[2]),
                (alpha * 255.0 + 0.5) as u8,
            ]);
        }
    }
    Some(bytes)
}

/// A retained `CGImage` of `area`, or 0 when it is empty or too large.
pub(super) fn picture_of(recipe: &Recipe, area: Area, linear: bool) -> Id {
    if area.width == 0 || area.height == 0 {
        return 0;
    }
    let Some(data) = rendered(recipe, area, linear, true) else {
        return 0;
    };
    make_image(Bitmap {
        width: area.width,
        height: area.height,
        bits_per_pixel: 32,
        bytes_per_row: area.width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

pub(super) fn register() {
    let class = counted_class("CIContext");
    class_methods(
        class,
        &[
            ("context", context as usize),
            ("contextWithOptions:", context_with_options as usize),
            ("contextWithCGContext:options:", context_with_picture as usize),
            ("contextWithEAGLContext:", context_with_screen as usize),
            ("contextWithEAGLContext:options:", context_with_screen_options as usize),
            ("contextWithMTLDevice:", context_with_device as usize),
            ("contextWithMTLDevice:options:", context_with_device_options as usize),
        ],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithOptions:", init_with_options as usize),
            ("createCGImage:fromRect:", create_image as usize),
            ("createCGImage:fromRect:format:colorSpace:", create_image_in as usize),
            ("drawImage:inRect:fromRect:", draw_in_rect as usize),
            ("drawImage:atPoint:fromRect:", draw_at_point as usize),
            ("render:toCVPixelBuffer:", render_to_buffer as usize),
            (
                "render:toCVPixelBuffer:bounds:colorSpace:",
                render_to_buffer_in as usize,
            ),
            (
                "render:toBitmap:rowBytes:bounds:format:colorSpace:",
                render_to_bytes as usize,
            ),
            ("inputImageMaximumSize", largest_size as usize),
            ("outputImageMaximumSize", largest_size as usize),
            ("workingColorSpace", working_space as usize),
            (
                "PNGRepresentationOfImage:format:colorSpace:options:",
                png_of_image as usize,
            ),
            ("JPEGRepresentationOfImage:colorSpace:options:", jpeg_of_image as usize),
            ("clearCaches", nothing as usize),
            ("reclaimResources", nothing as usize),
        ],
    );
}

/// Working space is linear light unless color management is off (`NSNull`) or a non-linear
/// working color space such as sRGB was requested explicitly.
fn is_linear(options: Id) -> bool {
    if options == 0 || !collections::is_dictionary(options) {
        return true;
    }
    let null = runtime::class_named("NSNull");
    for (key, value) in collections::dictionary_pairs(options) {
        if string::get(key) != "working_color_space" {
            continue;
        }
        if value == 0 || runtime::is_kind_of(value, null) {
            return false;
        }
        if let Some(space_name) = crate::apple::graphics::drawing::space_name_of(value) {
            return space_name.contains("Linear");
        }
        return false;
    }
    true
}

fn state(target: Target, options: Id) -> Payload {
    Payload::Context(ContextState {
        linear: is_linear(options),
        target,
    })
}

fn new_context(class: Class, target: Target, options: Id) -> Id {
    counted::autorelease(make(class, state(target, options)))
}

fn state_of(context: Id) -> ContextState {
    match payload(context) {
        Some(Payload::Context(state)) => state,
        _ => ContextState {
            linear: true,
            target: Target::Offscreen,
        },
    }
}

extern "C" fn context(class: Class, _: Sel) -> Id {
    new_context(class, Target::Offscreen, 0)
}

extern "C" fn context_with_options(class: Class, _: Sel, options: Id) -> Id {
    new_context(class, Target::Offscreen, options)
}

extern "C" fn context_with_picture(class: Class, _: Sel, picture: Id, options: Id) -> Id {
    if picture == 0 {
        return 0;
    }
    new_context(class, Target::Picture(retain_object(picture)), options)
}

extern "C" fn context_with_screen(class: Class, selector: Sel, screen: Id) -> Id {
    context_with_screen_options(class, selector, screen, 0)
}

extern "C" fn context_with_screen_options(class: Class, _: Sel, screen: Id, options: Id) -> Id {
    if screen == 0 || runtime::send(screen, "API", &[]) == OPENGL_ES_1 {
        return 0;
    }
    new_context(class, Target::Screen(retain_object(screen)), options)
}

/// There is no Metal device here, so there is no context for one.
extern "C" fn context_with_device(_: Class, _: Sel, _device: Id) -> Id {
    0
}

extern "C" fn context_with_device_options(_: Class, _: Sel, _device: Id, _options: Id) -> Id {
    0
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    adopt(this, state(Target::Offscreen, 0))
}

extern "C" fn init_with_options(this: Id, _: Sel, options: Id) -> Id {
    adopt(this, state(Target::Offscreen, options))
}

fn image_of(this: Id, image: Id, rect: Rect, encode: bool) -> Id {
    let Some(recipe) = recipe_of(image) else { return 0 };
    if is_endless(rect) || is_empty(rect) || is_empty(intersection(rect, recipe.extent())) {
        return 0;
    }
    let linear = state_of(this).linear;
    let area = covering(rect);
    let Some(data) = rendered(&recipe, area, linear, encode) else {
        return 0;
    };
    make_image(Bitmap {
        width: area.width,
        height: area.height,
        bits_per_pixel: 32,
        bytes_per_row: area.width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

extern "C" fn create_image(this: Id, _: Sel, image: Id, rect: Rect) -> Id {
    image_of(this, image, rect, true)
}

/// Every format gives an 8-bit picture; a nil color space leaves the working values as they are.
extern "C" fn create_image_in(this: Id, _: Sel, image: Id, rect: Rect, _format: i32, space: Id) -> Id {
    image_of(this, image, rect, space != 0)
}

/// The color space filters work in, made once.
extern "C" fn working_space(_: Id, _: Sel) -> Id {
    static SPACE: OnceLock<Id> = OnceLock::new();
    *SPACE.get_or_init(|| space_create_rgb())
}

/// A whole image as a `UIImage`, for `UIKit` to pack.
fn whole_picture(this: Id, image: Id) -> Option<Id> {
    let recipe = recipe_of(image)?;
    let picture = image_of(this, image, recipe.extent(), true);
    let made = uikit_image_from_cg(picture, 1.0, 0);
    counted::release(picture);
    Some(made)
}

extern "C" fn png_of_image(this: Id, _: Sel, image: Id, _format: i32, _space: Id, _options: Id) -> Id {
    let Some((address, _)) = symbols::lookup("_UIImagePNGRepresentation") else {
        return 0;
    };
    let packed: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(address) };
    whole_picture(this, image).map_or(0, |picture| packed(picture))
}

extern "C" fn jpeg_of_image(this: Id, _: Sel, image: Id, _space: Id, _options: Id) -> Id {
    let Some((address, _)) = symbols::lookup("_UIImageJPEGRepresentation") else {
        return 0;
    };
    let packed: extern "C" fn(Id, f64) -> Id = unsafe { std::mem::transmute(address) };
    whole_picture(this, image).map_or(0, |picture| packed(picture, JPEG_QUALITY))
}

/// Draws the part `from` of an image into `into` of the context's screen or `CGContext`.
fn draw(this: Id, image: Id, into: Rect, from: Rect) {
    let Some(recipe) = recipe_of(image) else { return };
    if is_endless(from) || is_empty(from) || is_empty(into) {
        return;
    }
    let state = state_of(this);
    let area = covering(from);
    match state.target {
        Target::Offscreen => {
            crate::log!("CoreImage: this CIContext has nothing to draw into");
        }
        Target::Picture(canvas) => {
            let picture = picture_of(&recipe, area, state.linear);
            if picture != 0 {
                draw_image_in(canvas, into, picture);
                counted::release(picture);
            }
        }
        Target::Screen(screen) => {
            if let Some(bytes) = rendered(&recipe, area, state.linear, true) {
                gl_draw::draw(screen, &bytes, area.width, area.height, into);
            }
        }
    }
}

extern "C" fn draw_in_rect(this: Id, _: Sel, image: Id, into: Rect, from: Rect) {
    draw(this, image, into, from);
}

extern "C" fn draw_at_point(this: Id, _: Sel, image: Id, at: Point, from: Rect) {
    let into = Rect {
        origin: at,
        size: from.size,
    };
    draw(this, image, into, from);
}

/// Renders `bounds` of the image into the buffer's top-left corner.
fn fill_buffer(this: Id, recipe: &Recipe, buffer: Id, bounds: Rect, encode: bool) {
    let area = covering(bounds);
    let Some(bytes) = rendered(recipe, area, state_of(this).linear, encode) else {
        return;
    };
    if !write_buffer(buffer, &bytes, area.width, area.height) {
        crate::log!("CoreImage: only BGRA, RGBA and ARGB pixel buffers can be rendered into");
    }
}

fn buffer_bounds(buffer: Id) -> Rect {
    crate::apple::media::core_video::buffer_of(buffer).map_or_else(Rect::default, |found| {
        let found = found.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        Rect::new(0.0, 0.0, found.width as f64, found.height as f64)
    })
}

extern "C" fn render_to_buffer(this: Id, _: Sel, image: Id, buffer: Id) {
    if let Some(recipe) = recipe_of(image) {
        fill_buffer(this, &recipe, buffer, buffer_bounds(buffer), true);
    }
}

extern "C" fn render_to_buffer_in(this: Id, _: Sel, image: Id, buffer: Id, bounds: Rect, space: Id) {
    if let Some(recipe) = recipe_of(image) {
        if !is_endless(bounds) {
            fill_buffer(this, &recipe, buffer, bounds, space != 0);
        }
    }
}

extern "C" fn render_to_bytes(
    this: Id,
    _: Sel,
    image: Id,
    target: *mut u8,
    row_bytes: isize,
    bounds: Rect,
    format: i32,
    space: Id,
) {
    let Some(recipe) = recipe_of(image) else { return };
    if target.is_null() || is_endless(bounds) || is_empty(bounds) {
        return;
    }
    // Which rendered channel each of the four stored bytes takes.
    let order: [usize; 4] = match format {
        FORMAT_RGBA8 => [0, 1, 2, 3],
        FORMAT_BGRA8 => [2, 1, 0, 3],
        FORMAT_ARGB8 => [3, 0, 1, 2],
        _ => {
            crate::log!("CoreImage: rendering to memory in format {format} isn't supported");
            return;
        }
    };
    let area = covering(bounds);
    let Some(bytes) = rendered(&recipe, area, state_of(this).linear, space != 0) else {
        return;
    };
    let columns = area.width.min(row_bytes.unsigned_abs() / 4);
    let rows = area.height.min(bounds.size.height.max(0.0) as usize);
    for (row, pixels) in bytes.chunks_exact(area.width * 4).take(rows).enumerate() {
        let line = unsafe { std::slice::from_raw_parts_mut(target.offset(row as isize * row_bytes), columns * 4) };
        for (stored, pixel) in line.chunks_exact_mut(4).zip(pixels.chunks_exact(4)) {
            for (byte, &channel) in stored.iter_mut().zip(&order) {
                *byte = pixel[channel];
            }
        }
    }
}

extern "C" fn largest_size(_this: Id, _: Sel) -> Size {
    LARGEST_SIZE
}

extern "C" fn nothing(_this: Id, _: Sel) {}
