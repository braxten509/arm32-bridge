//! Apple's calls on open files, streams, folder trees and terminals.
//!
//! Used by `super::register`. Uses the jobs' own files below; the basic calls (`open`, `stat`,
//! `opendir`, ...) are in `super::io`.
//!
//! Main parts, in order: `copying` (`copyfile`), `descriptors`, `file_tree` (`nftw`), `folders`
//! (`unlinkat`, `scandir`), `limits` (`pathconf`, `statvfs`), `streams` (`FILE *`), `terminals`,
//! `tree_reader` (`fts_open`), and `register`.

mod copying;
mod descriptors;
mod file_tree;
mod folders;
mod limits;
mod streams;
mod terminals;
mod tree_reader;

use crate::loader::symbols::Registry;

pub(crate) use descriptors::{ios_dup2, ios_pread};
#[cfg(feature = "games_32_bit")]
pub(crate) use folders::{make_pipe, make_pipe_inside};

pub(super) fn register(registry: &mut Registry) {
    copying::register(registry);
    descriptors::register(registry);
    file_tree::register(registry);
    folders::register(registry);
    limits::register(registry);
    streams::register(registry);
    terminals::register(registry);
    tree_reader::register(registry);
}
