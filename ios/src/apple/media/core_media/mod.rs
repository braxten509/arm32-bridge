//! Core Media beyond plain sample buffers: buffer queues, tags, tagged groups and more descriptions.
//!
//! Used by `crate::apple::register` and `crate::apple::media::core_video` (`forget`). Uses
//! `crate::apple::media::core_video` and `crate::apple::shared`.
//!
//! Main parts, in order: job submodules, shared retain and release, `register`, and `forget`.

pub(in crate::apple::media) mod audio_formats;
mod audio_tap;
mod buffer_queue;
mod constants;
mod memory_pool;
mod metadata_formats;
mod other_formats;
mod queue_reading;
mod queue_triggers;
mod sample_makers;
mod sample_states;
mod tag_collections;
mod tagged_groups;
mod tags;
mod timebase_timers;

use crate::apple::media::core_video;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

pub(crate) use audio_formats::sound_description;
pub(in crate::apple::media) use audio_tap::{
    prepare_tap, process_tap, process_tap_realtime, tap_is_post_effects, unprepare_tap,
};
pub(super) use sample_states::note_callbacks;
pub(super) use tagged_groups::first_pixels as tagged_group_first_pixels;
pub(super) use timebase_timers::timebase_changed;

/// Takes one more reference to whatever Core Foundation object a game handed in.
fn retain_any(object: Id) -> Id {
    if object != 0 {
        core_video::retained(object);
        counted::retain(object);
    }
    object
}

/// Gives back a reference taken by `retain_any`.
fn release_any(object: Id) {
    if object != 0 {
        core_video::released(object);
        counted::release(object);
    }
}

/// Registers these parts of Core Media.
pub fn register(registry: &mut Registry) {
    buffer_queue::register(registry);
    queue_triggers::register(registry);
    tags::register(registry);
    tag_collections::register(registry);
    tagged_groups::register(registry);
    sample_states::register(registry);
    sample_makers::register(registry);
    audio_formats::register(registry);
    audio_tap::register(registry);
    other_formats::register(registry);
    metadata_formats::register(registry);
    memory_pool::register(registry);
    timebase_timers::register(registry);
    constants::register(registry);
}

/// Drops what these parts keep about a sample buffer or description that is going away.
pub(super) fn forget(object: Id) {
    sample_states::forget(object);
    audio_formats::forget(object);
    other_formats::forget(object);
    tagged_groups::forget(object);
}
