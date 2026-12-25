//! The program's arguments and environment: the same values its `main` receives.
//!
//! Used by `crate::loader::run`, which fills them before any of the game's code runs, by
//! `super::extra`, which keeps the variables, and by `super::register`. Uses
//! `crate::loader::{symbols, varargs}`.
//!
//! Main parts, in order: the four cells, `set`, `set_environment` and the lists `main` receives, `register`,
//! and the `_NSGetArgc` / `_NSGetArgv` / `_NSGetEnviron` entry points.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

use crate::loader::symbols::{leak, Registry};
use crate::loader::varargs;

/// The `argc` cell (`_NSGetArgc` hands out its address, so a game may change it).
static COUNT: AtomicI32 = AtomicI32::new(0);
/// The `argv` cell: a list of texts ending in null.
static ARGUMENTS: AtomicPtr<*mut libc::c_char> = AtomicPtr::new(std::ptr::null_mut());
/// The `environ` cell: a list of texts ending in null.
static ENVIRONMENT: AtomicPtr<*mut libc::c_char> = AtomicPtr::new(std::ptr::null_mut());
/// The `__progname` cell: the last part of the program's path.
static PROGRAM_NAME: AtomicPtr<libc::c_char> = AtomicPtr::new(c"".as_ptr().cast_mut());

/// Sets the environment, and the arguments of a program started from `program`, its only argument.
pub fn set(program: &str) {
    let path = CString::new(program).unwrap_or_default().into_raw();
    let name = program.rsplit('/').next().unwrap_or_default();
    PROGRAM_NAME.store(CString::new(name).unwrap_or_default().into_raw(), Ordering::SeqCst);
    let list = leak([path, std::ptr::null_mut()]) as *mut *mut libc::c_char;
    ARGUMENTS.store(list, Ordering::SeqCst);
    COUNT.store(1, Ordering::SeqCst);
    super::extra::publish_environment();
}

/// Makes `environ` a new list of these variables (name, address of its value), as `NAME=value`.
///
/// The old list is never freed: the game may still be reading it.
pub(super) fn set_environment(variables: &HashMap<Vec<u8>, usize>) {
    let mut list: Vec<*mut libc::c_char> = variables
        .iter()
        .map(|(name, &value)| {
            let value = unsafe { varargs::null_terminated_bytes(value as *const libc::c_char) };
            let entry = [name.as_slice(), b"=", value].concat();
            CString::new(entry).unwrap_or_default().into_raw()
        })
        .collect();
    list.push(std::ptr::null_mut());
    ENVIRONMENT.store(Box::leak(list.into_boxed_slice()).as_mut_ptr(), Ordering::SeqCst);
}

pub fn count() -> i32 {
    COUNT.load(Ordering::SeqCst)
}

/// Where the program's own name is kept, as `_NSGetProgname` hands it out.
pub fn name_cell() -> usize {
    PROGRAM_NAME.as_ptr() as usize
}

/// The `argv` list, as an address.
pub fn arguments() -> usize {
    ARGUMENTS.load(Ordering::SeqCst) as usize
}

/// The `envp` list, as an address.
pub fn environment() -> usize {
    ENVIRONMENT.load(Ordering::SeqCst) as usize
}

pub(super) fn register(registry: &mut Registry) {
    for cell in [&ARGUMENTS, &ENVIRONMENT] {
        if cell.load(Ordering::SeqCst).is_null() {
            let empty = leak([std::ptr::null_mut::<libc::c_char>()]) as *mut *mut libc::c_char;
            cell.store(empty, Ordering::SeqCst);
        }
    }
    registry.data("environ", ENVIRONMENT.as_ptr() as usize);
    registry.data("__progname", PROGRAM_NAME.as_ptr() as usize);
    registry.function("_NSGetArgc", ns_get_argc as usize);
    registry.function("_NSGetArgv", ns_get_argv as usize);
    registry.function("_NSGetEnviron", ns_get_environ as usize);
}

extern "C" fn ns_get_argc() -> *mut i32 {
    COUNT.as_ptr()
}

extern "C" fn ns_get_argv() -> *mut *mut *mut libc::c_char {
    ARGUMENTS.as_ptr()
}

extern "C" fn ns_get_environ() -> *mut *mut *mut libc::c_char {
    ENVIRONMENT.as_ptr()
}
