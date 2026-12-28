//! `ARConfiguration`, its kinds, and the video formats a session can run with.
//!
//! Used by `super::register` and `session`. Uses `apple::shared::described` for the classes and
//! `media::video_assets::capture` for the camera's picture sizes.
//!
//! Only orientation tracking runs, and only on a phone with a camera and a turning sensor. Every other kind
//! says it is not supported and can still be made, set, copied and kept.
//!
//! Main parts, in order: the tables, `register`, what is supported, video formats, and copying.

use std::sync::OnceLock;

use super::{empty_set, handed_out, has_camera, new_object, object_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::media::video_assets::capture;
use crate::apple::services::system;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Nothing, Whole};
use crate::apple::shared::described::Kind::{self, Flag, Strong};
use crate::apple::shared::described::{all_properties, describe, Described, BARE};
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `ARWorldAlignmentGravity` and `ARWorldAlignmentGravityAndHeading`.
pub(super) const GRAVITY: isize = 0;
const GRAVITY_AND_HEADING: isize = 1;
/// The frames a second an AR session asks the camera for.
const FRAMES: i32 = 30;
const NO: isize = 0;
const ORIENTATION: &str = "AROrientationTrackingConfiguration";
/// `AVCaptureDevicePositionBack`.
const BACK: u64 = 1;

/// Every kind of configuration a game can make.
const KINDS: [&str; 9] = [
    "ARConfiguration",
    "ARWorldTrackingConfiguration",
    ORIENTATION,
    "ARFaceTrackingConfiguration",
    "ARImageTrackingConfiguration",
    "ARBodyTrackingConfiguration",
    "ARPositionalTrackingConfiguration",
    "ARObjectScanningConfiguration",
    "ARGeoTrackingConfiguration",
];

/// The sets a configuration holds, empty until the game fills them.
const SETS: [&str; 3] = ["detectionImages", "detectionObjects", "trackingImages"];

const COMMON: &[(&str, Kind)] = &[
    ("worldAlignment", Kind::Whole(GRAVITY)),
    ("lightEstimationEnabled", Flag(true)),
    ("providesAudioData", Flag(false)),
    ("videoFormat", Strong),
    ("videoHDRAllowed", Flag(false)),
    ("frameSemantics", Kind::Whole(0)),
];

const WORLD: &[(&str, Kind)] = &[
    ("planeDetection", Kind::Whole(0)),
    ("autoFocusEnabled", Flag(true)),
    ("environmentTexturing", Kind::Whole(0)),
    ("wantsHDREnvironmentTextures", Flag(true)),
    ("initialWorldMap", Strong),
    ("detectionImages", Strong),
    ("detectionObjects", Strong),
    ("maximumNumberOfTrackedImages", Kind::Whole(0)),
    ("automaticImageScaleEstimationEnabled", Flag(false)),
    ("collaborationEnabled", Flag(false)),
    ("userFaceTrackingEnabled", Flag(false)),
    ("sceneReconstruction", Kind::Whole(0)),
    ("appClipCodeTrackingEnabled", Flag(false)),
];

const BODY: &[(&str, Kind)] = &[
    ("planeDetection", Kind::Whole(0)),
    ("autoFocusEnabled", Flag(true)),
    ("environmentTexturing", Kind::Whole(0)),
    ("wantsHDREnvironmentTextures", Flag(true)),
    ("initialWorldMap", Strong),
    ("detectionImages", Strong),
    ("maximumNumberOfTrackedImages", Kind::Whole(0)),
    ("automaticImageScaleEstimationEnabled", Flag(false)),
    ("automaticSkeletonScaleEstimationEnabled", Flag(false)),
    ("appClipCodeTrackingEnabled", Flag(false)),
];

const fn kind(name: &'static str, properties: &'static [(&'static str, Kind)]) -> Described {
    Described {
        name,
        parent: "ARConfiguration",
        properties,
        ..BARE
    }
}

const CONFIGURATIONS: &[Described] = &[
    Described {
        name: "ARConfiguration",
        properties: COMMON,
        of_class: &[
            ("supportsFrameSemantics:", Whole(NO)),
            ("recommendedVideoFormatFor4KResolution", Nothing),
            ("recommendedVideoFormatForHighResolutionFrameCapturing", Nothing),
        ],
        ..BARE
    },
    Described {
        of_class: &[
            ("supportsSceneReconstruction:", Whole(NO)),
            ("supportsAppClipCodeTracking", Whole(NO)),
            ("supportsUserFaceTracking", Whole(NO)),
        ],
        ..kind("ARWorldTrackingConfiguration", WORLD)
    },
    kind(ORIENTATION, &[("autoFocusEnabled", Flag(true))]),
    Described {
        of_class: &[
            ("supportedNumberOfTrackedFaces", Whole(0)),
            ("supportsWorldTracking", Whole(NO)),
        ],
        ..kind(
            "ARFaceTrackingConfiguration",
            &[
                ("maximumNumberOfTrackedFaces", Kind::Whole(1)),
                ("worldTrackingEnabled", Flag(false)),
            ],
        )
    },
    kind(
        "ARImageTrackingConfiguration",
        &[
            ("autoFocusEnabled", Flag(true)),
            ("trackingImages", Strong),
            ("maximumNumberOfTrackedImages", Kind::Whole(0)),
        ],
    ),
    kind("ARBodyTrackingConfiguration", BODY),
    kind(
        "ARPositionalTrackingConfiguration",
        &[("planeDetection", Kind::Whole(0)), ("initialWorldMap", Strong)],
    ),
    kind(
        "ARObjectScanningConfiguration",
        &[("planeDetection", Kind::Whole(0)), ("autoFocusEnabled", Flag(true))],
    ),
    Described {
        ..kind(
            "ARGeoTrackingConfiguration",
            &[
                ("worldAlignment", Kind::Whole(GRAVITY_AND_HEADING)),
                ("environmentTexturing", Kind::Whole(0)),
                ("wantsHDREnvironmentTextures", Flag(true)),
                ("planeDetection", Kind::Whole(0)),
                ("detectionImages", Strong),
                ("detectionObjects", Strong),
                ("maximumNumberOfTrackedImages", Kind::Whole(0)),
                ("automaticImageScaleEstimationEnabled", Flag(false)),
                ("appClipCodeTrackingEnabled", Flag(false)),
            ],
        )
    },
];

const VIDEO_FORMATS: &[Described] = &[Described {
    name: "ARVideoFormat",
    properties: &[
        ("captureDevicePosition", Kind::Whole(1)),
        (
            "captureDeviceType",
            Kind::Text("AVCaptureDeviceTypeBuiltInWideAngleCamera"),
        ),
        ("framesPerSecond", Kind::Whole(FRAMES as isize)),
        ("recommendedForHighResolutionFrameCapturing", Flag(false)),
        ("videoHDRSupported", Flag(false)),
        ("defaultColorSpace", Kind::Whole(0)),
    ],
    of_object: &[("defaultPhotoSettings", Nothing)],
    ..BARE
}];

/// Settings an iPhone turns on and its simulator leaves at zero.
const ON_WITH_CAMERA: [&str; 4] = [
    "autoFocusEnabled",
    "lightEstimationEnabled",
    "wantsHDREnvironmentTextures",
    "maximumNumberOfTrackedFaces",
];

pub(super) fn register() {
    describe(VIDEO_FORMATS);
    methods(
        runtime::class_named("ARVideoFormat"),
        &[
            ("imageResolution", image_resolution as usize),
            ("copyWithZone:", same as usize),
        ],
    );
    describe(CONFIGURATIONS);
    for name in KINDS {
        let class = runtime::class_named(name);
        class_methods(
            class,
            &[
                ("isSupported", class_is_supported as usize),
                ("supportedVideoFormats", class_formats as usize),
                ("configurableCaptureDeviceForPrimaryCamera", class_device as usize),
            ],
        );
    }
    let base = runtime::class_named("ARConfiguration");
    methods(
        base,
        &[
            ("init", init as usize),
            ("videoFormat", video_format as usize),
            ("copyWithZone:", copy as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
    class_methods(
        runtime::class_named("ARGeoTrackingConfiguration"),
        &[
            ("checkAvailabilityWithCompletionHandler:", availability as usize),
            (
                "checkAvailabilityAtCoordinate:completionHandler:",
                availability_at as usize,
            ),
        ],
    );
    for name in KINDS {
        let class = runtime::class_named(name);
        for (set, getter) in SETS
            .into_iter()
            .zip([detection_images, detection_objects, tracking_images])
        {
            if runtime::send(class, "instancesRespondToSelector:", &[runtime::sel(set) as usize]) & 0xFF != 0 {
                methods(class, &[(set, getter as usize)]);
            }
        }
    }
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    if this != 0 && !has_camera() {
        for key in ON_WITH_CAMERA {
            property_set(this, key, 0);
        }
        property_set(this, "worldAlignment", GRAVITY as u64);
    }
    this
}

/// Geographic tracking can't be had: the answer comes at once, without an error, as the simulator's does.
fn say_unavailable(block: usize) {
    if let Some(done) = DoneBlock::new(block, &[]) {
        done.call();
    }
}

extern "C" fn availability(_: Class, _: Sel, handler: usize) {
    say_unavailable(handler);
}

// A `CLLocationCoordinate2D` comes in the floating-point registers, apart from the block.
extern "C" fn availability_at(_: Class, _: Sel, _place: Point, handler: usize) {
    say_unavailable(handler);
}

// ----- What is supported -----

/// Whether this phone can follow its own turning behind its camera's picture.
pub(super) fn orientation_tracking_possible() -> bool {
    capture::has_camera(false) && system::has_rotation_sensor()
}

fn is_orientation_class(class: Class) -> bool {
    let orientation = runtime::class_named(ORIENTATION);
    runtime::send(class, "isSubclassOfClass:", &[orientation]) & 0xFF != 0
}

/// Whether a session can run with this configuration.
pub(super) fn can_run(configuration: Id) -> bool {
    let orientation = runtime::class_named(ORIENTATION);
    runtime::is_kind_of(configuration, orientation) && orientation_tracking_possible()
}

extern "C" fn class_is_supported(this: Class, _: Sel) -> bool {
    is_orientation_class(this) && orientation_tracking_possible()
}

// ----- Video formats -----

/// The sizes an AR session offers: the shapes an iPhone's has, the largest of 4 to 3 first.
fn sizes() -> Vec<(u32, u32)> {
    let mut sizes: Vec<(u32, u32)> = capture::back_picture_sizes()
        .into_iter()
        .filter(|&(width, height)| (width * 3 == height * 4 || width * 9 == height * 16) && width >= 640)
        .collect();
    sizes.sort_by_key(|&(width, height)| (width * 3 != height * 4, u32::MAX - width));
    sizes
}

/// The video formats of orientation tracking, made once.
fn formats() -> &'static [Id] {
    static FORMATS: OnceLock<Vec<Id>> = OnceLock::new();
    FORMATS.get_or_init(|| {
        if !orientation_tracking_possible() {
            return Vec::new();
        }
        let make = |(width, height): (u32, u32)| {
            let format = new_object("ARVideoFormat");
            property_set(format, "imageWidth", u64::from(width));
            property_set(format, "imageHeight", u64::from(height));
            property_set(format, "captureDevicePosition", BACK);
            format
        };
        sizes().into_iter().map(make).collect()
    })
}

/// The pixels of a video format's pictures.
pub(super) fn size_of_format(format: Id) -> Option<(u32, u32)> {
    let side = |key| property_get(format, key).map(|value| value as u32);
    Some((side("imageWidth")?, side("imageHeight")?))
}

extern "C" fn image_resolution(this: Id, _: Sel) -> Size {
    let (width, height) = size_of_format(this).unwrap_or_default();
    Size {
        width: f64::from(width),
        height: f64::from(height),
    }
}

extern "C" fn class_formats(this: Class, _: Sel) -> Id {
    let formats = if is_orientation_class(this) { formats() } else { &[] };
    collections::array_autoreleased(formats)
}

extern "C" fn class_device(this: Class, _: Sel) -> Id {
    if !class_is_supported(this, 0) {
        return 0;
    }
    runtime::send(
        runtime::class_named("AVCaptureDevice"),
        "defaultDeviceWithDeviceType:mediaType:position:",
        &[
            string::hand_out("AVCaptureDeviceTypeBuiltInWideAngleCamera"),
            string::hand_out("vide"),
            BACK as usize,
        ],
    )
}

/// The format the game chose, or the first the kind offers.
pub(super) extern "C" fn video_format(this: Id, _: Sel) -> Id {
    match object_of(this, "videoFormat") {
        0 if is_orientation_class(runtime::send(this, "class", &[])) => {
            formats().first().map_or(0, |&format| handed_out(format))
        }
        chosen => chosen,
    }
}

// ----- Sets and copying -----

fn set_of(this: Id, key: &'static str) -> Id {
    match object_of(this, key) {
        0 => empty_set(),
        set => set,
    }
}

extern "C" fn detection_images(this: Id, _: Sel) -> Id {
    set_of(this, "detectionImages")
}

extern "C" fn detection_objects(this: Id, _: Sel) -> Id {
    set_of(this, "detectionObjects")
}

extern "C" fn tracking_images(this: Id, _: Sel) -> Id {
    set_of(this, "trackingImages")
}

extern "C" fn same(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

/// A new configuration of the same kind with the same settings, held by the caller.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let made = new_object_of(runtime::send(this, "class", &[]));
    for (key, kind) in all_properties(this) {
        let Some(value) = property_get(this, key) else {
            continue;
        };
        if matches!(kind, Kind::Strong | Kind::Copied | Kind::Text(_)) {
            property_set_object(made, key, value as Id);
        } else {
            property_set(made, key, value);
        }
    }
    made
}

fn new_object_of(class: Class) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    runtime::send(made, "init", &[])
}

// ----- Comparing -----

/// Whether two configurations are of one kind and every setting answers alike.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || runtime::send(this, "class", &[]) != runtime::send(other, "class", &[]) {
        return false;
    }
    all_properties(this).into_iter().all(|(name, kind)| {
        let [first, second] = [this, other].map(|one| runtime::send(one, name, &[]));
        match kind {
            Kind::Flag(_) => first & 0xFF == second & 0xFF,
            Kind::Strong | Kind::Copied | Kind::Text(_) => {
                first == second || (first != 0 && runtime::send(first, "isEqual:", &[second]) & 0xFF != 0)
            }
            _ => first == second,
        }
    })
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let alignment = runtime::send(this, "worldAlignment", &[]);
    runtime::send(this, "class", &[]) ^ alignment
}
