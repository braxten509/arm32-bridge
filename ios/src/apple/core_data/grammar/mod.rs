//! Foundation's grammar of words, blocks of text and Markdown, for Objective-C code.
//!
//! Used by `core_data::register`. Uses its own files; the reading itself is done by our Swift library
//! `libswiftFoundation`, which turns the objects of this folder into its own values and back.
//!
//! Main parts, in order: `value_objects` (objects that are nothing but their values), `words`,
//! `text_blocks` and `markdown`, and `register`.

mod markdown;
mod text_blocks;
mod value_objects;
mod words;

/// Registers all the classes; `NSAttributedString` has to be there already.
pub fn register() {
    words::register();
    text_blocks::register();
    markdown::register();
}
