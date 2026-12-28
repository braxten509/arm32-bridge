//! `CAMetalLayer` (Core Animation subclass of `CALayer`) and `CAMetalDrawable` swapchain pool.
//!
//! Used by `super::{commands, metal_view, mod}` so Metal layers vend real `MTLTexture`-backed
//! drawables, resize their drawable texture pool on size or pixel-format changes, and present
//! frames through `super::backend`.
//!
//! Uses `super::{backend, constants, device, textures, define_metal_class, define_usize_property}`,
//! `crate::apple::core_data::run_loop`, `crate::apple::graphics::{geometry, layers}`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: pool/drawable state tables, `register`, sibling drawable helpers,
//! `CAMetalLayer` Objective-C handlers, and `CAMetalDrawable` Objective-C handlers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::backend::{backend, PresentRequest, TextureSpec};
use super::constants::{
    PIXEL_FORMAT_BGRA8_UNORM, TEXTURE_TYPE_TWO_DIMENSIONAL, TEXTURE_USAGE_RENDER_TARGET, TEXTURE_USAGE_SHADER_READ,
};
use super::device::system_default_device;
use super::handlers;
use super::textures::{create_texture_with_spec, texture_info};
use super::{define_metal_class, define_usize_property};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Size;
use crate::apple::graphics::layers;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const LAYER_INSTANCE_SIZE: usize = 8;
const DEFAULT_MAX_DRAWABLES: usize = 3;

struct MetalLayerPool {
    width: usize,
    height: usize,
    pixel_format: usize,
    framebuffer_only: bool,
    textures: Vec<Id>,
    next_index: usize,
}

struct DrawableState {
    texture: Id,
    layer: Id,
    drawable_id: usize,
    presented_time: f64,
    presented: bool,
    presented_handlers: Vec<usize>,
}

static NEXT_DRAWABLE_ID: AtomicUsize = AtomicUsize::new(1);
static LAYER_POOLS: OnceLock<Mutex<HashMap<Id, MetalLayerPool>>> = OnceLock::new();
static DRAWABLES: OnceLock<Mutex<HashMap<Id, DrawableState>>> = OnceLock::new();

fn layer_pools() -> &'static Mutex<HashMap<Id, MetalLayerPool>> {
    LAYER_POOLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn drawables() -> &'static Mutex<HashMap<Id, DrawableState>> {
    DRAWABLES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `CAMetalLayer` and `CAMetalDrawable`.
pub(super) fn register() {
    let layer = define_class("CAMetalLayer", "CALayer", LAYER_INSTANCE_SIZE);
    methods(
        layer,
        &[
            ("device", layer_device as usize),
            ("setDevice:", layer_set_device as usize),
            ("preferredDevice", layer_preferred_device as usize),
            ("pixelFormat", layer_pixel_format as usize),
            ("setPixelFormat:", layer_set_pixel_format as usize),
            ("framebufferOnly", layer_framebuffer_only as usize),
            ("setFramebufferOnly:", layer_set_framebuffer_only as usize),
            ("drawableSize", layer_drawable_size as usize),
            ("setDrawableSize:", layer_set_drawable_size as usize),
            ("maximumDrawableCount", layer_max_drawable_count as usize),
            ("setMaximumDrawableCount:", layer_set_max_drawable_count as usize),
            ("presentsWithTransaction", layer_presents_with_transaction as usize),
            (
                "setPresentsWithTransaction:",
                layer_set_presents_with_transaction as usize,
            ),
            ("displaySyncEnabled", layer_display_sync_enabled as usize),
            ("setDisplaySyncEnabled:", layer_set_display_sync_enabled as usize),
            ("allowsNextDrawableTimeout", layer_allows_timeout as usize),
            ("setAllowsNextDrawableTimeout:", layer_set_allows_timeout as usize),
            ("colorspace", layer_colorspace as usize),
            ("setColorspace:", layer_set_colorspace as usize),
            ("nextDrawable", layer_next_drawable as usize),
        ],
    );

    let drawable = define_metal_class("CAMetalDrawable", "NSObject", &["CAMetalDrawable", "MTLDrawable"]);
    methods(
        drawable,
        &[
            ("texture", drawable_texture as usize),
            ("layer", drawable_layer as usize),
            ("drawableID", drawable_id as usize),
            ("presentedTime", drawable_presented_time as usize),
            ("present", drawable_present as usize),
            ("presentAtTime:", drawable_present_at_time as usize),
            ("presentAfterMinimumDuration:", drawable_present_after_duration as usize),
            ("addPresentedHandler:", drawable_add_presented_handler as usize),
        ],
    );
}

/// Extracts the backend presentation request for a `CAMetalDrawable`.
pub(super) fn drawable_present_request(drawable: Id) -> Option<PresentRequest> {
    let (texture, layer) = drawables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&drawable)
        .map(|state| (state.texture, state.layer))?;
    let (texture_handle, spec) = texture_info(texture)?;
    Some(PresentRequest {
        texture_handle,
        width: spec.width,
        height: spec.height,
        layer,
    })
}

/// Marks `drawable` as presented and has its `addPresentedHandler:` blocks called.
pub(super) fn drawable_mark_presented(drawable: Id) {
    let blocks = {
        let mut guard = drawables().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&drawable) else {
            return;
        };
        state.presented = true;
        state.presented_time = run_loop::media_time();
        std::mem::take(&mut state.presented_handlers)
    };
    let when = handlers::When::Completed(backend().completion_mark());
    handlers::call_later(drawable, blocks, Vec::new(), when);
}

pub(super) fn sync_layer_device(layer: Id, device: Id) {
    layer_set_device(layer, 0, device);
}

pub(super) fn sync_layer_pixel_format(layer: Id, format: usize) {
    layer_set_pixel_format(layer, 0, format);
}

pub(super) fn sync_layer_framebuffer_only(layer: Id, value: bool) {
    layer_set_framebuffer_only(layer, 0, u8::from(value));
}

pub(super) fn sync_layer_presents_with_transaction(layer: Id, value: bool) {
    layer_set_presents_with_transaction(layer, 0, u8::from(value));
}

pub(super) fn sync_layer_drawable_size(layer: Id, size: Size) {
    // Storing marks the layer changed, so a view asking every frame stores only new sizes.
    let stored = property_get(layer, "drawableSizeSet").is_some();
    if !stored || layer_drawable_size(layer, 0) != size {
        layer_set_drawable_size(layer, 0, size);
    }
}

pub(super) fn next_drawable_for_layer(layer: Id) -> Id {
    layer_next_drawable(layer, 0)
}

pub(super) fn texture_for_drawable(drawable: Id) -> Id {
    drawable_texture(drawable, 0)
}

define_property!(layer_device, layer_set_device, "metalDevice", id, 0);
define_usize_property!(
    layer_pixel_format,
    layer_set_pixel_format,
    "pixelFormat",
    PIXEL_FORMAT_BGRA8_UNORM
);
define_property!(
    layer_framebuffer_only,
    layer_set_framebuffer_only,
    "framebufferOnly",
    bool,
    true
);
define_property!(
    layer_presents_with_transaction,
    layer_set_presents_with_transaction,
    "presentsWithTransaction",
    bool,
    false
);
define_property!(
    layer_display_sync_enabled,
    layer_set_display_sync_enabled,
    "displaySyncEnabled",
    bool,
    true
);
define_property!(
    layer_allows_timeout,
    layer_set_allows_timeout,
    "allowsNextDrawableTimeout",
    bool,
    true
);
define_property!(layer_colorspace, layer_set_colorspace, "colorspace", id, 0);

pub(super) extern "C" fn layer_preferred_device(_this: Id, _selector: Sel) -> Id {
    system_default_device()
}

extern "C" fn layer_max_drawable_count(this: Id, _: Sel) -> usize {
    property_get(this, "maximumDrawableCount").unwrap_or(DEFAULT_MAX_DRAWABLES as u64) as usize
}

extern "C" fn layer_set_max_drawable_count(this: Id, _: Sel, count: usize) {
    property_set(this, "maximumDrawableCount", count.clamp(2, 3) as u64);
}

extern "C" fn layer_drawable_size(this: Id, _: Sel) -> Size {
    if property_get(this, "drawableSizeSet").unwrap_or(0) != 0 {
        Size {
            width: property_get(this, "drawableWidth").map(f64::from_bits).unwrap_or(0.0),
            height: property_get(this, "drawableHeight").map(f64::from_bits).unwrap_or(0.0),
        }
    } else {
        Size::default()
    }
}

fn resolved_drawable_size(layer: Id) -> Size {
    let explicit = layer_drawable_size(layer, 0);
    if property_get(layer, "drawableSizeSet").unwrap_or(0) != 0 && explicit.width > 0.0 && explicit.height > 0.0 {
        return explicit;
    }
    let bounds = layers::bounds(layer);
    let scale = layers::contents_scale(layer).max(1.0);
    Size {
        width: (bounds.size.width * scale).round(),
        height: (bounds.size.height * scale).round(),
    }
}

extern "C" fn layer_set_drawable_size(this: Id, _: Sel, size: Size) {
    property_set(this, "drawableWidth", size.width.to_bits());
    property_set(this, "drawableHeight", size.height.to_bits());
    property_set(this, "drawableSizeSet", 1);
}

extern "C" fn layer_next_drawable(this: Id, _: Sel) -> Id {
    let size = resolved_drawable_size(this);
    let width = (size.width.round() as usize).max(1);
    let height = (size.height.round() as usize).max(1);
    let pixel_format = layer_pixel_format(this, 0);
    let framebuffer_only = layer_framebuffer_only(this, 0);
    let max_count = layer_max_drawable_count(this, 0).clamp(2, 3);
    let device = {
        let assigned = layer_device(this, 0);
        if assigned != 0 {
            assigned
        } else {
            system_default_device()
        }
    };

    let mut old_textures = Vec::new();
    let texture = {
        let mut pools = layer_pools().lock().unwrap();
        let pool = pools.entry(this).or_insert_with(|| MetalLayerPool {
            width: 0,
            height: 0,
            pixel_format: 0,
            framebuffer_only,
            textures: Vec::new(),
            next_index: 0,
        });
        if pool.width != width
            || pool.height != height
            || pool.pixel_format != pixel_format
            || pool.framebuffer_only != framebuffer_only
            || pool.textures.len() != max_count
        {
            old_textures = std::mem::take(&mut pool.textures);
            pool.width = width;
            pool.height = height;
            pool.pixel_format = pixel_format;
            pool.framebuffer_only = framebuffer_only;
            pool.next_index = 0;
            let usage = if framebuffer_only {
                TEXTURE_USAGE_RENDER_TARGET
            } else {
                TEXTURE_USAGE_RENDER_TARGET | TEXTURE_USAGE_SHADER_READ
            };
            for _ in 0..max_count {
                let spec = TextureSpec {
                    texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
                    pixel_format,
                    width,
                    height,
                    usage,
                    ..TextureSpec::default()
                };
                pool.textures
                    .push(create_texture_with_spec(device, spec, framebuffer_only));
            }
        }
        let chosen = pool.textures[pool.next_index % pool.textures.len()];
        pool.next_index = (pool.next_index + 1) % pool.textures.len();
        counted::retain(chosen)
    };
    for old in old_textures {
        counted::release(old);
    }

    let drawable = runtime::alloc_instance(runtime::class_named("CAMetalDrawable"));
    let id = NEXT_DRAWABLE_ID.fetch_add(1, Ordering::Relaxed);
    drawables().lock().unwrap().insert(
        drawable,
        DrawableState {
            texture,
            layer: this,
            drawable_id: id,
            presented_time: 0.0,
            presented: false,
            presented_handlers: Vec::new(),
        },
    );
    counted::track(drawable, free_drawable);
    counted::autorelease(drawable)
}

fn free_drawable(object: Id) {
    // Letting go of a game's blocks may end other pictures, so nothing stays locked meanwhile.
    let gone = drawables().lock().unwrap().remove(&object);
    if let Some(state) = gone {
        counted::release(state.texture);
        for block in state.presented_handlers {
            block_release(block as *mut BlockHeader);
        }
    }
}

extern "C" fn drawable_texture(this: Id, _: Sel) -> Id {
    drawables()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.texture)
        .unwrap_or(0)
}

extern "C" fn drawable_layer(this: Id, _: Sel) -> Id {
    drawables()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.layer)
        .unwrap_or(0)
}

extern "C" fn drawable_id(this: Id, _: Sel) -> usize {
    drawables()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.drawable_id)
        .unwrap_or(0)
}

extern "C" fn drawable_presented_time(this: Id, _: Sel) -> f64 {
    drawables()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.presented_time)
        .unwrap_or(0.0)
}

extern "C" fn drawable_present(this: Id, _: Sel) {
    if let Some(request) = drawable_present_request(this) {
        backend().present_texture(&request);
        drawable_mark_presented(this);
    }
}

extern "C" fn drawable_present_at_time(this: Id, _: Sel, _time: f64) {
    drawable_present(this, 0);
}

extern "C" fn drawable_present_after_duration(this: Id, _: Sel, _duration: f64) {
    drawable_present(this, 0);
}

extern "C" fn drawable_add_presented_handler(this: Id, _: Sel, handler: usize) {
    if handler == 0 {
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    let already_presented = {
        let mut guard = drawables().lock().unwrap();
        let Some(state) = guard.get_mut(&this) else {
            block_release(copied as *mut BlockHeader);
            return;
        };
        if state.presented {
            true
        } else {
            state.presented_handlers.push(copied);
            false
        }
    };
    if already_presented {
        let when = handlers::When::Completed(backend().completion_mark());
        handlers::call_later(this, vec![copied], Vec::new(), when);
    }
}
