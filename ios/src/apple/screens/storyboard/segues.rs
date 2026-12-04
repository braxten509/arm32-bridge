//! `UIStoryboardSegue`, segue templates, and `UIViewController` segue invocation methods.
//!
//! Used by `super::register` to define `UIStoryboardSegue` (plus modal, push, and show subclasses),
//! `UIStoryboardSegueTemplate` (plus modal, push, and show subclasses), and attach
//! `-performSegueWithIdentifier:sender:`, `-shouldPerformSegueWithIdentifier:sender:`, and
//! `-prepareForSegue:sender:` to `UIViewController`.
//!
//! Uses `super::coder`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::screens::views`, `crate::apple::shared::object`, `crate::apple_objects::runtime`,
//! and `crate::apple_system::mach`.
//!
//! Main parts, in order: layout constants, `register`, `UIStoryboardSegue` methods, template
//! decoding and execution, and `UIViewController` segue dispatch methods.

use super::coder::{get_id, get_text, integer_for, is_kind_of, object_for};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::views::{property_get, property_set, property_set_object};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

const ROOT_INSTANCE_SIZE: usize = 8;
/// Stored bias distinguishing an archived modal transition style (`0..`) from unset (`0`).
const MODAL_STYLE_BIAS: u64 = 1;

/// Registers `UIStoryboardSegue`, `UIStoryboardSegueTemplate`, subclasses, and controller hooks.
pub(super) fn register() {
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("performSegueWithIdentifier:sender:", controller_perform_segue as usize),
            (
                "shouldPerformSegueWithIdentifier:sender:",
                should_perform_segue as usize,
            ),
            ("prepareForSegue:sender:", prepare_for_segue as usize),
        ],
    );

    let segue = define_class("UIStoryboardSegue", "NSObject", ROOT_INSTANCE_SIZE);
    class_methods(
        segue,
        &[(
            "segueWithIdentifier:source:destination:performHandler:",
            segue_with_handler as usize,
        )],
    );
    methods(
        segue,
        &[
            ("initWithIdentifier:source:destination:", segue_init as usize),
            ("identifier", segue_identifier as usize),
            ("sourceViewController", segue_source as usize),
            ("destinationViewController", segue_destination as usize),
            ("perform", segue_perform as usize),
        ],
    );
    for (name, perform) in [
        ("UIStoryboardModalSegue", modal_segue_perform as usize),
        ("UIStoryboardPushSegue", push_segue_perform as usize),
        ("UIStoryboardShowSegue", show_segue_perform as usize),
    ] {
        let class = define_class(name, "UIStoryboardSegue", ROOT_INSTANCE_SIZE);
        methods(class, &[("perform", perform)]);
    }
    let template = define_class("UIStoryboardSegueTemplate", "NSObject", ROOT_INSTANCE_SIZE);
    methods(
        template,
        &[
            ("initWithCoder:", template_init_with_coder as usize),
            ("identifier", template_identifier as usize),
            (
                "destinationViewControllerIdentifier",
                template_destination_identifier as usize,
            ),
            ("viewController", template_view_controller as usize),
            ("setViewController:", template_set_view_controller as usize),
            ("perform:", template_perform as usize),
        ],
    );
    for name in [
        "UIStoryboardModalSegueTemplate",
        "UIStoryboardPushSegueTemplate",
        "UIStoryboardShowSegueTemplate",
    ] {
        define_class(name, "UIStoryboardSegueTemplate", ROOT_INSTANCE_SIZE);
    }
}

// ----- segues -----

/// `-[UIStoryboardSegue initWithIdentifier:source:destination:]`.
extern "C" fn segue_init(this: Id, _: Sel, identifier: Id, source: Id, destination: Id) -> Id {
    property_set_object(this, "identifier", identifier);
    property_set(this, "source", source as u64);
    property_set(this, "destination", destination as u64);
    this
}

/// `+[UIStoryboardSegue segueWithIdentifier:source:destination:performHandler:]`.
extern "C" fn segue_with_handler(class: Class, _: Sel, identifier: Id, source: Id, destination: Id, handler: Id) -> Id {
    let segue = runtime::send(class, "alloc", &[]);
    let segue = runtime::send(
        segue,
        "initWithIdentifier:source:destination:",
        &[identifier, source, destination],
    );
    if handler != 0 {
        property_set(segue, "performHandler", mach::block_copy(handler as *mut _) as u64);
    }
    segue
}

extern "C" fn segue_identifier(this: Id, _: Sel) -> Id {
    get_id(this, "identifier")
}

extern "C" fn segue_source(this: Id, _: Sel) -> Id {
    get_id(this, "source")
}

extern "C" fn segue_destination(this: Id, _: Sel) -> Id {
    get_id(this, "destination")
}

/// `-[UIStoryboardSegue perform]`: invokes the perform handler block if one was attached.
extern "C" fn segue_perform(this: Id, _: Sel) {
    let handler = get_id(this, "performHandler");
    if handler != 0 {
        unsafe { mach::call_block(handler) };
    }
}

/// Presents the segue's destination controller modally over its source controller.
extern "C" fn modal_segue_perform(this: Id, _: Sel) {
    let (source, destination) = (get_id(this, "source"), get_id(this, "destination"));
    if source != 0 && destination != 0 {
        runtime::send(
            source,
            "presentViewController:animated:completion:",
            &[destination, 1, 0],
        );
    }
}

/// Pushes the segue's destination controller onto the source's navigation controller.
extern "C" fn push_segue_perform(this: Id, _: Sel) {
    let (source, destination) = (get_id(this, "source"), get_id(this, "destination"));
    let navigation = if source == 0 {
        0
    } else {
        runtime::send(source, "navigationController", &[])
    };
    if navigation != 0 && destination != 0 {
        runtime::send(navigation, "pushViewController:animated:", &[destination, 1]);
    } else {
        crate::log!(
            "push segue {}: its source is in no navigation controller",
            get_text(this, "identifier")
        );
    }
}

/// Pushes when the source belongs to a navigation controller and presents modally otherwise.
extern "C" fn show_segue_perform(this: Id, selector: Sel) {
    let source = get_id(this, "source");
    if source != 0 && runtime::send(source, "navigationController", &[]) != 0 {
        push_segue_perform(this, selector);
    } else {
        modal_segue_perform(this, selector);
    }
}

// ----- segue templates -----

/// `-[UIStoryboardSegueTemplate initWithCoder:]`.
extern "C" fn template_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    for (key, stored) in [
        ("UIIdentifier", "identifier"),
        ("UIDestinationViewControllerIdentifier", "destinationIdentifier"),
        ("UISegueClassName", "segueClassName"),
    ] {
        if let Some(value) = object_for(coder, key) {
            property_set_object(this, stored, value);
        }
    }
    if let Some(style) = integer_for(coder, "UIModalTransitionStyle") {
        property_set(this, "modalTransitionStyle", style as u64 + MODAL_STYLE_BIAS);
    }
    this
}

extern "C" fn template_identifier(this: Id, _: Sel) -> Id {
    get_id(this, "identifier")
}

extern "C" fn template_destination_identifier(this: Id, _: Sel) -> Id {
    get_id(this, "destinationIdentifier")
}

extern "C" fn template_view_controller(this: Id, _: Sel) -> Id {
    get_id(this, "viewController")
}

extern "C" fn template_set_view_controller(this: Id, _: Sel, controller: Id) {
    property_set(this, "viewController", controller as u64);
}

/// Resolves the `UIStoryboardSegue` class to instantiate for `template`.
fn segue_class_for(template: Id) -> Class {
    let custom = get_text(template, "segueClassName");
    if !custom.is_empty() {
        let class = runtime::class_named(&custom);
        if class != 0 {
            return class;
        }
        crate::log!("segue {}: no class {custom}", get_text(template, "identifier"));
    }
    let kind = [
        ("UIStoryboardModalSegueTemplate", "UIStoryboardModalSegue"),
        ("UIStoryboardPushSegueTemplate", "UIStoryboardPushSegue"),
        ("UIStoryboardShowSegueTemplate", "UIStoryboardShowSegue"),
    ]
    .into_iter()
    .find(|(template_class, _)| is_kind_of(template, template_class))
    .map(|(_, segue_class)| segue_class)
    .unwrap_or("UIStoryboardShowSegue");
    runtime::class_named(kind)
}

/// Instantiates the destination scene, lets the source prepare the segue, and performs it.
fn perform_template(template: Id, sender: Id) {
    let source = get_id(template, "viewController");
    let identifier = get_text(template, "identifier");
    let storyboard = if source == 0 {
        0
    } else {
        runtime::send(source, "storyboard", &[])
    };
    if storyboard == 0 {
        crate::log!("segue {identifier}: its view controller is in no storyboard");
        return;
    }
    let destination = runtime::send(
        storyboard,
        "instantiateViewControllerWithIdentifier:",
        &[get_id(template, "destinationIdentifier")],
    );
    if destination == 0 {
        crate::log!("segue {identifier}: no destination");
        return;
    }
    if let Some(style) = property_get(template, "modalTransitionStyle") {
        runtime::send(
            destination,
            "setModalTransitionStyle:",
            &[(style - MODAL_STYLE_BIAS) as usize],
        );
    }
    let segue = runtime::send(segue_class_for(template), "alloc", &[]);
    let segue = runtime::send(
        segue,
        "initWithIdentifier:source:destination:",
        &[get_id(template, "identifier"), source, destination],
    );
    crate::log!(
        "segue {identifier}: {} -> {}",
        string::describe_class_of(source),
        string::describe_class_of(destination)
    );
    runtime::send(source, "prepareForSegue:sender:", &[segue, sender]);
    runtime::send(segue, "perform", &[]);
}

/// `-[UIStoryboardSegueTemplate perform:]`: checks `-shouldPerformSegueWithIdentifier:sender:` first.
extern "C" fn template_perform(this: Id, _: Sel, sender: Id) {
    let source = get_id(this, "viewController");
    if source == 0 {
        return;
    }
    let should = framework_should_perform(source, get_id(this, "identifier"), sender);
    if should {
        perform_template(this, sender);
    }
}

/// Invokes `-shouldPerformSegueWithIdentifier:sender:` returning a `bool`.
fn framework_should_perform(source: Id, identifier: Id, sender: Id) -> bool {
    let selector = runtime::sel("shouldPerformSegueWithIdentifier:sender:");
    match runtime::imp_for(source, selector) {
        Some(implementation) => unsafe {
            std::mem::transmute::<usize, extern "C" fn(Id, Sel, Id, Id) -> bool>(implementation)(
                source, selector, identifier, sender,
            )
        },
        None => true,
    }
}

/// `-[UIViewController performSegueWithIdentifier:sender:]`: runs the matching template directly.
extern "C" fn controller_perform_segue(this: Id, _: Sel, identifier: Id, sender: Id) {
    let name = if identifier == 0 {
        String::new()
    } else {
        string::get(identifier)
    };
    let template = collections::array_items(get_id(this, "segueTemplates"))
        .into_iter()
        .find(|&template| get_text(template, "identifier") == name);
    match template {
        Some(template) => {
            if get_id(template, "viewController") == 0 {
                property_set(template, "viewController", this as u64);
            }
            perform_template(template, sender);
        }
        None => crate::log!("{} {this:#x}: no segue {name}", string::describe_class_of(this)),
    }
}

extern "C" fn should_perform_segue(_this: Id, _: Sel, _identifier: Id, _sender: Id) -> bool {
    true
}

extern "C" fn prepare_for_segue(_this: Id, _: Sel, _segue: Id, _sender: Id) {}
