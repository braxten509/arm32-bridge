//! KVO notification dictionary formatting, tracing, and key-path value lookups.
//!
//! Used by `super::observing`. Uses `crate::apple::core_data::{collections, string}` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: change-dictionary constants, `change_value`, `tell`, `kvo_trace`,
//! `describe_chain`, and `value_at`.

use std::sync::OnceLock;

use crate::apple_objects::runtime::{self, Id};

/// `NSKeyValueObservingOptions` flags used when building a KVO change dictionary.
const OPTION_NEW: usize = 1;
const OPTION_OLD: usize = 2;
/// `NSKeyValueChangeSetting` kind value stored in KVO change dictionaries.
const CHANGE_KIND_SETTING: i64 = 1;

/// Boxes nil as `NSNull` for KVO change dictionary entries, as Apple does.
pub(super) fn change_value(value: Id) -> Id {
    if value == 0 {
        runtime::send(runtime::class_named("NSNull"), "null", &[])
    } else {
        value
    }
}

/// Target details for delivering one KVO change notification.
pub(super) struct ChangeNotice<'a> {
    pub(super) observer: Id,
    pub(super) object: Id,
    pub(super) path: &'a str,
    pub(super) options: usize,
    pub(super) context: usize,
    pub(super) new_value: Option<Id>,
    pub(super) old_value: Option<Id>,
    pub(super) prior: bool,
}

/// Delivers one KVO notification with the requested `new`, `old`, and `prior` entries.
pub(super) fn tell_observer(notice: ChangeNotice<'_>) {
    let make_string = crate::apple::core_data::string::make;
    let mut entries = vec![(
        make_string("kind"),
        crate::apple::core_data::collections::number_int(CHANGE_KIND_SETTING),
    )];
    if let Some(new_value) = notice.new_value.filter(|_| notice.options & OPTION_NEW != 0) {
        entries.push((make_string("new"), change_value(new_value)));
    }
    if let Some(old_value) = notice.old_value.filter(|_| notice.options & OPTION_OLD != 0) {
        entries.push((make_string("old"), change_value(old_value)));
    }
    if notice.prior {
        entries.push((
            make_string("notificationIsPrior"),
            crate::apple::core_data::collections::number_bool(true),
        ));
    }
    let change = crate::apple::core_data::collections::dictionary_from(&entries);
    runtime::send(
        notice.observer,
        "observeValueForKeyPath:ofObject:change:context:",
        &[make_string(notice.path), notice.object, change, notice.context],
    );
}

/// Checks whether `IOS_TRACE_KVO=<regex>` matches `path`.
pub(super) fn kvo_trace(path: &str) -> bool {
    static TRACE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    TRACE
        .get_or_init(|| {
            std::env::var("IOS_TRACE_KVO")
                .ok()
                .filter(|pattern| !pattern.is_empty())
                .and_then(|pattern| regex::Regex::new(&pattern).ok())
        })
        .as_ref()
        .is_some_and(|regex| regex.is_match(path))
}

pub(super) fn describe_chain(chain: &[Id]) -> String {
    chain
        .iter()
        .map(|&item| format!("{} {item:#x}", crate::apple::core_data::string::describe_class_of(item)))
        .collect::<Vec<_>>()
        .join(" -> ")
}

pub(super) fn value_at(object: Id, path: &str) -> Id {
    runtime::send(
        object,
        "valueForKeyPath:",
        &[crate::apple::core_data::string::make(path)],
    )
}
