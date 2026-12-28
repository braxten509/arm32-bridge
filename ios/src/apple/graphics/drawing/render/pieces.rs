//! The pieces a control without parts of its own is drawn from.
//!
//! Used by `screens::{controls, pickers}`, which make them, and by the drawing of views. Uses
//! `drawing`'s text look and `geometry`.
//!
//! Main parts, in order: `Piece`.

use crate::apple::graphics::drawing::TextLook;
use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime::Id;

/// Something a control without parts of its own shows, in its own points.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Color([f64; 4], Rect),
    /// A round dot filling the rectangle.
    Dot([f64; 4], Rect),
    Text(TextLook, Rect),
    /// A `UIImage` over the rectangle, stretched as its caps say.
    Picture(Id, Rect),
}
