//! OpenGL frame presentation pacing and active-buffer arbitration for a shared window.
//!
//! Used by `super::eagl` during `presentRenderbuffer:` and the main run loop's deferred swap
//! callback. Uses only the Rust standard library.
//!
//! A lone drawer presents immediately, matching iOS `presentRenderbuffer:`. Once two main-thread
//! drawers collide within half a refresh across consecutive refreshes (e.g. cross-fading screens),
//! each frame waits half a refresh so a closely following newer frame overwrites it.
//!
//! A lone drawer that never waits by itself (a game loop leaning on `presentRenderbuffer:` to pace
//! it) also draws close frames, but only close ones: its frames keep going at once, so that the
//! swap makes it wait for the screen.
//!
//! Frames from background threads present immediately because no run loop swaps on their behalf.
//!
//! Main parts, in order: shared idle timeout constant, `FrameSlots` (swap pacing), `FrameSources`
//! (front-buffer selection across layers), and unit tests.

/// How long a buffer that shows nothing counts as stopped (seconds).
const IDLE: f64 = 0.25;

/// This many close frames in a row come from one drawer running freely. Two drawers taking turns
/// leave a longer gap after each pair; one late refresh joins at most two pairs (three close gaps).
const FREE_RUNNING_FRAMES: u32 = 4;

/// Tracks a frame waiting in the window by the timestamp (in seconds) when it was drawn.
pub struct FrameSlots {
    waiting: Option<f64>,
    /// How long a frame waits for a newer one: half a refresh.
    hold: f64,
    /// When the last main-thread frame was drawn, when two last met, and until when frames wait.
    last_drawn: Option<f64>,
    last_met: Option<f64>,
    crowded_until: f64,
    /// Main-thread frames in a row that each came within `hold` of the one before.
    close_in_a_row: u32,
}

impl FrameSlots {
    /// Creates pacing state for a screen refreshing every `refresh` seconds.
    pub fn new(refresh: f64) -> FrameSlots {
        FrameSlots {
            waiting: None,
            hold: refresh / 2.0,
            last_drawn: None,
            last_met: None,
            crowded_until: f64::NEG_INFINITY,
            close_in_a_row: 0,
        }
    }

    /// Reports before drawing at `now` whether a waiting frame has expired and must swap first.
    ///
    /// A waiting frame still within its hold window is overwritten by the new draw instead.
    pub fn before_draw(&mut self, now: f64) -> bool {
        match self.due_at() {
            Some(due) if now >= due => {
                self.waiting = None;
                true
            }
            _ => false,
        }
    }

    /// Reports after drawing at `now` whether to swap immediately rather than holding the frame.
    ///
    /// Non-main-thread frames and uncontested single-drawer frames swap right away.
    pub fn after_draw(&mut self, now: f64, main_thread: bool) -> bool {
        if main_thread {
            if self.last_drawn.is_some_and(|last| now - last < self.hold) {
                // Met in this refresh and the one before: two drawers. One
                // late frame meeting the next on-time one is no reason to wait.
                if self.last_met.is_some_and(|met| now - met <= 3.0 * self.hold) {
                    self.crowded_until = now + IDLE;
                }
                self.last_met = Some(now);
                self.close_in_a_row = self.close_in_a_row.saturating_add(1);
                if self.close_in_a_row >= FREE_RUNNING_FRAMES {
                    // Holding its frames would also skip the swap that paces it.
                    self.crowded_until = f64::NEG_INFINITY;
                    self.last_met = None;
                }
            } else {
                self.close_in_a_row = 0;
            }
            self.last_drawn = Some(now);
        }
        // Shown now, it takes along anything drawn under it.
        let wait = main_thread && now < self.crowded_until;
        self.waiting = wait.then_some(now);
        !wait
    }

    /// Reports from the run loop at `now` whether the waiting frame is due on the screen.
    pub fn due(&mut self, now: f64) -> bool {
        self.before_draw(now)
    }

    /// Returns the timestamp when the waiting frame becomes due, if one is held.
    pub fn due_at(&self) -> Option<f64> {
        self.waiting.map(|drawn| drawn + self.hold)
    }

    /// Clears any waiting frame after the window surface goes away.
    pub fn forget(&mut self) {
        self.waiting = None;
    }
}

/// Arbitrates which active OpenGL picture buffer currently owns the shared host window.
///
/// On an iPhone each buffer belongs to its own layer, so a screen switch cross-fades the old
/// layer out while the new layer draws in. Here every buffer presents to one shared window.
///
/// The buffer that most recently started presenting owns the window; a buffer idle for longer than
/// `IDLE` reclaims ownership when it resumes.
pub struct FrameSources {
    /// Active source (layer ID, or context and renderbuffer) and last-presented time per source.
    front: Option<(usize, u32)>,
    last: Vec<((usize, u32), f64)>,
}

impl Default for FrameSources {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameSources {
    pub const fn new() -> FrameSources {
        FrameSources {
            front: None,
            last: Vec::new(),
        }
    }

    /// Reports whether a frame from `buffer` at `now` should reach the window.
    ///
    /// When `on_screen` is false the layer is detached from any window and is ignored.
    pub fn shows(&mut self, buffer: (usize, u32), now: f64, on_screen: bool) -> bool {
        if !on_screen {
            return false;
        }
        let before = self
            .last
            .iter()
            .find(|(stored, _)| *stored == buffer)
            .map(|&(_, at)| at);
        match self.last.iter_mut().find(|(stored, _)| *stored == buffer) {
            Some(entry) => entry.1 = now,
            None => self.last.push((buffer, now)),
        }
        self.last.retain(|&(_, at)| now - at <= IDLE);
        let starting = before.is_none_or(|at| now - at > IDLE);
        let front_drawing = self
            .front
            .is_some_and(|front| self.last.iter().any(|(stored, _)| *stored == front));
        if starting || !front_drawing || self.front == Some(buffer) {
            self.front = Some(buffer);
            return true;
        }
        false
    }

    /// Returns the source whose frames currently own the window.
    pub fn front(&self) -> Option<(usize, u32)> {
        self.front
    }

    /// Releases window ownership for `buffer` when its frame could not be presented.
    pub fn let_go(&mut self, buffer: (usize, u32)) {
        self.last.retain(|(stored, _)| *stored != buffer);
        if self.front == Some(buffer) {
            self.front = None;
        }
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// Two drawers taking turns within a refresh: only the newer drawer's frames reach the screen.
    ///
    /// Once two drawers collide across two consecutive refreshes, the second overwrites the first;
    /// frames from non-main threads still swap immediately.
    #[own_test]
    fn only_the_newest_of_close_frames_reaches_the_screen() {
        let mut slots = FrameSlots::new(0.010);
        let mut shown = Vec::new();
        let mut waiting = "";
        for tick in 0..6 {
            let start = f64::from(tick) * 0.010;
            for (name, at) in [("old", start), ("new", start + 0.002)] {
                // The run loop looks in before each drawer runs.
                if slots.due(at) || slots.before_draw(at) {
                    shown.push((tick, waiting));
                }
                if slots.after_draw(at, true) {
                    shown.push((tick, name));
                } else {
                    waiting = name;
                }
                if slots.due(at + 0.001) {
                    shown.push((tick, waiting));
                }
            }
            if tick >= 2 {
                assert!((slots.due_at().unwrap() - (start + 0.007)).abs() < 1e-9);
            }
            if slots.due(start + 0.0071) {
                shown.push((tick, waiting));
            }
        }
        let after_meeting: Vec<_> = shown.into_iter().filter(|&(tick, _)| tick >= 2).collect();
        assert_eq!(after_meeting, [(2, "new"), (3, "new"), (4, "new"), (5, "new")]);
        // Another thread's frame goes at once and leaves nothing waiting.
        assert!(slots.after_draw(1.011, false));
        assert_eq!(slots.due_at(), None);
        assert!(!slots.due(2.0));
    }

    /// A lone drawer's frames swap immediately even when one frame arrives late.
    ///
    /// Holding a lone drawer by half a refresh caused Android to miss roughly 10 refreshes per
    /// second, and an occasional 6 ms late frame colliding once must not activate holding.
    #[own_test]
    fn lone_drawers_frames_are_not_held() {
        let mut slots = FrameSlots::new(0.010);
        for tick in 0..30 {
            let at = 5.0 + f64::from(tick) * 0.010 + if tick % 6 == 0 { 0.006 } else { 0.0 };
            assert!(!slots.before_draw(at));
            assert!(slots.after_draw(at, true), "frame {tick} goes at once");
            assert_eq!(slots.due_at(), None);
        }
    }

    /// During a cross-fade screen switch, the newly started buffer takes over the window.
    ///
    /// When the original buffer later resumes after idling, it reclaims ownership from the second
    /// buffer immediately.
    #[own_test]
    fn the_newest_drawing_buffer_has_the_window() {
        let mut sources = FrameSources::new();
        let mut shown = Vec::new();
        let draw = |sources: &mut FrameSources, shown: &mut Vec<(u32, i32)>, buffer: u32, at: f64| {
            if sources.shows((0, buffer), at, true) {
                shown.push((buffer, (at * 1000.0).round() as i32));
            }
        };
        // Hall (1) alone, then the garden (2) starts at 100 ms; the two take
        // turns until the hall stops at 600 ms; the garden goes on.
        for i in 0..125 {
            let at = f64::from(i) * 0.008;
            if at < 0.6 {
                draw(&mut sources, &mut shown, 1, at);
            }
            if at >= 0.1 {
                draw(&mut sources, &mut shown, 2, at + 0.004);
            }
        }
        let garden_from = shown
            .iter()
            .find(|(buffer, _)| *buffer == 2)
            .map(|&(_, milliseconds)| milliseconds)
            .unwrap_or(i32::MAX);
        assert!(
            shown
                .iter()
                .filter(|(buffer, _)| *buffer == 1)
                .all(|&(_, milliseconds)| milliseconds < garden_from),
            "{shown:?}"
        );
        assert!(shown
            .iter()
            .any(|&(buffer, milliseconds)| buffer == 2 && milliseconds > 590));
        // Back to the hall at 1 s: both draw for a while, then the garden stops.
        shown.clear();
        for i in 0..75 {
            let at = 1.0 + f64::from(i) * 0.008;
            draw(&mut sources, &mut shown, 1, at);
            if at < 1.5 {
                draw(&mut sources, &mut shown, 2, at + 0.004);
            }
        }
        assert!(shown.iter().all(|(buffer, _)| *buffer == 1), "{shown:?}");
        assert_eq!(shown.len(), 75);
    }

    /// Off-screen buffers never take the window, and a failed presenter yields back to the previous one.
    #[own_test]
    fn only_buffers_on_screen_and_shown_keep_the_window() {
        let mut sources = FrameSources::new();
        assert!(sources.shows((0, 1), 0.0, true));
        assert!(sources.shows((0, 2), 0.004, true));
        // The old screen's layer is out of the window; the new one pauses.
        assert!(!sources.shows((0, 1), 0.008, false));
        assert!(!sources.shows((0, 1), 0.5, false));
        assert!(sources.shows((0, 2), 0.6, true));
        // A newcomer that could not take the window lets go of it.
        assert!(sources.shows((0, 3), 0.604, true));
        sources.let_go((0, 3));
        assert!(sources.shows((0, 2), 0.608, true), "the shown one goes on");
    }
}
