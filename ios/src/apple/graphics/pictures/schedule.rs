//! Frame pacing, sleep lookahead, draw-settled callbacks, and GL/live-scene presentation sync.
//!
//! Used by `core_data::run_loop` (`gap`), `loader::android` (`phone_put_up`), `graphics::eagl`
//! (`gl_committed`, `draw_soon`), `apple_system::threads` (`sleep_starting`), `fw::{controls,
//! touch, uikit}` (`draw_soon`, `on_next_draw`), `pictures::tick`, and unit tests.
//!
//! Uses `super::{encode, tick, transitions, types, verify}`, `crate::apple::core_data::{changes,
//! run_loop}`, `crate::apple::graphics::animation`, `crate::apple_objects::runtime`, and
//! `crate::fw::{controls, touch}`.
//!
//! Main parts, in order: lookahead/hold constants and shared sync globals, `Sent`/`GlCommit`/
//! `LiveUp` state machines, public hooks (`on_next_draw`, `sleep_starting`, `gl_committed`,
//! `phone_put_up`, `gap`, `draw_soon`), and internal pacing/GL visibility helpers.

use crate::doors::graphics as doors;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::encode::active;
use super::tick::{tick, ANIMATED_ON_SCREEN};
use super::transitions::LAST_SCREEN;
use super::types::{Node, Sampling};
use super::verify::{always_changing, commit_needed};
use crate::apple::core_data::{changes, run_loop};
use crate::apple::graphics::{animation, metal};
use crate::apple_objects::runtime::Id;

/// How far ahead coming frames are worked out: moving pictures keep moving
/// this long while the game thread is busy.
const AHEAD: f64 = 0.3;

/// The most coming frames one list carries. A long sleep (the game asleep on
/// the main thread) is covered at a coarser step rather than with thousands
/// of full screen lists.
pub(super) const MAX_AHEAD_FRAMES: usize = 240;

/// How far ahead the list of a tick that begins animations reaches.
///
/// Making and reading a full `AHEAD` list takes some 20-55 ms on the phone while the screen holds
/// its previous frame; Apple's render server starts animations within one frame, so the first tick
/// sends a short list and the next tick sends the full one.
pub(super) const FIRST_AHEAD: f64 = 0.1;

/// Longest a list is held back while picture files are still being written.
///
/// One or two pictures of a change arrive in milliseconds, while a burst of new pictures shows
/// whatever is ready after six frames at 60 Hz so taps stay responsive.
pub(super) const HOLD_MOST: Duration = Duration::from_millis(100);

/// Lines to log once the screen has drawn and settled after a change.
///
/// Tests tap on lines like `"screen shown: <class>"` and `"screen drawn after tap at x,y"`.
/// Each waits for a draw that changed something and then a screen check with nothing new (the
/// bool records whether a change came since).
static AFTER_DRAW: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

/// Whether the screen changed since it last settled.
static UNSETTLED: AtomicBool = AtomicBool::new(false);

/// Until when a coming-frames list must reach because the main thread is
/// about to sleep (media time); `None` otherwise.
pub(super) static SLEEP_UNTIL: Mutex<Option<f64>> = Mutex::new(None);

/// An animation was added: the next tick goes now, not up to 50 ms later.
pub(super) static DRAW_SOON: AtomicBool = AtomicBool::new(false);

/// Tracks which `CAEAGLLayer`s are live on the phone screen across pending lists.
pub(super) static GL_COMMIT: Mutex<GlCommit> = Mutex::new(GlCommit {
    on: None,
    waiting: VecDeque::new(),
    settling: None,
});

/// The list sent by the last tick that began animations, and when that tick
/// began (`IOS_DRAW_LOG=1` logs how long it took to reach the screen).
pub(super) static FRESH_SENT: Mutex<Option<(u64, Instant, f64)>> = Mutex::new(None);

/// When the pictures last changed (frame 0 of a list), for `gap`.
pub(super) static LAST_CHANGE: Mutex<Option<Instant>> = Mutex::new(None);

/// Tracks whether the list currently up on the phone is a live scene.
pub(super) static LIVE_UP: Mutex<LiveUp> = Mutex::new(LiveUp { live: None, up: 0 });

/// Identifier of the current Android `IosPicturesView`; acknowledgements from other views are ignored.
static CURRENT_VIEW: AtomicU64 = AtomicU64::new(0);

/// What was last sent with coming frames: each frame's time and lines.
pub(super) struct Sent {
    pub(super) frames: Vec<(f64, String)>,
}

impl Sent {
    /// It still holds at `start` (the same lines then) and reaches `until`.
    pub(super) fn holds(&self, start: f64, lines: &str, until: f64) -> bool {
        let reaches = self
            .frames
            .last()
            .is_some_and(|(frame_time, _)| *frame_time >= until - 1e-6);
        reaches
            && self
                .frames
                .iter()
                .any(|(frame_time, sent)| (frame_time - start).abs() < 1e-6 && sent == lines)
    }
}

/// Tracks which GL layers' frames are committed on the phone screen.
///
/// An iPhone shows a `CAEAGLLayer`'s frames from the commit that adds it until the commit that
/// removes it. Because the phone first decodes new pictures, a list's GL layers count once the
/// phone reports it put the list up (`phone_put_up`).
#[derive(Default)]
pub(super) struct GlCommit {
    /// The GL layers of the list up on the screen (`None` before the first).
    pub(super) on: Option<Vec<Id>>,
    /// Lists sent and not yet up: their number, when they went, their GL layers.
    pub(super) waiting: VecDeque<(u64, Instant, Vec<Id>)>,
    /// Layers shown before the phone's word, kept until the screen finishes settling.
    ///
    /// The phone reports a list as it hands it to the screen, which may present it a refresh or
    /// two later; holding the previous layers briefly stops a new GL frame landing on old UI.
    settling: Option<(Option<Vec<Id>>, Instant)>,
}

impl GlCommit {
    /// The longest a list waits for the phone's word before it counts as up
    /// anyway (a word lost, a list the phone dropped).
    const LONGEST: Duration = Duration::from_millis(250);

    /// A tick's GL layers, with the number of the list it `sent` (`None` when
    /// nothing went); `waits` when the screen says when a list is up.
    /// True when the layers whose frames show changed.
    pub(super) fn list(&mut self, layers: Vec<Id>, sent: Option<u64>, waits: bool, now: Instant) -> bool {
        match sent {
            Some(number) if waits => self.waiting.push_back((number, now, layers)),
            _ => match self.waiting.back_mut() {
                // The list on its way looks the same, so it stands for these layers too.
                Some((_, _, newest)) => *newest = layers,
                None => return self.put(layers),
            },
        }
        self.late(now)
    }

    /// Counts lists as up that waited `LONGEST` without the phone's word.
    ///
    /// Every tick asks this, also one with nothing new to list: a word that never comes would
    /// otherwise keep a game's frames off a still screen for good.
    /// True when the layers whose frames show changed.
    pub(super) fn late(&mut self, now: Instant) -> bool {
        match self
            .waiting
            .iter()
            .rposition(|(_, sent, _)| now.duration_since(*sent) >= Self::LONGEST)
        {
            Some(late) => self.up_to(late),
            None => false,
        }
    }

    /// The phone put list `number` up at `now` (it skips lists a newer one replaced).
    pub(super) fn shown(&mut self, number: u64, now: Instant) -> bool {
        let Some(index) = self.waiting.iter().rposition(|(waiting, _, _)| *waiting <= number) else {
            return false;
        };
        let before = match self.settling.take() {
            Some((before, until)) if now < until => before,
            _ => self.on.clone(),
        };
        let changed = self.up_to(index);
        if changed && before.is_some() && settle_time() > Duration::ZERO {
            self.settling = Some((before, now + settle_time()));
        }
        changed
    }

    /// Whether GL layer `layer`'s frames show at `now` (`None` before any list).
    pub(super) fn holds(&mut self, layer: Id, now: Instant) -> Option<bool> {
        let layers = match &self.settling {
            Some((before, until)) if now < *until => before,
            _ => &self.on,
        };
        layers.as_ref().map(|layers| layers.contains(&layer))
    }

    fn up_to(&mut self, index: usize) -> bool {
        let layers = self
            .waiting
            .drain(..=index)
            .next_back()
            .map(|(_, _, layers)| layers)
            .unwrap_or_default();
        self.put(layers)
    }

    fn put(&mut self, layers: Vec<Id>) -> bool {
        self.on.replace(layers.clone()).is_none_or(|before| before != layers)
    }
}

/// Whether the list on the phone is a live scene (`IOS_PHONE_ANIM=1`): the
/// last list sent was one, and the phone said it put that list up.
#[derive(Default)]
pub(super) struct LiveUp {
    /// The last list sent, when it was a live one.
    live: Option<u64>,
    /// The newest list the phone said it put up.
    up: u64,
}

impl LiveUp {
    pub(super) fn sent(&mut self, list: u64, live: bool) {
        self.live = live.then_some(list);
    }

    pub(super) fn put_up(&mut self, list: u64) {
        self.up = self.up.max(list);
    }

    pub(super) fn up(&self) -> bool {
        self.live.is_some_and(|list| self.up >= list)
    }
}

/// Queues `line` to be logged once the screen draws a change and then settles.
pub fn on_next_draw(line: String) {
    AFTER_DRAW
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push((line, false));
}

/// The main thread is about to sleep `seconds`: send the pictures now, with
/// coming frames reaching through the sleep, so moving pictures keep moving
/// while it sleeps. On Apple the render server is another process and runs
/// the animations itself; here the frames are worked out ahead instead.
pub fn sleep_starting(seconds: f64) {
    if seconds <= 0.2 || !run_loop::is_main_thread() || !active() || !animation::any_running() {
        return;
    }
    let until = run_loop::animation_time() + seconds + run_loop::refresh_seconds();
    *SLEEP_UNTIL.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(until);
    // A tick that just ran would turn this list away: it must go before the sleep.
    DRAW_SOON.store(true, Ordering::Relaxed);
    tick();
    *SLEEP_UNTIL.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// Whether the list up on the screen holds GL layer `layer` (`None` before any list).
pub fn gl_committed(layer: Id) -> Option<bool> {
    GL_COMMIT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .holds(layer, Instant::now())
}

/// Records the initial Android `IosPicturesView` identifier before the game thread starts.
pub fn set_initial_view(view_id: u64) {
    CURRENT_VIEW.store(view_id, Ordering::Release);
}

/// Returns the identifier of the current Android `IosPicturesView`.
pub(super) fn current_view() -> u64 {
    CURRENT_VIEW.load(Ordering::Acquire)
}

/// Resets picture-list tracking as one unit of work on the game's thread for a newly built view.
///
/// Running the reset on the game's thread serializes it with `tick()`, and switching `CURRENT_VIEW`
/// ensures every list and `phone_put_up` acknowledgement is tied to the view that received it.
pub fn screen_replaced(view_id: u64) {
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        if view_id <= CURRENT_VIEW.load(Ordering::Acquire) {
            return;
        }
        CURRENT_VIEW.store(view_id, Ordering::Release);
        super::tick::reset_for_new_screen();
        *FRESH_SENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        {
            let mut live = LIVE_UP.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            live.live = None;
            live.up = 0;
        }
        {
            let mut gl = GL_COMMIT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            gl.waiting.clear();
            gl.settling = None;
        }
        draw_soon();
    })));
}

/// The phone put list `number` up on view `view_id` (any thread).
pub fn phone_put_up(view_id: u64, number: u64) {
    if view_id != CURRENT_VIEW.load(Ordering::Acquire) {
        return;
    }
    let fresh = FRESH_SENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take_if(|(sent, _, _)| number >= *sent);
    if let Some((sent, began, made)) = fresh {
        crate::log!(
            "pictures: list {sent} of new animations up {:.1} ms after its tick began (made in {made:.1} ms)",
            began.elapsed().as_secs_f64() * 1000.0
        );
    }
    if put_up_in(&GL_COMMIT, &LIVE_UP, number, Instant::now()) {
        draw_soon();
    }
}

/// Returns how long the main loop waits before the next picture tick.
///
/// Uncommitted changes and moving pictures (a finger down or a change in the last 100 ms) tick on
/// the next refresh. Self-changing views or on-screen animations tick every 50 ms; a still screen
/// waits 250 ms because cross-thread marks wake the loop directly (`changes.rs`).
///
/// Off-screen animations do not force faster ticks (`ANIMATED_ON_SCREEN`); placing an animated
/// layer back on screen marks a change and commits on the next refresh.
pub fn gap() -> f64 {
    let moving = LAST_CHANGE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_some_and(|at| at.elapsed().as_secs_f64() < 0.1);
    let pending = DRAW_SOON.load(Ordering::Relaxed) || commit_needed();
    let animating = ANIMATED_ON_SCREEN.with(|flag| flag.get()) && animation::any_running();
    let busy = animating || LAST_SCREEN.with(|last| always_changing(&last.borrow().0));
    gap_for(
        pending,
        moving || doors::fingers_down(),
        busy,
        run_loop::refresh_seconds(),
    )
}

/// Marks a visual change and asks the main loop to draw on the next tick.
pub fn draw_soon() {
    changes::touch();
    DRAW_SOON.store(true, Ordering::Relaxed);
}

/// After each screen check: a change, or (the first check with nothing new
/// after one) the screen has settled.
pub(super) fn after_check(changed: bool) {
    let settled = !changed && UNSETTLED.swap(changed, Ordering::Relaxed);
    if changed {
        UNSETTLED.store(true, Ordering::Relaxed);
    }
    announce_drawn(changed);
    if settled {
        doors::screen_settled();
    }
}

/// Advances queued `on_next_draw` lines when the screen changes or settles.
pub(super) fn announce_drawn(changed: bool) {
    let ready: Vec<String> = {
        let mut waiting = AFTER_DRAW.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if changed {
            waiting.iter_mut().for_each(|(_, seen)| *seen = true);
            return;
        }
        let (ready, still): (Vec<_>, Vec<_>) = std::mem::take(&mut *waiting).into_iter().partition(|(_, seen)| *seen);
        *waiting = still;
        ready.into_iter().map(|(line, _)| line).collect()
    };
    for line in ready {
        crate::log!("{line}");
    }
}

/// How far a list that was already sent must reach to be reused as it is:
/// a little past the next tick, or the whole sleep the main thread is about
/// to take (a reused list that stops before the sleep would leave the screen
/// still while the thread sleeps).
pub(super) fn list_until(sampling: Sampling, sleeping: Option<f64>) -> f64 {
    let end = sampling.start + (sampling.count - 1) as f64 * sampling.step;
    if sleeping.is_some() {
        end
    } else {
        end.min(sampling.start + 0.15)
    }
}

/// The coming frames' step and count for an animation ending at `end`:
/// one screen refresh apart, at least `AHEAD` ahead (through `sleep_until`
/// when the main thread is about to sleep that long; `FIRST_AHEAD` when
/// animations begin this tick, `fresh`), at most `MAX_AHEAD_FRAMES` frames.
pub(super) fn sampling_plan(now: f64, end: f64, refresh: f64, sleep_until: Option<f64>, fresh: bool) -> (f64, usize) {
    let start = (now / refresh).ceil() * refresh;
    let mut step = refresh;
    let ahead = if fresh { FIRST_AHEAD } else { AHEAD };
    // Frames reach a moment past a sleep on the main thread, so the phone
    // keeps animating until the thread is awake and sends the next list.
    let limit = end.min(sleep_until.map_or(now + ahead, |until| until.max(now + AHEAD)));
    let mut count = 1 + (((limit - start) / step).ceil().max(0.0) as usize);
    if count > MAX_AHEAD_FRAMES {
        step = (limit - start) / (MAX_AHEAD_FRAMES - 1) as f64;
        count = MAX_AHEAD_FRAMES;
    }
    (step, count)
}

/// The coming frames to work out now (see `Sampling`): one screen refresh
/// apart on a fixed grid (a moment is sampled the same way every tick),
/// until the running animations end (at most `AHEAD`, or through a sleep on
/// the main thread); `None` when none runs.
pub(super) fn sampling_now(now: f64, fresh: bool) -> Option<Sampling> {
    // While a finger drags or a scroll coasts, what shows changes every
    // refresh anyway: coming frames would be stale at once (and making 0.3 s
    // of them each list held scrolling to half the screen's rate).
    if doors::scrolling() {
        return None;
    }
    let end = animation::latest_end()?;
    let sleep_until = *SLEEP_UNTIL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Test switch IOS_FIRST_LIST_FULL=1: new animations' first list is a full one
    // (to compare with the short one).
    static FULL: OnceLock<bool> = OnceLock::new();
    let fresh = fresh && !*FULL.get_or_init(|| std::env::var("IOS_FIRST_LIST_FULL").is_ok_and(|value| value == "1"));
    let (step, count) = sampling_plan(now, end, run_loop::refresh_seconds(), sleep_until, fresh);
    let start = (now / step).ceil() * step;
    (count > 1).then_some(Sampling { start, step, count })
}

/// The GL layers in `nodes` (`CAEAGLLayer`s / `CAMetalLayer`s using the direct bottom window).
pub(super) fn gl_layers(nodes: &[Arc<Node>]) -> Vec<Id> {
    fn walk(node: &Node, out: &mut Vec<Id>) {
        if node.gl
            && node.gl_layer != 0
            && !metal::layer_frames::is_composited_layer(node.gl_layer)
            && !out.contains(&node.gl_layer)
        {
            out.push(node.gl_layer);
        }
        node.children.iter().for_each(|child| walk(child, out));
    }
    let mut out = Vec::new();
    nodes.iter().for_each(|node| walk(node, &mut out));
    out
}

/// `phone_put_up` on these records; true when the GL layers shown changed.
pub(super) fn put_up_in(gl: &Mutex<GlCommit>, up: &Mutex<LiveUp>, number: u64, now: Instant) -> bool {
    up.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .put_up(number);
    gl.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .shown(number, now)
}

/// Sends list `number` (`show`), with its GL `layers`, `live` when it holds
/// a scene. It waits for the phone's word before it goes: the word may come
/// back (another thread) before `show` returns. True when the GL layers
/// shown changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn send_list(
    gl: &Mutex<GlCommit>,
    up: &Mutex<LiveUp>,
    layers: Vec<Id>,
    number: u64,
    live: bool,
    waits: bool,
    now: Instant,
    show: impl FnOnce(),
) -> bool {
    up.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .sent(number, live);
    let changed = gl
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .list(layers, Some(number), waits, now);
    show();
    changed
}

/// Returns how much of the window's GL surface is visible (0.0 to 1.0).
///
/// Mirrors Core Animation showing a `CAEAGLLayer`'s frame only while the layer that rendered
/// `frame` stays in the window (at its effective opacity). Removing the layer hides its frame,
/// and a new layer does not display another layer's old frame.
///
/// An unknown frame layer (`None`) or an active `video` player shows at full opacity (`1.0`)
/// because the phone's video surface sits behind the UIKit pictures too.
pub(super) fn gl_shown(nodes: &[Arc<Node>], frame: Option<Id>, video: bool) -> f64 {
    gl_shown_at(nodes, frame, video, 0)
}

/// `gl_shown` in each of the `count` coming frames (see `Sampling`): a GL
/// view whose opacity animates shows its picture at that frame's opacity.
pub(super) fn gl_amounts(nodes: &[Arc<Node>], frame: Option<Id>, video: bool, count: usize) -> Vec<f64> {
    (0..count.max(1))
        .map(|frame_index| gl_shown_at(nodes, frame, video, frame_index))
        .collect()
}

/// `gap`: with a change waiting, moving pictures, or something on the screen
/// changing by itself or animating (`busy`).
pub(super) fn gap_for(pending: bool, moving: bool, busy: bool, refresh: f64) -> f64 {
    if pending || moving {
        refresh
    } else if busy {
        0.05
    } else {
        0.25
    }
}

/// Whether this tick's list is held back: a picture file it needs is still
/// being written (`waiting`), so the old list stays and the whole change
/// shows at once a little later, as on iPhone. `since`: when the holding
/// began; after `HOLD_MOST` every list goes until a tick has nothing waiting.
pub(super) fn hold_list(waiting: bool, since: &mut Option<Instant>, now: Instant) -> bool {
    if !waiting {
        *since = None;
        return false;
    }
    let began = *since.get_or_insert(now);
    now.duration_since(began) < HOLD_MOST
}

/// Locks the global `LIVE_UP` state.
pub(super) fn live_up() -> MutexGuard<'static, LiveUp> {
    LIVE_UP.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How long after the phone's word a list's GL layers start to show: two
/// refreshes (`IOS_GL_SETTLE_REFRESHES`, 0 = at the word, as before).
fn settle_time() -> Duration {
    static REFRESHES: OnceLock<f64> = OnceLock::new();
    let refreshes = *REFRESHES.get_or_init(|| {
        std::env::var("IOS_GL_SETTLE_REFRESHES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(2.0f64)
            .clamp(0.0, 10.0)
    });
    Duration::from_secs_f64(refreshes * run_loop::refresh_seconds())
}

/// `gl_shown` in coming frame `frame_index`.
fn gl_shown_at(nodes: &[Arc<Node>], frame: Option<Id>, video: bool, frame_index: usize) -> f64 {
    fn shown(node: &Node, parent_alpha: f64, frame: Id, frame_index: usize) -> f64 {
        let alpha = parent_alpha * node.pose(frame_index).alpha;
        if node.hidden || alpha <= 0.01 {
            return 0.0;
        }
        let own = if node.gl && node.gl_layer == frame && !metal::layer_frames::is_composited_layer(frame) {
            alpha
        } else {
            0.0
        };
        node.children
            .iter()
            .map(|child| shown(child, alpha, frame, frame_index))
            .fold(own, f64::max)
    }
    let Some(frame) = frame.filter(|_| !video) else {
        return 1.0;
    };
    nodes
        .iter()
        .map(|node| shown(node, 1.0, frame, frame_index))
        .fold(0.0, f64::max)
}
