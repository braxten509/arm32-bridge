//! `kqueue`, `kevent`, `kevent64`, and the `close` and `dup` calls that queues must hear of, for 32-bit games.
//!
//! Registered by `super::net`. Uses `crate::apple_system::kernel_queue` for the work and the bridge's own
//! `close` and `dup` through `bionic!`.
//!
//! Main parts, in order: `register`, reading a result, and the game's waiting time.

use arm32_bridge::engine::runtime::{ArgSource, Ret};
use arm32_bridge::handler;

use super::function;
use super::net::{blocking, finish, host_errno, host_pointer};
use super::system::bionic;
use crate::apple_system::kernel_queue;

pub(super) fn register() {
    function(
        "kqueue",
        handler!(|uc, _args| finish(uc, kernel_queue::open() as i64, host_errno())).unwrap(),
    );
    function(
        "close",
        handler!(|uc, args| { kernel_queue::close_with(args.registers[0] as i32, || bionic!("close")(uc, args)) })
            .unwrap(),
    );
    function(
        "dup",
        handler!(|uc, args| {
            let source = args.registers[0] as i32;
            let result = kernel_queue::duplicate(source, || descriptor_result(bionic!("dup")(uc, args)));
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "dup2",
        handler!(|uc, args| {
            let [source, destination, ..] = args.registers;
            let result = kernel_queue::duplicate_to_with(source as i32, destination as i32, || {
                descriptor_result(bionic!("dup2")(uc, args))
            });
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "kevent",
        handler!(|uc, args| {
            let descriptor = args.i32();
            let (changes, change_count, events, event_count) = (args.u32(), args.i32(), args.u32(), args.i32());
            let timeout = queue_timeout(args.u32());
            let (changes, events) = (host_pointer(changes).cast(), host_pointer(events).cast());
            blocking(uc, move || unsafe {
                kernel_queue::event_narrow(descriptor, changes, change_count, events, event_count, timeout) as i64
            })
        })
        .unwrap(),
    );
    function(
        "kevent64",
        handler!(|uc, args| {
            let descriptor = args.i32();
            let (changes, change_count, events, event_count) = (args.u32(), args.i32(), args.u32(), args.i32());
            let flags = args.u32();
            let timeout = queue_timeout(args.u32());
            let (changes, events) = (host_pointer(changes).cast(), host_pointer(events).cast());
            blocking(uc, move || unsafe {
                let timeout = timeout.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
                kernel_queue::event_extended(descriptor, changes, change_count, events, event_count, flags, timeout)
                    as i64
            })
        })
        .unwrap(),
    );
}

fn descriptor_result(result: Ret) -> i32 {
    match result {
        Ret::U32(value) => value as i32,
        _ => unreachable!("descriptor calls return one word"),
    }
}

fn queue_timeout(address: u32) -> Option<libc::timespec> {
    (address != 0).then(|| {
        let words = host_pointer(address).cast::<i32>();
        unsafe {
            libc::timespec {
                tv_sec: words.read_unaligned().into(),
                tv_nsec: words.add(1).read_unaligned().into(),
            }
        }
    })
}
