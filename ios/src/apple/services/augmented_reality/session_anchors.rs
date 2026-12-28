//! The anchors a session holds: copies of its own, which change only by being replaced.
//!
//! Used by `session`, `session_news` and `view_parts`. Uses `anchors`.
//!
//! A session keeps a copy of each anchor added to it, so that the same anchor can be in two sessions and
//! a frame or a message on its way keeps what it showed. An anchor is known by its identifier.
//!
//! Main parts, in order: an owned anchor, the lists of a session, and adding, removing and moving.

use std::sync::Arc;

use super::session::with_state;
use super::vectors::{self, Matrix};
use super::{anchors, object_of};
use crate::apple_objects::runtime::{self, Id};

/// The bytes of an anchor's identifier.
pub(super) type Name = [u8; 16];

/// One of a session's own anchors, let go of with the last list that names it.
pub(super) struct Owned {
    pub object: Id,
    name: Name,
}

impl Drop for Owned {
    fn drop(&mut self) {
        runtime::send(self.object, "release", &[]);
    }
}

/// Lists share an owned anchor. The last share may not be dropped under a lock, as that sends a message.
pub(super) type Anchor = Arc<Owned>;

/// A session's anchors: those its frames show, and what the next frame brings.
#[derive(Default)]
pub(super) struct Lists {
    pub shown: Vec<Anchor>,
    pub added: Vec<Anchor>,
    pub moved: Vec<Anchor>,
    /// Taken out of `shown` and not told of yet.
    pub removed: Vec<Anchor>,
}

pub(super) fn name_of(anchor: Id) -> Name {
    let mut name = [0; 16];
    let identifier = runtime::send(anchor, "identifier", &[]);
    if identifier != 0 {
        runtime::send(identifier, "getUUIDBytes:", &[name.as_mut_ptr() as usize]);
    }
    name
}

/// A copy of `anchor` for a session to keep, made as ARKit makes its own, through `initWithAnchor:`.
fn own(anchor: Id, session: Id) -> Anchor {
    let copy = runtime::send(anchor, "copyWithZone:", &[0]);
    anchors::join(copy, object_of(session, "identifier"));
    Arc::new(Owned {
        object: copy,
        name: name_of(copy),
    })
}

fn has(list: &[Anchor], name: Name) -> bool {
    list.iter().any(|anchor| anchor.name == name)
}

fn take_out(list: &mut Vec<Anchor>, name: Name) -> Option<Anchor> {
    let place = list.iter().position(|anchor| anchor.name == name)?;
    Some(list.remove(place))
}

pub(super) fn add(session: Id, anchor: Id) {
    let copy = own(anchor, session);
    // What is not kept is dropped once the lock is free again.
    let unkept = with_state(session, |state| {
        let lists = &mut state.anchors;
        if has(&lists.shown, copy.name) || has(&lists.added, copy.name) {
            return Some(copy);
        }
        lists.added.push(copy);
        None
    });
    drop(unkept);
}

pub(super) fn remove(session: Id, anchor: Id) {
    let name = name_of(anchor);
    let unshown = with_state(session, |state| {
        let lists = &mut state.anchors;
        // No frame has shown a new one, so nobody hears of its end.
        if let Some(anchor) = take_out(&mut lists.added, name) {
            return Some(anchor);
        }
        if let Some(anchor) = take_out(&mut lists.shown, name) {
            lists.removed.push(anchor);
        }
        None
    });
    drop(unshown);
}

/// Every anchor goes, as a run that removes them asks.
pub(super) fn remove_all(lists: &mut Lists) -> Vec<Anchor> {
    lists.removed.append(&mut lists.shown);
    // Handed back to be dropped once the lock is free.
    let mut unshown = std::mem::take(&mut lists.added);
    unshown.append(&mut lists.moved);
    unshown
}

/// Gives every anchor a copy in its new place, so that the anchors stay where they are in the room.
pub(super) fn move_all(session: Id, back: &Matrix) {
    let held = with_state(session, |state| {
        let lists = &state.anchors;
        lists.shown.iter().chain(&lists.added).cloned().collect::<Vec<_>>()
    });
    let copies: Vec<(Anchor, Anchor)> = held
        .unwrap_or_default()
        .into_iter()
        .map(|old| {
            let copy = own(old.object, session);
            anchors::move_to(copy.object, vectors::multiply(back, &anchors::transform_of(old.object)));
            (old, copy)
        })
        .collect();
    with_state(session, |state| {
        let lists = &mut state.anchors;
        for (old, copy) in &copies {
            for place in lists.shown.iter_mut().filter(|place| Arc::ptr_eq(place, old)) {
                *place = copy.clone();
                lists.moved.retain(|moved| moved.name != copy.name);
                lists.moved.push(copy.clone());
            }
            for place in lists.added.iter_mut().filter(|place| Arc::ptr_eq(place, old)) {
                *place = copy.clone();
            }
        }
    });
    drop(copies);
}

// ----- A frame's turn -----

/// What a frame being made will show, and what it will tell of.
pub(super) struct Turn {
    added: Vec<Anchor>,
    moved: Vec<Anchor>,
    removed: Vec<Anchor>,
    showing: Vec<Anchor>,
}

impl Turn {
    pub(super) fn begin(lists: &Lists) -> Turn {
        Turn {
            added: lists.added.clone(),
            moved: lists.moved.clone(),
            removed: lists.removed.clone(),
            showing: lists.shown.iter().chain(&lists.added).cloned().collect(),
        }
    }

    pub(super) fn objects(&self) -> Vec<Id> {
        self.showing.iter().map(|anchor| anchor.object).collect()
    }

    /// The frame is out: what it brought is shown from now on. Answers what to tell, added, moved, removed.
    pub(super) fn finish(&self, lists: &mut Lists) -> [Vec<Anchor>; 3] {
        let still = |list: &mut Vec<Anchor>, taken: &[Anchor]| {
            let mut found = Vec::new();
            list.retain(|anchor| {
                let part = taken.iter().any(|one| Arc::ptr_eq(one, anchor));
                if part {
                    found.push(anchor.clone());
                }
                !part
            });
            found
        };
        let added = still(&mut lists.added, &self.added);
        lists.shown.extend(added.iter().cloned());
        let moved = still(&mut lists.moved, &self.moved);
        let removed = still(&mut lists.removed, &self.removed);
        [added, moved, removed]
    }
}
