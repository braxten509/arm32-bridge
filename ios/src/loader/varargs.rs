//! Apple 64-bit variadic argument reader and printf/NSString formatter.
//!
//! Used by `crate::apple_system::{libc, extra}` and `crate::apple::core_data::string` because Apple ARM64 puts
//! every variadic argument in its own 8-byte stack slot (unlike Linux/Android AAPCS64).
//! Uses `crate::apple_system::extra` (guest `LC_CTYPE`), `crate::apple::core_data::string`, and host `snprintf`.
//!
//! Main parts, in order: `Args` stack reader, `format`, `format_localized`, `null_terminated_bytes`, `write_bounded`,
//! `wide_to_utf8`, and internal `host_format` / `format_in_locale` helpers.

use crate::apple::core_data::language_data;
use crate::apple::core_data::numbers::{group_digits_min, LocaleInfo};
use std::ffi::CString;

/// Digits in the group next to the decimal mark.
const GROUP_SIZE: usize = 3;

pub struct Args {
    slots: *const u64,
    index: usize,
}

impl Args {
    pub fn new(slots: *const u64) -> Args {
        Args { slots, index: 0 }
    }

    /// Reads the next 8-byte C variadic argument slot (always yields a word, unlike `Iterator`).
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        let value = unsafe { self.slots.add(self.index).read_unaligned() };
        self.index += 1;
        value
    }

    pub fn next_f64(&mut self) -> f64 {
        f64::from_bits(self.next())
    }
}

/// Formats like printf. `objects` turns on %@ (Objective-C objects). Wide
/// text (%ls, %lc) is converted in the game's LC_CTYPE.
pub fn format(fmt: &[u8], args: &mut Args, objects: bool) -> Vec<u8> {
    let kind = if objects { Kind::Objects } else { Kind::Plain };
    crate::apple_system::extra::with_guest_ctype(|| format_in_locale(fmt, args, kind, None))
}

/// Formats like `NSString` with a locale: numbers get its decimal and group marks, `%e` its `E+04`.
pub fn format_localized(fmt: &[u8], args: &mut Args, info: &LocaleInfo) -> Vec<u8> {
    crate::apple_system::extra::with_guest_ctype(|| format_in_locale(fmt, args, Kind::Objects, Some(info)))
}

/// Formats like `wprintf`, from and to UTF-8: widths, precisions and `%n` count characters.
pub fn format_wide(fmt: &[u8], args: &mut Args) -> Vec<u8> {
    crate::apple_system::extra::with_guest_ctype(|| format_in_locale(fmt, args, Kind::Wide, None))
}

/// Whose format it is.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    /// `NSString`'s, which knows `%@`.
    Objects,
    /// `wprintf`'s, which counts characters and not bytes.
    Wide,
}

/// Cuts and pads a text as its conversion says. `spec` is the conversion without its last letters.
fn padded_text(spec: &[u8], text: &str, by_characters: bool) -> Vec<u8> {
    let spec = std::str::from_utf8(&spec[1..]).unwrap_or("");
    let (before, precision) = spec.split_once('.').map_or((spec, None), |(before, after)| {
        // A negative one counts as none at all.
        (
            before,
            if after.is_empty() {
                Some(0)
            } else {
                after.parse::<usize>().ok()
            },
        )
    });
    let digits = before.trim_start_matches(['-', '+', ' ', '#', '0', '\'']);
    let to_left = before[..before.len() - digits.len()].contains('-');
    let size = |text: &str| {
        if by_characters {
            text.chars().count()
        } else {
            text.len()
        }
    };
    let mut end = text.len();
    if let Some(most) = precision {
        let starts = text
            .char_indices()
            .map(|(at, letter)| at + letter.len_utf8())
            .enumerate();
        let fits = |(count, end): &(usize, usize)| if by_characters { *count < most } else { *end <= most };
        end = starts.take_while(fits).last().map_or(0, |(_, end)| end);
    }
    let text = &text[..end];
    let padding = " ".repeat(digits.parse::<usize>().unwrap_or(0).saturating_sub(size(text)));
    if to_left {
        format!("{text}{padding}").into_bytes()
    } else {
        format!("{padding}{text}").into_bytes()
    }
}

pub unsafe fn null_terminated_bytes<'a>(pointer: *const libc::c_char) -> &'a [u8] {
    if pointer.is_null() {
        return b"";
    }
    std::ffi::CStr::from_ptr(pointer).to_bytes()
}

/// Copies formatted text into a C buffer the way snprintf does.
pub unsafe fn write_bounded(buffer: *mut libc::c_char, size: usize, text: &[u8]) -> i32 {
    if size > 0 && !buffer.is_null() {
        let count = text.len().min(size - 1);
        std::ptr::copy_nonoverlapping(text.as_ptr(), buffer as *mut u8, count);
        *buffer.add(count) = 0;
    }
    text.len() as i32
}

/// A wide (4-byte character) format string as UTF-8 for `format`.
pub unsafe fn wide_to_utf8(pointer: *const i32) -> Vec<u8> {
    let mut out = String::new();
    if pointer.is_null() {
        return Vec::new();
    }
    let mut index = 0;
    loop {
        let unit = *pointer.add(index);
        if unit == 0 {
            break;
        }
        out.push(char::from_u32(unit as u32).unwrap_or('\u{FFFD}'));
        index += 1;
    }
    out.into_bytes()
}

fn host_format(spec: &[u8], value: impl Fn(*mut libc::c_char, usize, *const libc::c_char) -> i32) -> Vec<u8> {
    let spec = CString::new(spec).unwrap();
    let mut buffer = vec![0u8; 128];
    loop {
        let written = value(buffer.as_mut_ptr() as *mut _, buffer.len(), spec.as_ptr());
        if written < 0 {
            return Vec::new();
        }
        if (written as usize) < buffer.len() {
            buffer.truncate(written as usize);
            return buffer;
        }
        buffer.resize(written as usize + 1, 0);
    }
}

/// An object's text, with a number's marks written as in the locale.
fn localized_object(object: usize, info: &LocaleInfo) -> String {
    let text = crate::apple::core_data::string::describe(object);
    let is_number = object != 0 && {
        let number_class = crate::apple_objects::runtime::class_named("NSNumber");
        crate::apple_objects::runtime::send(object, "isKindOfClass:", &[number_class]) as u8 != 0
    };
    if is_number && text.starts_with(|first: char| first == '-' || first.is_ascii_digit()) {
        let written = localized_number(b"%", text.into_bytes(), b'g', info);
        return String::from_utf8_lossy(&written).into_owned();
    }
    text
}

/// Writes a plain number as its locale does. `spec` is the conversion, whose spaces fill up to its width.
fn localized_number(spec: &[u8], number: Vec<u8>, conversion: u8, info: &LocaleInfo) -> Vec<u8> {
    let text = String::from_utf8_lossy(&number).into_owned();
    let plain = text.trim_matches(' ');
    let digits_start = plain
        .find(|letter: char| letter.is_ascii_digit())
        .unwrap_or(plain.len());
    let (sign, digits) = plain.split_at(digits_start);
    let whole_length = digits.bytes().take_while(u8::is_ascii_digit).count();
    let (whole, rest) = digits.split_at(whole_length);
    let whole = match conversion {
        b'e' | b'E' => whole.to_string(),
        _ => group_digits_min(
            whole,
            &info.group,
            GROUP_SIZE,
            info.second_group,
            info.minimum_grouping_digits,
        ),
    };
    let rest = match rest.strip_prefix('.') {
        Some(fraction) => format!("{}{}", info.decimal, fraction.replace('e', "E")),
        None => rest.replace('e', "E"),
    };
    let written = language_data::numbers::to_locale_digits(&format!("{sign}{whole}{rest}"), &info.digits);
    if plain.len() == text.len() {
        return written.into_bytes();
    }
    let mut spec = spec[..spec.iter().position(|&byte| byte == b'.').unwrap_or(spec.len())].to_vec();
    spec.retain(|byte| byte.is_ascii_digit() || b"%-".contains(byte));
    padded_text(&spec, &written, true)
}

/// Reads a `3$` at `at`, if one stands there, as the index of that argument.
fn numbered_place(fmt: &[u8], at: &mut usize) -> Option<usize> {
    let digits = fmt[*at..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 || fmt.get(*at + digits) != Some(&b'$') {
        return None;
    }
    let number = std::str::from_utf8(&fmt[*at..*at + digits])
        .ok()
        .and_then(|text| text.parse::<usize>().ok());
    *at += digits + 1;
    Some(number.unwrap_or(1).saturating_sub(1))
}

/// What a `*` stands for: the next argument, or with `*3$` the third, which sets `moved`.
fn star_value(fmt: &[u8], at: &mut usize, args: &mut Args, moved: &mut bool) -> i32 {
    if let Some(place) = numbered_place(fmt, at) {
        args.index = place;
        *moved = true;
    }
    args.next() as i32
}

fn format_in_locale(fmt: &[u8], args: &mut Args, kind: Kind, info: Option<&LocaleInfo>) -> Vec<u8> {
    let (objects, wide) = (kind == Kind::Objects, kind == Kind::Wide);
    let mut out = Vec::with_capacity(fmt.len() + 16);
    let mut i = 0;
    while i < fmt.len() {
        let byte = fmt[i];
        if byte != b'%' {
            out.push(byte);
            i += 1;
            continue;
        }
        i += 1;
        if i >= fmt.len() {
            break;
        }
        if fmt[i] == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        // `%2$@` takes the second argument, wherever it stands in the format.
        let place = numbered_place(fmt, &mut i);
        if let Some(place) = place {
            args.index = place;
        }
        let mut moved = false;
        let mut spec = vec![b'%'];
        let flag_bytes: &[u8] = if objects { b"-+ #0" } else { b"-+ #0'" };
        while i < fmt.len() && flag_bytes.contains(&fmt[i]) {
            spec.push(fmt[i]);
            i += 1;
        }
        if i < fmt.len() && fmt[i] == b'*' {
            i += 1;
            spec.extend(star_value(fmt, &mut i, args, &mut moved).to_string().bytes());
        } else {
            while i < fmt.len() && fmt[i].is_ascii_digit() {
                spec.push(fmt[i]);
                i += 1;
            }
        }
        if i < fmt.len() && fmt[i] == b'.' {
            spec.push(b'.');
            i += 1;
            if i < fmt.len() && fmt[i] == b'*' {
                i += 1;
                spec.extend(star_value(fmt, &mut i, args, &mut moved).to_string().bytes());
            } else {
                while i < fmt.len() && fmt[i].is_ascii_digit() {
                    spec.push(fmt[i]);
                    i += 1;
                }
            }
        }
        // A numbered `*` went elsewhere for its argument; the value is still at its own place.
        if let Some(place) = place.filter(|_| moved) {
            args.index = place;
        }
        let mut length = String::new();
        while i < fmt.len() && b"hlqLjzt".contains(&fmt[i]) {
            length.push(fmt[i] as char);
            i += 1;
        }
        if i >= fmt.len() {
            break;
        }
        // The old capitals mean "long", except that `NSString`'s `%D` stays 32 bits wide
        // and `%U` sign-extends a 32-bit argument to 64-bit unsigned.
        let sign_extended_unsigned = objects && fmt[i] == b'U';
        let (conversion, capital) = match fmt[i] {
            b'D' => (b'd', !objects),
            b'U' => (b'u', true),
            b'O' => (b'o', true),
            other => (other, false),
        };
        i += 1;
        let long = capital || matches!(length.as_str(), "l" | "ll" | "q" | "j" | "z" | "t");
        match conversion {
            // In NSString formats %C is a unichar and %S a unichar (UTF-16) string.
            b'C' | b'S' if objects => {
                let raw = args.next();
                let text = if conversion == b'C' {
                    char::decode_utf16([raw as u16])
                        .map(|decoded| decoded.unwrap_or('\u{FFFD}'))
                        .collect::<String>()
                } else if raw == 0 {
                    "(null)".to_string()
                } else {
                    let pointer = raw as usize as *const u16;
                    let length = (0..).take_while(|&i| unsafe { *pointer.add(i) } != 0).count();
                    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(pointer, length) })
                };
                let text = CString::new(text.replace('\0', "")).unwrap();
                spec.push(b's');
                let pointer = text.as_ptr() as usize;
                out.extend(host_format(&spec, |buffer, limit, format_spec| unsafe {
                    libc::snprintf(buffer, limit, format_spec, pointer)
                }));
            }
            b'd' | b'i' => {
                let raw = args.next();
                let value: i64 = match length.as_str() {
                    "hh" => raw as i8 as i64,
                    "h" => raw as i16 as i64,
                    _ if long => raw as i64,
                    _ => raw as i32 as i64,
                };
                let shape = spec.clone();
                spec.extend(b"ll");
                spec.push(conversion);
                let number = host_format(&spec, |buffer, limit, format_spec| unsafe {
                    libc::snprintf(buffer, limit, format_spec, value)
                });
                out.extend(match info {
                    Some(info) => localized_number(&shape, number, conversion, info),
                    None => number,
                });
            }
            b'u' | b'o' | b'x' | b'X' => {
                let raw = args.next();
                let value: u64 = match length.as_str() {
                    "hh" => raw as u8 as u64,
                    "h" => raw as u16 as u64,
                    _ if sign_extended_unsigned => raw as i32 as i64 as u64,
                    _ if long => raw,
                    _ => raw as u32 as u64,
                };
                let shape = spec.clone();
                spec.extend(b"ll");
                spec.push(conversion);
                let number = host_format(&spec, |buffer, limit, format_spec| unsafe {
                    libc::snprintf(buffer, limit, format_spec, value)
                });
                out.extend(match info.filter(|_| conversion == b'u') {
                    Some(info) => localized_number(&shape, number, conversion, info),
                    None => number,
                });
            }
            b'c' | b'C' if wide => {
                let character = char::from_u32(args.next() as u32).unwrap_or('\u{FFFD}');
                out.extend(padded_text(&spec, &character.to_string(), true));
            }
            b'c' | b'C' => {
                let value = args.next() as u32;
                if length == "l" || conversion == b'C' {
                    spec.extend(b"lc");
                } else {
                    spec.push(b'c');
                }
                out.extend(host_format(&spec, |buffer, limit, format_spec| unsafe {
                    libc::snprintf(buffer, limit, format_spec, value)
                }));
            }
            // Wide text is written as UTF-8 whatever the game's character set: nothing is lost that way.
            b's' | b'S' if wide || length == "l" || conversion == b'S' => {
                let pointer = args.next() as usize;
                let bytes = match pointer {
                    0 => b"(null)".to_vec(),
                    _ if length == "l" || conversion == b'S' => unsafe { wide_to_utf8(pointer as *const i32) },
                    _ => unsafe { null_terminated_bytes(pointer as *const libc::c_char) }.to_vec(),
                };
                out.extend(padded_text(&spec, &String::from_utf8_lossy(&bytes), wide));
            }
            b's' => {
                let pointer = args.next() as usize;
                spec.push(b's');
                let pointer = if pointer == 0 {
                    c"(null)".as_ptr() as usize
                } else {
                    pointer
                };
                out.extend(host_format(&spec, |buffer, limit, format_spec| unsafe {
                    libc::snprintf(buffer, limit, format_spec, pointer)
                }));
            }
            b'p' => {
                // Apple writes a null pointer as 0x0; glibc would write "(nil)".
                let (conversion, value) = match args.next() as usize {
                    0 => (b's', c"0x0".as_ptr() as usize),
                    pointer => (b'p', pointer),
                };
                spec.push(conversion);
                out.extend(host_format(&spec, |buffer, limit, format_spec| unsafe {
                    libc::snprintf(buffer, limit, format_spec, value)
                }));
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
                let mut value = args.next_f64();
                if value.is_nan() {
                    // Apple writes "nan" without a sign or leading zeros.
                    let flags = spec[1..].iter().take_while(|&byte| b"-+ #0'".contains(byte)).count();
                    let kept: Vec<u8> = spec[1..=flags].iter().copied().filter(|&flag| flag == b'-').collect();
                    spec.splice(1..=flags, kept);
                    value = f64::NAN.abs();
                }
                let shape = spec.clone();
                spec.push(conversion);
                let number = host_format(&spec, |buffer, limit, format_spec| unsafe {
                    libc::snprintf(buffer, limit, format_spec, value)
                });
                out.extend(
                    match info.filter(|_| value.is_finite() && !b"aA".contains(&conversion)) {
                        Some(info) => localized_number(&shape, number, conversion, info),
                        None => number,
                    },
                );
            }
            b'n' => {
                let place = args.next() as usize;
                if place != 0 {
                    let count = match wide {
                        true => String::from_utf8_lossy(&out).chars().count(),
                        false => out.len(),
                    };
                    unsafe {
                        match length.as_str() {
                            "hh" => *(place as *mut i8) = count as i8,
                            "h" => *(place as *mut i16) = count as i16,
                            _ if long => *(place as *mut i64) = count as i64,
                            _ => *(place as *mut i32) = count as i32,
                        }
                    }
                }
            }
            b'@' if objects => {
                // A width or precision has no effect on an object's text.
                let object = args.next() as usize;
                out.extend(match info {
                    Some(info) => localized_object(object, info).into_bytes(),
                    None => crate::apple::core_data::string::describe(object).into_bytes(),
                });
            }
            other => {
                if !objects {
                    out.push(b'%');
                }
                out.push(other);
            }
        }
    }
    out
}
