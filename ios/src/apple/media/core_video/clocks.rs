//! `CMClock`, `CMTimebase`, and `CMSync`: the phone's clock and clocks a game can stop and set.
//!
//! Used by `super::register`. Uses `super::time`, `crate::apple::shared::{held, type_ids}`, and
//! `crate::apple_system::mach::now_nanos`.
//!
//! Main parts, in order: the two kinds, `register`, the host clock, timebases, and the calls
//! that take either.

use std::sync::{Mutex, OnceLock};

use super::time::{combine, time_convert_scale, time_from_seconds, CmTime, ROUND_HALF_AWAY};
use crate::apple::shared::held::Kind;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::now_nanos;
use crate::loader::symbols::Registry;

const NANOSECONDS: i32 = 1_000_000_000;
const PARAMETER_MISSING: i32 = -12748;

/// The one host clock holds nothing.
struct HostClock;

/// What a timebase showed at one moment of the clock it follows, and how fast it runs.
#[derive(Clone, Copy)]
struct Running {
    anchor: CmTime,
    source_seconds: f64,
    rate: f64,
}

struct Timebase {
    source: Id,
    running: Mutex<Running>,
}

impl Drop for Timebase {
    fn drop(&mut self) {
        counted::release(self.source);
    }
}

static CLOCKS: Kind<HostClock> = Kind::new("CMClock");
static TIMEBASES: Kind<Timebase> = Kind::new("CMTimebase");

/// Registers the clock functions.
pub(super) fn register(registry: &mut Registry) {
    CLOCKS.define();
    TIMEBASES.define();
    for (name, function) in [
        ("CMClockGetTypeID", clock_type as usize),
        ("CMClockGetHostTimeClock", host_clock as usize),
        ("CMClockGetTime", clock_time as usize),
        ("CMClockMakeHostTimeFromSystemUnits", time_of_units as usize),
        ("CMClockConvertHostTimeToSystemUnits", units_of_time as usize),
        ("CMClockGetAnchorTime", clock_anchor as usize),
        ("CMTimebaseGetTypeID", timebase_type as usize),
        ("CMTimebaseCreateWithMasterClock", create as usize),
        ("CMTimebaseCreateWithMasterTimebase", create as usize),
        ("CMTimebaseCreateWithSourceClock", create as usize),
        ("CMTimebaseCreateWithSourceTimebase", create as usize),
        ("CMTimebaseCopyMaster", copy_source as usize),
        ("CMTimebaseCopyMasterClock", copy_clock as usize),
        ("CMTimebaseCopySource", copy_source as usize),
        ("CMTimebaseCopySourceClock", copy_clock as usize),
        ("CMTimebaseCopyUltimateMasterClock", copy_clock as usize),
        ("CMTimebaseCopyUltimateSourceClock", copy_clock as usize),
        ("CMTimebaseGetMaster", get_source as usize),
        ("CMTimebaseGetMasterClock", get_clock as usize),
        ("CMTimebaseGetUltimateMasterClock", get_clock as usize),
        ("CMTimebaseGetTime", timebase_time as usize),
        ("CMTimebaseGetTimeWithTimeScale", timebase_time_in_scale as usize),
        ("CMTimebaseSetTime", set_time as usize),
        ("CMTimebaseSetAnchorTime", set_anchor as usize),
        ("CMTimebaseGetRate", get_rate as usize),
        ("CMTimebaseGetEffectiveRate", effective_rate as usize),
        ("CMTimebaseGetTimeAndRate", time_and_rate as usize),
        ("CMTimebaseSetRate", set_rate as usize),
        ("CMTimebaseSetRateAndAnchorTime", set_rate_and_anchor as usize),
        ("CMTimebaseNotificationBarrier", nothing as usize),
        ("CMSyncGetTime", sync_time as usize),
        ("CMSyncGetRelativeRate", relative_rate as usize),
        ("CMSyncConvertTime", convert_time as usize),
        ("CVGetCurrentHostTime", host_units as usize),
        ("CVGetHostClockFrequency", host_frequency as usize),
        ("CVGetHostClockMinimumTimeDelta", host_step as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn clock_type() -> usize {
    type_ids::register(CLOCKS.class())
}

extern "C" fn timebase_type() -> usize {
    type_ids::register(TIMEBASES.class())
}

extern "C" fn host_clock() -> Id {
    static CLOCK: OnceLock<Id> = OnceLock::new();
    *CLOCK.get_or_init(|| CLOCKS.make(HostClock))
}

fn host_time() -> CmTime {
    CmTime::new(now_nanos() as i64, NANOSECONDS)
}

extern "C" fn clock_time(_clock: Id) -> CmTime {
    host_time()
}

extern "C" fn time_of_units(units: u64) -> CmTime {
    CmTime::new(units as i64, NANOSECONDS)
}

extern "C" fn units_of_time(time: CmTime) -> u64 {
    let scaled = time_convert_scale(time, NANOSECONDS, ROUND_HALF_AWAY);
    if scaled.is_numeric() {
        scaled.value.max(0) as u64
    } else {
        0
    }
}

unsafe extern "C" fn clock_anchor(_clock: Id, clock: *mut CmTime, reference: *mut CmTime) -> i32 {
    let now = host_time();
    for place in [clock, reference] {
        if !place.is_null() {
            *place = now;
        }
    }
    0
}

extern "C" fn host_units() -> u64 {
    now_nanos()
}

extern "C" fn host_frequency() -> f64 {
    f64::from(NANOSECONDS)
}

extern "C" fn host_step() -> u32 {
    1
}

extern "C" fn nothing(_timebase: Id) -> i32 {
    0
}

/// A new timebase stands still at zero.
unsafe extern "C" fn create(_allocator: usize, source: Id, out: *mut Id) -> i32 {
    if out.is_null() || source == 0 {
        return PARAMETER_MISSING;
    }
    counted::retain(source);
    let running = Running {
        anchor: CmTime::new(0, NANOSECONDS),
        source_seconds: sync_time(source).seconds(),
        rate: 0.0,
    };
    *out = TIMEBASES.make(Timebase {
        source,
        running: Mutex::new(running),
    });
    0
}

fn running(timebase: Id) -> Option<(Id, Running)> {
    let timebase = TIMEBASES.value(timebase)?;
    let running = *timebase.running.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some((timebase.source, running))
}

/// Replaces what the timebase shows and how fast it runs, as of the source's present time.
fn change(timebase: Id, work: impl FnOnce(&mut Running)) -> i32 {
    let Some((source, mut present)) = running(timebase) else {
        return PARAMETER_MISSING;
    };
    let source_seconds = sync_time(source).seconds();
    present.anchor = shown(&present, source_seconds);
    present.source_seconds = source_seconds;
    work(&mut present);
    if let Some(timebase) = TIMEBASES.value(timebase) {
        *timebase.running.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = present;
    }
    0
}

fn shown(running: &Running, source_seconds: f64) -> CmTime {
    let passed = (source_seconds - running.source_seconds) * running.rate;
    if passed == 0.0 {
        return running.anchor;
    }
    combine(&running.anchor, &time_from_seconds(passed, NANOSECONDS), false)
}

extern "C" fn timebase_time(timebase: Id) -> CmTime {
    let Some((source, running)) = running(timebase) else {
        return CmTime::INVALID;
    };
    shown(&running, sync_time(source).seconds())
}

extern "C" fn timebase_time_in_scale(timebase: Id, scale: i32, method: u32) -> CmTime {
    time_convert_scale(timebase_time(timebase), scale, method)
}

extern "C" fn set_time(timebase: Id, time: CmTime) -> i32 {
    change(timebase, |running| running.anchor = time)
}

extern "C" fn set_anchor(timebase: Id, time: CmTime, source_time: CmTime) -> i32 {
    change(timebase, |running| {
        running.anchor = time;
        running.source_seconds = source_time.seconds();
    })
}

extern "C" fn get_rate(timebase: Id) -> f64 {
    running(timebase).map_or(0.0, |(_, running)| running.rate)
}

/// The rate against the host clock: the product along the chain of timebases.
extern "C" fn effective_rate(timebase: Id) -> f64 {
    running(timebase).map_or(1.0, |(source, running)| running.rate * effective_rate(source))
}

unsafe extern "C" fn time_and_rate(timebase: Id, time: *mut CmTime, rate: *mut f64) -> i32 {
    if !time.is_null() {
        *time = timebase_time(timebase);
    }
    if !rate.is_null() {
        *rate = get_rate(timebase);
    }
    0
}

extern "C" fn set_rate(timebase: Id, rate: f64) -> i32 {
    change(timebase, |running| running.rate = rate)
}

extern "C" fn set_rate_and_anchor(timebase: Id, rate: f64, time: CmTime, source_time: CmTime) -> i32 {
    change(timebase, |running| {
        *running = Running {
            anchor: time,
            source_seconds: source_time.seconds(),
            rate,
        };
    })
}

extern "C" fn get_source(timebase: Id) -> Id {
    running(timebase).map_or(0, |(source, _)| source)
}

extern "C" fn copy_source(timebase: Id) -> Id {
    counted::retain(get_source(timebase))
}

extern "C" fn get_clock(_timebase: Id) -> Id {
    host_clock()
}

extern "C" fn copy_clock(_timebase: Id) -> Id {
    counted::retain(host_clock())
}

/// The present time of a clock or a timebase.
extern "C" fn sync_time(clock_or_timebase: Id) -> CmTime {
    if TIMEBASES.value(clock_or_timebase).is_some() {
        timebase_time(clock_or_timebase)
    } else {
        host_time()
    }
}

extern "C" fn relative_rate(of: Id, to: Id) -> f64 {
    let base = effective_rate(to);
    if base == 0.0 {
        0.0
    } else {
        effective_rate(of) / base
    }
}

extern "C" fn convert_time(time: CmTime, from: Id, to: Id) -> CmTime {
    let past = combine(&time, &sync_time(from), true);
    let passed = time_from_seconds(past.seconds() * relative_rate(to, from), NANOSECONDS);
    combine(&sync_time(to), &passed, false)
}
