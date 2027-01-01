//! Apple's locale objects (`locale_t`): `newlocale`, `uselocale`, `localeconv`, `nl_langinfo`.
//!
//! Used by `super::register`, and `with_locale` by the C library's calls that take a `locale_t`.
//! Uses `super::locale` (which names exist, and the thread's character set) and
//! `crate::loader::{symbols, varargs}`.
//!
//! A locale here is "C" throughout, with characters either plain or UTF-8, as `setlocale` has it.
//! The null pointer stands for the C locale and -1 for the one set by `setlocale`, as on Apple.
//! Objects are never freed: there are few, and a game may free one that is still in use.
//!
//! Main parts, in order: constants, the object, `register`, `with_locale`, the calls that make and
//! choose locales, and the number format and texts of the C locale.

use std::cell::Cell;
use std::sync::Mutex;

use super::locale::{
    is_utf8, locale_name, replace_thread_ctype, restore_thread_ctype, APPLE_LC_CTYPE, LONGEST_CHARACTER, LONGEST_UTF8,
};
use super::set_errno;
use crate::loader::symbols::{lasting_text, leak, leak_cstr, Registry};
use crate::loader::varargs;

/// `LC_GLOBAL_LOCALE`, the one `setlocale` sets.
const GLOBAL_LOCALE: usize = usize::MAX;
/// Apple's masks, one bit per category: collation, characters, messages, money, numbers, time.
const MASKS: std::ops::RangeInclusive<i32> = 1..=0x3F;
const CTYPE_MASK: i32 = 1 << 1;
const CATEGORIES: i32 = 6;
/// Apple's order of the mask bits, as `setlocale` categories.
const CATEGORY_OF_BIT: [i32; CATEGORIES as usize] = [1, APPLE_LC_CTYPE, 6, 3, 4, 5];

/// Apple's `struct lconv`. All its one-byte fields say "not known" in the C locale.
#[repr(C)]
struct NumberFormat {
    texts: [usize; 10],
    amounts: [i8; 14],
}

struct Locale {
    utf8: bool,
}

thread_local! {
    /// The locale `uselocale` gave this thread.
    static CHOSEN: Cell<usize> = const { Cell::new(GLOBAL_LOCALE) };
}

/// Apple's `nl_langinfo` texts from number 1 on (0, the character set, follows the locale).
const TEXTS: [&str; 57] = [
    "%a %b %e %H:%M:%S %Y",
    "%m/%d/%y",
    "%H:%M:%S",
    "%I:%M:%S %p",
    "AM",
    "PM",
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sun",
    "Mon",
    "Tue",
    "Wed",
    "Thu",
    "Fri",
    "Sat",
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
    "Jan",
    "Feb",
    "Mar",
    "Apr",
    "May",
    "Jun",
    "Jul",
    "Aug",
    "Sep",
    "Oct",
    "Nov",
    "Dec",
    "",
    "",
    "",
    "",
    "",
    ".",
    "",
    "^[yY]",
    "^[nN]",
    "yes",
    "no",
    "",
    "md",
];

pub(super) fn register(registry: &mut Registry) {
    registry.function("newlocale", new_locale as usize);
    registry.function("duplocale", copy_locale as usize);
    registry.function("freelocale", free_locale as usize);
    registry.function("uselocale", use_locale as usize);
    registry.function("querylocale", name_of_locale as usize);
    registry.function("localeconv", number_format as usize);
    registry.function("localeconv_l", number_format as usize);
    registry.function("nl_langinfo", locale_text as usize);
    registry.function("nl_langinfo_l", text_of_locale as usize);
    registry.data("__mb_cur_max", LONGEST_CHARACTER.as_ptr() as usize);
    registry.function("___mb_cur_max", longest_character as usize);
    registry.function("___mb_cur_max_l", longest_character_of as usize);
}

/// Runs a host call in the character set of the game's `locale`.
pub(crate) fn with_locale<T>(locale: usize, work: impl FnOnce() -> T) -> T {
    let before = replace_thread_ctype(unsafe { utf8_of(locale) });
    let result = super::with_guest_ctype(work);
    restore_thread_ctype(before);
    result
}

/// Whether a locale's characters are UTF-8; `None` for the one `setlocale` sets.
unsafe fn utf8_of(locale: usize) -> Option<bool> {
    match locale {
        0 => Some(false),
        GLOBAL_LOCALE => None,
        _ => Some((*(locale as *const Locale)).utf8),
    }
}

fn in_locale_is_utf8(locale: usize) -> bool {
    with_locale(locale, is_utf8)
}

unsafe extern "C" fn new_locale(mask: i32, name: *const libc::c_char, base: usize) -> usize {
    if mask != 0 && !MASKS.contains(&mask) {
        set_errno(libc::EINVAL);
        return 0;
    }
    let name = String::from_utf8_lossy(varargs::null_terminated_bytes(name)).into_owned();
    let mut utf8 = in_locale_is_utf8(base);
    for (bit, category) in CATEGORY_OF_BIT.into_iter().enumerate() {
        if mask & (1 << bit) == 0 {
            continue;
        }
        let Some(known) = locale_name(category, &name) else {
            set_errno(libc::ENOENT);
            return 0;
        };
        if mask & (1 << bit) == CTYPE_MASK {
            utf8 = known == "UTF-8";
        }
    }
    object(utf8)
}

/// One object per character set does for every locale a game makes.
fn object(utf8: bool) -> usize {
    static OBJECTS: Mutex<[usize; 2]> = Mutex::new([0; 2]);
    let mut objects = OBJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let place = &mut objects[usize::from(utf8)];
    if *place == 0 {
        *place = leak(Locale { utf8 });
    }
    *place
}

extern "C" fn copy_locale(locale: usize) -> usize {
    object(in_locale_is_utf8(locale))
}

extern "C" fn free_locale(_locale: usize) -> i32 {
    0
}

/// `uselocale`: the thread's own locale from now on; null only asks which it is.
unsafe extern "C" fn use_locale(locale: usize) -> usize {
    if locale == 0 {
        return CHOSEN.get();
    }
    replace_thread_ctype(utf8_of(locale));
    CHOSEN.replace(locale)
}

/// `querylocale`: the name for the first category in the mask.
extern "C" fn name_of_locale(mask: i32, locale: usize) -> usize {
    if !MASKS.contains(&mask) {
        set_errno(libc::EINVAL);
        return 0;
    }
    let first = mask & mask.wrapping_neg();
    let utf8 = first == CTYPE_MASK && in_locale_is_utf8(locale);
    lasting_text(if utf8 { "UTF-8" } else { "C" })
}

extern "C" fn number_format() -> usize {
    static FORMAT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *FORMAT.get_or_init(|| {
        let mut texts = [leak_cstr(""); 10];
        texts[0] = leak_cstr(".");
        leak(NumberFormat {
            texts,
            amounts: [i8::MAX; 14],
        })
    })
}

extern "C" fn locale_text(item: i32) -> usize {
    lasting_text(language_text(item))
}

/// What `nl_langinfo` answers for one of Apple's numbers.
pub fn language_text(item: i32) -> &'static str {
    match item {
        0 if is_utf8() => "UTF-8",
        0 => "US-ASCII",
        _ => TEXTS.get(item.wrapping_sub(1) as usize).copied().unwrap_or(""),
    }
}

extern "C" fn text_of_locale(item: i32, locale: usize) -> usize {
    with_locale(locale, || locale_text(item))
}

/// `MB_CUR_MAX`: the most bytes one character can take.
extern "C" fn longest_character() -> i32 {
    if is_utf8() {
        LONGEST_UTF8
    } else {
        1
    }
}

extern "C" fn longest_character_of(locale: usize) -> i32 {
    with_locale(locale, || longest_character())
}
