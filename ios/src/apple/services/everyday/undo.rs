//! `NSUndoManager`: what an app has to do to take changes back, and to do them again.
//!
//! Used by `super::register`. Uses `crate::apple::shared` and `crate::apple_system::mach`.
//!
//! Changes made in one turn of the app's loop belong together on an iPhone (`groupsByEvent`). Here a
//! group is what lies between `beginUndoGrouping` and `endUndoGrouping`, or else one change.
//!
//! Main parts, in order: the steps, `register`, recording, taking back, and the questions.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::{collections, foundation, string};
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const INSTANCE_SIZE: usize = 8;
/// What stands in for a target while its next message is caught.
const CATCHER: &str = "GamebridgeUndoCatcher";
const CHECKPOINT_NOTIFICATION: &str = "NSUndoManagerCheckpointNotification";
const DID_OPEN_GROUP_NOTIFICATION: &str = "NSUndoManagerDidOpenUndoGroupNotification";
const WILL_CLOSE_GROUP_NOTIFICATION: &str = "NSUndoManagerWillCloseUndoGroupNotification";
const DID_CLOSE_GROUP_NOTIFICATION: &str = "NSUndoManagerDidCloseUndoGroupNotification";
const WILL_UNDO_NOTIFICATION: &str = "NSUndoManagerWillUndoChangeNotification";
const DID_UNDO_NOTIFICATION: &str = "NSUndoManagerDidUndoChangeNotification";
const WILL_REDO_NOTIFICATION: &str = "NSUndoManagerWillRedoChangeNotification";
const DID_REDO_NOTIFICATION: &str = "NSUndoManagerDidRedoChangeNotification";
const GROUP_IS_DISCARDABLE_KEY: &str = "NSUndoManagerGroupIsDiscardableKey";

/// One thing to do. The target is not held; the object handed to it is.
enum Step {
    Message {
        target: Id,
        selector: Sel,
        object: Id,
    },
    Block {
        target: Id,
        block: usize,
    },
    /// Any message, as `prepareWithInvocationTarget:` caught it.
    Caught {
        target: Id,
        message: Id,
    },
}

#[derive(Default)]
struct Group {
    steps: Vec<Step>,
    name: String,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Doing {
    #[default]
    Nothing,
    Undo,
    Redo,
}

#[derive(Default)]
struct Manager {
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// Groups begun and not yet ended; an inner one becomes part of the outer one.
    open: Vec<Group>,
    doing: Doing,
    disabled: usize,
}

static MANAGERS: Mutex<Option<HashMap<Id, Manager>>> = Mutex::new(None);

impl Drop for Step {
    fn drop(&mut self) {
        match *self {
            Step::Message { object, .. } => counted::release(object),
            Step::Block { block, .. } => block_release(block as *mut BlockHeader),
            Step::Caught { message, .. } => counted::release(message),
        }
    }
}

impl Manager {
    /// The list a finished group belongs to now.
    fn list(&mut self) -> &mut Vec<Group> {
        if self.doing == Doing::Undo {
            &mut self.redo
        } else {
            &mut self.undo
        }
    }

    /// Adds a finished group and gives back the oldest one if there are now more than `limit` (0: any number).
    fn add(&mut self, group: Group, limit: usize) -> Option<Group> {
        if group.steps.is_empty() {
            return None;
        }
        let list = self.list();
        list.push(group);
        (limit > 0 && list.len() > limit).then(|| list.remove(0))
    }
}

impl Step {
    fn target(&self) -> Id {
        match *self {
            Step::Message { target, .. } | Step::Block { target, .. } | Step::Caught { target, .. } => target,
        }
    }

    fn run(&self) {
        match *self {
            Step::Message {
                target,
                selector,
                object,
            } => {
                let name = runtime::lock().sel_name(selector);
                runtime::send(target, &name, &[object]);
            }
            Step::Block { target, block } => {
                // SAFETY: the handler of `registerUndoWithTarget:handler:` takes the target.
                let invoke: extern "C" fn(usize, Id) =
                    unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
                invoke(block, target);
            }
            Step::Caught { target, message } => {
                runtime::send(message, "invokeWithTarget:", &[target]);
            }
        }
    }
}

fn with<Answer>(this: Id, work: impl FnOnce(&mut Manager) -> Answer) -> Answer {
    let mut all = MANAGERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(all.get_or_insert_with(HashMap::new).entry(this).or_default())
}

pub(super) fn register() {
    let class = define_class("NSUndoManager", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("registerUndoWithTarget:selector:object:", record_message as usize),
            ("registerUndoWithTarget:handler:", record_block as usize),
            ("prepareWithInvocationTarget:", prepare as usize),
            ("beginUndoGrouping", begin as usize),
            ("endUndoGrouping", end as usize),
            ("undo", undo as usize),
            ("undoNestedGroup", undo_nested as usize),
            ("redo", redo as usize),
            ("canUndo", can_undo as usize),
            ("canRedo", can_redo as usize),
            ("isUndoing", is_undoing as usize),
            ("isRedoing", is_redoing as usize),
            ("groupingLevel", level as usize),
            ("removeAllActions", forget_all as usize),
            ("removeAllActionsWithTarget:", forget_target as usize),
            ("enableUndoRegistration", enable as usize),
            ("disableUndoRegistration", disable as usize),
            ("isUndoRegistrationEnabled", is_enabled as usize),
            ("setActionName:", set_name as usize),
            ("undoActionName", undo_name as usize),
            ("redoActionName", redo_name as usize),
            ("undoMenuItemTitle", undo_title as usize),
            ("redoMenuItemTitle", redo_title as usize),
            ("levelsOfUndo", most as usize),
            ("setLevelsOfUndo:", set_most as usize),
            ("groupsByEvent", by_event as usize),
            ("setGroupsByEvent:", set_by_event as usize),
            ("setRunLoopModes:", stubs::ignore_object as usize),
        ],
    );
    let catcher = define_class(CATCHER, "NSProxy", INSTANCE_SIZE);
    methods(
        catcher,
        &[
            ("methodSignatureForSelector:", caught_signature as usize),
            ("forwardInvocation:", catch as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        let gone = MANAGERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|all| all.remove(&object));
        drop(gone);
    });
}

define_property!(most, set_most, "undoLevels", isize, 0);
define_property!(by_event, set_by_event, "undoByEvent", bool, true);

fn limit(this: Id) -> usize {
    usize::try_from(most(this, 0)).unwrap_or(0)
}

fn post_notice(this: Id, name: &str, with_discardable: bool) {
    if with_discardable {
        let key = string::make(GROUP_IS_DISCARDABLE_KEY);
        let value = collections::number_bool(false);
        let info = collections::dictionary_from(&[(key, value)]);
        foundation::post(name, this, info);
        counted::release(info);
        counted::release(key);
    } else {
        foundation::post(name, this, 0);
    }
}

fn bump_done_serial(this: Id) {
    let next = property_get(this, "undoDoneSerial").unwrap_or(0).wrapping_add(1);
    property_set(this, "undoDoneSerial", next);
}

/// Puts a step where it belongs: into the open group, or as a group of its own.
fn record(this: Id, step: Step) {
    let limit = limit(this);
    // Dropped after the lock is gone: letting go of an object can run the game's code.
    let mut dropped = Vec::new();
    let implicit_group = with(this, |manager| {
        if manager.disabled > 0 {
            dropped.push(Group {
                steps: vec![step],
                ..Default::default()
            });
            return None;
        }
        if manager.doing == Doing::Nothing {
            // Something new was done, so what was taken back can't be done again.
            dropped.append(&mut manager.redo);
        }
        if let Some(group) = manager.open.last_mut() {
            group.steps.push(step);
            return None;
        }
        Some(Group {
            steps: vec![step],
            ..Default::default()
        })
    });
    drop(dropped);
    if let Some(group) = implicit_group {
        post_notice(this, DID_OPEN_GROUP_NOTIFICATION, false);
        post_notice(this, CHECKPOINT_NOTIFICATION, false);
        post_notice(this, WILL_CLOSE_GROUP_NOTIFICATION, true);
        let (evicted, recorded_done) = with(this, |manager| {
            let is_done = manager.doing == Doing::Nothing && !group.steps.is_empty();
            (manager.add(group, limit), is_done)
        });
        drop(evicted);
        if recorded_done {
            bump_done_serial(this);
        }
        post_notice(this, DID_CLOSE_GROUP_NOTIFICATION, true);
    }
}

extern "C" fn record_message(this: Id, _: Sel, target: Id, selector: Sel, object: Id) {
    counted::keep(object);
    note_named(target);
    record(
        this,
        Step::Message {
            target,
            selector,
            object,
        },
    );
}

extern "C" fn record_block(this: Id, _: Sel, target: Id, block: usize) {
    note_named(target);
    if block == 0 {
        return;
    }
    let block = block_copy(block as *mut BlockHeader) as usize;
    record(this, Step::Block { target, block });
}

/// Answers in place of `target`: what it is told next is recorded instead of done.
extern "C" fn prepare(this: Id, _: Sel, target: Id) -> Id {
    if target == 0 {
        return 0;
    }
    let catcher = match property_get(this, "undoCatcher") {
        Some(catcher) => catcher as Id,
        None => {
            let made = runtime::alloc_instance(runtime::class_named(CATCHER));
            property_set(made, "undoManager", this as u64);
            property_set(this, "undoCatcher", made as u64);
            made
        }
    };
    property_set(catcher, "undoTarget", target as u64);
    catcher
}

extern "C" fn caught_signature(this: Id, _: Sel, selector: Sel) -> Id {
    let target = property_get(this, "undoTarget").unwrap_or(0) as Id;
    runtime::send(target, "methodSignatureForSelector:", &[selector])
}

extern "C" fn catch(this: Id, _: Sel, message: Id) {
    let kept = |key| property_get(this, key).unwrap_or(0) as Id;
    let (manager, target) = (kept("undoManager"), kept("undoTarget"));
    runtime::send(message, "retainArguments", &[]);
    counted::keep(message);
    record(manager, Step::Caught { target, message });
}

extern "C" fn begin(this: Id, _: Sel) {
    let was_nested = with(this, |manager| !manager.open.is_empty());
    if was_nested {
        post_notice(this, CHECKPOINT_NOTIFICATION, false);
    }
    with(this, |manager| manager.open.push(Group::default()));
    post_notice(this, DID_OPEN_GROUP_NOTIFICATION, false);
}

extern "C" fn end(this: Id, _: Sel) {
    if !with(this, |manager| !manager.open.is_empty()) {
        return;
    }
    post_notice(this, CHECKPOINT_NOTIFICATION, false);
    post_notice(this, WILL_CLOSE_GROUP_NOTIFICATION, true);
    let limit = limit(this);
    let (dropped, recorded_done) = with(this, |manager| {
        let Some(group) = manager.open.pop() else {
            return (None, false);
        };
        match manager.open.last_mut() {
            Some(outer) => {
                outer.steps.extend(group.steps);
                (None, false)
            }
            None => {
                let is_done = manager.doing == Doing::Nothing && !group.steps.is_empty();
                (manager.add(group, limit), is_done)
            }
        }
    });
    drop(dropped);
    if recorded_done {
        bump_done_serial(this);
    }
    post_notice(this, DID_CLOSE_GROUP_NOTIFICATION, true);
}

/// Runs a group backwards; what its steps record goes to the other list, as one group.
fn run_back(this: Id, group: &Group, doing: Doing) {
    let (will_notice, did_notice) = if doing == Doing::Undo {
        (WILL_UNDO_NOTIFICATION, DID_UNDO_NOTIFICATION)
    } else {
        (WILL_REDO_NOTIFICATION, DID_REDO_NOTIFICATION)
    };
    post_notice(this, will_notice, false);
    with(this, |manager| {
        manager.doing = doing;
        manager.open.push(Group {
            name: group.name.clone(),
            ..Default::default()
        });
    });
    for step in group.steps.iter().rev() {
        step.run();
    }
    let limit = limit(this);
    let dropped = with(this, |manager| {
        let made = manager.open.pop().and_then(|made| manager.add(made, limit));
        manager.doing = Doing::Nothing;
        made
    });
    drop(dropped);
    post_notice(this, did_notice, false);
}

fn take_back(this: Id, doing: Doing) {
    post_notice(this, CHECKPOINT_NOTIFICATION, false);
    // An app may ask with a group still open; it counts as ended.
    while with(this, |manager| !manager.open.is_empty()) {
        end(this, 0);
    }
    let group = with(this, |manager| {
        if doing == Doing::Undo {
            manager.undo.pop()
        } else {
            manager.redo.pop()
        }
    });
    if let Some(group) = group {
        run_back(this, &group, doing);
    }
}

/// Takes back only the innermost group still open, or, with at most one open, the newest group.
extern "C" fn undo_nested(this: Id, _: Sel) {
    let is_nested = with(this, |manager| manager.open.len() >= 2);
    if is_nested {
        post_notice(this, CHECKPOINT_NOTIFICATION, false);
        if let Some(inner) = with(this, |manager| manager.open.pop()) {
            run_back(this, &inner, Doing::Undo);
        }
    } else {
        take_back(this, Doing::Undo);
    }
}

extern "C" fn undo(this: Id, _: Sel) {
    take_back(this, Doing::Undo);
}

extern "C" fn redo(this: Id, _: Sel) {
    take_back(this, Doing::Redo);
}

extern "C" fn can_undo(this: Id, _: Sel) -> bool {
    with(this, |manager| {
        !manager.undo.is_empty() || manager.open.iter().any(|group| !group.steps.is_empty())
    })
}

extern "C" fn can_redo(this: Id, _: Sel) -> bool {
    with(this, |manager| !manager.redo.is_empty())
}

extern "C" fn is_undoing(this: Id, _: Sel) -> bool {
    with(this, |manager| manager.doing == Doing::Undo)
}

extern "C" fn is_redoing(this: Id, _: Sel) -> bool {
    with(this, |manager| manager.doing == Doing::Redo)
}

extern "C" fn level(this: Id, _: Sel) -> usize {
    with(this, |manager| manager.open.len())
}

extern "C" fn forget_all(this: Id, _: Sel) {
    let gone = with(this, |manager| {
        // A group stays open, but empty.
        let open = manager.open.iter_mut().map(|group| std::mem::take(&mut group.steps));
        let open: Vec<_> = open.collect();
        (
            std::mem::take(&mut manager.undo),
            std::mem::take(&mut manager.redo),
            open,
        )
    });
    drop(gone);
}

extern "C" fn forget_target(this: Id, _: Sel, target: Id) {
    let gone = with(this, |manager| {
        let mut gone = Vec::new();
        for list in [&mut manager.undo, &mut manager.redo, &mut manager.open] {
            for group in list.iter_mut() {
                let (out, stay): (Vec<_>, _) = std::mem::take(&mut group.steps)
                    .into_iter()
                    .partition(|step| step.target() == target);
                group.steps = stay;
                gone.push(out);
            }
        }
        manager.undo.retain(|group| !group.steps.is_empty());
        manager.redo.retain(|group| !group.steps.is_empty());
        gone
    });
    drop(gone);
}

extern "C" fn enable(this: Id, _: Sel) {
    with(this, |manager| manager.disabled = manager.disabled.saturating_sub(1));
}

extern "C" fn disable(this: Id, _: Sel) {
    with(this, |manager| manager.disabled += 1);
}

extern "C" fn is_enabled(this: Id, _: Sel) -> bool {
    with(this, |manager| manager.disabled == 0)
}

extern "C" fn set_name(this: Id, _: Sel, name: Id) {
    let name = string::get(name);
    with(this, |manager| {
        let group = match manager.open.last_mut() {
            Some(group) => Some(group),
            None => manager.undo.last_mut(),
        };
        if let Some(group) = group {
            group.name = name;
        }
    });
}

fn name_of(list: &[Group]) -> String {
    list.last().map(|group| group.name.clone()).unwrap_or_default()
}

extern "C" fn undo_name(this: Id, _: Sel) -> Id {
    counted::autorelease(string::make(&with(this, |manager| name_of(&manager.undo))))
}

extern "C" fn redo_name(this: Id, _: Sel) -> Id {
    counted::autorelease(string::make(&with(this, |manager| name_of(&manager.redo))))
}

fn title(word: &str, name: &str) -> Id {
    counted::autorelease(string::make(format!("{word} {name}").trim_end()))
}

extern "C" fn undo_title(this: Id, _: Sel) -> Id {
    title("Undo", &with(this, |manager| name_of(&manager.undo)))
}

extern "C" fn redo_title(this: Id, _: Sel) -> Id {
    title("Redo", &with(this, |manager| name_of(&manager.redo)))
}
