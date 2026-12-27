//! `UIGraphicsImageRenderer`, with its format and drawing context classes.
//!
//! Used by `drawing::register`. Uses `super::{context_calls, context_extras, ui_image}`,
//! `graphics::geometry`, `screens::views`, `shared`, `apple_objects::runtime`, and
//! `apple_system::mach`.
//!
//! Main parts, in order: `register`, the format, the renderer, and the drawing context.
//!
//! A renderer draws into the same kind of context as `UIGraphicsBeginImageContextWithOptions`.
//! Pictures are always 8 bits per colour in the standard range.

use super::context_calls::{
    canvas, context_scale_ctm, context_translate_ctm, graphics_begin_image_context_with_options,
    graphics_end_image_context, graphics_get_current_context, graphics_get_image_from_current_image_context,
    ui_rect_fill,
};
use super::context_extras::{context_clip_to_rects, context_stroke_rect_with_width};
use super::ui_image::{ui_image_jpeg_representation, ui_image_png_representation};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const INSTANCE_SIZE: usize = 8;
/// The width of the outline `strokeRect:` draws just inside its rectangle.
const OUTLINE_WIDTH: f64 = 1.0;
/// `UIGraphicsImageRendererFormatRangeStandard`.
const STANDARD_RANGE: isize = 2;

/// Registers the renderer classes.
pub(super) fn register() {
    register_formats();
    let renderer = define_class("UIGraphicsRenderer", "NSObject", INSTANCE_SIZE);
    methods(
        renderer,
        &[
            ("initWithBounds:", init_with_bounds as usize),
            ("initWithBounds:format:", init_with_bounds_format as usize),
            ("format", renderer_format as usize),
            ("allowsImageOutput", allows_image as usize),
            ("runDrawingActions:completionActions:error:", run_actions as usize),
        ],
    );
    let images = define_class("UIGraphicsImageRenderer", "UIGraphicsRenderer", INSTANCE_SIZE);
    methods(
        images,
        &[
            ("initWithSize:", init_with_size as usize),
            ("initWithSize:format:", init_with_size_format as usize),
            ("imageWithActions:", image_with_actions as usize),
            ("PNGDataWithActions:", png_with_actions as usize),
            ("JPEGDataWithCompressionQuality:actions:", jpeg_with_actions as usize),
        ],
    );
    register_contexts();
    super::pdf::register_renderer();
}

fn register_formats() {
    let format = define_class("UIGraphicsRendererFormat", "NSObject", INSTANCE_SIZE);
    class_methods(
        format,
        &[
            ("defaultFormat", new_format as usize),
            ("preferredFormat", new_format as usize),
            ("formatForTraitCollection:", format_for_traits as usize),
        ],
    );
    let images = define_class(
        "UIGraphicsImageRendererFormat",
        "UIGraphicsRendererFormat",
        INSTANCE_SIZE,
    );
    methods(
        images,
        &[
            ("scale", scale as usize),
            ("setScale:", set_scale as usize),
            ("opaque", opaque as usize),
            ("isOpaque", opaque as usize),
            ("setOpaque:", set_opaque as usize),
            ("prefersExtendedRange", extended as usize),
            ("setPrefersExtendedRange:", set_extended as usize),
            ("preferredRange", range as usize),
            ("setPreferredRange:", set_range as usize),
        ],
    );
}

fn register_contexts() {
    let context = define_class("UIGraphicsRendererContext", "NSObject", INSTANCE_SIZE);
    methods(
        context,
        &[
            ("CGContext", cg_context as usize),
            ("format", context_format as usize),
            ("fillRect:", fill as usize),
            ("fillRect:blendMode:", fill_blended as usize),
            ("strokeRect:", stroke as usize),
            ("strokeRect:blendMode:", stroke_blended as usize),
            ("clipToRect:", clip as usize),
        ],
    );
    let images = define_class(
        "UIGraphicsImageRendererContext",
        "UIGraphicsRendererContext",
        INSTANCE_SIZE,
    );
    methods(images, &[("currentImage", current_image as usize)]);
}

fn made(class: &str) -> Id {
    runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[])
}

// ----- Format -----

extern "C" fn new_format(class: Class, _: Sel) -> Id {
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

extern "C" fn format_for_traits(class: Class, selector: Sel, traits: Id) -> Id {
    let format = new_format(class, selector);
    let wanted = runtime::sel("displayScale");
    if let Some(implementation) = runtime::imp_for(traits, wanted) {
        let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
        property_set(format, "rendererScale", function(traits, wanted).to_bits());
    }
    format
}

/// A scale of 0 means the screen's own.
extern "C" fn scale(this: Id, _: Sel) -> f64 {
    match property_get(this, "rendererScale").map(f64::from_bits) {
        Some(scale) if scale > 0.0 => scale,
        _ => views::screen_points().2,
    }
}

extern "C" fn set_scale(this: Id, _: Sel, scale: f64) {
    property_set(this, "rendererScale", scale.to_bits());
}

define_property!(opaque, set_opaque, "rendererOpaque", bool, false);
define_property!(extended, set_extended, "rendererExtended", bool, false);

extern "C" fn range(this: Id, _: Sel) -> isize {
    property_get(this, "rendererRange").map_or(STANDARD_RANGE, |range| range as isize)
}

extern "C" fn set_range(this: Id, _: Sel, range: isize) {
    property_set(this, "rendererRange", range as u64);
}

// ----- Renderer -----

/// The renderer's size and origin, kept as four doubles.
fn bounds(this: Id) -> Rect {
    let part = |key: &'static str| property_get(this, key).map_or(0.0, f64::from_bits);
    Rect::new(
        part("boundsX"),
        part("boundsY"),
        part("boundsWidth"),
        part("boundsHeight"),
    )
}

/// Keeps the bounds and a copy of what the format says now.
fn set_up(this: Id, bounds: Rect, format: Id) -> Id {
    for (key, value) in [
        ("boundsX", bounds.origin.x),
        ("boundsY", bounds.origin.y),
        ("boundsWidth", bounds.size.width),
        ("boundsHeight", bounds.size.height),
    ] {
        property_set(this, key, value.to_bits());
    }
    for key in ["rendererScale", "rendererOpaque", "rendererRange", "rendererExtended"] {
        if let Some(value) = property_get(format, key) {
            property_set(this, key, value);
        }
    }
    this
}

extern "C" fn init_with_bounds(this: Id, _: Sel, bounds: Rect) -> Id {
    set_up(this, bounds, 0)
}

extern "C" fn init_with_bounds_format(this: Id, _: Sel, bounds: Rect, format: Id) -> Id {
    set_up(this, bounds, format)
}

extern "C" fn init_with_size(this: Id, _: Sel, size: Size) -> Id {
    set_up(this, Rect::new(0.0, 0.0, size.width, size.height), 0)
}

extern "C" fn init_with_size_format(this: Id, _: Sel, size: Size, format: Id) -> Id {
    set_up(this, Rect::new(0.0, 0.0, size.width, size.height), format)
}

/// The renderer's format object, made the first time it is asked for.
extern "C" fn renderer_format(this: Id, _: Sel) -> Id {
    if let Some(format) = property_get(this, "rendererFormat") {
        return format as Id;
    }
    let format = made("UIGraphicsImageRendererFormat");
    for key in ["rendererScale", "rendererOpaque", "rendererRange", "rendererExtended"] {
        if let Some(value) = property_get(this, key) {
            property_set(format, key, value);
        }
    }
    property_set(this, "rendererFormat", format as u64);
    format
}

extern "C" fn allows_image(_this: Id, _: Sel) -> bool {
    true
}

/// Runs the game's `actions` block with an image context current, then `after` with the picture.
fn draw(this: Id, actions: usize, after: impl FnOnce()) -> bool {
    let area = bounds(this);
    let format = renderer_format(this, 0);
    let scale = scale(format, 0);
    let pixels = |points: f64| (points * scale).ceil();
    if !(pixels(area.size.width) >= 1.0 && pixels(area.size.height) >= 1.0) {
        crate::log!(
            "UIGraphicsImageRenderer: nothing to draw into at {} x {}",
            area.size.width,
            area.size.height
        );
        return false;
    }
    graphics_begin_image_context_with_options(area.size, opaque(format, 0), scale);
    let context = graphics_get_current_context();
    if area.origin.x != 0.0 || area.origin.y != 0.0 {
        context_translate_ctm(context, -area.origin.x, -area.origin.y);
    }
    let drawing = made("UIGraphicsImageRendererContext");
    property_set(drawing, "cgContext", context as u64);
    property_set(drawing, "contextFormat", format as u64);
    if actions != 0 {
        let header = actions as *const BlockHeader;
        // A `void (^)(UIGraphicsImageRendererContext *)` block.
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(actions, drawing);
    }
    after();
    graphics_end_image_context();
    true
}

extern "C" fn image_with_actions(this: Id, _: Sel, actions: usize) -> Id {
    let mut picture = 0;
    draw(this, actions, || {
        picture = graphics_get_image_from_current_image_context()
    });
    picture
}

extern "C" fn png_with_actions(this: Id, selector: Sel, actions: usize) -> Id {
    match image_with_actions(this, selector, actions) {
        0 => 0,
        picture => ui_image_png_representation(picture),
    }
}

extern "C" fn jpeg_with_actions(this: Id, selector: Sel, quality: f64, actions: usize) -> Id {
    match image_with_actions(this, selector, actions) {
        0 => 0,
        picture => ui_image_jpeg_representation(picture, quality),
    }
}

extern "C" fn run_actions(this: Id, _: Sel, actions: usize, completion: usize, _error: *mut Id) -> bool {
    let drawing = made("UIGraphicsImageRendererContext");
    draw(this, actions, || {
        if completion != 0 {
            property_set(drawing, "cgContext", graphics_get_current_context() as u64);
            property_set(drawing, "contextFormat", renderer_format(this, 0) as u64);
            let header = completion as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(completion, drawing);
        }
    })
}

/// A picture of `area` of `layer` and what is in it, `factor` times its size at the screen's scale.
pub(crate) fn layer_picture(layer: Id, area: Rect, factor: f64) -> Id {
    let size = Size {
        width: area.size.width * factor,
        height: area.size.height * factor,
    };
    if !(size.width >= 1.0 && size.height >= 1.0) {
        return 0;
    }
    graphics_begin_image_context_with_options(size, false, 0.0);
    let context = graphics_get_current_context();
    context_scale_ctm(context, factor, factor);
    context_translate_ctm(context, -area.origin.x, -area.origin.y);
    runtime::send(layer, "renderInContext:", &[context]);
    let picture = graphics_get_image_from_current_image_context();
    graphics_end_image_context();
    picture
}

// ----- Drawing context -----

extern "C" fn cg_context(this: Id, _: Sel) -> Id {
    property_get(this, "cgContext").unwrap_or(0) as Id
}

extern "C" fn context_format(this: Id, _: Sel) -> Id {
    property_get(this, "contextFormat").unwrap_or(0) as Id
}

/// Fills as `UIRectFill` does, replacing what was there.
extern "C" fn fill(_this: Id, _: Sel, rect: Rect) {
    ui_rect_fill(rect);
}

/// Runs `paint` with the context's blend mode set to `mode`, then puts the old mode back.
fn blended(context: Id, mode: i32, paint: impl FnOnce()) {
    let set = |mode: i32| {
        canvas("UIGraphicsRendererContext", context)
            .map(|mut guard| std::mem::replace(&mut guard.state.blend_mode, mode))
    };
    let before = set(mode);
    paint();
    if let Some(before) = before {
        set(before);
    }
}

extern "C" fn fill_blended(this: Id, selector: Sel, rect: Rect, mode: i32) {
    let context = cg_context(this, selector);
    blended(context, mode, || {
        if let Some(mut guard) = canvas("UIGraphicsRendererContext", context) {
            guard.fill_rect(rect);
        }
    });
}

extern "C" fn stroke(this: Id, selector: Sel, rect: Rect) {
    let inside = Rect::new(
        rect.origin.x + OUTLINE_WIDTH / 2.0,
        rect.origin.y + OUTLINE_WIDTH / 2.0,
        (rect.size.width - OUTLINE_WIDTH).max(0.0),
        (rect.size.height - OUTLINE_WIDTH).max(0.0),
    );
    context_stroke_rect_with_width(cg_context(this, selector), inside, OUTLINE_WIDTH);
}

extern "C" fn stroke_blended(this: Id, selector: Sel, rect: Rect, mode: i32) {
    blended(cg_context(this, selector), mode, || stroke(this, selector, rect));
}

extern "C" fn clip(this: Id, selector: Sel, rect: Rect) {
    context_clip_to_rects(cg_context(this, selector), &rect, 1);
}

extern "C" fn current_image(_this: Id, _: Sel) -> Id {
    graphics_get_image_from_current_image_context()
}
