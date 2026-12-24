//! Connects the newer C++ library (libc++, `ios/libcxx64`) to Apple's C stand-ins and starts it.
//!
//! Used by `super::cxx` (`register`, which also registers libc++'s own names from the joined export
//! table). Uses `super::{cxx_newer_fallbacks, report, symbols}` and the tables `ios/libcxx64/build.sh`
//! makes: each C function libc++ calls has a slot that a jump goes through, filled here with the
//! stand-in the game itself would reach.
//!
//! Main parts, in order: the table's row, `prepare` and the stop for a function nothing provides.

use std::ffi::{c_char, c_void, CStr};
use std::sync::Once;

use super::symbols::Registry;

#[repr(C)]
struct Import {
    name: *const c_char,
    /// A function's jump target, or a variable libc++ reads.
    slot: *mut c_void,
    /// 0 for a function; a variable's size in bytes.
    data_size: usize,
}

extern "C" {
    static gamebridge_apple_imports: [Import; 0];
    /// Runs libc++'s static constructors (std::cout and the classic locale among them).
    fn gamebridge_apple_start();
}

/// Fills libc++'s slots from `registry` and runs its constructors, once. The C stand-ins must be
/// registered before this is called.
pub fn prepare(registry: &Registry) {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| unsafe {
        let mut row = gamebridge_apple_imports.as_ptr();
        while !(*row).name.is_null() {
            let name = CStr::from_ptr((*row).name).to_str().unwrap();
            let size = (*row).data_size;
            let found = registry
                .get(name)
                .map(|entry| entry.0)
                .or_else(|| super::cxx_newer_fallbacks::fallback(registry, name));
            match found {
                Some(address) if size == 0 => *((*row).slot as *mut usize) = address,
                Some(address) => std::ptr::copy_nonoverlapping(address as *const u8, (*row).slot as *mut u8, size),
                None => {
                    crate::log!("C++ library: nothing provides the C name {name}");
                    if size == 0 {
                        *((*row).slot as *mut usize) = missing as *const () as usize;
                    }
                }
            }
            row = row.add(1);
        }
        gamebridge_apple_start();
    });
}

extern "C" fn missing() -> ! {
    crate::log!("STOP: the C++ library called a C function Game Bridge lacks (named at startup)");
    super::report::finish(1);
}
