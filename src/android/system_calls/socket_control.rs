//! 32-bit ARM `msghdr`, `cmsghdr`, and `iovec` marshaling for socket message system calls.
//!
//! Used by `super::socket_messages` to validate guest ranges, translate outgoing and incoming
//! control headers (including `SCM_RIGHTS`, `SO_TIMESTAMP`, and `SO_TIMESTAMPNS`), and walk
//! 32-bit `cmsghdr` buffers for `__cmsg_nxthdr`. Uses `super::sockets::pointer` and
//! `crate::engine::{memory, runtime}`.
//!
//! Main parts, in order: guest ABI offset constants, `PreparedMessage`, range validation,
//! `__cmsg_nxthdr` traversal, outgoing/incoming message marshaling, and FD cleanup on truncation.

use super::sockets::pointer;
use crate::engine::memory;
use crate::engine::runtime::mem;

pub(super) const GUEST_MSGHDR_SIZE: u32 = 28;
pub(super) const GUEST_MMSGHDR_SIZE: u32 = 32;
pub(super) const MAX_IOV_COUNT: u32 = 1024;
pub(super) const MAX_BATCH_CONTROL_BYTES: usize = 1024 * 1024;

const GUEST_CMSGHDR_SIZE: u32 = 12;
const GUEST_IOVEC_SIZE: u32 = 8;
const MAX_CONTROL_BYTES: usize = 256 * 1024;
const MSGHDR_NAME_OFFSET: u32 = 0;
const MSGHDR_NAMELEN_OFFSET: u32 = 4;
const MSGHDR_IOV_OFFSET: u32 = 8;
const MSGHDR_IOVLEN_OFFSET: u32 = 12;
const MSGHDR_CONTROL_OFFSET: u32 = 16;
const MSGHDR_CONTROLLEN_OFFSET: u32 = 20;
const MSGHDR_FLAGS_OFFSET: u32 = 24;
const IOVEC_BASE_OFFSET: u32 = 0;
const IOVEC_LENGTH_OFFSET: u32 = 4;
const CMSGHDR_LENGTH_OFFSET: u32 = 0;
const CMSGHDR_LEVEL_OFFSET: u32 = 4;
const CMSGHDR_TYPE_OFFSET: u32 = 8;

pub(super) struct PreparedMessage {
    iovecs: Vec<libc::iovec>,
    control: Vec<u8>,
    name_pointer: *mut libc::c_void,
    name_length: libc::socklen_t,
    flags: libc::c_int,
    guest_control_address: u32,
    guest_control_length: u32,
}

impl PreparedMessage {
    pub(super) fn as_msghdr(&mut self) -> libc::msghdr {
        let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
        header.msg_name = self.name_pointer;
        header.msg_namelen = self.name_length;
        header.msg_iov = if self.iovecs.is_empty() {
            std::ptr::null_mut()
        } else {
            self.iovecs.as_mut_ptr()
        };
        header.msg_iovlen = self.iovecs.len() as _;
        header.msg_control = if self.control.is_empty() {
            std::ptr::null_mut()
        } else {
            self.control.as_mut_ptr().cast()
        };
        header.msg_controllen = self.control.len() as _;
        header.msg_flags = self.flags;
        header
    }
}

/// Checks whether `[address, address + length)` lies completely inside one mapped guest region.
pub(super) fn guest_range_mapped(address: u32, length: u32) -> bool {
    if length == 0 {
        return true;
    }
    let Some(end) = address.checked_add(length) else {
        return false;
    };
    memory::layout()
        .regions
        .iter()
        .any(|&(start, finish, _)| address >= start && end <= finish)
}

/// Implements ARM32 Bionic `__cmsg_nxthdr` with 4-byte control-header alignment.
pub(super) fn next_control_header(header_address: u32, control_address: u32) -> u32 {
    if !guest_range_mapped(header_address, GUEST_MSGHDR_SIZE) || control_address == 0 {
        return 0;
    }
    let memory = mem();
    let control_base = memory.read_u32(header_address + MSGHDR_CONTROL_OFFSET);
    let control_length = memory.read_u32(header_address + MSGHDR_CONTROLLEN_OFFSET);
    if control_base == 0 || control_length < GUEST_CMSGHDR_SIZE || !guest_range_mapped(control_base, control_length) {
        return 0;
    }
    let end = u64::from(control_base) + u64::from(control_length);
    if control_address < control_base || u64::from(control_address) + u64::from(GUEST_CMSGHDR_SIZE) > end {
        return 0;
    }
    let current_length = memory.read_u32(control_address + CMSGHDR_LENGTH_OFFSET);
    if current_length < GUEST_CMSGHDR_SIZE {
        return 0;
    }
    let Some(step) = align_up_u32(current_length, 4) else {
        return 0;
    };
    let Some(next) = control_address.checked_add(step) else {
        return 0;
    };
    if u64::from(next) + u64::from(GUEST_CMSGHDR_SIZE) > end {
        return 0;
    }
    let next_length = memory.read_u32(next + CMSGHDR_LENGTH_OFFSET);
    if next_length != 0 && (next_length < GUEST_CMSGHDR_SIZE || u64::from(next) + u64::from(next_length) > end) {
        return 0;
    }
    next
}

/// Validates a guest `struct msghdr` and builds bounded host `iovec` and control buffers.
pub(super) fn prepare_guest_msghdr(
    header_address: u32,
    for_receive: bool,
    batch_budget: &mut usize,
) -> Result<PreparedMessage, i32> {
    if header_address == 0 || !guest_range_mapped(header_address, GUEST_MSGHDR_SIZE) {
        return Err(libc::EFAULT);
    }
    let memory = mem();
    let name_address = memory.read_u32(header_address + MSGHDR_NAME_OFFSET);
    let name_length = memory.read_u32(header_address + MSGHDR_NAMELEN_OFFSET);
    let iov_address = memory.read_u32(header_address + MSGHDR_IOV_OFFSET);
    let iov_count = memory.read_u32(header_address + MSGHDR_IOVLEN_OFFSET);
    let control_address = memory.read_u32(header_address + MSGHDR_CONTROL_OFFSET);
    let control_length = memory.read_u32(header_address + MSGHDR_CONTROLLEN_OFFSET);
    let flags = memory.read_u32(header_address + MSGHDR_FLAGS_OFFSET) as i32;

    if name_length > 0 && (name_address == 0 || !guest_range_mapped(name_address, name_length)) {
        return Err(libc::EFAULT);
    }
    if for_receive && name_length > 0 {
        crate::engine::write_watch::prepare_kernel_write(pointer(name_address) as usize, name_length as usize);
    }
    if iov_count > MAX_IOV_COUNT {
        return Err(libc::EMSGSIZE);
    }
    let mut iovecs = Vec::with_capacity(iov_count as usize);
    if iov_count > 0 {
        let iov_bytes = iov_count.checked_mul(GUEST_IOVEC_SIZE).ok_or(libc::EMSGSIZE)?;
        if iov_address == 0 || !guest_range_mapped(iov_address, iov_bytes) {
            return Err(libc::EFAULT);
        }
        for i in 0..iov_count {
            let entry = iov_address + i * GUEST_IOVEC_SIZE;
            let base = memory.read_u32(entry + IOVEC_BASE_OFFSET);
            let length = memory.read_u32(entry + IOVEC_LENGTH_OFFSET);
            if length > 0 && (base == 0 || !guest_range_mapped(base, length)) {
                return Err(libc::EFAULT);
            }
            let host_base = pointer(base);
            if for_receive && length > 0 {
                crate::engine::write_watch::prepare_kernel_write(host_base as usize, length as usize);
            }
            iovecs.push(libc::iovec {
                iov_base: host_base.cast(),
                iov_len: length as usize,
            });
        }
    }
    let control = if control_length == 0 {
        Vec::new()
    } else if control_address == 0 || !guest_range_mapped(control_address, control_length) {
        return Err(libc::EFAULT);
    } else if for_receive {
        let bounded = (control_length as usize).min(MAX_CONTROL_BYTES);
        let host_capacity = bounded.saturating_mul(2).saturating_add(64).min(MAX_CONTROL_BYTES);
        if host_capacity > *batch_budget {
            return Err(libc::ENOMEM);
        }
        *batch_budget -= host_capacity;
        let mut buffer = Vec::new();
        buffer.try_reserve_exact(host_capacity).map_err(|_| libc::ENOMEM)?;
        buffer.resize(host_capacity, 0);
        buffer
    } else {
        guest_control_to_host(control_address, control_length)?
    };
    Ok(PreparedMessage {
        iovecs,
        control,
        name_pointer: pointer(name_address).cast(),
        name_length,
        flags,
        guest_control_address: control_address,
        guest_control_length: control_length,
    })
}

/// Copies host `recvmsg` results back into guest `msghdr`, closing any truncated `SCM_RIGHTS` FDs.
pub(super) fn write_received_msghdr(header_address: u32, prepared: &PreparedMessage, received: &libc::msghdr) {
    let memory = mem();
    memory.write_u32(header_address + MSGHDR_NAMELEN_OFFSET, received.msg_namelen);
    let mut flags = received.msg_flags;
    let mut written = 0u32;
    let mut truncated = false;

    if prepared.guest_control_address != 0 && prepared.guest_control_length > 0 && !prepared.control.is_empty() {
        let received_bytes = (received.msg_controllen as usize).min(prepared.control.len());
        let host_header_size = std::mem::size_of::<libc::cmsghdr>();
        let host_align = std::mem::size_of::<usize>();
        let mut offset = 0usize;
        while offset + host_header_size <= received_bytes {
            let mut header: libc::cmsghdr = unsafe { std::mem::zeroed() };
            unsafe {
                std::ptr::copy_nonoverlapping(
                    prepared.control.as_ptr().add(offset),
                    (&mut header as *mut libc::cmsghdr).cast::<u8>(),
                    host_header_size,
                );
            }
            let host_len = header.cmsg_len as usize;
            if host_len < host_header_size || host_len > received_bytes - offset {
                break;
            }
            let raw_payload = &prepared.control[offset + host_header_size..offset + host_len];
            let is_rights = header.cmsg_level == libc::SOL_SOCKET && header.cmsg_type == libc::SCM_RIGHTS;
            if is_rights {
                write_or_close_rights(
                    prepared,
                    raw_payload,
                    header.cmsg_level,
                    header.cmsg_type,
                    &mut written,
                    &mut flags,
                    &mut truncated,
                );
            } else if !truncated {
                let mut translated_timestamp = [0u8; 8];
                let payload = translate_timestamp_payload(
                    header.cmsg_level,
                    header.cmsg_type,
                    raw_payload,
                    &mut translated_timestamp,
                );
                if !write_guest_cmsg(prepared, header.cmsg_level, header.cmsg_type, payload, &mut written) {
                    flags |= libc::MSG_CTRUNC;
                    truncated = true;
                }
            } else {
                flags |= libc::MSG_CTRUNC;
            }
            let Some(step) = align_up_usize(host_len, host_align) else {
                break;
            };
            if step == 0 || step > received_bytes - offset {
                break;
            }
            offset += step;
        }
    }
    memory.write_u32(header_address + MSGHDR_CONTROLLEN_OFFSET, written);
    memory.write_u32(header_address + MSGHDR_FLAGS_OFFSET, flags as u32);
}

fn align_up_u32(length: u32, alignment: u32) -> Option<u32> {
    length.checked_add(alignment - 1).map(|value| value & !(alignment - 1))
}

fn align_up_usize(length: usize, alignment: usize) -> Option<usize> {
    length.checked_add(alignment - 1).map(|value| value & !(alignment - 1))
}

fn guest_control_to_host(control_address: u32, control_length: u32) -> Result<Vec<u8>, i32> {
    if control_length as usize > MAX_CONTROL_BYTES {
        return Err(libc::EINVAL);
    }
    if !guest_range_mapped(control_address, control_length) {
        return Err(libc::EFAULT);
    }
    let memory = mem();
    let host_header_size = std::mem::size_of::<libc::cmsghdr>();
    let host_align = std::mem::size_of::<usize>();
    let mut output = Vec::new();
    let mut offset = 0u32;
    while offset < control_length {
        let remaining = control_length - offset;
        if remaining < GUEST_CMSGHDR_SIZE {
            return Err(libc::EINVAL);
        }
        let entry = control_address.checked_add(offset).ok_or(libc::EFAULT)?;
        let guest_len = memory.read_u32(entry + CMSGHDR_LENGTH_OFFSET);
        if guest_len < GUEST_CMSGHDR_SIZE || guest_len > remaining {
            return Err(libc::EINVAL);
        }
        let level = memory.read_u32(entry + CMSGHDR_LEVEL_OFFSET) as i32;
        let kind = memory.read_u32(entry + CMSGHDR_TYPE_OFFSET) as i32;
        let payload_len = (guest_len - GUEST_CMSGHDR_SIZE) as usize;
        let payload_address = entry.checked_add(GUEST_CMSGHDR_SIZE).ok_or(libc::EFAULT)?;
        let payload = memory.bytes(payload_address, payload_len);
        let host_len = host_header_size.checked_add(payload_len).ok_or(libc::EINVAL)?;
        let host_space = align_up_usize(host_len, host_align).ok_or(libc::EINVAL)?;
        let start = output.len();
        output.try_reserve(host_space).map_err(|_| libc::ENOMEM)?;
        output.resize(start + host_space, 0);
        let mut header: libc::cmsghdr = unsafe { std::mem::zeroed() };
        header.cmsg_len = host_len as _;
        header.cmsg_level = level;
        header.cmsg_type = kind;
        unsafe {
            std::ptr::copy_nonoverlapping(
                (&header as *const libc::cmsghdr).cast::<u8>(),
                output.as_mut_ptr().add(start),
                host_header_size,
            );
        }
        output[start + host_header_size..start + host_len].copy_from_slice(payload);
        let step = align_up_u32(guest_len, 4).ok_or(libc::EINVAL)?;
        if step == 0 || step > remaining {
            break;
        }
        offset += step;
    }
    Ok(output)
}

fn close_fd_bytes(bytes: &[u8]) {
    for chunk in bytes.chunks_exact(4) {
        let fd = i32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        if fd >= 0 {
            unsafe {
                libc::close(fd);
            }
        }
    }
}

fn write_or_close_rights(
    prepared: &PreparedMessage,
    raw_payload: &[u8],
    level: i32,
    kind: i32,
    written: &mut u32,
    flags: &mut i32,
    truncated: &mut bool,
) {
    let total_fds = raw_payload.len() / 4;
    if *truncated {
        *flags |= libc::MSG_CTRUNC;
        close_fd_bytes(&raw_payload[..total_fds * 4]);
        return;
    }
    let available = prepared.guest_control_length.saturating_sub(*written);
    let fit_fds = if available >= GUEST_CMSGHDR_SIZE {
        ((available - GUEST_CMSGHDR_SIZE) / 4) as usize
    } else {
        0
    };
    let copied_fds = fit_fds.min(total_fds);
    if copied_fds < total_fds {
        *flags |= libc::MSG_CTRUNC;
        *truncated = true;
        close_fd_bytes(&raw_payload[copied_fds * 4..total_fds * 4]);
    }
    if copied_fds > 0 {
        let _ = write_guest_cmsg(prepared, level, kind, &raw_payload[..copied_fds * 4], written);
    }
}

fn translate_timestamp_payload<'a>(level: i32, kind: i32, raw_payload: &'a [u8], scratch: &'a mut [u8; 8]) -> &'a [u8] {
    if level == libc::SOL_SOCKET
        && kind == libc::SO_TIMESTAMP
        && raw_payload.len() == std::mem::size_of::<libc::timeval>()
    {
        let mut host_timeval: libc::timeval = unsafe { std::mem::zeroed() };
        unsafe {
            std::ptr::copy_nonoverlapping(
                raw_payload.as_ptr(),
                (&mut host_timeval as *mut libc::timeval).cast::<u8>(),
                raw_payload.len(),
            );
        }
        scratch[..4].copy_from_slice(&(host_timeval.tv_sec as i32 as u32).to_le_bytes());
        scratch[4..].copy_from_slice(&(host_timeval.tv_usec as i32 as u32).to_le_bytes());
        return scratch;
    }
    if level == libc::SOL_SOCKET
        && kind == libc::SO_TIMESTAMPNS
        && raw_payload.len() == std::mem::size_of::<libc::timespec>()
    {
        let mut host_timespec: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe {
            std::ptr::copy_nonoverlapping(
                raw_payload.as_ptr(),
                (&mut host_timespec as *mut libc::timespec).cast::<u8>(),
                raw_payload.len(),
            );
        }
        scratch[..4].copy_from_slice(&(host_timespec.tv_sec as i32 as u32).to_le_bytes());
        scratch[4..].copy_from_slice(&(host_timespec.tv_nsec as i32 as u32).to_le_bytes());
        return scratch;
    }
    raw_payload
}

fn write_guest_cmsg(prepared: &PreparedMessage, level: i32, kind: i32, payload: &[u8], written: &mut u32) -> bool {
    let Some(guest_len) = GUEST_CMSGHDR_SIZE.checked_add(payload.len() as u32) else {
        return false;
    };
    let Some(guest_space) = align_up_u32(guest_len, 4) else {
        return false;
    };
    if written.saturating_add(guest_len) > prepared.guest_control_length {
        return false;
    }
    let memory = mem();
    let destination = prepared.guest_control_address + *written;
    memory.write_u32(destination + CMSGHDR_LENGTH_OFFSET, guest_len);
    memory.write_u32(destination + CMSGHDR_LEVEL_OFFSET, level as u32);
    memory.write_u32(destination + CMSGHDR_TYPE_OFFSET, kind as u32);
    memory.write_bytes(destination + GUEST_CMSGHDR_SIZE, payload);
    let next_written = written.saturating_add(guest_space).min(prepared.guest_control_length);
    for pad in *written + guest_len..next_written {
        memory.write_u8(prepared.guest_control_address + pad, 0);
    }
    *written = next_written;
    true
}
