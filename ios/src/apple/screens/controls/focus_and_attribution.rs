//! `UIFocusSystem`, `UIEventAttribution`, and `UIEventAttributionView`.
//!
//! Used by `super::register`. Uses `super::helpers`, `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the focus system, and event attribution.
//!
//! An iPhone has no focus system, so asking for one gives nothing. Ad attribution is only recorded
//! by the App Store's services, which are not here: the values are kept and nothing is reported.

use super::helpers::{copied, get_id, view_class, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// How many parents `environment:containsEnvironment:` follows before giving up.
const MAXIMUM_DEPTH: usize = 256;

/// Registers the focus system and the attribution classes.
pub(super) fn register() {
    let focus = define_class("UIFocusSystem", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        focus,
        &[
            ("focusSystemForEnvironment:", focus_system_for as usize),
            ("environment:containsEnvironment:", contains as usize),
        ],
    );
    methods(
        focus,
        &[
            ("focusedItem", stubs::return_nil as usize),
            ("requestFocusUpdateToEnvironment:", stubs::ignore_object as usize),
            ("updateFocusIfNeeded", stubs::return_nothing as usize),
        ],
    );
    let attribution = define_class("UIEventAttribution", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        attribution,
        &[
            (
                "initWithSourceIdentifier:destinationURL:sourceDescription:purchaser:",
                attribution_init as usize,
            ),
            ("sourceIdentifier", source_identifier as usize),
            ("destinationURL", destination as usize),
            ("sourceDescription", source_description as usize),
            ("purchaser", purchaser as usize),
            ("reportEndpoint", stubs::return_nil as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    view_class("UIEventAttributionView", "UIView");
}

extern "C" fn focus_system_for(_: Class, _: Sel, _environment: Id) -> Id {
    0
}

/// Whether `environment` is `inner` or one of its focus parents.
extern "C" fn contains(_: Class, _: Sel, environment: Id, inner: Id) -> bool {
    let mut current = inner;
    for _ in 0..MAXIMUM_DEPTH {
        if current == 0 {
            break;
        }
        if current == environment {
            return true;
        }
        current = if runtime::responds(current, "parentFocusEnvironment") {
            runtime::send(current, "parentFocusEnvironment", &[])
        } else if runtime::responds(current, "nextResponder") {
            runtime::send(current, "nextResponder", &[])
        } else {
            0
        };
    }
    false
}

extern "C" fn attribution_init(this: Id, _: Sel, identifier: u8, url: Id, description: Id, purchaser: Id) -> Id {
    property_set(this, "sourceIdentifier", u64::from(identifier));
    property_set_object(this, "destinationURL", url);
    property_set_object(this, "sourceDescription", copied(description));
    property_set_object(this, "purchaser", copied(purchaser));
    this
}

extern "C" fn source_identifier(this: Id, _: Sel) -> u8 {
    property_get(this, "sourceIdentifier").unwrap_or(0) as u8
}

extern "C" fn destination(this: Id, _: Sel) -> Id {
    get_id(this, "destinationURL")
}

extern "C" fn source_description(this: Id, _: Sel) -> Id {
    get_id(this, "sourceDescription")
}

extern "C" fn purchaser(this: Id, _: Sel) -> Id {
    get_id(this, "purchaser")
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}
