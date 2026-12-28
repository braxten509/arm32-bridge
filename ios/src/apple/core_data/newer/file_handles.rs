//! `NSFileHandle`'s newer methods, which give an error back instead of raising an exception.
//!
//! Used by `super::register`. Uses `core_data::exception` to catch what the older methods raise,
//! `services::extras`, `shared::{object, counted, properties}`, `apple_system::mach` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, trying an older method, the newer ones, reading in the
//! background, and the blocks a game wants called whenever a file can be read or written.

use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::{exception, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

/// `NSFileReadUnknownError` and `NSFileWriteUnknownError`.
const READ_FAILED: isize = 256;
const WRITE_FAILED: isize = 512;

pub(super) fn register() {
    methods(
        runtime::class_named("NSFileHandle"),
        &[
            ("readDataToEndOfFileAndReturnError:", read_to_end as usize),
            ("readDataUpToLength:error:", read_length as usize),
            ("writeData:error:", write as usize),
            ("getOffset:error:", get_offset as usize),
            ("seekToEndReturningOffset:error:", seek_to_end as usize),
            ("seekToOffset:error:", seek as usize),
            ("truncateAtOffset:error:", truncate as usize),
            ("synchronizeAndReturnError:", synchronize as usize),
            ("closeAndReturnError:", close as usize),
            ("readabilityHandler", readable_handler as usize),
            ("setReadabilityHandler:", set_readable_handler as usize),
            ("writeabilityHandler", writable_handler as usize),
            ("setWriteabilityHandler:", set_writable_handler as usize),
            ("readInBackgroundAndNotify", read_and_notify as usize),
            ("readInBackgroundAndNotifyForModes:", read_and_notify_for as usize),
            ("waitForDataInBackgroundAndNotify", wait_and_notify as usize),
            (
                "waitForDataInBackgroundAndNotifyForModes:",
                wait_and_notify_for as usize,
            ),
        ],
    );
}

/// Does what the older method does; what that raises becomes an error.
fn tried(this: Id, message: &str, arguments: &[usize], code: isize, error: *mut Id) -> Option<usize> {
    let (answer, raised) = exception::catching(|| runtime::send(this, message, arguments));
    if raised.is_none() {
        return Some(answer);
    }
    if !error.is_null() {
        let text = "The file couldn't be used.";
        let problem = counted::autorelease(extras::error("NSCocoaErrorDomain", code, text));
        unsafe { *error = problem };
    }
    None
}

extern "C" fn read_to_end(this: Id, _: Sel, error: *mut Id) -> Id {
    tried(this, "readDataToEndOfFile", &[], READ_FAILED, error).unwrap_or(0)
}

/// Nothing left to read is no error: the data is nil.
extern "C" fn read_length(this: Id, _: Sel, length: usize, error: *mut Id) -> Id {
    let data = tried(this, "readDataOfLength:", &[length], READ_FAILED, error).unwrap_or(0);
    if data != 0 && length > 0 && runtime::send(data, "length", &[]) == 0 {
        return 0;
    }
    data
}

extern "C" fn write(this: Id, _: Sel, data: Id, error: *mut Id) -> bool {
    tried(this, "writeData:", &[data], WRITE_FAILED, error).is_some()
}

fn put(place: *mut u64, value: usize) {
    if !place.is_null() {
        unsafe { *place = value as u64 };
    }
}

extern "C" fn get_offset(this: Id, _: Sel, offset: *mut u64, error: *mut Id) -> bool {
    tried(this, "offsetInFile", &[], READ_FAILED, error)
        .map(|answer| put(offset, answer))
        .is_some()
}

extern "C" fn seek_to_end(this: Id, _: Sel, offset: *mut u64, error: *mut Id) -> bool {
    tried(this, "seekToEndOfFile", &[], READ_FAILED, error)
        .map(|answer| put(offset, answer))
        .is_some()
}

extern "C" fn seek(this: Id, _: Sel, offset: usize, error: *mut Id) -> bool {
    tried(this, "seekToFileOffset:", &[offset], READ_FAILED, error).is_some()
}

extern "C" fn truncate(this: Id, _: Sel, offset: usize, error: *mut Id) -> bool {
    tried(this, "truncateFileAtOffset:", &[offset], WRITE_FAILED, error).is_some()
}

extern "C" fn synchronize(this: Id, _: Sel, error: *mut Id) -> bool {
    tried(this, "synchronizeFile", &[], WRITE_FAILED, error).is_some()
}

extern "C" fn close(this: Id, _: Sel, error: *mut Id) -> bool {
    tried(this, "closeFile", &[], WRITE_FAILED, error).is_some()
}

// ----- Reading in the background -----

/// Waits for data on a thread of its own, then tells the notification center on the main thread.
fn tell_later(this: Id, reads: bool) {
    counted::retain(this);
    std::thread::spawn(move || {
        let descriptor = runtime::send(this, "fileDescriptor", &[]) as i32;
        let mut wanted = libc::pollfd {
            fd: descriptor,
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut wanted, 1, -1) };
        later(move || {
            let (name, details) = if reads {
                let data = tried(this, "availableData", &[], READ_FAILED, std::ptr::null_mut()).unwrap_or(0);
                let key = counted::autorelease(string::make("NSFileHandleNotificationDataItem"));
                let details = match data {
                    0 => 0,
                    data => runtime::send(
                        runtime::class_named("NSDictionary"),
                        "dictionaryWithObject:forKey:",
                        &[data, key],
                    ),
                };
                ("NSFileHandleReadCompletionNotification", details)
            } else {
                ("NSFileHandleDataAvailableNotification", 0)
            };
            let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
            let name = counted::autorelease(string::make(name));
            runtime::send(center, "postNotificationName:object:userInfo:", &[name, this, details]);
            counted::release(this);
        });
    });
}

extern "C" fn read_and_notify(this: Id, _: Sel) {
    tell_later(this, true);
}

extern "C" fn read_and_notify_for(this: Id, _: Sel, _modes: Id) {
    tell_later(this, true);
}

extern "C" fn wait_and_notify(this: Id, _: Sel) {
    tell_later(this, false);
}

extern "C" fn wait_and_notify_for(this: Id, _: Sel, _modes: Id) {
    tell_later(this, false);
}

// ----- Blocks called whenever the file can be read or written -----

const READABLE: &str = "readabilityHandler";
const WRITABLE: &str = "writeabilityHandler";

/// Keeps a copy of the block and calls it on a thread of its own for as long as it stays set.
fn set_handler(this: Id, key: &'static str, events: i16, handler: usize) {
    let copy = if handler == 0 {
        0
    } else {
        mach::block_copy(handler as *mut _) as Id
    };
    property_set_object(this, key, copy);
    counted::release_extra_copy(copy);
    if copy == 0 {
        return;
    }
    counted::retain(this);
    counted::retain(copy);
    std::thread::spawn(move || {
        while property_get(this, key) == Some(copy as u64) && wait_for(this, events) {
            if property_get(this, key) == Some(copy as u64) {
                let pool = counted::pool_mark();
                // SAFETY: our own copy of the game's block, which takes the file handle.
                let invoke: extern "C" fn(Id, Id) =
                    unsafe { std::mem::transmute((*(copy as *const mach::BlockHeader)).invoke) };
                invoke(copy, this);
                counted::pool_drain(pool);
            }
        }
        counted::release(copy);
        counted::release(this);
    });
}

/// Waits until the file can be read or written, or came to its end; `false` once it is closed.
fn wait_for(this: Id, events: i16) -> bool {
    let descriptor = runtime::send(this, "fileDescriptor", &[]) as i32;
    let mut wanted = libc::pollfd {
        fd: descriptor,
        events,
        revents: 0,
    };
    // SAFETY: one entry of ours.
    descriptor >= 0 && unsafe { libc::poll(&mut wanted, 1, -1) } > 0 && wanted.revents & libc::POLLNVAL == 0
}

extern "C" fn readable_handler(this: Id, _: Sel) -> Id {
    property_get(this, READABLE).unwrap_or(0) as Id
}

extern "C" fn set_readable_handler(this: Id, _: Sel, handler: usize) {
    set_handler(this, READABLE, libc::POLLIN, handler);
}

extern "C" fn writable_handler(this: Id, _: Sel) -> Id {
    property_get(this, WRITABLE).unwrap_or(0) as Id
}

extern "C" fn set_writable_handler(this: Id, _: Sel, handler: usize) {
    set_handler(this, WRITABLE, libc::POLLOUT, handler);
}
