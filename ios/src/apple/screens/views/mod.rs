//! Core UIKit views, windows, view controllers, screens, scenes, colors, images, and animations.
//!
//! Used by `apple::register`, sibling `screens` modules (`controls`, `gestures`, `nib`,
//! `pickers`, `storyboard`, `tables`, `touch`, `typing`), `graphics::{animation, drawing,
//! layers, pictures}`, `core_data::run_loop`, `media`, and `services::unavailable`.
//!
//! Uses `crate::apple::graphics::geometry`, `crate::apple::shared::properties`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, public and crate re-exports preserving the
//! `views` surface, and `register` wiring every UIKit class in dependency order.

mod accelerometer;
mod animations;
mod appearance_queue;
mod application;
mod color;
pub(super) use color::is_named_color;
mod color_parts;
mod controller;
mod coordinate_spaces;
mod device;
mod first_settings;
mod hierarchy;
mod image;
mod image_view;
mod keyframes;
mod layer;
mod layout;
mod modal_dismiss;
mod modal_motion;
mod named_images;
mod passing;
mod presentation;
mod property_animator;
mod responder;
mod scenes;
mod screen;
mod timing_parameters;
mod transitions;
mod update_link;
mod updates;
mod view;
mod window;

#[cfg(feature = "own_tests")]
mod animation_tests;
#[cfg(feature = "own_tests")]
mod controller_tests;
#[cfg(feature = "own_tests")]
mod image_and_color_tests;
#[cfg(feature = "own_tests")]
mod layout_tests;
#[cfg(feature = "own_tests")]
mod presentation_tests;
#[cfg(feature = "own_tests")]
mod screen_tests;
#[cfg(feature = "own_tests")]
mod view_tests;

use crate::apple::graphics::geometry;
use crate::loader::symbols::Registry;

pub use crate::apple::shared::properties::{
    content_stamp, property_get, property_set, property_set_held, property_set_object,
};
#[cfg(feature = "own_tests")]
pub(crate) use accelerometer::reset_for_tests as reset_accelerometer_for_tests;
pub(crate) use accelerometer::{cancel_shake_for_pause, deliver_sample as deliver_accelerometer_sample};
pub(crate) use animations::{animate_evenly, animate_here, in_animation, may_animate, will_change, without_animation};
pub(in crate::apple::screens) use appearance_queue::{before_layout, defers_appearance, forget_all, uses_modern_uikit};
pub use application::ignoring_touches;
pub use color::color;
pub(in crate::apple::screens) use color::COLOR_INSTANCE_SIZE;
pub(crate) use color::{gray, is_gray, mark_gray};
#[cfg(feature = "own_tests")]
pub(crate) use controller::controller_transition;
pub(crate) use controller::load_default_view;
#[cfg(target_os = "android")]
pub(crate) use controller::warn_loaded_controllers;
#[cfg(feature = "own_tests")]
pub(crate) use device::reset_orientation_for_tests;
pub(crate) use device::{built_for_ios6, reported_system_version, update_orientation_from_gravity};
pub(super) use hierarchy::{attach, convert_point_between, convert_rect_between};
pub(crate) use hierarchy::{convert_rect, detach, window_of};
#[cfg(feature = "own_tests")]
pub use image::clear_app_files;
pub(crate) use image::{copy_image_marks, image_changed};
pub use image::{image_info, image_points, make_image, ImageInfo};
pub use image_view::{
    image_view_animating_at, image_view_drawn, image_view_resolved_highlighted_image, image_view_resolved_image,
    image_view_shown,
};
pub use layout::{display_pass, layout_pass};
pub(crate) use layout::{display_tree, draws_itself};
pub(in crate::apple::screens) use layout::{layout_wanted, set_needs_layout};
pub use modal_motion::modal_transition_running;
pub(super) use modal_motion::{complete_after, next_modal_token};
pub(super) use presentation::{close_shown, drain_modal_queue};
pub(super) use responder::{clear_focus, has_focus, responder_window, retained_first_responder, take_focus};
pub(crate) use responder::{first_responder_for, key_target, next_responder, pass_touch};
pub(crate) use scenes::{connect_launch_scene, scene_state_changed, uses_scenes};
pub(crate) use screen::wants_dark;
pub use screen::{display, reported_screen_points, screen_points};
pub(crate) use screen::{place_upright, sdk_of_app, turn_interface, window_turn};
pub(crate) use transitions::add_view_transition;
pub(in crate::apple::screens) use view::view_state_raw;
pub(crate) use view::{content_scale, send_rect, view_frame};
pub use view::{view_state, view_state_mut, ViewState};
#[cfg(feature = "own_tests")]
pub(crate) use window::count_as_shown;
pub(super) use window::{
    appeared_at_once, did_appear, did_appear_without_layout, did_disappear, disappeared_at_once, leaves_after_all,
    stays_after_all, take_out, will_appear, will_disappear,
};
pub(crate) use window::{drawn_windows, overlay, set_overlay};
pub use window::{key_window, windows};

/// Registers all core UIKit classes, selectors, and exported constants in dependency order.
pub fn register(registry: &mut Registry) {
    geometry::register(registry);
    application::register_notifications();
    screen::register();
    device::register();
    responder::register();
    view::register();
    timing_parameters::register();
    property_animator::register();
    window::register(registry);
    controller::register();
    updates::register();
    update_link::register();
    layer::register();
    color::register();
    super::traits::register_colors();
    image::register();
    image_view::register();
    accelerometer::register();
    application::register(registry);
    super::traits::register();
    named_images::register();
    scenes::register(registry);
    coordinate_spaces::register();
}
