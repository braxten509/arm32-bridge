//! CoreMedia times and sample buffers, plus CoreVideo pixel buffers and GL ES texture cache.
//!
//! Used by `crate::apple::register`, `crate::apple::core_data::keychain` (CoreFoundation retain/release hooks),
//! and `super::video_assets`. On iOS pixel buffers and GL textures share memory; here they stay
//! synchronized via upload on write-unlock and GPU readback on lock.
//!
//! `CVMetal*` symbols are intentionally omitted so weak imports remain null and games choose
//! their OpenGL ES path. Main parts, in order: job submodules (`block_memory`, `lifetime`,
//! `pixel_buffer`, `samples`, `texture_cache`, `time`), companion tests, public re-exports, and
//! `register`.

mod block_memory;
mod lifetime;
mod pixel_buffer;
mod samples;
mod texture_cache;
mod time;

#[cfg(test)]
mod core_video_tests;

use crate::apple::shared::object::define_class;
use crate::loader::symbols::Registry;

pub(crate) use block_memory::{BorrowedMemory, MemoryRelease};
pub use lifetime::{released, retained};
pub use pixel_buffer::{
    buffer_of, layout, make_buffer, with_locked_pixels, PixelBuffer, Plane, FORMAT_565, FORMAT_ARGB, FORMAT_BGRA,
    FORMAT_LUMA8, FORMAT_LUMA8 as FORMAT_L8, FORMAT_RGB24, FORMAT_RGBA, FORMAT_YUV420_FULL_RANGE,
    FORMAT_YUV420_FULL_RANGE as FORMAT_420F, FORMAT_YUV420_VIDEO_RANGE, FORMAT_YUV420_VIDEO_RANGE as FORMAT_420V,
};
pub use samples::{make_audio_sample, make_image_sample, Sample};
pub(crate) use samples::{
    make_block_part, make_sample_with_parts, make_video_description_part, with_part_mut, with_part_ref,
    with_sample_mut, with_sample_ref, VideoDescription,
};
pub use texture_cache::{packed_pixels, store_pixels};
pub use time::{
    compare_times, time_from_seconds, CmTime, CmTimeRange, TIME_INDEFINITE, TIME_NEGATIVE_INFINITY,
    TIME_POSITIVE_INFINITY, TIME_ROUNDED, TIME_VALID,
};

/// Registers CoreMedia and CoreVideo classes, C entry points, and exported key constants.
pub fn register(registry: &mut Registry) {
    for name in [
        "CVPixelBuffer",
        "CVOpenGLESTextureCache",
        "CVOpenGLESTexture",
        "CMSampleBuffer",
        "CMBlockBuffer",
        "CMFormatDescription",
    ] {
        define_class(name, "NSObject", 8);
    }
    time::register(registry);
    samples::register(registry);
    pixel_buffer::register(registry);
    texture_cache::register(registry);
}
