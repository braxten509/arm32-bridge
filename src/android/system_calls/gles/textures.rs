//! OpenGL ES texture handlers: S3TC software decoding, 2x texture packs, and 3D OES uploads.
//!
//! Used by `super::handler` (and scanned by `super::names`). Uses `super` buffer/pointer helpers,
//! `super::super::s3tc`, `crate::game_tweaks::texture_pack`, and `crate::engine::{log, runtime}`.
//!
//! Main parts, in order: GL texture constants, `handler` dispatch for 2D/3D/compressed textures,
//! S3TC driver-capability probing and fallback decoding, and 2x texture-pack upload helpers.

use std::ffi::c_void;
use std::sync::atomic::Ordering;

use super::super::s3tc;
use super::{bound, guest_pointer, unpack_pointer, GL_PIXEL_UNPACK_BUFFER};
use crate::engine::log;
use crate::engine::runtime::{mem, ArgSource, Args, Handler, Ret};
use crate::game_tweaks::texture_pack;
use crate::handler;

// GL_TEXTURE_2D, GL_TEXTURE_BINDING_2D, GL_UNPACK_ALIGNMENT, GL_MAX_TEXTURE_SIZE.
const TEXTURE_TWO_DIM: u32 = 0x0DE1;
const TEXTURE_BINDING_TWO_DIM: u32 = 0x8069;
const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;
const GL_MAX_TEXTURE_SIZE: u32 = 0x0D33;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "glCompressedTexImage2D" => handler!(|uc, args| {
            let (target, level, format, width, height, border, size, data) = (
                args.u32(),
                args.i32(),
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.u32(),
            );
            unsafe {
                match decode_upload(format, width, height, size, data) {
                    // Unsized GL_RGBA works on GLES2 and 3 contexts; sRGB needs the sized one.
                    Some(pixels) => host!("glTexImage2D", fn(u32, i32, i32, i32, i32, i32, u32, u32, *const u8))(
                        target,
                        level,
                        if s3tc::is_srgb(format) { 0x8C43 } else { 0x1908 } as i32,
                        width,
                        height,
                        border,
                        0x1908,
                        0x1401,
                        pixels.as_ptr(),
                    ),
                    None => host!(
                        "glCompressedTexImage2D",
                        fn(u32, i32, u32, i32, i32, i32, i32, *mut c_void)
                    )(
                        target, level, format, width, height, border, size, unpack_pointer(data)
                    ),
                }
            }
            Ret::Void
        }),
        "glCompressedTexSubImage2D" => handler!(|uc, args| {
            let (target, level, x, y, width, height, format, size, data) = (
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.i32(),
                args.u32(),
            );
            unsafe {
                match decode_upload(format, width, height, size, data) {
                    Some(pixels) => host!("glTexSubImage2D", fn(u32, i32, i32, i32, i32, i32, u32, u32, *const u8))(
                        target,
                        level,
                        x,
                        y,
                        width,
                        height,
                        0x1908,
                        0x1401,
                        pixels.as_ptr(),
                    ),
                    None => {
                        host!(
                            "glCompressedTexSubImage2D",
                            fn(u32, i32, i32, i32, i32, i32, u32, i32, *mut c_void)
                        )(target, level, x, y, width, height, format, size, unpack_pointer(data))
                    }
                }
            }
            Ret::Void
        }),
        // Through the picture pack (texture_pack.rs) when the game has one.
        "glTexImage2D" => handler!(|uc, args| {
            let (target, level, internal, width, height, border, format, kind, data) = (
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            tex_image_2d(target, level, internal, width, height, border, format, kind, data);
            Ret::Void
        }),
        "glTexSubImage2D" => handler!(|uc, args| {
            let (target, level, x, y, width, height, format, kind, data) = (
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            tex_sub_image_2d(target, level, x, y, width, height, format, kind, data);
            Ret::Void
        }),
        // A copy of the screen is 1x.
        "glCopyTexImage2D" => handler!(|uc, args| {
            let (target, level, internal, x, y, width, height, border) = (
                args.u32(),
                args.i32(),
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
            );
            if level == 0 && target == TEXTURE_TWO_DIM && texture_pack::active() {
                texture_pack::forget(integer(TEXTURE_BINDING_TWO_DIM) as u32);
            }
            unsafe {
                host!("glCopyTexImage2D", fn(u32, i32, u32, i32, i32, i32, i32, i32))(
                    target, level, internal, x, y, width, height, border,
                )
            };
            Ret::Void
        }),
        "glDeleteTextures" => handler!(|uc, args| {
            let (count, textures) = (args.i32(), args.u32());
            if texture_pack::active() {
                for i in 0..count.max(0) as u32 {
                    texture_pack::forget(mem().read_u32(textures + i * 4));
                }
            }
            unsafe { host!("glDeleteTextures", fn(i32, *mut c_void))(count, guest_pointer(textures)) };
            Ret::Void
        }),
        "glTexStorage2D" | "glTexStorage2DEXT" => {
            if name == "glTexStorage2D" {
                handler!(|uc, args| {
                    tex_storage("glTexStorage2D", args);
                    Ret::Void
                })
            } else {
                handler!(|uc, args| {
                    tex_storage("glTexStorage2DEXT", args);
                    Ret::Void
                })
            }
        }
        // OES_texture_3D: the extension's names for GLES3's own 3D texture
        // calls (same arguments), which every GLES3 phone has.
        "glTexImage3DOES" => handler!(|uc, args| {
            let (target, level, format, width, height, depth, border, layout, kind, pixels) = (
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            unsafe {
                host!(
                    "glTexImage3D",
                    fn(u32, i32, i32, i32, i32, i32, i32, u32, u32, *mut c_void)
                )(
                    target,
                    level,
                    format,
                    width,
                    height,
                    depth,
                    border,
                    layout,
                    kind,
                    unpack_pointer(pixels),
                )
            };
            Ret::Void
        }),
        "glTexSubImage3DOES" => handler!(|uc, args| {
            let (target, level, x, y, z, width, height, depth, layout, kind, pixels) = (
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            unsafe {
                host!(
                    "glTexSubImage3D",
                    fn(u32, i32, i32, i32, i32, i32, i32, i32, u32, u32, *mut c_void)
                )(
                    target,
                    level,
                    x,
                    y,
                    z,
                    width,
                    height,
                    depth,
                    layout,
                    kind,
                    unpack_pointer(pixels),
                )
            };
            Ret::Void
        }),
        "glCompressedTexImage3DOES" => handler!(|uc, args| {
            let (target, level, format, width, height, depth, border, size, data) = (
                args.u32(),
                args.i32(),
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.u32(),
            );
            unsafe {
                host!(
                    "glCompressedTexImage3D",
                    fn(u32, i32, u32, i32, i32, i32, i32, i32, *mut c_void)
                )(
                    target,
                    level,
                    format,
                    width,
                    height,
                    depth,
                    border,
                    size,
                    unpack_pointer(data),
                )
            };
            Ret::Void
        }),
        "glCompressedTexSubImage3DOES" => handler!(|uc, args| {
            let (target, level, x, y, z, width, height, depth, format, size, data) = (
                args.u32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.i32(),
                args.u32(),
            );
            unsafe {
                host!(
                    "glCompressedTexSubImage3D",
                    fn(u32, i32, i32, i32, i32, i32, i32, i32, u32, i32, *mut c_void)
                )(
                    target,
                    level,
                    x,
                    y,
                    z,
                    width,
                    height,
                    depth,
                    format,
                    size,
                    unpack_pointer(data),
                )
            };
            Ret::Void
        }),
        _ => None,
    }
}

fn tex_storage(name: &'static str, args: &mut Args) {
    let (target, levels, mut format, width, height) = (args.u32(), args.i32(), args.u32(), args.i32(), args.i32());
    if s3tc::is_s3tc(format) && !driver_takes(format) {
        format = decoded_format(format);
    }
    unsafe {
        if name == "glTexStorage2D" {
            host!("glTexStorage2D", fn(u32, i32, u32, i32, i32))(target, levels, format, width, height)
        } else {
            host!("glTexStorage2DEXT", fn(u32, i32, u32, i32, i32))(target, levels, format, width, height)
        }
    }
}

/// Whether the driver takes S3TC `format` itself; if not, the bridge decodes
/// it to RGBA8 (see `s3tc`). Asked once a context is current.
fn driver_takes(format: u32) -> bool {
    const ASKED: u8 = 1;
    const FULL_DXT: u8 = 2;
    const DXT1: u8 = 4;
    const SRGB: u8 = 8;
    static SUPPORT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    let mut support = SUPPORT.load(Ordering::Relaxed);
    if support & ASKED == 0 {
        let text = unsafe { host!("glGetString", fn(u32) -> *const libc::c_char)(0x1F03) }; // GL_EXTENSIONS
        if text.is_null() {
            return true;
        }
        let text = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy();
        let has = |name: &str| text.split_whitespace().any(|extension| extension == name);
        support = ASKED;
        if has("GL_EXT_texture_compression_s3tc") || has("GL_NV_texture_compression_s3tc") {
            support |= FULL_DXT;
        }
        if has("GL_EXT_texture_compression_dxt1") {
            support |= DXT1;
        }
        if has("GL_EXT_texture_compression_s3tc_srgb") || has("GL_NV_sRGB_formats") {
            support |= SRGB;
        }
        SUPPORT.store(support, Ordering::Relaxed);
        if support & FULL_DXT == 0 {
            log::line("[gles] driver lacks S3TC (DXT3/DXT5) textures: the bridge decodes them to RGBA8");
        }
    }
    if s3tc::is_srgb(format) {
        support & SRGB != 0
    } else if matches!(format, s3tc::DXT1_RGB | s3tc::DXT1_RGBA) {
        support & (FULL_DXT | DXT1) != 0
    } else {
        support & FULL_DXT != 0
    }
}

/// An uncompressed format to store S3TC `format` as.
fn decoded_format(format: u32) -> u32 {
    if s3tc::is_srgb(format) {
        0x8C43
    } else {
        0x8058
    } // GL_SRGB8_ALPHA8 / GL_RGBA8
}

/// S3TC data from the game that the driver can't take, decoded to RGBA8.
/// None: pass the call through unchanged (the driver takes the format, the
/// data sits in a pixel unpack buffer, or it is short).
fn decode_upload(format: u32, width: i32, height: i32, size: i32, data: u32) -> Option<Vec<u8>> {
    if !s3tc::is_s3tc(format) || driver_takes(format) || bound(GL_PIXEL_UNPACK_BUFFER) != 0 || width <= 0 || height <= 0
    {
        return None;
    }
    let pointer = guest_pointer(data) as *const u8;
    if pointer.is_null() {
        return None;
    }
    let length = (size.max(0) as usize).min(s3tc::data_size(format, width as u32, height as u32));
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    s3tc::decode(format, bytes, width as u32, height as u32)
}

fn integer(name: u32) -> i32 {
    let mut value = 0i32;
    unsafe { host!("glGetIntegerv", fn(u32, *mut i32))(name, &mut value) };
    value
}

/// GL's largest texture side, asked once.
fn max_texture_size() -> u32 {
    static SIZE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let known = SIZE.load(Ordering::Relaxed);
    if known != 0 {
        return known;
    }
    let size = integer(GL_MAX_TEXTURE_SIZE).max(0) as u32;
    SIZE.store(size, Ordering::Relaxed);
    size
}

/// Whether an upload to `target` might go through the picture pack (not when
/// its pixels come from a pixel unpack buffer: those are offsets, not game memory).
fn pack_upload(target: u32) -> bool {
    target == TEXTURE_TWO_DIM && texture_pack::active() && bound(GL_PIXEL_UNPACK_BUFFER) == 0
}

/// Runs an upload of the bridge's own pixels (rows packed tight), keeping the game's row alignment.
fn upload_packed(upload: impl FnOnce()) {
    let alignment = integer(GL_UNPACK_ALIGNMENT);
    if alignment != 1 {
        unsafe { host!("glPixelStorei", fn(u32, i32))(GL_UNPACK_ALIGNMENT, 1) };
    }
    upload();
    if alignment != 1 {
        unsafe { host!("glPixelStorei", fn(u32, i32))(GL_UNPACK_ALIGNMENT, alignment) };
    }
}

#[allow(clippy::too_many_arguments)]
fn tex_image_2d(
    target: u32,
    level: i32,
    internal: i32,
    width: i32,
    height: i32,
    border: i32,
    format: u32,
    kind: u32,
    data: u32,
) {
    use texture_pack::{Call, Image, GL_UNSIGNED_BYTE};
    let image = |internal: i32, width: i32, height: i32, format: u32, kind: u32, pixels: *const c_void| unsafe {
        host!(
            "glTexImage2D",
            fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void)
        )(target, level, internal, width, height, border, format, kind, pixels)
    };
    if !pack_upload(target) {
        return image(internal, width, height, format, kind, unpack_pointer(data));
    }
    let texture = integer(TEXTURE_BINDING_TWO_DIM) as u32;
    let call = Call {
        level,
        width,
        height,
        format,
        kind,
        data,
        ..Call::default()
    };
    match texture_pack::image(texture, call, max_texture_size()) {
        Image::AsAsked => image(internal, width, height, format, kind, unpack_pointer(data)),
        // Made from zeros, it stays zeros (GL leaves a texture made from nothing undefined).
        Image::Allocate { width, height, format } if data != 0 => {
            let zeros = vec![0u8; (width * height * texture_pack::channels(format).unwrap_or(4)) as usize];
            upload_packed(|| {
                image(
                    format as i32,
                    width as i32,
                    height as i32,
                    format,
                    GL_UNSIGNED_BYTE,
                    zeros.as_ptr() as *const c_void,
                )
            });
        }
        Image::Allocate { width, height, format } => image(
            format as i32,
            width as i32,
            height as i32,
            format,
            GL_UNSIGNED_BYTE,
            std::ptr::null(),
        ),
        Image::Replace {
            path,
            width: w,
            height: h,
            channels,
        } => match texture_pack::picture(&path, false) {
            Some(pixels) => {
                let format = if channels == 4 {
                    texture_pack::GL_RGBA
                } else {
                    texture_pack::GL_RGB
                };
                upload_packed(|| {
                    image(
                        format as i32,
                        w as i32 * 2,
                        h as i32 * 2,
                        format,
                        GL_UNSIGNED_BYTE,
                        pixels.as_ptr() as *const c_void,
                    )
                });
            }
            None => {
                texture_pack::forget(texture);
                image(internal, width, height, format, kind, unpack_pointer(data));
            }
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn tex_sub_image_2d(
    target: u32,
    level: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    format: u32,
    kind: u32,
    data: u32,
) {
    use texture_pack::{pixel_size, row_stride, Call, SubImage};
    let pass = || unsafe {
        host!(
            "glTexSubImage2D",
            fn(u32, i32, i32, i32, i32, i32, u32, u32, *mut c_void)
        )(target, level, x, y, width, height, format, kind, unpack_pointer(data))
    };
    if !pack_upload(target) {
        return pass();
    }
    let texture = integer(TEXTURE_BINDING_TWO_DIM) as u32;
    let alignment = integer(GL_UNPACK_ALIGNMENT).max(1) as u32;
    let stride = pixel_size(format, kind).map_or(0, |size| row_stride(width.max(0) as u32, size, alignment));
    let call = Call {
        level,
        x,
        y,
        width,
        height,
        format,
        kind,
        data,
    };
    match texture_pack::sub_image(texture, call, stride) {
        SubImage::AsAsked => pass(),
        SubImage::Upscale { x, y } => upscale_piece(target, level, x, y, call, stride),
        SubImage::Rows {
            path,
            width: w,
            channels,
            first_row,
            rows,
            x,
            y,
            last,
        } => {
            let row_bytes = (w * 2 * channels as u32) as usize;
            let (start, end) = (first_row as usize * row_bytes, (first_row + rows) as usize * row_bytes);
            match texture_pack::picture(&path, !last) {
                Some(pixels) if end <= pixels.len() => upload_packed(|| unsafe {
                    let format = if channels == 4 {
                        texture_pack::GL_RGBA
                    } else {
                        texture_pack::GL_RGB
                    };
                    host!("glTexSubImage2D", fn(u32, i32, i32, i32, i32, i32, u32, u32, *const u8))(
                        target,
                        level,
                        x,
                        y,
                        w as i32 * 2,
                        rows as i32,
                        format,
                        texture_pack::GL_UNSIGNED_BYTE,
                        pixels[start..].as_ptr(),
                    )
                }),
                _ => upscale_piece(target, level, x, y, call, stride),
            }
        }
    }
}

/// A game piece put into a 2x texture, made 2x on the CPU and put at (x, y) (already doubled).
fn upscale_piece(target: u32, level: i32, x: i32, y: i32, call: texture_pack::Call, stride: u32) {
    use texture_pack::{channels, pixel_size, to_bytes, upscale, GL_UNSIGNED_BYTE};
    let (width, height) = (call.width as u32, call.height as u32);
    let (Some(size), Some(count)) = (pixel_size(call.format, call.kind), channels(call.format)) else {
        return;
    };
    let length = stride as usize * (height as usize - 1) + (width * size) as usize;
    let Some(pixels) = to_bytes(
        mem().bytes(call.data, length),
        width,
        height,
        stride,
        call.format,
        call.kind,
    ) else {
        return;
    };
    let doubled = upscale(&pixels, width, height, count);
    upload_packed(|| unsafe {
        host!("glTexSubImage2D", fn(u32, i32, i32, i32, i32, i32, u32, u32, *const u8))(
            target,
            level,
            x,
            y,
            width as i32 * 2,
            height as i32 * 2,
            call.format,
            GL_UNSIGNED_BYTE,
            doubled.as_ptr(),
        )
    });
}
