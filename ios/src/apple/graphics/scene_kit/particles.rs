//! The particles of a 3D scene.
//!
//! Born from `SCNParticleSystem`s, moved every frame, and drawn as little squares that face the camera.
//!
//! Used by `super::{register, scene_view, renderer}`. Uses `super::{geometry, geometry_buffers, material, math, node,
//! particle_settings, physics_world, scene}`, `crate::apple::core_data::collections`, `crate::apple::shared` and
//! `crate::apple_objects::runtime`.
//!
//! They don't bump into things, and only a constant pull moves them, not a scene's force fields.
//!
//! Main parts, in order: the running systems, `step`, births, `draws_of`, and the methods of nodes and scenes.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::geometry::{decoded_mesh, geometry_bounds};
use super::geometry_buffers::DecodedMesh;
use super::math::{
    matrix4_make_translation, matrix4_transform_direction, matrix4_transform_point, vector3_add, vector3_cross,
    vector3_length, vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY,
    VECTOR3_ZERO,
};
use super::node::{node_world_matrix, with_node};
use super::particle_settings::{self, real, settings_of, Settings};
use super::particle_squares::{cloud_of, Cloud, View};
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

/// `SCNParticleBirthLocation` and `SCNParticleBirthDirection`.
const IN_VOLUME: isize = 1;
const AT_CORNER: isize = 2;
const ALONG_SURFACE: isize = 1;
const ANY_WAY: isize = 2;

pub(super) struct Particle {
    pub(super) at: ScnVector3,
    pub(super) velocity: ScnVector3,
    pub(super) age: f64,
    pub(super) life: f64,
    pub(super) angle: f64,
    spin: f64,
    pub(super) size: f64,
    pub(super) color: [f32; 4],
    pub(super) frame: f64,
    frame_rate: f64,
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
    over: bool,
    /// Started by a dying particle: it goes when its particles have.
    spawned: bool,
    warmed: bool,
}

static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());
/// How many there are: a scene without any looks no further.
static COUNT: AtomicUsize = AtomicUsize::new(0);

fn running() -> MutexGuard<'static, Vec<Running>> {
    RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Between 0 and 1.
fn chance() -> f64 {
    static STATE: Mutex<u64> = Mutex::new(0x9E37_79B9_7F4A_7C15);
    let mut state = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 11) as f64 / (1u64 << 53) as f64
}

/// A value and how far around it others may be.
fn varied((value, variation): (f64, f64)) -> f64 {
    value + (chance() - 0.5) * variation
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
            over: false,
            spawned,
            warmed: false,
        }
    }

    /// Goes on by `seconds`, and gives the places where particles died.
    fn step(&mut self, settings: &Settings, gravity: ScnVector3, seconds: f64) -> Vec<ScnVector3> {
        let seconds = seconds * settings.speed.max(0.0);
        let mut pull = settings.acceleration;
        if settings.falls {
            pull = vector3_add(pull, gravity);
        }
        let slower = (1.0 - settings.damping).clamp(0.0, 1.0).powf(seconds * 60.0) as f32;
        let mut died = Vec::new();
        self.particles.retain_mut(|particle| {
            particle.age += seconds;
            if particle.age >= particle.life {
                died.push(particle.at);
                return false;
            }
            particle.velocity = vector3_scale(
                vector3_add(particle.velocity, vector3_scale(pull, seconds as f32)),
                slower,
            );
            particle.at = vector3_add(particle.at, vector3_scale(particle.velocity, seconds as f32));
            particle.angle += particle.spin * seconds;
            particle.frame += particle.frame_rate * seconds;
            true
        });
        self.give_birth(settings, seconds);
        died
    }

    fn give_birth(&mut self, settings: &Settings, seconds: f64) {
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
            let nursery = Nursery::new(settings, self.place.matrix());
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

// ----- Births -----

/// Where new particles come from.
struct Nursery {
    place: ScnMatrix4,
    mesh: Option<Arc<DecodedMesh>>,
    /// The mesh's triangles, with the surface up to and with each.
    triangles: Vec<([usize; 3], f32)>,
}

impl Nursery {
    fn new(settings: &Settings, place: ScnMatrix4) -> Self {
        let place = if settings.local { MATRIX4_IDENTITY } else { place };
        let mesh = (settings.shape != 0).then(|| decoded_mesh(settings.shape));
        let mut triangles = Vec::new();
        if let Some(mesh) = mesh.as_ref().filter(|_| settings.location != AT_CORNER) {
            let mut whole = 0.0;
            for corners in mesh.element_triangles.iter().flatten() {
                let [first, second, third] = corners.map(|corner| mesh.positions[corner]);
                whole += vector3_length(vector3_cross(vector3_sub(second, first), vector3_sub(third, first)));
                triangles.push((*corners, whole));
            }
        }
        Nursery { place, mesh, triangles }
    }

    /// A place on or in the shape, and which way is out there.
    fn spot(&self, settings: &Settings) -> (ScnVector3, ScnVector3) {
        let Some(mesh) = self.mesh.as_ref().filter(|mesh| !mesh.positions.is_empty()) else {
            return (VECTOR3_ZERO, settings.direction);
        };
        let out_of = |corner: usize| mesh.normals.get(corner).copied().unwrap_or(settings.direction);
        if settings.location == AT_CORNER {
            let corner = ((chance() * mesh.positions.len() as f64) as usize).min(mesh.positions.len() - 1);
            return (mesh.positions[corner], out_of(corner));
        }
        let Some((_, whole)) = self.triangles.last() else {
            return (VECTOR3_ZERO, settings.direction);
        };
        let wanted = chance() as f32 * whole;
        let place = self.triangles.partition_point(|(_, upto)| *upto < wanted);
        let corners = self.triangles[place.min(self.triangles.len() - 1)].0;
        let (mut one, mut other) = (chance() as f32, chance() as f32);
        if one + other > 1.0 {
            (one, other) = (1.0 - one, 1.0 - other);
        }
        let mix = |parts: [ScnVector3; 3]| {
            let sides = vector3_add(vector3_scale(parts[1], one), vector3_scale(parts[2], other));
            vector3_add(vector3_scale(parts[0], 1.0 - one - other), sides)
        };
        let mut at = mix(corners.map(|corner| mesh.positions[corner]));
        if settings.location == IN_VOLUME {
            // Somewhere between the middle and the surface, no thicker in the middle.
            let bounds = geometry_bounds(settings.shape).unwrap_or_default();
            let middle = vector3_scale(vector3_add(bounds.minimum, bounds.maximum), 0.5);
            at = vector3_add(middle, vector3_scale(vector3_sub(at, middle), chance().cbrt() as f32));
        }
        (at, mix(corners.map(out_of)))
    }

    fn bear(&self, settings: &Settings) -> Particle {
        let (at, out) = self.spot(settings);
        let shaped = self.mesh.is_some();
        let way = match settings.way {
            ALONG_SURFACE if shaped => out,
            ANY_WAY if shaped => vector3_sub(any_vector(), ScnVector3 { x: 0.5, y: 0.5, z: 0.5 }),
            _ => settings.direction,
        };
        let way = spread(vector3_normalize(way), settings.spread);
        let way = vector3_normalize(matrix4_transform_direction(self.place, way));
        Particle {
            at: matrix4_transform_point(self.place, at),
            velocity: vector3_scale(way, varied(settings.velocity) as f32),
            age: 0.0,
            life: varied(settings.life).max(1e-3),
            angle: varied(settings.angle).to_radians(),
            spin: varied(settings.spin).to_radians(),
            size: varied(settings.size).max(0.0),
            color: colored(settings),
            frame: varied(settings.first_frame).max(0.0),
            frame_rate: varied(settings.frame_rate),
        }
    }
}

fn any_vector() -> ScnVector3 {
    ScnVector3 {
        x: chance() as f32,
        y: chance() as f32,
        z: chance() as f32,
    }
}

/// Two directions that stand upright on this one and each other.
fn sides_of(way: ScnVector3) -> (ScnVector3, ScnVector3) {
    let other = if way.x.abs() < 0.9 {
        ScnVector3 { x: 1.0, y: 0.0, z: 0.0 }
    } else {
        ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }
    };
    let side = vector3_normalize(vector3_cross(way, other));
    (side, vector3_cross(way, side))
}

/// A direction at most `angle` away from this one.
fn spread(way: ScnVector3, angle: f64) -> ScnVector3 {
    if angle <= 0.0 {
        return way;
    }
    let (across, up) = sides_of(way);
    let (away, around) = (angle * chance().sqrt(), chance() * std::f64::consts::TAU);
    let aside = vector3_add(
        vector3_scale(across, around.cos() as f32),
        vector3_scale(up, around.sin() as f32),
    );
    vector3_add(
        vector3_scale(way, away.cos() as f32),
        vector3_scale(aside, away.sin() as f32),
    )
}

/// The system's color with this particle's own shade.
fn colored(settings: &Settings) -> [f32; 4] {
    let by = settings.color_variation;
    let [red, green, blue, alpha] = settings.color;
    if by.x == 0.0 && by.y == 0.0 && by.z == 0.0 && by.w == 0.0 {
        return settings.color;
    }
    let shift = |amount: f32| (chance() as f32 - 0.5) * amount;
    let most = red.max(green).max(blue);
    let range = most - red.min(green).min(blue);
    let hue = match range {
        range if range <= 0.0 => 0.0,
        range if most == red => ((green - blue) / range).rem_euclid(6.0),
        range if most == green => (blue - red) / range + 2.0,
        range => (red - green) / range + 4.0,
    };
    let hue = (hue + shift(by.x) * 6.0).rem_euclid(6.0);
    let full = if most > 0.0 { range / most } else { 0.0 };
    let full = (full + shift(by.y)).clamp(0.0, 1.0);
    let bright = (most + shift(by.z)).clamp(0.0, 1.0);
    let part = |from: f32| {
        let place = (from + hue).rem_euclid(6.0);
        bright - bright * full * place.min(4.0 - place).clamp(0.0, 1.0)
    };
    [part(5.0), part(3.0), part(1.0), (alpha + shift(by.w)).clamp(0.0, 1.0)]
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
    if COUNT.load(Ordering::Relaxed) == 0 || root == 0 || seconds <= 0.0 {
        return;
    }
    // Out of the table meanwhile, as reading the settings asks other objects.
    let _away = Away::new();
    let (mut own, others): (Vec<Running>, Vec<Running>) = std::mem::take(&mut *running())
        .into_iter()
        .partition(|entry| entry.place.root() == root);
    running().extend(others);
    let gravity = gravity_of(world);
    let spawned = own.iter().filter(|entry| entry.spawned).count();
    let mut started = Vec::new();
    for entry in &mut own {
        let settings = settings_of(entry.system);
        if !entry.warmed {
            entry.warmed = true;
            let warming = real(entry.system, "warmupDuration", 0.0).clamp(0.0, MOST_WARMING);
            for _ in 0..(warming / WARMING_STEP) as usize {
                entry.step(&settings, gravity, WARMING_STEP);
            }
        }
        let died = entry.step(&settings, gravity, seconds);
        if settings.after != 0 {
            let place = if settings.local {
                entry.place.matrix()
            } else {
                MATRIX4_IDENTITY
            };
            for at in died {
                let at = matrix4_transform_point(place, at);
                started.push((settings.after, matrix4_make_translation(at.x, at.y, at.z)));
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
    for entry in gone {
        counted::release(entry.system);
    }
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
        .filter(|entry| !entry.particles.is_empty() && entry.place.root() == root)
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
    for entry in gone {
        counted::release(entry.system);
    }
    clouds
}

// ----- Methods -----

pub(super) fn register(registry: &mut Registry) {
    particle_settings::register(registry);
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
    for entry in taken {
        counted::release(entry.system);
    }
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
        entry.round = (0.0, 0.0);
        entry.due = 0.0;
        entry.over = false;
        entry.warmed = false;
    }
}
