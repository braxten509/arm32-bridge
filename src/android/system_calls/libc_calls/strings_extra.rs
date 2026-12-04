//! Extra narrow string, fortify `*_chk`, path, integer division, and POSIX regex handlers.
//!
//! Used by `super::handler`. Uses `super` errno/text helpers, `super::stdio_streams::fgets_into`,
//! `super::super::printf`, `crate::engine::{memory, runtime}`, and host `libc` regex functions.
//!
//! ARM32 `div`/`ldiv`/`lldiv`/`imaxdiv` return structs through the hidden `r0` pointer (`sret`).
//! Host `regex_t` is larger on 64-bit platforms than bionic's 16-byte 32-bit `regex_t`, so each
//! compiled host `regex_t` lives in a host table referenced by a 32-bit handle stored in `re_g`.
//!
//! Main parts, in order: POSIX regex FFI/table, `handler` dispatch (strings, fortify checks,
//! path helpers, division, allocator stubs, regex), path/regex helper functions, and unit tests.

use std::collections::HashMap;
use std::ffi::{c_char, CString};
use std::sync::Mutex;

use super::super::printf;
use super::stdio_streams::fgets_into;
use super::{clear_errno, host_text, last_errno, set_errno, static_text};
use crate::engine::memory;
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

/// Opaque storage large enough for host `regex_t` on both Linux glibc (64 B) and Android bionic (32 B).
#[repr(C, align(8))]
struct HostRegex {
    storage: [u8; 128],
}

#[cfg(target_os = "android")]
type HostRegOff = isize;
#[cfg(not(target_os = "android"))]
type HostRegOff = libc::c_int;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HostRegMatch {
    start: HostRegOff,
    end: HostRegOff,
}

struct CompiledRegex {
    regex: Box<HostRegex>,
    nosub: bool,
}

#[derive(Default)]
struct RegexTable {
    next: u32,
    compiled: HashMap<u32, CompiledRegex>,
}

static REGEXES: Mutex<Option<RegexTable>> = Mutex::new(None);

extern "C" {
    fn regcomp(regex: *mut HostRegex, pattern: *const c_char, flags: i32) -> i32;
    fn regexec(
        regex: *const HostRegex,
        text: *const c_char,
        match_count: usize,
        matches: *mut HostRegMatch,
        flags: i32,
    ) -> i32;
    fn regerror(code: i32, regex: *const HostRegex, buffer: *mut c_char, size: usize) -> usize;
    fn regfree(regex: *mut HostRegex);
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- extra narrow memory and string helpers ----
        "memccpy" => handler!(|uc, args| {
            let (destination, source, stop, count) = (args.u32(), args.u32(), args.u32() as u8, args.u32());
            let memory = mem();
            for offset in 0..count {
                let byte = memory.read_u8(source + offset);
                memory.write_u8(destination + offset, byte);
                if byte == stop {
                    return Ret::U32(destination + offset + 1);
                }
            }
            Ret::U32(0)
        }),
        "stpcpy" | "__stpcpy_chk" => handler!(|uc, args| {
            let (destination, source) = (args.u32(), args.u32());
            let bytes = mem().null_terminated(source).to_bytes().to_vec();
            let memory = mem();
            memory.write_bytes(destination, &bytes);
            memory.write_u8(destination + bytes.len() as u32, 0);
            Ret::U32(destination + bytes.len() as u32)
        }),
        "stpncpy" | "__stpncpy_chk" | "__stpncpy_chk2" => handler!(|uc, args| {
            let (destination, source, count) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let mut ended_at = destination + count;
            let mut ended = false;
            for offset in 0..count {
                let byte = if ended { 0 } else { memory.read_u8(source + offset) };
                if !ended && byte == 0 {
                    ended = true;
                    ended_at = destination + offset;
                }
                memory.write_u8(destination + offset, byte);
            }
            Ret::U32(ended_at)
        }),
        "__strncpy_chk" | "__strncpy_chk2" => handler!(|uc, args| {
            let (destination, source, count) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let mut ended = false;
            for offset in 0..count {
                let byte = if ended { 0 } else { memory.read_u8(source + offset) };
                ended |= byte == 0;
                memory.write_u8(destination + offset, byte);
            }
            Ret::U32(destination)
        }),
        "__strcat_chk" => handler!(|uc, args| {
            let (destination, source) = (args.u32(), args.u32());
            let memory = mem();
            let end = destination + memory.null_terminated(destination).to_bytes().len() as u32;
            let extra = memory.null_terminated(source).to_bytes().to_vec();
            memory.write_bytes(end, &extra);
            memory.write_u8(end + extra.len() as u32, 0);
            Ret::U32(destination)
        }),
        "__strncat_chk" => handler!(|uc, args| {
            let (destination, source, limit) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let end = destination + memory.null_terminated(destination).to_bytes().len() as u32;
            let mut copied = 0u32;
            while copied < limit {
                let byte = memory.read_u8(source + copied);
                if byte == 0 {
                    break;
                }
                memory.write_u8(end + copied, byte);
                copied += 1;
            }
            memory.write_u8(end + copied, 0);
            Ret::U32(destination)
        }),
        "__snprintf_chk" => handler!(|uc, args| {
            let (buffer, size, _flags, _buffer_size, format) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            if size > 0 {
                let copy = text.len().min(size as usize - 1);
                mem().write_bytes(buffer, &text[..copy]);
                mem().write_u8(buffer + copy as u32, 0);
            }
            Ret::U32(text.len() as u32)
        }),
        "__sprintf_chk" => handler!(|uc, args| {
            let (buffer, _flags, _buffer_size, format) = (args.u32(), args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            mem().write_bytes(buffer, &text);
            mem().write_u8(buffer + text.len() as u32, 0);
            Ret::U32(text.len() as u32)
        }),
        "__fgets_chk" => handler!(|uc, args| {
            let (buffer, size, file, _buffer_size) = (args.u32(), args.i32(), args.u32(), args.u32());
            Ret::U32(fgets_into(buffer, size, file))
        }),
        "__FD_CLR_chk" => handler!(|uc, args| {
            let (fd, set, set_size) = (args.i32(), args.u32(), args.u32());
            if fd >= 0 && set != 0 {
                let bit = fd as u32;
                let byte_index = bit / 8;
                if byte_index < set_size {
                    let current = mem().read_u8(set + byte_index);
                    mem().write_u8(set + byte_index, current & !(1u8 << (bit & 7)));
                }
            }
            Ret::Void
        }),
        "__umask_chk" => handler!(|uc, args| Ret::U32(unsafe { libc::umask(args.u32() as libc::mode_t) } as u32)),
        "strcasestr" => handler!(|uc, args| {
            let (haystack, needle) = (args.u32(), args.u32());
            let memory = mem();
            let hay = memory.null_terminated(haystack).to_bytes();
            let need = memory.null_terminated(needle).to_bytes();
            if need.is_empty() {
                return Ret::U32(haystack);
            }
            let found = hay
                .windows(need.len())
                .position(|window| window.eq_ignore_ascii_case(need));
            Ret::U32(found.map_or(0, |index| haystack + index as u32))
        }),
        "strndup" => handler!(|uc, args| {
            let (source, limit) = (args.u32(), args.u32());
            let memory = mem();
            let mut length = 0u32;
            while length < limit && memory.read_u8(source + length) != 0 {
                length += 1;
            }
            let bytes = memory.bytes(source, length as usize).to_vec();
            Ret::U32(runtime::heap().strdup(&bytes))
        }),
        "strsep" => handler!(|uc, args| {
            let (string_pointer, delimiters) = (args.u32(), args.u32());
            let start = mem().read_u32(string_pointer);
            if start == 0 {
                return Ret::U32(0);
            }
            let memory = mem();
            let delimiter_bytes = memory.null_terminated(delimiters).to_bytes().to_vec();
            let mut cursor = start;
            loop {
                let byte = memory.read_u8(cursor);
                if byte == 0 {
                    memory.write_u32(string_pointer, 0);
                    return Ret::U32(start);
                }
                if delimiter_bytes.contains(&byte) {
                    memory.write_u8(cursor, 0);
                    memory.write_u32(string_pointer, cursor + 1);
                    return Ret::U32(start);
                }
                cursor += 1;
            }
        }),
        "strtoimax" => handler!(|uc, args| {
            let (text, end_out, base) = (args.u32(), args.u32(), args.i32());
            let mut end: *mut c_char = std::ptr::null_mut();
            clear_errno();
            let value = unsafe { libc::strtoll(host_text(text), &mut end, base) };
            if end_out != 0 {
                mem().write_u32(end_out, mem().guest(end as *const u8));
            }
            if last_errno() != 0 {
                set_errno(uc, last_errno());
            }
            Ret::U64(value as u64)
        }),
        "strtoumax" => handler!(|uc, args| {
            let (text, end_out, base) = (args.u32(), args.u32(), args.i32());
            let mut end: *mut c_char = std::ptr::null_mut();
            clear_errno();
            let value = unsafe { libc::strtoull(host_text(text), &mut end, base) };
            if end_out != 0 {
                mem().write_u32(end_out, mem().guest(end as *const u8));
            }
            if last_errno() != 0 {
                set_errno(uc, last_errno());
            }
            Ret::U64(value)
        }),
        "ffs" => handler!(|uc, args| {
            let value = args.u32();
            Ret::U32(if value == 0 { 0 } else { value.trailing_zeros() + 1 })
        }),
        "dirname" => handler!(|uc, args| {
            let path = args.u32();
            let memory = mem();
            let bytes = if path == 0 {
                b"".as_slice()
            } else {
                memory.null_terminated(path).to_bytes()
            };
            let result = split_dirname(bytes);
            Ret::U32(static_text(result))
        }),
        "dirname_r" => handler!(|uc, args| {
            let (path, out, size) = (args.u32(), args.u32(), args.u32());
            let bytes = if path == 0 {
                Vec::new()
            } else {
                mem().null_terminated(path).to_bytes().to_vec()
            };
            write_path_part(uc, split_dirname(&bytes), out, size)
        }),
        "basename_r" => handler!(|uc, args| {
            let (path, out, size) = (args.u32(), args.u32(), args.u32());
            let bytes = if path == 0 {
                Vec::new()
            } else {
                mem().null_terminated(path).to_bytes().to_vec()
            };
            write_path_part(uc, split_basename(&bytes), out, size)
        }),
        // ARM32 `div_t` / `ldiv_t` (8 bytes) and `lldiv_t` / `imaxdiv_t` (16 bytes) use `sret` in `r0`.
        "div" | "ldiv" => handler!(|uc, args| {
            let (out, numerator, denominator) = (args.u32(), args.i32(), args.i32());
            let (quotient, remainder) = if denominator == 0 {
                (0, 0)
            } else {
                (numerator.wrapping_div(denominator), numerator.wrapping_rem(denominator))
            };
            mem().write_u32(out, quotient as u32);
            mem().write_u32(out + 4, remainder as u32);
            Ret::U32(out)
        }),
        "lldiv" | "imaxdiv" => handler!(|uc, args| {
            let (out, numerator, denominator) = (args.u32(), args.i64(), args.i64());
            let (quotient, remainder) = if denominator == 0 {
                (0, 0)
            } else {
                (numerator.wrapping_div(denominator), numerator.wrapping_rem(denominator))
            };
            mem().write_u64(out, quotient as u64);
            mem().write_u64(out + 8, remainder as u64);
            Ret::U32(out)
        }),
        "valloc" => handler!(|uc, args| Ret::U32(runtime::heap().memalign(memory::PAGE, args.u32()))),
        "pvalloc" => handler!(|uc, args| {
            let rounded = args.u32().saturating_add(memory::PAGE - 1) & !(memory::PAGE - 1);
            Ret::U32(runtime::heap().memalign(memory::PAGE, rounded.max(memory::PAGE)))
        }),
        "brk" | "sbrk" => handler!(|uc, args| {
            set_errno(uc, libc::ENOMEM);
            Ret::U32(u32::MAX)
        }),
        "get_malloc_leak_info" => handler!(|uc, args| {
            let (info, overall_size, info_size, total_memory, backtrace_size) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            for slot in [info, overall_size, info_size, total_memory, backtrace_size] {
                if slot != 0 {
                    mem().write_u32(slot, 0);
                }
            }
            Ret::Void
        }),
        "free_malloc_leak_info" => handler!(|uc, args| Ret::Void),

        // ---- POSIX regular expressions ----
        "regcomp" => handler!(|uc, args| {
            let (guest_regex, pattern, flags) = (args.u32(), args.u32(), args.i32());
            if guest_regex == 0 || pattern == 0 {
                return Ret::U32(16); // REG_INVARG
            }
            let memory = mem();
            // Bionic `REG_PEND` (0o40) supplies end pointer in `guest_regex->re_endp` (offset 8).
            let raw_pattern = if flags & 0o40 != 0 {
                let end = memory.read_u32(guest_regex + 8);
                if end < pattern {
                    return Ret::U32(16);
                }
                memory.bytes(pattern, (end - pattern) as usize).to_vec()
            } else {
                memory.null_terminated(pattern).to_bytes().to_vec()
            };
            let pattern_bytes = if flags & 0o20 != 0 {
                escape_literal_regex(&raw_pattern)
            } else {
                raw_pattern
            };
            let Ok(pattern_cstring) = CString::new(pattern_bytes.as_slice()) else {
                return Ret::U32(16);
            };
            let host_flags = translate_regcomp_flags(flags);
            let mut compiled = Box::new(HostRegex { storage: [0; 128] });
            let status = unsafe { regcomp(&mut *compiled, pattern_cstring.as_ptr(), host_flags) };
            if status != 0 {
                return Ret::U32(status as u32);
            }
            let nsub = count_capture_groups(&pattern_bytes, flags);
            let nosub = flags & 0o4 != 0;
            let handle = {
                let mut guard = REGEXES.lock().unwrap_or_else(|poison| poison.into_inner());
                let table = guard.get_or_insert_with(RegexTable::default);
                table.next = table.next.wrapping_add(1).max(1);
                let id = table.next;
                table.compiled.insert(id, CompiledRegex { regex: compiled, nosub });
                id
            };
            // ARM32 `regex_t`: { re_magic: i32, re_nsub: u32, re_endp: u32, re_g: u32 }.
            memory.write_u32(guest_regex, 0x7265_6778);
            memory.write_u32(guest_regex + 4, nsub);
            memory.write_u32(guest_regex + 8, 0);
            memory.write_u32(guest_regex + 12, handle);
            Ret::U32(0)
        }),
        "regexec" => handler!(|uc, args| {
            let (guest_regex, text, match_count, matches_out, flags) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.i32());
            if guest_regex == 0 || text == 0 {
                return Ret::U32(16);
            }
            let handle = mem().read_u32(guest_regex + 12);
            let start_end = flags & 4 != 0;
            let slot_count = if matches_out != 0 {
                if start_end {
                    match_count.max(1) as usize
                } else {
                    match_count as usize
                }
            } else {
                0
            };
            let mut host_matches = vec![HostRegMatch::default(); slot_count];
            if start_end && matches_out != 0 {
                host_matches[0].start = mem().read_u32(matches_out) as i32 as HostRegOff;
                host_matches[0].end = mem().read_u32(matches_out + 4) as i32 as HostRegOff;
            }
            let guard = REGEXES.lock().unwrap_or_else(|poison| poison.into_inner());
            let Some(entry) = guard.as_ref().and_then(|table| table.compiled.get(&handle)) else {
                return Ret::U32(16);
            };
            let nosub = entry.nosub;
            let pointer = if host_matches.is_empty() {
                std::ptr::null_mut()
            } else {
                host_matches.as_mut_ptr()
            };
            let passed_count = if nosub { 0 } else { match_count as usize };
            let status = unsafe { regexec(&*entry.regex, host_text(text), passed_count, pointer, flags) };
            drop(guard);
            if status == 0 && !nosub && matches_out != 0 && match_count > 0 {
                let memory = mem();
                for (index, item) in host_matches.iter().take(match_count as usize).enumerate() {
                    memory.write_u32(matches_out + index as u32 * 8, item.start as i32 as u32);
                    memory.write_u32(matches_out + index as u32 * 8 + 4, item.end as i32 as u32);
                }
            }
            Ret::U32(status as u32)
        }),
        "regerror" => handler!(|uc, args| {
            let (code, guest_regex, buffer, size) = (args.i32(), args.u32(), args.u32(), args.u32());
            let handle = if guest_regex != 0 {
                mem().read_u32(guest_regex + 12)
            } else {
                0
            };
            let guard = REGEXES.lock().unwrap_or_else(|poison| poison.into_inner());
            let compiled_pointer = guard
                .as_ref()
                .and_then(|table| table.compiled.get(&handle))
                .map_or(std::ptr::null(), |entry| &*entry.regex as *const HostRegex);
            let out_pointer = if buffer == 0 || size == 0 {
                std::ptr::null_mut()
            } else {
                host_text(buffer)
            };
            let needed = unsafe { regerror(code, compiled_pointer, out_pointer, size as usize) };
            Ret::U32(needed as u32)
        }),
        "regfree" => handler!(|uc, args| {
            let guest_regex = args.u32();
            if guest_regex != 0 {
                let handle = mem().read_u32(guest_regex + 12);
                mem().write_u32(guest_regex + 12, 0);
                let removed = REGEXES
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .as_mut()
                    .and_then(|table| table.compiled.remove(&handle));
                if let Some(mut entry) = removed {
                    unsafe { regfree(&mut *entry.regex) };
                }
            }
            Ret::Void
        }),
        _ => None,
    }
}

fn split_dirname(path: &[u8]) -> &[u8] {
    let mut end = path.len();
    while end > 1 && path[end - 1] == b'/' {
        end -= 1;
    }
    let trimmed = &path[..end];
    if trimmed.is_empty() {
        return b".";
    }
    if trimmed == b"/" {
        return b"/";
    }
    let Some(slash) = trimmed.iter().rposition(|&byte| byte == b'/') else {
        return b".";
    };
    let mut directory_end = slash;
    while directory_end > 1 && trimmed[directory_end - 1] == b'/' {
        directory_end -= 1;
    }
    if directory_end == 0 {
        b"/"
    } else {
        &trimmed[..directory_end]
    }
}

fn split_basename(path: &[u8]) -> &[u8] {
    let mut end = path.len();
    while end > 1 && path[end - 1] == b'/' {
        end -= 1;
    }
    let trimmed = &path[..end];
    if trimmed.is_empty() {
        return b".";
    }
    if trimmed == b"/" {
        return b"/";
    }
    match trimmed.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => &trimmed[slash + 1..],
        None => trimmed,
    }
}

fn write_path_part(uc: &Uc, part: &[u8], out: u32, size: u32) -> Ret {
    if out != 0 {
        if part.len() as u32 >= size {
            set_errno(uc, libc::ERANGE);
            return Ret::U32(u32::MAX);
        }
        mem().write_bytes(out, part);
        mem().write_u8(out + part.len() as u32, 0);
    }
    Ret::U32(part.len() as u32)
}

/// Translates bionic `regcomp` flags to the host C library's flag bits.
///
/// Bionic defines `REG_NOSUB = 4` and `REG_NEWLINE = 8`, whereas Linux glibc swaps them.
fn translate_regcomp_flags(bionic_flags: i32) -> i32 {
    #[cfg(target_os = "android")]
    {
        // `REG_NOSPEC` (0o20) and `REG_PEND` (0o40) are pre-handled above.
        bionic_flags & !(0o20 | 0o40)
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut out = 0;
        if bionic_flags & 0o1 != 0 && bionic_flags & 0o20 == 0 {
            out |= 1; // REG_EXTENDED
        }
        if bionic_flags & 0o2 != 0 {
            out |= 2; // REG_ICASE
        }
        if bionic_flags & 0o10 != 0 {
            out |= 4; // glibc REG_NEWLINE
        }
        if bionic_flags & 0o4 != 0 {
            out |= 8; // glibc REG_NOSUB
        }
        out
    }
}

/// Escapes BRE metacharacters so bionic's `REG_NOSPEC` matches literals on both Android and Linux.
fn escape_literal_regex(pattern: &[u8]) -> Vec<u8> {
    let mut escaped = Vec::with_capacity(pattern.len() * 2);
    for &byte in pattern {
        if matches!(byte, b'.' | b'[' | b'\\' | b'*' | b'^' | b'$') {
            escaped.push(b'\\');
        }
        escaped.push(byte);
    }
    escaped
}

/// Counts parenthesized subexpressions in a POSIX BRE/ERE pattern for `regex_t::re_nsub`.
fn count_capture_groups(pattern: &[u8], flags: i32) -> u32 {
    if flags & 0o4 != 0 || flags & 0o20 != 0 {
        return 0;
    }
    let extended = flags & 1 != 0;
    let mut groups = 0u32;
    let mut in_bracket = false;
    let mut bracket_start = false;
    let mut index = 0;
    while index < pattern.len() {
        let byte = pattern[index];
        if in_bracket {
            if bracket_start && byte == b'^' {
                index += 1;
                continue;
            }
            if byte == b'[' && matches!(pattern.get(index + 1), Some(b':' | b'.' | b'=')) {
                let closer = pattern[index + 1];
                index += 2;
                while index + 1 < pattern.len() && !(pattern[index] == closer && pattern[index + 1] == b']') {
                    index += 1;
                }
                index = (index + 2).min(pattern.len());
                bracket_start = false;
                continue;
            }
            if byte == b']' && !bracket_start {
                in_bracket = false;
            }
            bracket_start = false;
            index += 1;
            continue;
        }
        if byte == b'\\' {
            if !extended && pattern.get(index + 1) == Some(&b'(') {
                groups += 1;
            }
            index += 2;
            continue;
        }
        if byte == b'[' {
            in_bracket = true;
            bracket_start = true;
        } else if extended && byte == b'(' {
            groups += 1;
        }
        index += 1;
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirname_and_basename_follow_posix_rules() {
        assert_eq!(split_dirname(b"/usr/lib/"), b"/usr");
        assert_eq!(split_dirname(b"/usr/"), b"/");
        assert_eq!(split_dirname(b"/"), b"/");
        assert_eq!(split_dirname(b"usr"), b".");
        assert_eq!(split_dirname(b""), b".");

        assert_eq!(split_basename(b"/usr/lib/"), b"lib");
        assert_eq!(split_basename(b"/"), b"/");
        assert_eq!(split_basename(b"usr"), b"usr");
        assert_eq!(split_basename(b""), b".");
    }

    #[test]
    fn capture_group_counter_and_host_regex_round_trip() {
        assert_eq!(count_capture_groups(br"\(a\)\(b\)", 0), 2);
        assert_eq!(count_capture_groups(b"(a)[(](b)", 1), 2);
        assert_eq!(count_capture_groups(b"[]a(][[:alpha:]](b)", 1), 1);
        assert_eq!(count_capture_groups(b"(a)(b)", 1 | 4), 0);

        let mut compiled = HostRegex { storage: [0; 128] };
        let flags = translate_regcomp_flags(0o1 | 0o10);
        assert_eq!(unsafe { regcomp(&mut compiled, c"(foo)(bar)".as_ptr(), flags) }, 0);
        let mut matches = [HostRegMatch::default(); 3];
        assert_eq!(
            unsafe { regexec(&compiled, c"xxfoobarzz".as_ptr(), 3, matches.as_mut_ptr(), 0) },
            0
        );
        assert_eq!((matches[0].start, matches[0].end), (2, 8));
        assert_eq!((matches[1].start, matches[1].end), (2, 5));
        assert_eq!((matches[2].start, matches[2].end), (5, 8));
        unsafe { regfree(&mut compiled) };
    }
}
