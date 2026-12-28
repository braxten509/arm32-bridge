//! Colors that look different in the light and dark look, and those a program's block chooses.
//!
//! Used by `super::register_colors`, `screens::{views, controls}` and `graphics::drawing`. Uses
//! `super::{collection, inherited}`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! Such a color holds the numbers it has on the plain device, as any other. Only while something is drawn for
//! another look are they worked out anew.
//!
//! Main parts, in order: `Source`, `register`, making one, what it is now, Apple's system colors (with those
//! iOS 26 changed, and the blue of our own drawing), and its messages.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::collection::{
    current, device_collection, exchange_current, is_special, set_of, Set, DARK_STYLE, LEVEL, STYLE,
};
use super::inherited::current_set;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::screens::views::{color, is_gray, mark_gray, COLOR_INSTANCE_SIZE};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CLASS: &str = "UIDynamicProviderColor";
type Numbers = [f64; 4];

/// Where a changing color gets its numbers.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Source {
    /// In the light look, and in the dark one.
    Pair(Numbers, Numbers),
    /// Also for the dark look of what lies above something else, as an alert does.
    Levels(Numbers, Numbers, Numbers),
    /// A program's block, held.
    Block(usize),
    /// Another changing color, held, made this opaque.
    Faded(Id, f64),
}

static SOURCES: Mutex<Option<HashMap<Id, Source>>> = Mutex::new(None);
/// The plain color each changing one last stood for, for programs that keep a `CGColor`.
static PLAIN: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);

fn source_of(object: Id) -> Option<Source> {
    let sources = SOURCES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    sources.as_ref()?.get(&object).copied()
}

pub(super) fn register() {
    let class = define_class(CLASS, "UIColor", COLOR_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("CGColor", core_color as usize),
            ("resolvedColorWithTraitCollection:", resolved as usize),
            ("colorWithAlphaComponent:", with_alpha as usize),
            ("_isDynamic", is_dynamic as usize),
            ("isEqual:", is_equal as usize),
            ("dealloc", dealloc as usize),
        ],
    );
    let names: Vec<(&str, usize)> = SYSTEM.iter().map(|row| (row.0, system_color as usize)).collect();
    class_methods(runtime::class_named("UIColor"), &names);
}

// ----- Making one -----

fn made(source: Source) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(CLASS));
    SOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, source);
    let before = exchange_current(0);
    let set = set_of(device_collection());
    let numbers = numbers_for(source, set);
    mark_gray(object, is_gray_for(source, set));
    exchange_current(before);
    write(object, numbers);
    object
}

fn write(object: Id, numbers: Numbers) {
    // SAFETY: a color's numbers lie behind its class, see `views::color`.
    unsafe { *((object + 8) as *mut Numbers) = numbers };
}

/// A color with numbers for the light and the dark look; the caller has it.
pub(in crate::apple::screens) fn dynamic_pair(light: Numbers, dark: Numbers) -> Id {
    made(Source::Pair(light, dark))
}

/// A color of our own drawing: what it is in the light and in the dark.
pub(in crate::apple::screens) type Shade = (Numbers, Numbers);

/// What a shade is for the view being drawn or laid out now.
pub(in crate::apple::screens) fn shade(both: Shade) -> Numbers {
    if current_set().traits[STYLE] == DARK_STYLE {
        both.1
    } else {
        both.0
    }
}

/// A shade as a color object that changes with its surroundings.
pub(in crate::apple::screens) fn shade_color(both: Shade) -> Id {
    counted::autorelease(dynamic_pair(both.0, both.1))
}

/// A color a program's block chooses for each look; the caller has it.
pub fn make_dynamic(block: usize) -> Id {
    made(Source::Block(runtime::send(block, "copy", &[])))
}

// ----- What it is now -----

fn read(object: Id) -> Numbers {
    // SAFETY: as in `write`.
    unsafe { *((object + 8) as *const Numbers) }
}

fn numbers_for(source: Source, set: Set) -> Numbers {
    let is_dark = set.traits[STYLE] == DARK_STYLE;
    match source {
        Source::Pair(light, dark) | Source::Levels(light, dark, _)
            if !is_dark || matches!(source, Source::Pair(..)) =>
        {
            if is_dark {
                dark
            } else {
                light
            }
        }
        Source::Levels(_, dark, raised) => {
            if set.traits[LEVEL] == 1 {
                raised
            } else {
                dark
            }
        }
        Source::Pair(light, _) => light,
        Source::Block(block) => {
            let chosen = chosen_by(block, set);
            match source_of(chosen) {
                _ if chosen == 0 => [0.0; 4],
                Some(inner) if inner != source => numbers_for(inner, set),
                _ => read(chosen),
            }
        }
        Source::Faded(other, alpha) => {
            let [red, green, blue, _] = source_of(other).map_or_else(|| read(other), |inner| numbers_for(inner, set));
            [red, green, blue, alpha]
        }
    }
}

/// Whether a color is a gray for `set`: one of Apple's without a tint, or what a program's block picks.
fn is_gray_for(source: Source, set: Set) -> bool {
    match source {
        Source::Pair(..) | Source::Levels(..) => {
            let [red, green, blue, _] = numbers_for(source, set);
            red == green && green == blue
        }
        Source::Block(block) => {
            let chosen = chosen_by(block, set);
            match source_of(chosen) {
                Some(inner) if inner != source => is_gray_for(inner, set),
                _ => chosen != 0 && is_gray(chosen),
            }
        }
        Source::Faded(other, _) => source_of(other).map_or_else(|| is_gray(other), |inner| is_gray_for(inner, set)),
    }
}

/// The color a program's block picks for `set`.
fn chosen_by(block: usize, set: Set) -> Id {
    // SAFETY: a `UIColor *(^)(UITraitCollection *)`.
    let choose: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    choose(block, super::collection::object_of(set))
}

/// The numbers of a color for what is being drawn, if that is not the plain device and the color changes with it.
pub fn resolved_now(object: Id) -> Option<Numbers> {
    if !is_special() || object == 0 {
        return None;
    }
    source_of(object).map(|source| numbers_for(source, current_set()))
}

/// The plain color a changing one is for a collection; it lives as long as that.
fn plain(object: Id, numbers: Numbers, is_gray_now: bool) -> Id {
    let mut plain = PLAIN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = plain.get_or_insert_with(HashMap::new).entry(object).or_default();
    if let Some(&one) = known
        .iter()
        .find(|&&one| read(one) == numbers && is_gray(one) == is_gray_now)
    {
        return one;
    }
    let [red, green, blue, alpha] = numbers;
    let new = color(red, green, blue, alpha);
    mark_gray(new, is_gray_now);
    known.push(new);
    new
}

// ----- Apple's system colors -----

/// Red, green and blue out of 255, and how opaque: light, dark, and dark above something else where that differs.
type Row = (&'static str, ([u8; 3], f64), ([u8; 3], f64), Option<[u8; 3]>);

const fn same(name: &'static str, light: [u8; 3], dark: [u8; 3]) -> Row {
    (name, (light, 1.0), (dark, 1.0), None)
}

const fn faint(name: &'static str, light: ([u8; 3], f64), dark: ([u8; 3], f64)) -> Row {
    (name, light, dark, None)
}

const fn ground(name: &'static str, light: [u8; 3], dark: [u8; 3], raised: [u8; 3]) -> Row {
    (name, (light, 1.0), (dark, 1.0), Some(raised))
}

const GRAY: [u8; 3] = [60, 60, 67];
const PALE: [u8; 3] = [235, 235, 245];

/// The values Apple's design guide lists.
const SYSTEM: &[Row] = &[
    same("systemRedColor", [255, 59, 48], [255, 69, 58]),
    same("systemGreenColor", [52, 199, 89], [48, 209, 88]),
    same("systemBlueColor", [0, 122, 255], [10, 132, 255]),
    same("systemOrangeColor", [255, 149, 0], [255, 159, 10]),
    same("systemYellowColor", [255, 204, 0], [255, 214, 10]),
    same("systemPinkColor", [255, 45, 85], [255, 55, 95]),
    same("systemPurpleColor", [175, 82, 222], [191, 90, 242]),
    same("systemTealColor", [48, 176, 199], [64, 200, 224]),
    same("systemIndigoColor", [88, 86, 214], [94, 92, 230]),
    same("systemMintColor", [0, 199, 190], [99, 230, 226]),
    same("systemCyanColor", [50, 173, 230], [100, 210, 255]),
    same("systemBrownColor", [162, 132, 94], [172, 142, 104]),
    same("systemGrayColor", [142, 142, 147], [142, 142, 147]),
    same("systemGray2Color", [174, 174, 178], [99, 99, 102]),
    same("systemGray3Color", [199, 199, 204], [72, 72, 74]),
    same("systemGray4Color", [209, 209, 214], [58, 58, 60]),
    same("systemGray5Color", [229, 229, 234], [44, 44, 46]),
    same("systemGray6Color", [242, 242, 247], [28, 28, 30]),
    same("tintColor", [0, 122, 255], [10, 132, 255]),
    same("labelColor", [0, 0, 0], [255, 255, 255]),
    faint("secondaryLabelColor", (GRAY, 0.6), (PALE, 0.6)),
    faint("tertiaryLabelColor", (GRAY, 76.0 / 255.0), (PALE, 0.3)),
    faint("quaternaryLabelColor", (GRAY, 45.0 / 255.0), (PALE, 0.16)),
    same("linkColor", [0, 122, 255], [9, 132, 255]),
    faint("placeholderTextColor", (GRAY, 76.0 / 255.0), (PALE, 0.3)),
    faint("separatorColor", (GRAY, 0.29), ([84, 84, 88], 0.6)),
    same("opaqueSeparatorColor", [198, 198, 200], [56, 56, 58]),
    ground("systemBackgroundColor", [255; 3], [0; 3], [28, 28, 30]),
    ground(
        "secondarySystemBackgroundColor",
        [242, 242, 247],
        [28, 28, 30],
        [44, 44, 46],
    ),
    ground("tertiarySystemBackgroundColor", [255; 3], [44, 44, 46], [58, 58, 60]),
    ground("systemGroupedBackgroundColor", [242, 242, 247], [0; 3], [28, 28, 30]),
    ground(
        "secondarySystemGroupedBackgroundColor",
        [255; 3],
        [28, 28, 30],
        [44, 44, 46],
    ),
    ground(
        "tertiarySystemGroupedBackgroundColor",
        [242, 242, 247],
        [44, 44, 46],
        [58, 58, 60],
    ),
    faint("systemFillColor", ([120, 120, 128], 0.2), ([120, 120, 128], 0.36)),
    faint(
        "secondarySystemFillColor",
        ([120, 120, 128], 0.16),
        ([120, 120, 128], 0.32),
    ),
    faint(
        "tertiarySystemFillColor",
        ([118, 118, 128], 0.12),
        ([118, 118, 128], 0.24),
    ),
    faint(
        "quaternarySystemFillColor",
        ([116, 116, 128], 0.08),
        ([118, 118, 128], 0.18),
    ),
];

/// Those iOS 26 changed, with the values of Apple's design guide (and of its answers for the lines).
const NEWER: &[Row] = &[
    same("systemRedColor", [255, 56, 60], [255, 66, 69]),
    same("systemBlueColor", [0, 136, 255], [0, 145, 255]),
    same("systemOrangeColor", [255, 141, 40], [255, 146, 48]),
    same("systemYellowColor", [255, 204, 0], [255, 214, 0]),
    same("systemPinkColor", [255, 45, 85], [255, 55, 95]),
    same("systemPurpleColor", [203, 48, 224], [219, 52, 242]),
    same("systemTealColor", [0, 195, 208], [0, 210, 224]),
    same("systemIndigoColor", [97, 85, 245], [109, 124, 255]),
    same("systemMintColor", [0, 200, 179], [0, 218, 195]),
    same("systemCyanColor", [0, 192, 232], [60, 211, 254]),
    same("systemBrownColor", [172, 127, 94], [183, 138, 102]),
    same("tintColor", [0, 136, 255], [0, 145, 255]),
    faint("separatorColor", (GRAY, 0.12), ([84, 84, 88], 0.5)),
    same("opaqueSeparatorColor", [231, 231, 232], [42, 42, 44]),
];

/// The system blue of the looks the app has, in the light and in the dark, for our own drawing.
pub(in crate::apple::screens) fn system_blue() -> Shade {
    let of = |[red, green, blue]: [u8; 3]| {
        let [red, green, blue] = [red, green, blue].map(|value| f64::from(value) / 255.0);
        [red, green, blue, 1.0]
    };
    let (_, (light, _), (dark, _), _) = *row("tintColor").unwrap_or(&SYSTEM[0]);
    (of(light), of(dark))
}

/// A blue of our own drawing: the newer system blue with the newer looks, else `older`, as it always was.
pub(in crate::apple::screens) fn tint_blue(older: Shade) -> Shade {
    if newer_looks() {
        system_blue()
    } else {
        older
    }
}

/// The row of a system color for the looks the app has.
fn row(name: &str) -> Option<&'static Row> {
    let newer = NEWER.iter().find(|row| newer_looks() && row.0 == name);
    newer.or_else(|| SYSTEM.iter().find(|row| row.0 == name))
}

/// One object for each name, so that programs may compare them by address.
extern "C" fn system_color(_: Class, selector: Sel) -> Id {
    static MADE: OnceLock<HashMap<Sel, Id>> = OnceLock::new();
    let part = |([red, green, blue], alpha): ([u8; 3], f64)| {
        let [red, green, blue] = [red, green, blue].map(|value| f64::from(value) / 255.0);
        [red, green, blue, alpha]
    };
    let make = |&(name, light, dark, raised): &Row| {
        let (light, dark) = (part(light), part(dark));
        let source = match raised {
            Some(raised) => Source::Levels(light, dark, part((raised, 1.0))),
            None => Source::Pair(light, dark),
        };
        (runtime::sel(name), made(source))
    };
    let made = MADE.get_or_init(|| SYSTEM.iter().filter_map(|older| row(older.0)).map(make).collect());
    made.get(&selector).copied().unwrap_or(0)
}

// ----- Its messages -----

extern "C" fn core_color(this: Id, _: Sel) -> Id {
    let Some(source) = source_of(this) else {
        return this;
    };
    let set = set_of(current());
    plain(this, numbers_for(source, set), is_gray_for(source, set))
}

extern "C" fn resolved(this: Id, _: Sel, traits: Id) -> Id {
    let Some(source) = source_of(this) else {
        return this;
    };
    let mut set = set_of(device_collection());
    if traits != 0 {
        set = super::collection::merge(set, set_of(traits));
    }
    plain(this, numbers_for(source, set), is_gray_for(source, set))
}

extern "C" fn with_alpha(this: Id, _: Sel, alpha: f64) -> Id {
    counted::autorelease(made(Source::Faded(counted::retain(this), alpha)))
}

extern "C" fn is_dynamic(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
        || match (source_of(this), source_of(other)) {
            (Some(Source::Faded(one, alpha)), Some(Source::Faded(two, other_alpha))) => {
                alpha == other_alpha && runtime::send(one, "isEqual:", &[two]) as u8 != 0
            }
            (Some(one), Some(two)) => one == two,
            _ => false,
        }
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    let source = {
        let mut sources = SOURCES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        sources.as_mut().and_then(|sources| sources.remove(&this))
    };
    match source {
        Some(Source::Block(block)) => counted::release(block),
        Some(Source::Faded(other, _)) => counted::release(other),
        _ => {}
    }
    let plain = {
        let mut plain = PLAIN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        plain.as_mut().and_then(|plain| plain.remove(&this))
    };
    // A program may still have one it got from a message, for this turn.
    plain.into_iter().flatten().for_each(|one| {
        counted::autorelease(one);
    });
    crate::apple::screens::controls::object_dealloc(this, selector);
}
