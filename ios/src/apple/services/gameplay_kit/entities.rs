//! `GKEntity`, its components, systems of components, and the ones that hold a picture or a 3D node.
//!
//! Used by `super::register`. Uses `super::steering` for the agents' places, `crate::apple::graphics`'
//! nodes by message, and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, entities, components, systems, and components with a node.

use super::steering::{Agent, AGENTS};
use super::{
    allocated, array_of, handed_over, is_kind, keep_list, kept, list_of, make_plain, send_double, INSTANCE_SIZE,
};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const COMPONENTS: &str = "gkComponents";
/// The entity a component or a node belongs to. Entities keep their components, not the other way around.
const ENTITY: &str = "gkEntity";
const COMPONENT_CLASS: &str = "gkComponentClass";
const NODE: &str = "gkNode";

pub(super) fn register() {
    let entity = define_class("GKEntity", "NSObject", INSTANCE_SIZE);
    sweeper::sweep_releasing_class(entity, |_| {});
    class_methods(entity, &[("entity", make_plain as usize)]);
    methods(
        entity,
        &[
            ("components", components as usize),
            ("addComponent:", add_component as usize),
            ("componentForClass:", component_for_class as usize),
            ("removeComponentForClass:", remove_component as usize),
            ("updateWithDeltaTime:", update_all as usize),
        ],
    );
    let component = define_class("GKComponent", "NSObject", INSTANCE_SIZE);
    methods(
        component,
        &[
            ("entity", entity_of as usize),
            ("updateWithDeltaTime:", nothing_for_time as usize),
            ("didAddToEntity", nothing as usize),
            ("willRemoveFromEntity", nothing as usize),
        ],
    );
    let system = define_class("GKComponentSystem", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(system, &[register_empty_protocol("NSFastEnumeration")]);
    methods(
        system,
        &[
            ("initWithComponentClass:", system_with_class as usize),
            ("componentClass", component_class as usize),
            ("classForGenericArgumentAtIndex:", class_for_generic as usize),
            ("components", components as usize),
            ("objectAtIndexedSubscript:", component_at as usize),
            ("addComponent:", system_add as usize),
            ("addComponentWithEntity:", system_add_from as usize),
            ("removeComponent:", system_remove as usize),
            ("removeComponentWithEntity:", system_remove_from as usize),
            ("updateWithDeltaTime:", update_all as usize),
            ("countByEnumeratingWithState:objects:count:", system_enumerate as usize),
        ],
    );
    register_node_components();
    runtime::on_object_finished(let_components_go);
}

fn register_node_components() {
    for (class_name, maker, initializer) in [
        ("GKSKNodeComponent", "componentWithNode:", "initWithNode:"),
        ("GKSCNNodeComponent", "componentWithNode:", "initWithNode:"),
    ] {
        let class = define_class(class_name, "GKComponent", INSTANCE_SIZE);
        class_methods(class, &[(maker, node_component as usize)]);
        methods(
            class,
            &[
                (initializer, node_component_init as usize),
                ("node", node_of as usize),
                ("setNode:", set_node as usize),
                ("agentWillUpdate:", place_agent as usize),
                ("agentDidUpdate:", place_node as usize),
            ],
        );
    }
    for class_name in ["SKNode", "SCNNode"] {
        methods(
            runtime::class_named(class_name),
            &[("entity", entity_of as usize), ("setEntity:", set_entity as usize)],
        );
    }
}

/// The components of an ended entity no longer have one.
fn let_components_go(object: Id) {
    if property_get(object, COMPONENTS).is_none() {
        return;
    }
    for component in list_of(object, COMPONENTS) {
        if kept(component, ENTITY) == object {
            property_set(component, ENTITY, 0);
        }
    }
}

extern "C" fn nothing(_: Id, _: Sel) {}

extern "C" fn nothing_for_time(_: Id, _: Sel, _seconds: f64) {}

extern "C" fn components(this: Id, _: Sel) -> Id {
    array_of(this, COMPONENTS)
}

fn class_of(object: Id) -> Class {
    runtime::send(object, "class", &[])
}

/// The component of exactly this class, 0 when there is none.
fn find(entity: Id, class: Class) -> Id {
    list_of(entity, COMPONENTS)
        .into_iter()
        .find(|&component| class_of(component) == class)
        .unwrap_or(0)
}

/// Adds a component, in place of the one of the same class if there is one.
extern "C" fn add_component(this: Id, _: Sel, component: Id) {
    if component == 0 {
        return;
    }
    let class = class_of(component);
    if find(this, class) == component {
        return;
    }
    // One of the same class gives up its place for it.
    let before = find(this, class);
    let place = list_of(this, COMPONENTS).iter().position(|&other| other == before);
    remove(this, class);
    let mut all = list_of(this, COMPONENTS);
    all.insert(place.unwrap_or(all.len()).min(all.len()), component);
    keep_list(this, COMPONENTS, &all);
    property_set(component, ENTITY, this as u64);
    runtime::send(component, "didAddToEntity", &[]);
}

extern "C" fn component_for_class(this: Id, _: Sel, class: Class) -> Id {
    find(this, class)
}

extern "C" fn remove_component(this: Id, _: Sel, class: Class) {
    remove(this, class);
}

fn remove(entity: Id, class: Class) {
    let component = find(entity, class);
    if component == 0 {
        return;
    }
    runtime::send(component, "willRemoveFromEntity", &[]);
    property_set(component, ENTITY, 0);
    let mut all = list_of(entity, COMPONENTS);
    all.retain(|&other| other != component);
    keep_list(entity, COMPONENTS, &all);
}

extern "C" fn update_all(this: Id, _: Sel, seconds: f64) {
    // Kept while they run: a component may take another one out.
    let all = array_of(this, COMPONENTS);
    runtime::send(all, "retain", &[]);
    for component in collections::array_items(all) {
        send_double(component, "updateWithDeltaTime:", seconds);
    }
    runtime::send(all, "release", &[]);
}

extern "C" fn entity_of(this: Id, _: Sel) -> Id {
    kept(this, ENTITY)
}

extern "C" fn set_entity(this: Id, _: Sel, entity: Id) {
    property_set_object(this, ENTITY, entity);
}

extern "C" fn system_with_class(this: Id, _: Sel, class: Class) -> Id {
    property_set(this, COMPONENT_CLASS, class as u64);
    this
}

extern "C" fn component_class(this: Id, _: Sel) -> Class {
    kept(this, COMPONENT_CLASS)
}

extern "C" fn class_for_generic(this: Id, _: Sel, _index: usize) -> Class {
    kept(this, COMPONENT_CLASS)
}

extern "C" fn component_at(this: Id, _: Sel, index: usize) -> Id {
    list_of(this, COMPONENTS).get(index).copied().unwrap_or(0)
}

extern "C" fn system_add(this: Id, _: Sel, component: Id) {
    let class = kept(this, COMPONENT_CLASS);
    if component == 0 {
        return;
    }
    if !runtime::is_kind_of(component, class) {
        let runtime = runtime::lock();
        let (given, wanted) = (
            runtime.class_name(runtime.class_of(component)),
            runtime.class_name(class),
        );
        drop(runtime);
        let reason = format!("a {given} can't go into a system of {wanted}");
        collections::raise_named("NSInvalidArgumentException", reason);
        return;
    }
    let mut all = list_of(this, COMPONENTS);
    if !all.contains(&component) {
        all.push(component);
        keep_list(this, COMPONENTS, &all);
    }
}

extern "C" fn system_add_from(this: Id, selector: Sel, entity: Id) {
    let component = component_for(this, entity);
    system_add(this, selector, component);
}

/// The component of `entity` that belongs into `system`.
fn component_for(system: Id, entity: Id) -> Id {
    runtime::send(entity, "componentForClass:", &[kept(system, COMPONENT_CLASS)])
}

extern "C" fn system_remove(this: Id, _: Sel, component: Id) {
    let mut all = list_of(this, COMPONENTS);
    all.retain(|&other| other != component);
    keep_list(this, COMPONENTS, &all);
}

extern "C" fn system_remove_from(this: Id, selector: Sel, entity: Id) {
    let component = component_for(this, entity);
    if component != 0 {
        system_remove(this, selector, component);
    }
}

extern "C" fn system_enumerate(this: Id, _: Sel, state: usize, buffer: usize, room: usize) -> usize {
    let all = array_of(this, COMPONENTS);
    runtime::send(
        all,
        "countByEnumeratingWithState:objects:count:",
        &[state, buffer, room],
    )
}

extern "C" fn node_component(class: Class, _: Sel, node: Id) -> Id {
    handed_over(runtime::send(allocated(class), "initWithNode:", &[node]))
}

extern "C" fn node_component_init(this: Id, selector: Sel, node: Id) -> Id {
    set_node(this, selector, node);
    this
}

extern "C" fn node_of(this: Id, _: Sel) -> Id {
    kept(this, NODE)
}

extern "C" fn set_node(this: Id, _: Sel, node: Id) {
    property_set_object(this, NODE, node);
}

/// The agent takes the place and the turn of the node before it moves.
extern "C" fn place_agent(this: Id, _: Sel, agent: Id) {
    let node = kept(this, NODE);
    if !is_kind(node, "SKNode") {
        return;
    }
    let position = read_point(node);
    let turn = read_double(node, "zRotation");
    AGENTS.with(agent, |state: &mut Agent| {
        state.position = [position.x as f32, position.y as f32, 0.0];
        state.rotation = turn as f32;
    });
}

/// The node takes the place and the turn the agent has after its move.
extern "C" fn place_node(this: Id, _: Sel, agent: Id) {
    let node = kept(this, NODE);
    if !is_kind(node, "SKNode") {
        return;
    }
    let (position, rotation) = AGENTS.with(agent, |state: &mut Agent| (state.position, state.rotation));
    let selector = runtime::sel("setPosition:");
    if let Some(implementation) = runtime::imp_for(node, selector) {
        // SAFETY: `setPosition:` of a sprite node takes a point.
        let call: extern "C" fn(Id, Sel, Point) = unsafe { std::mem::transmute(implementation) };
        let place = Point {
            x: position[0] as f64,
            y: position[1] as f64,
        };
        call(node, selector, place);
    }
    send_double(node, "setZRotation:", rotation as f64);
}

fn read_point(node: Id) -> Point {
    let selector = runtime::sel("position");
    match runtime::imp_for(node, selector) {
        Some(implementation) => {
            // SAFETY: `position` of a sprite node answers with a point.
            let call: extern "C" fn(Id, Sel) -> Point = unsafe { std::mem::transmute(implementation) };
            call(node, selector)
        }
        None => Point { x: 0.0, y: 0.0 },
    }
}

fn read_double(node: Id, name: &str) -> f64 {
    let selector = runtime::sel(name);
    match runtime::imp_for(node, selector) {
        Some(implementation) => {
            // SAFETY: the callers name properties that are doubles.
            let call: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            call(node, selector)
        }
        None => 0.0,
    }
}
