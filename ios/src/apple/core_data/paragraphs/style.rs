//! `NSParagraphStyle` and `NSMutableParagraphStyle`: how a paragraph is set.
//!
//! Used by `super::register`, `crate::apple::core_data::rich_text`, and games through `NSAttributedString`.
//! Uses `super::tab`, `crate::apple::core_data::{collections, numbers, string}` and
//! `crate::apple::shared::stored_settings`, which keeps the plain settings.
//!
//! Main parts, in order: the settings and what Apple calls them in saved files, `register`, copying and comparing,
//! tabs, saving, and the description.

use super::tab;
use crate::apple::core_data::{collections, numbers, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple::shared::stored_settings::{copy_settings, stored_setting, stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const NATURAL_ALIGNMENT: isize = 4;
const NATURAL_DIRECTION: isize = -1;
const HASH_MULTIPLIER: usize = 31;
/// New paragraphs have twelve tabs, this many points apart.
const USUAL_TABS: usize = 12;
const USUAL_TAB_DISTANCE: f64 = 28.0;
/// Each setting with its name in saved files.
const SETTINGS: [(&str, Setting, &str); 18] = [
    ("alignment", Setting::Integer(NATURAL_ALIGNMENT), "NSAlignment"),
    ("lineSpacing", Setting::Number(0.0), "NSLineSpacing"),
    ("paragraphSpacing", Setting::Number(0.0), "NSParagraphSpacing"),
    (
        "paragraphSpacingBefore",
        Setting::Number(0.0),
        "NSParagraphSpacingBefore",
    ),
    ("headIndent", Setting::Number(0.0), "NSHeadIndent"),
    ("tailIndent", Setting::Number(0.0), "NSTailIndent"),
    ("firstLineHeadIndent", Setting::Number(0.0), "NSFirstLineHeadIndent"),
    ("minimumLineHeight", Setting::Number(0.0), "NSMinLineHeight"),
    ("maximumLineHeight", Setting::Number(0.0), "NSMaxLineHeight"),
    ("lineHeightMultiple", Setting::Number(0.0), "NSLineHeightMultiple"),
    ("lineBreakMode", Setting::Integer(0), "NSLineBreakMode"),
    ("defaultTabInterval", Setting::Number(0.0), "NSDefaultTabInterval"),
    (
        "baseWritingDirection",
        Setting::Integer(NATURAL_DIRECTION),
        "NSWritingDirection",
    ),
    ("hyphenationFactor", Setting::Single(0.0), "NSHyphenationFactor"),
    (
        "usesDefaultHyphenation",
        Setting::Flag(false),
        "NSUsesDefaultHyphenation",
    ),
    (
        "allowsDefaultTighteningForTruncation",
        Setting::Flag(false),
        "NSAllowsTighteningForTruncation",
    ),
    ("lineBreakStrategy", Setting::Integer(0), "NSLineBreakStrategy"),
    ("textLists", Setting::Copied, "NSTextLists"),
];
const TABS: &str = "tabStops";
const TABS_IN_FILES: &str = "NSTabStops";
const ALIGNMENTS: [&str; 5] = ["Left", "Center", "Right", "Justified", "Natural"];
const LINE_BREAKS: [&str; 6] = [
    "WordWrapping",
    "CharWrapping",
    "Clipping",
    "TruncatingHead",
    "TruncatingTail",
    "TruncatingMiddle",
];

fn plain_settings() -> Vec<(&'static str, Setting)> {
    SETTINGS.iter().map(|&(name, setting, _)| (name, setting)).collect()
}

pub(super) fn register() {
    let style = define_class("NSParagraphStyle", "NSObject", 8);
    let mutable = define_class("NSMutableParagraphStyle", "NSParagraphStyle", 8);
    stored_settings(style, &plain_settings());
    class_methods(
        style,
        &[
            ("defaultParagraphStyle", default_style as usize),
            ("defaultWritingDirectionForLanguage:", direction_for_language as usize),
            ("supportsSecureCoding", supports_secure_coding as usize),
        ],
    );
    methods(
        style,
        &[
            ("textLists", text_lists as usize),
            ("tabStops", tab_stops as usize),
            ("copyWithZone:", copy as usize),
            ("mutableCopyWithZone:", mutable_copy as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
        ],
    );
    methods(
        mutable,
        &[
            ("setParagraphStyle:", set_style as usize),
            ("setTabStops:", set_tab_stops as usize),
            ("addTabStop:", add_tab_stop as usize),
            ("removeTabStop:", remove_tab_stop as usize),
        ],
    );
}

/// The value of a setting, also while nobody has set it.
pub(in crate::apple::core_data) fn word(style: Id, name: &str) -> u64 {
    stored_setting(style, name).unwrap_or_else(|| {
        let known = SETTINGS.iter().find(|(known, _, _)| *known == name);
        known.map_or(0, |(_, setting, _)| first_value(*setting))
    })
}

pub(in crate::apple::core_data) fn number(style: Id, name: &str) -> f64 {
    f64::from_bits(word(style, name))
}

/// Tells a new style one of its measures.
pub(in crate::apple::core_data) fn set_number(style: Id, name: &'static str, value: f64) {
    property_set(style, name, value.to_bits());
}

fn first_value(setting: Setting) -> u64 {
    match setting {
        Setting::Integer(value) => value as u64,
        Setting::Number(value) => value.to_bits(),
        Setting::Single(value) => f64::from(value).to_bits(),
        Setting::Flag(value) => value as u64,
        Setting::Object | Setting::Copied | Setting::Weak => 0,
    }
}

fn clone_as(this: Id, class_name: &str) -> Id {
    let clone = runtime::alloc_instance(runtime::class_named(class_name));
    take_over(this, clone);
    clone
}

fn take_over(from: Id, to: Id) {
    copy_settings(from, to, &plain_settings());
    if let Some(tabs) = stored_setting_object(from) {
        property_set_object(to, TABS, tabs);
    }
}

/// The tabs somebody set, if anybody did.
fn stored_setting_object(style: Id) -> Option<Id> {
    crate::apple::shared::properties::property_get(style, TABS)
        .map(|tabs| tabs as Id)
        .filter(|&tabs| tabs != 0)
}

extern "C" fn default_style(_: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named("NSParagraphStyle")))
}

extern "C" fn direction_for_language(_: Class, _: Sel, language: Id) -> isize {
    let name = if language == 0 {
        String::new()
    } else {
        string::get(language)
    };
    let name = name.split(['-', '_']).next().unwrap_or_default();
    isize::from(
        [
            "ar", "dv", "fa", "he", "iw", "ji", "ks", "ku", "ps", "sd", "ug", "ur", "yi",
        ]
        .contains(&name),
    )
}

extern "C" fn supports_secure_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_as(this, "NSParagraphStyle")
}

extern "C" fn mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_as(this, "NSMutableParagraphStyle")
}

extern "C" fn set_style(this: Id, _: Sel, other: Id) {
    if other != 0 {
        take_over(other, this);
    }
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    let same_object = |left: Id, right: Id| left == right || runtime::send(left, "isEqual:", &[right]) & 0xFF != 0;
    this == other
        || (runtime::is_kind_of(other, runtime::class_named("NSParagraphStyle"))
            && SETTINGS.iter().all(|&(name, setting, _)| match setting {
                Setting::Copied => same_object(text_lists(this, 0), text_lists(other, 0)),
                _ => word(this, name) == word(other, name),
            })
            && same_object(tab_stops(this, 0), tab_stops(other, 0)))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let plain = SETTINGS
        .iter()
        .filter(|(_, setting, _)| !matches!(setting, Setting::Copied));
    plain.fold(0, |sum: usize, &(name, _, _)| {
        let value = word(this, name);
        sum.wrapping_mul(HASH_MULTIPLIER)
            .wrapping_add((value ^ (value >> 32)) as usize)
    })
}

/// Never nil, unlike most lists nobody has set.
extern "C" fn text_lists(this: Id, _: Sel) -> Id {
    match word(this, "textLists") as Id {
        0 => counted::autorelease(collections::array_from(&[])),
        lists => lists,
    }
}

pub(in crate::apple::core_data) extern "C" fn tab_stops(this: Id, _: Sel) -> Id {
    stored_setting_object(this).unwrap_or_else(|| {
        let tabs: Vec<Id> = (1..=USUAL_TABS)
            .map(|place| tab::make(0, place as f64 * USUAL_TAB_DISTANCE, 0))
            .collect();
        let list = collections::array_from(&tabs);
        tabs.into_iter().for_each(counted::release);
        counted::autorelease(list)
    })
}

pub(in crate::apple::core_data) extern "C" fn set_tab_stops(this: Id, _: Sel, tabs: Id) {
    let copy = match tabs {
        0 => 0,
        _ => runtime::send(tabs, "copy", &[]),
    };
    property_set_object(this, TABS, copy);
    counted::release_extra_copy(copy);
}

fn replace_tabs(this: Id, tabs: &[Id]) {
    let list = collections::array_from(tabs);
    property_set_object(this, TABS, list);
    counted::release(list);
}

/// Tabs stay in the order of their places.
extern "C" fn add_tab_stop(this: Id, _: Sel, added: Id) {
    if added == 0 {
        return;
    }
    let mut tabs = collections::array_items(tab_stops(this, 0));
    let place = tab::location(added, 0);
    let index = tabs.partition_point(|&known| tab::location(known, 0) <= place);
    tabs.insert(index, added);
    replace_tabs(this, &tabs);
}

/// Removes every tab at the same place that ends the same way.
extern "C" fn remove_tab_stop(this: Id, _: Sel, removed: Id) {
    let mut tabs = collections::array_items(tab_stops(this, 0));
    tabs.retain(|&known| runtime::send(known, "isEqual:", &[removed]) & 0xFF == 0);
    replace_tabs(this, &tabs);
}

/// Only what differs from zero is saved, as Apple does it.
extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    for (name, setting, key) in SETTINGS {
        let value = word(this, name);
        let key_text = string::hand_out(key);
        match setting {
            Setting::Integer(first) if first == NATURAL_DIRECTION && value as isize == first => {}
            _ if value == 0 => {}
            Setting::Number(_) | Setting::Single(_) => numbers::encode_double(coder, f64::from_bits(value), key),
            Setting::Flag(_) => {
                runtime::send(coder, "encodeBool:forKey:", &[1, key_text]);
            }
            Setting::Copied => {
                runtime::send(coder, "encodeObject:forKey:", &[value as Id, key_text]);
            }
            _ => {
                runtime::send(coder, "encodeInteger:forKey:", &[value as usize, key_text]);
            }
        }
    }
    if let Some(tabs) = stored_setting_object(this) {
        runtime::send(coder, "encodeObject:forKey:", &[tabs, string::hand_out(TABS_IN_FILES)]);
    }
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    for (name, setting, key) in SETTINGS {
        let key_text = string::hand_out(key);
        let there = runtime::send(coder, "containsValueForKey:", &[key_text]) & 0xFF != 0;
        match setting {
            Setting::Integer(first) if first == NATURAL_DIRECTION && !there => {}
            Setting::Number(_) | Setting::Single(_) => set_number(this, name, numbers::decode_double(coder, key)),
            Setting::Copied => {
                let lists = collections::saved_object(coder, key, &["NSArray", "NSTextList"]);
                property_set_object(this, name, lists);
            }
            Setting::Flag(_) => {
                let flag = runtime::send(coder, "decodeBoolForKey:", &[key_text]) & 0xFF;
                property_set(this, name, flag as u64);
            }
            _ => {
                let value = runtime::send(coder, "decodeIntegerForKey:", &[key_text]);
                property_set(this, name, value as u64);
            }
        }
    }
    let tabs = collections::saved_object(coder, TABS_IN_FILES, &["NSArray", "NSTextTab"]);
    property_set_object(this, TABS, tabs);
    this
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let measure = |name| number(this, name);
    let named = |names: &[&'static str], name| names.get(word(this, name) as usize).copied().unwrap_or("");
    let yes_no = |name| if word(this, name) != 0 { "YES" } else { "NO" };
    let direction = match word(this, "baseWritingDirection") as isize {
        0 => "LeftToRight",
        1 => "RightToLeft",
        _ => "Natural",
    };
    let hyphenation = match word(this, "usesDefaultHyphenation") {
        0 => "",
        _ => ", UsesDefaultHyphenation YES",
    };
    let list = |list: Id| {
        let items: Vec<String> = collections::array_items(list)
            .into_iter()
            .map(|item| format!("\n    {}", string::describe(item)))
            .collect();
        format!("({}\n)", items.join(","))
    };
    string::hand_out(&format!(
        "Alignment {}, LineSpacing {}, ParagraphSpacing {}, ParagraphSpacingBefore {}, HeadIndent {}, TailIndent {}, \
         FirstLineHeadIndent {}, LineHeight {}/{}, LineHeightMultiple {}, LineBreakMode {}, Tabs {}, \
         DefaultTabInterval {}, Blocks (\n), Lists {}, BaseWritingDirection {direction}, HyphenationFactor {}, \
         TighteningForTruncation {}, HeaderLevel 0 LineBreakStrategy {}{hyphenation} PresentationIntents (\n) \
         ListIntentOrdinal 0 CodeBlockIntentLanguageHint ''",
        named(&ALIGNMENTS, "alignment"),
        measure("lineSpacing"),
        measure("paragraphSpacing"),
        measure("paragraphSpacingBefore"),
        measure("headIndent"),
        measure("tailIndent"),
        measure("firstLineHeadIndent"),
        measure("minimumLineHeight"),
        measure("maximumLineHeight"),
        measure("lineHeightMultiple"),
        named(&LINE_BREAKS, "lineBreakMode"),
        list(tab_stops(this, 0)),
        measure("defaultTabInterval"),
        list(text_lists(this, 0)),
        measure("hyphenationFactor"),
        yes_no("allowsDefaultTighteningForTruncation"),
        word(this, "lineBreakStrategy"),
    ))
}
