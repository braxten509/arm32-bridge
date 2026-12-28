//! `CLLocation` and the other values Core Location hands out: headings, visits, floors and where a fix came from.
//!
//! Used by `super::register`, the game, and `super::tracking`, which makes them from the phone's fixes. Uses
//! `shared::{object, properties, sweeper}`, `super::geometry` and `NSDateFormatter`.
//!
//! Main parts, in order: a fix's values, `register`, making places, their getters, saving, and the smaller
//! classes.

use super::geometry::meters_apart;
use super::Coordinate;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// What a course, a speed or an accuracy says when it is not known.
pub(super) const UNKNOWN: f64 = -1.0;
const LOCATION: &str = "CLLocation";
const HEADING: &str = "CLHeading";
const VISIT: &str = "CLVisit";
/// `NSDateFormatterShortStyle` and `NSDateFormatterFullStyle`.
const SHORT_STYLE: usize = 1;
const FULL_STYLE: usize = 4;
/// The numbers of a place, as they are saved.
const KEPT: [&str; 11] = [
    "latitude",
    "longitude",
    "altitude",
    "ellipsoidalAltitude",
    "horizontalAccuracy",
    "verticalAccuracy",
    "course",
    "courseAccuracy",
    "speed",
    "speedAccuracy",
    "simulated",
];

/// One fix of the phone's, or what a game made a place from.
#[derive(Clone, Copy)]
pub(super) struct Fix {
    pub at: Coordinate,
    pub altitude: f64,
    pub ellipsoidal: f64,
    pub horizontal: f64,
    pub vertical: f64,
    pub course: f64,
    pub course_accuracy: f64,
    pub speed: f64,
    pub speed_accuracy: f64,
    /// Seconds since 2001.
    pub time: f64,
    pub simulated: bool,
}

impl Default for Fix {
    fn default() -> Self {
        Self {
            at: Coordinate::default(),
            altitude: 0.0,
            ellipsoidal: 0.0,
            horizontal: 0.0,
            vertical: UNKNOWN,
            course: UNKNOWN,
            course_accuracy: UNKNOWN,
            speed: UNKNOWN,
            speed_accuracy: UNKNOWN,
            time: 0.0,
            simulated: false,
        }
    }
}

/// Makes the classes of places, headings and visits.
pub(super) fn register() {
    let place = define_class(LOCATION, "NSObject", 8);
    methods(
        place,
        &[
            ("init", init as usize),
            ("initWithLatitude:longitude:", init_at as usize),
            (
                "initWithCoordinate:altitude:horizontalAccuracy:verticalAccuracy:timestamp:",
                init_five as usize,
            ),
            (
                "initWithCoordinate:altitude:horizontalAccuracy:verticalAccuracy:course:speed:timestamp:",
                init_seven as usize,
            ),
            (
                "initWithCoordinate:altitude:horizontalAccuracy:verticalAccuracy:course:courseAccuracy:speed:speedAccuracy:timestamp:",
                init_nine as usize,
            ),
            ("coordinate", coordinate as usize),
            ("altitude", altitude as usize),
            ("ellipsoidalAltitude", ellipsoidal as usize),
            ("horizontalAccuracy", horizontal as usize),
            ("verticalAccuracy", vertical as usize),
            ("course", course as usize),
            ("courseAccuracy", course_accuracy as usize),
            ("speed", speed as usize),
            ("speedAccuracy", speed_accuracy as usize),
            ("timestamp", timestamp as usize),
            ("floor", no_floor as usize),
            ("sourceInformation", source as usize),
            ("distanceFromLocation:", distance as usize),
            ("getDistanceFrom:", distance as usize),
            ("description", description as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
    class_methods(place, &[("supportsSecureCoding", yes as usize)]);

    let heading = define_class(HEADING, "NSObject", 8);
    methods(
        heading,
        &[
            ("magneticHeading", magnetic_heading as usize),
            ("trueHeading", true_heading as usize),
            ("headingAccuracy", heading_accuracy as usize),
            ("x", heading_x as usize),
            ("y", heading_y as usize),
            ("z", heading_z as usize),
            ("timestamp", timestamp as usize),
            ("description", heading_description as usize),
            ("copyWithZone:", itself as usize),
        ],
    );

    let visit = define_class(VISIT, "NSObject", 8);
    methods(
        visit,
        &[
            ("coordinate", coordinate as usize),
            ("horizontalAccuracy", horizontal as usize),
            ("arrivalDate", arrival as usize),
            ("departureDate", departure as usize),
            ("copyWithZone:", itself as usize),
        ],
    );

    let floor = define_class("CLFloor", "NSObject", 8);
    methods(floor, &[("level", floor_level as usize)]);

    let source_class = define_class("CLLocationSourceInformation", "NSObject", 8);
    methods(
        source_class,
        &[
            (
                "initWithSoftwareSimulationState:andExternalAccessoryState:",
                init_source as usize,
            ),
            ("isSimulatedBySoftware", is_simulated as usize),
            ("isProducedByAccessory", is_accessory as usize),
        ],
    );
    // A game on the move makes these again and again.
    for name in [LOCATION, HEADING, VISIT, "CLLocationSourceInformation"] {
        sweeper::sweep_releasing_class(runtime::class_named(name), |_| {});
    }
}

fn new_of(class: &str) -> Id {
    runtime::alloc_instance(runtime::class_named(class))
}

fn number(this: Id, key: &'static str, unset: f64) -> f64 {
    property_get(this, key).map_or(unset, f64::from_bits)
}

fn set_number(this: Id, key: &'static str, value: f64) {
    property_set(this, key, value.to_bits());
}

fn fill(this: Id, fix: &Fix) {
    let values = [
        fix.at.latitude,
        fix.at.longitude,
        fix.altitude,
        fix.ellipsoidal,
        fix.horizontal,
        fix.vertical,
        fix.course,
        fix.course_accuracy,
        fix.speed,
        fix.speed_accuracy,
        f64::from(u8::from(fix.simulated)),
    ];
    for (key, value) in KEPT.into_iter().zip(values) {
        set_number(this, key, value);
    }
}

fn set_time(this: Id, seconds: f64) {
    property_set_new(this, "timestamp", extras::date(seconds));
}

/// A new place holding this fix; the caller owns it.
pub(super) fn location(fix: &Fix) -> Id {
    let made = new_of(LOCATION);
    fill(made, fix);
    set_time(made, fix.time);
    made
}

/// The values a place holds.
pub(super) fn fix_of(this: Id) -> Fix {
    let asked = |name: &str| if this == 0 { 0 } else { runtime::send(this, name, &[]) };
    Fix {
        at: coordinate_of(this),
        altitude: number(this, "altitude", 0.0),
        ellipsoidal: number(this, "ellipsoidalAltitude", 0.0),
        horizontal: number(this, "horizontalAccuracy", 0.0),
        vertical: number(this, "verticalAccuracy", UNKNOWN),
        course: number(this, "course", UNKNOWN),
        course_accuracy: number(this, "courseAccuracy", UNKNOWN),
        speed: number(this, "speed", UNKNOWN),
        speed_accuracy: number(this, "speedAccuracy", UNKNOWN),
        time: extras::date_value(asked("timestamp")),
        simulated: number(this, "simulated", 0.0) != 0.0,
    }
}

fn coordinate_of(this: Id) -> Coordinate {
    Coordinate {
        latitude: number(this, "latitude", 0.0),
        longitude: number(this, "longitude", 0.0),
    }
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    fill(this, &Fix::default());
    set_time(this, extras::now_since_2001());
    this
}

extern "C" fn init_at(this: Id, selector: Sel, latitude: f64, longitude: f64) -> Id {
    init(this, selector);
    set_number(this, "latitude", latitude);
    set_number(this, "longitude", longitude);
    this
}

fn made(this: Id, fix: Fix, timestamp: Id) -> Id {
    fill(this, &fix);
    let time = if timestamp == 0 {
        extras::now_since_2001()
    } else {
        extras::date_value(timestamp)
    };
    set_time(this, time);
    this
}

extern "C" fn init_five(
    this: Id,
    _: Sel,
    at: Coordinate,
    altitude: f64,
    horizontal: f64,
    vertical: f64,
    timestamp: Id,
) -> Id {
    let fix = Fix {
        at,
        altitude,
        horizontal,
        vertical,
        ..Fix::default()
    };
    made(this, fix, timestamp)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn init_seven(
    this: Id,
    _: Sel,
    at: Coordinate,
    altitude: f64,
    horizontal: f64,
    vertical: f64,
    course: f64,
    speed: f64,
    timestamp: Id,
) -> Id {
    let fix = Fix {
        at,
        altitude,
        horizontal,
        vertical,
        course,
        speed,
        ..Fix::default()
    };
    made(this, fix, timestamp)
}

/// With the place's two, nine numbers: one more than the registers for numbers hold, so the last comes on
/// the stack.
#[allow(clippy::too_many_arguments)]
extern "C" fn init_nine(
    this: Id,
    _: Sel,
    at: Coordinate,
    altitude: f64,
    horizontal: f64,
    vertical: f64,
    course: f64,
    course_accuracy: f64,
    speed: f64,
    speed_accuracy: f64,
    timestamp: Id,
) -> Id {
    let fix = Fix {
        at,
        altitude,
        horizontal,
        vertical,
        course,
        course_accuracy,
        speed,
        speed_accuracy,
        ..Fix::default()
    };
    made(this, fix, timestamp)
}

extern "C" fn coordinate(this: Id, _: Sel) -> Coordinate {
    coordinate_of(this)
}

macro_rules! numbers {
    ($($getter:ident => $key:literal, $unset:expr;)*) => {
        $(extern "C" fn $getter(this: Id, _: Sel) -> f64 {
            number(this, $key, $unset)
        })*
    };
}

numbers! {
    altitude => "altitude", 0.0;
    ellipsoidal => "ellipsoidalAltitude", 0.0;
    horizontal => "horizontalAccuracy", 0.0;
    vertical => "verticalAccuracy", UNKNOWN;
    course => "course", UNKNOWN;
    course_accuracy => "courseAccuracy", UNKNOWN;
    speed => "speed", UNKNOWN;
    speed_accuracy => "speedAccuracy", UNKNOWN;
    magnetic_heading => "magneticHeading", 0.0;
    true_heading => "trueHeading", UNKNOWN;
    heading_accuracy => "headingAccuracy", UNKNOWN;
    heading_x => "x", 0.0;
    heading_y => "y", 0.0;
    heading_z => "z", 0.0;
}

fn kept(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

extern "C" fn timestamp(this: Id, _: Sel) -> Id {
    kept(this, "timestamp")
}

extern "C" fn no_floor(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn source(this: Id, _: Sel) -> Id {
    let made = new_of("CLLocationSourceInformation");
    property_set(made, "simulated", u64::from(number(this, "simulated", 0.0) != 0.0));
    counted::autorelease(made)
}

extern "C" fn distance(this: Id, _: Sel, other: Id) -> f64 {
    if other == 0 {
        return UNKNOWN;
    }
    meters_apart(coordinate_of(this), coordinate_of(other))
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let fix = fix_of(this);
    let formatter = runtime::send(
        runtime::send(runtime::class_named("NSDateFormatter"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(formatter, "setDateStyle:", &[SHORT_STYLE]);
    runtime::send(formatter, "setTimeStyle:", &[FULL_STYLE]);
    let date = runtime::send(formatter, "stringFromDate:", &[kept(this, "timestamp")]);
    let date = if date == 0 { String::new() } else { string::get(date) };
    counted::release(formatter);
    string::hand_out(&format!(
        "<{:+.8},{:+.8}> +/- {:.2}m (speed {:.2} mps / course {:.2}) @ {date}",
        fix.at.latitude, fix.at.longitude, fix.horizontal, fix.speed, fix.course
    ))
}

extern "C" fn itself(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

/// A place's copy is another object, which `isEqual:` tells apart from it, as on an iPhone.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    location(&fix_of(this))
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for key in KEPT.into_iter().chain(["timestamp"]) {
        let value = if key == "timestamp" {
            extras::date_value(kept(this, key))
        } else {
            number(this, key, 0.0)
        };
        let boxed = collections::number_float(value);
        runtime::send(coder, "encodeObject:forKey:", &[boxed, string::hand_out(key)]);
        counted::release(boxed);
    }
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    let read = |key: &str| {
        let value = runtime::send(coder, "decodeObjectForKey:", &[string::hand_out(key)]);
        collections::is_number(value).then(|| collections::number_as_f64(value))
    };
    fill(this, &Fix::default());
    for key in KEPT {
        if let Some(value) = read(key) {
            set_number(this, key, value);
        }
    }
    set_time(this, read("timestamp").unwrap_or(0.0));
    this
}

/// A new heading; the caller owns it. `values` are magnetic, true, accuracy, x, y and z.
pub(super) fn heading(values: [f64; 6], time: f64) -> Id {
    let made = new_of(HEADING);
    let keys = ["magneticHeading", "trueHeading", "headingAccuracy", "x", "y", "z"];
    for (key, value) in keys.into_iter().zip(values) {
        set_number(made, key, value);
    }
    set_time(made, time);
    made
}

extern "C" fn heading_description(this: Id, selector: Sel) -> Id {
    string::hand_out(&format!(
        "magneticHeading {:.2} trueHeading {:.2} accuracy {:.2} x {:+.3} y {:+.3} z {:+.3}",
        magnetic_heading(this, selector),
        true_heading(this, selector),
        heading_accuracy(this, selector),
        heading_x(this, selector),
        heading_y(this, selector),
        heading_z(this, selector)
    ))
}

/// A new visit; the caller owns it. Without a departure the player is still there.
pub(super) fn visit(at: Coordinate, accuracy: f64, arrived: f64, left: Option<f64>) -> Id {
    let made = new_of(VISIT);
    set_number(made, "latitude", at.latitude);
    set_number(made, "longitude", at.longitude);
    set_number(made, "horizontalAccuracy", accuracy);
    property_set_new(made, "arrivalDate", extras::date(arrived));
    match left {
        Some(seconds) => property_set_new(made, "departureDate", extras::date(seconds)),
        None => {
            let never = runtime::send(runtime::class_named("NSDate"), "distantFuture", &[]);
            property_set_object(made, "departureDate", never);
        }
    }
    made
}

extern "C" fn arrival(this: Id, _: Sel) -> Id {
    kept(this, "arrivalDate")
}

extern "C" fn departure(this: Id, _: Sel) -> Id {
    kept(this, "departureDate")
}

extern "C" fn floor_level(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn init_source(this: Id, _: Sel, simulated: bool, accessory: bool) -> Id {
    property_set(this, "simulated", u64::from(simulated));
    property_set(this, "accessory", u64::from(accessory));
    this
}

extern "C" fn is_simulated(this: Id, _: Sel) -> bool {
    property_get(this, "simulated") == Some(1)
}

extern "C" fn is_accessory(this: Id, _: Sel) -> bool {
    property_get(this, "accessory") == Some(1)
}
