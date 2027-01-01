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

pub mod accessors;
mod batches;
mod cells;
mod cloud_container;
mod containers;
mod context_methods;
mod contexts;
mod coordinators;
mod custom_store_saving;
mod custom_store_work;
mod custom_stores;
mod database;
mod database_writing;
mod descriptions;
mod errors;
mod extras;
mod fetching;
mod generations;
mod history;
mod history_storage;
mod in_order;
mod incremental_stores;
mod mapping;
mod mapping_inference;
mod merging;
mod migration;
mod migration_policy;
mod mixed_fetching;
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
mod staged_migration;
mod state;
mod store_files;
#[cfg(feature = "own_tests")]
mod store_files_tests;
mod store_journal;
mod store_migration;
mod store_registry;
mod stores;
mod tables;
mod telling;
mod unique;
mod validation;
mod whole_file;

pub use accessors::encoding;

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
    custom_stores::register();
    incremental_stores::register();
    mapping::register();
    migration_policy::register();
    migration::register();
    staged_migration::register();
    history::register();
    generations::register();
    containers::register();
    cloud_container::register();
    extras::register();
}
