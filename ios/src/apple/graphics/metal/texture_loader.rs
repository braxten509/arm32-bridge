//! `MTKTextureLoader`: turns picture and texture files into `MTLTexture`s.
//!
//! A picture's colors go in as the file has them: Xcode's own PNG files are premultiplied with their alpha, others are
//! not, and pictures from a pack always are.
//!
//! Used by `super::register`. Uses `super::{constants, texture_files, textures}`, `crate::apple::graphics::drawing` to
//! open pictures, `crate::apple::graphics::glkit` to hand a texture to a block, `crate::apple::core_data` and
//! `crate::apple::shared`.
//!
//! Main parts, in order: `register` and the option names, reading options, making textures from pictures and from
//! texture files, smaller sizes, and the Objective-C methods.

use super::backend::TextureSpec;
use super::constants::{
    pixel_format_info, PIXEL_FORMAT_BGRA8_UNORM, PIXEL_FORMAT_BGRA8_UNORM_SRGB, PIXEL_FORMAT_RED8_UNORM,
    PIXEL_FORMAT_RGBA8_UNORM, TEXTURE_LOADER_ERROR_DOMAIN, TEXTURE_TYPE_CUBE, TEXTURE_TYPE_TWO_DIMENSIONAL,
    TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY,
};
use super::texture_files::{self, TextureFile};
use super::textures::{create_texture_with_spec, upload_texture_region};
use super::{write_error, MetalOrigin, MetalRegion, MetalSize};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{self, Bitmap, Space, ALPHA_MASK, PREMULTIPLIED_FIRST, PREMULTIPLIED_LAST};
use crate::apple::graphics::glkit::deliver_texture_async;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
/// Bits of `CGBitmapInfo`: how the bytes of a pixel are ordered, and the lowest one first.
const BYTE_ORDER: u32 = 0x7000;
const LITTLE_BYTE_ORDER: u32 = 0x2000;
/// Bit of `MTLTextureUsage`: shaders read it.
const USAGE_SHADER_READ: usize = 1;

/// The names games use in the options, which are also what they are called in the program.
pub(super) const OPTION_NAMES: [&str; 14] = [
    "MTKTextureLoaderErrorKey",
    "MTKTextureLoaderOptionAllocateMipmaps",
    "MTKTextureLoaderOptionGenerateMipmaps",
    "MTKTextureLoaderOptionSRGB",
    "MTKTextureLoaderOptionTextureUsage",
    "MTKTextureLoaderOptionTextureCPUCacheMode",
    "MTKTextureLoaderOptionTextureStorageMode",
    "MTKTextureLoaderOptionCubeLayout",
    "MTKTextureLoaderOptionOrigin",
    "MTKTextureLoaderOptionLoadAsArray",
    "MTKTextureLoaderCubeLayoutVertical",
    "MTKTextureLoaderOriginTopLeft",
    "MTKTextureLoaderOriginBottomLeft",
    "MTKTextureLoaderOriginFlippedVertically",
];

/// Defines the class.
pub(super) fn register() {
    let loader = define_class("MTKTextureLoader", "NSObject", INSTANCE_SIZE);
    methods(
        loader,
        &[
            ("initWithDevice:", init_with_device as usize),
            ("device", loader_device as usize),
            ("newTextureWithContentsOfURL:options:error:", from_url as usize),
            ("newTextureWithData:options:error:", from_data as usize),
            ("newTextureWithCGImage:options:error:", from_image as usize),
            (
                "newTextureWithName:scaleFactor:bundle:options:error:",
                from_name as usize,
            ),
            ("newTexturesWithContentsOfURLs:options:error:", from_urls as usize),
            (
                "newTextureWithContentsOfURL:options:completionHandler:",
                from_url_later as usize,
            ),
            (
                "newTextureWithData:options:completionHandler:",
                from_data_later as usize,
            ),
            (
                "newTextureWithCGImage:options:completionHandler:",
                from_image_later as usize,
            ),
            (
                "newTextureWithName:scaleFactor:bundle:options:completionHandler:",
                from_name_later as usize,
            ),
            (
                "newTexturesWithContentsOfURLs:options:completionHandler:",
                from_urls_later as usize,
            ),
        ],
    );
}

define_property!(loader_device, set_loader_device, "device", id, 0);

/// What the game asked for.
#[derive(Default)]
struct Options {
    allocate_sizes: bool,
    generate_sizes: bool,
    in_srgb: Option<bool>,
    usage: Option<usize>,
    storage: Option<usize>,
    stacked_cube: bool,
    upside_down: bool,
}

impl Options {
    fn read(options: Id) -> Options {
        let mut found = Options::default();
        if options == 0 {
            return found;
        }
        for (key, value) in collections::dictionary_pairs(options) {
            let key = string::get(key);
            let number = || collections::number_as_f64(value);
            match key.strip_prefix("MTKTextureLoaderOption").unwrap_or(&key) {
                "AllocateMipmaps" => found.allocate_sizes = number() != 0.0,
                "GenerateMipmaps" => found.generate_sizes = number() != 0.0,
                "SRGB" => found.in_srgb = Some(number() != 0.0),
                "TextureUsage" => found.usage = Some(number() as usize),
                "TextureStorageMode" => found.storage = Some(number() as usize),
                "CubeLayout" => found.stacked_cube = true,
                "Origin" => found.upside_down = string::get(value) != "MTKTextureLoaderOriginTopLeft",
                _ => {}
            }
        }
        found
    }

    /// The format with or without sRGB as asked, and as the file has it when the game didn't say.
    fn format(&self, format: usize) -> usize {
        match self.in_srgb {
            Some(true) => texture_files::in_srgb(texture_files::in_linear(format)),
            Some(false) => texture_files::in_linear(format),
            None => format,
        }
    }

    fn spec(&self, format: usize, width: usize, height: usize, levels: usize) -> TextureSpec {
        let plain = TextureSpec::default();
        TextureSpec {
            pixel_format: format,
            width,
            height,
            mipmap_level_count: levels,
            usage: self.usage.unwrap_or(USAGE_SHADER_READ),
            storage_mode: self.storage.unwrap_or(plain.storage_mode),
            ..plain
        }
    }
}

/// Where a picture's pixels come from, which decides how they are given to the chip.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    File,
    /// Named pictures of the program, whose colors are multiplied by their alpha.
    Named,
    /// Pixels a game drew or made: never sRGB, whatever the options say, and in the order they are in.
    Memory,
}

/// A picture's pixels as it keeps them, one gray byte or blue, green, red and alpha each, and their Metal format.
fn stored_pixels(bitmap: &Bitmap, source: Source) -> Option<(usize, Vec<u8>)> {
    let alpha = bitmap.info & ALPHA_MASK;
    if bitmap.space == Space::Gray && alpha == 0 && bitmap.bits_per_pixel == 8 && bitmap.bytes_per_row >= bitmap.width {
        let rows = bitmap.data.chunks(bitmap.bytes_per_row).take(bitmap.height);
        let pixels = rows.flat_map(|row| &row[..bitmap.width]).copied().collect();
        return Some((PIXEL_FORMAT_RED8_UNORM, pixels));
    }
    let mut pixels = bitmap.straight_rgba()?;
    if source == Source::Named || matches!(alpha, PREMULTIPLIED_FIRST | PREMULTIPLIED_LAST) {
        for pixel in pixels.chunks_exact_mut(4) {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
    }
    let blue_first = bitmap.info & BYTE_ORDER == LITTLE_BYTE_ORDER && !matches!(alpha, 1 | 3 | 5);
    if source == Source::Memory && !blue_first {
        return Some((PIXEL_FORMAT_RGBA8_UNORM, pixels));
    }
    pixels.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
    let format = match source {
        Source::Memory => PIXEL_FORMAT_BGRA8_UNORM,
        _ => PIXEL_FORMAT_BGRA8_UNORM_SRGB,
    };
    Some((format, pixels))
}

fn texture_from_bitmap(device: Id, bitmap: &Bitmap, source: Source, options: &Options) -> Option<Id> {
    let (width, height) = (bitmap.width, bitmap.height);
    if width == 0 || height == 0 || bitmap.data.len() < bitmap.bytes_per_row * height {
        return None;
    }
    let (format, mut pixels) = stored_pixels(bitmap, source)?;
    let row = pixel_format_info(format).bytes_per_block * width;
    let cube = options.stacked_cube && height == width * 6;
    let side = if cube { width } else { height };
    if options.upside_down {
        // Each side of a cube on its own.
        let faces = pixels.chunks_exact(row * side);
        pixels = faces
            .flat_map(|face| face.chunks_exact(row).rev().flatten())
            .copied()
            .collect();
    }
    let levels = if options.allocate_sizes || options.generate_sizes {
        (usize::BITS - width.max(side).leading_zeros()) as usize
    } else {
        1
    };
    let format = match source {
        Source::Memory => format,
        _ => options.format(format),
    };
    let mut spec = options.spec(format, width, side, levels);
    if cube {
        spec.texture_type = TEXTURE_TYPE_CUBE;
    }
    let texture = create_texture_with_spec(device, spec, false);
    if texture == 0 {
        return None;
    }
    for (slice, face) in pixels.chunks_exact(row * side).enumerate() {
        upload_texture_region(texture, whole(width, side), 0, slice, face, row, face.len());
    }
    if options.generate_sizes && levels > 1 {
        make_smaller_sizes(device, texture);
    }
    Some(texture)
}

fn whole(width: usize, height: usize) -> MetalRegion {
    MetalRegion {
        origin: MetalOrigin::default(),
        size: MetalSize {
            width,
            height,
            depth: 1,
        },
    }
}

/// Lets the graphics chip fill the smaller sizes from the full one.
fn make_smaller_sizes(device: Id, texture: Id) {
    let queue = runtime::send(device, "newCommandQueue", &[]);
    let commands = runtime::send(queue, "commandBuffer", &[]);
    let encoder = runtime::send(commands, "blitCommandEncoder", &[]);
    runtime::send(encoder, "generateMipmapsForTexture:", &[texture]);
    runtime::send(encoder, "endEncoding", &[]);
    runtime::send(commands, "commit", &[]);
    counted::release(queue);
}

fn texture_from_file(device: Id, file: &TextureFile, options: &Options) -> Option<Id> {
    let format = options.format(file.format);
    let mut spec = options.spec(format, file.width, file.height, file.levels());
    spec.array_length = file.layers;
    spec.texture_type = match (file.faces, file.layers) {
        (6, _) => TEXTURE_TYPE_CUBE,
        (_, 1) => TEXTURE_TYPE_TWO_DIMENSIONAL,
        _ => TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY,
    };
    let texture = create_texture_with_spec(device, spec, false);
    if texture == 0 {
        return None;
    }
    let info = pixel_format_info(format);
    for &(level, slice, bytes) in &file.pictures {
        let (width, height) = ((file.width >> level).max(1), (file.height >> level).max(1));
        // PVRTC pictures go in whole: they have no rows.
        let row = match info.pvrtc_two_bits {
            Some(_) => 0,
            None => width.div_ceil(info.block_width) * info.bytes_per_block,
        };
        upload_texture_region(texture, whole(width, height), level, slice, bytes, row, bytes.len());
    }
    Some(texture)
}

/// Makes a texture of a file's bytes, whichever kind it is.
fn texture_from_bytes(device: Id, bytes: &[u8], options: &Options) -> Option<Id> {
    match texture_files::read(bytes) {
        Some(file) => texture_from_file(device, &file, options),
        None => texture_from_bitmap(device, &drawing::decode(bytes)?.0, Source::File, options),
    }
}

/// Gives the texture, or 0 with the reason in `error`.
fn answered(texture: Option<Id>, what: &str, error: *mut Id) -> Id {
    if texture.is_none() {
        crate::log!("MTKTextureLoader: {what} could not be made into a texture");
        write_error(error, TEXTURE_LOADER_ERROR_DOMAIN, 0, "Image decoding failed");
    }
    texture.unwrap_or(0)
}

extern "C" fn init_with_device(this: Id, _: Sel, device: Id) -> Id {
    set_loader_device(this, 0, device);
    this
}

extern "C" fn from_url(this: Id, _: Sel, url: Id, options: Id, error: *mut Id) -> Id {
    let content = runtime::send(runtime::class_named("NSData"), "dataWithContentsOfURL:", &[url]);
    let texture = match content {
        0 => None,
        _ => texture_from_bytes(loader_device(this, 0), &data::bytes(content), &Options::read(options)),
    };
    let name = match url {
        0 => "nothing".to_string(),
        _ => string::get(runtime::send(url, "lastPathComponent", &[])),
    };
    answered(texture, &name, error)
}

extern "C" fn from_data(this: Id, _: Sel, content: Id, options: Id, error: *mut Id) -> Id {
    let texture = match content {
        0 => None,
        _ => texture_from_bytes(loader_device(this, 0), &data::bytes(content), &Options::read(options)),
    };
    answered(texture, "data", error)
}

extern "C" fn from_image(this: Id, _: Sel, image: Id, options: Id, error: *mut Id) -> Id {
    let source = if drawing::is_from_file(image) {
        Source::File
    } else {
        Source::Memory
    };
    let texture = drawing::image_bitmap(image)
        .and_then(|bitmap| texture_from_bitmap(loader_device(this, 0), &bitmap, source, &Options::read(options)));
    answered(texture, "a CGImage", error)
}

extern "C" fn from_name(this: Id, _: Sel, name: Id, _scale: f64, bundle: Id, options: Id, error: *mut Id) -> Id {
    let picture = runtime::send(
        runtime::class_named("UIImage"),
        "imageNamed:inBundle:compatibleWithTraitCollection:",
        &[name, bundle, 0],
    );
    let texture = drawing::image_bitmap(drawing::image_cg(picture)).and_then(|bitmap| {
        texture_from_bitmap(loader_device(this, 0), &bitmap, Source::Named, &Options::read(options))
    });
    answered(texture, &string::get(name), error)
}

extern "C" fn from_urls(this: Id, _: Sel, urls: Id, options: Id, error: *mut Id) -> Id {
    let mut made = Vec::new();
    if urls != 0 {
        for url in collections::array_items(urls) {
            let texture = from_url(this, 0, url, options, error);
            // Apple's array has an `NSNull` in place of one that failed.
            made.push(match texture {
                0 => runtime::send(runtime::class_named("NSNull"), "null", &[]),
                _ => counted::autorelease(texture),
            });
        }
    }
    collections::array_from(&made)
}

/// Hands `made` and the error to the game's block, once this turn of the main thread is over.
fn hand_over(made: Id, error: Id, handler: usize) {
    deliver_texture_async(made, error, handler);
    if made != 0 {
        counted::release(made);
    }
}

extern "C" fn from_url_later(this: Id, _: Sel, url: Id, options: Id, handler: usize) {
    let mut error = 0;
    let texture = from_url(this, 0, url, options, &mut error);
    hand_over(texture, error, handler);
}

extern "C" fn from_data_later(this: Id, _: Sel, content: Id, options: Id, handler: usize) {
    let mut error = 0;
    let texture = from_data(this, 0, content, options, &mut error);
    hand_over(texture, error, handler);
}

extern "C" fn from_image_later(this: Id, _: Sel, image: Id, options: Id, handler: usize) {
    let mut error = 0;
    let texture = from_image(this, 0, image, options, &mut error);
    hand_over(texture, error, handler);
}

extern "C" fn from_name_later(this: Id, _: Sel, name: Id, scale: f64, bundle: Id, options: Id, handler: usize) {
    let mut error = 0;
    let texture = from_name(this, 0, name, scale, bundle, options, &mut error);
    hand_over(texture, error, handler);
}

extern "C" fn from_urls_later(this: Id, _: Sel, urls: Id, options: Id, handler: usize) {
    let mut error = 0;
    let textures = from_urls(this, 0, urls, options, &mut error);
    hand_over(textures, error, handler);
}
