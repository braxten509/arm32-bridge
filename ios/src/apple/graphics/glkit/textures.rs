//! `GLKTextureLoader` and `GLKTextureInfo`: pictures and PowerVR files made into OpenGL textures.
//!
//! Used by `super::register`, `super::effect_parts` (whose texture parts keep a name and target the same
//! way). Uses `super::upload`,
//! `crate::apple::graphics::drawing` and `crate::apple_system::mach`.
//!
//! Main parts, in order: `register`, the texture's facts, the options, loading one picture, cube
//! maps, the Objective-C methods, and handing a texture to a block.
//!
//! Which bytes a texture gets, its filters, facts and error numbers were read from Apple's own loader.

use super::upload::{self, Texels, CUBE_MAP, CUBE_SIDES, FLAT};
use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::graphics::{
    drawing::{self, ALPHA_MASK, NONE_SKIP_FIRST, NONE_SKIP_LAST, ORDER_32_LITTLE, ORDER_MASK},
    eagl, opengl,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, closure_block, send_copied, BlockHeader};

const OBJECT_INSTANCE_SIZE: usize = 8;
const ERROR_DOMAIN: &str = "GLKTextureLoaderErrorDomain";
/// `GLKTextureLoaderErrorFileOrURLNotFound`, `…DataPreprocessingFailure` and `…UnsupportedContext`.
const NO_FILE: isize = 0;
const NO_PICTURE: isize = 12;
const NO_CONTEXT: isize = 17;

/// `GLKTextureInfoAlphaState`: no alpha, colors as they are, colors multiplied by alpha.
const ALPHA_NONE: isize = 0;
const ALPHA_STRAIGHT: isize = 1;
const ALPHA_MULTIPLIED: isize = 2;
/// `GLKTextureInfoOriginTopLeft`, whatever the options say.
const ORIGIN_TOP_LEFT: isize = 1;

/// Defines both classes.
pub(super) fn register() {
    let info = define_class("GLKTextureInfo", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        info,
        &[
            ("name", name as usize),
            ("target", target as usize),
            ("width", width as usize),
            ("height", height as usize),
            ("depth", no_layers as usize),
            ("arrayLength", no_layers as usize),
            ("mimapLevelCount", mipmap_levels as usize),
            ("alphaState", alpha_state as usize),
            ("textureOrigin", origin as usize),
            ("containsMipmaps", contains_mipmaps as usize),
        ],
    );
    let loader = define_class("GLKTextureLoader", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        loader,
        &[
            ("textureWithContentsOfFile:options:error:", from_file as usize),
            ("textureWithContentsOfURL:options:error:", from_url as usize),
            ("textureWithContentsOfData:options:error:", from_data as usize),
            ("textureWithCGImage:options:error:", from_picture as usize),
            ("textureWithName:scaleFactor:bundle:options:error:", from_name as usize),
            ("cubeMapWithContentsOfFile:options:error:", cube_from_file as usize),
            ("cubeMapWithContentsOfURL:options:error:", cube_from_url as usize),
            ("cubeMapWithContentsOfFiles:options:error:", cube_from_files as usize),
        ],
    );
    methods(
        loader,
        &[
            ("initWithSharegroup:", init_with_group as usize),
            (
                "textureWithContentsOfFile:options:queue:completionHandler:",
                file_later as usize,
            ),
            (
                "textureWithContentsOfURL:options:queue:completionHandler:",
                url_later as usize,
            ),
            (
                "textureWithContentsOfData:options:queue:completionHandler:",
                data_later as usize,
            ),
            (
                "textureWithCGImage:options:queue:completionHandler:",
                picture_later as usize,
            ),
            (
                "cubeMapWithContentsOfFile:options:queue:completionHandler:",
                cube_file_later as usize,
            ),
            (
                "cubeMapWithContentsOfURL:options:queue:completionHandler:",
                cube_url_later as usize,
            ),
            (
                "cubeMapWithContentsOfFiles:options:queue:completionHandler:",
                cube_files_later as usize,
            ),
        ],
    );
}

pub(super) extern "C" fn name(this: Id, _: Sel) -> u32 {
    property_get(this, "textureName").unwrap_or(0) as u32
}

pub(super) extern "C" fn set_name(this: Id, _: Sel, value: u32) {
    property_set(this, "textureName", value as u64);
}

pub(super) extern "C" fn target(this: Id, _: Sel) -> u32 {
    property_get(this, "textureTarget").map_or(FLAT, |value| value as u32)
}

pub(super) extern "C" fn set_target(this: Id, _: Sel, value: u32) {
    property_set(this, "textureTarget", value as u64);
}

extern "C" fn width(this: Id, _: Sel) -> u32 {
    property_get(this, "textureWidth").unwrap_or(0) as u32
}

extern "C" fn height(this: Id, _: Sel) -> u32 {
    property_get(this, "textureHeight").unwrap_or(0) as u32
}

extern "C" fn no_layers(_: Id, _: Sel) -> u32 {
    0
}

extern "C" fn mipmap_levels(this: Id, _: Sel) -> u32 {
    property_get(this, "textureLevels").unwrap_or(1) as u32
}

extern "C" fn alpha_state(this: Id, _: Sel) -> isize {
    property_get(this, "textureAlpha").unwrap_or(0) as isize
}

extern "C" fn origin(_: Id, _: Sel) -> isize {
    ORIGIN_TOP_LEFT
}

extern "C" fn contains_mipmaps(this: Id, _: Sel) -> bool {
    mipmap_levels(this, 0) > 1
}

fn new_info(texture: &upload::Texture, alpha: isize) -> Id {
    let info = runtime::alloc_instance(runtime::class_named("GLKTextureInfo"));
    set_name(info, 0, texture.name);
    set_target(info, 0, texture.target);
    property_set(info, "textureWidth", texture.width as u64);
    property_set(info, "textureHeight", texture.height as u64);
    property_set(info, "textureLevels", texture.levels as u64);
    property_set(info, "textureAlpha", alpha as u64);
    counted::autorelease(info)
}

/// What a game may ask of the loader.
#[derive(Clone, Copy, Default)]
struct Options {
    multiply: bool,
    mipmaps: bool,
    bottom_first: bool,
    gray_is_alpha: bool,
    /// The colors are in the screen's curve, which OpenGL undoes when it reads them.
    curved: bool,
}

impl Options {
    fn read(options: Id) -> Options {
        let on = |key| {
            let value = if options == 0 {
                0
            } else {
                collections::dictionary_named(options, key)
            };
            value != 0 && runtime::send(value, "boolValue", &[]) & 1 != 0
        };
        Options {
            multiply: on("GLKTextureLoaderApplyPremultiplication"),
            mipmaps: on("GLKTextureLoaderGenerateMipmaps"),
            bottom_first: on("GLKTextureLoaderOriginBottomLeft"),
            gray_is_alpha: on("GLKTextureLoaderGrayscaleAsAlpha"),
            curved: on("GLKTextureLoaderSRGB"),
        }
    }
}

fn fail(error: *mut Id, code: isize, message: &str) -> Id {
    crate::log!("GLKTextureLoader: {message}");
    if !error.is_null() {
        let key = string::make("GLKTextureLoaderErrorKey");
        let text = string::make(message);
        let domain = string::make(ERROR_DOMAIN);
        let info = collections::dictionary_from(&[(key, text)]);
        let made = runtime::send(
            runtime::class_named("NSError"),
            "errorWithDomain:code:userInfo:",
            &[domain, code as usize, info],
        );
        counted::release(key);
        counted::release(text);
        counted::release(domain);
        counted::release(info);
        unsafe { *error = counted::autorelease(made) };
    }
    0
}

/// A decoded picture's bytes as Apple's loader hands them to OpenGL, and what became of its alpha.
///
/// A `CGImage` keeps colors multiplied by alpha, a file's stay as they are in the file.
fn texels(picture: Id, from_file: bool, options: &Options) -> Option<(Texels, isize)> {
    let bitmap = drawing::image_bitmap(picture)?;
    let layout = bitmap.layout()?;
    let (width, height) = (bitmap.width, bitmap.height);
    let mut bytes = bitmap.straight_rgba()?;
    let raw_alpha = bitmap.info & ALPHA_MASK;
    if !from_file
        && matches!(raw_alpha, NONE_SKIP_LAST | NONE_SKIP_FIRST)
        && bitmap.bits_per_pixel == 32
        && bitmap.bytes_per_row >= width * 4
    {
        let little = bitmap.info & ORDER_MASK == ORDER_32_LITTLE;
        let skip_index = match (raw_alpha == NONE_SKIP_LAST, little) {
            (true, false) | (false, true) => 3,
            (true, true) | (false, false) => 0,
        };
        for (row, target_row) in bytes.chunks_exact_mut(width * 4).enumerate() {
            let source_row = &bitmap.data[row * bitmap.bytes_per_row..row * bitmap.bytes_per_row + width * 4];
            for (source_pixel, target_pixel) in source_row.chunks_exact(4).zip(target_row.chunks_exact_mut(4)) {
                target_pixel[3] = source_pixel[skip_index];
            }
        }
    }
    let has_alpha = layout.has_alpha();
    let multiplied = has_alpha && (options.multiply || (!from_file && layout.is_multiplied()));
    let gray = |pixel: &[u8]| pixel[0] == pixel[1] && pixel[1] == pixel[2];
    let gray_is_alpha = options.gray_is_alpha && !has_alpha && bytes.chunks_exact(4).all(gray);
    for pixel in bytes.chunks_exact_mut(4) {
        if gray_is_alpha {
            pixel.copy_from_slice(&[0, 0, 0, pixel[0]]);
        } else if multiplied {
            let alpha = pixel[3] as u32;
            for color in &mut pixel[..3] {
                *color = ((*color as u32 * alpha + 127) / 255) as u8;
            }
        }
    }
    if options.bottom_first {
        bytes = bytes.chunks_exact(width * 4).rev().flatten().copied().collect();
    }
    let alpha = match (has_alpha, options.multiply) {
        (false, _) => ALPHA_NONE,
        (true, true) => ALPHA_MULTIPLIED,
        (true, false) => ALPHA_STRAIGHT,
    };
    Some((Texels { width, height, bytes }, alpha))
}

fn flat_texture(picture: Id, from_file: bool, options: Id, error: *mut Id) -> Id {
    if eagl::current_egl_context() == 0 {
        return fail(error, NO_CONTEXT, "no OpenGL context is current");
    }
    let options = Options::read(options);
    let Some((texels, alpha)) = texels(picture, from_file, &options) else {
        return fail(error, NO_PICTURE, "the picture can't be read");
    };
    match upload::texture(FLAT, &[texels], options.mipmaps, options.curved) {
        Some(texture) => new_info(&texture, alpha),
        None => fail(error, NO_PICTURE, "OpenGL can't take the picture"),
    }
}

/// A picture or PowerVR file's bytes as a texture.
fn texture_of(bytes: &[u8], options: Id, error: *mut Id) -> Id {
    if eagl::current_egl_context() == 0 {
        return fail(error, NO_CONTEXT, "no OpenGL context is current");
    }
    if let Some(file) = upload::PowerFile::read(bytes) {
        return match file.texture() {
            Some(texture) => new_info(&texture, if file.alpha { ALPHA_STRAIGHT } else { ALPHA_NONE }),
            None => fail(error, NO_PICTURE, "OpenGL can't take the PowerVR texture"),
        };
    }
    match drawing::decode(bytes) {
        Some((bitmap, _)) => {
            let picture = drawing::make_image(bitmap);
            let texture = flat_texture(picture, true, options, error);
            counted::release(picture);
            texture
        }
        None => fail(error, NO_PICTURE, "the picture can't be read"),
    }
}

/// Six pictures, or one with the six sides below or beside each other, as a cube map.
fn cube_of(files: &[Vec<u8>], options: Id, error: *mut Id) -> Id {
    if eagl::current_egl_context() == 0 {
        return fail(error, NO_CONTEXT, "no OpenGL context is current");
    }
    let options = Options::read(options);
    let mut sides = Vec::new();
    let mut alpha = ALPHA_NONE;
    for bytes in files {
        let Some((bitmap, _)) = drawing::decode(bytes) else {
            return fail(error, NO_PICTURE, "a side's picture can't be read");
        };
        let picture = drawing::make_image(bitmap);
        let found = texels(picture, true, &options);
        counted::release(picture);
        let Some((texels, found_alpha)) = found else {
            return fail(error, NO_PICTURE, "a side's picture can't be read");
        };
        alpha = alpha.max(found_alpha);
        sides.push(texels);
    }
    if let [all] = &sides[..] {
        sides = all.six_sides();
    }
    let same = |side: &Texels| side.width == side.height && side.width == sides[0].width;
    if sides.len() != CUBE_SIDES || !sides.iter().all(same) {
        return fail(error, NO_PICTURE, "a cube needs six square pictures of one size");
    }
    match upload::texture(CUBE_MAP, &sides, options.mipmaps, options.curved) {
        Some(texture) => new_info(&texture, alpha),
        None => fail(error, NO_PICTURE, "OpenGL can't take the cube's pictures"),
    }
}

fn path_of(url: Id) -> Id {
    if url == 0 {
        0
    } else {
        runtime::send(url, "path", &[])
    }
}

/// A file's bytes, read the way games' own reading works (also inside the app's folder).
fn file_bytes(path: Id) -> Option<Vec<u8>> {
    if path == 0 {
        return None;
    }
    let class = runtime::class_named("NSData");
    let contents = runtime::send(class, "dataWithContentsOfFile:", &[path]);
    (contents != 0).then(|| data::bytes(contents))
}

extern "C" fn from_file(_: Class, _: Sel, path: Id, options: Id, error: *mut Id) -> Id {
    match file_bytes(path) {
        Some(bytes) => texture_of(&bytes, options, error),
        None => fail(error, NO_FILE, "there is no such file"),
    }
}

extern "C" fn from_url(class: Class, selector: Sel, url: Id, options: Id, error: *mut Id) -> Id {
    from_file(class, selector, path_of(url), options, error)
}

extern "C" fn from_data(_: Class, _: Sel, contents: Id, options: Id, error: *mut Id) -> Id {
    if contents == 0 {
        return fail(error, NO_PICTURE, "there is no data");
    }
    texture_of(&data::bytes(contents), options, error)
}

extern "C" fn from_picture(_: Class, _: Sel, picture: Id, options: Id, error: *mut Id) -> Id {
    flat_texture(picture, false, options, error)
}

extern "C" fn from_name(_: Class, _: Sel, name: Id, _scale: f64, bundle: Id, options: Id, error: *mut Id) -> Id {
    let picture = runtime::send(
        runtime::class_named("UIImage"),
        "imageNamed:inBundle:compatibleWithTraitCollection:",
        &[name, bundle, 0],
    );
    if picture == 0 {
        return fail(error, NO_FILE, "there is no picture with that name");
    }
    flat_texture(drawing::image_cg(picture), true, options, error)
}

extern "C" fn cube_from_file(_: Class, _: Sel, path: Id, options: Id, error: *mut Id) -> Id {
    let Some(bytes) = file_bytes(path) else {
        return fail(error, NO_FILE, "there is no such file");
    };
    if upload::PowerFile::read(&bytes).is_some() {
        return texture_of(&bytes, options, error);
    }
    cube_of(&[bytes], options, error)
}

extern "C" fn cube_from_url(class: Class, selector: Sel, url: Id, options: Id, error: *mut Id) -> Id {
    cube_from_file(class, selector, path_of(url), options, error)
}

/// The list may have paths and URLs.
extern "C" fn cube_from_files(_: Class, _: Sel, paths: Id, options: Id, error: *mut Id) -> Id {
    let mut files = Vec::new();
    for item in collections::array_items(paths) {
        let path = if runtime::responds(item, "path") {
            path_of(item)
        } else {
            item
        };
        match file_bytes(path) {
            Some(bytes) => files.push(bytes),
            None => return fail(error, NO_FILE, "a side's file is missing"),
        }
    }
    if files.len() != CUBE_SIDES {
        return fail(error, NO_PICTURE, "a cube needs six pictures");
    }
    cube_of(&files, options, error)
}

/// The loader keeps the share group; textures are made in the context that is current when asked.
extern "C" fn init_with_group(this: Id, _: Sel, group: Id) -> Id {
    property_set_object(this, "sharegroup", group);
    this
}

type Load = extern "C" fn(Class, Sel, Id, Id, *mut Id) -> Id;

/// Loads now, and tells the block on `queue`, or on the main thread without one.
fn load_later(this: Id, load: Load, from: Id, options: Id, queue: usize, handler: usize) {
    let mut error = 0;
    let context_class = runtime::class_named("EAGLContext");
    // The game may be on a thread without a context: any context of the group will do.
    let borrowed = eagl::current_egl_context() == 0 && {
        let group = property_get(this, "sharegroup").unwrap_or(0) as Id;
        let made = runtime::send(context_class, "alloc", &[]);
        let made = runtime::send(made, "initWithAPI:sharegroup:", &[2, group]);
        let ready = made != 0 && runtime::send(context_class, "setCurrentContext:", &[made]) & 1 != 0;
        counted::release(made);
        ready
    };
    let info = load(0, 0, from, options, &mut error);
    if borrowed {
        unsafe { opengl::glFinish() };
        runtime::send(context_class, "setCurrentContext:", &[0]);
    } else if info != 0 {
        upload::unbind(target(info, 0));
    }
    deliver_on(queue, info, error, handler);
}

extern "C" fn file_later(this: Id, _: Sel, path: Id, options: Id, queue: usize, handler: usize) {
    load_later(this, from_file, path, options, queue, handler);
}

extern "C" fn url_later(this: Id, _: Sel, url: Id, options: Id, queue: usize, handler: usize) {
    load_later(this, from_url, url, options, queue, handler);
}

extern "C" fn data_later(this: Id, _: Sel, contents: Id, options: Id, queue: usize, handler: usize) {
    load_later(this, from_data, contents, options, queue, handler);
}

extern "C" fn picture_later(this: Id, _: Sel, picture: Id, options: Id, queue: usize, handler: usize) {
    load_later(this, from_picture, picture, options, queue, handler);
}

extern "C" fn cube_file_later(this: Id, _: Sel, path: Id, options: Id, queue: usize, handler: usize) {
    load_later(this, cube_from_file, path, options, queue, handler);
}

extern "C" fn cube_url_later(this: Id, _: Sel, url: Id, options: Id, queue: usize, handler: usize) {
    load_later(this, cube_from_url, url, options, queue, handler);
}

extern "C" fn cube_files_later(this: Id, _: Sel, paths: Id, options: Id, queue: usize, handler: usize) {
    load_later(this, cube_from_files, paths, options, queue, handler);
}

fn deliver_on(queue: usize, info: Id, error: Id, handler: usize) {
    if handler == 0 {
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    for object in [info, error].into_iter().filter(|&object| object != 0) {
        counted::keep(object);
    }
    let work = Box::new(move || {
        let header = copied as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(copied, info, error);
        block_release(copied as *mut BlockHeader);
        for object in [info, error].into_iter().filter(|&object| object != 0) {
            counted::release(object);
        }
    });
    if queue == 0 {
        run_loop::post(run_loop::Work::Native(work));
    } else {
        send_copied(queue, closure_block(work));
    }
}
