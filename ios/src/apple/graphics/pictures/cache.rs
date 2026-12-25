//! Snapshot node cache, label look cache, UIKit class lookup, and dirty-object invalidation.
//!
//! Used by `pictures::snapshot`, `pictures::layers`, `pictures::tick`, `pictures::verify`, and
//! cache unit tests so untouched subtrees and unchanged labels are reused across commits.
//!
//! Uses `super::{resolve, snapshot, types, verify}`, `crate::apple::core_data::changes`,
//! `crate::apple::graphics::{drawing, geometry, layers, metal}`, `crate::apple_objects::runtime`, and
//! `crate::fw::{controls, uikit}`.
//!
//! Main parts, in order: dirty limit and thread-local caches, class-lookup tables (`Classes`,
//! `Kinds`), label look caching, node caching/reuse, and dirty-object invalidation.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::resolve::pixels_per_point;
use super::snapshot::snapshot;
use super::types::Node;
use super::verify::{full_pictures, verify_pictures};
use crate::apple::core_data::changes;
use crate::apple::graphics::drawing::TextLook;
use crate::apple::graphics::geometry::Transform;
use crate::apple::graphics::layers;
use crate::apple::graphics::metal;
use crate::apple::screens::controls;
use crate::apple::screens::views::{self, view_state};
use crate::apple_objects::runtime::{self, Class, Id};

/// At most this many marked objects are followed one by one; more means
/// the whole tree is built again (a burst of changes).
const DIRTY_LIMIT: usize = 4096;

thread_local! {
    /// Cached label looks paired with their content stamp and size.
    ///
    /// Keeps this commit's looks and the last commit's looks so labels off screen for a full
    /// commit are released (matching Apple's layer backing-store lifetime).
    static LOOKS: RefCell<[HashMap<Id, (u64, (f64, f64), Option<TextLook>)>; 2]> =
        RefCell::new([HashMap::new(), HashMap::new()]);
    /// Looks worked out (not kept), for tests.
    pub(super) static LOOKS_MADE: Cell<usize> = const { Cell::new(0) };
    /// Reusable nodes of the last committed screen, keyed by view or layer id.
    ///
    /// On the next commit an untouched subtree is taken from here instead of built again
    /// (matching Apple's `CA::Layer::commit_if_needed` visiting only marked parts).
    static NODE_CACHE: RefCell<HashMap<Id, Arc<Node>>> = RefCell::new(HashMap::new());
    /// Whether nodes being built may come from `NODE_CACHE` (off for replicator copies).
    static CACHING: Cell<bool> = const { Cell::new(false) };
    /// Nodes built (not taken from the cache) since the count was reset.
    pub(super) static BUILT: Cell<usize> = const { Cell::new(0) };
    /// The screen size, window turn and pixels per point the cache was built for.
    static CACHE_SCREEN: Cell<Option<((f64, f64, f64), Option<Transform>, f64)>> = const { Cell::new(None) };
}

/// The UIKit and Core Animation classes that show something.
pub(super) struct Classes {
    pub(super) image_view: Class,
    pub(super) label: Class,
    pub(super) button: Class,
    pub(super) text_field: Class,
    pub(super) text_view: Class,
    pub(super) table: Class,
    pub(super) cell: Class,
    pub(super) progress: Class,
    pub(super) gl_layer: Class,
    pub(super) metal_layer: Class,
    pub(super) gradient_layer: Class,
    pub(super) shape_layer: Class,
    pub(super) image: Class,
}

impl Classes {
    /// Looks up the runtime class pointers once per commit.
    pub(super) fn find() -> Classes {
        Classes {
            gradient_layer: runtime::class_named("CAGradientLayer"),
            shape_layer: runtime::class_named("CAShapeLayer"),
            image: runtime::class_named("UIImage"),
            image_view: runtime::class_named("UIImageView"),
            label: runtime::class_named("UILabel"),
            button: runtime::class_named("UIButton"),
            text_field: runtime::class_named("UITextField"),
            text_view: runtime::class_named("UITextView"),
            table: runtime::class_named("UITableView"),
            cell: runtime::class_named("UITableViewCell"),
            progress: runtime::class_named("UIProgressView"),
            gl_layer: runtime::class_named("CAEAGLLayer"),
            metal_layer: runtime::class_named("CAMetalLayer"),
        }
    }

    /// Reports whether `layer` is a GPU-backed OpenGL ES or Metal layer.
    pub(super) fn is_gpu_layer(&self, layer: Id) -> bool {
        Self::is(layer, self.gl_layer) || Self::is(layer, self.metal_layer) || metal::owns_window_frames(layer)
    }

    /// Reports whether `view` is an instance of `class` or one of its subclasses.
    pub(super) fn is(view: Id, class: Class) -> bool {
        let runtime = runtime::lock();
        class != 0 && runtime.is_subclass(runtime.class_of(view), class)
    }
}

/// The classes a marked object is told apart by during invalidation.
struct Kinds {
    view: Class,
    layer: Class,
    control: Class,
}

impl Kinds {
    fn find() -> Kinds {
        Kinds {
            view: runtime::class_named("UIView"),
            layer: runtime::class_named("CALayer"),
            control: runtime::class_named("UIControl"),
        }
    }
}

/// Returns a label's `TextLook` for `size`, reusing an earlier build while content is unchanged.
///
/// A fade, a move, or hiding keeps the cached look; when caching is disabled (such as during a
/// full verification build) the look is always computed afresh.
pub(super) fn label_look_kept(label: Id, size: (f64, f64)) -> Option<TextLook> {
    let caching = CACHING.with(|flag| flag.get());
    let stamp = views::content_stamp(label);
    if caching {
        let kept = LOOKS.with(|looks| {
            let mut looks = looks.borrow_mut();
            let kept = looks[0]
                .get(&label)
                .or_else(|| looks[1].get(&label))
                .filter(|(kept_stamp, kept_size, _)| *kept_stamp == stamp && *kept_size == size)
                .cloned();
            kept.inspect(|entry| drop(looks[0].insert(label, entry.clone())))
        });
        if let Some((_, _, look)) = kept {
            return look;
        }
    }
    LOOKS_MADE.with(|made| made.set(made.get() + 1));
    let look = controls::label_look(label);
    if caching {
        LOOKS.with(|looks| looks.borrow_mut()[0].insert(label, (stamp, size, look.clone())));
    }
    look
}

/// Returns `id`'s node from the last commit while caching and depth still match.
pub(super) fn cached(id: Id, depth: usize) -> Option<Arc<Node>> {
    if !CACHING.with(|flag| flag.get()) {
        return None;
    }
    NODE_CACHE.with(|cache| cache.borrow().get(&id).filter(|node| node.depth == depth).cloned())
}

/// Runs `make` with node caching enabled or disabled.
pub(super) fn with_caching<T>(on: bool, make: impl FnOnce() -> T) -> T {
    let before = CACHING.with(|flag| flag.replace(on));
    let made = make();
    CACHING.with(|flag| flag.set(before));
    made
}

/// The windows' node trees, untouched parts taken from the last commit
/// (all built afresh with `IOS_PICTURES_FULL=1`).
pub(super) fn build_windows(windows: &[Id], classes: &Classes) -> Vec<Arc<Node>> {
    with_caching(!full_pictures(), || {
        windows.iter().map(|&window| snapshot(window, classes, 0)).collect()
    })
}

/// The committed screen's reusable nodes become the cache (what is no
/// longer on the screen leaves it).
pub(super) fn keep_reusable(nodes: &[Arc<Node>]) {
    fn keep(node: &Arc<Node>, into: &mut HashMap<Id, Arc<Node>>) {
        // A replicator's copy (no id) is built its delay late: none of it is kept.
        if node.id == 0 {
            return;
        }
        if node.reusable {
            into.insert(node.id, node.clone());
        }
        node.children
            .iter()
            .chain(node.mask.iter())
            .for_each(|child| keep(child, into));
    }
    let mut kept = HashMap::new();
    nodes.iter().for_each(|node| keep(node, &mut kept));
    NODE_CACHE.with(|cache| *cache.borrow_mut() = kept);
    turn_looks();
}

/// Whether a built node can be kept and reused on the next commit.
///
/// Requires `still` (no running animation, table cell, or unowned mask), nothing changing without
/// a mark, and reusable children and mask.
pub(super) fn reusable(node: &Node, still: bool) -> bool {
    still
        && !node.changing
        && !node.video
        && node.motion.is_empty()
        && node.picture_motion.is_empty()
        && node.mask.as_ref().is_none_or(|mask| mask.reusable)
        && node.children.iter().all(|child| child.reusable)
}

/// Drops cached nodes touched by marks since the last commit.
///
/// Clears the entire cache when screen size, window turn, or pixel scale changed, or when too
/// many objects were marked in one burst.
pub(super) fn commit_dirty() {
    let screen = (views::screen_points(), views::window_turn(), pixels_per_point());
    let moved = CACHE_SCREEN.with(|cache_screen| cache_screen.replace(Some(screen))) != Some(screen);
    let dirty = changes::take_dirty();
    let cleared = NODE_CACHE.with(|cache_cell| {
        let mut cache = cache_cell.borrow_mut();
        let reason = match dirty {
            _ if moved => Some("the screen size, turn or scale changed".to_string()),
            None => Some("too many marks to list".to_string()),
            Some(mut dirty) => {
                dirty.sort_unstable();
                dirty.dedup();
                if dirty.len() > DIRTY_LIMIT {
                    Some(format!("{} objects marked", dirty.len()))
                } else {
                    if !cache.is_empty() {
                        let kinds = Kinds::find();
                        for object in dirty {
                            invalidate(object, &kinds, &mut cache);
                        }
                    }
                    None
                }
            }
        };
        if reason.is_some() {
            cache.clear();
        }
        reason
    });
    if let Some(reason) = cleared.filter(|_| verify_pictures()) {
        thread_local! {
            static SAID: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
        }
        if SAID.with(|said| {
            let mut said = said.borrow_mut();
            said.len() < 50 && said.insert(reason.clone())
        }) {
            crate::log!("pictures: cache dropped: {reason}");
        }
    }
}

/// Rotates this commit's label looks into the previous commit's slot.
fn turn_looks() {
    LOOKS.with(|looks| {
        let mut looks = looks.borrow_mut();
        looks[1] = std::mem::take(&mut looks[0]);
    });
}

/// Drops the cached nodes a change to `object` makes stale.
///
/// Evicts `object` and every ancestor up to its window (superviews, superlayers, and mask
/// owners), plus everything inside a `UIControl` because its parts depend on control state.
///
/// Off-screen climbs stop where the view is detached; detached nodes leave the cache after the
/// next commit anyway and rebuild afresh when re-added.
fn invalidate(object: Id, kinds: &Kinds, cache: &mut HashMap<Id, Arc<Node>>) {
    let is_view = |candidate: Id| runtime::is_kind_of(candidate, kinds.view);
    if object == 0 || !is_view(object) && !runtime::is_kind_of(object, kinds.layer) {
        // Anything else drawn is read through a view or layer that is marked
        // when it changes (pictures and colours don't change; an edited
        // CGPath marks the layers drawing it).
        return;
    }
    if runtime::is_kind_of(object, kinds.control) {
        fn drop_inside(view: Id, cache: &mut HashMap<Id, Arc<Node>>, depth: usize) {
            for &subview in view_state(view).subviews.iter().filter(|_| depth < 64) {
                cache.remove(&subview);
                drop_inside(subview, cache, depth + 1);
            }
        }
        drop_inside(object, cache, 0);
    }
    // A layer's next one up: its superlayer, or the layer it masks.
    let above_layer = |layer: Id| match layers::parent_of(layer) {
        0 => layers::mask_owner(layer),
        parent => parent,
    };
    let mut current = object;
    for _ in 0..256 {
        cache.remove(&current);
        current = if is_view(current) {
            let state = view_state(current);
            match (state.superview, state.layer) {
                (0, 0) => 0,
                // (A view's layer may hang in a layer of its own.)
                (0, layer) => above_layer(layer),
                (superview, _) => superview,
            }
        } else {
            match layers::view_of(current) {
                0 => above_layer(current),
                view => view,
            }
        };
        if current == 0 {
            break;
        }
    }
}
