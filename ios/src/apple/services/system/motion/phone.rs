//! `CMPedometer`, `CMStepCounter`, `CMMotionActivityManager` and `CMAltimeter` over the phone's sensors.
//!
//! Used by `super::register`, after `super::altimeter` and `super::records`. Uses `services::phone_services`
//! ("motion" of `IosMotion.kt`), `super::history`, `super::answers` and `super::started`. Without a phone the managers answer
//! that their hardware is not there, as `super::without_phone` and `super::altimeter` say.
//!
//! Main parts, in order: `register`, starting and stopping, permission, steps, activities, heights, and news.

use std::sync::{Mutex, MutexGuard};

use super::answers::{self, date, number_of, record, Handler};
use super::history;
use super::started::{begin, end, Kind};
use super::without_phone::MANAGERS;
use crate::apple::core_data::collections;
use crate::apple::services::core_location::info_text;
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, permission, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The phone app's service (`IosMotion.kt`).
pub(super) const SERVICE: &str = "motion";
// `CMAuthorizationStatus`.
const NOT_DETERMINED: isize = 0;
const DENIED: isize = 2;
const AUTHORIZED: isize = 3;
/// `CMErrorMotionActivityNotAuthorized`.
const NOT_AUTHORIZED: isize = 105;
/// Steps a second from which walking counts as running.
const RUNNING: f64 = 2.5;

/// Who is being told of what.
#[derive(Default)]
struct Running {
    /// `CMPedometer` updates: the manager, when counting began, and the handler.
    steps: Vec<(Id, f64, Handler)>,
    /// `CMStepCounter` updates.
    counter: Vec<Counting>,
    events: Vec<(Id, Handler)>,
    activity: Vec<(Id, Handler)>,
    /// Activities seen in this run: since when (seconds since 2001) and which.
    seen: Vec<(f64, Doing)>,
    heights: Vec<(Id, Option<f64>, Handler)>,
    /// Times of the last footfalls, in seconds.
    feet: Vec<f64>,
}

/// A `CMStepCounter` that wants to hear.
struct Counting {
    manager: Id,
    /// The count when it began, and the steps it was last told.
    base: i64,
    told: i64,
    /// How many steps apart to tell.
    every: i64,
    handler: Handler,
}

#[derive(Clone, Copy, PartialEq)]
enum Doing {
    Still,
    Walking,
    Running,
}

static RUNNING_NOW: Mutex<Option<Running>> = Mutex::new(None);

fn running<T>(change: impl FnOnce(&mut Running) -> T) -> T {
    let mut guard: MutexGuard<'_, Option<Running>> =
        RUNNING_NOW.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    change(guard.get_or_insert_with(Running::default))
}

pub(super) fn register() {
    crate::apple::shared::described::describe(MANAGERS);
    if !phone_services::offers(SERVICE) {
        return;
    }
    phone_services::listen(SERVICE, heard);
    let class = runtime::class_named;
    for name in ["CMPedometer", "CMStepCounter", "CMMotionActivityManager", "CMAltimeter"] {
        sweeper::sweep_releasing_class(class(name), gone);
    }
    class_methods(
        class("CMPedometer"),
        &[
            ("isStepCountingAvailable", has_counter as usize),
            ("isCadenceAvailable", has_detector as usize),
            ("isPedometerEventTrackingAvailable", has_detector as usize),
            ("authorizationStatus", authorization as usize),
        ],
    );
    methods(
        class("CMPedometer"),
        &[
            ("queryPedometerDataFromDate:toDate:withHandler:", query_steps as usize),
            ("startPedometerUpdatesFromDate:withHandler:", start_steps as usize),
            ("stopPedometerUpdates", stop_steps as usize),
            ("startPedometerEventUpdatesWithHandler:", start_events as usize),
            ("stopPedometerEventUpdates", stop_events as usize),
        ],
    );
    class_methods(
        class("CMStepCounter"),
        &[("isStepCountingAvailable", has_counter as usize)],
    );
    methods(
        class("CMStepCounter"),
        &[
            (
                "queryStepCountStartingFrom:to:toQueue:withHandler:",
                query_count as usize,
            ),
            (
                "startStepCountingUpdatesToQueue:updateOn:withHandler:",
                start_count as usize,
            ),
            ("stopStepCountingUpdates", stop_count as usize),
        ],
    );
    class_methods(
        class("CMMotionActivityManager"),
        &[
            ("isActivityAvailable", has_detector as usize),
            ("authorizationStatus", authorization as usize),
        ],
    );
    methods(
        class("CMMotionActivityManager"),
        &[
            (
                "queryActivityStartingFromDate:toDate:toQueue:withHandler:",
                query_activity as usize,
            ),
            ("startActivityUpdatesToQueue:withHandler:", start_activity as usize),
            ("stopActivityUpdates", stop_activity as usize),
        ],
    );
    class_methods(
        class("CMAltimeter"),
        &[
            ("isRelativeAltitudeAvailable", has_pressure as usize),
            ("authorizationStatus", authorization as usize),
        ],
    );
    methods(
        class("CMAltimeter"),
        &[
            (
                "startRelativeAltitudeUpdatesToQueue:withHandler:",
                start_heights as usize,
            ),
            ("stopRelativeAltitudeUpdates", stop_heights as usize),
        ],
    );
}

// ----- Starting and stopping -----

/// A manager that is gone is told nothing more, and what only it wanted is switched off.
fn gone(manager: Id) {
    stop_steps(manager, 0 as Sel);
    stop_events(manager, 0 as Sel);
    stop_count(manager, 0 as Sel);
    stop_activity(manager, 0 as Sel);
    stop_heights(manager, 0 as Sel);
}

// ----- Permission -----

fn has(what: &str) -> bool {
    phone_services::ask_now(SERVICE, "has", &[what]).as_deref() == Some("1")
}

extern "C" fn has_counter(_this: Class, _: Sel) -> bool {
    has("steps")
}

extern "C" fn has_detector(_this: Class, _: Sel) -> bool {
    has("detector")
}

extern "C" fn has_pressure(_this: Class, _: Sel) -> bool {
    has("pressure")
}

extern "C" fn authorization(_this: Class, _: Sel) -> isize {
    match permission::state(SERVICE) {
        permission::State::Allowed => AUTHORIZED,
        permission::State::NotAsked => NOT_DETERMINED,
        _ => DENIED,
    }
}

/// Asks the player once; `then` hears whether the game may use the motion sensors.
fn ask(then: impl FnOnce(bool) + Send + 'static) {
    let reason = info_text("NSMotionUsageDescription");
    if reason.is_empty() {
        crate::log!("motion: the game gives no purpose text in its Info.plist, so it is refused");
        return then(false);
    }
    let question = permission::Question {
        title: format!(
            "“{}” Would Like to Access Your Motion & Fitness Activity",
            permission::game_name()
        ),
        message: reason,
    };
    permission::request_explained(SERVICE, question, then);
}

/// An `NSError` of Core Motion, owned by the caller.
fn refused() -> Id {
    extras::error("CMErrorDomain", NOT_AUTHORIZED, "Motion activity is not authorized.")
}

// ----- Steps -----

/// `CMPedometerData` of a span, owned by the caller.
fn pedometer_data(from: f64, to: f64, steps: i64, cadence: Option<f64>) -> Id {
    let data = record("CMPedometerData");
    date(data, "startDate", from);
    date(data, "endDate", to);
    number_of(data, "numberOfSteps", collections::number_int(steps));
    if let Some(cadence) = cadence {
        number_of(data, "currentCadence", collections::number_float(cadence));
    }
    data
}

/// Asks the phone for the count as it is now, then answers from what is kept.
fn with_count(then: impl FnOnce(bool) + Send + 'static) {
    ask(move |granted| {
        if !granted {
            return then(false);
        }
        phone_services::ask_and_wait_for_news(SERVICE, "query", &[], None, move |news| {
            if let Some(news) = news {
                history::heard(&news);
                history::flush();
            }
            then(true);
        });
    });
}

fn seconds(date: Id) -> f64 {
    if date == 0 {
        extras::now_since_2001()
    } else {
        extras::date_value(date)
    }
}

/// `void (^)(CMPedometerData *, NSError *)`, off the main thread.
extern "C" fn query_steps(_this: Id, _: Sel, from: Id, to: Id, handler: usize) {
    let (from, to) = (seconds(from), seconds(to));
    let handler = Handler::new(handler, 0);
    with_count(move |granted| {
        answers::elsewhere(move || {
            if granted {
                let data = pedometer_data(from, to, history::between(from, to), None);
                handler.tell([data, 0, 0], &[data]);
            } else {
                let error = refused();
                handler.tell([0, error, 0], &[error]);
            }
        });
    });
}

/// Turns the step counter and detector on or off as the listeners need them.
fn sensors() {
    let (counting, feet) = running(|running| {
        (
            !running.steps.is_empty() || !running.counter.is_empty(),
            !running.steps.is_empty() || !running.events.is_empty() || !running.activity.is_empty(),
        )
    });
    phone_services::ask(SERVICE, if counting { "count" } else { "countstop" }, &[]);
    if !counting {
        history::flush();
    }
    phone_services::ask(SERVICE, if feet { "detect" } else { "detectstop" }, &[]);
}

extern "C" fn start_steps(this: Id, _: Sel, from: Id, handler: usize) {
    let from = seconds(from);
    let handler = Handler::new(handler, 0);
    begin(Kind::Steps, this, &handler);
    with_count(move |granted| {
        if handler.is_cancelled() {
            return;
        }
        if !granted {
            answers::elsewhere(move || {
                let error = refused();
                handler.tell([0, error, 0], &[error]);
            });
            return;
        }
        running(|running| {
            running.steps.retain(|(manager, ..)| *manager != this);
            running.steps.push((this, from, handler));
        });
        sensors();
    });
}

extern "C" fn stop_steps(this: Id, _: Sel) {
    end(Kind::Steps, this);
    running(|running| running.steps.retain(|(manager, ..)| *manager != this));
    sensors();
}

/// `void (^)(CMPedometerEvent *, NSError *)`: walking paused and resumed.
extern "C" fn start_events(this: Id, _: Sel, handler: usize) {
    let handler = Handler::new(handler, 0);
    begin(Kind::Events, this, &handler);
    ask(move |granted| {
        if handler.is_cancelled() {
            return;
        }
        if !granted {
            answers::elsewhere(move || {
                let error = refused();
                handler.tell([0, error, 0], &[error]);
            });
            return;
        }
        running(|running| {
            running.events.retain(|(manager, _)| *manager != this);
            running.events.push((this, handler));
        });
        sensors();
    });
}

extern "C" fn stop_events(this: Id, _: Sel) {
    end(Kind::Events, this);
    running(|running| running.events.retain(|(manager, _)| *manager != this));
    sensors();
}

/// `void (^)(NSInteger steps, NSError *)`, on the queue named.
extern "C" fn query_count(_this: Id, _: Sel, from: Id, to: Id, queue: Id, handler: usize) {
    let (from, to) = (seconds(from), seconds(to));
    let handler = Handler::new(handler, queue);
    with_count(move |granted| {
        if granted {
            handler.tell([history::between(from, to) as usize, 0, 0], &[]);
        } else {
            let error = refused();
            handler.tell([0, error, 0], &[error]);
        }
    });
}

/// `void (^)(NSInteger steps, NSDate *timestamp, NSError *)`.
extern "C" fn start_count(this: Id, _: Sel, queue: Id, every: isize, handler: usize) {
    let handler = Handler::new(handler, queue);
    begin(Kind::Counter, this, &handler);
    with_count(move |granted| {
        if handler.is_cancelled() {
            return;
        }
        if !granted {
            let error = refused();
            handler.tell([0, 0, error], &[error]);
            return;
        }
        let base = history::latest();
        let counting = Counting {
            manager: this,
            base,
            told: 0,
            every: every.max(1) as i64,
            handler,
        };
        running(|running| {
            running.counter.retain(|known| known.manager != this);
            running.counter.push(counting);
        });
        sensors();
    });
}

extern "C" fn stop_count(this: Id, _: Sel) {
    end(Kind::Counter, this);
    running(|running| running.counter.retain(|known| known.manager != this));
    sensors();
}

/// The count changed: everyone counting hears.
fn counted_on() {
    let now = extras::now_since_2001();
    let (steps, counter) = running(|running| {
        let cadence = cadence(&running.feet);
        let steps: Vec<(f64, Handler, Option<f64>)> = running
            .steps
            .iter()
            .map(|(_, from, handler)| (*from, handler.clone(), cadence))
            .collect();
        let total = history::latest();
        let mut counter: Vec<(i64, Handler)> = Vec::new();
        for known in &mut running.counter {
            let walked = total - known.base;
            if walked - known.told >= known.every {
                known.told = walked;
                counter.push((walked, known.handler.clone()));
            }
        }
        (steps, counter)
    });
    for (from, handler, cadence) in steps {
        answers::elsewhere(move || {
            let data = pedometer_data(from, now, history::between(from, now), cadence);
            handler.tell([data, 0, 0], &[data]);
        });
    }
    for (steps, handler) in counter {
        let when = extras::date(now);
        handler.tell([steps as usize, when, 0], &[when]);
    }
}

// ----- Activities -----

/// Steps a second over the last footfalls.
fn cadence(feet: &[f64]) -> Option<f64> {
    let (first, last) = (feet.first()?, feet.last()?);
    (feet.len() > 2 && last > first).then(|| (feet.len() - 1) as f64 / (last - first))
}

/// A `CMMotionActivity` owned by the caller.
fn activity(since: f64, doing: Doing) -> Id {
    let made = record("CMMotionActivity");
    answers::flag(made, "unknown", false);
    date(made, "startDate", since);
    answers::flag(made, "stationary", doing == Doing::Still);
    answers::flag(made, "walking", doing == Doing::Walking);
    answers::flag(made, "running", doing == Doing::Running);
    // `CMMotionActivityConfidenceMedium`: told from footfalls alone.
    answers::flag_number(made, "confidence", 1);
    answers::stamp(made);
    made
}

fn tell_activity(handlers: Vec<Handler>, since: f64, doing: Doing) {
    for handler in handlers {
        let made = activity(since, doing);
        handler.tell([made, 0, 0], &[made]);
    }
}

extern "C" fn start_activity(this: Id, _: Sel, queue: Id, handler: usize) {
    let handler = Handler::new(handler, queue);
    begin(Kind::Activity, this, &handler);
    ask(move |granted| {
        if !granted || handler.is_cancelled() {
            return;
        }
        let (since, doing) = running(|running| {
            running.activity.retain(|(manager, _)| *manager != this);
            running.activity.push((this, handler.clone()));
            let still = || (extras::now_since_2001(), Doing::Still);
            running.seen.last().copied().unwrap_or_else(still)
        });
        sensors();
        tell_activity(vec![handler], since, doing);
    });
}

extern "C" fn stop_activity(this: Id, _: Sel) {
    end(Kind::Activity, this);
    running(|running| running.activity.retain(|(manager, _)| *manager != this));
    sensors();
}

/// `void (^)(NSArray<CMMotionActivity *> *, NSError *)`: what this run has seen of that time.
extern "C" fn query_activity(_this: Id, _: Sel, from: Id, to: Id, queue: Id, handler: usize) {
    let (from, to) = (seconds(from), seconds(to));
    let handler = Handler::new(handler, queue);
    ask(move |granted| {
        if !granted {
            let error = refused();
            handler.tell([0, error, 0], &[error]);
            return;
        }
        let found = running(|running| {
            running
                .seen
                .iter()
                .filter(|(since, _)| (from..=to).contains(since))
                .copied()
                .collect::<Vec<_>>()
        });
        let made: Vec<Id> = found.into_iter().map(|(since, doing)| activity(since, doing)).collect();
        let list = collections::array_from(&made);
        made.into_iter().for_each(counted::release);
        handler.tell([list, 0, 0], &[list]);
    });
}

/// A footfall, or none for a while: tells what changed.
fn walked(foot: Option<f64>) {
    let now = extras::now_since_2001();
    let (changed, events, resumed) = running(|running| {
        let paused = running.feet.is_empty();
        match foot {
            Some(time) => {
                running.feet.push(time);
                if running.feet.len() > 8 {
                    running.feet.remove(0);
                }
            }
            None => running.feet.clear(),
        }
        let doing = match foot {
            None => Doing::Still,
            Some(_) if cadence(&running.feet).is_some_and(|steps| steps >= RUNNING) => Doing::Running,
            Some(_) => Doing::Walking,
        };
        let changed = (running.seen.last().map(|&(_, was)| was) != Some(doing)).then(|| {
            running.seen.push((now, doing));
            let handlers = running.activity.iter().map(|(_, handler)| handler.clone()).collect();
            (handlers, doing)
        });
        // Paused when the steps stop, resumed with the first one after.
        let events: Vec<Handler> = if foot.is_none() || paused {
            running.events.iter().map(|(_, handler)| handler.clone()).collect()
        } else {
            Vec::new()
        };
        (changed, events, foot.is_some())
    });
    if let Some((handlers, doing)) = changed {
        tell_activity(handlers, now, doing);
    }
    for handler in events {
        answers::elsewhere(move || {
            let event = record("CMPedometerEvent");
            date(event, "date", now);
            // `CMPedometerEventTypePause` is 0, resume 1.
            answers::flag_number(event, "type", u64::from(resumed));
            handler.tell([event, 0, 0], &[event]);
        });
    }
}

// ----- Heights -----

extern "C" fn start_heights(this: Id, _: Sel, queue: Id, handler: usize) {
    let handler = Handler::new(handler, queue);
    begin(Kind::Heights, this, &handler);
    ask(move |granted| {
        if handler.is_cancelled() {
            return;
        }
        if !granted {
            let error = refused();
            handler.tell([0, error, 0], &[error]);
            return;
        }
        running(|running| {
            running.heights.retain(|(manager, ..)| *manager != this);
            running.heights.push((this, None, handler));
        });
        phone_services::ask(SERVICE, "pressure", &[]);
    });
}

extern "C" fn stop_heights(this: Id, _: Sel) {
    end(Kind::Heights, this);
    let none = running(|running| {
        running.heights.retain(|(manager, ..)| *manager != this);
        running.heights.is_empty()
    });
    if none {
        phone_services::ask(SERVICE, "pressurestop", &[]);
    }
}

/// The height in metres that a pressure stands for against another, both in hectopascals.
fn climbed(from: f64, to: f64) -> f64 {
    44_330.0 * (1.0 - (to / from).powf(1.0 / 5.255))
}

fn pressed(pressure: f64, timestamp: f64) {
    let heights = running(|running| {
        running
            .heights
            .iter_mut()
            .map(|(_, first, handler)| (*first.get_or_insert(pressure), handler.clone()))
            .collect::<Vec<_>>()
    });
    for (first, handler) in heights {
        let data = record("CMAltitudeData");
        answers::time(data, timestamp);
        number_of(
            data,
            "relativeAltitude",
            collections::number_float(climbed(first, pressure)),
        );
        // Apple tells kilopascals.
        number_of(data, "pressure", collections::number_float(pressure / 10.0));
        handler.tell([data, 0, 0], &[data]);
    }
}

// ----- News -----

fn heard(news: &News) {
    let first = news.words.first().and_then(|word| word.parse::<f64>().ok());
    match news.event.as_str() {
        "step" => {
            history::heard(news);
            counted_on();
        }
        "foot" => walked(first),
        "still" => walked(None),
        "paused" => history::flush(),
        "pressure" => {
            let timestamp = news.words.get(1).and_then(|word| word.parse().ok());
            if let Some(pressure) = first {
                pressed(pressure, timestamp.unwrap_or(0.0));
            }
        }
        _ => {}
    }
}
