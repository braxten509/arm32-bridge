//! What the AR views share: their session, the camera's picture behind them and the nodes of the anchors.
//!
//! Used by `scene_view`, `sprite_view` and `coaching_view`. Uses `session`, `session_news`,
//! `media::video_assets::capture` and `graphics::drawing`'s pictures of the phone's.
//!
//! The camera's picture is drawn by the phone itself behind what the view draws, so the view is see-through
//! while the camera runs.
//!
//! Main parts, in order: the view and its session, the camera behind it, calls with numbers, the
//! anchors' nodes, and the delegate.

use super::session_anchors::{self, Name};
use super::vectors::Matrix;
use super::{anchors, camera, has_camera, kept_weakly, new_object, object_of, session, session_news};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::render::pieces;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::media::video_assets::capture;
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Set on a view while its background is cleared for the camera.
const CLEARED: &str = "augmentedCleared";
const BACKGROUND: &str = "augmentedBackground";
const WATCHED: &str = "augmentedWatched";

// ----- The view and its session -----

/// Has a view hear of its session from now on.
pub(super) fn watch(view: Id) {
    if property_get(view, WATCHED).is_none() {
        property_set(view, WATCHED, 1);
        session_news::watch(view);
    }
}

pub(super) fn adopt(view: Id, session: Id) {
    watch(view);
    property_set_object(view, "session", session);
    session_news::wake_views(session);
}

/// The view's session, made when first asked for. Without a camera a view has none, as in the simulator.
pub(super) fn session_of(view: Id) -> Id {
    match object_of(view, "session") {
        0 if has_camera() => {
            let session = new_object("ARSession");
            adopt(view, session);
            counted::release(session);
            session
        }
        session => session,
    }
}

/// The frame a view shows now, or 0.
pub(super) fn current_frame(view: Id) -> Id {
    match object_of(view, "session") {
        0 => 0,
        session => runtime::send(session, "currentFrame", &[]),
    }
}

pub(super) fn size_of(view: Id) -> Size {
    view_state(view).frame.size
}

/// The `UIInterfaceOrientation` the game shows itself in.
pub(super) fn orientation() -> isize {
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let orientation = runtime::send(application, "statusBarOrientation", &[]) as isize;
    match orientation {
        camera::PORTRAIT..=camera::LANDSCAPE_LEFT => orientation,
        _ => camera::PORTRAIT,
    }
}

// ----- The camera behind it -----

/// Draws the running camera behind a view, or takes it away; says whether it is there.
pub(super) fn show_camera(view: Id) -> bool {
    let angle = match orientation() {
        camera::PORTRAIT => 90,
        camera::UPSIDE_DOWN => 270,
        camera::LANDSCAPE_LEFT => 180,
        _ => 0,
    };
    let session = object_of(view, "session");
    let words = session::capture_of(session).and_then(|running| capture::live_picture(running, angle));
    let shown = words.is_some();
    let layer = runtime::send(view, "layer", &[]);
    pieces::set_phone_backdrop(layer, words.as_deref().unwrap_or(""));
    let cleared = property_get(view, CLEARED).unwrap_or(0) != 0;
    if shown && !cleared {
        property_set_object(view, BACKGROUND, runtime::send(view, "backgroundColor", &[]));
        let clear = runtime::send(runtime::class_named("UIColor"), "clearColor", &[]);
        runtime::send(view, "setBackgroundColor:", &[clear]);
        property_set(view, CLEARED, 1);
    } else if !shown && cleared {
        runtime::send(view, "setBackgroundColor:", &[object_of(view, BACKGROUND)]);
        property_set(view, CLEARED, 0);
    }
    shown
}

// ----- Calls with numbers -----

pub(super) fn set_point(object: Id, message: &str, point: Point) {
    let selector = runtime::sel(message);
    if let Some(found) = runtime::imp_for(object, selector) {
        // SAFETY: the message takes a point.
        let call: extern "C" fn(Id, Sel, Point) = unsafe { std::mem::transmute(found) };
        call(object, selector, point);
    }
}

pub(super) fn set_real(object: Id, message: &str, value: f64) {
    let selector = runtime::sel(message);
    if let Some(found) = runtime::imp_for(object, selector) {
        // SAFETY: the message takes a `CGFloat`.
        let call: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(found) };
        call(object, selector, value);
    }
}

pub(super) fn real_of(object: Id, message: &str) -> f64 {
    let selector = runtime::sel(message);
    runtime::imp_for(object, selector).map_or(0.0, |found| {
        // SAFETY: the message answers a `CGFloat`.
        let ask: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(found) };
        ask(object, selector)
    })
}

/// The method a class has for a message, for a subclass to call.
pub(super) fn inherited(class: &str, message: &str) -> Option<usize> {
    let class = runtime::class_named(class);
    let selector = runtime::sel(message);
    let found = runtime::lock().lookup(class, selector);
    found.map(|implementation| implementation as usize)
}

// ----- The anchors' nodes -----

/// How one kind of view keeps nodes for anchors.
pub(super) struct Graph {
    /// The first word of its delegate's messages.
    pub delegate: &'static str,
    pub node_class: &'static str,
    pub add: &'static str,
    pub remove: &'static str,
    pub parent: &'static str,
    /// Puts a node where its anchor is, for a graph in the world's own measures.
    pub place: fn(Id, Id),
}

/// An anchor a view has seen, with its node (0 if the delegate wanted none); both held.
#[derive(Clone, Copy)]
pub(super) struct Shown {
    /// The session's latest copy.
    pub anchor: Id,
    name: Name,
    pub node: Id,
    place: Matrix,
    /// The node's own scale, which a flat view's distance scales further.
    pub scale: [f64; 2],
}

#[derive(Default)]
struct Nodes {
    /// What the nodes were put under, held.
    root: Id,
    shown: Vec<Shown>,
}

static NODES: PerObject<Nodes> = PerObject::new();

pub(super) fn shown_by(view: Id) -> Vec<Shown> {
    NODES.read(view, |nodes| nodes.shown.clone()).unwrap_or_default()
}

/// The view's delegate if it listens to `message`, held until the caller releases it.
fn listener(view: Id, message: &str) -> Id {
    let delegate = kept_weakly::held(view, "delegate");
    if delegate != 0 && !runtime::responds(delegate, message) {
        counted::release(delegate);
        return 0;
    }
    delegate
}

/// Tells the view's delegate about an anchor's node, if it listens.
fn say(view: Id, graph: &Graph, what: &str, node: Id, anchor: Id) {
    let message = format!("{}:{what}", graph.delegate);
    let delegate = listener(view, &message);
    if delegate != 0 {
        runtime::send(delegate, &message, &[view, node, anchor]);
        counted::release(delegate);
    }
}

/// The node for a new anchor: the delegate's, or an empty one where the delegate has no say.
fn node_for(view: Id, graph: &Graph, anchor: Id) -> Id {
    let message = format!("{}:nodeForAnchor:", graph.delegate);
    let delegate = listener(view, &message);
    if delegate == 0 {
        return runtime::send(runtime::class_named(graph.node_class), "node", &[]);
    }
    let node = runtime::send(delegate, &message, &[view, anchor]);
    counted::release(delegate);
    node
}

/// Takes the nodes along when the game has given the view another scene: those still where the view put
/// them, not the ones the game moved under others.
fn move_to_root(view: Id, graph: &Graph, root: Id) {
    let before = NODES.with(view, |nodes| std::mem::replace(&mut nodes.root, root));
    if before == root {
        return;
    }
    runtime::send(root, "retain", &[]);
    if before == 0 {
        return;
    }
    for held in shown_by(view) {
        if held.node != 0 && runtime::send(held.node, graph.parent, &[]) == before {
            runtime::send(held.node, graph.remove, &[]);
            runtime::send(root, graph.add, &[held.node]);
        }
    }
    runtime::send(before, "release", &[]);
}

/// Makes a view's nodes follow the anchors of `frame`, under `root`.
pub(super) fn follow_anchors(view: Id, graph: &Graph, root: Id, frame: Id) {
    let list = runtime::send(frame, "anchors", &[]);
    let current: Vec<(Id, Name)> = match list {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
    .into_iter()
    .map(|anchor| (anchor, session_anchors::name_of(anchor)))
    .collect();
    if root != 0 {
        move_to_root(view, graph, root);
    }
    let latest = |name: Name| current.iter().find(|(_, one)| *one == name).map(|&(anchor, _)| anchor);
    let mut shown = shown_by(view);
    for gone in shown.iter().filter(|shown| latest(shown.name).is_none()) {
        if gone.node != 0 {
            runtime::send(gone.node, graph.remove, &[]);
            say(view, graph, "didRemoveNode:forAnchor:", gone.node, gone.anchor);
        }
        release(*gone);
    }
    shown.retain(|shown| latest(shown.name).is_some());
    for held in &mut shown {
        if let Some(anchor) = latest(held.name).filter(|&anchor| anchor != held.anchor) {
            runtime::send(anchor, "retain", &[]);
            runtime::send(held.anchor, "release", &[]);
            held.anchor = anchor;
        }
        let place = anchors::transform_of(held.anchor);
        if held.node != 0 && place != held.place {
            say(view, graph, "willUpdateNode:forAnchor:", held.node, held.anchor);
            held.place = place;
            (graph.place)(held.node, held.anchor);
            say(view, graph, "didUpdateNode:forAnchor:", held.node, held.anchor);
        }
    }
    NODES.with(view, |nodes| nodes.shown = shown);
    if root == 0 {
        return;
    }
    for &(anchor, name) in &current {
        let seen = |nodes: &Nodes| nodes.shown.iter().any(|shown| shown.name == name);
        if NODES.read(view, seen) == Some(true) {
            continue;
        }
        runtime::send(anchor, "retain", &[]);
        let node = node_for(view, graph, anchor);
        let mut added = Shown {
            anchor,
            name,
            node,
            place: anchors::transform_of(anchor),
            scale: [1.0; 2],
        };
        if node != 0 {
            runtime::send(node, "retain", &[]);
            added.scale = ["xScale", "yScale"].map(|message| match real_of(node, message) {
                scale if scale != 0.0 => scale,
                _ => 1.0,
            });
            (graph.place)(node, anchor);
            runtime::send(root, graph.add, &[node]);
        }
        NODES.with(view, |nodes| nodes.shown.push(added));
        if node != 0 {
            say(view, graph, "didAddNode:forAnchor:", node, anchor);
        }
    }
}

fn release(shown: Shown) {
    for object in [shown.anchor, shown.node] {
        if object != 0 {
            runtime::send(object, "release", &[]);
        }
    }
}

/// Lets go of everything a view that ends kept.
pub(super) fn forget(view: Id) {
    kept_weakly::forget(view);
    let nodes = NODES.forget(view).unwrap_or_default();
    nodes.shown.into_iter().for_each(release);
    if nodes.root != 0 {
        runtime::send(nodes.root, "release", &[]);
    }
}

/// The node a view keeps for an anchor, or nil.
pub(super) fn node_of(view: Id, anchor: Id) -> Id {
    if anchor == 0 {
        return 0;
    }
    let name = session_anchors::name_of(anchor);
    let shown = shown_by(view);
    shown
        .iter()
        .find(|shown| shown.name == name)
        .map_or(0, |shown| shown.node)
}

/// The anchor whose node `node` is, or lies under.
pub(super) fn anchor_of(view: Id, graph: &Graph, node: Id) -> Id {
    let shown = shown_by(view);
    let mut at = node;
    while at != 0 {
        if let Some(found) = shown.iter().find(|shown| shown.node == at) {
            return found.anchor;
        }
        at = runtime::send(at, graph.parent, &[]);
    }
    0
}

// ----- The view's delegate -----

pub(super) extern "C" fn delegate(this: Id, _: Sel) -> Id {
    kept_weakly::read(this, "delegate")
}

/// Keeps the delegate without holding it, and tells the class under this one, which calls it too.
pub(super) fn set_delegate(view: Id, parent: &str, delegate: Id) {
    kept_weakly::keep(view, "delegate", delegate);
    if let Some(found) = inherited(parent, "setDelegate:") {
        // SAFETY: `setDelegate:` takes the delegate.
        let set: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(found) };
        set(view, runtime::sel("setDelegate:"), delegate);
    }
}
