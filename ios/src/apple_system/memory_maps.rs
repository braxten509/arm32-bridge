//! Apple's `mmap`, `munmap` and `mprotect`, in an iPhone's 16 KiB pages also where the system's are smaller.
//!
//! Used by `super::io` (which registers them), `super::mach` and the 32-bit adapter. Uses
//! `super::near` for plain memory and the system's `mmap` for the rest.
//!
//! Games round addresses to `getpagesize()`, and read a file past its end up to the end of its
//! last page, where an iPhone has zeros.
//!
//! Main parts, in order: the three calls, and how a mapping is placed on an iPhone's page.

use super::near;

pub(super) const PAGE_BYTES: usize = 16384;
const APPLE_MAP_ANONYMOUS: i32 = 0x1000;
const PROTECTIONS: i32 = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;

/// The system's own page size.
pub(super) fn host_page_bytes() -> usize {
    static BYTES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as usize)
}

pub(crate) extern "C" fn ios_mmap(
    address: usize,
    length: usize,
    protection: i32,
    apple_flags: i32,
    descriptor: i32,
    offset: i64,
) -> usize {
    let mut flags = apple_flags & (libc::MAP_SHARED | libc::MAP_PRIVATE | libc::MAP_FIXED);
    let mut descriptor = descriptor;
    if apple_flags & APPLE_MAP_ANONYMOUS != 0 {
        flags |= libc::MAP_ANONYMOUS;
        descriptor = -1;
    }
    let protection = protection & PROTECTIONS;
    // Plain memory goes in the near stretch, with the game's malloc blocks.
    if flags & (libc::MAP_ANONYMOUS | libc::MAP_FIXED) == libc::MAP_ANONYMOUS && flags & libc::MAP_SHARED == 0 {
        if let Some(address) = near::map(length, protection, 0) {
            return address;
        }
    }
    let map = |place: usize, flags: i32| unsafe {
        libc::mmap(place as *mut _, length, protection, flags, descriptor, offset as _) as usize
    };
    if flags & libc::MAP_FIXED != 0 || host_page_bytes() >= PAGE_BYTES {
        return map(address, flags);
    }
    let Some(whole) = length.checked_next_multiple_of(PAGE_BYTES).filter(|&whole| whole != 0) else {
        return map(address, flags);
    };
    let Some(place) = empty_place(whole) else {
        return libc::MAP_FAILED as usize;
    };
    if map(place, flags | libc::MAP_FIXED) == libc::MAP_FAILED as usize {
        let error = unsafe { *super::host_errno() };
        unsafe { libc::munmap(place as *mut _, whole) };
        super::set_host_errno(error);
        return libc::MAP_FAILED as usize;
    }
    if descriptor >= 0 {
        fill_last_page(place, whole, protection, descriptor, offset);
    }
    place
}

/// An empty stretch of `whole` bytes that starts on an iPhone's page.
fn empty_place(whole: usize) -> Option<usize> {
    let room = whole.checked_add(PAGE_BYTES)?;
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE;
    let raw = unsafe { libc::mmap(std::ptr::null_mut(), room, libc::PROT_NONE, flags, -1, 0) };
    if raw == libc::MAP_FAILED {
        return None;
    }
    let raw = raw as usize;
    let place = raw.next_multiple_of(PAGE_BYTES);
    unsafe {
        if place > raw {
            libc::munmap(raw as *mut _, place - raw);
        }
        libc::munmap((place + whole) as *mut _, raw + room - place - whole);
    }
    Some(place)
}

/// Puts zeros from the end of the file's last system page to the end of its last iPhone page.
fn fill_last_page(place: usize, whole: usize, protection: i32, descriptor: i32, offset: i64) {
    let mut file: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut file) } != 0 || file.st_mode & libc::S_IFMT != libc::S_IFREG {
        return;
    }
    let mapped = (file.st_size as i64).saturating_sub(offset).max(0) as usize;
    let from = mapped.next_multiple_of(host_page_bytes()).min(whole);
    let to = mapped.next_multiple_of(PAGE_BYTES).min(whole);
    if from < to {
        let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED;
        unsafe { libc::mmap((place + from) as *mut _, to - from, protection, flags, -1, 0) };
    }
}

pub(crate) extern "C" fn ios_munmap(address: usize, length: usize) -> i32 {
    if near::unmap(address, length) {
        return 0;
    }
    unsafe { libc::munmap(address as *mut _, whole_pages(address, length)) }
}

pub(crate) extern "C" fn ios_mprotect(address: usize, length: usize, protection: i32) -> i32 {
    unsafe {
        libc::mprotect(
            address as *mut _,
            whole_pages(address, length),
            protection & PROTECTIONS,
        )
    }
}

/// `length` up to the end of its last iPhone page, for memory that starts on one (`ios_mmap`'s does).
pub(super) fn whole_pages(address: usize, length: usize) -> usize {
    if address.is_multiple_of(PAGE_BYTES) {
        length.checked_next_multiple_of(PAGE_BYTES).unwrap_or(length)
    } else {
        length
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    /// A file whose last bytes end a small page can still be read as text with a zero after it.
    #[own_test]
    fn mapped_files_end_in_zeros() {
        let path = std::env::temp_dir().join(format!("memory-maps-{}", std::process::id()));
        std::fs::write(&path, vec![7u8; 4096]).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let place = ios_mmap(0, 4096, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0);
        assert!(place != usize::MAX && place.is_multiple_of(PAGE_BYTES));
        let bytes = unsafe { std::slice::from_raw_parts(place as *const u8, PAGE_BYTES) };
        assert_eq!((bytes[4095], bytes[4096], bytes[PAGE_BYTES - 1]), (7, 0, 0));
        assert_eq!(ios_munmap(place, 4096), 0);
    }
}
