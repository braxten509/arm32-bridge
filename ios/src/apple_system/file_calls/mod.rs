//! Apple's calls on open files, streams, folder trees and terminals, and transfers in the background.
//!
//! Used by `super::register`. Uses the jobs' own files below; the basic calls (`open`, `stat`,
//! `opendir`, ...) are in `super::io`.
//!
//! Main parts, in order: `background_transfers` (`aio_read`), `copying` (`copyfile`), `descriptors`,
//! `file_tree` (`nftw`), `folders` (`unlinkat`, `scandir`), `limits` (`pathconf`, `statvfs`),
//! `streams` (`FILE *`), `terminals`, `tree_reader` (`fts_open`), and `register`.

mod background_transfers;
mod copying;
mod descriptors;
mod file_tree;
pub mod folders;
mod limits;
mod shared_memory;
mod streams;
mod terminals;
mod tree_reader;

use crate::loader::symbols::Registry;

pub(crate) use background_transfers::finish_before_close;
pub(crate) use descriptors::{ios_dup2, ios_pread};
pub use folders::{make_pipe, make_pipe_inside};

pub(super) fn register(registry: &mut Registry) {
    background_transfers::register(registry);
    copying::register(registry);
    descriptors::register(registry);
    file_tree::register(registry);
    folders::register(registry);
    limits::register(registry);
    shared_memory::register(registry);
    streams::register(registry);
    terminals::register(registry);
    tree_reader::register(registry);
}
