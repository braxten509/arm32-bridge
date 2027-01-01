//! A layer's turn to redraw, and `contents` that is an `IOSurface`.
//!
//! Used by `super::appearance` (`setContents:`, `contents`) and by the views' drawing pass. Core
//! Animation sends `-display` to every marked layer as it commits, and a delegate that answers
//! `displayLayer:` draws there (Compose draws all it shows so). `-setNeedsDisplay` only marks, so
//! the drawing pass has to come round to the layers.
//!
//! Uses `super::hierarchy`, `crate::apple::graphics::{drawing, io_surface}` and the shared
//! properties.
//!
//! Main parts, in order: `marked`, `delegate_displays`, `mark`, `display_marked`, then `set_contents`
//! and the surface's picture.

use std::sync::Arc;

use super::hierarchy::{self, Child};
use crate::apple::graphics::drawing::{self, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::io_surface;
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const MAX_DEPTH: usize = 64;
const BYTES_PER_PIXEL: usize = 4;

/// Whether `layer` waits to redraw.
pub fn marked(layer: Id) -> bool {
    property_get(layer, "layerNeedsDisplay").unwrap_or(0) != 0
}

/// Whether `layer`'s delegate draws it itself, by answering `displayLayer:`.
pub fn delegate_displays(layer: Id) -> bool {
    let delegate = property_get(layer, "delegate").unwrap_or(0) as Id;
    delegate != 0 && runtime::responds(delegate, "displayLayer:")
}

/// Marks `layer` from within the drawing pass, which reaches it before it ends.
pub fn mark(layer: Id) {
    property_set(layer, "layerNeedsDisplay", 1);
}

/// Sends `-display` to `layer` and the plain layers under it that are marked.
///
/// Views under it get their turn as views.
pub fn display_marked(layer: Id) {
    display_down(layer, 0);
}

fn display_down(layer: Id, depth: usize) {
    if marked(layer) {
        runtime::send(layer, "displayIfNeeded", &[]);
    }
    if depth >= MAX_DEPTH {
        return;
    }
    for child in hierarchy::children(layer) {
        if let Child::Layer(child) = child {
            display_down(child, depth + 1);
        }
    }
}

/// `-setContents:`. An `IOSurface` is also turned into the picture of what it holds now.
pub(super) extern "C" fn set_contents(this: Id, _: Sel, value: Id) {
    property_set_object(this, "contents", value);
    let picture = surface_picture(value);
    if picture != 0 || property_get(this, "surfacePicture").is_some() {
        property_set_new(this, "surfacePicture", picture);
    }
}

/// A `+1` image of the pixels of `surface`, or 0 if it is no `IOSurface` of four bytes a pixel.
fn surface_picture(surface: Id) -> Id {
    let Some((_, _, format, ..)) = io_surface::inspect(surface) else {
        return 0;
    };
    let blue_first = format == io_surface::FORMAT_BGRA;
    if !blue_first && format != io_surface::FORMAT_RGBA {
        return 0;
    }
    // Reading the plane first brings back what the graphics chip drew into it.
    let Some((bytes, width, height, bytes_per_row)) = io_surface::read_plane(surface, 0) else {
        return 0;
    };
    let row = width * BYTES_PER_PIXEL;
    if row == 0 || bytes_per_row < row {
        return 0;
    }
    let mut data = Vec::with_capacity(row * height);
    for line in bytes.chunks_exact(bytes_per_row).take(height) {
        data.extend_from_slice(&line[..row]);
    }
    // Whether any of it shows is learnt in the pass that swaps the colours. Without that pass it is taken to
    // show something, as finding out would be a pass of its own.
    let mut any_shows = u8::from(!blue_first);
    if blue_first {
        data.chunks_exact_mut(BYTES_PER_PIXEL).for_each(|pixel| {
            pixel.swap(0, 2);
            any_shows |= pixel[3];
        });
    }
    let picture = drawing::make_image_shared(Arc::new(Bitmap {
        width,
        height,
        bits_per_pixel: BYTES_PER_PIXEL * 8,
        bytes_per_row: row,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    }));
    drawing::set_shows_nothing(picture, any_shows == 0);
    picture
}
