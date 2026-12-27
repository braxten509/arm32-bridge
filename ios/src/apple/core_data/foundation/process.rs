//! `NSLog`, uncaught exception handler registration, and `NSProcessInfo` stand-in.
//!
//! Used by `super::register` and `crate::apple::core_data::exception` (via
//! `NSGetUncaughtExceptionHandler` and `UNCAUGHT_EXCEPTION_HANDLER`). Uses
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, `crate::apple_system::{libc::variadic, phone_models}`, `crate::loader`, and `libc`.
//!
//! Main parts, in order: process metadata constants and globals, `register`, `NSLog` / uncaught
//! exception handler functions, and `NSProcessInfo` Objective-C method handlers.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::apple::core_data::{collections, string, system_version};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::phone_models;
use crate::loader;
use crate::loader::symbols::Registry;

const PROCESS_INFO_INSTANCE_SIZE: usize = 8;
const NS_MACH_OPERATING_SYSTEM: usize = 5;
const UNIQUE_ID_BYTES: usize = 16;
const NANOSECONDS_PER_SECOND: f64 = 1e9;

/// Function address installed via `NSSetUncaughtExceptionHandler` (`0` means none).
pub static UNCAUGHT_EXCEPTION_HANDLER: AtomicUsize = AtomicUsize::new(0);

static PROCESS_INFO: OnceLock<Id> = OnceLock::new();

/// C ABI layout of Foundation's `NSOperatingSystemVersion`.
#[repr(C)]
#[derive(Clone, Copy)]
struct OperatingSystemVersion {
    major: isize,
    minor: isize,
    patch: isize,
}

/// Registers `NSLog`, `NSLogv`, uncaught-exception handler C functions, and `NSProcessInfo`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("NSLog", ios_nslog as usize);
    registry.function("NSLogv", nslogv as usize);
    registry.function("NSSetUncaughtExceptionHandler", set_uncaught_exception_handler as usize);
    registry.function("NSGetUncaughtExceptionHandler", get_uncaught_exception_handler as usize);

    let process = define_class("NSProcessInfo", "NSObject", PROCESS_INFO_INSTANCE_SIZE);
    class_methods(process, &[("processInfo", process_info as usize)]);
    methods(
        process,
        &[
            ("arguments", process_arguments as usize),
            ("environment", process_environment as usize),
            ("processName", process_name as usize),
            ("physicalMemory", process_physical_memory as usize),
            ("processorCount", process_processor_count as usize),
            ("activeProcessorCount", process_processor_count as usize),
            ("operatingSystemVersionString", process_os_version_string as usize),
            ("operatingSystemVersion", process_operating_system_version as usize),
            (
                "isOperatingSystemAtLeastVersion:",
                process_is_operating_system_at_least_version as usize,
            ),
            ("operatingSystem", process_operating_system as usize),
            ("systemUptime", process_system_uptime as usize),
            ("processIdentifier", process_identifier as usize),
            ("globallyUniqueString", process_globally_unique as usize),
            // `NSProcessInfoThermalStateNominal`.
            ("thermalState", stubs::return_nil as usize),
            ("isLowPowerModeEnabled", stubs::return_false as usize),
            ("isMacCatalystApp", stubs::return_false as usize),
            ("isiOSAppOnMac", stubs::return_false as usize),
            ("beginActivityWithOptions:reason:", process_begin_activity as usize),
            ("endActivity:", stubs::ignore_object as usize),
        ],
    );
}

/// A token for work that must not be interrupted; nothing here interrupts it.
extern "C" fn process_begin_activity(_this: Id, _: Sel, _options: u64, _reason: Id) -> Id {
    runtime::alloc_instance(runtime::class_named("NSObject"))
}

crate::apple_system::libc::variadic!(ios_nslog, 1, ios_nslog_impl);

#[no_mangle]
extern "C" fn ios_nslog_impl(format: Id, varargs: *const u64) {
    crate::log!("NSLog: {}", string::format_object(format, varargs));
}

extern "C" fn nslogv(format: Id, varargs: *const u64) {
    ios_nslog_impl(format, varargs);
}

extern "C" fn set_uncaught_exception_handler(handler: usize) {
    UNCAUGHT_EXCEPTION_HANDLER.store(handler, Ordering::SeqCst);
}

extern "C" fn get_uncaught_exception_handler() -> usize {
    UNCAUGHT_EXCEPTION_HANDLER.load(Ordering::SeqCst)
}

extern "C" fn process_info(_: Class, _: Sel) -> Id {
    *PROCESS_INFO.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSProcessInfo")))
}

extern "C" fn process_arguments(_this: Id, _: Sel) -> Id {
    collections::array_from(&[string::hand_out(&loader::program_path())])
}

extern "C" fn process_environment(_this: Id, _: Sel) -> Id {
    let texts: Vec<(Id, Id)> = crate::apple_system::extra::environment_texts()
        .iter()
        .map(|(name, value)| (string::hand_out(name), string::hand_out(value)))
        .collect();
    collections::dictionary_from(&texts)
}

extern "C" fn process_name(_this: Id, _: Sel) -> Id {
    let path = &loader::program_path();
    string::make(path.rsplit('/').next().unwrap_or("game"))
}

extern "C" fn process_physical_memory(_this: Id, _: Sel) -> u64 {
    phone_models::memory_bytes()
}

extern "C" fn process_processor_count(_this: Id, _: Sel) -> usize {
    phone_models::processors()
}

extern "C" fn process_os_version_string(_this: Id, _: Sel) -> Id {
    string::make(&format!(
        "Version {} (Build {})",
        system_version::version_string(),
        system_version::build_version()
    ))
}

extern "C" fn process_operating_system_version(_this: Id, _: Sel) -> OperatingSystemVersion {
    let (major, minor, patch) = system_version::parsed_version();
    OperatingSystemVersion { major, minor, patch }
}

extern "C" fn process_is_operating_system_at_least_version(_this: Id, _: Sel, wanted: OperatingSystemVersion) -> bool {
    system_version::parsed_version() >= (wanted.major, wanted.minor, wanted.patch)
}

/// Returns `NSMACHOperatingSystem` (`5`), matching iOS.
extern "C" fn process_operating_system(_this: Id, _: Sel) -> usize {
    NS_MACH_OPERATING_SYSTEM
}

extern "C" fn process_system_uptime(_this: Id, _: Sel) -> f64 {
    let mut timestamp = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timestamp) };
    timestamp.tv_sec as f64 + timestamp.tv_nsec as f64 / NANOSECONDS_PER_SECOND
}

extern "C" fn process_identifier(_this: Id, _: Sel) -> i32 {
    unsafe { libc::getpid() }
}

extern "C" fn process_globally_unique(_this: Id, _: Sel) -> Id {
    let mut bytes = [0u8; UNIQUE_ID_BYTES];
    unsafe { libc::getrandom(bytes.as_mut_ptr() as *mut _, UNIQUE_ID_BYTES, 0) };
    string::make(&bytes.iter().map(|byte| format!("{byte:02X}")).collect::<String>())
}
