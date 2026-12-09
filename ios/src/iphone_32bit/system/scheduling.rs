//! Darwin thread scheduling policies/priorities and animation-aware sleep wrappers.
//!
//! Used by `super::register`, `super::threads` (attribute defaults and thread-creation transfer),
//! and `crate::iphone_32bit::darwin_abi_tests`. Uses `arm32_bridge::{android::system_calls::threads,
//! engine::runtime}` and `crate::apple::graphics::pictures`.
//!
//! Darwin defines `SCHED_OTHER` (1), `SCHED_RR` (2), and `SCHED_FIFO` (4) with priorities 15..=47
//! (31 default). Sleep calls notify `pictures::sleep_starting` before forwarding to bionic so
//! UIKit animations keep advancing while the main thread sleeps.
//!
//! Main parts, in order: scheduling constants, `register` and `set_thread_scheduling`, and private
//! host/validation helpers.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::android::system_calls::threads;
use arm32_bridge::engine::runtime::{mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::super::function;
use super::{bionic, forward};
use crate::apple::graphics::pictures;

pub(super) const SCHED_OTHER: u32 = 1;
pub(super) const DEFAULT_PRIORITY: u32 = 31;
/// Darwin-only words inside `pthread_attr_t` after bionic's 24 bytes at `+4`.
pub(super) const ATTR_POLICY: u32 = 28;
pub(super) const ATTR_PRIORITY: u32 = 32;
pub(super) const ATTR_SCHED_SET: u32 = 36;

const SCHED_RR: u32 = 2;
const SCHED_FIFO: u32 = 4;
const ESRCH: u32 = 3;
const DARWIN_EINVAL: u32 = 22;
const DARWIN_POLICIES: [u32; 3] = [SCHED_OTHER, SCHED_RR, SCHED_FIFO];
const PRIORITIES: RangeInclusive<u32> = 15..=47;
const LINUX_MIN_PRIORITY: i32 = 1;
const LINUX_MAX_PRIORITY: i32 = 99;
const MICROS_PER_SECOND: f64 = 1e6;
const NANOS_PER_SECOND: f64 = 1e9;

/// Registers Darwin scheduling policy/priority calls and animation-aware sleep wrappers.
pub(super) fn register() {
    function(
        "sched_get_priority_min",
        handler!(|uc, args| Ret::U32(*PRIORITIES.start())).unwrap(),
    );
    function(
        "sched_get_priority_max",
        handler!(|uc, args| Ret::U32(*PRIORITIES.end())).unwrap(),
    );
    // pthread_getschedparam(thread, &policy, &parameters)
    function(
        "pthread_getschedparam",
        handler!(|uc, args| {
            let (thread, policy, parameters) = (args.u32(), args.u32(), args.u32());
            if !threads::is_live(thread) {
                return Ret::U32(ESRCH);
            }
            let given = thread_scheduling()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&thread)
                .copied();
            let is_current = matches!(forward(uc, bionic!("pthread_self"), [0; 4]), Ret::U32(me) if me == thread);
            let (darwin_policy, priority) = given.unwrap_or_else(|| {
                if is_current {
                    host_scheduling()
                } else {
                    (SCHED_OTHER, DEFAULT_PRIORITY)
                }
            });
            if policy != 0 {
                mem().write_u32(policy, darwin_policy);
            }
            if parameters != 0 {
                mem().write_u32(parameters, priority);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "pthread_setschedparam",
        handler!(|uc, args| {
            let (thread, policy, parameters) = (args.u32(), args.u32(), args.u32());
            if !threads::is_live(thread) {
                return Ret::U32(ESRCH);
            }
            let priority = mem().read_u32(parameters);
            if !valid_scheduling(policy, priority) {
                return Ret::U32(DARWIN_EINVAL);
            }
            set_thread_scheduling(thread, Some((policy, priority)));
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "pthread_attr_setschedpolicy",
        handler!(|uc, args| {
            let (attributes, policy) = (args.u32(), args.u32());
            if !DARWIN_POLICIES.contains(&policy) {
                return Ret::U32(DARWIN_EINVAL);
            }
            mem().write_u32(attributes + ATTR_POLICY, policy);
            mem().write_u32(attributes + ATTR_SCHED_SET, 1);
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "pthread_attr_getschedpolicy",
        handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes + ATTR_POLICY));
            Ret::U32(0)
        })
        .unwrap(),
    );
    // Like Apple's libpthread, the priority is stored as given (no range check here): audio
    // engines such as FMOD ask for 90-99 on real-time threads and 0 on plain ones.
    function(
        "pthread_attr_setschedparam",
        handler!(|uc, args| {
            let (attributes, parameters) = (args.u32(), args.u32());
            let priority = mem().read_u32(parameters);
            mem().write_u32(attributes + ATTR_PRIORITY, priority);
            mem().write_u32(attributes + ATTR_SCHED_SET, 1);
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "pthread_attr_getschedparam",
        handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes + ATTR_PRIORITY));
            Ret::U32(0)
        })
        .unwrap(),
    );
    // Notify the UIKit picture scheduler before sleeping so animations do not stall on sleep.
    function(
        "usleep",
        handler!(|uc, args| {
            let micros = args.u32();
            pictures::sleep_starting(micros as f64 / MICROS_PER_SECOND);
            forward(uc, bionic!("usleep"), [micros, 0, 0, 0])
        })
        .unwrap(),
    );
    function(
        "nanosleep",
        handler!(|uc, args| {
            let (request, left) = (args.u32(), args.u32());
            let seconds =
                mem().read_u32(request) as i32 as f64 + mem().read_u32(request + 4) as i32 as f64 / NANOS_PER_SECOND;
            pictures::sleep_starting(seconds.max(0.0));
            forward(uc, bionic!("nanosleep"), [request, left, 0, 0])
        })
        .unwrap(),
    );
    function(
        "sleep",
        handler!(|uc, args| {
            let seconds = args.u32();
            pictures::sleep_starting(seconds as f64);
            forward(uc, bionic!("sleep"), [seconds, 0, 0, 0])
        })
        .unwrap(),
    );
}

/// Records or clears the Darwin `(policy, priority)` assigned to `thread`.
pub(super) fn set_thread_scheduling(thread: u32, settings: Option<(u32, u32)>) {
    let mut all = thread_scheduling()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match settings {
        Some(settings) => all.insert(thread, settings),
        None => all.remove(&thread),
    };
}

/// Stores per-thread Darwin scheduling settings so apps read back what they configured.
fn thread_scheduling() -> &'static Mutex<HashMap<u32, (u32, u32)>> {
    static SETTINGS: OnceLock<Mutex<HashMap<u32, (u32, u32)>>> = OnceLock::new();
    SETTINGS.get_or_init(Default::default)
}

/// Converts the calling host thread's Linux policy and priority into Darwin numbers.
fn host_scheduling() -> (u32, u32) {
    let (mut policy, mut parameters) = (0, libc::sched_param { sched_priority: 0 });
    if unsafe { libc::pthread_getschedparam(libc::pthread_self(), &mut policy, &mut parameters) } != 0 {
        return (SCHED_OTHER, DEFAULT_PRIORITY);
    }
    let darwin = match policy {
        libc::SCHED_FIFO => SCHED_FIFO,
        libc::SCHED_RR => SCHED_RR,
        _ => return (SCHED_OTHER, DEFAULT_PRIORITY),
    };
    let priority = parameters.sched_priority.clamp(LINUX_MIN_PRIORITY, LINUX_MAX_PRIORITY) as u32;
    let span = (LINUX_MAX_PRIORITY - LINUX_MIN_PRIORITY) as u32;
    (
        darwin,
        PRIORITIES.start() + (priority - 1) * (PRIORITIES.end() - PRIORITIES.start()) / span,
    )
}

fn valid_scheduling(policy: u32, priority: u32) -> bool {
    DARWIN_POLICIES.contains(&policy) && PRIORITIES.contains(&priority)
}
