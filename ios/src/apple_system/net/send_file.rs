//! `sendfile` with Apple's arguments: a file, and pieces before and after it, into a socket.
//!
//! Used by `super::register`. Uses `super::{addresses, sockets}`,
//! `crate::apple_system::threads::blocking`, the offline socket table, and `crate::loader::symbols`.
//!
//! `length` goes in as the most to send of the headers and file together (0: to the file's
//! end) and comes out as all the bytes sent, headers and trailers included, also on failure.
//!
//! Main parts, in order: constants and Apple's `sf_hdtr`, `register`, the entry point, and the
//! sending of each part.

use gamebridge_offline::socket_http;

use super::addresses::{set_errno, HostAddress};
use super::sockets::ios_send;
use crate::apple_system::threads::blocking;
use crate::loader::symbols::Registry;

const MOST_PIECES: i32 = 1024;
/// The most handed to one host call.
const CHUNK_BYTES: i64 = 1 << 30;

/// Apple's `struct sf_hdtr`.
#[repr(C)]
struct HeaderTrailer {
    headers: *const libc::iovec,
    header_count: i32,
    trailers: *const libc::iovec,
    trailer_count: i32,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("sendfile", ios_sendfile as usize);
}

unsafe extern "C" fn ios_sendfile(
    file: i32,
    socket: i32,
    offset: i64,
    length: *mut i64,
    around: *const HeaderTrailer,
    flags: i32,
) -> i32 {
    if length.is_null() {
        set_errno(libc::EFAULT);
        return -1;
    }
    let wanted = *length;
    *length = 0;
    if flags != 0 || offset < 0 || wanted < 0 {
        set_errno(libc::EINVAL);
        return -1;
    }
    if !can_send(file, socket) {
        return -1;
    }
    let mut sent = 0;
    let complete = send_all(file, socket, offset, wanted, around.as_ref(), &mut sent);
    *length = sent;
    if complete {
        0
    } else {
        -1
    }
}

/// Darwin's checks of the two descriptors; sets errno when one won't do.
unsafe fn can_send(file: i32, socket: i32) -> bool {
    let mut status: libc::stat = std::mem::zeroed();
    if libc::fstat(file, &mut status) != 0 {
        return false;
    }
    if libc::fcntl(file, libc::F_GETFL) & libc::O_ACCMODE == libc::O_WRONLY {
        set_errno(libc::EBADF);
        return false;
    }
    if status.st_mode & libc::S_IFMT != libc::S_IFREG {
        set_errno(libc::EOPNOTSUPP);
        return false;
    }
    let mut kind = 0i32;
    let mut size = std::mem::size_of::<i32>() as libc::socklen_t;
    let place = (&mut kind as *mut i32).cast();
    if libc::getsockopt(socket, libc::SOL_SOCKET, libc::SO_TYPE, place, &mut size) != 0 {
        return false;
    }
    if kind != libc::SOCK_STREAM {
        set_errno(libc::EINVAL);
        return false;
    }
    // An offline socket is a local pair underneath, so ask its table whether it is connected.
    if socket_http::is_offline_socket(socket) {
        let connected = socket_http::offline_peer_address(socket).is_some();
        if !connected {
            set_errno(libc::ENOTCONN);
        }
        return connected;
    }
    let mut peer = HostAddress::empty();
    // Fails with ENOTCONN on an unconnected socket.
    libc::getpeername(socket, peer.pointer_mut(), &mut peer.length) == 0
}

/// Sends headers, file and trailers, adding to `sent`. False, with errno set, when stopped.
unsafe fn send_all(
    file: i32,
    socket: i32,
    offset: i64,
    wanted: i64,
    around: Option<&HeaderTrailer>,
    sent: &mut i64,
) -> bool {
    if let Some(around) = around {
        if !send_pieces(socket, around.headers, around.header_count, sent) {
            return false;
        }
    }
    let mut left = if wanted == 0 { i64::MAX } else { wanted - *sent };
    let mut position = offset as libc::off_t;
    while left > 0 {
        let count = left.min(CHUNK_BYTES) as usize;
        let done = blocking(|| unsafe { libc::sendfile(socket, file, &mut position, count) });
        if done < 0 {
            return false;
        }
        if done == 0 {
            break;
        }
        *sent += done as i64;
        left -= done as i64;
    }
    match around {
        Some(around) => send_pieces(socket, around.trailers, around.trailer_count, sent),
        None => true,
    }
}

unsafe fn send_pieces(socket: i32, pieces: *const libc::iovec, count: i32, sent: &mut i64) -> bool {
    if pieces.is_null() {
        return true;
    }
    if !(0..=MOST_PIECES).contains(&count) {
        set_errno(libc::EINVAL);
        return false;
    }
    for index in 0..count as usize {
        let piece = &*pieces.add(index);
        let mut done = 0;
        while done < piece.iov_len {
            let start = (piece.iov_base as *const u8).add(done);
            let written = ios_send(socket, start.cast(), piece.iov_len - done, 0);
            if written <= 0 {
                return false;
            }
            done += written as usize;
            *sent += written as i64;
        }
    }
    true
}
