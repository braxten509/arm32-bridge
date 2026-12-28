//! ARKit: the camera's picture with the phone's turning, and everything around it that needs no floor.
//!
//! Orientation tracking is real on a phone: `session` runs the camera (`camera_feed`) and reads the phone's
//! turn (`tracking`), and the views draw the picture behind the game's scene. Whatever needs the phone's
//! position answers "not supported". Where there is no camera, as on the PC, nothing runs.
//!
//! Used by `super::register`. Uses `media::video_assets::capture`, `system`'s motion sensors, SceneKit,
//! SpriteKit and `apple::shared`.
//!
//! Main parts, in order: the modules, what they all use, and `register`.

// Matrices and points travel in vector registers, as Apple's do.
#![allow(improper_ctypes_definitions)]

mod anchors;
mod camera;
mod camera_feed;
mod coaching_view;
mod configurations;
mod errors;
mod frame;
mod kept_weakly;
mod ray_casts;
mod reference_pictures;
mod scene_view;
mod session;
mod session_anchors;
mod session_news;
mod small_values;
mod sprite_view;
mod tracking;
mod vectors;
mod view_parts;

use crate::apple::core_data::string;
use crate::apple::media::video_assets::capture;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// Registers ARKit. SceneKit, SpriteKit and UIKit's views have to be there already.
pub fn register(registry: &mut Registry) {
    small_values::register(registry);
    configurations::register();
    anchors::register();
    reference_pictures::register();
    ray_casts::register();
    camera::register();
    frame::register();
    camera_feed::register();
    session::register();
    scene_view::register();
    sprite_view::register();
    coaching_view::register();
}

/// Whether this is a phone with a camera. Where there is none, as on the PC, everything answers as
/// Apple's simulator does.
fn has_camera() -> bool {
    capture::has_camera(false)
}

/// What a property that holds an object holds, or 0.
fn object_of(holder: Id, key: &'static str) -> Id {
    property_get(holder, key).unwrap_or(0) as Id
}

/// A new object of a class, which its caller holds.
fn new_object(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(made, "init", &[])
}

/// An object handed to the game, which holds it only if it keeps it.
fn handed_out(object: Id) -> Id {
    match object {
        0 => 0,
        object => counted::autorelease(counted::retain(object)),
    }
}

/// An empty set.
fn empty_set() -> Id {
    runtime::send(runtime::class_named("NSSet"), "set", &[])
}

/// A new name that no other object has, as an `NSUUID`.
fn new_identifier() -> Id {
    runtime::send(runtime::class_named("NSUUID"), "UUID", &[])
}

fn text_of(object: Id) -> String {
    match object {
        0 => String::new(),
        object => string::get(object),
    }
}
