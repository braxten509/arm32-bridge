//! Apple Mach-O architecture and universal-binary inspection helpers (`<mach-o/utils.h>`).
//!
//! Implements `macho_for_each_slice`, `macho_for_each_slice_in_fd`, `macho_best_slice`,
//! `macho_best_slice_in_fd`, `macho_arch_name_for_cpu_type`, `macho_arch_name_for_mach_header`,
//! `macho_cpu_type_for_arch_name`, and `macho_dylib_install_name`.
//!
//! Used by `super::register`. Uses `super::blocks::BlockHeader`,
//! `crate::apple::services::paths::host_path_c`, `crate::apple_system::io::apple_errno`,
//! and `crate::loader::{symbols, varargs}`.
//!
//! Main parts, in order: Mach-O magic/architecture constants, `register`, file/slice parsing,
//! architecture name/type lookups, and install-name extraction.

use std::ffi::c_char;
use std::sync::OnceLock;

use super::blocks::BlockHeader;
use crate::apple::services::paths::host_path_c;
use crate::apple_system::io::apple_errno;
use crate::loader::symbols::{leak_cstr, Registry};
use crate::loader::varargs;

const MH_MAGIC: u32 = 0xFEED_FACE;
const MH_CIGAM: u32 = 0xCEFA_EDFE;
const MH_MAGIC_64: u32 = 0xFEED_FACF;
const MH_CIGAM_64: u32 = 0xCFFA_EDFE;
const FAT_MAGIC: u32 = 0xCAFE_BABE;
const FAT_CIGAM: u32 = 0xBEBA_FECA;
const FAT_MAGIC_64: u32 = 0xCAFE_BABF;
const FAT_CIGAM_64: u32 = 0xBFBA_FECA;

const LC_ID_DYLIB: u32 = 0x0D;

const CPU_ARM: i32 = 12;
const CPU_ARM64: i32 = 0x0100_000C;
const CPU_ARM64_32: i32 = 0x0200_000C;
const CPU_X86: i32 = 7;
const CPU_X86_64: i32 = 0x0100_0007;
const SUBTYPE_MASK: i32 = 0x00FF_FFFF;

const APPLE_EINVAL: i32 = 22;
const APPLE_EFTYPE: i32 = 79;
const APPLE_EBADARCH: i32 = 86;
const APPLE_EBADMACHO: i32 = 88;

/// Known Darwin architecture names and `(cpu_type, cpu_subtype)` pairs.
const ARCHITECTURES: &[(&str, i32, i32)] = &[
    ("arm64", CPU_ARM64, 0),
    ("arm64v8", CPU_ARM64, 1),
    ("arm64e", CPU_ARM64, 2),
    ("arm64_32", CPU_ARM64_32, 1),
    ("arm", CPU_ARM, 0),
    ("armv6", CPU_ARM, 6),
    ("armv7", CPU_ARM, 9),
    ("armv7f", CPU_ARM, 10),
    ("armv7s", CPU_ARM, 11),
    ("armv7k", CPU_ARM, 12),
    ("armv7m", CPU_ARM, 15),
    ("armv7em", CPU_ARM, 16),
    ("i386", CPU_X86, 3),
    ("x86_64", CPU_X86_64, 3),
    ("x86_64h", CPU_X86_64, 8),
];

#[repr(C)]
struct MachHeader {
    magic: u32,
    cpu_type: i32,
    cpu_subtype: i32,
    file_type: u32,
    command_count: u32,
    commands_size: u32,
    flags: u32,
}

#[derive(Clone, Copy)]
struct SliceRange {
    offset: u64,
    size: usize,
    cpu_type: i32,
    cpu_subtype: i32,
}

/// Registers the `<mach-o/utils.h>` functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("macho_for_each_slice", for_each_slice as usize);
    registry.function("macho_for_each_slice_in_fd", for_each_slice_in_fd as usize);
    registry.function("macho_best_slice", best_slice as usize);
    registry.function("macho_best_slice_in_fd", best_slice_in_fd as usize);
    registry.function("macho_arch_name_for_cpu_type", arch_name_for_cpu_type as usize);
    registry.function("macho_arch_name_for_mach_header", arch_name_for_mach_header as usize);
    registry.function("macho_cpu_type_for_arch_name", cpu_type_for_arch_name as usize);
    registry.function("macho_dylib_install_name", dylib_install_name as usize);
}

fn read_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_be(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset + 8)?;
    Some(u64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn is_mach_magic(magic: u32) -> bool {
    matches!(magic, MH_MAGIC | MH_CIGAM | MH_MAGIC_64 | MH_CIGAM_64)
}

fn header_cpu(bytes: &[u8]) -> Option<(i32, i32)> {
    let magic = read_u32_le(bytes, 0)?;
    match magic {
        MH_MAGIC | MH_MAGIC_64 => Some((read_u32_le(bytes, 4)? as i32, read_u32_le(bytes, 8)? as i32)),
        MH_CIGAM | MH_CIGAM_64 => Some((read_u32_be(bytes, 4)? as i32, read_u32_be(bytes, 8)? as i32)),
        _ => None,
    }
}

fn parse_slices(bytes: &[u8]) -> Result<Vec<SliceRange>, i32> {
    if bytes.len() < 28 {
        return Err(APPLE_EFTYPE);
    }
    let magic_be = read_u32_be(bytes, 0).ok_or(APPLE_EFTYPE)?;
    if magic_be == FAT_MAGIC || magic_be == FAT_MAGIC_64 {
        let count = read_u32_be(bytes, 4).ok_or(APPLE_EBADMACHO)? as usize;
        let entry_size = if magic_be == FAT_MAGIC { 20 } else { 32 };
        let table_end = 8usize
            .checked_add(count.checked_mul(entry_size).ok_or(APPLE_EBADMACHO)?)
            .ok_or(APPLE_EBADMACHO)?;
        if table_end > bytes.len() {
            return Err(APPLE_EBADMACHO);
        }
        let mut slices = Vec::with_capacity(count);
        for index in 0..count {
            let base = 8 + index * entry_size;
            let cpu_type = read_u32_be(bytes, base).ok_or(APPLE_EBADMACHO)? as i32;
            let cpu_subtype = read_u32_be(bytes, base + 4).ok_or(APPLE_EBADMACHO)? as i32;
            let (offset, size) = if magic_be == FAT_MAGIC {
                (
                    u64::from(read_u32_be(bytes, base + 8).ok_or(APPLE_EBADMACHO)?),
                    read_u32_be(bytes, base + 12).ok_or(APPLE_EBADMACHO)? as usize,
                )
            } else {
                (
                    read_u64_be(bytes, base + 8).ok_or(APPLE_EBADMACHO)?,
                    usize::try_from(read_u64_be(bytes, base + 16).ok_or(APPLE_EBADMACHO)?)
                        .map_err(|_| APPLE_EBADMACHO)?,
                )
            };
            let start = usize::try_from(offset).map_err(|_| APPLE_EBADMACHO)?;
            let end = start.checked_add(size).ok_or(APPLE_EBADMACHO)?;
            if size < 28 || end > bytes.len() {
                return Err(APPLE_EBADMACHO);
            }
            let slice_magic = read_u32_le(bytes, start).ok_or(APPLE_EBADMACHO)?;
            if !is_mach_magic(slice_magic) {
                return Err(APPLE_EBADMACHO);
            }
            slices.push(SliceRange {
                offset,
                size,
                cpu_type,
                cpu_subtype,
            });
        }
        return Ok(slices);
    }

    let magic_le = read_u32_le(bytes, 0).ok_or(APPLE_EFTYPE)?;
    if magic_le == FAT_CIGAM || magic_le == FAT_CIGAM_64 {
        return Err(APPLE_EBADMACHO);
    }
    let Some((cpu_type, cpu_subtype)) = header_cpu(bytes) else {
        return Err(APPLE_EFTYPE);
    };
    Ok(vec![SliceRange {
        offset: 0,
        size: bytes.len(),
        cpu_type,
        cpu_subtype,
    }])
}

fn read_fd_all(descriptor: i32) -> Result<Vec<u8>, i32> {
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut status) } != 0 {
        let host = unsafe { *crate::apple_system::host_errno() };
        return Err(apple_errno(host));
    }
    let length = usize::try_from(status.st_size).map_err(|_| APPLE_EINVAL)?;
    let mut buffer = vec![0u8; length];
    let mut done = 0usize;
    while done < length {
        let read_count = unsafe {
            libc::pread(
                descriptor,
                buffer[done..].as_mut_ptr().cast(),
                length - done,
                done as libc::off_t,
            )
        };
        if read_count < 0 {
            let host = unsafe { *crate::apple_system::host_errno() };
            if host == libc::EINTR {
                continue;
            }
            return Err(apple_errno(host));
        }
        if read_count == 0 {
            buffer.truncate(done);
            break;
        }
        done += read_count as usize;
    }
    Ok(buffer)
}

fn open_and_read(path: *const c_char) -> Result<Vec<u8>, i32> {
    if path.is_null() {
        return Err(APPLE_EINVAL);
    }
    let host_path = unsafe { host_path_c(path) };
    let descriptor = unsafe { libc::open(host_path.as_ptr(), libc::O_RDONLY) };
    if descriptor < 0 {
        let host = unsafe { *crate::apple_system::host_errno() };
        return Err(apple_errno(host));
    }
    let result = read_fd_all(descriptor);
    unsafe { libc::close(descriptor) };
    result
}

fn slice_preference(slice: &SliceRange) -> Option<u8> {
    match (slice.cpu_type, slice.cpu_subtype & SUBTYPE_MASK) {
        (CPU_ARM64, 0) => Some(0),
        (CPU_ARM64, 1) => Some(1),
        (CPU_ARM64, 2) => Some(2),
        (CPU_ARM64, _) => Some(3),
        (CPU_ARM, _) => Some(4),
        _ => None,
    }
}

fn visit_slices(bytes: &[u8], callback: usize, best_only: bool) -> i32 {
    let slices = match parse_slices(bytes) {
        Ok(list) => list,
        Err(error) => return error,
    };
    if best_only {
        let Some(best) = slices
            .iter()
            .filter_map(|slice| slice_preference(slice).map(|rank| (rank, *slice)))
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, slice)| slice)
        else {
            return APPLE_EBADARCH;
        };
        if callback == 0 {
            return 0;
        }
        let invoke_address = unsafe { (*(callback as *const BlockHeader)).invoke };
        if invoke_address == 0 {
            return APPLE_EINVAL;
        }
        let aligned = bytes[best.offset as usize..best.offset as usize + best.size].to_vec();
        let invoke: extern "C" fn(usize, *const u8, u64, usize) = unsafe { std::mem::transmute(invoke_address) };
        invoke(callback, aligned.as_ptr(), best.offset, best.size);
        return 0;
    }
    if callback == 0 {
        return 0;
    }
    let invoke_address = unsafe { (*(callback as *const BlockHeader)).invoke };
    if invoke_address == 0 {
        return APPLE_EINVAL;
    }
    let invoke: extern "C" fn(usize, *const u8, u64, usize, *mut bool) = unsafe { std::mem::transmute(invoke_address) };
    for slice in slices {
        let aligned = bytes[slice.offset as usize..slice.offset as usize + slice.size].to_vec();
        let mut stop = false;
        invoke(callback, aligned.as_ptr(), slice.offset, slice.size, &mut stop);
        if stop {
            break;
        }
    }
    0
}

extern "C" fn for_each_slice(path: *const c_char, callback: usize) -> i32 {
    match open_and_read(path) {
        Ok(bytes) => visit_slices(&bytes, callback, false),
        Err(error) => error,
    }
}

extern "C" fn for_each_slice_in_fd(descriptor: i32, callback: usize) -> i32 {
    match read_fd_all(descriptor) {
        Ok(bytes) => visit_slices(&bytes, callback, false),
        Err(error) => error,
    }
}

extern "C" fn best_slice(path: *const c_char, callback: usize) -> i32 {
    match open_and_read(path) {
        Ok(bytes) => visit_slices(&bytes, callback, true),
        Err(error) => error,
    }
}

extern "C" fn best_slice_in_fd(descriptor: i32, callback: usize) -> i32 {
    match read_fd_all(descriptor) {
        Ok(bytes) => visit_slices(&bytes, callback, true),
        Err(error) => error,
    }
}

fn leaked_arch_names() -> &'static [usize] {
    static NAMES: OnceLock<Vec<usize>> = OnceLock::new();
    NAMES.get_or_init(|| ARCHITECTURES.iter().map(|(name, _, _)| leak_cstr(name)).collect())
}

extern "C" fn arch_name_for_cpu_type(cpu_type: i32, cpu_subtype: i32) -> *const c_char {
    let subtype = cpu_subtype & SUBTYPE_MASK;
    let names = leaked_arch_names();
    if let Some(index) = ARCHITECTURES
        .iter()
        .position(|&(_, known_type, known_subtype)| known_type == cpu_type && known_subtype == subtype)
    {
        return names[index] as *const c_char;
    }
    if let Some(index) = ARCHITECTURES
        .iter()
        .position(|&(_, known_type, _)| known_type == cpu_type)
    {
        return names[index] as *const c_char;
    }
    std::ptr::null()
}

extern "C" fn arch_name_for_mach_header(header: *const MachHeader) -> *const c_char {
    if header.is_null() {
        return std::ptr::null();
    }
    let header = unsafe { &*header };
    if !matches!(header.magic, MH_MAGIC | MH_MAGIC_64) {
        return std::ptr::null();
    }
    arch_name_for_cpu_type(header.cpu_type, header.cpu_subtype)
}

extern "C" fn cpu_type_for_arch_name(arch_name: *const c_char, type_out: *mut i32, subtype_out: *mut i32) -> bool {
    if arch_name.is_null() {
        return false;
    }
    let wanted = unsafe { varargs::null_terminated_bytes(arch_name) };
    let Some(&(_, cpu_type, cpu_subtype)) = ARCHITECTURES.iter().find(|&&(name, _, _)| name.as_bytes() == wanted)
    else {
        return false;
    };
    if !type_out.is_null() {
        unsafe { *type_out = cpu_type };
    }
    if !subtype_out.is_null() {
        unsafe { *subtype_out = cpu_subtype };
    }
    true
}

extern "C" fn dylib_install_name(header: *const MachHeader) -> *const c_char {
    if header.is_null() {
        return std::ptr::null();
    }
    let header_ref = unsafe { &*header };
    let header_bytes = match header_ref.magic {
        MH_MAGIC => 28usize,
        MH_MAGIC_64 => 32usize,
        _ => return std::ptr::null(),
    };
    let base = header.cast::<u8>();
    let total_commands = header_ref.commands_size as usize;
    let mut offset = 0usize;
    for _ in 0..header_ref.command_count {
        if offset + 8 > total_commands {
            break;
        }
        let command_pointer = unsafe { base.add(header_bytes + offset) };
        let command = unsafe { std::ptr::read_unaligned(command_pointer.cast::<u32>()) };
        let command_size = unsafe { std::ptr::read_unaligned(command_pointer.add(4).cast::<u32>()) } as usize;
        if command_size < 8 || offset + command_size > total_commands {
            break;
        }
        if command == LC_ID_DYLIB && command_size >= 12 {
            let name_offset = unsafe { std::ptr::read_unaligned(command_pointer.add(8).cast::<u32>()) } as usize;
            if name_offset < command_size {
                return unsafe { command_pointer.add(name_offset).cast::<c_char>() };
            }
        }
        offset += command_size;
    }
    std::ptr::null()
}
