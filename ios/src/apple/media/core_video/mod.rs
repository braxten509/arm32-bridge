//! CoreMedia times and sample buffers, plus CoreVideo pixel buffers and GL/Metal texture caches.
//!
//! Used by `crate::apple::register`, `crate::apple::core_data::keychain` (CoreFoundation retain/release hooks),
//! and `super::video_assets`. On iOS pixel buffers and GPU textures share memory; here they stay
//! synchronized via upload on write-unlock and GPU readback on lock.
//!
//! Main parts, in order: job submodules, companion tests, public re-exports, and `register`.

pub use gamebridge_base::apple::media::core_video::time;

mod attachments;
mod block_memory;
mod buffer_pool;
pub mod clocks;
mod color_attachments;
pub mod lifetime;
mod metal_texture_cache;
pub mod pixel_buffer;
mod sample_extras;
pub mod samples;
mod simple_queue;
mod texture_cache;
mod time_extras;

#[cfg(feature = "own_tests")]
mod core_video_tests;

use crate::apple::shared::object::define_class;
use crate::loader::symbols::Registry;

pub use attachments::attach as attach_named;
pub use attachments::note_text;
pub(crate) use attachments::{find as attachment_named, propagate as propagate_attachments};
pub(crate) use block_memory::{BorrowedMemory, MemoryRelease};
pub use clocks::{effective_rate, timebase_time};
pub use lifetime::{released, retained};
pub use pixel_buffer::{
    buffer_of, layout, make_buffer, with_locked_pixels, PixelBuffer, Plane, FORMAT_565, FORMAT_ARGB, FORMAT_BGRA,
    FORMAT_LUMA8, FORMAT_LUMA8 as FORMAT_L8, FORMAT_RGB24, FORMAT_RGBA, FORMAT_TWO_HALVES, FORMAT_YUV420_FULL_RANGE,
    FORMAT_YUV420_FULL_RANGE as FORMAT_420F, FORMAT_YUV420_VIDEO_RANGE, FORMAT_YUV420_VIDEO_RANGE as FORMAT_420V,
};
pub(crate) use sample_extras::{picture_sample, Timing};
pub use samples::{
    make_audio_description_part, make_block_part, make_description_part, make_sample_with_parts,
    make_video_description_part, per_sample, sample_total_duration, sample_total_size, whole_duration, with_part_mut,
    with_part_ref, with_sample_mut, with_sample_ref, VideoDescription,
};
pub use samples::{make_audio_sample, make_image_sample, Sample};
pub use samples::{sample_data_buffer, sample_format_description};
pub use texture_cache::{packed_pixels, store_pixels};
pub use time::combine as combine_times;
pub use time::{
    compare_times, time_from_seconds, CmTime, CmTimeMapping, CmTimeRange, TIME_INDEFINITE, TIME_NEGATIVE_INFINITY,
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
    time_extras::register(registry);
    clocks::register(registry);
    simple_queue::register(registry);
    attachments::register(registry);
    sample_extras::register(registry);
    samples::register(registry);
    pixel_buffer::register(registry);
    buffer_pool::register(registry);
    color_attachments::register(registry);
    texture_cache::register(registry);
    metal_texture_cache::register(registry);
}
