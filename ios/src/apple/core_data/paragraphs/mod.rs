//! How paragraphs are set: their style, their tabs and their lists.
//!
//! Used by `super::{attributed, attributed_documents, rich_text}`.
//! Uses its own files, one for each class.
//!
//! Main parts, in order: the files, and `register`.

pub mod list;
pub mod style;
pub mod tab;

/// Makes `NSTextTab`, `NSTextList`, `NSParagraphStyle` and its mutable twin.
pub fn register() {
    tab::register();
    list::register();
    style::register();
}
