//! Apple's calls on open files, streams, folder trees and terminals.
//!
//! Used by `super::register`. Uses the jobs' own files below; the basic calls (`open`, `stat`,
//! `opendir`, ...) are in `super::io`.
//!
//! Main parts, in order: `descriptors`, `file_tree` (`nftw`), `streams` (`FILE *`), `terminals`,
//! and `register`.

mod descriptors;
mod file_tree;
mod streams;
mod terminals;

use crate::loader::symbols::Registry;

pub(crate) use descriptors::{ios_dup2, ios_pread};

pub(super) fn register(registry: &mut Registry) {
    descriptors::register(registry);
    file_tree::register(registry);
    streams::register(registry);
    terminals::register(registry);
}
