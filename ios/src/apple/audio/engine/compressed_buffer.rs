//! `AVAudioCompressedBuffer` packet storage and non-copy `AVAudioPCMBuffer` initialization.
//!
//! Used by `super::{compressed_converter, register}` to hold compressed audio packets and to wrap
//! a game's own buffer list as a PCM buffer.
//!
//! Uses `super::{buffers, formats, trouble}`, `crate::apple::audio::audio_file`,
//! `crate::apple::shared::{counted, object, properties, type_ids}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: C layouts, `CompressedStorage`, the buffer table, `register`, Objective-C
//! buffer methods, and the non-copy PCM initializer.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::buffers;
use super::formats::format_of;
use super::trouble::refuse;
use crate::apple::audio::audio_file::{four, Asbd, LPCM};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const DEFAULT_MAX_PACKET_SIZE: usize = 4096;
/// Sample memory larger than this is a mistake in the request, not a sound.
const MOST_BYTES: usize = 1 << 30;
const ALAW: u32 = four(b"alaw");
const ULAW: u32 = four(b"ulaw");
/// The one common format whose packets lean on earlier ones (xHE-AAC).
const UNIFIED_SPEECH_AUDIO: u32 = four(b"usac");
/// Apple's words when a sample format is given where a packed one belongs.
const PACKED_FORMAT_RULE: &str = "!(fmt.IsLinearPCM() || fmt.mFormatID == kAudioFormatALaw || \
     fmt.mFormatID == kAudioFormatULaw)";

/// C's `AudioStreamPacketDescription`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct PacketDescription {
    pub(super) start_offset: i64,
    pub(super) variable_frames: u32,
    pub(super) data_byte_size: u32,
}

/// C's `AudioStreamPacketDependencyDescription`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PacketDependency {
    is_independently_decodable: u32,
    pre_roll_count: u32,
    flags: u32,
    reserved: u32,
}

#[repr(C)]
struct SingleAudioBufferList {
    number_buffers: u32,
    padding: u32,
    number_channels: u32,
    data_byte_size: u32,
    data_pointer: *mut u8,
}

pub(crate) struct CompressedStorage {
    pub(crate) format: Asbd,
    pub(crate) packet_capacity: u32,
    pub(crate) maximum_packet_size: isize,
    pub(crate) byte_capacity: u32,
    packet_count: Mutex<u32>,
    raw_bytes: *mut [u8],
    /// Empty for formats whose packets all have one size.
    descriptions: *mut [PacketDescription],
    /// Empty for formats whose packets stand on their own.
    dependencies: *mut [PacketDependency],
    buffer_list: *mut SingleAudioBufferList,
}

// The memory is plain numbers the game and the converter take turns with, as on an iPhone.
unsafe impl Send for CompressedStorage {}
unsafe impl Sync for CompressedStorage {}

impl CompressedStorage {
    fn new(format: Asbd, packet_capacity: u32, maximum_packet_size: isize) -> Option<Self> {
        let packet_size = if maximum_packet_size > 0 {
            maximum_packet_size as usize
        } else if format.bytes_per_packet > 0 {
            format.bytes_per_packet as usize
        } else {
            DEFAULT_MAX_PACKET_SIZE
        };
        let total_bytes = (packet_capacity as usize).checked_mul(packet_size)?;
        if total_bytes > MOST_BYTES {
            return None;
        }
        let described = match format.bytes_per_packet {
            0 => packet_capacity as usize,
            _ => 0,
        };
        let dependent = match format.format {
            UNIFIED_SPEECH_AUDIO => packet_capacity as usize,
            _ => 0,
        };
        let raw_bytes = Box::into_raw(vec![0u8; total_bytes.max(1)].into_boxed_slice());
        let descriptions = Box::into_raw(vec![PacketDescription::default(); described].into_boxed_slice());
        let dependencies = Box::into_raw(vec![PacketDependency::default(); dependent].into_boxed_slice());
        let buffer_list = Box::into_raw(Box::new(SingleAudioBufferList {
            number_buffers: 1,
            padding: 0,
            number_channels: format.channels.max(1),
            data_byte_size: 0,
            data_pointer: raw_bytes as *mut u8,
        }));
        Some(Self {
            format,
            packet_capacity,
            maximum_packet_size: packet_size as isize,
            byte_capacity: total_bytes as u32,
            packet_count: Mutex::new(0),
            raw_bytes,
            descriptions,
            dependencies,
            buffer_list,
        })
    }

    pub(super) fn data_pointer(&self) -> *mut u8 {
        self.raw_bytes as *mut u8
    }

    pub(super) fn packet_count(&self) -> u32 {
        *self.counted_packets()
    }

    pub(super) fn set_packet_count(&self, count: u32) {
        let clamped = count.min(self.packet_capacity);
        *self.counted_packets() = clamped;
        if self.format.bytes_per_packet > 0 {
            self.set_byte_length(clamped.saturating_mul(self.format.bytes_per_packet));
        }
    }

    /// The bytes in use, which the game may also set straight in the buffer list.
    pub(super) fn byte_length(&self) -> u32 {
        unsafe { std::ptr::addr_of!((*self.buffer_list).data_byte_size).read_volatile() }.min(self.byte_capacity)
    }

    pub(super) fn set_byte_length(&self, length: u32) {
        let clamped = length.min(self.byte_capacity);
        unsafe { std::ptr::addr_of_mut!((*self.buffer_list).data_byte_size).write_volatile(clamped) };
    }

    /// Where each filled packet lies, or `None` when a description points outside the data.
    pub(super) fn packets(&self) -> Option<Vec<PacketDescription>> {
        let count = self.packet_count() as usize;
        let length = u64::from(self.byte_length());
        let size = self.format.bytes_per_packet;
        (0..count)
            .map(|index| {
                let packet = match size {
                    0 => unsafe { (self.descriptions as *const PacketDescription).add(index).read() },
                    _ => PacketDescription {
                        start_offset: (index * size as usize) as i64,
                        variable_frames: 0,
                        data_byte_size: size,
                    },
                };
                let start = u64::try_from(packet.start_offset).ok()?;
                let end = start.checked_add(u64::from(packet.data_byte_size))?;
                (end <= length).then_some(packet)
            })
            .collect()
    }

    /// The bytes of one packet that `packets` answered.
    pub(super) fn packet_bytes(&self, packet: &PacketDescription) -> &[u8] {
        let start = (packet.start_offset.max(0) as usize).min(self.byte_capacity as usize);
        let length = (packet.data_byte_size as usize).min(self.byte_capacity as usize - start);
        unsafe { std::slice::from_raw_parts(self.data_pointer().add(start), length) }
    }

    /// Empties the buffer.
    pub(super) fn clear(&self) {
        *self.counted_packets() = 0;
        self.set_byte_length(0);
    }

    /// Adds one packet after the ones already there; false when it does not fit.
    pub(super) fn push_packet(&self, bytes: &[u8], variable_frames: u32) -> bool {
        let index = self.packet_count();
        let start = self.byte_length();
        let end = (start as usize).checked_add(bytes.len());
        if index >= self.packet_capacity || end.is_none_or(|end| end > self.byte_capacity as usize) {
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.data_pointer().add(start as usize), bytes.len());
        }
        if self.format.bytes_per_packet == 0 {
            let description = PacketDescription {
                start_offset: i64::from(start),
                variable_frames,
                data_byte_size: bytes.len() as u32,
            };
            unsafe {
                (self.descriptions as *mut PacketDescription)
                    .add(index as usize)
                    .write(description)
            };
        }
        *self.counted_packets() = index + 1;
        self.set_byte_length(start + bytes.len() as u32);
        true
    }

    fn counted_packets(&self) -> MutexGuard<'_, u32> {
        self.packet_count
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Takes over another buffer's packets, up to what fits here.
    fn copy_from(&self, other: &Self) {
        let bytes = other.byte_length().min(self.byte_capacity);
        let described = other.descriptions.len().min(self.descriptions.len());
        let dependent = other.dependencies.len().min(self.dependencies.len());
        unsafe {
            std::ptr::copy_nonoverlapping(other.data_pointer(), self.data_pointer(), bytes as usize);
            std::ptr::copy_nonoverlapping(
                other.descriptions as *const PacketDescription,
                self.descriptions as *mut PacketDescription,
                described,
            );
            std::ptr::copy_nonoverlapping(
                other.dependencies as *const PacketDependency,
                self.dependencies as *mut PacketDependency,
                dependent,
            );
        }
        *self.counted_packets() = other.packet_count().min(self.packet_capacity);
        self.set_byte_length(bytes);
    }
}

impl Drop for CompressedStorage {
    fn drop(&mut self) {
        unsafe {
            drop(Box::from_raw(self.raw_bytes));
            drop(Box::from_raw(self.descriptions));
            drop(Box::from_raw(self.dependencies));
            drop(Box::from_raw(self.buffer_list));
        }
    }
}

static COMPRESSED_BUFFERS: Mutex<Option<HashMap<Id, Arc<CompressedStorage>>>> = Mutex::new(None);

fn compressed_buffers() -> MutexGuard<'static, Option<HashMap<Id, Arc<CompressedStorage>>>> {
    COMPRESSED_BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Returns the compressed buffer storage for `buffer`, if it is an `AVAudioCompressedBuffer`.
pub(crate) fn compressed_of(buffer: Id) -> Option<Arc<CompressedStorage>> {
    compressed_buffers().as_ref()?.get(&buffer).cloned()
}

/// Registers `AVAudioCompressedBuffer` and the no-copy `AVAudioPCMBuffer` initializer.
pub(super) fn register() {
    register_compressed_buffer();
    register_pcm_nocopy_initializer();
}

fn register_compressed_buffer() {
    let class = define_class("AVAudioCompressedBuffer", "AVAudioBuffer", OBJECT_INSTANCE_SIZE);
    methods(
        class,
        &[
            (
                "initWithFormat:packetCapacity:maximumPacketSize:",
                compressed_init_with_size as usize,
            ),
            ("initWithFormat:packetCapacity:", compressed_init as usize),
            ("packetCapacity", compressed_packet_capacity as usize),
            ("packetCount", compressed_packet_count as usize),
            ("setPacketCount:", compressed_set_packet_count as usize),
            ("maximumPacketSize", compressed_maximum_packet_size as usize),
            ("data", compressed_data as usize),
            ("byteCapacity", compressed_byte_capacity as usize),
            ("byteLength", compressed_byte_length as usize),
            ("setByteLength:", compressed_set_byte_length as usize),
            ("packetDescriptions", compressed_packet_descriptions as usize),
            ("packetDependencies", compressed_packet_dependencies as usize),
            ("audioBufferList", compressed_buffer_list as usize),
            ("mutableAudioBufferList", compressed_buffer_list as usize),
            ("copyWithZone:", compressed_copy as usize),
            ("mutableCopyWithZone:", compressed_copy as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn register_pcm_nocopy_initializer() {
    let pcm_buffer = runtime::class_named("AVAudioPCMBuffer");
    if pcm_buffer != 0 {
        methods(
            pcm_buffer,
            &[(
                "initWithPCMFormat:bufferListNoCopy:deallocator:",
                pcm_init_nocopy as usize,
            )],
        );
    }
}

extern "C" fn compressed_init_with_size(
    this: Id,
    _: Sel,
    format: Id,
    packet_capacity: u32,
    maximum_packet_size: isize,
) -> Id {
    let Some(description) = format_of(format) else {
        return 0;
    };
    if matches!(description.format, LPCM | ALAW | ULAW) {
        refuse(PACKED_FORMAT_RULE);
        return 0;
    }
    let Some(storage) = CompressedStorage::new(description, packet_capacity, maximum_packet_size) else {
        return 0;
    };
    compressed_buffers()
        .get_or_insert_with(HashMap::new)
        .insert(this, Arc::new(storage));
    property_set_object(this, "format", format);
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            let removed = compressed_buffers().as_mut().and_then(|table| table.remove(&gone));
            drop(removed);
        });
    }
    this
}

extern "C" fn compressed_init(this: Id, selector: Sel, format: Id, packet_capacity: u32) -> Id {
    let max_size = format_of(format)
        .map(|description| description.bytes_per_packet as isize)
        .unwrap_or(0);
    compressed_init_with_size(this, selector, format, packet_capacity, max_size)
}

extern "C" fn compressed_packet_capacity(this: Id, _: Sel) -> u32 {
    compressed_of(this).map_or(0, |storage| storage.packet_capacity)
}

extern "C" fn compressed_packet_count(this: Id, _: Sel) -> u32 {
    compressed_of(this).map_or(0, |storage| storage.packet_count())
}

extern "C" fn compressed_set_packet_count(this: Id, _: Sel, count: u32) {
    if let Some(storage) = compressed_of(this) {
        storage.set_packet_count(count);
    }
}

extern "C" fn compressed_maximum_packet_size(this: Id, _: Sel) -> isize {
    compressed_of(this).map_or(0, |storage| storage.maximum_packet_size)
}

extern "C" fn compressed_data(this: Id, _: Sel) -> *mut u8 {
    compressed_of(this).map_or(std::ptr::null_mut(), |storage| storage.data_pointer())
}

extern "C" fn compressed_byte_capacity(this: Id, _: Sel) -> u32 {
    compressed_of(this).map_or(0, |storage| storage.byte_capacity)
}

extern "C" fn compressed_byte_length(this: Id, _: Sel) -> u32 {
    compressed_of(this).map_or(0, |storage| storage.byte_length())
}

extern "C" fn compressed_set_byte_length(this: Id, _: Sel, length: u32) {
    if let Some(storage) = compressed_of(this) {
        storage.set_byte_length(length);
    }
}

extern "C" fn compressed_packet_descriptions(this: Id, _: Sel) -> *mut PacketDescription {
    compressed_of(this)
        .filter(|storage| !storage.descriptions.is_empty())
        .map_or(std::ptr::null_mut(), |storage| {
            storage.descriptions as *mut PacketDescription
        })
}

extern "C" fn compressed_packet_dependencies(this: Id, _: Sel) -> *mut u8 {
    compressed_of(this)
        .filter(|storage| !storage.dependencies.is_empty())
        .map_or(std::ptr::null_mut(), |storage| storage.dependencies as *mut u8)
}

extern "C" fn compressed_buffer_list(this: Id, _: Sel) -> *mut u8 {
    compressed_of(this).map_or(std::ptr::null_mut(), |storage| storage.buffer_list as *mut u8)
}

extern "C" fn compressed_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let Some(storage) = compressed_of(this) else {
        return 0;
    };
    let format = property_get(this, "format").unwrap_or(0) as Id;
    let copy = runtime::alloc_instance(runtime::class_named("AVAudioCompressedBuffer"));
    if compressed_init_with_size(copy, 0, format, storage.packet_capacity, storage.maximum_packet_size) == 0 {
        return 0;
    }
    if let Some(target) = compressed_of(copy) {
        target.copy_from(&storage);
    }
    copy
}

/// Makes a PCM buffer that reads and writes the game's own memory, without copying it.
///
/// The list must have the shape of the format: one buffer of all channels when they are
/// interleaved, or one buffer for each channel. Anything else answers nil.
extern "C" fn pcm_init_nocopy(this: Id, _: Sel, format: Id, list: *const u8, deallocator: usize) -> Id {
    let Some(description) = format_of(format) else {
        return 0;
    };
    let Some(samples) = (unsafe { buffers::Samples::wrap(description, list, deallocator) }) else {
        return 0;
    };
    buffers::adopt(this, format, samples)
}
