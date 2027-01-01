//! Making objects of a game's own array, dictionary and set classes with `+array`, `+dictionary`...
//!
//! Apple's versions of these methods allocate the object and send it an initializer, so a game's
//! class sets itself up (a lock, its own storage) however it is made. Ours fill Apple's plain
//! classes directly, which is quicker, and ask here first whether the class is a game's.
//!
//! Used by `super::{array, dictionary, dictionary_operations}` and
//! `crate::apple::services::extras`. Uses `crate::loader::images` (whose code a method is),
//! `crate::apple::shared::counted` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `make_with_initializer`, and `is_game_class` with its short memory.
//!
//! 32-bit games are left out: their classes live in the translator, which can't take our lists.

use std::cell::RefCell;

use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::threads::lasting::Lasting;
use crate::loader::images;

/// An initializer's name and what it is sent.
pub(crate) type Initializer<'a> = (&'a str, &'a [usize]);

/// Classes each thread has already looked up, and whether each is a game's. There are few.
static KNOWN: Lasting<RefCell<Vec<(Class, bool)>>> = Lasting::new();

/// Makes an object of a game's class with the first of `initializers` that the game wrote.
/// `None` if the class is Apple's or keeps Apple's initializers: the caller fills it directly.
pub(crate) fn make_with_initializer(class: Class, initializers: &[Initializer]) -> Option<Id> {
    if !is_game_class(class) {
        return None;
    }
    let &(name, arguments) = initializers.iter().find(|(name, _)| {
        let selector = runtime::sel(name);
        let implementation = runtime::lock().lookup(class, selector);
        implementation.is_some_and(images::is_game_code)
    })?;
    let object = runtime::send(class, "alloc", &[]);
    Some(counted::autorelease(runtime::send(object, name, arguments)))
}

fn is_game_class(class: Class) -> bool {
    let known = KNOWN.with(|known| {
        known
            .borrow()
            .iter()
            .find(|(seen, _)| *seen == class)
            .map(|&(_, answer)| answer)
    });
    known.unwrap_or_else(|| {
        let answer = images::is_game_code(class);
        KNOWN.with(|known| known.borrow_mut().push((class, answer)));
        answer
    })
}
