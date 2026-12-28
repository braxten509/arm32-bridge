//! Core Location over the phone's own location service, and map kit's dot for where the player is.
//!
//! Used by `apple::register`. Uses `services::phone_services`, whose "location" service is the phone app's
//! `IosLocation.kt`, and `apple::shared`, `core_data` and `screens::controls`. Where there is no phone, as on
//! the PC, location answers as an iPhone does where the player refused it.
//!
//! Main parts, in order: the parts, the service's name, errors, `register`, `register_map`, and what the parts
//! share.

mod authorization;
mod button;
mod geocoder;
mod geometry;
mod live;
mod manager;
mod map;
mod places;
mod regions;
mod tracking;
mod watched_regions;

pub use authorization::info_text;

use crate::apple::core_data::string;
use crate::apple::services::{extras, phone_services};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

/// The phone app's service (`IosLocation.kt`).
const SERVICE: &str = "location";
const ERROR_DOMAIN: &str = "kCLErrorDomain";
// `CLError` codes.
const LOCATION_UNKNOWN: isize = 0;
const DENIED_ERROR: isize = 1;
const NETWORK_ERROR: isize = 2;
const PROMPT_DECLINED_ERROR: isize = 18;
const REGION_MONITORING_FAILURE: isize = 5;
const FOUND_NO_RESULT: isize = 8;
const GEOCODE_CANCELED: isize = 10;
const RANGING_UNAVAILABLE: isize = 16;

/// `CLLocationCoordinate2D`.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Coordinate {
    pub latitude: f64,
    pub longitude: f64,
}

/// Registers the classes, functions and constants.
pub fn register(registry: &mut Registry) {
    places::register();
    regions::register();
    manager::register();
    geocoder::register();
    live::register();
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
    registry.data(ERROR_DOMAIN, leak(string::make(ERROR_DOMAIN)));
    if has_phone() {
        phone_services::listen(SERVICE, tracking::heard);
    }
}

/// Makes the location button and puts the player's place on map views; called once UIKit's and map kit's
/// classes are there.
pub fn register_map() {
    button::register();
    map::register_dot();
    if has_phone() {
        map::register();
    }
}

/// Whether the phone app can find where the player is.
fn has_phone() -> bool {
    phone_services::offers(SERVICE)
}

/// A new `NSError` of Core Location's, with the words Apple gives it, to go with the pool.
fn error(code: isize) -> Id {
    let words = format!("The operation couldn’t be completed. ({ERROR_DOMAIN} error {code}.)");
    extras::error_autoreleased(ERROR_DOMAIN, code, &words)
}

/// A place at these coordinates as of now, for map kit's placemarks; the caller owns it.
pub fn location_at(latitude: f64, longitude: f64) -> Id {
    places::location(&places::Fix {
        at: Coordinate { latitude, longitude },
        time: extras::now_since_2001(),
        ..places::Fix::default()
    })
}
