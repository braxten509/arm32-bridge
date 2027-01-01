//! 32-bit iPhone program host inside the shared 32-bit translator engine.
//!
//! Used by `gamebridge-ios`, `src/main.rs`, and `tests/ios32_layout.rs`. Uses `crate::engine::runtime`,
//! `crate::android::system_calls` (for bionic-built guest helper libraries), and its submodules
//! `loader` and `syscalls`.
//!
//! Main parts, in order: `APPLE32` platform hooks, the C function/data import registry
//! (`register_function`, `register_data`, `data_address`, `unknown_data`), missing-call tracking,
//! and stub/library import resolution (`resolve_stub`, `bionic_call`, `library_import`).

mod loader;
mod syscalls;

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use crate::android::system_calls;
use crate::engine::apple_error_numbers::darwin_errno;
use crate::engine::log;
use crate::engine::missing_list;
use crate::engine::runtime::{self, Args, GuestCpu, Handler, PlatformHooks, Ret, Uc};

pub use loader::{
    bind_target, initializers, load, load_library, prepare, prepare_library, publish_main_exports, run_initializers,
    slice_choice, start_block, start_state, startup_words, BindTarget, Loaded, Program, Provided, Start,
};
pub use syscalls::{decode_syscall, map_darwin_memory, syscall_return, with_carry, AppleCall};

/// Where 32-bit iPhone programs keep stand-ins and return traps: above runtime data, below the stack.
pub const STUB_BASE: u32 = 0xD000_0000;

/// Stand-ins for ELF guest libraries that call Android's bionic handlers use this prefix.
const BIONIC_PREFIX: &str = "bionic:";
/// Darwin compatibility suffixes whose ABI matches the base POSIX handler on iOS.
///
/// iOS defines `__DARWIN_ONLY_64_BIT_INO_T = 1` in `<sys/cdefs.h>`, so unsuffixed `stat`/`statfs`
/// and `$INODE64` variants share the exact same 64-bit-inode layout on both armv7 and arm64.
const DARWIN_SYMBOL_SUFFIXES: &[&str] = &[
    "$UNIX2003",
    "$INODE64",
    "$NOCANCEL",
    "$DARWIN_EXTSN",
    "$DARWIN_EXTSN_NOCANCEL",
];

/// `_PTHREAD_SIG`, the first word of every thread record.
const THREAD_SIGNATURE: u32 = 0x5448_5244;
/// Where a thread record keeps the newest `pthread_cleanup_push` handler (`__cleanup_stack`).
pub const THREAD_CLEANUP_STACK: u32 = 4;
/// The record's two public words, rounded up to what `malloc` gives anyway.
const THREAD_RECORD_SIZE: u32 = 16;

pub static APPLE32: PlatformHooks = PlatformHooks {
    name: "iPhone (32-bit)",
    resolve_stub,
    syscall: syscalls::apple_syscall,
    thread_pointer,
    unicorn_allowed: false,
    packed_pairs: true,
    errno_from_host: darwin_errno,
    library_import: Some(library_import),
    thread_record: Some(thread_record),
};

/// Makes a data import's guest object once and returns its guest address.
pub type DataMaker = Box<dyn Fn() -> u32 + Send + Sync>;

/// One function no one provides that the program called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingCall {
    /// The import's C name.
    pub name: String,
    /// `r0`-`r3` at the first call.
    pub registers: [u32; 4],
    /// The return address (`lr`) of the first call: the spot in the game that called it.
    pub caller: u32,
    /// How many times the program called it.
    pub count: u64,
}

#[derive(Default)]
struct Registry {
    functions: HashMap<String, Handler>,
    data: HashMap<String, Arc<DataMaker>>,
    /// Data made so far: name -> guest address.
    made: HashMap<String, u32>,
}

static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);
static KEEP_GOING: AtomicBool = AtomicBool::new(false);
/// Functions no one provides that the program called, in the order first called.
static CALLED_MISSING: Mutex<Vec<MissingCall>> = Mutex::new(Vec::new());
/// Imports of Apple-ABI guest libraries that nothing provided at load time.
static LIBRARY_MISSING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Optional callback redirecting read-only iOS paths for 32-bit BSD syscalls.
pub type ReadPathHook = fn(&CStr) -> Option<CString>;

static READ_PATH_HOOK: RwLock<Option<ReadPathHook>> = RwLock::new(None);

/// Registers the callback used by 32-bit Apple BSD read syscalls to map virtual paths.
pub fn set_read_path_hook(hook: ReadPathHook) {
    *READ_PATH_HOOK.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(hook);
}

pub(crate) fn rewrite_read_path(path: CString) -> CString {
    let hook = *READ_PATH_HOOK.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    hook.and_then(|map| map(&path)).unwrap_or(path)
}

/// Returns the C name of a Mach-O symbol without its one leading underscore.
pub fn plain_symbol_name(symbol: &str) -> &str {
    symbol.strip_prefix('_').unwrap_or(symbol)
}

/// Provides C function `name` (without its Mach-O leading underscore).
///
/// A later registration of the same name replaces an earlier one for stand-ins made afterward.
pub fn register_function(name: &str, handler: Handler) {
    with_registry(|registry| registry.functions.insert(name.to_string(), handler));
}

/// Provides data import `name` via a lazy guest-object constructor.
///
/// `make` builds the guest object once on the first bind or `data_address` call and returns its address.
pub fn register_data(name: &str, make: DataMaker) {
    with_registry(|registry| registry.data.insert(name.to_string(), Arc::new(make)));
}

/// The registered handler for function `name`, falling back to its base name without Darwin suffixes.
pub fn function(name: &str) -> Option<Handler> {
    with_registry(|registry| {
        if let Some(&handler) = registry.functions.get(name) {
            return Some(handler);
        }
        strip_darwin_suffix(name)
            .filter(|base| registry.functions.contains_key(*base))
            .map(|_| darwin_suffix_call as Handler)
    })
}

pub fn provides_function(name: &str) -> bool {
    with_registry(|registry| {
        registry.functions.contains_key(name)
            || strip_darwin_suffix(name).is_some_and(|base| registry.functions.contains_key(base))
    })
}

pub fn provides_data(name: &str) -> bool {
    with_registry(|registry| registry.data.contains_key(name))
}

/// Returns the guest address of registered data `name`, creating it on first use.
pub fn data_address(name: &str) -> Option<u32> {
    let maker = with_registry(|registry| match registry.made.get(name) {
        Some(&address) => Err(address),
        None => Ok(registry.data.get(name).cloned()),
    });
    let maker = match maker {
        Err(address) => return Some(address),
        Ok(maker) => maker?,
    };
    // Made outside the registry lock: a maker may ask for other data.
    let address = maker();
    Some(with_registry(|registry| {
        *registry.made.entry(name.to_string()).or_insert(address)
    }))
}

/// Reports whether registered data `name` has already been created in guest memory.
pub fn data_made(name: &str) -> bool {
    with_registry(|registry| registry.made.contains_key(name))
}

/// Allocates 64 zero bytes of stand-in slots for an unknown pointer-only data import.
///
/// Because the block is made of stand-in slots, calling it by mistake stops and names the import.
pub fn unknown_data(name: &str) -> u32 {
    if let Some(&address) = runtime::shared().state.data_imports.get(name) {
        return address;
    }
    let address = runtime::stub_block(name, 8);
    let mut shared = runtime::shared();
    if !shared.state.data_imports.contains_key(name) {
        shared.state.unknown_data.push(name.to_string());
    }
    *shared.state.data_imports.entry(name.to_string()).or_insert(address)
}

/// Missing functions return 0 and the program goes on (for exploring), instead of stopping.
pub fn set_keep_going(keep_going: bool) {
    KEEP_GOING.store(keep_going, Ordering::Relaxed);
}

/// The first function the program called that no one provides.
pub fn first_missing_call() -> Option<(String, [u32; 4], u32)> {
    CALLED_MISSING
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .first()
        .map(|call| (call.name.clone(), call.registers, call.caller))
}

/// Every function the program called that no one provides, in the order first called.
pub fn missing_calls() -> Vec<String> {
    CALLED_MISSING
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .map(|call| call.name.clone())
        .collect()
}

/// Every function the program called that no one provides, with call counts, in the order first called.
pub fn missing_call_counts() -> Vec<MissingCall> {
    CALLED_MISSING
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

/// Like [`missing_call_counts`] and [`missing_library_imports`] together, but gives `None` instead
/// of waiting when either list is busy: a crash report must not wait on a lock the crashed code held.
pub fn missing_lists_without_waiting() -> Option<(Vec<MissingCall>, Vec<String>)> {
    let calls = without_waiting(&CALLED_MISSING)?;
    let library = without_waiting(&LIBRARY_MISSING)?;
    Some((calls, library))
}

fn without_waiting<Item: Clone>(list: &Mutex<Vec<Item>>) -> Option<Vec<Item>> {
    match list.try_lock() {
        Ok(guard) => Some(guard.clone()),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner().clone()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// Imports of Apple-ABI guest libraries (libc++) that nothing provides, in load order.
pub fn missing_library_imports() -> Vec<String> {
    LIBRARY_MISSING
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

fn with_registry<ResultValue>(work: impl FnOnce(&mut Registry) -> ResultValue) -> ResultValue {
    let mut registry = REGISTRY.lock().unwrap_or_else(|poison| poison.into_inner());
    work(registry.get_or_insert_with(Registry::default))
}

/// Apple's libSystem masks the low 2 bits of TPIDRURO; the 8-aligned block already matches.
fn thread_pointer(tls_block: u32) -> u32 {
    tls_block & !3
}

/// Makes the start of Apple's thread record (`struct _opaque_pthread_t`), which a `pthread_t` points to.
///
/// Programs write into it themselves: `pthread_cleanup_push` is a macro that links its handler into the second
/// word. The rest of Apple's record is private. Records stay after a thread ends, as thread identities do.
fn thread_record() -> u32 {
    let record = runtime::heap().malloc(THREAD_RECORD_SIZE);
    assert!(record != 0, "no game memory left for a thread's record");
    let memory = runtime::mem();
    memory.write_u32(record, THREAD_SIGNATURE);
    memory.write_u32(record + THREAD_CLEANUP_STACK, 0);
    record
}

fn strip_darwin_suffix(name: &str) -> Option<&str> {
    DARWIN_SYMBOL_SUFFIXES
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
}

fn resolve_stub(name: &str) -> Option<Handler> {
    if name.starts_with(BIONIC_PREFIX) {
        return Some(bionic_call);
    }
    Some(function(name).unwrap_or(missing_function))
}

/// Dispatches a Darwin-suffixed symbol (`$UNIX2003`, `$INODE64`, etc.) via its base handler.
fn darwin_suffix_call(uc: &mut Uc, args: &mut Args) -> Ret {
    let original = uc.get_data().current_call;
    let base = strip_darwin_suffix(original).unwrap_or(original);
    let handler = with_registry(|registry| registry.functions.get(base).copied()).unwrap_or(missing_function);
    uc.get_data_mut().current_call = base;
    let result = handler(uc, args);
    uc.get_data_mut().current_call = original;
    result
}

/// Dispatches a bionic-built guest library call under Android's EABI and errno rules.
fn bionic_call(uc: &mut Uc, args: &mut Args) -> Ret {
    let stand_in = uc.get_data().current_call;
    let name = stand_in.strip_prefix(BIONIC_PREFIX).unwrap_or(stand_in);
    let handler = system_calls::handler_for(name).unwrap_or(missing_function);
    uc.get_data_mut().current_call = name;
    let result = runtime::with_android_rules(|| handler(uc, args));
    uc.get_data_mut().current_call = stand_in;
    result
}

/// Stops the program (or returns 0 when keeping going) when an unimplemented import is called.
fn missing_function(uc: &mut Uc, args: &mut Args) -> Ret {
    let name = uc.get_data().current_call.to_string();
    let lr = uc.reg(runtime::LR);
    let first_time = {
        let mut called = CALLED_MISSING.lock().unwrap_or_else(|poison| poison.into_inner());
        match called.iter_mut().find(|call| call.name == name) {
            Some(call) => {
                call.count += 1;
                false
            }
            None => {
                called.push(MissingCall {
                    name: name.clone(),
                    registers: args.registers,
                    caller: lr,
                    count: 1,
                });
                true
            }
        }
    };
    missing_list::called("function", &name, || format!("{lr:#010x}"));
    if KEEP_GOING.load(Ordering::Relaxed) {
        if first_time {
            log::line(&format!(
                "[ios32] {name} is provided by nothing yet; returning 0 (lr {lr:#010x})"
            ));
        }
        return Ret::U32(0);
    }
    log::line(&format!(
        "[ios32] {name} is provided by nothing yet (called from {lr:#010x})"
    ));
    syscalls::stop(
        uc,
        format!("the program called {name}, which nothing provides yet (from {lr:#010x})"),
    );
    Ret::Void
}

/// Resolves imports for 32-bit ELF guest libraries loaded into an iPhone program.
///
/// Apple-ABI libraries (`apple = true`, such as libc++) route directly to registered embedder
/// handlers, then to exports of guest libraries loaded earlier, with names nothing provides (and
/// that are not weak) recorded in `missing_library_imports`.
///
/// Bionic-built libraries (`apple = false`, such as libz) route C-library symbols to Android's
/// bionic handlers (`bionic:name`) so their open flags, `struct stat`, and errnos match.
fn library_import(name: &str, object: bool, weak: bool, apple: bool) -> u32 {
    if !apple {
        if system_calls::known_data_import(name) {
            return system_calls::data_import(name);
        }
        if !object && system_calls::handler_for(name).is_some() {
            return runtime::stub_for(&format!("{BIONIC_PREFIX}{name}"));
        }
    }
    if let Some(address) = data_address(name) {
        return address;
    }
    if provides_function(name) {
        return runtime::stub_for(name);
    }
    // Like a real loader, a library loaded earlier (such as the C++ runtime) supplies the rest.
    if let Some(&address) = runtime::shared().guest_exports.get(name) {
        return address;
    }
    if weak {
        return 0;
    }
    if apple {
        let mut missing = LIBRARY_MISSING.lock().unwrap_or_else(|poison| poison.into_inner());
        if !missing.iter().any(|known| known == name) {
            missing.push(name.to_string());
        }
    }
    if object {
        return unknown_data(name);
    }
    runtime::stub_for(name)
}
