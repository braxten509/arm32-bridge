//! What controls without subviews of their own show, for painting them into a picture.
//!
//! Used by `super::gather`. Uses `core_data::progress`, `drawing`, `screens::{pickers, typing, views}`,
//! and `apple_objects::runtime`.
//!
//! On the screen the same parts are laid out by `graphics::pictures::snapshot`.
//!
//! Main parts, in order: `pieces_of` and the parts of progress bars.

use super::super::color_rgba;
use super::gather::is_kind;
use crate::apple::core_data::progress;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::pickers::{self, Piece};
use crate::apple::screens::{typing, views};
use crate::apple_objects::runtime::Id;

const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

/// Page dots, picker rows, typed text and progress bars, in a view's own points.
pub(super) fn pieces_of(view: Id, bounds: Rect) -> Vec<Piece> {
    if view == 0 {
        return Vec::new();
    }
    if is_kind(view, "UITextField") {
        let mut pieces = Vec::new();
        // A field with a bezel or rounded border is white inside.
        let bordered = matches!(views::property_get(view, "borderStyle"), Some(2 | 3));
        let background = views::property_get(view, "background").unwrap_or(0) as Id;
        if bordered && color_rgba(background).is_none() {
            pieces.push(Piece::Color(WHITE, bounds));
        }
        pieces.extend(typing::text_field_look(view).map(|(look, rect)| Piece::Text(look, rect)));
        return pieces;
    }
    if is_kind(view, "UIProgressView") {
        return progress_pieces(view, bounds);
    }
    pickers::pieces(view).unwrap_or_default()
}

/// The track over the bounds, and the part done from the left. A bar's own pictures are left out.
fn progress_pieces(bar: Id, bounds: Rect) -> Vec<Piece> {
    let ((track_image, track), (done_image, done)) = progress::parts(bar);
    let mut filled = bounds;
    filled.size.width *= progress::shown_progress(bar);
    [
        (track_image, track, progress::TRACK, bounds),
        (done_image, done, progress::DONE, filled),
    ]
    .into_iter()
    .filter(|(image, _, _, rect)| *image == 0 && rect.size.width > 0.0)
    .map(|(_, color, usual, rect)| Piece::Color(color_rgba(color).unwrap_or(usual), rect))
    .collect()
}
