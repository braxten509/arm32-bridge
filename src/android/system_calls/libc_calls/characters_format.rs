//! Character classes, wide/multibyte UTF-8 text, locale, formatted I/O, and Android logging.
//!
//! Used by `super::handler` to dispatch `is*`, `to*`, `wc*`, `mb*`, `*locale`, `*printf`,
//! `*scanf`, `syslog`, and `__android_log_*`. Uses `super` helpers, `super::stdio_streams`,
//! `super::super::{printf, scanf}`, and `crate::engine::runtime`.
//!
//! Main parts, in order: `WIDE_CLASSES` and `Utf8Step`, `handler` dispatch (character/wide/locale
//! and formatted text/logging), and UTF-8/wide-class/logging helpers.

use super::super::{printf, scanf};
use super::stdio_streams::write_to_file;
use super::{guest_string_in_heap, guest_wide_text, set_errno, write_wide_text};
use crate::engine::runtime::{mem, shared, stop_with_fault, ArgSource, Handler, Ret, VaList};
use crate::handler;

/// The classes wctype() knows, numbered from 1 in this order.
const WIDE_CLASSES: [&str; 12] = [
    "alnum", "alpha", "blank", "cntrl", "digit", "graph", "lower", "print", "punct", "space", "upper", "xdigit",
];

/// What a multibyte call made of the bytes given after those `kept` from
/// before (a state's first bytes: the start of a character, zeros after).
#[derive(Debug, PartialEq)]
pub(super) enum Utf8Step {
    /// A whole character, and how many of the given bytes it took.
    Character(u32, u32),
    /// Not whole yet: every given byte is now kept.
    Incomplete,
    Invalid,
}

#[cfg(target_os = "android")]
extern "C" {
    fn iswalnum(c: u32) -> libc::c_int;
    fn iswalpha(c: u32) -> libc::c_int;
    fn iswblank(c: u32) -> libc::c_int;
    fn iswcntrl(c: u32) -> libc::c_int;
    fn iswdigit(c: u32) -> libc::c_int;
    fn iswgraph(c: u32) -> libc::c_int;
    fn iswlower(c: u32) -> libc::c_int;
    fn iswprint(c: u32) -> libc::c_int;
    fn iswpunct(c: u32) -> libc::c_int;
    fn iswspace(c: u32) -> libc::c_int;
    fn iswupper(c: u32) -> libc::c_int;
    fn iswxdigit(c: u32) -> libc::c_int;
}

#[cfg(target_os = "android")]
mod android_log {
    #[link(name = "log")]
    extern "C" {
        pub fn __android_log_write(priority: i32, tag: *const libc::c_char, text: *const libc::c_char) -> i32;
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- character classes, wide text, and locale ----
        "tolower" | "tolower_l" | "_tolower" => {
            handler!(|uc, args| Ret::U32(unsafe { libc::tolower(args.i32()) } as u32))
        }
        "toupper" | "toupper_l" | "_toupper" => {
            handler!(|uc, args| Ret::U32(unsafe { libc::toupper(args.i32()) } as u32))
        }
        "toascii" => handler!(|uc, args| Ret::U32(args.u32() & 0x7F)),
        "isspace" | "isspace_l" => handler!(|uc, args| Ret::U32((unsafe { libc::isspace(args.i32()) } != 0) as u32)),
        "isupper" | "isupper_l" => handler!(|uc, args| Ret::U32((unsafe { libc::isupper(args.i32()) } != 0) as u32)),
        "isblank" | "isblank_l" => handler!(|uc, args| Ret::U32((unsafe { libc::isblank(args.i32()) } != 0) as u32)),
        "isdigit" | "isdigit_l" => handler!(|uc, args| Ret::U32((unsafe { libc::isdigit(args.i32()) } != 0) as u32)),
        "isxdigit" | "isxdigit_l" => handler!(|uc, args| Ret::U32((unsafe { libc::isxdigit(args.i32()) } != 0) as u32)),
        "isalpha" | "isalpha_l" => handler!(|uc, args| Ret::U32((unsafe { libc::isalpha(args.i32()) } != 0) as u32)),
        "isalnum" | "isalnum_l" => handler!(|uc, args| Ret::U32((unsafe { libc::isalnum(args.i32()) } != 0) as u32)),
        "isascii" => handler!(|uc, args| Ret::U32((args.u32() < 0x80) as u32)),
        "iscntrl" | "iscntrl_l" => handler!(|uc, args| narrow_class(args.i32(), libc::iscntrl)),
        "isgraph" | "isgraph_l" => handler!(|uc, args| narrow_class(args.i32(), libc::isgraph)),
        "isprint" | "isprint_l" => handler!(|uc, args| narrow_class(args.i32(), libc::isprint)),
        "ispunct" | "ispunct_l" => handler!(|uc, args| narrow_class(args.i32(), libc::ispunct)),
        "islower" | "islower_l" => handler!(|uc, args| narrow_class(args.i32(), libc::islower)),
        // Multibyte text is UTF-8 (bionic's only locale). Without `out`, only counts.
        "mbstowcs" => handler!(|uc, args| {
            let (out, text, count) = (args.u32(), args.u32(), args.u32());
            let bytes = mem().null_terminated(text).to_bytes().to_vec();
            let Ok(text) = std::str::from_utf8(&bytes) else {
                set_errno(uc, libc::EILSEQ);
                return Ret::U32(u32::MAX);
            };
            let characters: Vec<char> = text.chars().collect();
            if out == 0 {
                return Ret::U32(characters.len() as u32);
            }
            let written = characters.len().min(count as usize);
            for (i, &character) in characters[..written].iter().enumerate() {
                mem().write_u32(out + i as u32 * 4, character as u32);
            }
            if written < count as usize {
                mem().write_u32(out + written as u32 * 4, 0);
            }
            Ret::U32(written as u32)
        }),
        // Wide printf: the wide format is formatted like printf's and written back as wchar_t.
        // -1 when it doesn't fit (the caller isn't told the size it needs, unlike vsnprintf).
        "vswprintf" => handler!(|uc, args| {
            let (buffer, count, format, list) = (args.u32(), args.u32(), args.u32(), args.u32());
            let format: String = guest_wide_text(format).into_iter().collect();
            let mut list = VaList { pointer: list };
            let text = printf::format_text(mem(), format.as_bytes(), &mut list);
            let text: Vec<char> = String::from_utf8_lossy(&text).chars().collect();
            if count == 0 {
                set_errno(uc, libc::EOVERFLOW);
                return Ret::U32(u32::MAX);
            }
            if text.len() >= count as usize {
                write_wide_text(buffer, &text[..count as usize - 1]);
                set_errno(uc, libc::EOVERFLOW);
                return Ret::U32(u32::MAX);
            }
            write_wide_text(buffer, &text);
            Ret::U32(text.len() as u32)
        }),
        // wchar_t is 32 bits for the guest too; the C library is always UTF-8.
        "wcslen" => handler!(|uc, args| {
            let text = args.u32();
            let mut length = 0;
            while mem().read_u32(text + length * 4) != 0 {
                length += 1;
            }
            Ret::U32(length)
        }),
        "wmemcpy" | "wmemmove" => handler!(|uc, args| {
            let (destination, source, count) = (args.u32(), args.u32(), args.u32());
            unsafe { std::ptr::copy(mem().host(source), mem().host(destination), count as usize * 4) };
            Ret::U32(destination)
        }),
        "wmemset" => handler!(|uc, args| {
            let (destination, value, count) = (args.u32(), args.u32(), args.u32());
            for i in 0..count {
                mem().write_u32(destination + i * 4, value);
            }
            Ret::U32(destination)
        }),
        "wcrtomb" => handler!(|uc, args| {
            let (out, character) = (args.u32(), args.u32());
            if out == 0 {
                return Ret::U32(1);
            }
            let Some(character) = char::from_u32(character) else {
                set_errno(uc, libc::EILSEQ);
                return Ret::U32(u32::MAX);
            };
            let mut bytes = [0u8; 4];
            let encoded = character.encode_utf8(&mut bytes);
            mem().write_bytes(out, encoded.as_bytes());
            Ret::U32(encoded.len() as u32)
        }),
        // mbrtowc(out, text, length, state) / mbtowc(out, text, length) / mbrlen(text, length, state).
        // A character split over calls waits in the state (a NULL state is
        // the function's own); mbtowc keeps none: UTF-8 has no shift states.
        "mbrtowc" | "mbtowc" | "mbrlen" => handler!(|uc, args| {
            static MBRTOWC_STATE: std::sync::Mutex<[u8; 4]> = std::sync::Mutex::new([0; 4]);
            static MBRLEN_STATE: std::sync::Mutex<[u8; 4]> = std::sync::Mutex::new([0; 4]);
            let name = uc.get_data().current_call;
            let out = if name == "mbrlen" { 0 } else { args.u32() };
            let (text, length) = (args.u32(), args.u32());
            let state = if name == "mbtowc" { 0 } else { args.u32() };
            let mut kept = match (name, state) {
                ("mbtowc", _) => [0; 4],
                ("mbrlen", 0) => *MBRLEN_STATE.lock().unwrap_or_else(|poison| poison.into_inner()),
                (_, 0) => *MBRTOWC_STATE.lock().unwrap_or_else(|poison| poison.into_inner()),
                (_, state) => mem().bytes(state, 4).try_into().unwrap(),
            };
            let decoded = if text == 0 {
                // As for an empty string: back to the start (a half-read character there is an error).
                let half_read = kept[0] != 0;
                kept = [0; 4];
                if half_read {
                    Utf8Step::Invalid
                } else {
                    Utf8Step::Character(0, 0)
                }
            } else {
                utf8_step(&mut kept, mem().bytes(text, length.min(4) as usize))
            };
            match (name, state) {
                ("mbtowc", _) => {}
                ("mbrlen", 0) => *MBRLEN_STATE.lock().unwrap_or_else(|poison| poison.into_inner()) = kept,
                (_, 0) => *MBRTOWC_STATE.lock().unwrap_or_else(|poison| poison.into_inner()) = kept,
                (_, state) => mem().write_bytes(state, &kept),
            }
            match decoded {
                Utf8Step::Character(character, used) => {
                    if out != 0 && text != 0 {
                        mem().write_u32(out, character);
                    }
                    Ret::U32(if character == 0 { 0 } else { used })
                }
                // Incomplete: -2 (mbtowc reports it as invalid).
                Utf8Step::Incomplete if name != "mbtowc" => Ret::U32(u32::MAX - 1),
                Utf8Step::Incomplete | Utf8Step::Invalid => {
                    set_errno(uc, libc::EILSEQ);
                    Ret::U32(u32::MAX)
                }
            }
        }),
        // Only the C locale exists, so collating is plain comparing.
        "wcscmp" | "wcscoll" | "wcscoll_l" => handler!(|uc, args| {
            // wchar_t is 4 bytes on both sides.
            let (x, y) = (args.u32(), args.u32());
            let memory = mem();
            let mut i = 0;
            loop {
                let (cx, cy) = (memory.read_u32(x + i * 4) as i32, memory.read_u32(y + i * 4) as i32);
                if cx != cy || cx == 0 {
                    return Ret::U32(cx.cmp(&cy) as i32 as u32);
                }
                i += 1;
            }
        }),
        "wmemchr" => handler!(|uc, args| {
            let (text, character, count) = (args.u32(), args.u32(), args.u32());
            Ret::U32(
                (0..count)
                    .map(|i| text + i * 4)
                    .find(|&at| mem().read_u32(at) == character)
                    .unwrap_or(0),
            )
        }),
        "wmemcmp" => handler!(|uc, args| {
            let (x, y, count) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            for i in 0..count {
                let (cx, cy) = (memory.read_u32(x + i * 4), memory.read_u32(y + i * 4));
                if cx != cy {
                    return Ret::U32(if cx < cy { u32::MAX } else { 1 });
                }
            }
            Ret::U32(0)
        }),
        // C locale: the transformed text is the text itself.
        "wcsxfrm" | "wcsxfrm_l" => handler!(|uc, args| {
            let (destination, source, size) = (args.u32(), args.u32(), args.u32());
            let text = guest_wide_text(source);
            if (text.len() as u32) < size {
                write_wide_text(destination, &text);
            }
            Ret::U32(text.len() as u32)
        }),
        "towlower" | "towlower_l" | "towupper" | "towupper_l" => handler!(|uc, args| {
            let character = args.u32();
            let Some(scalar) = char::from_u32(character) else {
                return Ret::U32(character);
            };
            // Only one-to-one mappings: wide functions can't grow a letter into two.
            let mapped: Vec<char> = if uc.get_data().current_call.starts_with("towlower") {
                scalar.to_lowercase().collect()
            } else {
                scalar.to_uppercase().collect()
            };
            Ret::U32(if mapped.len() == 1 { mapped[0] as u32 } else { character })
        }),
        // wctype(name) -> class number (0 = unknown); iswctype(character, class).
        "wctype" | "wctype_l" => handler!(|uc, args| {
            let name = mem().string(args.u32());
            Ret::U32(
                WIDE_CLASSES
                    .iter()
                    .position(|&class| class == name)
                    .map_or(0, |i| i as u32 + 1),
            )
        }),
        "iswctype" | "iswctype_l" => handler!(|uc, args| {
            let (character, class) = (args.u32(), args.u32());
            let Some(&name) = (class as usize).checked_sub(1).and_then(|i| WIDE_CLASSES.get(i)) else {
                return Ret::U32(0);
            };
            Ret::U32(in_wide_class(character, name) as u32)
        }),
        "iswalnum" | "iswalnum_l" | "iswalpha" | "iswalpha_l" | "iswblank" | "iswblank_l" | "iswcntrl"
        | "iswcntrl_l" | "iswdigit" | "iswdigit_l" | "iswgraph" | "iswgraph_l" | "iswlower" | "iswlower_l"
        | "iswprint" | "iswprint_l" | "iswpunct" | "iswpunct_l" | "iswspace" | "iswspace_l" | "iswupper"
        | "iswupper_l" | "iswxdigit" | "iswxdigit_l" => handler!(|uc, args| {
            let call = uc.get_data().current_call;
            let class = call[3..].strip_suffix("_l").unwrap_or(&call[3..]);
            Ret::U32(in_wide_class(args.u32(), class) as u32)
        }),
        "wcsncpy" => handler!(|uc, args| {
            // Copies up to `count` characters and pads the rest of the count with zeros.
            let (destination, source, count) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let mut ended = false;
            for i in 0..count {
                let code = if ended { 0 } else { memory.read_u32(source + i * 4) };
                ended |= code == 0;
                memory.write_u32(destination + i * 4, code);
            }
            Ret::U32(destination)
        }),
        // UTF-8: only the 7-bit characters are single bytes. EOF and WEOF are -1.
        "btowc" => handler!(|uc, args| {
            let code = args.i32();
            Ret::U32(if (0..0x80).contains(&code) {
                code as u32
            } else {
                u32::MAX
            })
        }),
        "wctob" => handler!(|uc, args| {
            let code = args.u32();
            Ret::U32(if code < 0x80 { code } else { u32::MAX })
        }),
        "wcscpy" => handler!(|uc, args| {
            let (destination, source) = (args.u32(), args.u32());
            let memory = mem();
            let mut i = 0;
            loop {
                let code = memory.read_u32(source + i * 4);
                memory.write_u32(destination + i * 4, code);
                if code == 0 {
                    return Ret::U32(destination);
                }
                i += 1;
            }
        }),
        // Bionic has only the C/UTF-8 locale; one shared handle stands for it.
        "setlocale" => handler!(|uc, args| Ret::U32(shared().cached_cstr("locale:C".to_string(), "C"))),
        "newlocale" | "duplocale" | "uselocale" => handler!(|uc, args| Ret::U32(locale_handle())),
        "freelocale" => handler!(|uc, args| Ret::Void),

        // ---- formatted text and logging ----
        "sprintf" => handler!(|uc, args| {
            let (buffer, format) = (args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            mem().write_bytes(buffer, &text);
            mem().write_u8(buffer + text.len() as u32, 0);
            Ret::U32(text.len() as u32)
        }),
        "snprintf" => handler!(|uc, args| {
            let (buffer, size, format) = (args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            if size > 0 {
                let copy = text.len().min(size as usize - 1);
                mem().write_bytes(buffer, &text[..copy]);
                mem().write_u8(buffer + copy as u32, 0);
            }
            Ret::U32(text.len() as u32)
        }),
        "sscanf" => handler!(|uc, args| {
            let (input, format) = (args.u32(), args.u32());
            Ret::U32(scanf::scan(mem(), input, format, args) as u32)
        }),
        "vsscanf" => handler!(|uc, args| {
            let (input, format, list) = (args.u32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            Ret::U32(scanf::scan(mem(), input, format, &mut list) as u32)
        }),
        "vsnprintf" => handler!(|uc, args| {
            let (buffer, size, format, list) = (args.u32(), args.u32(), args.u32(), args.u32());
            vsnprintf(buffer, size, format, list)
        }),
        "__vsnprintf_chk" => handler!(|uc, args| {
            let (buffer, size, _flags, _buffer_size, format, list) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            vsnprintf(buffer, size, format, list)
        }),
        "vsprintf" => handler!(|uc, args| {
            let (buffer, format, list) = (args.u32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            let text = printf::format(mem(), format, &mut list);
            mem().write_bytes(buffer, &text);
            mem().write_u8(buffer + text.len() as u32, 0);
            Ret::U32(text.len() as u32)
        }),
        "__vsprintf_chk" => handler!(|uc, args| {
            let (buffer, _flags, _size, format, list) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            let text = printf::format(mem(), format, &mut list);
            mem().write_bytes(buffer, &text);
            mem().write_u8(buffer + text.len() as u32, 0);
            Ret::U32(text.len() as u32)
        }),
        "vasprintf" => handler!(|uc, args| {
            let (out, format, list) = (args.u32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            let text = printf::format(mem(), format, &mut list);
            let copy = guest_string_in_heap(&text);
            mem().write_u32(out, copy);
            Ret::U32(text.len() as u32)
        }),
        "fprintf" => handler!(|uc, args| {
            let (file, format) = (args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            write_to_file(file, &text);
            Ret::U32(text.len() as u32)
        }),
        "vfprintf" => handler!(|uc, args| {
            let (file, format, list) = (args.u32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            let text = printf::format(mem(), format, &mut list);
            write_to_file(file, &text);
            Ret::U32(text.len() as u32)
        }),
        "printf" => handler!(|uc, args| {
            let format = args.u32();
            let text = printf::format(mem(), format, args);
            unsafe { libc::write(1, text.as_ptr().cast(), text.len()) };
            Ret::U32(text.len() as u32)
        }),
        "vprintf" => handler!(|uc, args| {
            let (format, list) = (args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            let text = printf::format(mem(), format, &mut list);
            unsafe { libc::write(1, text.as_ptr().cast(), text.len()) };
            Ret::U32(text.len() as u32)
        }),
        "syslog" => handler!(|uc, args| {
            let (priority, format) = (args.u32(), args.u32());
            if format != 0 && super::wide_stdio_errors::syslog_enabled(priority) {
                let text = printf::format(mem(), format, args);
                log_line(priority & 7, "syslog", &text);
            }
            Ret::Void
        }),
        "__android_log_print" => handler!(|uc, args| {
            let (priority, tag, format) = (args.u32(), args.u32(), args.u32());
            if format == 0 {
                return Ret::U32((-libc::EINVAL) as u32);
            }
            let tag = mem().string(tag);
            let text = printf::format(mem(), format, args);
            log_line(priority, &tag, &text);
            Ret::U32(1)
        }),
        "__android_log_vprint" => handler!(|uc, args| {
            let (priority, tag, format, list) = (args.u32(), args.u32(), args.u32(), args.u32());
            if format == 0 {
                return Ret::U32((-libc::EINVAL) as u32);
            }
            let tag = mem().string(tag);
            let mut list = VaList { pointer: list };
            let text = printf::format(mem(), format, &mut list);
            log_line(priority, &tag, &text);
            Ret::U32(1)
        }),
        "__android_log_write" => handler!(|uc, args| {
            let (priority, tag, text) = (args.u32(), args.u32(), args.u32());
            if text == 0 {
                return Ret::U32((-libc::EINVAL) as u32);
            }
            let tag = mem().string(tag);
            let text = mem().null_terminated(text).to_bytes().to_vec();
            log_line(priority, &tag, &text);
            Ret::U32(1)
        }),
        "__android_log_buf_write" => handler!(|uc, args| {
            let (_buffer_id, priority, tag, text) = (args.u32(), args.u32(), args.u32(), args.u32());
            if text == 0 {
                return Ret::U32((-libc::EINVAL) as u32);
            }
            let tag = mem().string(tag);
            let text = mem().null_terminated(text).to_bytes().to_vec();
            log_line(priority, &tag, &text);
            Ret::U32(1)
        }),
        "__android_log_buf_print" => handler!(|uc, args| {
            let (_buffer_id, priority, tag, format) = (args.u32(), args.u32(), args.u32(), args.u32());
            if format == 0 {
                return Ret::U32((-libc::EINVAL) as u32);
            }
            let tag = mem().string(tag);
            let text = printf::format(mem(), format, args);
            log_line(priority, &tag, &text);
            Ret::U32(1)
        }),
        "__android_log_is_loggable" => handler!(|uc, args| {
            let (priority, _tag, default_priority) = (args.i32(), args.u32(), args.i32());
            Ret::U32((priority >= default_priority) as u32)
        }),
        "__android_log_is_loggable_len" => handler!(|uc, args| {
            let (priority, _tag, _length, default_priority) = (args.i32(), args.u32(), args.u32(), args.i32());
            Ret::U32((priority >= default_priority) as u32)
        }),
        "__android_log_assert" => handler!(|uc, args| {
            let (_condition, tag, format) = (args.u32(), args.u32(), args.u32());
            let tag = mem().string(tag);
            let text = if format == 0 {
                Vec::new()
            } else {
                printf::format(mem(), format, args)
            };
            log_line(7, &tag, &text);
            stop_with_fault(uc, format!("game assertion: {}", String::from_utf8_lossy(&text)));
            Ret::Void
        }),
        _ => None,
    }
}

fn vsnprintf(buffer: u32, size: u32, format: u32, list: u32) -> Ret {
    let mut list = VaList { pointer: list };
    let text = printf::format(mem(), format, &mut list);
    if size > 0 {
        let copy = text.len().min(size as usize - 1);
        mem().write_bytes(buffer, &text[..copy]);
        mem().write_u8(buffer + copy as u32, 0);
    }
    Ret::U32(text.len() as u32)
}

pub(super) fn utf8_step(kept: &mut [u8; 4], input: &[u8]) -> Utf8Step {
    let held = kept.iter().position(|&byte| byte == 0).unwrap_or(4);
    let mut bytes = kept[..held].to_vec();
    *kept = [0; 4];
    let Some(&lead) = bytes.first().or(input.first()) else {
        return Utf8Step::Incomplete;
    };
    let needed = match lead {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => return Utf8Step::Invalid,
    };
    let mut used = 0;
    while bytes.len() < needed {
        let Some(&byte) = input.get(used) else { break };
        if !bytes.is_empty() && byte & 0xC0 != 0x80 {
            return Utf8Step::Invalid;
        }
        bytes.push(byte);
        used += 1;
    }
    if bytes.len() < needed {
        kept[..bytes.len()].copy_from_slice(&bytes);
        return Utf8Step::Incomplete;
    }
    match std::str::from_utf8(&bytes).ok().and_then(|text| text.chars().next()) {
        Some(character) => Utf8Step::Character(character as u32, used as u32),
        None => Utf8Step::Invalid,
    }
}

/// Whether a wide character is in one of WIDE_CLASSES. On the phone the answer is bionic's own
/// (Unicode data from ICU4X: unassigned code points aren't printable, only Pd/Ps/Pe/Pc/Po are
/// punctuation); 32-bit and 64-bit wint_t are both 32 bits.
#[cfg(target_os = "android")]
fn in_wide_class(character: u32, class: &str) -> bool {
    let test = match class {
        "alnum" => iswalnum,
        "alpha" => iswalpha,
        "blank" => iswblank,
        "cntrl" => iswcntrl,
        "digit" => iswdigit,
        "graph" => iswgraph,
        "lower" => iswlower,
        "print" => iswprint,
        "punct" => iswpunct,
        "space" => iswspace,
        "upper" => iswupper,
        _ => iswxdigit,
    };
    unsafe { test(character) != 0 }
}

/// Test builds off the phone (PC, qemu) have no bionic: an approximation from Rust's char data
/// (digits are ASCII only here, bionic takes every decimal digit; no unassigned-code-point data).
#[cfg(not(target_os = "android"))]
fn in_wide_class(character: u32, class: &str) -> bool {
    let Some(scalar) = char::from_u32(character) else {
        return false;
    };
    match class {
        "alnum" => scalar.is_alphanumeric(),
        "alpha" => scalar.is_alphabetic(),
        "blank" => scalar == ' ' || scalar == '\t',
        "cntrl" => scalar.is_control(),
        "digit" => scalar.is_ascii_digit(),
        "graph" => !scalar.is_control() && !scalar.is_whitespace(),
        "lower" => scalar.is_lowercase(),
        "print" => !scalar.is_control(),
        "punct" => {
            scalar.is_ascii_punctuation()
                || (!scalar.is_ascii() && !scalar.is_alphanumeric() && !scalar.is_whitespace() && !scalar.is_control())
        }
        "space" => scalar.is_whitespace(),
        "upper" => scalar.is_uppercase(),
        _ => scalar.is_ascii_hexdigit(),
    }
}

/// The C locale's character tests: only 0..=255 (and EOF) are valid arguments.
fn narrow_class(character: i32, test: unsafe extern "C" fn(libc::c_int) -> libc::c_int) -> Ret {
    Ret::U32(((0..=255).contains(&character) && unsafe { test(character) } != 0) as u32)
}

/// The guest's one locale handle (a small zeroed block; bionic never looks inside).
fn locale_handle() -> u32 {
    static HANDLE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *HANDLE.get_or_init(|| shared().misc_alloc(16, 4))
}

pub(super) fn log_line(priority: u32, tag: &str, message: &[u8]) {
    let letter = ["?", "?", "V", "D", "I", "W", "E", "F"]
        .get(priority as usize)
        .copied()
        .unwrap_or("?");
    eprintln!(
        "[game log {letter}/{tag}] {}",
        String::from_utf8_lossy(message).trim_end()
    );
    #[cfg(target_os = "android")]
    {
        let tag = std::ffi::CString::new(format!("arm32:{tag}")).unwrap_or_default();
        let text = std::ffi::CString::new(message.to_vec()).unwrap_or_default();
        unsafe { android_log::__android_log_write(priority as i32, tag.as_ptr(), text.as_ptr()) };
    }
}
