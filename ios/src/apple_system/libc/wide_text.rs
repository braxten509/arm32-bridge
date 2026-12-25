//! The rest of Apple's wide text (`wchar.h`, `wctype.h`): conversions, copies, kinds of character.
//!
//! Used by `super::register`. Uses `super::runes` (the bits for kinds), `crate::apple_system::
//! {extra, heap}` (the game's character set and memory), `crate::loader::symbols` and the host's
//! wide functions.
//!
//! A `wchar_t` is 4 bytes and a character's number on both systems. Apple's `mbstate_t` is 128
//! bytes, more than the host's, and all zeros means "at the start" on both.
//!
//! Main parts, in order: host functions, `register`, conversions, copies and order, numbers and
//! dates, and kinds of character.

use libc::c_char;

use super::runes;
use crate::apple_system::extra::{with_guest_ctype, with_locale};
use crate::apple_system::heap;
use crate::loader::symbols::Registry;

/// Apple's name for a kind of wide character, its bits, and the host's question for it.
type Kind = (&'static [u8], u32, unsafe extern "C" fn(u32) -> i32);
/// What `wctrans` answers.
const TO_LOWER: i32 = 1;
const TO_UPPER: i32 = 2;
/// Room for a date text; a longer one is cut as `wcsftime` cuts it, to nothing.
const LONGEST_DATE: usize = 1024;

mod host {
    use libc::c_char;
    extern "C" {
        pub fn btowc(byte: i32) -> i32;
        pub fn wctob(character: i32) -> i32;
        pub fn mbrlen(text: *const c_char, count: usize, state: usize) -> usize;
        pub fn mbrtowc(out: *mut i32, text: *const c_char, count: usize, state: usize) -> usize;
        pub fn mbsrtowcs(out: *mut i32, text: *mut *const c_char, count: usize, state: usize) -> usize;
        pub fn mbsnrtowcs(out: *mut i32, text: *mut *const c_char, bytes: usize, count: usize, state: usize) -> usize;
        pub fn wcrtomb(out: *mut c_char, character: i32, state: usize) -> usize;
        pub fn wcsrtombs(out: *mut c_char, text: *mut *const i32, count: usize, state: usize) -> usize;
        pub fn wcsnrtombs(out: *mut c_char, text: *mut *const i32, units: usize, count: usize, state: usize) -> usize;
        pub fn wcwidth(character: i32) -> i32;
        pub fn wcswidth(text: *const i32, count: usize) -> i32;
        pub fn iswalnum(character: u32) -> i32;
        pub fn iswalpha(character: u32) -> i32;
        pub fn iswblank(character: u32) -> i32;
        pub fn iswcntrl(character: u32) -> i32;
        pub fn iswdigit(character: u32) -> i32;
        pub fn iswgraph(character: u32) -> i32;
        pub fn iswlower(character: u32) -> i32;
        pub fn iswprint(character: u32) -> i32;
        pub fn iswpunct(character: u32) -> i32;
        pub fn iswspace(character: u32) -> i32;
        pub fn iswupper(character: u32) -> i32;
        pub fn iswxdigit(character: u32) -> i32;
        pub fn towlower(character: u32) -> u32;
        pub fn towupper(character: u32) -> u32;
        pub fn wcscasecmp(first: *const i32, second: *const i32) -> i32;
        pub fn wcsncasecmp(first: *const i32, second: *const i32, count: usize) -> i32;
    }
}

extern "C" {
    fn mbsinit(state: usize) -> i32;
    fn wcscat(to: *mut i32, from: *const i32) -> *mut i32;
    fn wcschr(text: *const i32, character: i32) -> *mut i32;
    fn wcscpy(to: *mut i32, from: *const i32) -> *mut i32;
    fn wcsncpy(to: *mut i32, from: *const i32, count: usize) -> *mut i32;
    fn wcsrchr(text: *const i32, character: i32) -> *mut i32;
    fn wcsstr(text: *const i32, wanted: *const i32) -> *mut i32;
    fn wcsncat(to: *mut i32, from: *const i32, count: usize) -> *mut i32;
    fn wcsspn(text: *const i32, set: *const i32) -> usize;
    fn wcscspn(text: *const i32, set: *const i32) -> usize;
    fn wcspbrk(text: *const i32, set: *const i32) -> *mut i32;
    fn wcstof(text: *const i32, end: *mut *mut i32) -> f32;
    fn wmemcpy(to: *mut i32, from: *const i32, count: usize) -> *mut i32;
    fn wmemmove(to: *mut i32, from: *const i32, count: usize) -> *mut i32;
    fn wmemset(to: *mut i32, character: i32, count: usize) -> *mut i32;
    fn wcslen(text: *const i32) -> usize;
    fn wcsnlen(text: *const i32, count: usize) -> usize;
    fn wcstok(text: *mut i32, separators: *const i32, rest: *mut *mut i32) -> *mut i32;
    fn wcstod(text: *const i32, end: *mut *mut i32) -> f64;
    fn wcstoll(text: *const i32, end: *mut *mut i32, base: i32) -> i64;
    fn wcstoull(text: *const i32, end: *mut *mut i32, base: i32) -> u64;
    fn wmemchr(text: *const i32, character: i32, length: usize) -> *mut i32;
}

/// Registers host functions that follow the game's character set, plain and with a `locale_t` last.
macro_rules! in_character_set {
    ($registry:ident, $($name:ident($($argument:ident: $kind:ty),*) -> $answer:ty;)*) => {$({
        extern "C" fn plain($($argument: $kind),*) -> $answer {
            with_guest_ctype(|| unsafe { host::$name($($argument),*) })
        }
        extern "C" fn with_choice($($argument: $kind,)* locale: usize) -> $answer {
            with_locale(locale, || unsafe { host::$name($($argument),*) })
        }
        $registry.function(stringify!($name), plain as usize);
        $registry.function(concat!(stringify!($name), "_l"), with_choice as usize);
    })*};
}

pub(super) fn register(registry: &mut Registry) {
    in_character_set!(registry,
        btowc(byte: i32) -> i32;
        wctob(character: i32) -> i32;
        mbrlen(text: *const c_char, count: usize, state: usize) -> usize;
        mbrtowc(out: *mut i32, text: *const c_char, count: usize, state: usize) -> usize;
        mbsrtowcs(out: *mut i32, text: *mut *const c_char, count: usize, state: usize) -> usize;
        mbsnrtowcs(out: *mut i32, text: *mut *const c_char, bytes: usize, count: usize, state: usize) -> usize;
        wcrtomb(out: *mut c_char, character: i32, state: usize) -> usize;
        wcsrtombs(out: *mut c_char, text: *mut *const i32, count: usize, state: usize) -> usize;
        wcsnrtombs(out: *mut c_char, text: *mut *const i32, units: usize, count: usize, state: usize) -> usize;
        wcwidth(character: i32) -> i32;
        wcswidth(text: *const i32, count: usize) -> i32;
        iswalnum(character: u32) -> i32;
        iswalpha(character: u32) -> i32;
        iswblank(character: u32) -> i32;
        iswcntrl(character: u32) -> i32;
        iswdigit(character: u32) -> i32;
        iswgraph(character: u32) -> i32;
        iswlower(character: u32) -> i32;
        iswprint(character: u32) -> i32;
        iswpunct(character: u32) -> i32;
        iswspace(character: u32) -> i32;
        iswupper(character: u32) -> i32;
        iswxdigit(character: u32) -> i32;
        towlower(character: u32) -> u32;
        towupper(character: u32) -> u32;
        wcscasecmp(first: *const i32, second: *const i32) -> i32;
        wcsncasecmp(first: *const i32, second: *const i32, count: usize) -> i32;
    );
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "wcscat": wcscat, "wcschr": wcschr, "wcscpy": wcscpy, "wcslen": wcslen, "wcsnlen": wcsnlen,
        "wcscmp": compare, "wcsncmp": compare_start, "wcsncpy": wcsncpy, "wcsrchr": wcsrchr, "wcsstr": wcsstr,
        "wcsncat": wcsncat, "wcsspn": wcsspn, "wcscspn": wcscspn, "wcspbrk": wcspbrk, "wcstod": wcstod,
        "wcstof": wcstof, "wcstof_l": wcstof, "wcstol": wcstoll, "wcstoll": wcstoll, "wcstoul": wcstoull,
        "wcstoull": wcstoull, "wmemcpy": wmemcpy, "wmemmove": wmemmove, "wmemset": wmemset, "wmemcmp": compare_units,
        "mbsinit": mbsinit, "mbsinit_l": mbsinit, "wcsdup": copy_to_new, "wcpcpy": copy_to_end,
        "wcpncpy": copy_bounded_to_end, "wcslcpy": copy_fitting, "wcslcat": append_fitting, "wcstok": wcstok,
        "wcscoll": compare, "wcscoll_l": compare, "wcsxfrm": copy_fitting, "wcsxfrm_l": copy_fitting,
        "wmemchr": wmemchr, "wcstold": wcstod, "wcstod_l": wcstod, "wcstold_l": wcstod, "wcstoimax": wcstoll,
        "wcstoumax": wcstoull, "wcstoll_l": wcstoll, "wcstol_l": wcstoll, "wcstoull_l": wcstoull,
        "wcstoul_l": wcstoull, "wcsftime": date_text, "wcsftime_l": date_text, "wctype": kind_named,
        "wctype_l": kind_named, "iswctype": is_of_kind, "iswctype_l": is_of_kind_in, "wctrans": change_named,
        "wctrans_l": change_named, "towctrans": changed, "towctrans_l": changed_in,
    );
}

// ----- Order: Apple's characters are signed numbers, the host's are not -----

unsafe extern "C" fn compare(first: *const i32, second: *const i32) -> i32 {
    compare_start(first, second, usize::MAX)
}

unsafe extern "C" fn compare_start(first: *const i32, second: *const i32, count: usize) -> i32 {
    for at in 0..count {
        let (one, other) = (*first.add(at), *second.add(at));
        if one != other || one == 0 {
            return one.cmp(&other) as i32;
        }
    }
    0
}

unsafe extern "C" fn compare_units(first: *const i32, second: *const i32, count: usize) -> i32 {
    let differ = (0..count).find(|&at| *first.add(at) != *second.add(at));
    differ.map_or(0, |at| (*first.add(at)).cmp(&*second.add(at)) as i32)
}

// ----- Copies -----

/// `wcsdup`: a copy in the game's own memory, which the game frees.
unsafe extern "C" fn copy_to_new(text: *const i32) -> *mut i32 {
    let units = wcslen(text) + 1;
    let copy: *mut i32 = heap::malloc(units * 4).cast();
    if !copy.is_null() {
        std::ptr::copy_nonoverlapping(text, copy, units);
    }
    copy
}

/// `wcpcpy`: a copy, answering where its final zero is.
unsafe extern "C" fn copy_to_end(to: *mut i32, from: *const i32) -> *mut i32 {
    let length = wcslen(from);
    std::ptr::copy_nonoverlapping(from, to, length + 1);
    to.add(length)
}

/// `wcpncpy`: exactly `count` places are filled, with zeros after a shorter text.
unsafe extern "C" fn copy_bounded_to_end(to: *mut i32, from: *const i32, count: usize) -> *mut i32 {
    let length = wcsnlen(from, count);
    std::ptr::copy_nonoverlapping(from, to, length);
    std::ptr::write_bytes(to.add(length), 0, count - length);
    to.add(length)
}

/// `wcslcpy`: as much as fits, always ended, answering the whole length. It is also `wcsxfrm`,
/// as texts are ordered by their characters' numbers.
unsafe extern "C" fn copy_fitting(to: *mut i32, from: *const i32, room: usize) -> usize {
    let length = wcslen(from);
    if room > 0 {
        let copied = length.min(room - 1);
        std::ptr::copy_nonoverlapping(from, to, copied);
        *to.add(copied) = 0;
    }
    length
}

unsafe extern "C" fn append_fitting(to: *mut i32, from: *const i32, room: usize) -> usize {
    let there = wcsnlen(to, room);
    if there == room {
        return room + wcslen(from);
    }
    there + copy_fitting(to.add(there), from, room - there)
}

/// `wcsftime`, by way of `strftime`: its texts are plain letters in every locale here.
unsafe extern "C" fn date_text(out: *mut i32, room: usize, format: *const i32, date: *const libc::tm) -> usize {
    let mut format = crate::loader::varargs::wide_to_utf8(format);
    format.push(0);
    let mut text = [0u8; LONGEST_DATE];
    let length = libc::strftime(text.as_mut_ptr().cast(), text.len(), format.as_ptr().cast(), date);
    let text = String::from_utf8_lossy(&text[..length]);
    let units = text.chars().count();
    if units >= room {
        return 0;
    }
    for (at, character) in text.chars().chain(['\0']).enumerate() {
        *out.add(at) = character as i32;
    }
    units
}

// ----- Kinds of character: a kind is the bits Apple's table has for it -----

const KINDS: [Kind; 12] = [
    (b"alnum", runes::RUNE_ALPHA | runes::RUNE_DIGIT, host::iswalnum),
    (b"alpha", runes::RUNE_ALPHA, host::iswalpha),
    (b"blank", runes::RUNE_BLANK, host::iswblank),
    (b"cntrl", runes::RUNE_CONTROL, host::iswcntrl),
    (b"digit", runes::RUNE_DIGIT, host::iswdigit),
    (b"graph", runes::RUNE_GRAPHIC, host::iswgraph),
    (b"lower", runes::RUNE_LOWER, host::iswlower),
    (b"print", runes::RUNE_PRINT, host::iswprint),
    (b"punct", runes::RUNE_PUNCTUATION, host::iswpunct),
    (b"space", runes::RUNE_SPACE, host::iswspace),
    (b"upper", runes::RUNE_UPPER, host::iswupper),
    (b"xdigit", runes::RUNE_HEX, host::iswxdigit),
];

unsafe extern "C" fn kind_named(name: *const c_char) -> u32 {
    let name = std::ffi::CStr::from_ptr(name).to_bytes();
    KINDS
        .iter()
        .find(|(known, _, _)| *known == name)
        .map_or(0, |(_, bits, _)| *bits)
}

/// Any of the asked bits will do, as in Apple's table.
extern "C" fn is_of_kind(character: u32, kind: u32) -> i32 {
    let is_any = with_guest_ctype(|| {
        KINDS
            .iter()
            .any(|(_, bits, ask)| bits & kind == *bits && unsafe { ask(character) } != 0)
    });
    i32::from(is_any)
}

extern "C" fn is_of_kind_in(character: u32, kind: u32, locale: usize) -> i32 {
    with_locale(locale, || is_of_kind(character, kind))
}

unsafe extern "C" fn change_named(name: *const c_char) -> i32 {
    match std::ffi::CStr::from_ptr(name).to_bytes() {
        b"tolower" => TO_LOWER,
        b"toupper" => TO_UPPER,
        _ => 0,
    }
}

extern "C" fn changed(character: u32, change: i32) -> u32 {
    with_guest_ctype(|| match change {
        TO_LOWER => unsafe { host::towlower(character) },
        TO_UPPER => unsafe { host::towupper(character) },
        _ => character,
    })
}

extern "C" fn changed_in(character: u32, change: i32, locale: usize) -> u32 {
    with_locale(locale, || changed(character, change))
}
