//! Extended Apple C library helpers: math, stdio, strings, environment, locales, and dyld.
//!
//! Used by `super::register`, `super::libc`, `crate::loader::varargs`, and `crate::iphone_32bit`.
//! Uses `super::{host_errno, io, libc, program_arguments, system_information}`,
//! `crate::loader::{symbols, varargs}`, and `crate::apple::core_data::foundation`.
//!
//! Main parts, in order: submodules (`attributes`, `locale`, and tests), double-precision math
//! and stdio wrappers, string and environment helpers, `uname`/`atexit`, and `register`.

mod attributes;
#[cfg(feature = "own_tests")]
mod extra_tests;
mod locale;
mod locale_objects;
mod posix_extras;
mod process_calls;
mod rarer_calls;
mod xattr_flags;

pub(crate) use locale::is_utf8;
pub use locale::with_guest_ctype;
pub use locale_objects::language_text;
pub(crate) use locale_objects::with_locale;
pub(crate) use posix_extras::{bsd_block_sort, ios_vasprintf};
pub(crate) use process_calls::fill_entropy;

use super::program_arguments;
use crate::loader::symbols::{leak_cstr, Registry};
use crate::loader::varargs::{self, Args};
use std::collections::HashMap;
use std::sync::Mutex;

extern "C" {
    fn sin(x: f64) -> f64;
    fn cos(x: f64) -> f64;
    fn tan(x: f64) -> f64;
    fn acos(x: f64) -> f64;
    fn asin(x: f64) -> f64;
    fn atan(x: f64) -> f64;
    fn atan2(y: f64, x: f64) -> f64;
    fn exp(x: f64) -> f64;
    fn exp2(x: f64) -> f64;
    fn log(x: f64) -> f64;
    fn log10(x: f64) -> f64;
    fn pow(x: f64, y: f64) -> f64;
    fn modf(x: f64, whole: *mut f64) -> f64;
    fn modff(x: f32, whole: *mut f32) -> f32;
    fn lrintf(x: f32) -> i64;
    fn log2f(x: f32) -> f32;
    fn strncat(destination: usize, source: usize, count: usize) -> usize;
    fn bsearch(key: usize, base: usize, count: usize, size: usize, compare: usize) -> usize;
    fn clock() -> i64;
    fn localtime(time: usize) -> usize;
    fn strftime(out: usize, size: usize, format: usize, broken_down: usize) -> usize;
    fn getcwd(buffer: usize, size: usize) -> usize;
    fn __cxa_atexit(callback: usize, argument: usize, dso: usize) -> i32;
    fn ios_printf_impl(format: *const libc::c_char, arguments: *const u64) -> i32;
    fn ios_snprintf_impl(
        buffer: *mut libc::c_char,
        size: usize,
        format: *const libc::c_char,
        arguments: *const u64,
    ) -> i32;
}

#[repr(C)]
struct SinCos {
    sin: f64,
    cos: f64,
}

static ENVIRONMENT: Mutex<Option<HashMap<Vec<u8>, usize>>> = Mutex::new(None);

/// uname's sysname, nodename, release, version and machine: the same iPhone
/// the rest of the layer describes (sysctl).
pub fn uname_fields() -> [String; 5] {
    let release = crate::apple::core_data::system_version::darwin_release();
    [
        "Darwin".to_string(),
        "iPhone".to_string(),
        release.clone(),
        format!("Darwin Kernel Version {release}: Sun Mar 29 19:47:37 PDT 2015; root:xnu/RELEASE_ARM64"),
        super::system_information::device_model(),
    ]
}

pub fn register(registry: &mut Registry) {
    macro_rules! host {
        ($($name:ident),* $(,)?) => { $( registry.function(stringify!($name), $name as usize); )* };
    }
    host!(
        sin,
        cos,
        tan,
        acos,
        asin,
        atan,
        atan2,
        exp,
        exp2,
        log,
        log10,
        pow,
        modf,
        modff,
        lrintf,
        log2f,
        strncat,
        bsearch,
        clock,
        localtime,
        strftime,
        getcwd,
        strlcpy,
        bcopy,
        getpagesize
    );
    registry.function("clearerr", super::libc::apple_files::ios_clearerr as usize);
    registry.function("feof", super::libc::apple_files::ios_feof as usize);
    registry.function("ferror", super::libc::apple_files::ios_ferror as usize);
    registry.function("fileno", super::libc::apple_files::ios_fileno as usize);
    registry.function("fputc", super::libc::apple_files::ios_fputc as usize);
    registry.function("getc", super::libc::apple_files::ios_fgetc as usize);
    registry.function("flock", libc::flock as usize);
    registry.function("ftruncate", libc::ftruncate as usize);
    registry.function("__sincos_stret", sincos_stret as usize);
    registry.function("perror", ios_perror as usize);
    registry.function("vprintf", ios_vprintf as usize);
    registry.function("asprintf", ios_asprintf as usize);
    registry.function("__vsnprintf_chk", vsnprintf_chk as usize);
    registry.function("__memcpy_chk", memcpy_chk as usize);
    registry.function("getenv", ios_getenv as usize);
    registry.function("setenv", ios_setenv as usize);
    registry.function("unsetenv", ios_unsetenv as usize);
    registry.function("uname", ios_uname as usize);
    registry.function("atexit", ios_atexit as usize);
    locale::register(registry);
    attributes::register(registry);
    posix_extras::register(registry);
    locale_objects::register(registry);
    process_calls::register(registry);
    rarer_calls::register(registry);
    xattr_flags::register(registry);
}

pub(super) fn set_errno(linux: i32) {
    unsafe { *super::host_errno() = linux };
}

extern "C" fn sincos_stret(x: f64) -> SinCos {
    SinCos {
        sin: x.sin(),
        cos: x.cos(),
    }
}

// ----- stdio -----

/// perror: "text: message" for Apple's current errno, on standard error.
extern "C" fn ios_perror(text: *const libc::c_char) {
    let apple = unsafe { *super::io::error_location() };
    let message =
        super::libc::error_message(apple).map_or_else(|| format!("Unknown error: {apple}"), |text| text.to_string());
    let prefix = if text.is_null() {
        Vec::new()
    } else {
        unsafe { varargs::null_terminated_bytes(text).to_vec() }
    };
    let mut line = prefix;
    if !line.is_empty() {
        line.extend_from_slice(b": ");
    }
    line.extend_from_slice(message.as_bytes());
    line.push(b'\n');
    let stderr = unsafe { *super::io::STDERR_CELL.as_pointer() as *mut super::libc::apple_files::AppleFile };
    if let Some(host) = unsafe { super::libc::apple_files::host_stream(stderr) } {
        unsafe { libc::fwrite(line.as_ptr().cast(), 1, line.len(), host) };
    } else {
        unsafe { libc::write(2, line.as_ptr() as *const _, line.len()) };
    }
}

unsafe extern "C" fn ios_vprintf(format: *const libc::c_char, arguments: *const u64) -> i32 {
    ios_printf_impl(format, arguments)
}

super::libc::variadic!(ios_asprintf, 2, ios_asprintf_impl);

/// asprintf: the formatted text in fresh malloc'd memory.
#[no_mangle]
unsafe extern "C" fn ios_asprintf_impl(out: *mut *mut u8, format: *const libc::c_char, arguments: *const u64) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    let memory = libc::malloc(text.len() + 1) as *mut u8;
    if memory.is_null() {
        *out = std::ptr::null_mut();
        set_errno(libc::ENOMEM);
        return -1;
    }
    std::ptr::copy_nonoverlapping(text.as_ptr(), memory, text.len());
    *memory.add(text.len()) = 0;
    *out = memory;
    text.len() as i32
}

/// __vsnprintf_chk: Apple aborts when the size given is bigger than the room.
pub(super) unsafe extern "C" fn vsnprintf_chk(
    buffer: *mut libc::c_char,
    size: usize,
    _flag: i32,
    room: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    if super::libc::overflows(size, room) {
        super::libc::stop_overflow("vsnprintf", size, room);
    }
    ios_snprintf_impl(buffer, size, format, arguments)
}

/// __memcpy_chk: memcpy that stops the game when the copy is bigger than
/// the room the compiler knew about (Apple aborts there too).
unsafe extern "C" fn memcpy_chk(destination: *mut u8, source: *const u8, length: usize, room: usize) -> *mut u8 {
    if super::libc::overflows(length, room) {
        super::libc::stop_overflow("memcpy", length, room);
    }
    std::ptr::copy(source, destination, length);
    destination
}

// ----- strings -----

/// strlcpy: copies what fits (always ending the text), returns the source length.
unsafe extern "C" fn strlcpy(destination: *mut u8, source: *const libc::c_char, size: usize) -> usize {
    let bytes = varargs::null_terminated_bytes(source);
    if size > 0 {
        let count = bytes.len().min(size - 1);
        std::ptr::copy(bytes.as_ptr(), destination, count);
        *destination.add(count) = 0;
    }
    bytes.len()
}

unsafe extern "C" fn bcopy(source: *const u8, destination: *mut u8, length: usize) {
    std::ptr::copy(source, destination, length);
}

// ----- environment (an iPhone app's, not this computer's) -----

fn with_environment<T>(work: impl FnOnce(&mut HashMap<Vec<u8>, usize>) -> T) -> T {
    let mut table = ENVIRONMENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = table.get_or_insert_with(|| {
        let home = crate::apple::core_data::foundation::home();
        // Test switch: IOS_GAME_VARIABLES=NAME=value|OTHER=value are the game's too.
        let extra = std::env::var("IOS_GAME_VARIABLES").unwrap_or_default();
        let extra = extra.split('|').filter_map(|pair| pair.split_once('='));
        [
            ("HOME", home.clone()),
            ("CFFIXED_USER_HOME", home.clone()),
            ("TMPDIR", format!("{home}/tmp/")),
            ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin".into()),
            ("SHELL", "/bin/sh".into()),
            ("USER", "mobile".into()),
            ("LOGNAME", "mobile".into()),
            ("__CF_USER_TEXT_ENCODING", "0x1F5:0:0".into()),
        ]
        .into_iter()
        .chain(extra.map(|(name, value)| (name, value.to_string())))
        .map(|(name, value)| (name.as_bytes().to_vec(), leak_cstr(&value)))
        .collect()
    });
    work(table)
}

fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && !name.contains(&b'=')
}

/// Fills the list behind `environ` before the game starts; `setenv` and `unsetenv` keep it up to date.
pub(super) fn publish_environment() {
    with_environment(|table| program_arguments::set_environment(table));
}

/// The environment's names and values as they are now, for `NSProcessInfo`.
pub(crate) fn environment_texts() -> Vec<(String, String)> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    with_environment(|table| {
        table
            .iter()
            .map(|(name, &value)| (text(name), text(unsafe { varargs::null_terminated_bytes(value as _) })))
            .collect()
    })
}

pub(super) extern "C" fn ios_getenv(name: *const libc::c_char) -> usize {
    if name.is_null() {
        return 0;
    }
    let name = unsafe { varargs::null_terminated_bytes(name) };
    with_environment(|table| table.get(name).copied().unwrap_or(0))
}

/// Values stay readable after a change (getenv hands out their address).
pub(crate) extern "C" fn ios_setenv(name: *const libc::c_char, value: *const libc::c_char, overwrite: i32) -> i32 {
    let name = if name.is_null() {
        &[][..]
    } else {
        unsafe { varargs::null_terminated_bytes(name) }
    };
    if !valid_name(name) {
        set_errno(libc::EINVAL);
        return -1;
    }
    let value = if value.is_null() {
        &[][..]
    } else {
        unsafe { varargs::null_terminated_bytes(value) }
    };
    with_environment(|table| {
        if overwrite != 0 || !table.contains_key(name) {
            table.insert(name.to_vec(), leak_cstr(&String::from_utf8_lossy(value)));
            program_arguments::set_environment(table);
        }
    });
    0
}

extern "C" fn ios_unsetenv(name: *const libc::c_char) -> i32 {
    let name = if name.is_null() {
        &[][..]
    } else {
        unsafe { varargs::null_terminated_bytes(name) }
    };
    if !valid_name(name) {
        set_errno(libc::EINVAL);
        return -1;
    }
    with_environment(|table| {
        if table.remove(name).is_some() {
            program_arguments::set_environment(table);
        }
    });
    0
}

// ----- system names -----

extern "C" fn ios_uname(out: *mut [u8; 256]) -> i32 {
    for (index, text) in uname_fields().iter().enumerate() {
        unsafe {
            let field = &mut *out.add(index);
            field.fill(0);
            let count = text.len().min(255);
            field[..count].copy_from_slice(&text.as_bytes()[..count]);
        }
    }
    0
}

extern "C" fn getpagesize() -> i32 {
    16384
}

extern "C" fn call_exit_function(function: usize) {
    let callback: extern "C" fn() = unsafe { std::mem::transmute(function) };
    callback();
}

/// atexit through __cxa_atexit (Android's atexit isn't a library function).
extern "C" fn ios_atexit(function: usize) -> i32 {
    unsafe { __cxa_atexit(call_exit_function as usize, function, 0) }
}
