//! Runtime logging, test line watches, and end-of-run milestone summaries.
//!
//! Used across the iOS crate via `crate::log!`, `loader::report::finish`, and `LineWatch`.
//! Writes to standard error and `IOS_LOG_FILE`, notifies `fw::touch` of each log line, and saves
//! crash reports for the Android app when a game stops with a nonzero exit code.
//!
//! Main parts, in order: `log!` macro, shared log/milestone statics and `LineWatch`, crash helper
//! re-exports, public reporting entry points, private log/report helpers, and unit tests.

use std::io::Write;
use std::sync::Mutex;

pub use super::crash::{call_chain, install_crash_handler, read_word, schedule_stack_dump, schedule_test_crash};

/// Logs one formatted line prefixed with `[ios <thread_id>]`.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::loader::report::line(&format!($($arg)*))
    };
}

/// Number of recent log lines kept in memory while a test watches for output.
const LINES_KEPT: usize = 512;

static OUTPUT_LOCK: Mutex<()> = Mutex::new(());
static MILESTONE: Mutex<Option<(bool, String)>> = Mutex::new(None);
static RUN_LOOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RECENT: Mutex<Recent> = Mutex::new(Recent {
    lines: std::collections::VecDeque::new(),
    written: 0,
});
static RECENT_CHANGED: std::sync::Condvar = std::sync::Condvar::new();
/// Whether a test is waiting for log lines; when false, no lines are buffered in memory.
static LINES_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The phone app's write end of the game-stopped notification pipe, or `-1`.
static NOTICE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

struct Recent {
    lines: std::collections::VecDeque<(u64, String)>,
    written: u64,
}

/// Watches the log for a substring so tests react immediately instead of sleeping.
#[derive(Clone, Copy)]
pub struct LineWatch {
    /// Sequence number of the last log line this watch has moved past.
    seen: u64,
}

impl LineWatch {
    /// Starts watching lines written from now on; earlier lines do not match.
    pub fn now() -> Self {
        LINES_WANTED.store(true, std::sync::atomic::Ordering::Relaxed);
        let recent = RECENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        LineWatch { seen: recent.written }
    }

    /// Waits up to `limit` for a log line containing `text` and advances past it.
    ///
    /// Returns whether a matching line arrived before `limit`. A later wait also inspects lines
    /// written after the previous match so sequential test steps stay ordered.
    pub fn wait_for(&mut self, text: &str, limit: std::time::Duration) -> bool {
        let give_up = std::time::Instant::now() + limit;
        let mut recent = RECENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            let found = recent
                .lines
                .iter()
                .find(|(number, line)| *number > self.seen && line.contains(text));
            if let Some((number, _)) = found {
                self.seen = *number;
                return true;
            }
            let remaining = give_up.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                // Move past lines checked during this wait so a later wait cannot match them.
                self.seen = recent.written;
                return false;
            }
            recent = RECENT_CHANGED
                .wait_timeout(recent, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

/// Returns seconds elapsed since the iOS layer started logging.
pub fn seconds_since_start() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

/// Marks that the game reached the main iOS run loop.
pub fn reached_run_loop() {
    RUN_LOOP.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Stops the run with exit code 0 when a log line contains `IOS_STOP_AFTER`.
pub fn stop_when_line_appears() {
    let Ok(text) = std::env::var("IOS_STOP_AFTER") else {
        return;
    };
    if text.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        // The one-hour limit only triggers if the line never arrives.
        if LineWatch::now().wait_for(&text, std::time::Duration::from_secs(3600)) {
            line(&format!("stopping as asked: a line held \"{text}\" (IOS_STOP_AFTER)"));
            finish(0);
        }
    });
}

/// Writes one log line and forwards it to the touch-test line watcher.
pub fn line(text: &str) {
    write_line(text);
    // Notify after releasing the output lock so test taps waiting on this line can run now.
    crate::apple::screens::touch::line_logged(text);
}

/// Records whether `didFinishLaunching` ran inside game code and at which location.
pub fn reached_did_finish(in_game: bool, place: &str) {
    *MILESTONE.lock().unwrap() = Some((in_game, place.to_string()));
}

/// Creates a pipe the phone screen watches for unexpected stops and returns its read end.
///
/// When the game stops with a nonzero code, one byte is written (`1` if a report was saved,
/// `2` otherwise) so the phone UI can show an error message before exiting.
pub fn notice_pipe() -> i32 {
    let mut pipe_ends = [-1i32; 2];
    if unsafe { libc::pipe2(pipe_ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return -1;
    }
    NOTICE.store(pipe_ends[1], std::sync::atomic::Ordering::SeqCst);
    pipe_ends[0]
}

/// Prints the end-of-run milestone summary, saves any error report, and exits the process.
///
/// On Android with a nonzero code, the process notifies the phone screen via `notice_pipe` and
/// pauses on worker threads so the player can read the dialog before the process ends.
pub fn finish(code: i32) -> ! {
    static ONCE: Mutex<bool> = Mutex::new(false);
    {
        let mut done = ONCE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *done {
            wait_for_first_stop();
            unsafe { libc::_exit(code) };
        }
        *done = true;
    }
    super::output::drain();
    let mut summary = String::new();
    if let Some(report) = super::load::LOAD_REPORT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        summary += &format!(
            "imports: {} functions and {} data found; {} functions, {} data, {} classes missing; {} weak imports left empty; {} name constants made\n",
            report.functions_found,
            report.data_found,
            report.functions_missing.len(),
            report.data_missing.len(),
            report.classes_missing.len(),
            report.weak_left_empty.len(),
            report.data_named.len()
        );
        if std::env::var_os("IOS_LIST_MISSING").is_some() {
            summary += &format!(
                "missing functions: {}\n",
                report.functions_missing.iter().cloned().collect::<Vec<_>>().join(" ")
            );
            summary += &format!(
                "missing data: {}\n",
                report.data_missing.iter().cloned().collect::<Vec<_>>().join(" ")
            );
            summary += &format!(
                "missing classes: {}\n",
                report.classes_missing.iter().cloned().collect::<Vec<_>>().join(" ")
            );
            summary += &format!(
                "weak imports left empty: {}\n",
                report.weak_left_empty.iter().cloned().collect::<Vec<_>>().join(" ")
            );
            summary += &format!(
                "name constants made: {}\n",
                report.data_named.iter().cloned().collect::<Vec<_>>().join(" ")
            );
        }
    }
    let hits = super::trap::hits();
    if !hits.is_empty() {
        summary += "missing functions reached (calls):";
        for (name, count) in &hits {
            summary += &format!(" {name}({count})");
        }
        summary += "\n";
    }
    let methods = crate::apple_objects::runtime::missing_methods();
    if !methods.is_empty() {
        summary += "missing methods reached (calls):";
        for (name, count) in &methods {
            summary += &format!(" {name}({count})");
        }
        summary += "\n";
    }
    match MILESTONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        Some((true, place)) => summary += &format!("MILESTONE: the game's own didFinishLaunching code ran ({place})\n"),
        Some((false, place)) => {
            summary += &format!("milestone not met: didFinishLaunching is not game code ({place})\n")
        }
        None => summary += "milestone not met: didFinishLaunching was not reached\n",
    }
    if RUN_LOOP.load(std::sync::atomic::Ordering::Relaxed) {
        summary += &format!(
            "MILESTONE: start-up finished and the run loop ran ({} timer calls)\n",
            crate::apple::core_data::run_loop::timers_fired()
        );
    }
    if crate::iphone_32bit::main_image().is_some() {
        summary += &format!("translator fallbacks: {}\n", arm32_bridge::translator::fallback_count());
        // A crash can stop a thread while it holds these lists, so they are read without waiting.
        match arm32_bridge::iphone_32bit::missing_lists_without_waiting() {
            Some((calls, library)) => summary += &missing_32_bit_summary(&calls, &library),
            None => summary += "32-bit missing functions reached: the list was busy when the game stopped\n",
        }
    }
    let frames = crate::apple::graphics::eagl::frames_shown();
    if frames > 0 {
        summary += &format!("MILESTONE: the game showed {frames} frames\n");
    }
    for text in summary.lines() {
        line(text);
    }
    arm32_bridge::engine::missing_list::save_now();
    let _ = std::io::stderr().flush();
    let notice = NOTICE.load(std::sync::atomic::Ordering::SeqCst);
    // The phone's main thread draws the error dialog, so it cannot pause waiting for itself.
    let main_thread = unsafe { libc::gettid() == libc::getpid() };
    if code != 0 && notice >= 0 && !main_thread {
        let saved = save_report();
        unsafe {
            libc::alarm(0);
            let byte = if saved { 1u8 } else { 2u8 };
            if libc::write(notice, [byte].as_ptr() as *const libc::c_void, 1) == 1 {
                loop {
                    libc::pause();
                }
            }
        }
    } else if code != 0 {
        save_report();
    }
    unsafe { libc::_exit(code) };
}

/// Pauses secondary threads after a stop so the first stopping thread can show the Android dialog.
pub(super) fn wait_for_first_stop() {
    let main_thread = unsafe { libc::gettid() == libc::getpid() };
    if NOTICE.load(std::sync::atomic::Ordering::SeqCst) >= 0 && !main_thread {
        loop {
            unsafe { libc::pause() };
        }
    }
}

/// The 32-bit runner's missing functions the game called and C++ library imports nothing gave.
///
/// Each call reads `name(count @ caller)`, where `caller` is the game's return address of the
/// first call, so a crash report names the exact missing piece and where the game asked for it.
fn missing_32_bit_summary(calls: &[arm32_bridge::iphone_32bit::MissingCall], library: &[String]) -> String {
    let mut summary = String::new();
    if !calls.is_empty() {
        summary += "32-bit missing functions reached (calls):";
        for call in calls {
            summary += &format!(" {}({} @ {:#010x})", call.name, call.count, call.caller);
        }
        summary += "\n";
    }
    if !library.is_empty() {
        summary += &format!("32-bit C++ library missing imports: {}\n", library.join(" "));
    }
    summary
}

/// Opens the optional `IOS_LOG_FILE` used on Android where stderr is not saved.
///
/// Opening it also asks the shared engine to copy its own log lines into the file.
fn log_file() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: std::sync::OnceLock<Option<Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("IOS_LOG_FILE")?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(Mutex::new)?;
        arm32_bridge::engine::log::mirror_to(engine_line);
        Some(file)
    })
    .as_ref()
}

/// Copies one shared-engine log line into `IOS_LOG_FILE` (the engine already wrote it to stderr).
fn engine_line(text: &str) {
    let Some(file) = log_file() else {
        return;
    };
    let _guard = OUTPUT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let thread_id = unsafe { libc::gettid() };
    if let Ok(mut file) = file.try_lock() {
        let _ = writeln!(file, "[ios {thread_id}] {text}");
    }
}

fn write_line(text: &str) {
    let _guard = OUTPUT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let thread_id = unsafe { libc::gettid() };
    let _ = writeln!(std::io::stderr(), "[ios {thread_id}] {text}");
    if let Some(file) = log_file() {
        if let Ok(mut file) = file.try_lock() {
            let _ = writeln!(file, "[ios {thread_id}] {text}");
        }
    }
    if LINES_WANTED.load(std::sync::atomic::Ordering::Relaxed) {
        let mut recent = RECENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        recent.written += 1;
        let number = recent.written;
        recent.lines.push_back((number, text.to_string()));
        while recent.lines.len() > LINES_KEPT {
            recent.lines.pop_front();
        }
        drop(recent);
        RECENT_CHANGED.notify_all();
    }
}

/// Copies the run log into `IOS_REPORT_DIR` so the player can read it without root access.
fn save_report() -> bool {
    let (Some(folder), Some(log)) = (std::env::var_os("IOS_REPORT_DIR"), std::env::var_os("IOS_LOG_FILE")) else {
        return false;
    };
    let name = std::env::var("IOS_GAME_NAME")
        .unwrap_or_else(|_| "game".into())
        .replace('/', "-");
    let mut stamp = [0u8; 32];
    let written = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut parts);
        libc::strftime(
            stamp.as_mut_ptr() as *mut libc::c_char,
            stamp.len(),
            c"%Y-%m-%d %H%M%S".as_ptr(),
            &parts,
        )
    };
    let stamp = String::from_utf8_lossy(&stamp[..written]);
    let target = std::path::Path::new(&folder).join(format!("{name} {stamp}.txt"));
    let _ = std::fs::create_dir_all(&folder);
    match std::fs::copy(&log, &target) {
        Ok(_) => {
            line(&format!("report saved: {}", target.display()));
            true
        }
        Err(error) => {
            line(&format!("report not saved to {}: {error}", target.display()));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The crash summary names every missing 32-bit call with its count and caller, in the form
    /// `tools/test_ipa_batch.py` reads.
    #[test]
    fn missing_32_bit_summary_keeps_every_call_and_count() {
        let call = |name: &str, count, caller| arm32_bridge::iphone_32bit::MissingCall {
            name: name.into(),
            registers: [0; 4],
            caller,
            count,
        };
        let calls = [call("CFStringFoo", 3, 0x1abcd), call("TiBar", 1, 0x10)];
        let summary = missing_32_bit_summary(&calls, &["_ZNSt3foo".to_string()]);
        assert!(summary.contains("CFStringFoo(3 @ 0x0001abcd)"), "{summary}");
        assert!(summary.contains("TiBar(1 @ 0x00000010)"), "{summary}");
        assert!(summary.contains("_ZNSt3foo"), "{summary}");
        assert_eq!(missing_32_bit_summary(&[], &[]), "", "nothing missing adds no lines");
    }

    #[test]
    fn line_wait_catches_line_written_after_start() {
        let mut watch = LineWatch::now();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(30));
            line("line wait test: the menu is ready");
        });
        assert!(watch.wait_for("the menu is ready", Duration::from_millis(400)));
    }

    #[test]
    fn line_wait_gives_up_at_limit() {
        let mut watch = LineWatch::now();
        assert!(!watch.wait_for("a line this test never writes", Duration::from_millis(200)));
    }

    #[test]
    fn line_wait_ignores_lines_written_before_start() {
        line("line wait test: an old line");
        let mut watch = LineWatch::now();
        assert!(!watch.wait_for("an old line", Duration::from_millis(200)));
    }

    #[test]
    fn line_wait_sees_line_written_during_previous_wait() {
        let mut watch = LineWatch::now();
        // Both lines arrive before the first wait inspects them, so the second wait still sees it.
        line("line wait test: the first gate");
        line("line wait test: the second gate");
        assert!(watch.wait_for("the first gate", Duration::from_millis(400)));
        assert!(
            watch.wait_for("the second gate", Duration::from_millis(0)),
            "a later wait looks at the lines the earlier wait went past"
        );
    }
}
