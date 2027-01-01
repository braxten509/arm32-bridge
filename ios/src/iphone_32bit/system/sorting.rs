//! Darwin 32-bit BSD sorting, extended strings, resource limits, `confstr`, and filesystem helpers.
//!
//! Used by `super::register` to provide BSD `qsort_r`/`mergesort`/`heapsort`, `strlcat`,
//! `strcasestr`, `strnstr`, `memmem`, `vasprintf`, `getrusage`, `getrlimit`/`setrlimit`, `confstr`,
//! `truncate`, `realpath`, `readlink`, `symlink`, `link`, `mkdtemp`, `futimes`, `chflags`,
//! and `fchflags`.
//!
//! Uses `arm32_bridge::{android::system_calls::printf, engine::runtime}`,
//! `crate::apple::core_data::foundation`, and `super::{checked, host_cstring}`.
//!
//! Main parts, in order: Darwin limit/rusage/confstr constants, `register`, BSD guest-callback
//! sorting helpers, and Darwin `rusage`/`rlimit` translation helpers.

use std::cmp::Ordering;

use arm32_bridge::android::system_calls::printf;
use arm32_bridge::engine::runtime::{call_guest, mem, stop_with_fault, ArgSource, Ret, Uc, VaList};
use arm32_bridge::handler;

use crate::apple::core_data::foundation;

use super::super::{alloc, free, function};
use super::{checked, host_cstring};

const DARWIN_EINVAL: u32 = 22;
const DARWIN_EFAULT: u32 = 14;
const DARWIN_ENOMEM: u32 = 12;

const DARWIN_RLIMIT_CPU: i32 = 0;
const DARWIN_RLIMIT_FSIZE: i32 = 1;
const DARWIN_RLIMIT_DATA: i32 = 2;
const DARWIN_RLIMIT_STACK: i32 = 3;
const DARWIN_RLIMIT_CORE: i32 = 4;
const DARWIN_RLIMIT_AS: i32 = 5;
const DARWIN_RLIMIT_MEMLOCK: i32 = 6;
const DARWIN_RLIMIT_NPROC: i32 = 7;
const DARWIN_RLIMIT_NOFILE: i32 = 8;
const DARWIN_RLIM_INFINITY: u64 = 0x7FFF_FFFF_FFFF_FFFF;

const CS_PATH: i32 = 1;
const CONFSTR_DARWIN_USER_FOLDER: i32 = 65536;
const CONFSTR_DARWIN_USER_TEMP_FOLDER: i32 = 65537;
const CONFSTR_DARWIN_USER_CACHE_FOLDER: i32 = 65538;

const RUSAGE_32_BYTES: usize = 72;
const TIMEVAL_32_BYTES: u32 = 8;
const WORD_BYTES: u32 = 4;
const FALLBACK_DEFAULT_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// Registers 32-bit BSD sorting, extended string/formatting, resource, and filesystem helpers.
pub(super) fn register() {
    // BSD qsort_r(base, count, width, thunk, compare(thunk, left, right)).
    function(
        "qsort_r",
        handler!(|uc, args| {
            let (base, count, width, thunk, compare) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let _ = sort_guest_array(uc, base, count, width, Some(thunk), compare);
            Ret::Void
        })
        .unwrap(),
    );
    for name in ["mergesort", "heapsort"] {
        function(
            name,
            handler!(|uc, args| {
                let (base, count, width, compare) = (args.u32(), args.u32(), args.u32(), args.u32());
                if width == 0 {
                    mem().write_u32(uc.get_data().errno_slot, DARWIN_EINVAL);
                    return Ret::U32(u32::MAX);
                }
                match sort_guest_array(uc, base, count, width, None, compare) {
                    Ok(()) => Ret::U32(0),
                    Err(()) => Ret::Void,
                }
            })
            .unwrap(),
        );
    }
    function(
        "strlcat",
        handler!(|_uc, args| {
            let (destination, source, size) = (args.u32(), args.u32(), args.u32());
            if source == 0 {
                return Ret::U32(0);
            }
            let memory = mem();
            let source_bytes = memory.string(source).into_bytes();
            if destination == 0 || size == 0 {
                return Ret::U32(source_bytes.len() as u32);
            }
            let mut destination_length = 0u32;
            while destination_length < size && memory.read_u8(destination + destination_length) != 0 {
                destination_length += 1;
            }
            if destination_length == size {
                return Ret::U32(size.saturating_add(source_bytes.len() as u32));
            }
            let copy = source_bytes.len().min((size - destination_length - 1) as usize);
            memory.write_bytes(destination + destination_length, &source_bytes[..copy]);
            memory.write_u8(destination + destination_length + copy as u32, 0);
            Ret::U32(destination_length.saturating_add(source_bytes.len() as u32))
        })
        .unwrap(),
    );
    function(
        "strcasestr",
        handler!(|_uc, args| {
            let (haystack, needle) = (args.u32(), args.u32());
            if haystack == 0 || needle == 0 {
                return Ret::U32(0);
            }
            let memory = mem();
            let hay = memory.string(haystack).into_bytes();
            let need = memory.string(needle).into_bytes();
            if need.is_empty() {
                return Ret::U32(haystack);
            }
            if need.len() > hay.len() {
                return Ret::U32(0);
            }
            for offset in 0..=hay.len() - need.len() {
                if hay[offset..offset + need.len()].eq_ignore_ascii_case(&need) {
                    return Ret::U32(haystack + offset as u32);
                }
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "strnstr",
        handler!(|_uc, args| {
            let (haystack, needle, length) = (args.u32(), args.u32(), args.u32());
            if haystack == 0 || needle == 0 {
                return Ret::U32(0);
            }
            let memory = mem();
            let need = memory.string(needle).into_bytes();
            if need.is_empty() {
                return Ret::U32(haystack);
            }
            // The text may go on past `length` without an end of its own.
            let hay: Vec<u8> = (0..length)
                .map(|offset| memory.read_u8(haystack + offset))
                .take_while(|&byte| byte != 0)
                .collect();
            let found = hay
                .windows(need.len())
                .position(|part| part == need)
                .map_or(0, |offset| haystack + offset as u32);
            Ret::U32(found)
        })
        .unwrap(),
    );
    function(
        "memmem",
        handler!(|_uc, args| {
            let (haystack, haystack_length, needle, needle_length) = (args.u32(), args.u32(), args.u32(), args.u32());
            if needle_length == 0 {
                return Ret::U32(haystack);
            }
            if haystack == 0 || needle == 0 || needle_length > haystack_length {
                return Ret::U32(0);
            }
            let memory = mem();
            let hay = memory.bytes(haystack, haystack_length as usize);
            let need = memory.bytes(needle, needle_length as usize);
            let found = hay
                .windows(needle_length as usize)
                .position(|window| window == need)
                .map_or(0, |offset| haystack + offset as u32);
            Ret::U32(found)
        })
        .unwrap(),
    );
    function(
        "vasprintf",
        handler!(|uc, args| {
            let (out, format, list) = (args.u32(), args.u32(), args.u32());
            if out == 0 || format == 0 {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EINVAL);
                return Ret::U32(u32::MAX);
            }
            let memory = mem();
            let text = printf::format(memory, format, &mut VaList { pointer: list });
            let buffer = alloc(text.len() as u32 + 1);
            if buffer == 0 {
                memory.write_u32(out, 0);
                memory.write_u32(uc.get_data().errno_slot, DARWIN_ENOMEM);
                return Ret::U32(u32::MAX);
            }
            memory.write_bytes(buffer, &text);
            memory.write_u8(buffer + text.len() as u32, 0);
            memory.write_u32(out, buffer);
            Ret::U32(text.len() as u32)
        })
        .unwrap(),
    );
    function(
        "getrusage",
        handler!(|uc, args| {
            let (who, out) = (args.i32(), args.u32());
            if out == 0 {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EFAULT);
                return Ret::U32(u32::MAX);
            }
            let mut host_usage: libc::rusage = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::getrusage(who, &mut host_usage) };
            if result == 0 {
                write_rusage_32(out, &host_usage);
            }
            checked(uc, result as i64)
        })
        .unwrap(),
    );
    function(
        "getrlimit",
        handler!(|uc, args| {
            let (resource, out) = (args.i32(), args.u32());
            let Some(host_resource) = host_rlimit_resource(resource) else {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EINVAL);
                return Ret::U32(u32::MAX);
            };
            if out == 0 {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EFAULT);
                return Ret::U32(u32::MAX);
            }
            let mut limit: libc::rlimit = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::getrlimit(host_resource as _, &mut limit) };
            if result == 0 {
                let memory = mem();
                let current = if limit.rlim_cur == libc::RLIM_INFINITY {
                    DARWIN_RLIM_INFINITY
                } else {
                    limit.rlim_cur as u64
                };
                let maximum = if limit.rlim_max == libc::RLIM_INFINITY {
                    DARWIN_RLIM_INFINITY
                } else {
                    limit.rlim_max as u64
                };
                memory.write_u64(out, current);
                memory.write_u64(out + 8, maximum);
            }
            checked(uc, result as i64)
        })
        .unwrap(),
    );
    function(
        "setrlimit",
        handler!(|uc, args| {
            let (resource, input) = (args.i32(), args.u32());
            let Some(host_resource) = host_rlimit_resource(resource) else {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EINVAL);
                return Ret::U32(u32::MAX);
            };
            if input == 0 {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EFAULT);
                return Ret::U32(u32::MAX);
            }
            let memory = mem();
            let raw_current = memory.read_u64(input);
            let raw_maximum = memory.read_u64(input + 8);
            let limit = libc::rlimit {
                rlim_cur: if raw_current == DARWIN_RLIM_INFINITY {
                    libc::RLIM_INFINITY
                } else {
                    raw_current as libc::rlim_t
                },
                rlim_max: if raw_maximum == DARWIN_RLIM_INFINITY {
                    libc::RLIM_INFINITY
                } else {
                    raw_maximum as libc::rlim_t
                },
            };
            checked(uc, unsafe { libc::setrlimit(host_resource as _, &limit) } as i64)
        })
        .unwrap(),
    );
    function(
        "confstr",
        handler!(|uc, args| {
            let (name, buffer, length) = (args.i32(), args.u32(), args.u32());
            let value = match name {
                CS_PATH => FALLBACK_DEFAULT_PATH.to_string(),
                CONFSTR_DARWIN_USER_FOLDER => format!("{}/", foundation::home()),
                CONFSTR_DARWIN_USER_TEMP_FOLDER => format!("{}/tmp/", foundation::home()),
                CONFSTR_DARWIN_USER_CACHE_FOLDER => format!("{}/Library/Caches/", foundation::home()),
                _ => {
                    mem().write_u32(uc.get_data().errno_slot, DARWIN_EINVAL);
                    return Ret::U32(0);
                }
            };
            let needed = value.len() as u32 + 1;
            if buffer != 0 && length > 0 {
                let copy = value.len().min(length as usize - 1);
                let memory = mem();
                memory.write_bytes(buffer, &value.as_bytes()[..copy]);
                memory.write_u8(buffer + copy as u32, 0);
            }
            Ret::U32(needed)
        })
        .unwrap(),
    );
    function(
        "truncate",
        handler!(|uc, args| {
            let (path, length) = (args.u32(), args.i64());
            checked(uc, unsafe { libc::truncate(host_cstring(path), length) } as i64)
        })
        .unwrap(),
    );
    function(
        "realpath",
        handler!(|uc, args| {
            let (path, resolved) = (args.u32(), args.u32());
            if path == 0 {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EINVAL);
                return Ret::U32(0);
            }
            let mapped = unsafe { crate::apple::services::paths::host_zone_read_path_bytes(host_cstring(path)) };
            let host_result = unsafe { libc::realpath(mapped.as_ptr(), std::ptr::null_mut()) };
            if host_result.is_null() {
                super::set_errno_from_host(uc);
                return Ret::U32(0);
            }
            let text = unsafe { std::ffi::CStr::from_ptr(host_result) }.to_bytes().to_vec();
            unsafe { libc::free(host_result.cast()) };
            let output = if resolved != 0 {
                resolved
            } else {
                alloc(text.len() as u32 + 1)
            };
            if output == 0 {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_ENOMEM);
                return Ret::U32(0);
            }
            let memory = mem();
            memory.write_bytes(output, &text);
            memory.write_u8(output + text.len() as u32, 0);
            Ret::U32(output)
        })
        .unwrap(),
    );
    function(
        "readlink",
        handler!(|uc, args| {
            let (path, buffer, size) = (args.u32(), args.u32(), args.u32());
            let mapped = unsafe { crate::apple::services::paths::host_zone_read_path_bytes(host_cstring(path)) };
            checked(
                uc,
                unsafe { libc::readlink(mapped.as_ptr(), host_cstring(buffer), size as usize) } as i64,
            )
        })
        .unwrap(),
    );
    function(
        "symlink",
        handler!(|uc, args| {
            let (target, link_path) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::symlink(host_cstring(target), host_cstring(link_path)) } as i64,
            )
        })
        .unwrap(),
    );
    function(
        "link",
        handler!(|uc, args| {
            let (old_path, new_path) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::link(host_cstring(old_path), host_cstring(new_path)) } as i64,
            )
        })
        .unwrap(),
    );
    function(
        "mkdtemp",
        handler!(|uc, args| {
            let template = args.u32();
            if template == 0 {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EINVAL);
                return Ret::U32(0);
            }
            let result = unsafe { libc::mkdtemp(host_cstring(template)) };
            if result.is_null() {
                super::set_errno_from_host(uc);
                Ret::U32(0)
            } else {
                Ret::U32(template)
            }
        })
        .unwrap(),
    );
    function(
        "futimes",
        handler!(|uc, args| {
            let (descriptor, times) = (args.i32(), args.u32());
            let specs = (times != 0).then(|| {
                let memory = mem();
                [
                    libc::timespec {
                        tv_sec: memory.read_u32(times) as i32 as libc::time_t,
                        tv_nsec: (memory.read_u32(times + 4) as i32 as libc::c_long) * 1000,
                    },
                    libc::timespec {
                        tv_sec: memory.read_u32(times + 8) as i32 as libc::time_t,
                        tv_nsec: (memory.read_u32(times + 12) as i32 as libc::c_long) * 1000,
                    },
                ]
            });
            let pointer = specs.as_ref().map_or(std::ptr::null(), |values| values.as_ptr());
            checked(uc, unsafe { libc::futimens(descriptor, pointer) } as i64)
        })
        .unwrap(),
    );
    function("chflags", handler!(|_uc, _args| Ret::U32(0)).unwrap());
    function("fchflags", handler!(|_uc, _args| Ret::U32(0)).unwrap());
}

fn sort_guest_array(
    uc: &mut Uc,
    base: u32,
    count: u32,
    width: u32,
    thunk: Option<u32>,
    compare: u32,
) -> Result<(), ()> {
    if base == 0 || count <= 1 || width == 0 || compare == 0 {
        return Ok(());
    }
    let total_bytes = count.saturating_mul(width);
    let snapshot_guest = alloc(total_bytes);
    if snapshot_guest == 0 {
        return Ok(());
    }
    let original_bytes = mem().bytes(base, total_bytes as usize).to_vec();
    mem().write_bytes(snapshot_guest, &original_bytes);

    let mut indices: Vec<u32> = (0..count).collect();
    let mut fault: Option<String> = None;
    merge_sort_indices(&mut indices, &mut |left_index, right_index| {
        if fault.is_some() {
            return Ordering::Equal;
        }
        let left_pointer = snapshot_guest + left_index * width;
        let right_pointer = snapshot_guest + right_index * width;
        let result = match thunk {
            Some(context) => call_guest(uc, compare, &[context, left_pointer, right_pointer]),
            None => call_guest(uc, compare, &[left_pointer, right_pointer]),
        };
        match result {
            Ok(value) => (value as i32).cmp(&0),
            Err(error) => {
                fault = Some(error);
                Ordering::Equal
            }
        }
    });
    if let Some(error) = fault {
        free(snapshot_guest);
        stop_with_fault(uc, error);
        return Err(());
    }
    let mut sorted_bytes = Vec::with_capacity(total_bytes as usize);
    for original_index in indices {
        let start = (original_index * width) as usize;
        sorted_bytes.extend_from_slice(&original_bytes[start..start + width as usize]);
    }
    mem().write_bytes(base, &sorted_bytes);
    free(snapshot_guest);
    Ok(())
}

fn merge_sort_indices(items: &mut [u32], compare: &mut impl FnMut(u32, u32) -> Ordering) {
    if items.len() <= 1 {
        return;
    }
    let mid = items.len() / 2;
    merge_sort_indices(&mut items[..mid], compare);
    merge_sort_indices(&mut items[mid..], compare);
    let left = items[..mid].to_vec();
    let right = items[mid..].to_vec();
    let (mut left_index, mut right_index, mut output_index) = (0, 0, 0);
    while left_index < left.len() && right_index < right.len() {
        if compare(left[left_index], right[right_index]) != Ordering::Greater {
            items[output_index] = left[left_index];
            left_index += 1;
        } else {
            items[output_index] = right[right_index];
            right_index += 1;
        }
        output_index += 1;
    }
    while left_index < left.len() {
        items[output_index] = left[left_index];
        left_index += 1;
        output_index += 1;
    }
    while right_index < right.len() {
        items[output_index] = right[right_index];
        right_index += 1;
        output_index += 1;
    }
}

fn host_rlimit_resource(darwin_resource: i32) -> Option<i32> {
    Some(match darwin_resource {
        DARWIN_RLIMIT_CPU => libc::RLIMIT_CPU as i32,
        DARWIN_RLIMIT_FSIZE => libc::RLIMIT_FSIZE as i32,
        DARWIN_RLIMIT_DATA => libc::RLIMIT_DATA as i32,
        DARWIN_RLIMIT_STACK => libc::RLIMIT_STACK as i32,
        DARWIN_RLIMIT_CORE => libc::RLIMIT_CORE as i32,
        DARWIN_RLIMIT_AS => libc::RLIMIT_AS as i32,
        DARWIN_RLIMIT_MEMLOCK => libc::RLIMIT_MEMLOCK as i32,
        DARWIN_RLIMIT_NPROC => libc::RLIMIT_NPROC as i32,
        DARWIN_RLIMIT_NOFILE => libc::RLIMIT_NOFILE as i32,
        _ => return None,
    })
}

fn write_rusage_32(guest: u32, usage: &libc::rusage) {
    let memory = mem();
    memory.write_bytes(guest, &[0u8; RUSAGE_32_BYTES]);
    memory.write_u32(guest, usage.ru_utime.tv_sec as u32);
    memory.write_u32(guest + WORD_BYTES, usage.ru_utime.tv_usec as u32);
    memory.write_u32(guest + TIMEVAL_32_BYTES, usage.ru_stime.tv_sec as u32);
    memory.write_u32(guest + TIMEVAL_32_BYTES + WORD_BYTES, usage.ru_stime.tv_usec as u32);
    let counters = [
        usage.ru_maxrss as i32,
        usage.ru_ixrss as i32,
        usage.ru_idrss as i32,
        usage.ru_isrss as i32,
        usage.ru_minflt as i32,
        usage.ru_majflt as i32,
        usage.ru_nswap as i32,
        usage.ru_inblock as i32,
        usage.ru_oublock as i32,
        usage.ru_msgsnd as i32,
        usage.ru_msgrcv as i32,
        usage.ru_nsignals as i32,
        usage.ru_nvcsw as i32,
        usage.ru_nivcsw as i32,
    ];
    for (index, value) in counters.iter().enumerate() {
        memory.write_u32(guest + 2 * TIMEVAL_32_BYTES + index as u32 * WORD_BYTES, *value as u32);
    }
}
