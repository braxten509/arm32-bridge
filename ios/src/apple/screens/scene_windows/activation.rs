//! Asking for more windows and closing them, on a phone that shows one window at a time.
//!
//! Used by `super::register`. Uses `screens::{controls, touch}`, `services::extras`, `shared`,
//! `core_data::string` and `apple_objects::runtime`.
//!
//! Main parts, in order: the request and option classes, `register`, the application's requests, the
//! activation action and pinch interaction, and dragging a window.
//!
//! An iPhone answers `supportsMultipleScenes` with no. So a request for a new window or to close the
//! only one is refused with that reason, while asking for the window that is there brings it forward.

use crate::apple::core_data::string;
use crate::apple::screens::controls::{call_block_later_releasing, get_id};
use crate::apple::services::extras;
use crate::apple::shared::described::Answer::{Fill, Make};
use crate::apple::shared::described::Kind::{Copied, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `UIMenuElementAttributesHidden`.
const HIDDEN: usize = 1 << 2;
/// How far the fingers spread before a pinch opens a window.
const SPREAD: f64 = 1.3;
/// `UIGestureRecognizerStateEnded`.
const ENDED: isize = 3;

const CLASSES: &[Described] = &[
    Described {
        name: "UISceneActivationRequestOptions",
        properties: &[
            ("requestingScene", Weak),
            ("collectionJoinBehavior", Whole(0)),
            ("placement", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UIWindowSceneActivationRequestOptions",
        parent: "UISceneActivationRequestOptions",
        properties: &[("preferredPresentationStyle", Whole(0))],
        ..BARE
    },
    Described {
        name: "UISceneDestructionRequestOptions",
        ..BARE
    },
    Described {
        name: "UIWindowSceneDestructionRequestOptions",
        parent: "UISceneDestructionRequestOptions",
        // `UIWindowSceneDismissalAnimationStandard`.
        properties: &[("windowDismissalAnimation", Whole(1))],
        ..BARE
    },
    Described {
        name: "UIWindowScenePlacement",
        ..BARE
    },
    Described {
        name: "UIWindowSceneStandardPlacement",
        parent: "UIWindowScenePlacement",
        of_class: &[("standardPlacement", Make(&[]))],
        ..BARE
    },
    Described {
        name: "UIWindowSceneProminentPlacement",
        parent: "UIWindowScenePlacement",
        of_class: &[("prominentPlacement", Make(&[]))],
        ..BARE
    },
    Described {
        name: "UISceneSessionActivationRequest",
        properties: &[
            ("role", Copied),
            ("session", Strong),
            ("userActivity", Strong),
            ("options", Strong),
        ],
        of_class: &[("request", Make(&[])), ("requestWithRole:", Make(&["role"]))],
        ..BARE
    },
    Described {
        name: "UIWindowSceneActivationConfiguration",
        properties: &[("userActivity", Strong), ("options", Strong), ("preview", Strong)],
        of_object: &[("initWithUserActivity:", Fill(&["userActivity"]))],
        ..BARE
    },
    Described {
        name: "UIWindowSceneActivationInteraction",
        properties: &[("view", Weak)],
        ..BARE
    },
    Described {
        name: "UIWindowSceneDragInteraction",
        properties: &[("view", Weak)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    class_methods(
        runtime::class_named("UISceneSessionActivationRequest"),
        &[("requestWithSession:", with_session as usize)],
    );
    methods(
        runtime::class_named("UIApplication"),
        &[
            (
                "activateSceneSessionForRequest:errorHandler:",
                activate_request as usize,
            ),
            (
                "requestSceneSessionActivation:userActivity:options:errorHandler:",
                activate_session as usize,
            ),
            ("requestSceneSessionDestruction:options:errorHandler:", destroy as usize),
            // The system redraws its picture of a window when it wants one; there is no switcher of ours.
            ("requestSceneSessionRefresh:", refresh as usize),
        ],
    );
    register_action();
    register_interactions();
}

// ----- The application's requests -----

fn only_session() -> Id {
    let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    runtime::send(runtime::send(app, "openSessions", &[]), "anyObject", &[])
}

fn refuse(handler: usize) {
    if handler != 0 {
        let error = extras::error("UISceneErrorDomain", 0, "Multiple scenes are not supported");
        call_block_later_releasing(handler, [error, 0, 0], vec![error]);
    }
}

/// Brings the app's window forward, handing its delegate what the request came with.
fn bring_forward(session: Id, activity: Id) {
    let scene = runtime::send(session, "scene", &[]);
    let delegate = runtime::send(scene, "delegate", &[]);
    let continues = "scene:continueUserActivity:";
    if activity != 0 && delegate != 0 && runtime::responds(delegate, continues) {
        runtime::send(delegate, continues, &[scene, activity]);
    }
}

extern "C" fn activate_session(_this: Id, _: Sel, session: Id, activity: Id, _options: Id, handler: usize) {
    if session != 0 && session == only_session() {
        bring_forward(session, activity);
    } else {
        refuse(handler);
    }
}

extern "C" fn activate_request(this: Id, selector: Sel, request: Id, handler: usize) {
    let session = get_id(request, "session");
    let activity = get_id(request, "userActivity");
    activate_session(this, selector, session, activity, 0, handler);
}

extern "C" fn destroy(_this: Id, _: Sel, _session: Id, _options: Id, handler: usize) {
    refuse(handler);
}

extern "C" fn refresh(_this: Id, _: Sel, _session: Id) {}

extern "C" fn with_session(class: Class, _: Sel, session: Id) -> Id {
    let request = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(request, "session", session);
    property_set_object(request, "role", runtime::send(session, "role", &[]));
    runtime::send(request, "autorelease", &[])
}

// ----- The activation action -----

fn register_action() {
    let class = define_class("UIWindowSceneActivationAction", "UIAction", 8);
    class_methods(
        class,
        &[(
            "actionWithIdentifier:alternateAction:configurationProvider:",
            action as usize,
        )],
    );
}

/// Where new windows can't open, the menu shows and does what the alternate action would.
extern "C" fn action(class: Class, _: Sel, name: Id, alternate: Id, _provider: usize) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let (title, image) = if alternate != 0 {
        (
            runtime::send(alternate, "title", &[]),
            runtime::send(alternate, "image", &[]),
        )
    } else {
        // With nothing to do instead, the system leaves it out of the menu.
        runtime::send(made, "setAttributes:", &[HIDDEN]);
        (string::make("Open in New Window"), 0)
    };
    runtime::send(made, "setTitle:", &[title]);
    runtime::send(made, "setImage:", &[image]);
    let name = match name {
        0 => string::make("com.apple.action.new-window"),
        name => name,
    };
    runtime::send(made, "setIdentifier:", &[name]);
    if alternate != 0 {
        property_set_object(made, "handler", get_id(alternate, "handler"));
    }
    runtime::send(made, "autorelease", &[])
}

// ----- The pinch interaction and window dragging -----

fn register_interactions() {
    methods(
        runtime::class_named("UIWindowSceneActivationInteraction"),
        &[
            ("initWithConfigurationProvider:errorHandler:", interaction_init as usize),
            ("willMoveToView:", leave as usize),
            ("didMoveToView:", attach_pinch as usize),
            ("_pinched:", pinched as usize),
        ],
    );
    methods(
        runtime::class_named("UIWindowSceneDragInteraction"),
        &[
            ("willMoveToView:", leave as usize),
            ("didMoveToView:", attach_drag as usize),
            ("gestureForFailureRelationships", drag_gesture as usize),
        ],
    );
}

fn keep_block(this: Id, key: &'static str, block: usize) {
    let copy = match block {
        0 => 0,
        block => runtime::send(block, "copy", &[]),
    };
    property_set_object(this, key, copy);
    runtime::send(copy, "release", &[]);
}

extern "C" fn interaction_init(this: Id, _: Sel, provider: usize, handler: usize) -> Id {
    keep_block(this, "provider", provider);
    keep_block(this, "errorHandler", handler);
    this
}

/// Takes the interaction's gesture off the view it is leaving.
extern "C" fn leave(this: Id, _: Sel, _next: Id) {
    let (view, gesture) = (get_id(this, "view"), get_id(this, "gesture"));
    if view != 0 && gesture != 0 {
        runtime::send(view, "removeGestureRecognizer:", &[gesture]);
    }
}

fn recognizer(class: &str, target: Id, action: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(made, "initWithTarget:action:", &[target, runtime::sel(action)])
}

extern "C" fn attach_pinch(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
    if view == 0 {
        return;
    }
    if get_id(this, "gesture") == 0 {
        let gesture = recognizer("UIPinchGestureRecognizer", this, "_pinched:");
        property_set_object(this, "gesture", gesture);
        runtime::send(gesture, "release", &[]);
    }
    runtime::send(view, "addGestureRecognizer:", &[get_id(this, "gesture")]);
}

/// Fingers spread apart ask for a window, which the phone then refuses.
extern "C" fn pinched(this: Id, _: Sel, gesture: Id) {
    let ended = runtime::send(gesture, "state", &[]) as isize == ENDED;
    if !ended || crate::apple::shared::asking::ask::<f64>(gesture, "scale") < SPREAD {
        return;
    }
    let provider = get_id(this, "provider");
    if provider == 0 {
        return;
    }
    let header = provider as *const BlockHeader;
    // The block takes the interaction and a `CGPoint`, which arrives in two number registers.
    let invoke: extern "C" fn(usize, Id, f64, f64) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    let view = get_id(this, "view");
    let selector = runtime::sel("locationInView:");
    let at = if let Some(implementation) = runtime::imp_for(gesture, selector) {
        // SAFETY: `-[UIGestureRecognizer locationInView:]` takes a view and returns a `CGPoint`.
        let location: extern "C" fn(Id, Sel, Id) -> crate::apple::graphics::geometry::Point =
            unsafe { std::mem::transmute(implementation) };
        location(gesture, selector, view)
    } else {
        crate::apple::graphics::geometry::Point::default()
    };
    if invoke(provider, this, at.x, at.y) != 0 {
        refuse(get_id(this, "errorHandler"));
    }
}

/// A phone's window fills the screen, so the gesture that would move it never starts.
extern "C" fn drag_gesture(this: Id, _: Sel) -> Id {
    if get_id(this, "gesture") == 0 {
        let gesture = recognizer("UIPanGestureRecognizer", this, "_dragged:");
        runtime::send(gesture, "setEnabled:", &[0]);
        property_set_object(this, "gesture", gesture);
        runtime::send(gesture, "release", &[]);
    }
    property_get(this, "gesture").unwrap_or(0) as Id
}

extern "C" fn attach_drag(this: Id, selector: Sel, view: Id) {
    property_set(this, "view", view as u64);
    if view != 0 {
        runtime::send(view, "addGestureRecognizer:", &[drag_gesture(this, selector)]);
    }
}
