//! Core Graphics bitmap drawing, pixel formats, color spaces, and `UIImage`/`CGImage` bridge.
//!
//! Used by `crate::apple::register`, `crate::apple::graphics::{animation, bezier, layers, pictures}`,
//! and `crate::fw::{controls, nib, pickers, typing, uikit}` for off-screen 2D drawing, image
//! decoding/encoding, Core Animation layer snapshots, and Android picture file management.
//!
//! Uses `crate::apple::{core_data, graphics::geometry, services::extras, shared}`,
//! `crate::apple_objects::runtime`, `crate::apple::screens::views`, and `crate::loader::symbols`.
//!
//! Main parts, in order: job submodules (`canvas_*`, `color_space`, `compose`, `context_calls`,
//! `generated_images`, `image_*`, `picture_files`, `pixel_format`, `render`, `shapes`, `stretched_contents`, `text`,
//! `ui_image`), companion tests, public/internal re-exports, and `register()`.

pub mod box_pictures;
mod buffer_providers;
mod canvas_bitmap;
mod canvas_paint;
mod canvas_rows;
mod canvas_state;
mod clip;
mod color_data;
mod color_extras;
mod color_models;
pub mod color_space;
pub mod compose;
mod constants;
pub mod context_calls;
pub mod context_extras;
mod context_text;
pub mod generated_images;
mod graphics_font;
pub mod hdr_extras;
pub mod image_decode;
mod image_extras;
mod image_headroom;
pub mod image_objects;
pub mod image_renderer;
mod named_colors;
mod pattern_tiles;
pub mod patterns;
pub mod pdf;
pub mod picture_files;
pub mod pixel_format;
mod rect_frames;
pub mod render;
mod shading_layer;
pub mod shapes;
pub mod stretched_contents;
pub mod symbols;
pub mod text;
pub mod ui_image;

#[cfg(feature = "own_tests")]
mod bitmap_fast_tests;
#[cfg(feature = "own_tests")]
mod bitmap_perf_tests;
#[cfg(feature = "own_tests")]
mod core_graphics_tests;
#[cfg(feature = "own_tests")]
mod drawing_tests;
#[cfg(feature = "own_tests")]
use drawing_tests as tests;

use crate::loader::symbols::Registry;

pub use box_pictures::{field_box_picture, BoxLook};
pub use canvas_state::Canvas;
pub use color_data::from_profile as color_space_from_profile;
pub(crate) use color_data::pixel_conversion;
pub(crate) use color_extras::{is_gray_color, is_lab_space};
pub use color_space::{color_rgba, make_color, rgba_if_color, space_create_rgb, space_object, space_of};
pub use compose::{
    backdrop_picture, box_picture, cg_cut_picture, cg_picture, cg_size, gradient_picture, group_pictures,
    image_of_pictures, merged_picture, mixed_picture, new_screen_check, only_made, shape_picture, takes_away,
};
pub use context_calls::{
    bitmap_context_create, context_scale_ctm, context_text_style, context_text_transform, context_translate_ctm,
    draw_color_glyph_in, draw_lines_here, set_context_text_position,
};
pub use context_calls::{
    current_ui_context, draw_image_in, draw_picture, draw_text_here, multiply_alpha, restore_state, save_state,
    set_alpha_and_blend, set_fill_in, set_stroke_in,
};
#[cfg(feature = "own_tests")]
pub use context_calls::{test_begin_context, test_end_context, test_fill, test_solid_image};
pub use context_extras::context_color_component_count;
pub(crate) use context_text::draw_glyph_outline_in;
pub use generated_images::{
    color_picture, darker_image, dot_picture, drawn_at_size, glossy_image, glow_image, multiplied_picture,
    tinted_image, Gloss, DOT_PIXELS,
};
pub use hdr_extras::draw_lines_in;
pub use image_decode::{decode, file_orientation, orientation_from_exif};
pub use image_objects::{
    image_bitmap, is_from_file, make_image, make_image_shared, set_image_release, set_image_type, set_shows_nothing,
    shows_nothing,
};
pub use image_renderer::layer_picture;
pub(crate) use named_colors::name_of as space_name_of;
pub use named_colors::named_space as color_space_named;
pub use pattern_tiles::{
    color_with_pattern_image, has_pattern, init_with_pattern_image, pattern_sheet, set_ui_color, SheetBox,
};
pub use patterns::pattern_is_colored;
pub use pdf::pages::{draw_document_page, merge_pdf_documents, pages_as_pdf, read_document, render_first_page};
pub(crate) use pdf::{is_pdf_context, record_pdf_text};
pub use picture_files::{
    image_cg, noting_unready, picture_file, picture_part_file, pin_files, remove_picture_file, ui_image_clean_up,
    unpin_files,
};
#[cfg(feature = "own_tests")]
pub use picture_files::{marked_here, pin_count, test_hold_writing, writing_here, PICTURE_WRITTEN};
pub use pixel_format::{
    layout, Bitmap, Layout, Palette, Space, ALPHA_FIRST, ALPHA_LAST, ALPHA_MASK, ALPHA_NONE, ALPHA_ONLY,
    NONE_SKIP_FIRST, NONE_SKIP_LAST, ORDER_32_BIG, ORDER_32_LITTLE, ORDER_MASK, PREMULTIPLIED_FIRST,
    PREMULTIPLIED_LAST,
};
pub use render::render_layer;
pub use shapes::{
    clip_path_in, fill_path_in, new_path, path_append, path_apply, path_arc, path_bounds, path_close, path_contains,
    path_copy, path_current, path_curve, path_is_empty, path_line, path_lines, path_move, path_oval, path_points,
    path_quad, path_rect, path_reversed, path_round_box, path_rounded_rect, path_words, provider_bytes, stroke_path_in,
    write_consumer, Outline, StrokeStyle,
};
pub use stretched_contents::Stretch;
pub use symbols::{
    growing_wheel_picture, symbol_picture, symbol_picture_in, symbol_picture_sized, wheel_picture, SymbolLook,
    SIDE_PER_POINT,
};
pub(crate) use text::helping_face;
pub use text::{
    all_available_fonts, apple_face, face_changed, face_with_traits, families, family_of, font_family_of,
    font_measures, has_emoji_font, has_even_digits, is_custom_font_registered, is_stand_in, letter_of, line_share,
    load_face_from_bytes, load_face_from_path, loaded_face_named, name_for_face, name_record, names_in,
    own_face_with_traits, own_names, plain_name, register_custom_font, render_plain_text_page, stand_in_measures,
    stand_in_shape, stand_in_widths, symbolic_traits, system_loaded_face, tells_slant, unregister_custom_font,
    weight_of, with_even_digits, with_line_share, with_told_slant, Design, LetterShape, LetterWidths, LoadedFace,
    Measures, SystemFace, Weight, Width, BOLD, BOLD_TRAIT, CLASS_TRAITS, COMPOSITE_TRAIT, CONDENSED_TRAIT,
    EXPANDED_TRAIT, ITALIC_TRAIT, LOOSE_LINES_TRAIT, MONOSPACE_TRAIT, REGULAR, TIGHT_LINES_TRAIT,
};
pub use text::{
    lay_out, letter_at, letters_between, look_bitmap, rich_box, Attached, Heights, Kind, Laid, Letter, Line, Measured,
    Paragraph, Piece, Rich, Room, Style,
};
pub use text::{text_box, text_pictures, TextLook};
pub use ui_image::{cf_release_provider, cf_retain_provider, encode_png, orient, straight_pixels, uikit_image_from_cg};

pub(crate) use picture_files::draw_log;
pub use ui_image::{ui_image_jpeg_representation, ui_image_png_representation};

pub(super) use canvas_state::Area;
#[cfg(feature = "own_tests")]
pub(super) use canvas_state::LAST_LAYER;
pub(super) use ui_image::{draw_shown, shown_image, ShownImage};

// Internal drawing items shared across sibling submodules (`compose`, `render`, `shapes`, `text`).
use canvas_state::{standard, Blend, GraphicsState, Shadow};
use color_space::{space_components, to_rgba, Gradient};
pub use context_calls::current_context;
use context_calls::{
    canvas, context_concat_ctm, context_get_ctm, context_restore_gstate, context_save_gstate, draw_text_look,
};
use image_decode::MOST_PIXEL_BYTES;
use image_objects::{classes, complain, drawable, image, make_mask, state, wrap, MaskFormat};
use pattern_tiles::set_color;
use picture_files::write_png_file;
use pixel_format::{over, premultiply, scaled, to_byte};

#[cfg(feature = "own_tests")]
use color_space::space_get_number_of_components;
#[cfg(feature = "own_tests")]
use context_calls::{
    bitmap_context_create_image, bitmap_context_get_bytes_per_row, bitmap_context_get_data, bitmap_context_get_height,
    context_draw_image, context_fill_rect, context_set_alpha, context_set_rgb_fill_color,
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context, graphics_pop_context, graphics_push_context, locked,
};
#[cfg(feature = "own_tests")]
use image_decode::unfilter_rows;
#[cfg(feature = "own_tests")]
use image_objects::{
    image_get_bits_per_component, image_get_bits_per_pixel, image_get_color_space, image_get_data_provider,
};
#[cfg(feature = "own_tests")]
use pixel_format::context_supported;

/// Registers Core Graphics classes, C drawing/image functions, `UIImage` methods, shapes, and text.
pub fn register(registry: &mut Registry) {
    let ui_image = image_objects::register_classes();
    constants::register(registry);
    ui_image::register(ui_image, registry);
    image_objects::register_functions(registry);
    image_extras::register(registry);
    buffer_providers::register(registry);
    image_headroom::register(registry);
    hdr_extras::register(registry);
    color_data::register(registry);
    color_space::register(registry);
    color_extras::register(registry);
    named_colors::register(registry);
    context_calls::register(registry);
    context_extras::register(registry);
    rect_frames::register(registry);
    context_text::register(registry);
    graphics_font::register(registry);
    shading_layer::register(registry);
    patterns::register(registry);
    pdf::register(registry);
    shapes::register(registry);
    text::register();
    image_renderer::register();
    crate::apple::graphics::core_image::register(registry);
}
