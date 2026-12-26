//! What `NSInputStream` and `NSOutputStream` answer, for `CFReadStream`s and `CFWriteStream`s.
//!
//! Used by `super::{cfnetwork, socket_stream}`: on an iPhone the two kinds of streams are the same
//! objects, and older libraries (such as ASIHTTPRequest) use both sets of calls on one stream. Uses
//! `crate::apple::core_data::core_foundation::stream_clients`, `crate::apple::shared`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` (reading), `register_writer`, the delegate, and the methods.

use super::{cfnetwork, socket_stream};
use crate::apple::core_data::core_foundation::stream_clients;
use crate::apple::core_data::core_foundation::CFStreamClientContext;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const EVERY_EVENT: usize = 0x1F;

/// Adds the methods of `NSInputStream` to `CFReadStream`.
pub(super) fn register(class: Class) {
    add_shared(class);
    methods(
        class,
        &[
            ("open", reader_open as usize),
            ("close", reader_close as usize),
            ("read:maxLength:", reader_read as usize),
            ("getBuffer:length:", reader_buffer as usize),
            ("hasBytesAvailable", reader_has_bytes as usize),
            ("streamStatus", reader_status as usize),
            ("propertyForKey:", reader_property as usize),
            ("setProperty:forKey:", reader_set_property as usize),
        ],
    );
}

/// Adds the methods of `NSOutputStream` to `CFWriteStream`.
pub(super) fn register_writer(class: Class) {
    add_shared(class);
    methods(
        class,
        &[
            ("open", writer_open as usize),
            ("close", writer_close as usize),
            ("write:maxLength:", writer_write as usize),
            ("hasSpaceAvailable", writer_has_space as usize),
            ("streamStatus", writer_status as usize),
            ("propertyForKey:", writer_property as usize),
            ("setProperty:forKey:", writer_set_property as usize),
        ],
    );
}

fn add_shared(class: Class) {
    methods(
        class,
        &[
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("scheduleInRunLoop:forMode:", schedule as usize),
            ("removeFromRunLoop:forMode:", unschedule as usize),
            ("streamError", error as usize),
        ],
    );
}

// ----- The delegate and the run loop -----

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
    let context = CFStreamClientContext {
        info: delegate,
        ..CFStreamClientContext::default()
    };
    let callback = (delegate != 0).then_some(tell_delegate as stream_clients::Callback);
    unsafe { stream_clients::set_client(this, EVERY_EVENT, callback, &context) };
}

extern "C" fn tell_delegate(stream: Id, event: usize, delegate: usize) {
    if runtime::responds(delegate, "stream:handleEvent:") {
        runtime::send(delegate, "stream:handleEvent:", &[stream, event]);
    }
}

extern "C" fn schedule(this: Id, _: Sel, target: Id, mode: Id) {
    stream_clients::schedule(this, target, mode);
}

extern "C" fn unschedule(this: Id, _: Sel, target: Id, mode: Id) {
    stream_clients::unschedule(this, target, mode);
}

extern "C" fn error(this: Id, _: Sel) -> Id {
    match stream_clients::error_of(this) {
        0 => 0,
        error => counted::autorelease(error),
    }
}

// ----- Reading -----

extern "C" fn reader_open(this: Id, _: Sel) {
    cfnetwork::cf_read_stream_open(this);
}

extern "C" fn reader_close(this: Id, _: Sel) {
    cfnetwork::cf_read_stream_close(this);
}

extern "C" fn reader_read(this: Id, _: Sel, buffer: *mut u8, length: usize) -> isize {
    cfnetwork::cf_read_stream_read(this, buffer, length as isize)
}

extern "C" fn reader_buffer(_this: Id, _: Sel, _buffer: *mut *mut u8, _length: *mut usize) -> bool {
    false
}

extern "C" fn reader_has_bytes(this: Id, _: Sel) -> bool {
    cfnetwork::cf_read_stream_has_bytes(this)
}

extern "C" fn reader_status(this: Id, _: Sel) -> isize {
    cfnetwork::cf_read_stream_status(this)
}

extern "C" fn reader_property(this: Id, _: Sel, key: Id) -> Id {
    given_back(cfnetwork::cf_read_stream_copy_property(this, key))
}

extern "C" fn reader_set_property(this: Id, _: Sel, value: Id, key: Id) -> bool {
    cfnetwork::cf_read_stream_set_property(this, key, value)
}

fn given_back(object: Id) -> Id {
    if object == 0 {
        0
    } else {
        counted::autorelease(object)
    }
}

// ----- Writing -----

extern "C" fn writer_open(this: Id, _: Sel) {
    socket_stream::cf_write_stream_open(this);
}

extern "C" fn writer_close(this: Id, _: Sel) {
    socket_stream::cf_write_stream_close(this);
}

extern "C" fn writer_write(this: Id, _: Sel, buffer: *const u8, length: usize) -> isize {
    socket_stream::cf_write_stream_write(this, buffer, length as isize)
}

extern "C" fn writer_has_space(this: Id, _: Sel) -> bool {
    socket_stream::cf_write_stream_can_accept(this)
}

extern "C" fn writer_status(this: Id, _: Sel) -> isize {
    socket_stream::cf_write_stream_status(this)
}

extern "C" fn writer_property(this: Id, _: Sel, key: Id) -> Id {
    given_back(socket_stream::cf_write_stream_copy_property(this, key))
}

extern "C" fn writer_set_property(this: Id, _: Sel, value: Id, key: Id) -> bool {
    socket_stream::cf_write_stream_set_property(this, key, value)
}
