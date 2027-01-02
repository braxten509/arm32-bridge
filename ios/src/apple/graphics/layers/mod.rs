//! `CALayer` state, geometry, actions, hierarchy, appearance, timing, KVC, and subclasses (text too).
//!
//! Used by `crate::apple::register`, `crate::apple::screens::views`, `crate::apple::screens::touch`, `crate::apple::screens::controls`,
//! and sibling `graphics::{animation, drawing, pictures}`. Uses `super::{animation, drawing, geometry}`,
//! `crate::apple::core_data::{changes, collections, string}`, `crate::apple::services::small_classes`,
//! `crate::apple::shared::{object, properties}`, `crate::apple_objects::runtime`, and `crate::fw::{touch, uikit}`.
//!
//! A view's layer is the view's other face: its bounds, position, frame, transform, opacity, hidden
//! state, and background colour delegate to the view, while standalone layers own their own state.
//!
//! Main parts, in order: submodule declarations, public and crate-internal re-exports, and `register`
//! to attach `CALayer` methods and define `CAGradientLayer`, `CAReplicatorLayer`, and `CAShapeLayer`.

mod actions;
pub mod appearance;
mod completeness;
pub mod display;
mod emitter_layer;
mod emitter_particles;
mod extras;
pub mod filters;
pub mod geometry;
pub mod hierarchy;
pub mod key_value;
mod metal_display_link;
pub mod state;
mod subclasses;
mod text_layer;
pub mod timing;

#[cfg(feature = "own_tests")]
mod layers_tests;

use crate::apple_objects::runtime;

pub use appearance::{
    background, contents, contents_are_flipped, contents_gravity, contents_scale, double_sided, hidden, looks,
    mask_owner, masks, opacity, path_holders, rasterizes, Looks, BOTTOM_LEFT, BOTTOM_RIGHT, TOP_LEFT, TOP_RIGHT,
};
pub use emitter_layer::particles;
pub use emitter_particles::Drawn;
pub use extras::contents_stretch;
pub(crate) use filters::LUMA;
pub use filters::{effects, reach, show_material, ColorTable, Effects, Filter, Material};
pub use geometry::{
    affine_of, affine_to_3d, bounds, frame, notify_change, position, to_parent, to_root, transform, view_transform_set,
};
pub use geometry::{place_in_frame, transformed_box};
pub use hierarchy::{children, parent_of, shown, view_children, Child};
pub use key_value::{boxed, kvc_get, kvc_set, number_value, send_struct, unboxed, Kind};
pub(crate) use state::is_kind;
pub use state::{
    anchor, commit_new, created, has_state, sublayer_transform, sublayers_of, view_anchor, view_of, z_position,
};
pub use subclasses::{gradient_points, gradient_stops, replication, shape_fill, shape_line, shape_look};
pub use text_layer::text_layer_look;
#[cfg(feature = "own_tests")]
pub(crate) use timing::layer_set_speed;
pub use timing::{global_time, local_time};

/// Registers `CALayer` methods and the `CAGradientLayer`, `CAReplicatorLayer`, and `CAShapeLayer` subclasses.
pub fn register() {
    let layer = runtime::class_named("CALayer");
    actions::register(layer);
    hierarchy::register(layer);
    geometry::register(layer);
    appearance::register(layer);
    timing::register(layer);
    key_value::register(layer);
    extras::register(layer);
    completeness::register(layer);
    metal_display_link::register(layer);
    filters::register();
    subclasses::register();
    emitter_layer::register();
    text_layer::register();
}
