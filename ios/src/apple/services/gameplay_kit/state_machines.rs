//! `GKStateMachine` and `GKState`: one thing at a time, and which may follow which.
//!
//! Used by `super::register`. Uses `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the state's calls for a game to fill in, and the machine.

use super::{allocated, handed_over, keep_list, kept, list_of, make_plain, send_double, INSTANCE_SIZE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const STATES: &str = "gkStates";
const CURRENT: &str = "gkCurrentState";
/// The machine a state belongs to. The machine keeps its states, not the other way around.
const MACHINE: &str = "gkStateMachine";

pub(super) fn register() {
    let state = define_class("GKState", "NSObject", INSTANCE_SIZE);
    class_methods(state, &[("state", make_plain as usize)]);
    methods(
        state,
        &[
            ("stateMachine", state_machine as usize),
            ("isValidNextState:", any_state_may_follow as usize),
            ("didEnterWithPreviousState:", nothing as usize),
            ("willExitWithNextState:", nothing as usize),
            ("updateWithDeltaTime:", nothing_for_time as usize),
        ],
    );
    let machine = define_class("GKStateMachine", "NSObject", INSTANCE_SIZE);
    sweeper::sweep_releasing_class(machine, |_| {});
    class_methods(machine, &[("stateMachineWithStates:", machine_with_states as usize)]);
    methods(
        machine,
        &[
            ("initWithStates:", init_with_states as usize),
            ("currentState", current_state as usize),
            ("stateForClass:", state_for_class as usize),
            ("canEnterState:", can_enter as usize),
            ("enterState:", enter as usize),
            ("updateWithDeltaTime:", update as usize),
        ],
    );
    runtime::on_object_finished(let_states_go);
}

/// The states of an ended machine no longer have one.
fn let_states_go(object: Id) {
    if property_get(object, STATES).is_none() {
        return;
    }
    for state in list_of(object, STATES) {
        if kept(state, MACHINE) == object {
            property_set(state, MACHINE, 0);
        }
    }
}

extern "C" fn state_machine(this: Id, _: Sel) -> Id {
    kept(this, MACHINE)
}

extern "C" fn any_state_may_follow(_: Id, _: Sel, _next: Class) -> bool {
    true
}

extern "C" fn nothing(_: Id, _: Sel, _other: Id) {}

extern "C" fn nothing_for_time(_: Id, _: Sel, _seconds: f64) {}

extern "C" fn machine_with_states(class: Class, _: Sel, states: Id) -> Id {
    handed_over(runtime::send(allocated(class), "initWithStates:", &[states]))
}

extern "C" fn init_with_states(this: Id, _: Sel, states: Id) -> Id {
    let states = crate::apple::core_data::collections::array_items(states);
    for &state in &states {
        property_set(state, MACHINE, this as u64);
    }
    keep_list(this, STATES, &states);
    this
}

extern "C" fn current_state(this: Id, _: Sel) -> Id {
    kept(this, CURRENT)
}

/// The machine's own state of exactly this class, 0 when it has none.
fn find(machine: Id, class: Class) -> Id {
    let states = list_of(machine, STATES);
    states
        .into_iter()
        .rfind(|&state| runtime::send(state, "class", &[]) == class)
        .unwrap_or(0)
}

extern "C" fn state_for_class(this: Id, _: Sel, class: Class) -> Id {
    find(this, class)
}

fn may_enter(machine: Id, class: Class) -> bool {
    let current = kept(machine, CURRENT);
    // Before the first state Apple's machine says yes to any class, even to one it has no state of.
    current == 0 || (find(machine, class) != 0 && runtime::send(current, "isValidNextState:", &[class]) as u8 != 0)
}

extern "C" fn can_enter(this: Id, _: Sel, class: Class) -> bool {
    may_enter(this, class)
}

extern "C" fn enter(this: Id, _: Sel, class: Class) -> bool {
    if !may_enter(this, class) {
        return false;
    }
    let previous = kept(this, CURRENT);
    let next = find(this, class);
    runtime::send(previous, "willExitWithNextState:", &[next]);
    property_set_object(this, CURRENT, next);
    runtime::send(next, "didEnterWithPreviousState:", &[previous]);
    true
}

extern "C" fn update(this: Id, _: Sel, seconds: f64) {
    send_double(kept(this, CURRENT), "updateWithDeltaTime:", seconds);
}
