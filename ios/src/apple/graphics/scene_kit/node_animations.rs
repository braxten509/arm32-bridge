//! Core Animation's animations on 3D scenes: on nodes, and on their materials, lights and cameras.
//!
//! A node keeps its own values while it is animated, as on an iPhone; only drawing and `presentationNode` see the
//! moving ones (`presenting`). Other objects get the moving values written into them and their own back at the end.
//!
//! Used by `super::{node, node_methods, scene_animation, scene_view, scene_queries}` and `super::register`. Uses
//! `super::{node, node_hierarchy, node_values, scene_animation, transaction}`,
//! `crate::apple::graphics::animation`, `crate::apple::core_data`, `crate::apple::shared` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the table of playing animations, `presenting` and `presentation_of`, `step`, animations
//! made by a transaction (`changing`), and the Objective-C methods.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::held_nodes;
use super::node::{with_node, with_node_mut, NodeState};
use super::scene_animation::{self, tell_events, tell_started, tell_stopped};
use super::transaction;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::animation::{
    boxed_value, program_of, read_value, stored_number, Animated, Program, ProgramKind, Property, Timing, Value,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// How long an animation lasts that doesn't say.
const DEFAULT_SECONDS: f64 = 0.25;
/// Marks an object that has animations. It goes when the object does, so a new one at its place is not taken for it.
const MARK: &str = "scnAnimated";
/// The node that stands for how an animated node looks right now.
const PRESENTATION: &str = "scnPresentation";

static PLAYING: Mutex<Vec<Playing>> = Mutex::new(Vec::new());
/// How many are in `PLAYING`: scenes without animations look no further.
static COUNT: AtomicUsize = AtomicUsize::new(0);
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);
/// Nodes whose stand-in the game may be holding.
static PRESENTED: Mutex<Vec<Id>> = Mutex::new(Vec::new());

thread_local! {
    /// How the animated nodes look, while something on this thread asks for that.
    static SHOWN: RefCell<HashMap<Id, NodeState>> = RefCell::new(HashMap::new());
}

/// One animation on one object.
struct Playing {
    serial: u64,
    target: Id,
    key: Option<String>,
    /// Our copy of the game's animation, or 0 for one a transaction made.
    animation: Id,
    /// The game's `SCNAnimationPlayer`, or 0.
    player: Id,
    program: Program,
    /// The property a transaction animates here: setting it again replaces this animation.
    made_for: Option<&'static str>,
    /// Its own time, from 0 at its start.
    time: f64,
    speed: f64,
    /// Whether this animation is paused: pose, events and completion all share the same frozen clock.
    paused: bool,
    seen: bool,
    started: bool,
    ended: bool,
    /// What an object that is not a node had before, by key path.
    own_values: Vec<(String, Value)>,
}

fn playing() -> MutexGuard<'static, Vec<Playing>> {
    PLAYING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Takes the matching animations out, giving objects their own values back.
fn take_out(matches: impl Fn(&Playing) -> bool) -> Vec<Playing> {
    let taken = take(matches);
    for entry in &taken {
        if property_get(entry.target, MARK).is_some() && !is_material(entry.target) {
            for (path, value) in &entry.own_values {
                write_path(entry.target, path, *value);
            }
        }
    }
    taken
}

fn take(matches: impl Fn(&Playing) -> bool) -> Vec<Playing> {
    if COUNT.load(Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    let mut list = playing();
    let (taken, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut *list).into_iter().partition(|entry| matches(entry));
    *list = kept;
    COUNT.store(list.len(), Ordering::Relaxed);
    taken
}

fn let_go(entry: Playing) {
    if entry.animation != 0 {
        counted::release(entry.animation);
    }
    if entry.player != 0 {
        counted::release(entry.player);
    }
}

/// Drops everything of an object that is going away.
pub(super) fn forget(object: Id) {
    take(|entry| entry.target == object).into_iter().for_each(let_go);
}

fn is_playing(serial: u64) -> bool {
    playing().iter().any(|entry| entry.serial == serial)
}

impl Playing {
    fn stopped_by_player(&self) -> bool {
        self.player != 0 && scene_animation::is_stopped(self.player)
    }

    fn rate(&self) -> f64 {
        let player = if self.player == 0 {
            1.0
        } else {
            scene_animation::player_rate(self.player)
        };
        self.speed * player
    }

    fn show(&self, state: &mut impl Animated) {
        if self.seen && !self.stopped_by_player() {
            self.program.apply(self.time, state, true);
        }
    }
}

/// The animated key-path values currently shown for `material`, leaving the model untouched.
pub(super) fn material_values(material: Id) -> Vec<(String, Value)> {
    if material == 0 || COUNT.load(Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    let list = playing();
    let mut values: Vec<(String, Value)> = Vec::new();
    for entry in list
        .iter()
        .filter(|entry| entry.target == material && !entry.own_values.is_empty())
    {
        let mut current = OwnValues(entry.own_values.clone());
        entry.show(&mut current);
        for (path, value) in current.0 {
            if let Some((_, slot)) = values.iter_mut().find(|(name, _)| *name == path) {
                *slot = value;
            } else {
                values.push((path, value));
            }
        }
    }
    values
}

/// How `node` looks right now, or `None` when nothing moves it.
fn moved_state(list: &[Playing], node: Id) -> Option<NodeState> {
    let mut state = None;
    for entry in list.iter().filter(|entry| entry.target == node) {
        entry.show(state.get_or_insert_with(|| with_node(node, Clone::clone)));
    }
    state
}

/// The moving look of `node`, while `presenting` runs on this thread.
pub(super) fn shown(node: Id) -> Option<NodeState> {
    SHOWN.with(|shown| shown.borrow().get(&node).cloned())
}

/// Runs `look` with every node looking as its animations and constraints have it at this moment.
pub(super) fn presenting<Answer>(look: impl FnOnce() -> Answer) -> Answer {
    let nothing_moves = COUNT.load(Ordering::Relaxed) == 0 && !held_nodes::any();
    if nothing_moves || SHOWN.with(|shown| !shown.borrow().is_empty()) {
        return look();
    }
    let mut states = animated_states();
    held_nodes::add_held(&mut states);
    show_while(states, look)
}

/// How every animated node looks at this moment.
pub(super) fn animated_states() -> HashMap<Id, NodeState> {
    if COUNT.load(Ordering::Relaxed) == 0 {
        return HashMap::new();
    }
    let list = playing();
    let mut targets: Vec<Id> = list.iter().map(|entry| entry.target).collect();
    targets.sort_unstable();
    targets.dedup();
    targets
        .into_iter()
        .filter(|&target| is_node(target))
        .filter_map(|target| Some((target, moved_state(&list, target)?)))
        .collect()
}

/// Has one more node look like `state` for the rest of the `show_while` running on this thread.
pub(super) fn show_also(node: Id, state: NodeState) {
    SHOWN.with(|shown| shown.borrow_mut().insert(node, state));
}

/// Runs `look` with these nodes looking like this.
pub(super) fn show_while<Answer>(states: HashMap<Id, NodeState>, look: impl FnOnce() -> Answer) -> Answer {
    // The game's code may ask for another picture in the middle of one.
    let before = SHOWN.with(|shown| shown.replace(states));
    let answer = look();
    SHOWN.with(|shown| *shown.borrow_mut() = before);
    answer
}

fn is_node(object: Id) -> bool {
    property_get(object, MARK) == Some(1)
}

/// `presentationNode`: the node itself, or a stand-in with the moving values once something moved it.
pub(super) fn presentation_of(node: Id) -> Id {
    let existing = property_get(node, PRESENTATION).unwrap_or(0) as Id;
    if existing != 0 {
        refresh_presentation(node, existing);
        return existing;
    }
    if !is_moved(node) {
        return node;
    }
    let stand_in = runtime::send(runtime::class_named("SCNNode"), "node", &[]);
    property_set_object(node, PRESENTATION, stand_in);
    PRESENTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(node);
    refresh_presentation(node, stand_in);
    stand_in
}

/// Whether an animation or a constraint moves `node` or something it hangs on.
fn is_moved(node: Id) -> bool {
    if COUNT.load(Ordering::Relaxed) == 0 && !held_nodes::any() {
        return false;
    }
    let targets: Vec<Id> = playing().iter().map(|entry| entry.target).collect();
    let mut current = node;
    while current != 0 {
        if targets.contains(&current) || held_nodes::is_held(current) {
            return true;
        }
        current = with_node(current, |state| state.parent);
    }
    false
}

fn refresh_presentation(node: Id, stand_in: Id) {
    let mut state = shown(node).unwrap_or_else(|| {
        let moved = moved_state(&playing(), node);
        let mut state = moved.unwrap_or_else(|| with_node(node, Clone::clone));
        held_nodes::hold(node, &mut state);
        state
    });
    if state.parent != 0 {
        state.parent = presentation_of(state.parent);
    }
    with_node_mut(stand_in, |kept| *kept = state);
}

/// Moves the animations of `nodes`, and those on other objects, on by `seconds`, and tells the game what began or ended.
pub(super) fn step(nodes: &[Id], seconds: f64) {
    if COUNT.load(Ordering::Relaxed) > 0 {
        step_all(nodes, seconds);
    }
    refresh_presentations();
}

/// Has every stand-in look as its node does now.
pub(super) fn refresh_presentations() {
    let presented = PRESENTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let (alive, gone): (Vec<Id>, Vec<Id>) = presented
        .into_iter()
        .partition(|&node| property_get(node, PRESENTATION).is_some_and(|stand_in| stand_in != 0));
    if !gone.is_empty() {
        PRESENTED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|node| !gone.contains(node));
    }
    for node in alive {
        refresh_presentation(node, property_get(node, PRESENTATION).unwrap_or(0) as Id);
    }
}

fn step_all(nodes: &[Id], seconds: f64) {
    // The game's code runs only once the table is free again.
    let (mut started, mut ended, mut passed, mut writes) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for entry in playing().iter_mut() {
        let place = property_get(entry.target, MARK);
        if place == Some(1) && !nodes.contains(&entry.target) || entry.paused || entry.stopped_by_player() {
            continue;
        }
        let before = entry.time;
        if entry.seen {
            entry.time += seconds * entry.rate();
        }
        let first = !std::mem::replace(&mut entry.seen, true);
        let state = entry.program.timing.state(entry.time);
        if state.started && !std::mem::replace(&mut entry.started, true) {
            started.push((entry.serial, entry.animation, entry.target));
        }
        if entry.animation != 0 {
            let laps = |time: f64| entry.program.timing.laps_done(time);
            let from = if first { -1.0 } else { laps(before) };
            // Kept while the game's code runs, which may take the animation away.
            counted::retain(entry.animation);
            passed.push((entry.serial, entry.animation, entry.target, from, laps(entry.time)));
        }
        if state.ended && !std::mem::replace(&mut entry.ended, true) {
            ended.push((entry.serial, entry.animation, entry.target, entry.program.removed));
        }
        if !entry.own_values.is_empty() && place.is_some() && !is_material(entry.target) {
            let mut values = OwnValues(entry.own_values.clone());
            entry.show(&mut values);
            writes.extend(values.0.into_iter().map(|(path, value)| (entry.target, path, value)));
        }
    }
    for (target, path, value) in writes {
        write_path(target, &path, value);
    }
    for (serial, animation, target) in started {
        if is_playing(serial) {
            tell_started(animation, target);
        }
    }
    let told: Vec<Id> = passed.iter().map(|&(_, animation, ..)| animation).collect();
    for (serial, animation, target, from, to) in passed {
        if is_playing(serial) {
            tell_events(animation, target, from, to);
        }
    }
    for (serial, animation, target, removed) in ended {
        if !is_playing(serial) {
            continue;
        }
        // Taken out first, so that the game may add another one under the same key when it hears of the end.
        let taken = if removed {
            take_out(|entry| entry.serial == serial)
        } else {
            Vec::new()
        };
        tell_stopped(animation, target, true);
        taken.into_iter().for_each(let_go);
    }
    told.into_iter().for_each(counted::release);
}

/// The animated values of an object that is not a node.
struct OwnValues(Vec<(String, Value)>);

impl Animated for OwnValues {
    fn value(&self, path: &str) -> Option<Value> {
        self.0.iter().find(|(name, _)| name == path).map(|(_, value)| *value)
    }

    fn set_value(&mut self, path: &str, value: Value) {
        if let Some((_, kept)) = self.0.iter_mut().find(|(name, _)| name == path) {
            *kept = value;
        }
    }
}

/// Finds the object and the last name of a key path, if every step on the way exists.
fn end_of_path(target: Id, path: &str) -> Option<(Id, String)> {
    let mut object = target;
    let mut names = path.split('.').peekable();
    loop {
        let name = names.next()?;
        if names.peek().is_none() {
            let mut letters = name.chars();
            let first = letters.next()?.to_ascii_uppercase();
            let setter = format!("set{first}{}:", letters.as_str());
            return runtime::responds(object, &setter).then(|| (object, name.to_string()));
        }
        if !runtime::responds(object, name) {
            return None;
        }
        object = runtime::send(object, name, &[]);
        if object == 0 {
            return None;
        }
    }
}

fn read_path(target: Id, path: &str) -> Option<Value> {
    let (object, name) = end_of_path(target, path)?;
    read_value(runtime::send(object, "valueForKey:", &[string::make(&name)]))
}

fn write_path(target: Id, path: &str, value: Value) {
    if let Some((object, name)) = end_of_path(target, path) {
        runtime::send(object, "setValue:forKey:", &[boxed_value(value), string::make(&name)]);
    }
}

/// The key paths a program changes.
fn paths_of(program: &Program, found: &mut Vec<String>) {
    match &program.kind {
        ProgramKind::Group(children) => children.iter().for_each(|child| paths_of(child, found)),
        ProgramKind::Property(property) => found.push(property.key.clone()),
    }
}

fn own_values_of(target: Id, node: bool, program: &Program) -> Vec<(String, Value)> {
    let mut paths = Vec::new();
    paths_of(program, &mut paths);
    let state = node.then(NodeState::default);
    paths
        .into_iter()
        .filter(|path| state.as_ref().is_none_or(|state| state.value(path).is_none()))
        .filter_map(|path| {
            let value = read_path(target, &path);
            if value.is_none() {
                crate::log!("SceneKit: the animated key path {path} is not known, so it does not move");
            }
            Some((path, value?))
        })
        .collect()
}

fn add_entry(entry: Playing) {
    let mut list = playing();
    list.push(entry);
    COUNT.store(list.len(), Ordering::Relaxed);
}

/// Starts `animation` (a `CAAnimation` or an `SCNAnimation`) on `target`, replacing the one with the same key.
fn add(target: Id, animation: Id, key: Option<String>, player: Id) {
    let core = scene_animation::core_of(animation);
    if core == 0 {
        return;
    }
    if key.is_some() {
        remove(|entry| entry.target == target && entry.key == key);
    }
    let copy = runtime::send(core, "copy", &[]);
    let mut program = program_of(copy, DEFAULT_SECONDS);
    // Its own clock starts at 0. A start that the game set is a moment of the system's clock.
    let begin = std::mem::take(&mut program.timing.begin);
    let time = if begin == 0.0 {
        -stored_number(copy, "startDelay", 0.0)
    } else {
        run_loop::media_time() - begin
    };
    let node = layers_node(target);
    property_set(target, MARK, if node { 1 } else { 2 });
    let own_values = own_values_of(target, node, &program);
    add_entry(Playing {
        serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
        target,
        key,
        animation: copy,
        player: if player == 0 { 0 } else { counted::retain(player) },
        program,
        made_for: None,
        time,
        speed: 1.0,
        paused: false,
        seen: false,
        started: false,
        ended: false,
        own_values,
    });
}

fn layers_node(object: Id) -> bool {
    crate::apple::graphics::layers::is_kind(object, "SCNNode")
}

fn is_material(object: Id) -> bool {
    crate::apple::graphics::layers::is_kind(object, "SCNMaterial")
}

/// Ends the matching animations, telling the game that they did not finish.
fn remove(matches: impl Fn(&Playing) -> bool) {
    for entry in take_out(matches) {
        if entry.started && !entry.ended {
            tell_stopped(entry.animation, entry.target, false);
        }
        let_go(entry);
    }
}

/// Starts a player's animations again from their beginning.
pub(super) fn restart(player: Id) {
    for entry in playing().iter_mut().filter(|entry| entry.player == player) {
        (entry.time, entry.seen, entry.started, entry.ended) = (0.0, false, false, false);
    }
}

/// Changes `node`'s property `key` with `change`. Inside a transaction it glides there from how it looks now.
pub(super) fn changing(node: Id, key: &'static str, change: impl FnOnce()) {
    // A node that hangs nowhere is not on the screen, so there is nothing to glide from.
    let glide = transaction::glide().filter(|_| node != 0 && with_node(node, |state| state.parent != 0));
    let Some((duration, curve)) = glide else {
        change();
        if COUNT.load(Ordering::Relaxed) > 0 {
            remove(|entry| entry.target == node && entry.made_for == Some(key));
        }
        return;
    };
    let from = moved_state(&playing(), node)
        .unwrap_or_else(|| with_node(node, Clone::clone))
        .value(key);
    change();
    let to = with_node(node, |state| state.value(key));
    remove(|entry| entry.target == node && entry.made_for == Some(key));
    if from == to {
        return;
    }
    property_set(node, MARK, 1);
    let property = Property {
        key: key.to_string(),
        from: from.map(|from| nearer_turn(key, from, to)),
        to,
        ..Property::default()
    };
    add_entry(Playing {
        serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
        target: node,
        key: None,
        animation: 0,
        player: 0,
        program: Program {
            timing: Timing {
                duration,
                ..Timing::default()
            },
            removed: true,
            curve,
            kind: ProgramKind::Property(property),
            committed: None,
        },
        made_for: Some(key),
        time: 0.0,
        speed: 1.0,
        paused: false,
        seen: false,
        started: false,
        ended: false,
        own_values: Vec::new(),
    });
}

/// The same turn is two quaternions; from the nearer one the node turns the short way.
fn nearer_turn(key: &str, from: Value, to: Option<Value>) -> Value {
    match (key, from, to) {
        ("orientation", Value::Vector4(start), Some(Value::Vector4(end)))
            if start.iter().zip(end).map(|(one, other)| one * other).sum::<f64>() < 0.0 =>
        {
            Value::Vector4(start.map(|number| -number))
        }
        _ => from,
    }
}

/// Gives a class the methods of Apple's `SCNAnimatable`.
pub(super) fn register_methods(class: Class) {
    methods(
        class,
        &[
            ("addAnimation:forKey:", add_animation as usize),
            ("addAnimationPlayer:forKey:", add_animation_player as usize),
            ("removeAnimationForKey:", remove_animation as usize),
            ("removeAnimationForKey:fadeOutDuration:", remove_animation as usize),
            ("removeAnimationForKey:blendOutDuration:", remove_animation as usize),
            ("removeAllAnimations", remove_all_animations as usize),
            (
                "removeAllAnimationsWithBlendOutDuration:",
                remove_all_animations as usize,
            ),
            ("animationKeys", animation_keys as usize),
            ("animationForKey:", animation_for_key as usize),
            ("animationPlayerForKey:", animation_player_for_key as usize),
            ("pauseAnimationForKey:", pause_animation as usize),
            ("resumeAnimationForKey:", resume_animation as usize),
            ("isAnimationForKeyPaused:", is_animation_paused as usize),
            ("setSpeed:forAnimationKey:", set_animation_speed as usize),
        ],
    );
}

fn key_text(key: Id) -> Option<String> {
    (key != 0).then(|| string::get(key))
}

/// Looks at, or changes, the animation of `target` under `key`.
///
/// One added without a key is not found by asking for none.
fn with_keyed<Answer>(target: Id, key: Id, work: impl FnOnce(&mut Playing) -> Answer) -> Option<Answer> {
    let key = Some(key_text(key)?);
    playing()
        .iter_mut()
        .find(|entry| entry.target == target && entry.made_for.is_none() && entry.key == key)
        .map(work)
}

extern "C" fn add_animation(this: Id, _: Sel, animation: Id, key: Id) {
    add(this, animation, key_text(key), 0);
}

extern "C" fn add_animation_player(this: Id, _: Sel, player: Id, key: Id) {
    add(this, scene_animation::animation_of(player), key_text(key), player);
}

extern "C" fn remove_animation(this: Id, _: Sel, key: Id) {
    let key = key_text(key);
    if key.is_some() {
        remove(|entry| entry.target == this && entry.made_for.is_none() && entry.key == key);
    }
}

extern "C" fn remove_all_animations(this: Id, _: Sel) {
    remove(|entry| entry.target == this);
}

extern "C" fn animation_keys(this: Id, _: Sel) -> Id {
    let keys: Vec<String> = playing()
        .iter()
        .filter(|entry| entry.target == this)
        .filter_map(|entry| entry.key.clone())
        .collect();
    let keys: Vec<Id> = keys.iter().map(|key| string::hand_out(key)).collect();
    collections::array_from(&keys)
}

extern "C" fn animation_for_key(this: Id, _: Sel, key: Id) -> Id {
    with_keyed(this, key, |entry| entry.animation).unwrap_or(0)
}

extern "C" fn animation_player_for_key(this: Id, _: Sel, key: Id) -> Id {
    let Some((animation, player)) = with_keyed(this, key, |entry| (entry.animation, entry.player)) else {
        return 0;
    };
    if player != 0 {
        return player;
    }
    let player = scene_animation::player_for(animation);
    with_keyed(this, key, |entry| entry.player = counted::retain(player));
    player
}

extern "C" fn pause_animation(this: Id, _: Sel, key: Id) {
    with_keyed(this, key, |entry| entry.paused = true);
}

extern "C" fn resume_animation(this: Id, _: Sel, key: Id) {
    with_keyed(this, key, |entry| entry.paused = false);
}

extern "C" fn is_animation_paused(this: Id, _: Sel, key: Id) -> bool {
    with_keyed(this, key, |entry| entry.paused).unwrap_or(false)
}

extern "C" fn set_animation_speed(this: Id, _: Sel, speed: f64, key: Id) {
    with_keyed(this, key, |entry| entry.speed = speed);
}
