//! PDFKit framework stand-in built on Core Graphics PDF reading, drawing, text, and outlines.
//!
//! Used by `super::register`. Registers `PDFDocument`, `PDFPage`, `PDFSelection`, `PDFOutline`,
//! `PDFAnnotation`, `PDFBorder`, `PDFAppearanceCharacteristics`, `PDFDestination`, `PDFAction`
//! and its subclasses, `PDFView`, `PDFThumbnailView`, and PDFKit constants.
//!
//! Uses `super::{context, document, objects, parser}`, `crate::apple::core_data::{collections,
//! data, string}`, `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, `kPDFDestinationUnspecifiedValue` constant,
//! and `register`. The notices' names come from `sdk_constants.tsv`.

mod annotations;
mod border_appearance;
mod document;
mod outline_actions;
mod page;
mod search;
mod selection;
mod view_controls;
mod views;

use crate::loader::symbols::{leak, Registry};

pub(super) const UNSPECIFIED_DESTINATION_VALUE: f64 = f64::MAX;

/// Registers all PDFKit classes, methods, and exported constants.
pub(super) fn register(registry: &mut Registry) {
    registry.data("kPDFDestinationUnspecifiedValue", leak(UNSPECIFIED_DESTINATION_VALUE));
    document::register();
    outline_actions::register();
    page::register();
    selection::register();
    annotations::register();
    border_appearance::register();
    views::register();
}
