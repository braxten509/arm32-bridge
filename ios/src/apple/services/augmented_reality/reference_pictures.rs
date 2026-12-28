//! `ARReferenceImage`, and the groups of reference pictures and things an app carries.
//!
//! Used by `super::register` and `small_values`. Uses `graphics::drawing` and `media::core_video` for a
//! picture's size.
//!
//! Pictures are never looked for in the camera's view, but a game can still make them, set their names and
//! hand them to a configuration.
//!
//! Main parts, in order: `register`, making a picture, what it answers, and the app's groups.

use super::{errors, has_camera, object_of, text_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::Size;
use crate::apple::media::core_video::pixel_buffer::buffer_of;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const SIDES: [&str; 2] = ["physicalWidth", "physicalHeight"];

pub(super) fn register() {
    let image = define_class("ARReferenceImage", "NSObject", INSTANCE_SIZE);
    class_methods(
        image,
        &[("referenceImagesInGroupNamed:bundle:", images_in_group as usize)],
    );
    methods(
        image,
        &[
            ("initWithCGImage:orientation:physicalWidth:", init_with_image as usize),
            (
                "initWithPixelBuffer:orientation:physicalWidth:",
                init_with_buffer as usize,
            ),
            ("physicalSize", physical_size as usize),
            ("name", name as usize),
            ("setName:", set_name as usize),
            ("resourceGroupName", group_name as usize),
            ("validateWithCompletionHandler:", validate as usize),
            ("copyWithZone:", copy as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
}

// ----- Making a picture -----

/// The height follows from the picture as it is stored: an iPhone leaves the orientation out of it.
fn begin(this: Id, picture: Id, pixels: Option<(usize, usize)>, width: f64) -> Id {
    let Some((across, down)) = pixels.filter(|&(across, down)| across > 0 && down > 0) else {
        runtime::send(this, "release", &[]);
        return 0;
    };
    let height = width * down as f64 / across as f64;
    property_set_object(this, "picture", picture);
    property_set(this, "physicalWidth", width.to_bits());
    property_set(this, "physicalHeight", height.to_bits());
    this
}

extern "C" fn init_with_image(this: Id, _: Sel, image: Id, _orientation: u32, width: f64) -> Id {
    begin(this, image, drawing::cg_size(image), width)
}

extern "C" fn init_with_buffer(this: Id, _: Sel, buffer: Id, _orientation: u32, width: f64) -> Id {
    let size = buffer_of(buffer).map(|buffer| {
        let buffer = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (buffer.width, buffer.height)
    });
    // A buffer's memory is used again, so the picture isn't kept.
    begin(this, 0, size, width)
}

// ----- What it answers -----

extern "C" fn physical_size(this: Id, _: Sel) -> Size {
    let side = |key| property_get(this, key).map_or(0.0, f64::from_bits);
    Size {
        width: side("physicalWidth"),
        height: side("physicalHeight"),
    }
}

extern "C" fn name(this: Id, _: Sel) -> Id {
    object_of(this, "name")
}

extern "C" fn set_name(this: Id, _: Sel, name: Id) {
    let copy = match name {
        0 => 0,
        name => string::make(&text_of(name)),
    };
    property_set_object(this, "name", copy);
    if copy != 0 {
        counted::release(copy);
    }
}

extern "C" fn group_name(this: Id, _: Sel) -> Id {
    object_of(this, "resourceGroupName")
}

/// An iPhone without the hardware says so at once. On a phone any picture will do, as none is ever
/// looked for.
extern "C" fn validate(_: Id, _: Sel, handler: usize) {
    if has_camera() {
        return done_blocks::tell(handler, &[]);
    }
    let problem = errors::error(errors::UNSUPPORTED_CONFIGURATION);
    if let Some(done) = DoneBlock::new(handler, &[problem]) {
        done.call();
    }
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::send(this, "class", &[]);
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    for key in ["picture", "name", "resourceGroupName"] {
        property_set_object(made, key, object_of(this, key));
    }
    for key in SIDES {
        property_set(made, key, property_get(this, key).unwrap_or(0));
    }
    made
}

/// Alike in picture, size and name.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !runtime::is_kind_of(other, runtime::class_named("ARReferenceImage")) {
        return false;
    }
    let sides = SIDES
        .iter()
        .all(|key| property_get(this, key) == property_get(other, key));
    let names = text_of(object_of(this, "name")) == text_of(object_of(other, "name"));
    sides && names && object_of(this, "picture") == object_of(other, "picture")
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    property_get(this, "physicalWidth").unwrap_or(0) as usize
}

// ----- The app's groups -----

/// An empty set where the app has an asset catalog, which may hold the group; nil where it has none.
///
/// The groups' pictures are not read out of the catalog, as nothing would look for them. Games stop on
/// purpose when a group they ship is nil, so a shipped one is not.
fn group_of(bundle: Id) -> Id {
    let bundle = match bundle {
        0 => runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]),
        bundle => bundle,
    };
    let catalog = runtime::send(
        bundle,
        "pathForResource:ofType:",
        &[string::hand_out("Assets"), string::hand_out("car")],
    );
    match catalog {
        0 => 0,
        _ => runtime::send(
            runtime::class_named("NSSet"),
            "setWithArray:",
            &[collections::array_autoreleased(&[])],
        ),
    }
}

extern "C" fn images_in_group(_: Class, _: Sel, _name: Id, bundle: Id) -> Id {
    group_of(bundle)
}

pub(super) extern "C" fn objects_in_group(_: Class, _: Sel, _name: Id, bundle: Id) -> Id {
    group_of(bundle)
}
