//! Core Apple C library stand-ins: math, memory, C++ guards, formatting, and character tables.
//!
//! Used by `super::register`, `super::{extra, io, net}`, `crate::loader::cxx`, `crate::fw`
//! (via `variadic!` and `parking::Reentrant`), and `crate::iphone_32bit::regex`. Uses
//! `crate::loader::{report, symbols, varargs}`, `super::{extra, host, io}`, and host `libc`.
//!
//! Main parts, in order: `variadic!` trampoline macro, the submodules (one per job: maths,
//! text, random numbers, regular expressions and so on), `parking::Reentrant`, `register`,
//! and `div`, the pattern fill, `memset_s`, `strcat` check and C++ guard entry points.

macro_rules! variadic {
    ($tramp:ident, $fixed:literal, $target:ident) => {
        std::arch::global_asm!(
            concat!(".globl ", stringify!($tramp)),
            ".p2align 2",
            concat!(stringify!($tramp), ":"),
            concat!("mov x", $fixed, ", sp"),
            concat!("b ", stringify!($target)),
        );
        extern "C" {
            fn $tramp();
        }
    };
}
pub(crate) use variadic;

mod availability;
mod checked_buffers;
mod compiler_runtime;
mod error_messages;
mod format;
mod maths;
mod random_numbers;
pub(crate) mod regular_expressions;
mod runes;
mod standard_io;
mod text_functions;
mod time_zones;
mod unique_identifiers;
mod vector_matrices;

pub(crate) use error_messages::error_message;
pub use format::stdout_file;
pub(crate) use runes::maskrune;

use crate::loader::report;
use crate::loader::symbols::{leak, Registry};
use crate::loader::varargs;

/// Apple's `RSIZE_MAX`: a bigger size is taken for a negative number gone wrong.
const RSIZE_MAX: usize = usize::MAX >> 1;

extern "C" {
    fn acosf(x: f32) -> f32;
    fn asinf(x: f32) -> f32;
    fn atan2f(y: f32, x: f32) -> f32;
    fn atanf(x: f32) -> f32;
    fn cosf(x: f32) -> f32;
    fn exp2f(x: f32) -> f32;
    fn expf(x: f32) -> f32;
    fn fmod(x: f64, y: f64) -> f64;
    fn fmodf(x: f32, y: f32) -> f32;
    fn frexp(x: f64, exponent: *mut i32) -> f64;
    fn ldexp(x: f64, exponent: i32) -> f64;
    fn ldexpf(x: f32, exponent: i32) -> f32;
    fn log10f(x: f32) -> f32;
    fn logf(x: f32) -> f32;
    fn powf(x: f32, y: f32) -> f32;
    fn sinf(x: f32) -> f32;
    fn tanf(x: f32) -> f32;
    fn __cxa_atexit(callback: usize, argument: usize, dso: usize) -> i32;
    fn wcscat(first: usize, second: usize) -> usize;
    fn wcschr(text: usize, character: i32) -> usize;
    fn wcscmp(first: usize, second: usize) -> i32;
    fn wcscpy(first: usize, second: usize) -> usize;
    fn wcslen(text: usize) -> usize;
    fn wcsncmp(first: usize, second: usize, limit: usize) -> i32;
    fn wcsncpy(first: usize, second: usize, limit: usize) -> usize;
    fn wcsrchr(text: usize, character: i32) -> usize;
    fn wcsstr(first: usize, second: usize) -> usize;
    fn wcstod(text: usize, end: usize) -> f64;
    fn wcstoul(text: usize, end: usize, base: i32) -> u64;
    fn wcstoull(text: usize, end: usize, base: i32) -> u64;
    fn wcstol(text: usize, end: usize, base: i32) -> i64;
    fn wcstoll(text: usize, end: usize, base: i32) -> i64;
    fn wcstof(text: usize, end: usize) -> f32;
    fn wcsncat(first: usize, second: usize, limit: usize) -> usize;
    fn wcsspn(first: usize, second: usize) -> usize;
    fn wcscspn(first: usize, second: usize) -> usize;
    fn wcspbrk(first: usize, second: usize) -> usize;
    fn wcsnlen(text: usize, limit: usize) -> usize;
    fn wmemcpy(first: usize, second: usize, count: usize) -> usize;
    fn wmemset(first: usize, character: u32, count: usize) -> usize;
    fn wmemmove(first: usize, second: usize, count: usize) -> usize;
    fn wmemcmp(first: usize, second: usize, count: usize) -> i32;
}

#[repr(C)]
struct SinCos {
    sin: f32,
    cos: f32,
}

#[repr(C)]
struct DivResult {
    quotient: i32,
    remainder: i32,
}

// C++ one-time static set-up guards (64-bit guard word, first byte = done).
static GUARD_HELD: parking::Reentrant = parking::Reentrant::new();

pub mod parking {
    use std::sync::{Condvar, Mutex};

    /// A lock the same thread may take again (C++ guards can nest).
    pub struct Reentrant {
        state: Mutex<(u64, u32)>,
        wake: Condvar,
    }

    impl Default for Reentrant {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Reentrant {
        pub const fn new() -> Self {
            Reentrant {
                state: Mutex::new((0, 0)),
                wake: Condvar::new(),
            }
        }

        pub fn enter(&self) {
            let me = unsafe { libc::pthread_self() } as u64;
            let mut state = self.state.lock().unwrap();
            while state.1 > 0 && state.0 != me {
                state = self.wake.wait(state).unwrap();
            }
            state.0 = me;
            state.1 += 1;
        }

        pub fn exit(&self) {
            let mut state = self.state.lock().unwrap();
            state.1 -= 1;
            if state.1 == 0 {
                state.0 = 0;
                self.wake.notify_all();
            }
        }
    }
}

/// Whether a `_chk` call would write past the room the compiler knew about.
pub(crate) fn overflows(needed: usize, room: usize) -> bool {
    needed > room
}

/// Apple's __chk_fail_overflow: the game is stopped, as Apple aborts it.
pub(crate) fn stop_overflow(what: &str, needed: usize, room: usize) -> ! {
    crate::log!("STOP: the game overflowed a buffer ({what} needs {needed} bytes, room {room})");
    report::finish(1);
}

pub fn register(registry: &mut Registry) {
    macro_rules! same {
        ($($name:ident),* $(,)?) => { $( registry.function(stringify!($name), libc::$name as usize); )* };
    }
    same!(
        memcpy,
        memmove,
        memset,
        memcmp,
        strlen,
        strcmp,
        strncmp,
        strcpy,
        strncpy,
        strcat,
        strchr,
        strrchr,
        strdup,
        strcasecmp,
        strtod,
        strtol,
        strtoull,
        atoi,
        qsort,
        abort,
        exit,
        getpid,
        sched_yield,
        time,
        difftime,
        mktime,
        gmtime,
        gmtime_r,
        localtime_r,
        strstr,
        strncasecmp,
        strtoul,
        strtoll,
        atof,
        atol,
        memchr,
        strcspn,
        strspn,
        strpbrk
    );
    registry.function("rand", super::host::rand as usize);
    registry.function("srand", super::host::srand as usize);
    registry.function("div", integer_div as usize);
    registry.function("bzero", libc_bzero as usize);
    registry.function("memset_s", memset_secure as usize);
    registry.function("acosf", acosf as usize);
    registry.function("asinf", asinf as usize);
    registry.function("atan2f", atan2f as usize);
    registry.function("atanf", atanf as usize);
    registry.function("cosf", cosf as usize);
    registry.function("exp2f", exp2f as usize);
    registry.function("expf", expf as usize);
    registry.function("fmod", fmod as usize);
    registry.function("fmodf", fmodf as usize);
    registry.function("frexp", frexp as usize);
    registry.function("ldexp", ldexp as usize);
    registry.function("ldexpf", ldexpf as usize);
    registry.function("log10f", log10f as usize);
    registry.function("logf", logf as usize);
    registry.function("powf", powf as usize);
    registry.function("sinf", sinf as usize);
    registry.function("tanf", tanf as usize);
    macro_rules! wide {
        ($($name:ident),* $(,)?) => { $( registry.function(stringify!($name), $name as usize); )* };
    }
    wide!(
        wcscat, wcschr, wcscmp, wcscpy, wcslen, wcsncmp, wcsncpy, wcsrchr, wcsstr, wcstod, wcstoul, wcstoull, wcstol,
        wcstoll, wcstof, wcsncat, wcsspn, wcscspn, wcspbrk, wcsnlen, wmemcpy, wmemset, wmemmove, wmemcmp
    );
    // These depend on the character set, so they run in the game's LC_CTYPE.
    macro_rules! in_guest_ctype {
        ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty),* $(,)?) => {
            $(
                extern "C" fn $name($($arg: $ty),*) -> $ret {
                    crate::apple_system::extra::with_guest_ctype(|| unsafe { host::$name($($arg),*) })
                }
                registry.function(stringify!($name), $name as usize);
            )*
        };
    }
    mod host {
        extern "C" {
            pub fn towlower(character: u32) -> u32;
            pub fn towupper(character: u32) -> u32;
            pub fn iswspace(character: u32) -> i32;
            pub fn iswalpha(character: u32) -> i32;
            pub fn iswdigit(character: u32) -> i32;
            pub fn iswalnum(character: u32) -> i32;
            pub fn iswupper(character: u32) -> i32;
            pub fn iswlower(character: u32) -> i32;
            pub fn iswpunct(character: u32) -> i32;
            pub fn wcscasecmp(first: usize, second: usize) -> i32;
            pub fn wcsncasecmp(first: usize, second: usize, limit: usize) -> i32;
        }
    }
    in_guest_ctype!(
        towlower(character: u32) -> u32,
        towupper(character: u32) -> u32,
        iswspace(character: u32) -> i32,
        iswalpha(character: u32) -> i32,
        iswdigit(character: u32) -> i32,
        iswalnum(character: u32) -> i32,
        iswupper(character: u32) -> i32,
        iswlower(character: u32) -> i32,
        iswpunct(character: u32) -> i32,
        wcscasecmp(first: usize, second: usize) -> i32,
        wcsncasecmp(first: usize, second: usize, limit: usize) -> i32,
    );
    registry.function("__sincosf_stret", sincosf_stret as usize);
    registry.function("memset_pattern4", memset_pattern4 as usize);
    registry.function("memset_pattern16", memset_pattern16 as usize);
    registry.function("__strcat_chk", strcat_chk as usize);
    registry.function("__stack_chk_fail", stack_chk_fail as usize);
    registry.function("__assert_rtn", assert_rtn as usize);
    registry.function("__cxa_pure_virtual", cxa_pure_virtual as usize);
    registry.function("_Unwind_Resume", unwind_resume as usize);
    registry.function("__gxx_personality_v0", unwind_resume as usize);
    registry.function("__cxa_atexit", cxa_atexit as usize);
    registry.function("__cxa_guard_acquire", cxa_guard_acquire as usize);
    registry.function("__cxa_guard_release", cxa_guard_release as usize);
    registry.function("__cxa_guard_abort", cxa_guard_abort as usize);
    registry.function("arc4random", arc4random as usize);
    let mut guard = 0u64;
    unsafe { libc::getrandom(&mut guard as *mut u64 as *mut _, 8, 0) };
    registry.data("__stack_chk_guard", leak(guard));
    format::register(registry);
    runes::register(registry);
    maths::register(registry);
    compiler_runtime::register(registry);
    vector_matrices::register(registry);
    random_numbers::register(registry);
    text_functions::register(registry);
    standard_io::register(registry);
    error_messages::register(registry);
    checked_buffers::register(registry);
    time_zones::register(registry);
    unique_identifiers::register(registry);
    regular_expressions::register(registry);
    availability::register(registry);
}

extern "C" fn sincosf_stret(x: f32) -> SinCos {
    SinCos {
        sin: x.sin(),
        cos: x.cos(),
    }
}

/// C `div`: returns quotient and remainder packed as two 32-bit integers in `x0`.
extern "C" fn integer_div(numerator: i32, denominator: i32) -> DivResult {
    if denominator == 0 {
        return DivResult {
            quotient: 0,
            remainder: numerator,
        };
    }
    DivResult {
        quotient: numerator.wrapping_div(denominator),
        remainder: numerator.wrapping_rem(denominator),
    }
}

extern "C" fn memset_pattern4(destination: *mut u8, pattern: *const u8, length: usize) {
    unsafe { fill_with_pattern(destination, pattern, 4, length) };
}

extern "C" fn memset_pattern16(destination: *mut u8, pattern: *const u8, length: usize) {
    unsafe { fill_with_pattern(destination, pattern, 16, length) };
}

/// Repeats a pattern of `period` bytes over `length` bytes.
unsafe fn fill_with_pattern(destination: *mut u8, pattern: *const u8, period: usize, length: usize) {
    for i in 0..length {
        *destination.add(i) = *pattern.add(i % period);
    }
}

/// C11 `memset_s`, as Apple's: returns an Apple error number (errno is not set).
/// A count that does not fit still fills the whole buffer before the error.
extern "C" fn memset_secure(destination: *mut u8, room: usize, byte: i32, mut count: usize) -> i32 {
    if destination.is_null() {
        return super::io::apple_errno(libc::EINVAL);
    }
    if room > RSIZE_MAX {
        return super::io::apple_errno(libc::E2BIG);
    }
    let mut error = 0;
    if count > RSIZE_MAX {
        error = super::io::apple_errno(libc::E2BIG);
        count = room;
    }
    if count > room {
        error = super::io::apple_errno(libc::EOVERFLOW);
        count = room;
    }
    unsafe { std::ptr::write_bytes(destination, byte as u8, count) };
    error
}

extern "C" fn strcat_chk(
    destination: *mut libc::c_char,
    source: *const libc::c_char,
    room: usize,
) -> *mut libc::c_char {
    unsafe {
        let needed = libc::strlen(destination) + libc::strlen(source) + 1;
        if overflows(needed, room) {
            stop_overflow("strcat", needed, room);
        }
        libc::strcat(destination, source)
    }
}

extern "C" fn stack_chk_fail() -> ! {
    crate::log!("STOP: the game found its stack damaged (stack check failed)");
    report::finish(1);
}

extern "C" fn assert_rtn(
    function: *const libc::c_char,
    file: *const libc::c_char,
    line: i32,
    expression: *const libc::c_char,
) -> ! {
    unsafe {
        crate::log!(
            "STOP: game assertion failed: {} in {} ({}:{line})",
            String::from_utf8_lossy(varargs::null_terminated_bytes(expression)),
            String::from_utf8_lossy(varargs::null_terminated_bytes(function)),
            String::from_utf8_lossy(varargs::null_terminated_bytes(file))
        );
    }
    report::finish(1);
}

extern "C" fn cxa_pure_virtual() -> ! {
    crate::log!("STOP: the game called an unfinished C++ method (pure virtual)");
    report::finish(1);
}

extern "C" fn unwind_resume() -> ! {
    crate::log!("STOP: a C++ exception is passing through (not supported yet)");
    report::finish(1);
}

extern "C" fn cxa_atexit(callback: usize, argument: usize, dso: usize) -> i32 {
    unsafe { __cxa_atexit(callback, argument, dso) }
}

fn guard_byte(guard: *mut u8) -> &'static std::sync::atomic::AtomicU8 {
    unsafe { &*(guard as *const std::sync::atomic::AtomicU8) }
}

extern "C" fn cxa_guard_acquire(guard: *mut u8) -> i32 {
    use std::sync::atomic::Ordering;
    if guard_byte(guard).load(Ordering::Acquire) != 0 {
        return 0;
    }
    GUARD_HELD.enter();
    if guard_byte(guard).load(Ordering::Acquire) != 0 {
        GUARD_HELD.exit();
        return 0;
    }
    1
}

extern "C" fn cxa_guard_release(guard: *mut u8) {
    guard_byte(guard).store(1, std::sync::atomic::Ordering::Release);
    GUARD_HELD.exit();
}

extern "C" fn cxa_guard_abort(_guard: *mut u8) {
    GUARD_HELD.exit();
}

extern "C" fn arc4random() -> u32 {
    let mut value = 0u32;
    unsafe { libc::getrandom(&mut value as *mut u32 as *mut _, 4, 0) };
    value
}

extern "C" fn libc_bzero(destination: *mut u8, count: usize) {
    unsafe { std::ptr::write_bytes(destination, 0, count) };
}
