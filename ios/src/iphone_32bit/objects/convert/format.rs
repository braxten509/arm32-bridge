//! Printf-style, `NSString`, and `NSPredicate` format parsing for 32-bit variadic calls.
//!
//! Used by `objects::convert::host_call` when marshaling `Varargs::Format` and `Varargs::VaList`
//! messages (and re-exported to `objects::convert` tests). Uses `objects::encoding::Ty` and
//! `super::Boundary`.
//!
//! Main parts, in order: the `FormatArg` classification enum, `format_kinds` parser, and the
//! `format_text` / `format_slots` arm64 variadic slot builders.

use super::super::encoding::Ty;
use super::Boundary;
use std::sync::Mutex;

/// Maximum distinct bad-object format warnings logged per run.
const MAX_BAD_OBJECT_LOGS: usize = 20;

/// Kind of one variadic argument consumed by a printf-style or Foundation format string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FormatArg {
    /// Four guest bytes, sign-extended into an 8-byte slot (`%d`, `%c`, `%ld`, `%hd`).
    Int,
    /// Four guest bytes without a sign (`%u`, `%x`, `%lu`, `%zu`): the upper half of the slot is zero.
    Unsigned,
    /// Eight guest bytes (`%lld`, `%qd`, `%jd`, and floating-point specifiers).
    Long,
    /// Objective-C object (`%@`, or predicate key-path `%K`).
    Object,
    /// Guest pointer translated to a host address (`%s`, `%S`, `%p`, `%n`).
    Pointer,
}

/// Parses the ordered variadic argument kinds read by a printf-style `format` string.
pub(super) fn format_kinds(format: &str) -> Vec<FormatArg> {
    let bytes = format.as_bytes();
    let mut sequential = Vec::new();
    // Positional specifiers (`%2$@`) index by 1-based place instead of sequential order.
    let mut positional: Vec<Option<FormatArg>> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        i += 1;
        if bytes.get(i) == Some(&b'%') {
            i += 1;
            continue;
        }
        // A place number is digits immediately after '%' followed by '$'.
        let digits_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let place = if i > digits_start && bytes.get(i) == Some(&b'$') {
            i += 1;
            Some(bytes[digits_start..i - 1].iter().fold(0usize, |total, &digit| {
                total.saturating_mul(10).saturating_add((digit - b'0') as usize)
            }))
        } else {
            i = digits_start;
            None
        };
        // `'` is no flag in Foundation's texts: `%'d` is written out as it is.
        while i < bytes.len() && b"-+ #0".contains(&bytes[i]) {
            i += 1;
        }
        let mut parse_width = |index: &mut usize| {
            if bytes.get(*index) == Some(&b'*') {
                sequential.push(FormatArg::Int);
                *index += 1;
            }
            while *index < bytes.len() && bytes[*index].is_ascii_digit() {
                *index += 1;
            }
        };
        parse_width(&mut i);
        if bytes.get(i) == Some(&b'.') {
            i += 1;
            parse_width(&mut i);
        }
        let mut longs = 0;
        while i < bytes.len() && b"hlqLjzt".contains(&bytes[i]) {
            if matches!(bytes[i], b'l' | b'q' | b'L' | b'j') {
                longs += if bytes[i] == b'l' { 1 } else { 2 };
            }
            i += 1;
        }
        let Some(&conversion) = bytes.get(i) else { break };
        i += 1;
        let kind = match conversion {
            // %K names a key path in an NSPredicate format string.
            b'@' | b'K' => FormatArg::Object,
            b's' | b'S' | b'p' | b'n' => FormatArg::Pointer,
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => FormatArg::Long,
            b'd' | b'i' | b'D' | b'u' | b'x' | b'X' | b'o' | b'O' | b'U' if longs >= 2 => FormatArg::Long,
            b'u' | b'x' | b'X' | b'o' | b'O' => FormatArg::Unsigned,
            b'd' | b'i' | b'D' | b'U' | b'c' | b'C' => FormatArg::Int,
            // Written out as it is, like on an iPhone: `%&` takes no argument.
            _ => continue,
        };
        match place {
            Some(place) if place > 0 => {
                if positional.len() < place {
                    positional.resize(place, None);
                }
                positional[place - 1] = Some(kind);
            }
            _ => sequential.push(kind),
        }
    }
    if positional.is_empty() {
        return sequential;
    }
    let mut kinds: Vec<FormatArg> = positional
        .into_iter()
        .map(|kind| kind.unwrap_or(FormatArg::Int))
        .collect();
    kinds.extend(sequential);
    kinds
}

/// Reads the text of a printf-style format argument (either a C string or a string object).
pub(super) fn format_text(argument_type: &Ty, format: u32, boundary: &mut dyn Boundary) -> Result<String, String> {
    match argument_type {
        Ty::CString => {
            let host = boundary.host_address(format) as *const libc::c_char;
            Ok(unsafe { std::ffi::CStr::from_ptr(host) }.to_string_lossy().into_owned())
        }
        _ => boundary
            .object_text(format)
            .ok_or_else(|| "format string is not a string object".to_string()),
    }
}

/// Converts variadic guest words read from `next` into 8-byte arm64 variadic/`va_list` slots.
pub(super) fn format_slots(
    text: &str,
    mut next: impl FnMut() -> u32,
    boundary: &mut dyn Boundary,
) -> Result<Vec<u64>, String> {
    let mut slots = Vec::new();
    for kind in format_kinds(text) {
        slots.push(match kind {
            FormatArg::Int => next() as i32 as i64 as u64,
            FormatArg::Unsigned => u64::from(next()),
            FormatArg::Long => {
                let low = next();
                u64::from(low) | u64::from(next()) << 32
            }
            // Invalid %@ words display as (null) rather than faulting the calling game frame.
            FormatArg::Object => match boundary.id_to_host(next()) {
                Ok(host) => host as u64,
                Err(error) => {
                    static TOLD: Mutex<Vec<String>> = Mutex::new(Vec::new());
                    let mut told = TOLD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    if told.len() < MAX_BAD_OBJECT_LOGS && !told.iter().any(|logged| logged == text) {
                        told.push(text.to_string());
                        crate::log!("format \"{text}\": a %@ argument is no object ({error}); shown as (null)");
                    }
                    0
                }
            },
            FormatArg::Pointer => match next() {
                0 => 0,
                guest_address => boundary.host_address(guest_address) as u64,
            },
        });
    }
    Ok(slots)
}
