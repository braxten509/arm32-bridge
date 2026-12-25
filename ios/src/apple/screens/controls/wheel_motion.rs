//! How a wheel of rows moves: under a finger, thrown, and coming to rest on a row.
//!
//! Used by `super::wheel_picker` and `super::date_picker`. Plain numbers only; no Objective-C.
//!
//! Places are counted in rows, with a fraction while a wheel turns; times in seconds.
//!
//! Main parts, in order: how it feels, `Finger` and `Turning`, `Motion`, and `Rested`.

/// A finger that moved less than this, in points, only tapped.
const TAP_REACH: f64 = 6.0;
/// How much of a finger's movement a wheel follows past its first and last row.
const PAST_END_SHARE: f64 = 0.4;
/// How long a wheel let go goes on, in seconds of its speed at that moment, as a scroll view would.
const COAST_SECONDS: f64 = 0.5;
/// A finger that rested this long before it was lifted throws nothing.
const REST_SECONDS: f64 = 0.1;
const SHORTEST_TURN: f64 = 0.2;
const LONGEST_TURN: f64 = 1.5;

/// The first and last row a wheel can rest on.
pub(super) type Ends = (isize, isize);

/// A finger on a wheel.
#[derive(Clone, Copy)]
struct Finger {
    start: f64,
    /// Where the wheel stood when the finger came down, and whether it was turning then.
    place: f64,
    caught: bool,
    moved: bool,
    last: f64,
    last_time: f64,
    /// Rows a second.
    speed: f64,
}

/// A wheel turning by itself to a row.
#[derive(Clone, Copy)]
struct Turning {
    from: f64,
    to: isize,
    start: f64,
    seconds: f64,
    by_player: bool,
}

/// Where a wheel is, and what moves it.
#[derive(Clone, Copy, Default)]
pub(super) struct Motion {
    /// The row in the middle.
    pub(super) place: f64,
    finger: Option<Finger>,
    turning: Option<Turning>,
}

/// The row a wheel came to rest on, and whether the player had turned it.
pub(super) struct Rested {
    pub(super) row: isize,
    pub(super) by_player: bool,
}

fn nearest(place: f64, (first, last): Ends) -> isize {
    (place.round() as isize).max(first).min(last.max(first))
}

impl Motion {
    pub(super) fn is_held(&self) -> bool {
        self.finger.is_some()
    }

    pub(super) fn is_turning(&self) -> bool {
        self.turning.is_some()
    }

    /// Puts the wheel on a row at once.
    pub(super) fn stand_on(&mut self, row: isize) {
        *self = Motion {
            place: row as f64,
            ..Motion::default()
        };
    }

    /// Turns the wheel to a row for the game.
    pub(super) fn slide_to(&mut self, row: isize, now: f64) {
        self.finger = None;
        self.turn_to(row, 0.0, now, false);
    }

    /// Lets a wheel go no further than `row`: a finger pulls from there, and a throw ends there.
    pub(super) fn stop_on(&mut self, row: isize) {
        self.place = row as f64;
        if let Some(finger) = self.finger.as_mut() {
            (finger.start, finger.place) = (finger.last, row as f64);
        }
        if let Some(turning) = self.turning.as_mut() {
            (turning.from, turning.to) = (row as f64, row);
            turning.start -= turning.seconds;
        }
    }

    /// The row a wheel is on its way to.
    pub(super) fn goal(&self) -> Option<isize> {
        self.turning.map(|turning| turning.to)
    }

    fn turn_to(&mut self, row: isize, speed: f64, now: f64, by_player: bool) {
        let way = row as f64 - self.place;
        // The slowing curve starts at three times its average speed: go on as fast as the finger did.
        let seconds = if speed * way > 0.0 {
            3.0 * way / speed
        } else {
            SHORTEST_TURN
        };
        self.turning = Some(Turning {
            from: self.place,
            to: row,
            start: now,
            seconds: seconds.clamp(SHORTEST_TURN, LONGEST_TURN),
            by_player,
        });
    }

    /// A finger comes down at `y`; it stops a turning wheel where it is.
    pub(super) fn touch(&mut self, y: f64, now: f64) {
        let caught = self.is_turning();
        self.step(now);
        self.turning = None;
        self.finger = Some(Finger {
            start: y,
            place: self.place,
            caught,
            moved: false,
            last: y,
            last_time: now,
            speed: 0.0,
        });
    }

    /// The wheel follows the finger: freely between its ends, unwillingly past them.
    pub(super) fn drag(&mut self, y: f64, row_height: f64, ends: Ends, now: f64) {
        let Some(finger) = self.finger.as_mut() else {
            return;
        };
        finger.moved |= (y - finger.start).abs() >= TAP_REACH;
        let since = now - finger.last_time;
        if since > 0.0 {
            finger.speed = (finger.last - y) / row_height / since;
            (finger.last, finger.last_time) = (y, now);
        }
        if finger.moved {
            let wanted = finger.place + (finger.start - y) / row_height;
            let inside = wanted.max(ends.0 as f64).min(ends.1.max(ends.0) as f64);
            self.place = inside + (wanted - inside) * PAST_END_SHARE;
        }
    }

    /// The finger is lifted at `y`, `middle` being the middle of the wheel: a throw, or a tap on a row.
    pub(super) fn let_go(&mut self, y: f64, middle: f64, row_height: f64, ends: Ends, now: f64) {
        let Some(finger) = self.finger.take() else {
            return;
        };
        if finger.moved {
            let resting = now - finger.last_time >= REST_SECONDS;
            let speed = if resting { 0.0 } else { finger.speed };
            self.turn_to(nearest(self.place + speed * COAST_SECONDS, ends), speed, now, true);
            return;
        }
        let tapped = (self.place + (y - middle) / row_height).round() as isize;
        let row = if (ends.0..=ends.1).contains(&tapped) {
            tapped
        } else {
            nearest(self.place, ends)
        };
        if finger.caught || row as f64 != self.place {
            self.turn_to(row, 0.0, now, true);
        }
    }

    /// The finger is taken away by something else.
    pub(super) fn cancel(&mut self, ends: Ends, now: f64) {
        if self.finger.take().is_some_and(|finger| finger.moved || finger.caught) {
            self.turn_to(nearest(self.place, ends), 0.0, now, true);
        }
    }

    /// Moves a wheel that turns by itself on to `now`: fast at first, slowing to a stop.
    pub(super) fn step(&mut self, now: f64) -> Option<Rested> {
        let turning = self.turning?;
        let done = ((now - turning.start) / turning.seconds).clamp(0.0, 1.0);
        let to = turning.to as f64;
        self.place = to + (turning.from - to) * (1.0 - done).powi(3);
        (done >= 1.0).then(|| {
            self.turning = None;
            Rested {
                row: turning.to,
                by_player: turning.by_player,
            }
        })
    }
}
