//! Turns a log format string and its arguments into the finished text.
//!
//! Used by `super::os_log` and `super::system_log`. Uses `crate::loader::varargs` (the project's
//! printf, which does each single conversion) and `crate::apple_system::io` (error numbers).
//!
//! The arguments come either from the compact buffer Apple's `os_log` macros build (a summary
//! byte, a count, then one `{kind and flags, size, data}` item per argument) or from a C variadic
//! list. Both understand the `{public}`, `{private}`, and type notes `os_log` allows after `%`.
//!
//! A numbered argument (`%2$s`) picks its slot from a variadic list; a compact buffer already
//! holds the items in the order of the format, so there the number is only skipped.
//!
//! A buffer is read only as far as its count and its bytes go, and a pointer is followed only
//! when its item says it is one.
//!
//! As on an iPhone with no debugger attached, `os_log` shows `<private>` for text, objects, and
//! data that the game did not mark `{public}`, and for anything it marked private.
//!
//! Main parts, in order: the buffer's numbers, `Source` (where arguments come from), structured
//! component types, the formatting entry points, parsing one conversion, and writing one conversion.

use std::ffi::CString;
use std::fmt::Write;

use crate::loader::varargs::{self, Args};

/// Typed payload stored on an `OSLogMessageComponent` (redacted arguments stay `Undefined`).
#[derive(Clone, Debug)]
pub(crate) enum RecordedArgument {
    Undefined,
    Data(Vec<u8>),
    Double(f64),
    Signed(i64),
    Text(String),
    Unsigned(u64),
}

/// One formatted placeholder segment captured for `OSLogStore`.
#[derive(Clone, Debug)]
pub(crate) struct RecordedComponent {
    pub(crate) format_substring: String,
    pub(crate) placeholder: String,
    pub(crate) composed_message: String,
    pub(crate) argument: RecordedArgument,
}

/// Complete formatted message together with its structured components.
#[derive(Clone, Debug)]
pub(crate) struct FormattedLog {
    pub(crate) message: String,
    pub(crate) components: Vec<RecordedComponent>,
}

/// The buffer starts with a summary byte and an argument count.
const BUFFER_HEADER_BYTES: usize = 2;
/// Each item starts with its descriptor byte and its size byte.
const ITEM_HEADER_BYTES: usize = 2;
/// Item kinds (the descriptor's high four bits).
const KIND_SCALAR: u8 = 0;
const KIND_COUNT: u8 = 1;
const KIND_STRING: u8 = 2;
const KIND_POINTER: u8 = 3;
const KIND_OBJECT: u8 = 4;
const KIND_WIDE_STRING: u8 = 5;
const KIND_ERRNO: u8 = 6;
const KIND_MASK: u8 = 7;
/// The size of an item that carries an address, and of one that carries an `int`.
const POINTER_BYTES: usize = 8;
const INTEGER_BYTES: usize = 4;
/// Item flags (the descriptor's low four bits).
const FLAG_PRIVATE: u8 = 1;
const FLAG_PUBLIC: u8 = 2;
/// What Apple prints in place of a value it keeps back.
const PRIVATE_TEXT: &str = "<private>";
/// The characters a conversion may start with between `%` and its width.
const FLAG_CHARACTERS: &[u8] = b"-+ #0'";
const LENGTH_CHARACTERS: &[u8] = b"hlqLjzt";
const UUID_BYTES: usize = 16;

/// Where the arguments of a format string come from.
pub(super) enum Source<'a> {
    /// The argument items of an `os_log` compact buffer.
    Packed {
        bytes: &'a [u8],
        offset: usize,
        items_left: u8,
    },
    /// A C variadic list: one 8-byte slot per argument.
    Variadic { slots: *const u64, next: usize },
}

struct Argument {
    value: u64,
    flags: u8,
    /// The item's kind and size; a variadic list does not say.
    item: Option<(u8, usize)>,
}

#[derive(Clone, Copy)]
enum Number {
    Absent,
    /// `*`, or `*2$` naming the argument.
    FromArgument(Option<usize>),
    Fixed(i32),
}

struct Conversion<'a> {
    /// The argument named by `%2$`.
    position: Option<usize>,
    notes: Vec<&'a str>,
    flags: &'a str,
    width: Number,
    precision: Number,
    length: &'a str,
    letter: u8,
}

impl<'a> Source<'a> {
    /// The items of a compact buffer (none when the buffer is missing or too short).
    pub(super) fn packed(bytes: &'a [u8]) -> Source<'a> {
        Source::Packed {
            bytes,
            offset: BUFFER_HEADER_BYTES,
            items_left: bytes.get(1).copied().unwrap_or(0),
        }
    }

    pub(super) fn variadic(slots: *const u64) -> Source<'a> {
        Source::Variadic { slots, next: 0 }
    }

    /// The next item's descriptor and data, if the count and the bytes hold a whole one.
    fn peek(&self) -> Option<(u8, &'a [u8])> {
        let Source::Packed {
            bytes,
            offset,
            items_left,
        } = self
        else {
            return None;
        };
        if *items_left == 0 {
            return None;
        }
        let bytes: &'a [u8] = bytes;
        let descriptor = *bytes.get(*offset)?;
        let size = usize::from(*bytes.get(*offset + 1)?);
        let start = *offset + ITEM_HEADER_BYTES;
        Some((descriptor, bytes.get(start..start + size)?))
    }

    fn next_kind(&self) -> Option<u8> {
        self.peek().map(|(descriptor, _)| descriptor >> 4)
    }

    /// Takes the next argument, or the one `position` names (from 1) in a variadic list.
    fn next(&mut self, position: Option<usize>) -> Option<Argument> {
        let item = self.peek();
        match self {
            Source::Variadic { slots, next } => {
                let index = position.map_or(*next, |position| position.saturating_sub(1));
                *next = index + 1;
                Some(Argument {
                    value: unsafe { slots.add(index).read_unaligned() },
                    flags: 0,
                    item: None,
                })
            }
            Source::Packed { offset, items_left, .. } => {
                let (descriptor, data) = item?;
                *offset += ITEM_HEADER_BYTES + data.len();
                *items_left -= 1;
                let mut value = [0u8; 8];
                let kept = data.len().min(value.len());
                value[..kept].copy_from_slice(&data[..kept]);
                Some(Argument {
                    value: u64::from_le_bytes(value),
                    flags: descriptor & 0xf,
                    item: Some((descriptor >> 4, data.len())),
                })
            }
        }
    }
}

/// Formats `format` with the arguments of `source`. `saved_errno` is what `%m` names, and
/// `redact` hides private values the way `os_log` does.
pub(super) fn format_message(format: &[u8], source: Source, saved_errno: i32, redact: bool) -> String {
    format_message_structured(format, source, saved_errno, redact).message
}

/// Formats `format` and records each placeholder's typed component while keeping private values redacted.
pub(super) fn format_message_structured(
    format: &[u8],
    mut source: Source,
    saved_errno: i32,
    redact: bool,
) -> FormattedLog {
    let mut out = Vec::with_capacity(format.len());
    let mut components = Vec::new();
    let mut literal = Vec::new();
    let mut position = 0;
    while position < format.len() {
        if format[position] != b'%' {
            out.push(format[position]);
            literal.push(format[position]);
            position += 1;
            continue;
        }
        if format.get(position + 1) == Some(&b'%') {
            out.push(b'%');
            literal.push(b'%');
            position += 2;
            continue;
        }
        let Some((conversion, end)) = parse_conversion(format, position + 1) else {
            out.extend_from_slice(&format[position..]);
            literal.extend_from_slice(&format[position..]);
            break;
        };
        let placeholder = String::from_utf8_lossy(&format[position..end]).into_owned();
        let start = out.len();
        let argument = write_conversion(&mut out, &conversion, &mut source, saved_errno, redact);
        let composed_message = String::from_utf8_lossy(&out[start..]).into_owned();
        let format_substring = String::from_utf8_lossy(&literal).into_owned();
        literal.clear();
        components.push(RecordedComponent {
            format_substring,
            placeholder,
            composed_message,
            argument,
        });
        position = end;
    }
    if !literal.is_empty() {
        let trailing = String::from_utf8_lossy(&literal).into_owned();
        components.push(RecordedComponent {
            format_substring: trailing.clone(),
            placeholder: String::new(),
            composed_message: trailing,
            argument: RecordedArgument::Undefined,
        });
    }
    FormattedLog {
        message: String::from_utf8_lossy(&out).into_owned(),
        components,
    }
}

/// Apple's message for an Apple error number.
pub(super) fn error_text(apple: i32) -> String {
    if apple == 0 {
        return "Undefined error: 0".to_string();
    }
    match crate::apple_system::io::linux_errno(apple) {
        Some(linux) => {
            let text = std::io::Error::from_raw_os_error(linux).to_string();
            text.split(" (os error").next().unwrap_or_default().to_string()
        }
        None => format!("Unknown error: {apple}"),
    }
}

/// Reads the conversion that starts after a `%`; also returns where the format goes on.
fn parse_conversion(format: &[u8], mut position: usize) -> Option<(Conversion<'_>, usize)> {
    let mut argument = take_argument_number(format, &mut position);
    let mut notes = Vec::new();
    if format.get(position) == Some(&b'{') {
        let close = position + format[position..].iter().position(|&byte| byte == b'}')?;
        let inside = std::str::from_utf8(&format[position + 1..close]).unwrap_or_default();
        notes = inside.split(',').map(str::trim).collect();
        position = close + 1;
        argument = argument.or_else(|| take_argument_number(format, &mut position));
    }
    let flags = take_while(format, &mut position, |byte| FLAG_CHARACTERS.contains(&byte));
    let width = take_number(format, &mut position);
    let precision = if format.get(position) == Some(&b'.') {
        position += 1;
        match take_number(format, &mut position) {
            // A lone point means zero.
            Number::Absent => Number::Fixed(0),
            number => number,
        }
    } else {
        Number::Absent
    };
    let length = take_while(format, &mut position, |byte| LENGTH_CHARACTERS.contains(&byte));
    let letter = *format.get(position)?;
    let conversion = Conversion {
        position: argument,
        notes,
        flags,
        width,
        precision,
        length,
        letter,
    };
    Some((conversion, position + 1))
}

fn take_while<'a>(format: &'a [u8], position: &mut usize, wanted: impl Fn(u8) -> bool) -> &'a str {
    let start = *position;
    while format.get(*position).is_some_and(|&byte| wanted(byte)) {
        *position += 1;
    }
    std::str::from_utf8(&format[start..*position]).unwrap_or_default()
}

/// Takes a `2$` if one starts here.
fn take_argument_number(format: &[u8], position: &mut usize) -> Option<usize> {
    let mut end = *position;
    let digits = take_while(format, &mut end, |byte| byte.is_ascii_digit());
    if digits.is_empty() || format.get(end) != Some(&b'$') {
        return None;
    }
    let number = digits.parse().ok()?;
    *position = end + 1;
    Some(number)
}

/// A width or precision: digits, `*`, or `*2$`.
fn take_number(format: &[u8], position: &mut usize) -> Number {
    if format.get(*position) == Some(&b'*') {
        *position += 1;
        return Number::FromArgument(take_argument_number(format, position));
    }
    match take_while(format, position, |byte| byte.is_ascii_digit()) {
        "" => Number::Absent,
        digits => Number::Fixed(digits.parse().unwrap_or(0)),
    }
}

/// Takes the conversion's arguments from `source`, appends its text, and returns its typed value.
fn write_conversion(
    out: &mut Vec<u8>,
    conversion: &Conversion,
    source: &mut Source,
    saved_errno: i32,
    redact: bool,
) -> RecordedArgument {
    while source.next_kind() == Some(KIND_MASK) {
        source.next(None);
    }
    let width = match conversion.width {
        Number::Absent => None,
        Number::Fixed(width) => Some(width),
        Number::FromArgument(position) => source.next(position).map(|argument| argument.value as i32),
    };
    let precision = match conversion.precision {
        Number::Absent => None,
        Number::Fixed(precision) => {
            // A buffer may repeat a fixed precision as a count item of its own: Apple's compiler
            // does for text and data, older Swift libraries for every conversion.
            if source.next_kind() == Some(KIND_COUNT) {
                source.next(None);
            }
            Some(precision)
        }
        Number::FromArgument(position) => source
            .next(position)
            .map(|argument| argument.value as i32)
            .filter(|&precision| precision >= 0),
    };
    if conversion.letter == b'm' {
        let message = error_text(errno_of(source, saved_errno));
        out.extend(message.bytes());
        return RecordedArgument::Text(message);
    }
    let Some(argument) = source.next(conversion.position) else {
        out.extend_from_slice(b"<missing argument>");
        return RecordedArgument::Undefined;
    };
    if redact && hidden(conversion, argument.flags) {
        out.extend_from_slice(PRIVATE_TEXT.as_bytes());
        return RecordedArgument::Undefined;
    }
    if !safe_to_follow(conversion.letter, argument.item) {
        out.extend_from_slice(b"<decode: mismatch>");
        return RecordedArgument::Undefined;
    }
    let start = out.len();
    write_value(out, conversion, argument.value, width, precision);
    recorded_argument_for(conversion, argument.value, precision, &out[start..])
}

fn recorded_argument_for(
    conversion: &Conversion,
    value: u64,
    precision: Option<i32>,
    formatted: &[u8],
) -> RecordedArgument {
    let noted = |word: &str| conversion.notes.contains(&word);
    if noted("BOOL") || noted("bool") || noted("errno") || noted("darwin.errno") || noted("time_t") {
        return RecordedArgument::Text(String::from_utf8_lossy(formatted).into_owned());
    }
    match conversion.letter {
        b'd' | b'i' => {
            let signed = if matches!(conversion.length, "l" | "ll" | "q" | "j" | "z" | "t") {
                value as i64
            } else {
                i64::from(value as i32)
            };
            RecordedArgument::Signed(signed)
        }
        b'u' | b'x' | b'X' | b'o' | b'p' => RecordedArgument::Unsigned(value),
        b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => RecordedArgument::Double(f64::from_bits(value)),
        b'P' => {
            if value == 0 {
                RecordedArgument::Data(Vec::new())
            } else {
                let length = precision.map_or(0, |count| count.max(0) as usize);
                let slice = unsafe { std::slice::from_raw_parts(value as *const u8, length) };
                RecordedArgument::Data(slice.to_vec())
            }
        }
        b's' | b'S' | b'@' | b'c' => RecordedArgument::Text(String::from_utf8_lossy(formatted).into_owned()),
        _ => RecordedArgument::Undefined,
    }
}

/// The error number `%m` names. Apple's compiler stores an empty errno item and `saved_errno`
/// counts; older Swift libraries store the number itself as an `int` item.
fn errno_of(source: &mut Source, saved_errno: i32) -> i32 {
    match source.peek().map(|(descriptor, data)| (descriptor >> 4, data.len())) {
        Some((KIND_ERRNO, _)) => {
            source.next(None);
            saved_errno
        }
        Some((KIND_SCALAR, INTEGER_BYTES)) => source.next(None).map_or(saved_errno, |argument| argument.value as i32),
        _ => saved_errno,
    }
}

/// Whether a conversion that reads memory has an address to read, as far as the item says.
fn safe_to_follow(letter: u8, item: Option<(u8, usize)>) -> bool {
    let kinds: &[u8] = match letter {
        b's' | b'S' => &[KIND_STRING, KIND_WIDE_STRING],
        b'@' => &[KIND_OBJECT],
        b'P' => &[KIND_POINTER],
        _ => return true,
    };
    item.is_none_or(|(kind, size)| size == POINTER_BYTES && kinds.contains(&kind))
}

fn hidden(conversion: &Conversion, item_flags: u8) -> bool {
    let noted = |word: &str| conversion.notes.contains(&word);
    if noted("private") || noted("sensitive") || item_flags & FLAG_PRIVATE != 0 {
        return true;
    }
    let shown = noted("public") || item_flags & FLAG_PUBLIC != 0;
    !shown && matches!(conversion.letter, b's' | b'S' | b'@' | b'P')
}

fn write_value(out: &mut Vec<u8>, conversion: &Conversion, value: u64, width: Option<i32>, precision: Option<i32>) {
    let noted = |word: &str| conversion.notes.contains(&word);
    let number = value as i32;
    if noted("BOOL") {
        out.extend_from_slice(if number != 0 { b"YES" } else { b"NO" });
    } else if noted("bool") {
        out.extend_from_slice(if number != 0 { b"true" } else { b"false" });
    } else if noted("errno") || noted("darwin.errno") {
        out.extend(format!("[{number}: {}]", error_text(number)).bytes());
    } else if noted("time_t") {
        out.extend(time_text(value as i64).bytes());
    } else {
        let spec = |precision: Option<i32>| {
            let width = width.map_or(String::new(), |width| width.to_string());
            let precision = precision.map_or(String::new(), |precision| format!(".{precision}"));
            format!("%{}{width}{precision}", conversion.flags)
        };
        match conversion.letter {
            b'P' => out.extend(data_text(value as usize, precision, noted("uuid_t")).bytes()),
            b's' if conversion.length != "l" => write_text(out, &spec(None), value as usize, precision),
            b'p' if value == 0 => out.extend_from_slice(b"0x0"),
            // `%n` writes to memory; Apple's logging never does.
            b'n' => {}
            letter => {
                let whole = format!("{}{}{}", spec(precision), conversion.length, char::from(letter));
                let slots = [value];
                let objects = letter == b'@';
                out.extend(varargs::format(
                    whole.as_bytes(),
                    &mut Args::new(slots.as_ptr()),
                    objects,
                ));
            }
        }
    }
}

/// A `%s` argument. With a precision the text need not end in a zero, so no more is read.
fn write_text(out: &mut Vec<u8>, spec: &str, pointer: usize, precision: Option<i32>) {
    let text = if pointer == 0 {
        b"(null)".to_vec()
    } else {
        let limit = precision.map_or(usize::MAX, |precision| precision.max(0) as usize);
        let start = pointer as *const u8;
        let length = (0..limit).take_while(|&i| unsafe { *start.add(i) } != 0).count();
        unsafe { std::slice::from_raw_parts(start, length) }.to_vec()
    };
    let Ok(text) = CString::new(text) else {
        return;
    };
    let slots = [text.as_ptr() as u64];
    let whole = format!("{spec}s");
    out.extend(varargs::format(whole.as_bytes(), &mut Args::new(slots.as_ptr()), false));
}

/// A `%P` argument: `precision` bytes of memory, as hex or as a UUID.
fn data_text(pointer: usize, precision: Option<i32>, uuid: bool) -> String {
    if pointer == 0 {
        return "(null)".to_string();
    }
    let length = precision.map_or(0, |precision| precision.max(0) as usize);
    let bytes = unsafe { std::slice::from_raw_parts(pointer as *const u8, length) };
    let mut hex = String::with_capacity(length * 2);
    for byte in bytes {
        // Writing into a String cannot fail.
        let _ = write!(hex, "{byte:02X}");
    }
    if uuid && length == UUID_BYTES {
        format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        )
    } else {
        hex
    }
}

/// A `{time_t}` argument as local date and time.
fn time_text(seconds: i64) -> String {
    let seconds = seconds as libc::time_t;
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&seconds, &mut parts) }.is_null() {
        return seconds.to_string();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        parts.tm_year + 1900,
        parts.tm_mon + 1,
        parts.tm_mday,
        parts.tm_hour,
        parts.tm_min,
        parts.tm_sec
    )
}
