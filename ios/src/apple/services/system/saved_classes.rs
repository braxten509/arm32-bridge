//! Which class a saved object becomes: the game's own, one that stands for Apple's, or what a kit makes of it.
//!
//! Used by `super::unarchiver`, and by the kits that read Apple's scene files (`make_saved`). Uses
//! `super::saved_entries` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: makers of the kits, and classes by their saved names.

use std::collections::HashMap;
use std::sync::Mutex;

use super::guard;
use super::saved_entries::Saved;
use crate::apple_objects::runtime::{self, lock, Class, Id};

/// Makes the object that stands for a saved one, from the coder that reads it.
pub(crate) type Maker = fn(Id) -> Id;

/// What `makers` were told of: saved classes that no class of their own stands for here.
static MAKERS: Mutex<Option<HashMap<&'static str, Maker>>> = Mutex::new(None);

/// Has `maker` make every saved object of the classes `names`; it reads the entries through `Saved`.
pub(crate) fn make_saved(names: &[&'static str], maker: Maker) {
    let mut makers = guard(&MAKERS);
    let table = makers.get_or_insert_with(HashMap::new);
    table.extend(names.iter().map(|&name| (name, maker)));
}

/// The class `name` stands for; "Module.Class" is also tried as a Swift class's runtime name.
pub(super) fn named_class(name: &str) -> Class {
    let class = runtime::class_named(name);
    match name.split_once('.') {
        Some((module, own)) if class == 0 => {
            runtime::class_named(&format!("_TtC{}{module}{}{own}", module.len(), own.len()))
        }
        _ => class,
    }
}

pub(super) fn maker_of(name: &str) -> Option<Maker> {
    guard(&MAKERS).as_ref()?.get(name).copied()
}

/// The game's own class for the object that is read now, where one was given in Apple's scene editor and is a
/// kind of `found`; else `found`.
pub(super) fn own_class(coder: Id, found: Class) -> Class {
    let saved = Saved::of(coder);
    if found == 0 {
        let original = saved.text("_originalClass").unwrap_or_default();
        return runtime::class_named(&original);
    }
    let Some((module, name)) = saved.own_class_name() else {
        return found;
    };
    let class = [name.clone(), format!("{module}.{name}")]
        .iter()
        .map(|name| named_class(name))
        .find(|&class| class != 0)
        .unwrap_or_else(|| runtime::swift_class_named(&name));
    match class != 0 && lock().is_subclass(class, found) {
        true => class,
        false => found,
    }
}
