//! `UITraitCollection`: a set of traits that never changes.
//!
//! Used by `super` and everything in it. Uses `screens::views` for the screen, `core_data`, `graphics::asset_packs`,
//! `shared` and `apple_objects::runtime`.
//!
//! Each different set is one object, made once. Only sets with a program's own traits are objects of their own.
//!
//! Main parts, in order: the traits and their unspecified values, `register`, `Set` and its objects, the device's
//! traits, the current ones, the makers, and what a collection answers.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::asset_packs::Wanted;
use crate::apple::screens::views::{screen_points, wants_dark};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::call_block;

pub(super) const CLASS: &str = "UITraitCollection";

pub(super) const IDIOM: usize = 0;
/// The display scale, kept as the bits of a double.
pub(super) const SCALE: usize = 1;
pub(super) const HORIZONTAL: usize = 2;
pub(super) const VERTICAL: usize = 3;
pub(super) const STYLE: usize = 4;
pub(super) const DIRECTION: usize = 5;
pub(super) const FORCE_TOUCH: usize = 6;
pub(super) const GAMUT: usize = 7;
pub(super) const CONTRAST: usize = 8;
pub(super) const LEVEL: usize = 9;
pub(super) const WEIGHT: usize = 10;
/// The content size category, as an index into `CATEGORIES`.
pub(super) const CATEGORY: usize = 11;
pub(super) const ACTIVE: usize = 12;
pub(super) const CAPTURE: usize = 13;
pub(super) const TOOLBAR: usize = 14;
pub(super) const RANGE: usize = 15;
pub(super) const LIST: usize = 16;
pub(super) const SPLIT: usize = 17;
pub(super) const TAB_ACCESSORY: usize = 18;
pub(super) const COUNT: usize = 19;

pub(super) type Traits = [i64; COUNT];

/// Each trait's "unspecified" value.
pub(super) const UNSPECIFIED: Traits = [-1, 0, 0, 0, 0, -1, 0, -1, -1, -1, -1, 0, -1, -1, -1, -1, 0, 0, 0];
/// What a program reads where nothing says otherwise.
pub(super) const USUAL: Traits = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
pub(super) const CATEGORIES: [&str; 13] = [
    "_UICTContentSizeCategoryUnspecified",
    "UICTContentSizeCategoryXS",
    "UICTContentSizeCategoryS",
    "UICTContentSizeCategoryM",
    "UICTContentSizeCategoryL",
    "UICTContentSizeCategoryXL",
    "UICTContentSizeCategoryXXL",
    "UICTContentSizeCategoryXXXL",
    "UICTContentSizeCategoryAccessibilityM",
    "UICTContentSizeCategoryAccessibilityL",
    "UICTContentSizeCategoryAccessibilityXL",
    "UICTContentSizeCategoryAccessibilityXXL",
    "UICTContentSizeCategoryAccessibilityXXXL",
];
const PHONE: i64 = 0;
const COMPACT: i64 = 1;
const REGULAR: i64 = 2;
const LIGHT_STYLE: i64 = 1;
pub(super) const DARK_STYLE: i64 = 2;
/// `UIForceTouchCapabilityUnavailable`.
const NO_FORCE_TOUCH: i64 = 1;
/// The narrow side, in points, from which a phone is "regular" wide when turned sideways.
const LARGE_PHONE_SIDE: f64 = 414.0;

/// A trait that is a whole number: its place, and what it is called in makers and getters.
pub(super) const NUMBERS: [(usize, &str); 17] = [
    (IDIOM, "UserInterfaceIdiom"),
    (HORIZONTAL, "HorizontalSizeClass"),
    (VERTICAL, "VerticalSizeClass"),
    (STYLE, "UserInterfaceStyle"),
    (DIRECTION, "LayoutDirection"),
    (FORCE_TOUCH, "ForceTouchCapability"),
    (GAMUT, "DisplayGamut"),
    (CONTRAST, "AccessibilityContrast"),
    (LEVEL, "UserInterfaceLevel"),
    (WEIGHT, "LegibilityWeight"),
    (ACTIVE, "ActiveAppearance"),
    (CAPTURE, "SceneCaptureState"),
    (TOOLBAR, "ToolbarItemPresentationSize"),
    (RANGE, "ImageDynamicRange"),
    (LIST, "ListEnvironment"),
    (SPLIT, "SplitViewControllerLayoutEnvironment"),
    (TAB_ACCESSORY, "TabAccessoryEnvironment"),
];

/// The traits of a collection and a program's own: a dictionary (0 for none).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Set {
    pub(super) traits: Traits,
    pub(super) own: Id,
}

pub(super) const NOTHING: Set = Set {
    traits: UNSPECIFIED,
    own: 0,
};

static MADE: Mutex<Option<HashMap<Traits, Id>>> = Mutex::new(None);
static BY_OBJECT: Mutex<Option<HashMap<Id, Set>>> = Mutex::new(None);
/// The device's current layout direction: 0 left-to-right, 1 right-to-left.
static DEVICE_DIRECTION: AtomicI64 = AtomicI64::new(0);
/// Whether the phone's bold-text accessibility switch is on (`UILegibilityWeightBold`).
static DEVICE_BOLD: AtomicBool = AtomicBool::new(false);
/// Whether the phone's high-contrast accessibility switch is on (`UIAccessibilityContrastHigh`).
static DEVICE_HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);

/// Updates the device's layout direction (`UITraitEnvironmentLayoutDirection`), returning whether it changed.
pub(super) fn set_device_direction(right_to_left: bool) -> bool {
    let value = i64::from(right_to_left);
    DEVICE_DIRECTION.swap(value, Ordering::Relaxed) != value
}

/// Updates the device's legibility weight and contrast traits, returning whether either changed.
pub(super) fn set_device_accessibility(bold: bool, high_contrast: bool) -> bool {
    let bold_changed = DEVICE_BOLD.swap(bold, Ordering::Relaxed) != bold;
    let contrast_changed = DEVICE_HIGH_CONTRAST.swap(high_contrast, Ordering::Relaxed) != high_contrast;
    bold_changed || contrast_changed
}

thread_local! {
    /// What this thread draws or lays out for, or 0 for the device's own.
    static CURRENT: Cell<Id> = const { Cell::new(0) };
}

/// A getter's name for a maker's name of a trait.
pub(super) fn getter(name: &str) -> String {
    let (first, rest) = name.split_at(1);
    format!("{}{rest}", first.to_lowercase())
}

pub(super) fn register() {
    let class = define_class(CLASS, "NSObject", 8);
    class_methods(
        class,
        &[
            ("traitCollectionWithDisplayScale:", with_scale as usize),
            (
                "traitCollectionWithPreferredContentSizeCategory:",
                with_category as usize,
            ),
            ("traitCollectionWithTypesettingLanguage:", with_language as usize),
            ("traitCollectionWithTraitsFromCollections:", merged as usize),
            ("_traitCollectionWithCustomValues:", with_own as usize),
            ("currentTraitCollection", current_message as usize),
            ("setCurrentTraitCollection:", set_current as usize),
        ],
    );
    for (_, name) in NUMBERS {
        class_methods(class, &[(&format!("traitCollectionWith{name}:"), with_number as usize)]);
        methods(class, &[(&getter(name), number as usize)]);
    }
    methods(
        class,
        &[
            ("init", init as usize),
            ("displayScale", scale as usize),
            ("preferredContentSizeCategory", category as usize),
            ("typesettingLanguage", language as usize),
            ("containsTraitsInCollection:", contains as usize),
            (
                "hasDifferentColorAppearanceComparedToTraitCollection:",
                colors_differ as usize,
            ),
            ("performAsCurrentTraitCollection:", perform_as_current as usize),
            ("_customValues", own_values as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("copyWithZone:", copy as usize),
            ("dealloc", dealloc as usize),
        ],
    );
}

// ----- Sets and their objects -----

fn with_objects<Answer>(action: impl FnOnce(&mut HashMap<Id, Set>) -> Answer) -> Answer {
    let mut objects = BY_OBJECT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(objects.get_or_insert_with(HashMap::new))
}

/// The one collection holding `traits`.
fn interned(traits: Traits) -> Id {
    let made = || MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&known) = made().get_or_insert_with(HashMap::new).get(&traits) {
        return known;
    }
    let object = runtime::alloc_instance(runtime::class_named(CLASS));
    let kept = *made().get_or_insert_with(HashMap::new).entry(traits).or_insert(object);
    with_objects(|objects| objects.insert(kept, Set { traits, own: 0 }));
    kept
}

/// A collection with these traits: the shared one, or an autoreleased one of its own.
pub(super) fn object_of(set: Set) -> Id {
    if set.own == 0 {
        return interned(set.traits);
    }
    let object = runtime::alloc_instance(runtime::class_named(CLASS));
    counted::retain(set.own);
    with_objects(|objects| objects.insert(object, set));
    counted::autorelease(object)
}

pub(super) fn set_of(collection: Id) -> Set {
    with_objects(|objects| objects.get(&collection).copied()).unwrap_or(NOTHING)
}

/// `over` where it says something, `under` for the rest.
pub(super) fn merge(under: Set, over: Set) -> Set {
    let mut set = under;
    for (index, value) in over.traits.into_iter().enumerate() {
        if value != UNSPECIFIED[index] {
            set.traits[index] = value;
        }
    }
    set.own = match (under.own, over.own) {
        (own, 0) | (0, own) => own,
        (under, over) if under == over => over,
        (under, over) => {
            let both = counted::autorelease(runtime::send(under, "mutableCopy", &[]));
            runtime::send(both, "addEntriesFromDictionary:", &[over]);
            both
        }
    };
    set
}

fn same_values(one: Id, two: Id) -> bool {
    one == two || (one != 0 && two != 0 && runtime::send(one, "isEqual:", &[two]) as u8 != 0)
}

pub(super) fn same(one: Set, two: Set) -> bool {
    one.traits == two.traits && same_values(one.own, two.own)
}

// ----- The device's traits -----

/// The traits of everything on this device's screen, as the screen is turned now.
pub(super) fn device_traits() -> Traits {
    let device = runtime::send(runtime::class_named("UIDevice"), "currentDevice", &[]);
    let idiom = runtime::send(device, "userInterfaceIdiom", &[]) as i64;
    let (wide, high, scale) = screen_points();
    let sideways = wide > high;
    let (horizontal, vertical) = if idiom != PHONE {
        (REGULAR, REGULAR)
    } else if !sideways {
        (COMPACT, REGULAR)
    } else if high >= LARGE_PHONE_SIDE {
        (REGULAR, COMPACT)
    } else {
        (COMPACT, COMPACT)
    };
    // Standard (sRGB) gamut and range, base level, with live look, direction, text size, and accessibility traits.
    let mut traits = USUAL;
    traits[IDIOM] = idiom;
    traits[SCALE] = scale.to_bits() as i64;
    traits[HORIZONTAL] = horizontal;
    traits[VERTICAL] = vertical;
    traits[STYLE] = if wants_dark() { DARK_STYLE } else { LIGHT_STYLE };
    traits[DIRECTION] = DEVICE_DIRECTION.load(Ordering::Relaxed);
    traits[FORCE_TOUCH] = NO_FORCE_TOUCH;
    traits[CONTRAST] = i64::from(DEVICE_HIGH_CONTRAST.load(Ordering::Relaxed));
    traits[WEIGHT] = i64::from(DEVICE_BOLD.load(Ordering::Relaxed));
    traits[CATEGORY] = crate::apple::screens::controls::dynamic_type::device_category() as i64;
    traits
}

/// The collection describing the device as it is now.
pub(in crate::apple::screens) fn device_collection() -> Id {
    interned(device_traits())
}

/// What a pack should choose its version for: `collection`'s traits, and the current ones for the rest.
pub(crate) fn wanted(collection: Id) -> Wanted {
    let Set { traits, .. } = merge(set_of(current()), set_of(collection));
    Wanted {
        scale: f64::from_bits(traits[SCALE] as u64).round().max(1.0) as u16,
        device: (traits[IDIOM] + 1) as u16,
        dark: traits[STYLE] == DARK_STYLE,
        width_class: traits[HORIZONTAL] as u16,
        height_class: traits[VERTICAL] as u16,
    }
}

// ----- The current ones -----

/// What this thread draws or lays out for.
pub(super) fn current() -> Id {
    match CURRENT.get() {
        0 => device_collection(),
        chosen => chosen,
    }
}

/// Whether this thread draws for anything else than the plain device.
pub(super) fn is_special() -> bool {
    CURRENT.get() != 0
}

/// Changes the current one and answers the last; 0 is the device's own.
pub(super) fn exchange_current(collection: Id) -> Id {
    CURRENT.replace(collection)
}

extern "C" fn current_message(_: Class, _: Sel) -> Id {
    current()
}

extern "C" fn set_current(_: Class, _: Sel, collection: Id) {
    let own = if collection == device_collection() {
        0
    } else {
        collection
    };
    // Kept for as long as the program runs: a set of its own might go away otherwise.
    if own != 0 && set_of(own).own != 0 {
        counted::retain(own);
    }
    exchange_current(own);
}

extern "C" fn perform_as_current(this: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let before = exchange_current(if this == device_collection() { 0 } else { this });
    // A `void (^)(void)` block.
    unsafe { call_block(block) };
    exchange_current(before);
}

// ----- Makers -----

pub(super) fn single(index: usize, value: i64) -> Set {
    let mut set = NOTHING;
    set.traits[index] = value;
    set
}

/// The place of a trait in the name of the message that asks for it or sets it.
pub(super) fn index_in(selector: Sel) -> Option<usize> {
    let name = runtime::lock().sel_name(selector).trim_end_matches(':').to_string();
    let part = ["traitCollectionWith", "set"]
        .iter()
        .find_map(|start| name.strip_prefix(start));
    let is_it = |known: &str| part.map_or_else(|| getter(known) == name, |part| part == known);
    NUMBERS.iter().find(|(_, known)| is_it(known)).map(|(index, _)| *index)
}

extern "C" fn with_number(_: Class, selector: Sel, value: i64) -> Id {
    index_in(selector).map_or_else(|| object_of(NOTHING), |index| object_of(single(index, value)))
}

extern "C" fn with_scale(_: Class, _: Sel, value: f64) -> Id {
    object_of(single(SCALE, value.to_bits() as i64))
}

/// The number kept for a content size category.
pub(super) fn category_number(name: Id) -> i64 {
    let name = if name == 0 { String::new() } else { string::get(name) };
    CATEGORIES.iter().position(|&known| known == name).unwrap_or(0) as i64
}

extern "C" fn with_category(_: Class, _: Sel, name: Id) -> Id {
    object_of(single(CATEGORY, category_number(name)))
}

/// Under which name the language of the letters is kept beside a program's own traits.
pub(super) const LANGUAGE: &str = "UITraitTypesettingLanguage";

/// A set with one value of a program's own.
pub(super) fn single_own(key: &str, value: Id) -> Set {
    let map = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    if value != 0 {
        runtime::send(map, "setObject:forKey:", &[value, string::hand_out(key)]);
    }
    Set { own: map, ..NOTHING }
}

extern "C" fn with_language(_: Class, _: Sel, language: Id) -> Id {
    object_of(single_own(LANGUAGE, language))
}

extern "C" fn with_own(_: Class, _: Sel, values: Id) -> Id {
    let copy = counted::autorelease(runtime::send(values, "copy", &[]));
    object_of(Set { own: copy, ..NOTHING })
}

/// Later collections win wherever they specify a trait.
extern "C" fn merged(_: Class, _: Sel, list: Id) -> Id {
    let all = collections::array_items(list).into_iter();
    object_of(all.fold(NOTHING, |under, over| merge(under, set_of(over))))
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    with_objects(|objects| objects.insert(this, NOTHING));
    this
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    // A shared one stays, however often a program lets go of it.
    let is_shared = {
        let made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        made.as_ref()
            .is_some_and(|made| made.values().any(|&shared| shared == this))
    };
    if !is_shared {
        let set = with_objects(|objects| objects.remove(&this)).unwrap_or(NOTHING);
        counted::release(set.own);
        crate::apple::screens::controls::object_dealloc(this, selector);
    }
}

// ----- What a collection answers -----

/// A trait as programs read it, with the usual value where a collection says nothing about newer ones.
pub(super) fn read(set: Set, index: usize) -> i64 {
    set.traits[index]
}

extern "C" fn number(this: Id, selector: Sel) -> i64 {
    index_in(selector).map_or(0, |index| read(set_of(this), index))
}

extern "C" fn scale(this: Id, _: Sel) -> f64 {
    f64::from_bits(set_of(this).traits[SCALE] as u64)
}

pub(super) fn category_name(number: i64) -> Id {
    string::hand_out(CATEGORIES.get(number as usize).copied().unwrap_or(CATEGORIES[0]))
}

extern "C" fn category(this: Id, _: Sel) -> Id {
    category_name(set_of(this).traits[CATEGORY])
}

/// A program's own value under a name, or 0.
pub(super) fn own_value(set: Set, key: &str) -> Id {
    match set.own {
        0 => 0,
        own => runtime::send(own, "objectForKey:", &[string::hand_out(key)]),
    }
}

extern "C" fn language(this: Id, _: Sel) -> Id {
    match own_value(set_of(this), LANGUAGE) {
        0 => string::hand_out(""),
        language => language,
    }
}

extern "C" fn own_values(this: Id, _: Sel) -> Id {
    match set_of(this).own {
        0 => runtime::send(runtime::class_named("NSDictionary"), "dictionary", &[]),
        own => own,
    }
}

/// Whether every trait `other` specifies has the same value here.
extern "C" fn contains(this: Id, _: Sel, other: Id) -> bool {
    let (own, asked) = (set_of(this), set_of(other));
    other == 0 || same(merge(own, asked), own)
}

extern "C" fn colors_differ(this: Id, _: Sel, other: Id) -> bool {
    let (own, asked) = (set_of(this).traits, set_of(other).traits);
    [STYLE, GAMUT, CONTRAST, LEVEL, ACTIVE]
        .iter()
        .any(|&index| own[index] != asked[index])
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    let is_one = |object: Id| with_objects(|objects| objects.contains_key(&object));
    this == other || (is_one(other) && same(set_of(this), set_of(other)))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let traits = set_of(this).traits;
    traits
        .iter()
        .fold(17, |all, &value| all.wrapping_mul(31).wrapping_add(value as usize))
}
