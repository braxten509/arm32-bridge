//! Bionic FORTIFY bounds-checked (`__*_chk`) libc handlers for Android API 23–28.
//!
//! Used by `super::handler` to dispatch fortified stdio, memory-search, polling, positioned I/O,
//! `getcwd`, and `readlink*` calls. Uses `super::event_waits`, `super::files_directories`,
//! `super::stdio_streams`, and `crate::engine::{log, runtime}`.
//!
//! Checks ARM32 `size_t`/`ssize_t` overflow unconditionally (even when `buffer_size == u32::MAX`,
//! bionic's `__BIONIC_FORTIFY_UNKNOWN_SIZE`), and verifies known buffer bounds before forwarding
//! to the underlying operation, faulting on violation.
//!
//! Main parts, in order: ABI constants, `handler` dispatch, and the bounds-check helpers.

use super::event_waits::ppoll_descriptors;
use super::files_directories::{getcwd_into, poll_descriptors};
use super::stdio_streams::{read_from_file, write_elements_to_file};
use super::storage_fallback::run_path_read;
use super::{back, checked, host_text};
use crate::engine::log;
use crate::engine::runtime::{mem, stop_with_fault, ArgSource, Handler, Ret, Uc};
use crate::handler;

const UNKNOWN_BUFFER_SIZE: u32 = u32::MAX;
const GUEST_SSIZE_MAX: u32 = i32::MAX as u32;
const POLLFD_BYTES: u32 = 8;
const KERNEL_SIGNAL_MASK_BYTES: u32 = 8;

/// Dispatches fortified `__*_chk` variants of stdio, memory, poll, and file I/O functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__fread_chk" => handler!(|uc, args| {
            let (buffer, size, count, file, buffer_size) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let Some(requested) = verify_product_size(uc, "fread", size, count, buffer_size) else {
                return Ret::U32(0);
            };
            let _ = requested;
            Ret::U32(read_from_file(buffer, size, count, file))
        }),
        "__fwrite_chk" => handler!(|uc, args| {
            let (buffer, size, count, file, buffer_size) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let Some(requested) = verify_product_size(uc, "fwrite", size, count, buffer_size) else {
                return Ret::U32(0);
            };
            let _ = requested;
            Ret::U32(write_elements_to_file(buffer, size, count, file))
        }),
        "__getcwd_chk" => handler!(|uc, args| {
            let (buffer, size, buffer_size) = (args.u32(), args.u32(), args.u32());
            if buffer != 0 && !verify_buffer_size(uc, "getcwd", size, buffer_size) {
                return Ret::U32(0);
            }
            getcwd_into(uc, buffer, size)
        }),
        "__memchr_chk" => handler!(|uc, args| {
            let (start, value, length, buffer_size) = (args.u32(), args.i32(), args.u32(), args.u32());
            if !verify_buffer_size(uc, "memchr", length, buffer_size) {
                return Ret::U32(0);
            }
            let found = unsafe { libc::memchr(mem().host(start).cast(), value, length as usize) };
            back(found as *const libc::c_char)
        }),
        "__memrchr_chk" => handler!(|uc, args| {
            let (start, value, length, buffer_size) = (args.u32(), args.u32(), args.u32(), args.u32());
            if !verify_buffer_size(uc, "memrchr", length, buffer_size) {
                return Ret::U32(0);
            }
            let memory = mem();
            let bytes = memory.bytes(start, length as usize);
            Ret::U32(
                bytes
                    .iter()
                    .rposition(|byte| *byte == value as u8)
                    .map(|index| start + index as u32)
                    .unwrap_or(0),
            )
        }),
        "__poll_chk" => handler!(|uc, args| {
            let (fds, count, timeout, buffer_size) = (args.u32(), args.u32(), args.i32(), args.u32());
            if verify_product_size(uc, "poll", count, POLLFD_BYTES, buffer_size).is_none() {
                return Ret::U32(u32::MAX);
            }
            poll_descriptors(uc, fds, count, timeout)
        }),
        "__ppoll_chk" => handler!(|uc, args| {
            let (fds, count, timeout, mask, buffer_size) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if verify_product_size(uc, "ppoll", count, POLLFD_BYTES, buffer_size).is_none() {
                return Ret::U32(u32::MAX);
            }
            ppoll_descriptors(uc, fds, count, timeout, mask, false, None)
        }),
        "__ppoll64_chk" => handler!(|uc, args| {
            let (fds, count, timeout, mask, buffer_size) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if verify_product_size(uc, "ppoll64", count, POLLFD_BYTES, buffer_size).is_none() {
                return Ret::U32(u32::MAX);
            }
            ppoll_descriptors(uc, fds, count, timeout, mask, false, Some(KERNEL_SIGNAL_MASK_BYTES))
        }),
        "__pread_chk" => handler!(|uc, args| {
            let (fd, buffer, length, offset, buffer_size) =
                (args.i32(), args.u32(), args.u32(), args.i32(), args.u32());
            if !verify_signed_io_size(uc, "pread", length, buffer_size) {
                return Ret::U32(u32::MAX);
            }
            let host = mem().host(buffer);
            crate::engine::write_watch::prepare_kernel_write(host as usize, length as usize);
            checked(
                uc,
                unsafe { libc::pread(fd, host.cast(), length as usize, offset as libc::off_t) } as i64,
            )
        }),
        "__pread64_chk" => handler!(|uc, args| {
            let (fd, buffer, length, offset, buffer_size) =
                (args.i32(), args.u32(), args.u32(), args.i64(), args.u32());
            if !verify_signed_io_size(uc, "pread64", length, buffer_size) {
                return Ret::U32(u32::MAX);
            }
            let host = mem().host(buffer);
            crate::engine::write_watch::prepare_kernel_write(host as usize, length as usize);
            checked(
                uc,
                unsafe { libc::pread(fd, host.cast(), length as usize, offset as libc::off_t) } as i64,
            )
        }),
        "__pwrite_chk" => handler!(|uc, args| {
            let (fd, buffer, length, offset, buffer_size) =
                (args.i32(), args.u32(), args.u32(), args.i32(), args.u32());
            if !verify_signed_io_size(uc, "pwrite", length, buffer_size) {
                return Ret::U32(u32::MAX);
            }
            checked(
                uc,
                unsafe { libc::pwrite(fd, mem().host(buffer).cast(), length as usize, offset as libc::off_t) } as i64,
            )
        }),
        "__pwrite64_chk" => handler!(|uc, args| {
            let (fd, buffer, length, offset, buffer_size) =
                (args.i32(), args.u32(), args.u32(), args.i64(), args.u32());
            if !verify_signed_io_size(uc, "pwrite64", length, buffer_size) {
                return Ret::U32(u32::MAX);
            }
            checked(
                uc,
                unsafe { libc::pwrite(fd, mem().host(buffer).cast(), length as usize, offset as libc::off_t) } as i64,
            )
        }),
        "__readlink_chk" => handler!(|uc, args| {
            let (path, buffer, size, buffer_size) = (args.u32(), args.u32(), args.u32(), args.u32());
            if !verify_signed_io_size(uc, "readlink", size, buffer_size) {
                return Ret::U32(u32::MAX);
            }
            let output = host_text(buffer);
            crate::engine::write_watch::prepare_kernel_write(output as usize, size as usize);
            run_path_read(uc, libc::AT_FDCWD, path, |folder_fd, target| unsafe {
                libc::readlinkat(folder_fd, target, output, size as usize)
            } as i64)
        }),
        "__readlinkat_chk" => handler!(|uc, args| {
            let (directory_fd, path, buffer, size, buffer_size) =
                (args.i32(), args.u32(), args.u32(), args.u32(), args.u32());
            if !verify_signed_io_size(uc, "readlinkat", size, buffer_size) {
                return Ret::U32(u32::MAX);
            }
            let output = host_text(buffer);
            crate::engine::write_watch::prepare_kernel_write(output as usize, size as usize);
            run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                libc::readlinkat(folder_fd, target, output, size as usize)
            } as i64)
        }),
        _ => None,
    }
}

fn verify_buffer_size(uc: &mut Uc, operation: &str, requested: u32, buffer_size: u32) -> bool {
    if buffer_size != UNKNOWN_BUFFER_SIZE && requested > buffer_size {
        fault_fortify(
            uc,
            format!("FORTIFY: {operation}: buffer overflow ({requested} > {buffer_size})"),
        );
        return false;
    }
    true
}

fn verify_signed_io_size(uc: &mut Uc, operation: &str, requested: u32, buffer_size: u32) -> bool {
    if requested > GUEST_SSIZE_MAX {
        fault_fortify(
            uc,
            format!("FORTIFY: {operation}: length exceeds SSIZE_MAX ({requested})"),
        );
        return false;
    }
    verify_buffer_size(uc, operation, requested, buffer_size)
}

fn verify_product_size(uc: &mut Uc, operation: &str, left: u32, right: u32, buffer_size: u32) -> Option<u32> {
    let Some(total) = left.checked_mul(right) else {
        fault_fortify(
            uc,
            format!("FORTIFY: {operation}: byte count overflow ({left} * {right})"),
        );
        return None;
    };
    verify_buffer_size(uc, operation, total, buffer_size).then_some(total)
}

fn fault_fortify(uc: &mut Uc, message: String) {
    log::line(&format!("[bridge] {message}"));
    stop_with_fault(uc, message);
}
