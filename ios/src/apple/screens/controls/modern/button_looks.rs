//! `UIButtonConfiguration`: the look of a button said all at once, as iOS 15 has it.
//!
//! Used by `super::register`, and by `controls::buttons` when a button's state changes. Uses
//! `super::actions`, `controls::helpers`, `shared::{described, object, properties}` and `apple_system::mach`.
//!
//! The configuration is only a table; giving it to a button sets the button's older properties from it.
//!
//! Main parts, in order: the table, `register`, the ready-made looks, and what a button does with one.

use super::actions::take_primary;
use crate::apple::graphics::drawing;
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

const TABLE: &[Described] = &[
    Described {
        name: "UIBackgroundConfiguration",
        properties: &[
            ("backgroundColor", Strong),
            ("image", Strong),
            ("cornerRadius", Real(0.0)),
            ("strokeColor", Strong),
            ("strokeWidth", Real(0.0)),
            ("customView", Strong),
            ("visualEffect", Copied),
        ],
        ..BARE
    },
    Described {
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
            ("titlePadding", Real(1.0)),
            ("titleAlignment", Kind::Whole(0)),
            ("showsActivityIndicator", Flag(false)),
            ("automaticallyUpdateForSelection", Flag(true)),
            ("preferredSymbolConfigurationForImage", Copied),
            ("titleTextAttributesTransformer", Copied),
            ("subtitleTextAttributesTransformer", Copied),
            ("imageColorTransformer", Copied),
            // Ours, in the table so that copies have them.
            (FILLING, Kind::Whole(0)),
            ("contentInsetsTop", Real(7.0)),
            ("contentInsetsLeft", Real(12.0)),
            ("contentInsetsBottom", Real(7.0)),
            ("contentInsetsRight", Real(12.0)),
        ],
        of_object: &[
            ("background", Part("UIBackgroundConfiguration")),
            ("updatedConfigurationForButton:", Itself),
        ],
        ..BARE
    },
];

/// Under which name a configuration keeps how it is filled.
const FILLING: &str = "gamebridgeFilling";
const UPDATE_HANDLER: &str = "configurationUpdateHandler";
/// Set while the app's block is still to be called.
const UPDATE_WAITS: &str = "gamebridgeUpdateWaits";
const PLAIN: u64 = 0;
const TINTED: u64 = 1;
const GRAY: u64 = 2;
const FILLED: u64 = 3;

/// The room around the title, until a game says otherwise: at the top, left, bottom and right.
const USUAL_ROOM: [(&str, f64); 4] = [
    ("contentInsetsTop", 7.0),
    ("contentInsetsLeft", 12.0),
    ("contentInsetsBottom", 7.0),
    ("contentInsetsRight", 12.0),
];

pub(super) fn register() {
    describe(TABLE);
    let configuration = runtime::class_named("UIButtonConfiguration");
    class_methods(
        configuration,
        &[
            ("plainButtonConfiguration", make_plain as usize),
            ("borderlessButtonConfiguration", make_plain as usize),
            ("tintedButtonConfiguration", make_tinted as usize),
            ("borderedTintedButtonConfiguration", make_tinted as usize),
            ("grayButtonConfiguration", make_gray as usize),
            ("borderedButtonConfiguration", make_gray as usize),
            ("filledButtonConfiguration", make_filled as usize),
            ("borderedProminentButtonConfiguration", make_filled as usize),
        ],
    );
    methods(
        configuration,
        &[
            ("contentInsets", room as usize),
            ("setContentInsets:", set_room as usize),
            ("setDefaultContentInsets", usual_room as usize),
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
            ("setNeedsUpdateConfiguration", ask_the_app as usize),
            ("setConfigurationUpdateHandler:", set_update_handler as usize),
            ("updateConfiguration", update as usize),
        ],
    );
}

// ----- Ready-made looks -----

fn made(class: Class, filling: u64) -> Id {
    let configuration = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set(configuration, FILLING, filling);
    counted::autorelease(configuration)
}

extern "C" fn make_plain(class: Class, _: Sel) -> Id {
    made(class, PLAIN)
}

extern "C" fn make_tinted(class: Class, _: Sel) -> Id {
    made(class, TINTED)
}

extern "C" fn make_gray(class: Class, _: Sel) -> Id {
    made(class, GRAY)
}

extern "C" fn make_filled(class: Class, _: Sel) -> Id {
    made(class, FILLED)
}

extern "C" fn room(this: Id, _: Sel) -> Insets {
    let [top, left, bottom, right] =
        USUAL_ROOM.map(|(key, usual)| property_get(this, key).map_or(usual, f64::from_bits));
    Insets {
        top,
        left,
        bottom,
        right,
    }
}

extern "C" fn set_room(this: Id, _: Sel, room: Insets) {
    let sides = [room.top, room.left, room.bottom, room.right];
    for ((key, _), side) in USUAL_ROOM.iter().zip(sides) {
        property_set(this, key, side.to_bits());
    }
}

extern "C" fn usual_room(this: Id, _: Sel) {
    for (key, usual) in USUAL_ROOM {
        property_set(this, key, usual.to_bits());
    }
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

extern "C" fn configuration_of(this: Id, _: Sel) -> Id {
    // Games change what they get and give it back; the button's own one must not change by that.
    match held(this, "configuration") {
        0 => 0,
        configuration => counted::autorelease(runtime::send(configuration, "copy", &[])),
    }
}

extern "C" fn set_configuration(this: Id, selector: Sel, configuration: Id) {
    let own = if configuration == 0 {
        0
    } else {
        runtime::send(configuration, "copy", &[])
    };
    property_set_object(this, "configuration", own);
    counted::release(own);
    update(this, selector);
}

fn held(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// The app's own block that chooses the looks for each state of the button.
extern "C" fn set_update_handler(this: Id, selector: Sel, handler: usize) {
    let own = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    property_set_object(this, UPDATE_HANDLER, own);
    counted::release(own);
    ask_the_app(this, selector);
}

extern "C" fn ask_the_app(this: Id, selector: Sel) {
    update(this, selector);
    button_state_changed(this);
}

/// Has the app's block choose the looks later in this turn, once however often it is asked for.
pub(in crate::apple::screens::controls) fn button_state_changed(button: Id) {
    if held(button, UPDATE_HANDLER) == 0 || property_get(button, UPDATE_WAITS) == Some(1) {
        return;
    }
    property_set(button, UPDATE_WAITS, 1);
    counted::keep(button);
    later(move || {
        property_set(button, UPDATE_WAITS, 0);
        let handler = held(button, UPDATE_HANDLER);
        if handler != 0 {
            // SAFETY: a `void (^)(UIButton *)` of the app, held by the button.
            let invoke: extern "C" fn(usize, Id) =
                unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
            invoke(handler, button);
        }
        counted::release(button);
    });
}

/// Gives the button the older properties that make it look as its configuration says.
extern "C" fn update(this: Id, _: Sel) {
    let configuration = held(this, "configuration");
    if configuration == 0 {
        return;
    }
    let text = match held(configuration, "attributedTitle") {
        0 => held(configuration, "title"),
        text => runtime::send(text, "string", &[]),
    };
    if text != 0 {
        runtime::send(this, "setTitle:forState:", &[text, 0]);
    }
    let image = held(configuration, "image");
    if image != 0 {
        runtime::send(this, "setImage:forState:", &[image, 0]);
    }
    let tint = match runtime::send(this, "tintColor", &[]) {
        0 => runtime::send(runtime::class_named("UIColor"), "systemBlueColor", &[]),
        tint => tint,
    };
    let filling = property_get(configuration, FILLING).unwrap_or(PLAIN);
    let behind = match held(configuration, "baseBackgroundColor") {
        0 => tint,
        color => color,
    };
    let front = match (held(configuration, "baseForegroundColor"), filling) {
        (0, FILLED) => runtime::send(runtime::class_named("UIColor"), "whiteColor", &[]),
        (0, _) => tint,
        (color, _) => color,
    };
    runtime::send(this, "setTitleColor:forState:", &[front, 0]);
    let background = runtime::send(configuration, "background", &[]);
    let [red, green, blue, alpha] = drawing::color_rgba(behind).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let color = match (held(background, "backgroundColor"), filling) {
        (0, FILLED) => drawing::make_color([red, green, blue, alpha]),
        (0, TINTED) => drawing::make_color([red, green, blue, alpha * 0.18]),
        (0, GRAY) => drawing::make_color([0.47, 0.47, 0.50, 0.16]),
        (0, _) => drawing::make_color([0.0; 4]),
        (color, _) => counted::retain(color),
    };
    runtime::send(this, "setBackgroundColor:", &[color]);
    counted::release(color);
    set_corners(this, configuration, background);
    let set_insets = runtime::sel("setContentEdgeInsets:");
    if let Some(function) = runtime::imp_for(this, set_insets) {
        let set: extern "C" fn(Id, Sel, Insets) = unsafe { std::mem::transmute(function) };
        set(this, set_insets, room(configuration, 0));
    }
    runtime::send(this, "setNeedsLayout", &[]);
}

fn set_corners(button: Id, configuration: Id, background: Id) {
    /// `UIButtonConfigurationCornerStyle`: the radius of the background, and the ready-made ones.
    const RADII: [(u64, f64); 5] = [(0, 5.95), (1, 4.5), (2, 5.95), (3, 8.75), (4, 1000.0)];
    let own = property_get(background, "cornerRadius").map_or(0.0, f64::from_bits);
    let style = property_get(configuration, "cornerStyle").unwrap_or(0);
    let known = RADII
        .iter()
        .find(|(known, _)| *known == style)
        .map_or(own, |(_, radius)| *radius);
    let radius = if own > 0.0 && style == 0 { own } else { known };
    let layer = runtime::send(button, "layer", &[]);
    let selector = runtime::sel("setCornerRadius:");
    if let Some(function) = runtime::imp_for(layer, selector) {
        let set: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(function) };
        set(layer, selector, radius);
    }
}
