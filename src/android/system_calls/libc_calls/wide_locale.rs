//! Multibyte UTF-8, UTF-16/UTF-32 (`<uchar.h>`), and C-locale `localeconv` handlers.
//!
//! Used by `super::handler`. Uses `super::set_errno` and `crate::engine::runtime`.
//!
//! Android bionic's multibyte encoding is always UTF-8 and `wchar_t` is 32-bit UTF-32. `c16rtomb`
//! and `mbrtoc16` track pending UTF-16 surrogates in the caller's 4-byte `mbstate_t` (or a
//! fallback static slot when `ps` is null).
//!
//! Main parts, in order: `handler` dispatch, UTF-8/UTF-32 batch converters, UTF-16/UTF-32
//! `<uchar.h>` converters, and cached 32-bit `struct lconv`.

use std::sync::Mutex;

use super::characters_format::{utf8_step, Utf8Step};
use super::set_errno;
use crate::engine::runtime::{mem, shared, ArgSource, Handler, Ret, Uc};
use crate::handler;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__ctype_get_mb_cur_max" => handler!(|uc, args| Ret::U32(4)),
        "localeconv" => handler!(|uc, args| Ret::U32(posix_locale_conv())),
        "nl_langinfo" | "nl_langinfo_l" => handler!(|uc, args| {
            let item = args.i32();
            let text = bionic_langinfo_text(item);
            Ret::U32(shared().cached_cstr(format!("langinfo:{item}"), text))
        }),
        "wctrans" | "wctrans_l" => handler!(|uc, args| {
            let name_address = args.u32();
            if name_address == 0 {
                return Ret::U32(0);
            }
            let token = match mem().string(name_address).as_str() {
                "tolower" => 1u32,
                "toupper" => 2u32,
                _ => 0u32,
            };
            Ret::U32(token)
        }),
        "towctrans" | "towctrans_l" => handler!(|uc, args| {
            let (character, mapping) = (args.u32(), args.u32());
            let mapped = match mapping {
                1 => map_wide_case(character, false),
                2 => map_wide_case(character, true),
                _ => character,
            };
            Ret::U32(mapped)
        }),
        "mblen" => handler!(|uc, args| {
            let (text, limit) = (args.u32(), args.u32());
            if text == 0 || limit == 0 {
                return Ret::U32(0);
            }
            let chunk = read_bounded_utf8_chunk(text, limit);
            let mut kept = [0u8; 4];
            match utf8_step(&mut kept, &chunk) {
                Utf8Step::Character(0, _) => Ret::U32(0),
                Utf8Step::Character(_, used) => Ret::U32(used),
                Utf8Step::Incomplete | Utf8Step::Invalid => {
                    set_errno(uc, libc::EILSEQ);
                    Ret::U32(u32::MAX)
                }
            }
        }),
        "mbsinit" => handler!(|uc, args| {
            let state = args.u32();
            Ret::U32((state == 0 || mem().read_u32(state) == 0) as u32)
        }),
        "wctomb" => handler!(|uc, args| {
            let (out, character) = (args.u32(), args.u32());
            if out == 0 {
                return Ret::U32(0); // UTF-8 is stateless.
            }
            let Some(scalar) = char::from_u32(character) else {
                set_errno(uc, libc::EILSEQ);
                return Ret::U32(u32::MAX);
            };
            let mut encoded = [0u8; 4];
            let bytes = scalar.encode_utf8(&mut encoded).as_bytes();
            mem().write_bytes(out, bytes);
            Ret::U32(bytes.len() as u32)
        }),
        "wcstombs" => handler!(|uc, args| {
            let (out, source, limit) = (args.u32(), args.u32(), args.u32());
            let mut source_cursor = source;
            wide_to_multibyte(uc, out, &mut source_cursor, u32::MAX, limit)
        }),
        "wcsrtombs" => handler!(|uc, args| {
            let (out, source_pointer, limit, _state) = (args.u32(), args.u32(), args.u32(), args.u32());
            let mut cursor = mem().read_u32(source_pointer);
            let result = wide_to_multibyte(uc, out, &mut cursor, u32::MAX, limit);
            if out != 0 {
                mem().write_u32(source_pointer, cursor);
            }
            result
        }),
        "wcsnrtombs" => handler!(|uc, args| {
            let (out, source_pointer, max_chars, limit, _state) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let mut cursor = mem().read_u32(source_pointer);
            let result = wide_to_multibyte(uc, out, &mut cursor, max_chars, limit);
            if out != 0 {
                mem().write_u32(source_pointer, cursor);
            }
            result
        }),
        "mbsrtowcs" => handler!(|uc, args| {
            let (out, source_pointer, limit, _state) = (args.u32(), args.u32(), args.u32(), args.u32());
            let mut cursor = mem().read_u32(source_pointer);
            let result = multibyte_to_wide(uc, out, &mut cursor, u32::MAX, limit);
            if out != 0 {
                mem().write_u32(source_pointer, cursor);
            }
            result
        }),
        "mbsnrtowcs" => handler!(|uc, args| {
            let (out, source_pointer, max_bytes, limit, _state) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let mut cursor = mem().read_u32(source_pointer);
            let result = multibyte_to_wide(uc, out, &mut cursor, max_bytes, limit);
            if out != 0 {
                mem().write_u32(source_pointer, cursor);
            }
            result
        }),
        "c32rtomb" => handler!(|uc, args| {
            let (out, character, state) = (args.u32(), args.u32(), args.u32());
            if out == 0 {
                if state != 0 {
                    mem().write_u32(state, 0);
                }
                return Ret::U32(1);
            }
            let Some(scalar) = char::from_u32(character) else {
                set_errno(uc, libc::EILSEQ);
                return Ret::U32(u32::MAX);
            };
            let mut encoded = [0u8; 4];
            let bytes = scalar.encode_utf8(&mut encoded).as_bytes();
            mem().write_bytes(out, bytes);
            Ret::U32(bytes.len() as u32)
        }),
        "c16rtomb" => handler!(|uc, args| {
            let (out, unit, state) = (args.u32(), args.u32() as u16, args.u32());
            encode_utf16_to_utf8(uc, out, unit, state)
        }),
        "mbrtoc32" => handler!(|uc, args| {
            let (out, text, limit, state) = (args.u32(), args.u32(), args.u32(), args.u32());
            decode_utf8_to_utf32(uc, out, text, limit, state)
        }),
        "mbrtoc16" => handler!(|uc, args| {
            let (out, text, limit, state) = (args.u32(), args.u32(), args.u32(), args.u32());
            decode_utf8_to_utf16(uc, out, text, limit, state)
        }),
        _ => None,
    }
}

fn wide_to_multibyte(uc: &Uc, out: u32, cursor: &mut u32, max_chars: u32, limit: u32) -> Ret {
    let memory = mem();
    let mut written = 0u32;
    let mut consumed = 0u32;
    while consumed < max_chars && (out == 0 || written < limit) {
        let code = memory.read_u32(*cursor);
        if code == 0 {
            if out != 0 {
                memory.write_u8(out + written, 0);
                *cursor = 0;
            }
            return Ret::U32(written);
        }
        let Some(scalar) = char::from_u32(code) else {
            set_errno(uc, libc::EILSEQ);
            return Ret::U32(u32::MAX);
        };
        let mut encoded = [0u8; 4];
        let bytes = scalar.encode_utf8(&mut encoded).as_bytes();
        if out != 0 && written + bytes.len() as u32 > limit {
            return Ret::U32(written);
        }
        if out != 0 {
            memory.write_bytes(out + written, bytes);
        }
        written += bytes.len() as u32;
        *cursor += 4;
        consumed += 1;
    }
    Ret::U32(written)
}

fn multibyte_to_wide(uc: &Uc, out: u32, cursor: &mut u32, max_bytes: u32, limit: u32) -> Ret {
    let memory = mem();
    let mut written = 0u32;
    let mut remaining = max_bytes;
    while remaining > 0 && (out == 0 || written < limit) {
        let first = memory.read_u8(*cursor);
        if first == 0 {
            if out != 0 {
                memory.write_u32(out + written * 4, 0);
                *cursor = 0;
            }
            return Ret::U32(written);
        }
        let width = utf8_width(first);
        if width == 0 {
            set_errno(uc, libc::EILSEQ);
            return Ret::U32(u32::MAX);
        }
        let mut sequence = [0u8; 4];
        let mut available = 0usize;
        while available < width && (available as u32) < remaining {
            let byte = memory.read_u8(*cursor + available as u32);
            if available > 0 && byte == 0 {
                set_errno(uc, libc::EILSEQ);
                return Ret::U32(u32::MAX);
            }
            sequence[available] = byte;
            available += 1;
        }
        if available < width {
            break;
        }
        let Ok(text) = std::str::from_utf8(&sequence[..width]) else {
            set_errno(uc, libc::EILSEQ);
            return Ret::U32(u32::MAX);
        };
        let character = text.chars().next().unwrap();
        if out != 0 {
            memory.write_u32(out + written * 4, character as u32);
        }
        written += 1;
        *cursor += width as u32;
        remaining -= width as u32;
    }
    Ret::U32(written)
}

fn utf8_width(lead: u8) -> usize {
    match lead {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    }
}

fn encode_utf16_to_utf8(uc: &Uc, out: u32, unit: u16, state: u32) -> Ret {
    static INTERNAL_HIGH: Mutex<u16> = Mutex::new(0);
    if out == 0 {
        if state != 0 {
            mem().write_u32(state, 0);
        } else {
            *INTERNAL_HIGH.lock().unwrap_or_else(|poison| poison.into_inner()) = 0;
        }
        return Ret::U32(1);
    }
    let pending = if state != 0 {
        mem().read_u32(state) as u16
    } else {
        *INTERNAL_HIGH.lock().unwrap_or_else(|poison| poison.into_inner())
    };
    let set_pending = |value: u16| {
        if state != 0 {
            mem().write_u32(state, value as u32);
        } else {
            *INTERNAL_HIGH.lock().unwrap_or_else(|poison| poison.into_inner()) = value;
        }
    };
    let scalar = if unit == 0 {
        set_pending(0);
        if pending != 0 {
            set_errno(uc, libc::EILSEQ);
            return Ret::U32(u32::MAX);
        }
        Some('\0')
    } else if (0xD800..=0xDBFF).contains(&unit) {
        if pending != 0 {
            set_errno(uc, libc::EILSEQ);
            return Ret::U32(u32::MAX);
        }
        set_pending(unit);
        return Ret::U32(0);
    } else if (0xDC00..=0xDFFF).contains(&unit) {
        if !(0xD800..=0xDBFF).contains(&pending) {
            set_errno(uc, libc::EILSEQ);
            return Ret::U32(u32::MAX);
        }
        let high = (pending as u32) - 0xD800;
        let low = (unit as u32) - 0xDC00;
        set_pending(0);
        char::from_u32(0x10000 + ((high << 10) | low))
    } else if pending != 0 {
        set_errno(uc, libc::EILSEQ);
        return Ret::U32(u32::MAX);
    } else {
        char::from_u32(unit as u32)
    };
    let Some(scalar) = scalar else {
        set_errno(uc, libc::EILSEQ);
        return Ret::U32(u32::MAX);
    };
    let mut encoded = [0u8; 4];
    let bytes = scalar.encode_utf8(&mut encoded).as_bytes();
    mem().write_bytes(out, bytes);
    Ret::U32(bytes.len() as u32)
}

fn decode_utf8_to_utf32(uc: &Uc, out: u32, text: u32, limit: u32, state: u32) -> Ret {
    static INTERNAL_STATE: Mutex<[u8; 4]> = Mutex::new([0; 4]);
    let mut kept = if state != 0 {
        mem().bytes(state, 4).try_into().unwrap()
    } else {
        *INTERNAL_STATE.lock().unwrap_or_else(|poison| poison.into_inner())
    };
    let decoded = if text == 0 {
        let half_read = kept[0] != 0;
        kept = [0; 4];
        if half_read {
            Utf8Step::Invalid
        } else {
            Utf8Step::Character(0, 0)
        }
    } else {
        let chunk = read_bounded_utf8_chunk(text, limit);
        utf8_step(&mut kept, &chunk)
    };
    if state != 0 {
        mem().write_bytes(state, &kept);
    } else {
        *INTERNAL_STATE.lock().unwrap_or_else(|poison| poison.into_inner()) = kept;
    }
    match decoded {
        Utf8Step::Character(character, used) => {
            if out != 0 && text != 0 {
                mem().write_u32(out, character);
            }
            Ret::U32(if character == 0 { 0 } else { used })
        }
        Utf8Step::Incomplete => Ret::U32(u32::MAX - 1),
        Utf8Step::Invalid => {
            set_errno(uc, libc::EILSEQ);
            Ret::U32(u32::MAX)
        }
    }
}

fn decode_utf8_to_utf16(uc: &Uc, out: u32, text: u32, limit: u32, state: u32) -> Ret {
    // State bytes [0..4]: either pending UTF-16 low surrogate (`[0xFF, 0xFE, lo, hi]`) or partial UTF-8 bytes.
    static INTERNAL_STATE: Mutex<[u8; 4]> = Mutex::new([0; 4]);
    let mut kept = if state != 0 {
        mem().bytes(state, 4).try_into().unwrap()
    } else {
        *INTERNAL_STATE.lock().unwrap_or_else(|poison| poison.into_inner())
    };
    let save = |bytes: [u8; 4]| {
        if state != 0 {
            mem().write_bytes(state, &bytes);
        } else {
            *INTERNAL_STATE.lock().unwrap_or_else(|poison| poison.into_inner()) = bytes;
        }
    };
    if text == 0 {
        let dirty = kept != [0; 4];
        save([0; 4]);
        if dirty {
            set_errno(uc, libc::EILSEQ);
            return Ret::U32(u32::MAX);
        }
        return Ret::U32(0);
    }
    if kept[0] == 0xFF && kept[1] == 0xFE {
        let low = u16::from_le_bytes([kept[2], kept[3]]);
        if out != 0 {
            mem().write_u16(out, low);
        }
        save([0; 4]);
        return Ret::U32(u32::MAX - 2);
    }
    let chunk = read_bounded_utf8_chunk(text, limit);
    let decoded = utf8_step(&mut kept, &chunk);
    match decoded {
        Utf8Step::Character(character, used) => {
            let scalar = char::from_u32(character).unwrap_or('\u{FFFD}');
            let mut units = [0u16; 2];
            let encoded = scalar.encode_utf16(&mut units);
            if out != 0 {
                mem().write_u16(out, encoded[0]);
            }
            if encoded.len() == 2 {
                let low = encoded[1].to_le_bytes();
                save([0xFF, 0xFE, low[0], low[1]]);
            } else {
                save([0; 4]);
            }
            Ret::U32(if character == 0 { 0 } else { used })
        }
        Utf8Step::Incomplete => {
            save(kept);
            Ret::U32(u32::MAX - 1)
        }
        Utf8Step::Invalid => {
            save([0; 4]);
            set_errno(uc, libc::EILSEQ);
            Ret::U32(u32::MAX)
        }
    }
}

/// Reads up to 4 bytes from `text` without crossing `limit` or past a NUL byte.
fn read_bounded_utf8_chunk(text: u32, limit: u32) -> Vec<u8> {
    let memory = mem();
    let max_bytes = limit.min(4);
    let mut chunk = Vec::with_capacity(max_bytes as usize);
    for offset in 0..max_bytes {
        let byte = memory.read_u8(text + offset);
        chunk.push(byte);
        if byte == 0 {
            break;
        }
    }
    chunk
}

/// Allocates and caches a 32-bit C/POSIX `struct lconv` (10 pointers + 14 `CHAR_MAX` bytes).
///
/// Plain `char` is unsigned on Android ARM32 (`__CHAR_UNSIGNED__`), so `CHAR_MAX` is `255`.
fn posix_locale_conv() -> u32 {
    static LCONV: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *LCONV.get_or_init(|| {
        let dot = shared().cached_cstr("lconv:dot".to_string(), ".");
        let empty = shared().cached_cstr("lconv:empty".to_string(), "");
        let address = shared().misc_alloc(56, 4);
        let memory = mem();
        memory.write_u32(address, dot);
        for field in 1..10u32 {
            memory.write_u32(address + field * 4, empty);
        }
        for field in 0..14u32 {
            memory.write_u8(address + 40 + field, u8::MAX);
        }
        address
    })
}

fn map_wide_case(code: u32, uppercase: bool) -> u32 {
    let Some(scalar) = char::from_u32(code) else {
        return code;
    };
    if uppercase {
        let mut chars = scalar.to_uppercase();
        let first = chars.next();
        if chars.next().is_none() {
            return first.map_or(code, |value| value as u32);
        }
    } else {
        let mut chars = scalar.to_lowercase();
        let first = chars.next();
        if chars.next().is_none() {
            return first.map_or(code, |value| value as u32);
        }
    }
    code
}

/// Maps bionic `<langinfo.h>` item IDs (1..=55) to C/UTF-8 locale strings.
fn bionic_langinfo_text(item: i32) -> &'static str {
    match item {
        1 => "UTF-8",
        2 => "%a %b %e %H:%M:%S %Y",
        3 => "%m/%d/%y",
        4 => "%H:%M:%S",
        5 => "%I:%M:%S %p",
        6 => "AM",
        7 => "PM",
        8 => "Sunday",
        9 => "Monday",
        10 => "Tuesday",
        11 => "Wednesday",
        12 => "Thursday",
        13 => "Friday",
        14 => "Saturday",
        15 => "Sun",
        16 => "Mon",
        17 => "Tue",
        18 => "Wed",
        19 => "Thu",
        20 => "Fri",
        21 => "Sat",
        22 => "January",
        23 => "February",
        24 => "March",
        25 => "April",
        26 => "May",
        27 => "June",
        28 => "July",
        29 => "August",
        30 => "September",
        31 => "October",
        32 => "November",
        33 => "December",
        34 => "Jan",
        35 => "Feb",
        36 => "Mar",
        37 => "Apr",
        38 => "May",
        39 => "Jun",
        40 => "Jul",
        41 => "Aug",
        42 => "Sep",
        43 => "Oct",
        44 => "Nov",
        45 => "Dec",
        51 => ".",
        53 => "^[yY]",
        54 => "^[nN]",
        _ => "",
    }
}
