//! How an agent moves: the arithmetic of places and pushes, after Craig Reynolds' steering behaviors.
//!
//! Used by `super::agents`, `super::goals`, `super::entities` and `super::paths`. Uses nothing of ours but
//! `super::PerObject`.
//!
//! Flat agents have a third number that stays 0.
//!
//! Main parts, in order: arithmetic of places, `Agent`, pushes toward and away from places, keeping clear
//! of things, and moving as a group.

use super::PerObject;

/// A place or a direction.
pub(super) type Place = [f32; 3];

pub(super) const ORIGIN: Place = [0.0; 3];
/// Lengths below this count as none.
const TINY: f32 = 1e-6;

pub(super) static AGENTS: PerObject<Agent> = PerObject::new();

pub(super) fn plus(first: Place, second: Place) -> Place {
    std::array::from_fn(|axis| first[axis] + second[axis])
}

pub(super) fn minus(first: Place, second: Place) -> Place {
    std::array::from_fn(|axis| first[axis] - second[axis])
}

pub(super) fn times(place: Place, factor: f32) -> Place {
    place.map(|number| number * factor)
}

pub(super) fn dot(first: Place, second: Place) -> f32 {
    first.iter().zip(second).map(|(one, other)| one * other).sum()
}

pub(super) fn length(place: Place) -> f32 {
    dot(place, place).sqrt()
}

/// The same direction with length 1, or nothing for no direction.
pub(super) fn direction(place: Place) -> Place {
    let length = length(place);
    if length < TINY {
        ORIGIN
    } else {
        times(place, 1.0 / length)
    }
}

/// `place` made no longer than `limit`.
fn no_longer(place: Place, limit: f32) -> Place {
    let length = length(place);
    if length > limit {
        times(place, limit.max(0.0) / length)
    } else {
        place
    }
}

/// The nearest place to `place` on the line from `start` to `end`, and how far along it lies (0 to 1).
pub(super) fn nearest_on_line(place: Place, start: Place, end: Place) -> (Place, f32) {
    let along = minus(end, start);
    let whole = dot(along, along);
    let part = if whole < TINY {
        0.0
    } else {
        (dot(minus(place, start), along) / whole).clamp(0.0, 1.0)
    };
    (plus(start, times(along, part)), part)
}

/// What a `GKAgent` keeps.
#[derive(Clone, Copy)]
pub(super) struct Agent {
    pub(super) position: Place,
    pub(super) velocity: Place,
    /// Which way a flat agent looks, in radians.
    pub(super) rotation: f32,
    pub(super) mass: f32,
    pub(super) radius: f32,
    pub(super) most_acceleration: f32,
    pub(super) most_speed: f32,
    pub(super) flat: bool,
}

impl Default for Agent {
    fn default() -> Self {
        Agent {
            position: ORIGIN,
            velocity: ORIGIN,
            rotation: 0.0,
            mass: 1.0,
            radius: 0.5,
            most_acceleration: 1.0,
            most_speed: 1.0,
            flat: true,
        }
    }
}

/// A thing to keep clear of.
#[derive(Clone)]
pub(super) enum Hindrance {
    Round {
        center: Place,
        radius: f32,
    },
    /// The corners of a flat shape.
    Shape(Vec<Place>),
}

impl Agent {
    /// The way it goes, or looks when it stands still.
    pub(super) fn forward(&self) -> Place {
        if length(self.velocity) > TINY {
            direction(self.velocity)
        } else if self.flat {
            [self.rotation.cos(), self.rotation.sin(), 0.0]
        } else {
            [0.0, 0.0, 1.0]
        }
    }

    pub(super) fn speed(&self) -> f32 {
        length(self.velocity)
    }

    pub(super) fn set_speed(&mut self, speed: f32) {
        self.velocity = times(self.forward(), speed);
    }

    /// Where it will be if it keeps going.
    pub(super) fn ahead(&self, seconds: f32) -> Place {
        plus(self.position, times(self.velocity, seconds))
    }

    /// Moves for `seconds` under `push`.
    pub(super) fn go(&mut self, push: Place, seconds: f32) {
        let push = no_longer(push, self.most_acceleration * self.mass);
        let gained = times(push, seconds / self.mass.max(TINY));
        self.velocity = no_longer(plus(self.velocity, gained), self.most_speed);
        self.position = plus(self.position, times(self.velocity, seconds));
        if self.flat && self.speed() > TINY {
            self.rotation = self.velocity[1].atan2(self.velocity[0]);
        }
    }

    /// Toward `target` as fast as it can.
    pub(super) fn seek(&self, target: Place) -> Place {
        let wanted = times(direction(minus(target, self.position)), self.most_speed);
        minus(wanted, self.velocity)
    }

    /// Away from `target` as fast as it can.
    pub(super) fn flee(&self, target: Place) -> Place {
        let wanted = times(direction(minus(self.position, target)), self.most_speed);
        minus(wanted, self.velocity)
    }

    /// Faster or slower along its way.
    pub(super) fn reach_speed(&self, wanted: f32) -> Place {
        let change = (wanted - self.speed()).clamp(-self.most_acceleration, self.most_acceleration);
        times(self.forward(), change)
    }

    /// To where `other` will be, looking no further ahead than `most_seconds`.
    pub(super) fn intercept(&self, other: &Agent, most_seconds: f32) -> Place {
        let distance = length(minus(other.position, self.position));
        let seconds = distance / self.speed().max(TINY);
        self.seek(other.ahead(seconds.min(most_seconds)))
    }

    /// Ahead at `speed`, turned to the side by `lean` (-1 to 1 for each other axis).
    pub(super) fn wander(&self, speed: f32, lean: [f32; 2]) -> Place {
        let forward = self.forward();
        let side = if self.flat {
            [-forward[1], forward[0], 0.0]
        } else {
            direction([forward[2], 0.0, -forward[0]])
        };
        let mut wanted = plus(forward, times(side, lean[0]));
        if !self.flat {
            wanted[1] += lean[1];
        }
        minus(times(direction(wanted), speed), self.velocity)
    }

    /// To the side of the first thing it would run into within `seconds`.
    pub(super) fn avoid(&self, things: &[Hindrance], seconds: f32) -> Place {
        let end = self.ahead(seconds);
        let nearest = things
            .iter()
            .filter_map(|thing| self.trouble_with(thing, end))
            .min_by(|first, second| first.0.total_cmp(&second.0));
        nearest.map_or(ORIGIN, |(_, away)| times(away, self.most_acceleration * self.mass))
    }

    /// How far off `thing` is on the way to `end`, and which way leads clear of it.
    fn trouble_with(&self, thing: &Hindrance, end: Place) -> Option<(f32, Place)> {
        match thing {
            Hindrance::Round { center, radius } => {
                let (nearest, _) = nearest_on_line(*center, self.position, end);
                let away = minus(nearest, *center);
                if length(away) >= radius + self.radius {
                    return None;
                }
                let distance = length(minus(*center, self.position));
                Some((distance, self.aside(away)))
            }
            Hindrance::Shape(corners) => (0..corners.len())
                .filter_map(|index| {
                    let (start, finish) = (corners[index], corners[(index + 1) % corners.len()]);
                    let (distance, away) = self.trouble_with_wall(start, finish, end)?;
                    Some((distance, away))
                })
                .min_by(|first, second| first.0.total_cmp(&second.0)),
        }
    }

    fn trouble_with_wall(&self, start: Place, finish: Place, end: Place) -> Option<(f32, Place)> {
        let (on_wall, _) = nearest_on_line(end, start, finish);
        let crosses = lines_cross(self.position, end, start, finish);
        if !crosses && length(minus(end, on_wall)) >= self.radius {
            return None;
        }
        let distance = length(minus(nearest_on_line(self.position, start, finish).0, self.position));
        let away = minus(self.position, nearest_on_line(self.position, start, finish).0);
        Some((distance, self.aside(away)))
    }

    /// `away` without its part along the agent's way: turning helps, stopping doesn't.
    fn aside(&self, away: Place) -> Place {
        let forward = self.forward();
        let side = minus(away, times(forward, dot(away, forward)));
        if length(side) > TINY {
            direction(side)
        } else if self.flat {
            [-forward[1], forward[0], 0.0]
        } else {
            [0.0, 1.0, 0.0]
        }
    }

    /// Aside from the first other it would meet within `seconds`.
    pub(super) fn avoid_agents(&self, others: &[Agent], seconds: f32) -> Place {
        let mut first: Option<(f32, Place)> = None;
        for other in others {
            let apart = minus(other.position, self.position);
            let drift = minus(other.velocity, self.velocity);
            let closing = dot(drift, drift);
            let time = if closing < TINY {
                0.0
            } else {
                -dot(apart, drift) / closing
            };
            if !(0.0..=seconds).contains(&time) || first.is_some_and(|(sooner, _)| sooner <= time) {
                continue;
            }
            let gap = plus(apart, times(drift, time));
            if length(gap) < self.radius + other.radius {
                first = Some((time, self.aside(times(gap, -1.0))));
            }
        }
        first.map_or(ORIGIN, |(_, away)| times(away, self.most_acceleration * self.mass))
    }

    /// The others near enough and not further to the side than `most_angle`.
    fn neighbors<'a>(&self, others: &'a [Agent], reach: f32, most_angle: f32) -> Vec<&'a Agent> {
        let forward = self.forward();
        others
            .iter()
            .filter(|other| {
                let apart = minus(other.position, self.position);
                let distance = length(apart);
                distance <= reach
                    && (distance < TINY || (dot(apart, forward) / distance).clamp(-1.0, 1.0).acos() <= most_angle)
            })
            .collect()
    }

    /// Away from its neighbors, the more the nearer they are.
    pub(super) fn separate(&self, others: &[Agent], reach: f32, most_angle: f32) -> Place {
        let pushes = self.neighbors(others, reach, most_angle).into_iter().map(|other| {
            let apart = minus(self.position, other.position);
            times(apart, 1.0 / dot(apart, apart).max(TINY))
        });
        times(direction(pushes.fold(ORIGIN, plus)), self.most_speed)
    }

    /// The way its neighbors go.
    pub(super) fn align(&self, others: &[Agent], reach: f32, most_angle: f32) -> Place {
        let near = self.neighbors(others, reach, most_angle);
        if near.is_empty() {
            return ORIGIN;
        }
        let ways = near.iter().map(|other| other.forward()).fold(ORIGIN, plus);
        let middle = times(ways, 1.0 / near.len() as f32);
        times(direction(minus(middle, self.forward())), self.most_speed)
    }

    /// To the middle of its neighbors.
    pub(super) fn cohere(&self, others: &[Agent], reach: f32, most_angle: f32) -> Place {
        let near = self.neighbors(others, reach, most_angle);
        if near.is_empty() {
            return ORIGIN;
        }
        let sum = near.iter().map(|other| other.position).fold(ORIGIN, plus);
        let middle = times(sum, 1.0 / near.len() as f32);
        times(direction(minus(middle, self.position)), self.most_speed)
    }
}

/// Reports whether two flat lines cross.
pub(super) fn lines_cross(first: Place, second: Place, third: Place, fourth: Place) -> bool {
    let side = |start: Place, end: Place, place: Place| {
        (end[0] - start[0]) * (place[1] - start[1]) - (end[1] - start[1]) * (place[0] - start[0])
    };
    side(first, second, third) * side(first, second, fourth) < 0.0
        && side(third, fourth, first) * side(third, fourth, second) < 0.0
}
