//! `UIUpdateLink`, `UIUpdateInfo` and `UIUpdateActionPhase`: work done at set points of each screen update.
//!
//! Used by `super::register`. Uses `super::{hierarchy, screen}`, `core_data::{changes, run_loop, string}`,
//! `shared`, `apple_system::mach` and `apple_objects::runtime`.
//!
//! Main parts, in order: the phases, `register`, making links, their settings, the driver that runs every
//! link's actions phase by phase, and `UIUpdateInfo`.
//!
//! One display link drives them all, so a phase finishes for every link before the next one starts.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::hierarchy::window_of;
use super::screen::screen_points;
use crate::apple::core_data::{changes, collections, run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const OBJECT_SIZE: usize = 8;
/// The phases, in the order they run.
const PHASES: [&str; 12] = [
    "afterUpdateScheduled",
    "beforeEventDispatch",
    "afterEventDispatch",
    "beforeCADisplayLinkDispatch",
    "afterCADisplayLinkDispatch",
    "beforeCATransactionCommit",
    "afterCATransactionCommit",
    "beforeLowLatencyEventDispatch",
    "afterLowLatencyEventDispatch",
    "beforeLowLatencyCATransactionCommit",
    "afterLowLatencyCATransactionCommit",
    "afterUpdateComplete",
];
/// Where actions go unless a phase is named.
const USUAL_PHASE: usize = 4;
/// The first phase after the layers' changes are committed.
const COMMITTED_PHASE: usize = 6;
const FIRST_LOW_LATENCY: usize = 7;
const LAST_LOW_LATENCY: usize = 10;
/// The share of a frame an update has to be ready in.
const DEADLINE_SHARE: f64 = 0.75;

/// `CAFrameRateRange`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RateRange {
    minimum: f32,
    maximum: f32,
    preferred: f32,
}

#[derive(Clone, Copy)]
enum Action {
    /// A copied block taking the link and the update's information.
    Block(Id),
    Target(Id, Sel),
}

struct Link {
    actions: Vec<(usize, Action)>,
    seen_generation: u64,
}

static LINKS: Mutex<Option<HashMap<Id, Link>>> = Mutex::new(None);
/// The display link that runs them.
static DRIVER: Mutex<Id> = Mutex::new(0);

fn links() -> MutexGuard<'static, Option<HashMap<Id, Link>>> {
    LINKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    runtime::on_object_finished(forget);
    let phase = define_class("UIUpdateActionPhase", "NSObject", OBJECT_SIZE);
    for name in PHASES {
        class_methods(phase, &[(name, phase_named as usize)]);
    }
    methods(phase, &[("copyWithZone:", same as usize)]);
    let link = define_class("UIUpdateLink", "NSObject", OBJECT_SIZE);
    class_methods(
        link,
        &[
            ("updateLinkForView:", for_view as usize),
            ("updateLinkForView:actionHandler:", for_view_handler as usize),
            ("updateLinkForView:actionTarget:selector:", for_view_target as usize),
            ("updateLinkForWindowScene:", for_scene as usize),
            ("updateLinkForWindowScene:actionHandler:", for_scene_handler as usize),
            (
                "updateLinkForWindowScene:actionTarget:selector:",
                for_scene_target as usize,
            ),
        ],
    );
    methods(
        link,
        &[
            ("addActionWithHandler:", add_handler as usize),
            ("addActionWithTarget:selector:", add_target as usize),
            ("addActionToPhase:handler:", add_phase_handler as usize),
            ("addActionToPhase:target:selector:", add_phase_target as usize),
            ("isEnabled", enabled as usize),
            ("enabled", enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("requiresContinuousUpdates", continuous as usize),
            ("setRequiresContinuousUpdates:", set_continuous as usize),
            ("preferredFrameRateRange", rate_range as usize),
            ("setPreferredFrameRateRange:", set_rate_range as usize),
            ("wantsLowLatencyEventDispatch", low_latency as usize),
            ("setWantsLowLatencyEventDispatch:", set_low_latency as usize),
            ("wantsImmediatePresentation", immediate as usize),
            ("setWantsImmediatePresentation:", set_immediate as usize),
            ("currentUpdateInfo", current_info as usize),
        ],
    );
    register_info_and_driver();
}

fn register_info_and_driver() {
    let info = define_class("UIUpdateInfo", "NSObject", OBJECT_SIZE);
    class_methods(
        info,
        &[
            ("currentUpdateInfoForView:", info_for_view as usize),
            ("currentUpdateInfoForWindowScene:", info_for_scene as usize),
        ],
    );
    methods(
        info,
        &[
            ("modelTime", model_time as usize),
            ("completionDeadlineTime", deadline_time as usize),
            ("estimatedPresentationTime", presentation_time as usize),
            ("isImmediatePresentationExpected", expects_immediate as usize),
            ("isLowLatencyEventDispatchConfirmed", confirms_low_latency as usize),
            ("isPerformingLowLatencyPhases", performing_low_latency as usize),
            ("copyWithZone:", same as usize),
        ],
    );
    let driver = define_class("_UIUpdateDriver", "NSObject", OBJECT_SIZE);
    methods(driver, &[("tick:", tick as usize)]);
}

extern "C" fn same(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

/// The one object for each phase, numbered by its place.
extern "C" fn phase_named(class: Class, selector: Sel) -> Id {
    static MADE: Mutex<[Id; PHASES.len()]> = Mutex::new([0; PHASES.len()]);
    let name = runtime::lock().sel_name(selector);
    let place = PHASES.iter().position(|&phase| phase == name).unwrap_or(USUAL_PHASE);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if made[place] == 0 {
        let phase = runtime::alloc_instance(class);
        property_set(phase, "phasePlace", place as u64);
        made[place] = phase;
    }
    made[place]
}

// ----- Making links -----

fn new_link(view: Id, scene: Id) -> Id {
    let link = runtime::alloc_instance(runtime::class_named("UIUpdateLink"));
    property_set(link, "linkView", view as u64);
    property_set(link, "linkScene", scene as u64);
    links().get_or_insert_with(HashMap::new).insert(
        link,
        Link {
            actions: Vec::new(),
            seen_generation: u64::MAX,
        },
    );
    // The view or scene keeps its links, so a program need not.
    let holder = if view == 0 { scene } else { view };
    if holder == 0 {
        return counted::autorelease(link);
    }
    let kept = property_get(holder, "updateLinks").unwrap_or(0) as Id;
    let mut all = if kept == 0 {
        Vec::new()
    } else {
        collections::array_items(kept)
    };
    all.push(link);
    let list = collections::array_from(&all);
    property_set_object(holder, "updateLinks", list);
    counted::release(list);
    counted::release(link);
    start_driver();
    link
}

extern "C" fn for_view(_: Class, _: Sel, view: Id) -> Id {
    new_link(view, 0)
}

extern "C" fn for_view_handler(_: Class, _: Sel, view: Id, block: Id) -> Id {
    let link = new_link(view, 0);
    add_block(link, USUAL_PHASE, block);
    link
}

extern "C" fn for_view_target(_: Class, _: Sel, view: Id, target: Id, action: Sel) -> Id {
    let link = new_link(view, 0);
    add_pair(link, USUAL_PHASE, target, action);
    link
}

extern "C" fn for_scene(_: Class, _: Sel, scene: Id) -> Id {
    new_link(0, scene)
}

extern "C" fn for_scene_handler(_: Class, _: Sel, scene: Id, block: Id) -> Id {
    let link = new_link(0, scene);
    add_block(link, USUAL_PHASE, block);
    link
}

extern "C" fn for_scene_target(_: Class, _: Sel, scene: Id, target: Id, action: Sel) -> Id {
    let link = new_link(0, scene);
    add_pair(link, USUAL_PHASE, target, action);
    link
}

fn add_action(link: Id, phase: usize, action: Action) {
    if let Some(known) = links().as_mut().and_then(|all| all.get_mut(&link)) {
        known.actions.push((phase, action));
    }
}

fn add_block(link: Id, phase: usize, block: Id) {
    if block != 0 {
        add_action(link, phase, Action::Block(runtime::send(block, "copy", &[])));
    }
}

fn add_pair(link: Id, phase: usize, target: Id, action: Sel) {
    if target != 0 {
        counted::retain(target);
        add_action(link, phase, Action::Target(target, action));
    }
}

fn phase_place(phase: Id) -> usize {
    property_get(phase, "phasePlace").map_or(USUAL_PHASE, |place| place as usize)
}

extern "C" fn add_handler(this: Id, _: Sel, block: Id) {
    add_block(this, USUAL_PHASE, block);
}

extern "C" fn add_target(this: Id, _: Sel, target: Id, action: Sel) {
    add_pair(this, USUAL_PHASE, target, action);
}

extern "C" fn add_phase_handler(this: Id, _: Sel, phase: Id, block: Id) {
    add_block(this, phase_place(phase), block);
}

extern "C" fn add_phase_target(this: Id, _: Sel, phase: Id, target: Id, action: Sel) {
    add_pair(this, phase_place(phase), target, action);
}

// ----- Settings -----

fn flag(this: Id, key: &'static str) -> bool {
    property_get(this, key).unwrap_or(0) != 0
}

extern "C" fn enabled(this: Id, _: Sel) -> bool {
    !flag(this, "linkDisabled")
}

extern "C" fn set_enabled(this: Id, _: Sel, value: u8) {
    property_set(this, "linkDisabled", u64::from(value & 1 == 0));
}

extern "C" fn continuous(this: Id, _: Sel) -> bool {
    flag(this, "linkContinuous")
}

extern "C" fn set_continuous(this: Id, _: Sel, value: u8) {
    property_set(this, "linkContinuous", u64::from(value & 1));
}

extern "C" fn low_latency(this: Id, _: Sel) -> bool {
    flag(this, "linkLowLatency")
}

extern "C" fn set_low_latency(this: Id, _: Sel, value: u8) {
    property_set(this, "linkLowLatency", u64::from(value & 1));
}

extern "C" fn immediate(this: Id, _: Sel) -> bool {
    flag(this, "linkImmediate")
}

extern "C" fn set_immediate(this: Id, _: Sel, value: u8) {
    property_set(this, "linkImmediate", u64::from(value & 1));
}

const RATES: [&str; 3] = ["rateMinimum", "rateMaximum", "ratePreferred"];

extern "C" fn rate_range(this: Id, _: Sel) -> RateRange {
    let [minimum, maximum, preferred] =
        RATES.map(|key| property_get(this, key).map_or(0.0, |bits| f32::from_bits(bits as u32)));
    RateRange {
        minimum,
        maximum,
        preferred,
    }
}

extern "C" fn set_rate_range(this: Id, _: Sel, range: RateRange) {
    for (key, number) in RATES.into_iter().zip([range.minimum, range.maximum, range.preferred]) {
        property_set(this, key, u64::from(number.to_bits()));
    }
}

// ----- Running -----

fn start_driver() {
    let mut driver = DRIVER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *driver != 0 {
        return;
    }
    let target = runtime::alloc_instance(runtime::class_named("_UIUpdateDriver"));
    let class = runtime::class_named("CADisplayLink");
    let link = runtime::send(
        class,
        "displayLinkWithTarget:selector:",
        &[target, runtime::sel("tick:")],
    );
    counted::release(target);
    let run_loop = runtime::send(runtime::class_named("NSRunLoop"), "mainRunLoop", &[]);
    let mode = string::hand_out("kCFRunLoopCommonModes");
    runtime::send(link, "addToRunLoop:forMode:", &[run_loop, mode]);
    *driver = counted::retain(link);
}

fn frame_seconds() -> f64 {
    let screen = runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[]);
    let rate = runtime::send(screen, "maximumFramesPerSecond", &[]);
    if rate == 0 {
        1.0 / 60.0
    } else {
        1.0 / rate as f64
    }
}

fn new_info(link: Id) -> Id {
    let info = runtime::alloc_instance(runtime::class_named("UIUpdateInfo"));
    let now = run_loop::media_time();
    let frame = frame_seconds();
    property_set(info, "modelTime", now.to_bits());
    property_set(info, "deadline", (now + frame * DEADLINE_SHARE).to_bits());
    property_set(info, "presentation", (now + frame).to_bits());
    property_set(info, "immediate", u64::from(flag(link, "linkImmediate")));
    property_set(info, "lowLatency", u64::from(flag(link, "linkLowLatency")));
    counted::autorelease(info)
}

/// Whether a link's view or scene is on the screen.
fn attached(link: Id) -> bool {
    let view = property_get(link, "linkView").unwrap_or(0) as Id;
    if view != 0 {
        return window_of(view) != 0;
    }
    let (wide, _, _) = screen_points();
    wide > 0.0
}

extern "C" fn tick(_: Id, _: Sel, _display_link: Id) {
    let generation = changes::generation();
    let ready: Vec<(Id, Vec<(usize, Action)>)> = links()
        .iter_mut()
        .flatten()
        .map(|(&link, known)| (link, known))
        .filter(|(link, known)| {
            let fresh = flag(*link, "linkContinuous") || known.seen_generation != generation;
            !flag(*link, "linkDisabled") && fresh
        })
        .map(|(link, known)| {
            known.seen_generation = generation;
            (link, known.actions.clone())
        })
        .collect();
    let infos: Vec<(Id, Id, Vec<(usize, Action)>)> = ready
        .into_iter()
        .filter(|(link, _)| attached(*link))
        .map(|(link, actions)| {
            counted::retain(link);
            let info = new_info(link);
            property_set_object(link, "linkInfo", info);
            (link, info, actions)
        })
        .collect();
    if infos.is_empty() {
        return;
    }
    for phase in 0..PHASES.len() {
        if phase == COMMITTED_PHASE {
            runtime::send(runtime::class_named("CATransaction"), "flush", &[]);
        }
        let low = (FIRST_LOW_LATENCY..=LAST_LOW_LATENCY).contains(&phase);
        for (link, info, actions) in &infos {
            if low && !flag(*link, "linkLowLatency") {
                continue;
            }
            property_set(*info, "inLowLatency", u64::from(low));
            for &(wanted, action) in actions {
                if wanted == phase {
                    run(action, *link, *info);
                }
            }
        }
    }
    for (link, _, _) in infos {
        property_set_object(link, "linkInfo", 0);
        counted::release(link);
    }
}

fn run(action: Action, link: Id, info: Id) {
    match action {
        Action::Block(block) => {
            // SAFETY: the handler takes the link and the information.
            let call: extern "C" fn(Id, Id, Id) =
                unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
            call(block, link, info);
        }
        Action::Target(target, selector) => {
            if let Some(found) = runtime::imp_for(target, selector) {
                // SAFETY: the action takes the link and the information, or fewer of them.
                let call: extern "C" fn(Id, Sel, Id, Id) = unsafe { std::mem::transmute(found) };
                call(target, selector, link, info);
            }
        }
    }
}

// ----- The information -----

extern "C" fn current_info(this: Id, _: Sel) -> Id {
    property_get(this, "linkInfo").unwrap_or(0) as Id
}

fn info_of(match_key: &'static str, holder: Id) -> Id {
    let found = links().iter().flatten().map(|(&link, _)| link).find(|&link| {
        property_get(link, match_key) == Some(holder as u64) && property_get(link, "linkInfo").unwrap_or(0) != 0
    });
    found.map_or_else(|| new_info(0), |link| current_info(link, 0))
}

extern "C" fn info_for_view(_: Class, _: Sel, view: Id) -> Id {
    info_of("linkView", view)
}

extern "C" fn info_for_scene(_: Class, _: Sel, scene: Id) -> Id {
    info_of("linkScene", scene)
}

fn time(this: Id, key: &'static str) -> f64 {
    property_get(this, key).map_or(0.0, f64::from_bits)
}

extern "C" fn model_time(this: Id, _: Sel) -> f64 {
    time(this, "modelTime")
}

extern "C" fn deadline_time(this: Id, _: Sel) -> f64 {
    time(this, "deadline")
}

extern "C" fn presentation_time(this: Id, _: Sel) -> f64 {
    time(this, "presentation")
}

extern "C" fn expects_immediate(this: Id, _: Sel) -> bool {
    flag(this, "immediate")
}

extern "C" fn confirms_low_latency(this: Id, _: Sel) -> bool {
    flag(this, "lowLatency")
}

extern "C" fn performing_low_latency(this: Id, _: Sel) -> bool {
    flag(this, "inLowLatency")
}

fn forget(object: Id) {
    let gone = links().as_mut().and_then(|all| all.remove(&object));
    for (_, action) in gone.into_iter().flat_map(|link| link.actions) {
        match action {
            Action::Block(block) => counted::release(block),
            Action::Target(target, _) => counted::release(target),
        }
    }
}
