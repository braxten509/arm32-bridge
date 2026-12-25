//! The particles of a `CAEmitterLayer`: where they start, how they move, and when they end.
//!
//! Used by `super::emitter_layer`. Uses `crate::apple::shared::counted` to hold their pictures.
//!
//! A particle's place at any time follows from how it started, so the coming frames can be told at once.
//! A layer first shown at a late time of its own starts full, as on an iPhone: one that should start
//! empty gets its `beginTime`.
//!
//! Main parts, in order: `Cell`, `Source` and `Form` (what the game set), `Swarm` with its births and
//! ends, and `Drawn`.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// The most particles of a layer at a time.
const MOST_PARTICLES: usize = 800;
/// The longest step, in seconds; a first show makes up for at most so many steps.
const LONGEST_STEP: f64 = 1.0 / 30.0;
const MOST_STEPS: f64 = 300.0;

/// A number and how widely it varies around that.
type Varied = (f64, f64);

/// What a `CAEmitterCell` says.
pub(super) struct Cell {
    pub(super) key: Id,
    /// Particles in a second.
    pub(super) rate: f64,
    pub(super) begin: f64,
    pub(super) duration: f64,
    pub(super) life: Varied,
    /// Out of the plane, and in it.
    pub(super) tilt: f64,
    pub(super) angle: Varied,
    pub(super) speed: Varied,
    pub(super) pull: [f64; 2],
    pub(super) scale: Varied,
    pub(super) growth: f64,
    pub(super) spin: Varied,
    pub(super) color: [f64; 4],
    pub(super) color_range: [f64; 4],
    pub(super) color_speed: [f64; 4],
    /// Its picture, and that one's size in points.
    pub(super) picture: Id,
    pub(super) size: (f64, f64),
    /// The cells each of its particles gives off itself.
    pub(super) inside: Vec<Cell>,
}

/// What the layer says: its numbers multiply those of its cells.
pub(super) struct Source {
    pub(super) cells: Vec<Cell>,
    pub(super) rate: f64,
    pub(super) life: f64,
    pub(super) speed: f64,
    pub(super) scale: f64,
    pub(super) spin: f64,
    pub(super) place: [f64; 2],
    pub(super) size: [f64; 2],
    pub(super) form: Form,
    pub(super) newest_below: bool,
}

/// Where in the emitter's shape particles start.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Form {
    Point,
    Line { ends: bool },
    Box { edge: Edge },
    Round { edge: Edge },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Edge {
    Corners,
    Outline,
    Inside,
}

impl Form {
    pub(super) fn named(shape: &str, mode: &str) -> Form {
        let edge = match mode {
            "points" => Edge::Corners,
            "outline" => Edge::Outline,
            _ => Edge::Inside,
        };
        match shape {
            "line" => Form::Line {
                ends: edge == Edge::Corners,
            },
            "rectangle" | "cuboid" => Form::Box { edge },
            "circle" | "sphere" => Form::Round { edge },
            _ => Form::Point,
        }
    }
}

/// One particle as it started.
struct Particle {
    /// The cell it came from, and how to find that again.
    path: Vec<Id>,
    born: f64,
    ends: f64,
    place: [f64; 2],
    velocity: [f64; 2],
    pull: [f64; 2],
    scale: f64,
    growth: f64,
    spin: f64,
    color: [f64; 4],
    color_speed: [f64; 4],
    picture: Id,
    size: (f64, f64),
    /// The part of the next particle each inner cell has made already.
    due: HashMap<Id, f64>,
}

/// How a particle looks at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    pub picture: Id,
    /// Its middle, in the layer's points.
    pub place: [f64; 2],
    pub size: (f64, f64),
    pub angle: f64,
    /// By which its picture is multiplied; the last one is how solid it is.
    pub color: [f64; 4],
}

/// The particles of one layer.
pub(super) struct Swarm {
    particles: Vec<Particle>,
    time: Option<f64>,
    due: HashMap<Id, f64>,
    random: u64,
}

impl Drop for Swarm {
    fn drop(&mut self) {
        for particle in &self.particles {
            counted::release(particle.picture);
        }
    }
}

/// Where new particles start: a place, and the way that counts as straight ahead.
type Start = ([f64; 2], f64);

impl Swarm {
    pub(super) fn new(seed: u64) -> Self {
        Swarm {
            particles: Vec::new(),
            time: None,
            due: HashMap::new(),
            random: seed | 1,
        }
    }

    /// The next number from 0 to 1.
    fn chance(&mut self) -> f64 {
        self.random = self
            .random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.random >> 11) as f64 / (1u64 << 53) as f64
    }

    fn vary(&mut self, (middle, range): Varied) -> f64 {
        if range == 0.0 {
            return middle;
        }
        middle + (self.chance() - 0.5) * range
    }

    /// Lets the layer's own time go on to `to`: new particles start, old ones end.
    pub(super) fn go_on(&mut self, source: &Source, to: f64) {
        if !to.is_finite() {
            return;
        }
        let longest = source.cells.iter().map(longest_life).fold(0.0, f64::max) * source.life.max(0.0);
        let mut now = match self.time {
            Some(time) if time <= to => time.max(to - longest),
            // Shown for the first time, or its time was set back.
            _ => {
                for particle in self.particles.drain(..) {
                    counted::release(particle.picture);
                }
                self.due.clear();
                (to - longest).max(0.0).min(to)
            }
        };
        self.time = Some(to);
        let step = LONGEST_STEP.max((to - now) / MOST_STEPS);
        while now < to {
            let next = (now + step).min(to);
            // A time so large that a step no longer changes it.
            if next <= now {
                break;
            }
            self.step(source, now, next);
            now = next;
        }
    }

    fn step(&mut self, source: &Source, from: f64, to: f64) {
        for cell in &source.cells {
            let count = births(&mut self.due, cell, source.rate, (from, to), 0.0);
            for number in 0..count {
                let born = from + (to - from) * (number as f64 + 1.0) / (count as f64 + 1.0);
                let start = self.start(source);
                self.add(source, cell, vec![cell.key], born, start);
            }
        }
        self.give_off(source, from, to);
        self.particles.retain(|particle| {
            let lives = particle.ends > to;
            if !lives {
                counted::release(particle.picture);
            }
            lives
        });
    }

    /// The particles that particles themselves make.
    fn give_off(&mut self, source: &Source, from: f64, to: f64) {
        for index in 0..self.particles.len() {
            let particle = &mut self.particles[index];
            let Some(cell) = find(&source.cells, &particle.path) else {
                continue;
            };
            let (born, ends, path) = (particle.born, particle.ends, particle.path.clone());
            for inner in &cell.inside {
                let span = (from.max(born), to.min(ends));
                let count = births(&mut self.particles[index].due, inner, 1.0, span, born);
                for number in 0..count {
                    let when = span.0 + (span.1 - span.0) * (number as f64 + 1.0) / (count as f64 + 1.0);
                    let place = self.particles[index].place_at(when);
                    let path = [&path[..], &[inner.key]].concat();
                    self.add(source, inner, path, when, (place, 0.0));
                }
            }
        }
    }

    fn start(&mut self, source: &Source) -> Start {
        let ([across, down], [wide, high]) = (source.place, source.size);
        let (first, second) = (self.chance(), self.chance());
        match source.form {
            Form::Point => (source.place, 0.0),
            // A line's particles set out upward.
            Form::Line { ends } => {
                let along = if ends { first.round() } else { first };
                ([across + (along - 0.5) * wide, down], -FRAC_PI_2)
            }
            Form::Box { edge } => {
                let (along, up) = match edge {
                    Edge::Inside => (first, second),
                    Edge::Corners => (first.round(), second.round()),
                    Edge::Outline => {
                        // Each side as often as it is long.
                        let around = first * 2.0 * (wide + high);
                        if around < 2.0 * wide {
                            (second, if around < wide { 0.0 } else { 1.0 })
                        } else {
                            (if around < 2.0 * wide + high { 0.0 } else { 1.0 }, second)
                        }
                    }
                };
                ([across + (along - 0.5) * wide, down + (up - 0.5) * high], 0.0)
            }
            // The width is the radius here, and particles set out away from the middle.
            Form::Round { edge } => {
                let angle = first * TAU;
                let far = match edge {
                    Edge::Inside => wide * second.sqrt(),
                    Edge::Outline => wide,
                    Edge::Corners => 0.0,
                };
                ([across + angle.cos() * far, down + angle.sin() * far], angle)
            }
        }
    }

    fn add(&mut self, source: &Source, cell: &Cell, path: Vec<Id>, born: f64, (place, ahead): Start) {
        let life = self.vary(cell.life) * source.life;
        if life <= 0.0 || self.particles.len() >= MOST_PARTICLES {
            return;
        }
        let angle = ahead + self.vary(cell.angle);
        let speed = self.vary(cell.speed) * source.speed * cell.tilt.cos();
        let color = std::array::from_fn(|index| self.vary((cell.color[index], cell.color_range[index])));
        counted::keep(cell.picture);
        let particle = Particle {
            path,
            born,
            ends: born + life,
            place,
            velocity: [angle.cos() * speed, angle.sin() * speed],
            pull: cell.pull,
            scale: self.vary(cell.scale) * source.scale,
            growth: cell.growth * source.scale,
            spin: self.vary(cell.spin) * source.spin,
            color,
            color_speed: cell.color_speed,
            picture: cell.picture,
            size: cell.size,
            due: HashMap::new(),
        };
        self.particles.push(particle);
    }

    /// Every particle with a picture at `time`, back to front, each followed by how it looks `later`.
    pub(super) fn drawn(&self, source: &Source, time: f64, later: &[f64]) -> Vec<Vec<Drawn>> {
        let looks = |particle: &Particle| {
            [time]
                .iter()
                .chain(later)
                .map(|&time| particle.look(time))
                .collect::<Vec<Drawn>>()
        };
        let shown = self.particles.iter().filter(|particle| particle.picture != 0);
        if source.newest_below {
            shown.rev().map(looks).collect()
        } else {
            shown.map(looks).collect()
        }
    }
}

/// How many particles `cell` makes in the time from `span.0` to `span.1`, where its own time starts at
/// `zero`. What is left over counts for the next time.
fn births(due: &mut HashMap<Id, f64>, cell: &Cell, rate: f64, span: (f64, f64), zero: f64) -> usize {
    let begin = zero + cell.begin;
    let from = span.0.max(begin);
    let to = span.1.min(begin + cell.duration);
    if to <= from {
        return 0;
    }
    let due = due.entry(cell.key).or_default();
    *due += (to - from) * cell.rate * rate;
    let whole = due.floor();
    *due -= whole;
    whole.min(MOST_PARTICLES as f64) as usize
}

fn find<'cells>(cells: &'cells [Cell], path: &[Id]) -> Option<&'cells Cell> {
    let (first, rest) = path.split_first()?;
    let cell = cells.iter().find(|cell| cell.key == *first)?;
    if rest.is_empty() {
        Some(cell)
    } else {
        find(&cell.inside, rest)
    }
}

/// How long a particle and all that comes from it can last.
fn longest_life(cell: &Cell) -> f64 {
    let own = (cell.life.0 + cell.life.1.abs() / 2.0).max(0.0);
    own + cell.inside.iter().map(longest_life).fold(0.0, f64::max)
}

impl Particle {
    fn place_at(&self, time: f64) -> [f64; 2] {
        let age = time - self.born;
        std::array::from_fn(|axis| self.place[axis] + self.velocity[axis] * age + self.pull[axis] * age * age / 2.0)
    }

    fn look(&self, time: f64) -> Drawn {
        let age = time - self.born;
        let scale = (self.scale + self.growth * age).max(0.0);
        let mut color: [f64; 4] =
            std::array::from_fn(|index| (self.color[index] + self.color_speed[index] * age).clamp(0.0, 1.0));
        if time >= self.ends {
            color[3] = 0.0;
        }
        Drawn {
            picture: self.picture,
            place: self.place_at(time),
            size: (self.size.0 * scale, self.size.1 * scale),
            angle: self.spin * age,
            color,
        }
    }
}
