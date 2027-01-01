//! `sendmsg` and `recvmsg` for 32-bit iPhone games.
//!
//! Used by `super::net::register`. Uses `crate::apple_system::net`, which does the work: only the message header and
//! its list of pieces have narrower pointers here, so both are widened first and the answers written back.
//!
//! Main parts, in order: the 32-bit layout, `register`, and widening a header.

use arm32_bridge::engine::apple_error_numbers::darwin_errno;
use arm32_bridge::engine::runtime::{mem, ArgSource, Ret, Uc};
use arm32_bridge::handler;

use super::function;
use super::net::{blocking, host_pointer};
use crate::apple_system::net::{ios_recvmsg, ios_sendmsg, AppleMessage, MOST_PIECES};

/// Apple's 32-bit `struct msghdr`: seven words.
const NAME_LENGTH: u32 = 4;
const PIECES: u32 = 8;
const PIECE_COUNT: u32 = 12;
const CONTROL: u32 = 16;
const CONTROL_LENGTH: u32 = 20;
const FLAGS: u32 = 24;
/// A 32-bit `struct iovec`: address and length.
const PIECE_BYTES: u32 = 8;

pub(super) fn register() {
    function(
        "sendmsg",
        handler!(|uc, args| {
            let (descriptor, header, flags) = (args.i32(), args.u32(), args.i32());
            let (message, mut pieces) = match wide(header) {
                Ok(wide) => wide,
                Err(error) => return fail(uc, error),
            };
            blocking(uc, move || {
                let message = AppleMessage {
                    pieces: pieces.as_mut_ptr(),
                    ..message
                };
                unsafe { ios_sendmsg(descriptor, &message, flags) as i64 }
            })
        })
        .unwrap(),
    );
    function(
        "recvmsg",
        handler!(|uc, args| {
            let (descriptor, header, flags) = (args.i32(), args.u32(), args.i32());
            let (mut message, mut pieces) = match wide(header) {
                Ok(wide) => wide,
                Err(error) => return fail(uc, error),
            };
            message.pieces = pieces.as_mut_ptr();
            let wide = &mut message;
            let answer = blocking(uc, move || unsafe { ios_recvmsg(descriptor, wide, flags) as i64 });
            mem().write_u32(header + NAME_LENGTH, message.name_length);
            mem().write_u32(header + CONTROL_LENGTH, message.control_length);
            mem().write_u32(header + FLAGS, message.flags as u32);
            answer
        })
        .unwrap(),
    );
}

fn fail(uc: &Uc, error: i32) -> Ret {
    mem().write_u32(uc.get_data().errno_slot, darwin_errno(error) as u32);
    Ret::U32(u32::MAX)
}

/// The message with full-size pointers, and its pieces; the caller points one at the other.
fn wide(header: u32) -> Result<(AppleMessage, Vec<libc::iovec>), i32> {
    if header == 0 {
        return Err(libc::EFAULT);
    }
    let word = |offset: u32| mem().read_u32(header + offset);
    let (list, count) = (word(PIECES), word(PIECE_COUNT) as i32);
    if !(0..=MOST_PIECES).contains(&count) {
        return Err(libc::EMSGSIZE);
    }
    if list == 0 && count > 0 {
        return Err(libc::EFAULT);
    }
    let pieces = (0..count as u32)
        .map(|index| {
            let piece = list + index * PIECE_BYTES;
            libc::iovec {
                iov_base: host_pointer(mem().read_u32(piece)).cast(),
                iov_len: mem().read_u32(piece + 4) as usize,
            }
        })
        .collect();
    let message = AppleMessage {
        name: host_pointer(word(0)),
        name_length: word(NAME_LENGTH),
        pieces: std::ptr::null_mut(),
        piece_count: count,
        control: host_pointer(word(CONTROL)),
        control_length: word(CONTROL_LENGTH),
        flags: word(FLAGS) as i32,
    };
    Ok((message, pieces))
}
