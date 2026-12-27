//! Color spaces made from numbers or ICC data, their data back out, and color conversion.
//!
//! Used by `super::register`. Uses `color_models` for the math, `color_space` for the objects,
//! `shapes::provider_bytes` and `core_data` for data.
//!
//! Main parts, in order: `register`, calibrated, Lab and CMYK spaces, ICC data in and out, property
//! lists, then `CGColorConversionInfo` and its bulk conversion.

use super::color_models::{calibrated_gray, calibrated_rgb, lab, named_model, profile_model, ColorModel};
use super::color_space::{space_components, space_object, space_of, to_rgba};
use super::image_objects::{state, wrap};
use super::named_colors::{name_of, named_space};
use super::pixel_format::{layout, Space};
use super::shapes::provider_bytes;
use crate::apple::core_data::{data, string};
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const PROFILE_KEY_PREFIX: &str = "kCGColorSpace";

/// Registers the functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGColorSpaceCreateDeviceCMYK", device_cmyk as usize),
        ("CGColorSpaceCreateCalibratedGray", gray_from_numbers as usize),
        ("CGColorSpaceCreateCalibratedRGB", rgb_from_numbers as usize),
        ("CGColorSpaceCreateLab", lab_from_numbers as usize),
        ("CGColorSpaceCreateICCBased", icc_based as usize),
        ("CGColorSpaceCreateWithICCProfile", from_profile as usize),
        ("CGColorSpaceCreateWithICCData", from_profile as usize),
        ("CGColorSpaceCopyICCData", copy_profile as usize),
        ("CGColorSpaceCopyICCProfile", copy_profile as usize),
        ("CGColorSpaceCopyPropertyList", copy_list as usize),
        ("CGColorSpaceCreateWithPropertyList", from_list as usize),
        ("CGColorConversionInfoCreate", conversion_create as usize),
        (
            "CGColorConversionInfoCreateWithOptions",
            conversion_create_with as usize,
        ),
        ("CGColorConversionInfoConvertData", conversion_convert as usize),
    ] {
        registry.function(name, function);
    }
}

fn object(model: &'static ColorModel) -> Id {
    space_object(Space::Managed(model))
}

fn numbers<const COUNT: usize>(from: *const f64, otherwise: [f64; COUNT]) -> [f64; COUNT] {
    match from.is_null() {
        true => otherwise,
        false => unsafe { std::ptr::read_unaligned(from.cast()) },
    }
}

extern "C" fn device_cmyk() -> Id {
    named_space("kCGColorSpaceDeviceCMYK")
}

extern "C" fn gray_from_numbers(white_point: *const f64, _black_point: *const f64, gamma: f64) -> Id {
    if white_point.is_null() || gamma <= 0.0 {
        return 0;
    }
    object(calibrated_gray(gamma))
}

extern "C" fn rgb_from_numbers(
    white_point: *const f64,
    _black_point: *const f64,
    gamma: *const f64,
    matrix: *const f64,
) -> Id {
    if white_point.is_null() {
        return 0;
    }
    let white = numbers(white_point, [1.0; 3]);
    let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    object(calibrated_rgb(
        white,
        numbers(gamma, [1.0; 3]),
        numbers(matrix, identity),
    ))
}

extern "C" fn lab_from_numbers(white_point: *const f64, _black_point: *const f64, range: *const f64) -> Id {
    if white_point.is_null() {
        return 0;
    }
    object(lab(
        numbers(white_point, [1.0; 3]),
        numbers(range, [-100.0, 100.0, -100.0, 100.0]),
    ))
}

/// A space from a data provider with a profile; `alternate` when the profile can't be read.
extern "C" fn icc_based(components: usize, _range: *const f64, profile: Id, alternate: Id) -> Id {
    let made = provider_bytes(profile).and_then(|bytes| profile_model(&bytes));
    match made.filter(|model| model.components() == components) {
        Some(model) => object(model),
        None if alternate != 0 => alternate,
        None => match components {
            1 => space_object(Space::Gray),
            3 => space_object(Space::Rgb),
            4 => device_cmyk(),
            _ => 0,
        },
    }
}

/// A space from a `CFData` with a profile, or from a data provider with one.
pub(super) extern "C" fn from_profile(source: Id) -> Id {
    if source == 0 {
        return 0;
    }
    let is_data = runtime::is_kind_of(source, runtime::class_named("NSData"));
    let bytes = match is_data {
        true => Some(data::bytes(source).to_vec()),
        false => provider_bytes(source),
    };
    bytes.and_then(|bytes| profile_model(&bytes)).map_or(0, object)
}

fn profile_bytes(space: Id) -> Option<Vec<u8>> {
    match space_of(space) {
        Space::Managed(model) => model.icc_data(),
        // The plain spaces are described by the profiles of sRGB and of gray 2.2.
        Space::Gray => named_model("kCGColorSpaceExtendedGray")?.icc_data(),
        Space::Rgb => named_model("kCGColorSpaceExtendedSRGB")?.icc_data(),
        Space::Indexed(_) | Space::None => None,
    }
}

/// A `CFData` the caller releases, or nothing for a space no profile describes.
extern "C" fn copy_profile(space: Id) -> Id {
    profile_bytes(space).map_or(0, |bytes| data::make(&bytes))
}

/// What makes the space again: its name when it has one, its profile otherwise.
extern "C" fn copy_list(space: Id) -> Id {
    match name_of(space) {
        Some(name) => string::make(&name),
        None => copy_profile(space),
    }
}

pub(super) extern "C" fn from_list(list: Id) -> Id {
    if string::is_string(list) {
        let name = string::get(list);
        return if name.starts_with(PROFILE_KEY_PREFIX) {
            named_space(&name)
        } else {
            0
        };
    }
    from_profile(list)
}

/// What a `CGColorConversionInfo` holds: the two spaces.
struct Conversion {
    from: Space,
    to: Space,
}

pub(super) fn conversion_class() -> (Class, usize) {
    static CLASS: std::sync::OnceLock<(Class, usize)> = std::sync::OnceLock::new();
    *CLASS.get_or_init(|| {
        let class = define_class("CGColorConversionInfo", "NSObject", 16);
        let type_id = type_ids::bind_counted_class(class);
        (class, type_id)
    })
}

pub(super) extern "C" fn conversion_create(from: Id, to: Id) -> Id {
    let (from, to) = (space_of(from), space_of(to));
    if from == Space::None || to == Space::None {
        return 0;
    }
    wrap(conversion_class().0, Conversion { from, to })
}

extern "C" fn conversion_create_with(from: Id, to: Id, _options: Id) -> Id {
    conversion_create(from, to)
}

/// What `info` does to a pixel's color numbers, for Metal's image conversion: the source space's
/// numbers in, the target space's numbers out. With it comes the source's count of color channels.
pub(crate) fn pixel_conversion(info: Id) -> Option<(impl Fn([f32; 4]) -> [f32; 4] + Send + Sync + 'static, usize)> {
    let conversion = state::<Conversion>(info, conversion_class().0)?;
    let (from, to) = (conversion.from, conversion.to);
    let count = space_components(from).min(4);
    Some((move |numbers| converted(from, to, numbers), count))
}

fn converted(from: Space, to: Space, numbers: [f32; 4]) -> [f32; 4] {
    let count = space_components(from).min(4);
    // The color numbers, then an alpha of one.
    let mut given = [0.0; 5];
    for (slot, number) in given.iter_mut().zip(&numbers[..count]) {
        *slot = f64::from(*number);
    }
    given[count] = 1.0;
    if matches!(from, Space::Indexed(_)) {
        given[0] *= 255.0;
    }
    let [red, green, blue, _] = to_rgba(from, &given);
    let made = match to {
        Space::Managed(model) => model.encode_srgb([red, green, blue]),
        Space::Gray => {
            let gray = 0.299 * red + 0.587 * green + 0.114 * blue;
            [gray, gray, gray, 0.0]
        }
        _ => [red, green, blue, 0.0],
    };
    made.map(|number| number as f32)
}

/// `CGColorBufferFormat`: how one buffer of a bulk conversion lays out its pixels.
#[repr(C)]
struct BufferFormat {
    version: u32,
    bitmap_info: u32,
    bits_per_component: usize,
    bits_per_pixel: usize,
    bytes_per_row: usize,
}

extern "C" fn conversion_convert(
    info: Id,
    width: usize,
    height: usize,
    destination: *mut u8,
    out: BufferFormat,
    source: *const u8,
    into: BufferFormat,
    _options: Id,
) -> bool {
    let Some(conversion) = state::<Conversion>(info, conversion_class().0) else {
        return false;
    };
    if destination.is_null() || source.is_null() {
        return false;
    }
    let shape = |space: Space, format: &BufferFormat| {
        layout(
            space,
            format.bits_per_component,
            format.bits_per_pixel,
            format.bitmap_info,
        )
    };
    let (Some(read), Some(write)) = (shape(conversion.from, &into), shape(conversion.to, &out)) else {
        return false;
    };
    for row in 0..height {
        for column in 0..width {
            let color = unsafe {
                let at = source.add(row * into.bytes_per_row + column * read.bytes);
                read.read(std::slice::from_raw_parts(at, read.bytes))
            };
            unsafe {
                let at = destination.add(row * out.bytes_per_row + column * write.bytes);
                write.write(std::slice::from_raw_parts_mut(at, write.bytes), color);
            }
        }
    }
    true
}
