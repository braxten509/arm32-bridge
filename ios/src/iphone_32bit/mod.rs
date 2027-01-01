//! 32-bit iPhone (armv7) program adapter running guest code on the shared ARM translator.
//!
//! Used by `crate::loader::run` (detecting and launching armv7-only Mach-O binaries),
//! `crate::loader::report` (checking whether a 32-bit image is loaded), and the child adapter
//! modules (`apple`, `objects`, `system`, `game_fixes`, and C library modules).
//!
//! Uses `arm32_bridge::{engine::{elf, memory, runtime}, iphone_32bit, translator}`,
//! `crate::apple::shared::bridge_hooks`, `crate::loader::{macho, trap}`, and `guest32_image`.
//!
//! Main parts, in order: public submodules and test modules, constants and global image state,
//! registration and memory/call helpers, C++ runtime loading, image metadata queries, program
//! detection (`is_guest32_program`), and the entry runner (`run`).
//!
//! # Adapter guide for 32-bit helper modules
//!
//! Guest code uses 32-bit addresses mapped inside one 4 GiB reservation (`mem().host(guest)`).
//! Anything passed back to guest code must live in guest memory via `alloc`, `alloc_permanent`,
//! `cstring`, or `cstring_permanent`.
//!
//! Register every stand-in before the program loads from `register_all`:
//! - [`function`]`(name, handler)` registers a C function (Mach-O symbol without its one leading
//!   underscore, such as `objc_msgSend` or `_ZdlPv`). Arguments follow Apple's soft-float packed
//!   armv7 rules (`Args::u32`, `i32`, `f32`, `u64`, `f64`).
//! - [`data`]`(name, make)` registers a lazy data import built once on first bind; re-registering
//!   replaces it before binding. Convenience helpers: [`data_words`], [`data_bytes`], and
//!   [`data_pointer_to_cstring`].
//!
//! Unregistered calls stop the program unless `IOS_KEEP_GOING=1` is set (returning 0 and
//! recording the call); pointer-only unknown data gets 64 zero bytes (`IOS_LIST_MISSING=1` prints
//! both lists). `IOS_ARCH=armv7` runs a universal file's 32-bit part instead of its 64-bit one.
//! Use `arm32_bridge::engine::runtime::stop_with_fault` to stop on a fatal error.
//!
//! Call guest code with [`call`] (bit 0 = Thumb) or `runtime::call_guest_with` for 64-bit
//! arguments. Host threads outside guest execution must acquire `runtime::hold_gil()` and
//! `runtime::engine()` before entering guest code.
//!
//! Guest ELF helper libraries bind alongside this table: `libguest32cxx.so` uses Apple's ABI,
//! while Android's built-in `libz.so` uses bionic handlers and wraps game callbacks in `zlib.rs`
//! so host calls restore `r9` across Apple armv7 callbacks.

pub mod apple;
pub mod crypto;
mod event_queue;
pub mod game_fixes;
pub mod locale;
pub mod mach;
pub mod net;
mod net_messages;
pub mod objects;
pub mod regex;
pub mod signals;
pub mod system;
pub mod zlib;

#[cfg(feature = "own_tests")]
pub(crate) mod test_support;
#[cfg(feature = "own_tests")]
pub(crate) use test_support as tests;
#[cfg(feature = "own_tests")]
mod darwin_abi_tests;
#[cfg(feature = "own_tests")]
mod exceptions_and_dispatch_tests;
#[cfg(feature = "own_tests")]
mod net_tests;
#[cfg(feature = "own_tests")]
mod runtime_libraries_tests;
#[cfg(feature = "own_tests")]
mod sqlite_and_dispatch_tests;
#[cfg(feature = "own_tests")]
mod system_tests;

use std::sync::atomic::Ordering;
use std::sync::OnceLock;

use arm32_bridge::engine::missing_list::{self, State};
use arm32_bridge::engine::runtime::{Handler, Uc};
use arm32_bridge::engine::{elf, memory, runtime};
use arm32_bridge::iphone_32bit;
use arm32_bridge::translator;

use crate::apple::shared::bridge_hooks::{self, Hooks32Bit};
use crate::loader::{macho, trap};

pub use arm32_bridge::engine::runtime::{mem as guest_memory, Arg, ArgSource, Args, Ret};

/// Mach-O magic number for little-endian 32-bit images (`MH_MAGIC`).
const MACH_MAGIC_32: u32 = 0xFEED_FACE;

/// Embedded libc++, libc++abi, and SjLj unwinder for Apple's armv7 ABI, built by `build.rs`.
const CXX_LIBRARY: &[u8] = include_bytes!(env!("GUEST32_CXX_LIBRARY"));

/// Loaded program metadata: `(header_address, slide, program_path)` for dyld image queries.
static IMAGE: OnceLock<(u32, u32, String)> = OnceLock::new();

/// Guest address span `(start, end)` covered by the loaded program image.
static IMAGE_SPAN: OnceLock<(u32, u32)> = OnceLock::new();

#[cfg(feature = "own_tests")]
thread_local! {
    /// Every `(kind, name)` registered on this thread, checked by the duplicate-registration test.
    static REGISTERED: std::cell::RefCell<Vec<(&'static str, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Registers C function `name` (without its Mach-O leading underscore).
pub fn function(name: &str, handler: Handler) {
    #[cfg(feature = "own_tests")]
    REGISTERED.with(|names| names.borrow_mut().push(("function", name.to_string())));
    iphone_32bit::register_function(name, handler);
}

/// Registers data import `name` whose `make` builds the guest object once and returns its address.
pub fn data(name: &str, make: impl Fn() -> u32 + Send + Sync + 'static) {
    #[cfg(feature = "own_tests")]
    REGISTERED.with(|names| names.borrow_mut().push(("data", name.to_string())));
    iphone_32bit::register_data(name, Box::new(make));
}

/// Registers data import `name` as 32-bit words in permanent guest memory.
pub fn data_words(name: &str, words: Vec<u32>) {
    data(name, move || {
        let address = alloc_permanent(words.len() as u32 * 4, 4);
        for (i, word) in words.iter().enumerate() {
            runtime::mem().write_u32(address + i as u32 * 4, *word);
        }
        address
    });
}

/// Registers data import `name` as raw bytes (`align`-aligned) in permanent guest memory.
pub fn data_bytes(name: &str, bytes: Vec<u8>, align: u32) {
    data(name, move || {
        let address = alloc_permanent(bytes.len().max(1) as u32, align);
        runtime::mem().write_bytes(address, &bytes);
        address
    });
}

/// Registers data import `name` as a `const char*` variable pointing at `text`.
pub fn data_pointer_to_cstring(name: &str, text: &'static str) {
    data(name, move || {
        let pointer = alloc_permanent(4, 4);
        runtime::mem().write_u32(pointer, cstring_permanent(text));
        pointer
    });
}

/// Returns the guest address of registered data `name`, creating it on first use.
pub fn data_address(name: &str) -> Option<u32> {
    iphone_32bit::data_address(name)
}

/// Allocates 8-byte-aligned guest heap memory from the game's malloc heap.
pub fn alloc(size: u32) -> u32 {
    runtime::heap().malloc(size)
}

/// Frees a block previously allocated from the guest malloc heap.
pub fn free(address: u32) {
    runtime::heap().free(address)
}

/// Allocates guest memory that is never freed (for tables, classes, and static data).
pub fn alloc_permanent(size: u32, align: u32) -> u32 {
    runtime::shared().misc_alloc(size, align)
}

/// Allocates a null-terminated copy of `text` on the guest malloc heap.
pub fn cstring(text: &str) -> u32 {
    runtime::heap().strdup(text.as_bytes())
}

/// Returns a permanent null-terminated guest copy of `text` (deduplicated by content).
pub fn cstring_permanent(text: &str) -> u32 {
    runtime::shared().cached_cstr(format!("guest32:{text}"), text)
}

/// Calls guest code at `address` (bit 0 = Thumb) with 32-bit arguments; returns `r0 | r1 << 32`.
pub fn call(uc: &mut Uc, address: u32, args: &[u32]) -> Result<u64, String> {
    runtime::call_guest(uc, address, args)
}

/// Registers every 32-bit C function, data import, and Objective-C bridge hook before loading.
pub fn register_all() {
    register_bridge_hooks();
    iphone_32bit::set_read_path_hook(crate::apple::services::paths::redirected_zone_path);
    system::register();
    net::register();
    signals::register();
    regex::register();
    mach::register();
    apple::register();
    locale::register();
    crypto::register();
    zlib::register();
    objects::wire::register();
}

/// Connects the shared Apple framework hooks to the 32-bit Objective-C mirror.
pub(crate) fn register_bridge_hooks() {
    bridge_hooks::register(Hooks32Bit {
        trampoline_address: objects::mirror::trampoline_address,
        is_mirror_class: |class| objects::mirror::mirror_guest_class(class).is_some(),
        forget_lanes: objects::bridge::forget_lanes,
    });
}

/// Loads the embedded Apple-ABI C++ runtime into guest memory and runs its constructors.
///
/// Its exports then bind the program's C++ imports, while its own imports resolve through this
/// layer's registered table.
pub fn open_cxx_library(uc: &mut Uc) -> Result<(), String> {
    let index = elf::open_bytes(uc, "libguest32cxx.so", CXX_LIBRARY, true)?;
    publish_elf_exports(
        uc,
        index,
        &[
            "/usr/lib/libc++.1.dylib",
            "/usr/lib/libc++.dylib",
            "/usr/lib/libstdc++.6.dylib",
            "/usr/lib/libstdc++.dylib",
            "/usr/lib/libc++abi.dylib",
        ],
        |_| false,
    );
    Ok(())
}

/// Publishes the exports of an ELF stand-in under its Apple install names.
pub(super) fn publish_elf_exports(engine: &Uc, index: usize, install_names: &[&str], excluded: impl Fn(&str) -> bool) {
    let exports: std::collections::HashMap<_, _> = elf::with_loader(|loader| {
        loader.libraries[index]
            .exports(engine)
            .into_iter()
            .filter(|(name, _)| !excluded(name))
            .collect()
    });
    let mut shared = runtime::shared();
    for &install_name in install_names {
        shared.macho_exports.insert(install_name.to_owned(), exports.clone());
    }
}

/// Returns `(header_address, slide, program_path)` for the loaded 32-bit main image.
pub fn main_image() -> Option<&'static (u32, u32, String)> {
    IMAGE.get()
}

/// Returns the guest address span `(start, end)` of the loaded 32-bit main image.
pub fn main_image_span() -> Option<(u32, u32)> {
    IMAGE_SPAN.get().copied()
}

/// Reports whether `file` has no arm64 slice and starts with a 32-bit ARM Mach-O slice header.
///
/// Defers full parsing to `run` so 32-bit image errors (such as encryption or malformed opcodes)
/// are reported directly instead of falling through to the 64-bit loader's error message.
pub fn is_guest32_program(file: &[u8]) -> bool {
    // The `IOS_ARCH` test switch always takes the 32-bit path, so a missing part is an error, never
    // a quiet 64-bit run.
    if asked_arch().is_some() {
        return true;
    }
    if macho::thin_arm64(file).is_ok() {
        return false;
    }
    let Ok(slice) = guest32_image::choose_slice(file, &guest32_image::SliceChoice::default()) else {
        return false;
    };
    let Some(header) = usize::try_from(slice.file_offset)
        .ok()
        .and_then(|start| start.checked_add(8).and_then(|end| file.get(start..end)))
    else {
        return false;
    };
    let magic = u32::from_le_bytes(header[0..4].try_into().unwrap());
    let cpu_type = u32::from_le_bytes(header[4..8].try_into().unwrap());
    magic == MACH_MAGIC_32 && cpu_type == guest32_image::CPU_TYPE_ARM
}

/// Which 32-bit part of a universal file to run: the `IOS_ARCH` test switch (`armv7`, `armv7s` or
/// `armv6`) picks one even when the file also has a 64-bit part; unset means the usual choice.
fn slice_choice() -> Result<guest32_image::SliceChoice, String> {
    iphone_32bit::slice_choice(asked_arch().as_deref())
}

/// The `IOS_ARCH` test switch's value, if set and not empty.
fn asked_arch() -> Option<String> {
    std::env::var("IOS_ARCH").ok().filter(|arch| !arch.is_empty())
}

/// Runs a 32-bit game from its `.app` folder and executable path until exit or fault.
pub fn run(app_folder: &str, program_path: &str) -> Result<(), String> {
    crate::loader::set_guest32_app(program_path, app_folder);
    if !translator::enabled() {
        return Err("32-bit games need the translator (64-bit ARM, ARM32_ENGINE not set to unicorn)".into());
    }
    let mut program = iphone_32bit::prepare(std::path::Path::new(program_path), &slice_choice()?)?;
    if program
        .image
        .encryption
        .as_ref()
        .is_some_and(|encryption| encryption.id != 0)
    {
        return Err("this program is still encrypted by the App Store".into());
    }
    let xml = if program.image.dylibs.iter().any(|library| {
        matches!(
            library.path.rsplit('/').next(),
            Some("libxml2.2.dylib" | "libxml2.dylib")
        )
    }) {
        Some(iphone_32bit::prepare_library(
            &mut program,
            include_bytes!("../../../vendor/guest_libxml2/libxml2.2.dylib"),
        )?)
    } else {
        None
    };
    memory::set_layout(program.layout.clone())?;
    runtime::set_platform(&iphone_32bit::APPLE32)?;
    register_all();
    objects::wire::register_program(&program)?;
    iphone_32bit::set_keep_going(env_on("IOS_KEEP_GOING") || trap::KEEP_GOING.load(Ordering::Relaxed));
    // IOS_TRACE_CALLS=1 (test switch): logs every stand-in call (very slow).
    runtime::init(env_on("IOS_TRACE_CALLS"));
    // Until the run ends: data bytes come from the guest heap.
    let _data_bytes = apple::keep_data_bytes_in_guest_memory();
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    iphone_32bit::publish_main_exports(&program)?;
    zlib::open(uc)?;
    if program.image.dylibs.iter().any(|library| {
        matches!(
            library.path.rsplit('/').next(),
            Some("libsqlite3.0.dylib" | "libsqlite3.dylib")
        )
    }) {
        static SQLITE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/guest_sqlite.so"));
        if SQLITE.is_empty() {
            return Err("32-bit SQLite is unavailable in this build".into());
        }
        let index = elf::open_bytes(uc, "libsqlite3.so", SQLITE, false)?;
        publish_elf_exports(
            uc,
            index,
            &["/usr/lib/libsqlite3.0.dylib", "/usr/lib/libsqlite3.dylib"],
            |_| false,
        );
    }
    open_cxx_library(uc)?;
    objects::exceptions::setup(uc)?;
    if let Some(xml) = xml {
        let loaded = iphone_32bit::load_library(uc, &xml)?;
        let mut shared = runtime::shared();
        if let Some(exports) = xml
            .image
            .install_name
            .as_ref()
            .and_then(|name| shared.macho_exports.get(name))
            .cloned()
        {
            shared
                .macho_exports
                .insert("/usr/lib/libxml2.dylib".to_owned(), exports);
        }
        drop(shared);
        crate::log!("libxml2 unresolved functions: {}", loaded.missing_functions.join(" "));
        crate::log!("libxml2 unresolved data: {}", loaded.missing_data.join(" "));
    }
    let loaded = iphone_32bit::load(&program)?;
    objects::wire::install_program()?;
    let header = program
        .image
        .header_address()
        .unwrap_or(0)
        .wrapping_add(program.plan.slide);
    let _ = IMAGE.set((header, program.plan.slide, program_path.to_string()));
    let _ = IMAGE_SPAN.set((program.plan.span.start as u32, program.plan.span.end as u32));
    crate::log!(
        "32-bit program: {:?} slice, {} rebases, {} binds to functions ({} stand-ins), {} to data, {} to guest libraries, {} inside, {} weak left 0",
        program.image.slice.subtype,
        loaded.rebases,
        loaded.binds_to_stubs,
        loaded.stubs,
        loaded.binds_to_data,
        loaded.binds_to_libraries,
        loaded.binds_to_self,
        loaded.weak_missing
    );
    crate::log!(
        "32-bit imports nothing provides yet: {} functions, {} data",
        loaded.missing_functions.len(),
        loaded.missing_data.len()
    );
    let library_imports = iphone_32bit::missing_library_imports();
    for (kind, state, names) in [
        ("function", State::Needed, &loaded.missing_functions),
        ("data", State::Needed, &loaded.missing_data),
        ("function", State::Needed, &library_imports),
        ("import", State::Optional, &loaded.weak_left_empty),
    ] {
        missing_list::needed(kind, state, names.iter().cloned());
    }
    if env_on("IOS_LIST_MISSING") {
        crate::log!("missing functions: {}", loaded.missing_functions.join(" "));
        crate::log!("missing data: {}", loaded.missing_data.join(" "));
        crate::log!("weak imports left empty: {}", loaded.weak_left_empty.join(" "));
        crate::log!("C++ runtime imports nothing provides: {}", library_imports.join(" "));
    }
    let start = iphone_32bit::start_state(uc, &program, program_path)?;
    crate::log!(
        "32-bit start: {} at {:#010x} ({})",
        start.kind,
        start.pc & !1,
        if start.pc & 1 == 1 { "Thumb" } else { "ARM" }
    );
    let result = objects::wire::run_loads()
        .and_then(|_| iphone_32bit::run_initializers(uc, &program, &start))
        .and_then(|count| {
            crate::log!("32-bit start-up functions run: {count}");
            runtime::start_guest(uc, start.pc, &start.registers, start.sp)
        });
    let fallbacks = translator::fallback_count();
    let called = iphone_32bit::missing_calls();
    if !called.is_empty() {
        crate::log!(
            "32-bit functions called that nothing provides yet: {}",
            called.join(" ")
        );
    }
    crate::log!("translator fallbacks: {fallbacks}");
    if let Some(code) = uc.get_data().exit_code {
        crate::log!("32-bit program called exit({code})");
        return Ok(());
    }
    match result {
        Ok(value) => {
            crate::log!("32-bit program returned {}", value as u32 as i32);
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn env_on(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.is_empty() && value != "0")
}
