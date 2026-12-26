//! Thread priorities with Darwin's numbers: scheduling policies and the range of priorities.
//!
//! Used by `super::register`, `super::lifecycle` (threads that ask for real-time priority) and
//! `super::threads_tests`. Uses the system's scheduling calls and `crate::loader::symbols`.
//!
//! Android keeps real-time priority from apps, so a thread that asks for it is told yes and goes
//! on at normal priority. A normal thread always answers Darwin's usual priority.
//!
//! Main parts, in order: the policy numbers and priorities, `register`, and the entry points.

use crate::loader::symbols::Registry;

extern "C" {
    pub(super) fn pthread_attr_setschedpolicy(attr: *mut libc::pthread_attr_t, policy: i32) -> i32;
}

const APPLE_SCHED_OTHER: i32 = 1;
const APPLE_SCHED_RR: i32 = 2;
const APPLE_SCHED_FIFO: i32 = 4;
pub(super) const HOST_SCHED_OTHER: i32 = 0;

const NORMAL_PRIORITY: i32 = 31;
const LOWEST_PRIORITY: i32 = 15;
const HIGHEST_PRIORITY: i32 = 47;

pub(super) fn register(registry: &mut Registry) {
    registry.function("pthread_attr_setschedpolicy", attributes_set_schedule_policy as usize);
    registry.function("pthread_setschedparam", set_scheduling as usize);
    registry.function("pthread_getschedparam", get_scheduling as usize);
    registry.function("sched_get_priority_min", lowest_priority as usize);
    registry.function("sched_get_priority_max", highest_priority as usize);
}

fn host_policy(apple: i32) -> Option<i32> {
    match apple {
        APPLE_SCHED_OTHER => Some(HOST_SCHED_OTHER),
        APPLE_SCHED_RR => Some(libc::SCHED_RR),
        APPLE_SCHED_FIFO => Some(libc::SCHED_FIFO),
        _ => None,
    }
}

pub(super) extern "C" fn attributes_set_schedule_policy(
    attributes: *mut libc::pthread_attr_t,
    apple_policy: i32,
) -> i32 {
    match host_policy(apple_policy) {
        Some(policy) => unsafe { pthread_attr_setschedpolicy(attributes, policy) },
        None => libc::EINVAL,
    }
}

extern "C" fn set_scheduling(thread: libc::pthread_t, policy: i32, wanted: *const libc::sched_param) -> i32 {
    let (Some(policy), Some(&wanted)) = (host_policy(policy), unsafe { wanted.as_ref() }) else {
        return libc::EINVAL;
    };
    let priority = match policy {
        HOST_SCHED_OTHER => 0,
        _ => wanted.sched_priority.clamp(1, HIGHEST_PRIORITY),
    };
    let priority = libc::sched_param {
        sched_priority: priority,
    };
    match unsafe { libc::pthread_setschedparam(thread, policy, &priority) } {
        libc::EPERM => 0,
        result => result,
    }
}

extern "C" fn get_scheduling(thread: libc::pthread_t, policy: *mut i32, priority: *mut libc::sched_param) -> i32 {
    let mut host = 0;
    let mut current = libc::sched_param { sched_priority: 0 };
    let result = unsafe { libc::pthread_getschedparam(thread, &mut host, &mut current) };
    if result != 0 {
        return result;
    }
    let (apple, value) = match host {
        libc::SCHED_RR => (APPLE_SCHED_RR, current.sched_priority),
        libc::SCHED_FIFO => (APPLE_SCHED_FIFO, current.sched_priority),
        _ => (APPLE_SCHED_OTHER, NORMAL_PRIORITY),
    };
    unsafe {
        policy.write(apple);
        (*priority).sched_priority = value;
    }
    0
}

extern "C" fn lowest_priority(_policy: i32) -> i32 {
    LOWEST_PRIORITY
}

extern "C" fn highest_priority(_policy: i32) -> i32 {
    HIGHEST_PRIORITY
}
