//! `CLLocationManager`: what the game sets and asks of Core Location.
//!
//! Used by `super::register` and `super::authorization`. Uses `super::tracking`, which remembers what each
//! manager waits for and tells its delegate, `super::authorization`, `super::regions` and `phone_services`.
//!
//! Main parts, in order: `register`, settings, the class's questions, the delegate and the permission, places,
//! headings, and regions.

use super::authorization::{self, DENIED, NOT_DETERMINED};
use super::{
    has_phone, tracking, watched_regions, DENIED_ERROR, PROMPT_DECLINED_ERROR, RANGING_UNAVAILABLE,
    REGION_MONITORING_FAILURE, SERVICE,
};
use crate::apple::core_data::{collections, run_loop};
use crate::apple::screens::controls::tell;
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, permission};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks, stubs, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;

/// How far a region may reach, as an iPhone says.
const MOST_REGION_METERS: f64 = 2_128_000.0;
/// What an iPhone that can't watch regions says.
const NO_REGIONS: f64 = -1.0;
/// The first SDK whose programs have to ask before they start.
const ASKS_FIRST_SDK: u32 = 8;

/// Makes the manager's class.
pub(super) fn register() {
    let class = define_class("CLLocationManager", "NSObject", 8);
    class_methods(
        class,
        &[
            ("locationServicesEnabled", class_services_on as usize),
            ("authorizationStatus", class_status as usize),
            ("headingAvailable", class_heading_available as usize),
            ("significantLocationChangeMonitoringAvailable", class_has_phone as usize),
            ("regionMonitoringAvailable", class_has_phone as usize),
            ("regionMonitoringEnabled", class_has_phone as usize),
            ("deferredLocationUpdatesAvailable", stubs::class_return_false as usize),
            ("isRangingAvailable", stubs::class_return_false as usize),
            ("isMonitoringAvailableForClass:", class_can_monitor as usize),
        ],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("desiredAccuracy", accuracy as usize),
            ("setDesiredAccuracy:", set_accuracy as usize),
            ("distanceFilter", distance_filter as usize),
            ("setDistanceFilter:", set_distance_filter as usize),
            ("headingFilter", heading_filter as usize),
            ("setHeadingFilter:", set_heading_filter as usize),
            ("headingOrientation", orientation as usize),
            ("setHeadingOrientation:", set_orientation as usize),
            ("activityType", activity as usize),
            ("setActivityType:", set_activity as usize),
            ("purpose", purpose as usize),
            ("setPurpose:", set_purpose as usize),
            ("pausesLocationUpdatesAutomatically", pauses as usize),
            ("setPausesLocationUpdatesAutomatically:", set_pauses as usize),
            ("allowsBackgroundLocationUpdates", background as usize),
            ("setAllowsBackgroundLocationUpdates:", set_background as usize),
            ("showsBackgroundLocationIndicator", indicator as usize),
            ("setShowsBackgroundLocationIndicator:", set_indicator as usize),
            ("isAuthorizedForWidgetUpdates", stubs::return_false as usize),
            ("headingBody", stubs::return_nil as usize),
            ("setHeadingBody:", stubs::ignore_object as usize),
            ("authorizationStatus", status as usize),
            ("accuracyAuthorization", accuracy_authorization as usize),
            ("locationServicesEnabled", services_on as usize),
            ("headingAvailable", heading_available as usize),
            ("location", location as usize),
            ("heading", heading as usize),
            ("requestWhenInUseAuthorization", ask_when_in_use as usize),
            ("requestAlwaysAuthorization", ask_always as usize),
            (
                "requestTemporaryFullAccuracyAuthorizationWithPurposeKey:",
                ask_precise as usize,
            ),
            (
                "requestTemporaryFullAccuracyAuthorizationWithPurposeKey:completion:",
                ask_precise_told as usize,
            ),
            ("startUpdatingLocation", start as usize),
            ("stopUpdatingLocation", stop as usize),
            ("requestLocation", request as usize),
            ("startMonitoringSignificantLocationChanges", start_significant as usize),
            ("stopMonitoringSignificantLocationChanges", stop_significant as usize),
            ("startUpdatingHeading", start_heading as usize),
            ("stopUpdatingHeading", stop_heading as usize),
            ("dismissHeadingCalibrationDisplay", stubs::return_nothing as usize),
            ("startMonitoringVisits", start_visits as usize),
            ("stopMonitoringVisits", stop_visits as usize),
            ("maximumRegionMonitoringDistance", most_region_meters as usize),
            ("monitoredRegions", monitored as usize),
            ("startMonitoringForRegion:", start_region as usize),
            (
                "startMonitoringForRegion:desiredAccuracy:",
                start_region_accurate as usize,
            ),
            ("stopMonitoringForRegion:", stop_region as usize),
            ("requestStateForRegion:", region_state as usize),
            ("rangedRegions", empty_set as usize),
            ("rangedBeaconConstraints", empty_set as usize),
            ("startRangingBeaconsInRegion:", range_region as usize),
            ("stopRangingBeaconsInRegion:", stubs::ignore_object as usize),
            ("startRangingBeaconsSatisfyingConstraint:", range_constraint as usize),
            ("stopRangingBeaconsSatisfyingConstraint:", stubs::ignore_object as usize),
            ("startMonitoringLocationPushesWithCompletion:", location_pushes as usize),
            ("stopMonitoringLocationPushes", stubs::return_nothing as usize),
            (
                "allowDeferredLocationUpdatesUntilTraveled:timeout:",
                ignore_two_numbers as usize,
            ),
            ("disallowDeferredLocationUpdates", stubs::return_nothing as usize),
        ],
    );
    // A manager that ends stops asking for places.
    sweeper::sweep_releasing_class(class, tracking::forget);
}

// ----- Settings -----

define_property!(distance_filter, set_distance_filter, "distanceFilter", f64, -1.0);
define_property!(heading_filter, set_heading_filter, "headingFilter", f64, 1.0);
define_property!(orientation, set_orientation, "headingOrientation", i32, 1);
define_property!(activity, set_activity, "activityType", isize, 1);
define_property!(purpose, set_purpose, "purpose", assign, 0);
define_property!(pauses, set_pauses, "pausesAutomatically", bool, false);
define_property!(background, set_background, "allowsBackground", bool, false);
define_property!(indicator, set_indicator, "showsIndicator", bool, false);

extern "C" fn accuracy(this: Id, _: Sel) -> f64 {
    property_get(this, "desiredAccuracy").map_or(-1.0, f64::from_bits)
}

extern "C" fn set_accuracy(this: Id, _: Sel, meters: f64) {
    property_set(this, "desiredAccuracy", meters.to_bits());
    tracking::watch();
}

// ----- The class's questions -----

fn compass() -> bool {
    has_phone() && phone_services::ask_now(SERVICE, "compass", &[]).as_deref() == Some("1")
}

extern "C" fn class_services_on(_: Class, _: Sel) -> bool {
    authorization::services_on()
}

extern "C" fn services_on(_: Id, _: Sel) -> bool {
    authorization::services_on()
}

extern "C" fn class_status(_: Class, _: Sel) -> isize {
    authorization::status()
}

extern "C" fn status(_: Id, _: Sel) -> isize {
    authorization::status()
}

extern "C" fn accuracy_authorization(_: Id, _: Sel) -> isize {
    authorization::accuracy()
}

extern "C" fn class_heading_available(_: Class, _: Sel) -> bool {
    compass()
}

extern "C" fn heading_available(_: Id, _: Sel) -> bool {
    compass()
}

extern "C" fn class_has_phone(_: Class, _: Sel) -> bool {
    has_phone()
}

/// Circles can be watched; beacons can't.
extern "C" fn class_can_monitor(_: Class, _: Sel, region_class: Class) -> bool {
    let circle = runtime::class_named("CLCircularRegion");
    has_phone() && (region_class == circle || region_class == runtime::class_named("CLRegion"))
}

// ----- The delegate and the permission -----

/// Remembers the creating thread's run loop so that the delegate is told there.
extern "C" fn init(this: Id, _: Sel) -> Id {
    let run_loop: &'static run_loop::Loop = run_loop::this_threads_loop();
    property_set(this, "runLoop", run_loop as *const _ as u64);
    tracking::add(this);
    this
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

/// A new delegate hears the status at once.
extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
    if delegate == 0 {
        return;
    }
    let heard = (authorization::status(), authorization::accuracy());
    tracking::change(this, |state| state.told_status = Some(heard));
    tracking::tell_status(this);
}

extern "C" fn ask_when_in_use(_: Id, _: Sel) {
    authorization::ask(false);
}

extern "C" fn ask_always(_: Id, _: Sel) {
    authorization::ask(true);
}

type Ended = Box<dyn FnOnce(isize) + Send>;

/// The words the game gives for wanting the exact place this time, or nothing.
fn precise_reason(key: Id) -> String {
    if key == 0 {
        return String::new();
    }
    let program = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let purposes = runtime::send(
        program,
        "objectForInfoDictionaryKey:",
        &[crate::apple::core_data::string::hand_out(
            "NSLocationTemporaryUsageDescriptionDictionary",
        )],
    );
    match collections::dictionary_get(purposes, key) {
        0 => String::new(),
        text => crate::apple::core_data::string::get(text),
    }
}

/// Asks to use the exact place for now when only the rough one was given. `then` hears 0 or the `CLError`.
///
/// What is given so lasts until the game leaves the screen.
fn precise_wanted(manager: Id, key: Id, then: Ended) {
    let reason = precise_reason(key);
    if !has_phone() || !authorization::allowed() || reason.is_empty() {
        return then(DENIED_ERROR);
    }
    if authorization::accuracy() == authorization::FULL_ACCURACY {
        return then(0);
    }
    let question = permission::Question {
        title: format!("Let “{}” use your exact location once?", permission::game_name()),
        message: reason,
    };
    permission::ask_for_now("location_precise", question, move |allowed| {
        if !allowed {
            return then(PROMPT_DECLINED_ERROR);
        }
        // The app notes it before the game is told, so that the accuracy it then reads is the new one.
        let sent = phone_services::ask_and_wait_for_news(SERVICE, "temporary", &[], None, move |_| {
            authorization::changed();
            tracking::post(manager, move |_| then(0));
        });
        if !sent {
            crate::log!("location: the app can't give the exact place");
        }
    });
}

extern "C" fn ask_precise(this: Id, _: Sel, key: Id) {
    precise_wanted(this, key, Box::new(|_| {}));
}

extern "C" fn ask_precise_told(this: Id, _: Sel, key: Id, completion: usize) {
    let done = done_blocks::DoneBlock::new(completion, &[]);
    precise_wanted(
        this,
        key,
        Box::new(move |code| {
            tracking::post(this, move |_| {
                if let Some(done) = done {
                    let error = if code == 0 { 0 } else { super::error(code) };
                    done.give(&[error]);
                }
            });
        }),
    );
}

// ----- Places -----

extern "C" fn location(_: Id, _: Sel) -> Id {
    tracking::latest_location()
}

/// Programs made before iOS 8 are asked about when they first start, as their iPhones did.
fn ask_old_program() {
    if !built_with_sdk_at_least(ASKS_FIRST_SDK) {
        authorization::ask(false);
    }
}

extern "C" fn start(this: Id, _: Sel) {
    ask_old_program();
    tracking::change(this, |state| {
        state.updating = true;
        state.told_at = None;
    });
    if authorization::status() == DENIED {
        crate::log!("location asked for, but the game may not have it");
        return tracking::fail(this, DENIED_ERROR);
    }
    // A place known already is told at once.
    if let Some(fix) = tracking::latest().filter(|_| authorization::allowed()) {
        let location = tracking::latest_location();
        counted::keep(location);
        tracking::change(this, |state| state.told_at = Some(fix.at));
        tracking::post(this, move |delegate| {
            let message = "locationManager:didUpdateLocations:";
            let wanted = tracking::still_wanted(this, |state| state.updating);
            if wanted && delegate != 0 && runtime::responds(delegate, message) {
                let list = collections::array_from(&[location]);
                runtime::send(delegate, message, &[this, list]);
                counted::release(list);
            }
            counted::release(location);
        });
    }
}

extern "C" fn stop(this: Id, _: Sel) {
    tracking::drop_once(this);
    tracking::change(this, |state| state.updating = false);
}

extern "C" fn request(this: Id, _: Sel) {
    ask_old_program();
    let status = authorization::status();
    if status == DENIED {
        return tracking::fail(this, DENIED_ERROR);
    }
    // A new request takes the place of one still waiting.
    tracking::drop_once(this);
    let number = tracking::next_request();
    tracking::change(this, |state| state.once = number);
    if status != NOT_DETERMINED {
        ask_once(this, number);
    }
}

/// Asks the phone for the one place of `requestLocation` number `number`.
pub(super) fn ask_once(manager: Id, number: u64) {
    let accuracy = accuracy(manager, 0);
    let quality = if accuracy <= 100.0 {
        tracking::PRECISE
    } else {
        tracking::COARSE
    };
    let words = [quality.to_string(), number.to_string()];
    let words = [words[0].as_str(), words[1].as_str()];
    let sent = phone_services::ask_and_wait_for_news(SERVICE, "once", &words, None, move |news| {
        let fix = news.filter(|news| news.event == "fix").and_then(|news| {
            let numbers: Vec<f64> = news.words.iter().map(|word| word.parse().unwrap_or(0.0)).collect();
            tracking::fix_of(&numbers)
        });
        tracking::answer_once(manager, number, fix);
    });
    if !sent {
        tracking::answer_once(manager, number, None);
    }
}

extern "C" fn start_significant(this: Id, _: Sel) {
    ask_old_program();
    tracking::change(this, |state| {
        state.significant = true;
        state.told_at = None;
    });
    if authorization::status() == DENIED {
        tracking::fail(this, DENIED_ERROR);
    }
}

extern "C" fn stop_significant(this: Id, _: Sel) {
    tracking::change(this, |state| state.significant = false);
}

extern "C" fn start_visits(this: Id, _: Sel) {
    tracking::change(this, |state| state.visits = true);
}

extern "C" fn stop_visits(this: Id, _: Sel) {
    tracking::change(this, |state| state.visits = false);
}

// ----- Headings -----

/// Without a compass nothing happens, as on iOS.
extern "C" fn start_heading(this: Id, _: Sel) {
    if compass() {
        tracking::change(this, |state| {
            state.heading = true;
            state.told_heading = None;
        });
    }
}

extern "C" fn stop_heading(this: Id, _: Sel) {
    tracking::change(this, |state| state.heading = false);
    property_set_object(this, "heading", 0);
}

extern "C" fn heading(this: Id, _: Sel) -> Id {
    property_get(this, "heading").unwrap_or(0) as Id
}

// ----- Regions and beacons -----

extern "C" fn most_region_meters(_: Id, _: Sel) -> f64 {
    if has_phone() {
        MOST_REGION_METERS
    } else {
        NO_REGIONS
    }
}

fn set_of(list: &[Id]) -> Id {
    extras::set_autoreleased(list)
}

extern "C" fn monitored(_: Id, _: Sel) -> Id {
    set_of(&watched_regions::regions())
}

extern "C" fn empty_set(_: Id, _: Sel) -> Id {
    set_of(&[])
}

fn monitoring_failed(manager: Id, region: Id, code: isize) {
    counted::keep(region);
    tracking::post(manager, move |delegate| {
        let message = "locationManager:monitoringDidFailForRegion:withError:";
        tell(delegate, message, &[manager, region, super::error(code)]);
        counted::release(region);
    });
}

extern "C" fn start_region(this: Id, _: Sel, region: Id) {
    if region == 0 || !has_phone() {
        return;
    }
    ask_old_program();
    if authorization::status() == DENIED {
        return monitoring_failed(this, region, DENIED_ERROR);
    }
    if super::regions::circle_of(region).is_none() || !watched_regions::watch_region(region) {
        return monitoring_failed(this, region, REGION_MONITORING_FAILURE);
    }
    counted::keep(region);
    tracking::post(this, move |delegate| {
        tell(
            delegate,
            "locationManager:didStartMonitoringForRegion:",
            &[this, region],
        );
        counted::release(region);
    });
}

extern "C" fn start_region_accurate(this: Id, selector: Sel, region: Id, _accuracy: f64) {
    start_region(this, selector, region);
}

extern "C" fn stop_region(_: Id, _: Sel, region: Id) {
    if region != 0 {
        watched_regions::stop_region(region);
    }
}

extern "C" fn region_state(this: Id, _: Sel, region: Id) {
    if region != 0 && has_phone() {
        watched_regions::tell_state(this, region);
    }
}

extern "C" fn range_region(this: Id, _: Sel, region: Id) {
    counted::keep(region);
    tracking::post(this, move |delegate| {
        let message = "locationManager:rangingBeaconsDidFailForRegion:withError:";
        tell(delegate, message, &[this, region, super::error(RANGING_UNAVAILABLE)]);
        counted::release(region);
    });
}

extern "C" fn range_constraint(this: Id, _: Sel, constraint: Id) {
    counted::keep(constraint);
    tracking::post(this, move |delegate| {
        let message = "locationManager:didFailRangingBeaconsForConstraint:error:";
        tell(
            delegate,
            message,
            &[this, constraint, super::error(RANGING_UNAVAILABLE)],
        );
        counted::release(constraint);
    });
}

extern "C" fn location_pushes(_: Id, _: Sel, completion: usize) {
    if let Some(done) = done_blocks::DoneBlock::new(completion, &[]) {
        crate::apple::core_data::run_loop::later::later(move || {
            done.give(&[0, super::error(DENIED_ERROR)]);
        });
    }
}

extern "C" fn ignore_two_numbers(_: Id, _: Sel, _first: f64, _second: f64) {}
