//! Display refresh timing aligned with the run loop's monotonic clock.
//!
//! Used by `crate::apple::core_data::run_loop::timer` (for `CADisplayLink` ticks) and
//! `crate::apple::screens::controls` (scroll pacing). Uses `crate::apple::core_data::run_loop` for the
//! fallback refresh period and Android's `libandroid.so` Choreographer when running on a phone.
//!
//! An iPhone's `CADisplayLink` fires once per display refresh with that refresh's timestamp; a
//! self-paced timer slowly drifts against real refreshes and intermittently drops or doubles frames.
//! On Android a helper thread listens to Choreographer; elsewhere an even grid stands in.
//!
//! Main parts, in order: refresh statics, public grid queries (`grid`, `next_on_grid`,
//! `last_on_grid`), Android Choreographer listener (`listen`, `choreographer`), and unit tests.

use crate::apple::core_data::run_loop;
use std::sync::atomic::{AtomicU64, Ordering};

/// Rounding slack so a timestamp a hair short of a refresh tick still counts as on that tick.
const GRID_EPSILON: f64 = 1e-9;

/// Newest refresh timestamp and refresh period (seconds stored as `f64` bits; `0` = not heard).
static NEWEST: AtomicU64 = AtomicU64::new(0);
static PERIOD: AtomicU64 = AtomicU64::new(0);

/// Returns `(origin, period)` for the display refresh grid on the run loop's clock.
pub fn grid() -> (f64, f64) {
    #[cfg(target_os = "android")]
    listen();
    let period = f64::from_bits(PERIOD.load(Ordering::Relaxed));
    let period = if period > 0.0 {
        period
    } else {
        run_loop::refresh_seconds()
    };
    (f64::from_bits(NEWEST.load(Ordering::Relaxed)), period)
}

/// Returns the first time on the grid through `origin`, spaced by `step`, strictly after `time`.
pub fn next_on_grid(origin: f64, step: f64, time: f64) -> f64 {
    last_on_grid(origin, step, time) + step
}

/// Returns the last time on the grid through `origin`, spaced by `step`, at or before `time`.
pub fn last_on_grid(origin: f64, step: f64, time: f64) -> f64 {
    origin + ((time - origin) / step + GRID_EPSILON).floor() * step
}

/// Starts listening for Android display refreshes once on a dedicated background thread.
#[cfg(target_os = "android")]
fn listen() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        if let Err(error) = std::thread::Builder::new()
            .name("ios-refreshes".into())
            .spawn(|| unsafe { choreographer::hear() })
        {
            crate::log!("graphics: can't hear the screen's refreshes ({error}); an even grid stands in");
        }
    });
}

/// Android Choreographer bridge using `libandroid.so` on a thread with its own `ALooper`.
///
/// Receives a callback at each display refresh with a `CLOCK_MONOTONIC` timestamp matching the run
/// loop's clock, plus refresh-rate change notifications when supported.
#[cfg(target_os = "android")]
mod choreographer {
    use super::{NEWEST, PERIOD};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const NANOSECONDS_PER_SECOND: f64 = 1e9;
    const NANOSECONDS_PER_MILLISECOND: f64 = 1e6;

    type Callback = extern "C" fn(i64, *mut c_void);
    type Post = unsafe extern "C" fn(*mut c_void, Callback, *mut c_void);

    static CHOREOGRAPHER: AtomicUsize = AtomicUsize::new(0);
    static POST: AtomicUsize = AtomicUsize::new(0);

    pub unsafe fn hear() {
        let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
        let find = |name: &std::ffi::CStr| {
            if library.is_null() {
                std::ptr::null_mut()
            } else {
                libc::dlsym(library, name.as_ptr())
            }
        };
        let (prepare, poll, instance, post) = (
            find(c"ALooper_prepare"),
            find(c"ALooper_pollOnce"),
            find(c"AChoreographer_getInstance"),
            find(c"AChoreographer_postFrameCallback64"),
        );
        if [prepare, poll, instance, post].iter().any(|symbol| symbol.is_null()) {
            crate::log!("graphics: no Choreographer; an even grid stands in for the screen's refreshes");
            return;
        }
        let prepare: unsafe extern "C" fn(i32) -> *mut c_void = std::mem::transmute(prepare);
        let poll: unsafe extern "C" fn(i32, *mut i32, *mut i32, *mut *mut c_void) -> i32 = std::mem::transmute(poll);
        let instance: unsafe extern "C" fn() -> *mut c_void = std::mem::transmute(instance);
        prepare(0);
        let choreographer = instance();
        if choreographer.is_null() {
            crate::log!(
                "graphics: no Choreographer for this thread; an even grid stands in for the screen's refreshes"
            );
            return;
        }
        CHOREOGRAPHER.store(choreographer as usize, Ordering::Relaxed);
        POST.store(post as usize, Ordering::Relaxed);
        let rate = find(c"AChoreographer_registerRefreshRateCallback");
        if !rate.is_null() {
            let rate: unsafe extern "C" fn(*mut c_void, Callback, *mut c_void) = std::mem::transmute(rate);
            rate(choreographer, on_rate, std::ptr::null_mut());
        }
        on_frame_post();
        crate::log!("graphics: display links follow the screen's refreshes (Choreographer)");
        loop {
            poll(-1, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        }
    }

    fn on_frame_post() {
        let post: Post = unsafe { std::mem::transmute(POST.load(Ordering::Relaxed)) };
        unsafe {
            post(
                CHOREOGRAPHER.load(Ordering::Relaxed) as *mut c_void,
                on_frame,
                std::ptr::null_mut(),
            )
        };
    }

    extern "C" fn on_frame(nanoseconds: i64, _: *mut c_void) {
        NEWEST.store(
            (nanoseconds as f64 / NANOSECONDS_PER_SECOND).to_bits(),
            Ordering::Relaxed,
        );
        on_frame_post();
    }

    extern "C" fn on_rate(nanoseconds: i64, _: *mut c_void) {
        if nanoseconds > 0 {
            PERIOD.store(
                (nanoseconds as f64 / NANOSECONDS_PER_SECOND).to_bits(),
                Ordering::Relaxed,
            );
            crate::log!(
                "graphics: the screen refreshes every {:.2} ms",
                nanoseconds as f64 / NANOSECONDS_PER_MILLISECOND
            );
        }
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// Late calls still snap onto the display refresh grid instead of drifting off it.
    #[own_test]
    fn late_frames_stay_on_the_refreshes() {
        let (origin, step) = (10.0, 0.01);
        for (time, next, last) in [
            (10.0, 10.01, 10.0),
            (10.0012, 10.01, 10.0),
            (10.0251, 10.03, 10.02),
            (9.995, 10.0, 9.99),
        ] {
            assert!(
                (next_on_grid(origin, step, time) - next).abs() < 1e-9,
                "next after {time}"
            );
            assert!((last_on_grid(origin, step, time) - last).abs() < 1e-9, "last at {time}");
        }
    }
}
