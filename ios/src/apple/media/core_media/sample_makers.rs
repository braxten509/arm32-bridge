//! More ways to make and fill sample buffers: with ready-making blocks, packets, sound lists and ranges.
//!
//! Used by `super::register`. Uses `super::sample_states`, `crate::apple::media::core_video` and the
//! common maker in `video_toolbox`.
//!
//! Main parts, in order: status codes and C layouts, `register`, makers with blocks, sound with
//! packet descriptions, data from an `AudioBufferList`, copying a range, and visiting each sample.

use super::sample_states::{self, Packet};
use crate::apple::core_data::collections;
use crate::apple::media::core_video::{
    make_block_part, make_sample_with_parts, per_sample, picture_sample, propagate_attachments, released, retained,
    sample_data_buffer, sample_format_description, whole_duration, with_part_ref, with_sample_mut, with_sample_ref,
    CmTime, Timing,
};
use crate::apple::media::video_toolbox::sample_buffers::{create_sample_buffer_common, CmSampleTimingInfo};
use crate::apple::shared::sound_format::Asbd;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const PARAMETER_MISSING: i32 = -12731;
const ALREADY_HAS_DATA: i32 = -12732;
const OUT_OF_RANGE: i32 = -12734;

/// `AudioBuffer`; a list of them follows a count padded to eight bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct AudioBuffer {
    channels: u32,
    byte_count: u32,
    data: *const u8,
}

const LIST_HEADER: usize = 8;

/// Registers these makers.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMSampleBufferCreateWithMakeDataReadyHandler", with_handler as usize),
        (
            "CMSampleBufferCreateForImageBufferWithMakeDataReadyHandler",
            image_with_handler as usize,
        ),
        (
            "CMAudioSampleBufferCreateReadyWithPacketDescriptions",
            sound_ready as usize,
        ),
        ("CMAudioSampleBufferCreateWithPacketDescriptions", sound as usize),
        (
            "CMAudioSampleBufferCreateWithPacketDescriptionsAndMakeDataReadyHandler",
            sound_with_handler as usize,
        ),
        ("CMSampleBufferSetDataBufferFromAudioBufferList", set_from_list as usize),
        ("CMSampleBufferCopySampleBufferForRange", copy_range as usize),
        ("CMSampleBufferCallForEachSample", for_each_sample as usize),
        ("CMSampleBufferCallBlockForEachSample", block_for_each_sample as usize),
    ] {
        registry.function(name, function);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn with_handler(
    _allocator: usize,
    data: Id,
    ready: u8,
    description: Id,
    sample_count: isize,
    timing_count: isize,
    timing: *const CmSampleTimingInfo,
    size_count: isize,
    sizes: *const usize,
    out: *mut Id,
    handler: usize,
) -> i32 {
    let status = create_sample_buffer_common(
        data,
        ready != 0,
        description,
        sample_count,
        timing_count,
        timing,
        size_count,
        sizes,
        out,
    );
    if status == 0 {
        sample_states::set_maker_block(*out, handler);
    }
    status
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn image_with_handler(
    _allocator: usize,
    image: Id,
    ready: u8,
    description: Id,
    timing: *const Timing,
    out: *mut Id,
    handler: usize,
) -> i32 {
    let status = picture_sample(image, description, timing, ready != 0, out);
    if status == 0 {
        sample_states::set_maker_block(*out, handler);
    }
    status
}

/// A sound buffer of `count` packets (or frames, when packets need no description).
unsafe fn make_sound(
    data: Id,
    ready: bool,
    description: Id,
    count: isize,
    shown_at: CmTime,
    packets: *const Packet,
    out: *mut Id,
) -> i32 {
    let format: Option<std::sync::Arc<Asbd>> = with_part_ref(description, |part| part.format.clone()).flatten();
    let (Some(format), false) = (format, out.is_null() || count < 0) else {
        return PARAMETER_MISSING;
    };
    let count = count as usize;
    let packets: Vec<Packet> = if packets.is_null() {
        Vec::new()
    } else {
        std::slice::from_raw_parts(packets, count).to_vec()
    };
    let per_packet = i64::from(format.frames_per_packet);
    let frames: i64 = if per_packet == 0 {
        packets.iter().map(|packet| i64::from(packet.frames)).sum()
    } else {
        count as i64 * per_packet
    };
    let rate = format.rate.round().clamp(1.0, f64::from(i32::MAX)) as i32;
    let sizes = if !packets.is_empty() {
        packets.iter().map(|packet| packet.size as usize).collect()
    } else if format.bytes_per_packet != 0 {
        vec![format.bytes_per_packet as usize; count]
    } else {
        Vec::new()
    };
    let sample = make_sample_with_parts(
        data,
        description,
        shown_at,
        CmTime::INVALID,
        CmTime::new(frames, rate),
        count,
        sizes,
        ready,
    );
    sample_states::set_packets(sample, packets);
    *out = sample;
    0
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sound_ready(
    _allocator: usize,
    data: Id,
    description: Id,
    count: isize,
    shown_at: CmTime,
    packets: *const Packet,
    out: *mut Id,
) -> i32 {
    make_sound(data, data != 0, description, count, shown_at, packets, out)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sound(
    _allocator: usize,
    data: Id,
    ready: u8,
    make_ready: usize,
    refcon: usize,
    description: Id,
    count: isize,
    shown_at: CmTime,
    packets: *const Packet,
    out: *mut Id,
) -> i32 {
    let status = make_sound(data, ready != 0, description, count, shown_at, packets, out);
    if status == 0 {
        sample_states::note_callbacks(*out, make_ready, refcon);
    }
    status
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sound_with_handler(
    _allocator: usize,
    data: Id,
    ready: u8,
    description: Id,
    count: isize,
    shown_at: CmTime,
    packets: *const Packet,
    out: *mut Id,
    handler: usize,
) -> i32 {
    let status = make_sound(data, ready != 0, description, count, shown_at, packets, out);
    if status == 0 {
        sample_states::set_maker_block(*out, handler);
    }
    status
}

/// Copies the sound of every buffer in the list, one after another, into a new data buffer.
unsafe extern "C" fn set_from_list(
    sample: Id,
    _structure_allocator: usize,
    _memory_allocator: usize,
    _flags: u32,
    list: *const u8,
) -> i32 {
    let Some(existing) = with_sample_ref(sample, |entry| entry.block) else {
        return PARAMETER_MISSING;
    };
    if existing != 0 {
        return ALREADY_HAS_DATA;
    }
    if list.is_null() {
        return PARAMETER_MISSING;
    }
    let count = list.cast::<u32>().read_unaligned() as usize;
    let mut gathered = Vec::new();
    for index in 0..count {
        let buffer = list.add(LIST_HEADER).cast::<AudioBuffer>().add(index).read_unaligned();
        if !buffer.data.is_null() {
            gathered.extend_from_slice(std::slice::from_raw_parts(buffer.data, buffer.byte_count as usize));
        }
    }
    let block = make_block_part(gathered);
    let attached = with_sample_mut(sample, |entry| {
        entry.block = block;
        entry.data_ready = true;
    });
    if attached.is_none() {
        released(block);
        return PARAMETER_MISSING;
    }
    0
}

/// Hands each sample to `visit` as a buffer of its own, stopping at the first failure.
unsafe fn each_sample(sample: Id, visit: impl Fn(Id, isize) -> i32) -> i32 {
    let Some(frames) = with_sample_ref(sample, |entry| entry.frames) else {
        return PARAMETER_MISSING;
    };
    for index in 0..frames.max(1) as isize {
        let mut single: Id = 0;
        let status = copy_range(0, sample, index, 1, &mut single);
        if status != 0 {
            return status;
        }
        let status = visit(single, index);
        released(single);
        if status != 0 {
            return status;
        }
    }
    0
}

unsafe extern "C" fn for_each_sample(
    sample: Id,
    callback: Option<extern "C" fn(Id, isize, usize) -> i32>,
    refcon: usize,
) -> i32 {
    match callback {
        Some(callback) => each_sample(sample, |single, index| callback(single, index, refcon)),
        None => PARAMETER_MISSING,
    }
}

unsafe extern "C" fn block_for_each_sample(sample: Id, handler: usize) -> i32 {
    if handler == 0 {
        return PARAMETER_MISSING;
    }
    let header = handler as *const BlockHeader;
    let run: extern "C" fn(usize, Id, isize) -> i32 = std::mem::transmute((*header).invoke);
    each_sample(sample, |single, index| run(handler, single, index))
}

/// The samples' own note dictionaries from `first` on, as a new list.
fn attachments_of_range(sample: Id, first: usize, length: usize) -> Id {
    let all = with_sample_ref(sample, |entry| entry.attachments).unwrap_or(0);
    if all == 0 {
        return 0;
    }
    let chosen: Vec<Id> = collections::array_items(all)
        .into_iter()
        .skip(first)
        .take(length)
        .collect();
    collections::array_from(&chosen)
}

/// A new buffer of the samples `first .. first + length`.
unsafe extern "C" fn copy_range(_allocator: usize, sample: Id, first: isize, length: isize, out: *mut Id) -> i32 {
    // Made first, so the description is shared.
    let (block, description) = (sample_data_buffer(sample), sample_format_description(sample));
    let facts = with_sample_ref(sample, |entry| {
        let times = (entry.time, entry.decode_time, entry.duration);
        (
            entry.image,
            times,
            entry.frames,
            entry.sample_sizes.clone(),
            entry.data_ready,
        )
    });
    let Some((image, (shown_at, decoded_at, total), frames, sizes, ready)) = facts.filter(|_| !out.is_null()) else {
        return PARAMETER_MISSING;
    };
    if first < 0 || length <= 0 || (first as usize).saturating_add(length as usize) > frames.max(1) {
        return OUT_OF_RANGE;
    }
    let (first, length) = (first as usize, length as usize);
    let size_of = |index: usize| match sizes.len() {
        0 => with_part_ref(block, |part| part.bytes().len()).unwrap_or(0) / frames.max(1),
        1 => sizes[0],
        _ => sizes.get(index).copied().unwrap_or(0),
    };
    let skipped: usize = (0..first).map(size_of).sum();
    let chosen: Vec<usize> = (first..first + length).map(size_of).collect();
    let bytes = with_part_ref(block, |part| {
        let end = skipped.saturating_add(chosen.iter().sum());
        part.bytes().get(skipped..end).map(<[u8]>::to_vec)
    });
    let new_block = match bytes {
        Some(Some(bytes)) => make_block_part(bytes),
        _ if block == 0 => 0,
        _ => return OUT_OF_RANGE,
    };
    let each = per_sample(total, frames);
    let later = |start: CmTime| {
        if first == 0 || !start.is_numeric() || !each.is_numeric() {
            return start;
        }
        let offset = whole_duration(each, first);
        crate::apple::media::core_video::combine_times(&start, &offset, false)
    };
    let copy = make_sample_with_parts(
        new_block,
        description,
        later(shown_at),
        later(decoded_at),
        whole_duration(each, length),
        length,
        if sizes.is_empty() { Vec::new() } else { chosen },
        ready,
    );
    if new_block != 0 {
        released(new_block);
    }
    if image != 0 {
        retained(image);
        with_sample_mut(copy, |entry| entry.image = image);
    }
    let notes = attachments_of_range(sample, first, length);
    with_sample_mut(copy, |entry| entry.attachments = notes);
    let mut packets: Vec<Packet> = sample_states::packets_of(sample)
        .iter()
        .skip(first)
        .take(length)
        .copied()
        .collect();
    for packet in &mut packets {
        packet.start -= skipped as i64;
    }
    sample_states::set_packets(copy, packets);
    propagate_attachments(sample, copy);
    *out = copy;
    0
}
