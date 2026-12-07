//! OpenGL ES texture upload and error helpers for `GLKTextureLoader`.
//!
//! Used by `super::glkit` to convert any supported `CGImage` bitmap layout into packed straight
//! RGBA8 bytes, reset and restore GL pixel-unpack state around `glTexImage2D`, delete the texture
//! on upload failure, and autorelease `GLKTextureLoaderErrorDomain` errors.
//!
//! Uses `super::{drawing, eagl, opengl}`, `crate::apple::services::extras`,
//! `crate::apple::shared::counted`, and `crate::apple_objects::runtime::Id`.
//!
//! Main parts, in order: error constants, `write_loader_error`, and `upload_bitmap_texture`.

use super::drawing;
use super::eagl;
use super::opengl::{
    core_function, glBindBuffer, glBindTexture, glGenTextures, glGetError, glGetIntegerv, glPixelStorei, glTexImage2D,
    glTexParameteri, CLAMP_TO_EDGE, LINEAR, PIXEL_UNPACK_BUFFER, PIXEL_UNPACK_BUFFER_BINDING, RGBA,
    TEXTURE_BINDING_TWO_DIMENSIONAL, TEXTURE_MAG_FILTER, TEXTURE_MIN_FILTER, TEXTURE_WRAP_HORIZONTAL,
    TEXTURE_WRAP_VERTICAL, UNPACK_ALIGNMENT, UNPACK_ROW_LENGTH, UNPACK_SKIP_PIXELS, UNPACK_SKIP_ROWS, UNSIGNED_BYTE,
};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

const TEXTURE_TARGET_TWO_DIMENSIONAL: u32 = 0x0DE1;
const TEXTURE_LOADER_ERROR_DOMAIN: &str = "GLKTextureLoaderErrorDomain";
const TEXTURE_LOADER_NO_CONTEXT_ERROR: isize = 12;

/// Writes an autoreleased `GLKTextureLoaderErrorDomain` error to `error_out` when non-null.
pub(super) fn write_loader_error(error_out: *mut Id, message: &str) {
    if !error_out.is_null() {
        let error = counted::autorelease(extras::error(
            TEXTURE_LOADER_ERROR_DOMAIN,
            TEXTURE_LOADER_NO_CONTEXT_ERROR,
            message,
        ));
        unsafe { *error_out = error };
    }
}

/// Uploads `bitmap` as a new `GL_TEXTURE_2D` in the current EGL context, restoring GL unpack state.
pub(super) fn upload_bitmap_texture(bitmap: &drawing::Bitmap) -> Option<u32> {
    if eagl::current_egl_context() == 0 || bitmap.width == 0 || bitmap.height == 0 {
        return None;
    }
    let pixels = bitmap.straight_rgba()?;
    let mut previous = 0i32;
    let mut unpack_alignment = 4i32;
    let mut unpack_buffer = 0i32;
    let mut unpack_row = 0i32;
    let mut unpack_skip_rows = 0i32;
    let mut unpack_skip_pixels = 0i32;
    let mut created = 0u32;
    let is_es1 = eagl::current_is_es1();
    unsafe {
        while glGetError() != 0 {}
        glGetIntegerv(TEXTURE_BINDING_TWO_DIMENSIONAL, &mut previous);
        glGetIntegerv(UNPACK_ALIGNMENT, &mut unpack_alignment);
        glPixelStorei(UNPACK_ALIGNMENT, 1);
        if !is_es1 {
            glGetIntegerv(PIXEL_UNPACK_BUFFER_BINDING, &mut unpack_buffer);
            glGetIntegerv(UNPACK_ROW_LENGTH, &mut unpack_row);
            glGetIntegerv(UNPACK_SKIP_ROWS, &mut unpack_skip_rows);
            glGetIntegerv(UNPACK_SKIP_PIXELS, &mut unpack_skip_pixels);
            glBindBuffer(PIXEL_UNPACK_BUFFER, 0);
            glPixelStorei(UNPACK_ROW_LENGTH, 0);
            glPixelStorei(UNPACK_SKIP_ROWS, 0);
            glPixelStorei(UNPACK_SKIP_PIXELS, 0);
            while glGetError() != 0 {}
        }
        glGenTextures(1, &mut created);
        let uploaded = if created != 0 {
            glBindTexture(TEXTURE_TARGET_TWO_DIMENSIONAL, created);
            glTexParameteri(TEXTURE_TARGET_TWO_DIMENSIONAL, TEXTURE_MIN_FILTER, LINEAR as i32);
            glTexParameteri(TEXTURE_TARGET_TWO_DIMENSIONAL, TEXTURE_MAG_FILTER, LINEAR as i32);
            glTexParameteri(
                TEXTURE_TARGET_TWO_DIMENSIONAL,
                TEXTURE_WRAP_HORIZONTAL,
                CLAMP_TO_EDGE as i32,
            );
            glTexParameteri(
                TEXTURE_TARGET_TWO_DIMENSIONAL,
                TEXTURE_WRAP_VERTICAL,
                CLAMP_TO_EDGE as i32,
            );
            glTexImage2D(
                TEXTURE_TARGET_TWO_DIMENSIONAL,
                0,
                RGBA as i32,
                bitmap.width as i32,
                bitmap.height as i32,
                0,
                RGBA,
                UNSIGNED_BYTE,
                pixels.as_ptr().cast(),
            );
            glGetError() == 0
        } else {
            false
        };
        glBindTexture(TEXTURE_TARGET_TWO_DIMENSIONAL, previous as u32);
        glPixelStorei(UNPACK_ALIGNMENT, unpack_alignment);
        if !is_es1 {
            glBindBuffer(PIXEL_UNPACK_BUFFER, unpack_buffer as u32);
            glPixelStorei(UNPACK_ROW_LENGTH, unpack_row);
            glPixelStorei(UNPACK_SKIP_ROWS, unpack_skip_rows);
            glPixelStorei(UNPACK_SKIP_PIXELS, unpack_skip_pixels);
            while glGetError() != 0 {}
        }
        if !uploaded {
            if created != 0 {
                if let Some(delete_address) = core_function("glDeleteTextures") {
                    let delete_textures: unsafe extern "C" fn(i32, *const u32) = std::mem::transmute(delete_address);
                    delete_textures(1, &created);
                }
            }
            return None;
        }
    }
    Some(created)
}
