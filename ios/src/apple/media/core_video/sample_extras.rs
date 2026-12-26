//! More of `CMSampleBuffer`, `CMBlockBuffer`, and `CMFormatDescription`: copies, pictures, and sound lists.
//!
//! Used by `super::register`. Uses `super::{samples, pixel_buffer, lifetime}` for the stored
//! parts and `crate::apple::shared::type_ids`.
//!
//! Main parts, in order: status codes and C layouts, `register`, type numbers, format
//! descriptions, sample buffers and their times, sound as an `AudioBufferList`, and block buffers.

use super::lifetime::{released, retained};
use super::pixel_buffer::with_buffer;
use super::samples::{
    make_audio_description_part, make_block_part, make_image_sample, make_sample_with_parts,
    make_video_description_part, sample_data_buffer, sample_format_description, with_part_mut, with_part_ref,
    with_sample_mut, with_sample_ref, VideoDescription,
};
use super::time::CmTime;
use crate::apple::audio::audio_file::Asbd;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const BLOCK_BAD_POINTER: i32 = -12764;
const BLOCK_BAD_OFFSET: i32 = -12762;
const SAMPLE_PARAMETER_MISSING: i32 = -12731;
const SAMPLE_ARRAY_TOO_SMALL: i32 = -12737;
const SAMPLE_INVALIDATED: i32 = -12744;
const FORMAT_PARAMETER_WRONG: i32 = -12710;
/// `kMTAudioProcessingTapInvalidArgument`.
const TAP_WRONG: i32 = -12780;
const FLAG_NOT_INTERLEAVED: u32 = 1 << 5;

/// `CMSampleTimingInfo`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Timing {
    duration: CmTime,
    shown_at: CmTime,
    decoded_at: CmTime,
}

/// `AudioBuffer`; a list of them follows a count padded to eight bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct AudioBuffer {
    channels: u32,
    byte_count: u32,
    data: usize,
}

const LIST_HEADER: usize = 8;

/// Registers the functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMSampleBufferGetTypeID", sample_type as usize),
        ("CMBlockBufferGetTypeID", block_type as usize),
        ("CMFormatDescriptionGetTypeID", description_type as usize),
        ("CMAudioFormatDescriptionCreate", audio_description as usize),
        ("CMAudioFormatDescriptionGetMagicCookie", nothing_held as usize),
        ("CMAudioFormatDescriptionGetChannelLayout", nothing_held as usize),
        (
            "CMAudioFormatDescriptionGetRichestDecodableFormat",
            no_richer_format as usize,
        ),
        ("MTAudioProcessingTapCreate", no_sound_tap as usize),
        (
            "CMVideoFormatDescriptionCreateForImageBuffer",
            description_of_image as usize,
        ),
        (
            "CMVideoFormatDescriptionMatchesImageBuffer",
            description_matches_image as usize,
        ),
        (
            "CMVideoFormatDescriptionGetPresentationDimensions",
            presentation_size as usize,
        ),
        ("CMVideoFormatDescriptionGetCleanAperture", seen_part as usize),
        ("CMFormatDescriptionEqual", same_description as usize),
        ("CMSampleBufferCreateForImageBuffer", sample_of_image as usize),
        (
            "CMSampleBufferCreateReadyWithImageBuffer",
            sample_of_ready_image as usize,
        ),
        ("CMSampleBufferCreateCopy", copy_sample as usize),
        ("CMSampleBufferCreateCopyWithNewTiming", copy_sample_at as usize),
        (
            "CMAudioSampleBufferCreateReadyWithPacketDescriptions",
            sound_sample_ready as usize,
        ),
        ("CMAudioSampleBufferCreateWithPacketDescriptions", sound_sample as usize),
        ("CMSampleBufferGetOutputDuration", sample_length as usize),
        ("CMSampleBufferGetOutputDecodeTimeStamp", sample_decoded_at as usize),
        ("CMSampleBufferSetOutputPresentationTimeStamp", show_sample_at as usize),
        ("CMSampleBufferGetSampleTimingInfoArray", timing_list as usize),
        ("CMSampleBufferGetOutputSampleTimingInfoArray", timing_list as usize),
        ("CMSampleBufferGetSampleSizeArray", size_list as usize),
        ("CMSampleBufferSetDataBuffer", set_data as usize),
        ("CMSampleBufferSetDataReady", make_ready as usize),
        ("CMSampleBufferMakeDataReady", make_ready as usize),
        ("CMSampleBufferInvalidate", make_ready as usize),
        (
            "CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer",
            sound_list as usize,
        ),
        (
            "CMSampleBufferCopyPCMDataIntoAudioBufferList",
            copy_sound_into_list as usize,
        ),
        ("CMBlockBufferIsEmpty", block_is_empty as usize),
        ("CMBlockBufferIsRangeContiguous", block_is_one_piece as usize),
        ("CMBlockBufferAssureBlockMemory", block_assure as usize),
        ("CMBlockBufferFillDataBytes", block_fill as usize),
        ("CMBlockBufferAccessDataBytes", block_access as usize),
        ("CMBlockBufferCreateContiguous", block_contiguous as usize),
        ("CMBlockBufferCreateWithBufferReference", block_part as usize),
        ("CMBlockBufferAppendBufferReference", block_append as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn sample_type() -> usize {
    type_ids::register(runtime::class_named("CMSampleBuffer"))
}

extern "C" fn block_type() -> usize {
    type_ids::register(runtime::class_named("CMBlockBuffer"))
}

extern "C" fn description_type() -> usize {
    type_ids::register(runtime::class_named("CMFormatDescription"))
}

/// A film's sound here has only its plain format, never a list of layered ones.
extern "C" fn no_richer_format(_description: Id) -> usize {
    0
}

/// Refuses to hand a film's sound to the game, so the player keeps playing it.
unsafe extern "C" fn no_sound_tap(_allocator: Id, _callbacks: usize, _flags: u32, tap: *mut usize) -> i32 {
    if !tap.is_null() {
        *tap = 0;
    }
    TAP_WRONG
}

/// Tells the size of what isn't kept: zero bytes at no address.
unsafe extern "C" fn nothing_held(_description: Id, size: *mut usize) -> usize {
    if !size.is_null() {
        *size = 0;
    }
    0
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn audio_description(
    _allocator: usize,
    format: *const u8,
    _layout_size: usize,
    _layout: usize,
    _cookie_size: usize,
    _cookie: usize,
    extensions: Id,
    out: *mut Id,
) -> i32 {
    if format.is_null() || out.is_null() {
        return FORMAT_PARAMETER_WRONG;
    }
    *out = make_audio_description_part(Asbd::read(format), extensions);
    0
}

/// The format, width, and height of a picture.
fn picture_facts(image: Id) -> Option<(u32, u32, u32)> {
    with_buffer(image, |buffer| {
        (buffer.format, buffer.width as u32, buffer.height as u32)
    })
}

fn describe_image(image: Id) -> Option<Id> {
    let (codec, width, height) = picture_facts(image)?;
    let video = VideoDescription {
        codec,
        width,
        height,
        parameter_sets: std::sync::Arc::default(),
        nal_length_size: 0,
    };
    Some(make_video_description_part(video, 0))
}

unsafe extern "C" fn description_of_image(_allocator: usize, image: Id, out: *mut Id) -> i32 {
    let made = describe_image(image).filter(|_| !out.is_null());
    let Some(description) = made else {
        return FORMAT_PARAMETER_WRONG;
    };
    *out = description;
    0
}

fn description_facts(description: Id) -> Option<(u32, u32, u32, u32)> {
    with_part_ref(description, |part| {
        (part.media_type, part.media_subtype, part.width, part.height)
    })
}

extern "C" fn description_matches_image(description: Id, image: Id) -> bool {
    match (description_facts(description), picture_facts(image)) {
        (Some((_, codec, width, height)), Some(picture)) => (codec, width, height) == picture,
        _ => false,
    }
}

extern "C" fn presentation_size(
    description: Id,
    _use_pixel_shape: bool,
    _use_clean_part: bool,
) -> crate::apple::graphics::geometry::Size {
    let (_, _, width, height) = description_facts(description).unwrap_or_default();
    crate::apple::graphics::geometry::Size {
        width: f64::from(width),
        height: f64::from(height),
    }
}

/// The part of the picture that is meant to be seen: all of it.
extern "C" fn seen_part(description: Id, _from_the_top: bool) -> crate::apple::graphics::geometry::Rect {
    crate::apple::graphics::geometry::Rect {
        origin: Default::default(),
        size: presentation_size(description, true, true),
    }
}

extern "C" fn same_description(first: Id, second: Id) -> bool {
    let sound = |description: Id| with_part_ref(description, |part| part.format.clone()).flatten();
    let sets = |description: Id| {
        with_part_ref(description, |part| {
            part.video.as_ref().map(|video| video.parameter_sets.clone())
        })
        .flatten()
    };
    let facts = description_facts(first);
    let same_sound = match (sound(first), sound(second)) {
        (Some(one), Some(other)) => *one == *other,
        (one, other) => one.is_none() && other.is_none(),
    };
    first == second
        || (facts.is_some() && facts == description_facts(second) && same_sound && sets(first) == sets(second))
}

unsafe fn picture_sample(image: Id, description: Id, timing: *const Timing, ready: bool, out: *mut Id) -> i32 {
    if out.is_null() || timing.is_null() || picture_facts(image).is_none() {
        return SAMPLE_PARAMETER_MISSING;
    }
    let timing = *timing;
    let sample = make_image_sample(image, timing.shown_at, timing.duration);
    if description != 0 {
        retained(description);
    }
    with_sample_mut(sample, |entry| {
        entry.decode_time = timing.decoded_at;
        entry.description = description;
        entry.data_ready = ready;
    });
    *out = sample;
    0
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sample_of_image(
    _allocator: usize,
    image: Id,
    ready: bool,
    _make_ready: usize,
    _context: usize,
    description: Id,
    timing: *const Timing,
    out: *mut Id,
) -> i32 {
    picture_sample(image, description, timing, ready, out)
}

unsafe extern "C" fn sample_of_ready_image(
    _allocator: usize,
    image: Id,
    description: Id,
    timing: *const Timing,
    out: *mut Id,
) -> i32 {
    picture_sample(image, description, timing, true, out)
}

/// A second sample buffer with the same data and, if given, other times.
unsafe extern "C" fn copy_sample_at(
    _allocator: usize,
    sample: Id,
    count: isize,
    timing: *const Timing,
    out: *mut Id,
) -> i32 {
    // Made first, so that both buffers share one of each.
    let (block, description) = (sample_data_buffer(sample), sample_format_description(sample));
    let facts = with_sample_ref(sample, |entry| {
        let sizes = entry.sample_sizes.clone();
        let times = (entry.time, entry.decode_time, entry.duration);
        (entry.image, times, entry.frames, sizes, entry.data_ready)
    });
    let Some((image, times, frames, sizes, ready)) = facts.filter(|_| !out.is_null()) else {
        return SAMPLE_PARAMETER_MISSING;
    };
    let (shown_at, decoded_at, duration) = if count > 0 && !timing.is_null() {
        ((*timing).shown_at, (*timing).decoded_at, (*timing).duration)
    } else {
        times
    };
    let copy = make_sample_with_parts(block, description, shown_at, decoded_at, duration, frames, sizes, ready);
    if image != 0 {
        retained(image);
        with_sample_mut(copy, |entry| entry.image = image);
    }
    super::attachments::propagate(sample, copy);
    *out = copy;
    0
}

unsafe extern "C" fn copy_sample(allocator: usize, sample: Id, out: *mut Id) -> i32 {
    copy_sample_at(allocator, sample, 0, std::ptr::null(), out)
}

/// The packet descriptions aren't kept: the decoders read packets' sizes from the format.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sound_sample_ready(
    _allocator: usize,
    block: Id,
    description: Id,
    count: isize,
    shown_at: CmTime,
    _packets: usize,
    out: *mut Id,
) -> i32 {
    if out.is_null() || description == 0 || count < 0 {
        return SAMPLE_PARAMETER_MISSING;
    }
    let format = with_part_ref(description, |part| part.format.clone()).flatten();
    let Some(format) = format else {
        return SAMPLE_PARAMETER_MISSING;
    };
    let frames = count as i64 * i64::from(format.frames_per_packet.max(1));
    let duration = CmTime::new(frames, format.rate.round().clamp(1.0, f64::from(i32::MAX)) as i32);
    let decoded_at = CmTime::INVALID;
    let ready = block != 0;
    *out = make_sample_with_parts(
        block,
        description,
        shown_at,
        decoded_at,
        duration,
        count as usize,
        Vec::new(),
        ready,
    );
    0
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sound_sample(
    allocator: usize,
    block: Id,
    _ready: bool,
    _make_ready: usize,
    _context: usize,
    description: Id,
    count: isize,
    shown_at: CmTime,
    packets: usize,
    out: *mut Id,
) -> i32 {
    sound_sample_ready(allocator, block, description, count, shown_at, packets, out)
}

extern "C" fn sample_length(sample: Id) -> CmTime {
    with_sample_ref(sample, |entry| entry.duration).unwrap_or(CmTime::INVALID)
}

extern "C" fn sample_decoded_at(sample: Id) -> CmTime {
    with_sample_ref(sample, |entry| entry.decode_time).unwrap_or(CmTime::INVALID)
}

extern "C" fn show_sample_at(sample: Id, time: CmTime) -> i32 {
    with_sample_mut(sample, |entry| entry.time = time).map_or(SAMPLE_PARAMETER_MISSING, |()| 0)
}

/// One entry stands for all samples, which follow each other without gaps.
unsafe extern "C" fn timing_list(sample: Id, room: isize, out: *mut Timing, needed: *mut isize) -> i32 {
    let Some(timing) = with_sample_ref(sample, |entry| Timing {
        duration: entry.duration,
        shown_at: entry.time,
        decoded_at: entry.decode_time,
    }) else {
        return SAMPLE_PARAMETER_MISSING;
    };
    if !needed.is_null() {
        *needed = 1;
    }
    if out.is_null() {
        return 0;
    }
    if room < 1 {
        return SAMPLE_ARRAY_TOO_SMALL;
    }
    *out = timing;
    0
}

unsafe extern "C" fn size_list(sample: Id, room: isize, out: *mut usize, needed: *mut isize) -> i32 {
    let Some(sizes) = with_sample_ref(sample, |entry| entry.sample_sizes.clone()) else {
        return SAMPLE_PARAMETER_MISSING;
    };
    if !needed.is_null() {
        *needed = sizes.len() as isize;
    }
    if out.is_null() {
        return 0;
    }
    if (room.max(0) as usize) < sizes.len() {
        return SAMPLE_ARRAY_TOO_SMALL;
    }
    std::ptr::copy_nonoverlapping(sizes.as_ptr(), out, sizes.len());
    0
}

extern "C" fn set_data(sample: Id, block: Id) -> i32 {
    if with_part_ref(block, |_| ()).is_none() {
        return SAMPLE_PARAMETER_MISSING;
    }
    retained(block);
    let old = with_sample_mut(sample, |entry| {
        entry.data_ready = true;
        std::mem::replace(&mut entry.block, block)
    });
    match old {
        Some(old) => {
            released(old);
            0
        }
        None => {
            released(block);
            SAMPLE_INVALIDATED
        }
    }
}

extern "C" fn make_ready(sample: Id) -> i32 {
    with_sample_mut(sample, |entry| entry.data_ready = true).map_or(SAMPLE_PARAMETER_MISSING, |()| 0)
}

/// The sound of `sample` as one place per buffer: all channels together, or one each.
fn sound_places(sample: Id) -> Option<(Id, Asbd, Vec<AudioBuffer>)> {
    let block = sample_data_buffer(sample);
    let description = sample_format_description(sample);
    let format = with_part_ref(description, |part| part.format.clone()).flatten()?;
    let (start, length) = with_part_ref(block, |part| (part.shown_bytes().as_ptr() as usize, part.bytes().len()))?;
    let apart = format.flags & FLAG_NOT_INTERLEAVED != 0;
    let count = if apart { format.channels.max(1) as usize } else { 1 };
    let each = length / count;
    let places = (0..count).map(|index| AudioBuffer {
        channels: if apart { 1 } else { format.channels },
        byte_count: each as u32,
        data: start + index * each,
    });
    Some((block, *format, places.collect()))
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sound_list(
    sample: Id,
    needed: *mut usize,
    list: *mut u8,
    list_size: usize,
    _list_allocator: usize,
    _block_allocator: usize,
    _flags: u32,
    block_out: *mut Id,
) -> i32 {
    let Some((block, _, places)) = sound_places(sample) else {
        return SAMPLE_PARAMETER_MISSING;
    };
    let size = LIST_HEADER + places.len() * std::mem::size_of::<AudioBuffer>();
    if !needed.is_null() {
        *needed = size;
    }
    if !list.is_null() {
        if list_size < size {
            return SAMPLE_ARRAY_TOO_SMALL;
        }
        list.cast::<u32>().write_unaligned(places.len() as u32);
        std::ptr::copy_nonoverlapping(places.as_ptr().cast::<u8>(), list.add(LIST_HEADER), size - LIST_HEADER);
    }
    if !block_out.is_null() {
        retained(block);
        *block_out = block;
    }
    0
}

unsafe extern "C" fn copy_sound_into_list(sample: Id, first: i32, count: i32, list: *mut u8) -> i32 {
    let Some((_, format, places)) = sound_places(sample).filter(|_| !list.is_null() && first >= 0 && count >= 0) else {
        return SAMPLE_PARAMETER_MISSING;
    };
    let frame = format.bytes_per_frame as usize;
    let (start, length) = (first as usize * frame, count as usize * frame);
    let room = list.cast::<u32>().read_unaligned() as usize;
    for (index, place) in places.iter().enumerate().take(room) {
        let slot = list.add(LIST_HEADER).cast::<AudioBuffer>().add(index);
        let target = slot.read_unaligned();
        if start + length > place.byte_count as usize || target.data == 0 || (target.byte_count as usize) < length {
            return SAMPLE_ARRAY_TOO_SMALL;
        }
        std::ptr::copy_nonoverlapping((place.data + start) as *const u8, target.data as *mut u8, length);
        (*slot).byte_count = length as u32;
    }
    0
}

extern "C" fn block_is_empty(block: Id) -> bool {
    with_part_ref(block, |part| part.bytes().is_empty()).unwrap_or(true)
}

extern "C" fn block_is_one_piece(block: Id, offset: usize, length: usize) -> bool {
    with_part_ref(block, |part| offset.saturating_add(length) <= part.bytes().len()).unwrap_or(false)
}

extern "C" fn block_assure(block: Id) -> i32 {
    with_part_ref(block, |_| ()).map_or(BLOCK_BAD_POINTER, |()| 0)
}

extern "C" fn block_fill(byte: u8, block: Id, offset: usize, length: usize) -> i32 {
    with_part_mut(block, |part| {
        let bytes = part.bytes_mut();
        // Zero bytes means to the end.
        let end = if length == 0 {
            bytes.len()
        } else {
            offset.saturating_add(length)
        };
        match bytes.get_mut(offset..end) {
            Some(place) => {
                place.fill(byte);
                0
            }
            None => BLOCK_BAD_OFFSET,
        }
    })
    .unwrap_or(BLOCK_BAD_POINTER)
}

/// The bytes are always in one piece, so nothing is copied into the game's spare memory.
unsafe extern "C" fn block_access(block: Id, offset: usize, length: usize, _spare: usize, out: *mut usize) -> i32 {
    if out.is_null() {
        return BLOCK_BAD_POINTER;
    }
    with_part_ref(block, |part| {
        match part.shown_bytes().get(offset..offset.saturating_add(length)) {
            Some(bytes) => {
                *out = bytes.as_ptr() as usize;
                0
            }
            None => BLOCK_BAD_OFFSET,
        }
    })
    .unwrap_or(BLOCK_BAD_POINTER)
}

/// A copy of `length` bytes (zero: the rest) of `source` as a block of its own.
fn copied_part(source: Id, offset: usize, length: usize) -> Result<Vec<u8>, i32> {
    with_part_ref(source, |part| {
        let bytes = part.bytes();
        let end = if length == 0 {
            bytes.len()
        } else {
            offset.saturating_add(length)
        };
        bytes.get(offset..end).map(<[u8]>::to_vec).ok_or(BLOCK_BAD_OFFSET)
    })
    .unwrap_or(Err(BLOCK_BAD_POINTER))
}

unsafe extern "C" fn block_part(
    _allocator: usize,
    source: Id,
    offset: usize,
    length: usize,
    _flags: u32,
    out: *mut Id,
) -> i32 {
    if out.is_null() {
        return BLOCK_BAD_POINTER;
    }
    match copied_part(source, offset, length) {
        Ok(bytes) => {
            *out = make_block_part(bytes);
            0
        }
        Err(status) => status,
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn block_contiguous(
    allocator: usize,
    source: Id,
    _block_allocator: usize,
    _custom_source: usize,
    offset: usize,
    length: usize,
    flags: u32,
    out: *mut Id,
) -> i32 {
    block_part(allocator, source, offset, length, flags, out)
}

extern "C" fn block_append(block: Id, source: Id, offset: usize, length: usize, _flags: u32) -> i32 {
    let bytes = match copied_part(source, offset, length) {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    with_part_mut(block, |part| {
        let mut gathered = part.bytes().to_vec();
        gathered.extend_from_slice(&bytes);
        part.replace_data(gathered);
        0
    })
    .unwrap_or(BLOCK_BAD_POINTER)
}
