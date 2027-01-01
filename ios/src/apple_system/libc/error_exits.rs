//! `err`, `warn` and their relatives (`err.h`): say what went wrong, and for `err` leave the program.
//!
//! Used by `super::register`. Uses `super::error_message`, `crate::apple_system::io` (Apple's error
//! number), `crate::loader::varargs` and `crate::loader::symbols`.
//!
//! The line is "program: message: what the error number means"; the forms ending in `x` leave the last
//! part out, and those ending in `c` are given the number instead of taking the current one.
//!
//! Main parts, in order: what to do before leaving, `register`, the entry points, and the line itself.

use std::sync::atomic::{AtomicUsize, Ordering};

use libc::c_char;

use super::error_message;
use crate::apple_system::io::error_location;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;
use crate::loader::varargs::{self, Args};

/// What the game asked to be called with the exit status before the program ends (0: nothing).
static EXIT_FUNCTION: AtomicUsize = AtomicUsize::new(0);
static EXIT_BLOCK: AtomicUsize = AtomicUsize::new(0);
/// The file the lines go to instead of standard error (0: standard error).
static FILE: AtomicUsize = AtomicUsize::new(0);

super::variadic!(ios_error_exit, 2, ios_error_exit_impl);
super::variadic!(ios_error_exit_coded, 3, ios_error_exit_coded_impl);
super::variadic!(ios_error_exit_plain, 2, ios_error_exit_plain_impl);
super::variadic!(ios_warn, 1, ios_warn_impl);
super::variadic!(ios_warn_coded, 2, ios_warn_coded_impl);
super::variadic!(ios_warn_plain, 1, ios_warn_plain_impl);

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "err": ios_error_exit, "verr": ios_error_exit_impl, "errc": ios_error_exit_coded, "verrc": ios_error_exit_coded_impl, "errx": ios_error_exit_plain,
        "verrx": ios_error_exit_plain_impl, "warn": ios_warn, "vwarn": ios_warn_impl, "warnc": ios_warn_coded,
        "vwarnc": ios_warn_coded_impl, "warnx": ios_warn_plain, "vwarnx": ios_warn_plain_impl,
        "err_set_exit": set_exit_function, "err_set_exit_b": set_exit_block, "err_set_file": set_file,
    );
}

extern "C" fn set_exit_function(function: usize) {
    EXIT_FUNCTION.store(function, Ordering::SeqCst);
}

extern "C" fn set_exit_block(block: usize) {
    let block = crate::apple_system::mach::block_copy(block as *mut BlockHeader) as usize;
    EXIT_BLOCK.store(block, Ordering::SeqCst);
}

extern "C" fn set_file(file: usize) {
    FILE.store(file, Ordering::SeqCst);
}

#[no_mangle]
unsafe extern "C" fn ios_error_exit_impl(status: i32, format: *const c_char, arguments: *const u64) -> ! {
    let number = *error_location();
    say(format, arguments, Some(number));
    leave(status);
}

#[no_mangle]
unsafe extern "C" fn ios_error_exit_coded_impl(
    status: i32,
    number: i32,
    format: *const c_char,
    arguments: *const u64,
) -> ! {
    say(format, arguments, Some(number));
    leave(status);
}

#[no_mangle]
unsafe extern "C" fn ios_error_exit_plain_impl(status: i32, format: *const c_char, arguments: *const u64) -> ! {
    say(format, arguments, None);
    leave(status);
}

#[no_mangle]
unsafe extern "C" fn ios_warn_impl(format: *const c_char, arguments: *const u64) {
    let number = *error_location();
    say(format, arguments, Some(number));
}

#[no_mangle]
unsafe extern "C" fn ios_warn_coded_impl(number: i32, format: *const c_char, arguments: *const u64) {
    say(format, arguments, Some(number));
}

#[no_mangle]
unsafe extern "C" fn ios_warn_plain_impl(format: *const c_char, arguments: *const u64) {
    say(format, arguments, None);
}

/// Writes the line; without a format only what the number means is told.
unsafe fn say(format: *const c_char, arguments: *const u64, number: Option<i32>) {
    let mut parts = vec![crate::apple_system::system_information::program_name().into_bytes()];
    if !format.is_null() {
        let format = varargs::null_terminated_bytes(format);
        parts.push(varargs::format(format, &mut Args::new(arguments), false));
    }
    if let Some(number) = number {
        let text = error_message(number).map_or_else(|| format!("Unknown error: {number}"), |text| text.to_string());
        parts.push(text.into_bytes());
    }
    let mut line = parts.join(&b": "[..]);
    crate::log!("{}", String::from_utf8_lossy(&line));
    line.push(b'\n');
    match FILE.load(Ordering::SeqCst) {
        0 => drop(libc::write(2, line.as_ptr().cast(), line.len())),
        file => drop(super::apple_files::ios_fwrite(
            line.as_ptr().cast(),
            1,
            line.len(),
            file as *mut super::apple_files::AppleFile,
        )),
    }
}

fn leave(status: i32) -> ! {
    let function = EXIT_FUNCTION.load(Ordering::SeqCst);
    if function != 0 {
        let function: extern "C" fn(i32) = unsafe { std::mem::transmute(function) };
        function(status);
    }
    let block = EXIT_BLOCK.load(Ordering::SeqCst);
    if block != 0 {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let invoke: extern "C" fn(usize, i32) = unsafe { std::mem::transmute(invoke) };
        invoke(block, status);
    }
    unsafe { libc::exit(status) }
}
