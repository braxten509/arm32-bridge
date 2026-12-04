//! `printf`-style formatting for 32-bit ARM callers.
//!
//! Used by `super::libc_calls` and `ios/src/guest32/`. Uses `crate::engine::{memory, runtime}`
//! and host `libc::snprintf` so formatting matches a real C library.
//!
//! Each conversion reads its argument with 32-bit sizes (4-byte `long` and pointers) and
//! delegates formatting to host `snprintf`. Main parts, in order: `format`, `format_text`,
//! and `host_format`.

use std::ffi::CString;

use crate::engine::memory::GuestMem;
use crate::engine::runtime::ArgSource;

pub fn format(mem: GuestMem, format_address: u32, args: &mut dyn ArgSource) -> Vec<u8> {
    format_text(mem, mem.null_terminated(format_address).to_bytes(), args)
}

/// Formats `format` (UTF-8 text already read from the guest; wide formats
/// are converted first). `%ls`/`%S` take a wchar_t string and `%lc`/`%C` a
/// wide character, written out as UTF-8.
pub fn format_text(mem: GuestMem, format: &[u8], args: &mut dyn ArgSource) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < format.len() {
        if format[i] != b'%' {
            out.push(format[i]);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        if i < format.len() && format[i] == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        // Flags, width, precision. '*' takes an int argument.
        let mut spec = String::from("%");
        while i < format.len() && b"-+ #0'".contains(&format[i]) {
            spec.push(format[i] as char);
            i += 1;
        }
        let read_number = |i: &mut usize, spec: &mut String, args: &mut dyn ArgSource| {
            if *i < format.len() && format[*i] == b'*' {
                spec.push_str(&args.i32().to_string());
                *i += 1;
            } else {
                while *i < format.len() && format[*i].is_ascii_digit() {
                    spec.push(format[*i] as char);
                    *i += 1;
                }
            }
        };
        read_number(&mut i, &mut spec, args);
        if i < format.len() && format[i] == b'.' {
            spec.push('.');
            i += 1;
            read_number(&mut i, &mut spec, args);
        }
        // Length: on ARM32, l / z / t / j-less sizes are 4 bytes, ll / j / q are 8.
        let mut wide = false;
        let length_start = i;
        while i < format.len() && b"hlLqjzt".contains(&format[i]) {
            i += 1;
        }
        let length = &format[length_start..i];
        if length == b"ll" || length == b"q" || length == b"j" || length == b"L" {
            wide = true;
        }
        let Some(&conversion) = format.get(i) else {
            out.extend_from_slice(&format[start..]);
            break;
        };
        i += 1;
        let short_length = if length == b"h" {
            "h"
        } else if length == b"hh" {
            "hh"
        } else {
            ""
        };
        match conversion as char {
            'd' | 'i' => {
                let value = if wide { args.i64() } else { args.i32() as i64 };
                let value = match short_length {
                    "h" => value as i16 as i64,
                    "hh" => value as i8 as i64,
                    _ => value,
                };
                host_format(&mut out, &format!("{spec}lld"), |format_spec, buffer, size| unsafe {
                    libc::snprintf(buffer, size, format_spec, value)
                });
            }
            'u' | 'x' | 'X' | 'o' => {
                let value = if wide { args.u64() } else { args.u32() as u64 };
                let value = match short_length {
                    "h" => value as u16 as u64,
                    "hh" => value as u8 as u64,
                    _ => value,
                };
                let letter = conversion as char;
                host_format(
                    &mut out,
                    &format!("{spec}ll{letter}"),
                    |format_spec, buffer, size| unsafe { libc::snprintf(buffer, size, format_spec, value) },
                );
            }
            'c' | 'C' if length == b"l" || conversion == b'C' => {
                let value = args.u32();
                let text = CString::new(char::from_u32(value).unwrap_or('\u{FFFD}').to_string()).unwrap_or_default();
                host_format(&mut out, &format!("{spec}s"), |format_spec, buffer, size| unsafe {
                    libc::snprintf(buffer, size, format_spec, text.as_ptr())
                });
            }
            's' | 'S' if length == b"l" || conversion == b'S' => {
                let pointer = args.u32();
                let mut text = String::new();
                if pointer == 0 {
                    text.push_str("(null)");
                } else {
                    let mut at = pointer;
                    loop {
                        let code = mem.read_u32(at);
                        if code == 0 {
                            break;
                        }
                        text.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        at += 4;
                    }
                }
                let text = CString::new(text).unwrap_or_default();
                host_format(&mut out, &format!("{spec}s"), |format_spec, buffer, size| unsafe {
                    libc::snprintf(buffer, size, format_spec, text.as_ptr())
                });
            }
            'c' => {
                let value = args.i32();
                host_format(&mut out, &format!("{spec}c"), |format_spec, buffer, size| unsafe {
                    libc::snprintf(buffer, size, format_spec, value)
                });
            }
            'p' => {
                let value = args.u32();
                if value == 0 {
                    out.extend_from_slice(b"(nil)");
                } else {
                    host_format(&mut out, &format!("{spec}#x"), |format_spec, buffer, size| unsafe {
                        libc::snprintf(buffer, size, format_spec, value)
                    });
                }
            }
            's' => {
                let pointer = args.u32();
                let text = if pointer == 0 {
                    c"(null)".as_ptr()
                } else {
                    mem.host(pointer) as *const libc::c_char
                };
                host_format(&mut out, &format!("{spec}s"), |format_spec, buffer, size| unsafe {
                    libc::snprintf(buffer, size, format_spec, text)
                });
            }
            'f' | 'F' | 'e' | 'E' | 'g' | 'G' | 'a' | 'A' => {
                // long double is a plain double on ARM32.
                let value = args.f64();
                let letter = conversion as char;
                host_format(
                    &mut out,
                    &format!("{spec}{letter}"),
                    |format_spec, buffer, size| unsafe { libc::snprintf(buffer, size, format_spec, value) },
                );
            }
            'n' => {
                let pointer = args.u32();
                if pointer != 0 {
                    mem.write_u32(pointer, out.len() as u32);
                }
            }
            'm' => {
                let text = std::io::Error::last_os_error().to_string();
                out.extend_from_slice(text.as_bytes());
            }
            _ => out.extend_from_slice(&format[start..i]),
        }
    }
    out
}

fn host_format(
    out: &mut Vec<u8>,
    spec: &str,
    call: impl Fn(*const libc::c_char, *mut libc::c_char, usize) -> libc::c_int,
) {
    let spec = CString::new(spec).unwrap();
    let needed = call(spec.as_ptr(), std::ptr::null_mut(), 0);
    if needed <= 0 {
        return;
    }
    let mut buffer = vec![0u8; needed as usize + 1];
    call(spec.as_ptr(), buffer.as_mut_ptr() as *mut libc::c_char, buffer.len());
    buffer.truncate(needed as usize);
    out.extend_from_slice(&buffer);
}
