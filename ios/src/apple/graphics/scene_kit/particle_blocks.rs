//! A game's own code on the particles of a 3D scene.
//!
//! It is given by `handleEvent:forProperties:withBlock:` and `addModifierForProperties:atStage:withBlock:`.
//!
//! Used by `super::particles`. Uses `super::{math, particles}`, `crate::apple::core_data::{collections, string}` and
//! `crate::apple_system::mach`.
//!
//! A block gets one list of numbers for each property it asked for: single ones four bytes apart, vectors sixteen,
//! with `Position` and `Angle` sharing one sixteen-byte packed slot `[x, y, z, angle]`. What it writes there goes
//! back into the particles.
//!
//! Main parts, in order: `Moment`, the blocks of each system, running event and stage blocks, and one property's numbers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::math::ScnVector3;
use super::particles::Particle;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Bytes per floating-point number in a property column.
const FLOAT_BYTES: usize = 4;

/// When a block runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Moment {
    /// `SCNParticleEvent`.
    Birth,
    Death,
    Collision,
    /// `SCNParticleModifierStage`.
    BeforeMoving,
    AfterMoving,
    BeforeBumping,
    AfterBumping,
}

impl Moment {
    fn of_event(number: isize) -> Option<Self> {
        [Self::Birth, Self::Death, Self::Collision]
            .get(usize::try_from(number).ok()?)
            .copied()
    }

    fn of_stage(number: isize) -> Option<Self> {
        let stages = [
            Self::BeforeMoving,
            Self::AfterMoving,
            Self::BeforeBumping,
            Self::AfterBumping,
        ];
        stages.get(usize::try_from(number).ok()?).copied()
    }

    fn is_event(self) -> bool {
        matches!(self, Self::Birth | Self::Death | Self::Collision)
    }
}

struct GameBlock {
    moment: Moment,
    properties: Vec<String>,
    /// Copied; given back with this.
    block: usize,
}

#[derive(Clone, Copy)]
enum ColumnSlot {
    Position,
    Angle,
    Other(usize),
}

/// Packed buffers handed to a particle callback, sharing one `[x, y, z, angle]` buffer between `Position` and `Angle`.
struct Columns {
    position_angle: Vec<f32>,
    has_position: bool,
    has_angle: bool,
    others: Vec<(Property, Vec<f32>)>,
    slots: Vec<ColumnSlot>,
}

impl Drop for GameBlock {
    fn drop(&mut self) {
        block_release(self.block as *mut BlockHeader);
    }
}

type Known = HashMap<Id, Vec<Arc<GameBlock>>>;
type EventBlock = extern "C" fn(usize, *mut *mut f32, *mut usize, *mut u32, isize);
type ModifierBlock = extern "C" fn(usize, *mut *mut f32, *mut usize, isize, isize, f32);

static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
/// Whether any system ever had one.
static ANY: AtomicBool = AtomicBool::new(false);

fn known() -> MutexGuard<'static, Option<Known>> {
    KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    methods(
        runtime::class_named("SCNParticleSystem"),
        &[
            ("handleEvent:forProperties:withBlock:", handle_event as usize),
            ("addModifierForProperties:atStage:withBlock:", add_modifier as usize),
            ("removeModifiersOfStage:", remove_modifiers as usize),
            ("removeAllModifiers", remove_all_modifiers as usize),
        ],
    );
}

pub(super) fn forget(object: Id) {
    if ANY.load(Ordering::Relaxed) {
        let gone = known().as_mut().and_then(|known| known.remove(&object));
        // Outside the lock: the blocks may hold on to other systems.
        drop(gone);
    }
}

/// Whether this system has any blocks.
pub(super) fn any_of(system: Id) -> bool {
    let has = |known: &Known| known.get(&system).is_some_and(|blocks| !blocks.is_empty());
    ANY.load(Ordering::Relaxed) && known().as_ref().is_some_and(has)
}

/// Runs every event block registered for `moment`, passing `particles` and the affected `indices`.
pub(super) fn run_event(system: Id, moment: Moment, particles: &mut [Particle], indices: &[u32]) {
    if particles.is_empty() || indices.is_empty() {
        return;
    }
    for block in blocks_for(system, moment) {
        let invoke = unsafe { (*(block.block as *const BlockHeader)).invoke };
        if invoke == 0 {
            continue;
        }
        let mut columns = gather_columns(&block.properties, particles);
        let (mut starts, mut steps) = columns.pointers_and_strides();
        let mut places: Vec<u32> = indices.to_vec();
        let call: EventBlock = unsafe { std::mem::transmute(invoke) };
        call(
            block.block,
            starts.as_mut_ptr(),
            steps.as_mut_ptr(),
            places.as_mut_ptr(),
            places.len() as isize,
        );
        columns.write_back(particles, indices.iter().map(|&index| index as usize));
    }
}

/// Runs every stage modifier block registered for `moment` over `start..end`, including an empty range `0..0`.
pub(super) fn run_stage(
    system: Id,
    moment: Moment,
    particles: &mut [Particle],
    start: usize,
    end: usize,
    seconds: f32,
) {
    let blocks = blocks_for(system, moment);
    if blocks.is_empty() {
        return;
    }
    for block in blocks {
        let invoke = unsafe { (*(block.block as *const BlockHeader)).invoke };
        if invoke == 0 {
            continue;
        }
        let mut columns = gather_columns(&block.properties, particles);
        let (mut starts, mut steps) = columns.pointers_and_strides();
        let call: ModifierBlock = unsafe { std::mem::transmute(invoke) };
        call(
            block.block,
            starts.as_mut_ptr(),
            steps.as_mut_ptr(),
            start as isize,
            end as isize,
            seconds,
        );
        columns.write_back(particles, start..end.min(particles.len()));
    }
}

fn blocks_for(system: Id, moment: Moment) -> Vec<Arc<GameBlock>> {
    let known = known();
    let own = known.as_ref().and_then(|known| known.get(&system));
    own.into_iter()
        .flatten()
        .filter(|block| block.moment == moment)
        .cloned()
        .collect()
}

fn gather_columns(properties: &[String], particles: &[Particle]) -> Columns {
    let mut has_position = false;
    let mut has_angle = false;
    let mut others = Vec::new();
    let mut slots = Vec::with_capacity(properties.len());
    let count = particles.len().max(1);
    for name in properties {
        match Property::named(name) {
            Property::Position => {
                has_position = true;
                slots.push(ColumnSlot::Position);
            }
            Property::Angle => {
                has_angle = true;
                slots.push(ColumnSlot::Angle);
            }
            property => {
                let width = property.width();
                let mut numbers = Vec::with_capacity(count * width);
                if particles.is_empty() {
                    numbers.resize(width, 0.0);
                } else {
                    for particle in particles {
                        numbers.extend_from_slice(&property.read(particle)[..width]);
                    }
                }
                slots.push(ColumnSlot::Other(others.len()));
                others.push((property, numbers));
            }
        }
    }
    let mut position_angle = Vec::new();
    if has_position || has_angle {
        position_angle.reserve(count * 4);
        if particles.is_empty() {
            position_angle.resize(4, 0.0);
        } else {
            for particle in particles {
                position_angle.extend_from_slice(&[particle.at.x, particle.at.y, particle.at.z, particle.angle]);
            }
        }
    }
    Columns {
        position_angle,
        has_position,
        has_angle,
        others,
        slots,
    }
}

impl Columns {
    fn pointers_and_strides(&mut self) -> (Vec<*mut f32>, Vec<usize>) {
        let packed_base = self.position_angle.as_mut_ptr();
        let mut starts = Vec::with_capacity(self.slots.len());
        let mut steps = Vec::with_capacity(self.slots.len());
        for &slot in &self.slots {
            match slot {
                ColumnSlot::Position => {
                    starts.push(packed_base);
                    steps.push(4 * FLOAT_BYTES);
                }
                ColumnSlot::Angle => {
                    starts.push(unsafe { packed_base.add(3) });
                    steps.push(4 * FLOAT_BYTES);
                }
                ColumnSlot::Other(index) => {
                    let (property, numbers) = &mut self.others[index];
                    starts.push(numbers.as_mut_ptr());
                    steps.push(property.width() * FLOAT_BYTES);
                }
            }
        }
        (starts, steps)
    }

    fn write_back(&self, particles: &mut [Particle], indices: impl Iterator<Item = usize>) {
        for slot in indices {
            let Some(particle) = particles.get_mut(slot) else {
                continue;
            };
            if self.has_position || self.has_angle {
                let offset = slot * 4;
                if self.has_position {
                    particle.at = ScnVector3 {
                        x: self.position_angle[offset],
                        y: self.position_angle[offset + 1],
                        z: self.position_angle[offset + 2],
                    };
                }
                if self.has_angle {
                    particle.angle = self.position_angle[offset + 3];
                }
            }
            for (property, numbers) in &self.others {
                let width = property.width();
                let offset = slot * width;
                property.write(particle, &numbers[offset..offset + width]);
            }
        }
    }
}

fn add(system: Id, moment: Option<Moment>, properties: Id, block: usize) {
    let Some(moment) = moment.filter(|_| block != 0) else {
        return;
    };
    let block = GameBlock {
        moment,
        properties: collections::array_items(properties)
            .into_iter()
            .map(string::get)
            .collect(),
        block: block_copy(block as *mut BlockHeader) as usize,
    };
    ANY.store(true, Ordering::Relaxed);
    let mut known = known();
    let blocks = known.get_or_insert_with(HashMap::new).entry(system).or_default();
    blocks.push(Arc::new(block));
}

fn remove(system: Id, is_gone: impl Fn(Moment) -> bool) {
    let mut gone = Vec::new();
    if let Some(blocks) = known().as_mut().and_then(|known| known.get_mut(&system)) {
        let all = std::mem::take(blocks);
        (gone, *blocks) = all.into_iter().partition(|block| is_gone(block.moment));
    }
    drop(gone);
}

extern "C" fn handle_event(this: Id, _: Sel, event: isize, properties: Id, block: usize) {
    let moment = Moment::of_event(event);
    if block == 0 {
        if let Some(moment) = moment {
            remove(this, |known| known == moment);
        }
        return;
    }
    add(this, moment, properties, block);
}

extern "C" fn add_modifier(this: Id, _: Sel, properties: Id, stage: isize, block: usize) {
    add(this, Moment::of_stage(stage), properties, block);
}

extern "C" fn remove_modifiers(this: Id, _: Sel, stage: isize) {
    if let Some(stage) = Moment::of_stage(stage) {
        remove(this, |moment| moment == stage);
    }
}

extern "C" fn remove_all_modifiers(this: Id, _: Sel) {
    remove(this, |moment| !moment.is_event());
}

// ----- One property -----

#[derive(Clone, Copy)]
enum Property {
    Position,
    Velocity,
    RotationAxis,
    Color,
    ContactPoint,
    ContactNormal,
    Angle,
    Spin,
    Life,
    Opacity,
    Size,
    Frame,
    FrameRate,
    Bounce,
    Charge,
    Friction,
    Unknown,
}

impl Property {
    fn named(name: &str) -> Self {
        match name {
            "Position" => Self::Position,
            "Velocity" => Self::Velocity,
            "RotationAxis" => Self::RotationAxis,
            "Color" => Self::Color,
            "ContactPoint" => Self::ContactPoint,
            "ContactNormal" => Self::ContactNormal,
            "Angle" => Self::Angle,
            "AngularVelocity" => Self::Spin,
            "Life" => Self::Life,
            "Opacity" => Self::Opacity,
            "Size" => Self::Size,
            "Frame" => Self::Frame,
            "FrameRate" => Self::FrameRate,
            "Bounce" => Self::Bounce,
            "Charge" => Self::Charge,
            "Friction" => Self::Friction,
            _ => Self::Unknown,
        }
    }

    /// How many numbers it has, with what fills them up to sixteen bytes.
    fn width(self) -> usize {
        match self {
            Self::Position
            | Self::Velocity
            | Self::RotationAxis
            | Self::Color
            | Self::ContactPoint
            | Self::ContactNormal => 4,
            _ => 1,
        }
    }

    fn read(self, particle: &Particle) -> [f32; 4] {
        let vector = |vector: ScnVector3| [vector.x, vector.y, vector.z, 0.0];
        let one = |number: f32| [number, 0.0, 0.0, 0.0];
        match self {
            Self::Position => vector(particle.at),
            Self::Velocity => vector(particle.velocity),
            // They always face the camera.
            Self::RotationAxis => [0.0, 0.0, 1.0, 0.0],
            Self::Color => particle.color,
            Self::ContactPoint => particle.touch.map_or([0.0; 4], |touch| vector(touch.point)),
            Self::ContactNormal => particle.touch.map_or([0.0; 4], |touch| vector(touch.normal)),
            Self::Angle => one(particle.angle),
            Self::Spin => one(particle.spin),
            Self::Life => one(particle.life),
            Self::Opacity => one(particle.opacity),
            Self::Size => one(particle.size),
            Self::Frame => one(particle.frame),
            Self::FrameRate => one(particle.frame_rate),
            Self::Bounce => one(particle.bounce),
            Self::Charge => one(particle.charge),
            Self::Friction => one(particle.friction),
            Self::Unknown => [0.0; 4],
        }
    }

    fn write(self, particle: &mut Particle, numbers: &[f32]) {
        let one = numbers[0];
        let vector = || ScnVector3 {
            x: numbers[0],
            y: numbers[1],
            z: numbers[2],
        };
        match self {
            Self::Position => particle.at = vector(),
            Self::Velocity => particle.velocity = vector(),
            Self::Color => particle.color.copy_from_slice(numbers),
            Self::RotationAxis | Self::ContactPoint | Self::ContactNormal | Self::Unknown => {}
            Self::Angle => particle.angle = one,
            Self::Spin => particle.spin = one,
            Self::Life => particle.life = one,
            Self::Opacity => particle.opacity = one,
            Self::Size => particle.size = one,
            Self::Frame => particle.frame = one,
            Self::FrameRate => particle.frame_rate = one,
            Self::Bounce => particle.bounce = one,
            Self::Charge => particle.charge = one,
            Self::Friction => particle.friction = one,
        }
    }
}
