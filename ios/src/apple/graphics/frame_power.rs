//! Asks Android for more processor speed while a game's frames take longer than they may.
//!
//! Used by `super::eagl::present` after every shown frame. Uses Android's performance hints
//! (`APerformanceHint_*` of `libandroid.so`, Android 13) and `core_data::run_loop`.
//!
//! Android slows its processor to what the last moments needed, so a game just short of the screen's
//! rate can stay there on a half-asleep core. Told how long each frame's work took and how long it
//! may take, Android raises the speed only while the work runs over, and lowers it again after.
//!
//! Main parts, in order: `frame_shown` (the entry), `Pace` (what the frames aim for), the processor
//! time clocks, and `Session` (Android's side, absent on the PC). `IOS_FRAME_POWER=0` turns it off.

use crate::apple::core_data::run_loop;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const NANOSECONDS_PER_SECOND: f64 = 1e9;
/// The part of a frame's time its work may fill; the rest is for handing over between threads.
const WORK_SHARE: f64 = 0.8;
/// Weight of the newest frame in the average time between frames.
const NEWEST_WEIGHT: f64 = 1.0 / 32.0;
/// A longer gap is a pause or a loading screen, not the game's pace.
const LONGEST_GAP: f64 = 0.25;
/// How near the average must be to a whole number of screen refreshes for the game to be holding itself there.
const HELD_WITHIN: f64 = 0.03;

static POWER: Mutex<Option<Power>> = Mutex::new(None);

/// What is known of the thread that shows the frames.
struct Power {
    thread: i32,
    pace: Pace,
    worked: (f64, f64),
    session: Option<Session>,
}

/// Takes note of a frame just shown by this thread and tells Android how much work it was.
pub(super) fn frame_shown() {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| cfg!(target_os = "android") && std::env::var("IOS_FRAME_POWER").as_deref() != Ok("0")) {
        return;
    }
    let thread = unsafe { libc::gettid() };
    let worked = (own_seconds(), main_thread_seconds());
    let mut power = POWER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(known) = power.as_mut().filter(|known| known.thread == thread) else {
        let pace = Pace::new(run_loop::refresh_seconds());
        let session = Session::start(thread, pace.work_target());
        *power = Some(Power {
            thread,
            pace,
            worked,
            session,
        });
        return;
    };
    let work = (worked.0 - known.worked.0).max(worked.1 - known.worked.1);
    known.worked = worked;
    if known.pace.frame(Instant::now()) {
        if let Some(session) = &mut known.session {
            session.report(work, known.pace.work_target());
        }
    }
}

/// The time between a game's frames, and how long the work for one may take.
struct Pace {
    refresh: f64,
    average: f64,
    last: Option<Instant>,
}

impl Pace {
    fn new(refresh: f64) -> Pace {
        Pace {
            refresh,
            average: refresh,
            last: None,
        }
    }

    /// Counts a frame shown at `now`; false when it came after a pause.
    fn frame(&mut self, now: Instant) -> bool {
        let gap = self
            .last
            .replace(now)
            .map(|last| now.duration_since(last).as_secs_f64());
        let Some(gap) = gap.filter(|&gap| gap <= LONGEST_GAP) else {
            return false;
        };
        self.average += (gap - self.average) * NEWEST_WEIGHT;
        true
    }

    /// Seconds of work one frame may take: for every refresh, or for every few when the game holds itself to that.
    fn work_target(&self) -> f64 {
        let refreshes = (self.average / self.refresh).round().max(1.0);
        let held = (self.average / (refreshes * self.refresh) - 1.0).abs() <= HELD_WITHIN;
        self.refresh * if held { refreshes } else { 1.0 } * WORK_SHARE
    }
}

/// Processor time this thread has used, in seconds.
fn own_seconds() -> f64 {
    clock_seconds(libc::CLOCK_THREAD_CPUTIME_ID)
}

/// Processor time the main thread has used, in seconds.
fn main_thread_seconds() -> f64 {
    let mut clock = 0;
    match unsafe { libc::pthread_getcpuclockid(run_loop::main_thread_id() as libc::pthread_t, &mut clock) } {
        0 => clock_seconds(clock),
        _ => 0.0,
    }
}

fn clock_seconds(clock: libc::clockid_t) -> f64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(clock, &mut time) };
    time.tv_sec as f64 + time.tv_nsec as f64 / NANOSECONDS_PER_SECOND
}

/// Android's hint session for the main thread and the thread that shows the frames.
struct Session {
    handle: usize,
    target: i64,
    set_target: unsafe extern "C" fn(usize, i64) -> i32,
    report_work: unsafe extern "C" fn(usize, i64) -> i32,
    close: unsafe extern "C" fn(usize),
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe { (self.close)(self.handle) };
        }
    }
}

impl Session {
    /// Opens a session, or `None` when this device has no performance hints.
    fn start(thread: i32, target: f64) -> Option<Session> {
        type Manager = unsafe extern "C" fn() -> usize;
        type Create = unsafe extern "C" fn(usize, *const i32, usize, i64) -> usize;
        let target = (target * NANOSECONDS_PER_SECOND) as i64;
        let main = main_thread_number()?;
        let threads = [thread, main];
        let count = if thread == main { 1 } else { threads.len() };
        let session = unsafe {
            let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
            if library.is_null() {
                return None;
            }
            let find = |name: &std::ffi::CStr| {
                let found = libc::dlsym(library, name.as_ptr()) as usize;
                (found != 0).then_some(found)
            };
            let manager: Manager = std::mem::transmute(find(c"APerformanceHint_getManager")?);
            let create: Create = std::mem::transmute(find(c"APerformanceHint_createSession")?);
            let manager = manager();
            Session {
                handle: if manager != 0 {
                    create(manager, threads.as_ptr(), count, target)
                } else {
                    0
                },
                target,
                set_target: std::mem::transmute::<usize, unsafe extern "C" fn(usize, i64) -> i32>(find(
                    c"APerformanceHint_updateTargetWorkDuration",
                )?),
                report_work: std::mem::transmute::<usize, unsafe extern "C" fn(usize, i64) -> i32>(find(
                    c"APerformanceHint_reportActualWorkDuration",
                )?),
                close: std::mem::transmute::<usize, unsafe extern "C" fn(usize)>(find(
                    c"APerformanceHint_closeSession",
                )?),
            }
        };
        crate::log!(
            "graphics: Android {} how much work each frame is (threads {:?})",
            if session.handle != 0 { "is told" } else { "won't hear" },
            &threads[..count]
        );
        (session.handle != 0).then_some(session)
    }

    /// Reports a frame's work, after a new target when the game changed its pace.
    fn report(&mut self, work: f64, target: f64) {
        let target = (target * NANOSECONDS_PER_SECOND) as i64;
        let work = ((work * NANOSECONDS_PER_SECOND) as i64).max(1);
        unsafe {
            if target != self.target {
                self.target = target;
                (self.set_target)(self.handle, target);
            }
            (self.report_work)(self.handle, work);
        }
    }
}

/// The kernel's number for the main thread.
#[cfg(target_os = "android")]
fn main_thread_number() -> Option<i32> {
    extern "C" {
        fn pthread_gettid_np(thread: libc::pthread_t) -> libc::pid_t;
    }
    let number = unsafe { pthread_gettid_np(run_loop::main_thread_id() as libc::pthread_t) };
    (number > 0).then_some(number)
}

/// The PC has no performance hints to give the number to.
#[cfg(not(target_os = "android"))]
fn main_thread_number() -> Option<i32> {
    None
}
