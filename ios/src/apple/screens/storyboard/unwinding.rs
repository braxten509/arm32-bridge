//! Finds the receiver of an unwind action and restores its place on screen.
//!
//! Used by unwind segue templates and UIViewController containment.
//! Uses controller navigation, tab selection, and modal presentation messages.
//! Main parts, in order: registration, destination search, and transition.

use std::collections::HashSet;

use super::coder::{get_id, get_text, is_kind_of};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::views::{property_get, property_set};
use crate::apple::shared::{
    counted,
    object::{define_class, methods},
};
use crate::apple_objects::runtime::{self, Id, Sel};

const CHILDREN: &str = "allowedChildViewControllersForUnwindingFromSource:";
const CONTAINING: &str = "childViewControllerContainingSegueSource:";
const CAN_PERFORM: &str = "canPerformUnwindSegueAction:fromViewController:withSender:";
const CAN_PERFORM_SENDER: &str = "canPerformUnwindSegueAction:fromViewController:sender:";
const LEGACY_SEARCH: &str = "viewControllerForUnwindSegueAction:fromViewController:withSender:";
const LEGACY_SEGUE: &str = "segueForUnwindingToViewController:fromViewController:identifier:";
const UNWIND: &str = "unwindForSegue:towardsViewController:";

pub(super) fn register() {
    let descriptor = define_class("UIStoryboardUnwindSegueSource", "NSObject", 8);
    methods(
        descriptor,
        &[
            ("sourceViewController", source_controller as usize),
            ("unwindAction", unwind_action as usize),
            ("sender", source_sender as usize),
        ],
    );
    methods(
        runtime::class_named("UIViewController"),
        &[
            (CHILDREN, allowed_children as usize),
            (CONTAINING, containing_child as usize),
            (CAN_PERFORM, can_perform as usize),
            (CAN_PERFORM_SENDER, can_perform as usize),
            (LEGACY_SEARCH, legacy_search as usize),
            (LEGACY_SEGUE, legacy_segue as usize),
            (UNWIND, unwind_towards as usize),
        ],
    );
    let segue = define_class("UIStoryboardUnwindSegue", "UIStoryboardSegue", 8);
    methods(segue, &[("perform", transition as usize)]);
}

extern "C" fn source_controller(this: Id, _: Sel) -> Id {
    get_id(this, "source")
}

extern "C" fn source_sender(this: Id, _: Sel) -> Id {
    get_id(this, "sender")
}

extern "C" fn unwind_action(this: Id, _: Sel) -> Sel {
    get_id(this, "action")
}

fn parent(controller: Id) -> Id {
    runtime::send(controller, "parentViewController", &[])
}

fn children(controller: Id) -> Vec<Id> {
    collections::array_items(runtime::send(controller, "childViewControllers", &[]))
}

extern "C" fn containing_child(this: Id, _: Sel, descriptor: Id) -> Id {
    let mut child = get_id(descriptor, "source");
    let mut visited = HashSet::new();
    while child != 0 && visited.insert(child) {
        let container = parent(child);
        if container == this {
            return child;
        }
        child = container;
    }
    0
}

extern "C" fn allowed_children(this: Id, _: Sel, descriptor: Id) -> Id {
    let excluded = runtime::send(this, CONTAINING, &[descriptor]);
    let mut candidates = children(this);
    if is_kind_of(this, "UINavigationController") {
        if let Some(position) = candidates.iter().position(|&child| child == excluded) {
            candidates.truncate(position);
        }
        candidates.reverse();
    } else {
        candidates.retain(|&child| child != excluded);
        if is_kind_of(this, "UITabBarController") {
            let selected = runtime::send(this, "selectedViewController", &[]);
            if let Some(position) = candidates.iter().position(|&child| child == selected) {
                candidates.swap(0, position);
            }
        }
    }
    collections::array_autoreleased(&candidates)
}

extern "C" fn can_perform(this: Id, _: Sel, action: Sel, source: Id, _sender: Id) -> bool {
    this != source && action != 0 && runtime::imp_for(this, action).is_some()
}

fn overridden(controller: Id, name: &str) -> bool {
    let class = runtime::class_named("UIViewController");
    let selector = runtime::sel(name);
    let base = runtime::lock().lookup(class, selector);
    let implementation = runtime::imp_for(controller, selector);
    implementation.is_some() && implementation != base
}

extern "C" fn legacy_search(this: Id, _: Sel, action: Sel, source: Id, sender: Id) -> Id {
    let descriptor = make_source(source, action, sender);
    let result = search(this, descriptor, &mut HashSet::new());
    counted::release(descriptor);
    result
}

fn search(controller: Id, descriptor: Id, visited: &mut HashSet<Id>) -> Id {
    if controller == 0 || !visited.insert(controller) {
        return 0;
    }
    let source = get_id(descriptor, "source");
    if controller == source {
        return 0;
    }
    for child in collections::array_items(runtime::send(controller, CHILDREN, &[descriptor])) {
        let destination = search(child, descriptor, visited);
        if destination != 0 {
            return destination;
        }
    }
    let action = get_id(descriptor, "action");
    let sender = get_id(descriptor, "sender");
    let selector = if overridden(controller, CAN_PERFORM_SENDER) {
        CAN_PERFORM_SENDER
    } else {
        CAN_PERFORM
    };
    if runtime::send(controller, selector, &[action, source, sender]) & 255 != 0 {
        return controller;
    }
    0
}

fn make_source(source: Id, action: Sel, sender: Id) -> Id {
    let descriptor = runtime::alloc_instance(runtime::class_named("UIStoryboardUnwindSegueSource"));
    for (key, value) in [("source", source), ("action", action), ("sender", sender)] {
        property_set(descriptor, key, value as u64);
    }
    descriptor
}

fn destination(source: Id, action: Sel, sender: Id) -> Id {
    let descriptor = make_source(source, action, sender);
    let mut visited = HashSet::new();
    let mut ancestors = HashSet::new();
    let mut controller = source;
    let mut found = 0;
    while controller != 0 && ancestors.insert(controller) {
        if controller != source {
            found = if overridden(controller, LEGACY_SEARCH) {
                runtime::send(controller, LEGACY_SEARCH, &[action, source, sender])
            } else {
                search(controller, descriptor, &mut visited)
            };
            if found != 0 {
                break;
            }
        }
        let container = parent(controller);
        controller = if container == 0 {
            runtime::send(controller, "presentingViewController", &[])
        } else {
            container
        };
    }
    counted::release(descriptor);
    found
}

pub(super) fn perform(template: Id, source: Id, sender: Id) {
    let name = get_text(template, "unwindAction");
    if source == 0 || name.is_empty() {
        return;
    }
    let action = runtime::sel(&name);
    let destination = destination(source, action, sender);
    crate::log!(
        "storyboard unwind {name}: from {} to {}",
        string::describe_class_of(source),
        string::describe_class_of(destination)
    );
    if destination == 0 {
        return;
    }
    let identifier = get_id(template, "identifier");
    let custom = runtime::class_named(&get_text(template, "segueClassName"));
    let mut segue = if custom == 0 {
        let container = parent(destination);
        if container == 0 || !overridden(container, LEGACY_SEGUE) {
            0
        } else {
            runtime::send(container, LEGACY_SEGUE, &[destination, source, identifier])
        }
    } else {
        make_segue(custom, identifier, source, destination)
    };
    let owned = custom != 0 || segue == 0;
    if segue == 0 {
        segue = make_segue(
            runtime::class_named("UIStoryboardUnwindSegue"),
            identifier,
            source,
            destination,
        );
    }
    property_set(segue, "animates", property_get(template, "animates").unwrap_or(1));
    runtime::send(source, "prepareForSegue:sender:", &[segue, sender]);
    runtime::send(destination, &name, &[segue]);
    runtime::send(segue, "perform", &[]);
    if owned {
        counted::release(segue);
    }
}

fn make_segue(class: Id, identifier: Id, source: Id, destination: Id) -> Id {
    runtime::send(
        runtime::send(class, "alloc", &[]),
        "initWithIdentifier:source:destination:",
        &[identifier, source, destination],
    )
}

extern "C" fn legacy_segue(_this: Id, _: Sel, destination: Id, source: Id, identifier: Id) -> Id {
    counted::autorelease(make_segue(
        runtime::class_named("UIStoryboardUnwindSegue"),
        identifier,
        source,
        destination,
    ))
}

fn path(controller: Id) -> Vec<Id> {
    let mut path = Vec::new();
    let mut current = controller;
    while current != 0 && !path.contains(&current) {
        path.push(current);
        let container = parent(current);
        current = if container != 0 {
            container
        } else {
            runtime::send(current, "presentingViewController", &[])
        };
    }
    path
}

extern "C" fn transition(segue: Id, _: Sel) {
    let source = get_id(segue, "source");
    let destination = get_id(segue, "destination");
    let source_path = path(source);
    let destination_path = path(destination);
    if let Some(common) = source_path
        .iter()
        .find(|controller| destination_path.contains(controller))
    {
        let mut top_presenter = 0;
        for &controller in &source_path {
            if controller == *common {
                break;
            }
            if parent(controller) == 0 {
                let presenter = runtime::send(controller, "presentingViewController", &[]);
                if presenter != 0 {
                    top_presenter = presenter;
                }
            }
        }
        if top_presenter != 0 {
            let animated = property_get(segue, "animates").unwrap_or(1) as usize;
            runtime::send(
                top_presenter,
                "dismissViewControllerAnimated:completion:",
                &[animated, 0],
            );
        }
        let mut next = 0;
        for &controller in &destination_path {
            if next != 0 {
                runtime::send(controller, UNWIND, &[segue, next]);
            }
            if controller == *common {
                break;
            }
            next = controller;
        }
    }
}

extern "C" fn unwind_towards(this: Id, _: Sel, segue: Id, child: Id) {
    if is_kind_of(this, "UINavigationController") {
        let animated = property_get(segue, "animates").unwrap_or(1) as usize;
        runtime::send(this, "popToViewController:animated:", &[child, animated]);
    } else if is_kind_of(this, "UITabBarController") {
        runtime::send(this, "setSelectedViewController:", &[child]);
    }
}
