//! Apple `setlocale` and per-call guest `LC_CTYPE` scoping.
//!
//! Used by `super::register`, `crate::apple_system::libc` (wide character helpers), and
//! `crate::loader::varargs` (`format`). Uses `crate::loader::{symbols, varargs}` and host
//! `newlocale`/`uselocale` without mutating the process-wide locale.
//!
//! Main parts, in order: Apple locale category constants and state, public `with_guest_ctype` and
//! one thread's own character set, `ios_setlocale` entry point and `register`, and internal locale table helpers.

use super::set_errno;
use crate::loader::symbols::{leak_cstr, Registry};
use crate::loader::varargs;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub(super) const APPLE_LC_ALL: i32 = 0;
pub(super) const APPLE_LC_CTYPE: i32 = 2;
const APPLE_LC_LAST: i32 = 6;
/// LC_CTYPE_MASK (LC_CTYPE is 0 on glibc and Bionic).
const CTYPE_MASK: i32 = 1;

static LOCALE: Mutex<[&'static str; 6]> = Mutex::new(["C"; 6]);

/// The game's LC_CTYPE as a system locale (0: plain C). The system's global
/// locale is never changed; the game's own character calls (wide-character
/// classes and case, printf-style formatting) run inside it.
static GUEST_CTYPE: AtomicUsize = AtomicUsize::new(0);

/// The most bytes a UTF-8 character takes, by Apple's count.
pub(super) const LONGEST_UTF8: i32 = 4;
/// Apple's `__mb_cur_max`: the most bytes a character takes in the locale `setlocale` set.
pub(super) static LONGEST_CHARACTER: AtomicI32 = AtomicI32::new(1);

thread_local! {
    /// What `uselocale` or a call ending in `_l` put in place of the game's LC_CTYPE on this thread.
    static THREAD_CTYPE: Cell<Option<usize>> = const { Cell::new(None) };
}

extern "C" {
    fn newlocale(mask: i32, name: *const libc::c_char, base: usize) -> usize;
    fn uselocale(locale: usize) -> usize;
}

/// Runs a host call the game made inside the game's LC_CTYPE.
pub fn with_guest_ctype<T>(work: impl FnOnce() -> T) -> T {
    let locale = guest_ctype();
    if locale == 0 {
        return work();
    }
    let before = unsafe { uselocale(locale) };
    let result = work();
    unsafe { uselocale(before) };
    result
}

fn guest_ctype() -> usize {
    THREAD_CTYPE
        .get()
        .unwrap_or_else(|| GUEST_CTYPE.load(Ordering::Relaxed))
}

/// Whether the game's text is UTF-8 right now, not plain C.
pub(crate) fn is_utf8() -> bool {
    guest_ctype() != 0
}

/// Puts a locale's character set in place of the game's on this thread. `None` brings the game's
/// back. Answers what was there, to be put back later.
pub(crate) fn replace_thread_ctype(utf8: Option<bool>) -> Option<usize> {
    THREAD_CTYPE.replace(utf8.map(|utf8| if utf8 { utf8_locale() } else { 0 }))
}

/// Undoes `replace_thread_ctype`.
pub(crate) fn restore_thread_ctype(before: Option<usize>) {
    THREAD_CTYPE.set(before);
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("setlocale", ios_setlocale as usize);
    registry.function("catopen", catalog_open as usize);
    registry.function("catgets", catalog_message as usize);
    registry.function("catclose", catalog_close as usize);
}

/// POSIX `catopen`: no external message catalogs are installed, matching Apple's `ENOENT`.
extern "C" fn catalog_open(_name: *const libc::c_char, _flags: i32) -> isize {
    set_errno(libc::ENOENT);
    -1
}

/// POSIX `catgets`: returns the caller's fallback message and sets `EBADF` for an invalid handle.
extern "C" fn catalog_message(
    _catalog: isize,
    _set_number: i32,
    _message_number: i32,
    fallback: *const libc::c_char,
) -> *const libc::c_char {
    set_errno(libc::EBADF);
    fallback
}

/// POSIX `catclose`: reports `EBADF` because no catalog descriptor is open.
extern "C" fn catalog_close(_catalog: isize) -> i32 {
    set_errno(libc::EBADF);
    -1
}

/// setlocale with Apple's category numbers. Only LC_CTYPE changes anything
/// here (this layer formats numbers for the game in the C locale).
pub(super) extern "C" fn ios_setlocale(category: i32, asked: *const libc::c_char) -> usize {
    if !(APPLE_LC_ALL..=APPLE_LC_LAST).contains(&category) {
        set_errno(libc::EINVAL);
        return 0;
    }
    let mut names = LOCALE.lock().unwrap();
    if !asked.is_null() {
        let asked = unsafe { String::from_utf8_lossy(varargs::null_terminated_bytes(asked)).into_owned() };
        let Some(name) = locale_name(category, &asked) else {
            crate::log!("setlocale {category}: locale '{asked}' isn't here (answered none)");
            return 0;
        };
        let mut wanted = *names;
        if category == APPLE_LC_ALL {
            wanted.fill(name);
        } else {
            wanted[category as usize - 1] = name;
        }
        let ctype = (APPLE_LC_CTYPE - 1) as usize;
        if wanted[ctype] != names[ctype] && !set_guest_ctype(wanted[ctype]) {
            crate::log!(
                "setlocale: the system has no '{}' character set (answered none)",
                wanted[ctype]
            );
            return 0;
        }
        *names = wanted;
    }
    locale_answer(&names, category)
}

pub(super) fn locale_name(category: i32, asked: &str) -> Option<&'static str> {
    match asked {
        "" | "C" | "POSIX" => Some("C"),
        "UTF-8" | "C.UTF-8" | "en_US.UTF-8" if category == APPLE_LC_CTYPE => Some("UTF-8"),
        _ => None,
    }
}

fn locale_answer(names: &[&'static str; 6], category: i32) -> usize {
    static ANSWERS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
    let text = if category == APPLE_LC_ALL {
        if names.iter().all(|name| *name == names[0]) {
            names[0].to_string()
        } else {
            names.join("/")
        }
    } else {
        names[category as usize - 1].to_string()
    };
    *ANSWERS
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .entry(text.clone())
        .or_insert_with(|| leak_cstr(&text))
}

/// The host's UTF-8 locale, or 0 when it has none.
fn utf8_locale() -> usize {
    static UTF8: OnceLock<usize> = OnceLock::new();
    *UTF8.get_or_init(|| {
        [c"C.UTF-8", c"en_US.UTF-8"]
            .iter()
            .map(|candidate| unsafe { newlocale(CTYPE_MASK, candidate.as_ptr(), 0) })
            .find(|&locale| locale != 0)
            .unwrap_or(0)
    })
}

/// Switches the game's character handling to "UTF-8" or plain "C". False: the system can't.
fn set_guest_ctype(name: &str) -> bool {
    let locale = if name == "UTF-8" { utf8_locale() } else { 0 };
    if name == "UTF-8" && locale == 0 {
        return false;
    }
    GUEST_CTYPE.store(locale, Ordering::Relaxed);
    LONGEST_CHARACTER.store(if locale == 0 { 1 } else { LONGEST_UTF8 }, Ordering::Relaxed);
    true
}
