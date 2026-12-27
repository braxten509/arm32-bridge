//! `AVSampleBufferRenderSynchronizer`: drives a shared `CMTimebase` across audio/video renderers.
//!
//! Used by `super::{audio, mod, video}` to synchronize sample-buffer playback rates, time anchors,
//! renderer lists, and periodic/boundary time observers.
//!
//! Uses `super::{audio, video}`, `crate::apple::media::core_video`, `crate::apple::core_data`,
//! `crate::apple::shared`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: notification/poll constants and state types, `register`, shared timebase
//! creation helper, synchronizer methods, and time-observer scheduling.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::{audio, video};
use crate::apple::core_data::run_loop::{post, post_after, Work};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{self, CmTime};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols;

const RATE_CHANGED_NOTIFICATION: &str = "AVSampleBufferRenderSynchronizerRateDidChangeNotification";
const SOONEST_POLL_SECONDS: f64 = 0.01;
const LATEST_POLL_SECONDS: f64 = 0.25;

struct SynchronizerState {
    timebase: Id,
    renderers: Vec<Id>,
    delays_rate_change: bool,
}

impl Drop for SynchronizerState {
    fn drop(&mut self) {
        counted::release(self.timebase);
        for renderer in self.renderers.drain(..) {
            counted::release(renderer);
        }
    }
}

#[derive(Clone)]
enum Moments {
    Every(f64),
    At(Vec<f64>),
}

struct SyncObserver {
    synchronizer: Id,
    queue: usize,
    block: usize,
    moments: Moments,
    seen: Option<f64>,
}

static SYNCHRONIZERS: Kind<Mutex<SynchronizerState>> = Kind::new("AVSampleBufferRenderSynchronizer");
static OBSERVERS: Mutex<Option<HashMap<Id, SyncObserver>>> = Mutex::new(None);

/// Registers `AVSampleBufferRenderSynchronizer` and its observer token class.
pub(super) fn register() {
    SYNCHRONIZERS.define();
    let class = SYNCHRONIZERS.class();
    methods(
        class,
        &[
            ("init", sync_init as usize),
            ("timebase", sync_timebase as usize),
            ("rate", sync_rate as usize),
            ("setRate:", sync_set_rate as usize),
            ("setRate:time:", sync_set_rate_time as usize),
            ("setRate:time:atHostTime:", sync_set_rate_time_host as usize),
            ("currentTime", sync_current_time as usize),
            ("delaysRateChangeUntilHasSufficientMediaData", sync_delays as usize),
            (
                "setDelaysRateChangeUntilHasSufficientMediaData:",
                sync_set_delays as usize,
            ),
            ("renderers", sync_renderers as usize),
            ("addRenderer:", sync_add_renderer as usize),
            (
                "removeRenderer:atTime:withCompletionHandler:",
                sync_remove_renderer as usize,
            ),
            (
                "addPeriodicTimeObserverForInterval:queue:usingBlock:",
                sync_add_periodic as usize,
            ),
            (
                "addBoundaryTimeObserverForTimes:queue:usingBlock:",
                sync_add_boundary as usize,
            ),
            ("removeTimeObserver:", sync_remove_observer as usize),
        ],
    );
    counted::count_class(define_class("_GBSyncTimeObserver", "NSObject", 8));
}

/// Creates a `+1` retained `CMTimebase` driven by the host clock, starting paused at time zero.
pub(super) fn create_host_timebase() -> Id {
    let (Some((clock_address, _)), Some((create_address, _))) = (
        symbols::lookup("CMClockGetHostTimeClock"),
        symbols::lookup("CMTimebaseCreateWithSourceClock"),
    ) else {
        return 0;
    };
    let get_clock: extern "C" fn() -> Id = unsafe { std::mem::transmute(clock_address) };
    let create_base: extern "C" fn(usize, Id, *mut Id) -> i32 = unsafe { std::mem::transmute(create_address) };
    let mut timebase: Id = 0;
    if create_base(0, get_clock(), &mut timebase) == 0 {
        timebase
    } else {
        0
    }
}

fn timebase_set_rate(timebase: Id, rate: f64) {
    if let Some((address, _)) = symbols::lookup("CMTimebaseSetRate") {
        let setter: extern "C" fn(Id, f64) -> i32 = unsafe { std::mem::transmute(address) };
        let _ = setter(timebase, rate);
    }
}

fn timebase_set_time(timebase: Id, time: CmTime) {
    if let Some((address, _)) = symbols::lookup("CMTimebaseSetTime") {
        let setter: extern "C" fn(Id, CmTime) -> i32 = unsafe { std::mem::transmute(address) };
        let _ = setter(timebase, time);
    }
}

fn timebase_set_rate_and_anchor(timebase: Id, rate: f64, time: CmTime, host_time: CmTime) {
    if let Some((address, _)) = symbols::lookup("CMTimebaseSetRateAndAnchorTime") {
        let setter: extern "C" fn(Id, f64, CmTime, CmTime) -> i32 = unsafe { std::mem::transmute(address) };
        let _ = setter(timebase, rate, time, host_time);
    }
}

fn post_rate_changed(synchronizer: Id) {
    counted::retain(synchronizer);
    post(Work::Native(Box::new(move || {
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let name = string::make(RATE_CHANGED_NOTIFICATION);
        runtime::send(center, "postNotificationName:object:", &[name, synchronizer]);
        counted::release(name);
        counted::release(synchronizer);
    })));
}

extern "C" fn sync_init(this: Id, _: Sel) -> Id {
    let timebase = create_host_timebase();
    SYNCHRONIZERS.adopt(
        this,
        Mutex::new(SynchronizerState {
            timebase,
            renderers: Vec::new(),
            delays_rate_change: true,
        }),
    )
}

extern "C" fn sync_timebase(this: Id, _: Sel) -> Id {
    SYNCHRONIZERS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).timebase
    })
}

extern "C" fn sync_rate(this: Id, _: Sel) -> f32 {
    let timebase = sync_timebase(this, 0);
    if timebase == 0 {
        return 0.0;
    }
    core_video::effective_rate(timebase) as f32
}

extern "C" fn sync_set_rate(this: Id, _: Sel, rate: f32) {
    let timebase = sync_timebase(this, 0);
    if timebase == 0 {
        return;
    }
    let old = core_video::effective_rate(timebase) as f32;
    timebase_set_rate(timebase, f64::from(rate));
    if (old - rate).abs() > f32::EPSILON {
        post_rate_changed(this);
    }
}

extern "C" fn sync_set_rate_time(this: Id, _: Sel, rate: f32, time: CmTime) {
    let timebase = sync_timebase(this, 0);
    if timebase == 0 {
        return;
    }
    let old = core_video::effective_rate(timebase) as f32;
    if time.is_numeric() {
        timebase_set_time(timebase, time);
    }
    timebase_set_rate(timebase, f64::from(rate));
    if (old - rate).abs() > f32::EPSILON {
        post_rate_changed(this);
    }
}

extern "C" fn sync_set_rate_time_host(this: Id, _: Sel, rate: f32, time: CmTime, host_time: CmTime) {
    let timebase = sync_timebase(this, 0);
    if timebase == 0 {
        return;
    }
    let old = core_video::effective_rate(timebase) as f32;
    if time.is_numeric() && host_time.is_numeric() {
        timebase_set_rate_and_anchor(timebase, f64::from(rate), time, host_time);
    } else {
        if time.is_numeric() {
            timebase_set_time(timebase, time);
        }
        timebase_set_rate(timebase, f64::from(rate));
    }
    if (old - rate).abs() > f32::EPSILON {
        post_rate_changed(this);
    }
}

extern "C" fn sync_current_time(this: Id, _: Sel) -> CmTime {
    let timebase = sync_timebase(this, 0);
    if timebase == 0 {
        return CmTime::INVALID;
    }
    core_video::timebase_time(timebase)
}

extern "C" fn sync_delays(this: Id, _: Sel) -> bool {
    SYNCHRONIZERS.value(this).is_some_and(|lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .delays_rate_change
    })
}

extern "C" fn sync_set_delays(this: Id, _: Sel, delays: bool) {
    if let Some(lock) = SYNCHRONIZERS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .delays_rate_change = delays;
    }
}

extern "C" fn sync_renderers(this: Id, _: Sel) -> Id {
    let Some(lock) = SYNCHRONIZERS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let list = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .renderers
        .clone();
    collections::array_autoreleased(&list)
}

extern "C" fn sync_add_renderer(this: Id, _: Sel, renderer: Id) {
    if renderer == 0 {
        return;
    }
    let Some(lock) = SYNCHRONIZERS.value(this) else {
        return;
    };
    let timebase = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.renderers.contains(&renderer) {
            return;
        }
        state.renderers.push(counted::retain(renderer));
        state.timebase
    };
    if !audio::attach_timebase(renderer, timebase) {
        let _ = video::attach_timebase(renderer, timebase);
    }
}

extern "C" fn sync_remove_renderer(this: Id, _: Sel, renderer: Id, _at_time: CmTime, handler: usize) {
    if let Some(lock) = SYNCHRONIZERS.value(this) {
        let removed = {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let before = state.renderers.len();
            state.renderers.retain(|&existing| existing != renderer);
            state.renderers.len() < before
        };
        if removed {
            let fresh = create_host_timebase();
            if !audio::attach_timebase(renderer, fresh) {
                let _ = video::attach_timebase(renderer, fresh);
            }
            counted::release(fresh);
            counted::release(renderer);
        }
    }
    done_blocks::tell(handler, &[1]);
}

fn observers() -> MutexGuard<'static, Option<HashMap<Id, SyncObserver>>> {
    OBSERVERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn drop_observer(token: Id) {
    let gone = observers().as_mut().and_then(|table| table.remove(&token));
    if let Some(gone) = gone {
        block_release(gone.block as *mut BlockHeader);
    }
}

fn add_observer(synchronizer: Id, queue: usize, block: usize, moments: Moments) -> Id {
    let token = runtime::alloc_instance(runtime::class_named("_GBSyncTimeObserver"));
    counted::track(token, drop_observer);
    if block != 0 {
        let observer = SyncObserver {
            synchronizer,
            queue,
            block: block_copy(block as *mut BlockHeader) as usize,
            moments,
            seen: None,
        };
        observers().get_or_insert_with(HashMap::new).insert(token, observer);
        post_after(0.0, Box::new(move || poll_observer(token)));
    }
    counted::autorelease(token)
}

extern "C" fn sync_add_periodic(this: Id, _: Sel, interval: CmTime, queue: usize, block: usize) -> Id {
    let seconds = if interval.is_numeric() {
        interval.seconds().max(SOONEST_POLL_SECONDS)
    } else {
        f64::INFINITY
    };
    add_observer(this, queue, block, Moments::Every(seconds))
}

extern "C" fn sync_add_boundary(this: Id, _: Sel, times: Id, queue: usize, block: usize) -> Id {
    let selector = runtime::sel("CMTimeValue");
    let values: Vec<f64> = collections::array_items(times)
        .into_iter()
        .filter_map(|item| {
            let implementation = runtime::imp_for(item, selector)?;
            let read: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
            let time = read(item, selector);
            time.is_numeric().then(|| time.seconds())
        })
        .collect();
    add_observer(this, queue, block, Moments::At(values))
}

extern "C" fn sync_remove_observer(_this: Id, _: Sel, token: Id) {
    drop_observer(token);
}

fn poll_observer(token: Id) {
    let Some(synchronizer) = observers()
        .as_ref()
        .and_then(|table| table.get(&token))
        .map(|observer| observer.synchronizer)
    else {
        return;
    };
    let timebase = sync_timebase(synchronizer, 0);
    if timebase == 0 {
        return;
    }
    let rate = core_video::effective_rate(timebase);
    let now_time = core_video::timebase_time(timebase);
    let mut next_delay = LATEST_POLL_SECONDS;
    if rate != 0.0 && now_time.is_numeric() {
        next_delay = fire_if_reached(token, now_time.seconds(), now_time);
    }
    post_after(
        next_delay.clamp(SOONEST_POLL_SECONDS, LATEST_POLL_SECONDS),
        Box::new(move || poll_observer(token)),
    );
}

fn fire_if_reached(token: Id, now: f64, time: CmTime) -> f64 {
    let (queue, block, moments, seen) = {
        let mut guard = observers();
        let Some(observer) = guard.as_mut().and_then(|table| table.get_mut(&token)) else {
            return LATEST_POLL_SECONDS;
        };
        let block = block_copy(observer.block as *mut BlockHeader) as usize;
        (
            observer.queue,
            block,
            observer.moments.clone(),
            observer.seen.replace(now),
        )
    };
    let (count, next_delay) = match &moments {
        Moments::Every(interval) => {
            let step = (now / interval).floor();
            let changed = seen.is_none_or(|previous| (previous / interval).floor() != step);
            (usize::from(changed), (step + 1.0) * interval - now)
        }
        Moments::At(times) => {
            let from = seen.filter(|&previous| previous <= now).unwrap_or(-1.0);
            let hits = times.iter().filter(|&&target| from < target && target <= now).count();
            let next = times
                .iter()
                .map(|target| target - now)
                .filter(|&remaining| remaining > 0.0)
                .fold(LATEST_POLL_SECONDS, f64::min);
            (hits, next)
        }
    };
    let periodic = matches!(moments, Moments::Every(_));
    let call = move || {
        for _ in 0..count {
            let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
            if periodic {
                let invoke: extern "C" fn(usize, CmTime) = unsafe { std::mem::transmute(invoke) };
                invoke(block, time);
            } else {
                let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute(invoke) };
                invoke(block);
            }
        }
        block_release(block as *mut BlockHeader);
    };
    if queue == 0 || count == 0 {
        call();
    } else {
        done_blocks::run(queue, call);
    }
    next_delay
}
