//! `NSObject` `performSelector` scheduling variants and delayed-perform cancellation.
//!
//! Used by `super::{register, perform_tests, timer_tests}` and game fixes querying
//! [`perform_pending`]. Uses `super::{loop_core, thread, timer, timer_bridge}`, `crate::apple::core_data::{
//! collections, string}`, `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: delayed-perform registry, public `perform_pending`, `register`, and
//! `NSObject` Objective-C perform and cancellation method handlers.

use std::sync::{Arc, Condvar, Mutex};

use super::loop_core::{current_loop, is_main_thread, loop_of, message, post, post_to, run_loop_of_thread};
use super::timer::{make_timer, schedule, timer};
use super::timer_bridge::invalidate_timer_if;
use super::{thread, DEFAULT_MODE};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::translator_link::waiting;

static DELAYED: Mutex<Vec<Id>> = Mutex::new(Vec::new());

/// Reports whether a delayed perform of `selector` on `target` is still waiting to fire.
pub fn perform_pending(target: Id, selector: Sel) -> bool {
    DELAYED.lock().unwrap().iter().any(|&item| {
        let state = timer(item);
        state.valid && state.target == target && state.selector == selector
    })
}

/// Attaches `performSelector*` and `cancelPreviousPerformRequests*` methods onto `NSObject`.
pub(super) fn register() {
    let object = runtime::class_named("NSObject");
    methods(
        object,
        &[
            (
                "performSelectorOnMainThread:withObject:waitUntilDone:",
                perform_on_main as usize,
            ),
            (
                "performSelectorOnMainThread:withObject:waitUntilDone:modes:",
                perform_on_main_modes as usize,
            ),
            (
                "performSelector:onThread:withObject:waitUntilDone:",
                perform_on_thread as usize,
            ),
            (
                "performSelector:onThread:withObject:waitUntilDone:modes:",
                perform_on_thread_modes as usize,
            ),
            ("performSelector:withObject:afterDelay:", perform_after_delay as usize),
            (
                "performSelector:withObject:afterDelay:inModes:",
                perform_after_delay_modes as usize,
            ),
            (
                "performSelectorInBackground:withObject:",
                perform_in_background as usize,
            ),
        ],
    );
    class_methods(
        object,
        &[
            (
                "cancelPreviousPerformRequestsWithTarget:",
                cancel_previous_requests as usize,
            ),
            (
                "cancelPreviousPerformRequestsWithTarget:selector:object:",
                cancel_previous_matching as usize,
            ),
        ],
    );
}

pub(super) extern "C" fn perform_after_delay(this: Id, _: Sel, selector: Sel, argument: Id, delay: f64) {
    perform_after_delay_in(this, selector, argument, delay, &[DEFAULT_MODE.to_string()]);
}

/// `+[NSObject cancelPreviousPerformRequestsWithTarget:selector:object:]`.
pub(super) extern "C" fn cancel_previous_matching(_class: Class, _: Sel, target: Id, selector: Sel, argument: Id) {
    cancel_delayed(|entry_target, entry_selector, info| {
        entry_target == target && entry_selector == selector && objects_equal(info, argument)
    });
}

fn perform_on_main_in(this: Id, selector: Sel, argument: Id, wait: u8, modes: Option<Vec<String>>) {
    if is_main_thread() && wait != 0 {
        let name = lock().sel_name(selector);
        runtime::send(this, &name, &[argument]);
        return;
    }
    if wait != 0 {
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        post(message(this, selector, argument, Some(done.clone()), modes));
        wait_until_done(&done);
    } else {
        post(message(this, selector, argument, None, modes));
    }
}

fn perform_on_thread_in(
    this: Id,
    selector: Sel,
    thread_object: Id,
    argument: Id,
    wait: u8,
    modes: Option<Vec<String>>,
) {
    let here = thread::thread_current(0, 0);
    let thread_object = if thread_object == 0 {
        thread::thread_main(0, 0)
    } else {
        thread_object
    };
    if thread_object == here && wait != 0 {
        let name = lock().sel_name(selector);
        runtime::send(this, &name, &[argument]);
        return;
    }
    let run_loop = loop_of(run_loop_of_thread(thread_object));
    let done = (wait != 0).then(|| Arc::new((Mutex::new(false), Condvar::new())));
    post_to(run_loop, message(this, selector, argument, done.clone(), modes));
    if let Some(done) = done {
        wait_until_done(&done);
    }
}

fn wait_until_done(done: &(Mutex<bool>, Condvar)) {
    waiting(|| {
        let mut finished = done.0.lock().unwrap();
        while !*finished {
            finished = done.1.wait(finished).unwrap();
        }
    });
}

/// Converts a `modes:` `NSArray` argument (`nil` or empty returns `None` and performs nothing).
fn named_modes(modes: Id) -> Option<Vec<String>> {
    let names: Vec<String> = if modes == 0 {
        Vec::new()
    } else {
        collections::array_items(modes).into_iter().map(string::get).collect()
    };
    (!names.is_empty()).then_some(names)
}

fn perform_after_delay_in(this: Id, selector: Sel, argument: Id, delay: f64, modes: &[String]) {
    let object = make_timer(runtime::class_named("NSTimer"), delay, this, selector, argument, false);
    timer(object).pass_argument = true;
    {
        let mut delayed = DELAYED.lock().unwrap();
        // Those that are over are cleared away each time the list would have to grow.
        if delayed.len() == delayed.capacity() {
            delayed.retain(|&item| timer(item).valid);
        }
        delayed.push(object);
    }
    for mode in modes {
        schedule(object, current_loop(), mode);
    }
    // The modes hold it now; `DELAYED` only names it, which keeps its memory.
    counted::release(object);
}

/// Cancels delayed performs matching `predicate` outside timer locks so `-isEqual:` can re-enter.
/// Their timers are invalidated, which lets go of the target and argument at once.
fn cancel_delayed(predicate: impl Fn(Id, Sel, Id) -> bool) {
    let delayed = DELAYED.lock().unwrap().clone();
    let waiting_items: Vec<(Id, Id, Sel, Id)> = delayed
        .into_iter()
        .filter_map(|object| {
            let state = timer(object);
            state
                .valid
                .then_some((object, state.target, state.selector, state.user_info))
        })
        .collect();
    for (object, target, selector, info) in waiting_items {
        if predicate(target, selector, info) {
            invalidate_timer_if(object, |state| {
                state.valid && state.target == target && state.selector == selector && state.user_info == info
            });
        }
    }
}

fn objects_equal(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) & 0xFF != 0)
}

extern "C" fn perform_on_main(this: Id, _: Sel, selector: Sel, argument: Id, wait: u8) {
    perform_on_main_in(this, selector, argument, wait, None);
}

extern "C" fn perform_on_main_modes(this: Id, _: Sel, selector: Sel, argument: Id, wait: u8, modes: Id) {
    if let Some(modes) = named_modes(modes) {
        perform_on_main_in(this, selector, argument, wait, Some(modes));
    }
}

extern "C" fn perform_on_thread(this: Id, _: Sel, selector: Sel, thread_object: Id, argument: Id, wait: u8) {
    perform_on_thread_in(this, selector, thread_object, argument, wait, None);
}

extern "C" fn perform_on_thread_modes(
    this: Id,
    _: Sel,
    selector: Sel,
    thread_object: Id,
    argument: Id,
    wait: u8,
    modes: Id,
) {
    if let Some(modes) = named_modes(modes) {
        perform_on_thread_in(this, selector, thread_object, argument, wait, Some(modes));
    }
}

extern "C" fn perform_after_delay_modes(this: Id, _: Sel, selector: Sel, argument: Id, delay: f64, modes: Id) {
    if let Some(modes) = named_modes(modes) {
        perform_after_delay_in(this, selector, argument, delay, &modes);
    }
}

extern "C" fn perform_in_background(this: Id, _: Sel, selector: Sel, argument: Id) {
    thread::spawn(
        thread::new_thread(this, selector, argument),
        this,
        selector,
        argument,
        "performSelectorInBackground",
    );
}

extern "C" fn cancel_previous_requests(_class: Class, _: Sel, target: Id) {
    cancel_delayed(|entry_target, _, _| entry_target == target);
}
