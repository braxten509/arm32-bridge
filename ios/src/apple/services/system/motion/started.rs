//! What each motion manager has started, also while the permission or the first count is still awaited.
//!
//! Used by `super::phone`. Uses `super::answers`, whose handlers can be cancelled.
//!
//! Main parts, in order: what is kept, then beginning and ending.

use std::sync::{Mutex, MutexGuard};

use super::answers::Handler;
use crate::apple_objects::runtime::Id;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Steps,
    Events,
    Counter,
    Activity,
    Heights,
}

static STARTED: Mutex<Vec<(Kind, Id, Handler)>> = Mutex::new(Vec::new());

fn started() -> MutexGuard<'static, Vec<(Kind, Id, Handler)>> {
    STARTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Notes a start, which takes the place of the manager's earlier one of this kind.
pub(super) fn begin(kind: Kind, manager: Id, handler: &Handler) {
    end(kind, manager);
    started().push((kind, manager, handler.clone()));
}

/// Cancels a manager's start of this kind: what is pending does not begin, what is queued is not told.
pub(super) fn end(kind: Kind, manager: Id) {
    let ended: Vec<(Kind, Id, Handler)> = {
        let mut started = started();
        let (ended, kept) = std::mem::take(&mut *started)
            .into_iter()
            .partition(|&(one, of, _)| one == kind && of == manager);
        *started = kept;
        ended
    };
    // Let go outside the lock: the game's block goes with it.
    ended.iter().for_each(|(_, _, handler)| handler.cancel());
}
