//! Links handed between scenes: their options, contexts, and which scene should take what.
//!
//! Used by `super::register`. Uses `shared`, `core_data::string` and `apple_objects::runtime`.
//!
//! Main parts, in order: the option classes, `register`, the activation conditions, and coding.

use crate::apple::core_data::string;
use crate::apple::screens::controls::get_id;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The two predicates of `UISceneActivationConditions`, under the names they are coded by.
const CAN: &str = "canActivateForTargetContentIdentifierPredicate";
const PREFERS: &str = "prefersToActivateForTargetContentIdentifierPredicate";

const CLASSES: &[Described] = &[
    Described {
        name: "UISceneOpenURLOptions",
        properties: &[
            ("sourceApplication", Copied),
            ("annotation", Strong),
            ("openInPlace", Flag(false)),
            ("eventAttribution", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UIOpenURLContext",
        properties: &[("URL", Copied), ("options", Strong)],
        ..BARE
    },
    Described {
        name: "UISceneOpenExternalURLOptions",
        properties: &[("universalLinksOnly", Flag(false)), ("eventAttribution", Strong)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let conditions = define_class("UISceneActivationConditions", "NSObject", 8);
    class_methods(conditions, &[("supportsSecureCoding", stubs::return_true as usize)]);
    methods(
        conditions,
        &[
            ("init", init as usize),
            (CAN, can as usize),
            ("setCanActivateForTargetContentIdentifierPredicate:", set_can as usize),
            (PREFERS, prefers as usize),
            (
                "setPrefersToActivateForTargetContentIdentifierPredicate:",
                set_prefers as usize,
            ),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    methods(
        runtime::class_named("UIScene"),
        &[
            ("activationConditions", conditions_of as usize),
            ("setActivationConditions:", set_conditions as usize),
            ("subtitle", subtitle as usize),
            ("setSubtitle:", set_subtitle as usize),
        ],
    );
}

fn predicate(value: bool) -> Id {
    let class = runtime::class_named("NSPredicate");
    runtime::send(class, "predicateWithValue:", &[usize::from(value)])
}

/// Until a program says otherwise a scene can take any content and prefers none.
extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set_object(this, CAN, predicate(true));
    property_set_object(this, PREFERS, predicate(false));
    this
}

extern "C" fn can(this: Id, _: Sel) -> Id {
    get_id(this, CAN)
}

extern "C" fn set_can(this: Id, _: Sel, value: Id) {
    property_set_object(this, CAN, value);
}

extern "C" fn prefers(this: Id, _: Sel) -> Id {
    get_id(this, PREFERS)
}

extern "C" fn set_prefers(this: Id, _: Sel, value: Id) {
    property_set_object(this, PREFERS, value);
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for key in [CAN, PREFERS] {
        runtime::send(coder, "encodeObject:forKey:", &[get_id(this, key), string::make(key)]);
    }
}

extern "C" fn decode(this: Id, selector: Sel, coder: Id) -> Id {
    init(this, selector);
    for key in [CAN, PREFERS] {
        let found = runtime::send(coder, "decodeObjectForKey:", &[string::hand_out(key)]);
        if found != 0 {
            property_set_object(this, key, found);
        }
    }
    this
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class: Class = runtime::class_named("UISceneActivationConditions");
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    for key in [CAN, PREFERS] {
        property_set_object(made, key, get_id(this, key));
    }
    made
}

extern "C" fn conditions_of(this: Id, _: Sel) -> Id {
    if get_id(this, "activationConditions") == 0 {
        let class = runtime::class_named("UISceneActivationConditions");
        let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        property_set_object(this, "activationConditions", made);
        runtime::send(made, "release", &[]);
    }
    get_id(this, "activationConditions")
}

extern "C" fn set_conditions(this: Id, _: Sel, value: Id) {
    property_set_object(this, "activationConditions", value);
}

extern "C" fn subtitle(this: Id, _: Sel) -> Id {
    match get_id(this, "subtitle") {
        0 => string::make(""),
        known => known,
    }
}

extern "C" fn set_subtitle(this: Id, _: Sel, value: Id) {
    let copy = runtime::send(value, "copy", &[]);
    property_set_object(this, "subtitle", copy);
    runtime::send(copy, "release", &[]);
}
