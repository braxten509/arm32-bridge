//! Core Network framework object helpers, `nw_error_t`, dispatch-data bridging, and DNS error text.
//!
//! Used by `super::register` and every sibling module in `services::network` to allocate
//! reference-counted `OS_nw_*` objects, dispatch Rust closures onto Apple dispatch queues without
//! leaking, bridge `NSData` and `dispatch_data_t`, and build/inspect `nw_error_t` instances.
//!
//! Uses `crate::apple::core_data::data`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: error and block constants, shared object/error state, `register`,
//! internal helpers (`define_network_class`, `dispatch_closure`, `create_error`,
//! `dispatch_data_from_bytes`, `bytes_from_dispatch_data`), and exported C entry points.

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{data, string};
use crate::apple::services::extras;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{self, BlockHeader, BLOCK_HAS_COPY_DISPOSE, MALLOC_BLOCK_CLASS};
pub use crate::loader::symbols::{self, leak, Registry};

/// Minimal Objective-C instance size (8-byte `isa` pointer only) for Network framework classes.
pub(super) const NETWORK_OBJECT_SIZE: usize = 8;

/// `nw_error_domain_t` values matching `<Network/error.h>`.
pub(super) const ERROR_DOMAIN_INVALID: i32 = 0;
pub const ERROR_DOMAIN_POSIX: i32 = 1;
pub const ERROR_DOMAIN_DNS: i32 = 2;
pub const ERROR_DOMAIN_TLS: i32 = 3;

/// Heap block flag bits matching `apple_system::mach::blocks`.
const BLOCK_NEEDS_FREE: i32 = 1 << 24;
const BLOCK_INITIAL_REFCOUNT: i32 = 2;

/// `DNSServiceErrorType` code-to-name table matching Apple's `dns_sd.h`.
const DNS_SERVICE_ERROR_NAMES: &[(i32, &CStr)] = &[
    (0, c"NoError"),
    (-65537, c"Unknown"),
    (-65538, c"NoSuchName"),
    (-65539, c"NoMemory"),
    (-65540, c"BadParam"),
    (-65541, c"BadReference"),
    (-65542, c"BadState"),
    (-65543, c"BadFlags"),
    (-65544, c"Unsupported"),
    (-65545, c"NotInitialized"),
    (-65547, c"AlreadyRegistered"),
    (-65548, c"NameConflict"),
    (-65549, c"Invalid"),
    (-65550, c"Firewall"),
    (-65551, c"Incompatible"),
    (-65552, c"BadInterfaceIndex"),
    (-65553, c"Refused"),
    (-65554, c"NoSuchRecord"),
    (-65555, c"NoAuth"),
    (-65556, c"NoSuchKey"),
    (-65557, c"NATTraversal"),
    (-65558, c"DoubleNAT"),
    (-65559, c"BadTime"),
    (-65560, c"BadSig"),
    (-65561, c"BadKey"),
    (-65562, c"Transient"),
    (-65563, c"ServiceNotRunning"),
    (-65564, c"NATPortMappingUnsupported"),
    (-65565, c"NATPortMappingDisabled"),
    (-65566, c"NoRouter"),
    (-65567, c"PollingMode"),
    (-65568, c"Timeout"),
    (-65569, c"DefunctConnection"),
    (-65570, c"PolicyDenied"),
    (-65571, c"NotPermitted"),
];

#[derive(Clone, Copy)]
struct ErrorState {
    domain: i32,
    code: i32,
}

struct RetainedQueue(usize);

impl Drop for RetainedQueue {
    fn drop(&mut self) {
        if self.0 != 0 {
            counted::release(self.0);
        }
    }
}

#[repr(C)]
struct ClosureDescriptor {
    reserved: usize,
    size: usize,
    copy: extern "C" fn(*mut BlockHeader, *mut BlockHeader),
    dispose: extern "C" fn(*mut BlockHeader),
}

#[repr(C)]
struct ClosureBlock {
    header: BlockHeader,
    closure: *mut Option<Box<dyn FnOnce(usize) + Send>>,
}

static ERROR_CLASS: OnceLock<Class> = OnceLock::new();

fn errors() -> &'static Mutex<HashMap<Id, ErrorState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ErrorState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `nw_retain`, `nw_release`, `nw_error_*`, `NWCreate*Data*`, and `nwlog_*`.
pub fn register(registry: &mut Registry) {
    let error_class = define_network_class("OS_nw_error");
    ERROR_CLASS.set(error_class).ok();

    registry.data("kNWErrorDomainPOSIX", leak(string::make("NSPOSIXErrorDomain")));
    registry.data("kNWErrorDomainDNS", leak(string::make("kNWErrorDomainDNS")));
    registry.data("kNWErrorDomainTLS", leak(string::make("NSOSStatusErrorDomain")));

    registry.function("nw_retain", nw_retain as usize);
    registry.function("nw_release", nw_release as usize);
    registry.function("nw_error_get_error_domain", error_get_domain as usize);
    registry.function("nw_error_get_error_code", error_get_code as usize);
    registry.function("nw_error_copy_cf_error", error_copy_cf_error as usize);
    registry.function(
        "NWCreateDispatchDataFromNSData",
        create_dispatch_data_from_ns_data as usize,
    );
    registry.function(
        "NWCreateNSDataFromDispatchData",
        create_ns_data_from_dispatch_data as usize,
    );
    registry.function(
        "nwlog_get_string_for_dns_service_error",
        log_string_for_dns_service_error as usize,
    );
}

/// Defines a reference-counted `NSObject` subclass for one Network framework object family.
pub fn define_network_class(name: &str) -> Class {
    let class = object::define_class(name, "NSObject", NETWORK_OBJECT_SIZE);
    type_ids::bind_counted_class(class);
    class
}

/// Creates a `+1` retained `nw_error_t` with the given `nw_error_domain_t` and integer code.
pub fn create_error(domain: i32, code: i32) -> Id {
    let Some(&class) = ERROR_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    errors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, ErrorState { domain, code });
    counted::track(object_id, clean_up_error);
    object_id
}

/// Creates a `+1` retained POSIX-domain `nw_error_t` from an already-Darwin error code.
pub fn create_posix_error(darwin_code: i32) -> Id {
    create_error(ERROR_DOMAIN_POSIX, darwin_code)
}

/// Copies a caller-provided block if non-zero, returning the owned heap/global block pointer.
pub fn copy_block(block: usize) -> usize {
    if block == 0 {
        return 0;
    }
    mach::block_copy(block as *mut BlockHeader) as usize
}

/// Releases an owned block pointer if non-zero.
pub fn release_block(block: usize) {
    if block != 0 {
        mach::block_release(block as *mut BlockHeader);
    }
}

/// Submits a one-shot Rust closure onto `queue` using a self-freeing Apple heap block.
///
/// Retains `queue` until the closure finishes or is disposed, and falls back to the default
/// global queue when `queue` is 0.
pub fn dispatch_closure(queue: usize, work: impl FnOnce() + Send + 'static) {
    let (target_queue, keep_queue) = if queue != 0 {
        counted::retain(queue);
        (queue, RetainedQueue(queue))
    } else {
        (mach::dispatch_get_global_queue(0, 0), RetainedQueue(0))
    };
    let block = allocate_closure_block(Box::new(move || {
        let _keep_queue = keep_queue;
        work();
    }));
    if block != 0 {
        mach::send_copied(target_queue, block);
    }
}

/// Builds a `+1` `dispatch_data_t` from raw bytes, interoperating with `dispatch_data_create` if present.
pub fn dispatch_data_from_bytes(bytes: &[u8]) -> Id {
    if let Some((address, symbols::Kind::Function)) = symbols::lookup("dispatch_data_create") {
        let create: extern "C" fn(*const u8, usize, usize, usize) -> Id = unsafe { std::mem::transmute(address) };
        let pointer = if bytes.is_empty() {
            std::ptr::null()
        } else {
            bytes.as_ptr()
        };
        let created = create(pointer, bytes.len(), 0, 0);
        if created != 0 {
            return created;
        }
    }
    data::make(bytes)
}

/// Extracts raw bytes from a `dispatch_data_t` (whether backed by `NSData` or libdispatch).
pub fn bytes_from_dispatch_data(dispatch_data: Id) -> Vec<u8> {
    if dispatch_data == 0 {
        return Vec::new();
    }
    if data::is_data(dispatch_data) {
        return data::bytes(dispatch_data);
    }
    if let Some((map_address, symbols::Kind::Function)) = symbols::lookup("dispatch_data_create_map") {
        let create_map: extern "C" fn(Id, *mut *const u8, *mut usize) -> Id =
            unsafe { std::mem::transmute(map_address) };
        let mut buffer_pointer: *const u8 = std::ptr::null();
        let mut length: usize = 0;
        let mapped = create_map(dispatch_data, &mut buffer_pointer, &mut length);
        let copied = if !buffer_pointer.is_null() && length > 0 {
            unsafe { std::slice::from_raw_parts(buffer_pointer, length) }.to_vec()
        } else {
            Vec::new()
        };
        if mapped != 0 {
            if let Some((release_address, symbols::Kind::Function)) = symbols::lookup("dispatch_release") {
                let release: extern "C" fn(Id) = unsafe { std::mem::transmute(release_address) };
                release(mapped);
            } else {
                counted::release(mapped);
            }
        }
        return copied;
    }
    if runtime::responds(dispatch_data, "bytes") && runtime::responds(dispatch_data, "length") {
        let length = runtime::send(dispatch_data, "length", &[]);
        let pointer = runtime::send(dispatch_data, "bytes", &[]) as *const u8;
        if !pointer.is_null() && length > 0 {
            return unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec();
        }
    }
    Vec::new()
}

/// Copies a Rust string into a `libc::malloc`-allocated NUL-terminated C string for `nw_*_copy_*_string`.
pub fn allocate_cstring(text: &str) -> *mut libc::c_char {
    let bytes = text.as_bytes();
    let total = bytes.len() + 1;
    let memory = unsafe { libc::malloc(total) } as *mut u8;
    if memory.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        if !bytes.is_empty() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory, bytes.len());
        }
        *memory.add(bytes.len()) = 0;
    }
    memory as *mut libc::c_char
}

/// Safely reads an optional NUL-terminated C string pointer into a Rust `String`.
pub fn read_cstring(pointer: *const libc::c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned())
}

fn clean_up_error(object_id: Id) {
    errors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

pub fn allocate_closure_block(work: Box<dyn FnOnce() + Send>) -> usize {
    allocate_answer_block(Box::new(move |_| work()))
}

/// A heap block that runs `work` once, with the first argument it is called with.
///
/// The caller owns one hold on it; what `work` keeps goes away with the last hold.
pub fn allocate_answer_block(work: Box<dyn FnOnce(usize) + Send>) -> usize {
    extern "C" fn invoke_closure(block: *mut ClosureBlock, argument: usize) {
        let closure_slot = unsafe { (*block).closure };
        if !closure_slot.is_null() {
            if let Some(action) = unsafe { (*closure_slot).take() } {
                action(argument);
            }
        }
    }
    extern "C" fn copy_closure(_destination: *mut BlockHeader, _source: *mut BlockHeader) {}
    extern "C" fn dispose_closure(block: *mut BlockHeader) {
        let closure_block = block as *mut ClosureBlock;
        let closure_slot = unsafe { std::mem::replace(&mut (*closure_block).closure, std::ptr::null_mut()) };
        if !closure_slot.is_null() {
            drop(unsafe { Box::from_raw(closure_slot) });
        }
    }
    static DESCRIPTOR: ClosureDescriptor = ClosureDescriptor {
        reserved: 0,
        size: std::mem::size_of::<ClosureBlock>(),
        copy: copy_closure,
        dispose: dispose_closure,
    };
    let memory = unsafe { libc::malloc(std::mem::size_of::<ClosureBlock>()) } as *mut ClosureBlock;
    if memory.is_null() {
        return 0;
    }
    let closure_box = Box::into_raw(Box::new(Some(work)));
    unsafe {
        std::ptr::write(
            memory,
            ClosureBlock {
                header: BlockHeader {
                    isa: MALLOC_BLOCK_CLASS.load(std::sync::atomic::Ordering::Relaxed),
                    flags: BLOCK_NEEDS_FREE | BLOCK_HAS_COPY_DISPOSE | BLOCK_INITIAL_REFCOUNT,
                    reserved: 0,
                    invoke: invoke_closure as usize,
                    descriptor: &DESCRIPTOR as *const ClosureDescriptor as *const [usize; 4],
                },
                closure: closure_box,
            },
        );
    }
    memory as usize
}

extern "C" fn nw_retain(object: Id) -> Id {
    counted::retain(object)
}

extern "C" fn nw_release(object: Id) {
    counted::release(object);
}

extern "C" fn error_get_domain(error: Id) -> i32 {
    errors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&error)
        .map_or(ERROR_DOMAIN_INVALID, |state| state.domain)
}

extern "C" fn error_get_code(error: Id) -> i32 {
    errors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&error)
        .map_or(0, |state| state.code)
}

extern "C" fn error_copy_cf_error(error: Id) -> Id {
    let state = errors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&error)
        .copied();
    let Some(state) = state else {
        return 0;
    };
    let (domain, message) = match state.domain {
        ERROR_DOMAIN_POSIX => ("NSPOSIXErrorDomain", "POSIX network error"),
        ERROR_DOMAIN_DNS => ("kNWErrorDomainDNS", "DNS error"),
        ERROR_DOMAIN_TLS => ("NSOSStatusErrorDomain", "TLS security error"),
        _ => return 0,
    };
    extras::error(domain, state.code as isize, message)
}

extern "C" fn create_dispatch_data_from_ns_data(source_data: Id) -> Id {
    if source_data == 0 {
        return 0;
    }
    let bytes = data::bytes(source_data);
    dispatch_data_from_bytes(&bytes)
}

extern "C" fn create_ns_data_from_dispatch_data(dispatch_data: Id) -> Id {
    if dispatch_data == 0 {
        return 0;
    }
    let bytes = bytes_from_dispatch_data(dispatch_data);
    data::make(&bytes)
}

extern "C" fn log_string_for_dns_service_error(error_code: i32) -> *const libc::c_char {
    for &(code, name) in DNS_SERVICE_ERROR_NAMES {
        if code == error_code {
            return name.as_ptr();
        }
    }
    c"UnknownError".as_ptr()
}
