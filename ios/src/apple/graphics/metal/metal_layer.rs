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

use super::backend::{backend, vulkan, PresentRequest};
use super::constants::PIXEL_FORMAT_BGRA8_UNORM;
use super::device::system_default_device;
use super::gles_present;
use super::handlers;
use super::layer_frames::{self, CompositePresent};
use super::layer_pool::{
    self, acquire_pool_texture, invalidate_layer_pool, mark_slots_finishing, release_pool_slot, PoolRequest,
};
pub(crate) use super::layer_pool::{notify_surface_available, notify_surface_lost, wake_layer_waiters};
use super::textures::texture_info;
use super::{define_metal_class, define_usize_property};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::eagl;
use crate::apple::graphics::geometry::Size;
use crate::apple::graphics::layers;
use crate::apple::services::small_classes;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const LAYER_INSTANCE_SIZE: usize = 8;
const DEFAULT_MAX_DRAWABLES: usize = 3;

struct DrawableState {
    texture: Id,
    layer: Id,
    drawable_id: usize,
    presented_time: f64,
    presented: bool,
    slot_released: bool,
    presented_handlers: Vec<usize>,
}

static NEXT_DRAWABLE_ID: AtomicUsize = AtomicUsize::new(1);
static DRAWABLES: OnceLock<Mutex<HashMap<Id, DrawableState>>> = OnceLock::new();

fn drawables() -> &'static Mutex<HashMap<Id, DrawableState>> {
    DRAWABLES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `CAMetalLayer` and `CAMetalDrawable`.
pub(super) fn register() {
    runtime::on_object_finished(layer_frames::object_finished);
    runtime::on_object_finished(layer_pool::object_finished);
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
    let transaction_id = if presents_with_transaction(layer) {
        small_classes::current_transaction_id()
    } else {
        None
    };
    Some(PresentRequest {
        texture_handle,
        width: spec.width,
        height: spec.height,
        pixel_format: spec.pixel_format,
        layer,
        transaction_id,
    })
}

/// Reports whether `layer` has `presentsWithTransaction` enabled.
pub(super) fn presents_with_transaction(layer: Id) -> bool {
    layer != 0 && layer_presents_with_transaction(layer, 0)
}

/// Marks drawables whose presenting command buffer is running its last piece, so a `nextDrawable`
/// on another thread may wait for their places.
pub(super) fn mark_drawables_finishing(drawable_ids: impl Iterator<Item = Id>) {
    let finishing: Vec<(Id, Id)> = {
        let guard = drawables().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        drawable_ids
            .filter_map(|drawable| guard.get(&drawable))
            .filter(|state| !state.presented && !state.slot_released)
            .map(|state| (state.layer, state.texture))
            .collect()
    };
    mark_slots_finishing(&finishing);
}

/// Marks `drawable` as presented (with `presentedTime = 0` when dropped) and calls its handlers once.
pub(super) fn drawable_mark_presented(drawable: Id, shown: bool) {
    let (blocks, slot_to_free) = {
        let mut guard = drawables().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&drawable) else {
            return;
        };
        if state.presented {
            return;
        }
        state.presented = true;
        state.presented_time = if shown { run_loop::media_time() } else { 0.0 };
        let slot = if !state.slot_released {
            state.slot_released = true;
            Some((state.layer, state.texture))
        } else {
            None
        };
        (std::mem::take(&mut state.presented_handlers), slot)
    };
    if let Some((layer, texture)) = slot_to_free {
        release_pool_slot(layer, texture);
    }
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
    layer_set_pixel_format_raw,
    "pixelFormat",
    PIXEL_FORMAT_BGRA8_UNORM
);
define_property!(
    layer_framebuffer_only,
    layer_set_framebuffer_only_raw,
    "framebufferOnly",
    bool,
    true
);
extern "C" fn layer_set_pixel_format(this: Id, selector: Sel, value: super::MetalUnsigned) {
    let changed = layer_pixel_format(this, 0) != value;
    layer_set_pixel_format_raw(this, selector, value);
    if changed {
        invalidate_layer_pool(this);
    }
}
extern "C" fn layer_set_framebuffer_only(this: Id, selector: Sel, value: u8) {
    let changed = layer_framebuffer_only(this, 0) != (value != 0);
    layer_set_framebuffer_only_raw(this, selector, value);
    if changed {
        invalidate_layer_pool(this);
    }
}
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
    let clamped = count.clamp(2, 3);
    let changed = layer_max_drawable_count(this, 0) != clamped;
    property_set(this, "maximumDrawableCount", clamped as u64);
    if changed {
        invalidate_layer_pool(this);
    }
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

/// The size in pixels of the drawables `layer` hands out now.
pub(super) fn drawable_pixels(layer: Id) -> (usize, usize) {
    let size = resolved_drawable_size(layer);
    let pixels = |length: f64| (length.round() as usize).max(1);
    (pixels(size.width), pixels(size.height))
}

extern "C" fn layer_set_drawable_size(this: Id, _: Sel, size: Size) {
    let changed = property_get(this, "drawableSizeSet").is_none() || layer_drawable_size(this, 0) != size;
    property_set(this, "drawableWidth", size.width.to_bits());
    property_set(this, "drawableHeight", size.height.to_bits());
    property_set(this, "drawableSizeSet", 1);
    if changed {
        invalidate_layer_pool(this);
        eagl::forget_presented_layer(this);
    }
}

extern "C" fn layer_next_drawable(this: Id, _: Sel) -> Id {
    let Some((texture, slot_released)) = acquire_pool_texture(this, || {
        let (width, height) = drawable_pixels(this);
        let assigned = layer_device(this, 0);
        PoolRequest {
            device: if assigned != 0 {
                assigned
            } else {
                system_default_device()
            },
            width,
            height,
            pixel_format: layer_pixel_format(this, 0),
            framebuffer_only: layer_framebuffer_only(this, 0),
            max_count: layer_max_drawable_count(this, 0).clamp(2, 3),
            allows_timeout: layer_allows_timeout(this, 0),
        }
    }) else {
        return 0;
    };
    // The game draws into this texture again, so the frame it holds can't be shown again. Vulkan's handles
    // are its own: it shows copies, which its presenter keeps watch over.
    if vulkan().is_none() {
        if let Some((handle, _)) = texture_info(texture) {
            gles_present::texture_will_change(handle);
        }
    }

    let drawable = runtime::alloc_instance(runtime::class_named("CAMetalDrawable"));
    let id = NEXT_DRAWABLE_ID.fetch_add(1, Ordering::Relaxed);
    drawables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            drawable,
            DrawableState {
                texture,
                layer: this,
                drawable_id: id,
                presented_time: 0.0,
                presented: false,
                slot_released,
                presented_handlers: Vec::new(),
            },
        );
    counted::track(drawable, free_drawable);
    counted::autorelease(drawable)
}

fn free_drawable(object: Id) {
    // Letting go of a game's blocks may end other pictures, so nothing stays locked meanwhile.
    let gone = drawables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(state) = gone {
        if !state.slot_released {
            release_pool_slot(state.layer, state.texture);
        }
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
        if layer_frames::should_composite(request.layer) {
            if let CompositePresent::Done(shown) = layer_frames::present_composited_metal(&request, this) {
                drawable_mark_presented(this, shown);
            }
        } else {
            let shown = backend().present_texture(&request);
            drawable_mark_presented(this, shown);
        }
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
