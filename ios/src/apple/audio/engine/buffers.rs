//! `AVAudioPCMBuffer`: samples in memory that a game fills or reads directly.
//!
//! Used by `super::{player, player_objects, files, converters, engine_objects, news}`. Uses
//! `super::{formats, trouble}` and `crate::apple::audio::{audio_file, audio_queue}` for the C
//! description of samples and their conversion to floats.
//!
//! Main parts, in order: `Samples` (the shared memory with its C buffer lists), making and finding
//! buffers, and the Objective-C handlers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::formats::{format_of, is_sound, is_together};
use super::trouble::refuse;
use crate::apple::audio::audio_file::{Asbd, FLAG_BIG_ENDIAN, FLAG_FLOAT, FLAG_NON_INTERLEAVED};
use crate::apple::audio::audio_queue::{read_pcm, write_pcm};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

const FLOAT_BITS: u32 = 32;
/// Larger buffers than this are a mistake, not a sound.
const MOST_BYTES: usize = 1 << 31;
/// A C buffer list is a count, then for each buffer its channels, its bytes and its address.
const LIST_HEAD_WORDS: usize = 1;
const LIST_BUFFER_WORDS: usize = 2;

/// Sample memory shared by the game, the players and the sound thread, as on an iPhone.
///
/// Apple does not copy a buffer when it is scheduled, so neither does this: a game that changes
/// the samples while they play hears the change.
pub struct Samples {
    pub format: Asbd,
    pub capacity: usize,
    length: AtomicU32,
    /// The samples themselves, zero at first. Kept as words so that every kind is aligned.
    memory: *mut [u64],
    /// The buffer list handed to the game, and the start of each channel.
    list: *mut [u64],
    channels: *mut [*mut u8],
}

// The memory is plain numbers read and written through raw pointers only; the game itself takes
// care not to fill what is playing, exactly as it must on an iPhone.
unsafe impl Send for Samples {}
unsafe impl Sync for Samples {}

impl Samples {
    pub fn new(format: Asbd, capacity: usize) -> Option<Samples> {
        if !is_sound(&format) {
            return None;
        }
        let channels = format.channels as usize;
        let sample_bytes = format.bits.div_ceil(8) as usize;
        let together = is_together(&format);
        let buffers = if together { 1 } else { channels };
        let plane = (format.bytes_per_frame as usize).checked_mul(capacity)?;
        let bytes = plane.checked_next_multiple_of(size_of::<u64>())?.checked_mul(buffers)?;
        if bytes > MOST_BYTES {
            return None;
        }
        // Each channel starts on a word of its own.
        let plane_words = plane.div_ceil(size_of::<u64>());
        let memory = Box::into_raw(vec![0u64; (plane_words * buffers).max(1)].into_boxed_slice());
        let start = memory as *mut u64;
        let addresses: Vec<*mut u8> = (0..channels)
            .map(|channel| match together {
                true => unsafe { (start as *mut u8).add(channel * sample_bytes) },
                false => unsafe { start.add(channel * plane_words) as *mut u8 },
            })
            .collect();
        let mut list = vec![buffers as u64];
        for buffer in 0..buffers {
            list.push(if together { channels as u64 } else { 1 });
            list.push(unsafe { start.add(buffer * plane_words) } as u64);
        }
        Some(Samples {
            format,
            capacity,
            length: AtomicU32::new(0),
            memory,
            list: Box::into_raw(list.into_boxed_slice()),
            channels: Box::into_raw(addresses.into_boxed_slice()),
        })
    }

    pub fn length(&self) -> usize {
        self.length.load(Ordering::Acquire) as usize
    }

    /// Says how many frames are filled, in the buffer lists too.
    pub fn set_length(&self, frames: usize) {
        let frames = frames.min(self.capacity);
        self.length.store(frames as u32, Ordering::Release);
        let bytes = (frames * self.format.bytes_per_frame as usize) as u32;
        let list = self.list as *mut u64;
        for buffer in 0..self.buffers() {
            // The byte count is the upper half of a buffer's first word.
            unsafe {
                let word = list.add(LIST_HEAD_WORDS + buffer * LIST_BUFFER_WORDS) as *mut u32;
                *word.add(1) = bytes;
            }
        }
    }

    pub fn list(&self) -> *mut u8 {
        self.list as *mut u8
    }

    fn buffers(&self) -> usize {
        match is_together(&self.format) {
            true => 1,
            false => self.format.channels as usize,
        }
    }

    /// Copies frames from `first` on into `out`, which is interleaved with `channels` channels.
    pub fn read(&self, first: usize, channels: usize, out: &mut [f32]) {
        let frames = (out.len() / channels).min(self.capacity.saturating_sub(first));
        let stored = self.format.channels as usize;
        for channel in 0..channels.min(stored.max(1)) {
            self.read_channel(channel, first, frames, &mut out[channel..], channels);
        }
        if stored == 1 {
            for frame in out.chunks_exact_mut(channels) {
                frame.fill(frame[0]);
            }
        }
    }

    fn read_channel(&self, channel: usize, first: usize, frames: usize, out: &mut [f32], step: usize) {
        let Some((start, stride, one)) = self.channel(channel, first) else {
            return;
        };
        let targets = out.iter_mut().step_by(step).take(frames);
        let plain = self.format.flags & (FLAG_FLOAT | FLAG_BIG_ENDIAN) == FLAG_FLOAT;
        if plain && self.format.bits == FLOAT_BITS && stride % size_of::<f32>() == 0 {
            for (index, target) in targets.enumerate() {
                *target = unsafe { (start.add(index * stride) as *const f32).read_volatile() };
            }
            return;
        }
        let mut value = Vec::with_capacity(1);
        for (index, target) in targets.enumerate() {
            let sample = unsafe { std::slice::from_raw_parts(start.add(index * stride), one.bytes_per_frame as usize) };
            value.clear();
            read_pcm(sample, &one, &mut value);
            *target = value[0];
        }
    }

    /// Fills frames from `first` on with interleaved `samples` of `channels` channels.
    pub fn write(&self, first: usize, channels: usize, samples: &[f32]) {
        let frames = (samples.len() / channels).min(self.capacity.saturating_sub(first));
        for channel in 0..self.format.channels as usize {
            let Some((start, stride, one)) = self.channel(channel, first) else {
                return;
            };
            for frame in 0..frames {
                let value = samples[frame * channels + channel.min(channels - 1)];
                let sample =
                    unsafe { std::slice::from_raw_parts_mut(start.add(frame * stride), one.bytes_per_frame as usize) };
                write_pcm(&[value], &one, sample);
            }
        }
    }

    /// The address of a channel's frame `first`, the bytes to its next one, and one sample's format.
    fn channel(&self, channel: usize, first: usize) -> Option<(*mut u8, usize, Asbd)> {
        if channel >= self.format.channels as usize || first >= self.capacity {
            return None;
        }
        let stride = self.format.bytes_per_frame as usize;
        let start = unsafe { *(self.channels as *const *mut u8).add(channel) };
        let bytes = self.format.bits.div_ceil(8);
        let one = Asbd {
            channels: 1,
            flags: self.format.flags & !FLAG_NON_INTERLEAVED,
            bytes_per_frame: bytes,
            bytes_per_packet: bytes,
            ..self.format
        };
        Some((unsafe { start.add(first * stride) }, stride, one))
    }
}

impl Drop for Samples {
    fn drop(&mut self) {
        unsafe {
            drop(Box::from_raw(self.memory));
            drop(Box::from_raw(self.list));
            drop(Box::from_raw(self.channels));
        }
    }
}

// ----- Buffer objects -----

static BUFFERS: Mutex<Option<HashMap<Id, Arc<Samples>>>> = Mutex::new(None);

fn buffers() -> MutexGuard<'static, Option<HashMap<Id, Arc<Samples>>>> {
    BUFFERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The samples of an `AVAudioPCMBuffer`; `None` for nil and other objects.
pub fn samples_of(buffer: Id) -> Option<Arc<Samples>> {
    buffers().as_ref()?.get(&buffer).cloned()
}

/// Makes an autoreleased buffer holding `samples`, interleaved with `channels` channels.
pub fn make_buffer(format: Id, channels: usize, samples: &[f32]) -> Id {
    let frames = samples.len() / channels;
    let buffer = runtime::alloc_instance(runtime::class_named("AVAudioPCMBuffer"));
    if init_with_format(buffer, 0, format, frames as u32) == 0 {
        return 0;
    }
    if let Some(made) = samples_of(buffer) {
        made.write(0, channels, samples);
        made.set_length(frames);
    }
    counted::autorelease(buffer)
}

pub(super) fn register() {
    let parent = define_class("AVAudioBuffer", "NSObject", 8);
    methods(
        parent,
        &[
            ("format", format as usize),
            ("audioBufferList", buffer_list as usize),
            ("mutableAudioBufferList", buffer_list as usize),
        ],
    );
    let class = define_class("AVAudioPCMBuffer", "AVAudioBuffer", 8);
    methods(
        class,
        &[
            ("initWithPCMFormat:frameCapacity:", init_with_format as usize),
            ("frameCapacity", frame_capacity as usize),
            ("frameLength", frame_length as usize),
            ("setFrameLength:", set_frame_length as usize),
            ("stride", stride as usize),
            ("floatChannelData", float_channels as usize),
            ("int16ChannelData", short_channels as usize),
            ("int32ChannelData", long_channels as usize),
            ("copyWithZone:", copy as usize),
            ("mutableCopyWithZone:", copy as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

extern "C" fn init_with_format(this: Id, _: Sel, format: Id, capacity: u32) -> Id {
    let Some(samples) = format_of(format).and_then(|format| Samples::new(format, capacity as usize)) else {
        return 0;
    };
    buffers()
        .get_or_insert_with(HashMap::new)
        .insert(this, Arc::new(samples));
    property_set_object(this, "format", format);
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            // Dropped after the table is free again: a large buffer takes a while.
            let samples = buffers().as_mut().and_then(|buffers| buffers.remove(&gone));
            drop(samples);
        });
    }
    this
}

extern "C" fn format(this: Id, _: Sel) -> Id {
    property_get(this, "format").unwrap_or(0) as Id
}

extern "C" fn buffer_list(this: Id, _: Sel) -> *mut u8 {
    samples_of(this).map_or(std::ptr::null_mut(), |samples| samples.list())
}

extern "C" fn frame_capacity(this: Id, _: Sel) -> u32 {
    samples_of(this).map_or(0, |samples| samples.capacity as u32)
}

extern "C" fn frame_length(this: Id, _: Sel) -> u32 {
    samples_of(this).map_or(0, |samples| samples.length() as u32)
}

extern "C" fn set_frame_length(this: Id, _: Sel, length: u32) {
    let Some(samples) = samples_of(this) else { return };
    if length as usize > samples.capacity {
        return refuse("length <= _imp->_frameCapacity");
    }
    samples.set_length(length as usize);
}

/// Samples from one frame to the next in a channel.
extern "C" fn stride(this: Id, _: Sel) -> usize {
    samples_of(this).map_or(0, |samples| match is_together(&samples.format) {
        true => samples.format.channels as usize,
        false => 1,
    })
}

fn channels_if(this: Id, float: bool, bits: u32) -> *const *mut u8 {
    samples_of(this)
        .filter(|samples| (samples.format.flags & FLAG_FLOAT != 0) == float && samples.format.bits == bits)
        .map_or(std::ptr::null(), |samples| samples.channels as *const *mut u8)
}

extern "C" fn float_channels(this: Id, _: Sel) -> *const *mut u8 {
    channels_if(this, true, FLOAT_BITS)
}

extern "C" fn short_channels(this: Id, _: Sel) -> *const *mut u8 {
    channels_if(this, false, i16::BITS)
}

extern "C" fn long_channels(this: Id, _: Sel) -> *const *mut u8 {
    channels_if(this, false, i32::BITS)
}

extern "C" fn copy(this: Id, selector: Sel, _zone: usize) -> Id {
    let Some(from) = samples_of(this) else { return 0 };
    let made = runtime::alloc_instance(runtime::class_named("AVAudioPCMBuffer"));
    init_with_format(made, 0, format(this, selector), from.capacity as u32);
    let Some(to) = samples_of(made) else { return 0 };
    unsafe {
        // Both were made with the same format and capacity.
        let words = from.memory.len().min(to.memory.len());
        std::ptr::copy_nonoverlapping(from.memory as *const u64, to.memory as *mut u64, words);
    }
    to.set_length(from.length());
    made
}
