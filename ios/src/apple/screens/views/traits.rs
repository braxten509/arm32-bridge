//! `UITraitCollection`, and the `traitCollection` of views, view controllers, and screens.
//!
//! Used by `views::register`, `named_images` and `scenes`. Uses `super::screen`,
//! `core_data::{collections, string}`, `graphics::asset_packs`, `shared::{object, properties, stubs}`,
//! `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: the traits and their unspecified values, `register`, interned
//! collections, the current device's traits, the factory methods, and the instance methods.
//!
//! Collections never change, so each different set of traits is one object, made once.

use std::collections::HashMap;
use std::sync::Mutex;

use super::screen::screen_points;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::asset_packs::Wanted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{call_block, BlockHeader};

const IDIOM: usize = 0;
/// The display scale, kept as the bits of a double.
const SCALE: usize = 1;
const HORIZONTAL: usize = 2;
const VERTICAL: usize = 3;
const STYLE: usize = 4;
const DIRECTION: usize = 5;
const FORCE_TOUCH: usize = 6;
const GAMUT: usize = 7;
const CONTRAST: usize = 8;
const LEVEL: usize = 9;
const WEIGHT: usize = 10;
/// The content size category, as an index into `CATEGORIES`.
const CATEGORY: usize = 11;
const COUNT: usize = 12;

type Traits = [i64; COUNT];

/// Each trait's "unspecified" value.
const UNSPECIFIED: Traits = [-1, 0, 0, 0, 0, -1, 0, -1, -1, -1, -1, 0];
const CATEGORIES: [&str; 13] = [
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
const DEFAULT_CATEGORY: i64 = 4;
const PHONE: i64 = 0;
const COMPACT: i64 = 1;
const REGULAR: i64 = 2;
const LIGHT_STYLE: i64 = 1;
const DARK_STYLE: i64 = 2;
/// `UIForceTouchCapabilityUnavailable`.
const NO_FORCE_TOUCH: i64 = 1;
/// The narrow side, in points, from which a phone is "regular" wide when turned sideways.
const LARGE_PHONE_SIDE: f64 = 414.0;

static MADE: Mutex<Option<HashMap<Traits, Id>>> = Mutex::new(None);
static BY_OBJECT: Mutex<Option<HashMap<Id, Traits>>> = Mutex::new(None);
/// What `+setCurrentTraitCollection:` chose, or 0 for the device's own.
static CURRENT: Mutex<Id> = Mutex::new(0);

/// Registers `UITraitCollection` and the trait methods of views, controllers, and screens.
pub(super) fn register() {
    let class = define_class("UITraitCollection", "NSObject", 8);
    class_methods(
        class,
        &[
            ("traitCollectionWithUserInterfaceIdiom:", with_idiom as usize),
            ("traitCollectionWithDisplayScale:", with_scale as usize),
            ("traitCollectionWithHorizontalSizeClass:", with_horizontal as usize),
            ("traitCollectionWithVerticalSizeClass:", with_vertical as usize),
            ("traitCollectionWithUserInterfaceStyle:", with_style as usize),
            ("traitCollectionWithLayoutDirection:", with_direction as usize),
            ("traitCollectionWithForceTouchCapability:", with_force_touch as usize),
            ("traitCollectionWithDisplayGamut:", with_gamut as usize),
            ("traitCollectionWithAccessibilityContrast:", with_contrast as usize),
            ("traitCollectionWithUserInterfaceLevel:", with_level as usize),
            ("traitCollectionWithLegibilityWeight:", with_weight as usize),
            (
                "traitCollectionWithPreferredContentSizeCategory:",
                with_category as usize,
            ),
            ("traitCollectionWithTraitsFromCollections:", merged as usize),
            ("currentTraitCollection", current as usize),
            ("setCurrentTraitCollection:", set_current as usize),
        ],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("userInterfaceIdiom", idiom as usize),
            ("displayScale", scale as usize),
            ("horizontalSizeClass", horizontal as usize),
            ("verticalSizeClass", vertical as usize),
            ("userInterfaceStyle", style as usize),
            ("layoutDirection", direction as usize),
            ("forceTouchCapability", force_touch as usize),
            ("displayGamut", gamut as usize),
            ("accessibilityContrast", contrast as usize),
            ("userInterfaceLevel", level as usize),
            ("legibilityWeight", weight as usize),
            ("preferredContentSizeCategory", category as usize),
            ("containsTraitsInCollection:", contains as usize),
            (
                "hasDifferentColorAppearanceComparedToTraitCollection:",
                colors_differ as usize,
            ),
            ("performAsCurrentTraitCollection:", perform_as_current as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    for name in ["UIView", "UIViewController", "UIScreen"] {
        methods(
            runtime::class_named(name),
            &[
                ("traitCollection", of_object as usize),
                ("traitCollectionDidChange:", stubs::ignore_object as usize),
            ],
        );
    }
}

/// The one collection holding `traits`.
fn interned(traits: Traits) -> Id {
    if let Some(&made) = MADE.lock().unwrap().get_or_insert_with(HashMap::new).get(&traits) {
        return made;
    }
    let object = runtime::alloc_instance(runtime::class_named("UITraitCollection"));
    let kept = *MADE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .entry(traits)
        .or_insert(object);
    BY_OBJECT
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(kept, traits);
    kept
}

fn traits_of(collection: Id) -> Traits {
    BY_OBJECT
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(&collection)
        .copied()
        .unwrap_or(UNSPECIFIED)
}

/// The traits of everything on this device's screen, as the screen is turned now.
fn device_traits() -> Traits {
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
    let mut traits = UNSPECIFIED;
    traits[IDIOM] = idiom;
    traits[SCALE] = scale.to_bits() as i64;
    traits[HORIZONTAL] = horizontal;
    traits[VERTICAL] = vertical;
    traits[STYLE] = LIGHT_STYLE;
    traits[DIRECTION] = 0;
    traits[FORCE_TOUCH] = NO_FORCE_TOUCH;
    // Standard (sRGB) gamut, normal contrast, base level, regular weight.
    traits[GAMUT] = 0;
    traits[CONTRAST] = 0;
    traits[LEVEL] = 0;
    traits[WEIGHT] = 0;
    traits[CATEGORY] = DEFAULT_CATEGORY;
    traits
}

/// The collection describing the device as it is now.
pub(super) fn device_collection() -> Id {
    interned(device_traits())
}

/// What a pack should choose its version for: `collection`'s traits, and the device's own for the rest.
pub(crate) fn wanted(collection: Id) -> Wanted {
    let mut traits = device_traits();
    for (index, value) in traits_of(collection).into_iter().enumerate() {
        if value != UNSPECIFIED[index] {
            traits[index] = value;
        }
    }
    Wanted {
        scale: f64::from_bits(traits[SCALE] as u64).round().max(1.0) as u16,
        device: (traits[IDIOM] + 1) as u16,
        dark: traits[STYLE] == DARK_STYLE,
        width_class: traits[HORIZONTAL] as u16,
        height_class: traits[VERTICAL] as u16,
    }
}

extern "C" fn of_object(_this: Id, _: Sel) -> Id {
    device_collection()
}

extern "C" fn current(_: Class, _: Sel) -> Id {
    match *CURRENT.lock().unwrap() {
        0 => device_collection(),
        chosen => chosen,
    }
}

extern "C" fn set_current(_: Class, _: Sel, collection: Id) {
    *CURRENT.lock().unwrap() = collection;
}

extern "C" fn perform_as_current(this: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let before = std::mem::replace(&mut *CURRENT.lock().unwrap(), this);
    // A `void (^)(void)` block.
    unsafe { call_block(block as *const BlockHeader as usize) };
    *CURRENT.lock().unwrap() = before;
}

fn single(index: usize, value: i64) -> Id {
    let mut traits = UNSPECIFIED;
    traits[index] = value;
    interned(traits)
}

extern "C" fn with_idiom(_: Class, _: Sel, value: i64) -> Id {
    single(IDIOM, value)
}

extern "C" fn with_scale(_: Class, _: Sel, value: f64) -> Id {
    single(SCALE, value.to_bits() as i64)
}

extern "C" fn with_horizontal(_: Class, _: Sel, value: i64) -> Id {
    single(HORIZONTAL, value)
}

extern "C" fn with_vertical(_: Class, _: Sel, value: i64) -> Id {
    single(VERTICAL, value)
}

extern "C" fn with_style(_: Class, _: Sel, value: i64) -> Id {
    single(STYLE, value)
}

extern "C" fn with_direction(_: Class, _: Sel, value: i64) -> Id {
    single(DIRECTION, value)
}

extern "C" fn with_force_touch(_: Class, _: Sel, value: i64) -> Id {
    single(FORCE_TOUCH, value)
}

extern "C" fn with_gamut(_: Class, _: Sel, value: i64) -> Id {
    single(GAMUT, value)
}

extern "C" fn with_contrast(_: Class, _: Sel, value: i64) -> Id {
    single(CONTRAST, value)
}

extern "C" fn with_level(_: Class, _: Sel, value: i64) -> Id {
    single(LEVEL, value)
}

extern "C" fn with_weight(_: Class, _: Sel, value: i64) -> Id {
    single(WEIGHT, value)
}

extern "C" fn with_category(_: Class, _: Sel, name: Id) -> Id {
    let name = if name == 0 { String::new() } else { string::get(name) };
    let index = CATEGORIES.iter().position(|&known| known == name).unwrap_or(0);
    single(CATEGORY, index as i64)
}

/// Later collections win wherever they specify a trait.
extern "C" fn merged(_: Class, _: Sel, list: Id) -> Id {
    let mut result = UNSPECIFIED;
    for collection in collections::array_items(list) {
        for (index, value) in traits_of(collection).into_iter().enumerate() {
            if value != UNSPECIFIED[index] {
                result[index] = value;
            }
        }
    }
    interned(result)
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    BY_OBJECT
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(this, UNSPECIFIED);
    this
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    this
}

macro_rules! trait_getter {
    ($name:ident, $index:expr) => {
        extern "C" fn $name(this: Id, _: Sel) -> i64 {
            traits_of(this)[$index]
        }
    };
}
trait_getter!(idiom, IDIOM);
trait_getter!(horizontal, HORIZONTAL);
trait_getter!(vertical, VERTICAL);
trait_getter!(style, STYLE);
trait_getter!(direction, DIRECTION);
trait_getter!(force_touch, FORCE_TOUCH);
trait_getter!(gamut, GAMUT);
trait_getter!(contrast, CONTRAST);
trait_getter!(level, LEVEL);
trait_getter!(weight, WEIGHT);

extern "C" fn scale(this: Id, _: Sel) -> f64 {
    f64::from_bits(traits_of(this)[SCALE] as u64)
}

extern "C" fn category(this: Id, _: Sel) -> Id {
    let index = traits_of(this)[CATEGORY] as usize;
    string::make(CATEGORIES.get(index).copied().unwrap_or(CATEGORIES[0]))
}

/// Whether every trait `other` specifies has the same value here.
extern "C" fn contains(this: Id, _: Sel, other: Id) -> bool {
    let (own, asked) = (traits_of(this), traits_of(other));
    other == 0 || (0..COUNT).all(|index| asked[index] == UNSPECIFIED[index] || asked[index] == own[index])
}

extern "C" fn colors_differ(this: Id, _: Sel, other: Id) -> bool {
    let (own, asked) = (traits_of(this), traits_of(other));
    [STYLE, GAMUT, CONTRAST, LEVEL]
        .iter()
        .any(|&index| own[index] != asked[index])
}
