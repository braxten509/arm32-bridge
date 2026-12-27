//! How a buffer queue asks a buffer for its times, readiness and size.
//!
//! Used by `super::buffer_queue` and `super::queue_triggers`. Uses `crate::apple::media::core_video`
//! and `crate::apple_system::mach` for copied blocks.
//!
//! Main parts, in order: the two C records, the ready-made sample callbacks, and `Reader`.

use std::sync::OnceLock;

use crate::apple::core_data::string;
use crate::apple::media::core_video::{
    compare_times, sample_total_duration, sample_total_size, with_sample_ref, CmTime,
};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

type TimeCallback = extern "C" fn(Id, usize) -> CmTime;
type ReadyCallback = extern "C" fn(Id, usize) -> u8;
type CompareCallback = extern "C" fn(Id, Id, usize) -> isize;
type SizeCallback = extern "C" fn(Id, usize) -> usize;

/// `CMBufferCallbacks`; Core Media packs it to four bytes.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
pub(super) struct Callbacks {
    version: u32,
    refcon: usize,
    decode_time: Option<TimeCallback>,
    presentation_time: Option<TimeCallback>,
    duration: Option<TimeCallback>,
    data_ready: Option<ReadyCallback>,
    compare: Option<CompareCallback>,
    ready_notification: Id,
    total_size: Option<SizeCallback>,
}

/// `CMBufferHandlers`: the same questions asked of blocks.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
pub(super) struct Handlers {
    version: u32,
    decode_time: usize,
    presentation_time: usize,
    duration: usize,
    data_ready: usize,
    compare: usize,
    ready_notification: Id,
    total_size: usize,
}

/// Reads a record whose last field exists only from version 1 on.
///
/// # Safety
/// `record` points at a `Record` of the version it states.
unsafe fn read_versioned<Record: Copy>(record: *const Record) -> Record {
    let version = record.cast::<u32>().read_unaligned();
    let length = std::mem::size_of::<Record>() - if version == 0 { 8 } else { 0 };
    let mut read = std::mem::MaybeUninit::<Record>::zeroed();
    std::ptr::copy_nonoverlapping(record.cast::<u8>(), read.as_mut_ptr().cast::<u8>(), length);
    read.assume_init()
}

extern "C" fn sample_decode_time(sample: Id, _refcon: usize) -> CmTime {
    with_sample_ref(sample, |entry| entry.decode_time).unwrap_or(CmTime::INVALID)
}

extern "C" fn sample_presentation_time(sample: Id, _refcon: usize) -> CmTime {
    with_sample_ref(sample, |entry| entry.time).unwrap_or(CmTime::INVALID)
}

extern "C" fn sample_duration(sample: Id, _refcon: usize) -> CmTime {
    sample_total_duration(sample)
}

extern "C" fn sample_ready(sample: Id, _refcon: usize) -> u8 {
    with_sample_ref(sample, |entry| u8::from(entry.data_ready)).unwrap_or(0)
}

extern "C" fn sample_order(first: Id, second: Id, _refcon: usize) -> isize {
    let first = sample_presentation_time(first, 0);
    let second = sample_presentation_time(second, 0);
    compare_times(&first, &second) as isize
}

extern "C" fn sample_size(sample: Id, _refcon: usize) -> usize {
    sample_total_size(sample)
}

fn sample_callbacks(sorted: bool) -> Callbacks {
    Callbacks {
        version: 1,
        refcon: 0,
        decode_time: Some(sample_decode_time),
        presentation_time: Some(sample_presentation_time),
        duration: Some(sample_duration),
        data_ready: Some(sample_ready),
        compare: sorted.then_some(sample_order as CompareCallback),
        ready_notification: string::make("FigSampleBufferDataBecameReady"),
        total_size: Some(sample_size),
    }
}

/// The address of the ready-made callbacks for sample buffers, which lives for good.
pub(super) fn ready_made(sorted: bool) -> usize {
    static UNSORTED: OnceLock<usize> = OnceLock::new();
    static SORTED: OnceLock<usize> = OnceLock::new();
    let place = if sorted { &SORTED } else { &UNSORTED };
    *place.get_or_init(|| Box::into_raw(Box::new(sample_callbacks(sorted))) as usize)
}

/// Runs a block that takes one buffer.
///
/// # Safety
/// `block` is a live block with this signature.
unsafe fn run_block<Answer>(block: usize, buffer: Id) -> Answer {
    let run: extern "C" fn(usize, Id) -> Answer = std::mem::transmute((*(block as *const BlockHeader)).invoke);
    run(block, buffer)
}

/// What a queue was made with.
pub(super) enum Reader {
    Functions(Callbacks),
    Blocks(Handlers),
}

impl Reader {
    /// Copies a game's callbacks record; `None` when it can't answer how long a buffer lasts.
    ///
    /// # Safety
    /// `record` points at a `CMBufferCallbacks`.
    pub(super) unsafe fn functions(record: *const Callbacks) -> Option<Reader> {
        let callbacks = read_versioned(record);
        let duration = callbacks.duration;
        duration.map(|_| Reader::Functions(callbacks))
    }

    /// Copies a game's record of blocks and the blocks themselves.
    ///
    /// # Safety
    /// `record` points at a `CMBufferHandlers`.
    pub(super) unsafe fn blocks(record: *const Handlers) -> Option<Reader> {
        let mut handlers = read_versioned(record);
        if handlers.duration == 0 {
            return None;
        }
        let copy = |block: usize| block_copy(block as *mut BlockHeader) as usize;
        handlers.decode_time = copy(handlers.decode_time);
        handlers.presentation_time = copy(handlers.presentation_time);
        handlers.duration = copy(handlers.duration);
        handlers.data_ready = copy(handlers.data_ready);
        handlers.compare = copy(handlers.compare);
        handlers.total_size = copy(handlers.total_size);
        Some(Reader::Blocks(handlers))
    }

    fn time(&self, buffer: Id, function: Option<TimeCallback>, refcon: usize, block: usize) -> CmTime {
        match (function, block) {
            (Some(function), _) => function(buffer, refcon),
            (None, 0) => CmTime::INVALID,
            (None, block) => unsafe { run_block(block, buffer) },
        }
    }

    pub(super) fn decode_time(&self, buffer: Id) -> CmTime {
        match *self {
            Reader::Functions(record) => self.time(buffer, record.decode_time, record.refcon, 0),
            Reader::Blocks(record) => self.time(buffer, None, 0, record.decode_time),
        }
    }

    pub(super) fn presentation_time(&self, buffer: Id) -> CmTime {
        match *self {
            Reader::Functions(record) => self.time(buffer, record.presentation_time, record.refcon, 0),
            Reader::Blocks(record) => self.time(buffer, None, 0, record.presentation_time),
        }
    }

    pub(super) fn duration(&self, buffer: Id) -> CmTime {
        match *self {
            Reader::Functions(record) => self.time(buffer, record.duration, record.refcon, 0),
            Reader::Blocks(record) => self.time(buffer, None, 0, record.duration),
        }
    }

    /// A queue without a readiness question treats every buffer as ready.
    pub(super) fn is_ready(&self, buffer: Id) -> bool {
        match *self {
            Reader::Functions(record) => {
                let (function, refcon) = (record.data_ready, record.refcon);
                function.is_none_or(|function| function(buffer, refcon) != 0)
            }
            Reader::Blocks(record) => {
                let block = record.data_ready;
                block == 0 || unsafe { run_block::<u8>(block, buffer) } != 0
            }
        }
    }

    /// Whether the queue has an order of its own rather than that of arrival.
    pub(super) fn is_sorted(&self) -> bool {
        match *self {
            Reader::Functions(record) => {
                let compare = record.compare;
                compare.is_some()
            }
            Reader::Blocks(record) => record.compare != 0,
        }
    }

    /// How two buffers compare; `None` for a queue that keeps arrival order.
    pub(super) fn compare(&self, first: Id, second: Id) -> Option<isize> {
        match *self {
            Reader::Functions(record) => {
                let (function, refcon) = (record.compare, record.refcon);
                function.map(|function| function(first, second, refcon))
            }
            Reader::Blocks(record) => {
                let block = record.compare;
                (block != 0).then(|| unsafe {
                    let run: extern "C" fn(usize, Id, Id) -> isize =
                        std::mem::transmute((*(block as *const BlockHeader)).invoke);
                    run(block, first, second)
                })
            }
        }
    }

    pub(super) fn total_size(&self, buffer: Id) -> usize {
        match *self {
            Reader::Functions(record) => {
                let (function, refcon) = (record.total_size, record.refcon);
                function.map_or(0, |function| function(buffer, refcon))
            }
            Reader::Blocks(record) => match record.total_size {
                0 => 0,
                block => unsafe { run_block(block, buffer) },
            },
        }
    }

    /// The name of the notice a buffer posts when its data arrives, or zero.
    pub(super) fn ready_notification(&self) -> Id {
        match *self {
            Reader::Functions(record) => record.ready_notification,
            Reader::Blocks(record) => record.ready_notification,
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Reader::Blocks(record) = *self {
            let blocks = [
                record.decode_time,
                record.presentation_time,
                record.duration,
                record.data_ready,
                record.compare,
                record.total_size,
            ];
            for block in blocks {
                block_release(block as *mut BlockHeader);
            }
        }
    }
}
