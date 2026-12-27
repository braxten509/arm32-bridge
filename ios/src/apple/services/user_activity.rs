//! `NSUserActivity`: what the player is doing, as handed to Handoff and search.
//!
//! Used by `crate::apple::register`. There is no other device or search index here, so activities
//! keep everything they are given and continuation streams answer "not available".
//!
//! Uses `crate::apple::core_data::{collections, run_loop, string}`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach` (keeping the completion block), and `crate::apple::services::extras`.
//!
//! Main parts, in order: `register`, creation, the stored properties, user info, and the
//! continuation-stream answer.

use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set_copy, property_set_new, property_set_object,
};
use crate::apple::shared::stubs::return_nothing;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;
const ACTIVITY_TYPE: &str = "activityType";
const USER_INFO: &str = "activityUserInfo";
const WEB_PAGE: &str = "webpageURL";
/// `NSUserActivityConnectionUnavailableError`.
const CONNECTION_UNAVAILABLE: isize = 4609;
const INVALID_ARGUMENT: &str = "NSInvalidArgumentException";

/// Registers `NSUserActivity`.
pub fn register(_registry: &mut Registry) {
    let class = define_class("NSUserActivity", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithActivityType:", init_with_type as usize),
            ("activityType", activity_type as usize),
            ("title", title as usize),
            ("setTitle:", set_title as usize),
            ("userInfo", user_info as usize),
            ("setUserInfo:", set_user_info as usize),
            ("addUserInfoEntriesFromDictionary:", add_entries as usize),
            ("requiredUserInfoKeys", required_keys as usize),
            ("setRequiredUserInfoKeys:", set_required_keys as usize),
            ("keywords", keywords as usize),
            ("setKeywords:", set_keywords as usize),
            ("webpageURL", web_page as usize),
            ("setWebpageURL:", set_web_page as usize),
            ("referrerURL", referrer as usize),
            ("setReferrerURL:", set_referrer as usize),
            ("expirationDate", expiration as usize),
            ("setExpirationDate:", set_expiration as usize),
            ("targetContentIdentifier", target_content as usize),
            ("setTargetContentIdentifier:", set_target_content as usize),
            ("persistentIdentifier", persistent_identifier as usize),
            ("setPersistentIdentifier:", set_persistent_identifier as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("needsSave", needs_save as usize),
            ("setNeedsSave:", set_needs_save as usize),
            ("supportsContinuationStreams", supports_streams as usize),
            ("setSupportsContinuationStreams:", set_supports_streams as usize),
            ("isEligibleForHandoff", for_handoff as usize),
            ("setEligibleForHandoff:", set_for_handoff as usize),
            ("isEligibleForSearch", for_search as usize),
            ("setEligibleForSearch:", set_for_search as usize),
            ("isEligibleForPublicIndexing", for_indexing as usize),
            ("setEligibleForPublicIndexing:", set_for_indexing as usize),
            ("isEligibleForPrediction", for_prediction as usize),
            ("setEligibleForPrediction:", set_for_prediction as usize),
            ("becomeCurrent", return_nothing as usize),
            ("resignCurrent", return_nothing as usize),
            ("invalidate", return_nothing as usize),
            ("getContinuationStreamsWithCompletionHandler:", streams as usize),
        ],
    );
}

fn init_named(this: Id, name: Id) -> Id {
    if name == 0 || string::get(name).is_empty() {
        collections::raise_named(INVALID_ARGUMENT, "NSUserActivity needs an activity type".into());
        return 0;
    }
    set_copy(this, ACTIVITY_TYPE, name);
    this
}

extern "C" fn init_with_type(this: Id, _: Sel, name: Id) -> Id {
    init_named(this, name)
}

/// Without a type, the app's first declared `NSUserActivityTypes` entry is used.
extern "C" fn init(this: Id, _: Sel) -> Id {
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let key = string::make("NSUserActivityTypes");
    let declared = runtime::send(bundle, "objectForInfoDictionaryKey:", &[key]);
    let first = if declared != 0 && collections::is_array(declared) {
        collections::array_items(declared).first().copied().unwrap_or(0)
    } else {
        0
    };
    init_named(this, first)
}

extern "C" fn activity_type(this: Id, _: Sel) -> Id {
    property_get(this, ACTIVITY_TYPE).unwrap_or(0) as Id
}

define_property!(title, set_title, "activityTitle", copy, 0);
define_property!(required_keys, set_required_keys, "requiredUserInfoKeys", copy, 0);
define_property!(keywords, set_keywords, "activityKeywords", copy, 0);
define_property!(referrer, set_referrer, "referrerURL", copy, 0);
define_property!(expiration, set_expiration, "expirationDate", copy, 0);
define_property!(target_content, set_target_content, "targetContentIdentifier", copy, 0);
define_property!(
    persistent_identifier,
    set_persistent_identifier,
    "persistentIdentifier",
    copy,
    0
);
define_property!(delegate, set_delegate, "activityDelegate", assign, 0);
define_property!(needs_save, set_needs_save, "needsSave", bool, false);
define_property!(
    supports_streams,
    set_supports_streams,
    "continuationStreams",
    bool,
    false
);
define_property!(for_handoff, set_for_handoff, "eligibleForHandoff", bool, true);
define_property!(for_search, set_for_search, "eligibleForSearch", bool, false);
define_property!(for_indexing, set_for_indexing, "eligibleForPublicIndexing", bool, false);
define_property!(for_prediction, set_for_prediction, "eligibleForPrediction", bool, false);

extern "C" fn web_page(this: Id, _: Sel) -> Id {
    property_get(this, WEB_PAGE).unwrap_or(0) as Id
}

/// Only web links can be handed to another device.
extern "C" fn set_web_page(this: Id, _: Sel, url: Id) {
    if url != 0 {
        let scheme = string::get(runtime::send(url, "scheme", &[])).to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            collections::raise_named(INVALID_ARGUMENT, "webpageURL must be an http or https URL".into());
            return;
        }
    }
    property_set_object(this, WEB_PAGE, url);
}

extern "C" fn user_info(this: Id, _: Sel) -> Id {
    property_get(this, USER_INFO).unwrap_or(0) as Id
}

extern "C" fn set_user_info(this: Id, _: Sel, entries: Id) {
    set_copy(this, USER_INFO, entries);
}

/// Stores a copy of `value`, as the copying property setters do.
fn set_copy(this: Id, key: &'static str, value: Id) {
    let copied = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_copy(this, key, value, copied);
}

extern "C" fn add_entries(this: Id, selector: Sel, entries: Id) {
    if entries == 0 {
        return;
    }
    let mut pairs = match user_info(this, selector) {
        0 => Vec::new(),
        current => collections::dictionary_pairs(current),
    };
    for (key, value) in collections::dictionary_pairs(entries) {
        let existing = pairs
            .iter()
            .position(|&(known, _)| runtime::send(known, "isEqual:", &[key]) & 0xFF != 0);
        match existing {
            Some(at) => pairs[at].1 = value,
            None => pairs.push((key, value)),
        }
    }
    property_set_new(this, USER_INFO, collections::dictionary_from(&pairs));
}

/// Answers later, on the main thread, with no streams and a "connection unavailable" error.
extern "C" fn streams(_: Id, _: Sel, handler: usize) {
    if handler == 0 {
        return;
    }
    let held = block_copy(handler as *mut BlockHeader) as usize;
    run_loop::post(Work::Native(Box::new(move || {
        let error = extras::error_autoreleased(
            "NSCocoaErrorDomain",
            CONNECTION_UNAVAILABLE,
            "No device is asking to continue this activity.",
        );
        let header = held as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(held, 0, 0, error);
        block_release(held as *mut BlockHeader);
    })));
}
