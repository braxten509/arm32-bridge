//! Routes a view controller to its container or presents it from the source.
//!
//! Used by UIViewController and storyboard show segues.
//! Uses controller containment and presentation messages.
//! Main parts, in order: registration, target selection, and container transitions.

use super::coder::is_kind_of;
use crate::apple::core_data::collections;
use crate::apple::shared::{counted, object::methods};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    let controller = runtime::class_named("UIViewController");
    methods(
        controller,
        &[
            ("showViewController:sender:", show as usize),
            ("showDetailViewController:sender:", show as usize),
            ("targetViewControllerForAction:sender:", target as usize),
        ],
    );
    methods(
        runtime::class_named("UINavigationController"),
        &[("showViewController:sender:", push as usize)],
    );
    methods(
        runtime::class_named("UISplitViewController"),
        &[("showDetailViewController:sender:", show_split_detail as usize)],
    );
}

extern "C" fn target(this: Id, _: Sel, action: Sel, sender: Id) -> Id {
    let receiver = runtime::send(this, "parentViewController", &[]);
    if receiver == 0 || receiver == this {
        return 0;
    }
    let base = runtime::class_named("UIViewController");
    let standard = runtime::lock().lookup(base, action);
    let implementation = runtime::imp_for(receiver, action);
    if implementation.is_some() && implementation != standard {
        receiver
    } else {
        runtime::send(receiver, "targetViewControllerForAction:sender:", &[action, sender])
    }
}

extern "C" fn show(this: Id, action: Sel, child: Id, sender: Id) {
    if child == 0 {
        return;
    }
    let receiver = runtime::send(this, "targetViewControllerForAction:sender:", &[action, sender]);
    if receiver == 0 || receiver == this {
        runtime::send(this, "presentViewController:animated:completion:", &[child, 1, 0]);
    } else {
        let name = if action == runtime::sel("showDetailViewController:sender:") {
            "showDetailViewController:sender:"
        } else {
            "showViewController:sender:"
        };
        runtime::send(receiver, name, &[child, sender]);
    }
}

extern "C" fn push(this: Id, _: Sel, child: Id, _sender: Id) {
    if child != 0 {
        runtime::send(this, "pushViewController:animated:", &[child, 1]);
    }
}

extern "C" fn show_split_detail(this: Id, _: Sel, child: Id, sender: Id) {
    if child == 0 {
        return;
    }
    let delegate = runtime::send(this, "delegate", &[]);
    let decision = "splitViewController:showDetailViewController:sender:";
    if runtime::responds(delegate, decision) && runtime::send(delegate, decision, &[this, child, sender]) & 1 != 0 {
        return;
    }
    let current = collections::array_items(runtime::send(this, "viewControllers", &[]));
    let primary = current.first().copied().unwrap_or(0);
    let traits = runtime::send(this, "traitCollection", &[]);
    let compact = runtime::send(traits, "horizontalSizeClass", &[]) == 1;
    if compact && is_kind_of(primary, "UINavigationController") && !is_kind_of(child, "UINavigationController") {
        push(primary, 0, child, sender);
        return;
    }
    let mut shown = Vec::new();
    if primary != 0 && primary != child {
        shown.push(primary);
    }
    shown.push(child);
    let array = collections::array_from(&shown);
    runtime::send(this, "setViewControllers:", &[array]);
    counted::release(array);
}
