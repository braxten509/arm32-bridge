//! CoreLocation (`CLLocationManager`, `CLLocation`, and `CLRegion`) stand-ins with location services off.
//!
//! Used by `super::register`. Reports location authorization denied and fails update requests
//! with `kCLErrorDenied` on the manager's creating thread run loop, while supporting manual
//! `CLLocation` and `CLRegion` value construction and great-circle geometry.
//!
//! Uses `super::{delegate, get_id}`, `super::super::extras`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`,
//! `crate::apple::core_data::{run_loop, string}`, `crate::apple::screens::controls`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: CoreLocation error/accuracy constants, `Coordinate` struct, `register`,
//! `CLLocationManager` properties and callbacks, `CLLocation` geometry methods, and `CLRegion`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::extras;
use super::{delegate, get_id};
use crate::apple::core_data::run_loop::{self, Loop, Work};
use crate::apple::core_data::{data, string};
use crate::apple::screens::controls::{later, tell};
use crate::apple::shared::counted;
use crate::apple::shared::described::decode_part;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_held, property_set_object,
};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `kCLAuthorizationStatusDenied`: reported when location services are disabled.
const AUTHORIZATION_DENIED: isize = 2;
/// `kCLErrorDenied`.
const LOCATION_DENIED: isize = 1;
/// Wait window before falling back from an unrun creator thread loop to the main loop.
const UNRUN_LOOP_WAIT: Duration = Duration::from_secs(1);
/// Longest distance from the middle of the Earth, and how flat it is.
const EQUATOR_RADIUS_METERS: f64 = 6_378_137.0;
const FLATNESS: f64 = 1.0 / 298.257_223_563;
/// Places this close together are measured as if the ground were flat.
const MOST_FLAT_DEGREES: f64 = 5.0;
const MOST_DISTANCE_STEPS: usize = 100;
const UNKNOWN_LOCATION_METRIC: f64 = -1.0;
/// How a place's moment reads, with the narrow space the phone puts before `AM`.
const MOMENT_PATTERN: &str = "M/d/yy, h:mm:ss\u{202f}a zzzz";
/// A place's numbers, by the names they are kept under, with what each is when never set.
const PLACE_NUMBERS: [(&str, f64); 5] = [
    ("latitude", 0.0),
    ("longitude", 0.0),
    ("altitude", 0.0),
    ("horizontalAccuracy", UNKNOWN_LOCATION_METRIC),
    ("verticalAccuracy", UNKNOWN_LOCATION_METRIC),
];
/// The names a place's parts are archived under.
const PLACE_KEY: &str = "place";
const TIMESTAMP_KEY: &str = "timestamp";

#[repr(C)]
#[derive(Clone, Copy)]
struct Coordinate {
    latitude: f64,
    longitude: f64,
}

/// Registers `CLLocation`, `CLRegion`, `CLLocationManager`, accuracy constants, and `kCLErrorDomain`.
pub(super) fn register(registry: &mut Registry) {
    let place = define_class("CLLocation", "NSObject", 8);
    methods(
        place,
        &[
            ("initWithLatitude:longitude:", place_init as usize),
            (
                "initWithCoordinate:altitude:horizontalAccuracy:verticalAccuracy:timestamp:",
                place_init_full as usize,
            ),
            ("coordinate", place_coordinate as usize),
            ("altitude", place_altitude as usize),
            ("horizontalAccuracy", place_horizontal_accuracy as usize),
            ("verticalAccuracy", place_vertical_accuracy as usize),
            ("course", place_unknown as usize),
            ("speed", place_unknown as usize),
            ("timestamp", place_timestamp as usize),
            ("distanceFromLocation:", place_distance as usize),
            ("getDistanceFrom:", place_distance as usize),
            ("description", place_description as usize),
            ("encodeWithCoder:", place_encode as usize),
            ("initWithCoder:", place_decode as usize),
        ],
    );

    let region = define_class("CLRegion", "NSObject", 8);
    methods(
        region,
        &[
            (
                "initCircularRegionWithCenter:radius:identifier:",
                region_init_circular as usize,
            ),
            ("center", region_center as usize),
            ("radius", region_radius as usize),
            ("identifier", region_identifier as usize),
            ("notifyOnEntry", region_notify_entry as usize),
            ("setNotifyOnEntry:", region_set_notify_entry as usize),
            ("notifyOnExit", region_notify_exit as usize),
            ("setNotifyOnExit:", region_set_notify_exit as usize),
            ("containsCoordinate:", region_contains_coordinate as usize),
            ("copyWithZone:", region_copy as usize),
            ("isEqual:", region_is_equal as usize),
            ("hash", region_hash as usize),
            ("description", region_description as usize),
        ],
    );

    let circle = define_class("CLCircularRegion", "CLRegion", 8);
    methods(
        circle,
        &[("initWithCenter:radius:identifier:", region_init_circular as usize)],
    );

    let location = define_class("CLLocationManager", "NSObject", 8);
    class_methods(
        location,
        &[
            ("locationServicesEnabled", stubs::class_return_false as usize),
            ("authorizationStatus", class_authorization as usize),
            ("headingAvailable", stubs::class_return_false as usize),
            (
                "significantLocationChangeMonitoringAvailable",
                stubs::class_return_false as usize,
            ),
            ("regionMonitoringAvailable", stubs::class_return_false as usize),
            ("regionMonitoringEnabled", stubs::class_return_false as usize),
            ("deferredLocationUpdatesAvailable", stubs::class_return_false as usize),
            ("isRangingAvailable", stubs::class_return_false as usize),
            ("isMonitoringAvailableForClass:", class_monitoring_available as usize),
        ],
    );
    methods(
        location,
        &[
            ("init", location_init as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", location_set_delegate as usize),
            ("desiredAccuracy", location_accuracy as usize),
            ("setDesiredAccuracy:", location_set_accuracy as usize),
            ("distanceFilter", location_distance as usize),
            ("setDistanceFilter:", location_set_distance as usize),
            ("headingFilter", location_heading_filter as usize),
            ("setHeadingFilter:", location_set_heading_filter as usize),
            ("purpose", location_purpose as usize),
            ("setPurpose:", location_set_purpose as usize),
            ("location", stubs::return_nil as usize),
            ("heading", stubs::return_nil as usize),
            ("locationServicesEnabled", stubs::return_false as usize),
            ("headingAvailable", stubs::return_false as usize),
            ("startUpdatingLocation", location_start as usize),
            ("startMonitoringSignificantLocationChanges", location_start as usize),
            ("requestLocation", location_start as usize),
            ("stopUpdatingLocation", stubs::return_nothing as usize),
            (
                "stopMonitoringSignificantLocationChanges",
                stubs::return_nothing as usize,
            ),
            // The heading isn't available: starting it does nothing, as on iOS.
            ("startUpdatingHeading", stubs::return_nothing as usize),
            ("stopUpdatingHeading", stubs::return_nothing as usize),
            ("dismissHeadingCalibrationDisplay", stubs::return_nothing as usize),
            // The status is already decided (denied), so asking does nothing.
            ("requestWhenInUseAuthorization", stubs::return_nothing as usize),
            ("requestAlwaysAuthorization", stubs::return_nothing as usize),
            ("pausesLocationUpdatesAutomatically", location_pauses as usize),
            ("setPausesLocationUpdatesAutomatically:", location_set_pauses as usize),
            ("setAllowsBackgroundLocationUpdates:", stubs::ignore_bool as usize),
            ("activityType", location_activity_type as usize),
            ("setActivityType:", location_set_activity_type as usize),
            ("headingOrientation", location_heading_orientation as usize),
            ("setHeadingOrientation:", location_set_heading_orientation as usize),
            ("maximumRegionMonitoringDistance", location_max_region_distance as usize),
            ("startMonitoringForRegion:", stubs::ignore_object as usize),
            (
                "startMonitoringForRegion:desiredAccuracy:",
                location_start_monitoring_region_accuracy as usize,
            ),
            ("stopMonitoringForRegion:", stubs::ignore_object as usize),
            ("monitoredRegions", stubs::return_nil as usize),
            (
                "allowDeferredLocationUpdatesUntilTraveled:timeout:",
                ignore_two_doubles as usize,
            ),
            ("disallowDeferredLocationUpdates", stubs::return_nothing as usize),
        ],
    );
    // CLLocationAccuracy values (meters; negative ones are special).
    for (name, value) in [
        ("kCLLocationAccuracyBestForNavigation", -2.0f64),
        ("kCLLocationAccuracyBest", -1.0),
        ("kCLLocationAccuracyNearestTenMeters", 10.0),
        ("kCLLocationAccuracyHundredMeters", 100.0),
        ("kCLLocationAccuracyKilometer", 1000.0),
        ("kCLLocationAccuracyThreeKilometers", 3000.0),
        ("kCLDistanceFilterNone", -1.0),
        ("kCLHeadingFilterNone", -1.0),
    ] {
        registry.data(name, leak(value));
    }
    registry.data("kCLErrorDomain", leak(string::make("kCLErrorDomain")));
}

define_property!(location_accuracy, location_set_accuracy, "desiredAccuracy", f64, -1.0);
define_property!(location_distance, location_set_distance, "distanceFilter", f64, -1.0);
define_property!(location_pauses, location_set_pauses, "pausesAutomatically", bool, true);
define_property!(
    location_activity_type,
    location_set_activity_type,
    "activityType",
    isize,
    1
);
define_property!(
    location_heading_orientation,
    location_set_heading_orientation,
    "headingOrientation",
    i32,
    0
);

extern "C" fn location_max_region_distance(_: Id, _: Sel) -> f64 {
    UNKNOWN_LOCATION_METRIC
}

extern "C" fn location_start_monitoring_region_accuracy(_: Id, _: Sel, _region: Id, _accuracy: f64) {}
define_property!(
    location_heading_filter,
    location_set_heading_filter,
    "headingFilter",
    f64,
    1.0
);
define_property!(location_purpose, location_set_purpose, "purpose", assign, 0);

fn denied_error() -> Id {
    extras::error_autoreleased(
        "kCLErrorDomain",
        LOCATION_DENIED,
        "The operation couldn’t be completed. (kCLErrorDomain error 1.)",
    )
}

extern "C" fn class_authorization(_: Class, _: Sel) -> isize {
    AUTHORIZATION_DENIED
}

extern "C" fn class_monitoring_available(_: Class, _: Sel, _region_class: Class) -> bool {
    false
}

/// Remembers the creating thread's run loop so delegate callbacks dispatch there.
extern "C" fn location_init(this: Id, _: Sel) -> Id {
    let run_loop: &'static Loop = run_loop::this_threads_loop();
    property_set(this, "runLoop", run_loop as *const _ as u64);
    this
}

fn later_for_manager(manager: Id, work: impl FnOnce() + Send + 'static) {
    let Some(run_loop) = property_get(manager, "runLoop") else {
        later(work);
        return;
    };
    let run_loop: &'static Loop = unsafe { &*(run_loop as *const Loop) };
    if run_loop.runs() {
        run_loop::post_to(run_loop, Work::Native(Box::new(work)));
        return;
    }
    // The thread that made the manager hasn't run its loop (yet). Post it
    // there, and if it still hasn't been taken a moment later, answer on
    // the main run loop rather than lose it.
    type Pending = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;
    let pending: Pending = Arc::new(Mutex::new(Some(Box::new(work))));
    let on_thread = pending.clone();
    run_loop::post_to(
        run_loop,
        Work::Native(Box::new(move || {
            let work = on_thread.lock().unwrap().take();
            if let Some(work) = work {
                work();
            }
        })),
    );
    std::thread::spawn(move || {
        std::thread::sleep(UNRUN_LOOP_WAIT);
        later(move || {
            let work = pending.lock().unwrap().take();
            if let Some(work) = work {
                crate::log!("location: the thread that made the location manager never ran its run loop; answering on the main run loop");
                work();
            }
        });
    });
}

/// Notifies a newly assigned delegate that authorization status is denied.
extern "C" fn location_set_delegate(this: Id, _: Sel, delegate_object: Id) {
    property_set(this, "delegate", delegate_object as u64);
    if delegate_object == 0 {
        return;
    }
    later_for_manager(this, move || {
        if get_id(this, "delegate") != delegate_object {
            return;
        }
        // Newer iPhones send the new message to those who know it, and the old one to the others.
        let new_message = "locationManagerDidChangeAuthorization:";
        if runtime::responds(delegate_object, new_message) {
            tell(delegate_object, new_message, &[this]);
        } else {
            tell(
                delegate_object,
                "locationManager:didChangeAuthorizationStatus:",
                &[this, AUTHORIZATION_DENIED as usize],
            );
        }
    });
}

/// Fails location updates asynchronously with `kCLErrorDenied`.
extern "C" fn location_start(this: Id, _: Sel) {
    crate::log!("location asked for: location services are off here, telling the game it was denied");
    later_for_manager(this, move || {
        tell(
            get_id(this, "delegate"),
            "locationManager:didFailWithError:",
            &[this, denied_error()],
        );
    });
}

extern "C" fn ignore_two_doubles(_this: Id, _: Sel, _first: f64, _second: f64) {}

// ----- CLLocation: a place, made by the game -----

fn location_value(this: Id, key: &'static str, default: f64) -> f64 {
    property_get(this, key).map(f64::from_bits).unwrap_or(default)
}

extern "C" fn place_init_full(
    this: Id,
    _: Sel,
    at: Coordinate,
    altitude: f64,
    horizontal: f64,
    vertical: f64,
    timestamp: Id,
) -> Id {
    for (key, value) in [
        ("latitude", at.latitude),
        ("longitude", at.longitude),
        ("altitude", altitude),
        ("horizontalAccuracy", horizontal),
        ("verticalAccuracy", vertical),
    ] {
        property_set(this, key, value.to_bits());
    }
    let timestamp = if timestamp == 0 {
        extras::date(extras::now_since_2001())
    } else {
        timestamp
    };
    property_set_held(this, "timestamp", timestamp);
    this
}

/// Initializes a `CLLocation` at `(latitude, longitude)` with unknown vertical accuracy and now.
extern "C" fn place_init(this: Id, selector: Sel, latitude: f64, longitude: f64) -> Id {
    place_init_full(
        this,
        selector,
        Coordinate { latitude, longitude },
        0.0,
        0.0,
        UNKNOWN_LOCATION_METRIC,
        0,
    )
}

extern "C" fn place_coordinate(this: Id, _: Sel) -> Coordinate {
    Coordinate {
        latitude: location_value(this, "latitude", 0.0),
        longitude: location_value(this, "longitude", 0.0),
    }
}

extern "C" fn place_altitude(this: Id, _: Sel) -> f64 {
    location_value(this, "altitude", 0.0)
}

extern "C" fn place_horizontal_accuracy(this: Id, _: Sel) -> f64 {
    location_value(this, "horizontalAccuracy", UNKNOWN_LOCATION_METRIC)
}

extern "C" fn place_vertical_accuracy(this: Id, _: Sel) -> f64 {
    location_value(this, "verticalAccuracy", UNKNOWN_LOCATION_METRIC)
}

/// Course and speed: -1 ("not known"), matching a manually constructed `CLLocation`.
extern "C" fn place_unknown(_this: Id, _: Sel) -> f64 {
    UNKNOWN_LOCATION_METRIC
}

extern "C" fn place_timestamp(this: Id, _: Sel) -> Id {
    get_id(this, "timestamp")
}

/// The distance to a place so many degrees north and east, near enough to take the ground as flat.
fn meters_apart_nearby(latitude: f64, north: f64, east: f64) -> f64 {
    let (sine, cosine) = latitude.to_radians().sin_cos();
    let squareness = FLATNESS * (2.0 - FLATNESS);
    let share = 1.0 - squareness * sine * sine;
    let north_radius = EQUATOR_RADIUS_METERS * (1.0 - squareness) / share.powf(1.5);
    let east_radius = EQUATOR_RADIUS_METERS / share.sqrt();
    (north_radius * north.to_radians()).hypot(east_radius * cosine * east.to_radians())
}

/// The distance over the ground between two places, on the flattened ball Apple uses (WGS 84),
/// found step by step (Vincenty's way). Places nearly opposite each other end a little less exact.
fn meters_apart(first: Coordinate, second: Coordinate) -> f64 {
    let reduced = |latitude: f64| ((1.0 - FLATNESS) * latitude.to_radians().tan()).atan();
    let ((sine_one, cosine_one), (sine_two, cosine_two)) =
        (reduced(first.latitude).sin_cos(), reduced(second.latitude).sin_cos());
    let around = (second.longitude - first.longitude + 180.0).rem_euclid(360.0) - 180.0;
    let north = second.latitude - first.latitude;
    if around.abs().max(north.abs()) < MOST_FLAT_DEGREES {
        return meters_apart_nearby((first.latitude + second.latitude) / 2.0, north, around);
    }
    let around = around.to_radians();
    let mut turned = around;
    let mut meters = 0.0;
    for _ in 0..MOST_DISTANCE_STEPS {
        let (sine_turn, cosine_turn) = turned.sin_cos();
        let across = cosine_two * sine_turn;
        let along = cosine_one * sine_two - sine_one * cosine_two * cosine_turn;
        let sine_arc = across.hypot(along);
        if sine_arc == 0.0 {
            return 0.0;
        }
        let cosine_arc = sine_one * sine_two + cosine_one * cosine_two * cosine_turn;
        let arc = sine_arc.atan2(cosine_arc);
        let sine_course = cosine_one * across / sine_arc;
        let course = 1.0 - sine_course * sine_course;
        let middle = if course > 1e-12 {
            cosine_arc - 2.0 * sine_one * sine_two / course
        } else {
            0.0
        };
        let spread = 2.0 * middle * middle - 1.0;
        let square = course * EQUATOR_RADIUS_METERS.powi(2) / (EQUATOR_RADIUS_METERS * (1.0 - FLATNESS)).powi(2);
        let square = square - course;
        let stretch = 1.0 + square / 16384.0 * (4096.0 + square * (-768.0 + square * (320.0 - 175.0 * square)));
        let bend = square / 1024.0 * (256.0 + square * (-128.0 + square * (74.0 - 47.0 * square)));
        let last = bend / 6.0 * middle * (4.0 * sine_arc * sine_arc - 3.0) * (4.0 * middle * middle - 3.0);
        let less = bend * sine_arc * (middle + bend / 4.0 * (cosine_arc * spread - last));
        meters = EQUATOR_RADIUS_METERS * (1.0 - FLATNESS) * stretch * (arc - less);
        let part = FLATNESS / 16.0 * course * (4.0 + FLATNESS * (4.0 - 3.0 * course));
        let more = arc + part * sine_arc * (middle + part * cosine_arc * spread);
        let next = around + (1.0 - part) * FLATNESS * sine_course * more;
        if (next - turned).abs() < 1e-12 {
            break;
        }
        turned = next;
    }
    meters
}

extern "C" fn place_distance(this: Id, _: Sel, other: Id) -> f64 {
    meters_apart(place_coordinate(this, 0), place_coordinate(other, 0))
}

extern "C" fn place_description(this: Id, _: Sel) -> Id {
    let at = place_coordinate(this, 0);
    let mut words = format!(
        "<{:+.8},{:+.8}> +/- {:.2}m (speed -1.00 mps / course -1.00)",
        at.latitude,
        at.longitude,
        place_horizontal_accuracy(this, 0)
    );
    let timestamp = place_timestamp(this, 0);
    if timestamp != 0 {
        words = format!("{words} @ {}", moment_text(timestamp));
    }
    string::make(&words)
}

/// The day in short and the time with the zone's whole name, as the phone writes them.
fn moment_text(date: Id) -> String {
    let formatter = runtime::send(runtime::class_named("NSDateFormatter"), "new", &[]);
    let pattern = string::make(MOMENT_PATTERN);
    runtime::send(formatter, "setDateFormat:", &[pattern]);
    let words = string::get(runtime::send(formatter, "stringFromDate:", &[date]));
    counted::release(pattern);
    counted::release(formatter);
    words
}

/// A place is archived as its five numbers in a row, and when it was.
extern "C" fn place_encode(this: Id, _: Sel, coder: Id) {
    let numbers: Vec<u8> = PLACE_NUMBERS
        .iter()
        .flat_map(|&(key, usual)| location_value(this, key, usual).to_le_bytes())
        .collect();
    let packed = data::make(&numbers);
    runtime::send(coder, "encodeObject:forKey:", &[packed, string::hand_out(PLACE_KEY)]);
    counted::release(packed);
    let timestamp = place_timestamp(this, 0);
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[timestamp, string::hand_out(TIMESTAMP_KEY)],
    );
}

extern "C" fn place_decode(this: Id, _: Sel, coder: Id) -> Id {
    let packed = runtime::send(coder, "decodeObjectForKey:", &[string::hand_out(PLACE_KEY)]);
    let numbers = data::bytes(packed);
    for (&(key, _), bytes) in PLACE_NUMBERS.iter().zip(numbers.chunks_exact(8)) {
        let value = f64::from_le_bytes(bytes.try_into().unwrap_or_default());
        property_set(this, key, value.to_bits());
    }
    let timestamp = decode_part(coder, string::hand_out(TIMESTAMP_KEY));
    if timestamp != 0 {
        property_set_held(this, "timestamp", timestamp);
    }
    this
}

// ----- CLRegion: a geographic region with identifier, center, and radius -----

define_property!(
    region_notify_entry,
    region_set_notify_entry,
    "notifyOnEntry",
    bool,
    true
);
define_property!(region_notify_exit, region_set_notify_exit, "notifyOnExit", bool, true);

extern "C" fn region_init_circular(this: Id, _: Sel, center: Coordinate, radius: f64, identifier: Id) -> Id {
    property_set(this, "latitude", center.latitude.to_bits());
    property_set(this, "longitude", center.longitude.to_bits());
    property_set(this, "radius", radius.to_bits());
    let copied = if identifier == 0 {
        string::make("")
    } else {
        string::make(&string::get(identifier))
    };
    property_set_object(this, "identifier", copied);
    counted::release(copied);
    property_set(this, "notifyOnEntry", 1);
    property_set(this, "notifyOnExit", 1);
    this
}

extern "C" fn region_center(this: Id, _: Sel) -> Coordinate {
    Coordinate {
        latitude: location_value(this, "latitude", 0.0),
        longitude: location_value(this, "longitude", 0.0),
    }
}

extern "C" fn region_radius(this: Id, _: Sel) -> f64 {
    location_value(this, "radius", 0.0)
}

extern "C" fn region_identifier(this: Id, _: Sel) -> Id {
    get_id(this, "identifier")
}

extern "C" fn region_contains_coordinate(this: Id, _: Sel, coordinate: Coordinate) -> bool {
    let radius = region_radius(this, 0);
    radius >= 0.0 && meters_apart(region_center(this, 0), coordinate) <= radius
}

extern "C" fn region_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copy = runtime::alloc_instance(runtime::class_named("CLRegion"));
    region_init_circular(
        copy,
        0,
        region_center(this, 0),
        region_radius(this, 0),
        region_identifier(this, 0),
    );
    property_set(copy, "notifyOnEntry", u64::from(region_notify_entry(this, 0)));
    property_set(copy, "notifyOnExit", u64::from(region_notify_exit(this, 0)));
    copy
}

extern "C" fn region_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let region_class = runtime::class_named("CLRegion");
    if other == 0 || runtime::send(other, "isKindOfClass:", &[region_class]) & 0xFF == 0 {
        return false;
    }
    let first = region_identifier(this, 0);
    let second = region_identifier(other, 0);
    if first == 0 && second == 0 {
        return true;
    }
    first != 0 && second != 0 && string::get(first) == string::get(second)
}

extern "C" fn region_hash(this: Id, _: Sel) -> usize {
    let identifier = region_identifier(this, 0);
    if identifier == 0 {
        0
    } else {
        runtime::send(identifier, "hash", &[])
    }
}

extern "C" fn region_description(this: Id, _: Sel) -> Id {
    let center = region_center(this, 0);
    let identifier = region_identifier(this, 0);
    let name = if identifier == 0 {
        String::new()
    } else {
        string::get(identifier)
    };
    string::make(&format!(
        "CLRegion (identifier:'{name}', center:<{:+.8},{:+.8}>, radius:{:.2}m)",
        center.latitude,
        center.longitude,
        region_radius(this, 0)
    ))
}
