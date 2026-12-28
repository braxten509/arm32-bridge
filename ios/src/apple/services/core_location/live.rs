//! The newer Core Location: live updates, condition monitors and authorization sessions.
//!
//! Used by `super::register`, the game and `super::tracking`, which calls these on every fix and on a change of
//! the permission. Uses `shared::{described, done_blocks}`, `super::authorization` and `super::regions`.
//!
//! Main parts, in order: the classes written as tables, `register`, live updaters, monitors, and sessions.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::authorization::{self, DENIED, NOT_DETERMINED};
use super::geometry::meters_apart;
use super::places::Fix;
use super::{has_phone, tracking, Coordinate};
use crate::apple::core_data::collections;
use crate::apple::services::extras;
use crate::apple::shared::described::Answer::{Make, Nothing, Shared};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

// `CLMonitoringState`.
const UNKNOWN_STATE: isize = 0;
const SATISFIED: isize = 1;
const UNSATISFIED: isize = 2;
/// Slower than this (metres each second) is standing still.
const STILL_SPEED: f64 = 0.3;
/// `CLServiceSessionAuthorizationRequirement` "always".
const REQUIRES_ALWAYS: usize = 2;

const CLASSES: &[Described] = &[
    Described {
        name: "CLBackgroundActivitySessionDiagnostic",
        properties: &[
            ("authorizationDenied", Flag(true)),
            ("authorizationDeniedGlobally", Flag(true)),
            ("authorizationRestricted", Flag(false)),
            ("insufficientlyInUse", Flag(false)),
            ("serviceSessionRequired", Flag(false)),
            ("authorizationRequestInProgress", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CLBackgroundActivitySession",
        of_class: &[
            ("backgroundActivitySession", Shared),
            ("backgroundActivitySessionWithQueue:handler:", Make(&[])),
        ],
        of_object: &[("invalidate", Nothing)],
        ..BARE
    },
    Described {
        name: "CLLocationUpdater",
        ..BARE
    },
    Described {
        name: "CLMonitorConfiguration",
        properties: &[("name", Copied), ("queue", Strong), ("handler", Copied)],
        of_class: &[(
            "configWithMonitorName:queue:eventHandler:",
            Make(&["name", "queue", "handler"]),
        )],
        ..BARE
    },
    Described {
        name: "CLMonitor",
        properties: &[("name", Copied)],
        ..BARE
    },
    Described {
        name: "CLServiceSessionDiagnostic",
        properties: &[
            ("authorizationDenied", Flag(true)),
            ("authorizationDeniedGlobally", Flag(true)),
            ("authorizationRestricted", Flag(false)),
            ("insufficientlyInUse", Flag(false)),
            ("serviceSessionRequired", Flag(false)),
            ("fullAccuracyDenied", Flag(true)),
            ("alwaysAuthorizationDenied", Flag(true)),
            ("authorizationRequestInProgress", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CLServiceSession",
        ..BARE
    },
    Described {
        name: "CLUpdate",
        properties: &[
            ("location", Strong),
            ("stationary", Flag(false)),
            ("authorizationDenied", Flag(false)),
            ("authorizationDeniedGlobally", Flag(false)),
            ("authorizationRestricted", Flag(false)),
            ("insufficientlyInUse", Flag(false)),
            ("locationUnavailable", Flag(false)),
            ("accuracyLimited", Flag(false)),
            ("serviceSessionRequired", Flag(false)),
            ("authorizationRequestInProgress", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CLMonitoringEvent",
        properties: &[
            ("identifier", Copied),
            ("state", Whole(0)),
            ("date", Strong),
            ("refinement", Strong),
            ("authorizationDenied", Flag(false)),
            ("authorizationDeniedGlobally", Flag(false)),
            ("authorizationRestricted", Flag(false)),
            ("insufficientlyInUse", Flag(false)),
            ("accuracyLimited", Flag(false)),
            ("conditionUnsupported", Flag(false)),
            ("conditionLimitExceeded", Flag(false)),
            ("persistenceUnavailable", Flag(false)),
            ("serviceSessionRequired", Flag(false)),
            ("authorizationRequestInProgress", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CLMonitoringRecord",
        properties: &[("condition", Strong), ("lastEvent", Strong)],
        ..BARE
    },
    Described {
        name: "CLCircularGeographicCondition",
        parent: "CLCondition",
        ..BARE
    },
];

/// The updaters that run and the sessions that hear of the permission, each with its queue and our copy of
/// the game's handler.
#[derive(Default)]
struct Running {
    updaters: BTreeMap<Id, (usize, usize)>,
    sessions: BTreeMap<Id, (usize, usize)>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

fn running<Answer>(work: impl FnOnce(&mut Running) -> Answer) -> Answer {
    let mut running = RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(running.get_or_insert_with(Running::default))
}

/// Makes the classes.
pub(super) fn register() {
    describe(CLASSES);
    let updater = runtime::class_named("CLLocationUpdater");
    class_methods(
        updater,
        &[
            ("liveUpdaterWithQueue:handler:", updater_on as usize),
            ("liveUpdaterWithConfiguration:queue:handler:", updater_for as usize),
        ],
    );
    methods(
        updater,
        &[
            ("resume", resume as usize),
            ("pause", pause as usize),
            ("invalidate", pause as usize),
        ],
    );
    sweeper::sweep_releasing_class(updater, stop_updater);
    for name in ["CLUpdate", "CLMonitoringEvent"] {
        sweeper::sweep_releasing_class(runtime::class_named(name), |_| {});
    }

    let monitor = runtime::class_named("CLMonitor");
    class_methods(
        monitor,
        &[("requestMonitorWithConfiguration:completion:", monitor_request as usize)],
    );
    methods(
        monitor,
        &[
            ("addConditionForMonitoring:identifier:", add_condition as usize),
            (
                "addConditionForMonitoring:identifier:assumedState:",
                add_condition_assumed as usize,
            ),
            (
                "removeConditionFromMonitoringWithIdentifier:",
                remove_condition as usize,
            ),
            ("monitoredIdentifiers", identifiers as usize),
            ("monitoringRecordForIdentifier:", record_for as usize),
        ],
    );

    methods(
        runtime::class_named("CLCircularGeographicCondition"),
        &[
            ("initWithCenter:radius:", init_condition as usize),
            ("center", condition_center as usize),
            ("radius", condition_radius as usize),
        ],
    );

    let session = runtime::class_named("CLServiceSession");
    class_methods(
        session,
        &[
            ("sessionRequiringAuthorization:", session_for as usize),
            (
                "sessionRequiringAuthorization:fullAccuracyPurposeKey:",
                session_with_key as usize,
            ),
            ("sessionRequiringAuthorization:queue:handler:", session_told as usize),
            (
                "sessionRequiringAuthorization:fullAccuracyPurposeKey:queue:handler:",
                session_with_key_told as usize,
            ),
        ],
    );
    methods(session, &[("invalidate", invalidate_session as usize)]);
}

fn made(class: &str) -> Id {
    runtime::alloc_instance(runtime::class_named(class))
}

fn flag(object: Id, key: &'static str, value: bool) {
    property_set(object, key, u64::from(value));
}

// ----- Live updates -----

fn new_updater(class: Class, queue: Id, handler: usize) -> Id {
    let updater = runtime::alloc_instance(class);
    let block = block_copy(handler as *mut BlockHeader) as usize;
    property_set(updater, "block", block as u64);
    property_set_object(updater, "queue", queue);
    counted::autorelease(updater)
}

extern "C" fn updater_on(class: Class, _: Sel, queue: Id, handler: usize) -> Id {
    new_updater(class, queue, handler)
}

extern "C" fn updater_for(class: Class, _: Sel, _configuration: isize, queue: Id, handler: usize) -> Id {
    new_updater(class, queue, handler)
}

fn stop_updater(updater: Id) {
    tracking::unfollow(updater);
    let stopped = running(|running| running.updaters.remove(&updater));
    if let Some((_, block)) = stopped {
        block_release(block as *mut BlockHeader);
    }
}

extern "C" fn pause(this: Id, _: Sel) {
    stop_updater(this);
}

/// Live updates ask for the permission themselves, as on iOS 17.
extern "C" fn resume(this: Id, _: Sel) {
    let block = property_get(this, "block").unwrap_or(0) as usize;
    if !has_phone() || block == 0 {
        return;
    }
    let queue = property_get(this, "queue").unwrap_or(0) as usize;
    stop_updater(this);
    let block = block_copy(block as *mut BlockHeader) as usize;
    running(|running| running.updaters.insert(this, (queue, block)));
    authorization::ask(false);
    if authorization::status() == DENIED {
        return tell_update(this, None);
    }
    tracking::follow(this, tracking::PRECISE, update_came);
}

fn update_came(updater: Id, fix: &Fix) {
    tell_update(updater, Some(*fix));
}

/// Gives the updater's handler one `CLUpdate`, on its queue.
fn tell_update(updater: Id, fix: Option<Fix>) {
    let found = running(|running| running.updaters.get(&updater).copied());
    let Some((queue, Some(handler))) = found.map(|(queue, block)| (queue, DoneBlock::new(block, &[]))) else {
        return;
    };
    done_blocks::run(queue, move || {
        // Stopped or forbidden meanwhile: the handler hears no place.
        if !running(|running| running.updaters.contains_key(&updater)) {
            return;
        }
        let status = authorization::status();
        let update = made("CLUpdate");
        match fix.filter(|_| authorization::allowed()) {
            Some(fix) => {
                property_set_new(update, "location", super::places::location(&fix));
                flag(update, "stationary", (0.0..STILL_SPEED).contains(&fix.speed));
                flag(update, "accuracyLimited", authorization::accuracy() != 0);
            }
            None => {
                flag(update, "locationUnavailable", true);
                flag(update, "authorizationDenied", status == DENIED);
                flag(update, "authorizationDeniedGlobally", !authorization::services_on());
                flag(update, "authorizationRequestInProgress", status == NOT_DETERMINED);
            }
        }
        handler.give(&[update]);
        counted::release(update);
    });
}

// ----- Monitors -----

extern "C" fn monitor_request(class: Class, _: Sel, configuration: Id, completion: usize) {
    let monitor = runtime::send(runtime::alloc_instance(class), "init", &[]);
    if configuration != 0 {
        for key in ["name", "queue", "handler"] {
            let value = property_get(configuration, key).unwrap_or(0) as Id;
            property_set_object(monitor, key, value);
        }
    }
    let queue = property_get(monitor, "queue").unwrap_or(0) as usize;
    if let Some(done) = DoneBlock::new(completion, &[monitor]) {
        done_blocks::run(queue, move || done.call());
    }
    // The waiting block holds it until the game's handler has it.
    counted::release(monitor);
}

fn records(monitor: Id) -> Id {
    let kept = property_get(monitor, "records").unwrap_or(0) as Id;
    if kept != 0 {
        return kept;
    }
    let dictionary = runtime::send(runtime::class_named("NSMutableDictionary"), "alloc", &[]);
    let dictionary = runtime::send(dictionary, "init", &[]);
    property_set_new(monitor, "records", dictionary);
    dictionary
}

fn add(monitor: Id, condition: Id, identifier: Id, assumed: isize) {
    if identifier == 0 || condition == 0 {
        return;
    }
    let record = made("CLMonitoringRecord");
    property_set_object(record, "condition", condition);
    let event = event(identifier, assumed);
    property_set_new(record, "lastEvent", event);
    runtime::send(records(monitor), "setObject:forKey:", &[record, identifier]);
    counted::release(record);
    if has_phone() {
        // A monitor lasts as long as its conditions do.
        counted::keep(monitor);
        authorization::ask(false);
        tracking::follow(monitor, tracking::BALANCED, monitor_came);
    }
}

extern "C" fn add_condition(this: Id, _: Sel, condition: Id, identifier: Id) {
    add(this, condition, identifier, UNKNOWN_STATE);
}

extern "C" fn add_condition_assumed(this: Id, _: Sel, condition: Id, identifier: Id, state: isize) {
    add(this, condition, identifier, state);
}

extern "C" fn remove_condition(this: Id, _: Sel, identifier: Id) {
    if identifier == 0 {
        return;
    }
    let records = records(this);
    runtime::send(records, "removeObjectForKey:", &[identifier]);
    if runtime::send(records, "count", &[]) == 0 {
        tracking::unfollow(this);
    }
}

extern "C" fn identifiers(this: Id, _: Sel) -> Id {
    runtime::send(records(this), "allKeys", &[])
}

extern "C" fn record_for(this: Id, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    runtime::send(records(this), "objectForKey:", &[identifier])
}

/// A new `CLMonitoringEvent`; the caller owns it.
fn event(identifier: Id, state: isize) -> Id {
    let event = made("CLMonitoringEvent");
    property_set_object(event, "identifier", identifier);
    property_set(event, "state", state as u64);
    property_set_new(event, "date", extras::date(extras::now_since_2001()));
    event
}

/// Sees, on a fix, which conditions became true or false.
fn monitor_came(monitor: Id, fix: &Fix) {
    let at = fix.at;
    let queue = property_get(monitor, "queue").unwrap_or(0) as usize;
    counted::keep(monitor);
    done_blocks::run(queue, move || {
        evaluate(monitor, at);
        counted::release(monitor);
    });
}

fn evaluate(monitor: Id, at: Coordinate) {
    let records = records(monitor);
    let names = collections::array_items(runtime::send(records, "allKeys", &[]));
    for name in names {
        let record = runtime::send(records, "objectForKey:", &[name]);
        let condition = property_get(record, "condition").unwrap_or(0) as Id;
        let circle = runtime::class_named("CLCircularGeographicCondition");
        if condition == 0 || runtime::send(condition, "isKindOfClass:", &[circle]) & 0xFF == 0 {
            continue;
        }
        let inside = meters_apart(condition_center(condition, 0), at) <= condition_radius(condition, 0);
        let state = if inside { SATISFIED } else { UNSATISFIED };
        let last = property_get(record, "lastEvent").unwrap_or(0) as Id;
        if property_get(last, "state") == Some(state as u64) {
            continue;
        }
        let event = event(name, state);
        property_set_object(record, "lastEvent", event);
        let handler = property_get(monitor, "handler").unwrap_or(0) as usize;
        if let Some(done) = DoneBlock::new(handler, &[monitor, event]) {
            done.call();
        }
        counted::release(event);
    }
}

extern "C" fn init_condition(this: Id, _: Sel, center: Coordinate, radius: f64) -> Id {
    property_set(this, "latitude", center.latitude.to_bits());
    property_set(this, "longitude", center.longitude.to_bits());
    property_set(this, "radius", radius.to_bits());
    this
}

fn number(this: Id, key: &'static str) -> f64 {
    property_get(this, key).map_or(0.0, f64::from_bits)
}

extern "C" fn condition_center(this: Id, _: Sel) -> Coordinate {
    Coordinate {
        latitude: number(this, "latitude"),
        longitude: number(this, "longitude"),
    }
}

extern "C" fn condition_radius(this: Id, _: Sel) -> f64 {
    number(this, "radius")
}

// ----- Sessions -----

fn session(class: Class, requirement: usize, queue: usize, handler: usize) -> Id {
    let session = runtime::alloc_instance(class);
    if has_phone() {
        authorization::ask(requirement == REQUIRES_ALWAYS);
        if handler != 0 {
            let block = block_copy(handler as *mut BlockHeader) as usize;
            running(|running| running.sessions.insert(session, (queue, block)));
            tell_session(session);
        }
    }
    counted::autorelease(session)
}

extern "C" fn session_for(class: Class, _: Sel, requirement: usize) -> Id {
    session(class, requirement, 0, 0)
}

extern "C" fn session_with_key(class: Class, _: Sel, requirement: usize, _key: Id) -> Id {
    session(class, requirement, 0, 0)
}

extern "C" fn session_told(class: Class, _: Sel, requirement: usize, queue: usize, handler: usize) -> Id {
    session(class, requirement, queue, handler)
}

extern "C" fn session_with_key_told(
    class: Class,
    _: Sel,
    requirement: usize,
    _key: Id,
    queue: usize,
    handler: usize,
) -> Id {
    session(class, requirement, queue, handler)
}

extern "C" fn invalidate_session(this: Id, _: Sel) {
    let ended = running(|running| running.sessions.remove(&this));
    if let Some((_, block)) = ended {
        block_release(block as *mut BlockHeader);
    }
}

fn tell_session(session: Id) {
    let found = running(|running| running.sessions.get(&session).copied());
    let Some((queue, Some(handler))) = found.map(|(queue, block)| (queue, DoneBlock::new(block, &[]))) else {
        return;
    };
    let status = authorization::status();
    done_blocks::run(queue, move || {
        let diagnostic = made("CLServiceSessionDiagnostic");
        flag(diagnostic, "authorizationDenied", status == DENIED);
        flag(diagnostic, "authorizationDeniedGlobally", !authorization::services_on());
        flag(diagnostic, "authorizationRequestInProgress", status == NOT_DETERMINED);
        flag(diagnostic, "fullAccuracyDenied", authorization::accuracy() != 0);
        flag(diagnostic, "alwaysAuthorizationDenied", true);
        handler.give(&[diagnostic]);
        counted::release(diagnostic);
    });
}

/// The permission changed: sessions hear it, and updaters start or say they may not.
pub(super) fn authorization_changed() {
    let (sessions, updaters): (Vec<Id>, Vec<Id>) = running(|running| {
        (
            running.sessions.keys().copied().collect(),
            running.updaters.keys().copied().collect(),
        )
    });
    sessions.into_iter().for_each(tell_session);
    for updater in updaters {
        match authorization::status() {
            DENIED => tell_update(updater, None),
            NOT_DETERMINED => {}
            _ => tracking::follow(updater, tracking::PRECISE, update_came),
        }
    }
}
