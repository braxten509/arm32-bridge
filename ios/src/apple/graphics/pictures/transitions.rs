//! Tracks running `CATransition` animations and captures each layer's pre-transition pictures.
//!
//! Used by `pictures::tick`, `pictures::walk`, `pictures::resolve`, `pictures::live`, and
//! transition unit tests to bracket old and new layer pictures with transition markers.
//!
//! Uses `super::{encode, resolve, types, walk}`, `crate::apple::graphics::{animation, eagl}`,
//! `crate::apple::shared::counted`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: thread-local screen/transition state, `HeldImage` and `ScreenTransition`
//! types, transition tracking (`screen_seen`, `pick_transitions`, `layer_pictures`), and picture
//! splicing/filtering (`with_old_pictures`, `transition_side`, `dissolving`).

use std::cell::RefCell;
use std::sync::Arc;

use super::encode::{nanoseconds, push_number};
use super::resolve::CG_IMAGE_PREFIX;
use super::types::{
    mark_picture, with_gl_contents, with_marked, Node, Picture, Sampling, LIVE_AT, TRANSITION_END_MARK,
    TRANSITION_MARK, TRANSITION_TO_MARK,
};
use super::walk::flatten_at;
use crate::apple::graphics::animation::{self, TransitionLook};
use crate::apple::graphics::eagl;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

thread_local! {
    /// The windows as the last list showed them (the main thread's), and the
    /// coming frames they were worked out for (`None`: only now).
    pub(super) static LAST_SCREEN: RefCell<(Vec<Arc<Node>>, Option<Sampling>)> =
        const { RefCell::new((Vec::new(), None)) };
    /// The transitions the lists show now.
    pub(super) static TRANSITIONS: RefCell<Vec<ScreenTransition>> = const { RefCell::new(Vec::new()) };
}

/// A `CGImage` kept alive while a transition shows it: each copy holds one
/// reference, released when the last copy goes.
struct HeldImage(Id);

impl HeldImage {
    /// Takes the caller's one reference (from `last_frame_image`).
    fn new(image: Id) -> HeldImage {
        HeldImage(image)
    }
}

impl Clone for HeldImage {
    fn clone(&self) -> HeldImage {
        counted::retain(self.0);
        HeldImage(self.0)
    }
}

impl Drop for HeldImage {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

/// A `CATransition` the screen shows (Core Animation's render server keeps
/// the layer's last committed picture and goes from it to the new one): its
/// layer, our copy of the animation, how it runs, and the pictures the
/// layer showed on the screen before it was added.
#[derive(Clone)]
pub(super) struct ScreenTransition {
    pub(super) layer: Id,
    animation: Id,
    look: TransitionLook,
    pub(super) old: Vec<Picture>,
    /// Keeps a GL view's last-frame `CGImage` retained until the transition drops.
    _frame: Option<HeldImage>,
}

impl ScreenTransition {
    /// Its mark's path: how it runs (see `TRANSITION_MARK` and `encode`).
    fn mark(&self) -> String {
        let look = &self.look;
        let [x1, y1, x2, y2] = look.curve.0;
        let mut text = format!(
            "{TRANSITION_MARK}\t{}\t{}\t{}\t{}",
            look.kind,
            look.subtype,
            (look.duration * 1000.0).round() as i64,
            nanoseconds(look.begin)
        );
        for value in [x1, y1, x2, y2, look.progress.0, look.progress.1] {
            text.push('\t');
            push_number(&mut text, value);
        }
        text
    }
}

/// The windows a list was made of: a transition added later goes from them.
pub(super) fn screen_seen(nodes: Vec<Arc<Node>>, sampling: Option<Sampling>) {
    LAST_SCREEN.with(|last| *last.borrow_mut() = (nodes, sampling));
}

/// Follows the running `CATransition`s: one newly added takes the pictures
/// its layer showed on the last screen (none when it wasn't there) as its
/// old ones; one that ended or was removed is dropped.
pub(super) fn pick_transitions() {
    let running = animation::transitions();
    let mut shown = TRANSITIONS.with(|transitions| std::mem::take(&mut *transitions.borrow_mut()));
    shown.retain(|transition| {
        running
            .iter()
            .any(|(_, animation, _)| *animation == transition.animation)
    });
    for (layer, animation, look) in running {
        match shown.iter_mut().find(|transition| transition.animation == animation) {
            // (Its begin moves to its turn's end when that turn is done.)
            Some(transition) => transition.look = look,
            None => {
                let (old, frame) = LAST_SCREEN.with(|last| {
                    let (last, sampling) = &*last.borrow();
                    // Core Animation takes them from the screen as the
                    // transition begins: the last list's coming frame then
                    // (a busy turn can add it well after that list was made).
                    let frame_at = sampling.map_or(0, |sampling| {
                        (((look.begin - sampling.start) / sampling.step).round().max(0.0) as usize)
                            .min(sampling.count.saturating_sub(1))
                    });
                    // A GL view inside the layer keeps its last frame in the
                    // old pictures (Core Animation renders its contents).
                    let gl_layer = eagl::shown_frame_layer().filter(|&gl_layer| gl_layer_inside(last, layer, gl_layer));
                    let image = gl_layer.and_then(eagl::last_frame_image);
                    let old = match (gl_layer, image) {
                        (Some(gl_layer), Some(image)) => {
                            with_gl_contents(Some((gl_layer, format!("{CG_IMAGE_PREFIX}{image:x}"))), || {
                                layer_pictures(last, layer, frame_at, Some(look.begin))
                            })
                            .unwrap_or_default()
                        }
                        _ => layer_pictures(last, layer, frame_at, Some(look.begin)).unwrap_or_default(),
                    };
                    (old, image.map(HeldImage::new))
                });
                shown.push(ScreenTransition {
                    layer,
                    animation,
                    look,
                    old,
                    _frame: frame,
                });
            }
        }
    }
    TRANSITIONS.with(|transitions| *transitions.borrow_mut() = shown);
}

/// The pictures `layer` (and what is inside it) shows among `windows` at
/// their coming frame `frame` (0: as made), and layers the phone animates
/// (live) at media time `at`; `None` when it isn't there.
pub(super) fn layer_pictures(windows: &[Arc<Node>], layer: Id, frame: usize, at: Option<f64>) -> Option<Vec<Picture>> {
    let before = LIVE_AT.with(|live_time| live_time.replace(at));
    let all: Vec<Picture> = with_marked(vec![layer], || {
        windows.iter().flat_map(|window| flatten_at(window, frame)).collect()
    });
    LIVE_AT.with(|live_time| live_time.set(before));
    let start = all
        .iter()
        .position(|picture| picture.path == format!("{TRANSITION_MARK}:{layer:x}"))?;
    let end = start
        + all[start..]
            .iter()
            .position(|picture| picture.path == TRANSITION_END_MARK)?;
    Some(all[start + 1..end].to_vec())
}

/// `pictures` with each transition's old pictures put in after its mark, then `to`.
pub(super) fn with_old_pictures(pictures: Vec<Picture>, transitions: &[ScreenTransition]) -> Vec<Picture> {
    if transitions.is_empty() {
        return pictures;
    }
    let mut out = Vec::with_capacity(pictures.len());
    for picture in pictures {
        let layer = picture
            .path
            .strip_prefix(TRANSITION_MARK)
            .and_then(|rest| rest.strip_prefix(':'))
            .and_then(|hex| usize::from_str_radix(hex, 16).ok());
        match layer.and_then(|layer| transitions.iter().find(|transition| transition.layer == layer)) {
            Some(transition) => {
                let clip = picture.clip;
                out.push(Picture {
                    path: transition.mark(),
                    ..picture
                });
                out.extend(transition.old.iter().cloned());
                out.push(Picture {
                    path: TRANSITION_TO_MARK.into(),
                    ..mark_picture(clip)
                });
            }
            None => out.push(picture),
        }
    }
    out
}

/// The pictures as they were (`old`) or as they are: each transition among
/// them gives its old or its new pictures, without its marks.
pub(super) fn transition_side(pictures: Vec<Picture>, old: bool) -> Vec<Picture> {
    // For each transition open here: whether its old pictures come now.
    let mut sides: Vec<bool> = Vec::new();
    pictures
        .into_iter()
        .filter(|picture| {
            if picture.path == TRANSITION_TO_MARK {
                if let Some(side) = sides.last_mut() {
                    *side = false;
                }
                return false;
            }
            if picture.path == TRANSITION_END_MARK {
                sides.pop();
                return false;
            }
            if picture.path.starts_with(TRANSITION_MARK) {
                sides.push(true);
                return false;
            }
            sides.iter().all(|&side| side == old)
        })
        .collect()
}

/// A transition line made a dissolve (type `"fade"`, no subtype), its timing kept.
pub(super) fn dissolving(line: &str) -> String {
    let mut fields: Vec<&str> = line.split('\t').collect();
    if fields.len() > 2 {
        (fields[1], fields[2]) = ("fade", "");
    }
    fields.join("\t")
}

/// Whether a GL view whose layer is `gl_layer` is under the node whose layer
/// is `layer` (the transition runs on `layer`) among `windows`.
fn gl_layer_inside(windows: &[Arc<Node>], layer: Id, gl_layer: Id) -> bool {
    fn has_gl(node: &Node, gl_layer: Id) -> bool {
        (node.gl && node.gl_layer == gl_layer) || node.children.iter().any(|child| has_gl(child, gl_layer))
    }
    fn under(node: &Node, layer: Id, gl_layer: Id) -> bool {
        if node.layer == layer {
            return has_gl(node, gl_layer);
        }
        node.children.iter().any(|child| under(child, layer, gl_layer))
    }
    windows.iter().any(|window| under(window, layer, gl_layer))
}
