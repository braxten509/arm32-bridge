//! `AVMediaSelectionOption` and `AVMediaSelectionGroup` classes and filtering helpers.
//!
//! Used by `super::media_selection` and `super::variants` to represent selectable audio and
//! subtitle options and filter them by playability, preferred languages, locale, or characteristics.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, held,
//! object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: option and group state tables, `register`, constructors and queries used
//! by `media_selection`, option handlers, and group/filter handlers.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CHARACTERISTIC_VISUAL: &str = "AVMediaCharacteristicVisual";

/// Immutable details for one `AVMediaSelectionOption`.
pub(super) struct OptionState {
    pub(super) media_type: String,
    pub(super) subtypes: Vec<u32>,
    pub(super) characteristics: Vec<String>,
    pub(super) language_tag: Option<String>,
    pub(super) display_name: String,
    pub(super) playable: bool,
    pub(super) group_id: String,
    pub(super) track_id: i32,
    pub(super) uri: Option<String>,
}

struct GroupState {
    characteristic: String,
    options: Vec<Id>,
    default_option: Id,
    allows_empty: bool,
}

impl Drop for GroupState {
    fn drop(&mut self) {
        for option in self.options.drain(..) {
            counted::release(option);
        }
        counted::release(self.default_option);
    }
}

static OPTIONS: Kind<OptionState> = Kind::new("AVMediaSelectionOption");
static GROUPS: Kind<GroupState> = Kind::new("AVMediaSelectionGroup");

/// Registers `AVMediaSelectionOption` and `AVMediaSelectionGroup`.
pub(super) fn register() {
    OPTIONS.define();
    let option_class = OPTIONS.class();
    methods(
        option_class,
        &[
            ("mediaType", option_media_type as usize),
            ("mediaSubTypes", option_media_subtypes as usize),
            ("hasMediaCharacteristic:", option_has_characteristic as usize),
            ("isPlayable", option_is_playable as usize),
            ("extendedLanguageTag", option_language_tag as usize),
            ("locale", option_locale as usize),
            ("commonMetadata", option_empty_array as usize),
            ("availableMetadataFormats", option_empty_array as usize),
            ("metadataForFormat:", option_metadata_for_format as usize),
            ("displayName", option_display_name as usize),
            ("displayNameWithLocale:", option_display_name_locale as usize),
            (
                "associatedMediaSelectionOptionInMediaSelectionGroup:",
                option_associated as usize,
            ),
            ("propertyList", option_property_list as usize),
            ("copyWithZone:", option_copy as usize),
            ("isEqual:", option_is_equal as usize),
            ("hash", option_hash as usize),
        ],
    );

    GROUPS.define();
    let group_class = GROUPS.class();
    class_methods(
        group_class,
        &[
            (
                "playableMediaSelectionOptionsFromArray:",
                group_filter_playable as usize,
            ),
            (
                "mediaSelectionOptionsFromArray:filteredAndSortedAccordingToPreferredLanguages:",
                group_filter_languages as usize,
            ),
            (
                "mediaSelectionOptionsFromArray:withLocale:",
                group_filter_locale as usize,
            ),
            (
                "mediaSelectionOptionsFromArray:withMediaCharacteristics:",
                group_filter_with_characteristics as usize,
            ),
            (
                "mediaSelectionOptionsFromArray:withoutMediaCharacteristics:",
                group_filter_without_characteristics as usize,
            ),
        ],
    );
    methods(
        group_class,
        &[
            ("options", group_options as usize),
            ("defaultOption", group_default_option as usize),
            ("allowsEmptySelection", group_allows_empty as usize),
            (
                "mediaSelectionOptionWithPropertyList:",
                group_option_with_plist as usize,
            ),
            ("copyWithZone:", group_copy as usize),
        ],
    );
}

/// Allocates a new `AVMediaSelectionOption` (+1 retained).
pub(super) fn make_option(state: OptionState) -> Id {
    OPTIONS.make(state)
}

/// Allocates a new `AVMediaSelectionGroup` taking ownership of `options` and `default_option` (+1).
pub(super) fn make_group(characteristic: &str, options: Vec<Id>, default_option: Id, allows_empty: bool) -> Id {
    GROUPS.make(GroupState {
        characteristic: characteristic.to_string(),
        options,
        default_option,
        allows_empty,
    })
}

/// Returns whether `group` is a live `AVMediaSelectionGroup`.
pub(super) fn is_group(group: Id) -> bool {
    GROUPS.value(group).is_some()
}

/// Returns the characteristic name of `group`, if valid.
pub(super) fn group_characteristic(group: Id) -> Option<String> {
    GROUPS.value(group).map(|state| state.characteristic.clone())
}

/// Returns the default option object of `group`, or 0.
pub(super) fn group_default_option_of(group: Id) -> Id {
    GROUPS.value(group).map_or(0, |state| state.default_option)
}

/// Returns the `(group_id, language_tag, display_name)` of an `AVMediaSelectionOption`, if valid.
pub(super) fn option_identity(option: Id) -> Option<(String, Option<String>, String)> {
    let state = OPTIONS.value(option)?;
    Some((
        state.group_id.clone(),
        state.language_tag.clone(),
        state.display_name.clone(),
    ))
}

/// Returns `(track_id, optional_uri)` identifying the backing media source for an option.
pub(super) fn option_media_target(option: Id) -> Option<(i32, Option<String>)> {
    let state = OPTIONS.value(option)?;
    Some((state.track_id, state.uri.clone()))
}

/// Reports whether `group` permits empty (`nil`) selection.
pub(super) fn group_allows_empty_of(group: Id) -> bool {
    GROUPS.value(group).is_none_or(|state| state.allows_empty)
}

extern "C" fn option_media_type(this: Id, _: Sel) -> Id {
    let text = OPTIONS.value(this).map(|state| state.media_type.as_str()).unwrap_or("");
    counted::autorelease(string::make(text))
}

extern "C" fn option_media_subtypes(this: Id, _: Sel) -> Id {
    let Some(state) = OPTIONS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let numbers: Vec<Id> = state
        .subtypes
        .iter()
        .map(|&code| collections::number_int(i64::from(code)))
        .collect();
    let array = collections::array_autoreleased(&numbers);
    for number in numbers {
        counted::release(number);
    }
    array
}

extern "C" fn option_has_characteristic(this: Id, _: Sel, characteristic: Id) -> bool {
    let wanted = string::get(characteristic);
    OPTIONS.value(this).is_some_and(|state| {
        state.characteristics.iter().any(|item| item == &wanted)
            || (wanted == CHARACTERISTIC_VISUAL && state.media_type == "vide")
    })
}

extern "C" fn option_is_playable(this: Id, _: Sel) -> bool {
    OPTIONS.value(this).is_some_and(|state| state.playable)
}

extern "C" fn option_language_tag(this: Id, _: Sel) -> Id {
    OPTIONS
        .value(this)
        .and_then(|state| state.language_tag.as_deref())
        .map_or(0, |tag| counted::autorelease(string::make(tag)))
}

extern "C" fn option_locale(this: Id, _: Sel) -> Id {
    let Some(tag) = OPTIONS.value(this).and_then(|state| state.language_tag.as_deref()) else {
        return 0;
    };
    let identifier = counted::autorelease(string::make(tag));
    runtime::send(
        runtime::class_named("NSLocale"),
        "localeWithLocaleIdentifier:",
        &[identifier],
    )
}

extern "C" fn option_empty_array(_this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn option_metadata_for_format(_this: Id, _: Sel, _format: Id) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn option_display_name(this: Id, _: Sel) -> Id {
    let name = OPTIONS
        .value(this)
        .map(|state| state.display_name.as_str())
        .unwrap_or("");
    counted::autorelease(string::make(name))
}

extern "C" fn option_display_name_locale(this: Id, selector: Sel, _locale: Id) -> Id {
    option_display_name(this, selector)
}

extern "C" fn option_associated(_this: Id, _: Sel, _group: Id) -> Id {
    0
}

extern "C" fn option_property_list(this: Id, _: Sel) -> Id {
    let Some(state) = OPTIONS.value(this) else {
        return collections::dictionary_from(&[]);
    };
    let mut pairs = vec![
        (
            string::make("MediaSelectionOptionsName"),
            string::make(&state.display_name),
        ),
        (
            string::make("MediaSelectionOptionsType"),
            string::make(&state.media_type),
        ),
        (
            string::make("MediaSelectionOptionsTrackID"),
            collections::number_int(i64::from(state.track_id)),
        ),
    ];
    if let Some(tag) = &state.language_tag {
        pairs.push((string::make("MediaSelectionOptionsLanguage"), string::make(tag)));
    }
    if let Some(uri) = &state.uri {
        pairs.push((string::make("MediaSelectionOptionsURI"), string::make(uri)));
    }
    let dictionary = collections::dictionary_from(&pairs);
    for (key, value) in pairs {
        counted::release(key);
        counted::release(value);
    }
    counted::autorelease(dictionary)
}

extern "C" fn option_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn option_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let (Some(first), Some(second)) = (OPTIONS.value(this), OPTIONS.value(other)) else {
        return false;
    };
    first.media_type == second.media_type
        && first.track_id == second.track_id
        && first.display_name == second.display_name
        && first.language_tag == second.language_tag
}

extern "C" fn option_hash(this: Id, _: Sel) -> usize {
    OPTIONS.value(this).map_or(0, |state| {
        state.display_name.bytes().fold(state.track_id as usize, |hash, byte| {
            hash.wrapping_mul(31).wrapping_add(usize::from(byte))
        })
    })
}

extern "C" fn group_options(this: Id, _: Sel) -> Id {
    GROUPS.value(this).map_or_else(
        || collections::array_autoreleased(&[]),
        |state| collections::array_autoreleased(&state.options),
    )
}

extern "C" fn group_default_option(this: Id, _: Sel) -> Id {
    group_default_option_of(this)
}

extern "C" fn group_allows_empty(this: Id, _: Sel) -> bool {
    GROUPS.value(this).is_none_or(|state| state.allows_empty)
}

extern "C" fn group_option_with_plist(this: Id, _: Sel, plist: Id) -> Id {
    let Some(state) = GROUPS.value(this) else {
        return 0;
    };
    if plist == 0 || !collections::is_dictionary(plist) {
        return 0;
    }
    let wanted_name = string::get(collections::dictionary_named(plist, "MediaSelectionOptionsName"));
    state
        .options
        .iter()
        .copied()
        .find(|&option| {
            OPTIONS
                .value(option)
                .is_some_and(|item| item.display_name == wanted_name)
        })
        .unwrap_or(0)
}

extern "C" fn group_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn group_filter_playable(_: Class, _: Sel, options: Id) -> Id {
    let filtered: Vec<Id> = collections::array_items(options)
        .into_iter()
        .filter(|&option| option_is_playable(option, 0))
        .collect();
    collections::array_autoreleased(&filtered)
}

extern "C" fn group_filter_languages(_: Class, _: Sel, options: Id, languages: Id) -> Id {
    let preferred: Vec<String> = collections::array_items(languages)
        .into_iter()
        .map(|item| string::get(item).to_ascii_lowercase())
        .collect();
    let mut ranked: Vec<(usize, Id)> = Vec::new();
    for option in collections::array_items(options) {
        let Some(tag) = OPTIONS.value(option).and_then(|state| state.language_tag.as_deref()) else {
            continue;
        };
        let lower = tag.to_ascii_lowercase();
        let primary = lower.split('-').next().unwrap_or(&lower);
        if let Some(rank) = preferred.iter().position(|wanted| {
            let wanted_primary = wanted.split('-').next().unwrap_or(wanted);
            wanted == &lower || wanted_primary == primary
        }) {
            ranked.push((rank, option));
        }
    }
    ranked.sort_by_key(|&(rank, _)| rank);
    let ordered: Vec<Id> = ranked.into_iter().map(|(_, option)| option).collect();
    collections::array_autoreleased(&ordered)
}

extern "C" fn group_filter_locale(_: Class, _: Sel, options: Id, locale: Id) -> Id {
    if locale == 0 {
        return collections::array_autoreleased(&[]);
    }
    let identifier = string::get(runtime::send(locale, "localeIdentifier", &[])).to_ascii_lowercase();
    let primary = identifier.split(['-', '_']).next().unwrap_or(&identifier);
    let filtered: Vec<Id> = collections::array_items(options)
        .into_iter()
        .filter(|&option| {
            OPTIONS
                .value(option)
                .and_then(|state| state.language_tag.as_deref())
                .is_some_and(|tag| {
                    let lower = tag.to_ascii_lowercase();
                    let tag_primary = lower.split(['-', '_']).next().unwrap_or(&lower);
                    lower == identifier || tag_primary == primary
                })
        })
        .collect();
    collections::array_autoreleased(&filtered)
}

extern "C" fn group_filter_with_characteristics(_: Class, _: Sel, options: Id, characteristics: Id) -> Id {
    let required: Vec<String> = collections::array_items(characteristics)
        .into_iter()
        .map(string::get)
        .collect();
    let filtered: Vec<Id> = collections::array_items(options)
        .into_iter()
        .filter(|&option| {
            OPTIONS.value(option).is_some_and(|state| {
                required
                    .iter()
                    .all(|wanted| state.characteristics.iter().any(|item| item == wanted))
            })
        })
        .collect();
    collections::array_autoreleased(&filtered)
}

extern "C" fn group_filter_without_characteristics(_: Class, _: Sel, options: Id, characteristics: Id) -> Id {
    let excluded: Vec<String> = collections::array_items(characteristics)
        .into_iter()
        .map(string::get)
        .collect();
    let filtered: Vec<Id> = collections::array_items(options)
        .into_iter()
        .filter(|&option| {
            OPTIONS.value(option).is_some_and(|state| {
                excluded
                    .iter()
                    .all(|banned| !state.characteristics.iter().any(|item| item == banned))
            })
        })
        .collect();
    collections::array_autoreleased(&filtered)
}
