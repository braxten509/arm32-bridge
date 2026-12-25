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

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const INSTANCE_SIZE: usize = 8;

/// One thing to do. The target is not held; the object handed to it is.
enum Step {
    Message { target: Id, selector: Sel, object: Id },
    Block { target: Id, block: usize },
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
        }
    }
}

impl Step {
    fn target(&self) -> Id {
        match *self {
            Step::Message { target, .. } | Step::Block { target, .. } => target,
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
            ("beginUndoGrouping", begin as usize),
            ("endUndoGrouping", end as usize),
            ("undo", undo as usize),
            ("undoNestedGroup", undo as usize),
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

/// Puts a step where it belongs: into the open group, or as a group of its own.
fn record(this: Id, step: Step) {
    let limit = usize::try_from(most(this, 0)).unwrap_or(0);
    // Dropped after the lock is gone: letting go of an object can run the game's code.
    let mut dropped = Vec::new();
    with(this, |manager| {
        if manager.disabled > 0 {
            dropped.push(Group {
                steps: vec![step],
                ..Default::default()
            });
            return;
        }
        if manager.doing == Doing::Nothing {
            // Something new was done, so what was taken back can't be done again.
            dropped.append(&mut manager.redo);
        }
        if let Some(group) = manager.open.last_mut() {
            group.steps.push(step);
            return;
        }
        let list = if manager.doing == Doing::Undo {
            &mut manager.redo
        } else {
            &mut manager.undo
        };
        list.push(Group {
            steps: vec![step],
            ..Default::default()
        });
        if limit > 0 && list.len() > limit {
            dropped.push(list.remove(0));
        }
    });
}

extern "C" fn record_message(this: Id, _: Sel, target: Id, selector: Sel, object: Id) {
    counted::keep(object);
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
    let block = block_copy(block as *mut BlockHeader) as usize;
    record(this, Step::Block { target, block });
}

extern "C" fn begin(this: Id, _: Sel) {
    with(this, |manager| manager.open.push(Group::default()));
}

extern "C" fn end(this: Id, _: Sel) {
    with(this, |manager| {
        let Some(group) = manager.open.pop() else { return };
        if group.steps.is_empty() {
            return;
        }
        if let Some(outer) = manager.open.last_mut() {
            outer.steps.extend(group.steps);
        } else if manager.doing == Doing::Undo {
            manager.redo.push(group);
        } else {
            manager.undo.push(group);
        }
    });
}

/// Runs the newest group backwards; what its steps record goes to the other list, as one group.
fn take_back(this: Id, doing: Doing) {
    let group = with(this, |manager| {
        // An app may ask with a group still open; it counts as ended.
        while manager.open.len() > 1 {
            let inner = manager.open.pop().unwrap_or_default();
            manager.open.last_mut()?.steps.extend(inner.steps);
        }
        if let Some(group) = manager.open.pop().filter(|group| !group.steps.is_empty()) {
            manager.undo.push(group);
        }
        let group = if doing == Doing::Undo {
            manager.undo.pop()
        } else {
            manager.redo.pop()
        }?;
        manager.doing = doing;
        manager.open.push(Group {
            name: group.name.clone(),
            ..Default::default()
        });
        Some(group)
    });
    let Some(group) = group else { return };
    for step in group.steps.iter().rev() {
        step.run();
    }
    with(this, |manager| {
        let made = manager.open.pop().filter(|made| !made.steps.is_empty());
        let list = if doing == Doing::Undo {
            &mut manager.redo
        } else {
            &mut manager.undo
        };
        list.extend(made);
        manager.doing = Doing::Nothing;
    });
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
        (std::mem::take(&mut manager.undo), std::mem::take(&mut manager.redo))
    });
    drop(gone);
}

extern "C" fn forget_target(this: Id, _: Sel, target: Id) {
    let gone = with(this, |manager| {
        let mut gone = Vec::new();
        for list in [&mut manager.undo, &mut manager.redo] {
            for group in list.iter_mut() {
                let (out, stay) = std::mem::take(&mut group.steps)
                    .into_iter()
                    .partition(|step| step.target() == target);
                group.steps = stay;
                gone.push(out);
            }
            list.retain(|group| !group.steps.is_empty());
        }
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
