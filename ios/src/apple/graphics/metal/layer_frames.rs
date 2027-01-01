//! Composited frames for `CAMetalLayer` and `CAEAGLLayer` drawn in true Core Animation order.
//!
//! Used by `super::{command_order, metal_layer}` and `crate::apple::graphics::{eagl, pictures}` so
//! GPU layers placed above ordinary views, clipped, rounded, transformed, translucent over content,
//! or multiple at once render in true z-order while keeping the zero-copy bottom-window fast path
//! for every full-screen game layer.
//!
//! A composited layer with `presentsWithTransaction` publishes its frame with its transaction.
//!
//! Uses `super::{backend, constants, metal_layer}`, `crate::apple::core_data::changes`,
//! `crate::apple::graphics::{core_image, drawing, eagl, geometry, pictures}`,
//! `crate::apple::services::small_classes`, and `counted`.
//!
//! Main parts, in order: `HeldLayerFrame` and `CompositePresent`, global routing/frame/lifetime
//! tables, `should_composite`, screen-box geometry check, Metal texture readback and pixel
//! conversion, and transaction-aware publication.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::backend::{backend, PresentRequest, TextureSpec};
use super::constants::{
    pixel_format_info, PIXEL_FORMAT_BGR10_ALPHA2_UNORM, PIXEL_FORMAT_BGRA8_UNORM, PIXEL_FORMAT_BGRA8_UNORM_SRGB,
    PIXEL_FORMAT_RGB10_ALPHA2_UNORM, PIXEL_FORMAT_RGBA16_FLOAT, PIXEL_FORMAT_RGBA8_UNORM,
    PIXEL_FORMAT_RGBA8_UNORM_SRGB, TEXTURE_TYPE_TWO_DIMENSIONAL,
};
use super::metal_layer;
use super::{MetalOrigin, MetalRegion, MetalSize};
use crate::apple::core_data::changes;
use crate::apple::graphics::core_image::to_encoded;
use crate::apple::graphics::drawing::{self, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Rect, Transform};
use crate::apple::graphics::{eagl, layers, pictures};
use crate::apple::screens::views;
use crate::apple::services::small_classes;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

const EDGE_TOLERANCE: f64 = 0.5;
const RGBA_BYTES_PER_PIXEL: usize = 4;

struct HeldCgImage(Id);

impl Drop for HeldCgImage {
    fn drop(&mut self) {
        if self.0 != 0 {
            counted::release(self.0);
        }
    }
}

/// Reference-counted `CGImage` holding the latest composited frame of a GPU layer.
#[derive(Clone)]
pub(crate) struct HeldLayerFrame(Arc<HeldCgImage>);

impl HeldLayerFrame {
    /// Returns the underlying `CGImage` identifier.
    pub(crate) fn image_id(&self) -> Id {
        self.0 .0
    }
}

/// Outcome of presenting a composited Metal drawable.
pub(super) enum CompositePresent {
    /// Finished immediately (`true` if published, `false` if readback failed or the layer ended).
    Done(bool),
    /// Queued on an open `CATransaction`; the deferred callback runs once published.
    Deferred,
}

/// Whether any picture-tree walk has established screen layer routing yet.
static SCREEN_WALKED: AtomicBool = AtomicBool::new(false);
/// Whether any GPU layer is currently composited through the picture list (fast-path guard).
static HAS_COMPOSITED: AtomicBool = AtomicBool::new(false);
/// The sole GPU layer currently using the direct bottom EGL window, or `0` for none.
static DIRECT_LAYER: AtomicUsize = AtomicUsize::new(0);
/// Total CPU captures performed across the run (logged on each layer's first capture).
static CAPTURE_COUNT: AtomicUsize = AtomicUsize::new(0);
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);
/// Set once any layer has submitted a frame, so the end of other objects costs one load.
static HAS_LAYER_STATE: AtomicBool = AtomicBool::new(false);

static COMPOSITED_LAYERS: OnceLock<Mutex<HashMap<Id, &'static str>>> = OnceLock::new();
static LAYER_FRAMES: OnceLock<Mutex<HashMap<Id, (u64, HeldLayerFrame)>>> = OnceLock::new();
static LAYER_GENERATIONS: OnceLock<Mutex<HashMap<Id, u64>>> = OnceLock::new();
static LOGGED_CAPTURES: OnceLock<Mutex<HashMap<(Id, u64), &'static str>>> = OnceLock::new();

fn composited_map() -> &'static Mutex<HashMap<Id, &'static str>> {
    COMPOSITED_LAYERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn frames_table() -> &'static Mutex<HashMap<Id, (u64, HeldLayerFrame)>> {
    LAYER_FRAMES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn generations_table() -> &'static Mutex<HashMap<Id, u64>> {
    LAYER_GENERATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn logged_captures() -> &'static Mutex<HashMap<(Id, u64), &'static str>> {
    LOGGED_CAPTURES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn current_generation(layer: Id) -> u64 {
    HAS_LAYER_STATE.store(true, Ordering::Release);
    let mut table = generations_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *table
        .entry(layer)
        .or_insert_with(|| NEXT_GENERATION.fetch_add(1, Ordering::Relaxed))
}

/// Reports whether `layer` is opaque, checking its own `opaque` flag first and its backing view second.
pub(crate) fn layer_is_opaque(layer: Id) -> bool {
    if layer == 0 {
        return true;
    }
    if let Some(value) = property_get(layer, "opaque") {
        return value != 0;
    }
    let view = layers::view_of(layer);
    if view != 0 {
        return property_get(view, "opaque").is_none_or(|value| value != 0);
    }
    false
}

/// Updates the active direct-window layer and composited GPU layer set after a picture-tree walk.
pub(crate) fn update_screen_layers(direct: Id, composited: &[(Id, &'static str)]) {
    DIRECT_LAYER.store(direct, Ordering::Release);
    SCREEN_WALKED.store(true, Ordering::Release);
    eagl::expire_hidden_frame_layer(direct);
    // A kept frame whose layer left the direct route, or changed size, is not brought back by a later walk.
    eagl::forget_unshowable_frame();
    if composited.is_empty() && !HAS_COMPOSITED.load(Ordering::Acquire) {
        return;
    }
    {
        let mut map = composited_map().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        map.clear();
        for &(layer, reason) in composited {
            map.insert(layer, reason);
        }
        HAS_COMPOSITED.store(!map.is_empty(), Ordering::Release);
    }
    // Prune stored bitmaps for any layer that went direct, hid, or left the screen.
    let dropped: Vec<(u64, HeldLayerFrame)> = {
        let mut table = frames_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut removed = Vec::new();
        table.retain(|&layer, entry| {
            let keep = composited.iter().any(|&(active, _)| active == layer);
            if !keep {
                removed.push(entry.clone());
            }
            keep
        });
        removed
    };
    drop(dropped);
}

/// Drops what is kept for a layer that is destroyed; told of every object that ends.
pub(super) fn object_finished(object: Id) {
    eagl::forget_presented_layer(object);
    if HAS_LAYER_STATE.load(Ordering::Acquire) {
        forget_layer(object);
    }
}

/// Clears stored bitmaps and ends the generation of a detached or removed GPU layer.
pub(crate) fn forget_layer(layer: Id) {
    if layer == 0 {
        return;
    }
    eagl::forget_presented_layer(layer);
    // A later frame gets a new number, so one still waiting for a transaction is not published.
    let had_frames = generations_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&layer)
        .is_some();
    if had_frames {
        logged_captures()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|&(logged, _), _| logged != layer);
    }
    if DIRECT_LAYER.load(Ordering::Acquire) == layer {
        DIRECT_LAYER.store(0, Ordering::Release);
    }
    if HAS_COMPOSITED.load(Ordering::Acquire) {
        let mut map = composited_map().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        map.remove(&layer);
        HAS_COMPOSITED.store(!map.is_empty(), Ordering::Release);
    }
    let removed = frames_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&layer);
    drop(removed);
}

/// Reports whether `layer` was placed in composited mode on the last picture walk.
pub(crate) fn is_composited_layer(layer: Id) -> bool {
    if layer == 0 || !HAS_COMPOSITED.load(Ordering::Acquire) {
        return false;
    }
    composited_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(&layer)
}

/// Returns the latest composited frame for `layer`, if one has been presented.
pub(crate) fn frame_for(layer: Id) -> Option<HeldLayerFrame> {
    if layer == 0 {
        return None;
    }
    frames_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&layer)
        .map(|(_, frame)| frame.clone())
}

/// Whether the frame of `size` pixels that `layer` put in the window may be put there again: the last walk
/// still has the layer on the direct route (not removed, hidden or composited), its view is in a window,
/// and its size is the same.
pub(crate) fn may_show_again(layer: Id, size: (usize, usize)) -> bool {
    if SCREEN_WALKED.load(Ordering::Acquire) && DIRECT_LAYER.load(Ordering::Acquire) != layer {
        return false;
    }
    let view = layers::view_of(layer);
    if view != 0 && views::window_of(view) == 0 {
        return false;
    }
    // A scene drawn by the chip sizes its own pictures, and sends a new one when its view changes.
    layer == 0 || super::owns_window_frames(layer) || metal_layer::drawable_pixels(layer) == size
}

/// Reports whether `flat` is an axis-aligned 0, 90, 180, or 270 degree turn (including mirror flips).
pub(crate) fn is_axis_aligned_turn(flat: Transform) -> bool {
    let upright = flat.a.abs() > 1e-6 && flat.d.abs() > 1e-6 && flat.b.abs() < 1e-4 && flat.c.abs() < 1e-4;
    let quarter = flat.b.abs() > 1e-6 && flat.c.abs() > 1e-6 && flat.a.abs() < 1e-4 && flat.d.abs() < 1e-4;
    upright || quarter
}

/// Reports whether `layer` fills the screen cleanly for the direct bottom-window fast path.
pub(crate) fn fills_screen_box(flat: Transform, visible: Rect, clip: Rect) -> bool {
    let (wide, high, _) = crate::doors::graphics::screen_points();
    if wide <= 0.0 || high <= 0.0 || !is_axis_aligned_turn(flat) {
        return false;
    }
    let near = |first: f64, second: f64| (first - second).abs() <= EDGE_TOLERANCE;
    let screen_rect = pictures::screen_box(flat, visible);
    let shown = pictures::meet(screen_rect, clip);
    near(shown.origin.x, 0.0)
        && near(shown.origin.y, 0.0)
        && near(shown.size.width, wide)
        && near(shown.size.height, high)
}

/// Decides at presentation time whether `layer` must composite in Core Animation order.
///
/// Uses the picture walk's cached decision, with zero ancestor walks per present. A
/// `presentsWithTransaction` layer the walk has not seen yet is composited only beside another
/// layer that owns the window; alone, it presents as any other.
pub(crate) fn should_composite(layer: Id) -> bool {
    if layer == 0 || !SCREEN_WALKED.load(Ordering::Acquire) {
        return false;
    }
    let direct = DIRECT_LAYER.load(Ordering::Acquire);
    if direct == layer {
        return false;
    }
    is_composited_layer(layer) || (direct != 0 && metal_layer::presents_with_transaction(layer))
}

fn note_capture(layer: Id, generation: u64) {
    let count = CAPTURE_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    let reason = composited_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&layer)
        .copied()
        .unwrap_or("presentsWithTransaction beside another layer");
    let should_log = {
        let mut logged = logged_captures()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match logged.get(&(layer, generation)) {
            Some(&previous) if previous == reason => false,
            _ => {
                logged.insert((layer, generation), reason);
                true
            }
        }
    };
    if should_log {
        crate::log!("graphics: compositing layer {layer:#x} on CPU (reason: {reason}); capture #{count}");
    }
}

/// Reads back a presented Metal drawable texture and submits it as a composited layer frame.
///
/// When deferred to an open `CATransaction`, retains `drawable` until publication and marks it
/// presented (or dropped) once the transaction commits.
pub(super) fn present_composited_metal(request: &PresentRequest, drawable: Id) -> CompositePresent {
    let width = request.width.max(1);
    let height = request.height.max(1);
    let format = request.pixel_format;
    let format_info = pixel_format_info(format);
    let bytes_per_pixel = format_info.bytes_per_block.max(RGBA_BYTES_PER_PIXEL);
    let row_bytes = width * bytes_per_pixel;
    let mut raw = vec![0u8; row_bytes * height];
    let spec = TextureSpec {
        texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
        pixel_format: format,
        width,
        height,
        ..TextureSpec::default()
    };
    let region = MetalRegion {
        origin: MetalOrigin { x: 0, y: 0, z: 0 },
        size: MetalSize {
            width,
            height,
            depth: 1,
        },
    };
    let total_bytes = raw.len();
    let ok = backend().read_texture(
        request.texture_handle,
        &spec,
        region,
        0,
        0,
        &mut raw,
        row_bytes,
        total_bytes,
    );
    if !ok {
        return CompositePresent::Done(false);
    }
    let opaque = layer_is_opaque(request.layer);
    let rgba = convert_to_rgba8(&raw, width, height, format, opaque);
    let bitmap = Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * RGBA_BYTES_PER_PIXEL,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: rgba,
    };
    submit_bitmap_for_transaction(request.layer, bitmap, request.transaction_id, drawable)
}

/// Publishes `bitmap` immediately as the composited frame for an EAGL layer.
pub(crate) fn submit_bitmap(layer: Id, bitmap: Bitmap) {
    let _ = submit_bitmap_for_transaction(layer, bitmap, None, 0);
}

fn submit_bitmap_for_transaction(
    layer: Id,
    bitmap: Bitmap,
    transaction_id: Option<u64>,
    drawable: Id,
) -> CompositePresent {
    if layer == 0 {
        return CompositePresent::Done(false);
    }
    // Its last frame in the window is older than this one, which goes into the picture list.
    eagl::forget_presented_layer(layer);
    let generation = current_generation(layer);
    note_capture(layer, generation);
    let image = drawing::make_image_shared(Arc::new(bitmap));
    let held = HeldLayerFrame(Arc::new(HeldCgImage(image)));
    if let Some(tx_id) = transaction_id {
        // The action runs at once when the transaction has committed already.
        let published_flag = Arc::new(AtomicBool::new(false));
        let flag_copy = Arc::clone(&published_flag);
        let retained_drawable = if drawable != 0 { counted::retain(drawable) } else { 0 };
        let deferred = small_classes::on_transaction_commit_id(
            tx_id,
            Box::new(move || {
                let published = publish_frame(layer, generation, held);
                flag_copy.store(published, Ordering::Release);
                if retained_drawable != 0 {
                    metal_layer::drawable_mark_presented(retained_drawable, published);
                    counted::release(retained_drawable);
                }
            }),
        );
        if deferred {
            return CompositePresent::Deferred;
        }
        return CompositePresent::Done(published_flag.load(Ordering::Acquire));
    }
    let published = publish_frame(layer, generation, held);
    CompositePresent::Done(published)
}

fn publish_frame(layer: Id, generation: u64, held: HeldLayerFrame) -> bool {
    let current = generations_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&layer)
        .copied();
    if current != Some(generation) {
        return false;
    }
    let old = frames_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(layer, (generation, held));
    drop(old);
    changes::changed(layer);
    pictures::draw_soon();
    true
}

fn convert_to_rgba8(raw: &[u8], width: usize, height: usize, format: usize, opaque: bool) -> Vec<u8> {
    let pixel_count = width * height;
    let mut out = vec![0u8; pixel_count * RGBA_BYTES_PER_PIXEL];
    match format {
        PIXEL_FORMAT_BGRA8_UNORM | PIXEL_FORMAT_BGRA8_UNORM_SRGB => {
            for (source, target) in raw
                .chunks_exact(RGBA_BYTES_PER_PIXEL)
                .zip(out.chunks_exact_mut(RGBA_BYTES_PER_PIXEL))
            {
                target[0] = source[2];
                target[1] = source[1];
                target[2] = source[0];
                target[3] = if opaque { u8::MAX } else { source[3] };
            }
        }
        PIXEL_FORMAT_RGBA8_UNORM | PIXEL_FORMAT_RGBA8_UNORM_SRGB => {
            let length = out.len().min(raw.len());
            out[..length].copy_from_slice(&raw[..length]);
            if opaque {
                for pixel in out.chunks_exact_mut(RGBA_BYTES_PER_PIXEL) {
                    pixel[3] = u8::MAX;
                }
            }
        }
        PIXEL_FORMAT_RGB10_ALPHA2_UNORM | PIXEL_FORMAT_BGR10_ALPHA2_UNORM => {
            let bgr = format == PIXEL_FORMAT_BGR10_ALPHA2_UNORM;
            for (source, target) in raw.chunks_exact(4).zip(out.chunks_exact_mut(RGBA_BYTES_PER_PIXEL)) {
                let word = u32::from_le_bytes([source[0], source[1], source[2], source[3]]);
                let first = (((word & 0x3FF) * 255 + 511) / 1023) as u8;
                let green = ((((word >> 10) & 0x3FF) * 255 + 511) / 1023) as u8;
                let third = ((((word >> 20) & 0x3FF) * 255 + 511) / 1023) as u8;
                let alpha = if opaque {
                    u8::MAX
                } else {
                    (((word >> 30) & 0x3) * 85) as u8
                };
                target[0] = if bgr { third } else { first };
                target[1] = green;
                target[2] = if bgr { first } else { third };
                target[3] = alpha;
            }
        }
        PIXEL_FORMAT_RGBA16_FLOAT => {
            for (source, target) in raw.chunks_exact(8).zip(out.chunks_exact_mut(RGBA_BYTES_PER_PIXEL)) {
                let red = half_to_f32(u16::from_le_bytes([source[0], source[1]]));
                let green = half_to_f32(u16::from_le_bytes([source[2], source[3]]));
                let blue = half_to_f32(u16::from_le_bytes([source[4], source[5]]));
                let alpha = half_to_f32(u16::from_le_bytes([source[6], source[7]]));
                target[0] = (to_encoded(red.clamp(0.0, 1.0)) * 255.0).round() as u8;
                target[1] = (to_encoded(green.clamp(0.0, 1.0)) * 255.0).round() as u8;
                target[2] = (to_encoded(blue.clamp(0.0, 1.0)) * 255.0).round() as u8;
                target[3] = if opaque {
                    u8::MAX
                } else {
                    (alpha.clamp(0.0, 1.0) * 255.0).round() as u8
                };
            }
        }
        _ => {
            let length = out.len().min(raw.len());
            out[..length].copy_from_slice(&raw[..length]);
            if opaque {
                for pixel in out.chunks_exact_mut(RGBA_BYTES_PER_PIXEL) {
                    pixel[3] = u8::MAX;
                }
            }
        }
    }
    out
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = u32::from((bits >> 15) & 1) << 31;
    let exponent = u32::from((bits >> 10) & 0x1F);
    let mantissa = u32::from(bits & 0x3FF);
    if exponent == 0 {
        if mantissa == 0 {
            return f32::from_bits(sign);
        }
        let value = (mantissa as f32) * 2.0f32.powi(-24);
        return if sign != 0 { -value } else { value };
    }
    if exponent == 0x1F {
        return f32::from_bits(sign | (0xFF << 23) | (mantissa << 13));
    }
    f32::from_bits(sign | ((exponent + 112) << 23) | (mantissa << 13))
}
