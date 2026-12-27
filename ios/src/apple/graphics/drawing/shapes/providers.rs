//! Reference-counted CGDataProvider objects, CGImageCreate, and CGImageMaskCreate.
//!
//! Used by `drawing/mod.rs` (for CoreFoundation retain/release hooks and `CGImageGetDataProvider`),
//! `shapes/mod.rs` registration, and `shapes_tests`. Uses `apple::core_data::data`,
//! `apple::shared::counted`, `apple::shared::object`, and `drawing`'s image/mask constructors.
//!
//! Main parts, in order: `Provider` and `Held` types, public retain/release helpers,
//! drawing-internal `picture_provider()`, `register()`, and provider/image C entry points.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use crate::apple::core_data::data;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Id, Sel};
use crate::loader::symbols::Registry;

use super::super::{
    classes, complain, make_image, make_mask, space_of, state, to_byte, wrap, Bitmap, MaskFormat, Space, ALPHA_NONE,
    MOST_PIXEL_BYTES,
};

/// Bytes owned by the game or this layer, reference-counted across CG and ARC APIs.
///
/// Game-owned bytes invoke `release(info, data, size)` when the last reference goes.
/// Providers count with other CG objects (`shared::counted`) so `CFRetain`/`CFRelease`,
/// retain/release messages, ARC calls, and autorelease pools all share one count.
///
/// `CGImageCreate` copies the bytes so pictures do not hold a reference to the provider.
struct Provider {
    info: usize,
    data: usize,
    size: usize,
    release: usize,
    release_info: Option<extern "C" fn(usize)>,
    held: RwLock<Option<Held>>,
    /// The last reference went: the game's bytes may be gone too.
    released: AtomicBool,
}

/// What a provider holds itself.
enum Held {
    /// A CFData's bytes (CGDataProviderCreateWithCFData).
    Bytes(Vec<u8>),
    /// A picture's pixels (CGImageGetDataProvider).
    Picture(Arc<Bitmap>),
}

impl Provider {
    /// Runs `work` on the provider's bytes (none once its last reference went).
    fn with_bytes<Output>(&self, work: impl FnOnce(&[u8]) -> Output) -> Output {
        let held = self.held.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        match held.as_ref() {
            Some(Held::Bytes(bytes)) => work(bytes),
            Some(Held::Picture(bitmap)) => work(&bitmap.data),
            None if self.data != 0 && !self.released.load(Ordering::Acquire) => {
                work(unsafe { std::slice::from_raw_parts(self.data as *const u8, self.size) })
            }
            None => work(&[]),
        }
    }
}

/// Returns a copy of `provider`'s bytes, or `None` when `provider` is not a valid `CGDataProvider`.
pub fn provider_bytes(provider: Id) -> Option<Vec<u8>> {
    provider_state(provider).map(|entry| entry.with_bytes(|bytes| bytes.to_vec()))
}

/// +1 on a data provider; false for anything else.
pub fn retain_provider(provider: Id) -> bool {
    if provider_state(provider).is_none() {
        return false;
    }
    counted::retain(provider);
    true
}

/// -1 on a data provider, running the release callback at zero; false for
/// anything else.
pub fn release_provider(provider: Id) -> bool {
    if provider_state(provider).is_none() {
        return false;
    }
    counted::release(provider);
    true
}

/// A provider of a picture's pixels, sharing them (CGImageGetDataProvider).
pub(in crate::apple::graphics::drawing) fn picture_provider(bitmap: Arc<Bitmap>) -> Id {
    make_provider(holding(Held::Picture(bitmap)))
}

/// Creates a reference-counted `CGDataProvider` owning `bytes` with an optional `releaseInfo` hook.
pub(in crate::apple::graphics::drawing) fn make_bytes_provider(
    bytes: Vec<u8>,
    info: usize,
    release_info: Option<extern "C" fn(usize)>,
) -> Id {
    make_provider(Provider {
        info,
        data: 0,
        size: bytes.len(),
        release: 0,
        release_info,
        held: RwLock::new(Some(Held::Bytes(bytes))),
        released: Default::default(),
    })
}

/// Registers `CGDataProvider` methods and provider/image creation C functions.
pub(super) fn register(registry: &mut Registry) {
    methods(
        classes().provider,
        &[
            ("retain", provider_retain_method as usize),
            ("release", provider_release_method as usize),
            ("retainCount", provider_retain_count_method as usize),
        ],
    );
    for (name, function) in [
        ("CGDataProviderCreateWithData", data_provider_create_with_data as usize),
        ("CGDataProviderRetain", data_provider_retain as usize),
        ("CGDataProviderRelease", data_provider_release as usize),
        (
            "CGDataProviderCreateWithCFData",
            data_provider_create_with_cf_data as usize,
        ),
        ("CGDataProviderCopyData", data_provider_copy_data as usize),
        ("CGImageCreate", image_create as usize),
        ("CGImageMaskCreate", image_mask_create as usize),
    ] {
        registry.function(name, function);
    }
}

pub(super) extern "C" fn data_provider_create_with_data(
    info: usize,
    data: *const u8,
    size: usize,
    release: usize,
) -> Id {
    make_provider(Provider {
        info,
        data: data as usize,
        size,
        release,
        release_info: None,
        held: RwLock::new(None),
        released: Default::default(),
    })
}

pub(super) extern "C" fn data_provider_retain(provider: Id) -> Id {
    counted::retain(provider);
    provider
}

pub(super) extern "C" fn data_provider_release(provider: Id) {
    counted::release(provider);
}

/// A picture from a provider's bytes (copied: the picture never changes).
#[allow(clippy::too_many_arguments)]
pub(in crate::apple::graphics::drawing) extern "C" fn image_create(
    width: usize,
    height: usize,
    bits_per_component: usize,
    bits_per_pixel: usize,
    bytes_per_row: usize,
    space: Id,
    info: u32,
    provider: Id,
    _decode: *const f64,
    _interpolate: bool,
    _intent: i32,
) -> Id {
    let Some(entry) = provider_state(provider) else {
        complain("CGImageCreate", "data provider", provider);
        return 0;
    };
    let bitmap = Bitmap {
        width,
        height,
        bits_per_pixel,
        bytes_per_row,
        info,
        space: space_of(space),
        data: Vec::new(),
    };
    entry.with_bytes(|bytes| {
        let needed = bytes_per_row
            .checked_mul(height)
            .filter(|&byte_count| byte_count <= bytes.len() && byte_count <= MOST_PIXEL_BYTES);
        let (Some(needed), true, Some(_)) = (needed, bits_per_component == 8, bitmap.layout()) else {
            crate::log!(
                "CGImageCreate: {width}x{height}, {bits_per_component} bits/component, {bits_per_pixel} bits/pixel, {bytes_per_row} bytes/row, info {info:#x} from {} bytes: not supported",
                bytes.len()
            );
            return 0;
        };
        make_image(Bitmap {
            data: bytes[..needed].to_vec(),
            ..bitmap
        })
    })
}

/// CGImageMaskCreate: samples of 1, 2, 4 or 8 bits (rows from the top, the
/// first pixel in a byte's top bits), through the decode range [Dmin Dmax]
/// (default [0 1]); drawn from 8-bit samples, where 1 hides and 0 paints.
#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn image_mask_create(
    width: usize,
    height: usize,
    bits_per_component: usize,
    bits_per_pixel: usize,
    bytes_per_row: usize,
    provider: Id,
    decode: *const f64,
    _interpolate: bool,
) -> Id {
    let Some(entry) = provider_state(provider) else {
        complain("CGImageMaskCreate", "data provider", provider);
        return 0;
    };
    let (low, high) = if decode.is_null() {
        (0.0, 1.0)
    } else {
        unsafe { (*decode, *decode.add(1)) }
    };
    let bits = bits_per_component;
    let usable = matches!(bits, 1 | 2 | 4 | 8) && bits_per_pixel == bits && width > 0 && height > 0;
    let least = width.saturating_mul(bits).div_ceil(8);
    let pixels = width
        .checked_mul(height)
        .filter(|&pixel_count| pixel_count <= MOST_PIXEL_BYTES);
    let needed = bytes_per_row
        .checked_mul(height)
        .filter(|&byte_count| usable && pixels.is_some() && bytes_per_row >= least && byte_count <= MOST_PIXEL_BYTES);
    let samples = entry.with_bytes(|bytes| {
        let Some(_) = needed.filter(|&byte_count| byte_count <= bytes.len()) else {
            crate::log!(
                "CGImageMaskCreate: {width}x{height}, {bits} bits/component, {bits_per_pixel} bits/pixel, {bytes_per_row} bytes/row from {} bytes: not supported",
                bytes.len()
            );
            return None;
        };
        let most = ((1u32 << bits) - 1) as f64;
        let mut data = Vec::with_capacity(width * height);
        for row in 0..height {
            for x in 0..width {
                let bit = x * bits;
                let byte = bytes[row * bytes_per_row + bit / 8];
                let sample = (byte >> (8 - bits - bit % 8)) & ((1u16 << bits) - 1) as u8;
                let value = low + sample as f64 / most * (high - low);
                data.push(to_byte(value as f32));
            }
        }
        Some(Bitmap {
            width,
            height,
            bits_per_pixel: 8,
            bytes_per_row: width,
            info: ALPHA_NONE,
            space: Space::Gray,
            data,
        })
    });
    let Some(samples) = samples else { return 0 };
    // The mask keeps the game's own format, decode array and provider (its
    // getters and CGImageGetDataProvider give them back); the decoded
    // samples are only for drawing.
    let decode = (!decode.is_null()).then_some([low, high]);
    make_mask(
        samples,
        MaskFormat {
            bits_per_component,
            bits_per_pixel,
            bytes_per_row,
            decode,
        },
        provider,
    )
}

fn provider_state(provider: Id) -> Option<&'static Provider> {
    state::<Provider>(provider, classes().provider)
}

/// The clean-up counted runs at the last reference.
fn free_provider(provider: Id) {
    let Some(entry) = provider_state(provider) else { return };
    entry.released.store(true, Ordering::Release);
    *entry.held.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    if entry.release != 0 {
        let release: extern "C" fn(usize, usize, usize) = unsafe { std::mem::transmute(entry.release) };
        release(entry.info, entry.data, entry.size);
    } else if let Some(release_info) = entry.release_info {
        release_info(entry.info);
    }
}

fn make_provider(provider: Provider) -> Id {
    let provider = wrap(classes().provider, provider);
    counted::track(provider, free_provider);
    provider
}

fn holding(held: Held) -> Provider {
    Provider {
        info: 0,
        data: 0,
        size: 0,
        release: 0,
        release_info: None,
        held: RwLock::new(Some(held)),
        released: Default::default(),
    }
}

/// A copy of the CFData's bytes: Apple's provider keeps the CFData itself,
/// which only differs if the game changes a mutable one afterwards.
extern "C" fn data_provider_create_with_cf_data(bytes: Id) -> Id {
    if !data::is_data(bytes) {
        complain("CGDataProviderCreateWithCFData", "data", bytes);
        return 0;
    }
    make_provider(holding(Held::Bytes(data::bytes(bytes))))
}

/// A new CFData of the provider's bytes (+1: its bytes go at the game's CFRelease).
extern "C" fn data_provider_copy_data(provider: Id) -> Id {
    match provider_state(provider) {
        Some(entry) => entry.with_bytes(data::make),
        None => {
            complain("CGDataProviderCopyData", "data provider", provider);
            0
        }
    }
}

extern "C" fn provider_retain_method(this: Id, _: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn provider_release_method(this: Id, _: Sel) {
    counted::root_release(this)
}

extern "C" fn provider_retain_count_method(this: Id, _: Sel) -> usize {
    counted::count(this).unwrap_or(0)
}
