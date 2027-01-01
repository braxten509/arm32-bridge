//! Swapchain drawable pool and the waits of `CAMetalLayer`'s `nextDrawable`.
//!
//! Used by `super::{metal_layer, metal_view, mod}`, `crate::apple::graphics::eagl::window`, and
//! `crate::apple::graphics::layers::hierarchy` to lend and take back drawable textures.
//!
//! `nextDrawable` waits only when every taken place belongs to a frame being finished right now, so a
//! place is certain to come free. In every other case (the game holds a drawable, a command buffer
//! waits for an event or a `CATransaction`) it hands out one more texture instead, so no thread can
//! stall on itself.
//!
//! Uses `super::{backend, constants, textures}`, `crate::apple::shared::counted`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: pool state types and statics, lifecycle wakeup/invalidation helpers,
//! slot finishing/release helpers, and `acquire_pool_texture`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::backend::TextureSpec;
use super::constants::{TEXTURE_TYPE_TWO_DIMENSIONAL, TEXTURE_USAGE_RENDER_TARGET, TEXTURE_USAGE_SHADER_READ};
use super::textures::create_texture_with_spec;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

const NEXT_DRAWABLE_TIMEOUT: Duration = Duration::from_secs(1);

/// Desired dimensions, format, and pool size for one `nextDrawable` acquisition.
#[derive(Clone, Copy)]
pub(super) struct PoolRequest {
    pub(super) device: Id,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) pixel_format: usize,
    pub(super) framebuffer_only: bool,
    pub(super) max_count: usize,
    pub(super) allows_timeout: bool,
}

struct PoolSlot {
    texture: Id,
    in_use: bool,
    /// The command buffer presenting this slot's drawable is running: the place will come free.
    finishing: bool,
}

struct MetalLayerPool {
    width: usize,
    height: usize,
    pixel_format: usize,
    framebuffer_only: bool,
    slots: Vec<PoolSlot>,
    next_index: usize,
    generation: u64,
    /// The layer was removed or paused: a waiting `nextDrawable` stops waiting.
    cancelled: bool,
}

enum SlotAcquisition {
    FromPool(Id),
    /// No place will surely come free: hand out one texture beyond the pool.
    Overflow,
    Rebuilt,
    /// Apple's one second passed while waiting for a frame on its way.
    TimedOut,
}

static SURFACE_LOST: AtomicBool = AtomicBool::new(false);
/// Set once a pool exists, so the end of other objects costs one load.
static HAS_POOLS: AtomicBool = AtomicBool::new(false);
static LAYER_POOLS: OnceLock<Mutex<HashMap<Id, MetalLayerPool>>> = OnceLock::new();
static POOL_CHANGED: Condvar = Condvar::new();

fn layer_pools() -> &'static Mutex<HashMap<Id, MetalLayerPool>> {
    LAYER_POOLS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Marks `(layer, texture)` pool slots whose frame is being finished now, so `nextDrawable` may wait.
pub(super) fn mark_slots_finishing(finishing: &[(Id, Id)]) {
    if finishing.is_empty() {
        return;
    }
    let mut pools = layer_pools().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for &(layer, texture) in finishing {
        if let Some(slot) = pools.get_mut(&layer).and_then(|pool| {
            pool.slots
                .iter_mut()
                .find(|slot| slot.texture == texture && slot.in_use)
        }) {
            slot.finishing = true;
        }
    }
}

/// Releases one pool slot when its drawable presents or deallocates and wakes any waiter.
pub(super) fn release_pool_slot(layer: Id, texture: Id) {
    let freed = {
        let mut pools = layer_pools().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(pool) = pools.get_mut(&layer) else {
            return;
        };
        let mut released = false;
        for slot in &mut pool.slots {
            if slot.texture == texture && slot.in_use {
                slot.in_use = false;
                slot.finishing = false;
                released = true;
                break;
            }
        }
        released
    };
    if freed {
        POOL_CHANGED.notify_all();
    }
}

/// Invalidates `layer`'s drawable pool on resize or format changes and wakes any waiting `nextDrawable`.
pub(super) fn invalidate_layer_pool(layer: Id) {
    if layer == 0 {
        return;
    }
    let old_textures = {
        let mut pools = layer_pools().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(pool) = pools.get_mut(&layer) else {
            return;
        };
        pool.generation = pool.generation.wrapping_add(1);
        std::mem::take(&mut pool.slots)
            .into_iter()
            .map(|slot| slot.texture)
            .collect::<Vec<_>>()
    };
    POOL_CHANGED.notify_all();
    for old in old_textures {
        counted::release(old);
    }
}

/// Lets go of the pool of a layer that is destroyed; told of every object that ends.
pub(super) fn object_finished(object: Id) {
    if !HAS_POOLS.load(Ordering::Acquire) {
        return;
    }
    let removed = layer_pools()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(pool) = removed {
        POOL_CHANGED.notify_all();
        for slot in pool.slots {
            counted::release(slot.texture);
        }
    }
}

/// Ends any `nextDrawable` wait on `layer` (on removal, pause, or `releaseDrawables`).
pub(crate) fn wake_layer_waiters(layer: Id) {
    if layer == 0 {
        return;
    }
    let woke = {
        let mut pools = layer_pools().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pool) = pools.get_mut(&layer) {
            pool.cancelled = true;
            pool.generation = pool.generation.wrapping_add(1);
            true
        } else {
            false
        }
    };
    if woke {
        POOL_CHANGED.notify_all();
    }
}

/// Wakes every waiting `nextDrawable` when the Android window surface is lost.
pub(crate) fn notify_surface_lost() {
    SURFACE_LOST.store(true, Ordering::Release);
    let _guard = layer_pools().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    POOL_CHANGED.notify_all();
}

/// Lets `nextDrawable` wait again once a fresh window surface attaches.
pub(crate) fn notify_surface_available() {
    SURFACE_LOST.store(false, Ordering::Release);
}

/// Lends a texture from `layer`'s pool as `(texture, beyond_pool)`, rebuilding the pool after a resize.
///
/// `None` after a second of waiting, if the layer allows that, or when no texture can be made.
pub(super) fn acquire_pool_texture(layer: Id, mut read_request: impl FnMut() -> PoolRequest) -> Option<(Id, bool)> {
    let deadline = Instant::now() + NEXT_DRAWABLE_TIMEOUT;
    loop {
        let request = read_request();
        let needs_rebuild = {
            let pools = layer_pools().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            pools.get(&layer).is_none_or(|pool| !pool_matches(pool, &request))
        };

        let mut old_textures = Vec::new();
        let mut rebuilt = false;
        if needs_rebuild {
            let fresh = allocate_pool_textures(&request);
            let mut pools = layer_pools().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let still_needed = pools.get(&layer).is_none_or(|pool| !pool_matches(pool, &request));
            if still_needed {
                HAS_POOLS.store(true, Ordering::Release);
                let pool = pools.entry(layer).or_insert_with(|| MetalLayerPool {
                    width: 0,
                    height: 0,
                    pixel_format: 0,
                    framebuffer_only: request.framebuffer_only,
                    slots: Vec::new(),
                    next_index: 0,
                    generation: 0,
                    cancelled: false,
                });
                old_textures = std::mem::take(&mut pool.slots)
                    .into_iter()
                    .map(|slot| slot.texture)
                    .collect();
                pool.width = request.width;
                pool.height = request.height;
                pool.pixel_format = request.pixel_format;
                pool.framebuffer_only = request.framebuffer_only;
                pool.next_index = 0;
                pool.generation = pool.generation.wrapping_add(1);
                pool.cancelled = false;
                pool.slots = fresh
                    .into_iter()
                    .map(|texture| PoolSlot {
                        texture,
                        in_use: false,
                        finishing: false,
                    })
                    .collect();
                rebuilt = true;
            } else {
                old_textures = fresh;
            }
        }
        if rebuilt {
            POOL_CHANGED.notify_all();
        }
        for old in old_textures {
            counted::release(old);
        }

        let acquired = {
            let mut pools = layer_pools().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let pool = pools.get_mut(&layer)?;
            pool.cancelled = false;
            let start_generation = pool.generation;
            loop {
                let Some(pool) = pools.get_mut(&layer) else {
                    break SlotAcquisition::Overflow;
                };
                if pool.cancelled {
                    break SlotAcquisition::Overflow;
                }
                if pool.generation != start_generation || pool.slots.is_empty() {
                    break SlotAcquisition::Rebuilt;
                }
                let count = pool.slots.len();
                let start = pool.next_index % count;
                let free_index = (0..count)
                    .map(|offset| (start + offset) % count)
                    .find(|&index| !pool.slots[index].in_use);
                if let Some(index) = free_index {
                    pool.slots[index].in_use = true;
                    pool.slots[index].finishing = false;
                    pool.next_index = (index + 1) % count;
                    break SlotAcquisition::FromPool(counted::retain(pool.slots[index].texture));
                }
                // A slot not being finished may be held by this very thread (an undrained autorelease
                // pool, an event or a transaction of its own), so then nothing is waited for.
                if pool.slots.iter().any(|slot| !slot.finishing) || SURFACE_LOST.load(Ordering::Acquire) {
                    break SlotAcquisition::Overflow;
                }
                if request.allows_timeout {
                    let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                        break SlotAcquisition::TimedOut;
                    };
                    let (next_pools, _) = POOL_CHANGED
                        .wait_timeout(pools, remaining)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    pools = next_pools;
                } else {
                    pools = POOL_CHANGED
                        .wait(pools)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
        };

        match acquired {
            SlotAcquisition::FromPool(texture) => return Some((texture, false)),
            SlotAcquisition::Overflow => {
                let extra = allocate_one_texture(&request);
                return (extra != 0).then_some((extra, true));
            }
            SlotAcquisition::Rebuilt => continue,
            SlotAcquisition::TimedOut => return None,
        }
    }
}

fn pool_matches(pool: &MetalLayerPool, request: &PoolRequest) -> bool {
    pool.width == request.width
        && pool.height == request.height
        && pool.pixel_format == request.pixel_format
        && pool.framebuffer_only == request.framebuffer_only
        && pool.slots.len() == request.max_count
}

fn allocate_pool_textures(request: &PoolRequest) -> Vec<Id> {
    (0..request.max_count).map(|_| allocate_one_texture(request)).collect()
}

fn allocate_one_texture(request: &PoolRequest) -> Id {
    let usage = if request.framebuffer_only {
        TEXTURE_USAGE_RENDER_TARGET
    } else {
        TEXTURE_USAGE_RENDER_TARGET | TEXTURE_USAGE_SHADER_READ
    };
    let spec = TextureSpec {
        texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
        pixel_format: request.pixel_format,
        width: request.width,
        height: request.height,
        usage,
        ..TextureSpec::default()
    };
    create_texture_with_spec(request.device, spec, request.framebuffer_only)
}
