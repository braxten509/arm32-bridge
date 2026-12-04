//! `sscanf`-style text parsing for 32-bit ARM callers.
//!
//! Used by `super::libc_calls` and `ios/src/guest32/locale.rs`. Uses `crate::engine::{memory, runtime}`
//! and host `libc::strtoll`, `strtoull`, and `strtod` so numbers parse like a real C library.
//!
//! Parsed values are written back with 32-bit widths (`int`, `long`, and pointers are 4 bytes;
//! `long long`, `intmax_t`, `double`, and `long double` are 8). Main parts, in order: `scan`
//! and `store_integer`.

use std::ffi::CString;

use crate::engine::memory::GuestMem;
use crate::engine::runtime::ArgSource;

/// Parses the guest string at `input_address` and returns the number of
/// stored conversions, or -1 if the input ran out before the first one.
pub fn scan(mem: GuestMem, input_address: u32, format_address: u32, args: &mut dyn ArgSource) -> i32 {
    let input = mem.null_terminated(input_address).to_bytes();
    let format = mem.null_terminated(format_address).to_bytes();
    scan_text_consumed(mem, input, format, args).0
}

/// Parses UTF-8 `input` against UTF-8 `format` and stores conversions into guest pointers.
pub fn scan_text(mem: GuestMem, input: &[u8], format: &[u8], args: &mut dyn ArgSource) -> i32 {
    scan_text_consumed(mem, input, format, args).0
}

/// Like `scan_text`, also returning the number of UTF-8 bytes consumed from `input`.
pub fn scan_text_consumed(mem: GuestMem, input: &[u8], format: &[u8], args: &mut dyn ArgSource) -> (i32, usize) {
    let (mut i, mut position, mut stored) = (0usize, 0usize, 0i32);
    // -1 when input ends before any conversion was even tried.
    let input_failure =
        |stored: i32, tried: bool, position: usize| (if stored == 0 && !tried { -1 } else { stored }, position);
    let mut tried = false;
    while i < format.len() {
        let byte = format[i];
        if byte.is_ascii_whitespace() {
            while position < input.len() && input[position].is_ascii_whitespace() {
                position += 1;
            }
            i += 1;
            continue;
        }
        if byte != b'%' || format.get(i + 1) == Some(&b'%') {
            if byte == b'%' {
                i += 1;
                while position < input.len() && input[position].is_ascii_whitespace() {
                    position += 1;
                }
            }
            if position >= input.len() {
                return input_failure(stored, tried, position);
            }
            if input[position] != byte {
                return (stored, position);
            }
            position += 1;
            i += 1;
            continue;
        }
        i += 1;
        let skip = format.get(i) == Some(&b'*');
        if skip {
            i += 1;
        }
        let mut width = 0usize;
        while i < format.len() && format[i].is_ascii_digit() {
            width = width * 10 + (format[i] - b'0') as usize;
            i += 1;
        }
        let length_start = i;
        while i < format.len() && b"hlLqjzt".contains(&format[i]) {
            i += 1;
        }
        let length = &format[length_start..i];
        let Some(&conversion) = format.get(i) else {
            return (stored, position);
        };
        i += 1;

        if conversion == b'n' {
            if !skip {
                store_integer(mem, args.u32(), length, position as u64);
            }
            continue;
        }
        if !matches!(conversion, b'c' | b'C' | b'[') {
            while position < input.len() && input[position].is_ascii_whitespace() {
                position += 1;
            }
        }
        if position >= input.len() {
            return input_failure(stored, tried, position);
        }
        tried = true;
        let rest = &input[position..];
        let limit = if width == 0 { rest.len() } else { width.min(rest.len()) };
        let wide_output = length == b"l" || matches!(conversion, b'S' | b'C');

        match conversion as char {
            'd' | 'i' | 'u' | 'o' | 'x' | 'X' | 'p' => {
                let base = match conversion as char {
                    'd' | 'u' => 10,
                    'i' => 0,
                    'o' => 8,
                    _ => 16,
                };
                let text = nul_safe_cstring(&rest[..limit]);
                let mut end: *mut libc::c_char = std::ptr::null_mut();
                let value = unsafe {
                    if conversion == b'd' || conversion == b'i' {
                        libc::strtoll(text.as_ptr(), &mut end, base) as u64
                    } else {
                        libc::strtoull(text.as_ptr(), &mut end, base)
                    }
                };
                let used = end as usize - text.as_ptr() as usize;
                if used == 0 {
                    return (stored, position);
                }
                position += used;
                if !skip {
                    let length: &[u8] = if conversion == b'p' { b"" } else { length };
                    store_integer(mem, args.u32(), length, value);
                    stored += 1;
                }
            }
            'f' | 'F' | 'e' | 'E' | 'g' | 'G' | 'a' | 'A' => {
                let text = nul_safe_cstring(&rest[..limit]);
                let mut end: *mut libc::c_char = std::ptr::null_mut();
                let value = unsafe { libc::strtod(text.as_ptr(), &mut end) };
                let used = end as usize - text.as_ptr() as usize;
                if used == 0 {
                    return (stored, position);
                }
                position += used;
                if !skip {
                    let target = args.u32();
                    if length.is_empty() {
                        mem.write_u32(target, (value as f32).to_bits());
                    } else {
                        mem.write_u64(target, value.to_bits());
                    }
                    stored += 1;
                }
            }
            's' | 'S' => {
                let used = rest[..limit]
                    .iter()
                    .take_while(|byte| !byte.is_ascii_whitespace())
                    .count();
                if used == 0 {
                    return (stored, position);
                }
                position += used;
                if !skip {
                    write_scanned_string(mem, args.u32(), &rest[..used], wide_output);
                    stored += 1;
                }
            }
            'c' | 'C' => {
                let count = if width == 0 { 1 } else { width };
                if wide_output {
                    let utf8 = String::from_utf8_lossy(rest);
                    let mut chars = Vec::with_capacity(count);
                    let mut bytes_used = 0usize;
                    for character in utf8.chars().take(count) {
                        chars.push(character);
                        bytes_used += character.len_utf8();
                    }
                    if chars.len() < count {
                        return (stored, position);
                    }
                    position += bytes_used.min(rest.len());
                    if !skip {
                        let target = args.u32();
                        for (index, character) in chars.into_iter().enumerate() {
                            mem.write_u32(target + index as u32 * 4, character as u32);
                        }
                        stored += 1;
                    }
                } else {
                    if rest.len() < count {
                        return (stored, position);
                    }
                    position += count;
                    if !skip {
                        mem.write_bytes(args.u32(), &rest[..count]);
                        stored += 1;
                    }
                }
            }
            '[' => {
                // Set: optional '^', a leading ']' is literal, ranges like a-z.
                let negate = format.get(i) == Some(&b'^');
                if negate {
                    i += 1;
                }
                let set_start = i;
                if format.get(i) == Some(&b']') {
                    i += 1;
                }
                while i < format.len() && format[i] != b']' {
                    i += 1;
                }
                let set = &format[set_start..i.min(format.len())];
                i += 1;
                let in_set = |byte: u8| {
                    let mut index = 0;
                    let mut found = false;
                    while index < set.len() {
                        if index + 2 < set.len() && set[index + 1] == b'-' {
                            found |= (set[index]..=set[index + 2]).contains(&byte);
                            index += 3;
                        } else {
                            found |= set[index] == byte;
                            index += 1;
                        }
                    }
                    found != negate
                };
                let used = rest[..limit].iter().take_while(|&&byte| in_set(byte)).count();
                if used == 0 {
                    return (stored, position);
                }
                position += used;
                if !skip {
                    write_scanned_string(mem, args.u32(), &rest[..used], wide_output);
                    stored += 1;
                }
            }
            _ => return (stored, position),
        }
    }
    (stored, position)
}

fn nul_safe_cstring(slice: &[u8]) -> CString {
    let end = slice.iter().position(|&byte| byte == 0).unwrap_or(slice.len());
    CString::new(&slice[..end]).unwrap_or_default()
}

fn write_scanned_string(mem: GuestMem, target: u32, bytes: &[u8], wide: bool) {
    if wide {
        let mut index = 0u32;
        for character in String::from_utf8_lossy(bytes).chars() {
            mem.write_u32(target + index * 4, character as u32);
            index += 1;
        }
        mem.write_u32(target + index * 4, 0);
    } else {
        mem.write_bytes(target, bytes);
        mem.write_u8(target + bytes.len() as u32, 0);
    }
}

fn store_integer(mem: GuestMem, target: u32, length: &[u8], value: u64) {
    match std::str::from_utf8(length).unwrap_or("") {
        "hh" => mem.write_u8(target, value as u8),
        "h" => mem.write_u16(target, value as u16),
        "ll" | "q" | "j" | "L" => mem.write_u64(target, value),
        _ => mem.write_u32(target, value as u32),
    }
}
