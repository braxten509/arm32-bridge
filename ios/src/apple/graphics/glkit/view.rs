//! `GLKView`: a view with its own OpenGL drawing memory, which it makes, draws into and shows.
//!
//! Used by `super::register`, `super::controller` (which starts views) and `screens::views` (whose
//! display pass hands `GLKView`s over with `display_instead`). Uses `crate::apple::graphics::{drawing, eagl,
//! opengl}`, `crate::apple::screens::views` and `crate::apple::shared`.
//!
//! Main parts, in order: `Drawable` and its table, `register`, making and deleting the memory,
//! one drawing pass, the snapshot, and the Objective-C methods.
//!
//! The order of the steps, the sizes, and what is bound when were read from Apple's own view.

use crate::doors::graphics::content_scale;
use std::collections::BTreeMap;
use std::sync::Mutex;

use super::call_parent;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::{drawing, eagl, opengl};
use crate::apple::screens::views::{send_rect, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const VIEW_INSTANCE_SIZE: usize = 16;
const BYTES_PER_PIXEL: usize = 4;
const SAMPLES: i32 = 4;

/// `GLKViewDrawableColorFormatRGB565`; the other formats have eight bits per color.
const COLOR_FORMAT_SHORT: i32 = 1;
/// `GLKViewDrawableDepthFormat16`.
const DEPTH_FORMAT_SHORT: i32 = 1;

const DEPTH_ATTACHMENT: opengl::Enum = 0x8D00;
const STENCIL_ATTACHMENT: opengl::Enum = 0x8D20;
const DEPTH_SHORT: opengl::Enum = 0x81A5;
const DEPTH_LONG: opengl::Enum = 0x81A6;
const STENCIL_BYTE: opengl::Enum = 0x8D48;
const DEPTH_AND_STENCIL: opengl::Enum = 0x88F0;

/// The OpenGL objects of one view, made in its context.
#[derive(Clone, Copy, Default)]
struct Drawable {
    width: i32,
    height: i32,
    framebuffer: u32,
    color: u32,
    /// The framebuffer games draw into with several samples per pixel, and its colors; 0 without.
    sampled_framebuffer: u32,
    sampled_color: u32,
    /// Depth, stencil, or both in one.
    depth: u32,
    stencil: u32,
}

impl Drawable {
    /// The framebuffer the game draws into.
    fn target(&self) -> u32 {
        if self.sampled_framebuffer != 0 {
            self.sampled_framebuffer
        } else {
            self.framebuffer
        }
    }
}

static DRAWABLES: Mutex<BTreeMap<Id, Drawable>> = Mutex::new(BTreeMap::new());

fn drawable_of(view: Id) -> Option<Drawable> {
    DRAWABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&view)
        .copied()
}

/// Defines `GLKView`.
pub(super) fn register() {
    let view = define_class("GLKView", "UIView", VIEW_INSTANCE_SIZE);
    class_methods(view, &[("layerClass", layer_class as usize)]);
    methods(
        view,
        &[
            ("initWithFrame:context:", init_with_context as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("context", context as usize),
            ("setContext:", set_context as usize),
            ("drawableWidth", drawable_width as usize),
            ("drawableHeight", drawable_height as usize),
            ("drawableColorFormat", color_format as usize),
            ("setDrawableColorFormat:", set_color_format as usize),
            ("drawableDepthFormat", depth_format as usize),
            ("setDrawableDepthFormat:", set_depth_format as usize),
            ("drawableStencilFormat", stencil_format as usize),
            ("setDrawableStencilFormat:", set_stencil_format as usize),
            ("drawableMultisample", multisample as usize),
            ("setDrawableMultisample:", set_multisample as usize),
            ("enableSetNeedsDisplay", draws_when_asked as usize),
            ("setEnableSetNeedsDisplay:", set_draws_when_asked as usize),
            ("bindDrawable", bind_drawable as usize),
            ("deleteDrawable", delete_drawable as usize),
            ("display", display as usize),
            ("snapshot", snapshot as usize),
            ("dealloc", dealloc as usize),
        ],
    );
}

/// Makes a view filling a screen of that size, for a controller without a view of its own.
pub(super) fn new_view(frame: Rect) -> Id {
    let view = runtime::send(runtime::class_named("GLKView"), "alloc", &[]);
    init_with_context(view, 0, frame, 0)
}

/// Draws and shows a `GLKView` the display pass came to; `false` for any other view.
pub fn display_instead(view: Id) -> bool {
    if !runtime::is_kind_of(view, runtime::class_named("GLKView")) {
        return false;
    }
    if draws_when_asked(view, 0) {
        display(view, 0);
    }
    true
}

define_property!(delegate, set_delegate, "delegate", assign, 0);
define_property!(context, keep_context, "context", id, 0);
define_property!(color_format, keep_color_format, "drawableColorFormat", i32, 0);
define_property!(depth_format, keep_depth_format, "drawableDepthFormat", i32, 0);
define_property!(stencil_format, keep_stencil_format, "drawableStencilFormat", i32, 0);
define_property!(multisample, keep_multisample, "drawableMultisample", i32, 0);
define_property!(
    draws_when_asked,
    set_draws_when_asked,
    "enableSetNeedsDisplay",
    bool,
    true
);

extern "C" fn set_context(this: Id, selector: Sel, value: Id) {
    if context(this, 0) != value {
        delete_drawable(this, 0);
        keep_context(this, selector, value);
    }
}

/// Another format needs new memory, which the next drawing makes.
extern "C" fn set_color_format(this: Id, selector: Sel, value: i32) {
    delete_drawable(this, 0);
    keep_color_format(this, selector, value);
}

extern "C" fn set_depth_format(this: Id, selector: Sel, value: i32) {
    delete_drawable(this, 0);
    keep_depth_format(this, selector, value);
}

extern "C" fn set_stencil_format(this: Id, selector: Sel, value: i32) {
    delete_drawable(this, 0);
    keep_stencil_format(this, selector, value);
}

extern "C" fn set_multisample(this: Id, selector: Sel, value: i32) {
    delete_drawable(this, 0);
    keep_multisample(this, selector, value);
}

extern "C" fn layer_class(_: Class, _: Sel) -> Class {
    runtime::class_named("CAEAGLLayer")
}

extern "C" fn init_with_context(this: Id, _: Sel, frame: Rect, context: Id) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let implementation = runtime::imp_for(this, selector).expect("UIView initWithFrame:");
    let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    let view = function(this, selector, frame);
    if view != 0 && context != 0 {
        property_set_object(view, "context", context);
    }
    view
}

/// 0 until there is drawing memory, and the old size until the next binding, as on the iPhone.
extern "C" fn drawable_width(this: Id, _: Sel) -> isize {
    drawable_of(this).map_or(0, |drawable| drawable.width as isize)
}

extern "C" fn drawable_height(this: Id, _: Sel) -> isize {
    drawable_of(this).map_or(0, |drawable| drawable.height as isize)
}

fn current_context() -> Id {
    runtime::send(runtime::class_named("EAGLContext"), "currentContext", &[])
}

fn make_current(context: Id) -> bool {
    current_context() == context
        || runtime::send(runtime::class_named("EAGLContext"), "setCurrentContext:", &[context]) & 1 != 0
}

/// The size in pixels the view's memory should have now.
fn wanted_size(view: Id) -> (i32, i32) {
    let size = view_state(view).frame.size;
    let scale = content_scale(view);
    (
        (size.width * scale).round() as i32,
        (size.height * scale).round() as i32,
    )
}

/// Makes the view's context current and its framebuffer the one drawn into, all of it.
extern "C" fn bind_drawable(this: Id, _: Sel) {
    let context = context(this, 0);
    if context == 0 || !make_current(context) {
        return;
    }
    let size = wanted_size(this);
    if drawable_of(this).is_some_and(|drawable| (drawable.width, drawable.height) != size) {
        delete_drawable(this, 0);
    }
    let drawable = match drawable_of(this) {
        Some(drawable) => drawable,
        None => {
            let Some(drawable) = make_drawable(this, context, size) else {
                return;
            };
            DRAWABLES
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(this, drawable);
            drawable
        }
    };
    unsafe {
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, drawable.target());
        opengl::glBindRenderbuffer(opengl::RENDERBUFFER, drawable.color);
        opengl::glViewport(0, 0, drawable.width, drawable.height);
    }
}

fn make_drawable(view: Id, context: Id, (width, height): (i32, i32)) -> Option<Drawable> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let layer = runtime::send(view, "layer", &[]);
    let short = color_format(view, 0) == COLOR_FORMAT_SHORT;
    if short {
        let format = [("EAGLDrawablePropertyColorFormat", "EAGLColorFormat565")]
            .map(|(key, value)| (string::hand_out(key), string::hand_out(value)));
        let properties = collections::dictionary_from(&format);
        runtime::send(layer, "setDrawableProperties:", &[properties]);
        counted::release(properties);
    }
    let mut drawable = Drawable {
        width,
        height,
        framebuffer: new_framebuffer(),
        color: new_renderbuffer(),
        ..Default::default()
    };
    let target = opengl::RENDERBUFFER as usize;
    if runtime::send(context, "renderbufferStorage:fromDrawable:", &[target, layer]) & 1 == 0 {
        delete(&drawable);
        return None;
    }
    attach(opengl::COLOR_ATTACHMENT0, drawable.color);
    let sampled = multisample(view, 0) != 0 && !eagl::current_is_es1();
    if sampled {
        drawable.sampled_framebuffer = new_framebuffer();
        let format = if short { opengl::RGB565 } else { opengl::RGBA8 };
        drawable.sampled_color = new_storage(sampled, format, width, height);
        attach(opengl::COLOR_ATTACHMENT0, drawable.sampled_color);
    }
    let depth = match depth_format(view, 0) {
        0 => None,
        DEPTH_FORMAT_SHORT => Some(DEPTH_SHORT),
        _ => Some(DEPTH_LONG),
    };
    let stencil = stencil_format(view, 0) != 0;
    if let Some(format) = depth {
        // Both are in one piece of memory, which every graphics chip can do.
        let format = if stencil { DEPTH_AND_STENCIL } else { format };
        drawable.depth = new_storage(sampled, format, width, height);
        attach(DEPTH_ATTACHMENT, drawable.depth);
        if stencil {
            attach(STENCIL_ATTACHMENT, drawable.depth);
        }
    } else if stencil {
        drawable.stencil = new_storage(sampled, STENCIL_BYTE, width, height);
        attach(STENCIL_ATTACHMENT, drawable.stencil);
    }
    let status = unsafe { opengl::glCheckFramebufferStatus(opengl::FRAMEBUFFER) };
    if status != opengl::FRAMEBUFFER_COMPLETE {
        crate::log!("GLKView: drawing memory {width} x {height} can't be drawn into (status {status:#x})");
    }
    Some(drawable)
}

fn new_framebuffer() -> u32 {
    let mut name = 0;
    unsafe {
        opengl::glGenFramebuffers(1, &mut name);
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, name);
    }
    name
}

fn new_renderbuffer() -> u32 {
    let mut name = 0;
    unsafe {
        opengl::glGenRenderbuffers(1, &mut name);
        opengl::glBindRenderbuffer(opengl::RENDERBUFFER, name);
    }
    name
}

fn new_storage(sampled: bool, format: opengl::Enum, width: i32, height: i32) -> u32 {
    let name = new_renderbuffer();
    unsafe {
        if sampled {
            opengl::glRenderbufferStorageMultisample(opengl::RENDERBUFFER, SAMPLES, format, width, height);
        } else {
            opengl::glRenderbufferStorage(opengl::RENDERBUFFER, format, width, height);
        }
    }
    name
}

fn attach(attachment: opengl::Enum, renderbuffer: u32) {
    unsafe {
        opengl::glFramebufferRenderbuffer(opengl::FRAMEBUFFER, attachment, opengl::RENDERBUFFER, renderbuffer);
    }
}

fn delete(drawable: &Drawable) {
    let framebuffers = [drawable.framebuffer, drawable.sampled_framebuffer];
    let renderbuffers = [drawable.color, drawable.sampled_color, drawable.depth, drawable.stencil];
    unsafe {
        opengl::glDeleteFramebuffers(framebuffers.len() as i32, framebuffers.as_ptr());
        opengl::glDeleteRenderbuffers(renderbuffers.len() as i32, renderbuffers.as_ptr());
    }
}

/// Deletes the drawing memory in its own context, and leaves the context that was current current.
extern "C" fn delete_drawable(this: Id, _: Sel) {
    let removed = DRAWABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&this);
    let Some(drawable) = removed else {
        return;
    };
    let (own, before) = (context(this, 0), counted::retain(current_context()));
    if make_current(own) {
        delete(&drawable);
    }
    make_current(before);
    counted::release(before);
}

/// Whether the game's class draws in `-drawRect:`; the delegate is not asked then.
fn draws_in_class(view: Id) -> bool {
    let selector = runtime::sel("drawRect:");
    let plain_class = runtime::class_named("GLKView");
    let plain = runtime::lock().lookup(plain_class, selector);
    runtime::imp_for(view, selector) != plain
}

/// Binds the memory and lets the game draw into it; gives the memory when there is any.
fn draw(view: Id) -> Option<Drawable> {
    bind_drawable(view, 0);
    let drawable = drawable_of(view)?;
    let size = view_state(view).frame.size;
    let bounds = Rect::new(0.0, 0.0, size.width, size.height);
    let delegate = delegate(view, 0);
    if draws_in_class(view) {
        send_rect(view, "drawRect:", bounds);
    } else if delegate != 0 && runtime::responds(delegate, "glkView:drawInRect:") {
        let selector = runtime::sel("glkView:drawInRect:");
        if let Some(implementation) = runtime::imp_to_tell(delegate, selector) {
            let function: extern "C" fn(Id, Sel, Id, Rect) = unsafe { std::mem::transmute(implementation) };
            function(delegate, selector, view, bounds);
        }
    }
    // The game may have deleted the memory or left another context current.
    make_current(context(view, 0)).then_some(())?;
    let drawable = drawable_of(view).filter(|now| now.framebuffer == drawable.framebuffer)?;
    gather_samples(&drawable);
    Some(drawable)
}

/// Puts the pixels of several samples together in the framebuffer that is shown, which is bound then.
fn gather_samples(drawable: &Drawable) {
    unsafe {
        if drawable.sampled_framebuffer != 0 {
            let scissor = opengl::glIsEnabled(opengl::SCISSOR_TEST) != 0;
            if scissor {
                opengl::glDisable(opengl::SCISSOR_TEST);
            }
            let (width, height) = (drawable.width, drawable.height);
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, drawable.sampled_framebuffer);
            opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, drawable.framebuffer);
            let (colors, exact) = (opengl::COLOR_BUFFER_BIT, opengl::NEAREST);
            opengl::glBlitFramebuffer(0, 0, width, height, 0, 0, width, height, colors, exact);
            let finished = [opengl::COLOR_ATTACHMENT0, DEPTH_ATTACHMENT, STENCIL_ATTACHMENT];
            opengl::glInvalidateFramebuffer(opengl::READ_FRAMEBUFFER, finished.len() as i32, finished.as_ptr());
            if scissor {
                opengl::glEnable(opengl::SCISSOR_TEST);
            }
        } else if !eagl::current_is_es1() && (drawable.depth != 0 || drawable.stencil != 0) {
            opengl::glBindFramebuffer(opengl::FRAMEBUFFER, drawable.framebuffer);
            let finished = [DEPTH_ATTACHMENT, STENCIL_ATTACHMENT];
            opengl::glInvalidateFramebuffer(opengl::FRAMEBUFFER, finished.len() as i32, finished.as_ptr());
        }
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, drawable.framebuffer);
        opengl::glBindRenderbuffer(opengl::RENDERBUFFER, drawable.color);
    }
}

/// `-display`: one whole picture, drawn and shown.
extern "C" fn display(this: Id, _: Sel) {
    if draw(this).is_some() {
        let target = opengl::RENDERBUFFER as usize;
        runtime::send(context(this, 0), "presentRenderbuffer:", &[target]);
    }
}

/// `-snapshot`: draws once more and gives the picture instead of showing it.
extern "C" fn snapshot(this: Id, _: Sel) -> Id {
    let Some(drawable) = draw(this) else {
        return 0;
    };
    let (width, height) = (drawable.width as usize, drawable.height as usize);
    let row = width * BYTES_PER_PIXEL;
    let mut pixels = vec![0u8; row * height];
    unsafe {
        let (format, kind) = (opengl::RGBA, opengl::UNSIGNED_BYTE);
        opengl::glPixelStorei(opengl::PACK_ALIGNMENT, BYTES_PER_PIXEL as i32);
        opengl::glReadPixels(0, 0, drawable.width, drawable.height, format, kind, pixels.as_mut_ptr());
    }
    // OpenGL gives the bottom row first, pictures have the top row first.
    let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
    let picture = drawing::make_image(drawing::Bitmap {
        width,
        height,
        bits_per_pixel: BYTES_PER_PIXEL * 8,
        bytes_per_row: row,
        info: drawing::PREMULTIPLIED_LAST,
        space: drawing::Space::Rgb,
        data: upright,
    });
    let image = drawing::uikit_image_from_cg(picture, content_scale(this), 0);
    counted::release(picture);
    counted::autorelease(image)
}

extern "C" fn dealloc(this: Id, _: Sel) {
    delete_drawable(this, 0);
    call_parent(this, "UIView", "dealloc");
}

/// A view a controller draws in every frame does not draw when asked too.
pub(super) fn stop_drawing_when_asked(view: Id) {
    if runtime::is_kind_of(view, runtime::class_named("GLKView"))
        && property_get(view, "enableSetNeedsDisplay") != Some(0)
    {
        property_set(view, "enableSetNeedsDisplay", 0);
    }
}
