//! Core Graphics Objective-C object wrappers and `CGImage` C functions.
//!
//! Used by `super` (`apple::graphics::drawing`), `compose`, `shapes`, `text`, `render`,
//! and `crate::apple::screens::views` to create, inspect, mask, retain, and release `CGImage` objects
//! and to wrap Rust state inside Objective-C `CG*` instances.
//!
//! Uses `super::color_space`, `super::pixel_format`, `super::shapes`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `CLASSES` storage and `Classes`/`ImageState`/`MaskFormat` types,
//! public `make_image`, shared wrapper and registration helpers, `CGImage*` C entry points,
//! and private mask-sampling helpers.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use super::color_space::space_object;
use super::pixel_format::{layout, premultiply, scaled, Bitmap, Layout, Space, ALPHA_MASK, PREMULTIPLIED_LAST};
use super::shapes;
use crate::apple::graphics::image_files;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

static CLASSES: OnceLock<Classes> = OnceLock::new();

pub(super) struct Classes {
    pub(super) image: Class,
    pub(super) context: Class,
    pub(super) space: Class,
    pub(super) gradient: Class,
    pub(super) path: Class,
    pub(super) provider: Class,
}

/// A `CGImage`'s backing state: immutable pixels released to `None` when refcount hits zero.
pub(super) struct ImageState {
    pub(super) bitmap: RwLock<Option<Arc<Bitmap>>>,
    /// Original mask format reported by getters when created via `CGImageMaskCreate`.
    pub(super) mask: Option<MaskFormat>,
    /// Data provider returned by `CGImageGetDataProvider`, released alongside the image.
    pub(super) provider: OnceLock<Id>,
    /// Lazily expanded RGBX pixels for indexed images so drawing uses the fast path.
    pub(super) colours: Mutex<Option<Arc<Bitmap>>>,
    /// The type identifier of the file the pixels came from, for `CGImageGetUTType`.
    source_type: OnceLock<Id>,
    /// Explicit `CGColorSpace` object (e.g. `kCGColorSpaceSRGB`), or unset to derive from `bitmap.space`.
    color_space: OnceLock<Id>,
    /// Gives back memory the image took over, when its last reference goes.
    release: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Whether no pixel shows, once that was asked; the pixels never change.
    see_through: OnceLock<bool>,
}

/// Format metadata stored for an image mask created by `CGImageMaskCreate`.
pub(super) struct MaskFormat {
    pub(super) bits_per_component: usize,
    pub(super) bits_per_pixel: usize,
    pub(super) bytes_per_row: usize,
    pub(super) decode: Option<[f64; 2]>,
}

/// Creates a new `CGImage` with one reference owned by the caller.
pub fn make_image(bitmap: Bitmap) -> Id {
    make_image_shared(Arc::new(bitmap))
}

/// Creates a new `CGImage` sharing an existing immutable `Arc<Bitmap>` pixel buffer.
pub fn make_image_shared(bitmap: Arc<Bitmap>) -> Id {
    make_picture(ImageState {
        bitmap: RwLock::new(Some(bitmap)),
        mask: None,
        provider: OnceLock::new(),
        colours: Mutex::new(None),
        source_type: OnceLock::new(),
        color_space: OnceLock::new(),
        release: Mutex::new(None),
        see_through: OnceLock::new(),
    })
}

/// Creates a new `CGImage` carrying an explicit `CGColorSpace` object when `space != 0`.
pub(super) fn make_image_in_space(bitmap: Bitmap, space: Id) -> Id {
    let picture = make_image(bitmap);
    if space != 0 {
        if let Some(image_state) = state::<ImageState>(picture, classes().image) {
            let _ = image_state.color_space.set(space);
        }
    }
    picture
}

/// Records that `picture` was decoded from a file starting with `bytes`.
pub fn set_image_type(picture: Id, bytes: &[u8]) {
    let Some(identifier) = image_files::type_of_bytes(bytes) else {
        return;
    };
    if let Some(image_state) = state::<ImageState>(picture, classes().image) {
        image_state.source_type.get_or_init(|| identifier);
        let is_png = bytes.len() >= 4 && &bytes[1..4] == b"PNG";
        let is_rgb = image(picture).is_some_and(|bitmap| bitmap.space == Space::Rgb);
        if is_png && is_rgb {
            let _ = image_state
                .color_space
                .set(super::named_colors::named_space("kCGColorSpaceSRGB"));
        }
    }
}

/// Runs `release` once, when `picture`'s last reference goes.
pub fn set_image_release(picture: Id, release: Box<dyn FnOnce() + Send>) {
    if let Some(image_state) = state::<ImageState>(picture, classes().image) {
        *image_state
            .release
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(release);
    }
}

/// Defines the Core Graphics ObjC wrapper classes and wires reference-counting methods.
pub(super) fn register_classes() -> Class {
    let image_class = define_class("CGImage", "NSObject", 16);
    let context = define_class("CGContext", "NSObject", 16);
    let space = define_class("CGColorSpace", "NSObject", 16);
    let gradient = define_class("CGGradient", "NSObject", 16);
    let path = define_class("CGPath", "NSObject", 16);
    let provider = define_class("CGDataProvider", "NSObject", 16);
    let _ = CLASSES.set(Classes {
        image: image_class,
        context,
        space,
        gradient,
        path,
        provider,
    });
    extern "C" fn retain_method(this: Id, _: Sel) -> Id {
        counted::root_retain(this)
    }
    extern "C" fn release_method(this: Id, _: Sel) {
        counted::root_release(this)
    }
    extern "C" fn autorelease_method(this: Id, _: Sel) -> Id {
        counted::autorelease(this)
    }
    extern "C" fn retain_count_method(this: Id, _: Sel) -> usize {
        counted::count(this).unwrap_or(1)
    }
    let ui_image = runtime::class_named("UIImage");
    counted::count_class(provider);
    for class in [image_class, context, ui_image] {
        counted::count_class(class);
        methods(
            class,
            &[
                ("retain", retain_method as usize),
                ("release", release_method as usize),
                ("autorelease", autorelease_method as usize),
                ("retainCount", retain_count_method as usize),
            ],
        );
    }
    ui_image
}

/// Registers `CGImage*` and CoreGraphics retain/release C functions in the symbol registry.
pub(super) fn register_functions(registry: &mut Registry) {
    registry.function("CGImageGetWidth", image_get_width as usize);
    registry.function("CGImageGetHeight", image_get_height as usize);
    registry.function("CGImageGetBitsPerComponent", image_get_bits_per_component as usize);
    registry.function("CGImageGetBitsPerPixel", image_get_bits_per_pixel as usize);
    registry.function("CGImageGetBytesPerRow", image_get_bytes_per_row as usize);
    registry.function("CGImageGetBitmapInfo", image_get_bitmap_info as usize);
    registry.function("CGImageGetAlphaInfo", image_get_alpha_info as usize);
    registry.function("CGImageGetColorSpace", image_get_color_space as usize);
    registry.function("CGImageGetDataProvider", image_get_data_provider as usize);
    registry.function("CGImageIsMask", image_is_mask as usize);
    registry.function("CGImageGetDecode", image_get_decode as usize);
    registry.function("CGImageCreateWithMask", image_create_with_mask as usize);
    registry.function("CGImageGetUTType", image_get_type as usize);
    registry.function("CGImageRetain", cf_style_retain as usize);
    registry.function("CGImageRelease", cf_style_release as usize);
    registry.function("CGContextRetain", cf_style_retain as usize);
    registry.function("CGContextRelease", cf_style_release as usize);
}

pub(super) fn classes() -> &'static Classes {
    CLASSES.get().expect("graphics classes")
}

/// Returns the Rust state attached to a Core Graphics object, or `None` on class mismatch.
pub(super) fn state<StateType>(object: Id, class: Class) -> Option<&'static StateType> {
    if !has_class(object, class) {
        return None;
    }
    unsafe { (*((object + 8) as *const *const StateType)).as_ref() }
}

pub(super) fn wrap<StateType>(class: Class, value: StateType) -> Id {
    let object = runtime::alloc_instance(class);
    unsafe { *((object + 8) as *mut *mut StateType) = Box::into_raw(Box::new(value)) };
    object
}

/// Creates a new image mask with one reference, retaining `provider` for the mask's lifetime.
pub(super) fn make_mask(samples: Bitmap, format: MaskFormat, provider: Id) -> Id {
    counted::retain(provider);
    make_picture(ImageState {
        bitmap: RwLock::new(Some(Arc::new(samples))),
        mask: Some(format),
        provider: OnceLock::from(provider),
        colours: Mutex::new(None),
        source_type: OnceLock::new(),
        color_space: OnceLock::new(),
        release: Mutex::new(None),
        see_through: OnceLock::new(),
    })
}

/// Whether the pixels came from a picture file, not from a game's own drawing or memory.
pub fn is_from_file(object: Id) -> bool {
    state::<ImageState>(object, classes().image).is_some_and(|image| image.source_type.get().is_some())
}

/// Whether `picture`, a `CGImage`, is see-through all over. Its pixels are looked at the first time only.
pub fn shows_nothing(picture: Id) -> bool {
    let Some(image_state) = state::<ImageState>(picture, classes().image) else {
        return false;
    };
    *image_state
        .see_through
        .get_or_init(|| image(picture).is_some_and(|bitmap| bitmap.shows_nothing()))
}

/// Tells what `shows_nothing` answers for a new `picture`, where its maker knows without another look.
pub fn set_shows_nothing(picture: Id, see_through: bool) {
    if let Some(image_state) = state::<ImageState>(picture, classes().image) {
        let _ = image_state.see_through.set(see_through);
    }
}

/// Returns the picture's backing pixels kept alive by an `Arc`, or `None` if released.
pub fn image_bitmap(object: Id) -> Option<Arc<Bitmap>> {
    image(object)
}

/// Returns the picture's backing pixels kept alive by an `Arc`, or `None` if released.
pub(super) fn image(object: Id) -> Option<Arc<Bitmap>> {
    state::<ImageState>(object, classes().image)?
        .bitmap
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Returns pixels ready for drawing, lazily expanding indexed palettes once.
pub(super) fn drawable(object: Id) -> Option<Arc<Bitmap>> {
    let bitmap = image(object)?;
    if !matches!(bitmap.space, Space::Indexed(_)) {
        return Some(bitmap);
    }
    let image_state = state::<ImageState>(object, classes().image)?;
    let mut colours = image_state
        .colours
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(
        colours
            .get_or_insert_with(|| Arc::new(bitmap.unindexed().expect("indexed")))
            .clone(),
    )
}

pub(super) fn is_mask(object: Id) -> bool {
    mask_format(object).is_some()
}

/// Renders an image mask tinted with straight RGBA `fill` into a premultiplied RGBA bitmap.
pub(super) fn mask_in_color(mask: &Bitmap, fill: [f64; 4]) -> Option<Bitmap> {
    let through = mask.layout()?;
    let color = premultiply(fill);
    let out = layout(Space::Rgb, 8, 32, PREMULTIPLIED_LAST)?;
    let mut data = vec![0u8; mask.width * mask.height * 4];
    for row in 0..mask.height {
        for x in 0..mask.width {
            let (across, down) = (
                (x as f64 + 0.5) / mask.width as f64,
                (row as f64 + 0.5) / mask.height as f64,
            );
            let at = (row * mask.width + x) * 4;
            out.write(
                &mut data[at..at + 4],
                scaled(color, mask_alpha(mask, &through, true, across, down)),
            );
        }
    }
    Some(Bitmap {
        width: mask.width,
        height: mask.height,
        bits_per_pixel: 32,
        bytes_per_row: mask.width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

/// Logs the first 30 calls that receive an invalid Core Graphics handle.
pub(super) fn complain(function: &str, what: &str, object: Id) {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    if COUNT.fetch_add(1, Ordering::Relaxed) < 30 {
        crate::log!("{function}: invalid {what} {object:#x}");
    }
}

/// Returns the image's data provider (caller does not own a reference, matching Apple).
pub(super) extern "C" fn image_get_data_provider(object: Id) -> Id {
    let Some(image_state) = state::<ImageState>(object, classes().image) else {
        complain("CGImageGetDataProvider", "image", object);
        return 0;
    };
    if let Some(&provider) = image_state.provider.get() {
        return provider;
    }
    let Some(bitmap) = image(object) else { return 0 };
    *image_state.provider.get_or_init(|| shapes::picture_provider(bitmap))
}

/// The type of the file an image was read from, or null for one made in memory.
extern "C" fn image_get_type(object: Id) -> Id {
    state::<ImageState>(object, classes().image)
        .and_then(|image_state| image_state.source_type.get().copied())
        .unwrap_or(0)
}

pub(super) extern "C" fn image_is_mask(object: Id) -> bool {
    is_mask(object)
}

/// Returns a mask's two-element decode array, or null for non-mask images.
pub(super) extern "C" fn image_get_decode(object: Id) -> *const f64 {
    mask_format(object)
        .and_then(|format| format.decode.as_ref())
        .map_or(std::ptr::null(), |decode| decode.as_ptr())
}

/// Applies `mask` (an image mask or alpha-free DeviceGray image) to `picture`, returning RGBA.
pub(super) extern "C" fn image_create_with_mask(picture: Id, mask: Id) -> Id {
    let (Some(source), Some(cover)) = (image(picture), image(mask)) else {
        complain(
            "CGImageCreateWithMask",
            "image",
            if image(picture).is_none() { picture } else { mask },
        );
        return 0;
    };
    let image_mask = is_mask(mask);
    let (Some(from), Some(through)) = (source.layout(), cover.layout()) else {
        return 0;
    };
    let gray_picture = cover.space == Space::Gray && !through.has_alpha();
    if is_mask(picture) || !(image_mask || gray_picture) || cover.width == 0 || cover.height == 0 {
        crate::log!("CGImageCreateWithMask: this image and mask can't be combined");
        return 0;
    }
    let out = layout(Space::Rgb, 8, 32, PREMULTIPLIED_LAST).expect("RGBA layout");
    let (width, height) = (source.width, source.height);
    let mut data = vec![0u8; width * height * 4];
    for row in 0..height {
        for x in 0..width {
            let (across, down) = ((x as f64 + 0.5) / width as f64, (row as f64 + 0.5) / height as f64);
            let alpha = mask_alpha(&cover, &through, image_mask, across, down);
            let at = (row * width + x) * 4;
            out.write(&mut data[at..at + 4], scaled(source.pixel(&from, x, row), alpha));
        }
    }
    make_image(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

pub(super) extern "C" fn image_get_width(object: Id) -> usize {
    image(object).map_or(0, |bitmap| bitmap.width)
}

pub(super) extern "C" fn image_get_height(object: Id) -> usize {
    image(object).map_or(0, |bitmap| bitmap.height)
}

pub(super) extern "C" fn image_get_bits_per_component(object: Id) -> usize {
    match mask_format(object) {
        Some(format) => format.bits_per_component,
        None => image(object).map_or(0, |_| 8),
    }
}

pub(super) extern "C" fn image_get_bits_per_pixel(object: Id) -> usize {
    match mask_format(object) {
        Some(format) => format.bits_per_pixel,
        None => image(object).map_or(0, |bitmap| bitmap.bits_per_pixel),
    }
}

pub(super) extern "C" fn image_get_bytes_per_row(object: Id) -> usize {
    match mask_format(object) {
        Some(format) => format.bytes_per_row,
        None => image(object).map_or(0, |bitmap| bitmap.bytes_per_row),
    }
}

pub(super) extern "C" fn image_get_bitmap_info(object: Id) -> u32 {
    image(object).map_or(0, |bitmap| bitmap.info)
}

pub(super) extern "C" fn image_get_alpha_info(object: Id) -> u32 {
    image(object).map_or(0, |bitmap| bitmap.info & ALPHA_MASK)
}

/// Returns a picture's `CGColorSpace`, or null for an image mask (matching Apple).
pub(super) extern "C" fn image_get_color_space(object: Id) -> Id {
    if is_mask(object) {
        return 0;
    }
    if let Some(&space) = state::<ImageState>(object, classes().image).and_then(|image| image.color_space.get()) {
        return space;
    }
    image(object).map_or(0, |bitmap| space_object(bitmap.space))
}

pub(super) extern "C" fn cf_style_retain(object: Id) -> Id {
    counted::retain(object)
}

pub(super) extern "C" fn cf_style_release(object: Id) {
    counted::release(object)
}

pub(super) extern "C" fn nothing(_object: Id) {}

fn has_class(object: Id, class: Class) -> bool {
    object != 0 && unsafe { *(object as *const Class) } == class
}

fn make_picture(picture: ImageState) -> Id {
    let object = wrap(classes().image, picture);
    counted::track(object, free_image);
    object
}

fn mask_format(object: Id) -> Option<&'static MaskFormat> {
    state::<ImageState>(object, classes().image)?.mask.as_ref()
}

fn free_image(object: Id) {
    if let Some(image_state) = state::<ImageState>(object, classes().image) {
        *image_state
            .bitmap
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        *image_state
            .colours
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        if let Some(&provider) = image_state.provider.get() {
            counted::release(provider);
        }
        let release = image_state
            .release
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        // Outside the lock: this may run the game's own callback.
        if let Some(release) = release {
            release();
        }
    }
    super::image_extras::clear_image_options(object);
}

/// Samples a mask at `(across, down)` in `0..1`, returning opacity `0..1` (`1 - sample` for masks).
fn mask_alpha(mask: &Bitmap, layout: &Layout, image_mask: bool, across: f64, down: f64) -> f32 {
    let x = ((across * mask.width as f64) as usize).min(mask.width - 1);
    let y = ((down * mask.height as f64) as usize).min(mask.height - 1);
    let at = y * mask.bytes_per_row + x * layout.bytes;
    let color = layout.read_straight(&mask.data[at..at + layout.bytes]);
    let sample = 0.299 * color[0] + 0.587 * color[1] + 0.114 * color[2];
    if image_mask {
        1.0 - sample
    } else {
        sample
    }
}
