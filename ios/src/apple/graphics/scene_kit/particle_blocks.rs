//! A game's own code on the particles of a 3D scene.
//!
//! It is given by `handleEvent:forProperties:withBlock:` and `addModifierForProperties:atStage:withBlock:`.
//!
//! Used by `super::particles`. Uses `super::{math, particles}`, `crate::apple::core_data::{collections, string}` and
//! `crate::apple_system::mach`.
//!
//! A block gets one list of numbers for each property it asked for: single ones four bytes apart, vectors sixteen. What
//! it writes there goes back into the particles.
//!
//! Main parts, in order: `Moment`, the blocks of each system, `run`, and one property's numbers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::math::ScnVector3;
use super::particles::Particle;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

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

impl Drop for GameBlock {
    fn drop(&mut self) {
        block_release(self.block as *mut BlockHeader);
    }
}

type Known = HashMap<Id, Vec<Arc<GameBlock>>>;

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
    if let Some(moment) = moment {
        remove(this, |known| known == moment);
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

// ----- Running them -----

/// Whether this system has any blocks.
pub(super) fn any_of(system: Id) -> bool {
    let has = |known: &Known| known.get(&system).is_some_and(|blocks| !blocks.is_empty());
    ANY.load(Ordering::Relaxed) && known().as_ref().is_some_and(has)
}

type EventBlock = extern "C" fn(usize, *mut *mut f32, *mut usize, *mut u32, isize);
type ModifierBlock = extern "C" fn(usize, *mut *mut f32, *mut usize, isize, isize, f32);

/// Lets the system's blocks for this moment change the particles.
pub(super) fn run(system: Id, moment: Moment, particles: &mut [Particle], seconds: f64) {
    if particles.is_empty() {
        return;
    }
    let blocks: Vec<Arc<GameBlock>> = {
        let known = known();
        let own = known.as_ref().and_then(|known| known.get(&system));
        let theirs = own.into_iter().flatten().filter(|block| block.moment == moment);
        theirs.cloned().collect()
    };
    for block in blocks {
        let mut columns: Vec<(Property, Vec<f32>)> = block
            .properties
            .iter()
            .map(|name| {
                let property = Property::named(name);
                let mut numbers = Vec::with_capacity(particles.len() * property.width());
                for particle in particles.iter() {
                    numbers.extend_from_slice(&property.read(particle)[..property.width()]);
                }
                (property, numbers)
            })
            .collect();
        let mut starts: Vec<*mut f32> = columns.iter_mut().map(|column| column.1.as_mut_ptr()).collect();
        let mut steps: Vec<usize> = columns.iter().map(|column| column.0.width() * 4).collect();
        let invoke = unsafe { (*(block.block as *const BlockHeader)).invoke };
        if invoke == 0 {
            continue;
        }
        let count = particles.len() as isize;
        if moment.is_event() {
            let mut places: Vec<u32> = (0..particles.len() as u32).collect();
            let call: EventBlock = unsafe { std::mem::transmute(invoke) };
            call(
                block.block,
                starts.as_mut_ptr(),
                steps.as_mut_ptr(),
                places.as_mut_ptr(),
                count,
            );
        } else {
            let call: ModifierBlock = unsafe { std::mem::transmute(invoke) };
            call(
                block.block,
                starts.as_mut_ptr(),
                steps.as_mut_ptr(),
                0,
                count,
                seconds as f32,
            );
        }
        for (property, numbers) in &columns {
            for (particle, numbers) in particles.iter_mut().zip(numbers.chunks_exact(property.width())) {
                property.write(particle, numbers);
            }
        }
    }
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
}

impl Property {
    fn named(name: &str) -> Self {
        match name {
            "Position" => Self::Position,
            "Velocity" => Self::Velocity,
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
            _ => Self::RotationAxis,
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
        let one = |number: f64| [number as f32, 0.0, 0.0, 0.0];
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
            Self::Life => one(particle.life - particle.age),
            Self::Opacity => one(f64::from(particle.opacity)),
            Self::Size => one(particle.size),
            Self::Frame => one(particle.frame),
            Self::FrameRate => one(particle.frame_rate),
            Self::Bounce => one(particle.bounce),
            Self::Charge => one(particle.charge),
            Self::Friction => one(particle.friction),
        }
    }

    fn write(self, particle: &mut Particle, numbers: &[f32]) {
        let one = f64::from(numbers[0]);
        let vector = || ScnVector3 {
            x: numbers[0],
            y: numbers[1],
            z: numbers[2],
        };
        match self {
            Self::Position => particle.at = vector(),
            Self::Velocity => particle.velocity = vector(),
            Self::Color => particle.color.copy_from_slice(numbers),
            Self::RotationAxis | Self::ContactPoint | Self::ContactNormal => {}
            Self::Angle => particle.angle = one,
            Self::Spin => particle.spin = one,
            Self::Life => particle.life = particle.age + one,
            Self::Opacity => particle.opacity = numbers[0],
            Self::Size => particle.size = one,
            Self::Frame => particle.frame = one,
            Self::FrameRate => particle.frame_rate = one,
            Self::Bounce => particle.bounce = one,
            Self::Charge => particle.charge = one,
            Self::Friction => particle.friction = one,
        }
    }
}
