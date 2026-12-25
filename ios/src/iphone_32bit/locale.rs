//! Darwin xlocale `_l` functions, wide-character conversion, and message catalogs for 32-bit games.
//!
//! Used by `super::register_all` and the embedded C++ runtime (`libguest32cxx.so`). Uses
//! `arm32_bridge::android::system_calls::{self, printf, scanf}`, `arm32_bridge::engine::runtime`,
//! `arm32_bridge::engine::apple_error_numbers::darwin_errno`, and `super::system` rune classification tables.
//!
//! One locale exists: `"C"` with UTF-8 multibyte text (`___mb_cur_max_l` is 4). Every `locale_t`
//! shares one handle, `_l` calls ignore their locale argument, and wide classes use Apple's
//! `_CTYPE_*` bits so `libc++`'s `iswctype_l` matches `ctype_base::mask`.
//!
//! Main parts, in order: reused/trailing/wide-class tables, public `register` and `wide_class`,
//! and private registration groups (`locales`, `wide_text`, `formatted_text`, `catalogs`) plus
//! UTF-8 and wide-string helpers.

use std::sync::OnceLock;

use arm32_bridge::android::system_calls::{self, printf, scanf};
use arm32_bridge::engine::apple_error_numbers::darwin_errno;
use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret, Uc};
use arm32_bridge::handler;

use super::function;
use super::system::{
    rune_type, RUNE_ALPHA, RUNE_BLANK, RUNE_CONTROL, RUNE_DIGIT, RUNE_GRAPH, RUNE_LOWER, RUNE_PRINT, RUNE_PUNCT,
    RUNE_SPACE, RUNE_UPPER, RUNE_XDIGIT,
};

/// Android handlers whose signature and behavior match Darwin's directly.
const REUSED: &[&str] = &[
    "strtold",
    "setlocale",
    "wcslen",
    "wcscat",
    "wcschr",
    "wcscmp",
    "wcscpy",
    "wcsncmp",
    "wcsncpy",
    "wcsrchr",
    "wcsstr",
    "wmemchr",
    "wmemcmp",
    "wmemcpy",
    "wmemmove",
    "wmemset",
    "getwc",
    "fputwc",
    "putwc",
    "ungetwc",
    "btowc",
    "wctob",
    "mbrtowc",
    "wcrtomb",
    "strcoll",
    "strxfrm",
    "wcscoll",
    "wcsxfrm",
    "towlower",
    "towupper",
    "wcsftime",
];

/// Pairs `(darwin_l_call, android_handler)` with identical arguments plus an ignored trailing `locale_t`.
const TRAILING_LOCALE: &[(&str, &str)] = &[
    ("btowc_l", "btowc"),
    ("isdigit_l", "isdigit"),
    ("isxdigit_l", "isxdigit"),
    ("mbrlen_l", "mbrlen"),
    ("mbrtowc_l", "mbrtowc"),
    ("mbtowc_l", "mbtowc"),
    ("strcoll_l", "strcoll"),
    ("strftime_l", "strftime"),
    ("strtod_l", "strtod"),
    ("strtof_l", "strtof"),
    ("strtold_l", "strtold"),
    ("strtoll_l", "strtoll"),
    ("strtoull_l", "strtoull"),
    ("strxfrm_l", "strxfrm"),
    ("tolower_l", "tolower"),
    ("toupper_l", "toupper"),
    ("towlower_l", "towlower"),
    ("towupper_l", "towupper"),
    ("wcrtomb_l", "wcrtomb"),
    ("wcscoll_l", "wcscoll"),
    ("wcsxfrm_l", "wcsxfrm"),
    ("wctob_l", "wctob"),
];

/// Pairs `(isw*_l_call, rune_class_bit)` for wide character predicates.
const WIDE_CLASS_CALLS: &[(&str, u32)] = &[
    ("iswalpha_l", RUNE_ALPHA),
    ("iswblank_l", RUNE_BLANK),
    ("iswcntrl_l", RUNE_CONTROL),
    ("iswdigit_l", RUNE_DIGIT),
    ("iswlower_l", RUNE_LOWER),
    ("iswprint_l", RUNE_PRINT),
    ("iswpunct_l", RUNE_PUNCT),
    ("iswspace_l", RUNE_SPACE),
    ("iswupper_l", RUNE_UPPER),
    ("iswxdigit_l", RUNE_XDIGIT),
];

const UTF8_MAX_BYTES: u32 = 4;
const LCONV_SIZE: u32 = 56;
const LCONV_STRING_COUNT: u32 = 10;
const LCONV_CHAR_COUNT: usize = 14;
const CHAR_MAX_BYTE: u8 = 127;

/// Registers Darwin xlocale, wide-string, formatted `_l`, and message-catalog C functions.
pub fn register() {
    for &name in REUSED {
        function(
            name,
            system_calls::handler_for(name).unwrap_or_else(|| panic!("no Android handler for {name}")),
        );
    }
    for &(name, android) in TRAILING_LOCALE {
        assert!(
            system_calls::handler_for(android).is_some(),
            "no Android handler for {android}"
        );
        function(name, without_locale);
    }
    for &(name, _) in WIDE_CLASS_CALLS {
        function(name, wide_class_call);
    }
    locales();
    wide_text();
    formatted_text();
    catalogs();
}

/// Returns Apple's `_CTYPE_*` class bits for a wide character (ASCII table below 128, Unicode above).
pub fn wide_class(code: u32) -> u32 {
    if code < 128 {
        return rune_type(code as i32) & !0xFF;
    }
    let Some(character) = char::from_u32(code) else {
        return 0;
    };
    let blank = matches!(
        character,
        '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    );
    let mut bits = 0;
    for (condition, bit) in [
        (character.is_alphabetic(), RUNE_ALPHA),
        (character.is_control(), RUNE_CONTROL),
        (character.is_lowercase(), RUNE_LOWER),
        (character.is_uppercase(), RUNE_UPPER),
        (character.is_whitespace(), RUNE_SPACE),
        (blank, RUNE_BLANK),
        (!character.is_control() && !character.is_whitespace(), RUNE_GRAPH),
        (!character.is_control(), RUNE_PRINT),
        (
            !character.is_control() && !character.is_whitespace() && !character.is_alphanumeric(),
            RUNE_PUNCT,
        ),
    ] {
        if condition {
            bits |= bit;
        }
    }
    bits
}

/// Runs a Darwin `_l` function as its plain Android counterpart (with `current_call` updated).
fn without_locale(uc: &mut Uc, args: &mut Args) -> Ret {
    let name = uc.get_data().current_call;
    let &(_, android) = TRAILING_LOCALE
        .iter()
        .find(|(darwin, _)| *darwin == name)
        .expect("registered by register()");
    let handler = system_calls::handler_for(android).expect("checked by register()");
    uc.get_data_mut().current_call = android;
    let result = handler(uc, args);
    uc.get_data_mut().current_call = name;
    result
}

fn wide_class_call(uc: &mut Uc, args: &mut Args) -> Ret {
    let name = uc.get_data().current_call;
    let &(_, bit) = WIDE_CLASS_CALLS
        .iter()
        .find(|(call, _)| *call == name)
        .expect("registered by register()");
    Ret::U32((wide_class(args.u32()) & bit != 0) as u32)
}

/// Returns the single non-null `locale_t` handle (`LC_GLOBAL_LOCALE` is -1).
fn locale_handle() -> u32 {
    static HANDLE: OnceLock<u32> = OnceLock::new();
    *HANDLE.get_or_init(|| super::alloc_permanent(16, 4))
}

/// Builds the C locale `struct lconv` (Darwin armv7: ten strings, then fourteen `CHAR_MAX` bytes).
fn default_lconv() -> u32 {
    static LCONV: OnceLock<u32> = OnceLock::new();
    *LCONV.get_or_init(|| {
        let address = super::alloc_permanent(LCONV_SIZE, 4);
        let (point, empty) = (super::cstring_permanent("."), super::cstring_permanent(""));
        for i in 0..LCONV_STRING_COUNT {
            mem().write_u32(address + i * 4, if i == 0 { point } else { empty });
        }
        mem().write_bytes(address + LCONV_STRING_COUNT * 4, &[CHAR_MAX_BYTE; LCONV_CHAR_COUNT]);
        address
    })
}

fn locales() {
    // newlocale(mask, name, base)
    function("newlocale", handler!(|uc, args| Ret::U32(locale_handle())).unwrap());
    function("freelocale", handler!(|uc, args| Ret::U32(0)).unwrap());
    function(
        "___mb_cur_max_l",
        handler!(|uc, args| Ret::U32(UTF8_MAX_BYTES)).unwrap(),
    );
    // int __mb_cur_max (Darwin's MB_CUR_MAX), matching ___mb_cur_max_l.
    super::data_bytes("__mb_cur_max", UTF8_MAX_BYTES.to_le_bytes().to_vec(), 4);
    function("localeconv", handler!(|_uc, _args| Ret::U32(default_lconv())).unwrap());
    function("localeconv_l", handler!(|uc, args| Ret::U32(default_lconv())).unwrap());
    function(
        "iswctype_l",
        handler!(|uc, args| {
            let (code, mask) = (args.u32(), args.u32());
            Ret::U32((wide_class(code) & mask != 0) as u32)
        })
        .unwrap(),
    );
}

/// Reads a null-terminated 32-bit wide string from guest memory.
fn read_wide(address: u32) -> Vec<u32> {
    (0..)
        .map(|i| mem().read_u32(address + i * 4))
        .take_while(|&code| code != 0)
        .collect()
}

fn write_wide(address: u32, text: &[char]) {
    for (i, &character) in text.iter().enumerate() {
        mem().write_u32(address + i as u32 * 4, character as u32);
    }
    mem().write_u32(address + text.len() as u32 * 4, 0);
}

fn set_errno(uc: &Uc, linux: i32) {
    mem().write_u32(uc.get_data().errno_slot, darwin_errno(linux) as u32);
}

/// Returns this host thread's `errno` pointer.
fn host_errno() -> *mut libc::c_int {
    #[cfg(target_os = "android")]
    return unsafe { libc::__errno() };
    #[cfg(not(target_os = "android"))]
    return unsafe { libc::__errno_location() };
}

/// Parses a guest wide number with host `strto*`, propagating errno and writing `*end_out`.
fn wide_number<Value>(
    uc: &Uc,
    text: u32,
    end_out: u32,
    parse: impl FnOnce(*const libc::c_char, *mut *mut libc::c_char) -> Value,
) -> Value {
    let mut bytes: Vec<u8> = read_wide(text)
        .into_iter()
        .take_while(|&code| code < 128)
        .map(|code| code as u8)
        .collect();
    bytes.push(0);
    let mut end: *mut libc::c_char = std::ptr::null_mut();
    unsafe { *host_errno() = 0 };
    let value = parse(bytes.as_ptr() as *const libc::c_char, &mut end);
    let errno = unsafe { *host_errno() };
    if errno != 0 {
        set_errno(uc, errno);
    }
    if end_out != 0 {
        let used = end as usize - bytes.as_ptr() as usize;
        mem().write_u32(end_out, text + used as u32 * 4);
    }
    value
}

/// Returns the expected UTF-8 sequence length from its lead byte, or `None` if invalid.
fn utf8_length(first: u8) -> Option<u32> {
    match first {
        0..=0x7F => Some(1),
        _ if first >> 5 == 0b110 => Some(2),
        _ if first >> 4 == 0b1110 => Some(3),
        _ if first >> 3 == 0b11110 => Some(4),
        _ => None,
    }
}

/// Converts UTF-8 at `*source` (up to `byte_limit` bytes) into at most `length` wide chars at `out`.
fn multibyte_to_wide(uc: &Uc, out: u32, source: u32, byte_limit: Option<u32>, length: u32) -> Ret {
    let start = mem().read_u32(source);
    let (mut at, mut count) = (start, 0u32);
    loop {
        if out != 0 && count >= length {
            break;
        }
        let left = byte_limit.map(|limit| limit - (at - start));
        if left == Some(0) {
            break;
        }
        let first = mem().read_u8(at);
        if first == 0 {
            if out != 0 {
                mem().write_u32(out + count * 4, 0);
                mem().write_u32(source, 0);
            }
            return Ret::U32(count);
        }
        let Some(size) = utf8_length(first) else {
            set_errno(uc, libc::EILSEQ);
            if out != 0 {
                mem().write_u32(source, at);
            }
            return Ret::U32(u32::MAX);
        };
        if left.is_some_and(|left| left < size) {
            break;
        }
        let Some(character) = std::str::from_utf8(mem().bytes(at, size as usize))
            .ok()
            .and_then(|text| text.chars().next())
        else {
            set_errno(uc, libc::EILSEQ);
            if out != 0 {
                mem().write_u32(source, at);
            }
            return Ret::U32(u32::MAX);
        };
        if out != 0 {
            mem().write_u32(out + count * 4, character as u32);
        }
        at += size;
        count += 1;
    }
    if out != 0 {
        mem().write_u32(source, at);
    }
    Ret::U32(count)
}

fn wide_text() {
    function(
        "wcstol",
        handler!(|uc, args| {
            let (text, end, base) = (args.u32(), args.u32(), args.i32());
            let value = wide_number(uc, text, end, |text, end| unsafe { libc::strtoll(text, end, base) });
            let clamped = value.clamp(i32::MIN as i64, i32::MAX as i64);
            if clamped != value {
                set_errno(uc, libc::ERANGE);
            }
            Ret::U32(clamped as i32 as u32)
        })
        .unwrap(),
    );
    function(
        "wcstoul",
        handler!(|uc, args| {
            let (text, end, base) = (args.u32(), args.u32(), args.i32());
            let value = wide_number(uc, text, end, |text, end| unsafe { libc::strtoull(text, end, base) });
            // Negative inputs like "-5" wrap modulo 2^32, matching 32-bit strtoul.
            if value > u32::MAX as u64 && value < u64::MAX - u32::MAX as u64 {
                set_errno(uc, libc::ERANGE);
                return Ret::U32(u32::MAX);
            }
            Ret::U32(value as u32)
        })
        .unwrap(),
    );
    function(
        "wcstoll",
        handler!(|uc, args| {
            let (text, end, base) = (args.u32(), args.u32(), args.i32());
            Ret::U64(wide_number(uc, text, end, |text, end| unsafe { libc::strtoll(text, end, base) }) as u64)
        })
        .unwrap(),
    );
    function(
        "wcstoull",
        handler!(|uc, args| {
            let (text, end, base) = (args.u32(), args.u32(), args.i32());
            Ret::U64(wide_number(uc, text, end, |text, end| unsafe {
                libc::strtoull(text, end, base)
            }))
        })
        .unwrap(),
    );
    // On armv7 Darwin, long double has the same 64-bit representation as double.
    for name in ["wcstod", "wcstold"] {
        function(
            name,
            handler!(|uc, args| {
                let (text, end) = (args.u32(), args.u32());
                Ret::F64(wide_number(uc, text, end, |text, end| unsafe {
                    libc::strtod(text, end)
                }))
            })
            .unwrap(),
        );
    }
    function(
        "wcstof",
        handler!(|uc, args| {
            let (text, end) = (args.u32(), args.u32());
            Ret::F32(wide_number(uc, text, end, |text, end| unsafe {
                libc::strtof(text, end)
            }))
        })
        .unwrap(),
    );
    // mbsrtowcs_l(out, &source, length, state, locale)
    function(
        "mbsrtowcs_l",
        handler!(|uc, args| {
            let (out, source, length) = (args.u32(), args.u32(), args.u32());
            multibyte_to_wide(uc, out, source, None, length)
        })
        .unwrap(),
    );
    // mbsnrtowcs_l(out, &source, bytes, length, state, locale)
    function(
        "mbsnrtowcs_l",
        handler!(|uc, args| {
            let (out, source, bytes, length) = (args.u32(), args.u32(), args.u32(), args.u32());
            multibyte_to_wide(uc, out, source, Some(bytes), length)
        })
        .unwrap(),
    );
    // wcsnrtombs_l(out, &source, characters, length, state, locale): stops before overflow; null out counts.
    function(
        "wcsnrtombs_l",
        handler!(|uc, args| {
            let (out, source, characters, length) = (args.u32(), args.u32(), args.u32(), args.u32());
            let start = mem().read_u32(source);
            let mut written = 0u32;
            for i in 0..characters {
                let code = mem().read_u32(start + i * 4);
                if code == 0 {
                    if out != 0 {
                        if written >= length {
                            mem().write_u32(source, start + i * 4);
                            return Ret::U32(written);
                        }
                        mem().write_u8(out + written, 0);
                        mem().write_u32(source, 0);
                    }
                    return Ret::U32(written);
                }
                let Some(character) = char::from_u32(code) else {
                    set_errno(uc, libc::EILSEQ);
                    if out != 0 {
                        mem().write_u32(source, start + i * 4);
                    }
                    return Ret::U32(u32::MAX);
                };
                let mut buffer = [0u8; 4];
                let encoded = character.encode_utf8(&mut buffer).as_bytes();
                if out != 0 {
                    if written + encoded.len() as u32 > length {
                        mem().write_u32(source, start + i * 4);
                        return Ret::U32(written);
                    }
                    mem().write_bytes(out + written, encoded);
                }
                written += encoded.len() as u32;
            }
            if out != 0 {
                mem().write_u32(source, start + characters * 4);
            }
            Ret::U32(written)
        })
        .unwrap(),
    );
}

fn formatted_text() {
    // snprintf_l(buffer, size, locale, format, ...)
    function(
        "snprintf_l",
        handler!(|uc, args| {
            let (buffer, size, _locale, format) = (args.u32(), args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            if size > 0 {
                let copy = text.len().min(size as usize - 1);
                mem().write_bytes(buffer, &text[..copy]);
                mem().write_u8(buffer + copy as u32, 0);
            }
            Ret::U32(text.len() as u32)
        })
        .unwrap(),
    );
    // asprintf_l(&out, locale, format, ...)
    function(
        "asprintf_l",
        handler!(|uc, args| {
            let (out, _locale, format) = (args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            let buffer = super::alloc(text.len() as u32 + 1);
            if buffer == 0 {
                set_errno(uc, libc::ENOMEM);
                return Ret::U32(u32::MAX);
            }
            mem().write_bytes(buffer, &text);
            mem().write_u8(buffer + text.len() as u32, 0);
            mem().write_u32(out, buffer);
            Ret::U32(text.len() as u32)
        })
        .unwrap(),
    );
    // sscanf_l(input, locale, format, ...)
    function(
        "sscanf_l",
        handler!(|uc, args| {
            let (input, _locale, format) = (args.u32(), args.u32(), args.u32());
            Ret::U32(scanf::scan(mem(), input, format, args) as u32)
        })
        .unwrap(),
    );
    // swprintf(buffer, size, wide format, ...): returns -1 when it does not fit.
    function(
        "swprintf",
        handler!(|uc, args| {
            let (buffer, size, format) = (args.u32(), args.u32(), args.u32());
            let format: String = read_wide(format).into_iter().filter_map(char::from_u32).collect();
            let text = printf::format_text(mem(), format.as_bytes(), args);
            let text: Vec<char> = String::from_utf8_lossy(&text).chars().collect();
            if size == 0 || text.len() >= size as usize {
                if size > 0 {
                    write_wide(buffer, &text[..size as usize - 1]);
                }
                set_errno(uc, libc::EOVERFLOW);
                return Ret::U32(u32::MAX);
            }
            write_wide(buffer, &text);
            Ret::U32(text.len() as u32)
        })
        .unwrap(),
    );
}

/// Registers POSIX message catalogs (`std::messages`) returning the caller's default text.
fn catalogs() {
    function("catopen", handler!(|uc, args| Ret::U32(u32::MAX)).unwrap());
    // catgets(catalog, set, number, default)
    function(
        "catgets",
        handler!(|uc, args| {
            let (_catalog, _set, _number, default) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(default)
        })
        .unwrap(),
    );
    function("catclose", handler!(|uc, args| Ret::U32(0)).unwrap());
}
