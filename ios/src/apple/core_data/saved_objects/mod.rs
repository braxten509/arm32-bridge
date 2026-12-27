//! Core Data: a game's objects, saved in a database file and found again.
//!
//! Used by `crate::apple::register`. Uses `core_data` for collections, texts, files, predicates and property lists,
//! `shared`, `apple_objects::{reflect, runtime}`, `apple_system::mach` for blocks, and the bundled SQLite.
//!
//! A game describes its objects in a model file. A coordinator opens stores (files) for that model, contexts hand
//! out the objects in them, and saving a context writes what changed. The files are laid out as an iPhone's, so
//! one that came with a game, or was taken from an iPhone, can be opened.
//!
//! Main parts, in order: describing (`descriptions`, `models`, `model_files`, `shapes`), objects (`state`, `in_order`, `names`,
//! `objects`, `accessors`, `relations`, `validation`), contexts (`contexts`, `context_methods`, `queues`, `saving`, `settling`, `unique`, `merging`), searching
//! (`fetching`, `screening`, `batches`, `results`), and stores (`coordinators`, `containers`, `stores`, `database`, `database_writing`,
//! `tables`, `sqlite_file`, `whole_file`).

mod accessors;
mod batches;
mod cells;
mod containers;
mod context_methods;
mod contexts;
mod coordinators;
mod database;
mod database_writing;
mod descriptions;
mod errors;
mod fetching;
mod in_order;
mod merging;
mod model_files;
mod models;
mod names;
mod objects;
mod queues;
mod relations;
mod results;
mod saving;
mod screening;
mod settling;
mod shapes;
mod sharing;
mod snapshots;
mod sqlite_file;
mod state;
mod store_registry;
mod stores;
mod tables;
mod telling;
mod unique;
mod validation;
mod whole_file;

pub(crate) use accessors::encoding;

use crate::loader::symbols::Registry;

/// Registers all of Core Data's classes.
pub fn register(registry: &mut Registry) {
    descriptions::register();
    models::register();
    names::register();
    objects::register();
    validation::register();
    merging::register(registry);
    context_methods::register();
    fetching::register();
    batches::register();
    results::register();
    coordinators::register();
    containers::register();
}
