//! The graphics part of the iPhone layer: drawing, pictures, layers, animations, 2D and 3D games, fonts and film pictures.
//!
//! Built on the base part (`ios/src/base.rs`), whose modules are named here again, and calls upwards only
//! through `doors::graphics`. Built by `ios/parts/graphics/`.
//!
//! Main parts, in order: the base part's modules, `doors`, and this part's of Apple's libraries.

// Stand-ins are registered by address, so functions are turned into numbers on purpose.
#![allow(unknown_lints, function_casts_as_integer)]

#[cfg(feature = "own_tests")]
#[macro_use]
extern crate gamebridge_own_test;

pub use gamebridge_base::{apple_objects, apple_system, loader, log, own_tests};

pub mod doors {
    pub use gamebridge_base::doors::*;

    pub mod graphics;
}

pub mod apple {
    pub use gamebridge_base::apple::shared;

    pub mod core_data;
    pub mod graphics;

    /// Film pictures and sound samples, which 2D and 3D games draw too.
    pub mod media {
        pub use gamebridge_base::apple::media::*;

        pub mod core_media;
        pub mod core_video;
        pub mod video_toolbox;
    }

    /// What drawing needs to know of views and controls.
    pub mod screens {
        pub mod views {
            pub mod color;
            pub mod color_parts;
            pub mod image;
            pub mod state;

            pub use color::{color, gray, is_gray, mark_gray};
            pub use image::{copy_image_marks, image_changed, image_info, image_points, make_image, ImageInfo};
            pub use state::{convert_rect, send_rect, view_frame, view_state, view_state_mut, window_of, ViewState};

            pub use crate::apple::shared::properties::{
                content_stamp, property_get, property_set, property_set_held, property_set_object,
            };
        }

        pub mod controls {
            pub mod dynamic_type;
            pub mod font_descriptor;
            pub mod font_descriptor_matching;
            pub mod font_descriptor_traits;
            pub mod font_metrics;
            pub mod fonts;
            pub mod shadow;
            pub mod text_styles;

            pub mod modern {
                pub mod symbol_looks;
                pub mod symbols;
            }

            pub use crate::apple::graphics::geometry::Insets;
            pub use font_descriptor_traits::{attributes_with_traits, traits_of_attributes};
            pub use fonts::{font, font_name_and_size, system_face_name, system_font, system_font_names, text_size};
            pub use modern::symbols::{
                is_symbol as is_symbol_image, resolved_with_override as resolve_symbol_image_override,
                resolved_with_preferred as resolve_symbol_image,
                resolved_with_preferred_for_traits as resolve_symbol_image_for_traits, symbol_configuration_for_font,
                symbol_configuration_with_scale, symbol_uses_text_style,
            };
            pub use shadow::{make_shadow, shadow_parts};
        }

        pub mod touch {
            pub use super::views::state::view_step;
        }
    }

    pub mod services {
        pub use gamebridge_base::apple::services::*;

        pub mod system {
            pub use gamebridge_base::apple::services::system::*;

            pub mod saved_colors;
        }
    }
}
