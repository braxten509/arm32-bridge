//! `UIPageControlProgress` and `UIPageControlTimerProgress`: how far through its page a page control is.
//!
//! Used by `super`. Uses `controls::helpers`, `core_data`, `shared::{counted, object, properties}` and
//! `apple_objects::runtime`.
//!
//! The current dot stretches into a capsule that fills. The timer fills it over each page's time and then
//! turns to the next page, unless the delegate says not to.
//!
//! Main parts, in order: `register`, what the page control asks, the progress, and the timer.

use super::{interaction_state, redraw, DRAGGING, VALUE_CHANGED};
use crate::apple::screens::controls::helpers::{get_id, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const PROGRESS: &str = "UIPageControlProgress";
const TIMER: &str = "UIPageControlTimerProgress";
const TICK_SECONDS: f64 = 1.0 / 30.0;
const USUAL_SECONDS: f64 = 5.0;

pub(super) fn register() {
    let progress = define_class(PROGRESS, "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        progress,
        &[
            ("currentProgress", current as usize),
            ("setCurrentProgress:", set_current as usize),
            ("isProgressVisible", shown as usize),
            ("progressVisible", shown as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
        ],
    );
    let timer = define_class(TIMER, PROGRESS, OBJECT_INSTANCE_SIZE);
    methods(
        timer,
        &[
            ("initWithPreferredDuration:", init_timer as usize),
            ("preferredDuration", preferred as usize),
            ("resetsToInitialPageAfterEnd", resets as usize),
            ("setResetsToInitialPageAfterEnd:", set_resets as usize),
            ("durationForPage:", duration as usize),
            ("setDuration:forPage:", set_duration as usize),
            ("resumeTimer", resume as usize),
            ("pauseTimer", pause as usize),
            ("isRunning", running as usize),
            ("running", running as usize),
            ("gamebridgeProgressTick:", tick as usize),
        ],
    );
    methods(
        runtime::class_named("UIPageControl"),
        &[
            ("progress", control_progress as usize),
            ("setProgress:", set_control_progress as usize),
        ],
    );
}

// ----- What the page control asks -----

extern "C" fn control_progress(this: Id, _: Sel) -> Id {
    get_id(this, "progress")
}

/// The place where a progress remembers its control without keeping it alive.
fn slot(progress: Id) -> *mut Id {
    if let Some(known) = property_get(progress, "controlSlot").filter(|&known| known != 0) {
        return known as *mut Id;
    }
    // Lives as long as the program, as the weak reference it holds is cleared by the runtime.
    let made = Box::into_raw(Box::new(0 as Id));
    property_set(progress, "controlSlot", made as u64);
    made
}

extern "C" fn set_control_progress(this: Id, _: Sel, progress: Id) {
    let old = get_id(this, "progress");
    if old == progress {
        return;
    }
    if old != 0 {
        counted::store_weak(slot(old), 0);
    }
    property_set_object(this, "progress", progress);
    if progress != 0 {
        counted::store_weak(slot(progress), this);
        page_changed(this);
    }
    redraw(this);
}

pub(super) fn is_visible(control: Id) -> bool {
    get_id(control, "progress") != 0 && interaction_state(control, 0) != DRAGGING
}

/// The part of the current page that is done, from 0 to 1.
pub(super) fn fraction(control: Id) -> f64 {
    let progress = get_id(control, "progress");
    property_get(progress, "currentProgress")
        .map_or(0.0, f64::from_bits)
        .clamp(0.0, 1.0)
}

/// Starts the new page where the delegate says, or at nothing.
pub(super) fn page_changed(control: Id) {
    let progress = get_id(control, "progress");
    if progress == 0 {
        return;
    }
    let delegate = get_id(progress, "delegate");
    let selector = runtime::sel("pageControlProgress:initialProgressForPage:");
    let page = runtime::send(control, "currentPage", &[]) as isize;
    let start = match runtime::imp_to_tell(delegate, selector) {
        Some(imp) if delegate != 0 => {
            // SAFETY: the delegate's method takes the progress and a page and answers a `float`.
            let ask: extern "C" fn(Id, Sel, Id, isize) -> f32 = unsafe { std::mem::transmute(imp) };
            f64::from(ask(delegate, selector, progress, page)).clamp(0.0, 1.0)
        }
        _ => 0.0,
    };
    property_set(progress, "currentProgress", start.to_bits());
}

pub(super) fn visibility_changed(control: Id) {
    let progress = get_id(control, "progress");
    if progress != 0 {
        let delegate = get_id(progress, "delegate");
        tell(delegate, "pageControlProgressVisibilityDidChange:", &[progress]);
    }
}

// ----- The progress -----

/// The control showing a progress, held for the caller, or 0.
fn held_control(progress: Id) -> Id {
    counted::load_weak_retained(slot(progress))
}

extern "C" fn current(this: Id, _: Sel) -> f32 {
    property_get(this, "currentProgress").map_or(0.0, f64::from_bits) as f32
}

extern "C" fn set_current(this: Id, _: Sel, value: f32) {
    property_set(this, "currentProgress", f64::from(value.clamp(0.0, 1.0)).to_bits());
    let control = held_control(this);
    if control != 0 {
        redraw(control);
        counted::release(control);
    }
}

extern "C" fn shown(this: Id, _: Sel) -> bool {
    let control = held_control(this);
    if control == 0 {
        return false;
    }
    let visible = is_visible(control);
    counted::release(control);
    visible
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

// ----- The timer -----

extern "C" fn init_timer(this: Id, _: Sel, seconds: f64) -> Id {
    property_set(this, "preferredDuration", seconds.to_bits());
    this
}

extern "C" fn preferred(this: Id, _: Sel) -> f64 {
    property_get(this, "preferredDuration").map_or(USUAL_SECONDS, f64::from_bits)
}

extern "C" fn resets(this: Id, _: Sel) -> bool {
    property_get(this, "resets").is_some_and(|value| value != 0)
}

extern "C" fn set_resets(this: Id, _: Sel, value: bool) {
    property_set(this, "resets", value.into());
}

fn page_number(page: isize) -> Id {
    let class = runtime::class_named("NSNumber");
    runtime::send(class, "numberWithInteger:", &[page as usize])
}

extern "C" fn duration(this: Id, selector: Sel, page: isize) -> f64 {
    let durations = get_id(this, "durations");
    let own = match durations {
        0 => 0,
        durations => runtime::send(durations, "objectForKey:", &[page_number(page)]),
    };
    match own {
        0 => preferred(this, selector),
        number => crate::apple::shared::asking::ask(number, "doubleValue"),
    }
}

extern "C" fn set_duration(this: Id, _: Sel, seconds: f64, page: isize) {
    let mut durations = get_id(this, "durations");
    if durations == 0 {
        let class = runtime::class_named("NSMutableDictionary");
        durations = runtime::send(class, "dictionary", &[]);
        property_set_object(this, "durations", durations);
    }
    let class = runtime::class_named("NSNumber");
    let selector = runtime::sel("numberWithDouble:");
    if let Some(imp) = runtime::imp_for(class, selector) {
        // SAFETY: `+[NSNumber numberWithDouble:]`.
        let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(imp) };
        let made = make(class, selector, seconds);
        runtime::send(durations, "setObject:forKey:", &[made, page_number(page)]);
    }
}

extern "C" fn running(this: Id, _: Sel) -> bool {
    get_id(this, "timer") != 0
}

extern "C" fn resume(this: Id, _: Sel) {
    if get_id(this, "timer") != 0 {
        return;
    }
    let class = runtime::class_named("NSTimer");
    let selector = runtime::sel("scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:");
    if let Some(imp) = runtime::imp_for(class, selector) {
        // SAFETY: `+[NSTimer scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:]`.
        let make: extern "C" fn(Id, Sel, f64, Id, Sel, Id, bool) -> Id = unsafe { std::mem::transmute(imp) };
        let tick = runtime::sel("gamebridgeProgressTick:");
        let timer = make(class, selector, TICK_SECONDS, this, tick, 0, true);
        property_set_object(this, "timer", timer);
    }
}

extern "C" fn pause(this: Id, _: Sel) {
    let timer = get_id(this, "timer");
    if timer != 0 {
        runtime::send(timer, "invalidate", &[]);
        property_set_object(this, "timer", 0);
    }
}

extern "C" fn tick(this: Id, selector: Sel, _timer: Id) {
    let control = held_control(this);
    if control == 0 {
        return pause(this, selector);
    }
    // The finger holds the timer still while it drags.
    if interaction_state(control, 0) != DRAGGING {
        advance(this, control);
    }
    counted::release(control);
}

fn advance(timer: Id, control: Id) {
    let page = runtime::send(control, "currentPage", &[]) as isize;
    let count = runtime::send(control, "numberOfPages", &[]) as isize;
    let seconds = duration(timer, 0, page).max(TICK_SECONDS);
    let done = property_get(timer, "currentProgress").map_or(0.0, f64::from_bits) + TICK_SECONDS / seconds;
    if done < 1.0 {
        property_set(timer, "currentProgress", done.to_bits());
        return redraw(control);
    }
    let next = if page + 1 < count {
        page + 1
    } else if resets(timer, 0) {
        0
    } else {
        property_set(timer, "currentProgress", 1.0f64.to_bits());
        redraw(control);
        return pause(timer, 0);
    };
    let delegate = get_id(timer, "delegate");
    let message = "pageControlTimerProgress:shouldAdvanceToPage:";
    let allowed = tell(delegate, message, &[timer, next as usize]).is_none_or(|answer| answer & 0xFF != 0);
    if allowed {
        runtime::send(control, "setCurrentPage:", &[next as usize]);
        runtime::send(control, "sendActionsForControlEvents:", &[VALUE_CHANGED]);
    } else {
        property_set(timer, "currentProgress", 1.0f64.to_bits());
        redraw(control);
    }
}
