//! Plain-C Apple framework bindings for 32-bit iPhone games.
//!
//! Used by `iphone_32bit::register_all`, `iphone_32bit::objects`, and `iphone_32bit::crypto`.
//! Each handler reads guest arguments by Apple's armv7 rules and forwards to the 64-bit symbol
//! registered in `crate::loader::symbols`, so framework logic lives in one place.
//!
//! Uses `arm32_bridge::engine::runtime`, `crate::loader::symbols`, `crate::apple::core_data::data`,
//! and its framework submodules (`audio`, `contacts`, `core_foundation`, `graphics`, `openal`,
//! `opengl`, `sqlite`, `xml`).
//!
//! Main parts, in order: submodules and argument re-exports, object/handle bridge tables, host
//! dispatch macros (`host_fn!`, `host_functions!`), public lookup/constant/data-heap helpers,
//! `register`, and internal helpers.

mod accelerate;
mod arguments;
pub mod audio;
mod audio_extras;
mod audio_queue;
mod audio_render;
mod contacts;
mod core_foundation;
mod core_foundation_allocators;
mod core_foundation_callbacks;
mod core_foundation_collection_items;
mod core_foundation_collections;
mod core_foundation_containers;
mod core_foundation_dates;
mod core_foundation_ports;
mod core_foundation_run_loop;
mod core_foundation_sockets;
mod core_text;
mod core_text_callbacks;
mod core_video;
mod data_consumer;
mod generated;
mod graphics;
mod graphics_callbacks;
mod graphics_extras;
mod graphics_pdf;
mod graphics_providers;
mod network_callbacks;
mod newer;
mod openal;
mod opengl;
mod out_arguments;
mod small_calls;
mod sqlite;
mod unicode;
mod xml;

#[cfg(feature = "own_tests")]
mod audio_tests;
#[cfg(feature = "own_tests")]
mod contacts_tests;
#[cfg(feature = "own_tests")]
mod core_foundation_tests;
#[cfg(feature = "own_tests")]
mod generated_tests;
#[cfg(feature = "own_tests")]
mod graphics_tests;
#[cfg(feature = "own_tests")]
mod opengl_context_tests;
#[cfg(feature = "own_tests")]
mod opengl_present_tests;
#[cfg(feature = "own_tests")]
mod test_support;
#[cfg(feature = "own_tests")]
mod xml_tests;

pub use arguments::*;
pub use out_arguments::*;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, RwLock};

use arm32_bridge::engine::runtime::{self, mem, Handler, Ret, Uc};

use crate::apple::core_data::data::{keep_bytes_in, ByteHeap, HeapHeld};
use crate::loader::symbols;

const STANDIN_PROXY_SIZE: u32 = 8;
const HANDLE_CELL_SIZE: u32 = 4;

/// Which guest word corresponds to which host object.
///
/// The Objective-C bridge provides this via its pair table and proxies so Core Foundation, Core
/// Graphics, and Objective-C messages agree on object identity.
pub trait ObjectBridge: Send + Sync {
    /// Returns the host object for guest object `guest` (never 0 for 0).
    fn to_host(&self, guest: u32) -> usize;

    /// Returns the guest object for host object `host` (created on first sight; 0 for 0).
    fn to_guest(&self, host: usize) -> u32;
}

/// Host pointer to guest word bidirectional table.
///
/// Each guest word is a small block of permanent guest memory so it forms a unique, non-null address.
#[derive(Default)]
struct Pairs {
    to_host: HashMap<u32, usize>,
    to_guest: HashMap<usize, u32>,
}

impl Pairs {
    fn guest(&mut self, host: usize, size: u32) -> u32 {
        if host == 0 {
            return 0;
        }
        if let Some(&guest) = self.to_guest.get(&host) {
            return guest;
        }
        let guest = super::alloc_permanent(size, 4);
        unsafe { std::ptr::write_bytes(mem().host(guest), 0, size as usize) };
        self.to_host.insert(guest, host);
        self.to_guest.insert(host, guest);
        guest
    }

    fn host(&self, guest: u32) -> usize {
        self.to_host.get(&guest).copied().unwrap_or(0)
    }

    fn forget(&mut self, guest: u32) -> usize {
        let host = self.to_host.remove(&guest).unwrap_or(0);
        self.to_guest.remove(&host);
        host
    }
}

static BRIDGE: RwLock<Option<&'static dyn ObjectBridge>> = RwLock::new(None);
/// Stand-in `{ 0, 0 }` proxies used before the Objective-C bridge is installed.
static PROXIES: Mutex<Option<Pairs>> = Mutex::new(None);
static HANDLES: Mutex<Option<Pairs>> = Mutex::new(None);

/// Looks up and caches a typed function pointer from the 64-bit iPhone symbol table.
macro_rules! host_fn {
    ($name:literal : $ty:ty) => {{
        static ADDRESS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        $crate::iphone_32bit::apple::host_address(&ADDRESS, $name)
            .map(|address| unsafe { std::mem::transmute::<usize, $ty>(address) })
    }};
}
pub(crate) use host_fn;

/// Builds guest handlers that convert arguments and results by marker type and call the host symbol.
macro_rules! host_functions {
    ($($name:literal => fn($($arg:ident : $kind:ty),*) $(-> $ret:ty)?;)*) => {
        vec![$(($name, {
            let handler: arm32_bridge::engine::runtime::Handler = |uc, args| {
                #[allow(unused_imports)]
                use $crate::iphone_32bit::apple::{Param, Return};
                type ResultKind = host_functions!(@ret $($ret)?);
                static ADDRESS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                let Some(address) = $crate::iphone_32bit::apple::host_address(&ADDRESS, $name) else {
                    return $crate::iphone_32bit::apple::no_host_function(uc, $name);
                };
                let out = if <ResultKind as Return>::STRET {
                    arm32_bridge::engine::runtime::ArgSource::u32(args)
                } else {
                    0
                };
                $(let $arg = <$kind as Param>::prepare(args);)*
                let function: unsafe extern "C" fn($(<$kind as Param>::Host),*) -> <ResultKind as Return>::Host =
                    unsafe { std::mem::transmute(address) };
                let result = unsafe { function($($arg.0),*) };
                $(<$kind as Param>::finish($arg.1);)*
                <ResultKind as Return>::give(result, out)
            };
            handler
        })),*]
    };
    (@ret) => { () };
    (@ret $ret:ty) => { $ret };
}
pub(crate) use host_functions;

/// Installs the Objective-C object bridge before program loading binds object constants.
pub fn set_object_bridge(bridge: &'static dyn ObjectBridge) {
    *BRIDGE.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(bridge);
}

/// Maps a 32-bit guest object word to its 64-bit host object pointer.
pub fn object_to_host(guest: u32) -> usize {
    if guest == 0 {
        return 0;
    }
    match *BRIDGE.read().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        Some(bridge) => bridge.to_host(guest),
        None => with_pairs(&PROXIES, |pairs| pairs.host(guest)),
    }
}

/// Maps a 64-bit host object pointer to its 32-bit guest object word.
pub fn object_to_guest(host: usize) -> u32 {
    if host == 0 {
        return 0;
    }
    match *BRIDGE.read().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        Some(bridge) => bridge.to_guest(host),
        None => with_pairs(&PROXIES, |pairs| pairs.guest(host, STANDIN_PROXY_SIZE)),
    }
}

/// Returns the guest handle for a non-object host pointer.
pub fn handle_to_guest(host: usize) -> u32 {
    with_pairs(&HANDLES, |pairs| pairs.guest(host, HANDLE_CELL_SIZE))
}

/// Returns the non-object host pointer for a guest handle.
pub fn handle_to_host(guest: u32) -> usize {
    with_pairs(&HANDLES, |pairs| pairs.host(guest))
}

/// Forgets a handle whose host object is gone and returns its host pointer.
pub fn forget_handle(guest: u32) -> usize {
    with_pairs(&HANDLES, |pairs| pairs.forget(guest))
}

/// Converts a host pointer inside guest memory to its 32-bit guest address (0 for null or out-of-range).
pub fn guest_pointer(host: usize) -> u32 {
    let base = mem().host(0) as usize;
    match host.checked_sub(base) {
        _ if host == 0 => 0,
        Some(offset) if offset < 1 << 32 => offset as u32,
        _ => {
            crate::log!("32-bit: a host pointer {host:#x} outside guest memory was handed to the game as NULL");
            0
        }
    }
}

/// Copies a host C string into permanent guest memory (0 for null).
pub fn guest_text(host: usize) -> u32 {
    if host == 0 {
        return 0;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(host as *const libc::c_char) }
        .to_string_lossy()
        .into_owned();
    super::cstring_permanent(&text)
}

/// Reports whether the 64-bit host symbol table provides a function named `name`.
pub fn has_host_function(name: &str) -> bool {
    matches!(symbols::lookup(name), Some((_, symbols::Kind::Function)))
}

/// Reports whether the 64-bit host symbol table provides a data symbol named `name`.
pub fn has_host_data(name: &str) -> bool {
    host_data(name).is_some()
}

/// Looks up a 64-bit host function address by name without caching.
pub fn host_symbol(name: &str) -> Option<usize> {
    match symbols::lookup(name) {
        Some((address, symbols::Kind::Function)) => Some(address),
        _ => None,
    }
}

/// Looks up and caches a 64-bit host function address from the symbol registry.
pub fn host_address(slot: &AtomicUsize, name: &str) -> Option<usize> {
    let cached = slot.load(Ordering::Relaxed);
    if cached != 0 {
        return Some(cached);
    }
    let address = match symbols::lookup(name) {
        Some((address, symbols::Kind::Function)) => address,
        _ => return None,
    };
    slot.store(address, Ordering::Relaxed);
    Some(address)
}

/// Stops guest execution when a registered 32-bit stand-in has no matching 64-bit symbol.
pub fn no_host_function(uc: &mut Uc, name: &str) -> Ret {
    runtime::stop_with_fault(uc, format!("{name}: the iPhone layer has no such function"));
    Ret::Void
}

/// Registers a guest data variable holding the guest form of a host object constant.
pub fn object_constant(name: &'static str) {
    super::data(name, move || {
        let variable = super::alloc_permanent(4, 4);
        let host = host_data(name).map_or(0, |address| unsafe { *(address as *const usize) });
        if host == 0 {
            crate::log!("32-bit: the iPhone layer has no object constant {name}");
        }
        mem().write_u32(variable, object_to_guest(host));
        variable
    });
}

/// Registers a 32-bit float copy of a host Core Graphics struct constant.
pub fn struct_constant<T: GuestStruct + 'static>(name: &'static str) {
    super::data(name, move || {
        let guest = super::alloc_permanent(T::FIELDS as u32 * 4, 4);
        match host_data(name) {
            Some(address) => unsafe { *(address as *const T) }.write_guest(guest),
            None => crate::log!("32-bit: the iPhone layer has no constant {name}"),
        }
        guest
    });
}

/// Registers a 32-bit float copy of a host `CGFloat` constant.
pub fn float_constant(name: &'static str) {
    super::data(name, move || {
        let guest = super::alloc_permanent(4, 4);
        let value = host_data(name).map_or(0.0, |address| unsafe { *(address as *const f64) });
        mem().write_u32(guest, (value as f32).to_bits());
        guest
    });
}

/// Registers an 8-byte `f64` copy of a host `double` constant.
pub fn double_constant(name: &'static str) {
    super::data(name, move || {
        let guest = super::alloc_permanent(8, 4);
        let value = host_data(name).map_or(0.0, |address| unsafe { *(address as *const f64) });
        mem().write_u64(guest, value.to_bits());
        guest
    });
}

/// Registers an 8-byte `u64` copy of a host 64-bit integer constant (such as accessibility traits).
pub fn u64_constant(name: &'static str) {
    super::data(name, move || {
        let guest = super::alloc_permanent(8, 4);
        let value = host_data(name).map_or(0, |address| unsafe { *(address as *const u64) });
        mem().write_u64(guest, value);
        guest
    });
}

/// Registers a 4-byte copy of a host 32-bit scalar constant (`u32`, `i32`, `f32`).
pub fn u32_constant(name: &'static str) {
    super::data(name, move || {
        let guest = super::alloc_permanent(4, 4);
        let value = host_data(name).map_or(0, |address| unsafe { *(address as *const u32) });
        mem().write_u32(guest, value);
        guest
    });
}

/// Registers a raw byte copy of a host fixed-layout struct constant (such as `CMTime`).
pub fn bytes_constant(name: &'static str, size: u32, align: u32) {
    super::data(name, move || {
        let guest = super::alloc_permanent(size.max(1), align);
        if let Some(address) = host_data(name) {
            let slice = unsafe { std::slice::from_raw_parts(address as *const u8, size as usize) };
            mem().write_bytes(guest, slice);
        }
        guest
    });
}

/// Routes host `NSData` and `CFData` byte storage through the guest heap until the guard drops.
pub fn keep_data_bytes_in_guest_memory() -> HeapHeld {
    keep_bytes_in(ByteHeap {
        alloc: |size| match u32::try_from(size) {
            Ok(size) => match runtime::heap().malloc(size) {
                0 => std::ptr::null_mut(),
                guest => mem().host(guest),
            },
            Err(_) => std::ptr::null_mut(),
        },
        free: |pointer| runtime::heap().free(mem().guest(pointer)),
        // Bytes a game handed over: a block of its malloc, else left alone.
        free_malloced: |pointer| {
            let guest = (pointer as usize).wrapping_sub(mem().host(0) as usize);
            let why = match u32::try_from(guest) {
                Ok(guest) => {
                    let mut heap = runtime::heap();
                    match heap.not_owned(guest) {
                        None => return heap.free(guest),
                        Some(why) => why,
                    }
                }
                Err(_) => "not in guest memory",
            };
            crate::log!(
                "data: bytes {pointer:p} handed over to be freed are not a block of the game's malloc ({why}); left alone"
            );
        },
    })
}

/// Registers a 32-bit copy of a host pointer-sized constant (for example `kCFAllocatorDefault`).
pub fn word_constant(name: &'static str) {
    super::data(name, move || {
        let guest = super::alloc_permanent(4, 4);
        mem().write_u32(
            guest,
            host_data(name).map_or(0, |address| unsafe { *(address as *const usize) }) as u32,
        );
        guest
    });
}

/// Registers every 32-bit Apple C framework function and data constant.
pub fn register() {
    opengl::register();
    openal::register();
    graphics::register();
    graphics_extras::register();
    graphics_callbacks::register();
    graphics_providers::register();
    graphics_pdf::register();
    data_consumer::register();
    network_callbacks::register();
    core_foundation::register();
    core_foundation_collections::register();
    core_foundation_containers::register();
    core_foundation_collection_items::register();
    core_foundation_dates::register();
    core_foundation_allocators::register();
    core_foundation_run_loop::register();
    core_foundation_ports::register();
    core_foundation_sockets::register();
    core_text::register();
    core_text_callbacks::register();
    core_video::register();
    contacts::register();
    audio::register();
    audio_extras::register();
    audio_queue::register();
    xml::register();
    sqlite::register();
    unicode::register();
    accelerate::register();
    generated::register();
    newer::register();
    small_calls::register();
}

fn with_pairs<R>(table: &Mutex<Option<Pairs>>, work: impl FnOnce(&mut Pairs) -> R) -> R {
    work(
        table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(Pairs::default),
    )
}

fn register_all(list: Vec<(&'static str, Handler)>) {
    for (name, handler) in list {
        super::function(name, handler);
    }
}

/// Returns the host address of data symbol `name`.
fn host_data(name: &str) -> Option<usize> {
    match symbols::lookup(name) {
        Some((address, symbols::Kind::Data)) => Some(address),
        _ => None,
    }
}
