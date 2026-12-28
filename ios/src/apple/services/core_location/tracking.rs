//! Who wants to know where the player is, and passing the phone's news on to them.
//!
//! Used by `super::manager`, which tells what each manager asks for, `super::live` and `super::map`, which
//! follow the fixes, and `super::authorization`. Uses `phone_services` (news of "location"), `super::places`,
//! `super::watched_regions`, `super::geometry` and `core_data::run_loop`.
//!
//! Main parts, in order: what is kept of managers and followers, asking the phone for as much as is wanted,
//! hearing its news, fixes (with visits), headings, and changes of the permission.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::authorization::{self, DENIED, NOT_DETERMINED};
use super::geometry::meters_apart;
use super::places::{self, Fix};
use super::{watched_regions, Coordinate, DENIED_ERROR, LOCATION_UNKNOWN, SERVICE};
use crate::apple::core_data::collections;
use crate::apple::core_data::run_loop::{self, later::later, Loop, Work};
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

/// Wait before answering on the main run loop when the manager's own thread never runs its loop.
const UNRUN_LOOP_WAIT: Duration = Duration::from_secs(1);
/// How much the phone is asked to work for a place: the numbers `IosLocation.kt` takes.
const OFF: u8 = 0;
pub(super) const COARSE: u8 = 1;
pub(super) const BALANCED: u8 = 2;
pub(super) const PRECISE: u8 = 3;
/// Significant changes come after moving this far, in metres.
const SIGNIFICANT_METERS: f64 = 500.0;
/// A visit is staying this near for this long (seconds), and it ends farther away than that.
const VISIT_METERS: f64 = 100.0;
const VISIT_SECONDS: f64 = 300.0;
const LEFT_METERS: f64 = 150.0;
/// Degrees the top of the screen is turned from the top of the phone, by `CLDeviceOrientation`.
const TURNED: [f64; 5] = [0.0, 0.0, 180.0, 90.0, 270.0];

/// What one location manager is waiting for.
#[derive(Clone, Default)]
pub(super) struct Manager {
    pub updating: bool,
    pub significant: bool,
    pub heading: bool,
    pub visits: bool,
    /// The number of the one fix `requestLocation` waits for, 0 for none.
    pub once: u64,
    /// The number of the answered one that is on its way to the delegate.
    pub answering: u64,
    /// Where it was last told the player is.
    pub told_at: Option<Coordinate>,
    pub told_heading: Option<f64>,
    /// The `CLAuthorizationStatus` and `CLAccuracyAuthorization` it last heard.
    pub told_status: Option<(isize, isize)>,
}

/// A region the game watches, and whether the player is inside, once known.
pub(super) struct Watched {
    pub region: Id,
    pub inside: Option<bool>,
}

/// Where the player has been staying.
struct Stay {
    at: Coordinate,
    since: f64,
    told: bool,
}

/// Someone else who hears every fix: a live updater, a monitor or a map view.
struct Follower {
    quality: u8,
    heard: fn(Id, &Fix),
}

pub(super) struct Tracked {
    managers: BTreeMap<Id, Manager>,
    followers: BTreeMap<Id, Follower>,
    pub regions: Vec<Watched>,
    latest: Option<Fix>,
    /// The `CLLocation` of `latest`, made when first asked for.
    latest_object: Id,
    stay: Option<Stay>,
    /// What the phone was last asked for.
    watching: u8,
    compass: bool,
    requests: u64,
}

static TRACKED: Mutex<Tracked> = Mutex::new(Tracked {
    managers: BTreeMap::new(),
    followers: BTreeMap::new(),
    regions: Vec::new(),
    latest: None,
    latest_object: 0,
    stay: None,
    watching: OFF,
    compass: false,
    requests: 0,
});

pub(super) fn tracked() -> MutexGuard<'static, Tracked> {
    TRACKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ----- Managers and followers -----

pub(super) fn add(manager: Id) {
    tracked().managers.insert(manager, Manager::default());
}

/// A manager that ends is told nothing more.
pub(super) fn forget(manager: Id) {
    drop_once(manager);
    tracked().managers.remove(&manager);
    watch();
}

/// Changes what a manager waits for, then asks the phone for what is wanted now.
pub(super) fn change(manager: Id, edit: impl FnOnce(&mut Manager)) {
    if let Some(state) = tracked().managers.get_mut(&manager) {
        edit(state);
    }
    watch();
}

/// A number for a new `requestLocation`, so that a cancelled one is not answered.
pub(super) fn next_request() -> u64 {
    let mut tracked = tracked();
    tracked.requests += 1;
    tracked.requests
}

/// Gives up a manager's `requestLocation`: the phone stops looking and nothing is told of it.
pub(super) fn drop_once(manager: Id) {
    let number = tracked().managers.get_mut(&manager).map_or(0, |state| {
        state.answering = 0;
        std::mem::take(&mut state.once)
    });
    cancel_once(number);
}

fn cancel_once(number: u64) {
    if number != 0 {
        phone_services::ask(SERVICE, "cancelonce", &[&number.to_string()]);
    }
}

/// Drops the place known, when the game may no longer have it that exactly.
pub(super) fn forget_fix() {
    let before = {
        let mut tracked = tracked();
        tracked.latest = None;
        std::mem::replace(&mut tracked.latest_object, 0)
    };
    counted::release(before);
}

/// Whether, right before the delegate is told, the game may still know the place and `wants` it.
pub(super) fn still_wanted(manager: Id, wants: impl FnOnce(&Manager) -> bool) -> bool {
    authorization::allowed() && tracked().managers.get(&manager).is_some_and(wants)
}

/// Has `heard` told of every fix, on any thread, until `unfollow`.
pub(super) fn follow(object: Id, quality: u8, heard: fn(Id, &Fix)) {
    tracked().followers.insert(object, Follower { quality, heard });
    watch();
    let latest = tracked().latest;
    if let Some(fix) = latest.filter(|_| authorization::allowed()) {
        heard(object, &fix);
    }
}

pub(super) fn unfollow(object: Id) {
    tracked().followers.remove(&object);
    watch();
}

/// The last place known, as the object every manager's `location` gives.
pub(super) fn latest_location() -> Id {
    if !authorization::allowed() {
        return 0;
    }
    let (fix, made) = {
        let tracked = tracked();
        (tracked.latest, tracked.latest_object)
    };
    let Some(fix) = fix else {
        return 0;
    };
    if made != 0 {
        return made;
    }
    let made = places::location(&fix);
    let mut tracked = tracked();
    if tracked.latest_object == 0 {
        tracked.latest_object = made;
        made
    } else {
        let first = tracked.latest_object;
        drop(tracked);
        counted::release(made);
        first
    }
}

pub(super) fn latest() -> Option<Fix> {
    tracked().latest
}

pub(super) fn all() -> Vec<Id> {
    tracked().managers.keys().copied().collect()
}

// ----- What the phone is asked -----

fn quality_of(state: &Manager, accuracy: f64) -> u8 {
    let mut quality = OFF;
    if state.significant || state.visits {
        quality = BALANCED;
    }
    if state.updating || state.once != 0 {
        quality = quality.max(match accuracy {
            accuracy if accuracy <= 10.0 => PRECISE,
            accuracy if accuracy <= 100.0 => BALANCED,
            _ => COARSE,
        });
    }
    quality
}

/// Has the phone look as hard as the most wanting one asks, or not at all.
pub(super) fn watch() {
    let managers: Vec<(Id, Manager)> = {
        let tracked = tracked();
        tracked
            .managers
            .iter()
            .map(|(&id, state)| (id, state.clone()))
            .collect()
    };
    let mut quality = OFF;
    let mut compass = false;
    for (manager, state) in &managers {
        let accuracy = property_get(*manager, "desiredAccuracy").map_or(-1.0, f64::from_bits);
        quality = quality.max(quality_of(state, accuracy));
        compass |= state.heading;
    }
    {
        let tracked = tracked();
        quality = tracked
            .followers
            .values()
            .map(|follower| follower.quality)
            .fold(quality, u8::max);
        if !tracked.regions.is_empty() {
            quality = quality.max(BALANCED);
        }
    }
    if !authorization::allowed() {
        quality = OFF;
    }
    let (place, heading) = {
        let mut tracked = tracked();
        let changed = (tracked.watching != quality, tracked.compass != compass);
        tracked.watching = quality;
        tracked.compass = compass;
        changed
    };
    if place {
        phone_services::ask(SERVICE, "watch", &[&quality.to_string()]);
    }
    if heading {
        phone_services::ask(SERVICE, "heading", &[if compass { "1" } else { "0" }]);
    }
}

// ----- Telling the game -----

pub(super) fn tell(delegate: Id, message: &str, arguments: &[usize]) {
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, arguments);
    }
}

/// Runs `work` with the manager's delegate on the run loop of the thread that made the manager.
///
/// If that thread never runs its loop, the main run loop takes it over a moment later.
pub(super) fn post(manager: Id, work: impl FnOnce(Id) + Send + 'static) {
    let answer = move || {
        if !tracked().managers.contains_key(&manager) {
            return;
        }
        let pool = counted::pool_mark();
        work(property_get(manager, "delegate").unwrap_or(0) as Id);
        counted::pool_drain(pool);
    };
    let Some(run_loop) = property_get(manager, "runLoop") else {
        return later(answer);
    };
    // SAFETY: a thread's run loop is never freed; the manager kept the address of its maker's.
    let run_loop: &'static Loop = unsafe { &*(run_loop as *const Loop) };
    if run_loop.runs() {
        return run_loop::post_to(run_loop, Work::Native(Box::new(answer)));
    }
    type Pending = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;
    let pending: Pending = Arc::new(Mutex::new(Some(Box::new(answer))));
    let on_thread = pending.clone();
    let take = |pending: &Pending| pending.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    run_loop::post_to(
        run_loop,
        Work::Native(Box::new(move || {
            if let Some(work) = take(&on_thread) {
                work();
            }
        })),
    );
    std::thread::spawn(move || {
        std::thread::sleep(UNRUN_LOOP_WAIT);
        later(move || {
            if let Some(work) = take(&pending) {
                crate::log!("location: the manager's thread never ran its run loop; the main one answers");
                work();
            }
        });
    });
}

/// Tells a manager the player's places; old programs hear them one at a time.
fn tell_places(manager: Id, delegate: Id, location: Id, before: Id) {
    let message = "locationManager:didUpdateLocations:";
    if delegate != 0 && runtime::responds(delegate, message) {
        let list = collections::array_from(&[location]);
        runtime::send(delegate, message, &[manager, list]);
        counted::release(list);
    } else {
        tell(
            delegate,
            "locationManager:didUpdateToLocation:fromLocation:",
            &[manager, location, before],
        );
    }
}

pub(super) fn fail(manager: Id, code: isize) {
    post(manager, move |delegate| {
        tell(
            delegate,
            "locationManager:didFailWithError:",
            &[manager, super::error(code)],
        );
    });
}

// ----- The phone's news -----

/// News of the "location" service.
pub(super) fn heard(news: &News) {
    let numbers: Vec<f64> = news.words.iter().map(|word| word.parse().unwrap_or(0.0)).collect();
    match news.event.as_str() {
        "fix" => {
            if let Some(fix) = fix_of(&numbers) {
                came(fix);
            }
        }
        "heading" => {
            if let &[magnetic, true_north, accuracy, x, y, z, time] = &numbers[..] {
                headed([magnetic, true_north, accuracy, x, y, z], time);
            }
        }
        "settings" => authorization::changed(),
        _ => {}
    }
}

/// The words of a fix: latitude, longitude, the two heights, the two accuracies, course and its accuracy,
/// speed and its accuracy, seconds since 2001, and whether it is made up.
pub(super) fn fix_of(numbers: &[f64]) -> Option<Fix> {
    let &[latitude, longitude, altitude, ellipsoidal, horizontal, vertical, course, course_accuracy, speed, speed_accuracy, time, simulated] =
        numbers
    else {
        return None;
    };
    Some(Fix {
        at: Coordinate { latitude, longitude },
        altitude,
        ellipsoidal,
        horizontal,
        vertical,
        course,
        course_accuracy,
        speed,
        speed_accuracy,
        time,
        simulated: simulated != 0.0,
    })
}

fn came(fix: Fix) {
    let before = {
        let mut tracked = tracked();
        tracked.latest = Some(fix);
        std::mem::replace(&mut tracked.latest_object, 0)
    };
    let allowed = authorization::allowed();
    if allowed {
        for manager in all() {
            offer(manager, &fix, before);
        }
        watched_regions::look_at_regions();
        look_for_visits(&fix);
        let followers: Vec<(Id, fn(Id, &Fix))> = tracked()
            .followers
            .iter()
            .map(|(&object, follower)| (object, follower.heard))
            .collect();
        for (object, heard) in followers {
            heard(object, &fix);
        }
    }
    counted::release(before);
}

/// Gives one manager the fix if it has moved as far as that one asks.
fn offer(manager: Id, fix: &Fix, before: Id) {
    let filter = property_get(manager, "distanceFilter").map_or(-1.0, f64::from_bits);
    let wanted = {
        let mut tracked = tracked();
        let Some(state) = tracked.managers.get_mut(&manager) else {
            return;
        };
        let moved = state.told_at.map_or(f64::MAX, |told| meters_apart(told, fix.at));
        let wanted = (state.updating && (filter <= 0.0 || moved >= filter))
            || (state.significant && moved >= SIGNIFICANT_METERS);
        if wanted {
            state.told_at = Some(fix.at);
        }
        wanted
    };
    if !wanted {
        return;
    }
    let location = latest_location();
    counted::keep(location);
    counted::keep(before);
    post(manager, move |delegate| {
        if still_wanted(manager, |state| state.updating || state.significant) {
            tell_places(manager, delegate, location, before);
        }
        counted::release(location);
        counted::release(before);
    });
}

/// The answer of `requestLocation` number `request`.
pub(super) fn answer_once(manager: Id, request: u64, fix: Option<Fix>) {
    {
        let mut tracked = tracked();
        let Some(state) = tracked.managers.get_mut(&manager) else {
            return;
        };
        if state.once != request {
            return;
        }
        state.once = 0;
        state.answering = request;
    }
    watch();
    let Some(fix) = fix else {
        return fail(manager, LOCATION_UNKNOWN);
    };
    let before = {
        let mut tracked = tracked();
        tracked.latest = Some(fix);
        std::mem::replace(&mut tracked.latest_object, 0)
    };
    counted::release(before);
    let location = latest_location();
    counted::keep(location);
    post(manager, move |delegate| {
        // Given up meanwhile, or no longer allowed: the delegate hears nothing of it.
        if still_wanted(manager, |state| state.answering == request) {
            tell_places(manager, delegate, location, 0);
        }
        counted::release(location);
    });
}

fn look_for_visits(fix: &Fix) {
    let visitors: Vec<Id> = tracked()
        .managers
        .iter()
        .filter(|(_, state)| state.visits)
        .map(|(&manager, _)| manager)
        .collect();
    if visitors.is_empty() {
        return;
    }
    let visit = {
        let mut tracked = tracked();
        match &mut tracked.stay {
            Some(stay) if meters_apart(stay.at, fix.at) <= VISIT_METERS => {
                if stay.told || fix.time - stay.since < VISIT_SECONDS {
                    None
                } else {
                    stay.told = true;
                    Some((stay.at, stay.since, None))
                }
            }
            Some(stay) if stay.told && meters_apart(stay.at, fix.at) < LEFT_METERS => None,
            stay => {
                let left = stay
                    .as_ref()
                    .filter(|stay| stay.told)
                    .map(|stay| (stay.at, stay.since, Some(fix.time)));
                *stay = Some(Stay {
                    at: fix.at,
                    since: fix.time,
                    told: false,
                });
                left
            }
        }
    };
    let Some((at, arrived, left)) = visit else {
        return;
    };
    for manager in visitors {
        let visit = places::visit(at, fix.horizontal, arrived, left);
        post(manager, move |delegate| {
            if still_wanted(manager, |state| state.visits) {
                tell(delegate, "locationManager:didVisit:", &[manager, visit]);
            }
            counted::release(visit);
        });
    }
}

fn headed(values: [f64; 6], time: f64) {
    let [magnetic, true_north, accuracy, x, y, z] = values;
    for manager in all() {
        let orientation = property_get(manager, "headingOrientation").unwrap_or(1) as usize;
        let turned = TURNED.get(orientation).copied().unwrap_or(0.0);
        let turn = |degrees: f64| {
            if degrees < 0.0 {
                degrees
            } else {
                (degrees + turned).rem_euclid(360.0)
            }
        };
        let shown = turn(magnetic);
        let filter = property_get(manager, "headingFilter").map_or(1.0, f64::from_bits);
        {
            let mut tracked = tracked();
            let Some(state) = tracked.managers.get_mut(&manager) else {
                continue;
            };
            if !state.heading {
                continue;
            }
            let moved = state.told_heading.map_or(f64::MAX, |told| {
                ((shown - told + 540.0).rem_euclid(360.0) - 180.0).abs()
            });
            if filter > 0.0 && moved < filter {
                continue;
            }
            state.told_heading = Some(shown);
        }
        let heading = places::heading([shown, turn(true_north), accuracy, x, y, z], time);
        counted::keep(heading);
        property_set_heading(manager, heading);
        post(manager, move |delegate| {
            if tracked().managers.get(&manager).is_some_and(|state| state.heading) {
                tell(delegate, "locationManager:didUpdateHeading:", &[manager, heading]);
            }
            counted::release(heading);
        });
    }
}

/// Keeps the manager's `heading`, taking over the caller's hold.
fn property_set_heading(manager: Id, heading: Id) {
    crate::apple::shared::properties::property_set_new(manager, "heading", heading);
}

// ----- The permission -----

/// Tells every manager that does not know the status of now, and ends or starts what waited for it.
pub(super) fn authorization_changed() {
    let status = authorization::status();
    let now = (status, authorization::accuracy());
    let mut denied = Vec::new();
    let mut given_up = Vec::new();
    let mut asking = Vec::new();
    let mut telling = Vec::new();
    {
        let mut tracked = tracked();
        for (&manager, state) in &mut tracked.managers {
            if state.told_status == Some(now) {
                continue;
            }
            let before = state.told_status.replace(now);
            telling.push(manager);
            if status == DENIED {
                if state.updating || state.significant || state.once != 0 {
                    denied.push(manager);
                }
                state.answering = 0;
                given_up.push(std::mem::take(&mut state.once));
            } else if status != NOT_DETERMINED && state.once != 0 {
                // Only a request that waited for the permission: the others are being answered.
                if before.is_none_or(|(status, _)| status == NOT_DETERMINED) {
                    asking.push((manager, state.once));
                }
            }
        }
    }
    given_up.into_iter().for_each(cancel_once);
    for manager in telling {
        tell_status(manager);
    }
    for manager in denied {
        fail(manager, DENIED_ERROR);
    }
    watch();
    for (manager, request) in asking {
        super::manager::ask_once(manager, request);
    }
    super::live::authorization_changed();
    super::map::authorization_changed();
}

/// The new message to delegates who know it, the old one to the others.
pub(super) fn tell_status(manager: Id) {
    post(manager, move |delegate| {
        let status = authorization::status();
        let message = "locationManagerDidChangeAuthorization:";
        if delegate != 0 && runtime::responds(delegate, message) {
            runtime::send(delegate, message, &[manager]);
        } else {
            let old = "locationManager:didChangeAuthorizationStatus:";
            tell(delegate, old, &[manager, status as usize]);
        }
    });
}
