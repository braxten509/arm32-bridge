//! `sendmsg` and `recvmsg`, turning Apple's message and control headers into the host's and back.
//!
//! Used by `super::register`. Uses `super::{addresses, options, sockets}`,
//! `crate::apple_system::threads::blocking`, the offline socket table, and `crate::loader::symbols`.
//!
//! Apple's `msghdr` has 32-bit lengths, and its `cmsghdr` is 12 bytes with data on 4-byte
//! boundaries. The control message carried is `SCM_RIGHTS` (passing open descriptors).
//!
//! Main parts, in order: Apple's numbers and layout, `register`, the two entry points, and the
//! control message conversions.

use gamebridge_offline::{global_mode, socket_http};

use super::addresses::{
    host_address, log_once, on_this_device, set_errno, unreachable_error, write_apple_address, HostAddress,
};
use super::options::APPLE_SOL_SOCKET;
use super::sockets::{apple_message_flags, bind_loopback_if_unbound, host_message_flags};
use crate::apple_system::threads::blocking;
use crate::loader::symbols::Registry;

const APPLE_SCM_RIGHTS: i32 = 1;
/// Apple's `struct cmsghdr`: length, level, type, each 32 bits.
const APPLE_CONTROL_HEADER: usize = 12;
const APPLE_CONTROL_ALIGNMENT: usize = 4;
const DESCRIPTOR_BYTES: usize = 4;
pub const MOST_PIECES: i32 = 1024;
/// Room beyond twice Apple's for the host's bigger control headers.
const HOST_CONTROL_SPARE: usize = 64;

/// Apple's `struct msghdr`.
#[repr(C)]
pub struct AppleMessage {
    pub name: *mut u8,
    pub name_length: u32,
    pub pieces: *mut libc::iovec,
    pub piece_count: i32,
    pub control: *mut u8,
    pub control_length: u32,
    pub flags: i32,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("sendmsg", ios_sendmsg as usize);
    registry.function("recvmsg", ios_recvmsg as usize);
}

/// The host message holding the same pieces, or none with errno set.
unsafe fn host_message(message: *const AppleMessage) -> Option<libc::msghdr> {
    let Some(message) = message.as_ref() else {
        set_errno(libc::EFAULT);
        return None;
    };
    if !(0..=MOST_PIECES).contains(&message.piece_count) {
        set_errno(libc::EMSGSIZE);
        return None;
    }
    let mut host: libc::msghdr = std::mem::zeroed();
    host.msg_iov = message.pieces;
    host.msg_iovlen = message.piece_count as _;
    Some(host)
}

/// # Safety
/// The message and everything it points at must be readable, and for receiving writable.
pub unsafe extern "C" fn ios_sendmsg(descriptor: i32, message: *const AppleMessage, flags: i32) -> isize {
    let Some(mut host) = host_message(message) else {
        return -1;
    };
    let message = &*message;
    // As `sendto`: nothing leaves this device while offline.
    let mut address = None;
    if !message.name.is_null() && message.name_length != 0 && !socket_http::is_offline_socket(descriptor) {
        let Some(wanted) = host_address(message.name, message.name_length) else {
            return -1;
        };
        if !on_this_device(&wanted) && !global_mode().reaches_internet() {
            unreachable_error("sendmsg");
            return -1;
        }
        bind_loopback_if_unbound(descriptor);
        address = Some(wanted);
    }
    if let Some(address) = &address {
        host.msg_name = address.pointer() as *mut libc::c_void;
        host.msg_namelen = address.length;
    }
    let mut control = Vec::new();
    if !message.control.is_null() && message.control_length != 0 {
        let apple = std::slice::from_raw_parts(message.control, message.control_length as usize);
        let Some(converted) = host_control(apple) else {
            set_errno(libc::EINVAL);
            return -1;
        };
        control = converted;
    }
    if !control.is_empty() {
        host.msg_control = control.as_mut_ptr().cast();
        host.msg_controllen = std::mem::size_of_val(control.as_slice()) as _;
    }
    blocking(|| unsafe { libc::sendmsg(descriptor, &host, host_message_flags(flags)) })
}

/// # Safety
/// The message and everything it points at must be readable, and for receiving writable.
pub unsafe extern "C" fn ios_recvmsg(descriptor: i32, message: *mut AppleMessage, flags: i32) -> isize {
    let Some(mut host) = host_message(message) else {
        return -1;
    };
    let message = &mut *message;
    let mut address = HostAddress::empty();
    if !message.name.is_null() {
        host.msg_name = address.pointer_mut().cast();
        host.msg_namelen = address.length;
    }
    let room = if message.control.is_null() {
        0
    } else {
        message.control_length as usize
    };
    let mut control = vec![
        0u64;
        if room == 0 {
            0
        } else {
            (room * 2 + HOST_CONTROL_SPARE) / 8
        }
    ];
    if !control.is_empty() {
        host.msg_control = control.as_mut_ptr().cast();
        host.msg_controllen = std::mem::size_of_val(control.as_slice()) as _;
    }
    let host_flags = host_message_flags(flags);
    let result = blocking(|| unsafe { libc::recvmsg(descriptor, &mut host, host_flags) });
    if result < 0 {
        return result;
    }
    if !message.name.is_null() {
        address.length = host.msg_namelen;
        write_apple_address(&address, message.name, &mut message.name_length);
    }
    let (used, cut) = apple_control(&host, message.control, room);
    message.control_length = used as u32;
    message.flags = apple_message_flags(host.msg_flags);
    if cut {
        message.flags |= apple_message_flags(libc::MSG_CTRUNC);
    }
    result
}

fn apple_aligned(length: usize) -> usize {
    length.next_multiple_of(APPLE_CONTROL_ALIGNMENT)
}

/// Apple's control messages as the host's (in words, so they are aligned), or none when one is
/// malformed or of a kind that can't be carried. Internet-level ones are dropped with a note.
unsafe fn host_control(apple: &[u8]) -> Option<Vec<u64>> {
    let mut host = Vec::new();
    let mut at = 0;
    while at + APPLE_CONTROL_HEADER <= apple.len() {
        let word = |offset: usize| {
            let bytes = &apple[at + offset..at + offset + 4];
            i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        };
        let length = word(0) as u32 as usize;
        let (level, kind) = (word(4), word(8));
        if length < APPLE_CONTROL_HEADER || length > apple.len() - at {
            return None;
        }
        let data = &apple[at + APPLE_CONTROL_HEADER..at + length];
        if level == APPLE_SOL_SOCKET && kind == APPLE_SCM_RIGHTS {
            let start = host.len();
            host.resize(start + libc::CMSG_SPACE(data.len() as u32) as usize / 8, 0u64);
            let header = host.as_mut_ptr().add(start) as *mut libc::cmsghdr;
            (*header).cmsg_len = libc::CMSG_LEN(data.len() as u32) as _;
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            std::ptr::copy_nonoverlapping(data.as_ptr(), libc::CMSG_DATA(header), data.len());
        } else if level == libc::IPPROTO_IP || level == libc::IPPROTO_IPV6 {
            log_once("sendmsg", "with internet-level control data: sent without it");
        } else {
            return None;
        }
        at += apple_aligned(length);
    }
    Some(host)
}

/// Writes the received control messages in Apple's layout into `room` bytes. Gives the bytes
/// used, and whether some did not fit (their descriptors are closed, so none leak).
unsafe fn apple_control(host: &libc::msghdr, out: *mut u8, room: usize) -> (usize, bool) {
    let (mut used, mut cut) = (0, false);
    let mut header = libc::CMSG_FIRSTHDR(host);
    while !header.is_null() {
        if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
            let data = libc::CMSG_DATA(header);
            let bytes = (*header).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
            let count = bytes / DESCRIPTOR_BYTES;
            let left = room.saturating_sub(used);
            let fits = count.min(left.saturating_sub(APPLE_CONTROL_HEADER) / DESCRIPTOR_BYTES);
            if fits > 0 {
                let length = APPLE_CONTROL_HEADER + fits * DESCRIPTOR_BYTES;
                let entry = out.add(used);
                (entry as *mut u32).write_unaligned(length as u32);
                (entry.add(4) as *mut i32).write_unaligned(APPLE_SOL_SOCKET);
                (entry.add(8) as *mut i32).write_unaligned(APPLE_SCM_RIGHTS);
                std::ptr::copy_nonoverlapping(data, entry.add(APPLE_CONTROL_HEADER), fits * DESCRIPTOR_BYTES);
                used = room.min(used + apple_aligned(length));
            }
            for index in fits..count {
                libc::close((data.add(index * DESCRIPTOR_BYTES) as *const i32).read_unaligned());
                cut = true;
            }
        }
        header = libc::CMSG_NXTHDR(host, header);
    }
    (used, cut)
}
