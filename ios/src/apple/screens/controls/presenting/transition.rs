//! One screen taking another's place: who takes part, how far it is, and what runs along with it.
//!
//! Used by `super::{context, percent, motions, showing, hiding, sheet_pulling}`. Uses `super::percent`,
//! `controls::helpers`, `screens::views`, `graphics::geometry`, `shared` and `apple_system::mach`.
//!
//! Each transition has an object that a program knows as its context and as its coordinator. Here is what the
//! object stands for; `super::context` has its methods.
//!
//! Main parts, in order: `Transition` and `Plan`, the table, `begin`, `start`, running along, being steered, and
//! `complete`.

use std::sync::{Mutex, MutexGuard};

use super::controller::NO_STYLE;
use super::percent;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{get_id, new_object, tell};
use crate::apple::screens::views::animate_here;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

pub(super) const CLASS: &str = "_UIViewControllerTransitionContext";
/// How far up a controller's parents are looked at.
const DEEPEST: usize = 64;
/// How long something runs along when nobody says how long the transition takes.
const USUAL_SECONDS: f64 = 0.35;

/// What is told once a transition is over: whether it came to its end.
pub(super) type Done = Box<dyn FnOnce(bool) + Send>;

/// Where the two views are before and after.
#[derive(Clone, Copy, Default)]
pub(super) struct Places {
    pub(super) from_start: Rect,
    pub(super) from_end: Rect,
    pub(super) to_start: Rect,
    pub(super) to_end: Rect,
}

/// Something that runs along: a view it is for (or 0), and a program's block.
#[derive(Clone, Copy)]
struct Along {
    view: Id,
    block: usize,
}

/// What a transition is to be, before it begins.
#[derive(Default)]
pub(super) struct Plan {
    /// The controller that shows one screen after the other: a presenting one, or a navigation controller.
    pub(super) owner: Id,
    pub(super) from: Id,
    pub(super) to: Id,
    /// The views that come and go; 0 for one that stays where it is.
    pub(super) from_view: Id,
    pub(super) to_view: Id,
    pub(super) container: Id,
    pub(super) style: isize,
    pub(super) places: Places,
    /// `UIViewControllerAnimatedTransitioning`, and what steers it (or 0).
    pub(super) animator: Id,
    pub(super) steering: Id,
    /// How long it takes when there is no animator to ask.
    pub(super) seconds: Option<f64>,
}

struct Transition {
    context: Id,
    plan: Plan,
    seconds: f64,
    is_running: bool,
    is_steered: bool,
    began_steered: bool,
    is_cancelled: bool,
    percent: f64,
    along: Vec<Along>,
    ends: Vec<usize>,
    /// Told when it is no longer steered, and each time that changes.
    let_go: Vec<usize>,
    changes: Vec<usize>,
    done: Option<Done>,
}

static ALL: Mutex<Vec<Transition>> = Mutex::new(Vec::new());

fn all() -> MutexGuard<'static, Vec<Transition>> {
    ALL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Reads or changes a transition that isn't over; no game code may run in `action`.
fn with<Answer>(context: Id, action: impl FnOnce(&mut Transition) -> Answer) -> Option<Answer> {
    all().iter_mut().find(|entry| entry.context == context).map(action)
}

/// Calls a program's block with one object.
pub(super) fn call_with(block: usize, argument: Id) {
    // SAFETY: a block a program gave us, held by us, that takes one object.
    unsafe {
        let invoke: extern "C" fn(usize, Id) = std::mem::transmute((*(block as *const BlockHeader)).invoke);
        invoke(block, argument);
    }
}

fn copy_of(block: usize) -> usize {
    mach::block_copy(block as *mut _) as usize
}

fn call_and_release(blocks: Vec<usize>, context: Id) {
    for block in blocks {
        call_with(block, context);
        mach::block_release(block as *mut _);
    }
}

// ----- Beginning -----

fn held(plan: &Plan) -> [Id; 8] {
    [
        plan.owner,
        plan.from,
        plan.to,
        plan.from_view,
        plan.to_view,
        plan.container,
        plan.animator,
        plan.steering,
    ]
}

/// Writes a transition down, so that a program finds its coordinator. It moves with `start`.
pub(super) fn begin(plan: Plan, done: Done) -> Id {
    let context = new_object(CLASS);
    held(&plan).into_iter().for_each(|object| _ = counted::retain(object));
    let seconds = if plan.animator == 0 {
        plan.seconds.unwrap_or(USUAL_SECONDS)
    } else {
        seconds_of(plan.animator, context)
    };
    let began_steered = plan.steering != 0 && percent::wants_to_begin(plan.steering);
    all().push(Transition {
        context,
        plan,
        seconds,
        is_running: false,
        is_steered: began_steered,
        began_steered,
        is_cancelled: false,
        percent: 0.0,
        along: Vec::new(),
        ends: Vec::new(),
        let_go: Vec::new(),
        changes: Vec::new(),
        done: Some(done),
    });
    context
}

fn seconds_of(animator: Id, context: Id) -> f64 {
    let selector = runtime::sel("transitionDuration:");
    let Some(found) = runtime::imp_to_tell(animator, selector) else {
        return 0.0;
    };
    // SAFETY: Apple's protocol gives this method that shape.
    let function: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(found) };
    function(animator, selector, context).max(0.0)
}

/// Sets what belongs to a transition that is known only after it began.
pub(super) fn change_plan(context: Id, change: impl FnOnce(&mut Plan)) {
    let before = with(context, |entry| {
        let before = held(&entry.plan);
        change(&mut entry.plan);
        for object in held(&entry.plan) {
            counted::retain(object);
        }
        before
    });
    // Outside the table: letting go may end an object that asks for its transition.
    before.into_iter().flatten().for_each(counted::release);
}

/// Lets a transition move: by its animator, or by what steers it.
pub(super) fn start(context: Id) {
    let Some((animator, steering, seconds)) = with(context, |entry| {
        entry.seconds = if entry.plan.animator == 0 {
            entry.seconds
        } else {
            seconds_of(entry.plan.animator, context)
        };
        (entry.plan.animator, entry.plan.steering, entry.seconds)
    }) else {
        return;
    };
    counted::autorelease(counted::retain(context));
    if steering != 0 {
        runtime::send(steering, "startInteractiveTransition:", &[context]);
    } else if animator != 0 {
        runtime::send(animator, "animateTransition:", &[context]);
    }
    let along = with(context, |entry| {
        entry.is_running = true;
        std::mem::take(&mut entry.along)
    });
    run_along(context, along.unwrap_or_default(), seconds);
}

/// The coordinator of a change that is moved elsewhere, from one controller to another.
pub(in crate::apple::screens) fn accompany(owner: Id, between: (Id, Id), container: Id, seconds: f64) -> Id {
    let plan = Plan {
        owner,
        from: between.0,
        to: between.1,
        container,
        seconds: Some(seconds),
        ..Plan::default()
    };
    begin(plan, Box::new(|_| {}))
}

/// Runs along with such a change what programs asked for so far.
pub(in crate::apple::screens) fn go_along(context: Id) {
    start(context);
}

/// Such a change is over.
pub(in crate::apple::screens) fn over(context: Id) {
    if context != 0 {
        complete(context, true);
    }
}

// ----- Running along -----

fn run_along(context: Id, list: Vec<Along>, seconds: f64) {
    if list.is_empty() {
        return;
    }
    let steering = plan(context, |plan| plan.steering).unwrap_or(0);
    for along in &list {
        // Views elsewhere have to stand still with the rest while a finger steers.
        if along.view != 0 && steering != 0 {
            percent::also_hold(steering, layer_of(along.view));
        }
    }
    let blocks: Vec<usize> = list.iter().map(|along| along.block).collect();
    let run = || call_and_release(blocks, context);
    if seconds > 0.0 {
        animate_here(seconds, None, run, None);
    } else {
        run();
    }
}

/// Runs blocks along with a transition; false where there is none any more.
pub(super) fn run_with(context: Id, view: Id, animation: usize, completion: usize) -> bool {
    let copies = [animation, completion].map(|block| if block == 0 { 0 } else { copy_of(block) });
    let along = Along { view, block: copies[0] };
    let state = with(context, |entry| {
        if copies[1] != 0 {
            entry.ends.push(copies[1]);
        }
        if copies[0] != 0 && !entry.is_running {
            entry.along.push(along);
        }
        (entry.is_running, entry.seconds * (1.0 - entry.percent))
    });
    let Some((is_running, seconds)) = state else {
        copies
            .into_iter()
            .filter(|&block| block != 0)
            .for_each(|block| mach::block_release(block as *mut _));
        return false;
    };
    if is_running && copies[0] != 0 {
        run_along(context, vec![along], seconds);
    }
    true
}

// ----- Being steered -----

pub(super) fn tell_when_let_go(context: Id, block: usize) {
    let block = copy_of(block);
    with(context, |entry| entry.let_go.push(block));
}

pub(super) fn tell_each_change(context: Id, block: usize) {
    let block = copy_of(block);
    with(context, |entry| entry.changes.push(block));
}

pub(super) fn set_percent(context: Id, percent: f64) {
    with(context, |entry| entry.percent = percent.clamp(0.0, 1.0));
}

/// A finger takes a transition up again that ran by itself.
pub(super) fn take_up(context: Id) {
    let changes = with(context, |entry| {
        entry.is_steered = true;
        entry.changes.clone()
    });
    for block in changes.unwrap_or_default() {
        call_with(block, context);
    }
}

/// The finger is gone: the rest runs by itself, to the end or back to the start.
pub(super) fn leave_alone(context: Id, goes_back: bool) {
    let blocks = with(context, |entry| {
        if !entry.is_steered {
            return (Vec::new(), Vec::new());
        }
        (entry.is_steered, entry.is_cancelled) = (false, goes_back);
        (std::mem::take(&mut entry.let_go), entry.changes.clone())
    });
    let (let_go, changes) = blocks.unwrap_or_default();
    call_and_release(let_go, context);
    for block in changes {
        call_with(block, context);
    }
}

// ----- The end -----

/// Brings the change `owner` is in to its end at once, for the next one to begin.
pub(super) fn finish_now(owner: Id) {
    let found = all()
        .iter()
        .find(|entry| entry.done.is_some() && entry.plan.owner == owner && entry.plan.style == NO_STYLE)
        .map(|entry| entry.context);
    if let Some(context) = found {
        complete(context, true);
    }
}

/// Ends a transition, once; `is_finished` is false when everything is as it was before.
pub(super) fn complete(context: Id, is_finished: bool) {
    let found = with(context, |entry| {
        let done = entry.done.take()?;
        (entry.is_steered, entry.is_cancelled) = (false, !is_finished);
        if is_finished {
            entry.percent = 1.0;
        }
        let movers = (entry.plan.animator, entry.plan.steering);
        Some((done, movers, std::mem::take(&mut entry.along)))
    });
    let Some((done, (animator, steering), along)) = found.flatten() else {
        return;
    };
    // Nothing moved, so what was to run along does it at once.
    run_along(context, along, 0.0);
    percent::forget(steering);
    done(is_finished);
    tell(animator, "animationEnded:", &[is_finished as usize]);
    let ends = with(context, |entry| std::mem::take(&mut entry.ends));
    call_and_release(ends.unwrap_or_default(), context);
    let entry = {
        let mut list = all();
        let place = list.iter().position(|entry| entry.context == context);
        place.map(|place| list.remove(place))
    };
    if let Some(mut entry) = entry {
        let blocks = [&mut entry.let_go, &mut entry.changes, &mut entry.ends];
        for block in blocks.into_iter().flat_map(std::mem::take) {
            mach::block_release(block as *mut _);
        }
        let container = std::mem::take(&mut entry.plan.container);
        over_ones().push(entry);
        counted::autorelease(container);
        counted::autorelease(context);
    }
}

/// Transitions that are over, for as long as a program keeps their context.
///
/// Apple's still tell which screens and views took part, but no container any more.
static OVER: Mutex<Vec<Transition>> = Mutex::new(Vec::new());

fn over_ones() -> MutexGuard<'static, Vec<Transition>> {
    OVER.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The context itself goes: lets go of what took part.
pub(super) fn forget(context: Id) {
    let entry = {
        let mut list = over_ones();
        let place = list.iter().position(|entry| entry.context == context);
        place.map(|place| list.remove(place))
    };
    if let Some(entry) = entry {
        held(&entry.plan).into_iter().for_each(counted::release);
    }
}

/// Reads a transition, under way or over; no game code may run in `action`.
fn read<Answer>(context: Id, action: impl FnOnce(&Transition) -> Answer) -> Option<Answer> {
    if let Some(entry) = all().iter().find(|entry| entry.context == context) {
        return Some(action(entry));
    }
    over_ones().iter().find(|entry| entry.context == context).map(action)
}

// ----- What is asked -----

pub(super) fn plan<Answer>(context: Id, tell: impl FnOnce(&Plan) -> Answer) -> Option<Answer> {
    read(context, |entry| tell(&entry.plan))
}

/// How a transition is going.
#[derive(Clone, Copy, Default)]
pub(super) struct Going {
    pub(super) is_steered: bool,
    pub(super) began_steered: bool,
    pub(super) is_cancelled: bool,
    pub(super) percent: f64,
    pub(super) seconds: f64,
}

pub(super) fn going(context: Id) -> Going {
    read(context, |entry| Going {
        is_steered: entry.is_steered,
        began_steered: entry.began_steered,
        is_cancelled: entry.is_cancelled,
        percent: entry.percent,
        seconds: entry.seconds,
    })
    .unwrap_or_default()
}

/// The transition a controller, or one of those around it, takes part in; or 0.
pub(in crate::apple::screens) fn coordinator_of(controller: Id) -> Id {
    let mut current = controller;
    for _ in 0..DEEPEST {
        if current == 0 {
            break;
        }
        let list = all();
        let found = list
            .iter()
            .rev()
            .find(|entry| [entry.plan.owner, entry.plan.from, entry.plan.to].contains(&current));
        if let Some(entry) = found {
            return entry.context;
        }
        drop(list);
        current = get_id(current, "parentController");
    }
    0
}

/// Whether a presentation or dismissal by `owner` is under way.
pub(in crate::apple::screens) fn is_busy(owner: Id) -> bool {
    all()
        .iter()
        .any(|entry| entry.done.is_some() && entry.plan.owner == owner)
}

/// Whether touches in a window have to wait: one of its transitions runs by itself.
pub(in crate::apple::screens) fn blocks_touches(window: Id) -> bool {
    let containers: Vec<Id> = all()
        .iter()
        .filter(|entry| !entry.is_steered && entry.plan.steering == 0 && entry.plan.animator != 0)
        .map(|entry| entry.plan.container)
        .collect();
    containers
        .into_iter()
        .any(|container| container != 0 && runtime::send(container, "window", &[]) == window)
}

pub(super) fn layer_of(view: Id) -> Id {
    if view == 0 {
        0
    } else {
        runtime::send(view, "layer", &[])
    }
}

/// The bounds of a view.
pub(super) fn room_in(view: Id) -> Rect {
    ask(view, "bounds")
}
