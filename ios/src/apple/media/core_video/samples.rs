//! CoreMedia `CMSampleBuffer`, `CMBlockBuffer`, and `CMFormatDescription` stand-ins.
//!
//! Used by `super::{lifetime, mod}` and `super::super::video_assets` (via `make_audio_sample`).
//! Uses `super::{lifetime, pixel_buffer, time}`, `crate::apple::shared::sound_format::Asbd`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: error constants and global sample/part tables, `Sample` and `Part` types,
//! public constructors (`make_image_sample`, `make_audio_sample`), `register`, cleanup hooks, and
//! C entry points.

use super::block_memory::BorrowedMemory;
use super::lifetime::{new_object, retained};
use super::pixel_buffer::with_buffer;
use super::time::CmTime;
use crate::apple::shared::counted;
use crate::apple::shared::sound_format::Asbd;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const BLOCK_BUFFER_PARAM_ERROR: i32 = -12760;
const BLOCK_BUFFER_BAD_OFFSET: i32 = -12762;
const MEDIA_TYPE_AUDIO: u32 = u32::from_be_bytes(*b"soun");
const MEDIA_TYPE_VIDEO: u32 = u32::from_be_bytes(*b"vide");

static SAMPLES: Mutex<Option<HashMap<Id, Sample>>> = Mutex::new(None);
static PARTS: Mutex<Option<HashMap<Id, Part>>> = Mutex::new(None);

/// Codec and parameter-set metadata stored on a video `CMFormatDescription`.
#[derive(Clone, Debug)]
pub struct VideoDescription {
    pub(crate) codec: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Stable heap allocation so `CMVideoFormatDescriptionGet*ParameterSetAtIndex` pointers stay valid.
    pub(crate) parameter_sets: Arc<Vec<Vec<u8>>>,
    pub(crate) nal_length_size: usize,
}

impl VideoDescription {
    /// Of pictures that are not packed, as a camera gives them.
    pub fn unpacked(codec: u32, width: u32, height: u32) -> Self {
        Self {
            codec,
            width,
            height,
            parameter_sets: Arc::default(),
            nal_length_size: 0,
        }
    }
}

/// Payload and timing metadata carried by a `CMSampleBuffer`.
pub struct Sample {
    pub image: Id,
    pub time: CmTime,
    pub decode_time: CmTime,
    pub duration: CmTime,
    pub frames: usize,
    pub sample_sizes: Vec<usize>,
    pub data: Arc<Vec<u8>>,
    pub format: Option<Arc<Asbd>>,
    /// Lazily or explicitly attached `CMBlockBuffer` and `CMFormatDescription` owned by this sample.
    pub(crate) block: Id,
    pub(crate) description: Id,
    /// Lazily created `NSArray` of `NSMutableDictionary` sample attachments.
    pub(crate) attachments: Id,
    pub(crate) data_ready: bool,
}

/// Shared bytes and format metadata backing a `CMBlockBuffer` or `CMFormatDescription`.
pub struct Part {
    pub(crate) data: Arc<Vec<u8>>,
    pub format: Option<Arc<Asbd>>,
    pub(crate) media_type: u32,
    pub(crate) media_subtype: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) video: Option<VideoDescription>,
    pub(crate) extensions: Id,
    /// Memory blocks a game handed to a `CMBlockBuffer`; the first is its bytes while `data` is empty.
    pub(crate) borrowed: Vec<BorrowedMemory>,
    /// Whether a game was given the address of the bytes, and the bytes that had to move since then.
    pub(crate) shown: AtomicBool,
    pub(crate) moved: Vec<Arc<Vec<u8>>>,
}

impl Part {
    /// The buffer's bytes for a game that keeps their address.
    pub(crate) fn shown_bytes(&self) -> &[u8] {
        self.shown.store(true, Ordering::Relaxed);
        self.bytes()
    }

    /// Puts other bytes in place of `data`. Those a game has the address of stay until the buffer dies.
    pub(crate) fn replace_data(&mut self, data: Vec<u8>) {
        let old = std::mem::replace(&mut self.data, Arc::new(data));
        if std::mem::take(self.shown.get_mut()) && !old.is_empty() {
            self.moved.push(old);
        }
    }

    /// The buffer's bytes, wherever they are kept.
    pub fn bytes(&self) -> &[u8] {
        match self.borrowed.first() {
            Some(memory) if self.data.is_empty() => memory.bytes(),
            _ => &self.data,
        }
    }

    /// The buffer's bytes for writing in place.
    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        match self.borrowed.first_mut() {
            Some(memory) if self.data.is_empty() => memory.bytes_mut(),
            _ => Arc::make_mut(&mut self.data).as_mut_slice(),
        }
    }
}

/// Creates a `CMSampleBuffer` wrapping pixel buffer `image` at `time`, retaining `image`.
pub fn make_image_sample(image: Id, time: CmTime, duration: CmTime) -> Id {
    retained(image);
    make_sample(Sample {
        image,
        time,
        decode_time: CmTime::INVALID,
        duration,
        frames: 1,
        sample_sizes: Vec::new(),
        data: Arc::default(),
        format: None,
        block: 0,
        description: 0,
        attachments: 0,
        data_ready: true,
    })
}

/// Creates an audio `CMSampleBuffer` holding `samples` (frames or packets) and `frames` total frames.
pub fn make_audio_sample(data: Vec<u8>, format: Asbd, samples: usize, frames: usize, time: CmTime) -> Id {
    let duration = CmTime::new(frames as i64, format.rate.round().clamp(1.0, i32::MAX as f64) as i32);
    let data_length = data.len();
    make_sample(Sample {
        image: 0,
        time,
        decode_time: CmTime::INVALID,
        duration,
        frames: samples,
        sample_sizes: if samples == 1 { vec![data_length] } else { Vec::new() },
        data: Arc::new(data),
        format: Some(Arc::new(format)),
        block: 0,
        description: 0,
        attachments: 0,
        data_ready: true,
    })
}

/// Creates a standalone `CMBlockBuffer` backed by `data`.
pub fn make_block_part(data: Vec<u8>) -> Id {
    let object = new_object("CMBlockBuffer");
    PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            object,
            Part {
                data: Arc::new(data),
                format: None,
                media_type: 0,
                media_subtype: 0,
                width: 0,
                height: 0,
                video: None,
                extensions: 0,
                borrowed: Vec::new(),
                shown: AtomicBool::new(false),
                moved: Vec::new(),
            },
        );
    object
}

/// Creates a standalone video `CMFormatDescription` with optional retained `extensions` dictionary.
pub fn make_video_description_part(video: VideoDescription, extensions: Id) -> Id {
    if extensions != 0 {
        counted::retain(extensions);
    }
    let object = new_object("CMFormatDescription");
    PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            object,
            Part {
                data: Arc::default(),
                format: None,
                media_type: MEDIA_TYPE_VIDEO,
                media_subtype: video.codec,
                width: video.width,
                height: video.height,
                video: Some(video),
                extensions,
                borrowed: Vec::new(),
                shown: AtomicBool::new(false),
                moved: Vec::new(),
            },
        );
    object
}

/// Creates a sound's `CMFormatDescription` with optional retained `extensions` dictionary.
pub fn make_audio_description_part(format: Asbd, extensions: Id) -> Id {
    if extensions != 0 {
        counted::retain(extensions);
    }
    let object = new_object("CMFormatDescription");
    PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            object,
            Part {
                data: Arc::default(),
                media_type: MEDIA_TYPE_AUDIO,
                media_subtype: format.format,
                format: Some(Arc::new(format)),
                width: 0,
                height: 0,
                video: None,
                extensions,
                borrowed: Vec::new(),
                shown: AtomicBool::new(false),
                moved: Vec::new(),
            },
        );
    object
}

/// Creates a `CMFormatDescription` of any media kind, retaining `extensions`.
pub fn make_description_part(media_type: u32, media_subtype: u32, extensions: Id) -> Id {
    if extensions != 0 {
        counted::retain(extensions);
    }
    let object = new_object("CMFormatDescription");
    PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            object,
            Part {
                data: Arc::default(),
                format: None,
                media_type,
                media_subtype,
                width: 0,
                height: 0,
                video: None,
                extensions,
                borrowed: Vec::new(),
                shown: AtomicBool::new(false),
                moved: Vec::new(),
            },
        );
    object
}

/// How long each sample lasts when `samples` of them last `total` together.
pub fn per_sample(total: CmTime, samples: usize) -> CmTime {
    let count = i64::try_from(samples).unwrap_or(i64::MAX);
    if count <= 1 || !total.is_numeric() {
        return total;
    }
    if total.value % count == 0 {
        return CmTime {
            value: total.value / count,
            ..total
        };
    }
    let finer = i64::from(total.timescale).saturating_mul(count);
    match i32::try_from(finer) {
        Ok(timescale) => CmTime { timescale, ..total },
        Err(_) => CmTime {
            value: total.value / count,
            ..total
        },
    }
}

/// How long `samples` of them last when each lasts `each`.
pub fn whole_duration(each: CmTime, samples: usize) -> CmTime {
    if samples <= 1 || !each.is_numeric() {
        return each;
    }
    let count = i64::try_from(samples).unwrap_or(i64::MAX);
    CmTime {
        value: each.value.saturating_mul(count),
        ..each
    }
}

/// How long all of a buffer's samples last.
pub fn sample_total_duration(sample: Id) -> CmTime {
    with_sample(sample, |entry| entry.duration).unwrap_or(CmTime::INVALID)
}

/// The bytes all of a buffer's samples take.
pub fn sample_total_size(sample: Id) -> usize {
    with_sample(sample, |entry| {
        if !entry.sample_sizes.is_empty() {
            entry.sample_sizes.iter().sum()
        } else if entry.block != 0 {
            with_part(entry.block, |part| part.bytes().len()).unwrap_or(0)
        } else {
            entry.data.len()
        }
    })
    .unwrap_or(0)
}

/// Creates a `CMSampleBuffer` from an existing `CMBlockBuffer` and `CMFormatDescription`, retaining both.
#[allow(clippy::too_many_arguments)]
pub fn make_sample_with_parts(
    block: Id,
    description: Id,
    time: CmTime,
    decode_time: CmTime,
    duration: CmTime,
    frames: usize,
    sample_sizes: Vec<usize>,
    data_ready: bool,
) -> Id {
    if block != 0 {
        retained(block);
    }
    if description != 0 {
        retained(description);
    }
    make_sample(Sample {
        image: 0,
        time,
        decode_time,
        duration,
        frames,
        sample_sizes,
        data: Arc::default(),
        format: None,
        block,
        description,
        attachments: 0,
        data_ready,
    })
}

/// Runs `callback` with an immutable reference to a tracked `CMSampleBuffer`.
pub fn with_sample_ref<Output>(object: Id, callback: impl FnOnce(&Sample) -> Output) -> Option<Output> {
    SAMPLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .map(callback)
}

/// Runs `callback` with a mutable reference to a tracked `CMSampleBuffer`.
pub fn with_sample_mut<Output>(object: Id, callback: impl FnOnce(&mut Sample) -> Output) -> Option<Output> {
    with_sample(object, callback)
}

/// Runs `callback` with an immutable reference to a tracked `CMBlockBuffer` or `CMFormatDescription`.
pub fn with_part_ref<Output>(object: Id, callback: impl FnOnce(&Part) -> Output) -> Option<Output> {
    with_part(object, callback)
}

/// Runs `callback` with a mutable reference to a tracked `CMBlockBuffer` or `CMFormatDescription`.
pub fn with_part_mut<Output>(object: Id, callback: impl FnOnce(&mut Part) -> Output) -> Option<Output> {
    PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()?
        .get_mut(&object)
        .map(callback)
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
    registry.function("CMSampleBufferDataIsReady", sample_data_is_ready as usize);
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
    let removed = SAMPLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|samples| samples.remove(&object));
    if let Some(sample) = removed {
        if sample.attachments != 0 {
            counted::release(sample.attachments);
        }
        [sample.image, sample.block, sample.description]
    } else {
        [0, 0, 0]
    }
}

pub(super) fn remove_part(object: Id) {
    let removed = PARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|parts| parts.remove(&object));
    if let Some(part) = removed {
        if part.extensions != 0 {
            counted::release(part.extensions);
        }
    }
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
    let (width, height, pixel_format) = with_buffer(image, |buffer| {
        (buffer.width as u32, buffer.height as u32, buffer.format)
    })
    .unwrap_or((0, 0, 0));
    let (media_type, media_subtype) = match format.as_ref() {
        Some(audio) => (MEDIA_TYPE_AUDIO, audio.format),
        None => (MEDIA_TYPE_VIDEO, pixel_format),
    };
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
                media_type,
                media_subtype,
                width,
                height,
                video: None,
                extensions: 0,
                borrowed: Vec::new(),
                shown: AtomicBool::new(false),
                moved: Vec::new(),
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

extern "C" fn sample_data_is_ready(sample: Id) -> u8 {
    with_sample(sample, |entry| u8::from(entry.data_ready)).unwrap_or(0)
}

/// Implements `CMSampleBufferGetDataBuffer`; returns an attached or lazily created `CMBlockBuffer`.
pub extern "C" fn sample_data_buffer(sample: Id) -> Id {
    let existing = with_sample(sample, |entry| {
        if entry.block != 0 {
            Some(entry.block)
        } else if entry.format.is_none() && entry.data.is_empty() {
            Some(0)
        } else {
            None
        }
    })
    .flatten();
    if let Some(block) = existing {
        return block;
    }
    part(sample, |entry| &mut entry.block, "CMBlockBuffer")
}

pub extern "C" fn sample_format_description(sample: Id) -> Id {
    if with_sample(sample, |_| ()).is_none() {
        return 0;
    }
    part(sample, |entry| &mut entry.description, "CMFormatDescription")
}

extern "C" fn block_data_length(block: Id) -> usize {
    with_part(block, |entry| entry.bytes().len()).unwrap_or(0)
}

/// Implements `CMBlockBufferCopyDataBytes(block, offset, length, destination)`.
extern "C" fn block_copy_bytes(block: Id, offset: usize, length: usize, destination: *mut u8) -> i32 {
    if destination.is_null() {
        return BLOCK_BUFFER_PARAM_ERROR;
    }
    with_part(block, |entry| {
        match entry.bytes().get(offset..offset.saturating_add(length)) {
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
        let bytes = entry.shown_bytes();
        if offset > bytes.len() {
            return BLOCK_BUFFER_BAD_OFFSET;
        }
        unsafe {
            if !at_offset.is_null() {
                *at_offset = bytes.len() - offset;
            }
            if !total.is_null() {
                *total = bytes.len();
            }
            if !pointer.is_null() {
                *pointer = bytes.as_ptr() as usize + offset;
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
        if entry.media_type != 0 {
            entry.media_type
        } else if entry.format.is_some() {
            MEDIA_TYPE_AUDIO
        } else {
            MEDIA_TYPE_VIDEO
        }
    })
    .unwrap_or(0)
}

/// Packs `{width, height}` as two 32-bit integers for `CMVideoFormatDescriptionGetDimensions`.
extern "C" fn video_description_dimensions(description: Id) -> u64 {
    with_part(description, |entry| entry.width as u64 | (entry.height as u64) << 32).unwrap_or(0)
}
