//! Runtime inspection, dynamic registration, and access for Objective-C instance variables.
//!
//! Used by `reflect::register`, `reflect::classes` (copying and disposing classes),
//! `reflect::instances` (`object_copy`), `reflect::reflect_tests`, and framework helpers
//! (`fw/object.rs` and `fw/nib.rs` via `get_instance_variable`).
//!
//! Uses `super::super::{arc_store_strong, runtime}`, `super::accessors::ivar_get_offset`,
//! `super::classes`, `super::metadata::malloc_list`, `crate::apple::shared::counted`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: layout constants, `ADDED_IVARS` table, `AppleIvar` and `Ownership`,
//! `register`, public/internal lookup and cleanup helpers, the C ivar entry points, class variables
//! and ARC layouts, and private compiled-list and layout readers.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::shared::counted;
use crate::loader::symbols::{leak, leak_cstr, Registry};

use super::super::arc_store_strong;
use super::super::runtime::{cstr, lock, Class, Id};
use super::accessors::ivar_get_offset;
use super::metadata::malloc_list;
use super::{class_read_only, read};

const CLASS_RO_INSTANCE_START_OFFSET: usize = 4;
const CLASS_RO_INSTANCE_SIZE_OFFSET: usize = 8;
const CLASS_RO_STRONG_LAYOUT_OFFSET: usize = 16;
const CLASS_RO_WEAK_LAYOUT_OFFSET: usize = 56;
/// Class flags saying the compiler wrote the two layouts: built with ARC, or `__weak` without it.
const CLASS_FLAG_HAS_LAYOUTS: u32 = (1 << 7) | (1 << 9);
/// A layout byte is a count of words to skip (high half) then words it marks (low half).
const LAYOUT_SKIP_SHIFT: u8 = 4;
const LAYOUT_COUNT_MASK: u8 = 0x0F;
const POINTER_BYTES: usize = 8;
const CLASS_RO_IVARS_OFFSET: usize = 48;
const LIST_COUNT_OFFSET: usize = 4;
const LIST_HEADER_BYTES: usize = 8;
const IVAR_NAME_OFFSET: usize = 8;
const MAX_IVAR_ALIGNMENT_SHIFT: u8 = 16;
const WORD_ALIGN_ROUND: usize = 7;
const WORD_ALIGN_MASK: usize = !7;

/// Instance variables added with `class_addIvar`: `(name, ivar_t address)`.
static ADDED_IVARS: Mutex<Option<HashMap<Class, Vec<(String, usize)>>>> = Mutex::new(None);

/// Apple 64-bit `ivar_t` layout used for runtime-added instance variables.
#[repr(C)]
struct AppleIvar {
    offset: *mut i32,
    name: usize,
    type_encoding: usize,
    alignment_raw: u32,
    size: u32,
}

/// How `object_setIvar` holds the object it stores.
enum Ownership {
    Strong,
    Weak,
    Unretained,
    /// Nobody said: the class does without ARC, or the variable was added while running.
    Unknown,
}

/// Registers instance-variable reflection and accessor functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("class_getInstanceVariable", get_instance_variable as usize);
    registry.function("class_addIvar", add_ivar as usize);
    registry.function("class_copyIvarList", copy_ivar_list as usize);
    registry.function("object_getIvar", object_get_ivar as usize);
    registry.function("object_setIvar", object_set_ivar as usize);
    registry.function("object_setIvarWithStrongDefault", object_set_ivar_strongly as usize);
    registry.function("object_getInstanceVariable", object_get_named as usize);
    registry.function("object_setInstanceVariable", object_set_named as usize);
    registry.function(
        "object_setInstanceVariableWithStrongDefault",
        object_set_named_strongly as usize,
    );
    registry.function("object_getIndexedIvars", object_get_indexed_ivars as usize);
    registry.function("class_getClassVariable", get_class_variable as usize);
    registry.function("class_getIvarLayout", get_ivar_layout as usize);
    registry.function("class_getWeakIvarLayout", get_weak_ivar_layout as usize);
    registry.function("class_setIvarLayout", set_ivar_layout as usize);
    registry.function("class_setWeakIvarLayout", set_weak_ivar_layout as usize);
}

/// A copy of a class has the variables added to the one it copies.
pub(super) fn copy_added_ivars(original: Class, copy: Class) {
    let mut added = ADDED_IVARS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(table) = added.as_mut() {
        if let Some(ivars) = table.get(&original).cloned() {
            table.insert(copy, ivars);
        }
    }
}

/// An object's bytes have been copied into `copy`: as on Apple, the objects its ARC variables hold
/// are kept once more, and its weak ones are made weak references of their own.
pub(super) fn keep_copied_ivars(copy: Id, original: Id) {
    let class = lock().class_of(original);
    for current in superclass_chain(class) {
        let read_only = class_read_only(current);
        if unsafe { read::<u32>(read_only) } & CLASS_FLAG_HAS_LAYOUTS == 0 {
            continue;
        }
        let start = field_start(current);
        let layout = |offset: usize| unsafe { read::<usize>(read_only + offset) };
        for word in marked_words(layout(CLASS_RO_STRONG_LAYOUT_OFFSET)) {
            counted::retain(unsafe { read::<usize>(copy + start + word * POINTER_BYTES) });
        }
        for word in marked_words(layout(CLASS_RO_WEAK_LAYOUT_OFFSET)) {
            let offset = start + word * POINTER_BYTES;
            super::super::arc_copy_weak((copy + offset) as *mut Id, (original + offset) as *mut Id);
        }
    }
}

/// Looks up an instance variable by name on `class` or its superclasses (dynamic or compiled).
pub extern "C" fn get_instance_variable(class: Class, name: *const libc::c_char) -> usize {
    if class == 0 || name.is_null() {
        return 0;
    }
    let wanted = unsafe { cstr(name as usize) };
    let chain = superclass_chain(class);
    let added = ADDED_IVARS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for current in chain {
        if let Some(&(_, ivar)) = added
            .as_ref()
            .and_then(|table| table.get(&current))
            .and_then(|list| list.iter().find(|(ivar_name, _)| ivar_name == &wanted))
        {
            return ivar;
        }
        if let Some(entry) = find_compiled_ivar(current, &wanted) {
            return entry;
        }
    }
    0
}

/// Reads an object pointer stored at `ivar`'s offset within `object`.
pub(super) extern "C" fn object_get_ivar(object: Id, ivar: usize) -> Id {
    if object == 0 || ivar == 0 {
        return 0;
    }
    unsafe { read::<usize>((object as isize + ivar_get_offset(ivar)) as usize) }
}

/// The bytes after the object's own fields (its class's size, word-aligned).
pub(super) extern "C" fn object_get_indexed_ivars(object: Id) -> usize {
    if object == 0 {
        return 0;
    }
    let runtime = lock();
    match runtime.classes.get(&runtime.class_of(object)) {
        Some(record) => object + ((record.instance_size + WORD_ALIGN_ROUND) & WORD_ALIGN_MASK),
        None => 0,
    }
}

/// Drops runtime-added ivar entries when a dynamic class pair is disposed.
pub(super) fn remove_added_ivars(class: Class) {
    if let Some(table) = ADDED_IVARS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&class);
    }
}

/// Stores `value` in the variable, holding it as the compiled class declared it (ARC `strong`
/// or `weak`). Variables added at runtime are plain stores, as on Apple.
extern "C" fn object_set_ivar(object: Id, ivar: usize, value: Id) {
    if object == 0 || ivar == 0 {
        return;
    }
    let offset = ivar_get_offset(ivar);
    let slot = (object as isize + offset) as *mut usize;
    match ownership(object, ivar, offset as usize) {
        Ownership::Strong => arc_store_strong(slot, value),
        Ownership::Weak => {
            counted::store_weak(slot, value);
        }
        Ownership::Unretained | Ownership::Unknown => unsafe { slot.write_unaligned(value) },
    }
}

/// Like `object_setIvar`, but a variable nobody declared the holding of is held.
extern "C" fn object_set_ivar_strongly(object: Id, ivar: usize, value: Id) {
    if object == 0 || ivar == 0 {
        return;
    }
    let offset = ivar_get_offset(ivar);
    match ownership(object, ivar, offset as usize) {
        Ownership::Unknown => arc_store_strong((object as isize + offset) as *mut usize, value),
        Ownership::Strong | Ownership::Weak | Ownership::Unretained => object_set_ivar(object, ivar, value),
    }
}

/// The variable called `name` of `object`, whose value goes to `value`.
extern "C" fn object_get_named(object: Id, name: *const libc::c_char, value: *mut usize) -> usize {
    let ivar = named_ivar(object, name);
    if !value.is_null() {
        // SAFETY: the caller hands over room for one pointer.
        unsafe { value.write_unaligned(object_get_ivar(object, ivar)) };
    }
    ivar
}

extern "C" fn object_set_named(object: Id, name: *const libc::c_char, value: usize) -> usize {
    let ivar = named_ivar(object, name);
    object_set_ivar(object, ivar, value);
    ivar
}

extern "C" fn object_set_named_strongly(object: Id, name: *const libc::c_char, value: usize) -> usize {
    let ivar = named_ivar(object, name);
    object_set_ivar_strongly(object, ivar, value);
    ivar
}

fn named_ivar(object: Id, name: *const libc::c_char) -> usize {
    if object == 0 {
        return 0;
    }
    let class = lock().class_of(object);
    get_instance_variable(class, name)
}

/// Adds an instance variable to a pending runtime-allocated non-metaclass pair.
extern "C" fn add_ivar(
    class: Class,
    name: *const libc::c_char,
    size: usize,
    alignment: u8,
    types: *const libc::c_char,
) -> bool {
    if class == 0 || name.is_null() {
        return false;
    }
    let name_string = unsafe { cstr(name as usize) };
    if name_string.is_empty() || !super::classes::is_pending(class) {
        return false;
    }
    {
        let added = ADDED_IVARS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if added
            .as_ref()
            .and_then(|table| table.get(&class))
            .is_some_and(|list| list.iter().any(|(existing, _)| existing == &name_string))
        {
            return false;
        }
    }
    if find_compiled_ivar(class, &name_string).is_some() {
        return false;
    }
    let offset = {
        let mut runtime = lock();
        let Some(record) = runtime.classes.get_mut(&class) else {
            return false;
        };
        if record.meta {
            return false;
        }
        let read_only = class_read_only(class);
        let read_only_size = unsafe { read::<u32>(read_only + CLASS_RO_INSTANCE_SIZE_OFFSET) } as usize;
        let current_size = record.instance_size.max(read_only_size);
        let align = 1usize << usize::from(alignment.min(MAX_IVAR_ALIGNMENT_SHIFT));
        let Some(offset) = current_size.checked_add(align - 1).map(|value| value & !(align - 1)) else {
            return false;
        };
        let Some(new_size) = offset.checked_add(size) else {
            return false;
        };
        if offset > i32::MAX as usize || new_size > u32::MAX as usize || size > u32::MAX as usize {
            return false;
        }
        record.instance_size = new_size;
        unsafe { ((read_only + CLASS_RO_INSTANCE_SIZE_OFFSET) as *mut u32).write_unaligned(new_size as u32) };
        offset
    };
    let type_encoding = if types.is_null() {
        0
    } else {
        leak_cstr(&unsafe { cstr(types as usize) })
    };
    let ivar = leak(AppleIvar {
        offset: leak(offset as i32) as *mut i32,
        name: leak_cstr(&name_string),
        type_encoding,
        alignment_raw: u32::from(alignment),
        size: size as u32,
    });
    ADDED_IVARS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(class)
        .or_default()
        .push((name_string, ivar));
    true
}

extern "C" fn copy_ivar_list(class: Class, count: *mut u32) -> usize {
    let mut found = Vec::new();
    if class != 0 && lock().classes.contains_key(&class) {
        if let Some(added) = ADDED_IVARS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|table| table.get(&class))
        {
            found.extend(added.iter().map(|(_, ivar)| *ivar));
        }
        found.extend(compiled_ivars(class));
    }
    malloc_list(&found, 1, count)
}

/// `class_getInstanceVariable` of the metaclass, as on Apple.
extern "C" fn get_class_variable(class: Class, name: *const libc::c_char) -> usize {
    let meta = lock().classes.get(&class).map(|record| (record.meta, record.partner));
    match meta {
        Some((true, _)) => get_instance_variable(class, name),
        Some((false, partner)) => get_instance_variable(partner, name),
        None => 0,
    }
}

extern "C" fn get_ivar_layout(class: Class) -> usize {
    // A metaclass has no fields to hold, so no layout of them.
    if class == 0 || super::classes::is_meta_class(class) {
        return 0;
    }
    unsafe { read::<usize>(class_read_only(class) + CLASS_RO_STRONG_LAYOUT_OFFSET) }
}

extern "C" fn get_weak_ivar_layout(class: Class) -> usize {
    if class == 0 {
        return 0;
    }
    unsafe { read::<usize>(class_read_only(class) + CLASS_RO_WEAK_LAYOUT_OFFSET) }
}

extern "C" fn set_ivar_layout(class: Class, layout: *const libc::c_char) {
    set_layout(class, layout, CLASS_RO_STRONG_LAYOUT_OFFSET, "class_setIvarLayout");
}

extern "C" fn set_weak_ivar_layout(class: Class, layout: *const libc::c_char) {
    set_layout(class, layout, CLASS_RO_WEAK_LAYOUT_OFFSET, "class_setWeakIvarLayout");
}

/// Keeps a copy of a layout string in a class still being made; registered ones cannot change.
fn set_layout(class: Class, layout: *const libc::c_char, offset: usize, call: &str) {
    if class == 0 {
        return;
    }
    if !super::classes::is_pending(class) {
        crate::log!("{call}: the class is registered already");
        return;
    }
    let copy = if layout.is_null() {
        0
    } else {
        // SAFETY: the caller hands over a zero-ended layout string.
        let bytes = unsafe { std::ffi::CStr::from_ptr(layout) }.to_bytes_with_nul();
        Box::leak(bytes.to_vec().into_boxed_slice()).as_ptr() as usize
    };
    unsafe { ((class_read_only(class) + offset) as *mut usize).write_unaligned(copy) };
}

fn superclass_chain(class: Class) -> Vec<Class> {
    let runtime = lock();
    std::iter::successors(Some(class), |current| {
        runtime.classes.get(current).map(|record| record.superclass)
    })
    .take_while(|current| runtime.classes.contains_key(current))
    .collect()
}

/// The `ivar_t` entries the compiler listed for `class` itself.
fn compiled_ivars(class: Class) -> impl Iterator<Item = usize> {
    let ivars = unsafe { read::<usize>(class_read_only(class) + CLASS_RO_IVARS_OFFSET) };
    let (entry_size, count) = if ivars == 0 {
        (0, 0)
    } else {
        unsafe {
            (
                read::<u32>(ivars) as usize,
                read::<u32>(ivars + LIST_COUNT_OFFSET) as usize,
            )
        }
    };
    (0..count).map(move |index| ivars + LIST_HEADER_BYTES + index * entry_size)
}

fn find_compiled_ivar(class: Class, wanted: &str) -> Option<usize> {
    compiled_ivars(class).find(|&entry| unsafe { cstr(read::<usize>(entry + IVAR_NAME_OFFSET)) } == wanted)
}

/// Reads the ARC layouts of the class that declares `ivar`, at `offset` bytes into `object`.
fn ownership(object: Id, ivar: usize, offset: usize) -> Ownership {
    let class = lock().class_of(object);
    let Some(declaring) = superclass_chain(class)
        .into_iter()
        .find(|&current| compiled_ivars(current).any(|entry| entry == ivar))
    else {
        return Ownership::Unknown;
    };
    let read_only = class_read_only(declaring);
    if unsafe { read::<u32>(read_only) } & CLASS_FLAG_HAS_LAYOUTS == 0 {
        return Ownership::Unknown;
    }
    // The layouts count words from where the class's own fields start.
    let word = offset.saturating_sub(field_start(declaring)) / POINTER_BYTES;
    let marked = |layout_offset: usize| layout_marks(unsafe { read::<usize>(read_only + layout_offset) }, word);
    if marked(CLASS_RO_STRONG_LAYOUT_OFFSET) {
        Ownership::Strong
    } else if marked(CLASS_RO_WEAK_LAYOUT_OFFSET) {
        Ownership::Weak
    } else {
        Ownership::Unretained
    }
}

/// Where `class`'s own fields start now (the loader keeps the compiled start up to date).
fn field_start(class: Class) -> usize {
    let start = unsafe { read::<u32>(class_read_only(class) + CLASS_RO_INSTANCE_START_OFFSET) } as usize;
    (start + WORD_ALIGN_ROUND) & WORD_ALIGN_MASK
}

/// Whether the zero-ended ARC layout string at `layout` marks the field `word` pointers in.
fn layout_marks(layout: usize, word: usize) -> bool {
    marked_words(layout).contains(&word)
}

/// The fields, counted in pointers, that the zero-ended ARC layout string at `layout` marks.
fn marked_words(layout: usize) -> Vec<usize> {
    let mut words = Vec::new();
    if layout == 0 {
        return words;
    }
    let mut reached = 0usize;
    for position in 0.. {
        let byte = unsafe { read::<u8>(layout + position) };
        if byte == 0 {
            break;
        }
        reached += usize::from(byte >> LAYOUT_SKIP_SHIFT);
        let marked = usize::from(byte & LAYOUT_COUNT_MASK);
        words.extend(reached..reached + marked);
        reached += marked;
    }
    words
}
