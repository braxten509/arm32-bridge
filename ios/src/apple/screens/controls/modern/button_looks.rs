//! `UIButtonConfiguration`: the look of a button said all at once, as iOS 15 and later have it.
//!
//! Used by `super::register`, and by `controls::buttons` when a button's state changes. Uses
//! `super::actions`, `controls::helpers`, `shared::{described, object, properties}` and `apple_system::mach`.
//!
//! The configuration is a table. A button keeps a copy, and `configured_button` draws the button from it;
//! the title and picture also go into the button's own state values so that games reading them find them.
//!
//! Main parts, in order: the table, `register`, the ready-made looks, content insets, and the button's methods.

use super::actions::take_primary;
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::screens::controls::helpers::later;
use crate::apple::screens::controls::Insets;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Itself, Part};
use crate::apple::shared::described::Kind::{self, Copied, Flag, Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

const TABLE: &[Described] = &[Described {
    name: "UIButtonConfiguration",
    properties: &[
        ("title", Copied),
        ("attributedTitle", Copied),
        ("subtitle", Copied),
        ("attributedSubtitle", Copied),
        ("image", Strong),
        ("baseForegroundColor", Strong),
        ("baseBackgroundColor", Strong),
        ("cornerStyle", Kind::Whole(0)),
        ("buttonSize", Kind::Whole(0)),
        ("macIdiomStyle", Kind::Whole(0)),
        ("imagePlacement", Kind::Whole(2)),
        ("imagePadding", Real(0.0)),
        ("imageReservation", Real(0.0)),
        ("titlePadding", Real(1.0)),
        ("titleAlignment", Kind::Whole(0)),
        ("titleLineBreakMode", Kind::Whole(0)),
        ("subtitleLineBreakMode", Kind::Whole(0)),
        ("indicator", Kind::Whole(0)),
        ("showsActivityIndicator", Flag(false)),
        ("automaticallyUpdateForSelection", Flag(true)),
        ("preferredSymbolConfigurationForImage", Copied),
        ("titleTextAttributesTransformer", Copied),
        ("subtitleTextAttributesTransformer", Copied),
        ("imageColorTransformer", Copied),
        ("indicatorColorTransformer", Copied),
        ("activityIndicatorColorTransformer", Copied),
        // Ours, in the table so that copies have it.
        (FILLING, Kind::Whole(0)),
    ],
    of_object: &[
        ("background", Part("UIBackgroundConfiguration")),
        ("updatedConfigurationForButton:", Itself),
    ],
    ..BARE
}];

/// Under which name a configuration keeps how it is filled.
pub(super) const FILLING: &str = "gamebridgeFilling";
pub(super) const CONFIGURATION: &str = "configuration";
const UPDATE_HANDLER: &str = "configurationUpdateHandler";
/// Set while an update is still to run.
const UPDATE_WAITS: &str = "gamebridgeUpdateWaits";
/// Set while the app's block runs, so that what it sets does not ask for another update.
const UPDATING: &str = "gamebridgeUpdating";
const UPDATES_ITSELF: &str = "automaticallyUpdatesConfiguration";

/// How a configuration fills its button.
pub(super) const PLAIN: u64 = 0;
pub(super) const TINTED: u64 = 1;
pub(super) const GRAY: u64 = 2;
pub(super) const FILLED: u64 = 3;
pub(super) const GLASS: u64 = 4;
pub(super) const PROMINENT_GLASS: u64 = 5;
pub(super) const CLEAR_GLASS: u64 = 6;
pub(super) const PROMINENT_CLEAR_GLASS: u64 = 7;

/// The ready-made looks by the names of their class methods.
const MAKERS: &[(&str, u64)] = &[
    ("plainButtonConfiguration", PLAIN),
    ("borderlessButtonConfiguration", PLAIN),
    ("tintedButtonConfiguration", TINTED),
    ("borderedTintedButtonConfiguration", TINTED),
    ("grayButtonConfiguration", GRAY),
    ("borderedButtonConfiguration", GRAY),
    ("filledButtonConfiguration", FILLED),
    ("borderedProminentButtonConfiguration", FILLED),
    ("glassButtonConfiguration", GLASS),
    ("prominentGlassButtonConfiguration", PROMINENT_GLASS),
    ("clearGlassButtonConfiguration", CLEAR_GLASS),
    ("prominentClearGlassButtonConfiguration", PROMINENT_CLEAR_GLASS),
];

const INSET_KEYS: [&str; 4] = [
    "contentInsetsTop",
    "contentInsetsLeft",
    "contentInsetsBottom",
    "contentInsetsRight",
];

pub(super) fn register() {
    describe(TABLE);
    let configuration = runtime::class_named("UIButtonConfiguration");
    let makers: Vec<(&str, usize)> = MAKERS.iter().map(|(name, _)| (*name, make as usize)).collect();
    class_methods(configuration, &makers);
    methods(
        configuration,
        &[
            ("copyWithZone:", copy_configuration as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("contentInsets", room as usize),
            ("setContentInsets:", set_room as usize),
            ("setDefaultContentInsets", usual_room as usize),
            ("setBackground:", set_background as usize),
        ],
    );
    let button = runtime::class_named("UIButton");
    class_methods(
        button,
        &[(
            "buttonWithConfiguration:primaryAction:",
            button_with_configuration as usize,
        )],
    );
    methods(
        button,
        &[
            ("configuration", configuration_of as usize),
            ("setConfiguration:", set_configuration as usize),
            ("setNeedsUpdateConfiguration", ask_for_update as usize),
            ("configurationUpdateHandler", update_handler as usize),
            ("setConfigurationUpdateHandler:", set_update_handler as usize),
            ("updateConfiguration", update as usize),
            (UPDATES_ITSELF, updates_itself as usize),
            ("setAutomaticallyUpdatesConfiguration:", set_updates_itself as usize),
            ("tintColorDidChange", tint_changed as usize),
        ],
    );
}

// ----- Ready-made looks -----

extern "C" fn make(class: Class, selector: Sel) -> Id {
    let name = runtime::lock().sel_name(selector);
    let filling = MAKERS
        .iter()
        .find(|(known, _)| *known == name)
        .map_or(PLAIN, |(_, filling)| *filling);
    let configuration = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set(configuration, FILLING, filling);
    counted::autorelease(configuration)
}

/// Whether something is painted behind the content.
pub(in crate::apple::screens::controls) fn has_ground(configuration: Id) -> bool {
    let ground = runtime::send(configuration, "background", &[]);
    match held(ground, "backgroundColor") {
        0 => property_get(configuration, FILLING).unwrap_or(PLAIN) != PLAIN,
        color => color_rgba(color).is_some_and(|rgba| rgba[3] > 0.0),
    }
}

/// Takes a copy of the background the button is to draw behind its content; nil brings the usual one back.
extern "C" fn set_background(this: Id, _: Sel, background: Id) {
    let own = match background {
        0 => 0,
        background => runtime::send(background, "copy", &[]),
    };
    property_set_object(this, "background", own);
    counted::release(own);
}

// ----- Content insets -----

/// The room around the content that a size of button has: top, left, bottom and right.
fn size_room(configuration: Id) -> [f64; 4] {
    // `UIButtonConfigurationSize`: medium, small, mini, large.
    match property_get(configuration, "buttonSize").unwrap_or(0) {
        1 | 2 => [5.0, 10.0, 5.0, 10.0],
        3 => [15.0, 20.0, 15.0, 20.0],
        _ => [7.0, 12.0, 7.0, 12.0],
    }
}

pub(super) extern "C" fn room(this: Id, _: Sel) -> Insets {
    let usual = size_room(this);
    let mut sides = [0.0; 4];
    for (place, key) in INSET_KEYS.iter().enumerate() {
        sides[place] = property_get(this, key).map_or(usual[place], f64::from_bits);
    }
    let [top, left, bottom, right] = sides;
    Insets {
        top,
        left,
        bottom,
        right,
    }
}

extern "C" fn copy_configuration(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copy = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    for &(name, kind) in TABLE[0].properties {
        match kind {
            Kind::Strong | Kind::Copied => {
                let value = held(this, name);
                if value != 0 {
                    if matches!(kind, Kind::Copied) && runtime::responds(value, "copy") {
                        let copied = runtime::send(value, "copy", &[]);
                        property_set_object(copy, name, copied);
                        counted::release(copied);
                    } else {
                        property_set_object(copy, name, value);
                    }
                }
            }
            _ => {
                if let Some(value) = property_get(this, name) {
                    property_set(copy, name, value);
                }
            }
        }
    }
    let background = held(this, "background");
    if background != 0 {
        let copied = runtime::send(background, "copy", &[]);
        property_set_object(copy, "background", copied);
        counted::release(copied);
    }
    for key in INSET_KEYS {
        if let Some(value) = property_get(this, key) {
            property_set(copy, key, value);
        }
    }
    copy
}

extern "C" fn set_room(this: Id, _: Sel, room: Insets) {
    let sides = [room.top, room.left, room.bottom, room.right];
    for (key, side) in INSET_KEYS.iter().zip(sides) {
        property_set(this, key, side.to_bits());
    }
}

extern "C" fn usual_room(this: Id, _: Sel) {
    for (key, side) in INSET_KEYS.iter().zip(size_room(this)) {
        property_set(this, key, side.to_bits());
    }
}

fn same_object(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) & 0xFF != 0)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !runtime::is_kind_of(other, runtime::class_named("UIButtonConfiguration")) {
        return false;
    }
    for &(name, kind) in TABLE[0].properties {
        let same = match kind {
            Kind::Strong | Kind::Copied => same_object(held(this, name), held(other, name)),
            Kind::Whole(default) => {
                property_get(this, name).unwrap_or(default as u64)
                    == property_get(other, name).unwrap_or(default as u64)
            }
            Kind::Flag(default) => {
                property_get(this, name).map_or(default, |value| value != 0)
                    == property_get(other, name).map_or(default, |value| value != 0)
            }
            Kind::Real(default) => {
                let first = property_get(this, name).map_or(default, f64::from_bits);
                let second = property_get(other, name).map_or(default, f64::from_bits);
                first == second || (first.is_nan() && second.is_nan())
            }
            _ => property_get(this, name) == property_get(other, name),
        };
        if !same {
            return false;
        }
    }
    let first_room = room(this, 0);
    let second_room = room(other, 0);
    if [first_room.top, first_room.left, first_room.bottom, first_room.right]
        != [second_room.top, second_room.left, second_room.bottom, second_room.right]
    {
        return false;
    }
    if held(this, "background") != 0 || held(other, "background") != 0 {
        let first_bg = runtime::send(this, "background", &[]);
        let second_bg = runtime::send(other, "background", &[]);
        if !same_object(first_bg, second_bg) {
            return false;
        }
    }
    true
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let mut sum = 0usize;
    for &(name, default) in &[
        (FILLING, 0u64),
        ("cornerStyle", 0),
        ("buttonSize", 0),
        ("imagePlacement", 2),
        ("titleAlignment", 0),
        ("showsActivityIndicator", 0),
    ] {
        let value = property_get(this, name).unwrap_or(default) as usize;
        sum = sum.rotate_left(7) ^ value;
    }
    for name in ["title", "subtitle"] {
        let text = held(this, name);
        let value = if text == 0 { 0 } else { runtime::send(text, "hash", &[]) };
        sum = sum.rotate_left(7) ^ value;
    }
    let insets = room(this, 0);
    for side in [insets.top, insets.left, insets.bottom, insets.right] {
        let bits = (side + 0.0).to_bits() as usize;
        sum = sum.rotate_left(7) ^ bits;
    }
    sum
}

// ----- A button with one -----

extern "C" fn button_with_configuration(class: Class, _: Sel, configuration: Id, action: Id) -> Id {
    /// `UIButtonTypeSystem`.
    const SYSTEM: usize = 1;
    let button = runtime::send(class, "buttonWithType:", &[SYSTEM]);
    runtime::send(button, "setConfiguration:", &[configuration]);
    match action {
        0 => button,
        _ => take_primary(button, action),
    }
}

pub(super) fn held(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

extern "C" fn configuration_of(this: Id, _: Sel) -> Id {
    // Games change what they get and give it back; the button's own one must not change by that.
    match held(this, CONFIGURATION) {
        0 => 0,
        configuration => counted::autorelease(runtime::send(configuration, "copy", &[])),
    }
}

extern "C" fn set_configuration(this: Id, selector: Sel, configuration: Id) {
    let own = match configuration {
        0 => 0,
        configuration => runtime::send(configuration, "copy", &[]),
    };
    property_set_object(this, CONFIGURATION, own);
    counted::release(own);
    apply(this);
    if property_get(this, UPDATING) != Some(1) {
        ask_for_update(this, selector);
    }
}

extern "C" fn update_handler(this: Id, _: Sel) -> Id {
    held(this, UPDATE_HANDLER)
}

/// The app's own block that chooses the looks for each state of the button.
extern "C" fn set_update_handler(this: Id, selector: Sel, handler: usize) {
    let own = match handler {
        0 => 0,
        handler => block_copy(handler as *mut BlockHeader) as usize,
    };
    property_set_object(this, UPDATE_HANDLER, own);
    counted::release(own);
    ask_for_update(this, selector);
}

extern "C" fn updates_itself(this: Id, _: Sel) -> bool {
    property_get(this, UPDATES_ITSELF) != Some(0)
}

extern "C" fn set_updates_itself(this: Id, _: Sel, does: bool) {
    property_set(this, UPDATES_ITSELF, does.into());
}

/// Has `updateConfiguration` run later in this turn, once however often it is asked for.
extern "C" fn ask_for_update(button: Id, _: Sel) {
    if property_get(button, UPDATE_WAITS) == Some(1) {
        return;
    }
    if held(button, UPDATE_HANDLER) == 0 && held(button, CONFIGURATION) == 0 {
        return;
    }
    property_set(button, UPDATE_WAITS, 1);
    counted::keep(button);
    later(move || {
        property_set(button, UPDATE_WAITS, 0);
        runtime::send(button, "updateConfiguration", &[]);
        counted::release(button);
    });
}

/// What a change of state means for a button: unless told not to, it updates its looks.
pub(in crate::apple::screens::controls) fn button_state_changed(button: Id) {
    let handler = held(button, UPDATE_HANDLER) != 0;
    if (handler || held(button, CONFIGURATION) != 0) && updates_itself(button, 0) {
        ask_for_update(button, 0);
    }
}

extern "C" fn update(this: Id, _: Sel) {
    let handler = held(this, UPDATE_HANDLER);
    if handler != 0 {
        property_set(this, UPDATING, 1);
        // SAFETY: a `void (^)(UIButton *)` of the app, held by the button.
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, this);
        property_set(this, UPDATING, 0);
    }
    apply(this);
}

/// Notifies layout that the button's configuration changed without mutating legacy state titles/images.
fn apply(button: Id) {
    crate::apple::screens::controls::own_size_changed(button);
    runtime::send(button, "setNeedsLayout", &[]);
}

extern "C" fn tint_changed(this: Id, _: Sel) {
    runtime::send(this, "setNeedsLayout", &[]);
}
