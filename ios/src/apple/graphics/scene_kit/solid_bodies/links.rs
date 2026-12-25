//! Joints: what holds two bodies together, how far they may still move, and motors.
//!
//! Used by `super::solver`. Every joint is a list of ways in which a body may not move freely.
//!
//! Main parts, in order: `Link` and `LinkKind`, `Hold` (one held way), and `Link::holds`.

use super::vectors::{Place, Vector, NOWHERE};

/// A joint. In each body's `Place` the joint sits at `at`, and its axis is the turned x axis.
#[derive(Clone, Debug)]
pub(crate) struct Link {
    /// Tells it from others between frames.
    pub(crate) name: u64,
    pub(crate) first: usize,
    /// `None` when the first body is held by the world.
    pub(crate) second: Option<usize>,
    pub(crate) first_place: Place,
    pub(crate) second_place: Place,
    pub(crate) kind: LinkKind,
    /// The pushes of the last small step, to start the next from.
    pub(crate) pushes: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LinkKind {
    /// Turns any way around a point.
    Ball,
    /// Turns around the axis, driven by a motor of this speed and most twist.
    Hinge { speed: f64, strength: f64 },
    /// Slides along the axis and turns around it.
    Slider {
        reach: [f64; 2],
        turn: [f64; 2],
        slide_speed: f64,
        slide_strength: f64,
        turn_speed: f64,
        turn_strength: f64,
    },
    /// Turns around a point, but not far: around the axis, and away from it in both ways across.
    Cone { twist: f64, swings: [f64; 2] },
}

/// One way in which two bodies may not move freely: along `way`, turning around `first_arm` and `second_arm`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Hold {
    pub(super) way: Vector,
    pub(super) first_arm: Vector,
    pub(super) second_arm: Vector,
    /// How far off it is; below 0 at the lower end of a limit that is not reached.
    pub(super) off: f64,
    /// The speed a motor wants.
    pub(super) speed: f64,
    /// The least and most push; motors have a strength in place of a goal to be at.
    pub(super) least: f64,
    pub(super) most: f64,
    pub(super) motor: bool,
}

impl Hold {
    /// A held turn around a way.
    fn turn(way: Vector, off: f64) -> Hold {
        Hold {
            way: NOWHERE,
            first_arm: way,
            second_arm: way,
            off,
            speed: 0.0,
            least: f64::NEG_INFINITY,
            most: f64::INFINITY,
            motor: false,
        }
    }

    /// A held move along a way, at arms from the middles of both bodies.
    fn slide(way: Vector, first: Vector, second: Vector, off: f64) -> Hold {
        Hold {
            way,
            first_arm: first.cross(way),
            second_arm: second.cross(way),
            ..Hold::turn(way, off)
        }
    }

    /// Only holds from a value on: `below` when it may not get smaller than it is allowed.
    fn only(self, below: bool) -> Hold {
        if below {
            Hold { least: 0.0, ..self }
        } else {
            Hold { most: 0.0, ..self }
        }
    }

    fn driven(self, speed: f64, strength: f64) -> Hold {
        // Also takes care of what is no number.
        let strength = strength.max(0.0);
        Hold {
            off: 0.0,
            speed,
            least: -strength,
            most: strength,
            motor: true,
            ..self
        }
    }
}

impl Link {
    /// The ways held now, always the same number in the same order.
    pub(super) fn holds(&self, first: &Place, second: &Place) -> Vec<Hold> {
        let first_axes = [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)]
            .map(|(x, y, z)| first.turn.of(self.first_place.turn.of(Vector::new(x, y, z))));
        let [axis, across, up] = first_axes;
        let first_arm = first.turn.of(self.first_place.at);
        let second_arm = second.turn.of(self.second_place.at);
        let apart = second.at + second_arm - first.at - first_arm;
        // The first body's arm reaches to where the second body's point is, so that sliding along works at any length.
        let slide = |way: Vector, off: f64| Hold::slide(way, first_arm + apart, second_arm, off);
        // How the second is turned, seen from the first.
        let first_turn = first.turn.after(self.first_place.turn);
        let second_turn = second.turn.after(self.second_place.turn);
        let turned = first_turn.back().after(second_turn);
        let mut holds = Vec::with_capacity(8);
        let limits = |holds: &mut Vec<Hold>, hold: Hold, value: f64, [low, high]: [f64; 2]| {
            holds.push(
                Hold {
                    off: value - low,
                    ..hold
                }
                .only(true),
            );
            holds.push(
                Hold {
                    off: value - high,
                    ..hold
                }
                .only(false),
            );
        };
        match self.kind {
            LinkKind::Ball | LinkKind::Hinge { .. } | LinkKind::Cone { .. } => {
                holds.extend(first_axes.map(|way| slide(way, apart.dot(way))));
            }
            LinkKind::Slider { .. } => holds.extend([across, up].map(|way| slide(way, apart.dot(way)))),
        }
        if matches!(self.kind, LinkKind::Hinge { .. } | LinkKind::Slider { .. }) {
            // The second axis must stay on the first: turn it back around what is across both.
            let lean = axis.cross(second_turn.of(Vector::new(1.0, 0.0, 0.0)));
            holds.extend([across, up].map(|way| Hold::turn(way, lean.dot(way))));
        }
        let twist = 2.0 * turned.way.x.atan2(turned.w);
        let twist = twist - (twist / std::f64::consts::TAU).round() * std::f64::consts::TAU;
        match self.kind {
            LinkKind::Ball => {}
            LinkKind::Hinge { speed, strength } => holds.push(Hold::turn(axis, 0.0).driven(speed, strength)),
            LinkKind::Slider {
                reach,
                turn,
                slide_speed,
                slide_strength,
                turn_speed,
                turn_strength,
            } => {
                limits(&mut holds, slide(axis, 0.0), apart.dot(axis), reach);
                limits(&mut holds, Hold::turn(axis, 0.0), twist, turn);
                holds.push(slide(axis, 0.0).driven(slide_speed, slide_strength));
                holds.push(Hold::turn(axis, 0.0).driven(turn_speed, turn_strength));
            }
            LinkKind::Cone { twist: most, swings } => {
                limits(&mut holds, Hold::turn(axis, 0.0), twist, [-most, most]);
                let lean = turned.spin();
                limits(&mut holds, Hold::turn(across, 0.0), lean.y, [-swings[0], swings[0]]);
                limits(&mut holds, Hold::turn(up, 0.0), lean.z, [-swings[1], swings[1]]);
            }
        }
        holds
    }
}
