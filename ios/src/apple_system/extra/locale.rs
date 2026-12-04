//! Apple `setlocale` and per-call guest `LC_CTYPE` scoping.
//!
//! Used by `super::register`, `crate::apple_system::libc` (wide character helpers), and
//! `crate::loader::varargs` (`format`). Uses `crate::loader::{symbols, varargs}` and host
//! `newlocale`/`uselocale` without mutating the process-wide locale.
//!
//! Main parts, in order: Apple locale category constants and state, public `with_guest_ctype`,
//! `ios_setlocale` entry point and `register`, and internal locale table helpers.

use super::set_errno;
use crate::loader::symbols::{leak_cstr, Registry};
use crate::loader::varargs;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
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

extern "C" {
    fn newlocale(mask: i32, name: *const libc::c_char, base: usize) -> usize;
    fn uselocale(locale: usize) -> usize;
}

/// Runs a host call the game made inside the game's LC_CTYPE.
pub fn with_guest_ctype<T>(work: impl FnOnce() -> T) -> T {
    let locale = GUEST_CTYPE.load(Ordering::Relaxed);
    if locale == 0 {
        return work();
    }
    let before = unsafe { uselocale(locale) };
    let result = work();
    unsafe { uselocale(before) };
    result
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("setlocale", ios_setlocale as usize);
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

fn locale_name(category: i32, asked: &str) -> Option<&'static str> {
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

/// Switches the game's character handling to "UTF-8" or plain "C". False: the system can't.
fn set_guest_ctype(name: &str) -> bool {
    static UTF8: OnceLock<usize> = OnceLock::new();
    let locale = if name == "UTF-8" {
        *UTF8.get_or_init(|| {
            [c"C.UTF-8", c"en_US.UTF-8"]
                .iter()
                .map(|candidate| unsafe { newlocale(CTYPE_MASK, candidate.as_ptr(), 0) })
                .find(|&locale| locale != 0)
                .unwrap_or(0)
        })
    } else {
        0
    };
    if name == "UTF-8" && locale == 0 {
        return false;
    }
    GUEST_CTYPE.store(locale, Ordering::Relaxed);
    true
}
