//! Wide-character string operations and wide number parsing (`wcs*`, `wcp*`, `wcwidth`).
//!
//! Used by `super::handler`. Uses `super` errno and wide-string helpers (`clear_errno`,
//! `guest_wide_text`, `set_errno`, `sync_errno`) and `crate::engine::runtime`.
//!
//! Android bionic's `wchar_t` is 32-bit UTF-32 and its locale is C/UTF-8. Wide number parsers
//! convert the guest UTF-32 string to UTF-8, delegate to host `libc::strto*`, and map the end
//! offset back to a 4-byte `wchar_t` address.
//!
//! Main parts, in order: host `wcwidth` FFI, `handler` dispatch (wide strings and wide number
//! parsers), and wide-string helper functions.

use std::ffi::CString;
use std::sync::Mutex;

use super::memory_strings::{clamp_unsigned_32, starts_with_minus};
use super::{clear_errno, guest_wide_text, last_errno, set_errno};
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

static WCSTOK_CURSOR: Mutex<u32> = Mutex::new(0);

extern "C" {
    fn wcwidth(character: u32) -> i32;
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "wcwidth" => handler!(|uc, args| Ret::U32(unsafe { wcwidth(args.u32()) } as u32)),
        "wcswidth" => handler!(|uc, args| {
            let (text, limit) = (args.u32(), args.u32());
            let mut total = 0i32;
            for index in 0..limit {
                let code = mem().read_u32(text + index * 4);
                if code == 0 {
                    break;
                }
                let width = unsafe { wcwidth(code) };
                if width < 0 {
                    return Ret::U32(u32::MAX);
                }
                total += width;
            }
            Ret::U32(total as u32)
        }),

        // ---- wide strings ----
        "wcsnlen" => handler!(|uc, args| {
            let (text, limit) = (args.u32(), args.u32());
            let mut length = 0u32;
            while length < limit && mem().read_u32(text + length * 4) != 0 {
                length += 1;
            }
            Ret::U32(length)
        }),
        "wmempcpy" => handler!(|uc, args| {
            let (destination, source, count) = (args.u32(), args.u32(), args.u32());
            let byte_count = count.saturating_mul(4);
            let memory = mem();
            unsafe { std::ptr::copy(memory.host(source), memory.host(destination), byte_count as usize) };
            Ret::U32(destination.wrapping_add(byte_count))
        }),
        "wcpcpy" => handler!(|uc, args| {
            let (destination, source) = (args.u32(), args.u32());
            let memory = mem();
            let mut index = 0u32;
            loop {
                let code = memory.read_u32(source + index * 4);
                memory.write_u32(destination + index * 4, code);
                if code == 0 {
                    return Ret::U32(destination + index * 4);
                }
                index += 1;
            }
        }),
        "wcpncpy" => handler!(|uc, args| {
            let (destination, source, count) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let mut end = destination + count * 4;
            let mut ended = false;
            for index in 0..count {
                let code = if ended { 0 } else { memory.read_u32(source + index * 4) };
                if !ended && code == 0 {
                    ended = true;
                    end = destination + index * 4;
                }
                memory.write_u32(destination + index * 4, code);
            }
            Ret::U32(end)
        }),
        "wcscat" => handler!(|uc, args| {
            let (destination, source) = (args.u32(), args.u32());
            let memory = mem();
            let mut destination_length = 0u32;
            while memory.read_u32(destination + destination_length * 4) != 0 {
                destination_length += 1;
            }
            let mut index = 0u32;
            loop {
                let code = memory.read_u32(source + index * 4);
                memory.write_u32(destination + (destination_length + index) * 4, code);
                if code == 0 {
                    return Ret::U32(destination);
                }
                index += 1;
            }
        }),
        "wcsncat" => handler!(|uc, args| {
            let (destination, source, limit) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let mut destination_length = 0u32;
            while memory.read_u32(destination + destination_length * 4) != 0 {
                destination_length += 1;
            }
            let mut copied = 0u32;
            while copied < limit {
                let code = memory.read_u32(source + copied * 4);
                if code == 0 {
                    break;
                }
                memory.write_u32(destination + (destination_length + copied) * 4, code);
                copied += 1;
            }
            memory.write_u32(destination + (destination_length + copied) * 4, 0);
            Ret::U32(destination)
        }),
        "wcslcpy" => handler!(|uc, args| {
            let (destination, source, size) = (args.u32(), args.u32(), args.u32());
            let source_words = read_wide_raw(source);
            if size > 0 {
                let copy = source_words.len().min(size as usize - 1);
                for (index, &code) in source_words[..copy].iter().enumerate() {
                    mem().write_u32(destination + index as u32 * 4, code);
                }
                mem().write_u32(destination + copy as u32 * 4, 0);
            }
            Ret::U32(source_words.len() as u32)
        }),
        "wcslcat" => handler!(|uc, args| {
            let (destination, source, size) = (args.u32(), args.u32(), args.u32());
            let source_words = read_wide_raw(source);
            let mut destination_length = 0u32;
            while destination_length < size && mem().read_u32(destination + destination_length * 4) != 0 {
                destination_length += 1;
            }
            if destination_length == size {
                return Ret::U32(size + source_words.len() as u32);
            }
            let space = (size - destination_length - 1) as usize;
            let copy = source_words.len().min(space);
            for (index, &code) in source_words[..copy].iter().enumerate() {
                mem().write_u32(destination + (destination_length + index as u32) * 4, code);
            }
            mem().write_u32(destination + (destination_length + copy as u32) * 4, 0);
            Ret::U32(destination_length + source_words.len() as u32)
        }),
        "wcsdup" => handler!(|uc, args| {
            let words = read_wide_raw(args.u32());
            let copy = runtime::heap().malloc((words.len() as u32 + 1) * 4);
            if copy == 0 {
                set_errno(uc, libc::ENOMEM);
                return Ret::U32(0);
            }
            for (index, &code) in words.iter().enumerate() {
                mem().write_u32(copy + index as u32 * 4, code);
            }
            mem().write_u32(copy + words.len() as u32 * 4, 0);
            Ret::U32(copy)
        }),
        "wcschr" => handler!(|uc, args| {
            let (text, wanted) = (args.u32(), args.u32());
            let memory = mem();
            let mut index = 0u32;
            loop {
                let code = memory.read_u32(text + index * 4);
                if code == wanted {
                    return Ret::U32(text + index * 4);
                }
                if code == 0 {
                    return Ret::U32(0);
                }
                index += 1;
            }
        }),
        "wcsrchr" => handler!(|uc, args| {
            let (text, wanted) = (args.u32(), args.u32());
            let memory = mem();
            let mut found = 0u32;
            let mut index = 0u32;
            loop {
                let code = memory.read_u32(text + index * 4);
                if code == wanted {
                    found = text + index * 4;
                }
                if code == 0 {
                    return Ret::U32(found);
                }
                index += 1;
            }
        }),
        "wcsncmp" => handler!(|uc, args| {
            let (first, second, limit) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            for index in 0..limit {
                let left = memory.read_u32(first + index * 4) as i32;
                let right = memory.read_u32(second + index * 4) as i32;
                if left != right || left == 0 {
                    return Ret::U32(left.cmp(&right) as i32 as u32);
                }
            }
            Ret::U32(0)
        }),
        "wcscasecmp" | "wcscasecmp_l" => handler!(|uc, args| {
            let (first, second) = (args.u32(), args.u32());
            Ret::U32(compare_wide_nocase(first, second, u32::MAX))
        }),
        "wcsncasecmp" | "wcsncasecmp_l" => handler!(|uc, args| {
            let (first, second, limit) = (args.u32(), args.u32(), args.u32());
            Ret::U32(compare_wide_nocase(first, second, limit))
        }),
        "wcsspn" => handler!(|uc, args| {
            let (text, accept) = (args.u32(), args.u32());
            let accepted = read_wide_raw(accept);
            let mut count = 0u32;
            loop {
                let code = mem().read_u32(text + count * 4);
                if code == 0 || !accepted.contains(&code) {
                    return Ret::U32(count);
                }
                count += 1;
            }
        }),
        "wcscspn" => handler!(|uc, args| {
            let (text, reject) = (args.u32(), args.u32());
            let rejected = read_wide_raw(reject);
            let mut count = 0u32;
            loop {
                let code = mem().read_u32(text + count * 4);
                if code == 0 || rejected.contains(&code) {
                    return Ret::U32(count);
                }
                count += 1;
            }
        }),
        "wcspbrk" => handler!(|uc, args| {
            let (text, accept) = (args.u32(), args.u32());
            let accepted = read_wide_raw(accept);
            let mut index = 0u32;
            loop {
                let code = mem().read_u32(text + index * 4);
                if code == 0 {
                    return Ret::U32(0);
                }
                if accepted.contains(&code) {
                    return Ret::U32(text + index * 4);
                }
                index += 1;
            }
        }),
        "wcsstr" => handler!(|uc, args| {
            let (haystack, needle) = (args.u32(), args.u32());
            let hay = read_wide_raw(haystack);
            let need = read_wide_raw(needle);
            if need.is_empty() {
                return Ret::U32(haystack);
            }
            let found = hay.windows(need.len()).position(|window| window == need.as_slice());
            Ret::U32(found.map_or(0, |index| haystack + index as u32 * 4))
        }),
        "wcstok" => handler!(|uc, args| {
            let (text, delimiters, save_pointer) = (args.u32(), args.u32(), args.u32());
            let delimiter_words = read_wide_raw(delimiters);
            let mut cursor = if text != 0 {
                text
            } else if save_pointer != 0 {
                mem().read_u32(save_pointer)
            } else {
                *WCSTOK_CURSOR.lock().unwrap_or_else(|poison| poison.into_inner())
            };
            if cursor == 0 {
                return Ret::U32(0);
            }
            while {
                let code = mem().read_u32(cursor);
                code != 0 && delimiter_words.contains(&code)
            } {
                cursor += 4;
            }
            if mem().read_u32(cursor) == 0 {
                store_wcstok(save_pointer, 0);
                return Ret::U32(0);
            }
            let start = cursor;
            while {
                let code = mem().read_u32(cursor);
                code != 0 && !delimiter_words.contains(&code)
            } {
                cursor += 4;
            }
            if mem().read_u32(cursor) == 0 {
                store_wcstok(save_pointer, 0);
            } else {
                mem().write_u32(cursor, 0);
                store_wcstok(save_pointer, cursor + 4);
            }
            Ret::U32(start)
        }),

        // ---- wide number parsing ----
        "wcstol" | "wcstol_l" => handler!(|uc, args| {
            let (text, end_out, base) = (args.u32(), args.u32(), args.i32());
            parse_wide_signed_32(uc, text, end_out, base)
        }),
        "wcstoul" | "wcstoul_l" => handler!(|uc, args| {
            let (text, end_out, base) = (args.u32(), args.u32(), args.i32());
            parse_wide_unsigned_32(uc, text, end_out, base)
        }),
        "wcstoll" | "wcstoll_l" | "wcstoimax" => handler!(|uc, args| {
            let (text, end_out, base) = (args.u32(), args.u32(), args.i32());
            parse_wide_signed_64(uc, text, end_out, base)
        }),
        "wcstoull" | "wcstoull_l" | "wcstoumax" => handler!(|uc, args| {
            let (text, end_out, base) = (args.u32(), args.u32(), args.i32());
            parse_wide_unsigned_64(uc, text, end_out, base)
        }),
        "wcstof" | "wcstof_l" => handler!(|uc, args| {
            let (text, end_out) = (args.u32(), args.u32());
            let (utf8, cstring) = wide_to_utf8_cstring(text);
            let mut end: *mut libc::c_char = std::ptr::null_mut();
            clear_errno();
            let value = unsafe { libc::strtof(cstring.as_ptr(), &mut end) };
            write_wide_end(text, &utf8, cstring.as_ptr(), end, end_out);
            if last_errno() != 0 {
                set_errno(uc, last_errno());
            }
            Ret::F32(value)
        }),
        "wcstod" | "wcstod_l" | "wcstold" | "wcstold_l" => handler!(|uc, args| {
            let (text, end_out) = (args.u32(), args.u32());
            let (utf8, cstring) = wide_to_utf8_cstring(text);
            let mut end: *mut libc::c_char = std::ptr::null_mut();
            clear_errno();
            let value = unsafe { libc::strtod(cstring.as_ptr(), &mut end) };
            write_wide_end(text, &utf8, cstring.as_ptr(), end, end_out);
            if last_errno() != 0 {
                set_errno(uc, last_errno());
            }
            Ret::F64(value)
        }),
        _ => None,
    }
}

fn read_wide_raw(address: u32) -> Vec<u32> {
    let memory = mem();
    let mut words = Vec::new();
    let mut index = 0u32;
    loop {
        let code = memory.read_u32(address + index * 4);
        if code == 0 {
            return words;
        }
        words.push(code);
        index += 1;
    }
}

fn lower_wide(code: u32) -> u32 {
    char::from_u32(code)
        .and_then(|scalar| {
            let mut chars = scalar.to_lowercase();
            let first = chars.next()?;
            chars.next().is_none().then_some(first as u32)
        })
        .unwrap_or(code)
}

fn compare_wide_nocase(first: u32, second: u32, limit: u32) -> u32 {
    let memory = mem();
    for index in 0..limit {
        let left = lower_wide(memory.read_u32(first + index * 4)) as i32;
        let right = lower_wide(memory.read_u32(second + index * 4)) as i32;
        if left != right || left == 0 {
            return left.cmp(&right) as i32 as u32;
        }
    }
    0
}

fn store_wcstok(save_pointer: u32, value: u32) {
    if save_pointer != 0 {
        mem().write_u32(save_pointer, value);
    } else {
        *WCSTOK_CURSOR.lock().unwrap_or_else(|poison| poison.into_inner()) = value;
    }
}

fn wide_to_utf8_cstring(address: u32) -> (String, CString) {
    let text: String = guest_wide_text(address).into_iter().collect();
    let cstring = CString::new(text.as_bytes()).unwrap_or_default();
    (text, cstring)
}

fn write_wide_end(
    base: u32,
    utf8: &str,
    start_pointer: *const libc::c_char,
    end_pointer: *const libc::c_char,
    end_out: u32,
) {
    if end_out == 0 {
        return;
    }
    let byte_offset = if end_pointer.is_null() {
        0
    } else {
        (end_pointer as usize)
            .saturating_sub(start_pointer as usize)
            .min(utf8.len())
    };
    let wide_index = utf8[..byte_offset].chars().count() as u32;
    mem().write_u32(end_out, base + wide_index * 4);
}

fn parse_wide_signed_32(uc: &Uc, text: u32, end_out: u32, base: i32) -> Ret {
    let (utf8, cstring) = wide_to_utf8_cstring(text);
    let mut end: *mut libc::c_char = std::ptr::null_mut();
    clear_errno();
    let value = unsafe { libc::strtoll(cstring.as_ptr(), &mut end, base) };
    let clamped = value.clamp(i32::MIN as i64, i32::MAX as i64);
    write_wide_end(text, &utf8, cstring.as_ptr(), end, end_out);
    if clamped != value {
        set_errno(uc, libc::ERANGE);
    } else if last_errno() != 0 {
        set_errno(uc, last_errno());
    }
    Ret::U32(clamped as u32)
}

fn parse_wide_unsigned_32(uc: &Uc, text: u32, end_out: u32, base: i32) -> Ret {
    let (utf8, cstring) = wide_to_utf8_cstring(text);
    let negative = starts_with_minus(utf8.as_bytes());
    let mut end: *mut libc::c_char = std::ptr::null_mut();
    clear_errno();
    let value = unsafe { libc::strtoull(cstring.as_ptr(), &mut end, base) };
    let (clamped, overflow) = clamp_unsigned_32(value, negative, last_errno() == libc::ERANGE);
    write_wide_end(text, &utf8, cstring.as_ptr(), end, end_out);
    if overflow {
        set_errno(uc, libc::ERANGE);
    } else if last_errno() != 0 {
        set_errno(uc, last_errno());
    }
    Ret::U32(clamped)
}

fn parse_wide_signed_64(uc: &Uc, text: u32, end_out: u32, base: i32) -> Ret {
    let (utf8, cstring) = wide_to_utf8_cstring(text);
    let mut end: *mut libc::c_char = std::ptr::null_mut();
    clear_errno();
    let value = unsafe { libc::strtoll(cstring.as_ptr(), &mut end, base) };
    write_wide_end(text, &utf8, cstring.as_ptr(), end, end_out);
    if last_errno() != 0 {
        set_errno(uc, last_errno());
    }
    Ret::U64(value as u64)
}

fn parse_wide_unsigned_64(uc: &Uc, text: u32, end_out: u32, base: i32) -> Ret {
    let (utf8, cstring) = wide_to_utf8_cstring(text);
    let mut end: *mut libc::c_char = std::ptr::null_mut();
    clear_errno();
    let value = unsafe { libc::strtoull(cstring.as_ptr(), &mut end, base) };
    write_wide_end(text, &utf8, cstring.as_ptr(), end, end_out);
    if last_errno() != 0 {
        set_errno(uc, last_errno());
    }
    Ret::U64(value)
}
