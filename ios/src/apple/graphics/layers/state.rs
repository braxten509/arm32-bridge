//! Per-layer state storage, view-backing lookup, and shared property helpers.
//!
//! Used by every submodule in `layers/` and re-exported from `super` for `uikit`, `animation`,
//! `drawing`, and `pictures`. Uses `super::super::geometry`, `crate::apple::core_data::changes`,
//! `crate::apple::shared::properties`, `crate::apple_objects::runtime`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: global layer map and thread-local new-layer list, `LayerState`, public
//! accessors (`created`, `commit_new`, `view_of`, `anchor`, `z_position`, `sublayers_of`,
//! `sublayer_transform`, `has_state`), and crate/submodule helpers (`is_kind`, `with`, `read`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::super::geometry::{Point, Rect, Transform3D, IDENTITY_3D};
use crate::apple::core_data::changes;
use crate::apple::screens::views::view_state;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Class, Id};

static LAYERS: Mutex<Option<HashMap<Id, LayerState>>> = Mutex::new(None);
static UI_VIEW_CLASS: OnceLock<Class> = OnceLock::new();

thread_local! {
    /// Layers created on this thread since its last transaction commit.
    static NEW_LAYERS: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
}

/// Layer fields that do not fit in the flat per-object property map.
#[derive(Clone)]
pub(super) struct LayerState {
    pub(super) bounds: Rect,
    pub(super) position: Point,
    pub(super) anchor: Point,
    pub(super) z: f64,
    pub(super) transform: Transform3D,
    pub(super) superlayer: Id,
    pub(super) sublayers: Vec<Id>,
    /// In a view's layer, the subview this layer is drawn immediately above (`0` means below every subview).
    ///
    /// On Apple a view's layer stores subviews' layers and standalone layers in one list; here subviews
    /// belong to the view, so this tracks where among them the app inserted the standalone layer.
    pub(super) above: Id,
    /// `CAMediaTiming`: the layer's local time is `(parent_time - begin) * speed + offset`.
    pub(super) begin: f64,
    pub(super) speed: f64,
    pub(super) offset: f64,
    /// `CAReplicatorLayer`'s per-instance transform step.
    pub(super) instance_transform: Transform3D,
    /// True after a transaction commits this layer; changes before the first commit do not trigger implicit actions.
    pub(super) committed: bool,
    /// Transform applied to every sublayer around this layer's anchor point.
    pub(super) sublayer_transform: Transform3D,
}

impl Default for LayerState {
    fn default() -> Self {
        LayerState {
            bounds: Rect::default(),
            position: Point::default(),
            anchor: Point { x: 0.5, y: 0.5 },
            z: 0.0,
            transform: IDENTITY_3D,
            superlayer: 0,
            sublayers: Vec::new(),
            above: 0,
            begin: 0.0,
            speed: 1.0,
            offset: 0.0,
            instance_transform: IDENTITY_3D,
            committed: false,
            sublayer_transform: IDENTITY_3D,
        }
    }
}

/// Records that `layer` was created during `-init`.
pub fn created(layer: Id) {
    with_quiet(layer, |_| ());
}

/// Marks all layers created on the current thread during this transaction as committed.
pub fn commit_new() {
    let created_layers = NEW_LAYERS.with(|list| std::mem::take(&mut *list.borrow_mut()));
    for layer in created_layers {
        with_quiet(layer, |state| state.committed = true);
    }
}

/// Returns the `UIView` backed by `layer`, or `0` for a standalone layer.
pub fn view_of(layer: Id) -> Id {
    let delegate = property_get(layer, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::is_kind_of(delegate, ui_view_class()) && view_state(delegate).layer == layer {
        delegate
    } else {
        0
    }
}

/// Returns the layer's normalized anchor point (default `(0.5, 0.5)`).
pub fn anchor(layer: Id) -> Point {
    read(layer, |state| state.anchor)
}

/// Returns the anchor point of a view's layer, defaulting to `(0.5, 0.5)` before a layer exists.
pub fn view_anchor(view: Id) -> Point {
    match view_state(view).layer {
        0 => Point { x: 0.5, y: 0.5 },
        layer => anchor(layer),
    }
}

/// Returns the layer's `zPosition`.
pub fn z_position(layer: Id) -> f64 {
    read(layer, |state| state.z)
}

/// Returns the sublayers attached directly to `layer`, from back to front.
pub fn sublayers_of(layer: Id) -> Vec<Id> {
    read(layer, |state| state.sublayers.clone())
}

/// Returns the layer's `sublayerTransform`.
pub fn sublayer_transform(layer: Id) -> Transform3D {
    read(layer, |state| state.sublayer_transform)
}

/// Reports whether `layer` has standalone state recorded in `LAYERS`.
pub fn has_state(layer: Id) -> bool {
    LAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|table| table.contains_key(&layer))
}

/// Reports whether `object` is an instance of `class_name` or a subclass.
pub(crate) fn is_kind(object: Id, class_name: &str) -> bool {
    let class = runtime::class_named(class_name);
    let runtime_table = lock();
    object != 0 && class != 0 && runtime_table.is_subclass(runtime_table.class_of(object), class)
}

/// Mutates `layer`'s state (creating it on first use) and marks `layer` changed so pictures rebuild.
///
/// No Objective-C message may be sent while inside `operation`.
pub(super) fn with<Result>(layer: Id, operation: impl FnOnce(&mut LayerState) -> Result) -> Result {
    let result = with_quiet(layer, operation);
    changes::changed(layer);
    result
}

/// Mutates `layer`'s state without marking a drawing change (used for creation and transaction commits).
pub(super) fn with_quiet<Result>(layer: Id, operation: impl FnOnce(&mut LayerState) -> Result) -> Result {
    let mut table = LAYERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    operation(table.get_or_insert_with(HashMap::new).entry(layer).or_insert_with(|| {
        NEW_LAYERS.with(|list| list.borrow_mut().push(layer));
        LayerState::default()
    }))
}

/// Reads `layer`'s state, falling back to default values if no state entry exists yet.
pub(super) fn read<Result>(layer: Id, operation: impl FnOnce(&LayerState) -> Result) -> Result {
    let table = LAYERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match table.as_ref().and_then(|map| map.get(&layer)) {
        Some(state) => operation(state),
        None => operation(&LayerState::default()),
    }
}

/// Reads an `f64` stored in the shared property map, or returns `default` when absent.
pub(super) fn get_f64(object: Id, key: &'static str, default: f64) -> f64 {
    property_get(object, key).map(f64::from_bits).unwrap_or(default)
}

/// Reads a `Point` stored across two keys in the shared property map.
pub(super) fn get_point(object: Id, keys: (&'static str, &'static str), default: Point) -> Point {
    Point {
        x: get_f64(object, keys.0, default.x),
        y: get_f64(object, keys.1, default.y),
    }
}

/// Stores a `Point` across two keys in the shared property map.
pub(super) fn set_point(object: Id, keys: (&'static str, &'static str), point: Point) {
    property_set(object, keys.0, point.x.to_bits());
    property_set(object, keys.1, point.y.to_bits());
}

/// Looks up and caches the `UIView` class pointer once registered.
fn ui_view_class() -> Class {
    if let Some(&class) = UI_VIEW_CLASS.get() {
        return class;
    }
    let class = runtime::class_named("UIView");
    if class != 0 {
        let _ = UI_VIEW_CLASS.set(class);
    }
    class
}
