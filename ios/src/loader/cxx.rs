//! Bridges Apple's GNU libstdc++ (`libstdc++.6`) runtime and C++/Objective-C exception unwinder.
//!
//! Used by `super::run` (to register C++ runtime exports) and `super::load` (`add_image` hands
//! loaded unwind tables to the unwinder). Uses `super::{load, report, symbols}`, `crate::apple_objects`,
//! `crate::apple_system`, and the static library built by `ios/build.rs` from `ios/cxxrt/` with the
//! newer libc++ (`ios/libcxx64/`) in the same object; `super::cxx_newer` starts that one.
//!
//! Main parts, in order: `Export` table declaration, `exports` / `register` / `address` / `add_image`,
//! C callbacks from `ios/cxxrt/` (`maskrune`, `fopen`, unwind hooks, Objective-C exception hooks),
//! and unit tests for `std::string`, `ostringstream`, and real ARM64 throw/catch.

use std::ffi::{c_char, c_void, CStr};

use super::load::Loaded;
use super::symbols::Registry;

#[repr(C)]
struct Export {
    name: *const c_char,
    address: *const c_void,
    data: i32,
}

extern "C" {
    static gamebridge_cxxrt_exports: [Export; 0];
}

/// Every runtime name, as (Apple name without its leading "_", address, is data).
pub fn exports() -> Vec<(&'static str, usize, bool)> {
    let mut list = Vec::new();
    unsafe {
        let mut row = gamebridge_cxxrt_exports.as_ptr();
        while !(*row).name.is_null() {
            let name = CStr::from_ptr((*row).name).to_str().unwrap();
            list.push((name, (*row).address as usize, (*row).data != 0));
            row = row.add(1);
        }
    }
    list
}

pub fn register(registry: &mut Registry) {
    for (name, address, data) in exports() {
        if keep_existing(name) && registry.get(name).is_some() {
            continue;
        }
        if data {
            registry.data(name, address);
        } else {
            registry.function(name, address);
        }
    }
    super::cxx_newer::prepare(registry);
}

/// Address of a runtime name (for tests and for code here that calls it).
pub fn address(name: &str) -> Option<usize> {
    exports().into_iter().find(|entry| entry.0 == name).map(|entry| entry.1)
}

/// Tells the unwinder where a loaded game image's code and unwind tables are.
pub fn add_image(loaded: &Loaded) {
    extern "C" {
        fn gamebridge_unwind_add_image(
            header: usize,
            start: usize,
            end: usize,
            unwind_info: usize,
            unwind_info_size: usize,
            eh_frame: usize,
            eh_frame_size: usize,
        ) -> i32;
    }
    let image = &loaded.image;
    let base = image.base_address();
    let place = |segment: &str, name: &str| {
        image
            .section(segment, name)
            .map(|section| ((section.address - base) as usize + loaded.start, section.size as usize))
            .unwrap_or((0, 0))
    };
    let (unwind_info, unwind_info_size) = place("__TEXT", "__unwind_info");
    let (eh_frame, eh_frame_size) = place("__TEXT", "__eh_frame");
    let result = unsafe {
        gamebridge_unwind_add_image(
            loaded.start,
            loaded.start,
            loaded.end,
            unwind_info,
            unwind_info_size,
            eh_frame,
            eh_frame_size,
        )
    };
    if result != 0 {
        crate::log!("C++ exceptions: too many images; this one's frames can't be unwound");
    }
}

/// Names libSystem already provides with its own behaviour (logging guards,
/// atexit, the "unfinished method" stop); those stay.
fn keep_existing(name: &str) -> bool {
    matches!(
        name,
        "__cxa_guard_acquire" | "__cxa_guard_release" | "__cxa_guard_abort" | "__cxa_pure_virtual"
    )
}

// ----- What the runtime asks of Game Bridge -----

/// Apple's character classes, from the same table as the game's own ctype calls.
#[no_mangle]
extern "C" fn gamebridge_cxx_maskrune(character: i32, mask: u64) -> u64 {
    crate::apple_system::libc::maskrune(character, mask)
}

/// File streams open the game's paths the way its fopen does (raw host `FILE` for libstdc++).
#[no_mangle]
extern "C" fn gamebridge_cxx_fopen(path: *const c_char, mode: *const c_char) -> *mut libc::FILE {
    crate::apple_system::io::host_fopen(path, mode)
}

/// The unwinder's own consistency checks (GCC's gcc_assert) failed.
#[no_mangle]
extern "C" fn gamebridge_cxx_unwind_fault(line: i32) -> ! {
    crate::log!("STOP: the C++ exception unwinder found inconsistent unwind data (unwind-dw2.c check at line {line})");
    super::report::finish(1);
}

/// A C++ exception's search for a handler ended at the frame returning to
/// `pc`: the end of the stack, or code that is neither the game's nor the
/// C++ runtime's (it is not unwound). std::terminate follows.
#[no_mangle]
extern "C" fn gamebridge_cxx_unwind_stopped(pc: usize) {
    crate::log!(
        "C++ exception: no handler found up to {}",
        super::load::describe_address(pc)
    );
}

// ----- Objective-C exceptions (ios/cxxrt/glue/objc_eh.cc) -----

/// Whether a `@catch` of the class named `class_name` takes `object` (`objc_setExceptionMatcher`).
#[no_mangle]
extern "C" fn gamebridge_objc_is_kind_of(object: usize, class_name: *const c_char) -> i32 {
    let name = unsafe { CStr::from_ptr(class_name) }.to_string_lossy();
    let Some(class) = crate::apple_objects::runtime::existing_class(&name, false) else {
        return 0;
    };
    i32::from(crate::apple_objects::hooks::catches(class, object))
}

/// What a thrown `object` becomes (`objc_setExceptionPreprocessor`).
#[no_mangle]
extern "C" fn gamebridge_objc_preprocess(object: usize) -> usize {
    crate::apple_objects::hooks::preprocess(object)
}

/// The class name of a thrown object (the exception's type name), kept for the rest of the run.
#[no_mangle]
extern "C" fn gamebridge_objc_class_name(object: usize) -> *const c_char {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static NAMES: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
    let class = if object == 0 {
        0
    } else {
        crate::apple_objects::runtime::lock().class_of(object)
    };
    let mut names = NAMES.lock().unwrap();
    let map = names.get_or_insert_with(HashMap::new);
    *map.entry(class).or_insert_with(|| {
        let name = if class == 0 {
            "nil".to_string()
        } else {
            crate::apple_objects::runtime::lock().class_name(class)
        };
        super::symbols::leak_cstr(&name)
    }) as *const c_char
}

/// An Objective-C exception nobody caught: the app ends, as on an iPhone.
#[no_mangle]
extern "C" fn gamebridge_objc_uncaught(object: usize) -> ! {
    crate::apple::core_data::exception::uncaught(object)
}

/// std::terminate (an exception nobody catches, or a throw out of a
/// destructor or a no-throw function): on an iPhone the app ends here.
#[no_mangle]
extern "C" fn gamebridge_cxx_terminate(type_name: *const c_char, what: *const c_char) -> ! {
    let text = |pointer: *const c_char| unsafe {
        (!pointer.is_null()).then(|| CStr::from_ptr(pointer).to_string_lossy().into_owned())
    };
    match (text(type_name), text(what)) {
        (Some(name), Some(what)) => crate::log!("STOP: C++ terminate: uncaught exception of type {name}: {what}"),
        (Some(name), None) => crate::log!("STOP: C++ terminate: uncaught exception of type {name}"),
        _ => crate::log!("STOP: C++ terminate called without an active exception"),
    }
    super::report::finish(1);
}

#[cfg(feature = "own_tests")]
mod tests {
    use std::ffi::c_void;

    use super::address;

    fn function<T: Copy>(name: &str) -> T {
        let at = address(name).unwrap_or_else(|| panic!("{name} is not in the runtime"));
        assert_eq!(std::mem::size_of::<T>(), 8);
        unsafe { std::mem::transmute_copy(&at) }
    }

    /// Apple's copy-on-write std::string: a pointer to the characters, with
    /// length, capacity and reference count in the 24 bytes before them;
    /// copies share until one is changed; "" is the shared empty string.
    #[own_test]
    fn strings_have_apples_shared_layout() {
        type Construct = extern "C" fn(*mut usize, *const u8, *const u8);
        type Copy = extern "C" fn(*mut usize, *const usize);
        type Append = extern "C" fn(*mut usize, *const u8, usize) -> *mut usize;
        type Destroy = extern "C" fn(*mut usize);
        let construct: Construct = function("_ZNSsC1EPKcRKSaIcE");
        let copy: Copy = function("_ZNSsC1ERKSs");
        let append: Append = function("_ZNSs6appendEPKcm");
        let destroy: Destroy = function("_ZNSsD1Ev");
        let allocator = 0u8;
        let (mut first, mut second, mut empty) = (0usize, 0usize, 0usize);
        construct(&mut first, c"sword".as_ptr().cast(), &allocator);
        let header = |chars: usize| unsafe { *((chars - 24) as *const [u64; 3]) };
        assert_eq!(unsafe { std::slice::from_raw_parts(first as *const u8, 6) }, b"sword\0");
        assert_eq!(header(first)[0], 5);
        copy(&mut second, &first);
        assert_eq!(second, first, "a copy shares the characters");
        assert_eq!(
            header(first)[2] as u32,
            1,
            "reference count is one more than the owners"
        );
        append(&mut second, b" & shield".as_ptr(), 9);
        assert_ne!(second, first, "changing a shared copy gives it its own characters");
        assert_eq!(
            unsafe { std::slice::from_raw_parts(second as *const u8, 15) },
            b"sword & shield\0"
        );
        assert_eq!(header(first)[0], 5);
        construct(&mut empty, c"".as_ptr().cast(), &allocator);
        assert_eq!(empty, address("_ZNSs4_Rep20_S_empty_rep_storageE").unwrap() + 24);
        destroy(&mut first);
        destroy(&mut second);
        destroy(&mut empty);
    }

    /// An ostringstream formats numbers the way Apple's does and keeps its
    /// characters where a game's inlined code reads them (stringbuf's put area).
    #[own_test]
    fn ostringstream_formats_into_its_buffer() {
        type Construct = extern "C" fn(*mut c_void, u32);
        type PutInt = extern "C" fn(*mut c_void, i32) -> *mut c_void;
        type PutDouble = extern "C" fn(*mut c_void, f64) -> *mut c_void;
        type PutText = extern "C" fn(*mut c_void, *const u8, isize) -> *mut c_void;
        type Destroy = extern "C" fn(*mut c_void);
        let construct: Construct = function("_ZNSt19basic_ostringstreamIcSt11char_traitsIcESaIcEEC1ESt13_Ios_Openmode");
        let put_int: PutInt = function("_ZNSolsEi");
        let put_double: PutDouble = function("_ZNSolsEd");
        let put_text: PutText =
            function("_ZSt16__ostream_insertIcSt11char_traitsIcEERSt13basic_ostreamIT_T0_ES6_PKS3_l");
        let destroy: Destroy = function("_ZNSt19basic_ostringstreamIcSt11char_traitsIcESaIcEED1Ev");
        let mut storage = vec![0u64; 128];
        let stream = storage.as_mut_ptr() as *mut c_void;
        construct(stream, 16); // ios_base::out
        put_int(stream, -42);
        put_text(stream, b" coins, ".as_ptr(), 8);
        put_double(stream, 2.5);
        // The stringbuf follows the ostream's vtable pointer: its own vtable,
        // then eback, gptr, egptr, pbase, pptr, epptr.
        let buffer = unsafe { (stream as *const usize).add(1) };
        let (pbase, pptr) = unsafe { (*buffer.add(4), *buffer.add(5)) };
        let text = unsafe { std::slice::from_raw_parts(pbase as *const u8, pptr - pbase) };
        assert_eq!(text, b"-42 coins, 2.5");
        destroy(stream);
    }

    /// Exercises real throw/catch in compiled ARM64 iPhone code.
    ///
    /// Loads `ios/cxxrt/test/throw_test` (built by `ios/tools/build-cxx-test.sh`)
    /// and verifies compact unwind frames, LSDAs, GOT-bound personality routines,
    /// cleanups, rethrow, and throws inside the C++ runtime.
    ///
    /// Also checks DWARF-only frames (`remember_state`/`restore_state`) and
    /// Objective-C `@catch` matching against game-defined exception subclasses.
    #[own_test]
    fn game_code_throws_and_catches() {
        crate::loader::symbols::with(|registry| {
            crate::apple_objects::register(registry);
            crate::apple_system::register(registry);
            super::register(registry);
        });
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cxxrt/test");
        let loaded = crate::loader::load(folder, &format!("{folder}/throw_test")).expect("load throw_test");
        let call = |name: &str| -> i32 {
            let symbol = loaded
                .image
                .symbols
                .iter()
                .find(|symbol| symbol.name == name)
                .unwrap_or_else(|| panic!("{name}"));
            let target: extern "C" fn() -> i32 =
                unsafe { std::mem::transmute(symbol.address.wrapping_add(loaded.slide) as usize) };
            target()
        };
        assert_eq!(call("_test_catch_by_base"), 207);
        assert_eq!(call("_test_rethrow"), 19);
        assert_eq!(call("_test_runtime_throw"), 1);
        assert_eq!(call("_test_no_throw"), 1);
        assert_eq!(
            call("_test_remembered_state"),
            41,
            "through a DWARF-only frame with remember/restore_state"
        );
        assert_eq!(
            call("_test_failed_throw_not_uncaught"),
            1,
            "uncaught_exception() after a throwing constructor"
        );
        assert_eq!(
            call("_test_objc_own_class"),
            31,
            "@catch (GBTestError*) of a GBTestSubError"
        );
        assert_eq!(call("_test_catch_by_base"), 207, "a second round works the same");
    }
}
