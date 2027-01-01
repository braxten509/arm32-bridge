//! UIKit and Core Animation picture-list builder, encoder, live-scene host, and commit loop.
//!
//! Used by `core_data::run_loop` (`active`, `tick`, `gap`), `loader::android` (`PictureScreen`,
//! `set_picture_screen`, `phone_put_up`, `save_list_in`, `live`), `graphics::{animation, drawing,
//! eagl}`, `apple_system::threads`, and UIKit view modules.
//!
//! Uses `crate::apple::core_data::{changes, progress, run_loop, string}`,
//! `crate::apple::graphics::{animation, drawing, eagl, geometry, layers}`, `crate::apple::media`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::fw::{controls,
//! pickers, tables, touch, typing, uikit}`.
//!
//! Main parts, in order: submodule declarations (production and companion test suites), followed
//! by public and crate-internal re-exports preserving the `pictures::*` API surface.

mod cache;
pub mod encode;
mod gpu_layers;
mod layers;
pub mod live;
mod resolve;
pub mod schedule;
mod snapshot;
pub mod tick;
mod transitions;
mod types;
mod verify;
pub mod view_shots;
mod walk;

#[cfg(feature = "own_tests")]
mod cache_tests;
#[cfg(feature = "own_tests")]
mod controls_tests;
#[cfg(feature = "own_tests")]
mod effects_tests;
#[cfg(feature = "own_tests")]
mod layers_tests;
#[cfg(feature = "own_tests")]
mod live_tests;
#[cfg(feature = "own_tests")]
mod schedule_tests;
#[cfg(feature = "own_tests")]
mod test_support;
#[cfg(feature = "own_tests")]
mod transitions_tests;
#[cfg(feature = "own_tests")]
mod walk_tests;

pub(crate) use encode::seam_layer_began;
pub use encode::{active, encode, encode_frames, save_list_in, set_picture_screen, PictureScreen};
pub use schedule::{
    draw_soon, gap, gl_committed, on_next_draw, phone_put_up, screen_replaced, set_initial_view, sleep_starting,
};
pub use tick::tick;
#[cfg(feature = "own_tests")]
pub(crate) use types::mark_picture;
pub(crate) use types::TRANSITION_MARK;
pub use types::{
    phone_anim, Corner, Group, LiveAnim, Node, Picture, Pose, Proj, Sampling, Shadow, Shown, CUT_MARK, END_MARK,
    GROUP_MARK, MASK_MARK, UNCUT_MARK,
};
pub use verify::set_verify_pictures;
pub use view_shots::view_image;
pub use walk::flatten;
pub(crate) use walk::{meet, screen_box};
