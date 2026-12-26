//! Small settings and questions that many real programs mention and nothing here answered yet.
//!
//! A setting only has to come back as it was set; where Apple's starts with a value, so does this one.
//!
//! Used by `super::register`, which leaves what a class already answers as it is. Uses
//! `crate::apple::shared::{counted, described, object}`, `crate::apple::core_data::{collections, string}`
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the table, and the few that work something out.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Itself, Nothing, Whole as Says};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Weak, Whole};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `CMAuthorizationStatusAuthorized`.
const MAY_FEEL_MOTION: isize = 3;
/// `MTLHazardTrackingModeUntracked` is what a heap starts with.
const UNTRACKED: isize = 1;

pub(super) fn register() {
    extend(SETTINGS);
    let add = |class: &str, name: &str, function: usize| {
        methods(runtime::class_named(class), &[(name, function)]);
    };
    add("NSHTTPURLResponse", "valueForHTTPHeaderField:", header_value as usize);
    add("NSAutoreleasePool", "addObject:", pool_add as usize);
    class_methods(
        runtime::class_named("NSAutoreleasePool"),
        &[("addObject:", pool_add as usize)],
    );
    add("NSOrderedSet", "intersectsSet:", meets_set as usize);
    add("NSOrderedSet", "isSubsetOfSet:", lies_in_set as usize);
    add("NSOrderedSet", "initWithArray:copyItems:", with_copies as usize);
}

const SETTINGS: &[Described] = &[
    Described {
        name: "UIResponder",
        of_object: &[("canResignFirstResponder", Says(1))],
        ..BARE
    },
    Described {
        name: "UIBarButtonItem",
        properties: &[
            ("hidden", Flag(false)),
            ("selected", Flag(false)),
            ("identifier", Copied),
            ("menu", Strong),
            ("badge", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UINavigationItem",
        properties: &[
            ("subtitle", Copied),
            ("style", Whole(0)),
            ("attributedTitle", Copied),
            ("subtitleView", Strong),
            ("searchController", Strong),
            ("standardAppearance", Copied),
            ("compactAppearance", Copied),
            ("scrollEdgeAppearance", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIToolbar",
        properties: &[
            ("standardAppearance", Copied),
            ("compactAppearance", Copied),
            ("scrollEdgeAppearance", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIPopoverController",
        properties: &[("backgroundColor", Strong)],
        ..BARE
    },
    Described {
        name: "UISearchBar",
        properties: &[("enabled", Flag(true))],
        ..BARE
    },
    Described {
        name: "AVPlayer",
        properties: &[("videoOutput", Strong)],
        ..BARE
    },
    Described {
        name: "AVPlayerItem",
        properties: &[
            ("preferredForwardBufferDuration", Real(0.0)),
            ("canUseNetworkResourcesForLiveStreamingWhilePaused", Flag(false)),
        ],
        of_object: &[
            ("accessLog", Nothing),
            ("errorLog", Nothing),
            ("canStepForward", Says(1)),
            ("canStepBackward", Says(1)),
            ("stepByCount:", Nothing),
            ("currentDate", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVAsset",
        of_object: &[
            ("metadata", EmptyList),
            ("creationDate", Nothing),
            ("isExportable", Says(1)),
        ],
        ..BARE
    },
    Described {
        name: "CTTelephonyNetworkInfo",
        properties: &[
            ("delegate", Weak),
            ("serviceSubscriberCellularProvidersDidUpdateNotifier", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CMMotionManager",
        of_class: &[("authorizationStatus", Says(MAY_FEEL_MOTION))],
        ..BARE
    },
    Described {
        name: "WKWebViewConfiguration",
        properties: &[
            ("mediaPlaybackRequiresUserAction", Flag(true)),
            ("mediaPlaybackAllowsAirPlay", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "CATransition",
        properties: &[("filter", Strong)],
        ..BARE
    },
    Described {
        name: "MTLHeapDescriptor",
        properties: &[("type", Whole(0)), ("hazardTrackingMode", Whole(UNTRACKED))],
        ..BARE
    },
    Described {
        name: "MTLTextureDescriptor",
        properties: &[("hazardTrackingMode", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTLCompileOptions",
        properties: &[
            ("maxTotalThreadsPerThreadgroup", Whole(0)),
            ("enableLogging", Flag(false)),
        ],
        ..BARE
    },
    // A class is one of a kind: a copy of it is the class itself.
    Described {
        name: "NSObject",
        of_class: &[
            ("copyWithZone:", Itself),
            ("mutableCopyWithZone:", Itself),
            ("setVersion:", Nothing),
        ],
        ..BARE
    },
];

// ----- Those that work something out -----

/// Names of headers are the same whatever their capitals.
extern "C" fn header_value(this: Id, _: Sel, name: Id) -> Id {
    let headers = runtime::send(this, "allHeaderFields", &[]);
    if headers == 0 || name == 0 {
        return 0;
    }
    let wanted = string::get(name);
    collections::dictionary_pairs(headers)
        .into_iter()
        .find(|&(known, _)| string::get(known).eq_ignore_ascii_case(&wanted))
        .map_or(0, |(_, value)| value)
}

/// The pool lets go of `object` when it is drained; the object itself was held by its giver.
extern "C" fn pool_add(_this: Class, _: Sel, object: Id) {
    if object != 0 {
        counted::autorelease(object);
    }
}

fn is_in(set: Id, object: Id) -> bool {
    runtime::send(set, "containsObject:", &[object]) & 0xFF != 0
}

extern "C" fn meets_set(this: Id, _: Sel, set: Id) -> bool {
    let objects = collections::array_items(runtime::send(this, "array", &[]));
    set != 0 && objects.into_iter().any(|object| is_in(set, object))
}

extern "C" fn lies_in_set(this: Id, _: Sel, set: Id) -> bool {
    let objects = collections::array_items(runtime::send(this, "array", &[]));
    objects.into_iter().all(|object| set != 0 && is_in(set, object))
}

extern "C" fn with_copies(this: Id, _: Sel, list: Id, copies: bool) -> Id {
    if !copies || list == 0 {
        return runtime::send(this, "initWithArray:", &[list]);
    }
    let copied: Vec<Id> = collections::array_items(list)
        .into_iter()
        .map(|object| counted::autorelease(runtime::send(object, "copy", &[])))
        .collect();
    runtime::send(this, "initWithArray:", &[collections::array_autoreleased(&copied)])
}
