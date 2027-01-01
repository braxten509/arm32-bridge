//! Copies the game asks the runtime for: a class under a second name, and a bare object to copy into.
//!
//! Used by `apple_objects::reflect` (`objc_duplicateClass` and `object_copy`). Uses `super` (the runtime's
//! tables) and `apple_system::heap`.
//!
//! Main parts, in order: `Runtime::duplicate_class` and `allocate_bare`.

use crate::apple::shared::{game_objects, object_tally};
use crate::apple_system::heap;
use crate::loader::symbols::{leak, leak_cstr};

use super::{
    Class, ClassObject, ClassRec, ClassRo, Id, Init, Runtime, CLASS_DATA_MASK, MIN_ALLOC_INSTANCE_SIZE,
    WORD_ALIGN_MASK, WORD_ALIGN_ROUND,
};

impl Runtime {
    /// Writes a second class into `copy` (at least a `ClassObject`), with its original's parent and
    /// metaclass, its own method table, and `name`. False when `original` is not a class.
    pub fn duplicate_class(&mut self, original: Class, copy: Class, name: &str) -> bool {
        let Some(record) = self.classes.get(&original).filter(|record| !record.meta) else {
            return false;
        };
        let duplicate = ClassRec {
            name: name.to_string(),
            superclass: record.superclass,
            meta: false,
            partner: record.partner,
            methods: record.methods.clone(),
            instance_size: record.instance_size,
            protocols: record.protocols.clone(),
            from_game: record.from_game,
            placeholder: false,
            // +initialize still running on the original has not run for the copy.
            init: match record.init {
                Init::Done => Init::Done,
                Init::No | Init::Running(_) => Init::No,
            },
            constructs: None,
        };
        // SAFETY: both are class objects, and `original`'s description is a `class_ro_t`.
        unsafe {
            let mut object = std::ptr::read(original as *const ClassObject);
            let mut description = std::ptr::read((object.data & CLASS_DATA_MASK) as *const ClassRo);
            description.name = leak_cstr(name);
            object.data = leak(description) | (object.data & !CLASS_DATA_MASK);
            std::ptr::write(copy as *mut ClassObject, object);
        }
        self.classes.insert(copy, duplicate);
        if self.by_name.contains_key(name) {
            crate::log!("objc_duplicateClass: a class {name} exists already; it keeps the name");
        } else {
            self.by_name.insert(name.to_string(), copy);
        }
        let types: Vec<_> = self
            .category_types
            .iter()
            .filter(|((class, _), _)| *class == original)
            .map(|(&(_, selector), &types)| (selector, types))
            .collect();
        for (selector, types) in types {
            self.category_types.insert((copy, selector), types);
        }
        let counting: Vec<_> = self
            .counting_overrides
            .iter()
            .filter(|(class, _)| *class == original)
            .map(|&(_, selector)| selector)
            .collect();
        for selector in counting {
            self.counting_overrides.insert((copy, selector));
        }
        self.note_counting(copy);
        true
    }
}

/// A zeroed instance with `extra` bytes after its fields, with no C++ constructors run: what a copy of
/// an object is made into. 0 if there is no memory.
pub fn allocate_bare(class: Class, extra: usize) -> Id {
    let size = super::lock().classes.get(&class).map(|record| record.instance_size);
    let size = ((size.unwrap_or(MIN_ALLOC_INSTANCE_SIZE) + WORD_ALIGN_ROUND) & WORD_ALIGN_MASK)
        .saturating_add(extra)
        .max(MIN_ALLOC_INSTANCE_SIZE);
    let object = heap::calloc(1, size) as usize;
    if object != 0 {
        unsafe { *(object as *mut usize) = class };
        game_objects::begin_object(object, class);
        object_tally::note(class);
    }
    object
}
