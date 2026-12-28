//! What every `UIView` keeps: its place, its place in the tree, its layer, and its notes for automatic layout.
//!
//! Used by all of `screens` and by the drawing of views and layers, which is why it belongs to the graphics
//! part. Uses `crate::apple::graphics::{geometry, layers}` and `crate::apple::core_data::changes`.
//!
//! Main parts, in order: `ViewState` and `LayoutNotes`, reading and changing them, the mark for a new drawing,
//! `window_of`, and a view's frame and steps between views.

use std::sync::atomic::{AtomicBool, Ordering};

use rustc_hash::FxHashSet;

use crate::apple::core_data::changes;
use crate::apple::graphics::geometry::{self, concat, Point, Rect, Transform, IDENTITY};
use crate::apple::graphics::layers;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

const STATE_SLOT_OFFSET: usize = 8;
const MAX_HIERARCHY_DEPTH: usize = 256;

/// Some view was marked for drawing since the last display pass.
static DISPLAY_PENDING: AtomicBool = AtomicBool::new(true);

/// Per-instance layout, hierarchy, layer, and transform state stored on every `UIView`.
pub struct ViewState {
    pub frame: Rect,
    pub bounds_origin: Point,
    pub superview: Id,
    pub subviews: Vec<Id>,
    pub layer: Id,
    pub transform: Transform,
    /// Marked for `-layoutSubviews` in the run loop's next layout pass.
    pub needs_layout: bool,
    /// Own layout has started and its subtree is still being laid out.
    pub layout_active: bool,
    /// Marked for `-drawRect:` in the next display pass (starts true for initial draw).
    pub needs_display: bool,
    /// What automatic layout knows about the view.
    pub automatic: LayoutNotes,
}

/// Returns read-only access to `view`'s `ViewState`, initializing it lazily if needed.
pub fn view_state(view: Id) -> &'static ViewState {
    view_state_slot(view)
}

/// Returns mutable access to `view`'s `ViewState` and marks the view changed for redraw.
pub fn view_state_mut(view: Id) -> &'static mut ViewState {
    changes::changed(view);
    view_state_slot(view)
}

/// Returns the view's frame, computed as the bounding box of its transformed bounds when rotated or scaled.
pub extern "C" fn view_frame(this: Id, _selector: Sel) -> Rect {
    let state = view_state(this);
    if state.transform == IDENTITY {
        return state.frame;
    }
    let (frame, transform) = (state.frame, state.transform);
    let anchor = layers::view_anchor(this);
    let center = Point {
        x: frame.origin.x + frame.size.width * anchor.x,
        y: frame.origin.y + frame.size.height * anchor.y,
    };
    let bounds_box = layers::transformed_box(frame.size, anchor, transform);
    Rect {
        origin: Point {
            x: center.x + bounds_box.origin.x,
            y: center.y + bounds_box.origin.y,
        },
        size: bounds_box.size,
    }
}

/// Sends a method taking a `CGRect` (`setFrame:`, `setBounds:`) so game overrides run.
pub fn send_rect(view: Id, name: &str, rect: Rect) {
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(view, selector) {
        let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
        function(view, selector, rect);
    }
}

/// What a view remembers for automatic layout.
pub struct LayoutNotes {
    /// Rules place the view: `translatesAutoresizingMaskIntoConstraints` is off.
    pub placed_by_rules: bool,
    /// The active rules the view holds, first to last (kept references).
    pub rules: Vec<Id>,
    /// Where the rules put the view, in its superview.
    pub place: Option<Rect>,
    /// The same before rounding to pixels: left, top, width, height.
    pub numbers: [f64; 4],
    /// `-updateConstraints` has to be called before the next layout.
    pub wants_update: bool,
    /// Some rule counts on this hand-placed view's frame.
    pub frame_counts: bool,
    /// Some rule counts on how far this scroll view is scrolled.
    pub offset_counts: bool,
    /// Its place is being given to it right now.
    pub moving: bool,
    /// Only for a topmost view: something changed since its tree was last worked out.
    pub stale: bool,
    /// Only for a topmost view: its tree is being worked out right now.
    pub working: bool,
    /// Only for a topmost view: marks of the groups of rules worked out last time.
    pub solved: FxHashSet<u64>,
}

impl LayoutNotes {
    pub fn is_placed_by_rules(&self) -> bool {
        self.placed_by_rules
    }

    pub fn has_rules(&self) -> bool {
        !self.rules.is_empty()
    }
}

impl Default for LayoutNotes {
    fn default() -> LayoutNotes {
        LayoutNotes {
            placed_by_rules: false,
            rules: Vec::new(),
            place: None,
            numbers: [0.0; 4],
            wants_update: true,
            frame_counts: false,
            offset_counts: false,
            moving: false,
            stale: false,
            working: false,
            solved: FxHashSet::default(),
        }
    }
}

/// Returns mutable access for layout/display bookkeeping without marking visual changes.
pub fn view_state_raw(view: Id) -> &'static mut ViewState {
    view_state_slot(view)
}

fn view_state_slot(view: Id) -> &'static mut ViewState {
    unsafe {
        let slot = (view + STATE_SLOT_OFFSET) as *mut *mut ViewState;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(ViewState {
                frame: Rect::default(),
                bounds_origin: Point::default(),
                superview: 0,
                subviews: Vec::new(),
                layer: 0,
                transform: IDENTITY,
                needs_layout: false,
                layout_active: false,
                needs_display: true,
                automatic: LayoutNotes::default(),
            }));
            mark_display_pending();
        }
        &mut **slot
    }
}

/// Has the run loop draw soon.
pub fn mark_display_pending() {
    DISPLAY_PENDING.store(true, Ordering::SeqCst);
}

/// Whether some view was marked for drawing since this was last asked.
pub fn take_display_pending() -> bool {
    DISPLAY_PENDING.swap(false, Ordering::SeqCst)
}

/// Walks superviews to find the enclosing `UIWindow` of `view`, or `0` when detached.
pub fn window_of(view: Id) -> Id {
    let mut current = view;
    let window_class = runtime::class_named("UIWindow");
    for _ in 0..MAX_HIERARCHY_DEPTH {
        if current == 0 {
            return 0;
        }
        let class = lock().class_of(current);
        if lock().is_subclass(class, window_class) {
            return current;
        }
        current = view_state(current).superview;
    }
    0
}

/// Returns the smallest rectangle enclosing all four transformed corners of `rect`.
pub fn convert_rect(transform: Transform, rect: Rect) -> Rect {
    let (left, top, right, bottom) = (
        rect.origin.x,
        rect.origin.y,
        rect.origin.x + rect.size.width,
        rect.origin.y + rect.size.height,
    );
    let corners =
        [(left, top), (right, top), (left, bottom), (right, bottom)].map(|(x, y)| geometry::apply(transform, x, y));
    let (min_x, max_x) = corners
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), corner| {
            (low.min(corner.0), high.max(corner.0))
        });
    let (min_y, max_y) = corners
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), corner| {
            (low.min(corner.1), high.max(corner.1))
        });
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Returns the affine transform from one view's bounds into its superview's coordinate space.
pub fn view_step(view: Id) -> Transform {
    let state = view_state(view);
    let anchor = layers::view_anchor(view);
    let size = state.frame.size;
    let (anchor_x, anchor_y) = (size.width * anchor.x, size.height * anchor.y);
    let to_anchor = Transform {
        tx: -(state.bounds_origin.x + anchor_x),
        ty: -(state.bounds_origin.y + anchor_y),
        ..IDENTITY
    };
    let to_superview = Transform {
        tx: state.frame.origin.x + anchor_x,
        ty: state.frame.origin.y + anchor_y,
        ..IDENTITY
    };
    concat(concat(to_anchor, state.transform), to_superview)
}
