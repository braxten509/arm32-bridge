//! `BGTaskScheduler`: runs the background tasks a program registered once it has been left.
//!
//! Used by `apple::register` and `super::background_tasks` (leaving and coming back). Uses `shared`,
//! `core_data::{collections, run_loop, string}`, `super::extras`, `screens::controls`,
//! `apple_objects::runtime` and `apple_system::mach`.
//!
//! Main parts, in order: what is registered and waiting, the classes, registering and submitting,
//! leaving and coming back, launching and expiring, and the task's own methods.
//!
//! As on an iPhone a refresh or processing task starts only while the app is in the background and no
//! sooner than its `earliestBeginDate`; a continued processing task starts at once. Android doesn't
//! wake an app that was closed, so what waits lasts only as long as the app does.

use std::sync::{Mutex, MutexGuard};

use super::extras;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Copied, Flag, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};
use crate::loader::symbols::Registry;

const DOMAIN: &str = "BGTaskSchedulerErrorDomain";
/// `BGTaskSchedulerErrorCode`.
const TOO_MANY: isize = 2;
const NOT_PERMITTED: isize = 3;
/// How many of each kind may wait at once.
const REFRESHES: usize = 1;
const PROCESSINGS: usize = 10;
/// The soonest a task starts after the app is left, and how long each kind may take, in seconds.
const SOONEST: f64 = 2.0;
const REFRESH_SECONDS: f64 = 30.0;
const PROCESSING_SECONDS: f64 = 180.0;
const REFRESH_REQUEST: &str = "BGAppRefreshTaskRequest";
const CONTINUED_REQUEST: &str = "BGContinuedProcessingTaskRequest";

struct Handler {
    pattern: String,
    queue: usize,
    block: usize,
}

#[derive(Default)]
struct Scheduler {
    handlers: Vec<Handler>,
    /// Submitted requests, each held.
    pending: Vec<Id>,
    /// Tasks whose handler was called and which haven't said they are done, each held.
    running: Vec<Id>,
    away: bool,
    /// Grows on every leaving and coming back, so an older timer does nothing.
    turn: u64,
}

static SCHEDULER: Mutex<Scheduler> = Mutex::new(Scheduler {
    handlers: Vec::new(),
    pending: Vec::new(),
    running: Vec::new(),
    away: false,
    turn: 0,
});

fn scheduler() -> MutexGuard<'static, Scheduler> {
    SCHEDULER.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

const CLASSES: &[Described] = &[
    Described {
        name: "BGTaskRequest",
        properties: &[("identifier", Copied), ("earliestBeginDate", Copied)],
        of_object: &[("initWithIdentifier:", Fill(&["identifier"]))],
        ..BARE
    },
    Described {
        name: REFRESH_REQUEST,
        parent: "BGTaskRequest",
        ..BARE
    },
    Described {
        name: "BGProcessingTaskRequest",
        parent: "BGTaskRequest",
        properties: &[
            ("requiresNetworkConnectivity", Flag(false)),
            ("requiresExternalPower", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "BGHealthResearchTaskRequest",
        parent: "BGProcessingTaskRequest",
        properties: &[("protectionTypeOfRequiredData", Copied)],
        ..BARE
    },
    Described {
        name: CONTINUED_REQUEST,
        parent: "BGTaskRequest",
        properties: &[
            ("title", Copied),
            ("subtitle", Copied),
            // `BGContinuedProcessingTaskRequestSubmissionStrategyQueue`.
            ("strategy", Whole(1)),
            ("requiredResources", Whole(0)),
        ],
        of_object: &[(
            "initWithIdentifier:title:subtitle:",
            Fill(&["identifier", "title", "subtitle"]),
        )],
        ..BARE
    },
    Described {
        name: "BGTask",
        properties: &[("identifier", Copied), ("expirationHandler", Copied)],
        ..BARE
    },
    Described {
        name: "BGAppRefreshTask",
        parent: "BGTask",
        ..BARE
    },
    Described {
        name: "BGProcessingTask",
        parent: "BGTask",
        ..BARE
    },
    Described {
        name: "BGHealthResearchTask",
        parent: "BGProcessingTask",
        ..BARE
    },
    Described {
        name: "BGContinuedProcessingTask",
        parent: "BGTask",
        properties: &[("title", Copied), ("subtitle", Copied)],
        ..BARE
    },
];

pub(crate) fn register(_registry: &mut Registry) {
    describe(CLASSES);
    let class = define_class("BGTaskScheduler", "NSObject", 8);
    class_methods(
        class,
        &[
            ("sharedScheduler", shared as usize),
            // No graphics work may go on in the background here.
            ("supportedResources", no_resources as usize),
        ],
    );
    methods(
        class,
        &[
            (
                "registerForTaskWithIdentifier:usingQueue:launchHandler:",
                register_handler as usize,
            ),
            ("submitTaskRequest:error:", submit as usize),
            ("cancelTaskRequestWithIdentifier:", cancel as usize),
            ("cancelAllTaskRequests", cancel_all as usize),
            ("getPendingTaskRequestsWithCompletionHandler:", waiting as usize),
        ],
    );
    methods(
        runtime::class_named("BGTask"),
        &[("setTaskCompletedWithSuccess:", completed as usize)],
    );
    methods(
        runtime::class_named("BGContinuedProcessingTask"),
        &[
            ("progress", progress as usize),
            ("updateTitle:subtitle:", retitle as usize),
        ],
    );
}

// ----- Registering and submitting -----

extern "C" fn shared(class: Class, _: Sel) -> Id {
    static SHARED: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    *SHARED.get_or_init(|| runtime::send(runtime::send(class, "alloc", &[]), "init", &[]))
}

extern "C" fn no_resources(_: Class, _: Sel) -> usize {
    0
}

/// Whether an identifier is the one named, a `*` at the end of a pattern standing for any ending.
fn matches(pattern: &str, identifier: &str) -> bool {
    pattern == identifier
        || pattern
            .strip_suffix('*')
            .is_some_and(|start| identifier.starts_with(start))
}

/// Whether `Info.plist` lists the identifier under `BGTaskSchedulerPermittedIdentifiers`.
fn permitted(identifier: &str) -> bool {
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let key = string::make("BGTaskSchedulerPermittedIdentifiers");
    let list = runtime::send(bundle, "objectForInfoDictionaryKey:", &[key]);
    list != 0
        && collections::array_items(list)
            .into_iter()
            .any(|entry| matches(&string::get(entry), identifier))
}

extern "C" fn register_handler(_this: Id, _: Sel, identifier: Id, queue: usize, block: usize) -> bool {
    let pattern = string::get(identifier);
    let mut scheduler = scheduler();
    if block == 0 || !permitted(&pattern) || scheduler.handlers.iter().any(|known| known.pattern == pattern) {
        return false;
    }
    if queue != 0 {
        counted::retain(queue);
    }
    let block = runtime::send(block, "copy", &[]);
    scheduler.handlers.push(Handler { pattern, queue, block });
    true
}

fn identifier_of(request: Id) -> String {
    string::get(runtime::send(request, "identifier", &[]))
}

fn is_kind(object: Id, class: &str) -> bool {
    runtime::send(object, "isKindOfClass:", &[runtime::class_named(class)]) & 0xFF != 0
}

fn fail(error: *mut Id, code: isize, why: &str) -> bool {
    if !error.is_null() {
        let made = counted::autorelease(extras::error(DOMAIN, code, why));
        // The program's own `NSError **`, checked for null above.
        unsafe { *error = made };
    }
    false
}

extern "C" fn submit(_this: Id, _: Sel, request: Id, error: *mut Id) -> bool {
    if request == 0 {
        return false;
    }
    let identifier = identifier_of(request);
    if !permitted(&identifier) {
        return fail(error, NOT_PERMITTED, "The identifier isn't in Info.plist");
    }
    let held = runtime::send(request, "copy", &[]);
    if is_kind(request, CONTINUED_REQUEST) {
        run_loop::post(run_loop::Work::Native(Box::new(move || launch(held))));
        return true;
    }
    let refresh = is_kind(request, REFRESH_REQUEST);
    let mut scheduler = scheduler();
    // A request with the same identifier takes the place of the earlier one.
    scheduler.pending.retain(|&other| {
        let same = identifier_of(other) == identifier;
        if same {
            counted::release(other);
        }
        !same
    });
    let alike = scheduler
        .pending
        .iter()
        .filter(|&&other| is_kind(other, REFRESH_REQUEST) == refresh)
        .count();
    if alike >= if refresh { REFRESHES } else { PROCESSINGS } {
        counted::release(held);
        return fail(error, TOO_MANY, "Too many tasks of this kind are waiting");
    }
    scheduler.pending.push(held);
    let (away, turn) = (scheduler.away, scheduler.turn);
    drop(scheduler);
    if away {
        arm(held, turn);
    }
    true
}

fn remove_pending(wanted: impl Fn(Id) -> bool) {
    scheduler().pending.retain(|&request| {
        let gone = wanted(request);
        if gone {
            counted::release(request);
        }
        !gone
    });
}

extern "C" fn cancel(_this: Id, _: Sel, identifier: Id) {
    let identifier = string::get(identifier);
    remove_pending(|request| identifier_of(request) == identifier);
}

extern "C" fn cancel_all(_this: Id, _: Sel) {
    remove_pending(|_| true);
}

extern "C" fn waiting(_this: Id, _: Sel, completion: usize) {
    let list = collections::array_from(&scheduler().pending);
    call_block_later_releasing(completion, [list, 0, 0], vec![list]);
}

// ----- Leaving and coming back -----

/// Starts the clock of everything that waits.
pub(crate) fn entered_background() {
    let mut scheduler = scheduler();
    scheduler.away = true;
    scheduler.turn += 1;
    let (turn, pending) = (scheduler.turn, scheduler.pending.clone());
    drop(scheduler);
    for request in pending {
        arm(request, turn);
    }
}

/// Coming back ends the time of the tasks that only run in the background.
pub(crate) fn entered_foreground() {
    let mut scheduler = scheduler();
    scheduler.away = false;
    scheduler.turn += 1;
    let running = scheduler.running.clone();
    drop(scheduler);
    for task in running {
        if !is_kind(task, "BGContinuedProcessingTask") {
            expire(task);
        }
    }
}

fn arm(request: Id, turn: u64) {
    let date = runtime::send(request, "earliestBeginDate", &[]);
    let delay = ask::<f64>(date, "timeIntervalSinceNow").max(SOONEST);
    run_loop::post_after(
        delay,
        Box::new(move || {
            let mut scheduler = scheduler();
            let place = scheduler.pending.iter().position(|&other| other == request);
            let Some(place) = place.filter(|_| scheduler.away && scheduler.turn == turn) else {
                return;
            };
            scheduler.pending.remove(place);
            drop(scheduler);
            launch(request);
        }),
    );
}

// ----- Launching and expiring -----

/// The class of task a request asks for.
fn task_class(request: Id) -> &'static str {
    let kinds = [
        (REFRESH_REQUEST, "BGAppRefreshTask"),
        ("BGHealthResearchTaskRequest", "BGHealthResearchTask"),
        ("BGProcessingTaskRequest", "BGProcessingTask"),
        (CONTINUED_REQUEST, "BGContinuedProcessingTask"),
    ];
    kinds
        .into_iter()
        .find(|(asked, _)| is_kind(request, asked))
        .map_or("BGProcessingTask", |(_, task)| task)
}

/// Calls the handler registered for a held request, and lets go of the request.
fn launch(request: Id) {
    let identifier = identifier_of(request);
    let class = task_class(request);
    let found = scheduler()
        .handlers
        .iter()
        .find(|handler| matches(&handler.pattern, &identifier))
        .map(|handler| (handler.queue, handler.block));
    let Some((queue, block)) = found else {
        crate::log!("no launch handler was registered for the background task {identifier}");
        counted::release(request);
        return;
    };
    let task = runtime::send(runtime::class_named(class), "alloc", &[]);
    let task = runtime::send(task, "init", &[]);
    runtime::send(task, "setIdentifier:", &[runtime::send(request, "identifier", &[])]);
    if class == "BGContinuedProcessingTask" {
        for (getter, setter) in [("title", "setTitle:"), ("subtitle", "setSubtitle:")] {
            runtime::send(task, setter, &[runtime::send(request, getter, &[])]);
        }
    }
    counted::release(request);
    scheduler().running.push(task);
    let call = move || {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, task);
    };
    if queue == 0 {
        run_loop::post(run_loop::Work::Native(Box::new(call)));
    } else {
        mach::send_copied(queue, mach::closure_block(Box::new(call)));
    }
    let limit = match class {
        "BGAppRefreshTask" => REFRESH_SECONDS,
        "BGContinuedProcessingTask" => return,
        _ => PROCESSING_SECONDS,
    };
    // Held for the timer, which may fire after the task said it was done.
    runtime::send(task, "retain", &[]);
    run_loop::post_after(
        limit,
        Box::new(move || {
            if scheduler().running.contains(&task) {
                expire(task);
            }
            counted::release(task);
        }),
    );
}

/// Tells a running task, once, that its time is up.
fn expire(task: Id) {
    let handler = property_get(task, "expirationHandler").unwrap_or(0) as usize;
    if handler == 0 || property_get(task, "expired").is_some() {
        return;
    }
    property_set(task, "expired", 1);
    let header = handler as *const BlockHeader;
    let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(handler);
}

// ----- The task's own methods -----

extern "C" fn completed(this: Id, _: Sel, _success: u8) {
    let mut scheduler = scheduler();
    if let Some(place) = scheduler.running.iter().position(|&task| task == this) {
        scheduler.running.remove(place);
        drop(scheduler);
        counted::autorelease(this);
    }
}

extern "C" fn progress(this: Id, _: Sel) -> Id {
    if property_get(this, "progress").is_none() {
        let class = runtime::class_named("NSProgress");
        let made = runtime::send(class, "discreteProgressWithTotalUnitCount:", &[100]);
        property_set_object(this, "progress", made);
    }
    property_get(this, "progress").unwrap_or(0) as Id
}

extern "C" fn retitle(this: Id, _: Sel, title: Id, subtitle: Id) {
    runtime::send(this, "setTitle:", &[title]);
    runtime::send(this, "setSubtitle:", &[subtitle]);
}
