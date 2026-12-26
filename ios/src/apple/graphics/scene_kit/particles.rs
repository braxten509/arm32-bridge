//! The particles of a 3D scene.
//!
//! Born from `SCNParticleSystem`s, moved every frame, and drawn as little squares that face the camera.
//!
//! Used by `super::{register, scene_view, renderer}`. Uses `super::{force_fields, math, node, particle_births,
//! particle_blocks, particle_settings, particle_touches, physics_world, scene}`, `crate::apple::core_data::collections`,
//! `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the running systems, how one goes on, `step`, `clouds`, and the methods of nodes and scenes.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::force_fields::{fields_among, pull_of_fields, Field, Pulled};
use super::math::{
    matrix4_make_translation, matrix4_transform_direction, matrix4_transform_point, matrix4_try_invert, vector3_add,
    vector3_scale, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY,
};
use super::node::{node_world_matrix, with_node};
use super::particle_births::{varied, Nursery};
use super::particle_blocks::{self, Moment};
use super::particle_settings::{self, real, settings_of, Settings};
use super::particle_squares::{cloud_of, Cloud, View};
use super::particle_touches::{self, walls_of, Touch, Wall};
use super::physics_world::gravity_of;
use super::scene::ensure_scene_children;
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

/// Most living particles of one system.
const MOST_PARTICLES: usize = 5000;
/// Most systems that other systems' dying particles have started.
const MOST_SPAWNED: usize = 64;
/// The longest step a warm-up is made in.
const WARMING_STEP: f64 = 1.0 / 30.0;
const MOST_WARMING: f64 = 20.0;

pub(super) struct Particle {
    pub(super) at: ScnVector3,
    pub(super) velocity: ScnVector3,
    pub(super) age: f64,
    pub(super) life: f64,
    pub(super) angle: f64,
    pub(super) spin: f64,
    pub(super) size: f64,
    pub(super) color: [f32; 4],
    pub(super) opacity: f32,
    pub(super) frame: f64,
    pub(super) frame_rate: f64,
    pub(super) bounce: f64,
    pub(super) friction: f64,
    pub(super) mass: f64,
    pub(super) charge: f64,
    /// What it bumped into in this step.
    pub(super) touch: Option<Touch>,
}

/// Where a running system stands.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    Node(Id),
    /// In the scene with this root node.
    Fixed(Id, ScnMatrix4),
}

pub(super) struct Running {
    /// Held.
    pub(super) system: Id,
    pub(super) place: Place,
    pub(super) particles: Vec<Particle>,
    /// Into the present round of emitting and resting.
    time: f64,
    /// How long this round emits, and lasts as a whole.
    round: (f64, f64),
    /// Particles due that don't make a whole one yet.
    due: f64,
    /// Which particle gives off the next one, for a trail.
    births: usize,
    over: bool,
    /// Started by a dying particle: it goes when its particles have.
    spawned: bool,
    warmed: bool,
    /// What the living particles leave behind.
    pub(super) trail: Option<Box<Running>>,
}

/// What moves the particles besides themselves.
struct Around {
    gravity: ScnVector3,
    fields: Vec<Field>,
}

/// Where particles died and bumped into something.
#[derive(Default)]
struct Ends {
    died: Vec<ScnVector3>,
    bumped: Vec<ScnVector3>,
}

static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());
/// How many there are: a scene without any looks no further.
static COUNT: AtomicUsize = AtomicUsize::new(0);

fn running() -> MutexGuard<'static, Vec<Running>> {
    RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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
    fn new(system: Id, place: Place, spawned: bool) -> Self {
        counted::retain(system);
        Running {
            system,
            place,
            particles: Vec::new(),
            time: 0.0,
            round: (0.0, 0.0),
            due: 0.0,
            births: 0,
            over: false,
            spawned,
            warmed: false,
            trail: None,
        }
    }

    /// Goes on by `seconds`, and gives the places in the world where particles died or bumped into something.
    fn step(&mut self, settings: &Settings, around: &Around, seconds: f64) -> Ends {
        let seconds = seconds * settings.speed.max(0.0);
        let place = if settings.local {
            self.place.matrix()
        } else {
            MATRIX4_IDENTITY
        };
        let system = self.system;
        let hears = particle_blocks::any_of(system);
        let tell = |moment: Moment, particles: &mut [Particle]| {
            if hears {
                particle_blocks::run(system, moment, particles, seconds);
            }
        };
        let mut ends = Ends::default();
        for particle in &mut self.particles {
            particle.age += seconds;
        }
        // A particle that ended at a wall is still there in this step, and dies in the next.
        let (mut living, mut dead) = split(std::mem::take(&mut self.particles), |particle| {
            particle.age < particle.life
        });
        tell(Moment::Death, &mut dead);
        ends.died.extend(dead.iter().map(|particle| particle.at));
        tell(Moment::BeforeMoving, &mut living);
        let starts: Vec<ScnVector3> = living.iter().map(|particle| particle.at).collect();
        for particle in &mut living {
            particle.angle += particle.spin * seconds;
            particle.frame += particle.frame_rate * seconds;
            particle.at = vector3_add(particle.at, vector3_scale(particle.velocity, seconds as f32));
        }
        self.pull(settings, around, seconds, &mut living, place);
        tell(Moment::AfterMoving, &mut living);
        tell(Moment::BeforeBumping, &mut living);
        let walls = walls_of(settings.colliders);
        bounce(&mut living, &starts, settings, &walls, place, seconds, &mut ends);
        if hears && living.iter().any(|particle| particle.touch.is_some()) {
            let (mut bumped, rest) = split(living, |particle| particle.touch.is_some());
            tell(Moment::Collision, &mut bumped);
            // A block may have ended some by taking their life.
            living = bumped;
            living.extend(rest);
        }
        tell(Moment::AfterBumping, &mut living);
        living.iter_mut().for_each(|particle| particle.touch = None);
        self.particles = living;
        let newborn = self.particles.len();
        self.give_birth(settings, seconds, self.place.matrix());
        tell(Moment::Birth, &mut self.particles[newborn..]);
        let to_world = |at: &mut ScnVector3| *at = matrix4_transform_point(place, *at);
        ends.died.iter_mut().for_each(to_world);
        self.leave_trail(settings, around, place, seconds);
        ends
    }

    /// Makes the particles faster or slower.
    fn pull(&self, settings: &Settings, around: &Around, seconds: f64, particles: &mut [Particle], place: ScnMatrix4) {
        let mut pull = settings.acceleration;
        if settings.falls {
            pull = vector3_add(pull, around.gravity);
        }
        let back = matrix4_try_invert(place).filter(|_| settings.feels_fields && !around.fields.is_empty());
        let slower = (1.0 - settings.damping * seconds).max(0.0) as f32;
        for particle in particles {
            let mut pull = pull;
            if let Some(back) = back {
                let pulled = Pulled {
                    velocity: matrix4_transform_direction(place, particle.velocity),
                    mass: particle.mass,
                    charge: particle.charge,
                    category: usize::MAX,
                };
                let more = pull_of_fields(&around.fields, &pulled, matrix4_transform_point(place, particle.at));
                pull = vector3_add(pull, matrix4_transform_direction(back, more));
            }
            let faster = vector3_add(particle.velocity, vector3_scale(pull, seconds as f32));
            particle.velocity = vector3_scale(faster, slower);
        }
    }

    /// Lets every living particle give off those of another system.
    fn leave_trail(&mut self, settings: &Settings, around: &Around, place: ScnMatrix4, seconds: f64) {
        if settings.along == 0 || settings.along == self.system {
            self.trail = None;
            return;
        }
        let trail = self
            .trail
            .get_or_insert_with(|| Box::new(Running::new(settings.along, self.place, true)));
        let own = settings_of(settings.along);
        // It emits only from the particles, never from its own place.
        trail.over = true;
        trail.trail = None;
        let quiet = Settings { along: 0, ..own };
        trail.step(&quiet, around, seconds);
        trail.due += varied(quiet.rate).max(0.0) * seconds * self.particles.len() as f64;
        let room = MOST_PARTICLES - trail.particles.len().min(MOST_PARTICLES);
        let count = (trail.due as usize).min(room);
        trail.due -= trail.due.floor();
        for number in 0..count {
            // Evenly among them, wherever the count of the last step ended.
            let from = &self.particles[(trail.births + number) % self.particles.len()];
            let at = matrix4_transform_point(place, from.at);
            let nursery = Nursery::new(&quiet, matrix4_make_translation(at.x, at.y, at.z));
            let mut born = nursery.bear(&quiet);
            if quiet.local {
                born.at = vector3_add(born.at, at);
            }
            trail.particles.push(born);
        }
        trail.births = (trail.births + count) % self.particles.len().max(1);
    }

    fn give_birth(&mut self, settings: &Settings, seconds: f64, place: ScnMatrix4) {
        if self.over {
            return;
        }
        if self.round.1 <= 0.0 {
            self.begin_round(settings);
        }
        let at_once = settings.emission.0 <= 0.0;
        if !at_once {
            let left = (self.round.0 - self.time).clamp(0.0, seconds);
            self.due += varied(settings.rate).max(0.0) * left;
        }
        self.time += seconds;
        if self.time >= self.round.1 {
            self.over = !settings.loops || self.spawned;
            if !self.over {
                self.begin_round(settings);
            }
        }
        let room = MOST_PARTICLES - self.particles.len().min(MOST_PARTICLES);
        let count = (self.due.max(0.0) as usize).min(room);
        self.due -= self.due.max(0.0).floor();
        if count > 0 {
            let nursery = Nursery::new(settings, place);
            self.particles.extend((0..count).map(|_| nursery.bear(settings)));
        }
    }

    fn begin_round(&mut self, settings: &Settings) {
        self.time = 0.0;
        let emits = varied(settings.emission).max(0.0);
        self.round = (emits, (emits + varied(settings.idle).max(0.0)).max(1e-3));
        if settings.emission.0 <= 0.0 {
            self.due += varied(settings.rate).max(0.0);
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        counted::release(self.system);
    }
}

/// Those for which this is so, and the others.
fn split(particles: Vec<Particle>, is_first: impl Fn(&Particle) -> bool) -> (Vec<Particle>, Vec<Particle>) {
    particles.into_iter().partition(is_first)
}

/// Lets the particles that moved on from `starts` bounce off the walls.
fn bounce(
    particles: &mut [Particle],
    starts: &[ScnVector3],
    settings: &Settings,
    walls: &[Wall],
    place: ScnMatrix4,
    seconds: f64,
    ends: &mut Ends,
) {
    if walls.is_empty() {
        return;
    }
    let Some(back) = matrix4_try_invert(place) else { return };
    for (particle, start) in particles.iter_mut().zip(starts) {
        particle.touch = particle_touches::bounce(particle, *start, walls, (place, back), seconds, settings.dies_there);
        ends.bumped.extend(particle.touch.map(|touch| touch.at));
    }
}

// ----- Every frame -----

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

impl Which {
    fn is(self, entry: &Running) -> bool {
        match self {
            Which::Of(object) => match entry.place {
                Place::Node(node) => node == object,
                Place::Fixed(root, _) => root == object,
            },
            Which::OnNode(node, system) => {
                entry.place == Place::Node(node) && system.is_none_or(|system| system == entry.system)
            }
            Which::InScene(root, system) => {
                is_fixed_in(entry, root) && system.is_none_or(|system| system == entry.system)
            }
        }
    }
}

/// How often the entries are out of the table right now, and what was ended since the first time.
static AWAY: Mutex<(usize, Vec<Which>)> = Mutex::new((0, Vec::new()));

fn away() -> MutexGuard<'static, (usize, Vec<Which>)> {
    AWAY.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// While this lives, entries are out of the table, and whatever ends is written down for them.
struct Away;

impl Away {
    fn new() -> Self {
        away().0 += 1;
        Away
    }
}

impl Drop for Away {
    fn drop(&mut self) {
        let mut away = away();
        away.0 -= 1;
        if away.0 == 0 {
            away.1.clear();
        }
    }
}

fn ended_meanwhile() -> Vec<Which> {
    away().1.clone()
}

/// Moves the particles of the scene with this root node.
pub(super) fn step(root: Id, world: Id, seconds: f64) {
    if COUNT.load(Ordering::Relaxed) == 0 || root == 0 || seconds < 0.0 {
        return;
    }
    // Out of the table meanwhile, as reading the settings asks other objects.
    let _away = Away::new();
    let (mut own, others): (Vec<Running>, Vec<Running>) = std::mem::take(&mut *running())
        .into_iter()
        .partition(|entry| entry.place.root() == root);
    running().extend(others);
    let around = Around {
        gravity: gravity_of(world),
        fields: fields_among(root),
    };
    let spawned = own.iter().filter(|entry| entry.spawned).count();
    let mut started = Vec::new();
    for entry in &mut own {
        let settings = settings_of(entry.system);
        if !entry.warmed {
            entry.warmed = true;
            let warming = real(entry.system, "warmupDuration", 0.0).clamp(0.0, MOST_WARMING);
            for _ in 0..(warming / WARMING_STEP) as usize {
                entry.step(&settings, &around, WARMING_STEP);
            }
        }
        let ends = entry.step(&settings, &around, seconds);
        for (system, places) in [(settings.after, ends.died), (settings.at_bumps, ends.bumped)] {
            if system != 0 {
                let there = |at: ScnVector3| (system, matrix4_make_translation(at.x, at.y, at.z));
                started.extend(places.into_iter().map(there));
            }
        }
    }
    let room = MOST_SPAWNED.saturating_sub(spawned);
    for (system, matrix) in started.into_iter().take(room) {
        own.push(Running::new(system, Place::Fixed(root, matrix), true));
    }
    let ended = ended_meanwhile();
    let (gone, kept): (Vec<Running>, Vec<Running>) = own.into_iter().partition(|entry| {
        entry.spawned && entry.over && entry.particles.is_empty() || ended.iter().any(|which| which.is(entry))
    });
    let mut all = running();
    all.extend(kept);
    COUNT.store(all.len(), Ordering::Relaxed);
    drop(all);
    drop(gone);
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
        .filter(|entry| entry.place.root() == root)
        .flat_map(|entry| [Some(entry), entry.trail.as_deref()])
        .flatten()
        .filter(|entry| !entry.particles.is_empty())
        .filter_map(|entry| cloud_of(entry, view))
        .collect();
    let ended = ended_meanwhile();
    let (gone, kept): (Vec<Running>, Vec<Running>) = own
        .into_iter()
        .partition(|entry| ended.iter().any(|which| which.is(entry)));
    let mut all = running();
    let added = std::mem::replace(&mut *all, kept);
    all.extend(added);
    COUNT.store(all.len(), Ordering::Relaxed);
    drop(all);
    drop(gone);
    clouds
}

// ----- Methods -----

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

fn forget(object: Id) {
    particle_settings::forget(object);
    particle_blocks::forget(object);
    if COUNT.load(Ordering::Relaxed) > 0 {
        take_out(Which::Of(object));
    }
}

fn add(system: Id, place: Place) {
    if system == 0 {
        return;
    }
    let entry = Running::new(system, place, false);
    let mut all = running();
    all.push(entry);
    COUNT.store(all.len(), Ordering::Relaxed);
}

fn take_out(which: Which) {
    {
        let mut away = away();
        if away.0 > 0 {
            away.1.push(which);
        }
    }
    let mut all = running();
    let (taken, kept): (Vec<Running>, Vec<Running>) =
        std::mem::take(&mut *all).into_iter().partition(|entry| which.is(entry));
    *all = kept;
    COUNT.store(all.len(), Ordering::Relaxed);
    drop(all);
    drop(taken);
}

fn systems(matches: impl Fn(&Running) -> bool) -> Id {
    let list: Vec<Id> = running()
        .iter()
        .filter(|entry| !entry.spawned && matches(entry))
        .map(|entry| entry.system)
        .collect();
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
    systems(|entry| entry.place == Place::Node(this))
}

fn is_fixed_in(entry: &Running, root: Id) -> bool {
    matches!(entry.place, Place::Fixed(own, _) if own == root)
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
    systems(|entry| is_fixed_in(entry, root))
}

/// Starts the system over.
extern "C" fn system_reset(this: Id, _: Sel) {
    for entry in running().iter_mut().filter(|entry| entry.system == this) {
        entry.particles.clear();
        entry.trail = None;
        entry.round = (0.0, 0.0);
        entry.due = 0.0;
        entry.over = false;
        entry.warmed = false;
    }
}
