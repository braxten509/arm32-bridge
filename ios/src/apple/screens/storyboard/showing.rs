//! Routes a view controller to its container or presents it from the source.
//!
//! Used by UIViewController and storyboard show segues.
//! Uses controller containment and presentation messages.
//! Main parts, in order: registration, target selection, and container transitions.

use crate::apple::shared::object::methods;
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
