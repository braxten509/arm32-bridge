//! Background worker scheduling and completion tracking for `MTL4CompilerTask`.
//!
//! Used by `super::compiler` so every Metal 4 asynchronous compiler method returns immediately
//! while compilation runs on the shared dispatch worker pool.
//!
//! Uses `crate::apple::shared::{counted, done_blocks, object, properties}` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `CompilerTaskState`, `register`, `run_task`, descriptor snapshot helpers,
//! and Objective-C `MTL4CompilerTask` handlers.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use super::super::define_metal_class;
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, done_blocks, properties};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MTL4CompilerTaskStatusCreating` and `MTL4CompilerTaskStatusFinished`.
const TASK_CREATING: isize = 1;
const TASK_FINISHED: isize = 3;

struct CompilerTaskState {
    finished: Mutex<bool>,
    signal: Condvar,
}

static COMPILER_TASKS: Mutex<Option<HashMap<Id, Arc<CompilerTaskState>>>> = Mutex::new(None);

/// Registers the `MTL4CompilerTask` Objective-C class.
pub(super) fn register() {
    let task = define_metal_class("MTL4CompilerTask", "NSObject", &["MTL4CompilerTask"]);
    methods(
        task,
        &[
            ("compiler", task_compiler as usize),
            ("status", task_status as usize),
            ("waitUntilCompleted", task_wait as usize),
        ],
    );
}

/// Deep-copies a descriptor on the calling thread so later mutations cannot race with workers.
pub(super) fn snapshot_descriptor(descriptor: Id) -> Id {
    if descriptor == 0 {
        0
    } else {
        runtime::send(descriptor, "copy", &[])
    }
}

/// Retains a non-nil Objective-C object for transfer to a worker closure.
pub(super) fn retain_optional(object: Id) -> Id {
    if object == 0 {
        0
    } else {
        counted::retain(object)
    }
}

/// Releases a non-nil Objective-C object owned by a worker closure.
pub(super) fn release_optional(object: Id) {
    if object != 0 {
        counted::release(object);
    }
}

/// Runs compilation on a background dispatch worker and returns a live `MTL4CompilerTask`.
pub(super) fn run_task(compiler: Id, completion: usize, work: impl FnOnce(*mut Id) -> Id + Send + 'static) -> Id {
    let task_object = runtime::alloc_instance(runtime::class_named("MTL4CompilerTask"));
    let state = Arc::new(CompilerTaskState {
        finished: Mutex::new(false),
        signal: Condvar::new(),
    });
    COMPILER_TASKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(task_object, Arc::clone(&state));
    counted::track(task_object, |dead| {
        if let Some(tasks) = COMPILER_TASKS.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            tasks.remove(&dead);
        }
    });
    properties::property_set_object(task_object, "compiler", compiler);
    let done = done_blocks::DoneBlock::new(completion, &[]);
    let retained_task = counted::retain(task_object);
    done_blocks::run(0, move || {
        let mut error = 0;
        let made = work(&mut error);
        let mut finished = state.finished.lock().unwrap_or_else(PoisonError::into_inner);
        *finished = true;
        drop(finished);
        state.signal.notify_all();
        if let Some(done) = done {
            done.give(&[made, error]);
        }
        release_optional(made);
        counted::release(retained_task);
    });
    counted::autorelease(task_object)
}

extern "C" fn task_compiler(this: Id, _: Sel) -> Id {
    properties::property_get(this, "compiler").unwrap_or(0) as Id
}

fn task_state(task_object: Id) -> Option<Arc<CompilerTaskState>> {
    COMPILER_TASKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|tasks| tasks.get(&task_object).cloned())
}

extern "C" fn task_status(this: Id, _: Sel) -> isize {
    let Some(state) = task_state(this) else {
        return TASK_FINISHED;
    };
    if *state.finished.lock().unwrap_or_else(PoisonError::into_inner) {
        TASK_FINISHED
    } else {
        TASK_CREATING
    }
}

extern "C" fn task_wait(this: Id, _: Sel) {
    let Some(state) = task_state(this) else {
        return;
    };
    let finished = state.finished.lock().unwrap_or_else(PoisonError::into_inner);
    drop(
        state
            .signal
            .wait_while(finished, |done| !*done)
            .unwrap_or_else(PoisonError::into_inner),
    );
}
