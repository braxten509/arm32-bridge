//! Extended `CIImage` solid-color/bitmap constructors, `CIFilter` registration extras, and activity barcode helpers.
//!
//! Used by `super::raw_and_extras`. Uses `super::{color, image, raw_and_extras, recipe, shapes}`,
//! `core_data::{collections, data, string}`, `graphics::{drawing, geometry}`,
//! `shared::{counted, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register_filter_extensions`, solid-color image factories,
//! bounded bitmap image builder, `CIImage` helper methods, and `CIFilter` / `NSUserActivity` helpers.

use std::collections::HashMap;
use std::sync::Arc;

use super::color::new_color;
use super::image::{new_image, recipe_of};
use super::pixels::{bitmap_of_surface, bitmap_of_surface_plane};
use super::raw_and_extras::CUSTOM_CONSTRUCTORS;
use super::recipe::Recipe;
use super::shapes::new_shape;
use super::{adopt, make, payload, retain_object, Payload};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{decode, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Rect, Size, Transform};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const MAX_BITMAP_PIXELS: usize = 1 << 24;

pub(super) fn register_filter_extensions() {
    let class = runtime::class_named("CIFilter");
    class_methods(
        class,
        &[
            (
                "registerFilterName:constructor:classAttributes:",
                filter_register_custom as usize,
            ),
            ("localizedNameForFilterName:", filter_localized_name as usize),
            ("localizedNameForCategory:", filter_localized_name as usize),
            ("localizedDescriptionForFilterName:", filter_localized_name as usize),
            ("localizedReferenceDocumentationForFilterName:", image_nil as usize),
            ("serializedXMPFromFilters:inputImageExtent:", image_nil as usize),
            (
                "filterArrayFromSerializedXMP:inputImageExtent:error:",
                image_empty_list as usize,
            ),
            ("filterWithImageURL:options:", filter_raw_url as usize),
            ("filterWithImageData:options:", filter_raw_data as usize),
            (
                "filterWithCVPixelBuffer:properties:options:",
                filter_raw_buffer as usize,
            ),
            ("supportedRawCameraModels", image_empty_list as usize),
        ],
    );
    methods(
        class,
        &[
            ("apply:", image_nil as usize),
            ("apply:arguments:options:", image_nil as usize),
        ],
    );
}

fn solid(rgba: [f64; 4]) -> Id {
    let color = new_color(rgba);
    runtime::send(runtime::class_named("CIImage"), "imageWithColor:", &[color])
}

pub(super) extern "C" fn solid_black(_: Class, _: Sel) -> Id {
    solid([0.0, 0.0, 0.0, 1.0])
}
pub(super) extern "C" fn solid_white(_: Class, _: Sel) -> Id {
    solid([1.0, 1.0, 1.0, 1.0])
}
pub(super) extern "C" fn solid_gray(_: Class, _: Sel) -> Id {
    solid([0.5, 0.5, 0.5, 1.0])
}
pub(super) extern "C" fn solid_red(_: Class, _: Sel) -> Id {
    solid([1.0, 0.0, 0.0, 1.0])
}
pub(super) extern "C" fn solid_green(_: Class, _: Sel) -> Id {
    solid([0.0, 1.0, 0.0, 1.0])
}
pub(super) extern "C" fn solid_blue(_: Class, _: Sel) -> Id {
    solid([0.0, 0.0, 1.0, 1.0])
}
pub(super) extern "C" fn solid_cyan(_: Class, _: Sel) -> Id {
    solid([0.0, 1.0, 1.0, 1.0])
}
pub(super) extern "C" fn solid_magenta(_: Class, _: Sel) -> Id {
    solid([1.0, 0.0, 1.0, 1.0])
}
pub(super) extern "C" fn solid_yellow(_: Class, _: Sel) -> Id {
    solid([1.0, 1.0, 0.0, 1.0])
}
pub(super) extern "C" fn solid_clear(_: Class, _: Sel) -> Id {
    solid([0.0, 0.0, 0.0, 0.0])
}

fn bitmap_recipe_from_data(raw_data: Id, bytes_per_row: usize, size: Size, format: i32) -> Option<Arc<Recipe>> {
    if !size.width.is_finite() || !size.height.is_finite() || size.width <= 0.0 || size.height <= 0.0 {
        return None;
    }
    let width = size.width as usize;
    let height = size.height as usize;
    let pixel_count = width.checked_mul(height)?;
    if pixel_count == 0 || pixel_count > MAX_BITMAP_PIXELS {
        return None;
    }
    let min_row = width.checked_mul(4)?;
    let bytes = data::bytes(raw_data);
    let required = bytes_per_row.checked_mul(height)?;
    if bytes_per_row < min_row || bytes.len() < required {
        if let Some((decoded, _)) = decode(&bytes) {
            return Some(Arc::new(Recipe::Bitmap(Arc::new(decoded))));
        }
        return None;
    }
    let order = match format {
        266 => [2, 1, 0, 3],
        265 => [1, 2, 3, 0],
        _ => [0, 1, 2, 3],
    };
    let mut packed = Vec::new();
    packed.try_reserve_exact(pixel_count.checked_mul(4)?).ok()?;
    for row in 0..height {
        let start = row.checked_mul(bytes_per_row)?;
        let row_bytes = bytes.get(start..start.checked_add(min_row)?)?;
        for chunk in row_bytes.chunks_exact(4) {
            packed.extend_from_slice(&[chunk[order[0]], chunk[order[1]], chunk[order[2]], chunk[order[3]]]);
        }
    }
    Some(Arc::new(Recipe::Bitmap(Arc::new(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: min_row,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: packed,
    }))))
}

pub(super) extern "C" fn image_with_bitmap(
    _: Class,
    _: Sel,
    raw_data: Id,
    bytes_per_row: usize,
    size: Size,
    format: i32,
    _space: Id,
) -> Id {
    bitmap_recipe_from_data(raw_data, bytes_per_row, size, format).map_or(0, new_image)
}

pub(super) extern "C" fn image_init_bitmap(
    this: Id,
    _: Sel,
    raw_data: Id,
    bytes_per_row: usize,
    size: Size,
    format: i32,
    _space: Id,
) -> Id {
    match bitmap_recipe_from_data(raw_data, bytes_per_row, size, format) {
        Some(recipe) => super::adopt(this, super::Payload::Image { recipe, source: 0 }),
        None => {
            counted::release(this);
            0
        }
    }
}

fn surface_payload(surface: Id, plane_format: Option<(usize, i32)>) -> Option<Payload> {
    if surface == 0 {
        return None;
    }
    let bitmap = match plane_format {
        Some((plane, format)) => bitmap_of_surface_plane(surface, plane, format)?,
        None => bitmap_of_surface(surface)?,
    };
    Some(Payload::Image {
        recipe: Arc::new(Recipe::Bitmap(Arc::new(bitmap))),
        source: retain_object(surface),
    })
}

pub(super) extern "C" fn image_with_surface(class: Class, _: Sel, surface: Id) -> Id {
    surface_payload(surface, None).map_or(0, |payload| counted::autorelease(make(class, payload)))
}

pub(super) extern "C" fn image_with_surface_options(class: Class, _: Sel, surface: Id, _options: Id) -> Id {
    surface_payload(surface, None).map_or(0, |payload| counted::autorelease(make(class, payload)))
}

pub(super) extern "C" fn image_init_surface(this: Id, _: Sel, surface: Id) -> Id {
    match surface_payload(surface, None) {
        Some(payload) => adopt(this, payload),
        None => {
            counted::release(this);
            0
        }
    }
}

pub(super) extern "C" fn image_init_surface_options(this: Id, _: Sel, surface: Id, _options: Id) -> Id {
    match surface_payload(surface, None) {
        Some(payload) => adopt(this, payload),
        None => {
            counted::release(this);
            0
        }
    }
}

pub(super) extern "C" fn image_init_surface_plane(
    this: Id,
    _: Sel,
    surface: Id,
    plane: usize,
    format: i32,
    _options: Id,
) -> Id {
    match surface_payload(surface, Some((plane, format))) {
        Some(payload) => adopt(this, payload),
        None => {
            counted::release(this);
            0
        }
    }
}

pub(super) extern "C" fn image_surface(this: Id, _: Sel) -> Id {
    match payload(this) {
        Some(Payload::Image { source, .. }) if source != 0 => {
            let class = runtime::class_named("IOSurface");
            if class != 0 && runtime::is_kind_of(source, class) {
                source
            } else {
                0
            }
        }
        _ => 0,
    }
}

pub(super) extern "C" fn image_nil(_: Id, _: Sel) -> Id {
    0
}

pub(super) extern "C" fn image_init_nil(this: Id, _: Sel) -> Id {
    counted::release(this);
    0
}

pub(super) extern "C" fn image_self(this: Id, _: Sel) -> Id {
    this
}

pub(super) extern "C" fn image_by_cg_orientation(this: Id, _: Sel, orientation: u32) -> Id {
    runtime::send(this, "imageByApplyingOrientation:", &[orientation as usize])
}

pub(super) extern "C" fn image_transform_cg_orientation(this: Id, _: Sel, orientation: u32) -> Transform {
    let selector = runtime::sel("imageTransformForOrientation:");
    match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let call: extern "C" fn(Id, Sel, i32) -> Transform = unsafe { std::mem::transmute(implementation) };
            call(this, selector, orientation as i32)
        }
        None => crate::apple::graphics::geometry::IDENTITY,
    }
}

pub(super) extern "C" fn image_by_transform_hq(this: Id, _: Sel, transform: Transform, _high_quality: u8) -> Id {
    let selector = runtime::sel("imageByApplyingTransform:");
    match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let call: extern "C" fn(Id, Sel, Transform) -> Id = unsafe { std::mem::transmute(implementation) };
            call(this, selector, transform)
        }
        None => this,
    }
}

pub(super) extern "C" fn image_empty_list(_: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&[]))
}

pub(super) extern "C" fn image_definition(this: Id, _: Sel) -> Id {
    let rect = recipe_of(this).map_or_else(Rect::default, |recipe| recipe.extent());
    new_shape(rect)
}

pub(super) extern "C" fn image_false(_: Id, _: Sel) -> bool {
    false
}

pub(super) extern "C" fn image_one_float(_: Id, _: Sel) -> f32 {
    1.0
}

pub(super) extern "C" fn image_zero_float(_: Id, _: Sel) -> f32 {
    0.0
}

pub(super) extern "C" fn image_roi_for_image(_this: Id, _: Sel, _image: Id, rect: Rect) -> Rect {
    rect
}

extern "C" fn filter_register_custom(_: Class, _: Sel, name: Id, constructor: Id, _attributes: Id) {
    if name != 0 && constructor != 0 {
        CUSTOM_CONSTRUCTORS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(string::get(name), counted::retain(constructor));
    }
}

extern "C" fn filter_localized_name(_: Class, _: Sel, name: Id) -> Id {
    name
}

extern "C" fn filter_raw_url(_: Class, _: Sel, url: Id, _options: Id) -> Id {
    runtime::send(runtime::class_named("CIRAWFilter"), "filterWithImageURL:", &[url])
}

extern "C" fn filter_raw_data(_: Class, _: Sel, bytes: Id, _options: Id) -> Id {
    runtime::send(
        runtime::class_named("CIRAWFilter"),
        "filterWithImageData:identifierHint:",
        &[bytes, 0],
    )
}

extern "C" fn filter_raw_buffer(_: Class, _: Sel, buffer: Id, properties: Id, _options: Id) -> Id {
    runtime::send(
        runtime::class_named("CIRAWFilter"),
        "filterWithCVPixelBuffer:properties:",
        &[buffer, properties],
    )
}

pub(super) extern "C" fn activity_barcode_descriptor(this: Id, _: Sel) -> Id {
    property_get(this, "detectedBarcodeDescriptor").unwrap_or(0) as Id
}
