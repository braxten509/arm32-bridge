//! How far a let-go scroll view has come at any time: slowing down, then springing back past an end.
//!
//! Used by `super::scroll_motion` for each axis of a coast, a bounce and a page turn. Uses nothing else.
//!
//! Main parts, in order: the constants, `Glide` for one axis, slowing down, the spring, and a test.
//!
//! The laws are those an iPhone's scroll view is known to follow: the speed falls by a fixed share each
//! millisecond, and past an end a spring without swing pulls back.

const MILLISECONDS: f64 = 1000.0;
/// How stiff the spring is: the square root of its strength for a unit of mass.
const SPRING: f64 = 10.0;
/// Movements shorter than this many points can't be seen.
const UNSEEN: f64 = 0.5;

/// The movement of one axis since it was let go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Glide {
    from: f64,
    /// In points per second.
    velocity: f64,
    /// Where it starts to spring, and to which place (`None`: it comes to rest before).
    spring: Option<Spring>,
    /// How much the speed's logarithm falls each second.
    fall: f64,
    /// When it has come to rest.
    end: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spring {
    start: f64,
    rest: f64,
    /// How far off the rest place it starts.
    off: f64,
    velocity: f64,
}

impl Glide {
    /// Let go at `from` with `velocity`, where the content reaches from `low` to `high`.
    ///
    /// `rate` is `decelerationRate`. Without `bounces` it stops dead at an end.
    pub(super) fn new(from: f64, velocity: f64, (low, high): (f64, f64), rate: f64, bounces: bool) -> Glide {
        let fall = -MILLISECONDS * rate.clamp(0.5, 0.9999).ln();
        let mut glide = Glide {
            from,
            velocity,
            spring: None,
            fall,
            end: 0.0,
        };
        let inside = from.clamp(low, high);
        if inside != from {
            return Glide::to(from, velocity, inside);
        }
        let slowest = UNSEEN * fall;
        glide.end = (velocity.abs() / slowest).max(1.0).ln() / fall;
        let rest = from + velocity / fall;
        let edge = rest.clamp(low, high);
        if edge != rest {
            let reached = -(1.0 - (edge - from) * fall / velocity).ln() / fall;
            glide.end = reached;
            if bounces {
                let spring = Spring {
                    start: reached,
                    rest: edge,
                    off: 0.0,
                    velocity: velocity * (-fall * reached).exp(),
                };
                glide.end += spring.length();
                glide.spring = Some(spring);
            }
        }
        glide
    }

    /// Pulled to `rest` by the spring from the start on.
    pub(super) fn to(from: f64, velocity: f64, rest: f64) -> Glide {
        let spring = Spring {
            start: 0.0,
            rest,
            off: from - rest,
            velocity,
        };
        Glide {
            from,
            velocity,
            spring: Some(spring),
            fall: 1.0,
            end: spring.length(),
        }
    }

    /// Slows down so that it comes to rest at `rest`, wherever its own speed would have taken it.
    pub(super) fn slowing_to(from: f64, rest: f64, rate: f64) -> Glide {
        let fall = -MILLISECONDS * rate.clamp(0.5, 0.9999).ln();
        Glide::new(
            from,
            (rest - from) * fall,
            (f64::NEG_INFINITY, f64::INFINITY),
            rate,
            true,
        )
    }

    /// The place and the speed `time` seconds after it was let go.
    pub(super) fn at(&self, time: f64) -> (f64, f64) {
        if let Some(spring) = self.spring.filter(|spring| time >= spring.start) {
            return spring.at(time - spring.start);
        }
        let left = (-self.fall * time.min(self.end)).exp();
        (
            self.from + self.velocity * (1.0 - left) / self.fall,
            self.velocity * left,
        )
    }

    pub(super) fn is_over(&self, time: f64) -> bool {
        time >= self.end
    }

    /// Where it comes to rest.
    pub(super) fn rest(&self) -> f64 {
        match self.spring {
            Some(spring) => spring.rest,
            None if self.end > 0.0 => self.from + self.velocity / self.fall,
            None => self.from,
        }
    }
}

impl Spring {
    fn at(&self, time: f64) -> (f64, f64) {
        let push = self.velocity + SPRING * self.off;
        let left = (-SPRING * time).exp();
        let off = left * (self.off + push * time);
        (self.rest + off, left * push - SPRING * off)
    }

    /// How long it moves in a way that can be seen.
    fn length(&self) -> f64 {
        let push = self.velocity + SPRING * self.off;
        let still = |size: f64, share: f64| (share * size / UNSEEN).max(1.0).ln();
        let from_place = still(self.off.abs(), 2.0) / SPRING;
        let from_push = 2.0 * still(push.abs(), 4.0 / (std::f64::consts::E * SPRING)) / SPRING;
        from_place.max(from_push)
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::Glide;

    /// A fast flick runs past the end without a jump, turns around there and rests at the end.
    #[own_test]
    fn flick_past_the_end_comes_back() {
        let glide = Glide::new(100.0, 3000.0, (0.0, 400.0), 0.998, true);
        let places: Vec<f64> = (0..400).map(|step| glide.at(f64::from(step) / 120.0).0).collect();
        let farthest = places.iter().copied().fold(0.0, f64::max);
        assert!(farthest > 410.0, "goes past the end: {farthest}");
        assert!(
            places.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 26.0),
            "no jump"
        );
        assert_eq!(glide.rest(), 400.0);
        assert!((places[399] - 400.0).abs() < 0.5);
    }
}
