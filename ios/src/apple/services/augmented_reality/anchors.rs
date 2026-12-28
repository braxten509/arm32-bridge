//! `ARAnchor` and its kinds: places in the world that a game names and a session keeps.
//!
//! Used by `super::register`, `session` and the AR views. Uses `super::vectors`.
//!
//! A game makes plain anchors, environment probes and geographic anchors; the other kinds are only ever
//! found by world, face or body tracking, which don't run here, so they exist and hold nothing.
//!
//! Main parts, in order: `register`, what an anchor keeps, plain anchors, copying and archiving, probes,
//! geographic anchors, and what the found kinds answer.

use std::arch::aarch64::float32x4_t;

use super::vectors::{self, Float4x4, Matrix};
use super::{camera, has_camera, new_identifier, object_of, text_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::described::Answer::Whole;
use crate::apple::shared::described::Kind::{self, Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const NO: isize = 0;
/// `ARAltitudeSourceUnknown` and `ARAltitudeSourceUserDefined`.
const ALTITUDE_UNKNOWN: u64 = 0;
const ALTITUDE_GIVEN: u64 = 3;
/// The bytes of a transform in an archive.
const TRANSFORM_BYTES: usize = 64;
const EXTENT_KEYS: [&str; 3] = ["extentX", "extentY", "extentZ"];
const GEOGRAPHIC_KEYS: [&str; 4] = ["latitude", "longitude", "altitude", "altitudeSource"];

/// What an anchor keeps beside its properties.
#[derive(Clone, Copy)]
struct Place {
    transform: Matrix,
    /// Half a probe's box, without end unless the game gave one.
    extent: [f32; 3],
}

impl Default for Place {
    fn default() -> Self {
        Place {
            transform: vectors::IDENTITY,
            extent: [f32::INFINITY; 3],
        }
    }
}

static PLACES: PerObject<Place> = PerObject::new();

/// The kinds no app makes itself.
const FOUND_KINDS: &[Described] = &[
    Described {
        properties: &[
            ("alignment", Kind::Whole(0)),
            ("planeExtent", Strong),
            ("geometry", Strong),
            ("classification", Kind::Whole(0)),
            ("classificationStatus", Kind::Whole(0)),
        ],
        of_class: &[("isClassificationSupported", Whole(NO))],
        ..found("ARPlaneAnchor")
    },
    Described {
        properties: &[
            ("referenceImage", Strong),
            ("estimatedScaleFactor", Kind::Real(1.0)),
            ("tracked", Flag(false)),
        ],
        ..found("ARImageAnchor")
    },
    Described {
        properties: &[("referenceObject", Strong)],
        ..found("ARObjectAnchor")
    },
    Described {
        properties: &[("geometry", Strong), ("blendShapes", Strong), ("tracked", Flag(false))],
        ..found("ARFaceAnchor")
    },
    Described {
        properties: &[
            ("skeleton", Strong),
            ("estimatedScaleFactor", Kind::Real(1.0)),
            ("tracked", Flag(false)),
        ],
        ..found("ARBodyAnchor")
    },
    found("ARParticipantAnchor"),
    Described {
        properties: &[("geometry", Strong)],
        ..found("ARMeshAnchor")
    },
    Described {
        properties: &[
            ("url", Strong),
            ("urlDecodingState", Kind::Whole(0)),
            ("radius", Kind::Single(0.0)),
            ("tracked", Flag(false)),
        ],
        ..found("ARAppClipCodeAnchor")
    },
];

const fn found(name: &'static str) -> Described {
    Described {
        name,
        parent: "ARAnchor",
        ..BARE
    }
}

pub(super) fn register() {
    let anchor = define_class("ARAnchor", "NSObject", INSTANCE_SIZE);
    methods(
        anchor,
        &[
            ("initWithTransform:", init_with_transform as usize),
            ("initWithName:transform:", init_with_name as usize),
            ("initWithAnchor:", init_with_anchor as usize),
            ("initWithCoder:", decode as usize),
            ("encodeWithCoder:", encode as usize),
            ("copyWithZone:", copy as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("identifier", identifier as usize),
            ("sessionIdentifier", session_identifier as usize),
            ("name", name as usize),
            ("transform", gives_vectors!(transform)),
            ("description", description as usize),
        ],
    );
    class_methods(anchor, &[("supportsSecureCoding", yes as usize)]);
    describe(FOUND_KINDS);
    methods(
        runtime::class_named("ARPlaneAnchor"),
        &[("center", zero_vector as usize), ("extent", zero_vector as usize)],
    );
    methods(
        runtime::class_named("ARFaceAnchor"),
        &[
            ("leftEyeTransform", gives_vectors!(identity)),
            ("rightEyeTransform", gives_vectors!(identity)),
            ("lookAtPoint", zero_vector as usize),
        ],
    );
    register_probe();
    register_geographic();
    let kinds = FOUND_KINDS.iter().map(|kind| kind.name);
    for name in kinds.chain(["ARAnchor", "AREnvironmentProbeAnchor", "ARGeoAnchor"]) {
        sweeper::sweep_releasing_class(runtime::class_named(name), ended);
    }
}

fn ended(anchor: Id) {
    PLACES.forget(anchor);
}

// ----- Plain anchors -----

/// Where an anchor is.
pub(super) fn transform_of(anchor: Id) -> Matrix {
    PLACES
        .read(anchor, |place| place.transform)
        .unwrap_or(vectors::IDENTITY)
}

/// Moves an anchor, as a session does when its world's zero moves.
pub(super) fn move_to(anchor: Id, transform: Matrix) {
    PLACES.with(anchor, |place| place.transform = transform);
}

/// Marks an anchor as belonging to the session with this identifier.
pub(super) fn join(anchor: Id, session_identifier: Id) {
    property_set_object(anchor, "sessionIdentifier", session_identifier);
}

fn begin(this: Id, name: Id, transform: Matrix) -> Id {
    if this == 0 {
        return 0;
    }
    PLACES.set(
        this,
        Place {
            transform,
            ..Place::default()
        },
    );
    property_set_object(this, "identifier", new_identifier());
    keep_name(this, name);
    this
}

fn keep_name(anchor: Id, name: Id) {
    let copy = match name {
        0 => 0,
        name => runtime::send(name, "copy", &[]),
    };
    property_set_object(anchor, "name", copy);
    if copy != 0 {
        counted::release(copy);
    }
}

extern "C" fn init_with_transform(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) -> Id {
    begin(this, 0, vectors::matrix_in(first, second, third, fourth))
}

extern "C" fn init_with_name(
    this: Id,
    _: Sel,
    name: Id,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) -> Id {
    begin(this, name, vectors::matrix_in(first, second, third, fourth))
}

/// The same anchor anew: the same place, name and identifier.
extern "C" fn init_with_anchor(this: Id, _: Sel, anchor: Id) -> Id {
    if this == 0 || anchor == 0 {
        return this;
    }
    PLACES.carry(anchor, this);
    for key in ["identifier", "sessionIdentifier", "name"] {
        property_set_object(this, key, object_of(anchor, key));
    }
    for key in GEOGRAPHIC_KEYS {
        if let Some(value) = property_get(anchor, key) {
            property_set(this, key, value);
        }
    }
    this
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    object_of(this, "identifier")
}

extern "C" fn session_identifier(this: Id, _: Sel) -> Id {
    object_of(this, "sessionIdentifier")
}

extern "C" fn name(this: Id, _: Sel) -> Id {
    object_of(this, "name")
}

extern "C" fn transform(this: Id, _: Sel) -> Float4x4 {
    vectors::matrix_out(transform_of(this))
}

extern "C" fn identity(_: Id, _: Sel) -> Float4x4 {
    vectors::matrix_out(vectors::IDENTITY)
}

extern "C" fn zero_vector(_: Id, _: Sel) -> float32x4_t {
    vectors::vector([0.0; 4])
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let class = runtime::send(this, "class", &[]);
    let class = text_of(runtime::send(class, "description", &[]));
    let identifier = text_of(runtime::send(object_of(this, "identifier"), "UUIDString", &[]));
    let matrix = transform_of(this);
    let [x, y, z, _] = matrix[3];
    let [pitch, yaw, roll] = camera::euler(&matrix).map(f32::to_degrees);
    string::hand_out(&format!(
        "<{class}: {this:#x} identifier=\"{identifier}\" transform=<translation=({x:.6} {y:.6} {z:.6}) \
         rotation=({pitch:.2}° {yaw:.2}° {roll:.2}°)>>"
    ))
}

/// Anchors are one and the same by their identifier, however often they were copied.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let kind = runtime::class_named("ARAnchor");
    if other == 0 || !runtime::is_kind_of(other, kind) {
        return false;
    }
    let second = object_of(other, "identifier");
    runtime::send(object_of(this, "identifier"), "isEqual:", &[second]) & 0xFF != 0
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    runtime::send(object_of(this, "identifier"), "hash", &[])
}

// ----- Copying and archiving -----

/// A new anchor of the same kind, made through `initWithAnchor:`, which a game's own kinds extend.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::send(this, "class", &[]);
    let made = runtime::send(class, "alloc", &[]);
    runtime::send(made, "initWithAnchor:", &[this])
}

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

fn keep(coder: Id, key: &str, value: Id) {
    if value != 0 {
        runtime::send(coder, "encodeObject:forKey:", &[value, string::hand_out(key)]);
    }
}

fn read(coder: Id, key: &str, class: &str) -> Id {
    let class = runtime::class_named(class);
    runtime::send(coder, "decodeObjectOfClass:forKey:", &[class, string::hand_out(key)])
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    let place = PLACES.read(this, |place| *place).unwrap_or_default();
    let numbers = vectors::flat(&place.transform);
    for key in ["transform", "referenceTransform"] {
        let words = [numbers.as_ptr() as usize, TRANSFORM_BYTES, string::hand_out(key)];
        runtime::send(coder, "encodeBytes:length:forKey:", &words);
    }
    keep(coder, "identifier", object_of(this, "identifier"));
    // An iPhone writes the name also where there is none.
    let name = [object_of(this, "name"), string::hand_out("name")];
    runtime::send(coder, "encodeObject:forKey:", &name);
    let hidden = [0, string::hand_out("isHiddenFromPublicDelegate")];
    runtime::send(coder, "encodeBool:forKey:", &hidden);
    encode_double(coder, "lastUpdateTimestamp", 0.0);
    // The numbers of a geographic anchor and the box of a probe travel as their bits.
    for key in GEOGRAPHIC_KEYS {
        if let Some(value) = property_get(this, key) {
            keep(coder, key, collections::number_int(value as i64));
        }
    }
    if place.extent.iter().any(|half| half.is_finite()) {
        for (key, half) in EXTENT_KEYS.into_iter().zip(place.extent) {
            keep(coder, key, collections::number_int(i64::from(half.to_bits())));
        }
    }
}

fn encode_double(coder: Id, key: &str, value: f64) {
    let selector = runtime::sel("encodeDouble:forKey:");
    if let Some(found) = runtime::imp_for(coder, selector) {
        // SAFETY: the message takes a double and the key.
        let encode: extern "C" fn(Id, Sel, f64, Id) = unsafe { std::mem::transmute(found) };
        encode(coder, selector, value, string::hand_out(key));
    }
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    let mut length = 0usize;
    let words = [string::hand_out("transform"), std::ptr::addr_of_mut!(length) as usize];
    let start = runtime::send(coder, "decodeBytesForKey:returnedLength:", &words) as *const u8;
    let mut transform = vectors::IDENTITY;
    if !start.is_null() && length == TRANSFORM_BYTES {
        // SAFETY: the coder answered that many bytes, maybe not aligned.
        let numbers = unsafe { std::ptr::read_unaligned(start.cast::<[f32; 16]>()) };
        transform = vectors::from_flat(numbers);
    }
    begin(this, read(coder, "name", "NSString"), transform);
    let identifier = read(coder, "identifier", "NSUUID");
    if identifier != 0 {
        property_set_object(this, "identifier", identifier);
    }
    for key in GEOGRAPHIC_KEYS {
        if let Some(value) = read_number(coder, key) {
            property_set(this, key, value);
        }
    }
    for (side, key) in EXTENT_KEYS.into_iter().enumerate() {
        if let Some(bits) = read_number(coder, key) {
            PLACES.with(this, |place| place.extent[side] = f32::from_bits(bits as u32));
        }
    }
    this
}

fn read_number(coder: Id, key: &str) -> Option<u64> {
    match read(coder, key, "NSNumber") {
        0 => None,
        number => Some(runtime::send(number, "unsignedLongLongValue", &[]) as u64),
    }
}

// ----- Environment probes -----

fn register_probe() {
    let probe = define_class("AREnvironmentProbeAnchor", "ARAnchor", INSTANCE_SIZE);
    methods(
        probe,
        &[
            ("initWithTransform:extent:", init_probe as usize),
            ("initWithName:transform:extent:", init_named_probe as usize),
            ("initWithAnchor:", init_probe_again as usize),
            ("extent", probe_extent as usize),
            ("environmentTexture", nil as usize),
        ],
    );
}

extern "C" fn nil(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn init_probe(
    this: Id,
    selector: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
    extent: float32x4_t,
) -> Id {
    init_named_probe(this, selector, 0, first, second, third, fourth, extent)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn init_named_probe(
    this: Id,
    _: Sel,
    name: Id,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
    extent: float32x4_t,
) -> Id {
    let made = begin(this, name, vectors::matrix_in(first, second, third, fourth));
    PLACES.with(made, |place| place.extent = vectors::numbers3(extent));
    made
}

extern "C" fn init_probe_again(this: Id, selector: Sel, anchor: Id) -> Id {
    init_with_anchor(this, selector, anchor)
}

extern "C" fn probe_extent(this: Id, _: Sel) -> float32x4_t {
    vectors::vector3(PLACES.read(this, |place| place.extent).unwrap_or([f32::INFINITY; 3]))
}

// ----- Geographic anchors -----

fn register_geographic() {
    let anchor = define_class("ARGeoAnchor", "ARAnchor", INSTANCE_SIZE);
    methods(
        anchor,
        &[
            ("initWithCoordinate:", init_at as usize),
            ("initWithCoordinate:altitude:", init_at_height as usize),
            ("initWithName:coordinate:", init_named_at as usize),
            ("initWithName:coordinate:altitude:", init_named_at_height as usize),
            ("coordinate", coordinate as usize),
            ("altitude", altitude as usize),
            ("altitudeSource", altitude_source as usize),
            ("isTracked", not as usize),
        ],
    );
}

fn begin_at(this: Id, name: Id, coordinate: Point, altitude: Option<f64>) -> Id {
    let made = begin(this, name, vectors::IDENTITY);
    // The simulator keeps none of where an anchor was put.
    if made != 0 && has_camera() {
        property_set(made, "latitude", coordinate.x.to_bits());
        property_set(made, "longitude", coordinate.y.to_bits());
        property_set(made, "altitude", altitude.unwrap_or(0.0).to_bits());
        let source = match altitude {
            Some(_) => ALTITUDE_GIVEN,
            None => ALTITUDE_UNKNOWN,
        };
        property_set(made, "altitudeSource", source);
    }
    made
}

// A `CLLocationCoordinate2D` travels as a point does, latitude first.
extern "C" fn init_at(this: Id, _: Sel, coordinate: Point) -> Id {
    begin_at(this, 0, coordinate, None)
}

extern "C" fn init_at_height(this: Id, _: Sel, coordinate: Point, altitude: f64) -> Id {
    begin_at(this, 0, coordinate, Some(altitude))
}

extern "C" fn init_named_at(this: Id, _: Sel, name: Id, coordinate: Point) -> Id {
    begin_at(this, name, coordinate, None)
}

extern "C" fn init_named_at_height(this: Id, _: Sel, name: Id, coordinate: Point, altitude: f64) -> Id {
    begin_at(this, name, coordinate, Some(altitude))
}

fn real(anchor: Id, key: &'static str) -> f64 {
    property_get(anchor, key).map_or(0.0, f64::from_bits)
}

extern "C" fn coordinate(this: Id, _: Sel) -> Point {
    Point {
        x: real(this, "latitude"),
        y: real(this, "longitude"),
    }
}

extern "C" fn altitude(this: Id, _: Sel) -> f64 {
    real(this, "altitude")
}

extern "C" fn altitude_source(this: Id, _: Sel) -> isize {
    property_get(this, "altitudeSource").unwrap_or(ALTITUDE_UNKNOWN) as isize
}

extern "C" fn not(_: Id, _: Sel) -> bool {
    false
}

/// The anchors of a list, as the array an app gets.
pub(super) fn array_of(anchors: &[Id]) -> Id {
    collections::array_autoreleased(anchors)
}
