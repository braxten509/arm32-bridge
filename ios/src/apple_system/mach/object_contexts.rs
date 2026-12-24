//! The game's own pointer on a dispatch object (`dispatch_set_context`) and the finalizer for it.
//!
//! Used by `super::{queue_records, queue_functions, register}` and `crate::apple_system::sources`. Uses
//! `super::{queue_records, queue_functions}` and `crate::loader::symbols`.
//!
//! Groups and semaphores are never freed, so their finalizers never run.
//!
//! Main parts, in order: `Attached` and the table, `register`, `finalize`, and the C entry points.

use super::{queue_functions, queue_records};
use crate::loader::symbols::Registry;
use std::collections::HashMap;
use std::sync::Mutex;

/// What the game attached to one object.
#[derive(Clone, Copy, Default)]
struct Attached {
    context: usize,
    finalizer: usize,
}

static ATTACHED: Mutex<Option<HashMap<usize, Attached>>> = Mutex::new(None);

/// Registers the context and finalizer functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_set_context", set_context as usize);
    registry.function("dispatch_get_context", get_context as usize);
    registry.function("dispatch_set_finalizer_f", set_finalizer as usize);
}

/// The object is gone: its finalizer gets the context, on `queue` (NULL: the default global queue).
pub(crate) fn finalize(object: usize, queue: usize) {
    let removed = ATTACHED
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|table| table.remove(&object));
    let Some(Attached { context, finalizer }) = removed else {
        return;
    };
    // libdispatch calls no finalizer for a NULL context.
    if context != 0 && finalizer != 0 {
        let queue = if queue == 0 {
            queue_records::dispatch_get_global_queue(0, 0)
        } else {
            queue
        };
        queue_functions::send_function(queue, context, finalizer);
    }
}

pub(super) extern "C" fn get_context(object: usize) -> usize {
    ATTACHED
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&object))
        .map_or(0, |attached| attached.context)
}

extern "C" fn set_context(object: usize, context: usize) {
    change(object, |attached| attached.context = context);
}

extern "C" fn set_finalizer(object: usize, finalizer: usize) {
    change(object, |attached| attached.finalizer = finalizer);
}

/// Global queues take neither, as in libdispatch.
fn change(object: usize, set: impl FnOnce(&mut Attached)) {
    if object != 0 && !queue_records::is_global(object) {
        let mut table = ATTACHED.lock().unwrap();
        set(table.get_or_insert_with(Default::default).entry(object).or_default());
    }
}
