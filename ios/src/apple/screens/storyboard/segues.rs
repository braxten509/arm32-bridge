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

use std::cell::RefCell;

use super::coder::{bool_for, get_id, get_text, integer_for, is_kind_of, object_for, send_with};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::views::{property_get, property_set, property_set_object};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

const ROOT_INSTANCE_SIZE: usize = 8;

thread_local! {
    static EMBEDDING_SCENES: RefCell<Vec<(String, String, String)>> = const { RefCell::new(Vec::new()) };
}

struct EmbedLoad;

impl Drop for EmbedLoad {
    fn drop(&mut self) {
        EMBEDDING_SCENES.with(|loading| loading.borrow_mut().pop());
    }
}

fn embed_key(controller: Id, identifier: &str) -> Option<(String, String, String)> {
    if identifier.is_empty() {
        return None;
    }
    let storyboard = get_id(controller, "storyboard");
    if storyboard == 0 {
        return None;
    }
    let bundle_path = runtime::send(get_id(storyboard, "bundle"), "bundlePath", &[]);
    Some((
        string::get(bundle_path),
        get_text(storyboard, "folder"),
        identifier.to_string(),
    ))
}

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
        ("UIStoryboardEmbedSegue", embed_segue_perform as usize),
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
            ("setContainerView:", template_set_container_view as usize),
            ("setAnchorView:", template_set_anchor_view as usize),
            ("setAnchorBarButtonItem:", template_set_anchor_item as usize),
        ],
    );
    for name in [
        "UIStoryboardModalSegueTemplate",
        "UIStoryboardPushSegueTemplate",
        "UIStoryboardShowSegueTemplate",
        "UIStoryboardPresentationSegueTemplate",
        "UIStoryboardPopoverPresentationSegueTemplate",
        "UIStoryboardPopoverSegueTemplate",
        "UIStoryboardReplaceSegueTemplate",
        "UIStoryboardEmbedSegueTemplate",
        "UIStoryboardUnwindSegueTemplate",
    ] {
        define_class(name, "UIStoryboardSegueTemplate", ROOT_INSTANCE_SIZE);
    }
    super::unwinding::register();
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
///
/// A program's own segue class that calls `super` gets what its storyboard's kind of segue does.
extern "C" fn segue_perform(this: Id, selector: Sel) {
    let handler = get_id(this, "performHandler");
    if handler != 0 {
        unsafe { mach::call_block(handler) };
        return;
    }
    let usual = property_get(this, "usualClass").and_then(|class| runtime::lock().lookup(class as Class, selector));
    if let Some(implementation) = usual {
        let perform: extern "C-unwind" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        perform(this, selector);
    }
}

/// Presents the segue's destination controller modally over its source controller.
extern "C" fn modal_segue_perform(this: Id, _: Sel) {
    let (source, destination) = (get_id(this, "source"), get_id(this, "destination"));
    if source != 0 && destination != 0 {
        runtime::send(
            source,
            "presentViewController:animated:completion:",
            &[destination, animated(this), 0],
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
        runtime::send(
            navigation,
            "pushViewController:animated:",
            &[destination, animated(this)],
        );
    } else {
        crate::log!(
            "push segue {}: its source is in no navigation controller",
            get_text(this, "identifier")
        );
    }
}

/// Lets the source or its container choose how to show the scene.
extern "C" fn show_segue_perform(this: Id, _: Sel) {
    let source = get_id(this, "source");
    let destination = get_id(this, "destination");
    let action = match get_text(this, "actionName").as_str() {
        "showDetailViewController:sender:" => "showDetailViewController:sender:",
        _ => "showViewController:sender:",
    };
    runtime::send(source, action, &[destination, get_id(this, "sender")]);
}

extern "C" fn embed_segue_perform(this: Id, _: Sel) {
    let source = get_id(this, "source");
    let destination = get_id(this, "destination");
    let container = get_id(this, "containerView");
    if source == 0 || destination == 0 || container == 0 {
        return;
    }
    runtime::send(source, "addChildViewController:", &[destination]);
    let view = runtime::send(destination, "view", &[]);
    let bounds: crate::apple::graphics::geometry::Rect = ask(container, "bounds");
    send_with(view, "setFrame:", bounds);
    runtime::send(view, "setAutoresizingMask:", &[18]);
    runtime::send(container, "addSubview:", &[view]);
    runtime::send(destination, "didMoveToParentViewController:", &[source]);
}

fn animated(segue: Id) -> usize {
    property_get(segue, "animates").unwrap_or(1) as usize
}

// ----- segue templates -----

/// `-[UIStoryboardSegueTemplate initWithCoder:]`.
extern "C" fn template_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    for (key, stored) in [
        ("UIIdentifier", "identifier"),
        ("UIDestinationViewControllerIdentifier", "destinationIdentifier"),
        ("UISegueClassName", "segueClassName"),
        ("UIActionName", "actionName"),
        ("UIAction", "unwindAction"),
        ("UISegueAction", "creatorAction"),
        ("UISegueActionName", "creatorAction"),
        ("UIContainerView", "containerView"),
        ("UIAnchorView", "anchorView"),
        ("UIAnchorBarButtonItem", "anchorBarButtonItem"),
        ("UIPassthroughViews", "passthroughViews"),
    ] {
        if let Some(value) = object_for(coder, key) {
            property_set_object(this, stored, value);
        }
    }
    for (key, stored) in [
        ("UIModalTransitionStyle", "modalTransitionStyle"),
        ("UIModalPresentationStyle", "modalPresentationStyle"),
        ("UIPopoverArrowDirections", "arrowDirections"),
        ("UIPermittedArrowDirections", "arrowDirections"),
        ("UIDestinationContainmentContext", "containmentContext"),
        ("UISplitViewControllerIndex", "splitIndex"),
    ] {
        if let Some(value) = integer_for(coder, key) {
            property_set(this, stored, value as u64);
        }
    }
    for (key, stored) in [("UIAnimates", "animates"), ("UIPerformOnViewLoad", "performOnViewLoad")] {
        if let Some(value) = bool_for(coder, key) {
            property_set(this, stored, u64::from(value));
        }
    }
    this
}

extern "C" fn template_set_container_view(this: Id, _: Sel, view: Id) {
    property_set(this, "containerView", view as u64);
}

extern "C" fn template_set_anchor_view(this: Id, _: Sel, view: Id) {
    property_set(this, "anchorView", view as u64);
}

extern "C" fn template_set_anchor_item(this: Id, _: Sel, item: Id) {
    property_set(this, "anchorBarButtonItem", item as u64);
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
    usual_class_for(template).unwrap_or_else(|| runtime::class_named("UIStoryboardShowSegue"))
}

/// The class that does what the template's kind stands for, if it is of a certain kind.
fn usual_class_for(template: Id) -> Option<Class> {
    [
        ("UIStoryboardModalSegueTemplate", "UIStoryboardModalSegue"),
        ("UIStoryboardPushSegueTemplate", "UIStoryboardPushSegue"),
        ("UIStoryboardShowSegueTemplate", "UIStoryboardShowSegue"),
        ("UIStoryboardPresentationSegueTemplate", "UIStoryboardModalSegue"),
        ("UIStoryboardPopoverPresentationSegueTemplate", "UIStoryboardModalSegue"),
        ("UIStoryboardPopoverSegueTemplate", "UIStoryboardModalSegue"),
        ("UIStoryboardReplaceSegueTemplate", "UIStoryboardShowSegue"),
        ("UIStoryboardEmbedSegueTemplate", "UIStoryboardEmbedSegue"),
    ]
    .into_iter()
    .find(|(template_class, _)| is_kind_of(template, template_class))
    .map(|(_, segue_class)| runtime::class_named(segue_class))
}

/// Instantiates the destination scene, lets the source prepare the segue, and performs it.
fn perform_template(template: Id, sender: Id) {
    let source = get_id(template, "viewController");
    let identifier = get_text(template, "identifier");
    if is_kind_of(template, "UIStoryboardUnwindSegueTemplate") {
        super::unwinding::perform(template, source, sender);
        return;
    }
    let storyboard = if source == 0 {
        0
    } else {
        runtime::send(source, "storyboard", &[])
    };
    if storyboard == 0 {
        crate::log!("segue {identifier}: its view controller is in no storyboard");
        return;
    }
    let destination_id = get_id(template, "destinationIdentifier");
    let creator = get_text(template, "creatorAction");
    let destination = if !creator.is_empty() && runtime::responds(source, &creator) {
        super::scenes::controller_with_action(
            storyboard,
            destination_id,
            source,
            runtime::sel(&creator),
            get_id(template, "identifier"),
            sender,
        )
    } else {
        runtime::send(
            storyboard,
            "instantiateViewControllerWithIdentifier:",
            &[destination_id],
        )
    };
    if destination == 0 {
        crate::log!("segue {identifier}: no destination");
        return;
    }
    if let Some(style) = property_get(template, "modalTransitionStyle") {
        runtime::send(destination, "setModalTransitionStyle:", &[style as usize]);
    }
    let popover = is_kind_of(template, "UIStoryboardPopoverPresentationSegueTemplate")
        || is_kind_of(template, "UIStoryboardPopoverSegueTemplate");
    if let Some(style) = property_get(template, "modalPresentationStyle").or(popover.then_some(7)) {
        runtime::send(destination, "setModalPresentationStyle:", &[style as usize]);
    }
    if popover {
        let controller = runtime::send(destination, "popoverPresentationController", &[]);
        for (key, setter) in [
            ("anchorView", "setSourceView:"),
            ("anchorBarButtonItem", "setBarButtonItem:"),
            ("passthroughViews", "setPassthroughViews:"),
            ("arrowDirections", "setPermittedArrowDirections:"),
        ] {
            if let Some(value) = property_get(template, key) {
                runtime::send(controller, setter, &[value as usize]);
            }
        }
        let anchor = get_id(template, "anchorView");
        if anchor != 0 {
            let bounds: crate::apple::graphics::geometry::Rect = ask(anchor, "bounds");
            send_with(controller, "setSourceRect:", bounds);
        }
    }
    let segue = runtime::send(segue_class_for(template), "alloc", &[]);
    let segue = runtime::send(
        segue,
        "initWithIdentifier:source:destination:",
        &[get_id(template, "identifier"), source, destination],
    );
    for key in ["actionName", "containerView", "animates"] {
        if let Some(value) = property_get(template, key) {
            property_set(segue, key, value);
        }
    }
    property_set(segue, "sender", sender as u64);
    if let Some(class) = usual_class_for(template) {
        property_set(segue, "usualClass", class as u64);
    }
    crate::log!(
        "segue {identifier}: {} -> {}",
        string::describe_class_of(source),
        string::describe_class_of(destination)
    );
    runtime::send(source, "prepareForSegue:sender:", &[segue, sender]);
    runtime::send(segue, "perform", &[]);
}

pub(super) fn perform_embedded(controller: Id) {
    let own_key = embed_key(controller, &get_text(controller, "storyboardIdentifier"));
    let mut guard = None;
    if let Some(key) = own_key {
        let pushed = EMBEDDING_SCENES.with(|loading| {
            let mut loading = loading.borrow_mut();
            if loading.contains(&key) {
                false
            } else {
                loading.push(key);
                true
            }
        });
        if !pushed {
            crate::log!(
                "embed segue: circular scene {}",
                get_text(controller, "storyboardIdentifier")
            );
            return;
        }
        guard = Some(EmbedLoad);
    }
    let _guard = guard;
    for template in collections::array_items(get_id(controller, "segueTemplates")) {
        if property_get(template, "performOnViewLoad") != Some(1) {
            continue;
        }
        let target_identifier = get_text(template, "destinationIdentifier");
        if let Some(target_key) = embed_key(controller, &target_identifier) {
            let cyclic = EMBEDDING_SCENES.with(|loading| loading.borrow().contains(&target_key));
            if cyclic {
                crate::log!("embed segue: circular reference to {target_identifier}");
                continue;
            }
        }
        template_set_view_controller(template, 0, controller);
        perform_template(template, 0);
    }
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
