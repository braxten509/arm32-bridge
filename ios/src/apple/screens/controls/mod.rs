//! UIKit controls, text, scrolling, navigation, tables, collections, stacks, alerts, and pickers.
//!
//! Used by `apple::register` (`register`), `graphics::{drawing, pictures}`, `core_data::run_loop`,
//! `screens::{nib, pickers, storyboard, tables, touch, typing, views}`, and
//! `services::{game_center, store_kit, unavailable}`.
//!
//! Uses `core_data`, `graphics`, `screens::{touch, views}`, `services::extras`, `shared`,
//! `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: job submodules, companion test modules, public and crate-internal
//! re-exports, and `register` in class-inheritance order.

pub use gamebridge_graphics::apple::screens::controls::{
    dynamic_type, font_descriptor, font_descriptor_matching, font_descriptor_traits, font_metrics, fonts, shadow,
    text_styles,
};

mod accessibility;
mod activities;
mod alert_actions;
mod alert_controller;
mod alert_drawing;
mod alert_looks;
mod alert_room;
mod alerts;
mod appearance_proxy;
mod attribution;
mod auto_layout;
mod bar_appearances;
mod bar_glass;
mod bar_items;
mod bar_layout;
mod bar_pictures;
mod bars;
mod browser_names;
pub mod button_layout;
mod buttons;
mod calendar_view;
mod choosers;
mod collation;
mod collections;
pub(super) mod configurations;
mod control;
mod control_parts;
mod controller_and_table_extras;
mod data_asset;
mod date_picker;
mod date_wheels;
mod diffable;
mod document_interaction;
mod document_overlay;
mod document_screens;
mod documents;
pub(super) mod drag_and_drop;
pub mod field_looks;
mod find;
mod formatting;
mod haptics;
mod helpers;
mod image_assets;
pub(crate) mod input_views;
mod keyboard_dismissal;
pub mod labels;
mod list_cells;
mod menus;
pub mod modern;
mod motion_effects;
mod navigation;
mod navigation_items;
mod newer_views;
mod notifications;
mod page_and_split;
mod page_box;
pub(in crate::apple::screens) mod page_control;
mod phone_documents;
pub mod phone_share;
pub use phone_share::picture_bytes;
mod picture_picker;
pub(super) mod presenting;
pub mod presses;
pub mod printing;
mod refresh_control;
pub mod scroll;
mod scroll_bar_drag;
mod scroll_bars;
mod scroll_drag;
mod scroll_gestures;
mod scroll_motion;
mod scroll_physics;
mod scroll_zoom;
mod search;
pub(super) mod section_index;
mod segmented_control;
mod segments;
mod selection;
mod sharing;
mod slider_tracks;
mod sliders;
mod spelling;
mod spinners;
mod stack_view;
mod steppers;
pub(crate) mod surfaces;
pub(super) mod swipe_actions;
mod switches;
mod tables;
mod tabs;
mod text_drag;
mod text_inputs;
mod text_kit;
mod text_protocol;
mod tint;
mod video_editor;
mod view_extras;
pub mod virtual_pad;
mod visual_effects;
mod web_alerts;
mod web_kit_calls;
mod web_kit_scripts;
mod web_kit_settings;
mod web_kit_store;
mod web_loading;
mod web_view_pages;
mod web_views;
mod wheel_motion;
mod wheel_picker;
mod writing;

#[cfg(feature = "own_tests")]
mod alerts_tests;
#[cfg(feature = "own_tests")]
mod buttons_tests;
#[cfg(feature = "own_tests")]
mod controls_drawing_tests;
#[cfg(feature = "own_tests")]
mod page_box_tests;
#[cfg(feature = "own_tests")]
mod scroll_drag_tests;
#[cfg(feature = "own_tests")]
mod scroll_motion_tests;
#[cfg(feature = "own_tests")]
mod tables_and_system_tests;

use crate::loader::symbols::Registry;

pub(crate) use alert_room::{box_above_keyboard, box_back};
pub use alerts::Buttons;
pub(in crate::apple::screens) use auto_layout::{
    adopt_rules, bounds_of, controller_respects_changed, fitting_size, has_rules_in_subtree, keyboard_layout_changed,
    layout_changed, margins_of, place_by_rules, set_strengths, system_minimum_margins, told_size,
};
pub use auto_layout::{
    ended, geometry_changed, joined, leaving, offset_changed, own_size_changed, place_children, refresh,
    register_layout, take_own_size, LayoutNotes,
};
pub use button_layout::button_press_pictures;
pub(crate) use button_layout::{button_title_view, is_system_button_picture};
pub(crate) use buttons::{button_take_content, show_ready_made};
pub(crate) use control::{control_touches_ended, listens_for, send_actions};
pub(crate) use control_parts::slide;
#[cfg(feature = "own_tests")]
pub(crate) use field_looks::field_words;
pub use field_looks::{field_pieces, is_on_clear};
pub use fonts::{font, font_name_and_size, system_font, text_size};
pub(crate) use formatting::dismiss as end_formatting;
pub use helpers::{call_block_later, call_block_later_releasing, later, not_drawn, tell, Insets};
pub use helpers::{colored as color_of, relayout_holding_stack};
pub(in crate::apple::screens) use helpers::{get_id, new_view_named, object_dealloc};
pub(crate) use labels::label_draws_plainly;
pub use labels::label_look;
pub(crate) use menus::offer as offer_text_commands;
pub(crate) use modern::symbols::{
    is_symbol as is_symbol_image, resolved_with_preferred as resolve_symbol_image,
    resolved_with_preferred_for_traits as resolve_symbol_image_for_traits, symbol_configuration_for_font,
    symbol_configuration_with_scale, symbol_uses_text_style,
};
pub use notifications::{app_current_notification_settings, app_register_user_notification_settings};
pub(in crate::apple::screens) use page_and_split::view_joined_window as controller_joined_window;
#[cfg(target_os = "android")]
pub use presses::cancel_all;
pub use presses::{hardware_key, KeyFromPhone};
#[cfg(feature = "own_tests")]
pub use scroll::set_test_tracking;
pub use scroll::{
    clamp_content_offset, content_offset_of, insets_around, scroll_to_offset, scrolling, stay_within_end, tracking,
};
pub(crate) use scroll_bars::scroll_view_came;
pub(crate) use scroll_drag::{finger_came, finger_left, forget_scrolling};
pub(crate) use scroll_gestures::{
    make_scroll_gestures, scroll_gesture_may_begin, scroll_gesture_takes, scroll_gesture_told,
};
pub(crate) use scroll_motion::frame_delay;
pub(in crate::apple::screens) use scroll_motion::update_slide_target;
pub use shadow::{make_shadow, shadow_parts};
pub(crate) use spinners::spinner_show;
pub(crate) use tint::{chosen_tint, tint_moved, tint_of};
pub use web_views::show_page as show_web_page;
/// The content controller's handlers and scripts, for running them.
pub mod script_content {
    pub use super::web_kit_scripts::{
        all_worlds, handler, handler_names, handlers_of_view, scripts_of_view, world_of_pages,
    };
    pub use super::web_kit_store::{cookie_storage_of_store, profile_of_store};
}
pub(crate) use tables::{
    add_path, clear_selection, deselect_path, heading_parts, registered_class, replace_selection, same_path,
    select_path, selected,
};
pub(crate) use text_drag::selection_made as text_selection_made;
pub(crate) use text_kit::{replace_typed, selection_changed};
pub(crate) use text_protocol::{replaces_marked, selection_moved as selection_left_marked, set_marked_region};
pub(super) use wheel_picker::pieces as picker_pieces;

/// Registers all UIKit control, text, scrolling, navigation, table, collection, alert, and picker classes.
pub fn register(registry: &mut Registry) {
    accessibility::register(registry);
    fonts::register();
    dynamic_type::register(registry);
    font_descriptor::register(registry);
    shadow::register();
    sharing::register(registry);
    labels::register();
    control::register();
    sliders::register();
    slider_tracks::register();
    spinners::register();
    buttons::register();
    text_inputs::register_text_field();
    scroll::register();
    scroll_bars::register();
    refresh_control::register();
    text_inputs::register_text_view();
    web_views::register();
    web_loading::register();
    web_kit_settings::register(registry);
    bars::register();
    bar_pictures::register();
    navigation::register();
    tabs::register();
    bar_items::register();
    bar_appearances::register();
    page_and_split::register();
    documents::register();
    collation::register();
    search::register();
    newer_views::register();
    tint::register();
    web_kit_calls::register();
    browser_names::register();
    appearance_proxy::register();
    tables::register();
    tabs::register_after_tables();
    collections::register(registry);
    diffable::register();
    section_index::register();
    list_cells::register(registry);
    configurations::register(registry);
    document_screens::register();
    swipe_actions::register();
    alerts::register();
    presenting::register();
    picture_picker::register(registry);
    notifications::register();
    view_extras::register();
    controller_and_table_extras::register();
    switches::register();
    virtual_pad::register();
    steppers::register();
    segmented_control::register();
    date_picker::register();
    calendar_view::register();
    choosers::register();
    wheel_picker::register();
    stack_view::register(registry);
    visual_effects::register();
    surfaces::register();
    motion_effects::register();
    haptics::register();
    font_metrics::register();
    alert_actions::register();
    alert_controller::register();
    data_asset::register();
    attribution::register();
    input_views::register();
}

/// Registers what adds to the classes of later systems, which have to be there first.
pub(crate) fn register_late() {
    configurations::register_late();
    image_assets::register();
    activities::register();
    document_interaction::register();
    phone_documents::register();
    video_editor::register();
}
