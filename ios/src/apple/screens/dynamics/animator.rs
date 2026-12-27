//! `UIDynamicAnimator`: the clock that moves screen elements as their behaviors say, and what the game hears of it.
//!
//! Used by `super::{behaviors, traits}`. Uses `super::{behaviors, world}`, `crate::apple::core_data`,
//! `crate::apple::graphics`, `crate::apple::screens::controls::frame_delay`, `crate::apple::shared` and
//! `crate::apple_objects::runtime`.
//!
//! An animator goes on until everything rests, and starts again as soon as the game changes something.
//!
//! Main parts, in order: `Animator` and the table of them, `register`, `wake` and the clock, a frame's work
//! (`go_on`), what is shown and told, and the Objective-C methods.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::behaviors::{self, Behavior, Kind};
use super::fields;
use super::world::{gather, Other, Thing, Touch};
use super::{ask, INSTANCE_SIZE};
use crate::apple::core_data::{collections, run_loop};
use crate::apple::graphics::geometry::{Point, Rect, Transform, IDENTITY};
use crate::apple::graphics::layers;
use crate::apple::graphics::sprite_kit::rigid_bodies::solver::Memory;
use crate::apple::graphics::sprite_kit::Vector;
use crate::apple::screens::controls::frame_delay;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The longest frame that is followed; a longer one slows everything down.
const LONGEST_FRAME: f64 = 1.0 / 20.0;
/// How long the first frame after a rest counts.
const FIRST_FRAME: f64 = 1.0 / 60.0;
const STEPS_PER_SECOND: f64 = 120.0;

#[derive(Default)]
struct Animator {
    /// The view whose points the items' places are in, or the layout it works for; held.
    reference: Id,
    layout: Id,
    /// Held.
    behaviors: Vec<Id>,
    things: Vec<Thing>,
    /// Items the game moved itself.
    moved: Vec<Id>,
    memory: Memory,
    touching: Vec<Touch>,
    running: bool,
    /// The clock will strike.
    ticking: bool,
    /// Something changed since the last frame began.
    woken: bool,
    last: Option<f64>,
    elapsed: f64,
}

type Table = Option<HashMap<Id, Animator>>;
static ANIMATORS: Mutex<Table> = Mutex::new(None);

fn table() -> MutexGuard<'static, Table> {
    ANIMATORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `action` on an animator's state. It must not send messages: the table is locked meanwhile.
fn with<Output>(animator: Id, action: impl FnOnce(&mut Animator) -> Output) -> Output {
    action(table().get_or_insert_with(HashMap::new).entry(animator).or_default())
}

pub(super) fn register() {
    let class = define_class("UIDynamicAnimator", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithReferenceView:", init_with_view as usize),
            ("initWithCollectionViewLayout:", init_with_layout as usize),
            ("referenceView", reference_view as usize),
            ("addBehavior:", add_behavior as usize),
            ("removeBehavior:", remove_behavior as usize),
            ("removeAllBehaviors", remove_all as usize),
            ("behaviors", all_behaviors as usize),
            ("isRunning", is_running as usize),
            ("running", is_running as usize),
            ("elapsedTime", elapsed as usize),
            ("itemsInRect:", items_in as usize),
            ("updateItemUsingCurrentState:", update_item as usize),
            ("layoutAttributesForCellAtIndexPath:", attributes_at as usize),
        ],
    );
    stored_settings(class, &[("delegate", Setting::Weak)]);
    // Counted, so that the clock can tell when nobody has the animator any more.
    counted::count_class(class);
    runtime::on_object_finished(forget);
}

fn forget(object: Id) {
    let gone = {
        let mut table = table();
        let Some(all) = table.as_mut().filter(|all| !all.is_empty()) else {
            return;
        };
        for animator in all.values_mut() {
            // Another item could get the same address.
            animator.things.retain(|thing| thing.item != object);
            animator.moved.retain(|&item| item != object);
            if animator.layout == object {
                animator.layout = 0;
            }
        }
        all.remove(&object)
    };
    let Some(gone) = gone else { return };
    for behavior in gone.behaviors {
        for (member, _) in behaviors::family(behavior) {
            behaviors::read(member, |state| state.animator = 0);
        }
        counted::release(behavior);
    }
    // The layout was never held.
    counted::release(gone.reference);
}

/// How fast an item moves and spins, in points and turns a second.
pub(super) fn speeds_of(animator: Id, item: Id) -> (Vector, f64) {
    let table = table();
    let things = table
        .as_ref()
        .and_then(|all| all.get(&animator))
        .map(|state| &state.things);
    let thing = things.and_then(|things| things.iter().find(|thing| thing.item == item));
    thing.map_or((Vector::default(), 0.0), Thing::speeds)
}

// ----- The clock -----

/// Something changed: nothing rests any more.
pub(super) fn wake(animator: Id) {
    let (resumes, starts) = {
        let mut table = table();
        let Some(state) = table.as_mut().and_then(|all| all.get_mut(&animator)) else {
            return;
        };
        state.things.iter_mut().for_each(Thing::wake);
        state.woken = true;
        if state.behaviors.is_empty() {
            return;
        }
        let resumes = !std::mem::replace(&mut state.running, true);
        if resumes {
            state.last = None;
        }
        (resumes, !std::mem::replace(&mut state.ticking, true))
    };
    if starts {
        next_strike(animator);
    }
    if resumes {
        tell(animator, "dynamicAnimatorWillResume:");
    }
}

fn tell(animator: Id, message: &str) {
    let delegate = runtime::send(animator, "delegate", &[]);
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, &[animator]);
    }
}

fn next_strike(animator: Id) {
    // The clock holds the animator, so it cannot be gone when it strikes.
    counted::keep(animator);
    let strike = move || {
        // Nobody else holds it: the game let it go, and with it everything stops.
        let holders = counted::count(animator).or_else(|| counted::game_count(animator));
        if holders != Some(1) {
            go_on(animator);
        }
        counted::release(animator);
    };
    run_loop::post_after(frame_delay(), Box::new(strike));
}

// ----- A frame -----

fn everything_of(animator: Id) -> Vec<(Id, Behavior)> {
    let own = with(animator, |state| state.behaviors.clone());
    let mut found: Vec<(Id, Behavior)> = Vec::new();
    for member in own.into_iter().flat_map(behaviors::family) {
        if !found.iter().any(|(known, _)| *known == member.0) {
            found.push(member);
        }
    }
    found
}

/// Asks the items that are new or that the game moved where they are, and forgets those no behavior has.
fn meet_items(animator: Id, everything: &[(Id, Behavior)]) {
    let mut items: Vec<Id> = Vec::new();
    for &item in everything.iter().flat_map(|(_, behavior)| &behavior.items) {
        if !items.contains(&item) {
            items.push(item);
        }
    }
    let (known, moved) = with(animator, |state| {
        state.things.retain(|thing| items.contains(&thing.item));
        let known: Vec<Id> = state.things.iter().map(|thing| thing.item).collect();
        (known, std::mem::take(&mut state.moved))
    });
    let asked: Vec<Thing> = items
        .into_iter()
        .filter(|item| !known.contains(item) || moved.contains(item))
        .map(Thing::of)
        .collect();
    with(animator, |state| {
        for found in asked {
            match state.things.iter_mut().find(|thing| thing.item == found.item) {
                Some(thing) => thing.moved_to(found),
                None => state.things.push(found),
            }
        }
    });
}

fn has_edges((_, behavior): &(Id, Behavior)) -> bool {
    matches!(&behavior.kind, Kind::Collision(collision) if collision.around.is_some())
}

/// Asks the program's own fields what force they want on each item, before anything moves.
fn ask_fields(animator: Id, everything: &mut [(Id, Behavior)]) {
    let asks = |(_, behavior): &(Id, Behavior)| matches!(&behavior.kind, Kind::Field(field) if field.is_asked());
    if !everything.iter().any(asks) {
        return;
    }
    let things = with(animator, |state| state.things.clone());
    for (behavior, state) in everything {
        let Behavior { kind, items, .. } = state;
        let Kind::Field(field) = kind else {
            continue;
        };
        if !field.is_asked() {
            continue;
        }
        for thing in things.iter().filter(|thing| items.contains(&thing.item)) {
            let force = fields::ask_block(*behavior, &thing.pulled(1.0 / STEPS_PER_SECOND));
            field.said.push((thing.item, force));
        }
    }
}

/// Moves everything on by a frame, shows it and tells the game.
fn go_on(animator: Id) {
    let mut everything = everything_of(animator);
    // What the game hears about stays until it was told, even when callbacks remove it meanwhile.
    let mut held: Vec<Id> = Vec::new();
    for (behavior, state) in &everything {
        held.push(*behavior);
        held.extend(&state.items);
        if let Kind::Collision(collision) = &state.kind {
            held.extend(collision.walls.iter().map(|wall| wall.name));
        }
    }
    held.iter().for_each(|&object| counted::keep(object));
    meet_items(animator, &everything);
    ask_fields(animator, &mut everything);
    everything.retain(|(behavior, _)| behaviors::read(*behavior, |state| state.animator) == animator);
    let around = match everything.iter().any(has_edges) {
        true => ask::<Rect>(reference_view(animator, 0), "bounds"),
        false => None,
    };
    let now = run_loop::media_time();
    let (things, touching, before, layout, rests) = with(animator, |state| {
        let frame = match state.last.replace(now) {
            Some(last) => (now - last).clamp(0.0, LONGEST_FRAME),
            None => FIRST_FRAME,
        };
        let steps = (frame * STEPS_PER_SECOND).round().max(1.0);
        let mut world = gather(&state.things, &everything, around);
        let touching = world.go_on(&mut state.memory, steps as usize, frame / steps, state.elapsed);
        let awake: Vec<bool> = state.things.iter().map(Thing::is_awake).collect();
        world.put_back(&mut state.things);
        state.elapsed += frame;
        state.woken = false;
        // Those that came to rest in this very frame moved before.
        let shown: Vec<Thing> = state
            .things
            .iter()
            .zip(awake)
            .filter(|(thing, awake)| *awake || thing.is_awake())
            .map(|(thing, _)| thing.clone())
            .collect();
        let rests = !state.things.iter().any(Thing::is_awake);
        (
            shown,
            touching.clone(),
            std::mem::replace(&mut state.touching, touching),
            state.layout,
            rests,
        )
    });
    show(&things, layout);
    for &(behavior, _) in &everything {
        if behaviors::read(behavior, |state| state.animator) == animator {
            behaviors::act(behavior);
        }
    }
    tell_touches(animator, &before, &touching);
    // The game may have changed something in the meantime, or taken everything away.
    let (pauses, goes_on) = with(animator, |state| {
        let changed = state.woken || state.things.iter().any(Thing::is_awake);
        let still = state.behaviors.is_empty() || rests && !changed;
        let pauses = still && std::mem::replace(&mut state.running, false);
        state.ticking = state.running;
        (pauses, state.running)
    });
    if goes_on {
        next_strike(animator);
    }
    held.into_iter().for_each(counted::release);
    if pauses {
        tell(animator, "dynamicAnimatorDidPause:");
    }
}

fn show(things: &[Thing], layout: Id) {
    for thing in things {
        layers::send_struct::<Point>(thing.item, "setCenter:", thing.center());
        if let Some(turned) = thing.turned() {
            layers::send_struct::<Transform>(thing.item, "setTransform:", turned);
        }
    }
    if layout != 0 && !things.is_empty() {
        runtime::send(layout, "invalidateLayout", &[]);
    }
}

/// Tells the collision behaviors' delegates what began and what ended to touch.
fn tell_touches(animator: Id, before: &[Touch], now: &[Touch]) {
    // Things may have gone since: only what a behavior still has is told.
    let is_there = |touch: &Touch| {
        let everything = everything_of(animator);
        let state = everything.iter().find(|(id, _)| *id == touch.behavior);
        state.is_some_and(|(_, behavior)| {
            let Kind::Collision(collision) = &behavior.kind else {
                return false;
            };
            behavior.items.contains(&touch.item)
                && match touch.other {
                    Other::Item(item) => behavior.items.contains(&item),
                    Other::Wall { key, .. } => {
                        key == collision.around_key || collision.walls.iter().any(|wall| wall.key == key)
                    }
                }
        })
    };
    let missing_in = |list: &[Touch], touch: &Touch| !list.iter().any(|known| known.is_same(touch));
    for touch in now.iter().filter(|touch| missing_in(before, touch) && is_there(touch)) {
        let (message, other) = match touch.other {
            Other::Item(item) => ("collisionBehavior:beganContactForItem:withItem:atPoint:", item),
            Other::Wall { name, .. } => (
                "collisionBehavior:beganContactForItem:withBoundaryIdentifier:atPoint:",
                name,
            ),
        };
        let Some((delegate, implementation)) = listener(touch.behavior, message) else {
            continue;
        };
        let method: extern "C" fn(Id, Sel, Id, Id, Id, Point) = unsafe { std::mem::transmute(implementation) };
        method(
            delegate,
            runtime::sel(message),
            touch.behavior,
            touch.item,
            other,
            touch.at,
        );
    }
    for touch in before.iter().filter(|touch| missing_in(now, touch) && is_there(touch)) {
        let (message, other) = match touch.other {
            Other::Item(item) => ("collisionBehavior:endedContactForItem:withItem:", item),
            Other::Wall { name, .. } => ("collisionBehavior:endedContactForItem:withBoundaryIdentifier:", name),
        };
        if let Some((delegate, _)) = listener(touch.behavior, message) {
            runtime::send(delegate, message, &[touch.behavior, touch.item, other]);
        }
    }
}

/// A collision behavior's delegate and its method, if it has one for `message`.
fn listener(behavior: Id, message: &str) -> Option<(Id, usize)> {
    let delegate = runtime::send(behavior, "collisionDelegate", &[]);
    if delegate == 0 || !runtime::responds(delegate, message) {
        return None;
    }
    let implementation = runtime::imp_to_tell(delegate, runtime::sel(message))?;
    Some((delegate, implementation as usize))
}

// ----- Methods -----

/// Begins an animator, and counts who holds it unless the game's own class does.
fn begin(this: Id) -> Id {
    let this = runtime::send(this, "init", &[]);
    if this != 0 && counted::game_count(this).is_none() {
        counted::track(this, runtime::object_finished);
    }
    this
}

extern "C" fn init_with_view(this: Id, _: Sel, view: Id) -> Id {
    let this = begin(this);
    if this != 0 {
        counted::keep(view);
        let old = with(this, |state| std::mem::replace(&mut state.reference, view));
        counted::release(old);
    }
    this
}

extern "C" fn init_with_layout(this: Id, _: Sel, layout: Id) -> Id {
    let this = begin(this);
    if this != 0 {
        // The layout holds its animator, so it isn't held back.
        with(this, |state| state.layout = layout);
    }
    this
}

extern "C" fn reference_view(this: Id, _: Sel) -> Id {
    let (view, layout) = with(this, |state| (state.reference, state.layout));
    match (view, layout) {
        (0, 0) => 0,
        (0, layout) => runtime::send(layout, "collectionView", &[]),
        (view, _) => view,
    }
}

extern "C" fn add_behavior(this: Id, _: Sel, behavior: Id) {
    if behavior == 0 {
        return;
    }
    counted::keep(behavior);
    let is_new = with(this, |state| {
        let is_new = !state.behaviors.contains(&behavior);
        if is_new {
            state.behaviors.push(behavior);
        }
        is_new
    });
    if is_new {
        behaviors::belong_to(behavior, this);
        wake(this);
    } else {
        counted::release(behavior);
    }
}

extern "C" fn remove_behavior(this: Id, _: Sel, behavior: Id) {
    let gone = with(this, |state| {
        let place = state.behaviors.iter().position(|&known| known == behavior)?;
        Some(state.behaviors.remove(place))
    });
    if let Some(gone) = gone {
        behaviors::belong_to(gone, 0);
        counted::release(gone);
        wake(this);
    }
}

extern "C" fn remove_all(this: Id, selector: Sel) {
    for behavior in with(this, |state| state.behaviors.clone()) {
        remove_behavior(this, selector, behavior);
    }
}

extern "C" fn all_behaviors(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&with(this, |state| state.behaviors.clone()))
}

extern "C" fn is_running(this: Id, _: Sel) -> bool {
    with(this, |state| state.running)
}

extern "C" fn elapsed(this: Id, _: Sel) -> f64 {
    with(this, |state| state.elapsed)
}

fn items_of(animator: Id) -> Vec<Id> {
    let mut items: Vec<Id> = Vec::new();
    for (_, behavior) in everything_of(animator) {
        for item in behavior.items {
            if !items.contains(&item) {
                items.push(item);
            }
        }
    }
    items
}

/// Where an item is: its frame, or what its middle and size make when it has none.
fn frame_of(item: Id) -> Option<Rect> {
    ask::<Rect>(item, "frame").or_else(|| {
        let middle = ask::<Point>(item, "center")?;
        let size = ask::<Rect>(item, "bounds")?.size;
        let turned = ask::<Transform>(item, "transform").unwrap_or(IDENTITY);
        let width = (size.width * turned.a).abs() + (size.height * turned.c).abs();
        let height = (size.width * turned.b).abs() + (size.height * turned.d).abs();
        let left = middle.x - width / 2.0;
        Some(Rect::new(left, middle.y - height / 2.0, width, height))
    })
}

extern "C" fn items_in(this: Id, _: Sel, wanted: Rect) -> Id {
    let wanted = wanted.standard();
    let (right, bottom) = (
        wanted.origin.x + wanted.size.width,
        wanted.origin.y + wanted.size.height,
    );
    let mut found = items_of(this);
    found.retain(|&item| {
        frame_of(item).is_some_and(|frame| {
            frame.origin.x < right
                && frame.origin.y < bottom
                && wanted.origin.x < frame.origin.x + frame.size.width
                && wanted.origin.y < frame.origin.y + frame.size.height
        })
    });
    collections::array_autoreleased(&found)
}

extern "C" fn update_item(this: Id, _: Sel, item: Id) {
    with(this, |state| {
        if !state.moved.contains(&item) {
            state.moved.push(item);
        }
    });
    wake(this);
}

extern "C" fn attributes_at(this: Id, _: Sel, path: Id) -> Id {
    let is_at = |item: &Id| {
        let own = ask::<Id>(*item, "indexPath").unwrap_or(0);
        own != 0 && runtime::send(own, "isEqual:", &[path]) & 0xFF != 0
    };
    items_of(this).into_iter().find(is_at).unwrap_or(0)
}
