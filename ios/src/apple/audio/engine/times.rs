//! `AVAudioTime`: a moment as a frame number, as the device's clock, or both.
//!
//! Used by `super::{player_objects, node_objects, news}`. Uses `crate::apple_system::mach` for the
//! device's clock, whose ticks are nanoseconds here.
//!
//! Main parts, in order: `Moment` and its table, making moments, and the Objective-C handlers.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

pub const TICKS_PER_SECOND: f64 = 1e9;

/// Which parts of an `AudioTimeStamp` count.
const STAMP_FRAME_VALID: u32 = 1;
const STAMP_HOST_VALID: u32 = 2;

#[derive(Clone, Copy, Debug, Default)]
pub struct Moment {
    pub frame: Option<i64>,
    pub rate: f64,
    pub host: Option<u64>,
}

/// Apple's C time stamp.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TimeStamp {
    frame: f64,
    host: u64,
    rate_scalar: f64,
    word_clock: u64,
    film_time: [u64; 3],
    flags: u32,
    reserved: u32,
}

impl Moment {
    pub fn stamp(&self) -> TimeStamp {
        TimeStamp {
            frame: self.frame.unwrap_or(0) as f64,
            host: self.host.unwrap_or(0),
            flags: self.frame.map_or(0, |_| STAMP_FRAME_VALID) | self.host.map_or(0, |_| STAMP_HOST_VALID),
            ..TimeStamp::default()
        }
    }
}

static MOMENTS: Mutex<Option<HashMap<Id, Moment>>> = Mutex::new(None);

fn moments() -> MutexGuard<'static, Option<HashMap<Id, Moment>>> {
    MOMENTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What an `AVAudioTime` says; `None` for nil.
pub fn moment_of(time: Id) -> Option<Moment> {
    moments().as_ref()?.get(&time).copied()
}

/// Makes an autoreleased `AVAudioTime`.
pub fn make_time(moment: Moment) -> Id {
    counted::autorelease(fill(
        runtime::alloc_instance(runtime::class_named("AVAudioTime")),
        moment,
    ))
}

fn fill(this: Id, moment: Moment) -> Id {
    moments().get_or_insert_with(HashMap::new).insert(this, moment);
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            moments().as_mut().and_then(|moments| moments.remove(&gone));
        });
    }
    this
}

pub(super) fn register() {
    let class = define_class("AVAudioTime", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithHostTime:", init_host as usize),
            ("initWithSampleTime:atRate:", init_frame as usize),
            ("initWithHostTime:sampleTime:atRate:", init_both as usize),
            ("initWithAudioTimeStamp:sampleRate:", init_stamp as usize),
            ("isHostTimeValid", is_host_valid as usize),
            ("hostTime", host_time as usize),
            ("isSampleTimeValid", is_frame_valid as usize),
            ("sampleTime", sample_time as usize),
            ("sampleRate", sample_rate as usize),
            ("audioTimeStamp", audio_time_stamp as usize),
            ("extrapolateTimeFromAnchor:", extrapolate as usize),
        ],
    );
    class_methods(
        class,
        &[
            ("timeWithHostTime:", time_host as usize),
            ("timeWithSampleTime:atRate:", time_frame as usize),
            ("timeWithHostTime:sampleTime:atRate:", time_both as usize),
            ("timeWithAudioTimeStamp:sampleRate:", time_stamp as usize),
            ("hostTimeForSeconds:", host_for_seconds as usize),
            ("secondsForHostTime:", seconds_for_host as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn at_host(host: u64) -> Moment {
    Moment {
        host: Some(host),
        ..Moment::default()
    }
}

fn at_frame(frame: i64, rate: f64) -> Moment {
    Moment {
        frame: Some(frame),
        rate,
        host: None,
    }
}

fn at_stamp(stamp: *const TimeStamp, rate: f64) -> Moment {
    if stamp.is_null() {
        return Moment::default();
    }
    let stamp = unsafe { stamp.read_unaligned() };
    Moment {
        frame: (stamp.flags & STAMP_FRAME_VALID != 0).then_some(stamp.frame as i64),
        rate,
        host: (stamp.flags & STAMP_HOST_VALID != 0).then_some(stamp.host),
    }
}

extern "C" fn init_host(this: Id, _: Sel, host: u64) -> Id {
    fill(this, at_host(host))
}

extern "C" fn init_frame(this: Id, _: Sel, frame: i64, rate: f64) -> Id {
    fill(this, at_frame(frame, rate))
}

extern "C" fn init_both(this: Id, _: Sel, host: u64, frame: i64, rate: f64) -> Id {
    fill(
        this,
        Moment {
            host: Some(host),
            ..at_frame(frame, rate)
        },
    )
}

extern "C" fn init_stamp(this: Id, _: Sel, stamp: *const TimeStamp, rate: f64) -> Id {
    fill(this, at_stamp(stamp, rate))
}

extern "C" fn time_host(_: Id, _: Sel, host: u64) -> Id {
    make_time(at_host(host))
}

extern "C" fn time_frame(_: Id, _: Sel, frame: i64, rate: f64) -> Id {
    make_time(at_frame(frame, rate))
}

extern "C" fn time_both(_: Id, _: Sel, host: u64, frame: i64, rate: f64) -> Id {
    make_time(Moment {
        host: Some(host),
        ..at_frame(frame, rate)
    })
}

extern "C" fn time_stamp(_: Id, _: Sel, stamp: *const TimeStamp, rate: f64) -> Id {
    make_time(at_stamp(stamp, rate))
}

extern "C" fn host_for_seconds(_: Id, _: Sel, seconds: f64) -> u64 {
    (seconds * TICKS_PER_SECOND).round() as u64
}

extern "C" fn seconds_for_host(_: Id, _: Sel, host: u64) -> f64 {
    host as f64 / TICKS_PER_SECOND
}

fn read(this: Id) -> Moment {
    moment_of(this).unwrap_or_default()
}

extern "C" fn is_host_valid(this: Id, _: Sel) -> bool {
    read(this).host.is_some()
}

extern "C" fn host_time(this: Id, _: Sel) -> u64 {
    read(this).host.unwrap_or(0)
}

extern "C" fn is_frame_valid(this: Id, _: Sel) -> bool {
    read(this).frame.is_some()
}

extern "C" fn sample_time(this: Id, _: Sel) -> i64 {
    read(this).frame.unwrap_or(0)
}

extern "C" fn sample_rate(this: Id, _: Sel) -> f64 {
    read(this).rate
}

extern "C" fn audio_time_stamp(this: Id, _: Sel) -> TimeStamp {
    read(this).stamp()
}

/// Works out the missing half of a moment from another one that knows both.
extern "C" fn extrapolate(this: Id, _: Sel, anchor: Id) -> Id {
    let (moment, anchor_moment) = (read(this), read(anchor));
    let (Some(anchor_frame), Some(anchor_host)) = (anchor_moment.frame, anchor_moment.host) else {
        return 0;
    };
    let rate = anchor_moment.rate;
    if rate <= 0.0 {
        return 0;
    }
    match (moment.frame, moment.host) {
        (Some(_), Some(_)) => this,
        (Some(frame), None) => {
            let ticks = (frame - anchor_frame) as f64 / rate * TICKS_PER_SECOND;
            make_time(Moment {
                frame: Some(frame),
                rate,
                host: Some(anchor_host.saturating_add_signed(ticks as i64)),
            })
        }
        (None, Some(host)) => {
            let ticks = host as i64 - anchor_host as i64;
            make_time(Moment {
                frame: Some(anchor_frame + (ticks as f64 / TICKS_PER_SECOND * rate).round() as i64),
                rate,
                host: Some(host),
            })
        }
        (None, None) => 0,
    }
}
