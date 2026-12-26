//! Verification, skip-key tracking, stale-node diagnostics, and animated-tree logging.
//!
//! Used by `pictures::tick`, `pictures::cache`, `pictures::schedule`, and verification tests to
//! decide when a commit can be skipped and to audit cached builds under `IOS_PICTURES_VERIFY=1`.
//!
//! Uses `super::{cache, encode, resolve, snapshot, tick, transitions, types, walk}`,
//! `crate::apple::core_data::{changes, string}`, `crate::apple::graphics::{animation, eagl,
//! geometry, layers}`, `crate::apple::media::media`, `crate::apple_objects::runtime`, and
//! `crate::apple::screens::views`.
//!
//! Main parts, in order: thread-local skip/verify flags, `SkipKey`, public `set_verify_pictures`,
//! commit-skip/verification helpers, list comparison (`shows_differently`), and `log_animated`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::cache::{with_caching, Classes, BUILT};
use super::encode::lines_of;
use super::resolve::pixels_per_point;
use super::snapshot::snapshot;
use super::tick::animating_on_screen;
use super::transitions::LAST_SCREEN;
use super::types::{with_sampling, Node, Sampling};
use super::walk::flatten_at;
use crate::apple::core_data::{changes, string};
use crate::apple::graphics::geometry::{Transform, IDENTITY_3D};
use crate::apple::graphics::{animation, eagl, layers};
use crate::apple::media::media;
use crate::apple::screens::views;
use crate::apple_objects::runtime::Id;

thread_local! {
    /// The skip key of the last list this thread committed.
    pub(super) static LAST_KEY: Cell<Option<SkipKey>> = const { Cell::new(None) };
    /// Tests turn verification on without an environment variable.
    static VERIFY: Cell<bool> = const { Cell::new(false) };
}

/// The parts of the screen watched between lists, any of which changing
/// without a per-object `changed()` mark means the list must be rebuilt:
/// the change counter, the screen, the window turn and the picture pixels,
/// the GL frame shown and a shown video.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct SkipKey {
    generation: u64,
    screen: (f64, f64, f64),
    turn: Option<Transform>,
    pixels: f64,
    frame_layer: Option<Id>,
    video: bool,
}

/// Turns verification on for this thread (tests).
pub fn set_verify_pictures(on: bool) {
    VERIFY.with(|verify| verify.set(on));
}

/// Whether the pictures must be rebuilt: the watched screen parts changed
/// since the last committed list.
pub(super) fn commit_needed() -> bool {
    LAST_KEY.with(|last| last.get() != Some(skip_key()))
}

/// Record the current skip key as committed (a tick built and sent it).
pub(super) fn mark_committed() {
    LAST_KEY.with(|last| last.set(Some(skip_key())));
}

/// `IOS_PICTURES_FULL=1` turns the skip off: every tick rebuilds and sends.
pub(super) fn full_pictures() -> bool {
    static FULL: OnceLock<bool> = OnceLock::new();
    *FULL.get_or_init(|| std::env::var("IOS_PICTURES_FULL").is_ok_and(|value| value == "1"))
}

/// `IOS_PICTURES_VERIFY=1` (or a test's thread-local) rebuilds on ticks the
/// skip would have skipped, to check nothing was missed.
pub(super) fn verify_pictures() -> bool {
    static VERIFY_ENV: OnceLock<bool> = OnceLock::new();
    VERIFY.with(|verify| verify.get())
        || *VERIFY_ENV.get_or_init(|| std::env::var("IOS_PICTURES_VERIFY").is_ok_and(|value| value == "1"))
}

/// Whether the last committed screen holds a view that changes every tick
/// without a mark (a picker, page control, progress bar, text field, table
/// or video view): the pictures can't be skipped while one is on screen.
pub(super) fn always_changing(nodes: &[Arc<Node>]) -> bool {
    changing_node(nodes).is_some()
}

/// `IOS_PICTURES_VERIFY=1`: says once (per reason) why a tick could not be
/// skipped: what was marked, what changes every tick, or which animation runs.
pub(super) fn log_not_skipped() {
    let reason = if commit_needed() {
        match LAST_KEY.with(|last| last.get()) {
            None => "nothing was sent yet".to_string(),
            Some(last) => {
                let now = skip_key();
                if last.generation != now.generation {
                    let marked: Vec<String> = changes::peek_dirty(3).into_iter().map(named).collect();
                    if marked.is_empty() {
                        "a list-only change (picture file, scroll step, GL frame)".to_string()
                    } else {
                        format!("marked {}", marked.join(", "))
                    }
                } else if last.screen != now.screen || last.turn != now.turn || last.pixels != now.pixels {
                    "the screen size, turn or scale changed".to_string()
                } else {
                    "the GL frame layer or video changed".to_string()
                }
            }
        }
    } else if let Some(id) = LAST_SCREEN.with(|last| changing_node(&last.borrow().0)) {
        format!("it changes every tick: {}", named(id))
    } else {
        let on_screen = |layer: &Id| LAST_SCREEN.with(|last| animating_on_screen(&last.borrow().0, &[*layer]));
        let layers: Vec<String> = animation::running_layers()
            .into_iter()
            .filter(on_screen)
            .take(3)
            .map(named)
            .collect();
        format!("an animation runs on {}", layers.join(", "))
    };
    thread_local! {
        static SAID: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    }
    if SAID.with(|said| {
        let mut said = said.borrow_mut();
        said.len() < 200 && said.insert(reason.clone())
    }) {
        crate::log!("pictures: not skipped because {reason}");
    }
}

/// `IOS_PICTURES_VERIFY=1`: the nodes taken partly from the cache must show
/// what a full build shows. At a difference the object whose cached node
/// went stale is logged (once per object) and the full build is used, so
/// the cache then holds only fresh nodes.
pub(super) fn checked_against_full(
    nodes: Vec<Arc<Node>>,
    windows: &[Id],
    classes: &Classes,
    sampling: Option<Sampling>,
) -> Vec<Arc<Node>> {
    let built = BUILT.with(|count| count.get());
    let full_build = || {
        with_caching(false, || {
            windows
                .iter()
                .map(|&window| snapshot(window, classes, 0))
                .collect::<Vec<_>>()
        })
    };
    let full = match sampling {
        Some(sampling) => with_sampling(sampling, full_build),
        None => full_build(),
    };
    BUILT.with(|count| count.set(built));
    log_reuse(&nodes, built);
    let count = sampling.map_or(1, |sampling| sampling.count.max(1));
    let lines = |node: &Node| {
        (0..count)
            .map(|frame_index| lines_of(&flatten_at(node, frame_index)))
            .collect::<Vec<_>>()
            .join("@\n")
    };
    let mut same = true;
    for (cached, fresh) in nodes.iter().zip(&full) {
        if lines(cached) == lines(fresh) {
            continue;
        }
        same = false;
        let (id, line) = stale_node(cached, fresh, &lines);
        thread_local! {
            static SAID: RefCell<HashSet<Id>> = RefCell::new(HashSet::new());
        }
        if SAID.with(|said| said.borrow_mut().insert(id)) {
            crate::log!(
                "pictures: cached build differs: {id:#x} {} {line}",
                string::describe_class_of(id)
            );
        }
    }
    if same {
        nodes
    } else {
        full
    }
}

/// `IOS_PICTURES_VERIFY=1`: whether the phone, keeping `old`, would show
/// anything other than `new` at one of `new`'s frame times (`old`'s frame
/// then, or its last). Coming frames that only start earlier don't count.
pub(super) fn shows_differently(old: &str, new: &str) -> bool {
    let ((old_frames, old_marks), (new_frames, new_marks)) = (timed_frames(old), timed_frames(new));
    old_marks != new_marks
        || new_frames.iter().any(|(time, body)| {
            let shown = old_frames
                .iter()
                .rev()
                .find(|(frame_time, _)| frame_time <= time)
                .unwrap_or(&old_frames[0]);
            &shown.1 != body
        })
}

/// Returns a short description of the first line where `old` and `new` differ.
pub(super) fn first_differing_line(old: &str, new: &str) -> Option<String> {
    let mut old_lines = old.lines();
    let mut new_lines = new.lines();
    loop {
        match (old_lines.next(), new_lines.next()) {
            (Some(old_line), Some(new_line)) if old_line == new_line => continue,
            (Some(old_line), Some(new_line)) => return Some(format!("was: {old_line}, now: {new_line}")),
            (Some(old_line), None) => return Some(format!("was: {old_line}, now: (end)")),
            (None, Some(new_line)) => return Some(format!("was: (end), now: {new_line}")),
            (None, None) => return None,
        }
    }
}

/// `IOS_ANIM_LOG=1`: when animations begin, each animated layer's tree (what
/// it holds and how each part is drawn), to tell which can run on the phone.
pub(super) fn anim_log() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("IOS_ANIM_LOG").is_ok_and(|value| value == "1"))
}

/// Dumps each animated layer's subtree when `IOS_ANIM_LOG=1` (capped at 40 dumps).
pub(super) fn log_animated(nodes: &[Arc<Node>]) {
    static DUMPS: AtomicUsize = AtomicUsize::new(0);
    fn dump(node: &Node, depth: usize, out: &mut String, left: &mut usize) {
        if *left == 0 || depth > 10 {
            return;
        }
        *left -= 1;
        let frame = node.frame;
        let mut flags = Vec::new();
        for (on, name) in [
            (node.hidden, "hidden"),
            (node.clips, "clips"),
            (node.one_sided, "one-sided"),
            (node.rasterized, "rasterized"),
            (node.shadow.is_some(), "shadow"),
            (!node.effects.is_empty() || node.mixes_inside(), "filters"),
            (node.mask.is_some(), "mask"),
            (node.sublayer_transform.is_some(), "sublayer-transform"),
            (node.changing, "changing"),
            (node.gl, "gl"),
            (node.video, "video"),
        ] {
            if on {
                flags.push(name.to_string());
            }
        }
        if node.radius > 0.0 {
            flags.push(format!("radius {}", node.radius));
        }
        if !node.motion.is_empty() || !node.picture_motion.is_empty() {
            flags.push(format!("motion {}/{}", node.motion.len(), node.picture_motion.len()));
        }
        if node.layer != 0 && animation::animating(node.layer) {
            flags.push(format!("keys {:?}", animation::keys(node.layer)));
        }
        if let Some(transform) = node.transform.filter(|transform| *transform != IDENTITY_3D) {
            flags.push(format!(
                "transform {:?}",
                transform.0.map(|entry| (entry * 1000.0).round() / 1000.0)
            ));
        }
        let pictures: Vec<String> = node
            .pictures
            .iter()
            .take(4)
            .map(|picture| {
                if picture.text.is_some() {
                    "text".to_string()
                } else {
                    picture.path.trim_start_matches('\u{1}').chars().take(40).collect()
                }
            })
            .collect();
        let id = if node.id != 0 {
            named(node.id)
        } else {
            "copy".to_string()
        };
        *out += &format!(
            "\n{}{id} frame {:.1},{:.1} {:.1}x{:.1} alpha {:.2} {} pictures {}{:?}",
            "  ".repeat(depth),
            frame.origin.x,
            frame.origin.y,
            frame.size.width,
            frame.size.height,
            node.alpha,
            flags.join(", "),
            node.pictures.len(),
            pictures
        );
        for child in &node.children {
            dump(child, depth + 1, out, left);
        }
    }
    fn find(node: &Node, out: &mut String) {
        if node.layer != 0 && animation::animating(node.layer) {
            let mut left = 80;
            dump(node, 0, out, &mut left);
            return;
        }
        node.children.iter().for_each(|child| find(child, out));
    }
    if DUMPS.fetch_add(1, Ordering::Relaxed) >= 40 {
        return;
    }
    let mut out = String::new();
    nodes.iter().for_each(|node| find(node, &mut out));
    crate::log!("pictures: animated trees:{out}");
}

/// The current skip key.
fn skip_key() -> SkipKey {
    SkipKey {
        generation: changes::commit_generation(),
        screen: views::screen_points(),
        turn: views::window_turn(),
        pixels: pixels_per_point(),
        frame_layer: eagl::shown_frame_layer(),
        video: media::video_showing(),
    }
}

/// The view or layer of the first node that changes every tick (see
/// `always_changing`; a replicator copy's: the replicator's).
fn changing_node(nodes: &[Arc<Node>]) -> Option<Id> {
    fn find(node: &Node, above: Id) -> Option<Id> {
        let id = if node.id != 0 { node.id } else { above };
        if node.video || node.changing {
            return Some(id);
        }
        node.children.iter().find_map(|child| find(child, id))
    }
    nodes.iter().find_map(|node| find(node, 0))
}

/// An object's class for a log line, a view's layer with its view's.
fn named(object: Id) -> String {
    let view = layers::view_of(object);
    let name = string::describe_class_of(object);
    if view != 0 {
        format!("{name} of {} {view:#x}", string::describe_class_of(view))
    } else {
        format!("{name} {object:#x}")
    }
}

/// The deepest node whose cached and fresh builds differ themselves (not
/// only through a child), and the first line where they differ.
fn stale_node(cached: &Arc<Node>, fresh: &Arc<Node>, lines: &dyn Fn(&Node) -> String) -> (Id, String) {
    if cached.children.len() == fresh.children.len() && cached.mask.is_some() == fresh.mask.is_some() {
        let pairs = cached
            .children
            .iter()
            .zip(&fresh.children)
            .chain(cached.mask.iter().zip(fresh.mask.iter()));
        for (cached_child, fresh_child) in pairs {
            if lines(cached_child) != lines(fresh_child) {
                return stale_node(cached_child, fresh_child, lines);
            }
        }
    }
    let line = first_differing_line(&lines(cached), &lines(fresh))
        .unwrap_or_else(|| "(same lines alone, differs in place)".to_string());
    (fresh.id, line)
}

/// `IOS_PICTURES_VERIFY=1`: how many of the committed nodes were taken from
/// the cache, each time the counts change (at most 500 lines).
fn log_reuse(nodes: &[Arc<Node>], built: usize) {
    fn count(node: &Node) -> usize {
        usize::from(node.id != 0)
            + node
                .children
                .iter()
                .chain(node.mask.iter())
                .map(|child| count(child))
                .sum::<usize>()
    }
    let total: usize = nodes.iter().map(|node| count(node)).sum();
    thread_local! {
        static LAST: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
    }
    let (logged, last_total, last_built) = LAST.with(|last| last.get());
    if logged < 500 && (total, built) != (last_total, last_built) {
        LAST.with(|last| last.set((logged + 1, total, built)));
        crate::log!(
            "pictures: reused {} of {total} nodes, built {built}",
            total.saturating_sub(built)
        );
    }
}

/// Parses a list into timed frame bodies (nanoseconds, picture lines) and its `!` mark set.
fn timed_frames(text: &str) -> (Vec<(i64, String)>, BTreeSet<String>) {
    let mut lines = text.lines();
    let header = lines.next().unwrap_or("");
    let mut fields = header.split('\t');
    let screen = format!("{}\t{}", fields.next().unwrap_or(""), fields.next().unwrap_or(""));
    let mut marks = BTreeSet::from([screen]);
    let mut frames = vec![(
        fields.next().and_then(|timestamp| timestamp.parse().ok()).unwrap_or(0),
        String::new(),
    )];
    for line in lines {
        if let Some(time) = line.strip_prefix("@\t") {
            frames.push((time.parse().unwrap_or(0), String::new()));
        } else if line.starts_with("!\t") {
            marks.insert(line.to_string());
        } else if let Some((_, body)) = frames.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    (frames, marks)
}
