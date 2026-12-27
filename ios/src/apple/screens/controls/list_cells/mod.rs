//! `UICollectionViewListCell`: a row of a list, with its contents and what stands at its sides.
//!
//! Used by `super::register` and `super::collections`. Uses `super::{collections, configurations, diffable}`,
//! `graphics`, `shared` and `apple_objects::runtime`.
//!
//! `accessories` are the values a program describes the things at the sides with, `views` makes what shows them, and
//! `cell` lays all of it out.
//!
//! Main parts, in order: `register`.

mod accessories;
mod cell;
mod views;

pub(super) use cell::{contents_laid, stands, text_start};

use crate::loader::symbols::Registry;

pub(super) fn register(registry: &mut Registry) {
    accessories::register(registry);
    views::register();
    cell::register();
}
