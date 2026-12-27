//! `CGRenderingBufferProvider` and the adaptive bitmap context that draws into one.
//!
//! Used by `drawing::register`. Uses `context_calls` to make the context, `image_extras` for its
//! release callback, the Blocks runtime for the program's blocks and `counted` for lifetimes.
//!
//! Main parts, in order: `Provider` and its C functions, then the adaptive context: its parameter
//! structures, making it and ending it.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::color_space::space_create_rgb;
use super::context_calls::bitmap_context_create;
use super::image_extras::bitmap_context_create_with_data;
use crate::apple::core_data::data;
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

/// Where the bytes of a provider come from.
#[derive(Clone, Copy)]
enum Source {
    /// The program's blocks: `lock`, `unlock` and `release`, 0 where it gave none.
    Blocks { info: usize, blocks: [usize; 3] },
    /// A retained `CFMutableData`.
    Data(Id),
}

#[derive(Clone, Copy)]
struct Provider {
    size: usize,
    source: Source,
}

static PROVIDERS: Mutex<Option<HashMap<Id, Provider>>> = Mutex::new(None);

fn provider(object: Id) -> Option<Provider> {
    let table = PROVIDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.as_ref()?.get(&object).copied()
}

fn class() -> (Class, usize) {
    static CLASS: OnceLock<(Class, usize)> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let class = define_class("CGRenderingBufferProvider", "NSObject", 8);
        (class, type_ids::bind_counted_class(class))
    })
}

fn make_provider(provider: Provider) -> Id {
    let object = runtime::alloc_instance(class().0);
    PROVIDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, provider);
    counted::track(object, drop_provider);
    object
}

/// Runs the release block and gives up what the provider held.
fn drop_provider(object: Id) {
    let removed = {
        let mut table = PROVIDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.as_mut().and_then(|map| map.remove(&object))
    };
    match removed.map(|provider| provider.source) {
        Some(Source::Data(bytes)) => counted::release(bytes),
        Some(Source::Blocks { info, blocks }) => {
            let release = blocks[2];
            if release != 0 {
                let invoke: extern "C" fn(usize, usize) = unsafe { invoke_of(release) };
                invoke(release, info);
            }
            for block in blocks {
                block_release(block as *mut BlockHeader);
            }
        }
        None => {}
    }
}

/// The function a block runs, seen as `Function`.
///
/// # Safety
/// `block` must be a live block and `Function` a C function type that matches it.
unsafe fn invoke_of<Function: Copy>(block: usize) -> Function {
    let header = block as *const BlockHeader;
    std::mem::transmute_copy(&(*header).invoke)
}

extern "C" fn provider_create(info: usize, size: usize, lock: usize, unlock: usize, release: usize) -> Id {
    if size == 0 {
        return 0;
    }
    let blocks = [lock, unlock, release].map(|block| block_copy(block as *mut BlockHeader) as usize);
    make_provider(Provider {
        size,
        source: Source::Blocks { info, blocks },
    })
}

extern "C" fn provider_create_with_data(bytes: Id) -> Id {
    if bytes == 0 || !data::is_data(bytes) {
        return 0;
    }
    counted::retain(bytes);
    make_provider(Provider {
        size: runtime::send(bytes, "length", &[]),
        source: Source::Data(bytes),
    })
}

extern "C" fn provider_get_size(object: Id) -> usize {
    provider(object).map_or(0, |provider| provider.size)
}

extern "C" fn provider_get_type_id() -> usize {
    class().1
}

/// `CGRenderingBufferLockBytePtr`: where the bytes can be written.
extern "C" fn lock_byte_pointer(object: Id) -> usize {
    match provider(object).map(|provider| provider.source) {
        Some(Source::Data(bytes)) => runtime::send(bytes, "mutableBytes", &[]),
        Some(Source::Blocks { info, blocks }) if blocks[0] != 0 => {
            let invoke: extern "C" fn(usize, usize) -> usize = unsafe { invoke_of(blocks[0]) };
            invoke(blocks[0], info)
        }
        _ => 0,
    }
}

fn unlock(object: Id, pointer: usize) {
    if let Some(Source::Blocks { info, blocks }) = provider(object).map(|provider| provider.source) {
        if blocks[1] != 0 {
            let invoke: extern "C" fn(usize, usize, usize) = unsafe { invoke_of(blocks[1]) };
            invoke(blocks[1], info, pointer);
        }
    }
}

/// The pointers handed out and not yet given back, for the unlock block.
static LOCKED: Mutex<Option<HashMap<Id, usize>>> = Mutex::new(None);

fn locked_pointers() -> std::sync::MutexGuard<'static, Option<HashMap<Id, usize>>> {
    LOCKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

extern "C" fn lock_bytes(object: Id) -> usize {
    let pointer = lock_byte_pointer(object);
    if pointer != 0 {
        locked_pointers()
            .get_or_insert_with(HashMap::new)
            .insert(object, pointer);
    }
    pointer
}

extern "C" fn unlock_bytes(object: Id) {
    let pointer = locked_pointers().as_mut().and_then(|map| map.remove(&object));
    if let Some(pointer) = pointer {
        unlock(object, pointer);
    }
}

/// `CGContentInfo`: what is known about the content before it is drawn.
#[repr(C)]
#[derive(Clone, Copy)]
struct ContentInfo {
    deepest_image_component: u32,
    content_color_models: u32,
    has_wide_gamut: bool,
    has_transparency: bool,
    largest_content_headroom: f32,
}

/// `CGBitmapParameters`: the bitmap the context will be made with.
#[repr(C)]
#[derive(Clone, Copy)]
struct BitmapParameters {
    width: usize,
    height: usize,
    bytes_per_pixel: usize,
    aligned_bytes_per_row: usize,
    component: u32,
    layout: u32,
    format: u32,
    color_space: Id,
    has_premultiplied_alpha: bool,
    byte_order: u32,
    headroom: f32,
}

/// `kCGComponentInteger8Bit`, `kCGBitmapLayoutBGRA` and `kCGImageByteOrder32Little`.
const EIGHT_BITS: u32 = 1;
const BLUE_FIRST: u32 = 7;
const LITTLE_ENDIAN: u32 = 2 << 12;
/// Rows start on multiples of this.
const ROW_ALIGNMENT: usize = 64;
const PREMULTIPLIED_LAST: u32 = 1;
const PREMULTIPLIED_FIRST: u32 = 2;
const SKIP_LAST: u32 = 5;
const SKIP_FIRST: u32 = 6;

/// The `CGBitmapInfo` of a layout this Core Graphics draws in.
fn bitmap_info(parameters: &BitmapParameters) -> Option<u32> {
    // Layouts by number: 3 RGBA, 4 ARGB, 5 RGBX, 6 XRGB, 7 BGRA, 8 BGRX, 9 ABGR, 10 XBGR.
    let straight = parameters.byte_order;
    match parameters.layout {
        0 => Some(7),
        1 => Some(0),
        2 => Some(PREMULTIPLIED_LAST),
        3 => Some(PREMULTIPLIED_LAST | straight),
        4 => Some(PREMULTIPLIED_FIRST | straight),
        5 => Some(SKIP_LAST | straight),
        6 => Some(SKIP_FIRST | straight),
        // The other order of the same words.
        7 => Some(PREMULTIPLIED_FIRST | LITTLE_ENDIAN),
        8 => Some(SKIP_FIRST | LITTLE_ENDIAN),
        9 => Some(PREMULTIPLIED_LAST | LITTLE_ENDIAN),
        10 => Some(SKIP_LAST | LITTLE_ENDIAN),
        _ => None,
    }
}

/// What an adaptive context gives back when it goes away.
struct Ending {
    provider: Id,
    on_free: usize,
    content: ContentInfo,
    parameters: BitmapParameters,
}

/// The release callback of an adaptive context.
extern "C" fn end_adaptive(info: usize, _data: *mut u8) {
    // SAFETY: the box was leaked for this context, whose callback runs once.
    let ending = unsafe { Box::from_raw(info as *mut Ending) };
    unlock_bytes(ending.provider);
    if ending.on_free != 0 {
        let invoke: extern "C" fn(usize, Id, *const ContentInfo, *const BitmapParameters) =
            unsafe { invoke_of(ending.on_free) };
        invoke(ending.on_free, ending.provider, &ending.content, &ending.parameters);
        block_release(ending.on_free as *mut BlockHeader);
    }
    counted::release(ending.provider);
}

/// `CGBitmapContextCreateAdaptive`: an 8-bit BGRA sRGB bitmap, unless `resolve` asks otherwise.
extern "C" fn create_adaptive(
    width: usize,
    height: usize,
    _auxiliary: Id,
    resolve: usize,
    allocate: usize,
    free: usize,
    error: usize,
) -> Id {
    let content = ContentInfo {
        deepest_image_component: EIGHT_BITS,
        content_color_models: 0,
        has_wide_gamut: false,
        has_transparency: true,
        largest_content_headroom: 1.0,
    };
    let row = width.saturating_mul(4).next_multiple_of(ROW_ALIGNMENT);
    let mut parameters = BitmapParameters {
        width,
        height,
        bytes_per_pixel: 4,
        aligned_bytes_per_row: row,
        component: EIGHT_BITS,
        layout: BLUE_FIRST,
        format: 0,
        color_space: space_create_rgb(),
        has_premultiplied_alpha: true,
        byte_order: LITTLE_ENDIAN,
        headroom: 1.0,
    };
    if resolve != 0 {
        let invoke: extern "C" fn(usize, *const ContentInfo, *mut BitmapParameters) -> bool =
            unsafe { invoke_of(resolve) };
        if !invoke(resolve, &content, &mut parameters) {
            return 0;
        }
    }
    let failed = |reason: &str| {
        crate::log!("CGBitmapContextCreateAdaptive: {reason}");
        if error != 0 {
            let invoke: extern "C" fn(usize, Id, *const ContentInfo, *const BitmapParameters) =
                unsafe { invoke_of(error) };
            invoke(error, 0, &content, &parameters);
        }
        0
    };
    let Some(info) = bitmap_info(&parameters).filter(|_| parameters.component == EIGHT_BITS) else {
        return failed("only 8-bit bitmaps can be drawn");
    };
    let bits = 8;
    let (width, height, row) = (parameters.width, parameters.height, parameters.aligned_bytes_per_row);
    if allocate == 0 {
        let context = bitmap_context_create(
            std::ptr::null_mut(),
            width,
            height,
            bits,
            row,
            parameters.color_space,
            info,
        );
        return if context == 0 {
            failed("the bitmap cannot be made")
        } else {
            context
        };
    }
    let invoke: extern "C" fn(usize, *const ContentInfo, *const BitmapParameters) -> Id =
        unsafe { invoke_of(allocate) };
    let buffer = invoke(allocate, &content, &parameters);
    if buffer == 0 || provider_get_size(buffer) < row.saturating_mul(height) {
        return failed("the buffer is missing or too small");
    }
    counted::retain(buffer);
    let pointer = lock_bytes(buffer);
    if pointer == 0 {
        counted::release(buffer);
        return failed("the buffer gives no bytes");
    }
    let ending = Box::into_raw(Box::new(Ending {
        provider: buffer,
        on_free: block_copy(free as *mut BlockHeader) as usize,
        content,
        parameters,
    }));
    let context = bitmap_context_create_with_data(
        pointer as *mut u8,
        width,
        height,
        bits,
        row,
        parameters.color_space,
        info,
        Some(end_adaptive),
        ending as usize,
    );
    if context == 0 {
        end_adaptive(ending as usize, std::ptr::null_mut());
        return failed("the bitmap cannot be made");
    }
    context
}

extern "C" fn provider_retain(object: Id) -> Id {
    counted::retain(object)
}

extern "C" fn provider_release(object: Id) {
    counted::release(object);
}

pub(super) fn register(registry: &mut Registry) {
    class();
    for (name, function) in [
        ("CGRenderingBufferProviderCreate", provider_create as usize),
        (
            "CGRenderingBufferProviderCreateWithCFData",
            provider_create_with_data as usize,
        ),
        ("CGRenderingBufferProviderGetSize", provider_get_size as usize),
        ("CGRenderingBufferProviderGetTypeID", provider_get_type_id as usize),
        ("CGRenderingBufferProviderRetain", provider_retain as usize),
        ("CGRenderingBufferProviderRelease", provider_release as usize),
        ("CGRenderingBufferLockBytePtr", lock_bytes as usize),
        ("CGRenderingBufferUnlockBytePtr", unlock_bytes as usize),
        ("CGBitmapContextCreateAdaptive", create_adaptive as usize),
    ] {
        registry.function(name, function);
    }
}
