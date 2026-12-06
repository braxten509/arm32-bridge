//! Modern Android API 30–34 Linux I/O and descriptor libc handlers.
//!
//! Used by `super::handler` to dispatch `statx`, `copy_file_range`, `memfd_create`,
//! `close_range`, `preadv2`, `pwritev2`, `preadv64v2`, and `pwritev64v2`. Uses
//! `super::{ashmem, files_directories, storage_fallback}`, `crate::engine::memory`,
//! `crate::engine::runtime`, and `crate::engine::write_watch`.
//!
//! `struct statx` is a fixed 256-byte kernel ABI across ARM32, ARM64, and x86_64. Positioned
//! vectored reads and `statx` mark destination buffers with `write_watch::prepare_kernel_write`
//! before kernel writes, and `statx` routes non-`AT_EMPTY_PATH` paths through `/sdcard` fallback.
//!
//! Main parts, in order: Linux syscall constants, `handler` dispatch, per-call helper functions,
//! and unit tests exercising real Linux syscalls on anonymous `memfd` descriptors.

use std::ffi::CString;

use super::storage_fallback::run_path_read;
use super::{ashmem, checked, failed, host_text, last_errno, set_errno};
use crate::engine::memory::{layout, readable_region_end};
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret, Uc};
use crate::engine::write_watch;
use crate::handler;

/// Fixed Linux `struct statx` byte size, identical across ARM32, ARM64, and x86_64.
const STATX_BYTES: usize = 256;
/// Maximum `memfd_create` name length before NUL (Linux `NAME_MAX - 6 = 249`).
const MAX_MEMFD_NAME: usize = 249;
/// Maximum Linux path bytes scanned for NUL termination before returning `ENAMETOOLONG`.
const MAX_PATH_BYTES: usize = libc::PATH_MAX as usize;
/// Universal Linux syscall number for `close_range(first, last, flags)` (Linux 5.9+).
const SYS_CLOSE_RANGE: libc::c_long = 436;
/// `close_range` flag bit that sets `FD_CLOEXEC` without closing descriptors.
const CLOSE_RANGE_CLOEXEC: u32 = 1 << 2;
/// Maximum explicit `close_range` span forwarded directly; larger sweeps touch only tracked guest FDs.
const MAX_DIRECT_CLOSE_SPAN: u32 = 32;

/// Dispatches modern API 30–34 filesystem and descriptor libc calls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "statx" => handler!(|uc, args| {
            let (directory_fd, path, flags, mask, statx_buffer) =
                (args.i32(), args.u32(), args.i32(), args.u32(), args.u32());
            handle_statx(uc, directory_fd, path, flags, mask, statx_buffer)
        }),
        "copy_file_range" => handler!(|uc, args| {
            let (input_fd, input_offset, output_fd, output_offset, length, flags) =
                (args.i32(), args.u32(), args.i32(), args.u32(), args.u32(), args.u32());
            handle_copy_file_range(uc, input_fd, input_offset, output_fd, output_offset, length, flags)
        }),
        "memfd_create" => handler!(|uc, args| {
            let (name_address, flags) = (args.u32(), args.u32());
            handle_memfd_create(uc, name_address, flags)
        }),
        "close_range" => handler!(|uc, args| {
            let (first, last, flags) = (args.u32(), args.u32(), args.u32());
            handle_close_range(uc, first, last, flags)
        }),
        "preadv2" => handler!(|uc, args| {
            let (fd, vector, count, offset, flags) = (args.i32(), args.u32(), args.i32(), args.i32(), args.i32());
            handle_vectored_io2(uc, fd, vector, count, i64::from(offset), flags, false)
        }),
        "preadv64v2" => handler!(|uc, args| {
            let (fd, vector, count, offset, flags) = (args.i32(), args.u32(), args.i32(), args.i64(), args.i32());
            handle_vectored_io2(uc, fd, vector, count, offset, flags, false)
        }),
        "pwritev2" => handler!(|uc, args| {
            let (fd, vector, count, offset, flags) = (args.i32(), args.u32(), args.i32(), args.i32(), args.i32());
            handle_vectored_io2(uc, fd, vector, count, i64::from(offset), flags, true)
        }),
        "pwritev64v2" => handler!(|uc, args| {
            let (fd, vector, count, offset, flags) = (args.i32(), args.u32(), args.i32(), args.i64(), args.i32());
            handle_vectored_io2(uc, fd, vector, count, offset, flags, true)
        }),
        _ => None,
    }
}

fn handle_statx(uc: &Uc, directory_fd: i32, path: u32, flags: i32, mask: u32, statx_buffer: u32) -> Ret {
    if path == 0 || statx_buffer == 0 {
        return failed(uc, libc::EFAULT);
    }
    let path_bytes = match read_bounded_cstring(path, MAX_PATH_BYTES, libc::ENAMETOOLONG) {
        Ok(bytes) => bytes,
        Err(error) => return failed(uc, error),
    };
    if !layout().mapped_writable(statx_buffer, u64::from(statx_buffer) + STATX_BYTES as u64) {
        return failed(uc, libc::EFAULT);
    }
    let host_buffer = mem().host(statx_buffer);
    write_watch::prepare_kernel_write(host_buffer as usize, STATX_BYTES);
    let empty_descriptor_stat = (flags & libc::AT_EMPTY_PATH) != 0 && path_bytes.is_empty();
    if empty_descriptor_stat {
        return checked(uc, unsafe {
            raw_statx(directory_fd, host_text(path), flags, mask, host_buffer)
        });
    }
    run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
        raw_statx(folder_fd, target, flags, mask, host_buffer)
    })
}

fn handle_copy_file_range(
    uc: &Uc,
    input_fd: i32,
    input_offset: u32,
    output_fd: i32,
    output_offset: u32,
    length: u32,
    flags: u32,
) -> Ret {
    let memory = mem();
    let mut host_input_offset = if input_offset != 0 {
        if !layout().mapped(input_offset, u64::from(input_offset) + 8)
            || !layout().mapped_writable(input_offset, u64::from(input_offset) + 8)
        {
            return failed(uc, libc::EFAULT);
        }
        Some(memory.read_u64(input_offset) as i64)
    } else {
        None
    };
    let mut host_output_offset = if output_offset != 0 {
        if !layout().mapped(output_offset, u64::from(output_offset) + 8)
            || !layout().mapped_writable(output_offset, u64::from(output_offset) + 8)
        {
            return failed(uc, libc::EFAULT);
        }
        Some(memory.read_u64(output_offset) as i64)
    } else {
        None
    };
    let (moved, error) = without_gil(|| {
        let input_pointer = host_input_offset
            .as_mut()
            .map_or(std::ptr::null_mut(), std::ptr::from_mut);
        let output_pointer = host_output_offset
            .as_mut()
            .map_or(std::ptr::null_mut(), std::ptr::from_mut);
        let result = unsafe {
            raw_copy_file_range(
                input_fd,
                input_pointer,
                output_fd,
                output_pointer,
                length as usize,
                flags,
            )
        };
        (result, last_errno())
    });
    if moved < 0 {
        set_errno(uc, error);
        return Ret::U32(u32::MAX);
    }
    // Linux leaves caller-provided offsets untouched when 0 bytes are copied.
    if moved > 0 {
        if let Some(updated) = host_input_offset {
            if !layout().mapped_writable(input_offset, u64::from(input_offset) + 8) {
                return failed(uc, libc::EFAULT);
            }
            memory.write_u64(input_offset, updated as u64);
        }
        if let Some(updated) = host_output_offset {
            if !layout().mapped_writable(output_offset, u64::from(output_offset) + 8) {
                return failed(uc, libc::EFAULT);
            }
            memory.write_u64(output_offset, updated as u64);
        }
    }
    Ret::U32(moved as i32 as u32)
}

fn handle_memfd_create(uc: &Uc, name_address: u32, flags: u32) -> Ret {
    let bytes = match read_bounded_cstring(name_address, MAX_MEMFD_NAME, libc::EINVAL) {
        Ok(bytes) => bytes,
        Err(error) => return failed(uc, error),
    };
    let Ok(name) = CString::new(bytes) else {
        return failed(uc, libc::EINVAL);
    };
    checked(uc, unsafe { libc::memfd_create(name.as_ptr(), flags) } as i64)
}

fn handle_close_range(uc: &Uc, first: u32, last: u32, flags: u32) -> Ret {
    // Reject `CLOSE_RANGE_UNSHARE` and unknown flags so the host process FD table is never split.
    if first > last || (flags & !CLOSE_RANGE_CLOEXEC) != 0 {
        return failed(uc, libc::EINVAL);
    }
    let cloexec_only = (flags & CLOSE_RANGE_CLOEXEC) != 0;
    // Never let a bulk sweep like `close_range(3, UINT_MAX, 0)` destroy Android runtime/bridge FDs.
    if last - first >= MAX_DIRECT_CLOSE_SPAN {
        ashmem::apply_bulk_close_range(first, last, cloexec_only);
        return Ret::U32(0);
    }
    let result = unsafe { raw_close_range(first, last, flags) };
    if result == 0 && !cloexec_only {
        ashmem::note_close_range(first, last);
    }
    checked(uc, result)
}

/// Reads an array of 8-byte ARM32 `struct iovec` entries into host `libc::iovec` structs.
pub(super) fn read_iovec_array(vector: u32, count: i32) -> Result<Vec<libc::iovec>, i32> {
    const MAX_IOVEC_COUNT: i32 = 1024;
    if !(0..=MAX_IOVEC_COUNT).contains(&count) {
        return Err(libc::EINVAL);
    }
    if !layout().mapped(vector, u64::from(vector) + count as u64 * 8) {
        return Err(libc::EFAULT);
    }
    let memory = mem();
    let mut parts = Vec::with_capacity(count as usize);
    let mut total_bytes = 0usize;
    for index in 0..count as u32 {
        let base = memory.read_u32(vector + index * 8);
        let length = memory.read_u32(vector + index * 8 + 4);
        // ARM32 Linux rejects negative `ssize_t` lengths (bit 31 set) and sums above `SSIZE_MAX`.
        if length > i32::MAX as u32 {
            return Err(libc::EINVAL);
        }
        total_bytes = total_bytes.checked_add(length as usize).ok_or(libc::EINVAL)?;
        if total_bytes > i32::MAX as usize {
            return Err(libc::EINVAL);
        }
        parts.push(libc::iovec {
            iov_base: memory.host_or_null(base).cast(),
            iov_len: length as usize,
        });
    }
    Ok(parts)
}

/// Safely reads a NUL-terminated guest string across adjacent readable mappings up to `max_bytes`.
fn read_bounded_cstring(start: u32, max_bytes: usize, too_long_errno: i32) -> Result<Vec<u8>, i32> {
    if start == 0 {
        return Err(libc::EFAULT);
    }
    let memory = mem();
    let mut collected = Vec::new();
    let mut cursor = start;
    loop {
        let end = readable_region_end(cursor).ok_or(libc::EFAULT)?;
        if end <= cursor {
            return Err(libc::EFAULT);
        }
        let remaining = max_bytes.saturating_add(1).saturating_sub(collected.len());
        if remaining == 0 {
            return Err(too_long_errno);
        }
        let chunk_length = (end - cursor).min(remaining as u32) as usize;
        let chunk = memory.bytes(cursor, chunk_length);
        if let Some(nul_index) = chunk.iter().position(|&byte| byte == 0) {
            collected.extend_from_slice(&chunk[..nul_index]);
            return Ok(collected);
        }
        collected.extend_from_slice(chunk);
        if collected.len() > max_bytes {
            return Err(too_long_errno);
        }
        let Some(next) = cursor.checked_add(chunk_length as u32) else {
            return Err(libc::EFAULT);
        };
        cursor = next;
    }
}

fn handle_vectored_io2(uc: &Uc, fd: i32, vector: u32, count: i32, offset: i64, flags: i32, write: bool) -> Ret {
    let parts = match read_iovec_array(vector, count) {
        Ok(parts) => parts,
        Err(error) => return failed(uc, error),
    };
    if !write {
        for part in &parts {
            write_watch::prepare_kernel_write(part.iov_base as usize, part.iov_len);
        }
    }
    let (moved, error) = without_gil(|| {
        let result = unsafe { raw_vectored_io2(fd, &parts, offset, flags, write) };
        (result, last_errno())
    });
    if moved < 0 {
        set_errno(uc, error);
        return Ret::U32(u32::MAX);
    }
    Ret::U32(moved as i32 as u32)
}

unsafe fn raw_statx(directory_fd: i32, path: *const libc::c_char, flags: i32, mask: u32, output: *mut u8) -> i64 {
    libc::syscall(
        libc::SYS_statx,
        directory_fd,
        path,
        flags,
        mask,
        output.cast::<libc::c_void>(),
    ) as i64
}

unsafe fn raw_copy_file_range(
    input_fd: i32,
    input_offset: *mut i64,
    output_fd: i32,
    output_offset: *mut i64,
    length: usize,
    flags: u32,
) -> i64 {
    libc::syscall(
        libc::SYS_copy_file_range,
        input_fd,
        input_offset,
        output_fd,
        output_offset,
        length,
        flags as usize,
    ) as i64
}

unsafe fn raw_close_range(first: u32, last: u32, flags: u32) -> i64 {
    libc::syscall(SYS_CLOSE_RANGE, first as usize, last as usize, flags as usize) as i64
}

fn split_syscall_offset(offset: i64) -> (usize, usize) {
    let low = offset as u64 as usize;
    let high = if usize::BITS == 64 {
        0
    } else {
        ((offset as u64) >> 32) as usize
    };
    (low, high)
}

unsafe fn raw_vectored_io2(fd: i32, parts: &[libc::iovec], offset: i64, flags: i32, write: bool) -> i64 {
    let (offset_low, offset_high) = split_syscall_offset(offset);
    let number = if write { libc::SYS_pwritev2 } else { libc::SYS_preadv2 };
    libc::syscall(
        number,
        fd,
        parts.as_ptr(),
        parts.len(),
        offset_low,
        offset_high,
        flags as usize,
    ) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    const _: () = assert!(std::mem::size_of::<libc::statx>() == STATX_BYTES);

    #[test]
    fn statx_copy_file_range_and_vectored_io2_work_on_memfd() {
        let source = unsafe { libc::memfd_create(c"modern_io_src".as_ptr(), libc::MFD_CLOEXEC) };
        let destination = unsafe { libc::memfd_create(c"modern_io_dst".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(source >= 0 && destination >= 0);

        let first_payload = b"hello ";
        let second_payload = b"modern io!";
        let write_parts = [
            libc::iovec {
                iov_base: first_payload.as_ptr() as *mut libc::c_void,
                iov_len: first_payload.len(),
            },
            libc::iovec {
                iov_base: second_payload.as_ptr() as *mut libc::c_void,
                iov_len: second_payload.len(),
            },
        ];
        // offset == -1 must use and advance the current file offset.
        let written = unsafe { raw_vectored_io2(source, &write_parts, -1, 0, true) };
        assert_eq!(written, (first_payload.len() + second_payload.len()) as i64);

        let mut statx_bytes = [0u8; STATX_BYTES];
        let stat_status = unsafe {
            raw_statx(
                source,
                c"".as_ptr(),
                libc::AT_EMPTY_PATH,
                libc::STATX_SIZE,
                statx_bytes.as_mut_ptr(),
            )
        };
        assert_eq!(stat_status, 0);
        // `stx_size` sits at byte offset 40 in Linux `struct statx`.
        let size = u64::from_le_bytes(statx_bytes[40..48].try_into().unwrap());
        assert_eq!(size, 16);

        let mut read_back = [0u8; 6];
        let read_parts = [libc::iovec {
            iov_base: read_back.as_mut_ptr().cast(),
            iov_len: read_back.len(),
        }];
        let read_count = unsafe { raw_vectored_io2(source, &read_parts, 6, 0, false) };
        assert_eq!(read_count, 6);
        assert_eq!(&read_back, b"modern");

        let mut source_offset = 6i64;
        let mut destination_offset = 0i64;
        let copied =
            unsafe { raw_copy_file_range(source, &mut source_offset, destination, &mut destination_offset, 10, 0) };
        assert_eq!(copied, 10);
        assert_eq!(source_offset, 16);
        assert_eq!(destination_offset, 10);

        let mut copied_bytes = [0u8; 10];
        let verify_parts = [libc::iovec {
            iov_base: copied_bytes.as_mut_ptr().cast(),
            iov_len: copied_bytes.len(),
        }];
        let verified = unsafe { raw_vectored_io2(destination, &verify_parts, 0, 0, false) };
        assert_eq!(verified, 10);
        assert_eq!(&copied_bytes, b"modern io!");

        unsafe {
            libc::close(source);
            libc::close(destination);
        }
    }

    #[test]
    fn close_range_closes_descriptors_and_updates_cloexec() {
        let fd = unsafe { libc::memfd_create(c"close_range_test".as_ptr(), 0) };
        assert!(fd >= 0);

        let cloexec_status = unsafe { raw_close_range(fd as u32, fd as u32, CLOSE_RANGE_CLOEXEC) };
        if cloexec_status == 0 {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            assert!(flags >= 0 && (flags & libc::FD_CLOEXEC) != 0);
            let close_status = unsafe { raw_close_range(fd as u32, fd as u32, 0) };
            assert_eq!(close_status, 0);
            assert_eq!(unsafe { libc::fcntl(fd, libc::F_GETFD) }, -1);
            assert_eq!(last_errno(), libc::EBADF);
        } else {
            // Older host kernels without SYS_close_range return ENOSYS.
            assert_eq!(last_errno(), libc::ENOSYS);
            unsafe { libc::close(fd) };
        }
    }
}
