//! `AVCaptureVideoPreviewLayer`: the camera's live picture, which the phone app draws by itself.
//!
//! Used by `super` for registration and by `super::{session, codes}`. The layer only says what it shows,
//! as a text for `graphics::drawing::render::pieces` that IosCamera.kt reads.
//!
//! Main parts, in order: `register`, `refresh`, `show`, setters, and places in the picture.

use std::sync::Mutex;

use super::devices::camera_of;
use super::session::{angle, connection_of, device_of, is_enabled, is_mirrored, is_running, number_of, size_now};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::render::pieces;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// A weak reference, whose place in memory has to stay the same.
struct Weak(Box<Id>);

/// The layers that have a session.
static LAYERS: Mutex<Vec<Weak>> = Mutex::new(Vec::new());

pub(super) fn register() {
    methods(
        runtime::class_named("AVCaptureVideoPreviewLayer"),
        &[
            ("setSession:", set_session as usize),
            ("setSessionWithNoConnection:", set_session as usize),
            ("connection", connection as usize),
            ("setVideoGravity:", set_gravity as usize),
            ("isPreviewing", is_previewing as usize),
            ("captureDevicePointOfInterestForPoint:", device_point as usize),
            ("pointForCaptureDevicePointOfInterest:", layer_point as usize),
            ("metadataOutputRectOfInterestForRect:", device_rect as usize),
            ("rectForMetadataOutputRectOfInterest:", layer_rect as usize),
            ("transformedMetadataObjectForMetadataObject:", transformed as usize),
        ],
    );
}

fn session_of(layer: Id) -> Id {
    property_get(layer, "session").unwrap_or(0) as Id
}

/// Shows or takes away the live picture in each layer of a session.
pub(super) fn refresh(session: Id) {
    let layers: Vec<Id> = {
        let mut known = LAYERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let held: Vec<Id> = known.iter().map(|weak| counted::load_weak_retained(&*weak.0)).collect();
        let mut held_ones = held.iter();
        known.retain(|_| held_ones.next().is_some_and(|&layer| layer != 0));
        held.into_iter().filter(|&layer| layer != 0).collect()
    };
    for layer in layers {
        if session_of(layer) == session {
            show(layer);
        }
        counted::release(layer);
    }
}

/// Writes down what a layer shows now: the session's number, how the picture fills the layer, how far it
/// is turned and whether it is mirrored.
pub(super) fn show(layer: Id) {
    let session = session_of(layer);
    let connection = connection_of(layer);
    let shown = session != 0 && is_running(session, 0) && connection != 0 && is_enabled(connection, 0);
    let text = if shown {
        let place = match gravity(layer).as_str() {
            "AVLayerVideoGravityResizeAspectFill" => "fill",
            "AVLayerVideoGravityResize" => "stretch",
            _ => "fit",
        };
        let mirrored = u8::from(is_mirrored(connection, 0));
        let (number, angle) = (number_of(session), angle(connection));
        format!("camera:{number}:{place}:{angle}:{mirrored}")
    } else {
        String::new()
    };
    pieces::set_phone_picture(layer, &text);
}

fn gravity(layer: Id) -> String {
    string::get(runtime::send(layer, "videoGravity", &[]))
}

extern "C" fn set_session(this: Id, _: Sel, session: Id) {
    let mut known = LAYERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if session_of(this) == 0 && session != 0 {
        let mut weak = Weak(Box::new(0));
        counted::store_weak(&mut *weak.0, this);
        known.push(weak);
    }
    drop(known);
    property_set_object(this, "session", session);
    property_set_object(this, super::session::CONNECTION, 0);
    show(this);
}

extern "C" fn connection(this: Id, _: Sel) -> Id {
    connection_of(this)
}

extern "C" fn set_gravity(this: Id, _: Sel, gravity: Id) {
    let copy = runtime::send(gravity, "copy", &[]);
    property_set_object(this, "videoGravity", copy);
    counted::release(copy);
    show(this);
}

extern "C" fn is_previewing(this: Id, _: Sel) -> bool {
    let session = session_of(this);
    session != 0 && is_running(session, 0)
}

// ----- Places in the picture -----

/// How a layer shows the camera's own picture.
struct Shown {
    /// Where the turned picture lies in the layer.
    area: Rect,
    angle: i32,
    mirrored: bool,
}

fn shown(layer: Id) -> Option<Shown> {
    let session = session_of(layer);
    let connection = connection_of(layer);
    let bounds = layers::bounds(layer);
    let empty = bounds.size.width <= 0.0 || bounds.size.height <= 0.0;
    if session == 0 || connection == 0 || empty {
        return None;
    }
    let (width, height) = size_now(session, device_of(session)?)?;
    let angle = angle(connection);
    // Most phones' cameras lie on their side already, as an iPhone's do; the others are turned to that.
    let lies = camera_of(device_of(session)?).map_or(0, |camera| camera.turned - 90);
    let (wide, high) = if (angle + lies) % 180 == 0 {
        (f64::from(width), f64::from(height))
    } else {
        (f64::from(height), f64::from(width))
    };
    let (across, down) = (bounds.size.width / wide, bounds.size.height / high);
    let (across, down) = match gravity(layer).as_str() {
        "AVLayerVideoGravityResize" => (across, down),
        "AVLayerVideoGravityResizeAspectFill" => (across.max(down), across.max(down)),
        _ => (across.min(down), across.min(down)),
    };
    let size = Size {
        width: wide * across,
        height: high * down,
    };
    let origin = Point {
        x: bounds.origin.x + (bounds.size.width - size.width) / 2.0,
        y: bounds.origin.y + (bounds.size.height - size.height) / 2.0,
    };
    Some(Shown {
        area: Rect { origin, size },
        angle,
        mirrored: is_mirrored(connection, 0),
    })
}

impl Shown {
    /// A point of the layer as a share of the camera's own picture, which lies on its side.
    fn to_device(&self, point: Point) -> Point {
        let mut across = (point.x - self.area.origin.x) / self.area.size.width;
        let down = (point.y - self.area.origin.y) / self.area.size.height;
        if self.mirrored {
            across = 1.0 - across;
        }
        let (x, y) = match self.angle {
            90 => (down, 1.0 - across),
            180 => (1.0 - across, 1.0 - down),
            270 => (1.0 - down, across),
            _ => (across, down),
        };
        Point { x, y }
    }

    fn to_layer(&self, point: Point) -> Point {
        let (mut across, down) = match self.angle {
            90 => (1.0 - point.y, point.x),
            180 => (1.0 - point.x, 1.0 - point.y),
            270 => (point.y, 1.0 - point.x),
            _ => (point.x, point.y),
        };
        if self.mirrored {
            across = 1.0 - across;
        }
        Point {
            x: self.area.origin.x + across * self.area.size.width,
            y: self.area.origin.y + down * self.area.size.height,
        }
    }
}

/// The rectangle between two turned corners.
fn turned(rect: Rect, turn: impl Fn(Point) -> Point) -> Rect {
    let first = turn(rect.origin);
    let last = turn(Point {
        x: rect.origin.x + rect.size.width,
        y: rect.origin.y + rect.size.height,
    });
    Rect::new(
        first.x.min(last.x),
        first.y.min(last.y),
        (first.x - last.x).abs(),
        (first.y - last.y).abs(),
    )
}

extern "C" fn device_point(this: Id, _: Sel, point: Point) -> Point {
    shown(this).map_or(Point { x: 0.5, y: 0.5 }, |shown| shown.to_device(point))
}

extern "C" fn layer_point(this: Id, _: Sel, point: Point) -> Point {
    shown(this).map_or(Point::default(), |shown| shown.to_layer(point))
}

extern "C" fn device_rect(this: Id, _: Sel, rect: Rect) -> Rect {
    shown(this).map_or(Rect::default(), |shown| turned(rect, |point| shown.to_device(point)))
}

extern "C" fn layer_rect(this: Id, _: Sel, rect: Rect) -> Rect {
    shown(this).map_or(Rect::default(), |shown| turned(rect, |point| shown.to_layer(point)))
}

/// A code the camera found, with its places in the layer.
extern "C" fn transformed(this: Id, _: Sel, found: Id) -> Id {
    match shown(this) {
        Some(shown) if found != 0 => super::codes::moved(found, |point| shown.to_layer(point)),
        _ => 0,
    }
}
