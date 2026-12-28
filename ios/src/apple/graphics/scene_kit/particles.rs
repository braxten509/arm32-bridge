//! The particles of a 3D scene.
//!
//! Born from `SCNParticleSystem`s, moved every frame, and drawn as little squares that face the camera.
//!
//! Used by `super::{register, scene_view, renderer}`. Uses `super::{math, node, particle_births,
//! particle_blocks, particle_settings, particle_touches, scene}`, `crate::apple::core_data::collections`,
//! `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the running systems, how one steps on, `step`, `clouds`, and the methods of nodes and scenes.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::math::{matrix4_make_translation, matrix4_transform_point, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY};
use super::node::{node_world_matrix, with_node};
use super::particle_births::{emit_from_all, Emitter};
use super::particle_blocks::{self, Moment};
use super::particle_settings::{self, real, settings_of, Settings};
use super::particle_squares::{cloud_of, Cloud, View};
use super::particle_touches::{self, around_of, bounce_all, compact_dead, move_and_pull, walls_of, Around, Touch};
use super::scene::ensure_scene_children;
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

/// Most child systems that parents in one scene may keep running at once.
const MOST_SPAWNED: usize = 64;
/// Most active emitters one spawned child system may hold at once.
const MOST_EMITTERS: usize = 512;
/// Fixed first substep used when a frame step splits into two substeps.
const FIRST_SUBSTEP: f64 = 1.0 / 60.0;
/// Frame delta at or above which one frame splits into `1/60` plus the remainder: one and a half ticks, as measured.
const SPLIT_THRESHOLD: f64 = 1.5 / 60.0 - 1e-6;
/// Fixed step size used during warm-up.
const WARMING_STEP: f64 = 1.0 / 60.0;
const MOST_WARMING: f64 = 20.0;

pub(super) struct Particle {
    pub(super) at: ScnVector3,
    pub(super) velocity: ScnVector3,
    /// Remaining life in seconds; dies when at or below zero.
    pub(super) life: f32,
    /// Starting life in seconds, for property controllers over life.
    pub(super) initial_life: f32,
    pub(super) angle: f32,
    pub(super) spin: f32,
    pub(super) size: f32,
    pub(super) color: [f32; 4],
    pub(super) opacity: f32,
    pub(super) frame: f32,
    pub(super) frame_rate: f32,
    pub(super) bounce: f32,
    pub(super) friction: f32,
    pub(super) mass: f32,
    pub(super) charge: f32,
    /// What it last bumped into; kept across later steps.
    pub(super) touch: Option<Touch>,
}

impl Particle {
    /// Whether its time is over; a life that is no number counts as over.
    pub(super) fn is_dead(&self) -> bool {
        self.life.is_nan() || self.life <= 0.0
    }
}

/// Where a running system stands.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    Node(Id),
    /// In the scene with this root node.
    Fixed(Id, ScnMatrix4),
}

/// How a running system was started.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SpawnKind {
    Direct,
    Dying,
    Collision,
    Living,
}

pub(super) struct Running {
    owner: u64,
    parent: u64,
    kind: SpawnKind,
    /// Last known scene root, kept so removed systems can finish dying in their scene.
    root: Id,
    last_place: ScnMatrix4,
    /// Held.
    pub(super) system: Id,
    pub(super) particles: Vec<Particle>,
    emitters: Vec<Emitter>,
    warmed: bool,
    stalled: bool,
}

/// Where particles died, bumped into something, or lived during a frame.
#[derive(Default)]
struct Ends {
    died: Vec<ScnVector3>,
    bumped: Vec<ScnVector3>,
    living: Vec<ScnVector3>,
}

/// Systems a game ends, by where they stand and what they are.
#[derive(Clone, Copy)]
enum Which {
    /// All of a node, or of a scene with this root node, that is gone.
    Of(Id),
    /// Those of a node, or only the one given.
    OnNode(Id, Option<Id>),
    /// Those a game put into the scene with this root node, or only the one given.
    InScene(Id, Option<Id>),
}

/// Removals and resets requested while entries are temporarily out of `RUNNING`.
struct Pending {
    depth: usize,
    ended: Vec<Which>,
    reset: Vec<Id>,
}

/// While this lives, entries are out of the table, and whatever ends or resets is recorded for them.
struct Away;

static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());
/// How many there are: a scene without any looks no further.
static COUNT: AtomicUsize = AtomicUsize::new(0);
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
static AWAY: Mutex<Pending> = Mutex::new(Pending {
    depth: 0,
    ended: Vec::new(),
    reset: Vec::new(),
});

// ----- Public entry points -----

/// Moves the particles of the scene with this root node.
pub(super) fn step(root: Id, world: Id, seconds: f64) {
    if COUNT.load(Ordering::Relaxed) == 0 || root == 0 || !seconds.is_finite() || seconds < 0.0 {
        return;
    }
    // Out of the table meanwhile, as reading the settings asks other objects.
    let _away = Away::new();
    let (mut own, others): (Vec<Running>, Vec<Running>) = std::mem::take(&mut *running())
        .into_iter()
        .partition(|entry| entry.current_root() == root);
    running().extend(others);
    let around = around_of(root, world);
    let mut spawned_count = own.iter().filter(|entry| entry.is_spawned()).count();
    let mut started: Vec<Running> = Vec::new();
    let initial_count = own.len();
    for index in 0..initial_count {
        own[index].refresh_anchor();
        let settings = settings_of(own[index].system);
        let _held = settings.hold();
        let speed = safe_speed(settings.speed);
        own[index].stalled = speed <= 0.0;
        if !own[index].warmed {
            own[index].warmed = true;
            let warming = real(own[index].system, "warmupDuration", 0.0);
            let warming = if warming.is_finite() {
                warming.clamp(0.0, MOST_WARMING)
            } else {
                0.0
            };
            let steps = (warming / WARMING_STEP).round() as usize;
            let mut discarded = Ends::default();
            for _ in 0..steps {
                own[index].step_part(&settings, &around, WARMING_STEP as f32, &mut discarded);
            }
        }
        let parent_owner = own[index].owner;
        let parent_system = own[index].system;
        let ends = own[index].step_frame(&settings, &around, seconds, speed);
        own[index].sync_emitters();
        let children = [
            (SpawnKind::Dying, settings.after, ends.died),
            (SpawnKind::Collision, settings.at_bumps, ends.bumped),
            (SpawnKind::Living, settings.along, ends.living),
        ];
        for (kind, child_system, places) in children {
            if child_system == 0 || child_system == parent_system || places.is_empty() {
                continue;
            }
            queue_child_emitters(
                &mut own,
                &mut started,
                &mut spawned_count,
                (root, parent_owner, kind, child_system),
                places,
            );
        }
    }
    own.extend(started);
    let (mut dropped, kept) = apply_pending(own);
    let live_parents: Vec<u64> = kept
        .iter()
        .filter(|entry| {
            !entry.is_spawned() && !(entry.emitters.is_empty() && (entry.particles.is_empty() || entry.stalled))
        })
        .map(|entry| entry.owner)
        .collect();
    let (finished, survivors): (Vec<Running>, Vec<Running>) = kept.into_iter().partition(|entry| {
        (entry.emitters.is_empty() && (entry.particles.is_empty() || entry.stalled))
            || (entry.is_spawned() && entry.stalled && !live_parents.contains(&entry.parent))
    });
    dropped.extend(finished);
    let mut all = running();
    all.extend(survivors);
    COUNT.store(all.len(), Ordering::Relaxed);
    drop(all);
    drop(dropped);
}

/// What is seen of the particles below this root node.
pub(super) fn clouds(root: Id, view: View) -> Vec<Cloud> {
    if COUNT.load(Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    // Out of the table meanwhile: making a picture can let go of objects, which looks at the table.
    let _away = Away::new();
    let own = std::mem::take(&mut *running());
    let clouds = own
        .iter()
        .filter(|entry| entry.current_root() == root && !entry.particles.is_empty())
        .filter_map(|entry| cloud_of(entry, view))
        .collect();
    let (gone, kept) = apply_pending(own);
    let mut all = running();
    let added = std::mem::replace(&mut *all, kept);
    all.extend(added);
    COUNT.store(all.len(), Ordering::Relaxed);
    drop(all);
    drop(gone);
    clouds
}

pub(super) fn register(registry: &mut Registry) {
    particle_settings::register(registry);
    particle_blocks::register();
    methods(
        runtime::class_named("SCNNode"),
        &[
            ("addParticleSystem:", node_add as usize),
            ("removeParticleSystem:", node_remove as usize),
            ("removeAllParticleSystems", node_remove_all as usize),
            ("particleSystems", node_systems as usize),
        ],
    );
    methods(
        runtime::class_named("SCNScene"),
        &[
            ("addParticleSystem:withTransform:", scene_add as usize),
            ("removeParticleSystem:", scene_remove as usize),
            ("removeAllParticleSystems", scene_remove_all as usize),
            ("particleSystems", scene_systems as usize),
        ],
    );
    methods(
        runtime::class_named("SCNParticleSystem"),
        &[("reset", system_reset as usize)],
    );
    runtime::on_object_finished(forget);
}

// ----- Private helpers -----

fn running() -> MutexGuard<'static, Vec<Running>> {
    RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn away() -> MutexGuard<'static, Pending> {
    AWAY.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn safe_speed(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// The topmost node above a node.
fn root_of(node: Id) -> Id {
    let mut top = node;
    loop {
        match with_node(top, |state| state.parent) {
            0 => return top,
            parent => top = parent,
        }
    }
}

impl Place {
    fn root(self) -> Id {
        match self {
            Place::Node(node) => root_of(node),
            Place::Fixed(root, _) => root,
        }
    }

    pub(super) fn matrix(self) -> ScnMatrix4 {
        match self {
            Place::Node(node) => node_world_matrix(node),
            Place::Fixed(_, matrix) => matrix,
        }
    }
}

impl Running {
    fn new(system: Id, place: Place, parent: u64, kind: SpawnKind) -> Self {
        counted::retain(system);
        let root = place.root();
        let last_place = place.matrix();
        let emitters = if kind == SpawnKind::Direct {
            vec![Emitter::new(place)]
        } else {
            Vec::new()
        };
        Running {
            owner: NEXT_OWNER.fetch_add(1, Ordering::Relaxed),
            parent,
            kind,
            root,
            last_place,
            system,
            particles: Vec::new(),
            emitters,
            warmed: false,
            stalled: false,
        }
    }

    fn is_spawned(&self) -> bool {
        self.kind != SpawnKind::Direct
    }

    fn current_root(&self) -> Id {
        self.emitters.first().map_or(self.root, |emitter| emitter.place.root())
    }

    fn refresh_anchor(&mut self) {
        if let Some(emitter) = self.emitters.first() {
            self.root = emitter.place.root();
            self.last_place = emitter.place.matrix();
        }
    }

    pub(super) fn place_matrix(&self) -> ScnMatrix4 {
        self.emitters
            .first()
            .map_or(self.last_place, |emitter| emitter.place.matrix())
    }

    pub(super) fn visibility(&self, of_node: impl Fn(Id) -> f64) -> f64 {
        if self.emitters.is_empty() {
            return 1.0;
        }
        let mut best = 0.0_f64;
        for emitter in &self.emitters {
            let opacity = match emitter.place {
                Place::Node(node) => of_node(node),
                Place::Fixed(..) => 1.0,
            };
            best = best.max(opacity);
        }
        best
    }

    fn reset(&mut self) {
        self.particles.clear();
        if self.is_spawned() {
            self.emitters.clear();
        } else {
            for emitter in &mut self.emitters {
                emitter.reset();
            }
        }
        self.warmed = false;
    }

    fn sync_emitters(&mut self) {
        for emitter in &mut self.emitters {
            emitter.sync_matrix();
        }
    }

    /// Steps one frame, splitting frame deltas at or above `SPLIT_THRESHOLD` before applying `speed`.
    fn step_frame(&mut self, settings: &Settings, around: &Around, seconds: f64, speed: f64) -> Ends {
        let mut ends = Ends::default();
        if seconds <= 0.0 || speed <= 0.0 {
            return ends;
        }
        if seconds >= SPLIT_THRESHOLD {
            self.step_part(settings, around, (FIRST_SUBSTEP * speed) as f32, &mut ends);
            self.step_part(settings, around, ((seconds - FIRST_SUBSTEP) * speed) as f32, &mut ends);
        } else {
            self.step_part(settings, around, (seconds * speed) as f32, &mut ends);
        }
        ends
    }

    /// Steps one substep: age and death, births, stage modifiers, integration, collisions, and living children.
    fn step_part(&mut self, settings: &Settings, around: &Around, step_seconds: f32, ends: &mut Ends) {
        let place = if settings.local {
            self.place_matrix()
        } else {
            MATRIX4_IDENTITY
        };
        let system = self.system;
        let hears = particle_blocks::any_of(system);

        // 1. Age existing particles and fire death events before compacting dead slots out.
        let mut dead_indices = Vec::new();
        for (index, particle) in self.particles.iter_mut().enumerate() {
            particle.life -= step_seconds;
            if particle.is_dead() {
                dead_indices.push(index as u32);
            }
        }
        if !dead_indices.is_empty() {
            if hears {
                particle_blocks::run_event(system, Moment::Death, &mut self.particles, &dead_indices);
            }
            compact_dead(&mut self.particles, place, &mut ends.died);
        }

        let existing = self.particles.len();

        // 2. Emit new particles from every active emitter, swap-removing finished emitters in place.
        let spawned = self.is_spawned();
        emit_from_all(
            &mut self.emitters,
            settings,
            step_seconds,
            spawned,
            system,
            hears,
            &mut self.particles,
        );

        if self.particles.is_empty() {
            return;
        }

        // 3. Stage modifiers, integration, and collisions act on `0..existing`, even when `existing == 0`.
        let stage = |moment, particles: &mut Vec<Particle>| {
            if hears {
                particle_blocks::run_stage(system, moment, particles, 0, existing, step_seconds);
            }
        };
        stage(Moment::BeforeMoving, &mut self.particles);
        let starts = move_and_pull(&mut self.particles[..existing], settings, around, step_seconds, place);
        stage(Moment::AfterMoving, &mut self.particles);
        stage(Moment::BeforeBumping, &mut self.particles);
        let walls = walls_of(settings.colliders);
        if !walls.is_empty() && existing > 0 {
            let bumped = bounce_all(
                &mut self.particles[..existing],
                &starts,
                &walls,
                step_seconds,
                settings.dies_there,
                &mut ends.bumped,
            );
            if hears && !bumped.is_empty() {
                particle_blocks::run_event(system, Moment::Collision, &mut self.particles, &bumped);
            }
        }
        stage(Moment::AfterBumping, &mut self.particles);
        if settings.along != 0 && settings.along != system {
            for particle in &self.particles[..existing] {
                ends.living.push(matrix4_transform_point(place, particle.at));
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        counted::release(self.system);
    }
}

impl Which {
    /// Applies this removal to `entry`, returning `true` when the whole entry should be dropped.
    fn apply(self, entry: &mut Running) -> bool {
        if matches!(self, Which::Of(object) if entry.current_root() == object) {
            return true;
        }
        if !entry.is_spawned() {
            match self {
                Which::Of(object) => entry.emitters.retain(|emitter| emitter.place != Place::Node(object)),
                Which::OnNode(node, system) if system.is_none_or(|wanted| wanted == entry.system) => {
                    entry.emitters.retain(|emitter| emitter.place != Place::Node(node));
                }
                Which::InScene(root, system) if system.is_none_or(|wanted| wanted == entry.system) => {
                    entry
                        .emitters
                        .retain(|emitter| !matches!(emitter.place, Place::Fixed(own, _) if own == root));
                }
                _ => {}
            }
        }
        entry.emitters.is_empty() && entry.particles.is_empty()
    }
}

impl Away {
    fn new() -> Self {
        away().depth += 1;
        Away
    }
}

impl Drop for Away {
    fn drop(&mut self) {
        let mut pending = away();
        pending.depth -= 1;
        if pending.depth == 0 {
            pending.ended.clear();
            pending.reset.clear();
        }
    }
}

/// Applies resets and removals queued while `own` was out of `RUNNING`, splitting dropped from kept entries.
fn apply_pending(own: Vec<Running>) -> (Vec<Running>, Vec<Running>) {
    let (ended, resets) = {
        let pending = away();
        (pending.ended.clone(), pending.reset.clone())
    };
    let mut dropped = Vec::new();
    let mut kept = Vec::new();
    for mut entry in own {
        if resets.contains(&entry.system) {
            entry.reset();
        }
        if ended.iter().any(|which| which.apply(&mut entry)) {
            dropped.push(entry);
        } else {
            kept.push(entry);
        }
    }
    (dropped, kept)
}

/// Appends spawned emitters onto an existing child system or creates a new one for the next frame.
fn queue_child_emitters(
    own: &mut [Running],
    started: &mut Vec<Running>,
    spawned_count: &mut usize,
    (root, parent, kind, child_system): (Id, u64, SpawnKind, Id),
    places: Vec<ScnVector3>,
) {
    let matches = |entry: &Running| entry.parent == parent && entry.kind == kind && entry.system == child_system;
    let target = if let Some(existing) = own.iter_mut().find(|entry| matches(entry)) {
        existing
    } else if let Some(pending) = started.iter_mut().find(|entry| matches(entry)) {
        pending
    } else {
        if *spawned_count >= MOST_SPAWNED {
            return;
        }
        *spawned_count += 1;
        started.push(Running::new(
            child_system,
            Place::Fixed(root, MATRIX4_IDENTITY),
            parent,
            kind,
        ));
        started.last_mut().expect("just pushed")
    };
    let room = MOST_EMITTERS.saturating_sub(target.emitters.len());
    for at in places.into_iter().take(room) {
        let matrix = matrix4_make_translation(at.x, at.y, at.z);
        target.emitters.push(Emitter::new(Place::Fixed(root, matrix)));
    }
}

fn forget(object: Id) {
    particle_settings::forget(object);
    particle_blocks::forget(object);
    particle_touches::forget_unused();
    if COUNT.load(Ordering::Relaxed) > 0 {
        take_out(Which::Of(object));
    }
}

fn add(system: Id, place: Place) {
    if system == 0 {
        return;
    }
    let root = place.root();
    let mut all = running();
    if let Some(existing) = all
        .iter_mut()
        .find(|entry| !entry.is_spawned() && entry.system == system && entry.current_root() == root)
    {
        existing.emitters.push(Emitter::new(place));
        return;
    }
    all.push(Running::new(system, place, 0, SpawnKind::Direct));
    COUNT.store(all.len(), Ordering::Relaxed);
}

fn take_out(which: Which) {
    {
        let mut pending = away();
        if pending.depth > 0 {
            pending.ended.push(which);
        }
    }
    let mut all = running();
    let mut taken = Vec::new();
    let mut kept = Vec::new();
    for mut entry in std::mem::take(&mut *all) {
        if which.apply(&mut entry) {
            taken.push(entry);
        } else {
            kept.push(entry);
        }
    }
    *all = kept;
    COUNT.store(all.len(), Ordering::Relaxed);
    drop(all);
    drop(taken);
}

fn systems(matches: impl Fn(Place) -> bool) -> Id {
    let mut list = Vec::new();
    for entry in running().iter().filter(|entry| !entry.is_spawned()) {
        for emitter in &entry.emitters {
            if matches(emitter.place) {
                list.push(entry.system);
            }
        }
    }
    counted::autorelease(collections::array_from(&list))
}

extern "C" fn node_add(this: Id, _: Sel, system: Id) {
    add(system, Place::Node(this));
}

extern "C" fn node_remove(this: Id, _: Sel, system: Id) {
    take_out(Which::OnNode(this, Some(system)));
}

extern "C" fn node_remove_all(this: Id, _: Sel) {
    take_out(Which::OnNode(this, None));
}

extern "C" fn node_systems(this: Id, _: Sel) -> Id {
    systems(|place| place == Place::Node(this))
}

extern "C" fn scene_add(this: Id, _: Sel, system: Id, matrix: ScnMatrix4) {
    add(system, Place::Fixed(ensure_scene_children(this).0, matrix));
}

extern "C" fn scene_remove(this: Id, _: Sel, system: Id) {
    let root = ensure_scene_children(this).0;
    take_out(Which::InScene(root, Some(system)));
}

extern "C" fn scene_remove_all(this: Id, _: Sel) {
    let root = ensure_scene_children(this).0;
    take_out(Which::InScene(root, None));
}

extern "C" fn scene_systems(this: Id, _: Sel) -> Id {
    let root = ensure_scene_children(this).0;
    systems(|place| matches!(place, Place::Fixed(own, _) if own == root))
}

/// Starts the system over.
extern "C" fn system_reset(this: Id, _: Sel) {
    {
        let mut pending = away();
        if pending.depth > 0 {
            pending.reset.push(this);
        }
    }
    for entry in running().iter_mut().filter(|entry| entry.system == this) {
        entry.reset();
    }
}
