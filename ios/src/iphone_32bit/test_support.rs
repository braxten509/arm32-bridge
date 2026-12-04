//! Shared test harness for 32-bit iPhone adapter unit tests.
//!
//! Used by `darwin_abi_tests`, `exceptions_and_dispatch_tests`, `net_tests`,
//! `runtime_libraries_tests`, `sqlite_and_dispatch_tests`, `system_tests`, and `apple/` tests
//! (via `super::tests`). Uses `arm32_bridge::{engine::{memory, runtime}, iphone_32bit}` and
//! `crate::loader::run`.
//!
//! Main parts, in order: one-time environment setup and data-heap guard, guest memory helpers,
//! direct handler/stub call runners, and C++ runtime / polling helpers.

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use arm32_bridge::engine::memory;
use arm32_bridge::engine::runtime::{self, mem, Args, GuestCpu};
use arm32_bridge::iphone_32bit;

use crate::apple::core_data::data::HeapHeld;
use crate::loader::run;

const POLL_ATTEMPTS: usize = 200;
const POLL_INTERVAL_MS: u64 = 10;

/// Registers the 64-bit host symbols and 32-bit stand-ins once across every 32-bit test module.
pub(crate) fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let _ = runtime::set_platform(&iphone_32bit::APPLE32);
        super::register_all();
        runtime::init(false);
    });
}

/// Routes host `NSData` bytes through guest memory while held, serialized across tests.
pub(crate) fn guest_data_bytes() -> (HeapHeld, MutexGuard<'static, ()>) {
    static SERIAL: Mutex<()> = Mutex::new(());
    setup();
    let serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    (super::apple::keep_data_bytes_in_guest_memory(), serial)
}

/// Allocates `size` bytes from the guest malloc heap after ensuring test setup has run.
pub(crate) fn alloc(size: u32) -> u32 {
    setup();
    super::alloc(size)
}

/// Allocates a null-terminated copy of `text` on the guest malloc heap.
pub(crate) fn cstring(text: &str) -> u32 {
    setup();
    super::cstring(text)
}

/// Allocates a guest array initialized with `values`.
pub(crate) fn words(values: &[u32]) -> u32 {
    let at = alloc(values.len() as u32 * 4);
    for (i, value) in values.iter().enumerate() {
        mem().write_u32(at + i as u32 * 4, *value);
    }
    at
}

/// Reads three consecutive 32-bit words from guest memory starting at `at`.
pub(crate) fn three_words(at: u32) -> (u32, u32, u32) {
    (mem().read_u32(at), mem().read_u32(at + 4), mem().read_u32(at + 8))
}

/// Calls registered 32-bit handler `name` with `r0-r3` and stack words, returning `(r0, r1)`.
pub(crate) fn call(name: &str, registers: [u32; 4], stack: &[u32]) -> (u32, u32) {
    setup();
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let sp = alloc(64 + stack.len() as u32 * 4);
    for (i, word) in stack.iter().enumerate() {
        mem().write_u32(sp + i as u32 * 4, *word);
    }
    let handler = iphone_32bit::function(name).unwrap_or_else(|| panic!("{name} is not registered"));
    uc.get_data_mut().current_call = Box::leak(name.to_string().into_boxed_str());
    let result = handler(uc, &mut Args::new(registers, sp));
    runtime::write_result(uc, result);
    (uc.reg(0), uc.reg(1))
}

/// Calls the translator stub for `name` as translated code would, keeping its registered name.
pub(crate) fn call_stub(name: &str, registers: [u32; 4], stack: &[u32]) -> (u32, u32) {
    setup();
    let address = runtime::stub_for(name);
    let stub = runtime::stub((address - memory::stub_base()) / 8).unwrap();
    let sp = alloc(64 + stack.len() as u32 * 4);
    for (i, word) in stack.iter().enumerate() {
        mem().write_u32(sp + i as u32 * 4, *word);
    }
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    uc.get_data_mut().current_call = stub.name;
    let result = stub.handler.unwrap()(uc, &mut Args::new(registers, sp));
    runtime::write_result(uc, result);
    (uc.reg(0), uc.reg(1))
}

/// Returns the guest thread's current Darwin errno value.
pub(crate) fn errno() -> u32 {
    let (slot, _) = call("__error", [0; 4], &[]);
    mem().read_u32(slot)
}

/// Loads the embedded Apple-ABI C++ runtime and Objective-C exception hooks once (call outside GIL).
pub(crate) fn cxx() {
    setup();
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _gil = runtime::hold_gil();
        let uc = runtime::engine();
        super::open_cxx_library(uc).expect("the C++ runtime loads");
        super::objects::exceptions::setup(uc).expect("Objective-C exceptions set up");
    });
}

/// Returns the guest address of exported library symbol `name`, panicking if missing.
pub(crate) fn guest_export(name: &str) -> u32 {
    *runtime::shared()
        .guest_exports
        .get(name)
        .unwrap_or_else(|| panic!("no guest export {name}"))
}

/// Resolves `name` the way program loading does: guest library exports first, then stand-ins.
pub(crate) fn program_import(name: &str) -> u32 {
    let export = runtime::shared().guest_exports.get(name).copied();
    export.unwrap_or_else(|| {
        assert!(iphone_32bit::provides_function(name), "nothing provides {name}");
        runtime::stub_for(name)
    })
}

/// Polls `done` every 10 ms for up to 2 seconds and reports whether it became true.
pub(crate) fn soon(done: impl Fn() -> bool) -> bool {
    for _ in 0..POLL_ATTEMPTS {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
    }
    done()
}
