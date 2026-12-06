//! Emulation of Android `/dev/ashmem` on top of Linux `memfd_create` for 32-bit guests.
//!
//! Used by `super::files_directories`, `super::filesystem_extra`, `super::linking_memory_map`,
//! and `crate::android::system_calls::sockets`. Uses `super::{failed, last_errno, set_errno}`,
//! `crate::engine::memory::{layout, readable_region_end, PAGE}`, and `crate::engine::runtime`.
//!
//! Modern Android (API 29+) restricts direct access to `/dev/ashmem` via SELinux. Intercepting
//! `open("/dev/ashmem")` with `memfd_create` and handling the ARM32 `ASHMEM_*` ioctls keeps
//! emulators and games that mirror shared memory via ashmem working seamlessly on Android 16.
//!
//! Main parts, in order: ARM32 ioctl constants, tracked region table, descriptor lifecycle hooks,
//! `open_ashmem`, `prepare_mapping`/`mark_mapped`, `ashmem_ioctl`, and unit tests.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::{failed, last_errno, set_errno};
use crate::engine::memory::{layout, readable_region_end, PAGE};
use crate::engine::runtime::{mem, Ret, Uc};

const ASHMEM_NAME_LENGTH: usize = 256;
const ASHMEM_NOT_PURGED: u32 = 0;
const ASHMEM_IS_UNPINNED: u32 = 0;
const ASHMEM_IS_PINNED: u32 = 1;
const DEFAULT_PROTECTION_MASK: u32 = (libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC) as u32;

/// ARM32 ioctl request codes from `<linux/ashmem.h>`.
const ASHMEM_SET_NAME: u32 = 0x4100_7701;
const ASHMEM_GET_NAME: u32 = 0x8100_7702;
const ASHMEM_SET_SIZE: u32 = 0x4004_7703;
const ASHMEM_GET_SIZE: u32 = 0x0000_7704;
const ASHMEM_SET_PROT_MASK: u32 = 0x4004_7705;
const ASHMEM_GET_PROT_MASK: u32 = 0x0000_7706;
const ASHMEM_PIN: u32 = 0x4008_7707;
const ASHMEM_UNPIN: u32 = 0x4008_7708;
const ASHMEM_GET_PIN_STATUS: u32 = 0x0000_7709;
const ASHMEM_PURGE_ALL_CACHES: u32 = 0x0000_770A;
const ASHMEM_GET_FILE_ID: u32 = 0x8004_770B;

#[derive(Clone, Debug)]
struct AshmemRegion {
    name: String,
    size: u32,
    mapped: bool,
    pinned: bool,
    protection_mask: u32,
    open_descriptors: HashSet<i32>,
}

fn regions() -> &'static Mutex<HashMap<(u64, u64), AshmemRegion>> {
    static REGIONS: OnceLock<Mutex<HashMap<(u64, u64), AshmemRegion>>> = OnceLock::new();
    REGIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn descriptor_identity(descriptor: i32) -> Option<(u64, u64)> {
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut info) } != 0 {
        return None;
    }
    Some((info.st_dev as u64, info.st_ino as u64))
}

/// Opens an emulated `/dev/ashmem` file descriptor backed by `memfd_create`.
pub(super) fn open_ashmem_descriptor(flags: i32) -> Result<i32, i32> {
    let memfd_flags = if (flags & libc::O_CLOEXEC) != 0 {
        libc::MFD_CLOEXEC
    } else {
        0
    };
    let descriptor = unsafe { libc::memfd_create(c"ashmem".as_ptr(), memfd_flags) };
    if descriptor < 0 {
        return Err(last_errno());
    }
    if let Some(identity) = descriptor_identity(descriptor) {
        let mut open_descriptors = HashSet::new();
        open_descriptors.insert(descriptor);
        let mut table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
        table.insert(
            identity,
            AshmemRegion {
                name: "dev/ashmem".to_string(),
                size: 0,
                mapped: false,
                pinned: true,
                protection_mask: DEFAULT_PROTECTION_MASK,
                open_descriptors,
            },
        );
    }
    Ok(descriptor)
}

/// Intercepts guest `open("/dev/ashmem")` calls before hitting host SELinux restrictions.
pub(super) fn open_ashmem(path: u32, flags: i32) -> Option<Result<i32, i32>> {
    if mem().try_null_terminated_bytes(path, ASHMEM_NAME_LENGTH).as_deref() != Some(b"/dev/ashmem") {
        return None;
    }
    Some(open_ashmem_descriptor(flags))
}

/// Tracks a duplicated descriptor that refers to an emulated ashmem region.
pub(super) fn note_duplicate(old_descriptor: i32, new_descriptor: i32) {
    if new_descriptor < 0 {
        return;
    }
    let Some(identity) = descriptor_identity(old_descriptor) else {
        return;
    };
    let mut table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(region) = table.get_mut(&identity) {
        region.open_descriptors.insert(new_descriptor);
    }
}

/// Drops a closed descriptor from ashmem tracking and removes the entry once no tracked fds remain.
pub(super) fn note_close(descriptor: i32) {
    if descriptor < 0 {
        return;
    }
    let Some(identity) = descriptor_identity(descriptor) else {
        return;
    };
    let mut table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
    let should_remove = match table.get_mut(&identity) {
        Some(region) => {
            region.open_descriptors.remove(&descriptor);
            region.open_descriptors.is_empty()
        }
        None => false,
    };
    if should_remove {
        table.remove(&identity);
    }
}

/// Drops all tracked ashmem descriptors within `[first, last]` after a successful `close_range`.
pub(super) fn note_close_range(first: u32, last: u32) {
    let mut table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
    table.retain(|_, region| {
        region
            .open_descriptors
            .retain(|&descriptor| descriptor < 0 || (descriptor as u32) < first || (descriptor as u32) > last);
        !region.open_descriptors.is_empty()
    });
}

/// Applies a bulk `close_range` sweep only to tracked guest ashmem descriptors so host/Android FDs stay intact.
pub(super) fn apply_bulk_close_range(first: u32, last: u32, set_cloexec_only: bool) {
    let matching: Vec<i32> = {
        let table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
        table
            .values()
            .flat_map(|region| region.open_descriptors.iter().copied())
            .filter(|&descriptor| descriptor >= 0 && (first..=last).contains(&(descriptor as u32)))
            .collect()
    };
    for descriptor in matching {
        if set_cloexec_only {
            let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFD) };
            if flags >= 0 {
                unsafe { libc::fcntl(descriptor, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
            }
        } else {
            unsafe { libc::close(descriptor) };
        }
    }
    if !set_cloexec_only {
        note_close_range(first, last);
    }
}

/// Validates an ashmem mapping before `mmap` and returns `(max_protection, Some(identity))` if ashmem.
pub(super) fn prepare_mapping(
    descriptor: i32,
    protection: u32,
    offset: u64,
    length: u32,
) -> Result<(u32, Option<(u64, u64)>), i32> {
    let Some(identity) = descriptor_identity(descriptor) else {
        return Ok((DEFAULT_PROTECTION_MASK, None));
    };
    let table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(region) = table.get(&identity) else {
        return Ok((DEFAULT_PROTECTION_MASK, None));
    };
    if region.size == 0 {
        return Err(libc::EINVAL);
    }
    let max_bytes = u64::from(region.size.saturating_add(PAGE - 1) & !(PAGE - 1));
    if offset.saturating_add(u64::from(length)) > max_bytes {
        return Err(libc::EINVAL);
    }
    if (protection & !region.protection_mask) != 0 {
        return Err(libc::EACCES);
    }
    Ok((region.protection_mask, Some(identity)))
}

/// Locks an ashmem region's size and name once its first mapping succeeds.
pub(super) fn mark_mapped(identity: (u64, u64)) {
    let mut table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(region) = table.get_mut(&identity) {
        region.mapped = true;
    }
}

/// Reads up to `ASHMEM_NAME_LENGTH - 1` bytes of a guest string without reading past mapped memory.
fn read_bounded_name(address: u32) -> Result<String, i32> {
    if address == 0 {
        return Err(libc::EFAULT);
    }
    let Some(end) = readable_region_end(address) else {
        return Err(libc::EFAULT);
    };
    let limit = (end - address).min(ASHMEM_NAME_LENGTH as u32) as usize;
    let memory = mem();
    let slice = memory.bytes(address, limit);
    let length = slice
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(limit.min(ASHMEM_NAME_LENGTH - 1));
    Ok(String::from_utf8_lossy(&slice[..length]).into_owned())
}

/// Handles ARM32 `ASHMEM_*` ioctl commands on emulated `/dev/ashmem` descriptors.
pub(in crate::android::system_calls) fn ashmem_ioctl(
    uc: &Uc,
    descriptor: i32,
    request: u32,
    argument: u32,
) -> Option<Ret> {
    let is_ashmem_request = matches!(
        request,
        ASHMEM_SET_NAME
            | ASHMEM_GET_NAME
            | ASHMEM_SET_SIZE
            | ASHMEM_GET_SIZE
            | ASHMEM_SET_PROT_MASK
            | ASHMEM_GET_PROT_MASK
            | ASHMEM_PIN
            | ASHMEM_UNPIN
            | ASHMEM_GET_PIN_STATUS
            | ASHMEM_PURGE_ALL_CACHES
            | ASHMEM_GET_FILE_ID
    );
    if !is_ashmem_request {
        return None;
    }
    let Some(identity) = descriptor_identity(descriptor) else {
        return Some(failed(uc, libc::EBADF));
    };
    let mut table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
    let region = table.get_mut(&identity)?;

    let outcome = match request {
        ASHMEM_SET_NAME => {
            if region.mapped {
                return Some(failed(uc, libc::EINVAL));
            }
            match read_bounded_name(argument) {
                Ok(name) => {
                    region.name = name;
                    Ret::U32(0)
                }
                Err(error) => failed(uc, error),
            }
        }
        ASHMEM_GET_NAME => {
            let bytes = region.name.as_bytes();
            let length = bytes.len().min(ASHMEM_NAME_LENGTH - 1);
            if argument == 0 || !layout().mapped_writable(argument, u64::from(argument) + length as u64 + 1) {
                return Some(failed(uc, libc::EFAULT));
            }
            mem().write_bytes(argument, &bytes[..length]);
            mem().write_u8(argument + length as u32, 0);
            Ret::U32(0)
        }
        ASHMEM_SET_SIZE => {
            if region.mapped {
                return Some(failed(uc, libc::EINVAL));
            }
            if unsafe { libc::ftruncate(descriptor, argument as libc::off_t) } != 0 {
                set_errno(uc, last_errno());
                return Some(Ret::U32(u32::MAX));
            }
            region.size = argument;
            Ret::U32(0)
        }
        ASHMEM_GET_SIZE => Ret::U32(region.size),
        ASHMEM_SET_PROT_MASK => {
            if (argument & !region.protection_mask) != 0 {
                return Some(failed(uc, libc::EINVAL));
            }
            region.protection_mask = argument;
            Ret::U32(0)
        }
        ASHMEM_GET_PROT_MASK => Ret::U32(region.protection_mask),
        ASHMEM_PIN | ASHMEM_UNPIN => {
            if argument == 0 || !layout().mapped(argument, u64::from(argument) + 8) {
                return Some(failed(uc, libc::EFAULT));
            }
            let pin_offset = mem().read_u32(argument);
            let pin_length = mem().read_u32(argument + 4);
            let effective_len = if pin_length == 0 {
                region.size.saturating_sub(pin_offset)
            } else {
                pin_length
            };
            let aligned_size = region.size.saturating_add(PAGE - 1) & !(PAGE - 1);
            if !pin_offset.is_multiple_of(PAGE)
                || !pin_length.is_multiple_of(PAGE)
                || u64::from(pin_offset) + u64::from(effective_len) > u64::from(aligned_size)
            {
                return Some(failed(uc, libc::EINVAL));
            }
            region.pinned = request == ASHMEM_PIN;
            Ret::U32(ASHMEM_NOT_PURGED)
        }
        ASHMEM_GET_PIN_STATUS => Ret::U32(if region.pinned {
            ASHMEM_IS_PINNED
        } else {
            ASHMEM_IS_UNPINNED
        }),
        ASHMEM_PURGE_ALL_CACHES => Ret::U32(0),
        ASHMEM_GET_FILE_ID => {
            if argument == 0 || !layout().mapped_writable(argument, u64::from(argument) + 4) {
                return Some(failed(uc, libc::EFAULT));
            }
            mem().write_u32(argument, identity.1 as u32);
            Ret::U32(0)
        }
        _ => return None,
    };
    Some(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_ashmem_descriptor_enforces_size_protection_and_close_cleanup() {
        let descriptor = open_ashmem_descriptor(libc::O_RDWR | libc::O_CLOEXEC).expect("open emulated ashmem");
        let identity = descriptor_identity(descriptor).expect("fstat ashmem");
        assert_eq!(
            prepare_mapping(descriptor, libc::PROT_READ as u32, 0, 4096),
            Err(libc::EINVAL)
        );
        assert_eq!(unsafe { libc::ftruncate(descriptor, 8192) }, 0);
        {
            let mut table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
            let region = table.get_mut(&identity).expect("tracked ashmem entry");
            region.size = 8192;
            region.protection_mask = libc::PROT_READ as u32;
        }
        assert_eq!(
            prepare_mapping(descriptor, libc::PROT_READ as u32, 0, 8192),
            Ok((libc::PROT_READ as u32, Some(identity)))
        );
        assert_eq!(
            prepare_mapping(descriptor, (libc::PROT_READ | libc::PROT_WRITE) as u32, 0, 4096),
            Err(libc::EACCES)
        );
        mark_mapped(identity);
        note_close(descriptor);
        unsafe { libc::close(descriptor) };
        let table = regions().lock().unwrap_or_else(|poison| poison.into_inner());
        assert!(!table.contains_key(&identity));
    }
}
