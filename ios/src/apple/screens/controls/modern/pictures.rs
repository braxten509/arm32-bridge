//! What later systems let a `UIImage` do: symbols, colors, small copies, and mirror images.
//!
//! Used by `super::register`. Uses `super::symbols`, `graphics::{drawing, geometry}`, `screens::views`,
//! `shared::{described, object, counted}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the table, `register`, symbols, colored and small copies.

use super::{saved_pictures, symbols};
use crate::apple::graphics::drawing::{color_rgba, drawn_at_size, tinted_image};
use crate::apple::graphics::geometry::Size;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::views::{image_changed, image_info, image_points};
use crate::apple::shared::described::Answer::{Nothing, Sent};
use crate::apple::shared::described::Kind::Strong;
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Mirrored orientations come four after the plain ones (`UIImageOrientationUpMirrored`).
const MIRRORED: i64 = 4;

const IMAGE: &[Described] = &[Described {
    name: "UIImage",
    properties: &[("imageAsset", Strong)],
    of_object: &[
        ("traitCollection", Sent("UITraitCollection", "currentTraitCollection")),
        ("isHighDynamicRange", Nothing),
    ],
    ..BARE
}];

pub(super) fn register() {
    let class = runtime::class_named("UIImage");
    class_methods(
        class,
        &[
            ("systemImageNamed:", system_named as usize),
            ("systemImageNamed:withConfiguration:", system_named_with as usize),
            (
                "systemImageNamed:compatibleWithTraitCollection:",
                system_named_for as usize,
            ),
            (
                "systemImageNamed:variableValue:withConfiguration:",
                system_named_part as usize,
            ),
            (
                "imageNamed:inBundle:variableValue:withConfiguration:",
                named_variable as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("isSymbolImage", is_symbol as usize),
            ("configuration", configuration as usize),
            ("symbolConfiguration", configuration as usize),
            ("imageWithConfiguration:", with_configuration as usize),
            ("imageByApplyingSymbolConfiguration:", with_configuration as usize),
            ("imageWithoutConfiguration", itself as usize),
            ("imageRendererFormat", renderer_format as usize),
            ("imageWithTintColor:", with_tint as usize),
            ("imageWithTintColor:renderingMode:", with_tint_in_mode as usize),
            ("imageWithHorizontallyFlippedOrientation", mirrored as usize),
            ("imageByPreparingForDisplay", itself as usize),
            ("prepareForDisplayWithCompletionHandler:", prepare as usize),
            ("imageByPreparingThumbnailOfSize:", small_copy as usize),
            ("prepareThumbnailOfSize:completionHandler:", prepare_small_copy as usize),
        ],
    );
    extend(IMAGE);
    saved_pictures::register(class);
}

extern "C" fn itself(this: Id, _: Sel) -> Id {
    counted::autorelease(counted::retain(this))
}

// ----- Symbols -----

extern "C" fn system_named(_: Class, _: Sel, name: Id) -> Id {
    symbols::named(name, 0, None)
}

extern "C" fn system_named_with(_: Class, _: Sel, name: Id, configuration: Id) -> Id {
    symbols::named(name, configuration, None)
}

extern "C" fn system_named_for(_: Class, _: Sel, name: Id, traits: Id) -> Id {
    symbols::named_for_traits(name, 0, None, traits)
}

extern "C" fn system_named_part(_: Class, _: Sel, name: Id, value: f64, configuration: Id) -> Id {
    symbols::named(name, configuration, Some(value))
}

/// A picture of the app's own: its pieces are one picture here, so it shows whole.
extern "C" fn named_variable(class: Class, _: Sel, name: Id, bundle: Id, _value: f64, configuration: Id) -> Id {
    let arguments = [name, bundle, configuration];
    runtime::send(class, "imageNamed:inBundle:withConfiguration:", &arguments)
}

extern "C" fn is_symbol(this: Id, _: Sel) -> bool {
    symbols::is_symbol(this)
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    property_get(this, "symbolConfiguration").unwrap_or(0) as Id
}

extern "C" fn with_configuration(this: Id, _: Sel, configuration: Id) -> Id {
    symbols::with_configuration(this, configuration)
}

// ----- Copies -----

extern "C" fn renderer_format(this: Id, _: Sel) -> Id {
    let format = runtime::send(
        runtime::class_named("UIGraphicsImageRendererFormat"),
        "preferredFormat",
        &[],
    );
    if format != 0 {
        if let Some(scale) = runtime::imp_for(this, runtime::sel("scale")) {
            let ask: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(scale) };
            send_struct(format, "setScale:", ask(this, runtime::sel("scale")));
        }
    }
    format
}

/// The new color is part of the picture, but a template stays one.
extern "C" fn with_tint(this: Id, _: Sel, color: Id) -> Id {
    with_tint_in_mode(this, 0, color, 0)
}

extern "C" fn with_tint_in_mode(this: Id, _: Sel, color: Id, mode: i64) -> Id {
    let tinted = match color_rgba(color) {
        Some(rgba) => tinted_image(this, rgba),
        None => 0,
    };
    if tinted == 0 {
        return itself(this, 0);
    }
    let source = image_info(this);
    let made = image_changed(tinted, |info| {
        info.rendering_mode = mode;
        if let Some(source) = source {
            info.aligned = source.aligned;
            info.baseline = source.baseline;
            info.flips = source.flips;
            info.caps = source.caps;
            info.tile = source.tile;
        }
    });
    let made = saved_pictures::keep_marks(this, made);
    if color != 0 {
        property_set_object(made, "symbolTintColor", color);
    }
    made
}

extern "C" fn mirrored(this: Id, _: Sel) -> Id {
    saved_pictures::copy(this, |info| {
        info.orientation = if info.orientation >= MIRRORED {
            info.orientation - MIRRORED
        } else {
            info.orientation + MIRRORED
        };
    })
}

extern "C" fn prepare(this: Id, _: Sel, completion: usize) {
    done_blocks::tell(completion, &[this]);
}

/// The whole picture inside `size`, keeping its shape.
extern "C" fn small_copy(this: Id, _: Sel, size: Size) -> Id {
    let from = image_points(this);
    if from.width <= 0.0 || from.height <= 0.0 || size.width <= 0.0 || size.height <= 0.0 {
        return 0;
    }
    let part = (size.width / from.width).min(size.height / from.height).min(1.0);
    let size = Size {
        width: (from.width * part).max(1.0),
        height: (from.height * part).max(1.0),
    };
    drawn_at_size(this, size)
}

extern "C" fn prepare_small_copy(this: Id, _: Sel, size: Size, completion: usize) {
    done_blocks::tell(completion, &[small_copy(this, 0, size)]);
}
