//! `NSFileHandle` descriptor-backed file, pipe, and standard stream I/O stand-in.
//!
//! Used by `super::register` at startup. Uses `crate::apple::core_data::{collections, data,
//! string}`, `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: slot/buffer constants, standard-stream singletons, `Handle` state,
//! `register`, handle helpers, and `NSFileHandle` class and instance methods.

use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::sync::OnceLock;

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Instance size (`isa` plus boxed `Handle` pointer) for `NSFileHandle`.
const HANDLE_INSTANCE_SIZE: usize = 16;
/// Byte offset of the `Handle` pointer inside an `NSFileHandle` instance.
const HANDLE_SLOT_OFFSET: usize = 8;
/// Single-read chunk size used by `-availableData` on pipes and sockets.
const PIPE_READ_BUFFER_SIZE: usize = 4096;

/// Singleton handles for standard streams (Apple returns one handle per stream, not fresh dups).
static STANDARD_INPUT: OnceLock<Id> = OnceLock::new();
static STANDARD_OUTPUT: OnceLock<Id> = OnceLock::new();
static STANDARD_ERROR: OnceLock<Id> = OnceLock::new();

/// An open file descriptor (`None` once `-closeFile` has run, matching Apple's `-1` descriptor).
struct Handle {
    file: Option<std::fs::File>,
    /// Whether `-dealloc` closes the descriptor (`+fileHandleFor...` owns it; `-initWithFileDescriptor:` does not).
    close_on_dealloc: bool,
}

/// Registers the `NSFileHandle` class and all its class and instance methods.
pub(super) fn register() {
    let file_handle = define_class("NSFileHandle", "NSObject", HANDLE_INSTANCE_SIZE);
    class_methods(
        file_handle,
        &[
            ("fileHandleForReadingAtPath:", file_handle_for_reading as usize),
            ("fileHandleForWritingAtPath:", file_handle_for_writing as usize),
            ("fileHandleForUpdatingAtPath:", file_handle_for_updating as usize),
            (
                "fileHandleForReadingFromURL:error:",
                file_handle_for_reading_url as usize,
            ),
            ("fileHandleForWritingToURL:error:", file_handle_for_writing_url as usize),
            ("fileHandleForUpdatingURL:error:", file_handle_for_updating_url as usize),
            ("fileHandleWithStandardInput", file_handle_standard_input as usize),
            ("fileHandleWithStandardOutput", file_handle_standard_output as usize),
            ("fileHandleWithStandardError", file_handle_standard_error as usize),
            ("fileHandleWithNullDevice", file_handle_null_device as usize),
        ],
    );
    methods(
        file_handle,
        &[
            ("init", file_handle_init as usize),
            ("initWithFileDescriptor:", file_handle_init_descriptor as usize),
            (
                "initWithFileDescriptor:closeOnDealloc:",
                file_handle_init_descriptor_close as usize,
            ),
            ("dealloc", file_handle_dealloc as usize),
            ("readDataOfLength:", file_handle_read_length as usize),
            ("readDataToEndOfFile", file_handle_read_to_end as usize),
            ("availableData", file_handle_available as usize),
            ("writeData:", file_handle_write as usize),
            ("offsetInFile", file_handle_offset as usize),
            ("seekToFileOffset:", file_handle_seek as usize),
            ("seekToEndOfFile", file_handle_seek_end as usize),
            ("truncateFileAtOffset:", file_handle_truncate as usize),
            ("synchronizeFile", file_handle_synchronize as usize),
            ("fileDescriptor", file_handle_descriptor as usize),
            ("closeFile", file_handle_close as usize),
        ],
    );
}

fn handle(object: Id) -> &'static mut Handle {
    unsafe {
        let slot = (object + HANDLE_SLOT_OFFSET) as *mut *mut Handle;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(Handle {
                file: None,
                close_on_dealloc: false,
            }));
        }
        &mut **slot
    }
}

/// Returns the handle's open file, raising `NSFileHandleOperationException` if already closed.
fn open_file(this: Id) -> Option<&'static mut std::fs::File> {
    let handle = handle(this);
    if handle.file.is_none() {
        collections::raise_named(
            "NSFileHandleOperationException",
            "*** -[NSFileHandle]: the file handle is closed".into(),
        );
    }
    handle.file.as_mut()
}

fn operation_failed(what: &str, error: std::io::Error) {
    collections::raise_named(
        "NSFileHandleOperationException",
        format!("*** -[NSFileHandle {what}]: {error}"),
    );
}

fn open_with_options(path: Id, options: std::fs::OpenOptions) -> Id {
    options.open(string::get(path)).map_or(0, owning_handle)
}

/// A new file handle that closes its file at its end.
fn owning_handle(file: std::fs::File) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSFileHandle"));
    *handle(object) = Handle {
        file: Some(file),
        close_on_dealloc: true,
    };
    object
}

/// Opens the file of a `file:` address, or gives nil and says why in `error`.
fn open_address(address: Id, reads: bool, writes: bool, error: *mut Id) -> Id {
    let path = string::get(runtime::send(address, "path", &[]));
    let opened = match runtime::send(address, "isFileURL", &[]) & 0xFF {
        0 => Err(std::io::ErrorKind::Unsupported.into()),
        _ => std::fs::OpenOptions::new().read(reads).write(writes).open(&path),
    };
    match opened {
        Ok(file) => owning_handle(file),
        Err(problem) => {
            if !error.is_null() {
                unsafe { *error = data::file_error(&problem, &path, writes) };
            }
            0
        }
    }
}

fn standard_handle(descriptor: i32, slot: &'static OnceLock<Id>) -> Id {
    *slot.get_or_init(|| {
        let object = runtime::alloc_instance(runtime::class_named("NSFileHandle"));
        let duplicate = unsafe { libc::dup(descriptor) };
        if duplicate >= 0 {
            handle(object).file = Some(unsafe { std::fs::File::from_raw_fd(duplicate) });
        }
        object
    })
}

fn is_regular_file(descriptor: i32) -> bool {
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    unsafe { libc::fstat(descriptor, &mut stat) == 0 && (stat.st_mode & libc::S_IFMT) == libc::S_IFREG }
}

extern "C" fn file_handle_for_reading(_class: Class, _selector: Sel, path: Id) -> Id {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    open_with_options(path, options)
}

extern "C" fn file_handle_for_writing(_class: Class, _selector: Sel, path: Id) -> Id {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    open_with_options(path, options)
}

extern "C" fn file_handle_for_updating(_class: Class, _selector: Sel, path: Id) -> Id {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true);
    open_with_options(path, options)
}

extern "C" fn file_handle_for_reading_url(_class: Class, _selector: Sel, address: Id, error: *mut Id) -> Id {
    open_address(address, true, false, error)
}

extern "C" fn file_handle_for_writing_url(_class: Class, _selector: Sel, address: Id, error: *mut Id) -> Id {
    open_address(address, false, true, error)
}

extern "C" fn file_handle_for_updating_url(_class: Class, _selector: Sel, address: Id, error: *mut Id) -> Id {
    open_address(address, true, true, error)
}

extern "C" fn file_handle_standard_input(_class: Class, _selector: Sel) -> Id {
    standard_handle(0, &STANDARD_INPUT)
}

extern "C" fn file_handle_standard_output(_class: Class, _selector: Sel) -> Id {
    standard_handle(1, &STANDARD_OUTPUT)
}

extern "C" fn file_handle_standard_error(_class: Class, _selector: Sel) -> Id {
    standard_handle(2, &STANDARD_ERROR)
}

extern "C" fn file_handle_null_device(_class: Class, _selector: Sel) -> Id {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true);
    open_with_options(string::make("/dev/null"), options)
}

extern "C" fn file_handle_init(this: Id, _selector: Sel) -> Id {
    handle(this);
    this
}

extern "C" fn file_handle_init_descriptor(this: Id, _selector: Sel, descriptor: i32) -> Id {
    file_handle_init_descriptor_close(this, 0, descriptor, 0)
}

/// Initializes a file handle around an existing descriptor, closing on `-dealloc` if requested.
extern "C" fn file_handle_init_descriptor_close(this: Id, _selector: Sel, descriptor: i32, close: u8) -> Id {
    let state = handle(this);
    if descriptor >= 0 {
        state.file = Some(unsafe { std::fs::File::from_raw_fd(descriptor) });
    }
    state.close_on_dealloc = close != 0;
    this
}

/// Closes a handle's descriptor during `-dealloc` when the handle owns it.
extern "C" fn file_handle_dealloc(this: Id, _selector: Sel) {
    let state = handle(this);
    if state.close_on_dealloc {
        state.file = None;
    }
}

extern "C" fn file_handle_read_length(this: Id, _selector: Sel, length: usize) -> Id {
    let Some(file) = open_file(this) else { return 0 };
    let mut bytes = Vec::new();
    match file.take(length as u64).read_to_end(&mut bytes) {
        Ok(_) => counted::autorelease(data::make(&bytes)),
        Err(error) => {
            operation_failed("readDataOfLength:", error);
            0
        }
    }
}

extern "C" fn file_handle_read_to_end(this: Id, _selector: Sel) -> Id {
    let Some(file) = open_file(this) else { return 0 };
    let mut bytes = Vec::new();
    match file.read_to_end(&mut bytes) {
        Ok(_) => counted::autorelease(data::make(&bytes)),
        Err(error) => {
            operation_failed("readDataToEndOfFile", error);
            0
        }
    }
}

/// Reads the rest of a regular file, or one available chunk from a pipe or socket.
extern "C" fn file_handle_available(this: Id, _selector: Sel) -> Id {
    let Some(file) = open_file(this) else { return 0 };
    let mut bytes = Vec::new();
    if is_regular_file(file.as_raw_fd()) {
        if let Err(error) = file.read_to_end(&mut bytes) {
            operation_failed("availableData", error);
            return 0;
        }
    } else {
        let mut buffer = [0u8; PIPE_READ_BUFFER_SIZE];
        match file.read(&mut buffer) {
            Ok(read_count) => bytes.extend_from_slice(&buffer[..read_count]),
            Err(error) => {
                operation_failed("availableData", error);
                return 0;
            }
        }
    }
    counted::autorelease(data::make(&bytes))
}

extern "C" fn file_handle_write(this: Id, _selector: Sel, payload: Id) -> Id {
    let Some(file) = open_file(this) else { return 0 };
    if payload == 0 {
        return 0;
    }
    if let Err(error) = file.write_all(&data::bytes(payload)) {
        operation_failed("writeData:", error);
    }
    this
}

extern "C" fn file_handle_offset(this: Id, _selector: Sel) -> u64 {
    let Some(file) = open_file(this) else { return 0 };
    match file.stream_position() {
        Ok(position) => position,
        Err(error) => {
            operation_failed("offsetInFile", error);
            0
        }
    }
}

extern "C" fn file_handle_seek(this: Id, _selector: Sel, offset: u64) {
    let Some(file) = open_file(this) else { return };
    if let Err(error) = file.seek(SeekFrom::Start(offset)) {
        operation_failed("seekToFileOffset:", error);
    }
}

extern "C" fn file_handle_seek_end(this: Id, _selector: Sel) -> u64 {
    let Some(file) = open_file(this) else { return 0 };
    match file.seek(SeekFrom::End(0)) {
        Ok(position) => position,
        Err(error) => {
            operation_failed("seekToEndOfFile", error);
            0
        }
    }
}

/// Truncates the file at `offset` and moves the file offset there, matching Apple's behavior.
extern "C" fn file_handle_truncate(this: Id, _selector: Sel, offset: u64) {
    let Some(file) = open_file(this) else { return };
    if let Err(error) = file.set_len(offset) {
        operation_failed("truncateFileAtOffset:", error);
    } else if let Err(error) = file.seek(SeekFrom::Start(offset)) {
        operation_failed("truncateFileAtOffset:", error);
    }
}

extern "C" fn file_handle_synchronize(this: Id, _selector: Sel) {
    let Some(file) = open_file(this) else { return };
    if let Err(error) = file.sync_all() {
        operation_failed("synchronizeFile", error);
    }
}

extern "C" fn file_handle_descriptor(this: Id, _selector: Sel) -> isize {
    handle(this).file.as_ref().map_or(-1, |file| file.as_raw_fd() as isize)
}

extern "C" fn file_handle_close(this: Id, _selector: Sel) {
    // Dropping the Rust `File` closes the underlying descriptor.
    handle(this).file = None;
}
