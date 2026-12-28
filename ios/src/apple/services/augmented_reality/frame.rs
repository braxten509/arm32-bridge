//! `ARFrame`: one picture of the camera with everything that was known when it was taken.
//!
//! Used by `session`, which makes a frame for each picture, and by the AR views. Uses `camera`, `ray_casts`
//! and `media::core_video`.
//!
//! A frame holds its picture, camera, anchors and light estimate until the game lets go of it.
//!
//! Main parts, in order: `Seen`, `register`, making a frame, and what a frame answers.

use super::camera::{self, View, LANDSCAPE_RIGHT};
use super::{anchors, handed_out, new_object, ray_casts};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::media::core_video;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::property_set;
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;

/// What a frame keeps.
#[derive(Clone, Copy, Default)]
struct Kept {
    image: Id,
    camera: Id,
    anchors: Id,
    light: Id,
    time: f64,
}

static FRAMES: PerObject<Kept> = PerObject::new();

/// The numbers of a `CGAffineTransform`.
#[repr(C)]
struct Affine([f64; 6]);

/// The light in a room, as the camera's exposure tells it.
#[derive(Clone, Copy)]
pub(super) struct Light {
    pub intensity: f64,
    pub temperature: f64,
}

pub(super) fn register() {
    let frame = define_class("ARFrame", "NSObject", INSTANCE_SIZE);
    methods(
        frame,
        &[
            ("timestamp", timestamp as usize),
            ("capturedImage", captured_image as usize),
            ("camera", frame_camera as usize),
            ("anchors", frame_anchors as usize),
            ("lightEstimate", light_estimate as usize),
            (
                "displayTransformForOrientation:viewportSize:",
                display_transform as usize,
            ),
            ("rawFeaturePoints", nothing as usize),
            ("capturedDepthData", nothing as usize),
            ("capturedDepthDataTimestamp", zero_time as usize),
            ("segmentationBuffer", nothing as usize),
            ("estimatedDepthData", nothing as usize),
            ("detectedBody", nothing as usize),
            ("geoTrackingStatus", nothing as usize),
            ("sceneDepth", nothing as usize),
            ("smoothedSceneDepth", nothing as usize),
            ("cameraGrainTexture", nothing as usize),
            ("cameraGrainIntensity", no_grain as usize),
            ("worldMappingStatus", not_mapped as usize),
            ("exifData", exif_data as usize),
            ("hitTest:types:", hit_test as usize),
            ("raycastQueryFromPoint:allowingTarget:alignment:", ray_query as usize),
            ("copyWithZone:", same as usize),
        ],
    );
    sweeper::sweep_releasing_class(frame, ended);
    sweeper::sweep_releasing_class(runtime::class_named("ARLightEstimate"), |_| {});
}

fn ended(frame: Id) {
    if let Some(kept) = FRAMES.forget(frame) {
        core_video::released(kept.image);
        for object in [kept.camera, kept.anchors, kept.light] {
            if object != 0 {
                counted::release(object);
            }
        }
    }
}

// ----- Making a frame -----

/// A frame of `view`, held by the caller. `image` is the camera's picture, held by the frame too.
pub(super) fn make(view: View, image: Id, anchors: &[Id], light: Option<Light>, time: f64) -> Id {
    core_video::retained(image);
    let list = anchors::array_of(anchors);
    counted::retain(list);
    let estimate = light.map_or(0, |light| {
        let made = new_object("ARLightEstimate");
        property_set(made, "ambientIntensity", light.intensity.to_bits());
        property_set(made, "ambientColorTemperature", light.temperature.to_bits());
        made
    });
    let frame = new_object("ARFrame");
    let kept = Kept {
        image,
        camera: camera::make(view),
        anchors: list,
        light: estimate,
        time,
    };
    FRAMES.set(frame, kept);
    frame
}

fn kept(frame: Id) -> Kept {
    FRAMES.read(frame, |kept| *kept).unwrap_or_default()
}

/// The camera object of a frame.
pub(super) fn camera_of(frame: Id) -> Id {
    kept(frame).camera
}

/// The view of a frame's camera.
pub(super) fn view_of(frame: Id) -> View {
    camera::view_of(kept(frame).camera)
}

/// The intensity of a frame's light estimate, if it has one.
pub(super) fn intensity_of(frame: Id) -> Option<f64> {
    let light = kept(frame).light;
    let bits = crate::apple::shared::properties::property_get(light, "ambientIntensity")?;
    Some(f64::from_bits(bits))
}

/// The camera's picture of a frame.
pub(super) fn image_of(frame: Id) -> Id {
    kept(frame).image
}

// ----- What a frame answers -----

extern "C" fn timestamp(this: Id, _: Sel) -> f64 {
    kept(this).time
}

extern "C" fn captured_image(this: Id, _: Sel) -> Id {
    kept(this).image
}

extern "C" fn frame_camera(this: Id, _: Sel) -> Id {
    handed_out(kept(this).camera)
}

extern "C" fn frame_anchors(this: Id, _: Sel) -> Id {
    handed_out(kept(this).anchors)
}

extern "C" fn light_estimate(this: Id, _: Sel) -> Id {
    handed_out(kept(this).light)
}

extern "C" fn display_transform(this: Id, _: Sel, orientation: isize, viewport: Size) -> Affine {
    Affine(camera::display_transform(&view_of(this), orientation, viewport))
}

extern "C" fn nothing(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn zero_time(_: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn no_grain(_: Id, _: Sel) -> f32 {
    0.0
}

/// `ARWorldMappingStatusNotAvailable`.
extern "C" fn not_mapped(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn exif_data(this: Id, _: Sel) -> Id {
    let exposure = view_of(this).exposure;
    if exposure <= 0.0 {
        return counted::autorelease(collections::dictionary_from(&[]));
    }
    let number = runtime::send(runtime::class_named("NSNumber"), "alloc", &[]);
    let number = initialise_double(number, exposure);
    let information = collections::dictionary_from(&[(string::hand_out("ExposureTime"), number)]);
    counted::release(number);
    counted::autorelease(information)
}

fn initialise_double(number: Id, value: f64) -> Id {
    let selector = runtime::sel("initWithDouble:");
    match runtime::imp_for(number, selector) {
        Some(found) => {
            // SAFETY: `initWithDouble:` takes one double and returns the number.
            let initialise: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
            initialise(number, selector, value)
        }
        None => number,
    }
}

extern "C" fn hit_test(this: Id, selector: Sel, _at: Point, _types: usize) -> Id {
    ray_casts::nothing_found(this, selector)
}

/// The ray through a place of the picture, given from 0 to 1 each way.
extern "C" fn ray_query(this: Id, _: Sel, at: Point, target: isize, alignment: isize) -> Id {
    let view = view_of(this);
    let picture = Size {
        width: f64::from(view.width),
        height: f64::from(view.height),
    };
    let pixel = Point {
        x: at.x * picture.width,
        y: at.y * picture.height,
    };
    let (origin, direction) = camera::ray_through(&view, pixel, LANDSCAPE_RIGHT, picture);
    ray_casts::query(origin, direction, target, alignment)
}

extern "C" fn same(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}
