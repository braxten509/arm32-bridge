//! Main-thread picture commit cycle: snapshots windows, resolves pictures, and sends lists.
//!
//! Used by `core_data::run_loop` and `pictures::schedule::sleep_starting` (`tick`), plus
//! `pictures::verify` (`animating_on_screen`) and unit tests.
//!
//! Uses `super::{cache, encode, live, resolve, schedule, transitions, types, verify, walk}`,
//! `crate::apple::core_data::run_loop`, `crate::apple::graphics::{animation, drawing, eagl,
//! layers}`, `crate::apple::media::media`, `crate::apple_objects::runtime`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: thread-local tick/animation state, `TickGuard`, public `tick()`,
//! commit-skip/frame helpers (`first_frame`, `tick_may_skip`, `animating_on_screen`,
//! `coming_frames`), and private helpers (`screen_frames`, `log_not_live`).

use crate::doors::graphics as doors;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Instant;

use super::cache::{build_windows, commit_dirty, keep_reusable, Classes, BUILT};
use super::encode::{
    card_lines, encode, encode_frames, frame_gl_lines, gl_line, gl_mark, layer_box, lines_of, screen, seam_layer,
    with_present_clock,
};
use super::live;
use super::resolve::{compose_groups, resolve};
use super::schedule::{
    after_check, current_view, draw_soon, gap, gl_amounts, gl_layers, gl_shown, hold_list, list_until, live_up,
    sampling_now, send_list, Sent, DRAW_SOON, FRESH_SENT, GL_COMMIT, LAST_CHANGE, LIVE_UP, SLEEP_UNTIL,
};
use super::transitions::{pick_transitions, screen_seen, LAST_SCREEN};
use super::types::{phone_anim, with_sampling, Node, Picture, Sampling};
use super::verify::{
    always_changing, anim_log, checked_against_full, commit_needed, first_differing_line, full_pictures, log_animated,
    log_not_skipped, mark_committed, shows_differently, verify_pictures, LAST_KEY,
};
use super::walk::{finish_gpu_walk, frames};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::{animation, drawing, eagl, layers, metal};
use crate::apple_objects::runtime::Id;

static LAST: Mutex<Option<(Instant, String)>> = Mutex::new(None);
static SENT: Mutex<Option<Sent>> = Mutex::new(None);
static NUMBER: AtomicU64 = AtomicU64::new(0);

/// Forgets the last sent list on the game's thread so the next tick sends the full scene to the
/// newly built screen view.
pub(super) fn reset_for_new_screen() {
    *LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    *SENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    LAST_KEY.with(|key| key.set(None));
    SCREEN_REPLACED.with(|flag| flag.set(true));
}

thread_local! {
    /// Whether a tick is running on this thread (see `tick`).
    static TICKING: Cell<bool> = const { Cell::new(false) };
    /// Set on the game's thread when Android replaced its `IosPicturesView` so the next tick resends everything.
    static SCREEN_REPLACED: Cell<bool> = const { Cell::new(false) };
    /// Whether a layer in `LAST_SCREEN` had an animation when it was built
    /// (`coming_frames`), for `gap`. True until the first build (and on
    /// threads that list nothing): pace as before.
    pub(super) static ANIMATED_ON_SCREEN: Cell<bool> = const { Cell::new(true) };
}

/// A tick in progress on this thread. A second tick (from a sleep inside
/// game drawing) runs nothing; the outer one sends the pictures.
pub(super) struct TickGuard;

impl TickGuard {
    pub(super) fn enter() -> Option<TickGuard> {
        (!TICKING.with(|ticking| ticking.replace(true))).then_some(TickGuard)
    }
}

impl Drop for TickGuard {
    fn drop(&mut self) {
        TICKING.with(|ticking| ticking.set(false));
    }
}

/// Commits and sends the UIKit picture list when anything on screen changed.
///
/// Called from the main run loop at up to the screen refresh rate (or immediately after an
/// animation starts). While animations run, the list carries either a phone-evaluated live scene
/// or pre-sampled coming frames (`encode_frames`), rebuilt only when output diverges or runs short.
pub fn tick() {
    // Game drawing (-drawRect:, below) can sleep; the sleep hook calls
    // tick() again to send frames for the sleep. That one runs nothing: the
    // outer tick holds the picture locks and is about to send its own list.
    let Some(_tick) = TickGuard::enter() else { return };
    let Some(screen) = screen() else { return };
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let replaced = SCREEN_REPLACED.with(|flag| flag.replace(false));
    if replaced {
        LAST_KEY.with(|key| key.set(None));
        DRAW_SOON.store(true, Ordering::Relaxed);
    }
    if GL_COMMIT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .late(Instant::now())
    {
        DRAW_SOON.store(true, Ordering::Relaxed);
    }
    let soon = DRAW_SOON.load(Ordering::Relaxed);
    // A little under the gap, so a loop woken on time isn't turned away.
    if !soon
        && last
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed().as_secs_f64() < gap() * 0.9)
    {
        animation::commit();
        return;
    }
    DRAW_SOON.store(false, Ordering::Relaxed);
    metal::show_waiting_frames();
    // The gap counts from this list's start, so lists keep the screen's
    // pace while making one takes most of a refresh.
    let started = Instant::now();
    // Views that draw themselves (-drawRect:) are drawn before they are shown.
    doors::display_pass();
    // A turn with nothing new: run the commit and skip the rebuild (kept off
    // by IOS_PICTURES_FULL=1; IOS_PICTURES_VERIFY=1 rebuilds to check).
    // Only animations on the screen's layers count (`animating_on_screen`).
    let (changing_now, animating) = LAST_SCREEN.with(|last| {
        let last = last.borrow();
        (
            always_changing(&last.0),
            animating_on_screen(&last.0, &animation::running_layers()),
        )
    });
    let would_skip =
        !replaced && !full_pictures() && tick_may_skip(commit_needed(), changing_now, animating, live_up().up());
    if !would_skip && !full_pictures() && verify_pictures() {
        log_not_skipped();
    }
    if would_skip && !verify_pictures() {
        animation::commit();
        layers::commit_new();
        after_check(false);
        return;
    }
    // A full build stands for the key it was made from. Saving it before the
    // build means a mark during it (a picture file finishing on its own
    // thread) rebuilds on the next tick rather than leaving a stale picture.
    mark_committed();
    commit_dirty();
    let classes = Classes::find();
    let windows = doors::drawn_windows();
    // As Apple's commit draws new layers' contents before their animations
    // begin, the new pictures are made first: making them (SpellCraft's spell
    // panel cards, ~200 ms on the phone) used up a 0.2 s slide before its
    // first frame was sent.
    let fresh = animation::uncommitted();
    if fresh {
        let nodes = build_windows(&windows, &classes);
        compose_groups(resolve(frames(&nodes, 1).remove(0)));
        animation::commit();
        // The animations beginning now marked their layers.
        commit_dirty();
    }
    let (wide, high, _) = doors::screen_points();
    let now = run_loop::animation_time();
    pick_transitions();
    let mut sent = SENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    drawing::new_screen_check();
    let sampling = sampling_now(now, fresh);
    BUILT.with(|built| built.set(0));
    // IOS_PICTURES_VERIFY=1 builds twice: both at one moment, so an
    // animation ending between them doesn't count as a difference.
    let verify = verify_pictures() && !full_pictures();
    let build_sampling = sampling.or_else(|| {
        verify.then_some(Sampling {
            start: now,
            step: run_loop::refresh_seconds(),
            count: 1,
        })
    });
    let nodes = match build_sampling {
        Some(sampling) => with_sampling(sampling, || build_windows(&windows, &classes)),
        None => build_windows(&windows, &classes),
    };
    let nodes = if verify {
        checked_against_full(nodes, &windows, &classes, build_sampling)
    } else {
        nodes
    };
    // Only animations in the tree just built make coming frames (one walk).
    let animated_here = sampling.is_none() || coming_frames(&nodes, sampling).is_some();
    let (sampling, build_sampling) = if animated_here {
        (sampling, build_sampling)
    } else {
        (None, None)
    };
    if fresh && sampling.is_some() {
        // A short list goes now (FIRST_AHEAD); the full one at the next refresh.
        DRAW_SOON.store(true, Ordering::Relaxed);
    }
    keep_reusable(&nodes);
    let (first, waiting) = first_frame(&nodes);
    let (direct_gpu, composited_gpu) = finish_gpu_walk();
    metal::layer_frames::update_screen_layers(direct_gpu, &composited_gpu);
    let gl_amount = gl_shown(&nodes, eagl::shown_frame_layer(), doors::video_showing());
    static HOLDING: Mutex<Option<Instant>> = Mutex::new(None);
    if hold_list(
        waiting,
        &mut HOLDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        Instant::now(),
    ) {
        // The old list stays on the screen (and `last`, SENT and LAST_SCREEN
        // still say what it shows). The next tick must not skip: its key is
        // forgotten (a file that turns out unmakeable marks nothing), and it
        // comes at the screen's pace.
        LAST_KEY.with(|key| key.set(None));
        if replaced {
            SCREEN_REPLACED.with(|flag| flag.set(true));
        }
        DRAW_SOON.store(true, Ordering::Relaxed);
        *LAST_CHANGE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
        drop(sent);
        drop(last);
        layers::commit_new();
        return;
    }
    if fresh && anim_log() {
        log_animated(&nodes);
    }
    // The seam gauge (IOS_DRAW_LOG=1): where the layer whose turn began last is in each frame.
    let seam = drawing::draw_log().then(|| seam_layer(now)).flatten();
    // IOS_PHONE_ANIM=1: a scene the phone works the coming frames out from
    // (`live`), when everything moving can run there.
    let scene = match sampling.filter(|_| phone_anim()).map(|_| live::Scene::build(&nodes)) {
        Some(Ok(scene)) => Some(scene),
        Some(Err(why)) => {
            log_not_live(why);
            None
        }
        None => None,
    };
    let mut live_scene = None;
    let (pictures, text, shown_lines) = match (sampling, scene) {
        (Some(sampling), Some(scene)) => {
            if std::env::var("IOS_LIVE_CHECK").is_ok_and(|value| value == "1") {
                scene.check(&nodes, sampling);
            }
            *sent = None;
            let lines = lines_of(&first);
            let mut tail = String::new();
            for file in &scene.files {
                tail += &format!("!\tfile\t{file}\n");
            }
            let number = live::keep(scene, !screen.says_when_up);
            live_scene = Some(number);
            let text =
                gl_line(&format!("{}\t{}\n{lines}", wide, high), gl_amount) + &format!("!\tlive\t{number}\n") + &tail;
            let text = match seam {
                Some(layer) => card_lines(&text, &[layer_box(&nodes, layer, 0)]),
                None => text,
            };
            (first, text, lines)
        }
        (sampling, _) => match sampling {
            None => {
                *sent = None;
                let pictures = first;
                let lines = lines_of(&pictures);
                let text = gl_line(&format!("{}\t{}\n{lines}", wide, high), gl_amount);
                let text = match seam {
                    Some(layer) => card_lines(&text, &[layer_box(&nodes, layer, 0)]),
                    None => text,
                };
                (pictures, text, lines)
            }
            Some(sampling) => {
                let lines = lines_of(&first);
                // What was sent still holds while it matches now and reaches the next
                // tick or the end (or through a sleep the thread is taking).
                let until = list_until(
                    sampling,
                    *SLEEP_UNTIL.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
                );
                // (And the GL picture shows as it did: the GL line comes after
                // the first line.)
                let mark = gl_mark(gl_amount);
                let same_gl = |text: &str| text.lines().take(3).any(|line| line == mark);
                let held = last
                    .as_ref()
                    .filter(|(_, text)| same_gl(text))
                    .map(|(_, text)| text.clone());
                match held.filter(|_| {
                    sent.as_ref()
                        .is_some_and(|sent_frames| sent_frames.holds(sampling.start, &lines, until))
                }) {
                    Some(text) => (first, text, lines),
                    None => {
                        let timed = screen_frames(&nodes, sampling);
                        *sent = Some(Sent {
                            frames: timed
                                .iter()
                                .map(|(frame_time, frame_pictures)| (*frame_time, lines_of(frame_pictures)))
                                .collect(),
                        });
                        let amounts =
                            gl_amounts(&nodes, eagl::shown_frame_layer(), doors::video_showing(), timed.len());
                        let text = frame_gl_lines(&gl_line(&encode_frames((wide, high), &timed), gl_amount), &amounts);
                        let text = match seam {
                            Some(layer) => card_lines(
                                &text,
                                &(0..timed.len())
                                    .map(|frame_index| layer_box(&nodes, layer, frame_index))
                                    .collect::<Vec<_>>(),
                            ),
                            None => text,
                        };
                        (first, text, lines)
                    }
                }
            }
        },
    };
    // IOS_PHONE_ANIM=1: the phone draws each frame for when it will show
    // (its display's presentation time), as the render server does.
    let text = if phone_anim() { with_present_clock(text) } else { text };
    drop(sent);
    let nodes_gl = gl_layers(&nodes);
    ANIMATED_ON_SCREEN.with(|flag| flag.set(animated_here));
    screen_seen(nodes, build_sampling);
    let changed = last.as_ref().is_none_or(|(_, sent)| *sent != text);
    // A missed mark, only while IOS_PICTURES_VERIFY=1: the skip would have
    // kept the old list, but a fresh one differs from it.
    if would_skip && verify_pictures() && changed {
        if let Some((_, old)) = last.as_ref() {
            if !shows_differently(old, &text) {
                // Only the coming frames' window moved on (the same pictures).
                static SAID: Once = Once::new();
                SAID.call_once(|| {
                    crate::log!(
                        "pictures: skipped commits kept coming frames that only start earlier (the same pictures)"
                    )
                });
            } else if let Some(line) = first_differing_line(old, &text) {
                crate::log!("pictures: skipped commit missed a change: {line}");
            }
        }
    }
    // What counts as a change for "settled" (tests tap on a settled screen):
    // the shown pictures, not the coming frames' times; and with an animation
    // that repeats forever, only which pictures show, not where.
    static SHOWN: Mutex<String> = Mutex::new(String::new());
    let shown = if animation::latest_end().is_some_and(f64::is_infinite) {
        pictures
            .iter()
            .map(|picture| picture.path.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        shown_lines
    };
    let new_screen = std::mem::replace(
        &mut *SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        shown.clone(),
    ) != shown;
    if changed {
        *LAST_CHANGE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
    }
    let (mut sent, mut gl_changed, mut nodes_gl) = (None, false, nodes_gl);
    if changed && (replaced || last.is_some() || !pictures.is_empty()) {
        // The first changes in full (where each picture goes), then only how
        // many, when that changes.
        static LOGGED: AtomicUsize = AtomicUsize::new(0);
        static LAST_COUNT: AtomicUsize = AtomicUsize::new(usize::MAX);
        let count_changed = LAST_COUNT.swap(pictures.len(), Ordering::Relaxed) != pictures.len();
        if LOGGED.fetch_add(1, Ordering::Relaxed) < 20 {
            crate::log!(
                "pictures: {} shown:\n{}",
                pictures.len(),
                encode((wide, high), &pictures).trim_end()
            );
        } else if count_changed {
            crate::log!("pictures: {} shown", pictures.len());
        }
        let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
        if fresh && drawing::draw_log() {
            *FRESH_SENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                Some((number, started, started.elapsed().as_secs_f64() * 1000.0));
        }
        if seam.is_some() {
            crate::log!(
                "seam: list {number} sent {:.6} fresh {}",
                run_loop::media_time(),
                fresh as u8
            );
        }
        // Its GL views' frames show once it is up (eagl::present), the new
        // screen's under its own pictures and fade, not before them.
        if let Some(scene) = live_scene {
            live::sent(scene, Some(number));
        }
        let layers = std::mem::take(&mut nodes_gl);
        let view_id = current_view();
        gl_changed = send_list(
            &GL_COMMIT,
            &LIVE_UP,
            layers,
            number,
            live_scene.is_some(),
            screen.says_when_up,
            Instant::now(),
            || (screen.show)(&text, view_id, number),
        );
        sent = Some(number);
    }
    if sent.is_none() {
        if let Some(scene) = live_scene {
            live::sent(scene, None);
        }
        gl_changed = GL_COMMIT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).list(
            nodes_gl,
            None,
            screen.says_when_up,
            Instant::now(),
        );
    }
    *last = Some((started, text));
    drop(last);
    if gl_changed {
        draw_soon();
    }
    // The layers just drawn are committed (later changes run their actions).
    layers::commit_new();
    after_check(new_screen);
}

/// The first frame's pictures as files (see `resolve`), and whether a
/// picture file they need is still being written on its own thread.
pub(super) fn first_frame(nodes: &[Arc<Node>]) -> (Vec<Picture>, bool) {
    drawing::noting_unready(|| compose_groups(resolve(frames(nodes, 1).remove(0))))
}

/// Whether a tick can skip listing the screen again: nothing changed (no
/// mark, no view that changes by itself) and either nothing animates or the
/// list up is a live scene, whose frames the phone works out (`live`).
pub(super) fn tick_may_skip(changed: bool, always_changing: bool, animating: bool, live_up: bool) -> bool {
    !changed && !always_changing && (!animating || live_up)
}

/// Checks whether any layer in `running` is present anywhere in `nodes`.
///
/// Inspects every descendant and mask so animations left running on detached off-screen layers do
/// not force continuous screen rebuilds. Putting such a layer back on screen marks a change and
/// triggers a rebuild on the next commit.
pub(super) fn animating_on_screen(nodes: &[Arc<Node>], running: &[Id]) -> bool {
    fn holds(node: &Node, running: &[Id]) -> bool {
        (node.layer != 0 && running.contains(&node.layer))
            || node
                .children
                .iter()
                .chain(node.mask.iter())
                .any(|child| holds(child, running))
    }
    !running.is_empty() && nodes.iter().any(|node| holds(node, running))
}

/// Keeps `sampling` only when at least one layer in `nodes` actually has an animation.
///
/// Prevents emitting repeated identical frames when only off-screen layers carry running
/// animations. Evaluates the newly built tree so a layer moved onto screen this turn immediately
/// produces coming frames.
pub(super) fn coming_frames(nodes: &[Arc<Node>], sampling: Option<Sampling>) -> Option<Sampling> {
    sampling.filter(|_| animating_on_screen(nodes, &animation::animated_layers()))
}

/// The windows' pictures in each coming frame (made into files; frames
/// after the first only while their groups are made already), with times.
fn screen_frames(nodes: &[Arc<Node>], sampling: Sampling) -> Vec<(f64, Vec<Picture>)> {
    let mut out = Vec::new();
    for (frame_index, pictures) in frames(nodes, sampling.count).into_iter().enumerate() {
        let time = sampling.start + frame_index as f64 * sampling.step;
        let resolved = resolve(pictures);
        let composed = if frame_index == 0 {
            Some(compose_groups(resolved))
        } else {
            drawing::only_made(|| compose_groups(resolved))
        };
        match composed {
            Some(pictures) => out.push((time, pictures)),
            None => break,
        }
    }
    out
}

/// Logs why a list isn't a live scene when that changes (`IOS_PHONE_ANIM=1`).
fn log_not_live(why: live::NotLive) {
    static LAST: Mutex<String> = Mutex::new(String::new());
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *last != why {
        *last = why.to_string();
        crate::log!("pictures: animations listed here, not on the phone: {why}");
    }
}
