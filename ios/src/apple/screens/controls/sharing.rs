//! Share sheet activity type names (`UIActivityType...`).
//!
//! Used by `super::register`. Games list these names to leave services out of a share sheet, so
//! the text must be Apple's. Uses `core_data::string` and `loader::symbols`; the older activity
//! types come from `shared::sdk_constants`.
//!
//! Main parts, in order: the name table and `register`.

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

/// Activity types added after iOS 6.
const ACTIVITY_TYPES: [(&str, &str); 7] = [
    (
        "UIActivityTypeAddToReadingList",
        "com.apple.UIKit.activity.AddToReadingList",
    ),
    ("UIActivityTypeAirDrop", "com.apple.UIKit.activity.AirDrop"),
    ("UIActivityTypePostToFlickr", "com.apple.UIKit.activity.PostToFlickr"),
    (
        "UIActivityTypePostToTencentWeibo",
        "com.apple.UIKit.activity.TencentWeibo",
    ),
    ("UIActivityTypePostToVimeo", "com.apple.UIKit.activity.PostToVimeo"),
    ("UIActivityTypeOpenInIBooks", "com.apple.UIKit.activity.OpenInIBooks"),
    ("UIActivityTypeMarkupAsPDF", "com.apple.UIKit.activity.MarkupAsPDF"),
];

/// Registers the activity type constants.
pub(super) fn register(registry: &mut Registry) {
    for (symbol, value) in ACTIVITY_TYPES {
        registry.data(symbol, leak(string::make(value)));
    }
}
