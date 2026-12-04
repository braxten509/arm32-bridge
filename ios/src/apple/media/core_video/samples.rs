//! CoreMedia `CMSampleBuffer`, `CMBlockBuffer`, and `CMFormatDescription` stand-ins.
//!
//! Used by `super::{lifetime, mod}` and `super::super::video_assets` (via `make_audio_sample`).
//! Uses `super::{lifetime, pixel_buffer, time}`, `crate::apple::audio::audio_file::Asbd`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: error constants and global sample/part tables, `Sample` and `Part` types,
//! public constructors (`make_image_sample`, `make_audio_sample`), `register`, cleanup hooks, and
//! C entry points.

use super::lifetime::{new_object, retained};
use super::pixel_buffer::with_buffer;
use super::time::CmTime;
use crate::apple::audio::audio_file::Asbd;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const BLOCK_BUFFER_PARAM_ERROR: i32 = -12760;
const BLOCK_BUFFER_BAD_OFFSET: i32 = -12762;

static SAMPLES: Mutex<Option<HashMap<Id, Sample>>> = Mutex::new(None);
static PARTS: Mutex<Option<HashMap<Id, Part>>> = Mutex::new(None);

/// Payload and timing metadata carried by a `CMSampleBuffer`.
pub struct Sample {
    pub image: Id,
    pub time: CmTime,
    pub duration: CmTime,
    pub frames: usize,
    pub data: Arc<Vec<u8>>,
    pub format: Option<Arc<Asbd>>,
    /// Lazily created `CMBlockBuffer` and `CMFormatDescription` owned by this sample.
    block: Id,
    description: Id,
}

/// Shared bytes and format metadata backing a `CMBlockBuffer` or `CMFormatDescription`.
struct Part {
    data: Arc<Vec<u8>>,
    format: Option<Arc<Asbd>>,
    width: u32,
    height: u32,
}

/// Creates a `CMSampleBuffer` wrapping pixel buffer `image` at `time`, retaining `image`.
pub fn make_image_sample(image: Id, time: CmTime, duration: CmTime) -> Id {
    retained(image);
    make_sample(Sample {
        image,
        time,
        duration,
        frames: 1,
        data: Arc::default(),
        format: None,
        block: 0,
        description: 0,
    })
}

/// Creates an audio `CMSampleBuffer` holding `samples` (frames or packets) and `frames` total frames.
pub fn make_audio_sample(data: Vec<u8>, format: Asbd, samples: usize, frames: usize, time: CmTime) -> Id {
    let duration = CmTime::new(frames as i64, format.rate.round().clamp(1.0, i32::MAX as f64) as i32);
    make_sample(Sample {
        image: 0,
        time,
        duration,
        frames: samples,
        data: Arc::new(data),
        format: Some(Arc::new(format)),
        block: 0,
        description: 0,
    })
}

/// Registers `CMSampleBuffer*`, `CMBlockBuffer*`, and `CM*FormatDescription*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CMSampleBufferGetImageBuffer", sample_image_buffer as usize);
    registry.function(
        "CMSampleBufferGetPresentationTimeStamp",
        sample_presentation_time as usize,
    );
    registry.function(
        "CMSampleBufferGetOutputPresentationTimeStamp",
        sample_presentation_time as usize,
    );
    registry.function("CMSampleBufferGetDuration", sample_duration as usize);
    registry.function("CMSampleBufferGetNumSamples", sample_count as usize);
    registry.function("CMSampleBufferIsValid", sample_is_valid as usize);
    registry.function("CMSampleBufferDataIsReady", sample_is_valid as usize);
    registry.function("CMSampleBufferGetDataBuffer", sample_data_buffer as usize);
    registry.function("CMSampleBufferGetFormatDescription", sample_format_description as usize);
    registry.function("CMBlockBufferGetDataLength", block_data_length as usize);
    registry.function("CMBlockBufferCopyDataBytes", block_copy_bytes as usize);
    registry.function("CMBlockBufferGetDataPointer", block_data_pointer as usize);
    registry.function(
        "CMAudioFormatDescriptionGetStreamBasicDescription",
        audio_description_basic as usize,
    );
    registry.function("CMFormatDescriptionGetMediaType", description_media_type as usize);
    registry.function(
        "CMVideoFormatDescriptionGetDimensions",
        video_description_dimensions as usize,
    );
}

/// Removes a freed `CMSampleBuffer` and returns its owned child object IDs for release.
pub(super) fn remove_sample(object: Id) -> [Id; 3] {
    SAMPLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|samples| samples.remove(&object))
        .map(|sample| [sample.image, sample.block, sample.description])
        .unwrap_or([0, 0, 0])
}

pub(super) fn remove_part(object: Id) {
    PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .map(|parts| parts.remove(&object));
}

fn make_sample(sample: Sample) -> Id {
    let object = new_object("CMSampleBuffer");
    SAMPLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, sample);
    object
}

fn with_sample<Output>(object: Id, callback: impl FnOnce(&mut Sample) -> Output) -> Option<Output> {
    SAMPLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()?
        .get_mut(&object)
        .map(callback)
}

fn with_part<Output>(object: Id, callback: impl FnOnce(&Part) -> Output) -> Option<Output> {
    PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .map(callback)
}

/// Lazily allocates and caches the sample's `CMBlockBuffer` or `CMFormatDescription`.
fn part(sample: Id, slot: fn(&mut Sample) -> &mut Id, class: &str) -> Id {
    let Some((existing, data, format, image)) = with_sample(sample, |entry| {
        (*slot(entry), entry.data.clone(), entry.format.clone(), entry.image)
    }) else {
        return 0;
    };
    if existing != 0 {
        return existing;
    }
    let (width, height) = with_buffer(image, |buffer| (buffer.width as u32, buffer.height as u32)).unwrap_or((0, 0));
    let object = new_object(class);
    PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            object,
            Part {
                data,
                format,
                width,
                height,
            },
        );
    with_sample(sample, |entry| *slot(entry) = object);
    object
}

extern "C" fn sample_image_buffer(sample: Id) -> Id {
    with_sample(sample, |entry| entry.image).unwrap_or(0)
}

extern "C" fn sample_presentation_time(sample: Id) -> CmTime {
    with_sample(sample, |entry| entry.time).unwrap_or(CmTime::INVALID)
}

extern "C" fn sample_duration(sample: Id) -> CmTime {
    with_sample(sample, |entry| entry.duration).unwrap_or(CmTime::INVALID)
}

extern "C" fn sample_count(sample: Id) -> i64 {
    with_sample(sample, |entry| entry.frames as i64).unwrap_or(0)
}

extern "C" fn sample_is_valid(sample: Id) -> u8 {
    with_sample(sample, |_| 1).unwrap_or(0)
}

/// Implements `CMSampleBufferGetDataBuffer`; audio samples return a block buffer, images return 0.
extern "C" fn sample_data_buffer(sample: Id) -> Id {
    if with_sample(sample, |entry| entry.format.is_none()).unwrap_or(true) {
        return 0;
    }
    part(sample, |entry| &mut entry.block, "CMBlockBuffer")
}

extern "C" fn sample_format_description(sample: Id) -> Id {
    if with_sample(sample, |_| ()).is_none() {
        return 0;
    }
    part(sample, |entry| &mut entry.description, "CMFormatDescription")
}

extern "C" fn block_data_length(block: Id) -> usize {
    with_part(block, |entry| entry.data.len()).unwrap_or(0)
}

/// Implements `CMBlockBufferCopyDataBytes(block, offset, length, destination)`.
extern "C" fn block_copy_bytes(block: Id, offset: usize, length: usize, destination: *mut u8) -> i32 {
    if destination.is_null() {
        return BLOCK_BUFFER_PARAM_ERROR;
    }
    with_part(block, |entry| {
        match entry.data.get(offset..offset.saturating_add(length)) {
            Some(bytes) => {
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), destination, bytes.len()) };
                0
            }
            None => BLOCK_BUFFER_BAD_OFFSET,
        }
    })
    .unwrap_or(BLOCK_BUFFER_PARAM_ERROR)
}

/// Implements `CMBlockBufferGetDataPointer(block, offset, *lengthAtOffset, *totalLength, *pointer)`.
extern "C" fn block_data_pointer(
    block: Id,
    offset: usize,
    at_offset: *mut usize,
    total: *mut usize,
    pointer: *mut usize,
) -> i32 {
    with_part(block, |entry| {
        if offset > entry.data.len() {
            return BLOCK_BUFFER_BAD_OFFSET;
        }
        unsafe {
            if !at_offset.is_null() {
                *at_offset = entry.data.len() - offset;
            }
            if !total.is_null() {
                *total = entry.data.len();
            }
            if !pointer.is_null() {
                *pointer = entry.data.as_ptr() as usize + offset;
            }
        }
        0
    })
    .unwrap_or(BLOCK_BUFFER_PARAM_ERROR)
}

/// Returns the `AudioStreamBasicDescription` pointer, valid while `description` stays alive.
extern "C" fn audio_description_basic(description: Id) -> usize {
    with_part(description, |entry| {
        entry
            .format
            .as_ref()
            .map(|format| Arc::as_ptr(format) as usize)
            .unwrap_or(0)
    })
    .unwrap_or(0)
}

/// Returns `'soun'` for audio format descriptions and `'vide'` for video descriptions.
extern "C" fn description_media_type(description: Id) -> u32 {
    with_part(description, |entry| {
        u32::from_be_bytes(if entry.format.is_some() { *b"soun" } else { *b"vide" })
    })
    .unwrap_or(0)
}

/// Packs `{width, height}` as two 32-bit integers for `CMVideoFormatDescriptionGetDimensions`.
extern "C" fn video_description_dimensions(description: Id) -> u64 {
    with_part(description, |entry| entry.width as u64 | (entry.height as u64) << 32).unwrap_or(0)
}
