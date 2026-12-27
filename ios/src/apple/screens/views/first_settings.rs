//! Settings that some of Apple's views start with and plain views don't.
//!
//! Used by `super::view` for each new view. Uses `crate::apple::shared::properties` and
//! `crate::apple_objects::runtime`. The values were read from new views on an iPhone.
//!
//! Main parts, in order: the table, `give`.

use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// `UIActivityIndicatorViewStyleMedium`.
const MEDIUM_SPINNER: u64 = 100;

/// A class, the name its setting is kept under, and the first value.
const FIRST_SETTINGS: [(&str, &str, u64); 14] = [
    ("UITableView", "multipleTouch", 0),
    ("UIScrollView", "clips", 1),
    ("UIScrollView", "multipleTouch", 1),
    ("UIPickerView", "clips", 1),
    ("UISegmentedControl", "clips", 1),
    ("UISegmentedControl", "opaque", 0),
    ("UIButton", "opaque", 0),
    ("UITextField", "opaque", 0),
    ("UISlider", "opaque", 0),
    ("UIProgressView", "opaque", 0),
    ("UINavigationBar", "opaque", 0),
    ("UILabel", "contentMode", 7),
    ("UIPageControl", "autoresizingMask", 2),
    ("UIActivityIndicatorView", "style", MEDIUM_SPINNER),
];

/// Gives a new view its class's first settings, keeping what was set before.
pub(super) fn give(view: Id) {
    for (class, setting, value) in FIRST_SETTINGS {
        if property_get(view, setting).is_none() && runtime::is_kind_of(view, runtime::class_named(class)) {
            property_set(view, setting, value);
        }
    }
    if runtime::is_kind_of(view, runtime::class_named("UIActivityIndicatorView")) {
        crate::apple::screens::controls::spinner_show(view);
    }
}
