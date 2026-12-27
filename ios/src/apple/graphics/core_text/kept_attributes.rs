//! The attributes a font carries beside its own, held for as long as the font lives.
//!
//! Used by `super::{font, font_tables}`. Uses `crate::apple::shared::counted`.
//!
//! The values come from a program's descriptor, which may end long before the fonts made from it.
//!
//! Main parts, in order: `KeptAttributes`, taking a value in, and copies and the end.

use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Names and values, each value held once.
#[derive(Default)]
pub(super) struct KeptAttributes(Vec<(String, Id)>);

impl KeptAttributes {
    /// Takes `value` in under `key`, giving up what stood there.
    pub(super) fn set(&mut self, key: String, value: Id) {
        counted::retain(value);
        match self.0.iter_mut().find(|(own, _)| *own == key) {
            Some(entry) => {
                let previous = std::mem::replace(&mut entry.1, value);
                counted::release(previous);
            }
            None => self.0.push((key, value)),
        }
    }

    pub(super) fn iter(&self) -> std::slice::Iter<'_, (String, Id)> {
        self.0.iter()
    }
}

impl Clone for KeptAttributes {
    fn clone(&self) -> KeptAttributes {
        for &(_, value) in &self.0 {
            counted::retain(value);
        }
        KeptAttributes(self.0.clone())
    }
}

impl Drop for KeptAttributes {
    fn drop(&mut self) {
        for &(_, value) in &self.0 {
            counted::release(value);
        }
    }
}
