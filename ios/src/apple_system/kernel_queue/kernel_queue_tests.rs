//! Checks of the queue: sockets keep reading and writing apart, and a program's own signals add up.
//!
//! Used by `cargo test`. Uses the calls in `super` with real sockets and queues of their own; nothing
//! here waits (each call asks with a time of zero).

use super::*;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::{io::Read, io::Write};

struct QueueDescriptor(i32);

impl QueueDescriptor {
    fn new() -> Self {
        let descriptor = open();
        assert!(descriptor >= 0);
        Self(descriptor)
    }

    fn poll(&self, changes: &[Event], output: &mut [Event]) -> i32 {
        let timeout = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe {
            event(
                self.0,
                changes.as_ptr(),
                changes.len() as i32,
                output.as_mut_ptr(),
                output.len() as i32,
                &timeout,
            )
        }
    }
}

impl Drop for QueueDescriptor {
    fn drop(&mut self) {
        close(self.0);
    }
}

#[own_test]
fn socket_filters_keep_separate_delivery_state() {
    let queue = QueueDescriptor::new();
    let (mut socket, mut peer) = UnixStream::pair().unwrap();
    let identifier = socket.as_raw_fd() as u64;
    let read = Event {
        identifier,
        filter: READ,
        flags: ADD | CLEAR,
        user_data: 32,
        ..Event::default()
    };
    let write = Event {
        identifier,
        filter: WRITE,
        flags: ADD | DISPATCH,
        user_data: 64,
        ..Event::default()
    };
    let mut output = [Event::default(); 1];
    assert_eq!(queue.poll(&[read, write], &mut output), 1);
    assert_eq!((output[0].filter, output[0].user_data), (WRITE, 64));
    assert_eq!(queue.poll(&[], &mut output), 0);

    peer.write_all(b"a").unwrap();
    assert_eq!(queue.poll(&[], &mut output), 1);
    assert_eq!((output[0].filter, output[0].data, output[0].user_data), (READ, 1, 32));
    assert_eq!(queue.poll(&[], &mut output), 0);

    socket.read_exact(&mut [0]).unwrap();
    peer.write_all(b"b").unwrap();
    assert_eq!(queue.poll(&[], &mut output), 1);
    assert_eq!(output[0].filter, READ);
    assert_eq!(queue.poll(&[Event { flags: ENABLE, ..write }], &mut output), 1);
    assert_eq!(output[0].filter, WRITE);

    assert_eq!(
        queue.poll(
            &[Event {
                flags: ADD | ONESHOT,
                ..read
            }],
            &mut []
        ),
        0
    );
    drop(peer);
    assert_eq!(queue.poll(&[], &mut output), 1);
    assert_ne!(output[0].flags & END_OF_FILE, 0);
    assert_eq!(output[0].data, 1);
    assert_eq!(queue.poll(&[], &mut output), 0);

    // Exercise the interposed close so the private watch does not keep the socket alive.
    close(std::os::fd::IntoRawFd::into_raw_fd(socket));
}

#[own_test]
fn user_triggers_merge_and_change_receipts_leave_readiness_pending() {
    let queue = QueueDescriptor::new();
    let add = Event {
        identifier: 72,
        filter: USER,
        flags: ADD | RECEIPT | CLEAR,
        filter_flags: 0xc000_0002,
        user_data: 90,
        ..Event::default()
    };
    let trigger = Event {
        flags: 0,
        filter_flags: 0x8100_0008,
        ..add
    };
    let missing = Event {
        identifier: 73,
        flags: DELETE,
        ..add
    };
    let mut output = [Event::default(); 2];
    assert_eq!(queue.poll(&[add, trigger, missing], &mut output), 2);
    assert_eq!((output[0].flags, output[0].data), (ERROR, 0));
    assert_eq!(
        (output[1].flags, output[1].data),
        (ERROR, i64::from(apple_errno(libc::ENOENT)))
    );
    assert_eq!(queue.poll(&[], &mut output), 1);
    assert_eq!((output[0].filter_flags, output[0].user_data), (10, 90));
    assert_eq!(queue.poll(&[], &mut output), 0);
}
