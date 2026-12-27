//! Frame silos, which keep sample buffers by time, and multi-pass storage.
//!
//! Used by `super::register`. Uses `crate::apple::media::core_video` and
//! `crate::apple::shared::{held, type_ids}`.
//!
//! Main parts, in order: status codes, the silo, `register`, filling it, reading it back, and the
//! storage.

use std::sync::{Mutex, MutexGuard};

use crate::apple::media::core_video::{
    combine_times, compare_times, released, retained, with_sample_ref, CmTime, CmTimeRange,
};
use crate::apple::shared::held::Kind;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const PARAMETER_WRONG: i32 = -12902;
const INVALID_TIME_STAMP: i32 = -12216;

#[derive(Default)]
struct Kept {
    /// Ordered by presentation time.
    samples: Vec<(CmTime, Id)>,
    /// What the next pass is to fill, and the latest time it has reached.
    wanted: Vec<CmTimeRange>,
    reached: Option<CmTime>,
}

struct Silo {
    kept: Mutex<Kept>,
}

impl Silo {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for Silo {
    fn drop(&mut self) {
        let kept = self.kept.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        for (_, sample) in kept.samples.drain(..) {
            released(sample);
        }
    }
}

/// The storage a multi-pass encoder would write its notes into; these encoders write none.
struct Storage;

static SILOS: Kind<Silo> = Kind::new("VTFrameSilo");
static STORAGES: Kind<Storage> = Kind::new("VTMultiPassStorage");

/// Registers the silo and storage functions.
pub(super) fn register(registry: &mut Registry) {
    SILOS.define();
    STORAGES.define();
    for (name, function) in [
        ("VTFrameSiloGetTypeID", silo_type as usize),
        ("VTFrameSiloCreate", create_silo as usize),
        ("VTFrameSiloAddSampleBuffer", add as usize),
        ("VTFrameSiloSetTimeRangesForNextPass", set_ranges as usize),
        ("VTFrameSiloGetProgressOfCurrentPass", progress as usize),
        ("VTFrameSiloCallFunctionForEachSampleBuffer", call_function as usize),
        ("VTFrameSiloCallBlockForEachSampleBuffer", call_block as usize),
        ("VTMultiPassStorageGetTypeID", storage_type as usize),
        ("VTMultiPassStorageCreate", create_storage as usize),
        ("VTMultiPassStorageClose", close_storage as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn silo_type() -> usize {
    type_ids::register(SILOS.class())
}

extern "C" fn storage_type() -> usize {
    type_ids::register(STORAGES.class())
}

unsafe extern "C" fn create_silo(_allocator: usize, _file: Id, _range: CmTimeRange, _options: Id, out: *mut Id) -> i32 {
    if out.is_null() {
        return PARAMETER_WRONG;
    }
    *out = SILOS.make(Silo {
        kept: Mutex::new(Kept::default()),
    });
    0
}

extern "C" fn add(silo: Id, sample: Id) -> i32 {
    let Some(silo) = SILOS.value(silo) else {
        return PARAMETER_WRONG;
    };
    let Some(time) = with_sample_ref(sample, |entry| entry.time) else {
        return PARAMETER_WRONG;
    };
    if !time.is_numeric() {
        return INVALID_TIME_STAMP;
    }
    retained(sample);
    let mut kept = silo.kept();
    kept.reached = Some(time);
    match kept
        .samples
        .iter()
        .position(|(found, _)| compare_times(found, &time) >= 0)
    {
        Some(place) if compare_times(&kept.samples[place].0, &time) == 0 => {
            released(std::mem::replace(&mut kept.samples[place].1, sample));
        }
        Some(place) => kept.samples.insert(place, (time, sample)),
        None => kept.samples.push((time, sample)),
    }
    0
}

unsafe extern "C" fn set_ranges(silo: Id, count: isize, ranges: *const CmTimeRange) -> i32 {
    let Some(silo) = SILOS.value(silo) else {
        return PARAMETER_WRONG;
    };
    if count < 0 || (count > 0 && ranges.is_null()) {
        return PARAMETER_WRONG;
    }
    let mut kept = silo.kept();
    kept.wanted = if count == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(ranges, count as usize).to_vec()
    };
    kept.reached = None;
    0
}

/// How far the latest added sample has come through the ranges asked for.
unsafe extern "C" fn progress(silo: Id, out: *mut f32) -> i32 {
    let (Some(silo), false) = (SILOS.value(silo), out.is_null()) else {
        return PARAMETER_WRONG;
    };
    let kept = silo.kept();
    let total: f64 = kept.wanted.iter().map(|range| range.duration.seconds()).sum();
    let done: f64 = kept
        .wanted
        .iter()
        .map(|range| {
            let into = kept.reached.map_or(0.0, |time| time.seconds() - range.start.seconds());
            into.clamp(0.0, range.duration.seconds())
        })
        .sum();
    *out = if total > 0.0 { (done / total) as f32 } else { 0.0 };
    0
}

/// The samples shown within `range`; a range with no length means all of them.
fn within(silo: Id, range: CmTimeRange) -> Option<Vec<Id>> {
    let kept = SILOS.value(silo)?.kept();
    let all = !range.duration.is_numeric() || range.duration.value <= 0;
    let end = combine_times(&range.start, &range.duration, false);
    let chosen = kept
        .samples
        .iter()
        .filter(|(time, _)| all || (compare_times(time, &range.start) >= 0 && compare_times(time, &end) < 0));
    Some(chosen.map(|&(_, sample)| sample).collect())
}

extern "C" fn call_function(
    silo: Id,
    range: CmTimeRange,
    refcon: usize,
    callback: Option<extern "C" fn(usize, Id) -> i32>,
) -> i32 {
    let (Some(samples), Some(callback)) = (within(silo, range), callback) else {
        return PARAMETER_WRONG;
    };
    samples
        .into_iter()
        .map(|sample| callback(refcon, sample))
        .find(|&status| status != 0)
        .unwrap_or(0)
}

unsafe extern "C" fn call_block(silo: Id, range: CmTimeRange, handler: usize) -> i32 {
    let (Some(samples), false) = (within(silo, range), handler == 0) else {
        return PARAMETER_WRONG;
    };
    let header = handler as *const BlockHeader;
    let run: extern "C" fn(usize, Id) -> i32 = std::mem::transmute((*header).invoke);
    samples
        .into_iter()
        .map(|sample| run(handler, sample))
        .find(|&status| status != 0)
        .unwrap_or(0)
}

unsafe extern "C" fn create_storage(
    _allocator: usize,
    _file: Id,
    _range: CmTimeRange,
    _options: Id,
    out: *mut Id,
) -> i32 {
    if out.is_null() {
        return PARAMETER_WRONG;
    }
    *out = STORAGES.make(Storage);
    0
}

extern "C" fn close_storage(storage: Id) -> i32 {
    STORAGES.value(storage).map_or(PARAMETER_WRONG, |_| 0)
}
