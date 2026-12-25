//! `getopt` and `getopt_long`: a program's options read one at a time, by BSD's rules.
//!
//! Used by `super::register`. Uses `crate::loader::{symbols, varargs}`.
//!
//! The game reads the answers in the shared numbers `optarg`, `optind`, `optopt` and `opterr`, and
//! may set `optreset` to start over.
//!
//! Main parts, in order: the shared numbers, Apple's `struct option`, `register`, the entry points,
//! one-letter options, whole words, and helpers.

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering::Relaxed};

use libc::c_char;

use crate::loader::symbols::Registry;
use crate::loader::varargs::null_terminated_bytes;

static ARGUMENT: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicI32 = AtomicI32::new(1);
static COMPLAIN: AtomicI32 = AtomicI32::new(1);
static UNKNOWN: AtomicI32 = AtomicI32::new(0);
static START_OVER: AtomicI32 = AtomicI32::new(0);
/// How far into a word of joined letters (`-abc`) the last call got.
static LETTER: AtomicUsize = AtomicUsize::new(0);

const END: i32 = -1;
const MISTAKE: i32 = b'?' as i32;
const NEEDS_NO_ARGUMENT: i32 = 0;
const NEEDS_ARGUMENT: i32 = 1;

/// Apple's `struct option`, alike on every system.
#[repr(C)]
struct LongOption {
    name: *const c_char,
    argument: i32,
    flag: *mut i32,
    value: i32,
}

pub(super) fn register(registry: &mut Registry) {
    registry.data("optarg", ARGUMENT.as_ptr() as usize);
    registry.data("optind", NEXT.as_ptr() as usize);
    registry.data("opterr", COMPLAIN.as_ptr() as usize);
    registry.data("optopt", UNKNOWN.as_ptr() as usize);
    registry.data("optreset", START_OVER.as_ptr() as usize);
    registry.function("getopt", next_letter as usize);
    registry.function("getopt_long", next_word as usize);
    registry.function("getopt_long_only", next_word_only as usize);
}

unsafe extern "C" fn next_letter(count: i32, words: *const *mut c_char, letters: *const c_char) -> i32 {
    next_option(count, words, letters, std::ptr::null(), std::ptr::null_mut(), false)
}

unsafe extern "C" fn next_word(
    count: i32,
    words: *const *mut c_char,
    letters: *const c_char,
    options: *const LongOption,
    index: *mut i32,
) -> i32 {
    next_option(count, words, letters, options, index, false)
}

unsafe extern "C" fn next_word_only(
    count: i32,
    words: *const *mut c_char,
    letters: *const c_char,
    options: *const LongOption,
    index: *mut i32,
) -> i32 {
    next_option(count, words, letters, options, index, true)
}

/// The next option. Reading ends at the first word that is not one, as BSD's `getopt` does.
unsafe fn next_option(
    count: i32,
    words: *const *mut c_char,
    letters: *const c_char,
    options: *const LongOption,
    index: *mut i32,
    one_dash_is_enough: bool,
) -> i32 {
    ARGUMENT.store(0, Relaxed);
    if START_OVER.swap(0, Relaxed) != 0 || NEXT.load(Relaxed) == 0 {
        LETTER.store(0, Relaxed);
        NEXT.compare_exchange(0, 1, Relaxed, Relaxed).ok();
    }
    let at = NEXT.load(Relaxed);
    if at >= count || (*words.add(at as usize)).is_null() {
        LETTER.store(0, Relaxed);
        return END;
    }
    let word = null_terminated_bytes(*words.add(at as usize));
    if LETTER.load(Relaxed) == 0 {
        if word.len() < 2 || word[0] != b'-' {
            return END;
        }
        if word == b"--" {
            NEXT.store(at + 1, Relaxed);
            return END;
        }
        let long = word.starts_with(b"--");
        if !options.is_null() && (long || one_dash_is_enough) {
            let name = &word[if long { 2 } else { 1 }..];
            if let Some(answer) = read_word(count, words, letters, options, index, name, long) {
                return answer;
            }
        }
        LETTER.store(1, Relaxed);
    }
    read_letter(count, words, letters, word)
}

// ----- One letter -----

unsafe fn read_letter(count: i32, words: *const *mut c_char, letters: *const c_char, word: &[u8]) -> i32 {
    let (at, place) = (NEXT.load(Relaxed), LETTER.load(Relaxed));
    let letters = null_terminated_bytes(letters);
    let quiet = letters.starts_with(b":");
    let letter = word[place];
    let is_last = place + 1 == word.len();
    let step = || {
        NEXT.store(at + 1, Relaxed);
        LETTER.store(0, Relaxed);
    };
    let known = letters.iter().position(|&known| known == letter && letter != b':');
    let Some(known) = known else {
        if is_last {
            step();
        } else {
            LETTER.store(place + 1, Relaxed);
        }
        UNKNOWN.store(i32::from(letter), Relaxed);
        complain(quiet, "illegal option", letter);
        return MISTAKE;
    };
    if letters.get(known + 1) != Some(&b':') {
        if is_last {
            step();
        } else {
            LETTER.store(place + 1, Relaxed);
        }
        return i32::from(letter);
    }
    let may_be_left_out = letters.get(known + 2) == Some(&b':');
    step();
    if !is_last {
        ARGUMENT.store(word.as_ptr() as usize + place + 1, Relaxed);
    } else if !may_be_left_out {
        if at + 1 >= count {
            UNKNOWN.store(i32::from(letter), Relaxed);
            complain(quiet, "option requires an argument", letter);
            return if quiet { i32::from(b':') } else { MISTAKE };
        }
        ARGUMENT.store(*words.add(at as usize + 1) as usize, Relaxed);
        NEXT.store(at + 2, Relaxed);
    }
    i32::from(letter)
}

// ----- Whole words -----

/// The option called `name` (which may hold `=argument`), or None when the word is letters after all.
unsafe fn read_word(
    count: i32,
    words: *const *mut c_char,
    letters: *const c_char,
    options: *const LongOption,
    index: *mut i32,
    name: &[u8],
    long: bool,
) -> Option<i32> {
    let equals = name.iter().position(|&byte| byte == b'=');
    let wanted = &name[..equals.unwrap_or(name.len())];
    let quiet = null_terminated_bytes(letters).starts_with(b":");
    let mut found = None;
    let mut several = false;
    let mut at = 0;
    while !(*options.add(at)).name.is_null() {
        let known = null_terminated_bytes((*options.add(at)).name);
        if known == wanted {
            (found, several) = (Some(at), false);
            break;
        }
        if known.starts_with(wanted) {
            several = found.is_some();
            found = found.or(Some(at));
        }
        at += 1;
    }
    let place = NEXT.load(Relaxed);
    let Some(chosen) = found.filter(|_| !several) else {
        // With one dash it may be joined letters.
        if !long && !several && null_terminated_bytes(letters).contains(&name[0]) {
            return None;
        }
        NEXT.store(place + 1, Relaxed);
        UNKNOWN.store(0, Relaxed);
        let what = if several {
            "ambiguous option"
        } else {
            "unrecognized option"
        };
        complain_word(quiet, what, wanted);
        return Some(MISTAKE);
    };
    NEXT.store(place + 1, Relaxed);
    let option = &*options.add(chosen);
    match equals {
        Some(_) if option.argument == NEEDS_NO_ARGUMENT => {
            UNKNOWN.store(if option.flag.is_null() { option.value } else { 0 }, Relaxed);
            complain_word(quiet, "option doesn't take an argument", wanted);
            return Some(MISTAKE);
        }
        Some(equals) => ARGUMENT.store(name.as_ptr() as usize + equals + 1, Relaxed),
        None if option.argument == NEEDS_ARGUMENT => {
            if place + 1 >= count {
                UNKNOWN.store(if option.flag.is_null() { option.value } else { 0 }, Relaxed);
                complain_word(quiet, "option requires an argument", wanted);
                return Some(if quiet { i32::from(b':') } else { MISTAKE });
            }
            ARGUMENT.store(*words.add(place as usize + 1) as usize, Relaxed);
            NEXT.store(place + 2, Relaxed);
        }
        None => {}
    }
    if !index.is_null() {
        *index = chosen as i32;
    }
    if option.flag.is_null() {
        return Some(option.value);
    }
    *option.flag = option.value;
    Some(0)
}

// ----- Complaints, on the standard error like BSD's -----

fn complain(quiet: bool, what: &str, letter: u8) {
    complain_word(quiet, what, &[letter]);
}

fn complain_word(quiet: bool, what: &str, word: &[u8]) {
    if !quiet && COMPLAIN.load(Relaxed) != 0 {
        crate::log!("getopt: {what} -- {}", String::from_utf8_lossy(word));
    }
}
