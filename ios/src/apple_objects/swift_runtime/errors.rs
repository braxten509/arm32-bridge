//! Swift 5 error boxing, NSError bridging, and runtime fatal-error reporting entry points.
//!
//! Used by `super::register` to implement `swift_allocError`, `swift_deallocError`,
//! `swift_errorRetain`/`Release`, `swift_getErrorValue`, `swift_bridgeErrorProtocolToNSError`,
//! and Swift standard library fatal/unimplemented/deleted-method error reporters.
//!
//! Uses `super` ABI layouts, `super::{heap_object, metadata}`, `crate::apple::core_data::string`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::{report, symbols}`.
//!
//! Main parts, in order: error object structs and constants, registration, Swift error lifecycle
//! and NSError bridging entry points, fatal-error reporting entry points, and private helpers.

use std::ffi::CStr;
use std::sync::OnceLock;

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime;
use crate::loader::report;
use crate::loader::symbols::{leak, Registry};

use super::heap_object::{alloc_object, dealloc_object, release_single, retain_single};
use super::{
    align_up, is_native_swift_object, is_tagged_value, value_witness_table, BoxPair, HeapMetadata, HeapObject,
    Metadata, ValueWitnessTable, HEAP_OBJECT_HEADER_SIZE, METADATA_KIND_ERROR_OBJECT, MINIMUM_ALIGNMENT_MASK,
    VWT_ALIGNMENT_MASK,
};

/// Swift error object header preceding the aligned error value payload.
#[repr(C)]
struct SwiftErrorHeader {
    heap_object: HeapObject,
    error_type: *const Metadata,
    witness_table: *const usize,
    payload_offset: usize,
    total_size: usize,
    align_mask: usize,
}

/// Full heap metadata for native Swift error boxes (`kind = METADATA_KIND_ERROR_OBJECT`).
#[repr(C)]
struct ErrorHeapMetadata {
    destroy: extern "C" fn(*mut HeapObject),
    value_witness: *const ValueWitnessTable,
    kind: usize,
}

/// Output triple filled by `swift_getErrorValue`.
#[repr(C)]
struct OpenedErrorTriple {
    value: *mut u8,
    error_type: *const Metadata,
    witness_table: *const usize,
}

static ERROR_HEAP_METADATA: OnceLock<usize> = OnceLock::new();

/// Registers all Swift error boxing, bridging, and fatal-error reporting entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_allocError", alloc_error as usize);
    registry.function("swift_deallocError", dealloc_error as usize);
    registry.function("swift_errorRetain", error_retain as usize);
    registry.function("swift_errorRelease", error_release as usize);
    registry.function("swift_willThrow", will_throw as usize);
    registry.function("swift_unexpectedError", unexpected_error as usize);
    registry.function("swift_errorInMain", error_in_main as usize);
    registry.function("swift_getErrorValue", get_error_value as usize);
    registry.function("swift_bridgeErrorProtocolToNSError", bridge_error_to_nserror as usize);

    registry.function("swift_deletedMethodError", deleted_method_error as usize);
    registry.function("swift_deletedAsyncMethodError", deleted_async_method_error as usize);
    registry.function("swift_reportError", report_error as usize);
    registry.function(
        "swift_stdlib_reportUnimplementedInitializerInFile",
        stdlib_report_unimplemented_initializer_in_file as usize,
    );
    registry.function(
        "swift_stdlib_reportFatalErrorInFile",
        stdlib_report_fatal_error_in_file as usize,
    );
    registry.function("swift_stdlib_reportFatalError", stdlib_report_fatal_error as usize);
}

/// Allocates a boxed Swift error object and returns `(error_object in x0, value_buffer in x1)`.
extern "C" fn alloc_error(
    type_metadata: *const Metadata,
    witness_table: *const usize,
    initial_value: *mut u8,
    is_take: bool,
) -> BoxPair {
    let witness = unsafe { value_witness_table(type_metadata) };
    let (value_size, value_align) = if witness.is_null() {
        (0usize, MINIMUM_ALIGNMENT_MASK)
    } else {
        unsafe { ((*witness).size, ((*witness).flags & VWT_ALIGNMENT_MASK) as usize) }
    };
    let header_size = std::mem::size_of::<SwiftErrorHeader>();
    let payload_offset = align_up(header_size, value_align);
    let total_size = payload_offset.saturating_add(value_size);
    let align_mask = value_align.max(MINIMUM_ALIGNMENT_MASK);
    let object = alloc_object(error_heap_metadata(), total_size, align_mask);
    if object.is_null() {
        return BoxPair {
            object: std::ptr::null_mut(),
            buffer: std::ptr::null_mut(),
        };
    }
    let header = object as *mut SwiftErrorHeader;
    unsafe {
        (*header).error_type = type_metadata;
        (*header).witness_table = witness_table;
        (*header).payload_offset = payload_offset;
        (*header).total_size = total_size;
        (*header).align_mask = align_mask;
    }
    let payload = unsafe { (object as *mut u8).add(payload_offset) };
    if !initial_value.is_null() && !witness.is_null() {
        if is_take {
            unsafe { ((*witness).initialize_with_take)(payload, initial_value, type_metadata) };
        } else {
            unsafe { ((*witness).initialize_with_copy)(payload, initial_value, type_metadata) };
        }
    }
    BoxPair {
        object,
        buffer: payload,
    }
}

/// Deallocates an uninitialized Swift error box without destroying its payload.
extern "C" fn dealloc_error(error_object: *mut HeapObject, _type_metadata: *const Metadata) {
    if !error_object.is_null() {
        dealloc_object(error_object, 0, 0);
    }
}

/// Retains a Swift error or bridged `NSError` object.
pub(super) extern "C" fn error_retain(error_object: usize) -> usize {
    if error_object == 0 || is_tagged_value(error_object) {
        return error_object;
    }
    if is_native_swift_object(error_object) {
        retain_single(error_object as *mut HeapObject);
    } else {
        counted::retain(error_object);
    }
    error_object
}

/// Releases a Swift error or bridged `NSError` object.
pub(super) extern "C" fn error_release(error_object: usize) {
    if error_object == 0 || is_tagged_value(error_object) {
        return;
    }
    if is_native_swift_object(error_object) {
        release_single(error_object as *mut HeapObject);
    } else {
        counted::release(error_object);
    }
}

/// Debugger breakpoint hook called right before throwing a Swift error; preserves all callee-saved registers.
extern "C" fn will_throw() {}

/// Traps when a `try!` expression throws an unexpected Swift error.
extern "C" fn unexpected_error(
    error_object: usize,
    filename: *const u8,
    filename_length: usize,
    _is_ascii: bool,
    line: usize,
) -> ! {
    let location = format_source_location(filename, filename_length, line);
    crate::log!(
        "STOP: unexpected Swift error at {location}: {}",
        describe_error(error_object)
    );
    report::finish(1);
}

/// Traps when an uncaught Swift error escapes top-level `main`.
extern "C" fn error_in_main(error_object: usize) -> ! {
    crate::log!("STOP: uncaught Swift error in main: {}", describe_error(error_object));
    report::finish(1);
}

/// Extracts `(value_pointer, error_type, witness_table)` from a boxed Swift error or bridged `NSError`.
extern "C" fn get_error_value(error_object: usize, scratch: *mut usize, output: *mut OpenedErrorTriple) {
    if output.is_null() {
        return;
    }
    if is_swift_error_box(error_object) {
        let header = unsafe { &*(error_object as *const SwiftErrorHeader) };
        let payload = unsafe { (error_object as *mut u8).add(header.payload_offset) };
        unsafe {
            *output = OpenedErrorTriple {
                value: payload,
                error_type: header.error_type,
                witness_table: header.witness_table,
            };
        }
        return;
    }
    if !scratch.is_null() {
        unsafe { *scratch = error_object };
    }
    let dynamic_type = super::metadata::get_object_type(error_object);
    unsafe {
        *output = OpenedErrorTriple {
            value: scratch as *mut u8,
            error_type: dynamic_type,
            witness_table: std::ptr::null(),
        };
    }
}

/// Bridges a Swift `Error` box to a Foundation `NSError` instance (consuming one reference).
extern "C" fn bridge_error_to_nserror(error_object: usize) -> usize {
    if error_object == 0 {
        return 0;
    }
    if !is_swift_error_box(error_object) {
        return error_object;
    }
    let header = unsafe { &*(error_object as *const SwiftErrorHeader) };
    let domain_name = super::metadata::describe_type_name(header.error_type);
    error_release(error_object);
    let nserror_class = runtime::class_named("NSError");
    if nserror_class == 0 {
        return 0;
    }
    let domain = counted::autorelease(string::make(&domain_name));
    let error = runtime::send(nserror_class, "errorWithDomain:code:userInfo:", &[domain, 1, 0]);
    // The caller owns the result, as it owned the Swift error it gave up.
    counted::retain(error)
}

/// Traps when a Swift program invokes a removed class method vtable slot.
extern "C" fn deleted_method_error() -> ! {
    crate::log!("STOP: swift_deletedMethodError");
    report::finish(1);
}

/// Traps when a Swift program invokes a removed async class method vtable slot.
extern "C" fn deleted_async_method_error() -> ! {
    crate::log!("STOP: swift_deletedAsyncMethodError");
    report::finish(1);
}

/// Logs a Swift runtime error message and terminates the process.
extern "C" fn report_error(_flags: u32, message: *const libc::c_char) -> ! {
    let text = if message.is_null() {
        "Swift runtime error".to_string()
    } else {
        unsafe { CStr::from_ptr(message) }.to_string_lossy().into_owned()
    };
    crate::log!("STOP: {text}");
    report::finish(1);
}

/// Reports an unimplemented Swift initializer with source location and terminates.
extern "C" fn stdlib_report_unimplemented_initializer_in_file(
    class_name: *const u8,
    class_name_length: i32,
    init_name: *const u8,
    init_name_length: i32,
    file: *const u8,
    file_length: i32,
    line: u32,
    _flags: u32,
) -> ! {
    let class_text = slice_to_text(class_name, class_name_length.max(0) as usize);
    let init_text = slice_to_text(init_name, init_name_length.max(0) as usize);
    let file_text = slice_to_text(file, file_length.max(0) as usize);
    crate::log!("STOP: {file_text}:{line}: Swift unimplemented initializer {class_text}.{init_text}");
    report::finish(1);
}

/// Reports a Swift standard-library fatal error with file and line info and terminates.
extern "C" fn stdlib_report_fatal_error_in_file(
    prefix: *const u8,
    prefix_length: i32,
    message: *const u8,
    message_length: i32,
    file: *const u8,
    file_length: i32,
    line: u32,
    _flags: u32,
) -> ! {
    let prefix_text = slice_to_text(prefix, prefix_length.max(0) as usize);
    let message_text = slice_to_text(message, message_length.max(0) as usize);
    let file_text = slice_to_text(file, file_length.max(0) as usize);
    crate::log!("STOP: {file_text}:{line}: {prefix_text}: {message_text}");
    report::finish(1);
}

/// Reports a Swift standard-library fatal error without file info and terminates.
extern "C" fn stdlib_report_fatal_error(
    prefix: *const u8,
    prefix_length: i32,
    message: *const u8,
    message_length: i32,
    _flags: u32,
) -> ! {
    let prefix_text = slice_to_text(prefix, prefix_length.max(0) as usize);
    let message_text = slice_to_text(message, message_length.max(0) as usize);
    crate::log!("STOP: {prefix_text}: {message_text}");
    report::finish(1);
}

// ----- Private helpers -----

fn error_heap_metadata() -> *const HeapMetadata {
    let address = *ERROR_HEAP_METADATA.get_or_init(|| {
        let full = leak(ErrorHeapMetadata {
            destroy: destroy_error_object,
            value_witness: std::ptr::null(),
            kind: METADATA_KIND_ERROR_OBJECT,
        });
        full + HEAP_OBJECT_HEADER_SIZE
    });
    address as *const HeapMetadata
}

extern "C" fn destroy_error_object(object: *mut HeapObject) {
    if object.is_null() {
        return;
    }
    let header = unsafe { &*(object as *const SwiftErrorHeader) };
    let witness = unsafe { value_witness_table(header.error_type) };
    if !witness.is_null() {
        let payload = unsafe { (object as *mut u8).add(header.payload_offset) };
        unsafe { ((*witness).destroy)(payload, header.error_type) };
    }
    dealloc_object(object, header.total_size, header.align_mask);
}

fn is_swift_error_box(error_object: usize) -> bool {
    if !is_native_swift_object(error_object) {
        return false;
    }
    let metadata = unsafe { (*(error_object as *const HeapObject)).metadata };
    !metadata.is_null() && unsafe { (*metadata).kind } == METADATA_KIND_ERROR_OBJECT
}

fn describe_error(error_object: usize) -> String {
    if error_object == 0 {
        return "nil".to_string();
    }
    if is_swift_error_box(error_object) {
        let header = unsafe { &*(error_object as *const SwiftErrorHeader) };
        return super::metadata::describe_type_name(header.error_type);
    }
    string::describe(error_object)
}

fn slice_to_text(pointer: *const u8, length: usize) -> String {
    if pointer.is_null() || length == 0 {
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    String::from_utf8_lossy(bytes).into_owned()
}

fn format_source_location(filename: *const u8, length: usize, line: usize) -> String {
    let file = slice_to_text(filename, length);
    if file.is_empty() {
        format!("line {line}")
    } else {
        format!("{file}:{line}")
    }
}
