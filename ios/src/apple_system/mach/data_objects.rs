//! `dispatch_data_t`: immutable, counted byte pieces that join and split without copying.
//!
//! Each object is also an `NSData` (class `OS_dispatch_data`), as on 64-bit iPhones. Used by
//! `super::{object_classes, channel_transfers}`, `crate::apple::core_data::data` (for `-bytes`) and
//! games. Uses `super::{blocks, queues, queue_records}`, `apple::shared::counted` and
//! `apple_system::{heap, io}`.
//!
//! Main parts, in order: buffer and object types, `register`, the functions other modules use,
//! the C entry points and messages, then the private helpers.

use super::blocks::{block_copy, BlockHeader};
use super::object_classes::{class_of_kind, ObjectKind, DATA_INSTANCE_SIZE};
use super::{queue_records, queues};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::heap;
use crate::loader::symbols::{leak, Registry};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

/// Offset of the record pointer, after `isa` and the `NSData` storage slot.
const RECORD_OFFSET: usize = 16;
/// Block flag for a block that is never copied or freed.
const BLOCK_IS_GLOBAL: i32 = 1 << 28;

/// Memory holding bytes, and how it is given back.
struct Buffer {
    pointer: usize,
    length: usize,
    ending: Ending,
}

enum Ending {
    /// Our own copy (kept only to be dropped with the buffer).
    Owned(#[allow(dead_code)] Box<[u8]>),
    Free,
    Unmap,
    /// The game's destructor block (copied), run on a queue (retained).
    Block {
        block: usize,
        queue: usize,
    },
}

/// Part of a buffer.
#[derive(Clone)]
struct Piece {
    buffer: Arc<Buffer>,
    offset: usize,
    length: usize,
}

struct Record {
    pieces: Vec<Piece>,
    size: usize,
    /// All pieces joined, made the first time one run of bytes is needed.
    joined: OnceLock<Arc<Buffer>>,
}

/// The `OS_dispatch_data` class, once defined.
static CLASS: AtomicUsize = AtomicUsize::new(0);
/// The object behind `_dispatch_data_empty`, and the two named destructor blocks.
static EMPTY: OnceLock<usize> = OnceLock::new();
static FREE_DESTRUCTOR: OnceLock<usize> = OnceLock::new();
static UNMAP_DESTRUCTOR: OnceLock<usize> = OnceLock::new();

/// Registers the `dispatch_data_*` functions and their constants.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_data_create", data_create as usize);
    registry.function("dispatch_data_get_size", data_get_size as usize);
    registry.function("dispatch_data_create_concat", data_create_concat as usize);
    registry.function("dispatch_data_create_subrange", data_create_subrange as usize);
    registry.function("dispatch_data_create_map", data_create_map as usize);
    registry.function("dispatch_data_apply", data_apply as usize);
    registry.function("dispatch_data_copy_region", data_copy_region as usize);
    registry.data("_dispatch_data_empty", empty());
    registry.data("_dispatch_data_destructor_free", leak(free_destructor()));
    registry.data("_dispatch_data_destructor_munmap", leak(unmap_destructor()));
}

/// The `NSData` messages `OS_dispatch_data` answers its own way.
pub(super) fn add_methods(class: Class) {
    CLASS.store(class, Ordering::Relaxed);
    methods(
        class,
        &[
            ("length", message_length as usize),
            ("copyWithZone:", message_copy as usize),
            ("description", message_description as usize),
            ("debugDescription", message_description as usize),
        ],
    );
}

/// The one empty data object.
pub(super) fn empty() -> usize {
    *EMPTY.get_or_init(|| allocate(Vec::new()))
}

/// A new data object, with one reference, holding `bytes`.
pub(super) fn from_vector(bytes: Vec<u8>) -> usize {
    let owned = bytes.into_boxed_slice();
    let length = owned.len();
    let buffer = Buffer {
        pointer: owned.as_ptr() as usize,
        length,
        ending: Ending::Owned(owned),
    };
    with_pieces(vec![Piece {
        buffer: Arc::new(buffer),
        offset: 0,
        length,
    }])
}

/// A data object's bytes as one run, valid while the object is held. `(0, 0)` for none.
pub(super) fn contiguous(data: usize) -> (usize, usize) {
    let Some(record) = record(data) else { return (0, 0) };
    match record.pieces.as_slice() {
        [] => (0, 0),
        [piece] => (piece.buffer.pointer + piece.offset, piece.length),
        pieces => {
            let joined = record.joined.get_or_init(|| Arc::new(join(pieces, record.size)));
            (joined.pointer, joined.length)
        }
    }
}

/// For `NSData`'s storage: the bytes of `object` if it is dispatch data.
pub fn nsdata_contents(object: usize) -> Option<(usize, usize)> {
    record(object)?;
    let (pointer, length) = contiguous(object);
    (length > 0).then_some((pointer, length))
}

/// A new data object, with one reference, for `length` bytes of `data` from `offset`.
pub(super) fn subrange(data: usize, offset: usize, length: usize) -> usize {
    let pieces = pieces_of(data);
    let size: usize = pieces.iter().map(|piece| piece.length).sum();
    if offset >= size || length == 0 {
        return counted::retain(empty());
    }
    let length = length.min(size - offset);
    if offset == 0 && length == size && record(data).is_some() {
        return counted::retain(data);
    }
    let end = offset + length;
    let mut start = 0;
    let mut chosen = Vec::new();
    for piece in pieces {
        let next = start + piece.length;
        let from = offset.max(start);
        let to = end.min(next);
        if from < to {
            chosen.push(Piece {
                offset: piece.offset + (from - start),
                length: to - from,
                buffer: piece.buffer,
            });
        }
        start = next;
    }
    with_pieces(chosen)
}

/// A new data object, with one reference, holding the bytes of `first` then `second`.
pub(super) fn concatenate(first: usize, second: usize) -> usize {
    let mut pieces = pieces_of(first);
    let rest = pieces_of(second);
    // With one side empty the other is the answer itself.
    if pieces.is_empty() && record(second).is_some() {
        return counted::retain(second);
    }
    if rest.is_empty() && record(first).is_some() {
        return counted::retain(first);
    }
    pieces.extend(rest);
    with_pieces(pieces)
}

fn with_pieces(mut pieces: Vec<Piece>) -> usize {
    pieces.retain(|piece| piece.length > 0);
    if pieces.is_empty() {
        return counted::retain(empty());
    }
    let object = allocate(pieces);
    counted::track(object, clean_up);
    object
}

fn allocate(pieces: Vec<Piece>) -> usize {
    let size = pieces.iter().map(|piece| piece.length).sum();
    let record = Box::new(Record {
        pieces,
        size,
        joined: OnceLock::new(),
    });
    let class = class_of_kind(ObjectKind::Data);
    let object = heap::calloc(1, DATA_INSTANCE_SIZE) as usize;
    assert!(object != 0, "out of memory for a data object");
    unsafe {
        *(object as *mut usize) = class;
        *((object + RECORD_OFFSET) as *mut *mut Record) = Box::into_raw(record);
    }
    object
}

/// The record of a dispatch data object (`None` for anything else).
fn record<'a>(object: usize) -> Option<&'a Record> {
    if object == 0 {
        return None;
    }
    let class = unsafe { *(object as *const usize) };
    let ours = EMPTY.get() == Some(&object) || (class != 0 && class == CLASS.load(Ordering::Relaxed));
    if !ours {
        return None;
    }
    unsafe { (*((object + RECORD_OFFSET) as *const *const Record)).as_ref() }
}

/// The pieces of `data`; a plain `NSData` passed in its place is copied.
fn pieces_of(data: usize) -> Vec<Piece> {
    if let Some(record) = record(data) {
        return record.pieces.clone();
    }
    if data == 0 || runtime::class_named("NSData") == 0 || !crate::apple::core_data::data::is_data(data) {
        return Vec::new();
    }
    let owned = crate::apple::core_data::data::bytes(data).into_boxed_slice();
    let length = owned.len();
    let buffer = Buffer {
        pointer: owned.as_ptr() as usize,
        length,
        ending: Ending::Owned(owned),
    };
    vec![Piece {
        buffer: Arc::new(buffer),
        offset: 0,
        length,
    }]
}

fn join(pieces: &[Piece], size: usize) -> Buffer {
    let mut bytes = Vec::with_capacity(size);
    for piece in pieces {
        let start = (piece.buffer.pointer + piece.offset) as *const u8;
        bytes.extend_from_slice(unsafe { std::slice::from_raw_parts(start, piece.length) });
    }
    let owned = bytes.into_boxed_slice();
    Buffer {
        pointer: owned.as_ptr() as usize,
        length: owned.len(),
        ending: Ending::Owned(owned),
    }
}

fn clean_up(object: Id) {
    let slot = (object + RECORD_OFFSET) as *mut *mut Record;
    let record = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    // The NSData slot only borrowed the bytes; it goes first.
    crate::apple::core_data::data::clean_up(object);
    if !record.is_null() {
        drop(unsafe { Box::from_raw(record) });
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        match self.ending {
            Ending::Owned(_) => {}
            // The game's own memory, from our `malloc`.
            Ending::Free => heap::free(self.pointer as *mut libc::c_void),
            Ending::Unmap => {
                crate::apple_system::memory_maps::ios_munmap(self.pointer, self.length);
            }
            Ending::Block { block, queue } => {
                queues::send_copied(queue, block);
                counted::release(queue);
            }
        }
    }
}

fn free_destructor() -> usize {
    *FREE_DESTRUCTOR.get_or_init(|| marker_block(named_destructor_called))
}

fn unmap_destructor() -> usize {
    *UNMAP_DESTRUCTOR.get_or_init(|| marker_block(named_destructor_called))
}

/// A global block that only stands for a way of freeing memory.
fn marker_block(invoke: extern "C" fn(usize)) -> usize {
    static DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<BlockHeader>(), 0, 0];
    leak(BlockHeader {
        isa: super::blocks::global_block_class(),
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke: invoke as usize,
        descriptor: &DESCRIPTOR,
    })
}

extern "C" fn named_destructor_called(_block: usize) {
    crate::log!("a dispatch_data destructor constant was called directly (it frees nothing by itself)");
}

/// Makes data from the game's bytes: copied for the default destructor, else borrowed until release.
extern "C" fn data_create(bytes: usize, size: usize, queue: usize, destructor: usize) -> usize {
    if destructor == 0 {
        if bytes == 0 || size == 0 {
            return counted::retain(empty());
        }
        let copy = unsafe { std::slice::from_raw_parts(bytes as *const u8, size) }.to_vec();
        return from_vector(copy);
    }
    let ending = if destructor == free_destructor() {
        Ending::Free
    } else if destructor == unmap_destructor() {
        Ending::Unmap
    } else {
        let queue = if queue == 0 {
            queue_records::dispatch_get_global_queue(0, 0)
        } else {
            queue
        };
        counted::retain(queue);
        Ending::Block {
            block: block_copy(destructor as *mut BlockHeader) as usize,
            queue,
        }
    };
    let buffer = Buffer {
        pointer: bytes,
        length: size,
        ending,
    };
    // Empty data is the shared object; dropping the buffer runs the destructor at once.
    if bytes == 0 || size == 0 {
        drop(buffer);
        return counted::retain(empty());
    }
    with_pieces(vec![Piece {
        buffer: Arc::new(buffer),
        offset: 0,
        length: size,
    }])
}

extern "C" fn data_get_size(data: usize) -> usize {
    record(data).map_or(0, |record| record.size)
}

extern "C" fn data_create_concat(first: usize, second: usize) -> usize {
    concatenate(first, second)
}

extern "C" fn data_create_subrange(data: usize, offset: usize, length: usize) -> usize {
    subrange(data, offset, length)
}

/// Data whose bytes are one run, and where that run is.
extern "C" fn data_create_map(data: usize, buffer_out: *mut usize, size_out: *mut usize) -> usize {
    let (pointer, length) = contiguous(data);
    let pieces = record(data).map_or(0, |record| record.pieces.len());
    let mapped = if pieces == 1 {
        counted::retain(data)
    } else if length == 0 {
        counted::retain(empty())
    } else {
        let joined = record(data).and_then(|record| record.joined.get().cloned());
        joined.map_or_else(
            || counted::retain(empty()),
            |buffer| {
                with_pieces(vec![Piece {
                    buffer,
                    offset: 0,
                    length,
                }])
            },
        )
    };
    unsafe {
        if !buffer_out.is_null() {
            *buffer_out = pointer;
        }
        if !size_out.is_null() {
            *size_out = length;
        }
    }
    mapped
}

/// Calls `applier(region, offset, bytes, size)` for each piece until it answers false.
extern "C" fn data_apply(data: usize, applier: usize) -> bool {
    if applier == 0 {
        return true;
    }
    let pieces = record(data).map_or_else(Vec::new, |record| record.pieces.clone());
    let single = pieces.len() == 1;
    let invoke: extern "C" fn(usize, usize, usize, usize, usize) -> bool =
        unsafe { std::mem::transmute((*(applier as *const BlockHeader)).invoke) };
    let mut offset = 0;
    for piece in pieces {
        let (start, length) = (piece.buffer.pointer + piece.offset, piece.length);
        let region = if single {
            counted::retain(data)
        } else {
            with_pieces(vec![piece])
        };
        let keep_going = invoke(applier, region, offset, start, length);
        counted::release(region);
        if !keep_going {
            return false;
        }
        offset += length;
    }
    true
}

/// The piece holding `location`, and where that piece starts.
extern "C" fn data_copy_region(data: usize, location: usize, offset_out: *mut usize) -> usize {
    let pieces = record(data).map_or_else(Vec::new, |record| record.pieces.clone());
    let single = pieces.len() == 1;
    let mut start = 0;
    let mut region = None;
    for piece in pieces {
        if location < start + piece.length {
            region = Some(piece);
            break;
        }
        start += piece.length;
    }
    if !offset_out.is_null() {
        unsafe { *offset_out = start };
    }
    match region {
        Some(_) if single => counted::retain(data),
        Some(piece) => with_pieces(vec![piece]),
        None => counted::retain(empty()),
    }
}

extern "C" fn message_length(this: Id, _: Sel) -> usize {
    data_get_size(this)
}

/// The data cannot change, so a copy is the same object.
extern "C" fn message_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn message_description(this: Id, _: Sel) -> Id {
    let size = data_get_size(this);
    crate::apple::core_data::string::make(&format!("<OS_dispatch_data: data[{this:#x}] = {{ size = {size} }}>"))
}
