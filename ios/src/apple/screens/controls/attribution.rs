//! `UIEventAttribution` and `UIEventAttributionView`: what an advert's click is remembered by.
//!
//! Used by `super::register`. Uses `super::helpers`, `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the attribution's values.
//!
//! Ad attribution is only recorded by the App Store's services, which are not here: the values are
//! kept and nothing is reported.

use super::helpers::{copied, get_id, view_class, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers the attribution classes.
pub(super) fn register() {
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
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
    view_class("UIEventAttributionView", "UIView");
}

extern "C" fn attribution_init(this: Id, _: Sel, identifier: u8, url: Id, description: Id, purchaser: Id) -> Id {
    property_set(this, "sourceIdentifier", u64::from(identifier));
    property_set_object(this, "destinationURL", copied(url));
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

fn objects_equal(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) & 0xFF != 0)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !runtime::is_kind_of(other, runtime::class_named("UIEventAttribution")) {
        return false;
    }
    source_identifier(this, 0) == source_identifier(other, 0)
        && objects_equal(destination(this, 0), destination(other, 0))
        && objects_equal(source_description(this, 0), source_description(other, 0))
        && objects_equal(purchaser(this, 0), purchaser(other, 0))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let mut sum = usize::from(source_identifier(this, 0));
    for part in [destination(this, 0), source_description(this, 0), purchaser(this, 0)] {
        if part != 0 {
            sum = sum.rotate_left(7) ^ runtime::send(part, "hash", &[]);
        }
    }
    sum
}
