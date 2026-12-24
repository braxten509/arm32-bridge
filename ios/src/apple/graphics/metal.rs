//! Metal device unavailability (`MTLCreateSystemDefaultDevice`) and MetalKit `MTKView`.
//!
//! Used by `crate::apple::register` so games checking for Metal receive `nil` from
//! `MTLCreateSystemDefaultDevice` (as on iPhones without Metal) and fall back to OpenGL ES, while
//! references to `MTKView` resolve as a functional `UIView` subclass without a device.
//!
//! Uses `crate::apple::graphics::geometry::{Rect, Size}`, `crate::apple::screens::views`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: Metal defaults and `MetalClearColor`, `register`, C device entry point,
//! `MTKView` properties, and `MTKView` initializers, sizing, and drawing methods.

use std::sync::Once;

use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views::{screen_points, view_state};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const VIEW_INSTANCE_SIZE: usize = 16;
/// `MTLPixelFormatBGRA8Unorm`.
const PIXEL_FORMAT_BGRA8_UNORM: usize = 80;
/// `MTLPixelFormatInvalid`.
const PIXEL_FORMAT_INVALID: usize = 0;
/// `MTLStorageModePrivate`.
const STORAGE_MODE_PRIVATE: usize = 2;
/// `MTLTextureUsageRenderTarget`.
const TEXTURE_USAGE_RENDER_TARGET: usize = 4;
const DEFAULT_SAMPLE_COUNT: usize = 1;
const DEFAULT_FRAMES_PER_SECOND: isize = 60;
const DEFAULT_CLEAR_DEPTH: f64 = 1.0;

/// Apple's `MTLClearColor` ABI layout (4 `f64` channels, passed and returned in floating-point registers).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct MetalClearColor {
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
}

/// Registers `MTLCreateSystemDefaultDevice` and the `MTKView` Objective-C class.
pub fn register(registry: &mut Registry) {
    registry.function("MTLCreateSystemDefaultDevice", create_system_default_device as usize);

    let view = define_class("MTKView", "UIView", VIEW_INSTANCE_SIZE);
    class_methods(view, &[("layerClass", view_layer_class as usize)]);
    methods(
        view,
        &[
            ("initWithFrame:device:", view_init_with_device as usize),
            ("initWithFrame:", view_init_with_frame as usize),
            ("initWithCoder:", view_init_with_coder as usize),
            ("setFrame:", view_set_frame as usize),
            ("setBounds:", view_set_bounds as usize),
            ("delegate", view_delegate as usize),
            ("setDelegate:", view_set_delegate as usize),
            ("device", view_device as usize),
            ("setDevice:", view_set_device as usize),
            ("preferredDevice", stubs::return_nil as usize),
            ("currentDrawable", stubs::return_nil as usize),
            ("framebufferOnly", view_framebuffer_only as usize),
            ("setFramebufferOnly:", view_set_framebuffer_only as usize),
            ("depthStencilAttachmentTextureUsage", view_depth_stencil_usage as usize),
            (
                "setDepthStencilAttachmentTextureUsage:",
                view_set_depth_stencil_usage as usize,
            ),
            (
                "multisampleColorAttachmentTextureUsage",
                view_multisample_usage as usize,
            ),
            (
                "setMultisampleColorAttachmentTextureUsage:",
                view_set_multisample_usage as usize,
            ),
            ("presentsWithTransaction", view_presents_with_transaction as usize),
            (
                "setPresentsWithTransaction:",
                view_set_presents_with_transaction as usize,
            ),
            ("colorPixelFormat", view_color_pixel_format as usize),
            ("setColorPixelFormat:", view_set_color_pixel_format as usize),
            ("depthStencilPixelFormat", view_depth_stencil_pixel_format as usize),
            (
                "setDepthStencilPixelFormat:",
                view_set_depth_stencil_pixel_format as usize,
            ),
            ("depthStencilStorageMode", view_depth_stencil_storage_mode as usize),
            (
                "setDepthStencilStorageMode:",
                view_set_depth_stencil_storage_mode as usize,
            ),
            ("sampleCount", view_sample_count as usize),
            ("setSampleCount:", view_set_sample_count as usize),
            ("clearColor", view_clear_color as usize),
            ("setClearColor:", view_set_clear_color as usize),
            ("clearDepth", view_clear_depth as usize),
            ("setClearDepth:", view_set_clear_depth as usize),
            ("clearStencil", view_clear_stencil as usize),
            ("setClearStencil:", view_set_clear_stencil as usize),
            ("depthStencilTexture", stubs::return_nil as usize),
            ("multisampleColorTexture", stubs::return_nil as usize),
            ("currentRenderPassDescriptor", stubs::return_nil as usize),
            ("preferredFramesPerSecond", view_preferred_frames_per_second as usize),
            (
                "setPreferredFramesPerSecond:",
                view_set_preferred_frames_per_second as usize,
            ),
            ("enableSetNeedsDisplay", view_enable_set_needs_display as usize),
            ("setEnableSetNeedsDisplay:", view_set_enable_set_needs_display as usize),
            ("autoResizeDrawable", view_auto_resize_drawable as usize),
            ("setAutoResizeDrawable:", view_set_auto_resize_drawable as usize),
            ("drawableSize", view_drawable_size as usize),
            ("setDrawableSize:", view_set_drawable_size as usize),
            ("isPaused", view_paused as usize),
            ("setPaused:", view_set_paused as usize),
            ("colorspace", view_color_space as usize),
            ("setColorspace:", view_set_color_space as usize),
            ("releaseDrawables", stubs::return_nothing as usize),
            ("draw", view_draw as usize),
        ],
    );
}

/// Returns `nil`, matching an iPhone without Metal so games fall back to OpenGL ES.
extern "C" fn create_system_default_device() -> Id {
    static LOGGED: Once = Once::new();
    LOGGED.call_once(|| crate::log!("Metal: MTLCreateSystemDefaultDevice returned nil (OpenGL ES only here)"));
    0
}

define_property!(view_delegate, view_set_delegate, "delegate", assign, 0);
define_property!(view_device, view_set_device, "device", id, 0);
define_property!(
    view_framebuffer_only,
    view_set_framebuffer_only,
    "framebufferOnly",
    bool,
    true
);
define_property!(
    view_presents_with_transaction,
    view_set_presents_with_transaction,
    "presentsWithTransaction",
    bool,
    false
);
define_property!(
    view_clear_depth,
    view_set_clear_depth,
    "clearDepth",
    f64,
    DEFAULT_CLEAR_DEPTH
);
define_property!(
    view_preferred_frames_per_second,
    view_set_preferred_frames_per_second,
    "preferredFramesPerSecond",
    isize,
    DEFAULT_FRAMES_PER_SECOND
);
define_property!(
    view_enable_set_needs_display,
    view_set_enable_set_needs_display,
    "enableSetNeedsDisplay",
    bool,
    false
);
define_property!(
    view_auto_resize_drawable,
    view_set_auto_resize_drawable,
    "autoResizeDrawable",
    bool,
    true
);
define_property!(view_paused, view_set_paused, "paused", bool, false);
define_property!(view_color_space, view_set_color_space, "colorspace", id, 0);

extern "C" fn view_layer_class(_class: Class, _selector: Sel) -> Class {
    runtime::class_named("CALayer")
}

fn call_super_rect_method(this: Id, name: &str, rect: Rect) -> Id {
    let selector = runtime::sel(name);
    let parent = runtime::class_named("UIView");
    let implementation = runtime::lock().lookup(parent, selector).expect("UIView method");
    let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    function(this, selector, rect)
}

fn call_super_set_rect(this: Id, name: &str, rect: Rect) {
    let selector = runtime::sel(name);
    let parent = runtime::class_named("UIView");
    let implementation = runtime::lock().lookup(parent, selector).expect("UIView method");
    let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
    function(this, selector, rect);
}

fn scaled_drawable_size(this: Id) -> Size {
    let (_, _, scale) = screen_points();
    let frame = view_state(this).frame;
    Size {
        width: (frame.size.width * scale).round(),
        height: (frame.size.height * scale).round(),
    }
}

fn store_drawable_size(this: Id, size: Size) {
    property_set(this, "drawableWidth", size.width.to_bits());
    property_set(this, "drawableHeight", size.height.to_bits());
    property_set(this, "drawableSizeSet", 1);
}

fn notify_drawable_size_changed(this: Id, size: Size) {
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "mtkView:drawableSizeWillChange:") {
        let selector = runtime::sel("mtkView:drawableSizeWillChange:");
        if let Some(implementation) = runtime::imp_for(delegate, selector) {
            let function: extern "C" fn(Id, Sel, Id, Size) = unsafe { std::mem::transmute(implementation) };
            function(delegate, selector, this, size);
        }
    }
}

fn sync_auto_drawable_size(this: Id) {
    if !view_auto_resize_drawable(this, 0) {
        return;
    }
    let old_size = view_drawable_size(this, 0);
    let new_size = scaled_drawable_size(this);
    store_drawable_size(this, new_size);
    if old_size != new_size {
        notify_drawable_size_changed(this, new_size);
    }
}

extern "C" fn view_init_with_device(this: Id, _selector: Sel, frame: Rect, device: Id) -> Id {
    let view = call_super_rect_method(this, "initWithFrame:", frame);
    if view != 0 {
        property_set_object(view, "device", device);
        store_drawable_size(view, scaled_drawable_size(view));
    }
    view
}

extern "C" fn view_init_with_frame(this: Id, selector: Sel, frame: Rect) -> Id {
    view_init_with_device(this, selector, frame, 0)
}

extern "C" fn view_init_with_coder(this: Id, selector: Sel, _coder: Id) -> Id {
    view_init_with_device(this, selector, Rect::default(), 0)
}

extern "C" fn view_set_frame(this: Id, _selector: Sel, frame: Rect) {
    call_super_set_rect(this, "setFrame:", frame);
    sync_auto_drawable_size(this);
}

extern "C" fn view_set_bounds(this: Id, _selector: Sel, bounds: Rect) {
    call_super_set_rect(this, "setBounds:", bounds);
    sync_auto_drawable_size(this);
}

extern "C" fn view_depth_stencil_usage(this: Id, _selector: Sel) -> usize {
    property_get(this, "depthStencilUsage").unwrap_or(TEXTURE_USAGE_RENDER_TARGET as u64) as usize
}

extern "C" fn view_set_depth_stencil_usage(this: Id, _selector: Sel, usage: usize) {
    property_set(this, "depthStencilUsage", usage as u64);
}

extern "C" fn view_multisample_usage(this: Id, _selector: Sel) -> usize {
    property_get(this, "multisampleUsage").unwrap_or(TEXTURE_USAGE_RENDER_TARGET as u64) as usize
}

extern "C" fn view_set_multisample_usage(this: Id, _selector: Sel, usage: usize) {
    property_set(this, "multisampleUsage", usage as u64);
}

extern "C" fn view_color_pixel_format(this: Id, _selector: Sel) -> usize {
    property_get(this, "colorPixelFormat").unwrap_or(PIXEL_FORMAT_BGRA8_UNORM as u64) as usize
}

extern "C" fn view_set_color_pixel_format(this: Id, _selector: Sel, format: usize) {
    property_set(this, "colorPixelFormat", format as u64);
}

extern "C" fn view_depth_stencil_pixel_format(this: Id, _selector: Sel) -> usize {
    property_get(this, "depthStencilPixelFormat").unwrap_or(PIXEL_FORMAT_INVALID as u64) as usize
}

extern "C" fn view_set_depth_stencil_pixel_format(this: Id, _selector: Sel, format: usize) {
    property_set(this, "depthStencilPixelFormat", format as u64);
}

extern "C" fn view_depth_stencil_storage_mode(this: Id, _selector: Sel) -> usize {
    property_get(this, "depthStencilStorageMode").unwrap_or(STORAGE_MODE_PRIVATE as u64) as usize
}

extern "C" fn view_set_depth_stencil_storage_mode(this: Id, _selector: Sel, mode: usize) {
    property_set(this, "depthStencilStorageMode", mode as u64);
}

extern "C" fn view_sample_count(this: Id, _selector: Sel) -> usize {
    property_get(this, "sampleCount").unwrap_or(DEFAULT_SAMPLE_COUNT as u64) as usize
}

extern "C" fn view_set_sample_count(this: Id, _selector: Sel, count: usize) {
    property_set(this, "sampleCount", count as u64);
}

extern "C" fn view_clear_color(this: Id, _selector: Sel) -> MetalClearColor {
    let channel = |key, default| property_get(this, key).map(f64::from_bits).unwrap_or(default);
    MetalClearColor {
        red: channel("clearRed", 0.0),
        green: channel("clearGreen", 0.0),
        blue: channel("clearBlue", 0.0),
        alpha: channel("clearAlpha", 1.0),
    }
}

extern "C" fn view_set_clear_color(this: Id, _selector: Sel, color: MetalClearColor) {
    property_set(this, "clearRed", color.red.to_bits());
    property_set(this, "clearGreen", color.green.to_bits());
    property_set(this, "clearBlue", color.blue.to_bits());
    property_set(this, "clearAlpha", color.alpha.to_bits());
}

extern "C" fn view_clear_stencil(this: Id, _selector: Sel) -> u32 {
    property_get(this, "clearStencil").unwrap_or(0) as u32
}

extern "C" fn view_set_clear_stencil(this: Id, _selector: Sel, value: u32) {
    property_set(this, "clearStencil", u64::from(value));
}

extern "C" fn view_drawable_size(this: Id, _selector: Sel) -> Size {
    if property_get(this, "drawableSizeSet").unwrap_or(0) != 0 {
        Size {
            width: property_get(this, "drawableWidth").map(f64::from_bits).unwrap_or(0.0),
            height: property_get(this, "drawableHeight").map(f64::from_bits).unwrap_or(0.0),
        }
    } else {
        scaled_drawable_size(this)
    }
}

extern "C" fn view_set_drawable_size(this: Id, _selector: Sel, size: Size) {
    let old_size = view_drawable_size(this, 0);
    store_drawable_size(this, size);
    if old_size != size {
        notify_drawable_size_changed(this, size);
    }
}

extern "C" fn view_draw(this: Id, _selector: Sel) {
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "drawInMTKView:") {
        runtime::send(delegate, "drawInMTKView:", &[this]);
    }
}
