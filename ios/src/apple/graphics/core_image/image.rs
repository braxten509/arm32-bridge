//! The `CIImage` class, and the `UIImage` methods that wrap one.
//!
//! Used by `super::register`; `super::{filter, context}` read and make images. Uses
//! `super::recipe` for what an image is, `super::pixels` for pixel buffers, `drawing`,
//! `core_data` objects and the object runtime.
//!
//! Main parts, in order: public readers and makers, `register`, the makers from pictures,
//! colors, files and buffers, the image operations, and the `UIImage` bridge.

use std::sync::Arc;

use super::color::rgba_of;
use super::filter::apply_named;
use super::kernels::Blend;
use super::pixels::bitmap_of_buffer;
use super::recipe::{covering, is_endless, Recipe};
use super::{adopt, context, copy_is_self, counted_class, make, payload, release_object, retain_object, Payload};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{
    color_rgba, decode, image_bitmap, space_create_rgb, uikit_image_from_cg, Bitmap,
};
use crate::apple::graphics::geometry::{Rect, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The property holding the `CIImage` a `UIImage` was made from.
const UI_IMAGE_SOURCE: &str = "CIImage";

/// The recipe of a `CIImage`; `None` for anything else.
pub(super) fn recipe_of(object: Id) -> Option<Arc<Recipe>> {
    match payload(object)? {
        Payload::Image { recipe, .. } => Some(recipe),
        _ => None,
    }
}

/// An autoreleased `CIImage`.
pub(super) fn new_image(recipe: Arc<Recipe>) -> Id {
    let class = runtime::class_named("CIImage");
    counted::autorelease(make(class, Payload::Image { recipe, source: 0 }))
}

pub(super) fn register() {
    let class = counted_class("CIImage");
    class_methods(
        class,
        &[
            ("imageWithCGImage:", with_picture as usize),
            ("imageWithCGImage:options:", with_picture_options as usize),
            ("imageWithData:", with_data as usize),
            ("imageWithData:options:", with_data_options as usize),
            ("imageWithColor:", with_color as usize),
            ("imageWithContentsOfURL:", with_url as usize),
            ("imageWithContentsOfURL:options:", with_url_options as usize),
            ("imageWithCVPixelBuffer:", with_buffer as usize),
            ("imageWithCVPixelBuffer:options:", with_buffer_options as usize),
            ("imageWithCVImageBuffer:", with_buffer as usize),
            ("imageWithCVImageBuffer:options:", with_buffer_options as usize),
            ("emptyImage", empty as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithCGImage:", init_picture as usize),
            ("initWithCGImage:options:", init_picture_options as usize),
            ("initWithImage:", init_ui_image as usize),
            ("initWithImage:options:", init_ui_image_options as usize),
            ("initWithData:", init_data as usize),
            ("initWithData:options:", init_data_options as usize),
            ("initWithColor:", init_color as usize),
            ("initWithContentsOfURL:", init_url as usize),
            ("initWithContentsOfURL:options:", init_url_options as usize),
            ("initWithCVPixelBuffer:", init_buffer as usize),
            ("initWithCVPixelBuffer:options:", init_buffer_options as usize),
            ("initWithCVImageBuffer:", init_buffer as usize),
            ("initWithCVImageBuffer:options:", init_buffer_options as usize),
            ("extent", extent as usize),
            ("imageByApplyingTransform:", by_transform as usize),
            ("imageByCroppingToRect:", by_cropping as usize),
            ("imageByCompositingOverImage:", by_compositing as usize),
            ("imageByClampingToExtent", by_clamping as usize),
            ("imageByClampingToRect:", by_clamping_to as usize),
            ("imageByApplyingFilter:", by_filter as usize),
            ("imageByApplyingFilter:withInputParameters:", by_filter_with as usize),
            ("imageByApplyingGaussianBlurWithSigma:", by_blur as usize),
            ("imageByApplyingOrientation:", by_orientation as usize),
            ("imageTransformForOrientation:", orientation_transform as usize),
            ("CGImage", source_picture as usize),
            ("pixelBuffer", source_buffer as usize),
            ("colorSpace", color_space as usize),
            ("properties", properties as usize),
            ("copyWithZone:", copy_is_self as usize),
        ],
    );
    let ui_image = runtime::class_named("UIImage");
    class_methods(
        ui_image,
        &[
            ("imageWithCIImage:", ui_with_image as usize),
            ("imageWithCIImage:scale:orientation:", ui_with_image_scaled as usize),
        ],
    );
    methods(
        ui_image,
        &[
            ("initWithCIImage:", ui_init_with_image as usize),
            ("initWithCIImage:scale:orientation:", ui_init_with_image_scaled as usize),
            ("CIImage", ui_source_image as usize),
        ],
    );
}

fn picture_payload(picture: Id) -> Option<Payload> {
    let bitmap = image_bitmap(picture)?;
    Some(Payload::Image {
        recipe: Arc::new(Recipe::Bitmap(bitmap)),
        source: retain_object(picture),
    })
}

fn data_payload(bytes: &[u8]) -> Option<Payload> {
    let (bitmap, _) = decode(bytes)?;
    Some(Payload::Image {
        recipe: Arc::new(Recipe::Bitmap(Arc::new(bitmap))),
        source: 0,
    })
}

fn color_payload(color: Id) -> Option<Payload> {
    let rgba = rgba_of(color).or_else(|| color_rgba(color))?;
    Some(Payload::Image {
        recipe: Arc::new(Recipe::Solid(rgba)),
        source: 0,
    })
}

fn url_payload(url: Id) -> Option<Payload> {
    if url == 0 || !runtime::responds(url, "path") {
        return None;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    data_payload(&std::fs::read(path).ok()?)
}

fn buffer_payload(buffer: Id) -> Option<Payload> {
    let bitmap: Bitmap = bitmap_of_buffer(buffer)?;
    Some(Payload::Image {
        recipe: Arc::new(Recipe::Bitmap(Arc::new(bitmap))),
        source: retain_object(buffer),
    })
}

/// An autoreleased image holding `payload`, or nil.
fn convenience(class: Class, payload: Option<Payload>) -> Id {
    payload.map_or(0, |payload| counted::autorelease(make(class, payload)))
}

/// `init`'s answer: the object filled, or released and nil.
fn initialized(this: Id, payload: Option<Payload>) -> Id {
    match payload {
        Some(payload) => adopt(this, payload),
        None => {
            counted::release(this);
            0
        }
    }
}

extern "C" fn with_picture(class: Class, _: Sel, picture: Id) -> Id {
    convenience(class, picture_payload(picture))
}

extern "C" fn with_picture_options(class: Class, _: Sel, picture: Id, _options: Id) -> Id {
    convenience(class, picture_payload(picture))
}

extern "C" fn with_data(class: Class, _: Sel, bytes: Id) -> Id {
    convenience(class, data_payload(&data::bytes(bytes)))
}

extern "C" fn with_data_options(class: Class, _: Sel, bytes: Id, _options: Id) -> Id {
    convenience(class, data_payload(&data::bytes(bytes)))
}

extern "C" fn with_color(class: Class, _: Sel, color: Id) -> Id {
    convenience(class, color_payload(color))
}

extern "C" fn with_url(class: Class, _: Sel, url: Id) -> Id {
    convenience(class, url_payload(url))
}

extern "C" fn with_url_options(class: Class, _: Sel, url: Id, _options: Id) -> Id {
    convenience(class, url_payload(url))
}

extern "C" fn with_buffer(class: Class, _: Sel, buffer: Id) -> Id {
    convenience(class, buffer_payload(buffer))
}

extern "C" fn with_buffer_options(class: Class, _: Sel, buffer: Id, _options: Id) -> Id {
    convenience(class, buffer_payload(buffer))
}

extern "C" fn empty(class: Class, _: Sel) -> Id {
    convenience(
        class,
        Some(Payload::Image {
            recipe: Arc::new(Recipe::Empty),
            source: 0,
        }),
    )
}

extern "C" fn init_picture(this: Id, _: Sel, picture: Id) -> Id {
    initialized(this, picture_payload(picture))
}

extern "C" fn init_picture_options(this: Id, _: Sel, picture: Id, _options: Id) -> Id {
    initialized(this, picture_payload(picture))
}

/// The picture behind a `UIImage`: its own `CIImage`, else its `CGImage`.
fn ui_image_payload(image: Id) -> Option<Payload> {
    if image == 0 {
        return None;
    }
    if let Some(source) = property_get(image, UI_IMAGE_SOURCE) {
        if let Some(recipe) = recipe_of(source as Id) {
            return Some(Payload::Image { recipe, source: 0 });
        }
    }
    picture_payload(runtime::send(image, "CGImage", &[]))
}

extern "C" fn init_ui_image(this: Id, _: Sel, image: Id) -> Id {
    initialized(this, ui_image_payload(image))
}

extern "C" fn init_ui_image_options(this: Id, _: Sel, image: Id, _options: Id) -> Id {
    initialized(this, ui_image_payload(image))
}

extern "C" fn init_data(this: Id, _: Sel, bytes: Id) -> Id {
    initialized(this, data_payload(&data::bytes(bytes)))
}

extern "C" fn init_data_options(this: Id, _: Sel, bytes: Id, _options: Id) -> Id {
    initialized(this, data_payload(&data::bytes(bytes)))
}

extern "C" fn init_color(this: Id, _: Sel, color: Id) -> Id {
    initialized(this, color_payload(color))
}

extern "C" fn init_url(this: Id, _: Sel, url: Id) -> Id {
    initialized(this, url_payload(url))
}

extern "C" fn init_url_options(this: Id, _: Sel, url: Id, _options: Id) -> Id {
    initialized(this, url_payload(url))
}

extern "C" fn init_buffer(this: Id, _: Sel, buffer: Id) -> Id {
    initialized(this, buffer_payload(buffer))
}

extern "C" fn init_buffer_options(this: Id, _: Sel, buffer: Id, _options: Id) -> Id {
    initialized(this, buffer_payload(buffer))
}

extern "C" fn extent(this: Id, _: Sel) -> Rect {
    recipe_of(this).map_or_else(Rect::default, |recipe| recipe.extent())
}

/// A new image from this one's recipe.
fn derived(this: Id, change: impl FnOnce(Arc<Recipe>) -> Recipe) -> Id {
    recipe_of(this).map_or(0, |recipe| new_image(Arc::new(change(recipe))))
}

extern "C" fn by_transform(this: Id, _: Sel, transform: Transform) -> Id {
    derived(this, |recipe| Recipe::Transformed(recipe, transform))
}

extern "C" fn by_cropping(this: Id, _: Sel, rect: Rect) -> Id {
    derived(this, |recipe| Recipe::Cropped(recipe, rect))
}

extern "C" fn by_compositing(this: Id, _: Sel, under: Id) -> Id {
    match recipe_of(under) {
        Some(back) => derived(this, |front| Recipe::Composite {
            front,
            back,
            blend: Blend::SourceOver,
        }),
        None => this,
    }
}

extern "C" fn by_clamping(this: Id, _: Sel) -> Id {
    derived(this, Recipe::Clamped)
}

extern "C" fn by_clamping_to(this: Id, _: Sel, rect: Rect) -> Id {
    derived(this, |recipe| Recipe::Clamped(Arc::new(Recipe::Cropped(recipe, rect))))
}

extern "C" fn by_filter(this: Id, selector: Sel, name: Id) -> Id {
    by_filter_with(this, selector, name, 0)
}

extern "C" fn by_filter_with(this: Id, _: Sel, name: Id, parameters: Id) -> Id {
    apply_named(&string::get(name), this, parameters)
}

extern "C" fn by_blur(this: Id, _: Sel, sigma: f64) -> Id {
    derived(this, |recipe| Recipe::Gaussian(recipe, sigma.max(0.0)))
}

/// The transform that shows pixels stored with EXIF `orientation` the right way up, moving the
/// result back to the origin.
fn oriented(extent: Rect, orientation: i32) -> Transform {
    if is_endless(extent) {
        return IDENTITY;
    }
    let (width, height) = (extent.size.width, extent.size.height);
    let (x, y) = (extent.origin.x, extent.origin.y);
    // In y-up coordinates: (scale_x, skew_y, skew_x, scale_y, shift_x, shift_y) at the origin.
    let (scale_x, skew_y, skew_x, scale_y, shift_x, shift_y) = match orientation {
        2 => (-1.0, 0.0, 0.0, 1.0, width, 0.0),
        3 => (-1.0, 0.0, 0.0, -1.0, width, height),
        4 => (1.0, 0.0, 0.0, -1.0, 0.0, height),
        5 => (0.0, -1.0, -1.0, 0.0, height, width),
        6 => (0.0, -1.0, 1.0, 0.0, 0.0, width),
        7 => (0.0, 1.0, 1.0, 0.0, 0.0, 0.0),
        8 => (0.0, 1.0, -1.0, 0.0, height, 0.0),
        _ => return IDENTITY,
    };
    Transform {
        a: scale_x,
        b: skew_y,
        c: skew_x,
        d: scale_y,
        tx: shift_x - scale_x * x - skew_x * y,
        ty: shift_y - skew_y * x - scale_y * y,
    }
}

extern "C" fn by_orientation(this: Id, _: Sel, orientation: i32) -> Id {
    derived(this, |recipe| {
        let transform = oriented(recipe.extent(), orientation);
        Recipe::Transformed(recipe, transform)
    })
}

extern "C" fn orientation_transform(this: Id, _: Sel, orientation: i32) -> Transform {
    recipe_of(this).map_or(IDENTITY, |recipe| oriented(recipe.extent(), orientation))
}

fn source_of(this: Id, class_name: &str) -> Id {
    match payload(this) {
        Some(Payload::Image { source, .. }) if source != 0 => {
            if runtime::is_kind_of(source, runtime::class_named(class_name)) {
                source
            } else {
                0
            }
        }
        _ => 0,
    }
}

extern "C" fn source_picture(this: Id, _: Sel) -> Id {
    source_of(this, "CGImage")
}

extern "C" fn source_buffer(this: Id, _: Sel) -> Id {
    source_of(this, "CVPixelBuffer")
}

extern "C" fn color_space(_this: Id, _: Sel) -> Id {
    space_create_rgb()
}

extern "C" fn properties(this: Id, _: Sel) -> Id {
    let Some(recipe) = recipe_of(this) else { return 0 };
    let Recipe::Bitmap(bitmap) = recipe.as_ref() else {
        return collections::dictionary_from(&[]);
    };
    collections::dictionary_from(&[
        (
            string::hand_out("PixelWidth"),
            collections::number_int(bitmap.width as i64),
        ),
        (
            string::hand_out("PixelHeight"),
            collections::number_int(bitmap.height as i64),
        ),
    ])
}

/// A retained `UIImage` of the whole image; nil for an endless or empty one.
fn ui_image_of(image: Id, scale: f64, orientation: i64) -> Id {
    let Some(recipe) = recipe_of(image) else { return 0 };
    let extent = recipe.extent();
    if is_endless(extent) {
        return 0;
    }
    let picture = context::picture_of(&recipe, covering(extent), true);
    if picture == 0 {
        return 0;
    }
    let made = uikit_image_from_cg(picture, scale, orientation);
    release_object(picture);
    if made != 0 {
        property_set_object(made, UI_IMAGE_SOURCE, image);
    }
    made
}

extern "C" fn ui_with_image(_: Class, _: Sel, image: Id) -> Id {
    counted::autorelease(ui_image_of(image, 1.0, 0))
}

extern "C" fn ui_with_image_scaled(_: Class, _: Sel, image: Id, scale: f64, orientation: i64) -> Id {
    counted::autorelease(ui_image_of(image, scale, orientation))
}

extern "C" fn ui_init_with_image(_this: Id, _: Sel, image: Id) -> Id {
    ui_image_of(image, 1.0, 0)
}

extern "C" fn ui_init_with_image_scaled(_this: Id, _: Sel, image: Id, scale: f64, orientation: i64) -> Id {
    ui_image_of(image, scale, orientation)
}

extern "C" fn ui_source_image(this: Id, _: Sel) -> Id {
    property_get(this, UI_IMAGE_SOURCE).unwrap_or(0) as Id
}
