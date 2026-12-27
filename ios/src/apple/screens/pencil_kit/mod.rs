//! Apple PencilKit framework (`PKDrawing`, `PKStroke`, `PKCanvasView`, `PKToolPicker`, tools).
//!
//! Used by `crate::apple::register` after UIKit views and controls are registered.
//! Uses `core_data::string`, `graphics::{drawing, geometry}`, `shared::{counted, described,
//! object, properties}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: `strokes` (points, paths, strokes, drawing serialization and raster
//! rendering), `tools` (inks, tools, canvas view, tool picker, responder state), and `register`.

mod drawing;
mod points;
mod stroke_objects;
mod strokes;
mod tool_tables;
mod tools;

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

const INK_TYPE_SYMBOLS: &[(&str, &str)] = &[
    ("PKAppleDrawingTypeIdentifier", "com.apple.drawing"),
    ("PKInkTypePen", "com.apple.ink.pen"),
    ("PKInkTypePencil", "com.apple.ink.pencil"),
    ("PKInkTypeMarker", "com.apple.ink.marker"),
    ("PKInkTypeMonoline", "com.apple.ink.monoline"),
    ("PKInkTypeFountainPen", "com.apple.ink.fountainpen"),
    ("PKInkTypeWatercolor", "com.apple.ink.watercolor"),
    ("PKInkTypeCrayon", "com.apple.ink.crayon"),
    ("PKInkTypeReed", "com.apple.ink.reed"),
];

/// Registers all PencilKit classes, selectors, and ink-type string symbols.
pub fn register(registry: &mut Registry) {
    for &(symbol, value) in INK_TYPE_SYMBOLS {
        registry.data(symbol, leak(string::make(value)));
    }
    points::register();
    strokes::register();
    drawing::register();
    tools::register();
}
