//! CoreMedia `CMBlockBuffer` and `CMSampleBuffer` creation, timing, size, and attachment APIs.
//!
//! Used by `super::{mod, session}` and `crate::apple::media::video_assets::video_reader` to build
//! and inspect compressed video sample buffers without duplicating symbols already registered by
//! `crate::apple::media::core_video`.
//!
//! Main parts, in order: CoreMedia status constants, the two C structures, `register`, public
//! compressed sample helpers, and C entry points for block buffers and sample buffers.

use crate::apple::core_data::{collections, string};
use crate::apple::media::core_media;
use crate::apple::media::core_video::{
    self, make_block_part, make_sample_with_parts, per_sample, sample_total_size, whole_duration, with_part_mut,
    with_part_ref, with_sample_mut, with_sample_ref, BorrowedMemory, CmTime, MemoryRelease,
};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;
use std::sync::{Arc, OnceLock};

const BLOCK_ALLOCATION_FAILED: i32 = -12701;
const BLOCK_BAD_OFFSET: i32 = -12703;
const BLOCK_BAD_LENGTH: i32 = -12704;
const BLOCK_BAD_POINTER: i32 = -12705;
const SAMPLE_REQUIRED_PARAMETER_MISSING: i32 = -12731;
const SAMPLE_INDEX_OUT_OF_RANGE: i32 = -12734;
/// The largest block buffer allocated or grown for a game: far above any compressed frame.
const MAX_BLOCK_BYTES: usize = 256 << 20;
/// The most samples one buffer may claim.
const MAX_SAMPLE_COUNT: usize = 1 << 24;

/// CoreMedia `CMSampleTimingInfo` ABI layout (three `CMTime` structs, 72 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CmSampleTimingInfo {
    pub duration: CmTime,
    pub presentation_time_stamp: CmTime,
    pub decode_time_stamp: CmTime,
}

/// `CMBlockBufferCustomBlockSource` ABI layout; Core Media packs it to four bytes.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
pub struct CmBlockBufferCustomBlockSource {
    _version: u32,
    allocate_block: usize,
    free_block: usize,
    context: usize,
}

/// Registers `CMBlockBuffer*` and `CMSampleBuffer*` creation and query C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "CMBlockBufferCreateWithMemoryBlock",
        block_buffer_create_with_memory as usize,
    );
    registry.function("CMBlockBufferCreateEmpty", block_buffer_create_empty as usize);
    registry.function("CMBlockBufferAppendMemoryBlock", block_buffer_append_memory as usize);
    registry.function("CMBlockBufferReplaceDataBytes", block_buffer_replace_bytes as usize);
    registry.function("CMSampleBufferCreate", sample_buffer_create as usize);
    registry.function("CMSampleBufferCreateReady", sample_buffer_create_ready as usize);
    registry.function("CMSampleBufferGetSampleSize", sample_buffer_get_sample_size as usize);
    registry.function(
        "CMSampleBufferGetTotalSampleSize",
        sample_buffer_get_total_sample_size as usize,
    );
    registry.function(
        "CMSampleBufferGetDecodeTimeStamp",
        sample_buffer_get_decode_time as usize,
    );
    registry.function(
        "CMSampleBufferGetSampleTimingInfo",
        sample_buffer_get_timing_info as usize,
    );
    registry.function(
        "CMSampleBufferGetSampleAttachmentsArray",
        sample_buffer_get_attachments as usize,
    );
}

/// Creates a compressed video `CMSampleBuffer` carrying `packet` and `description`.
pub fn make_compressed_video_sample(
    packet: Vec<u8>,
    description: Id,
    presentation_time: CmTime,
    decode_time: CmTime,
    duration: CmTime,
    keyframe: bool,
) -> Id {
    let packet_length = packet.len();
    let block = make_block_part(packet);
    let sample = make_sample_with_parts(
        block,
        description,
        presentation_time,
        decode_time,
        duration,
        1,
        vec![packet_length],
        true,
    );
    core_video::released(block);
    if !keyframe {
        let attachments = ensure_attachments_array(sample);
        if attachments != 0 {
            let items = collections::array_items(attachments);
            if let Some(&dictionary) = items.first() {
                // Made once: host strings and numbers are never freed.
                static NOT_SYNC: OnceLock<[Id; 2]> = OnceLock::new();
                let entry = NOT_SYNC.get_or_init(|| [collections::number_bool(true), string::make("NotSync")]);
                runtime::send(dictionary, "setObject:forKey:", entry);
            }
        }
    }
    sample
}

/// Reads the compressed byte payload, timing, and optional format description from a `CMSampleBuffer`.
pub(crate) fn read_sample_packet(sample: Id) -> Option<(Vec<u8>, CmTime, CmTime, Id)> {
    let (block, inline_data, presentation_time, duration, description) = with_sample_ref(sample, |entry| {
        (
            entry.block,
            entry.data.clone(),
            entry.time,
            entry.duration,
            entry.description,
        )
    })?;
    let bytes = if block != 0 {
        with_part_ref(block, |part| part.bytes().to_vec()).unwrap_or_default()
    } else {
        (*inline_data).clone()
    };
    Some((bytes, presentation_time, duration, description))
}

fn ensure_attachments_array(sample: Id) -> Id {
    let existing = with_sample_ref(sample, |entry| entry.attachments);
    let Some(current) = existing else {
        return 0;
    };
    if current != 0 {
        return current;
    }
    let sample_count = with_sample_ref(sample, |entry| entry.frames.max(1)).unwrap_or(1);
    let mutable_dict_class = runtime::class_named("NSMutableDictionary");
    let mut dictionaries = Vec::with_capacity(sample_count);
    for _ in 0..sample_count {
        let dictionary = runtime::send(runtime::send(mutable_dict_class, "alloc", &[]), "init", &[]);
        dictionaries.push(crate::apple::shared::counted::autorelease(dictionary));
    }
    let array = collections::array_from(&dictionaries);
    counted::retain(array);
    for dictionary in dictionaries {
        counted::release(dictionary);
    }
    with_sample_mut(sample, |entry| {
        if entry.attachments == 0 {
            entry.attachments = array;
            array
        } else {
            counted::release(array);
            entry.attachments
        }
    })
    .unwrap_or(0)
}

/// Takes over a game's memory block, or `None` when there is none to take or allocate.
///
/// The view is `data_length` bytes at `offset_to_data`; the caller has checked that they fit.
fn borrow_block(
    memory_block: *mut u8,
    block_length: usize,
    block_allocator: Id,
    custom_block_source: *const CmBlockBufferCustomBlockSource,
    offset_to_data: usize,
    data_length: usize,
) -> Option<BorrowedMemory> {
    let source = (!custom_block_source.is_null()).then(|| unsafe { custom_block_source.read_unaligned() });
    let mut address = memory_block as usize;
    if let Some(source) = source.filter(|source| address == 0 && source.allocate_block != 0) {
        let allocate: extern "C" fn(usize, usize) -> usize = unsafe { std::mem::transmute(source.allocate_block) };
        address = allocate(source.context, block_length);
    }
    if address == 0 {
        return None;
    }
    let release = match source {
        Some(source) => MemoryRelease::Custom {
            free: source.free_block,
            context: source.context,
        },
        None => MemoryRelease::Allocator(block_allocator),
    };
    Some(unsafe { BorrowedMemory::new(address, block_length, offset_to_data, data_length, release) })
}

/// Checks a memory block's data range against its length and the size limit.
fn check_block_range(block_length: usize, offset_to_data: usize, data_length: usize) -> i32 {
    if block_length > MAX_BLOCK_BYTES {
        return BLOCK_ALLOCATION_FAILED;
    }
    match offset_to_data.checked_add(data_length) {
        Some(end) if end <= block_length => 0,
        _ => BLOCK_BAD_LENGTH,
    }
}

#[allow(clippy::too_many_arguments)]
extern "C" fn block_buffer_create_with_memory(
    _structure_allocator: usize,
    memory_block: *mut u8,
    block_length: usize,
    block_allocator: Id,
    custom_block_source: *const CmBlockBufferCustomBlockSource,
    offset_to_data: usize,
    data_length: usize,
    _flags: u32,
    block_buffer_out: *mut Id,
) -> i32 {
    if block_buffer_out.is_null() {
        return BLOCK_BAD_POINTER;
    }
    unsafe { *block_buffer_out = 0 };
    let status = check_block_range(block_length, offset_to_data, data_length);
    if status != 0 {
        return status;
    }
    let borrowed = borrow_block(
        memory_block,
        block_length,
        block_allocator,
        custom_block_source,
        offset_to_data,
        data_length,
    );
    let block = match borrowed {
        Some(memory) => {
            let block = make_block_part(Vec::new());
            with_part_mut(block, |part| part.borrowed.push(memory));
            block
        }
        None => make_block_part(vec![0u8; data_length]),
    };
    unsafe { *block_buffer_out = block };
    0
}

extern "C" fn block_buffer_create_empty(
    _structure_allocator: usize,
    capacity: u32,
    _flags: u32,
    block_buffer_out: *mut Id,
) -> i32 {
    if block_buffer_out.is_null() {
        return BLOCK_BAD_POINTER;
    }
    // The capacity counts memory blocks to come, not bytes, so nothing is reserved.
    let _ = capacity;
    unsafe { *block_buffer_out = make_block_part(Vec::new()) };
    0
}

#[allow(clippy::too_many_arguments)]
extern "C" fn block_buffer_append_memory(
    block_buffer: Id,
    memory_block: *mut u8,
    block_length: usize,
    block_allocator: Id,
    custom_block_source: *const CmBlockBufferCustomBlockSource,
    offset_to_data: usize,
    data_length: usize,
    _flags: u32,
) -> i32 {
    let status = check_block_range(block_length, offset_to_data, data_length);
    if status != 0 {
        return status;
    }
    if with_part_ref(block_buffer, |_| ()).is_none() {
        return BLOCK_BAD_POINTER;
    }
    // Allocating runs game code, so it happens before the block buffer is locked.
    let mut borrowed = borrow_block(
        memory_block,
        block_length,
        block_allocator,
        custom_block_source,
        offset_to_data,
        data_length,
    );
    with_part_mut(block_buffer, |part| {
        let total = part.bytes().len().saturating_add(data_length);
        if total > MAX_BLOCK_BYTES {
            return BLOCK_ALLOCATION_FAILED;
        }
        // The first block of an empty buffer is used in place; later ones are gathered in `data`.
        if part.bytes().is_empty() && part.borrowed.is_empty() && borrowed.is_some() {
            part.data = Arc::default();
        } else {
            let mut gathered = part.bytes().to_vec();
            match &borrowed {
                Some(memory) => gathered.extend_from_slice(memory.bytes()),
                None => gathered.resize(total, 0),
            }
            part.replace_data(gathered);
        }
        // Kept until the buffer dies, when each goes back to its owner. A refused block stays
        // outside, so it is returned with no lock held.
        part.borrowed.extend(borrowed.take());
        0
    })
    .unwrap_or(BLOCK_BAD_POINTER)
}

extern "C" fn block_buffer_replace_bytes(
    source_bytes: *const u8,
    destination_buffer: Id,
    offset_into_destination: usize,
    data_length: usize,
) -> i32 {
    if source_bytes.is_null() {
        return BLOCK_BAD_POINTER;
    }
    with_part_mut(destination_buffer, |part| {
        let Some(end) = offset_into_destination.checked_add(data_length) else {
            return BLOCK_BAD_OFFSET;
        };
        if end > part.bytes().len() {
            return BLOCK_BAD_OFFSET;
        }
        // The source may lie inside the destination, so the copy must allow overlap.
        let destination = part.bytes_mut()[offset_into_destination..end].as_mut_ptr();
        unsafe { std::ptr::copy(source_bytes, destination, data_length) };
        0
    })
    .unwrap_or(BLOCK_BAD_POINTER)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_sample_buffer_common(
    data_buffer: Id,
    data_ready: bool,
    format_description: Id,
    sample_count: isize,
    timing_entry_count: isize,
    timing_array: *const CmSampleTimingInfo,
    size_entry_count: isize,
    size_array: *const usize,
    sample_buffer_out: *mut Id,
) -> i32 {
    if sample_buffer_out.is_null()
        || sample_count < 0
        || sample_count as usize > MAX_SAMPLE_COUNT
        || timing_entry_count < 0
        || size_entry_count < 0
        || size_entry_count as usize > MAX_SAMPLE_COUNT
    {
        return SAMPLE_REQUIRED_PARAMETER_MISSING;
    }
    unsafe { *sample_buffer_out = 0 };
    let timing = if timing_entry_count > 0 && !timing_array.is_null() {
        unsafe { *timing_array }
    } else {
        CmSampleTimingInfo {
            duration: CmTime::INVALID,
            presentation_time_stamp: CmTime::INVALID,
            decode_time_stamp: CmTime::INVALID,
        }
    };
    let count = sample_count as usize;
    let sizes = if size_entry_count > 0 && !size_array.is_null() {
        let raw_sizes = unsafe { std::slice::from_raw_parts(size_array, size_entry_count as usize) };
        if raw_sizes.len() == 1 && count > 1 {
            vec![raw_sizes[0]; count]
        } else {
            raw_sizes.to_vec()
        }
    } else if data_buffer != 0 && count == 1 {
        let total = with_part_ref(data_buffer, |part| part.bytes().len()).unwrap_or(0);
        vec![total]
    } else {
        Vec::new()
    };
    let sample = make_sample_with_parts(
        data_buffer,
        format_description,
        timing.presentation_time_stamp,
        timing.decode_time_stamp,
        whole_duration(timing.duration, count),
        count,
        sizes,
        data_ready,
    );
    unsafe { *sample_buffer_out = sample };
    0
}

#[allow(clippy::too_many_arguments)]
extern "C" fn sample_buffer_create(
    _allocator: usize,
    data_buffer: Id,
    data_ready: u8,
    make_data_ready_callback: usize,
    make_data_ready_refcon: usize,
    format_description: Id,
    sample_count: isize,
    timing_entry_count: isize,
    timing_array: *const CmSampleTimingInfo,
    size_entry_count: isize,
    size_array: *const usize,
    sample_buffer_out: *mut Id,
) -> i32 {
    let status = create_sample_buffer_common(
        data_buffer,
        data_ready != 0,
        format_description,
        sample_count,
        timing_entry_count,
        timing_array,
        size_entry_count,
        size_array,
        sample_buffer_out,
    );
    if status == 0 {
        let sample = unsafe { *sample_buffer_out };
        core_media::note_callbacks(sample, make_data_ready_callback, make_data_ready_refcon);
    }
    status
}

#[allow(clippy::too_many_arguments)]
extern "C" fn sample_buffer_create_ready(
    _allocator: usize,
    data_buffer: Id,
    format_description: Id,
    sample_count: isize,
    timing_entry_count: isize,
    timing_array: *const CmSampleTimingInfo,
    size_entry_count: isize,
    size_array: *const usize,
    sample_buffer_out: *mut Id,
) -> i32 {
    create_sample_buffer_common(
        data_buffer,
        true,
        format_description,
        sample_count,
        timing_entry_count,
        timing_array,
        size_entry_count,
        size_array,
        sample_buffer_out,
    )
}

extern "C" fn sample_buffer_get_sample_size(sample_buffer: Id, sample_index: isize) -> usize {
    if sample_index < 0 {
        return 0;
    }
    let index = sample_index as usize;
    with_sample_ref(sample_buffer, |sample| {
        if let Some(&size) = sample.sample_sizes.get(index) {
            size
        } else if sample.sample_sizes.len() == 1 && index < sample.frames {
            sample.sample_sizes[0]
        } else if index == 0 && sample.frames == 1 {
            if sample.block != 0 {
                with_part_ref(sample.block, |part| part.bytes().len()).unwrap_or(0)
            } else {
                sample.data.len()
            }
        } else if sample.sample_sizes.is_empty() && index < sample.frames && sample.data.len() % sample.frames == 0 {
            // Uncompressed sound: every sample frame has the same size.
            sample.data.len() / sample.frames
        } else {
            0
        }
    })
    .unwrap_or(0)
}

extern "C" fn sample_buffer_get_total_sample_size(sample_buffer: Id) -> usize {
    sample_total_size(sample_buffer)
}

extern "C" fn sample_buffer_get_decode_time(sample_buffer: Id) -> CmTime {
    with_sample_ref(sample_buffer, |sample| sample.decode_time).unwrap_or(CmTime::INVALID)
}

extern "C" fn sample_buffer_get_timing_info(
    sample_buffer: Id,
    sample_index: isize,
    timing_info_out: *mut CmSampleTimingInfo,
) -> i32 {
    if timing_info_out.is_null() {
        return SAMPLE_REQUIRED_PARAMETER_MISSING;
    }
    if sample_index < 0 {
        return SAMPLE_INDEX_OUT_OF_RANGE;
    }
    with_sample_ref(sample_buffer, |sample| {
        if sample_index as usize >= sample.frames.max(1) {
            return SAMPLE_INDEX_OUT_OF_RANGE;
        }
        let each = per_sample(sample.duration, sample.frames);
        unsafe {
            *timing_info_out = CmSampleTimingInfo {
                duration: each,
                presentation_time_stamp: after(sample.time, each, sample_index),
                decode_time_stamp: after(sample.decode_time, each, sample_index),
            };
        }
        0
    })
    .unwrap_or(SAMPLE_REQUIRED_PARAMETER_MISSING)
}

/// Returns `start` moved on by `count` durations, when both are numbers on one timescale.
fn after(start: CmTime, duration: CmTime, count: isize) -> CmTime {
    if count == 0 || !start.is_numeric() || !duration.is_numeric() || start.timescale != duration.timescale {
        return start;
    }
    CmTime {
        value: start.value.saturating_add(duration.value.saturating_mul(count as i64)),
        ..start
    }
}

extern "C" fn sample_buffer_get_attachments(sample_buffer: Id, create_if_necessary: u8) -> Id {
    if create_if_necessary != 0 {
        ensure_attachments_array(sample_buffer)
    } else {
        with_sample_ref(sample_buffer, |sample| sample.attachments).unwrap_or(0)
    }
}
