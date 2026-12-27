//! Core Graphics `CGBitmapContext`/`CGContext` C calls and UIKit image-context stack.
//!
//! Used by `super` (`apple::graphics::drawing`), `bezier`, `uikit`, `nib`, `render`, `shapes`,
//! and `text` to create and lock bitmap contexts, manipulate transforms and graphics state,
//! dispatch Core Graphics draw calls, and manage the thread-local UIKit graphics stack.
//!
//! Uses `super::canvas_state`, `super::color_space`, `super::image_objects`, `super::picture_files`,
//! `super::pixel_format`, `super::text`, `super::ui_image`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::counted`, `crate::apple::screens::views`, and `crate::loader::symbols`.
//!
//! Main parts, in order: thread-local UIKit context stack, public context/drawing helpers (plus
//! test context helpers), shared context locking and registration, and Core Graphics/UIKit C calls.

use std::cell::RefCell;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use super::canvas_state::{Canvas, ContextState};
use super::color_space::{color_rgba, space_object, space_of, Gradient};
use super::image_objects::{classes, complain, drawable, is_mask, make_image, mask_in_color, state, wrap};
use super::picture_files::draw_log;
use super::pixel_format::{Space, NONE_SKIP_FIRST, ORDER_32_LITTLE, PREMULTIPLIED_FIRST};
use super::text::{color_glyph, Line, LoadedFace, TextLook};
use super::ui_image::uikit_image_from_cg;
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

thread_local! {
    static CONTEXTS: RefCell<Vec<ImageContext>> = const { RefCell::new(Vec::new()) };
}

struct ImageContext {
    context: Id,
    scale: f64,
    /// True when created by `UIGraphicsBeginImageContext*`, false for `UIGraphicsPushContext`.
    own: bool,
}

/// Returns the current UIKit graphics context (`UIGraphicsGetCurrentContext`), or 0 when none.
pub fn current_ui_context() -> Id {
    current_context()
}

/// `CGContextDrawImage`.
pub fn draw_image_in(context: Id, rect: Rect, picture: Id) {
    context_draw_image(context, rect, picture);
}

pub fn save_state(context: Id) {
    context_save_gstate(context);
}

pub fn restore_state(context: Id) {
    context_restore_gstate(context);
}

/// Scales the context's current alpha by `alpha` (clamped to `0..=1`).
pub fn multiply_alpha(context: Id, alpha: f64) {
    if let Some(mut canvas_guard) = canvas("-[UIBezierPath fillWithBlendMode:alpha:]", context) {
        canvas_guard.state.alpha = (canvas_guard.state.alpha * alpha).clamp(0.0, 1.0);
    }
}

/// Sets the context's alpha and `CGBlendMode`, as `-[UIBezierPath fillWithBlendMode:alpha:]` does.
pub fn set_alpha_and_blend(context: Id, alpha: f64, blend_mode: i32) {
    if let Some(mut canvas_guard) = canvas("-[UIBezierPath fillWithBlendMode:alpha:]", context) {
        (canvas_guard.state.alpha, canvas_guard.state.blend_mode) = (alpha.clamp(0.0, 1.0), blend_mode);
    }
}

/// Sets a context's fill color (`-[UIColor setFill]`).
pub fn set_fill_in(context: Id, rgba: [f64; 4]) {
    if let Some(mut canvas_guard) = canvas("-[UIColor setFill]", context) {
        canvas_guard.state.fill = rgba;
    }
}

/// Sets a context's stroke color (`-[UIColor setStroke]`).
pub fn set_stroke_in(context: Id, rgba: [f64; 4]) {
    if let Some(mut canvas_guard) = canvas("-[UIColor setStroke]", context) {
        canvas_guard.state.stroke = rgba;
    }
}

/// Returns a context's `(ctm, text_matrix)`, if `context` is valid.
pub(crate) fn context_text_transform(context: Id) -> Option<(Transform, Transform)> {
    let canvas_guard = canvas("CoreText", context)?;
    Some((canvas_guard.state.ctm, canvas_guard.text_matrix))
}

/// Updates a context's text drawing position (`CGContextSetTextPosition` / CoreText advance).
pub(crate) fn set_context_text_position(context: Id, position: Point) {
    if let Some(mut canvas_guard) = canvas("CoreText", context) {
        canvas_guard.text_matrix.tx = position.x;
        canvas_guard.text_matrix.ty = position.y;
    }
}

/// Draws a glyph that is a picture, like an emoji; false if this one is an outline.
pub(crate) fn draw_color_glyph_in(context: Id, loaded: LoadedFace, glyph: u16, matrix: Transform) -> bool {
    let Some(letter) = color_glyph(loaded, glyph) else {
        return false;
    };
    if let Some(mut surface) = canvas("CoreText", context) {
        surface.paint_color_glyph(&letter, matrix);
    }
    true
}

/// Renders a pre-transformed device-space glyph `outline` onto `context` respecting text mode.
pub(crate) fn draw_glyph_outline_in(
    context: Id,
    outline: &super::shapes::Outline,
    fill_override: Option<[f64; 4]>,
    stroke_override: Option<[f64; 4]>,
    stroke_width: Option<f64>,
) {
    let Some(mut surface) = canvas("CoreText", context) else {
        return;
    };
    let mode = surface.state.text_mode;
    let (mut fill, mut stroke) = match mode & 3 {
        0 => (true, false),
        1 => (false, true),
        2 => (true, true),
        _ => (false, false),
    };
    if let Some(width) = stroke_width {
        if width > 0.0 {
            fill = false;
            stroke = true;
        } else if width < 0.0 {
            fill = true;
            stroke = true;
        }
    }
    let clip = (4..=7).contains(&mode);
    if !fill && !stroke && !clip {
        return;
    }
    let saved_fill = surface.state.fill;
    let saved_stroke = surface.state.stroke;
    let saved_width = surface.state.line_width;
    if let Some(color) = fill_override {
        surface.state.fill = color;
    }
    if let Some(color) = stroke_override {
        surface.state.stroke = color;
    }
    if let Some(width) = stroke_width {
        if width != 0.0 {
            surface.state.line_width = width.abs();
        }
    }
    if fill || stroke {
        surface.shadowed(
            |target| target.outline_area(outline, stroke),
            |target, by| {
                let shifted = outline.moved(by);
                if fill {
                    target.fill_outline(&shifted, false);
                }
                if stroke {
                    target.stroke_outline(&shifted);
                }
            },
        );
    }
    if clip {
        surface.clip_to(outline, false);
    }
    surface.state.fill = saved_fill;
    surface.state.stroke = saved_stroke;
    surface.state.line_width = saved_width;
}

/// Runs `draw` inside a temporary UIKit context of `size` at `scale` and returns its `CGImage`.
///
/// Translates the context origin to `-origin`, sets `DeviceRGB` fill/stroke spaces as UIKit
/// does for `-drawRect:`, and cleans up any contexts pushed during `draw`.
pub fn draw_picture(size: Size, scale: f64, origin: Point, draw: impl FnOnce()) -> Id {
    graphics_begin_image_context_with_options(size, false, scale);
    let context = CONTEXTS.with(|stack| {
        stack
            .borrow()
            .last()
            .filter(|entry| entry.own)
            .map(|entry| entry.context)
    });
    let Some(context) = context else { return 0 };
    context_translate_ctm(context, -origin.x, -origin.y);
    if let Some(mut canvas_guard) = canvas("-[UIView drawRect:]", context) {
        // UIKit's -drawLayer:inContext: draws in DeviceRGB.
        (canvas_guard.state.fill_space, canvas_guard.state.stroke_space) = (Space::Rgb, Space::Rgb);
    }
    draw();
    // Clean up any extra contexts drawRect: pushed (down through this one if still present).
    let picture = bitmap_context_create_image(context);
    let left = CONTEXTS.with(|stack| {
        let mut stack = stack.borrow_mut();
        match stack.iter().rposition(|entry| entry.context == context) {
            Some(at) => stack.split_off(at),
            None => Vec::new(),
        }
    });
    for ended in left {
        counted::release(ended.context);
    }
    picture
}

/// Draws `look` into `rect` of the current UIKit context (`-[UILabel drawTextInRect:]`).
pub fn draw_text_here(look: &TextLook, rect: Rect) {
    let context = current_context();
    if context != 0 {
        draw_text_look("-[UILabel drawTextInRect:]", context, look, rect);
    }
}

/// Opens a 1x UIKit image context of `width` x `height` points for unit tests.
#[cfg(test)]
pub fn test_begin_context(width: f64, height: f64) -> Id {
    graphics_begin_image_context_with_options(Size { width, height }, false, 1.0);
    current_context()
}

/// Reads the current test image context as straight RGBA rows and closes it.
#[cfg(test)]
pub fn test_end_context() -> Vec<u8> {
    let picture = bitmap_context_create_image(current_context());
    let pixels = super::ui_image::straight_pixels(picture).unwrap_or_default();
    counted::release(picture);
    graphics_end_image_context();
    pixels
}

/// Builds a retained 1x `UIImage` filled with `rgba` for unit tests.
#[cfg(test)]
pub fn test_solid_image(width: f64, height: f64, rgba: [f64; 4]) -> Id {
    test_begin_context(width, height);
    test_fill(Rect::new(0.0, 0.0, width, height), rgba);
    let image = counted::retain(graphics_get_image_from_current_image_context());
    graphics_end_image_context();
    image
}

/// Fills `rect` in the current UIKit test context with `rgba` via `UIRectFill`.
#[cfg(test)]
pub fn test_fill(rect: Rect, rgba: [f64; 4]) {
    set_fill_in(current_context(), rgba);
    ui_rect_fill(rect);
}

/// Registers `CGBitmapContext*`, `CGContext*`, `UIGraphics*`, and `UIRectFill` C symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CGBitmapContextCreate", bitmap_context_create as usize);
    registry.function("CGBitmapContextCreateImage", bitmap_context_create_image as usize);
    registry.function("CGBitmapContextGetData", bitmap_context_get_data as usize);
    registry.function("CGBitmapContextGetWidth", bitmap_context_get_width as usize);
    registry.function("CGBitmapContextGetHeight", bitmap_context_get_height as usize);
    registry.function(
        "CGBitmapContextGetBytesPerRow",
        bitmap_context_get_bytes_per_row as usize,
    );
    registry.function(
        "CGBitmapContextGetBitsPerComponent",
        bitmap_context_get_bits_per_component as usize,
    );
    registry.function(
        "CGBitmapContextGetBitsPerPixel",
        bitmap_context_get_bits_per_pixel as usize,
    );
    registry.function("CGBitmapContextGetBitmapInfo", bitmap_context_get_bitmap_info as usize);
    registry.function("CGBitmapContextGetColorSpace", bitmap_context_get_color_space as usize);
    registry.function("CGContextConcatCTM", context_concat_ctm as usize);
    registry.function("CGContextTranslateCTM", context_translate_ctm as usize);
    registry.function("CGContextScaleCTM", context_scale_ctm as usize);
    registry.function("CGContextRotateCTM", context_rotate_ctm as usize);
    registry.function("CGContextGetCTM", context_get_ctm as usize);
    registry.function("CGContextSetTextMatrix", context_set_text_matrix as usize);
    registry.function("CGContextGetTextMatrix", context_get_text_matrix as usize);
    registry.function("CGContextSetTextPosition", context_set_text_position as usize);
    registry.function("CGContextGetTextPosition", context_get_text_position as usize);
    registry.function("CGContextSaveGState", context_save_gstate as usize);
    registry.function("CGContextRestoreGState", context_restore_gstate as usize);
    registry.function(
        "CGContextSetFillColorWithColor",
        context_set_fill_color_with_color as usize,
    );
    registry.function("CGContextSetRGBFillColor", context_set_rgb_fill_color as usize);
    registry.function("CGContextSetAlpha", context_set_alpha as usize);
    registry.function("CGContextFillRect", context_fill_rect as usize);
    registry.function("CGContextClearRect", context_clear_rect as usize);
    registry.function("CGContextDrawImage", context_draw_image as usize);
    registry.function("CGContextDrawLinearGradient", context_draw_linear_gradient as usize);
    registry.function("UIGraphicsBeginImageContext", graphics_begin_image_context as usize);
    registry.function(
        "UIGraphicsBeginImageContextWithOptions",
        graphics_begin_image_context_with_options as usize,
    );
    registry.function("UIGraphicsGetCurrentContext", graphics_get_current_context as usize);
    registry.function("UIRectFill", ui_rect_fill as usize);
    registry.function("UIGraphicsPushContext", graphics_push_context as usize);
    registry.function("UIGraphicsPopContext", graphics_pop_context as usize);
    registry.function(
        "UIGraphicsGetImageFromCurrentImageContext",
        graphics_get_image_from_current_image_context as usize,
    );
    registry.function("UIGraphicsEndImageContext", graphics_end_image_context as usize);
}

/// Locks a `CGContext` handle (even if closed) for exclusive access by the current thread.
pub(super) fn locked(context: Id) -> Option<MutexGuard<'static, Canvas>> {
    state::<ContextState>(context, classes().context)
        .map(|context_state| context_state.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

/// Locks a live `CGContext` for drawing, logging a complaint if the handle is invalid or closed.
pub(super) fn canvas(function: &str, context: Id) -> Option<MutexGuard<'static, Canvas>> {
    let found = locked(context).filter(|canvas_guard| !canvas_guard.data.is_null());
    if found.is_none() {
        complain(function, "context", context);
    }
    found
}

pub(crate) fn current_context() -> Id {
    CONTEXTS.with(|stack| stack.borrow().last().map_or(0, |entry| entry.context))
}

/// Draws lines of a laid out text into the current context, without what lies behind the letters. Letters without a
/// color of their own are black, whatever the context fills with.
pub(crate) fn draw_lines_here(lines: &[Line], origin: (f64, f64)) {
    if let Some(mut surface) = canvas("-[NSLayoutManager drawGlyphsForGlyphRange:atPoint:]", current_context()) {
        let before = std::mem::replace(&mut surface.state.fill, [0.0, 0.0, 0.0, 1.0]);
        surface.draw_letters(lines, origin, None);
        surface.state.fill = before;
    }
}

/// Draws `look` into `rect` of `context`.
pub(super) fn draw_text_look(function: &str, context: Id, look: &TextLook, rect: Rect) {
    if let Some(mut surface) = canvas(function, context) {
        surface.draw_look(look, rect);
    }
}

pub(super) extern "C" fn bitmap_context_create(
    data: *mut u8,
    width: usize,
    height: usize,
    bits_per_component: usize,
    bytes_per_row: usize,
    space: Id,
    info: u32,
) -> Id {
    match Canvas::new(
        data,
        width,
        height,
        bits_per_component,
        bytes_per_row,
        space_of(space),
        info,
    ) {
        Ok(canvas) => make_context(canvas),
        Err(reason) => {
            crate::log!("CGBitmapContextCreate: {reason}");
            0
        }
    }
}

pub(super) extern "C" fn bitmap_context_create_image(context: Id) -> Id {
    let snapshot = canvas("CGBitmapContextCreateImage", context).map(|mut canvas_guard| canvas_guard.snapshot());
    snapshot.map_or(0, make_image)
}

/// Returns the context's base pixel buffer pointer beneath any open transparency layers.
pub(super) extern "C" fn bitmap_context_get_data(context: Id) -> *mut u8 {
    locked(context).map_or(std::ptr::null_mut(), |canvas_guard| canvas_guard.base().3)
}

pub(super) extern "C" fn bitmap_context_get_width(context: Id) -> usize {
    locked(context).map_or(0, |canvas_guard| canvas_guard.base().0)
}

pub(super) extern "C" fn bitmap_context_get_height(context: Id) -> usize {
    locked(context).map_or(0, |canvas_guard| canvas_guard.base().1)
}

pub(super) extern "C" fn bitmap_context_get_bytes_per_row(context: Id) -> usize {
    locked(context).map_or(0, |canvas_guard| canvas_guard.base().2)
}

pub(super) extern "C" fn bitmap_context_get_bits_per_component(context: Id) -> usize {
    locked(context).map_or(0, |_| 8)
}

pub(super) extern "C" fn bitmap_context_get_bits_per_pixel(context: Id) -> usize {
    locked(context).map_or(0, |canvas_guard| canvas_guard.bits_per_pixel)
}

pub(super) extern "C" fn bitmap_context_get_bitmap_info(context: Id) -> u32 {
    locked(context).map_or(0, |canvas_guard| canvas_guard.info)
}

pub(super) extern "C" fn bitmap_context_get_color_space(context: Id) -> Id {
    let space = locked(context).map(|canvas_guard| canvas_guard.space);
    space.map_or(0, space_object)
}

pub(super) extern "C" fn context_concat_ctm(context: Id, transform: Transform) {
    if let Some(mut canvas_guard) = canvas("CGContextConcatCTM", context) {
        canvas_guard.state.ctm = geometry::tidy(geometry::concat(transform, canvas_guard.state.ctm));
    }
}

pub(super) extern "C" fn context_translate_ctm(context: Id, tx: f64, ty: f64) {
    context_concat_ctm(context, Transform { tx, ty, ..IDENTITY });
}

pub(super) extern "C" fn context_scale_ctm(context: Id, scale_x: f64, scale_y: f64) {
    context_concat_ctm(
        context,
        Transform {
            a: scale_x,
            d: scale_y,
            ..IDENTITY
        },
    );
}

pub(super) extern "C" fn context_rotate_ctm(context: Id, angle: f64) {
    let (sine, cosine) = angle.sin_cos();
    context_concat_ctm(
        context,
        Transform {
            a: cosine,
            b: sine,
            c: -sine,
            d: cosine,
            tx: 0.0,
            ty: 0.0,
        },
    );
}

pub(super) extern "C" fn context_get_ctm(context: Id) -> Transform {
    let ctm = canvas("CGContextGetCTM", context).map(|canvas_guard| canvas_guard.state.ctm);
    ctm.unwrap_or(IDENTITY)
}

pub(super) extern "C" fn context_save_gstate(context: Id) {
    if let Some(mut canvas_guard) = canvas("CGContextSaveGState", context) {
        let state = canvas_guard.state.clone();
        canvas_guard.saved.push(state);
    }
}

pub(super) extern "C" fn context_restore_gstate(context: Id) {
    if let Some(mut canvas_guard) = canvas("CGContextRestoreGState", context) {
        let floor = canvas_guard.layers.last().map_or(0, |layer| layer.saved_depth);
        if canvas_guard.saved.len() > floor {
            if let Some(saved) = canvas_guard.saved.pop() {
                canvas_guard.state = saved;
            }
        }
    }
}

pub(super) extern "C" fn context_set_fill_color_with_color(context: Id, color: Id) {
    let Some(rgba) = color_rgba(color) else { return };
    if let Some(mut canvas_guard) = canvas("CGContextSetFillColorWithColor", context) {
        canvas_guard.state.fill = rgba;
    }
}

pub(super) extern "C" fn context_set_rgb_fill_color(context: Id, red: f64, green: f64, blue: f64, alpha: f64) {
    if let Some(mut canvas_guard) = canvas("CGContextSetRGBFillColor", context) {
        canvas_guard.state.fill = [red, green, blue, alpha];
    }
}

pub(super) extern "C" fn context_set_alpha(context: Id, alpha: f64) {
    if let Some(mut canvas_guard) = canvas("CGContextSetAlpha", context) {
        canvas_guard.state.alpha = alpha.clamp(0.0, 1.0);
    }
}

pub(super) extern "C" fn context_fill_rect(context: Id, rect: Rect) {
    if let Some(mut canvas_guard) = canvas("CGContextFillRect", context) {
        canvas_guard.shadowed(
            |canvas_ref| canvas_ref.rect_area(rect),
            |canvas_mut, _| canvas_mut.fill_rect(rect),
        );
    }
}

pub(super) extern "C" fn context_clear_rect(context: Id, rect: Rect) {
    if let Some(mut canvas_guard) = canvas("CGContextClearRect", context) {
        canvas_guard.clear_rect(rect);
    }
}

pub(super) extern "C" fn context_draw_image(context: Id, rect: Rect, picture: Id) {
    // Resolve picture pixels before locking the context in case it needs the runtime.
    let Some(bitmap) = drawable(picture) else {
        complain("CGContextDrawImage", "image", picture);
        return;
    };
    let mask = is_mask(picture);
    let began = Instant::now();
    if let Some(mut canvas_guard) = canvas("CGContextDrawImage", context) {
        if !mask {
            canvas_guard.shadowed(
                |canvas_ref| canvas_ref.rect_area(rect),
                |canvas_mut, _| canvas_mut.draw_image(rect, &bitmap),
            );
        } else if let Some(painted) = mask_in_color(&bitmap, canvas_guard.state.fill) {
            // An image mask paints the active fill color wherever it lets through.
            canvas_guard.shadowed(
                |canvas_ref| canvas_ref.rect_area(rect),
                |canvas_mut, _| canvas_mut.draw_image(rect, &painted),
            );
        }
        // IOS_DRAW_LOG=1: log slow image draws over 3 ms.
        let took = began.elapsed().as_secs_f64() * 1000.0;
        if took > 3.0 && draw_log() {
            let ctm = canvas_guard.state.ctm;
            crate::log!(
                "CGContextDrawImage {}x{} (info {:#x}) into {}x{} (info {:#x}) rect {:.1}x{:.1} ctm {:.3} {:.3} {:.3} {:.3} blend {} clip {} in {took:.1} ms",
                bitmap.width, bitmap.height, bitmap.info, canvas_guard.width, canvas_guard.height, canvas_guard.info,
                rect.size.width, rect.size.height, ctm.a, ctm.b, ctm.c, ctm.d,
                canvas_guard.state.blend_mode, canvas_guard.state.clip.is_some()
            );
        }
    }
}

pub(super) extern "C" fn context_draw_linear_gradient(
    context: Id,
    gradient: Id,
    start: Point,
    end: Point,
    options: u32,
) {
    let Some(gradient_state) = state::<Gradient>(gradient, classes().gradient) else {
        complain("CGContextDrawLinearGradient", "gradient", gradient);
        return;
    };
    if let Some(mut canvas_guard) = canvas("CGContextDrawLinearGradient", context) {
        canvas_guard.shadowed(Canvas::whole, |canvas_mut, _| {
            canvas_mut.draw_linear_gradient(gradient_state, start, end, options)
        });
    }
}

pub(super) extern "C" fn graphics_begin_image_context_with_options(size: Size, opaque: bool, scale: f64) {
    let scale = if scale > 0.0 { scale } else { views::screen_points().2 };
    let (width, height) = ((size.width * scale).ceil(), (size.height * scale).ceil());
    let info = ORDER_32_LITTLE | if opaque { NONE_SKIP_FIRST } else { PREMULTIPLIED_FIRST };
    if !(width >= 1.0 && height >= 1.0) {
        crate::log!(
            "UIGraphicsBeginImageContext() failed to allocate CGBitampContext: size={{{}, {}}}, scale={scale}",
            size.width,
            size.height
        );
        return;
    }
    let context = bitmap_context_create(
        std::ptr::null_mut(),
        width as usize,
        height as usize,
        8,
        0,
        space_object(Space::Rgb),
        info,
    );
    if let Some(mut canvas_guard) = canvas("UIGraphicsBeginImageContext", context) {
        // UIKit flips the coordinate origin to the top left at one unit per point.
        canvas_guard.state.ctm = Transform {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: -scale,
            tx: 0.0,
            ty: height,
        };
    }
    CONTEXTS.with(|stack| {
        stack.borrow_mut().push(ImageContext {
            context,
            scale,
            own: true,
        })
    });
}

pub(super) extern "C" fn graphics_begin_image_context(size: Size) {
    graphics_begin_image_context_with_options(size, false, 1.0);
}

pub(super) extern "C" fn graphics_get_current_context() -> Id {
    current_context()
}

/// Replaces pixels in `rect` of the current UIKit context with the fill color (`UIRectFill`).
pub(super) extern "C" fn ui_rect_fill(rect: Rect) {
    let context = current_context();
    if context == 0 {
        crate::log!("UIRectFill: no current context");
        return;
    }
    if let Some(mut canvas_guard) = canvas("UIRectFill", context) {
        canvas_guard.copy_rect(rect);
    }
}

/// Pushes `context` onto the thread-local UIKit graphics stack and retains it while stacked.
pub(super) extern "C" fn graphics_push_context(context: Id) {
    counted::retain(context);
    CONTEXTS.with(|stack| {
        stack.borrow_mut().push(ImageContext {
            context,
            scale: 1.0,
            own: false,
        })
    });
}

/// Pops the top context off the UIKit graphics stack and releases the stack's reference.
pub(super) extern "C" fn graphics_pop_context() {
    let popped = CONTEXTS.with(|stack| stack.borrow_mut().pop());
    if let Some(popped) = popped {
        counted::release(popped.context);
    }
}

/// Returns an autoreleased `UIImage` snapshot of the active image context, or 0 if none.
pub(super) extern "C" fn graphics_get_image_from_current_image_context() -> Id {
    let Some((context, scale)) = CONTEXTS.with(|stack| {
        stack
            .borrow()
            .last()
            .filter(|entry| entry.own)
            .map(|entry| (entry.context, entry.scale))
    }) else {
        return 0;
    };
    let picture = bitmap_context_create_image(context);
    if picture == 0 {
        return 0;
    }
    let made = uikit_image_from_cg(picture, scale, 0);
    counted::release(picture);
    counted::autorelease(made)
}

pub(super) extern "C" fn graphics_end_image_context() {
    let ended = CONTEXTS.with(|stack| {
        let mut stack = stack.borrow_mut();
        if stack.last().is_some_and(|entry| entry.own) {
            stack.pop()
        } else {
            None
        }
    });
    match ended {
        Some(ended) => counted::release(ended.context),
        None => crate::log!("UIGraphicsEndImageContext: no image context is current"),
    }
}

fn free_context(context: Id) {
    if let Some(mut canvas_guard) = locked(context) {
        canvas_guard.close();
    }
    super::pdf::finalize_pdf_context_on_drop(context);
    super::context_text::clear_context_extras(context);
    super::image_extras::run_context_release_callback(context);
}

extern "C" fn context_set_text_matrix(context: Id, matrix: Transform) {
    if let Some(mut canvas_guard) = canvas("CGContextSetTextMatrix", context) {
        canvas_guard.text_matrix = matrix;
    }
}

extern "C" fn context_get_text_matrix(context: Id) -> Transform {
    canvas("CGContextGetTextMatrix", context).map_or(IDENTITY, |canvas_guard| canvas_guard.text_matrix)
}

extern "C" fn context_set_text_position(context: Id, x: f64, y: f64) {
    set_context_text_position(context, Point { x, y });
}

extern "C" fn context_get_text_position(context: Id) -> Point {
    canvas("CGContextGetTextPosition", context).map_or(Point::default(), |canvas_guard| Point {
        x: canvas_guard.text_matrix.tx,
        y: canvas_guard.text_matrix.ty,
    })
}

pub(super) fn make_context(canvas: Canvas) -> Id {
    let object = wrap(classes().context, ContextState(Mutex::new(canvas)));
    counted::track(object, free_context);
    object
}
