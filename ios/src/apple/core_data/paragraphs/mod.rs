//! How paragraphs are set: their style, their tabs and their lists.
//!
//! Used by `super::{attributed, attributed_documents, rich_text}`.
//! Uses its own files, one for each class.
//!
//! Main parts, in order: the files, and `register`.

pub(super) mod list;
pub(super) mod style;
pub(super) mod tab;

/// Makes `NSTextTab`, `NSTextList`, `NSParagraphStyle` and its mutable twin.
pub(super) fn register() {
    tab::register();
    list::register();
    style::register();
}
