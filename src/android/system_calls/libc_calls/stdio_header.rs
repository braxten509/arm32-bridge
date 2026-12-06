//! 32-bit bionic `struct __sFILE` header mirroring (`_flags` and `_file`) for guest `FILE*` handles.
//!
//! Used by `super::stdio_streams`, `super::stdio_extra`, and `super::stdio_extensions` so games built
//! with pre-API-24 inline `fileno()`, `feof()`, `ferror()`, and `clearerr()` macros see accurate stream
//! state in guest memory.
//!
//! Uses `super::super::{HostFile, BIONIC_FILE_*}`, `super::stdio_streams::host_file`,
//! `super::stdio_extensions::{clear_forced_error, has_forced_error}`, `super::{last_errno, set_host_errno}`,
//! and `crate::engine::runtime::{mem, shared}`.
//!
//! Main parts, in order: host FFI stream-lock declarations, descriptor initialization, inline `clearerr`
//! reconciliation, single/bulk flag mirroring, and standard-descriptor I/O and flag helpers.

use std::ffi::c_int;

use super::super::{
    HostFile, BIONIC_FILE_DESCRIPTOR_OFFSET, BIONIC_FILE_EOF, BIONIC_FILE_ERROR, BIONIC_FILE_FLAGS_OFFSET,
};
use super::stdio_extensions::{clear_forced_error, has_forced_error};
use super::stdio_streams::host_file;
use super::{last_errno, set_host_errno};
use crate::engine::runtime::{mem, shared};

extern "C" {
    fn ftrylockfile(stream: *mut libc::FILE) -> c_int;
    fn funlockfile(stream: *mut libc::FILE);
}

/// Writes `FILE._file` at offset 14 for pre-API-24 inline `fileno()` macros without changing host `errno`.
pub(super) fn write_guest_file_descriptor(guest_file: u32, stream: *mut libc::FILE) {
    let saved_errno = last_errno();
    let descriptor = unsafe { libc::fileno(stream) };
    set_host_errno(saved_errno);
    let stored = i16::try_from(descriptor).unwrap_or(-1);
    mem().write_u16(guest_file + BIONIC_FILE_DESCRIPTOR_OFFSET, stored as u16);
}

/// Clears host indicators if guest code cleared both `_flags` bits directly via inline `clearerr()`.
pub(super) fn reconcile_guest_clearerr(guest_file: u32) {
    match host_file(guest_file) {
        Some(HostFile::Stream(stream)) => {
            reconcile_stream_clearerr(guest_file, stream as *mut libc::FILE);
        }
        Some(HostFile::Descriptor(_)) => {
            if mem().read_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET) & (BIONIC_FILE_EOF | BIONIC_FILE_ERROR) == 0 {
                clear_forced_error(guest_file);
            }
        }
        None => {}
    }
}

/// Mirrors EOF and error indicators into `FILE._flags` for one guest stream or standard descriptor.
pub(super) fn sync_file_flags(guest_file: u32) {
    let flags = match host_file(guest_file) {
        Some(HostFile::Stream(stream)) => stream_flags(guest_file, stream as *mut libc::FILE),
        Some(HostFile::Descriptor(_)) => {
            let current = mem().read_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET);
            let forced = if has_forced_error(guest_file) {
                BIONIC_FILE_ERROR
            } else {
                0
            };
            (current & (BIONIC_FILE_EOF | BIONIC_FILE_ERROR)) | forced
        }
        None => return,
    };
    mem().write_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET, flags);
}

/// Mirrors flags for every open stream after `fflush(NULL)` or `_flushlbf()` without risking lock inversion.
pub(super) fn sync_all_open_file_flags() {
    let open_files: Vec<(u32, HostFile)> = shared().state.files.iter().map(|(&file, &host)| (file, host)).collect();
    for (guest_file, host) in open_files {
        match host {
            HostFile::Stream(stream) => {
                let host_stream = stream as *mut libc::FILE;
                // Skip streams currently locked by another guest thread's flockfile() to avoid GIL deadlock.
                if unsafe { ftrylockfile(host_stream) } == 0 {
                    reconcile_stream_clearerr(guest_file, host_stream);
                    let flags = stream_flags(guest_file, host_stream);
                    unsafe { funlockfile(host_stream) };
                    mem().write_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET, flags);
                }
            }
            HostFile::Descriptor(_) => {
                reconcile_guest_clearerr(guest_file);
                sync_file_flags(guest_file);
            }
        }
    }
}

/// Reads one byte from a standard descriptor and records EOF or error in guest `FILE._flags`.
pub(super) fn read_descriptor_byte(guest_file: u32, descriptor: i32) -> i32 {
    let mut byte = 0u8;
    let got = unsafe { libc::read(descriptor, (&mut byte as *mut u8).cast(), 1) };
    if got == 1 {
        byte as i32
    } else {
        mark_descriptor_flag(guest_file, if got == 0 { BIONIC_FILE_EOF } else { BIONIC_FILE_ERROR });
        -1
    }
}

/// Sets an EOF or error flag bit in guest memory for a standard descriptor (`stdin`, `stdout`, `stderr`).
pub(super) fn mark_descriptor_flag(guest_file: u32, flag: u16) {
    let current = mem().read_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET);
    mem().write_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET, current | flag);
}

/// Clears EOF and error flags in guest memory for a standard descriptor (`stdin`, `stdout`, `stderr`).
pub(super) fn clear_descriptor_flags(guest_file: u32) {
    let current = mem().read_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET);
    mem().write_u16(
        guest_file + BIONIC_FILE_FLAGS_OFFSET,
        current & !(BIONIC_FILE_EOF | BIONIC_FILE_ERROR),
    );
}

/// Returns whether a standard descriptor (`stdin`, `stdout`, `stderr`) currently has `flag` set.
pub(super) fn descriptor_has_flag(guest_file: u32, flag: u16) -> bool {
    mem().read_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET) & flag != 0
}

fn reconcile_stream_clearerr(guest_file: u32, host_stream: *mut libc::FILE) {
    let guest_flags = mem().read_u16(guest_file + BIONIC_FILE_FLAGS_OFFSET);
    if guest_flags & (BIONIC_FILE_EOF | BIONIC_FILE_ERROR) != 0 {
        return;
    }
    let host_has_flags = has_forced_error(guest_file)
        || unsafe { libc::feof(host_stream) } != 0
        || unsafe { libc::ferror(host_stream) } != 0;
    if host_has_flags {
        clear_forced_error(guest_file);
        unsafe { libc::clearerr(host_stream) };
    }
}

fn stream_flags(guest_file: u32, stream: *mut libc::FILE) -> u16 {
    let mut bits = 0u16;
    if unsafe { libc::feof(stream) } != 0 {
        bits |= BIONIC_FILE_EOF;
    }
    if has_forced_error(guest_file) || unsafe { libc::ferror(stream) } != 0 {
        bits |= BIONIC_FILE_ERROR;
    }
    bits
}
