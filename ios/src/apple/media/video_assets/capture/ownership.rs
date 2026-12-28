//! Which `AVCaptureSession` has the camera, and which running ones wait to get it back.
//!
//! Used by `super::session` and `super::lens_facts`. Uses `super::session` to start and tell sessions,
//! `super::preview`, `super::sound_output` and `apple::shared::counted`'s weak references.
//!
//! A phone has one camera. A session that starts takes it from the one before, which is interrupted and
//! gets it back when the newer one stops.
//!
//! Main parts, in order: the holders, taking the camera and leaving it, and telling the sessions.

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::cameras::ask_app;
use super::{preview, session, sound_output};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// A running session: its number, and the session as a weak reference whose place stays the same.
struct Holder {
    number: u64,
    session: Box<Id>,
}

impl Holder {
    /// Held until the caller releases it; 0 once the session has ended.
    fn held(&self) -> Id {
        counted::load_weak_retained(&*self.session)
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        counted::store_weak(&mut *self.session, 0);
    }
}

struct Holders {
    owner: Option<Holder>,
    /// Those the camera was taken from, the latest last.
    waiting: Vec<Holder>,
}

static HOLDERS: Mutex<Holders> = Mutex::new(Holders {
    owner: None,
    waiting: Vec::new(),
});

fn holders() -> MutexGuard<'static, Holders> {
    HOLDERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The number of the session that has the camera.
pub(super) fn owner() -> Option<u64> {
    holders().owner.as_ref().map(|owner| owner.number)
}

/// The session of this number if it has the camera, held until the caller releases it.
pub(super) fn held_owner(number: u64) -> Option<Id> {
    let holders = holders();
    let owner = holders.owner.as_ref().filter(|owner| owner.number == number)?;
    Some(owner.held()).filter(|&session| session != 0)
}

// ----- Taking and leaving -----

/// Gives the camera to `session`; answers the one it was taken from, held until the caller releases it.
pub(super) fn take(number: u64, session: Id) -> Option<Id> {
    let mut entry = Holder {
        number,
        session: Box::new(0),
    };
    counted::store_weak(&mut *entry.session, session);
    let mut holders = holders();
    holders.waiting.retain(|waiting| waiting.number != number);
    let before = holders.owner.replace(entry)?;
    if before.number == number {
        return None;
    }
    let displaced = before.held();
    if displaced == 0 {
        return None;
    }
    holders.waiting.push(before);
    Some(displaced)
}

/// What became of the camera when a session stopped.
pub(super) struct Left {
    /// Whether it was the one with the camera.
    pub had_camera: bool,
    /// The session the camera goes back to, held until the caller releases it.
    pub next: Option<Id>,
}

/// Takes a session out, giving the camera back to the latest one still waiting.
pub(super) fn leave(number: u64) -> Left {
    let mut holders = holders();
    holders.waiting.retain(|waiting| waiting.number != number);
    let had_camera = holders.owner.as_ref().is_some_and(|owner| owner.number == number);
    let mut next = None;
    if had_camera {
        holders.owner = None;
        while let Some(waiting) = holders.waiting.pop() {
            let session = waiting.held();
            if session != 0 {
                holders.owner = Some(waiting);
                next = Some(session);
                break;
            }
        }
    }
    Left { had_camera, next }
}

// ----- Telling the sessions -----

/// Tells a session that a newer one has taken the camera.
pub(super) fn interrupt_for_another(session: Id) {
    /// `AVCaptureSessionInterruptionReasonVideoDeviceInUseByAnotherClient`.
    const IN_USE: i64 = 3;
    session::end_movies(session);
    let reason = collections::number_int(IN_USE);
    let info = collections::dictionary_from(&[(string::hand_out("AVCaptureSessionInterruptionReasonKey"), reason)]);
    session::post_later("AVCaptureSessionWasInterruptedNotification", session, info);
    counted::release(info);
}

/// Takes a session out of the camera's line, and starts the one that gets the camera back.
pub(super) fn leave_camera(number: u64) {
    let left = leave(number);
    if left.had_camera {
        ask_app("stop", &[&number.to_string()]);
    }
    if let Some(next) = left.next {
        session::run_camera(next);
        preview::refresh(next);
        sound_output::refresh(next);
        session::post_later("AVCaptureSessionInterruptionEndedNotification", next, 0);
        counted::release(next);
    }
}
