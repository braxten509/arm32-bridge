//! `UIDocument` change-count tracking, save tokens, and `NSUndoManager` observation.
//!
//! Used by `super::documents`. Uses `super::helpers`, `core_data::{collections, foundation,
//! string}`, `shared::{counted, properties}`, and `apple_objects::runtime`.
//!
//! Tracks signed edit offsets, the last saved offset on the active undo/redo branch, clear epochs,
//! built-in and custom subclass save tokens, and undo-manager notifications without double-counting
//! when an app also calls `updateChangeCount:` manually.
//!
//! Main parts, in order: constants and `ChangeState`, cleanup and undo-manager attachment,
//! Objective-C change-count and token handlers, and `capture_save_token`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

use super::super::helpers::get_id;
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const CHANGE_CLEARED: isize = 3;
const CHANGE_DONE: isize = 0;
const CHANGE_UNDONE: isize = 1;
const CHANGE_REDONE: isize = 2;
const MAX_TRACKED_TOKENS: usize = 64;
const BOOL_BYTE_MASK: usize = 0xFF;

const UNDO_GROUP_CLOSED_NOTICE: &str = "NSUndoManagerDidCloseUndoGroupNotification";
const UNDO_DID_UNDO_NOTICE: &str = "NSUndoManagerDidUndoChangeNotification";
const UNDO_DID_REDO_NOTICE: &str = "NSUndoManagerDidRedoChangeNotification";

static NEXT_TOKEN_ID: AtomicUsize = AtomicUsize::new(1);
static CHANGE_STATES: LazyLock<Mutex<HashMap<Id, ChangeState>>> = LazyLock::new(Mutex::default);

struct ChangeToken {
    /// Built-in numeric token identifier (`None` for custom subclass tokens).
    identifier: Option<i64>,
    /// Retained custom token object captured with a save (`0` for built-in numeric tokens).
    custom_object: Id,
    clear_epoch: u64,
    /// Edit offset when the token was captured, or `None` if a later `Done` discarded its branch.
    offset: Option<i64>,
}

struct ChangeState {
    offset: i64,
    /// Offset of the last persisted state on the current branch, or `None` if unreachable.
    saved_offset: Option<i64>,
    clear_epoch: u64,
    tokens: Vec<ChangeToken>,
    last_undo_done_serial: u64,
    manual_in_open_group: bool,
    manual_in_undo: bool,
    manual_in_redo: bool,
    updating_from_undo: bool,
}

impl Default for ChangeState {
    fn default() -> Self {
        Self {
            offset: 0,
            saved_offset: Some(0),
            clear_epoch: 0,
            tokens: Vec::new(),
            last_undo_done_serial: 0,
            manual_in_open_group: false,
            manual_in_undo: false,
            manual_in_redo: false,
            updating_from_undo: false,
        }
    }
}

pub(super) fn clean_up_document(document: Id) {
    foundation::forget_notification_observer(document);
    let removed = CHANGE_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&document);
    if let Some(state) = removed {
        for token in state.tokens {
            if token.custom_object != 0 {
                counted::release(token.custom_object);
            }
        }
    }
}

/// Captures the save token before `contentsForType:error:`, recording the edit mark even for custom
/// tokens returned by subclasses overriding `changeCountTokenForSaveOperation:`.
pub(super) fn capture_save_token(document: Id, operation: isize) -> Id {
    let token = runtime::send(document, "changeCountTokenForSaveOperation:", &[operation as usize]);
    if token == 0 {
        return 0;
    }
    counted::retain(token);
    let numeric = collections::is_number(token).then(|| collections::number_as_i64(token));
    let evicted = with_change_state(document, |state| {
        let already_recorded = numeric.is_some_and(|id| state.tokens.iter().any(|entry| entry.identifier == Some(id)));
        if already_recorded {
            return 0;
        }
        counted::retain(token);
        let entry = ChangeToken {
            identifier: None,
            custom_object: token,
            clear_epoch: state.clear_epoch,
            offset: Some(state.offset),
        };
        push_token(state, entry)
    });
    if evicted != 0 {
        counted::release(evicted);
    }
    token
}

pub(super) extern "C" fn document_undo_manager(this: Id, _: Sel) -> Id {
    let existing = get_id(this, "undoManager");
    if existing != 0 {
        return existing;
    }
    let class = runtime::class_named("NSUndoManager");
    if class == 0 {
        return 0;
    }
    let allocated = runtime::send(class, "alloc", &[]);
    let manager = runtime::send(allocated, "init", &[]);
    attach_undo_manager(this, manager);
    counted::release(manager);
    manager
}

pub(super) extern "C" fn document_set_undo_manager(this: Id, _: Sel, manager: Id) {
    attach_undo_manager(this, manager);
}

pub(super) extern "C" fn document_undo_group_closed(this: Id, _: Sel, note: Id) {
    let manager = runtime::send(note, "object", &[]);
    if manager == 0 || manager != get_id(this, "undoManager") {
        return;
    }
    if runtime::send(manager, "groupingLevel", &[]) != 0 {
        return;
    }
    let is_undoing = runtime::send(manager, "isUndoing", &[]) & BOOL_BYTE_MASK != 0;
    let is_redoing = runtime::send(manager, "isRedoing", &[]) & BOOL_BYTE_MASK != 0;
    if is_undoing || is_redoing {
        return;
    }
    let serial = property_get(manager, "undoDoneSerial").unwrap_or(0);
    let should_count = with_change_state(this, |state| {
        let already_counted = std::mem::take(&mut state.manual_in_open_group);
        let grew = serial != state.last_undo_done_serial;
        state.last_undo_done_serial = serial;
        grew && !already_counted
    });
    if should_count {
        send_undo_driven_change(this, CHANGE_DONE);
    }
}

pub(super) extern "C" fn document_did_undo(this: Id, _: Sel, note: Id) {
    let manager = runtime::send(note, "object", &[]);
    if manager == 0 || manager != get_id(this, "undoManager") {
        return;
    }
    let already_counted = with_change_state(this, |state| std::mem::take(&mut state.manual_in_undo));
    if !already_counted {
        send_undo_driven_change(this, CHANGE_UNDONE);
    }
}

pub(super) extern "C" fn document_did_redo(this: Id, _: Sel, note: Id) {
    let manager = runtime::send(note, "object", &[]);
    if manager == 0 || manager != get_id(this, "undoManager") {
        return;
    }
    let already_counted = with_change_state(this, |state| std::mem::take(&mut state.manual_in_redo));
    if !already_counted {
        send_undo_driven_change(this, CHANGE_REDONE);
    }
}

pub(super) extern "C" fn document_has_unsaved(this: Id, _: Sel) -> bool {
    with_change_state(this, |state| state.saved_offset != Some(state.offset))
}

pub(super) extern "C" fn document_update_change_count(this: Id, _: Sel, change: isize) {
    let manager = get_id(this, "undoManager");
    let (in_open_group, is_undoing, is_redoing) = if manager != 0 {
        (
            runtime::send(manager, "groupingLevel", &[]) != 0,
            runtime::send(manager, "isUndoing", &[]) & BOOL_BYTE_MASK != 0,
            runtime::send(manager, "isRedoing", &[]) & BOOL_BYTE_MASK != 0,
        )
    } else {
        (false, false, false)
    };
    with_change_state(this, |state| {
        let manual = !state.updating_from_undo;
        match change {
            CHANGE_CLEARED => {
                state.offset = 0;
                state.saved_offset = Some(0);
                state.clear_epoch = state.clear_epoch.wrapping_add(1);
                state.manual_in_open_group = false;
                state.manual_in_undo = false;
                state.manual_in_redo = false;
            }
            CHANGE_UNDONE => {
                if manual && is_undoing {
                    state.manual_in_undo = true;
                }
                state.offset = state.offset.saturating_sub(1);
            }
            CHANGE_REDONE => {
                if manual && is_redoing {
                    state.manual_in_redo = true;
                }
                state.offset = state.offset.saturating_add(1);
            }
            CHANGE_DONE => {
                if manual && in_open_group {
                    state.manual_in_open_group = true;
                }
                apply_forward_edit(state);
            }
            _ => {
                if manual && in_open_group {
                    state.manual_in_open_group = true;
                }
                apply_forward_edit(state);
            }
        }
    });
}

pub(super) extern "C" fn document_change_token(this: Id, _: Sel, _operation: isize) -> Id {
    let identifier = NEXT_TOKEN_ID.fetch_add(1, Ordering::Relaxed) as i64;
    let evicted = with_change_state(this, |state| {
        let token = ChangeToken {
            identifier: Some(identifier),
            custom_object: 0,
            clear_epoch: state.clear_epoch,
            offset: Some(state.offset),
        };
        push_token(state, token)
    });
    if evicted != 0 {
        counted::release(evicted);
    }
    counted::autorelease(collections::number_int(identifier))
}

pub(super) extern "C" fn document_update_with_token(this: Id, _: Sel, token: Id, _operation: isize) {
    if token == 0 {
        return;
    }
    let identifier = collections::is_number(token).then(|| collections::number_as_i64(token));
    let custom_candidates: Vec<Id> = with_change_state(this, |state| {
        if let Some(identifier) = identifier {
            if let Some(index) = state
                .tokens
                .iter()
                .position(|entry| entry.identifier == Some(identifier))
            {
                let recorded = state.tokens.remove(index);
                if recorded.clear_epoch == state.clear_epoch {
                    state.saved_offset = recorded.offset;
                }
                return Vec::new();
            }
        }
        if let Some(index) = state.tokens.iter().position(|entry| entry.custom_object == token) {
            let recorded = state.tokens.remove(index);
            if recorded.clear_epoch == state.clear_epoch {
                state.saved_offset = recorded.offset;
            }
            return vec![recorded.custom_object];
        }
        state
            .tokens
            .iter()
            .filter(|entry| entry.custom_object != 0)
            .map(|entry| {
                counted::retain(entry.custom_object);
                entry.custom_object
            })
            .collect()
    });
    if custom_candidates.len() == 1 && custom_candidates[0] == token {
        counted::release(custom_candidates[0]);
        return;
    }
    if custom_candidates.is_empty() && identifier.is_some() {
        return;
    }
    let mut matched_object = 0;
    for candidate in &custom_candidates {
        if runtime::send(*candidate, "isEqual:", &[token]) & BOOL_BYTE_MASK != 0 {
            matched_object = *candidate;
            break;
        }
    }
    let released = with_change_state(this, |state| {
        if matched_object != 0 {
            if let Some(index) = state
                .tokens
                .iter()
                .position(|entry| entry.custom_object == matched_object)
            {
                let recorded = state.tokens.remove(index);
                if recorded.clear_epoch == state.clear_epoch {
                    state.saved_offset = recorded.offset;
                }
                return recorded.custom_object;
            }
        } else if identifier.is_none() {
            state.saved_offset = Some(state.offset);
        }
        0
    });
    for candidate in custom_candidates {
        counted::release(candidate);
    }
    if released != 0 {
        counted::release(released);
    }
}

fn with_change_state<Answer>(document: Id, work: impl FnOnce(&mut ChangeState) -> Answer) -> Answer {
    let mut table = CHANGE_STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(table.entry(document).or_default())
}

fn push_token(state: &mut ChangeState, token: ChangeToken) -> Id {
    let evicted = if state.tokens.len() >= MAX_TRACKED_TOKENS {
        state.tokens.remove(0).custom_object
    } else {
        0
    };
    state.tokens.push(token);
    evicted
}

fn apply_forward_edit(state: &mut ChangeState) {
    // A new edit after undoing discards the redo branch, invalidating saved states or tokens ahead of us.
    if state.saved_offset.is_some_and(|saved| saved > state.offset) {
        state.saved_offset = None;
    }
    for token in &mut state.tokens {
        if token.offset.is_some_and(|recorded| recorded > state.offset) {
            token.offset = None;
        }
    }
    state.offset = state.offset.saturating_add(1);
}

fn attach_undo_manager(document: Id, manager: Id) {
    let old = get_id(document, "undoManager");
    if old == manager {
        return;
    }
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    if old != 0 && center != 0 {
        for notice in [UNDO_GROUP_CLOSED_NOTICE, UNDO_DID_UNDO_NOTICE, UNDO_DID_REDO_NOTICE] {
            let name = string::make(notice);
            runtime::send(center, "removeObserver:name:object:", &[document, name, old]);
            counted::release(name);
        }
    }
    property_set_object(document, "undoManager", manager);
    let serial = if manager != 0 {
        property_get(manager, "undoDoneSerial").unwrap_or(0)
    } else {
        0
    };
    with_change_state(document, |state| {
        state.last_undo_done_serial = serial;
        state.manual_in_open_group = false;
        state.manual_in_undo = false;
        state.manual_in_redo = false;
    });
    if manager != 0 && center != 0 {
        for (notice, selector) in [
            (UNDO_GROUP_CLOSED_NOTICE, "_gbDocumentUndoGroupClosed:"),
            (UNDO_DID_UNDO_NOTICE, "_gbDocumentDidUndo:"),
            (UNDO_DID_REDO_NOTICE, "_gbDocumentDidRedo:"),
        ] {
            let name = string::make(notice);
            runtime::send(
                center,
                "addObserver:selector:name:object:",
                &[document, runtime::sel(selector), name, manager],
            );
            counted::release(name);
        }
    }
}

fn send_undo_driven_change(document: Id, change: isize) {
    with_change_state(document, |state| state.updating_from_undo = true);
    runtime::send(document, "updateChangeCount:", &[change as usize]);
    with_change_state(document, |state| state.updating_from_undo = false);
}
