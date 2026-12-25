//! The rest of Apple's `stdlib.h` and `search.h`.
//!
//! Whole-number division, reading numbers, old random generators, sorting with blocks, search
//! trees and tables, and settings in the environment.
//!
//! Used by `super::register`. Uses the host's `libc` where it behaves the same,
//! `crate::apple_system::{extra, mach}`, `super::random_numbers` and `crate::loader::symbols`.
//!
//! Main parts, in order: host functions, `register`, division, reading numbers, characters of many
//! bytes, 48-bit random numbers, sorting and searching, linked rings, and the odds and ends.

use std::mem::size_of;
use std::num::IntErrorKind;
use std::sync::atomic::{AtomicUsize, Ordering};

use libc::{c_char, c_void};

use super::random_numbers;
use crate::apple_system::extra::{self, with_guest_ctype, with_locale};
use crate::apple_system::mach::BlockHeader;
use crate::apple_system::set_host_errno;
use crate::loader::symbols::{lasting_text, leak, Registry};

const MESSAGE_INVALID: &str = "invalid";
const MESSAGE_SMALL: &str = "too small";
const MESSAGE_LARGE: &str = "too large";
/// Apple's limit on open files (`OPEN_MAX` an app gets).
const FILES_AN_APP_MAY_OPEN: i32 = 256;

extern "C" {
    fn mblen(text: *const c_char, count: usize) -> i32;
    fn mbtowc(out: *mut u32, text: *const c_char, count: usize) -> i32;
    fn wctomb(out: *mut c_char, character: i32) -> i32;
    fn mbstowcs(out: *mut i32, text: *const c_char, count: usize) -> usize;
    fn wcstombs(out: *mut c_char, text: *const i32, count: usize) -> usize;
    fn tsearch(key: *const c_void, root: *mut *mut c_void, compare: usize) -> *mut c_void;
    fn tfind(key: *const c_void, root: *const *mut c_void, compare: usize) -> *mut c_void;
    fn tdelete(key: *const c_void, root: *mut *mut c_void, compare: usize) -> *mut c_void;
    fn twalk(root: *const c_void, action: usize);
    fn hcreate(count: usize) -> i32;
    fn hdestroy();
    fn getloadavg(out: *mut f64, count: i32) -> i32;
}

/// Two 64-bit answers, handed back in two registers.
#[repr(C)]
struct Divided {
    quotient: i64,
    rest: i64,
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "abs": absolute, "labs": absolute_long, "llabs": absolute_long, "imaxabs": absolute_long,
        "ldiv": divide, "lldiv": divide, "imaxdiv": divide, "strtonum": read_within,
        "strtoq": libc::strtoll, "strtouq": libc::strtoull, "strtoimax": libc::strtoll,
        "strtoumax": libc::strtoull, "strtol_l": libc::strtoll, "strtoll_l": libc::strtoll,
        "strtoul_l": libc::strtoull, "strtoull_l": libc::strtoull, "atof_l": libc::atof, "atoi_l": libc::atoi,
        "atol_l": libc::atol, "atoll_l": libc::atol, "mblen": bytes_of_character, "mbtowc": read_character,
        "wctomb": write_character, "mbstowcs": read_characters, "wcstombs": write_characters,
        "mbtowc_l": read_character_in, "wctomb_l": write_character_in, "mbstowcs_l": read_characters_in,
        "wcstombs_l": write_characters_in, "lrand48": random_positive, "nrand48": random_positive_from,
        "mrand48": random_signed, "jrand48": random_signed_from, "erand48": random_fraction_from,
        "seed48": seed_generator, "lcong48": set_generator, "rand_r": random_from, "sranddev": seed_randomly,
        "arc4random_stir": nothing, "arc4random_addrandom": nothing, "bsearch_b": search_with_block,
        "heapsort_b": sort_with_block, "mergesort_b": sort_with_block, "psort": libc::qsort,
        "lfind": find_in_list, "lsearch": find_or_add, "tsearch": tsearch, "tfind": tfind, "tdelete": tdelete,
        "twalk": twalk, "hcreate": hcreate, "hdestroy": hdestroy, "hsearch": search_table, "insque": put_in_ring,
        "remque": take_from_ring, "getloadavg": getloadavg, "getsubopt": next_option, "putenv": put_environment,
        "setprogname": nothing, "getbsize": block_size, "getdtablesize": files_allowed, "_Exit": leave,
        "rpmatch": answer_yes_or_no, "devname": no_device, "a64l": read_base_64,
        "l64a": write_base_64,
    );
    registry.data("suboptarg", &CURRENT_OPTION as *const AtomicUsize as usize);
}

/// Names that mean the same as one registered elsewhere; called once those are known.
pub(super) fn register_other_names(registry: &mut Registry) {
    for (name, same) in [("psort_r", "qsort_r"), ("psort_b", "qsort_b")] {
        if let Some((function, _)) = registry.get(same) {
            registry.function(name, function);
        }
    }
}

extern "C" fn nothing() {}

/// `suboptarg`: the option `getsubopt` looked at last.
static CURRENT_OPTION: AtomicUsize = AtomicUsize::new(0);

/// `getsubopt`: takes the next `name` or `name=value` off a list and answers which of `names` it is.
unsafe extern "C" fn next_option(list: *mut *mut c_char, names: *const *mut c_char, value: *mut *mut c_char) -> i32 {
    let between = |at: *mut c_char| matches!(*at as u8, b',' | b' ' | b'\t');
    let skip_gaps = |mut at: *mut c_char| {
        while between(at) {
            at = at.add(1);
        }
        at
    };
    CURRENT_OPTION.store(0, Ordering::Relaxed);
    *value = std::ptr::null_mut();
    if list.is_null() || (*list).is_null() {
        return -1;
    }
    let option = skip_gaps(*list);
    *list = option;
    if *option == 0 {
        return -1;
    }
    CURRENT_OPTION.store(option as usize, Ordering::Relaxed);
    let mut at = option.add(1);
    while *at != 0 && !between(at) && *at as u8 != b'=' {
        at = at.add(1);
    }
    if *at as u8 == b'=' {
        *at = 0;
        at = at.add(1);
        *value = at;
        while *at != 0 && !between(at) {
            at = at.add(1);
        }
    }
    if *at != 0 {
        *at = 0;
        at = skip_gaps(at.add(1));
    }
    *list = at;
    let is_option = |name: *mut c_char| std::ffi::CStr::from_ptr(name) == std::ffi::CStr::from_ptr(option);
    (0..)
        .map(|index| *names.add(index))
        .take_while(|name| !name.is_null())
        .position(is_option)
        .map_or(-1, |index| index as i32)
}

// ----- Whole numbers -----

extern "C" fn absolute(value: i32) -> i32 {
    value.wrapping_abs()
}

extern "C" fn absolute_long(value: i64) -> i64 {
    value.wrapping_abs()
}

/// `ldiv`; dividing by zero gives what the processor gives, 0 with everything left over.
extern "C" fn divide(number: i64, by: i64) -> Divided {
    if by == 0 {
        return Divided {
            quotient: 0,
            rest: number,
        };
    }
    Divided {
        quotient: number.wrapping_div(by),
        rest: number.wrapping_rem(by),
    }
}

/// `strtonum`: a number that must lie from `least` to `most`; what is wrong goes in `problem`.
unsafe extern "C" fn read_within(text: *const c_char, least: i64, most: i64, problem: *mut usize) -> i64 {
    let bytes = std::ffi::CStr::from_ptr(text).to_bytes();
    let number = match std::str::from_utf8(bytes).unwrap_or("").trim_start().parse::<i128>() {
        Ok(number) => Some(number),
        Err(problem) => match problem.kind() {
            IntErrorKind::PosOverflow => Some(i128::MAX),
            IntErrorKind::NegOverflow => Some(i128::MIN),
            _ => None,
        },
    };
    let (value, wrong, error) = match number {
        _ if least > most => (0, Some(MESSAGE_INVALID), libc::EINVAL),
        None => (0, Some(MESSAGE_INVALID), libc::EINVAL),
        Some(number) if number < i128::from(least) => (0, Some(MESSAGE_SMALL), libc::ERANGE),
        Some(number) if number > i128::from(most) => (0, Some(MESSAGE_LARGE), libc::ERANGE),
        Some(number) => (number as i64, None, 0),
    };
    if !problem.is_null() {
        *problem = wrong.map_or(0, lasting_text);
    }
    if error != 0 {
        set_host_errno(error);
    }
    value
}

const BASE_64_DIGITS: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

unsafe extern "C" fn read_base_64(text: *const c_char) -> i64 {
    let bytes = std::ffi::CStr::from_ptr(text).to_bytes();
    let digits = bytes
        .iter()
        .map_while(|byte| BASE_64_DIGITS.iter().position(|digit| digit == byte));
    let value = digits
        .take(6)
        .enumerate()
        .fold(0u64, |value, (at, digit)| value | (digit as u64) << (6 * at));
    i64::from(value as u32 as i32)
}

extern "C" fn write_base_64(value: i64) -> usize {
    let mut rest = value as u32;
    let mut text = String::new();
    while rest != 0 {
        text.push(BASE_64_DIGITS[(rest & 63) as usize] as char);
        rest >>= 6;
    }
    lasting_text(&text)
}

// ----- Characters of many bytes, in the game's own character set -----

unsafe extern "C" fn bytes_of_character(text: *const c_char, count: usize) -> i32 {
    with_guest_ctype(|| mblen(text, count))
}

unsafe extern "C" fn read_character(out: *mut i32, text: *const c_char, count: usize) -> i32 {
    with_guest_ctype(|| mbtowc(out.cast(), text, count))
}

unsafe extern "C" fn write_character(out: *mut c_char, character: i32) -> i32 {
    with_guest_ctype(|| wctomb(out, character))
}

unsafe extern "C" fn read_characters(out: *mut i32, text: *const c_char, count: usize) -> usize {
    with_guest_ctype(|| mbstowcs(out, text, count))
}

unsafe extern "C" fn read_character_in(out: *mut i32, text: *const c_char, count: usize, locale: usize) -> i32 {
    with_locale(locale, || read_character(out, text, count))
}

unsafe extern "C" fn write_character_in(out: *mut c_char, character: i32, locale: usize) -> i32 {
    with_locale(locale, || write_character(out, character))
}

unsafe extern "C" fn read_characters_in(out: *mut i32, text: *const c_char, count: usize, locale: usize) -> usize {
    with_locale(locale, || read_characters(out, text, count))
}

unsafe extern "C" fn write_characters_in(out: *mut c_char, text: *const i32, count: usize, locale: usize) -> usize {
    with_locale(locale, || write_characters(out, text, count))
}

unsafe extern "C" fn write_characters(out: *mut c_char, text: *const i32, count: usize) -> usize {
    with_guest_ctype(|| wcstombs(out, text, count))
}

// ----- Old random numbers -----

extern "C" fn random_positive() -> i64 {
    (random_numbers::linear_next() >> 17) as i64
}

extern "C" fn random_signed() -> i64 {
    i64::from((random_numbers::linear_next() >> 16) as u32 as i32)
}

/// Moves the state in the game's own three words on, and answers it.
unsafe fn step_words(words: *mut [u16; 3]) -> u64 {
    let state = (*words)
        .iter()
        .rev()
        .fold(0u64, |state, &word| state << 16 | u64::from(word));
    let next = random_numbers::linear_step(state);
    *words = [next as u16, (next >> 16) as u16, (next >> 32) as u16];
    next
}

unsafe extern "C" fn random_positive_from(words: *mut [u16; 3]) -> i64 {
    (step_words(words) >> 17) as i64
}

unsafe extern "C" fn random_signed_from(words: *mut [u16; 3]) -> i64 {
    i64::from((step_words(words) >> 16) as u32 as i32)
}

unsafe extern "C" fn random_fraction_from(words: *mut [u16; 3]) -> f64 {
    step_words(words) as f64 / (1u64 << 48) as f64
}

unsafe extern "C" fn seed_generator(words: *const [u16; 3]) -> usize {
    let seed = (*words)
        .iter()
        .rev()
        .fold(0u64, |state, &word| state << 16 | u64::from(word));
    let before = random_numbers::linear_replace(seed);
    leak([before as u16, (before >> 16) as u16, (before >> 32) as u16])
}

/// `lcong48`: seven words, the state, the multiplier and what is added.
unsafe extern "C" fn set_generator(words: *const [u16; 7]) {
    let part = |from: usize| {
        (0..3)
            .rev()
            .fold(0u64, |value, at| value << 16 | u64::from((*words)[from + at]))
    };
    random_numbers::linear_set(part(0), part(3), u64::from((*words)[6]));
}

/// `rand_r`: Apple's `rand`, with its state kept by the game.
unsafe extern "C" fn random_from(state: *mut u32) -> i32 {
    let next = random_numbers::park_miller(*state);
    *state = next;
    next as i32
}

extern "C" fn seed_randomly() {
    let mut seed = 0u32;
    unsafe { libc::getrandom((&raw mut seed).cast(), size_of::<u32>(), 0) };
    random_numbers::plain_seed(seed);
}

// ----- Sorting and searching -----

unsafe extern "C" fn search_with_block(
    key: *const u8,
    items: *const u8,
    count: usize,
    width: usize,
    block: *const BlockHeader,
) -> *const u8 {
    let compare: extern "C" fn(*const BlockHeader, *const u8, *const u8) -> i32 = std::mem::transmute((*block).invoke);
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        let item = items.add(middle * width);
        match compare(block, key, item) {
            0 => return item,
            order if order < 0 => high = middle,
            _ => low = middle + 1,
        }
    }
    std::ptr::null()
}

/// `mergesort_b` and `heapsort_b`: the block sort, which keeps equal items in order, answering 0.
unsafe extern "C" fn sort_with_block(items: *mut u8, count: usize, width: usize, block: *const BlockHeader) -> i32 {
    extra::bsd_block_sort(items, count, width, block);
    0
}

type Compare = unsafe extern "C" fn(*const u8, *const u8) -> i32;

unsafe extern "C" fn find_in_list(
    key: *const u8,
    items: *const u8,
    count: *const usize,
    width: usize,
    compare: Compare,
) -> *const u8 {
    (0..*count)
        .map(|at| items.add(at * width))
        .find(|&item| compare(key, item) == 0)
        .unwrap_or(std::ptr::null())
}

unsafe extern "C" fn find_or_add(
    key: *const u8,
    items: *mut u8,
    count: *mut usize,
    width: usize,
    compare: Compare,
) -> *const u8 {
    let found = find_in_list(key, items, count, width, compare);
    if !found.is_null() {
        return found;
    }
    let place = items.add(*count * width);
    std::ptr::copy_nonoverlapping(key, place, width);
    *count += 1;
    place
}

/// `hsearch`: the entry is two pointers, handed over in two registers.
unsafe extern "C" fn search_table(key: usize, data: usize, action: i32) -> usize {
    extern "C" {
        fn hsearch(key: usize, data: usize, action: i32) -> usize;
    }
    hsearch(key, data, action)
}

/// An item of a doubly linked ring: the next and the one before come first.
#[repr(C)]
struct Linked {
    next: *mut Linked,
    before: *mut Linked,
}

unsafe extern "C" fn put_in_ring(item: *mut Linked, after: *mut Linked) {
    if after.is_null() {
        (*item).next = std::ptr::null_mut();
        (*item).before = std::ptr::null_mut();
        return;
    }
    (*item).next = (*after).next;
    (*item).before = after;
    if !(*after).next.is_null() {
        (*(*after).next).before = item;
    }
    (*after).next = item;
}

unsafe extern "C" fn take_from_ring(item: *mut Linked) {
    let Linked { next, before } = std::ptr::read(item);
    if !next.is_null() {
        (*next).before = before;
    }
    if !before.is_null() {
        (*before).next = next;
    }
}

// ----- Odds and ends -----

/// `putenv("NAME=value")`, by way of our `setenv`, which keeps the game's own environment.
unsafe extern "C" fn put_environment(text: *const c_char) -> i32 {
    let bytes = std::ffi::CStr::from_ptr(text).to_bytes();
    let Some(at) = bytes.iter().position(|&byte| byte == b'=') else {
        set_host_errno(libc::EINVAL);
        return -1;
    };
    let name = std::ffi::CString::new(&bytes[..at]).unwrap_or_default();
    extra::ios_setenv(name.as_ptr(), text.add(at + 1), 1)
}

/// `getbsize`: sizes are shown in blocks of 512 bytes.
unsafe extern "C" fn block_size(header_length: *mut i32, size: *mut i64) -> usize {
    const HEADER: &str = "512-blocks";
    *header_length = HEADER.len() as i32;
    *size = 512;
    lasting_text(HEADER)
}

extern "C" fn files_allowed() -> i32 {
    FILES_AN_APP_MAY_OPEN
}

extern "C" fn leave(status: i32) -> ! {
    crate::loader::report::finish(status)
}

unsafe extern "C" fn answer_yes_or_no(text: *const u8) -> i32 {
    match *text {
        b'y' | b'Y' => 1,
        b'n' | b'N' => 0,
        _ => -1,
    }
}

extern "C" fn no_device() -> usize {
    0
}
