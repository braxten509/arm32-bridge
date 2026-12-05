//! Heap allocation, byte memory, narrow C string, number parsing, and search/sort handlers.
//!
//! Used by `super::handler` to dispatch `malloc`/`free`, `mem*`, `str*`, `atoi`/`strto*`,
//! `abs`, `strerror*`, `basename`, `qsort`, and `bsearch`. Uses `super` errno/text helpers and
//! `crate::engine::{log, runtime}`.
//!
//! Main parts, in order: host `strerror_r` FFI, `handler` dispatch (memory, strings, sorting),
//! and helpers (`report_bad_block`, `strtol_32`).

use std::sync::atomic::{fence, AtomicU32, Ordering};
use std::sync::Mutex;

use super::{back, clear_errno, guest_string_in_heap, host_text, last_errno, set_errno, static_text};
use crate::engine::log;
use crate::engine::runtime::{self, call_guest, mem, shared, ArgSource, Args, GuestCpu, Handler, Ret, Uc};
use crate::handler;

const GUARD_WAIT_KEY: u64 = 5 << 32;
static GUARD_LOCK: Mutex<()> = Mutex::new(());

extern "C" {
    fn strerror_r(errnum: i32, buffer: *mut libc::c_char, length: usize) -> *mut libc::c_char;
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- memory ----
        "malloc" => handler!(|uc, args| {
            let size = args.u32();
            if let Some(hook) = super::gnu_helpers::custom_malloc_hook() {
                let caller = uc.reg(runtime::LR);
                let result = call_guest(uc, hook, &[size, caller]).map_or(0, |value| value as u32);
                return Ret::U32(result);
            }
            Ret::U32(runtime::heap().malloc(size))
        }),
        "__default_malloc_hook" => handler!(|uc, args| Ret::U32(runtime::heap().malloc(args.u32()))),
        "_Znwj" | "_Znaj" | "_ZnwjRKSt9nothrow_t" | "_ZnajRKSt9nothrow_t" => handler!(|uc, args| {
            let size = args.u32().max(1);
            Ret::U32(runtime::heap().malloc(size))
        }),
        "__cxa_guard_acquire" => handler!(|uc, args| Ret::U32(guard_acquire(args.u32()))),
        "__cxa_guard_release" => handler!(|uc, args| {
            guard_finish(args.u32(), 1);
            Ret::Void
        }),
        "__cxa_guard_abort" => handler!(|uc, args| {
            guard_finish(args.u32(), 0);
            Ret::Void
        }),
        "calloc" => handler!(|uc, args| {
            let count = args.u32();
            let size = args.u32();
            Ret::U32(runtime::heap().calloc(count, size))
        }),
        "malloc_usable_size" | "dlmalloc_usable_size" => {
            handler!(|uc, args| Ret::U32(runtime::heap().usable_size(args.u32())))
        }
        // struct mallinfo is ten size_t fields, returned through a hidden pointer (r0). Free
        // space inside the heap isn't tracked, so all of it counts as in use.
        "mallinfo" => handler!(|uc, args| {
            let out = args.u32();
            let arena = runtime::heap().arena_size();
            mem().write_bytes(out, &[0; 40]);
            mem().write_u32(out, arena);
            mem().write_u32(out + 28, arena);
            Ret::U32(out)
        }),
        // The check and the work under one heap lock.
        "realloc" => handler!(|uc, args| {
            let (pointer, size) = (args.u32(), args.u32());
            if let Some(hook) = super::gnu_helpers::custom_realloc_hook() {
                let caller = uc.reg(runtime::LR);
                let result = call_guest(uc, hook, &[pointer, size, caller]).map_or(0, |value| value as u32);
                return Ret::U32(result);
            }
            realloc_checked(uc, pointer, size)
        }),
        "__default_realloc_hook" => handler!(|uc, args| {
            let (pointer, size) = (args.u32(), args.u32());
            realloc_checked(uc, pointer, size)
        }),
        "free" => handler!(|uc, args| {
            let pointer = args.u32();
            if let Some(hook) = super::gnu_helpers::custom_free_hook() {
                let caller = uc.reg(runtime::LR);
                let _ = call_guest(uc, hook, &[pointer, caller]);
                return Ret::Void;
            }
            free_checked(uc, pointer)
        }),
        "__default_free_hook" | "_ZdlPv" | "_ZdlPvRKSt9nothrow_t" | "_ZdaPv" | "_ZdaPvRKSt9nothrow_t" => {
            handler!(|uc, args| free_checked(uc, args.u32()))
        }
        "memalign" => handler!(|uc, args| {
            let (align, size) = (args.u32(), args.u32());
            if let Some(hook) = super::gnu_helpers::custom_memalign_hook() {
                let caller = uc.reg(runtime::LR);
                let result = call_guest(uc, hook, &[align, size, caller]).map_or(0, |value| value as u32);
                return Ret::U32(result);
            }
            Ret::U32(runtime::heap().memalign(align, size))
        }),
        "__default_memalign_hook" => handler!(|uc, args| {
            let (align, size) = (args.u32(), args.u32());
            Ret::U32(runtime::heap().memalign(align, size))
        }),
        "posix_memalign" => handler!(|uc, args| {
            let out = args.u32();
            let align = args.u32();
            let size = args.u32();
            let pointer = runtime::heap().memalign(align, size);
            mem().write_u32(out, pointer);
            Ret::U32(if pointer == 0 { libc::ENOMEM as u32 } else { 0 })
        }),
        "memcpy" | "__aeabi_memcpy" | "__aeabi_memcpy4" | "__aeabi_memcpy8" | "memmove" | "__aeabi_memmove"
        | "__aeabi_memmove4" | "__aeabi_memmove8" | "__memcpy_chk" | "__memmove_chk" => handler!(|uc, args| {
            let (destination, source, length) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            unsafe { std::ptr::copy(memory.host(source), memory.host(destination), length as usize) };
            Ret::U32(destination)
        }),
        "mempcpy" => handler!(|uc, args| {
            let (destination, source, length) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            unsafe { std::ptr::copy(memory.host(source), memory.host(destination), length as usize) };
            Ret::U32(destination.wrapping_add(length))
        }),
        "swab" => handler!(|uc, args| {
            let (source, destination, length) = (args.u32(), args.u32(), args.i32());
            if length >= 2 {
                let pairs = (length as usize) & !1;
                let bytes = mem().bytes(source, pairs).to_vec();
                let mut swapped = vec![0u8; pairs];
                for chunk in (0..pairs).step_by(2) {
                    swapped[chunk] = bytes[chunk + 1];
                    swapped[chunk + 1] = bytes[chunk];
                }
                mem().write_bytes(destination, &swapped);
            }
            Ret::Void
        }),
        "memset" | "__memset_chk" => handler!(|uc, args| {
            let (destination, value, length) = (args.u32(), args.u32(), args.u32());
            unsafe { std::ptr::write_bytes(mem().host(destination), value as u8, length as usize) };
            Ret::U32(destination)
        }),
        // Note the different argument order: (dest, n, c).
        "__aeabi_memset" | "__aeabi_memset4" | "__aeabi_memset8" => handler!(|uc, args| {
            let (destination, length, value) = (args.u32(), args.u32(), args.u32());
            unsafe { std::ptr::write_bytes(mem().host(destination), value as u8, length as usize) };
            Ret::U32(destination)
        }),
        "bzero" | "__aeabi_memclr" | "__aeabi_memclr4" | "__aeabi_memclr8" => handler!(|uc, args| {
            let (destination, length) = (args.u32(), args.u32());
            unsafe { std::ptr::write_bytes(mem().host(destination), 0, length as usize) };
            Ret::Void
        }),
        "memcmp" => handler!(|uc, args| {
            let (x, y, length) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            Ret::U32(unsafe { libc::memcmp(memory.host(x).cast(), memory.host(y).cast(), length as usize) } as u32)
        }),
        "memchr" => handler!(|uc, args| {
            let (start, value, length) = (args.u32(), args.i32(), args.u32());
            let found = unsafe { libc::memchr(mem().host(start).cast(), value, length as usize) };
            back(found as *const libc::c_char)
        }),
        "memrchr" => handler!(|uc, args| {
            let (start, value, length) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let bytes = memory.bytes(start, length as usize);
            Ret::U32(
                bytes
                    .iter()
                    .rposition(|byte| *byte == value as u8)
                    .map(|i| start + i as u32)
                    .unwrap_or(0),
            )
        }),
        "memmem" => handler!(|uc, args| {
            let (haystack, haystack_length, needle, needle_length) = (args.u32(), args.u32(), args.u32(), args.u32());
            let memory = mem();
            let found = unsafe {
                libc::memmem(
                    memory.host(haystack).cast(),
                    haystack_length as usize,
                    memory.host(needle).cast(),
                    needle_length as usize,
                )
            };
            back(found as *const libc::c_char)
        }),

        // ---- strings ----
        "strlen" | "__strlen_chk" => {
            handler!(|uc, args| Ret::U32(unsafe { libc::strlen(host_text(args.u32())) } as u32))
        }
        "strnlen" => handler!(|uc, args| {
            let (text, limit) = (args.u32(), args.u32());
            Ret::U32(unsafe { libc::strnlen(host_text(text), limit as usize) } as u32)
        }),
        // Only the C locale exists, so collating is plain comparing.
        "strcmp" | "strcoll" | "strcoll_l" => handler!(|uc, args| {
            let (x, y) = (args.u32(), args.u32());
            Ret::U32(unsafe { libc::strcmp(host_text(x), host_text(y)) } as u32)
        }),
        "strncmp" => handler!(|uc, args| {
            let (x, y, limit) = (args.u32(), args.u32(), args.u32());
            Ret::U32(unsafe { libc::strncmp(host_text(x), host_text(y), limit as usize) } as u32)
        }),
        "strcasecmp" | "strcasecmp_l" => handler!(|uc, args| {
            let (x, y) = (args.u32(), args.u32());
            Ret::U32(unsafe { libc::strcasecmp(host_text(x), host_text(y)) } as u32)
        }),
        "strncasecmp" | "strncasecmp_l" => handler!(|uc, args| {
            let (x, y, limit) = (args.u32(), args.u32(), args.u32());
            Ret::U32(unsafe { libc::strncasecmp(host_text(x), host_text(y), limit as usize) } as u32)
        }),
        "strchr" | "__strchr_chk" => handler!(|uc, args| {
            let (text, character) = (args.u32(), args.i32());
            back(unsafe { libc::strchr(host_text(text), character) })
        }),
        "strchrnul" => handler!(|uc, args| {
            let (text, character) = (args.u32(), args.u32() as u8);
            let memory = mem();
            let mut cursor = text;
            loop {
                let byte = memory.read_u8(cursor);
                if byte == character || byte == 0 {
                    return Ret::U32(cursor);
                }
                cursor += 1;
            }
        }),
        "strrchr" | "__strrchr_chk" => handler!(|uc, args| {
            let (text, character) = (args.u32(), args.i32());
            back(unsafe { libc::strrchr(host_text(text), character) })
        }),
        "strstr" => handler!(|uc, args| {
            let (haystack, needle) = (args.u32(), args.u32());
            back(unsafe { libc::strstr(host_text(haystack), host_text(needle)) })
        }),
        "strpbrk" => handler!(|uc, args| {
            let (text, accept) = (args.u32(), args.u32());
            back(unsafe { libc::strpbrk(host_text(text), host_text(accept)) })
        }),
        "strspn" => handler!(|uc, args| {
            let (text, accept) = (args.u32(), args.u32());
            Ret::U32(unsafe { libc::strspn(host_text(text), host_text(accept)) } as u32)
        }),
        "strcspn" => handler!(|uc, args| {
            let (text, reject) = (args.u32(), args.u32());
            Ret::U32(unsafe { libc::strcspn(host_text(text), host_text(reject)) } as u32)
        }),
        "strcpy" | "__strcpy_chk" => handler!(|uc, args| {
            let (destination, source) = (args.u32(), args.u32());
            unsafe { libc::strcpy(host_text(destination), host_text(source)) };
            Ret::U32(destination)
        }),
        "strncpy" => handler!(|uc, args| {
            let (destination, source, limit) = (args.u32(), args.u32(), args.u32());
            unsafe { libc::strncpy(host_text(destination), host_text(source), limit as usize) };
            Ret::U32(destination)
        }),
        "strcat" => handler!(|uc, args| {
            let (destination, source) = (args.u32(), args.u32());
            unsafe { libc::strcat(host_text(destination), host_text(source)) };
            Ret::U32(destination)
        }),
        "strncat" => handler!(|uc, args| {
            let (destination, source, limit) = (args.u32(), args.u32(), args.u32());
            unsafe { libc::strncat(host_text(destination), host_text(source), limit as usize) };
            Ret::U32(destination)
        }),
        // Appends within a whole buffer of `size` bytes; answers the length it tried to make.
        "strlcat" | "__strlcat_chk" => handler!(|uc, args| {
            let (destination, source, size) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let start = memory.null_terminated(destination).to_bytes().len().min(size as usize);
            let text = memory.null_terminated(source).to_bytes().to_vec();
            if start < size as usize {
                let copy = text.len().min(size as usize - start - 1);
                memory.write_bytes(destination + start as u32, &text[..copy]);
                memory.write_u8(destination + (start + copy) as u32, 0);
            }
            Ret::U32((start + text.len()) as u32)
        }),
        // C locale: the transformed text is the text itself.
        "strxfrm" | "strxfrm_l" => handler!(|uc, args| {
            let (destination, source, size) = (args.u32(), args.u32(), args.u32());
            let text = mem().null_terminated(source).to_bytes().to_vec();
            if (text.len() as u32) < size {
                mem().write_bytes(destination, &text);
                mem().write_u8(destination + text.len() as u32, 0);
            }
            Ret::U32(text.len() as u32)
        }),
        "strlcpy" | "__strlcpy_chk" => handler!(|uc, args| {
            let (destination, source, size) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let text = memory.null_terminated(source).to_bytes().to_vec();
            if size > 0 {
                let copy = text.len().min(size as usize - 1);
                memory.write_bytes(destination, &text[..copy]);
                memory.write_u8(destination + copy as u32, 0);
            }
            Ret::U32(text.len() as u32)
        }),
        "strdup" => handler!(|uc, args| {
            let source = args.u32();
            let text = mem().null_terminated(source).to_bytes().to_vec();
            Ret::U32(guest_string_in_heap(&text))
        }),
        "strtok" => handler!(|uc, args| {
            let (text, delimiters) = (args.u32(), args.u32());
            let mut next = if text == 0 {
                shared().state.strtok_next as *mut libc::c_char
            } else {
                host_text(text)
            };
            let token = unsafe {
                libc::strtok_r(
                    if text == 0 { std::ptr::null_mut() } else { next },
                    host_text(delimiters),
                    &mut next,
                )
            };
            shared().state.strtok_next = next as usize;
            back(token)
        }),
        "strtok_r" => handler!(|uc, args| {
            let (text, delimiters, save) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let mut next = memory.host_or_null(memory.read_u32(save)) as *mut libc::c_char;
            let token = unsafe { libc::strtok_r(host_text(text), host_text(delimiters), &mut next) };
            memory.write_u32(save, memory.guest(next as *const u8));
            back(token)
        }),
        "strtol" | "strtol_l" => handler!(|uc, args| strtol_32(uc, args, true)),
        "strtoul" | "strtoul_l" => handler!(|uc, args| strtol_32(uc, args, false)),
        "strtoll" | "strtoll_l" => handler!(|uc, args| {
            let (text, end_out, base) = (args.u32(), args.u32(), args.i32());
            let mut end: *mut libc::c_char = std::ptr::null_mut();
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
        "strtoull" | "strtoull_l" => handler!(|uc, args| {
            let (text, end_out, base) = (args.u32(), args.u32(), args.i32());
            let mut end: *mut libc::c_char = std::ptr::null_mut();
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
        "strtod" | "strtod_l" | "strtold" | "strtold_l" => handler!(|uc, args| {
            let (text, end_out) = (args.u32(), args.u32());
            let mut end: *mut libc::c_char = std::ptr::null_mut();
            let value = unsafe { libc::strtod(host_text(text), &mut end) };
            if end_out != 0 {
                mem().write_u32(end_out, mem().guest(end as *const u8));
            }
            Ret::F64(value)
        }),
        "strtof" | "strtof_l" => handler!(|uc, args| {
            let (text, end_out) = (args.u32(), args.u32());
            let mut end: *mut libc::c_char = std::ptr::null_mut();
            let value = unsafe { libc::strtof(host_text(text), &mut end) };
            if end_out != 0 {
                mem().write_u32(end_out, mem().guest(end as *const u8));
            }
            Ret::F32(value)
        }),
        "atoi" | "atol" => handler!(|uc, args| Ret::U32(unsafe { libc::atoll(host_text(args.u32())) } as i32 as u32)),
        "atoll" => handler!(|uc, args| Ret::U64(unsafe { libc::atoll(host_text(args.u32())) } as u64)),
        "atof" => handler!(|uc, args| Ret::F64(unsafe { libc::atof(host_text(args.u32())) })),
        "abs" | "labs" => handler!(|uc, args| Ret::U32(args.i32().wrapping_abs() as u32)),
        "llabs" | "imaxabs" => handler!(|uc, args| Ret::U64(args.i64().wrapping_abs() as u64)),
        "strerror" | "strerror_l" => handler!(|uc, args| {
            let number = args.i32();
            let text = std::io::Error::from_raw_os_error(number).to_string();
            let text = text.split(" (os error").next().unwrap_or("").as_bytes().to_vec();
            Ret::U32(static_text(&text))
        }),
        "strerror_r" => handler!(|uc, args| {
            // bionic's strerror_r is the POSIX one: returns 0 and fills the buffer.
            let (number, buffer, length) = (args.i32(), args.u32(), args.u32());
            let mut scratch = [0 as libc::c_char; 256];
            let text = unsafe { strerror_r(number, scratch.as_mut_ptr(), 256) };
            let text = if text.is_null() { scratch.as_ptr() } else { text };
            let bytes = unsafe { std::ffi::CStr::from_ptr(text) }.to_bytes();
            if length > 0 {
                let copy = bytes.len().min(length as usize - 1);
                mem().write_bytes(buffer, &bytes[..copy]);
                mem().write_u8(buffer + copy as u32, 0);
            }
            Ret::U32(0)
        }),
        "basename" => handler!(|uc, args| {
            let path = mem().string(args.u32());
            let trimmed = path.trim_end_matches('/');
            let base = if trimmed.is_empty() {
                "/"
            } else {
                trimmed.rsplit('/').next().unwrap_or("")
            };
            Ret::U32(static_text(base.as_bytes()))
        }),

        // ---- sorting with guest callbacks ----
        "qsort" => handler!(|uc, args| {
            let (base, count, size, compare) = (args.u32(), args.u32(), args.u32(), args.u32());
            if count < 2 || size == 0 {
                return Ret::Void;
            }
            let memory = mem();
            let items: Vec<Vec<u8>> = (0..count)
                .map(|i| memory.bytes(base + i * size, size as usize).to_vec())
                .collect();
            let left = runtime::heap().malloc(size);
            let right = runtime::heap().malloc(size);
            let mut order: Vec<usize> = (0..items.len()).collect();
            order.sort_by(|&x, &y| {
                memory.write_bytes(left, &items[x]);
                memory.write_bytes(right, &items[y]);
                match call_guest(uc, compare, &[left, right]) {
                    Ok(result) => (result as u32 as i32).cmp(&0),
                    Err(_) => std::cmp::Ordering::Equal,
                }
            });
            for (slot, &item) in order.iter().enumerate() {
                memory.write_bytes(base + slot as u32 * size, &items[item]);
            }
            runtime::heap().free(left);
            runtime::heap().free(right);
            Ret::Void
        }),
        "bsearch" => handler!(|uc, args| {
            let (key, base, count) = (args.u32(), args.u32(), args.u32());
            let (size, compare) = (args.u32(), args.u32());
            let (mut low, mut high) = (0u32, count);
            while low < high {
                let middle = low + (high - low) / 2;
                let element = base + middle * size;
                let Ok(result) = call_guest(uc, compare, &[key, element]) else {
                    return Ret::U32(0);
                };
                match (result as u32 as i32).cmp(&0) {
                    std::cmp::Ordering::Equal => return Ret::U32(element),
                    std::cmp::Ordering::Less => high = middle,
                    std::cmp::Ordering::Greater => low = middle + 1,
                }
            }
            Ret::U32(0)
        }),
        _ => None,
    }
}

/// A free or realloc of something that isn't a live heap block would corrupt
/// the heap: log who did it (first few times); the heap is left alone.
fn report_bad_block(uc: &Uc, call: &str, pointer: u32, reason: &str) {
    static REPORTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if REPORTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 30 {
        log::line(&format!(
            "[heap] refused {call}({pointer:#x}): {reason}; called from lr {:#x}",
            uc.reg(14)
        ));
    }
}

fn strtol_32(uc: &Uc, args: &mut Args, signed: bool) -> Ret {
    let text = args.u32();
    let end_out = args.u32();
    let base = args.i32();
    let mut end: *mut libc::c_char = std::ptr::null_mut();
    clear_errno();
    let (value, out_of_range) = if signed {
        let value = unsafe { libc::strtoll(host_text(text), &mut end, base) };
        let clamped = value.clamp(i32::MIN as i64, i32::MAX as i64);
        (clamped as u32, clamped != value)
    } else {
        let negative = starts_with_minus(mem().null_terminated(text).to_bytes());
        let value = unsafe { libc::strtoull(host_text(text), &mut end, base) };
        clamp_unsigned_32(value, negative, last_errno() == libc::ERANGE)
    };
    if end_out != 0 {
        mem().write_u32(end_out, mem().guest(end as *const u8));
    }
    if out_of_range {
        set_errno(uc, libc::ERANGE);
    } else if last_errno() != 0 {
        set_errno(uc, last_errno());
    }
    Ret::U32(value)
}

pub(super) fn starts_with_minus(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .find(|&&byte| !byte.is_ascii_whitespace())
        .is_some_and(|&byte| byte == b'-')
}

/// Converts a 64-bit `strtoull` result to 32-bit `unsigned long`, preserving C wraparound for `-1..=-UINT_MAX`.
pub(super) fn clamp_unsigned_32(value: u64, negative: bool, host_overflow: bool) -> (u32, bool) {
    if host_overflow {
        return (u32::MAX, true);
    }
    if negative {
        let magnitude = value.wrapping_neg();
        if magnitude > u32::MAX as u64 {
            (u32::MAX, true)
        } else {
            (value as u32, false)
        }
    } else if value > u32::MAX as u64 {
        (u32::MAX, true)
    } else {
        (value as u32, false)
    }
}

/// ARM32 C++ EABI static-local guard acquire (32-bit guard word: bit 0 = done, bit 1 = in progress).
fn guard_acquire(guard: u32) -> u32 {
    if guard == 0 {
        return 0;
    }
    let key = GUARD_WAIT_KEY | guard as u64;
    loop {
        {
            let _lock = GUARD_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
            let state = read_guard(guard);
            if state & 1 != 0 {
                return 0;
            }
            if state & 2 == 0 {
                write_guard(guard, state | 2);
                return 1;
            }
        }
        runtime::wait_until(key, None, || {
            let _lock = GUARD_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
            let state = read_guard(guard);
            state & 1 == 0 && state & 2 != 0
        });
    }
}

fn guard_finish(guard: u32, final_state: u32) {
    if guard == 0 {
        return;
    }
    {
        let _lock = GUARD_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        write_guard(guard, final_state);
    }
    runtime::wake_on(GUARD_WAIT_KEY | guard as u64);
}

fn read_guard(guard: u32) -> u32 {
    if guard & 3 == 0 {
        let atomic = unsafe { &*(mem().host(guard) as *const AtomicU32) };
        atomic.load(Ordering::Acquire)
    } else {
        fence(Ordering::SeqCst);
        mem().read_u32(guard)
    }
}

fn write_guard(guard: u32, value: u32) {
    if guard & 3 == 0 {
        let atomic = unsafe { &*(mem().host(guard) as *const AtomicU32) };
        atomic.store(value, Ordering::Release);
    } else {
        fence(Ordering::Release);
        mem().write_u32(guard, value);
        fence(Ordering::SeqCst);
    }
}

fn realloc_checked(uc: &Uc, pointer: u32, size: u32) -> Ret {
    let mut heap = runtime::heap();
    if let Some(reason) = (pointer != 0).then(|| heap.not_owned(pointer)).flatten() {
        drop(heap);
        report_bad_block(uc, "realloc", pointer, reason);
        return Ret::U32(0);
    }
    Ret::U32(heap.realloc(pointer, size))
}

fn free_checked(uc: &Uc, pointer: u32) -> Ret {
    if pointer == 0 {
        return Ret::Void;
    }
    let mut heap = runtime::heap();
    if let Some(reason) = heap.not_owned(pointer) {
        drop(heap);
        report_bad_block(uc, "free", pointer, reason);
        return Ret::Void;
    }
    heap.free(pointer);
    Ret::Void
}
