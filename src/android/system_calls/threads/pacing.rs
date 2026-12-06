//! Frame-rate limiter adjustment, sleep, and spin-yield pacing for guest threads.
//!
//! Used by `super::handler`, `super::super::egl` (`frame_shown`, `target_window_refresh_rate`),
//! and `crate::android::app` (`target_window_refresh_rate`, `TARGET_REFRESH_RATE`). Uses
//! `crate::engine::{log, runtime}`, `crate::translator::property`, and
//! `super::super::signals::any_pending`.
//!
//! Short sleeps on the render thread are shortened to match the screen's refresh rate (or a
//! per-game `debug.arm32bridge.unlock.<package>` cap), and tight `sched_yield` loops rest briefly
//! to avoid burning a full CPU core.
//!
//! Main parts, in order: `TARGET_REFRESH_RATE` and `Pacing` state, `frame_shown`, sleep/yield
//! `handler` dispatch, and frame-limiter / rest helpers.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::signals;
use crate::engine::log;
use crate::engine::runtime::{self, mem, without_gil, ArgSource, GuestCpu, Handler, Ret, Uc};
use crate::handler;
use crate::translator;

/// The refresh rate asked for on game surfaces, and the frame rate frame
/// limiters are raised to.
pub const TARGET_REFRESH_RATE: f32 = 120.0;

/// Frames further apart than this are not one running game loop.
const PACING_NEAR: Duration = Duration::from_millis(100);

/// Frame timing on the thread that shows frames (see `frame_limit`).
struct Pacing {
    /// When the last frame was shown (eglSwapBuffers returned).
    last: Option<Instant>,
    /// Stats mode: when this frame's first limiter sleep started and its last ended.
    sleep_start: Option<Instant>,
    sleep_end: Option<Instant>,
    /// Stats mode: (work before the limiter sleep, time after it) per frame, newest last.
    split: VecDeque<(Duration, Duration)>,
    /// Game work after the limiter sleep until the frame was shown, last 8 frames.
    after: VecDeque<Duration>,
}

thread_local! {
    static PACING: RefCell<Pacing> = const {
        RefCell::new(Pacing {
            last: None,
            sleep_start: None,
            sleep_end: None,
            split: VecDeque::new(),
            after: VecDeque::new(),
        })
    };
}

/// Called by eglSwapBuffers on the thread that showed the frame.
pub fn frame_shown() {
    let now = Instant::now();
    PACING.with(|pacing| {
        let pacing = &mut *pacing.borrow_mut();
        if let Some(last) = pacing.last.filter(|last| now - *last < PACING_NEAR) {
            if let Some(end) = pacing.sleep_end {
                if pacing.after.len() == 8 {
                    pacing.after.pop_front();
                }
                pacing.after.push_back(now.saturating_duration_since(end));
            }
            if runtime::stats_enabled() {
                note_frame_split(pacing, last, now);
            }
        }
        pacing.last = Some(now);
        pacing.sleep_start = None;
        pacing.sleep_end = None;
    });
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "sched_yield" => handler!(|uc, args| {
            yield_or_rest();
            Ret::U32(0)
        }),
        "nanosleep" => handler!(|uc, args| {
            let request = args.u32();
            let seconds = mem().read_u32(request) as i32 as i64;
            let nanoseconds = mem().read_u32(request + 4) as i32 as i64;
            let wait = Duration::from_secs(seconds.max(0) as u64) + Duration::from_nanos(nanoseconds.max(0) as u64);
            note_sleep(uc, wait);
            guest_sleep(frame_limit(wait));
            Ret::U32(0)
        }),
        "clock_nanosleep" => handler!(|uc, args| {
            let (clock, flags, request) = (args.i32(), args.u32(), args.u32());
            let seconds = mem().read_u32(request) as i32 as i64;
            let nanoseconds = mem().read_u32(request + 4) as i32 as i64;
            let mut wait = Duration::from_secs(seconds.max(0) as u64) + Duration::from_nanos(nanoseconds.max(0) as u64);
            if flags & 1 != 0 {
                let mut now: libc::timespec = unsafe { std::mem::zeroed() };
                unsafe { libc::clock_gettime(clock, &mut now) };
                let now =
                    Duration::from_secs(now.tv_sec.max(0) as u64) + Duration::from_nanos(now.tv_nsec.max(0) as u64);
                wait = wait.saturating_sub(now);
            }
            note_sleep(uc, wait);
            guest_sleep(frame_limit(wait));
            Ret::U32(0)
        }),
        "usleep" => handler!(|uc, args| {
            let microseconds = args.u32();
            note_sleep(uc, Duration::from_micros(microseconds as u64));
            guest_sleep(frame_limit(Duration::from_micros(microseconds as u64)));
            Ret::U32(0)
        }),
        "sleep" => handler!(|uc, args| {
            let seconds = args.u32();
            guest_sleep(Duration::from_secs(seconds as u64));
            Ret::U32(0)
        }),
        _ => None,
    }
}

/// Yields the thread, adding a brief sleep if it spins tightly on `sched_yield`.
///
/// Wait loops that only yield and check the clock can peg a CPU core when nothing else is
/// runnable. After 16 yields in a row spaced under 1 ms apart, each yield sleeps 500 us instead,
/// while short lock spins remain full speed.
fn yield_or_rest() {
    const STREAK: u32 = 16;
    const GAP: Duration = Duration::from_millis(1);
    const REST: Duration = Duration::from_micros(500);
    thread_local! {
        static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
        static RUN: Cell<u32> = const { Cell::new(0) };
    }
    let now = Instant::now();
    let close = LAST
        .with(|last| last.replace(Some(now)))
        .is_some_and(|last| now - last < GAP);
    let run = RUN.with(|run| {
        let value = if close { run.get().saturating_add(1) } else { 0 };
        run.set(value);
        value
    });
    if run >= STREAK {
        without_gil(|| std::thread::sleep(REST));
        // The sleep itself must not end the streak.
        LAST.with(|last| last.set(Some(Instant::now())));
    } else {
        without_gil(std::thread::yield_now);
    }
}

/// Stats mode: every 2 s, the last 16 frames as (work before the limiter
/// sleep, time after it) in ms. Long "before" = slow game work; long "after" =
/// waiting on something the game started before sleeping.
fn note_frame_split(pacing: &mut Pacing, last: Instant, now: Instant) {
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    let split = match (pacing.sleep_start, pacing.sleep_end) {
        (Some(start), Some(end)) => (start - last, now.saturating_duration_since(end)),
        _ => (now - last, Duration::ZERO),
    };
    if pacing.split.len() == 16 {
        pacing.split.pop_front();
    }
    pacing.split.push_back(split);
    if FRAMES.fetch_add(1, Ordering::Relaxed).is_multiple_of(120) {
        let frames: Vec<_> = pacing
            .split
            .iter()
            .map(|(before, after)| (before.as_millis(), after.as_millis()))
            .collect();
        log::line(&format!(
            "[pacing] last frames (ms before/after the limiter sleep): {frames:?}"
        ));
    }
}

/// Preferred display refresh rate for `Surface` / `ANativeWindow`, honoring `debug.arm32bridge.unlock.<package>`.
///
/// Returns `None` when the per-game property is set to `0` (keep the game's original pacing),
/// `Some(fps)` for an explicit positive rate, or `Some(TARGET_REFRESH_RATE)` (120 Hz) by default.
pub fn target_window_refresh_rate() -> Option<f32> {
    static RATE: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *RATE.get_or_init(|| {
        let (_, value) = read_unlock_setting();
        parse_unlock_refresh_rate(value.as_deref())
    })
}

fn read_unlock_setting() -> (String, Option<String>) {
    // Only a per-game setting changes it (debug.arm32bridge.unlock.<package>); there is no global cap.
    let package = std::fs::read("/proc/self/cmdline")
        .ok()
        .and_then(|line| {
            line.split(|&byte| byte == 0)
                .next()
                .map(|name| String::from_utf8_lossy(name).into_owned())
        })
        .unwrap_or_default();
    let setting = format!("debug.arm32bridge.unlock.{package}");
    let value = translator::property(&setting).filter(|value| !value.trim().is_empty());
    (setting, value)
}

fn parse_unlock_refresh_rate(raw: Option<&str>) -> Option<f32> {
    match raw.map(str::trim) {
        Some("0") => None,
        Some(text) => match text.parse::<f32>() {
            Ok(fps) if fps.is_finite() && fps > 1.0 => Some(fps),
            _ => Some(TARGET_REFRESH_RATE),
        },
        None => Some(TARGET_REFRESH_RATE),
    }
}

/// Adjusts a render-thread sleep to match the target screen refresh rate or per-game cap.
///
/// Sleeps up to 100 ms made within 100 ms of the last frame are shortened to finish one target
/// refresh after that frame, and are never lengthened. Setting
/// `debug.arm32bridge.unlock.<package>=0` keeps the game's original cap, and `=<fps>` sets a
/// cap rounded to whole screen refreshes.
fn frame_limit(wait: Duration) -> Duration {
    static FRAME: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    let frame = *FRAME.get_or_init(|| {
        let refresh = Duration::from_secs_f32(1.0 / TARGET_REFRESH_RATE);
        let (setting, value) = read_unlock_setting();
        let frame = match parse_unlock_refresh_rate(value.as_deref()) {
            None => None,
            Some(fps) if (fps - TARGET_REFRESH_RATE).abs() < 0.01 => Some(refresh),
            Some(fps) => {
                let refreshes = (1.0 / f64::from(fps) / refresh.as_secs_f64() - 0.01).ceil().max(1.0);
                Some(refresh.mul_f64(refreshes))
            }
        };
        log::line(&match frame {
            None => format!("[bridge] game frame limiters kept ({setting}=0)"),
            Some(frame) => {
                format!(
                    "[bridge] game frame limiters raised to {:.0} fps ({setting}=0 keeps them, =<fps> caps)",
                    1.0 / frame.as_secs_f64()
                )
            }
        });
        frame
    });
    let Some(frame) = frame else { return wait };
    if wait > PACING_NEAR {
        return wait;
    }
    PACING.with(|pacing| {
        let pacing = &mut *pacing.borrow_mut();
        let Some(last) = pacing.last else { return wait };
        let now = Instant::now();
        if now - last > PACING_NEAR {
            return wait;
        }
        // The game still works after its sleep (Pirates: 3-7 ms) before the frame
        // is shown, so the sleep ends that much before the frame is due: ending it
        // at the due time made 60 fps caps run at 40 (16.7 ms + the work after it
        // missed a refresh). Work after the sleep: 2nd longest of the last 8 frames,
        // at most half a frame (it may include waiting for work the sleep let run).
        let ahead = after_estimate(&pacing.after).min(frame / 2);
        let sleep = (last + frame - ahead).saturating_duration_since(now).min(wait);
        if pacing.sleep_start.is_none() {
            pacing.sleep_start = Some(now);
        }
        pacing.sleep_end = Some(now + sleep);
        sleep
    })
}

/// A high estimate of the game's work after its limiter sleep (zero until 3 frames are known).
fn after_estimate(after: &VecDeque<Duration>) -> Duration {
    if after.len() < 3 {
        return Duration::ZERO;
    }
    let mut sorted: Vec<Duration> = after.iter().copied().collect();
    sorted.sort_unstable();
    sorted[sorted.len() * 3 / 4]
}

/// Stats mode: which guest code sleeps, and for how long (finds frame limiters).
/// Logs each caller's first three sleeps and then every 500th.
fn note_sleep(uc: &Uc, wait: Duration) {
    if !runtime::stats_enabled() {
        return;
    }
    static CALLERS: Mutex<Option<HashMap<u32, u64>>> = Mutex::new(None);
    let caller = uc.reg(14);
    let count = {
        let mut callers = CALLERS.lock().unwrap();
        let count = callers.get_or_insert_with(HashMap::new).entry(caller).or_insert(0);
        *count += 1;
        *count
    };
    if count <= 3 || count % 500 == 0 {
        let thread = std::thread::current();
        log::line(&format!(
            "[sleep] {} us from {caller:#010x} on {} (call {count})",
            wait.as_micros(),
            thread.name().unwrap_or("?")
        ));
    }
}

fn guest_sleep(duration: Duration) {
    let deadline = Instant::now() + duration;
    loop {
        let finished = without_gil(|| {
            let mut slept_once = false;
            loop {
                let now = Instant::now();
                if now >= deadline {
                    return true;
                }
                if slept_once && signals::any_pending() {
                    return false;
                }
                std::thread::sleep((deadline - now).min(Duration::from_millis(1)));
                slept_once = true;
            }
        });
        if finished {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlock_setting_parses_refresh_rates() {
        assert_eq!(parse_unlock_refresh_rate(None), Some(TARGET_REFRESH_RATE));
        assert_eq!(parse_unlock_refresh_rate(Some("0")), None);
        assert_eq!(parse_unlock_refresh_rate(Some(" 0 ")), None);
        assert_eq!(parse_unlock_refresh_rate(Some("60")), Some(60.0));
        assert_eq!(parse_unlock_refresh_rate(Some("90.5")), Some(90.5));
        assert_eq!(parse_unlock_refresh_rate(Some("inf")), Some(TARGET_REFRESH_RATE));
        assert_eq!(parse_unlock_refresh_rate(Some("NaN")), Some(TARGET_REFRESH_RATE));
        assert_eq!(parse_unlock_refresh_rate(Some("-60")), Some(TARGET_REFRESH_RATE));
        assert_eq!(parse_unlock_refresh_rate(Some("invalid")), Some(TARGET_REFRESH_RATE));
    }
}
