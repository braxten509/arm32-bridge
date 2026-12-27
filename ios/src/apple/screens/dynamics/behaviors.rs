//! What all behaviors of screen elements share: their items, the behaviors they consist of, and their action.
//!
//! Used by every other file of `super`. Uses `super::{animator, attachments, collisions, fields, forces, traits}` for what each
//! kind keeps, `crate::apple::core_data::collections`, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Kind` and `Behavior`, the table of behaviors with `read` and `change`, `family` (a behavior
//! with all it consists of), and the methods of `UIDynamicBehavior`.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::animator;
use super::attachments::Attachment;
use super::collisions::Collision;
use super::fields::Field;
use super::forces::{Arrow, Push, Snap, DOWN};
use super::traits::Traits;
use super::INSTANCE_SIZE;
use crate::apple::core_data::collections;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::{counted, handler_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

/// What a behavior does to its items.
#[derive(Clone, Default)]
pub(super) enum Kind {
    /// Nothing itself: it only has others.
    #[default]
    Plain,
    /// Pulls them this way; a length of 1 is 1000 points a second faster every second.
    Gravity(Arrow),
    Push(Push),
    Snap(Snap),
    Collision(Collision),
    Attachment(Attachment),
    Traits(Traits),
    Field(Field),
}

#[derive(Clone, Default)]
pub(super) struct Behavior {
    pub(super) kind: Kind,
    pub(super) items: Vec<Id>,
    children: Vec<Id>,
    /// The animator it works for; not held.
    pub(super) animator: Id,
}

type Table = Option<HashMap<Id, Behavior>>;
static BEHAVIORS: Mutex<Table> = Mutex::new(None);

fn table() -> MutexGuard<'static, Table> {
    BEHAVIORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The first state of a behavior the game made: its class says what it does.
fn first_state(behavior: Id) -> Behavior {
    let kinds: [(&str, fn() -> Kind); 7] = [
        ("UIGravityBehavior", || Kind::Gravity(DOWN)),
        ("UIPushBehavior", || Kind::Push(Push::default())),
        ("UISnapBehavior", || Kind::Snap(Snap::default())),
        ("UICollisionBehavior", || Kind::Collision(Collision::default())),
        ("UIAttachmentBehavior", || Kind::Attachment(Attachment::default())),
        ("UIDynamicItemBehavior", || Kind::Traits(Traits::default())),
        ("UIFieldBehavior", || Kind::Field(Field::default())),
    ];
    let runtime_state = runtime::lock();
    let class = runtime_state.class_of(behavior);
    let kind = kinds.iter().find(|(name, _)| {
        let named = runtime_state.by_name.get(*name).copied().unwrap_or(0);
        named != 0 && runtime_state.is_subclass(class, named)
    });
    Behavior {
        kind: kind.map(|(_, make)| make()).unwrap_or_default(),
        ..Behavior::default()
    }
}

/// Runs `action` on a behavior's state. It must not send messages: the table is locked meanwhile.
pub(super) fn read<Output>(behavior: Id, action: impl FnOnce(&mut Behavior) -> Output) -> Output {
    if !table().get_or_insert_with(HashMap::new).contains_key(&behavior) {
        let first = first_state(behavior);
        table()
            .get_or_insert_with(HashMap::new)
            .entry(behavior)
            .or_insert(first);
    }
    action(table().get_or_insert_with(HashMap::new).entry(behavior).or_default())
}

/// The same for a change: whatever the behavior moves wakes up.
pub(super) fn change<Output>(behavior: Id, action: impl FnOnce(&mut Behavior) -> Output) -> Output {
    let (output, animator) = read(behavior, |state| (action(state), state.animator));
    animator::wake(animator);
    output
}

/// A behavior and all those it consists of, with what each of them does.
pub(super) fn family(behavior: Id) -> Vec<(Id, Behavior)> {
    let mut found: Vec<(Id, Behavior)> = Vec::new();
    let mut waiting = vec![behavior];
    while let Some(next) = waiting.pop() {
        // A game could add two behaviors to each other.
        if found.iter().any(|(known, _)| *known == next) {
            continue;
        }
        let state = read(next, |state| state.clone());
        waiting.extend(state.children.iter().rev());
        found.push((next, state));
    }
    found
}

/// Tells a behavior and all it consists of that they work for `animator` now, or for none.
pub(super) fn belong_to(behavior: Id, animator: Id) {
    for (member, _) in family(behavior) {
        // Games' own behaviors overwrite this to hear of it.
        runtime::send(member, "willMoveToAnimator:", &[animator]);
        read(member, |state| state.animator = animator);
    }
}

fn forget(object: Id) {
    let gone = table().as_mut().and_then(|all| all.remove(&object));
    let Some(gone) = gone else { return };
    let own = match gone.kind {
        Kind::Collision(collision) => collision.held(),
        Kind::Field(field) => vec![field.region],
        _ => Vec::new(),
    };
    for held in gone.items.into_iter().chain(gone.children).chain(own) {
        counted::release(held);
    }
    handler_blocks::set(object, ACTION, 0);
}

const ACTION: &str = "dynamicsAction";

/// Calls the block a behavior has for every step.
pub(super) fn act(behavior: Id) {
    let block = handler_blocks::copy_for_call(behavior, ACTION);
    if block != 0 {
        unsafe { crate::apple_system::mach::call_block(block) };
        handler_blocks::release(block);
    }
}

/// Gives `behavior` an item, once.
pub(super) fn add_item(behavior: Id, item: Id) {
    if item == 0 {
        return;
    }
    counted::keep(item);
    let is_new = change(behavior, |state| {
        let is_new = !state.items.contains(&item);
        if is_new {
            state.items.push(item);
        }
        is_new
    });
    if !is_new {
        counted::release(item);
    }
}

pub(super) extern "C" fn init_with_items(this: Id, _: Sel, items: Id) -> Id {
    let this = runtime::send(this, "init", &[]);
    if this != 0 {
        for item in collections::array_items(items) {
            add_item(this, item);
        }
    }
    this
}

/// Gives `class` the methods of behaviors with any number of items.
pub(super) fn add_item_methods(class: Id) {
    methods(
        class,
        &[
            ("initWithItems:", init_with_items as usize),
            ("addItem:", method_add_item as usize),
            ("removeItem:", remove_item as usize),
            ("items", items as usize),
        ],
    );
}

extern "C" fn method_add_item(this: Id, _: Sel, item: Id) {
    add_item(this, item);
}

extern "C" fn remove_item(this: Id, _: Sel, item: Id) {
    let gone = change(this, |state| {
        let place = state.items.iter().position(|&known| known == item)?;
        Some(state.items.remove(place))
    });
    if let Some(gone) = gone {
        counted::release(gone);
    }
}

pub(super) extern "C" fn items(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&read(this, |state| state.items.clone()))
}

pub(super) fn register() {
    let class = define_class("UIDynamicBehavior", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("addChildBehavior:", add_child as usize),
            ("removeChildBehavior:", remove_child as usize),
            ("childBehaviors", children as usize),
            ("action", action as usize),
            ("setAction:", set_action as usize),
            ("willMoveToAnimator:", will_move as usize),
            ("dynamicAnimator", own_animator as usize),
        ],
    );
    runtime::on_object_finished(forget);
}

extern "C" fn add_child(this: Id, _: Sel, child: Id) {
    if child == 0 || child == this {
        return;
    }
    counted::keep(child);
    let (is_new, animator) = read(this, |state| {
        let is_new = !state.children.contains(&child);
        if is_new {
            state.children.push(child);
        }
        (is_new, state.animator)
    });
    if !is_new {
        counted::release(child);
    } else if animator != 0 {
        belong_to(child, animator);
        animator::wake(animator);
    }
}

extern "C" fn remove_child(this: Id, _: Sel, child: Id) {
    let (gone, animator) = read(this, |state| {
        let place = state.children.iter().position(|&known| known == child);
        (place.map(|place| state.children.remove(place)), state.animator)
    });
    if let Some(gone) = gone {
        if animator != 0 {
            belong_to(gone, 0);
            animator::wake(animator);
        }
        counted::release(gone);
    }
}

extern "C" fn children(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&read(this, |state| state.children.clone()))
}

extern "C" fn action(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, ACTION)
}

extern "C" fn set_action(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, ACTION, block);
}

extern "C" fn will_move(_this: Id, _: Sel, _animator: Id) {}

extern "C" fn own_animator(this: Id, _: Sel) -> Id {
    read(this, |state| state.animator)
}
