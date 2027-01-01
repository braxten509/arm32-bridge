//! `NSData` and `NSMutableData`: reference-counted byte buffers exposed to 64-bit and 32-bit games.
//!
//! Used by `crate::apple::register`, sibling `core_data` modules (`string`, `plist`, `json`, `xml`,
//! `core_foundation`, `keychain`, `scanner`), `apple::{audio, services}`, `fw::graphics`, and
//! `guest32`. Uses `apple::shared::{counted, object}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: submodule declarations and re-exports, layout constants and class storage,
//! public constructors and readers (`make`, `make_mutable`, `make_over`, `is_data`, `bytes`,
//! `register`), and internal slot/lifecycle helpers shared with `methods`.

pub mod deallocators;
mod extras;
mod methods;
pub mod storage;

#[cfg(feature = "own_tests")]
mod data_tests;

use std::sync::OnceLock;

use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

pub(crate) use methods::bytes_text;
pub use storage::{game_free, keep_bytes_in, ByteHeap, Bytes, Free, HeapHeld};

const DATA_INSTANCE_SIZE: usize = 16;
const BYTES_SLOT_OFFSET: usize = 8;

static CLASSES: OnceLock<[Class; 2]> = OnceLock::new();

/// Creates a new `+1` `NSData` holding a copy of `bytes`.
///
/// The caller owns the returned reference and should autorelease it when answering convenience
/// constructors.
pub fn make(bytes: &[u8]) -> Id {
    let object = new_object(CLASSES.get().unwrap()[0]);
    store(object).set(bytes);
    object
}

/// Creates a new `+1` `NSMutableData` with room for `capacity` bytes before reallocating.
pub fn make_mutable(capacity: usize) -> Id {
    let object = new_object(CLASSES.get().unwrap()[1]);
    store(object).reserve(capacity);
    object
}

/// Creates a new `+1` `NSData` backed directly by `length` bytes at `pointer` without copying.
///
/// When `free` is `Some`, it releases `pointer` on final release; otherwise the caller keeps
/// ownership of the buffer.
pub fn make_over(pointer: *const u8, length: usize, free: Option<fn(*mut u8)>) -> Id {
    let object = new_object(CLASSES.get().unwrap()[0]);
    take_over(object, pointer, length, free);
    object
}

/// Reports whether `object` is an `NSData` or subclass instance.
pub fn is_data(object: Id) -> bool {
    let runtime_state = lock();
    object != 0 && runtime_state.is_subclass(runtime_state.class_of(object), CLASSES.get().unwrap()[0])
}

/// Returns a copy of `object`'s bytes, dispatching through `-length`/`-bytes` for foreign subclasses.
pub fn bytes(object: Id) -> Vec<u8> {
    contents(object).to_vec()
}

/// `object`'s bytes where they are, good while it lives and keeps them unchanged.
///
/// Every method that only reads goes through here: a Swift `Data` handed over as an `NSData`, or a
/// game's own subclass, keeps its bytes elsewhere and offers only `-length` and `-bytes`.
pub(super) fn contents(object: Id) -> &'static [u8] {
    if object == 0 {
        return &[];
    }
    if !keeps_our_storage(object)
        && runtime::send(object, "respondsToSelector:", &[runtime::sel("bytes") as usize]) & 0xFF != 0
    {
        // Not ours (a game's NSData subclass, or a proxy standing in for a
        // data): read through its primitive methods, as Foundation does.
        let length = runtime::send(object, "length", &[]);
        let pointer = runtime::send(object, "bytes", &[]) as *const u8;
        return unsafe { storage::slice(pointer, length) };
    }
    store(object).as_slice()
}

/// Registers `NSData` and `NSMutableData` classes, reference counting, and Objective-C methods.
pub fn register(_registry: &mut Registry) {
    let data_class = define_class("NSData", "NSObject", DATA_INSTANCE_SIZE);
    let mutable_data_class = define_class("NSMutableData", "NSData", DATA_INSTANCE_SIZE);
    CLASSES.set([data_class, mutable_data_class]).ok();
    counted::count_class(data_class);
    counted::count_class(mutable_data_class);
    methods::register_methods(data_class, mutable_data_class);
}

pub(super) fn mutable_class() -> Class {
    CLASSES.get().unwrap()[1]
}

fn slot(object: Id) -> *mut *mut Bytes {
    (object + BYTES_SLOT_OFFSET) as *mut *mut Bytes
}

pub(super) fn store(object: Id) -> &'static mut Bytes {
    unsafe {
        let storage_slot = slot(object);
        if (*storage_slot).is_null() {
            // Dispatch data is an NSData whose bytes live in its own pieces, joined when first read.
            let start = match crate::apple_system::mach::dispatch_data_contents(object) {
                Some((pointer, length)) => Bytes::from_raw(pointer as *mut u8, length, None),
                None => Bytes::EMPTY,
            };
            *storage_slot = Box::into_raw(Box::new(start));
        }
        &mut **storage_slot
    }
}

/// Gives back a data's bytes at its last release or in a game subclass's `-dealloc`.
pub(crate) fn clean_up(object: Id) {
    let owned_bytes = unsafe { std::mem::replace(&mut *slot(object), std::ptr::null_mut()) };
    if !owned_bytes.is_null() {
        drop(unsafe { Box::from_raw(owned_bytes) });
    }
    runtime::object_finished(object);
}

/// Allocates one instance of `class` and starts reference counting when `class` is ours.
pub(super) fn new_object(class: Class) -> Id {
    let object = runtime::alloc_instance(class);
    if CLASSES.get().is_some_and(|classes| classes.contains(&class)) {
        counted::track(object, clean_up);
    }
    object
}

pub(super) fn take_over(object: Id, pointer: *const u8, length: usize, free: Option<fn(*mut u8)>) {
    if !pointer.is_null() {
        *store(object) = Bytes::from_raw(pointer as *mut u8, length, free.map(Free::Function));
    }
}

/// Like `take_over`, with what the game wants done with the bytes at the end.
pub(super) fn take_over_with(object: Id, pointer: *mut u8, length: usize, free: Box<dyn FnOnce(*mut u8)>) {
    if !pointer.is_null() {
        *store(object) = Bytes::from_raw(pointer, length, Some(Free::Own(free)));
    }
}

/// Reports whether `object` keeps its bytes in our storage (its `-length` is our implementation).
fn keeps_our_storage(object: Id) -> bool {
    let selector = runtime::sel("length");
    runtime::imp_for(object, selector) == Some(methods::data_length as runtime::Imp)
}
