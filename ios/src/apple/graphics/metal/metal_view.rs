//! Live MetalKit `MTKView` backed by `CAMetalLayer`, offscreen attachments, and `CADisplayLink`.
//!
//! Used by `super::register` so games using `MTKView` receive a live `CAMetalLayer` backing,
//! populated `currentDrawable` and `currentRenderPassDescriptor`, lazy depth/stencil/MSAA
//! textures, and automatic display-link frame ticks when attached to a window and unpaused.
//!
//! Uses `super::{backend, constants, device, metal_layer, textures, MetalClearColor}`,
//! `crate::apple::core_data::string`, `crate::apple::graphics::geometry`,
//! `crate::apple::screens::views`, `crate::apple::shared::{counted, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: view defaults, `register`, layout and display-link helpers, drawable and
//! render-pass descriptor builders, and `MTKView` Objective-C property and draw handlers.

use super::constants::{
    PIXEL_FORMAT_BGRA8_UNORM, PIXEL_FORMAT_INVALID, STORAGE_MODE_PRIVATE, TEXTURE_USAGE_RENDER_TARGET,
};
use super::device::system_default_device;
use super::layer_frames;
use super::metal_layer::{
    layer_preferred_device, next_drawable_for_layer, sync_layer_device, sync_layer_drawable_size,
    sync_layer_framebuffer_only, sync_layer_pixel_format, sync_layer_presents_with_transaction, wake_layer_waiters,
};
use super::metal_view_pass::{
    view_current_render_pass_descriptor, view_depth_stencil_texture, view_multisample_color_texture,
};
use super::MetalClearColor;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views::{self, view_state};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const VIEW_INSTANCE_SIZE: usize = 16;
const DEFAULT_SAMPLE_COUNT: usize = 1;
const DEFAULT_FRAMES_PER_SECOND: isize = 60;
const DEFAULT_CLEAR_DEPTH: f64 = 1.0;

/// Registers the live `MTKView` subclass of `UIView`.
pub(super) fn register() {
    let view = define_class("MTKView", "UIView", VIEW_INSTANCE_SIZE);
    class_methods(view, &[("layerClass", view_layer_class as usize)]);
    methods(
        view,
        &[
            ("initWithFrame:device:", view_init_with_device as usize),
            ("initWithFrame:", view_init_with_frame as usize),
            ("setFrame:", view_set_frame as usize),
            ("setBounds:", view_set_bounds as usize),
            ("setContentScaleFactor:", view_set_content_scale as usize),
            ("didMoveToWindow", view_did_move_to_window as usize),
            ("setNeedsDisplay", view_set_needs_display as usize),
            ("setNeedsDisplayInRect:", view_set_needs_display_in_rect as usize),
            ("delegate", view_delegate as usize),
            ("setDelegate:", view_set_delegate as usize),
            ("device", view_device as usize),
            ("setDevice:", view_set_device as usize),
            ("preferredDevice", layer_preferred_device as usize),
            ("currentDrawable", view_current_drawable as usize),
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
            ("depthStencilTexture", view_depth_stencil_texture as usize),
            ("multisampleColorTexture", view_multisample_color_texture as usize),
            (
                "currentRenderPassDescriptor",
                view_current_render_pass_descriptor as usize,
            ),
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
            ("releaseDrawables", view_release_drawables as usize),
            ("draw", view_draw as usize),
            ("_mtkDisplayLinkTick:", view_display_link_tick as usize),
        ],
    );
}

define_property!(view_delegate, view_set_delegate, "delegate", assign, 0);
define_property!(
    view_clear_depth_raw,
    view_set_clear_depth,
    "clearDepth",
    f64,
    DEFAULT_CLEAR_DEPTH
);
pub(super) extern "C" fn view_clear_depth(this: Id, selector: Sel) -> f64 {
    view_clear_depth_raw(this, selector)
}
define_property!(
    view_auto_resize_drawable,
    view_set_auto_resize_drawable,
    "autoResizeDrawable",
    bool,
    true
);
define_property!(view_color_space, view_set_color_space, "colorspace", id, 0);

extern "C" fn view_layer_class(_class: Class, _selector: Sel) -> Class {
    runtime::class_named("CAMetalLayer")
}

fn metal_layer_of(view: Id) -> Id {
    view_state(view).layer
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

fn call_super_set_scale(this: Id, scale: f64) {
    let selector = runtime::sel("setContentScaleFactor:");
    let parent = runtime::class_named("UIView");
    let implementation = runtime::lock().lookup(parent, selector).expect("UIView method");
    let function: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
    function(this, selector, scale);
}

/// A new scale changes the size of the pictures at once.
extern "C" fn view_set_content_scale(this: Id, _: Sel, scale: f64) {
    call_super_set_scale(this, scale);
    sync_auto_drawable_size(this);
}

fn scaled_drawable_size(this: Id) -> Size {
    let scale = crate::doors::graphics::content_scale(this);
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
    let layer = metal_layer_of(this);
    if layer != 0 {
        sync_layer_drawable_size(layer, size);
    }
}

fn notify_drawable_size_changed(this: Id, size: Size) {
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "mtkView:drawableSizeWillChange:") {
        let selector = runtime::sel("mtkView:drawableSizeWillChange:");
        if let Some(implementation) = runtime::imp_to_tell(delegate, selector) {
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
        view_set_needs_display(this, 0);
    }
}

/// Reports whether a frame is due: on demand after `setNeedsDisplay`, else whenever unpaused.
fn wants_frame(this: Id) -> bool {
    if view_enable_set_needs_display(this, 0) {
        property_get(this, "mtkNeedsDraw").unwrap_or(0) != 0
    } else {
        !view_paused(this, 0)
    }
}

fn sync_display_link(this: Id) {
    let should_run = views::window_of(this) != 0 && wants_frame(this);
    let existing = property_get(this, "mtkDisplayLink").unwrap_or(0) as Id;
    if should_run {
        let link = if existing != 0 {
            existing
        } else {
            let link_class = runtime::class_named("CADisplayLink");
            let created = runtime::send(
                link_class,
                "displayLinkWithTarget:selector:",
                &[this, runtime::sel("_mtkDisplayLinkTick:") as usize],
            );
            if created != 0 {
                let main_loop = runtime::send(runtime::class_named("NSRunLoop"), "mainRunLoop", &[]);
                runtime::send(
                    created,
                    "addToRunLoop:forMode:",
                    &[main_loop, string::make("kCFRunLoopCommonModes")],
                );
                property_set(this, "mtkDisplayLink", created as u64);
            }
            created
        };
        if link != 0 {
            let frames_per_second = view_preferred_frames_per_second(this, 0);
            runtime::send(link, "setPreferredFramesPerSecond:", &[frames_per_second as usize]);
            runtime::send(link, "setPaused:", &[0]);
        }
    } else if existing != 0 {
        if views::window_of(this) == 0 {
            runtime::send(existing, "invalidate", &[]);
            property_set(this, "mtkDisplayLink", 0);
        } else {
            runtime::send(existing, "setPaused:", &[1]);
        }
    }
}

extern "C" fn view_init_with_device(this: Id, _: Sel, frame: Rect, device: Id) -> Id {
    let view = call_super_rect_method(this, "initWithFrame:", frame);
    if view != 0 {
        let chosen = if device != 0 { device } else { system_default_device() };
        view_set_device(view, 0, chosen);
        store_drawable_size(view, scaled_drawable_size(view));
    }
    view
}

extern "C" fn view_init_with_frame(this: Id, selector: Sel, frame: Rect) -> Id {
    view_init_with_device(this, selector, frame, 0)
}

extern "C" fn view_set_frame(this: Id, _: Sel, frame: Rect) {
    call_super_set_rect(this, "setFrame:", frame);
    sync_auto_drawable_size(this);
}

extern "C" fn view_set_bounds(this: Id, _: Sel, bounds: Rect) {
    call_super_set_rect(this, "setBounds:", bounds);
    sync_auto_drawable_size(this);
}

extern "C" fn view_did_move_to_window(this: Id, _: Sel) {
    if views::window_of(this) == 0 {
        let layer = metal_layer_of(this);
        if layer != 0 {
            wake_layer_waiters(layer);
            layer_frames::forget_layer(layer);
        }
    }
    view_set_needs_display(this, 0);
    sync_display_link(this);
}

// In on-demand mode the display link draws one frame; otherwise the request has no effect.
extern "C" fn view_set_needs_display(this: Id, _: Sel) {
    if view_enable_set_needs_display(this, 0) {
        property_set(this, "mtkNeedsDraw", 1);
        sync_display_link(this);
    }
}

extern "C" fn view_set_needs_display_in_rect(this: Id, _: Sel, _rect: Rect) {
    view_set_needs_display(this, 0);
}

pub(super) extern "C" fn view_device(this: Id, _: Sel) -> Id {
    property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn view_set_device(this: Id, _: Sel, device: Id) {
    property_set_object(this, "device", device);
    let layer = metal_layer_of(this);
    if layer != 0 {
        sync_layer_device(layer, device);
    }
}

extern "C" fn view_framebuffer_only(this: Id, _: Sel) -> bool {
    property_get(this, "framebufferOnly")
        .map(|value| value != 0)
        .unwrap_or(true)
}

extern "C" fn view_set_framebuffer_only(this: Id, _: Sel, value: bool) {
    property_set(this, "framebufferOnly", u64::from(value));
    let layer = metal_layer_of(this);
    if layer != 0 {
        sync_layer_framebuffer_only(layer, value);
    }
}

extern "C" fn view_presents_with_transaction(this: Id, _: Sel) -> bool {
    property_get(this, "presentsWithTransaction")
        .map(|value| value != 0)
        .unwrap_or(false)
}

extern "C" fn view_set_presents_with_transaction(this: Id, _: Sel, value: bool) {
    property_set(this, "presentsWithTransaction", u64::from(value));
    let layer = metal_layer_of(this);
    if layer != 0 {
        sync_layer_presents_with_transaction(layer, value);
    }
}

pub(super) extern "C" fn view_current_drawable(this: Id, _: Sel) -> Id {
    let cached = property_get(this, "cachedDrawable").unwrap_or(0) as Id;
    if cached != 0 {
        return cached;
    }
    let layer = metal_layer_of(this);
    if layer == 0 {
        return 0;
    }
    // A view from a nib has not had its pixel size passed to the layer yet.
    sync_layer_drawable_size(layer, view_drawable_size(this, 0));
    let drawable = next_drawable_for_layer(layer);
    if drawable != 0 {
        property_set_object(this, "cachedDrawable", drawable);
    }
    drawable
}

pub(super) extern "C" fn view_depth_stencil_usage(this: Id, _: Sel) -> usize {
    property_get(this, "depthStencilUsage").unwrap_or(TEXTURE_USAGE_RENDER_TARGET as u64) as usize
}
extern "C" fn view_set_depth_stencil_usage(this: Id, _: Sel, usage: usize) {
    property_set(this, "depthStencilUsage", usage as u64);
}
pub(super) extern "C" fn view_multisample_usage(this: Id, _: Sel) -> usize {
    property_get(this, "multisampleUsage").unwrap_or(TEXTURE_USAGE_RENDER_TARGET as u64) as usize
}
extern "C" fn view_set_multisample_usage(this: Id, _: Sel, usage: usize) {
    property_set(this, "multisampleUsage", usage as u64);
}
pub(super) extern "C" fn view_color_pixel_format(this: Id, _: Sel) -> usize {
    property_get(this, "colorPixelFormat").unwrap_or(PIXEL_FORMAT_BGRA8_UNORM as u64) as usize
}
extern "C" fn view_set_color_pixel_format(this: Id, _: Sel, format: usize) {
    property_set(this, "colorPixelFormat", format as u64);
    let layer = metal_layer_of(this);
    if layer != 0 {
        sync_layer_pixel_format(layer, format);
    }
}
pub(super) extern "C" fn view_depth_stencil_pixel_format(this: Id, _: Sel) -> usize {
    property_get(this, "depthStencilPixelFormat").unwrap_or(PIXEL_FORMAT_INVALID as u64) as usize
}
extern "C" fn view_set_depth_stencil_pixel_format(this: Id, _: Sel, format: usize) {
    property_set(this, "depthStencilPixelFormat", format as u64);
}
pub(super) extern "C" fn view_depth_stencil_storage_mode(this: Id, _: Sel) -> usize {
    property_get(this, "depthStencilStorageMode").unwrap_or(STORAGE_MODE_PRIVATE as u64) as usize
}
extern "C" fn view_set_depth_stencil_storage_mode(this: Id, _: Sel, mode: usize) {
    property_set(this, "depthStencilStorageMode", mode as u64);
}
pub(super) extern "C" fn view_sample_count(this: Id, _: Sel) -> usize {
    property_get(this, "sampleCount").unwrap_or(DEFAULT_SAMPLE_COUNT as u64) as usize
}
extern "C" fn view_set_sample_count(this: Id, _: Sel, count: usize) {
    property_set(this, "sampleCount", count.max(1) as u64);
}

pub(super) extern "C" fn view_clear_color(this: Id, _: Sel) -> MetalClearColor {
    let channel = |key, default| property_get(this, key).map(f64::from_bits).unwrap_or(default);
    MetalClearColor {
        red: channel("clearRed", 0.0),
        green: channel("clearGreen", 0.0),
        blue: channel("clearBlue", 0.0),
        alpha: channel("clearAlpha", 1.0),
    }
}

extern "C" fn view_set_clear_color(this: Id, _: Sel, color: MetalClearColor) {
    property_set(this, "clearRed", color.red.to_bits());
    property_set(this, "clearGreen", color.green.to_bits());
    property_set(this, "clearBlue", color.blue.to_bits());
    property_set(this, "clearAlpha", color.alpha.to_bits());
}

pub(super) extern "C" fn view_clear_stencil(this: Id, _: Sel) -> u32 {
    property_get(this, "clearStencil").unwrap_or(0) as u32
}
extern "C" fn view_set_clear_stencil(this: Id, _: Sel, value: u32) {
    property_set(this, "clearStencil", u64::from(value));
}

extern "C" fn view_preferred_frames_per_second(this: Id, _: Sel) -> isize {
    property_get(this, "preferredFramesPerSecond").unwrap_or(DEFAULT_FRAMES_PER_SECOND as u64) as isize
}
extern "C" fn view_set_preferred_frames_per_second(this: Id, _: Sel, frames_per_second: isize) {
    property_set(this, "preferredFramesPerSecond", frames_per_second as u64);
    sync_display_link(this);
}

extern "C" fn view_enable_set_needs_display(this: Id, _: Sel) -> bool {
    property_get(this, "enableSetNeedsDisplay")
        .map(|value| value != 0)
        .unwrap_or(false)
}
extern "C" fn view_set_enable_set_needs_display(this: Id, _: Sel, enabled: bool) {
    property_set(this, "enableSetNeedsDisplay", u64::from(enabled));
    view_set_needs_display(this, 0);
    sync_display_link(this);
}

extern "C" fn view_paused(this: Id, _: Sel) -> bool {
    property_get(this, "paused").map(|value| value != 0).unwrap_or(false)
}
extern "C" fn view_set_paused(this: Id, _: Sel, paused: bool) {
    property_set(this, "paused", u64::from(paused));
    if paused {
        let layer = metal_layer_of(this);
        if layer != 0 {
            wake_layer_waiters(layer);
        }
    }
    sync_display_link(this);
}

pub(super) extern "C" fn view_drawable_size(this: Id, _: Sel) -> Size {
    if property_get(this, "drawableSizeSet").unwrap_or(0) != 0 {
        Size {
            width: property_get(this, "drawableWidth").map(f64::from_bits).unwrap_or(0.0),
            height: property_get(this, "drawableHeight").map(f64::from_bits).unwrap_or(0.0),
        }
    } else {
        scaled_drawable_size(this)
    }
}

/// The view's scale follows a size the app chose, so later layouts keep that size.
extern "C" fn view_set_drawable_size(this: Id, _: Sel, size: Size) {
    let old_size = view_drawable_size(this, 0);
    let wide = view_state(this).frame.size.width;
    if wide > 0.0 && size.width > 0.0 {
        call_super_set_scale(this, size.width / wide);
    }
    store_drawable_size(this, size);
    if old_size != size {
        notify_drawable_size_changed(this, size);
    }
}

extern "C" fn view_release_drawables(this: Id, _: Sel) {
    property_set_object(this, "cachedDrawable", 0);
    property_set_object(this, "depthStencilTexture", 0);
    property_set_object(this, "multisampleColorTexture", 0);
    let layer = metal_layer_of(this);
    if layer != 0 {
        wake_layer_waiters(layer);
    }
}

extern "C" fn view_draw(this: Id, _: Sel) {
    sync_auto_drawable_size(this);
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "drawInMTKView:") {
        runtime::send(delegate, "drawInMTKView:", &[this]);
    } else if runtime::responds(this, "drawRect:") {
        let bounds = view_state(this).frame;
        let selector = runtime::sel("drawRect:");
        if let Some(implementation) = runtime::imp_for(this, selector) {
            let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
            function(
                this,
                selector,
                Rect::new(0.0, 0.0, bounds.size.width, bounds.size.height),
            );
        }
    }
    property_set_object(this, "cachedDrawable", 0);
}

extern "C" fn view_display_link_tick(this: Id, _: Sel, _link: Id) {
    if wants_frame(this) {
        property_set(this, "mtkNeedsDraw", 0);
        view_draw(this, 0);
    }
    if view_enable_set_needs_display(this, 0) {
        sync_display_link(this);
    }
}
