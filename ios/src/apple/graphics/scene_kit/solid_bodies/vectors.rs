//! Vectors, turns and places in space, with enough digits for physics.
//!
//! Used by everything in `super`.
//!
//! Main parts, in order: `Vector`, `Turn`, `Place`, and `Extent`, a box along the axes.

use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Vector {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) z: f64,
}

pub(crate) const NOWHERE: Vector = Vector::new(0.0, 0.0, 0.0);
pub(crate) const UP: Vector = Vector::new(0.0, 1.0, 0.0);

impl Vector {
    pub(crate) const fn new(x: f64, y: f64, z: f64) -> Self {
        Vector { x, y, z }
    }

    pub(crate) fn dot(self, other: Vector) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub(crate) fn cross(self, other: Vector) -> Vector {
        Vector::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub(crate) fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    /// The same way, 1 long; `None` when there is no way.
    pub(crate) fn unit(self) -> Option<Vector> {
        let length = self.length();
        (length > 1e-12 && length.is_finite()).then(|| self * (1.0 / length))
    }

    /// Each part multiplied by the other's.
    pub(crate) fn by_parts(self, other: Vector) -> Vector {
        Vector::new(self.x * other.x, self.y * other.y, self.z * other.z)
    }

    pub(crate) fn parts(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }

    pub(crate) fn least(self, other: Vector) -> Vector {
        Vector::new(self.x.min(other.x), self.y.min(other.y), self.z.min(other.z))
    }

    pub(crate) fn most(self, other: Vector) -> Vector {
        Vector::new(self.x.max(other.x), self.y.max(other.y), self.z.max(other.z))
    }

    pub(crate) fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    /// Two ways across this one (1 long) and across each other.
    pub(crate) fn across(self) -> [Vector; 2] {
        let other = if self.x.abs() > 0.7 {
            UP
        } else {
            Vector::new(1.0, 0.0, 0.0)
        };
        let first = self.cross(other).unit().unwrap_or(UP);
        [first, self.cross(first)]
    }
}

impl Add for Vector {
    type Output = Vector;
    fn add(self, other: Vector) -> Vector {
        Vector::new(self.x + other.x, self.y + other.y, self.z + other.z)
    }
}

impl Sub for Vector {
    type Output = Vector;
    fn sub(self, other: Vector) -> Vector {
        Vector::new(self.x - other.x, self.y - other.y, self.z - other.z)
    }
}

impl Mul<f64> for Vector {
    type Output = Vector;
    fn mul(self, by: f64) -> Vector {
        Vector::new(self.x * by, self.y * by, self.z * by)
    }
}

impl Neg for Vector {
    type Output = Vector;
    fn neg(self) -> Vector {
        self * -1.0
    }
}

impl AddAssign for Vector {
    fn add_assign(&mut self, other: Vector) {
        *self = *self + other;
    }
}

impl SubAssign for Vector {
    fn sub_assign(&mut self, other: Vector) {
        *self = *self - other;
    }
}

/// How something is turned (a quaternion 1 long).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Turn {
    pub(crate) way: Vector,
    pub(crate) w: f64,
}

impl Default for Turn {
    fn default() -> Self {
        Turn { way: NOWHERE, w: 1.0 }
    }
}

impl Turn {
    /// The turn that takes the three axes to these ways, each 1 long and across the others.
    pub(crate) fn from_axes(x: Vector, y: Vector, z: Vector) -> Turn {
        let whole = x.x + y.y + z.z;
        let turn = if whole > 0.0 {
            let four = (whole + 1.0).sqrt() * 2.0;
            let way = Vector::new(y.z - z.y, z.x - x.z, x.y - y.x) * (1.0 / four);
            Turn { way, w: four / 4.0 }
        } else if x.x > y.y && x.x > z.z {
            let four = (1.0 + x.x - y.y - z.z).max(0.0).sqrt() * 2.0;
            let way = Vector::new(four / 4.0, (y.x + x.y) / four, (z.x + x.z) / four);
            Turn {
                way,
                w: (y.z - z.y) / four,
            }
        } else if y.y > z.z {
            let four = (1.0 + y.y - x.x - z.z).max(0.0).sqrt() * 2.0;
            let way = Vector::new((y.x + x.y) / four, four / 4.0, (z.y + y.z) / four);
            Turn {
                way,
                w: (z.x - x.z) / four,
            }
        } else {
            let four = (1.0 + z.z - x.x - y.y).max(0.0).sqrt() * 2.0;
            let way = Vector::new((z.x + x.z) / four, (z.y + y.z) / four, four / 4.0);
            Turn {
                way,
                w: (x.y - y.x) / four,
            }
        };
        turn.straightened()
    }

    /// The turn around `spin` by its length, in radians.
    pub(crate) fn from_spin(spin: Vector) -> Turn {
        let angle = spin.length();
        if angle < 1e-12 {
            return Turn {
                way: spin * 0.5,
                w: 1.0,
            };
        }
        Turn {
            way: spin * ((angle / 2.0).sin() / angle),
            w: (angle / 2.0).cos(),
        }
    }

    /// The way and angle of this turn as one vector, the short way round.
    pub(crate) fn spin(self) -> Vector {
        let (way, w) = if self.w < 0.0 {
            (-self.way, -self.w)
        } else {
            (self.way, self.w)
        };
        let sine = way.length();
        if sine < 1e-9 {
            return way * 2.0;
        }
        way * (2.0 * sine.atan2(w) / sine)
    }

    fn straightened(self) -> Turn {
        let length = (self.way.dot(self.way) + self.w * self.w).sqrt();
        if !(length > 1e-12 && length.is_finite()) {
            return Turn::default();
        }
        Turn {
            way: self.way * (1.0 / length),
            w: self.w / length,
        }
    }

    /// First `other`, then this one.
    pub(crate) fn after(self, other: Turn) -> Turn {
        Turn {
            way: other.way * self.w + self.way * other.w + self.way.cross(other.way),
            w: self.w * other.w - self.way.dot(other.way),
        }
        .straightened()
    }

    pub(crate) fn back(self) -> Turn {
        Turn {
            way: -self.way,
            w: self.w,
        }
    }

    pub(crate) fn of(self, vector: Vector) -> Vector {
        let side = self.way.cross(vector) * 2.0;
        vector + side * self.w + self.way.cross(side)
    }
}

/// Where something is and how it is turned.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Place {
    pub(crate) at: Vector,
    pub(crate) turn: Turn,
}

impl Place {
    /// A point of the thing, as a point of the world.
    pub(crate) fn out(&self, point: Vector) -> Vector {
        self.at + self.turn.of(point)
    }

    /// A point of the world, as a point of the thing.
    pub(crate) fn own_point(&self, point: Vector) -> Vector {
        self.turn.back().of(point - self.at)
    }
}

/// A box along the axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Extent {
    pub(crate) low: Vector,
    pub(crate) high: Vector,
}

impl Extent {
    pub(crate) const NOTHING: Extent = Extent {
        low: Vector::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        high: Vector::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    pub(crate) const EVERYTHING: Extent = Extent {
        low: Vector::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
        high: Vector::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
    };

    pub(crate) fn around(points: impl IntoIterator<Item = Vector>) -> Extent {
        points.into_iter().fold(Extent::NOTHING, |extent, point| Extent {
            low: extent.low.least(point),
            high: extent.high.most(point),
        })
    }

    pub(crate) fn with(self, other: Extent) -> Extent {
        Extent {
            low: self.low.least(other.low),
            high: self.high.most(other.high),
        }
    }

    pub(crate) fn wider(self, by: f64) -> Extent {
        let by = Vector::new(by, by, by);
        Extent {
            low: self.low - by,
            high: self.high + by,
        }
    }

    pub(crate) fn meets(&self, other: &Extent) -> bool {
        self.low.x <= other.high.x
            && other.low.x <= self.high.x
            && self.low.y <= other.high.y
            && other.low.y <= self.high.y
            && self.low.z <= other.high.z
            && other.low.z <= self.high.z
    }

    pub(crate) fn size(&self) -> Vector {
        self.high - self.low
    }

    /// The box around this one after it was moved and turned.
    pub(crate) fn placed(&self, place: &Place) -> Extent {
        let (low, high) = (self.low, self.high);
        Extent::around((0..8).map(|corner| {
            let pick = |bit: usize, low: f64, high: f64| if corner >> bit & 1 == 0 { low } else { high };
            place.out(Vector::new(
                pick(0, low.x, high.x),
                pick(1, low.y, high.y),
                pick(2, low.z, high.z),
            ))
        }))
    }
}
