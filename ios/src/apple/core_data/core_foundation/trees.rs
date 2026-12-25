//! CoreFoundation `CFTree` hierarchy nodes with parent/child/sibling operations.
//!
//! Used by `super::register` at startup and by the 32-bit bridge (`CFTreeContext`) to expose
//! all 18 `CFTree*` functions with reference-counted child ownership and context callbacks.
//!
//! Uses `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: `CFTreeContext` ABI struct, `TreeState`, `register`, lifecycle helpers,
//! and all 18 `CFTree*` C entry points.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::collections;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;

/// C ABI layout of `CFTreeContext`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFTreeContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
}

#[derive(Clone)]
struct TreeState {
    context: CFTreeContext,
    parent: Id,
    children: Vec<Id>,
}

static TREE_CLASS: OnceLock<Class> = OnceLock::new();
static TREE_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn trees() -> &'static Mutex<HashMap<Id, TreeState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, TreeState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFTree` and all 18 `CFTree*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let tree_class = object::define_class("__CFTree", "NSObject", OBJECT_INSTANCE_SIZE);
    let tree_type_id = type_ids::bind_counted_class(tree_class);
    TREE_CLASS.set(tree_class).ok();
    TREE_TYPE_ID.set(tree_type_id).ok();

    registry.function("CFTreeAppendChild", cf_tree_append_child as usize);
    registry.function(
        "CFTreeApplyFunctionToChildren",
        cf_tree_apply_function_to_children as usize,
    );
    registry.function("CFTreeCreate", cf_tree_create as usize);
    registry.function("CFTreeFindRoot", cf_tree_find_root as usize);
    registry.function("CFTreeGetChildAtIndex", cf_tree_get_child_at_index as usize);
    registry.function("CFTreeGetChildCount", cf_tree_get_child_count as usize);
    registry.function("CFTreeGetChildren", cf_tree_get_children as usize);
    registry.function("CFTreeGetContext", cf_tree_get_context as usize);
    registry.function("CFTreeGetFirstChild", cf_tree_get_first_child as usize);
    registry.function("CFTreeGetNextSibling", cf_tree_get_next_sibling as usize);
    registry.function("CFTreeGetParent", cf_tree_get_parent as usize);
    registry.function("CFTreeGetTypeID", cf_tree_get_type_id as usize);
    registry.function("CFTreeInsertSibling", cf_tree_insert_sibling as usize);
    registry.function("CFTreePrependChild", cf_tree_prepend_child as usize);
    registry.function("CFTreeRemove", cf_tree_remove as usize);
    registry.function("CFTreeRemoveAllChildren", cf_tree_remove_all_children as usize);
    registry.function("CFTreeSetContext", cf_tree_set_context as usize);
    registry.function("CFTreeSortChildren", cf_tree_sort_children as usize);
}

fn clean_up_tree(object_id: Id) {
    let removed = trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        for child in state.children {
            let mut table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(child_state) = table.get_mut(&child) {
                if child_state.parent == object_id {
                    child_state.parent = 0;
                }
            }
            drop(table);
            counted::release(child);
        }
        if let Some(release) = state.context.release {
            release(state.context.info);
        }
    }
    runtime::object_finished(object_id);
}

fn compare_raw(result: isize) -> Ordering {
    let signed = result as i64;
    let normalized = if signed >> 32 == 0 {
        signed as u32 as i32 as i64
    } else {
        signed
    };
    normalized.cmp(&0)
}

fn detach_child(child: Id) {
    let old_parent = {
        let mut table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let parent = table.get(&child).map_or(0, |state| state.parent);
        if parent != 0 {
            if let Some(parent_state) = table.get_mut(&parent) {
                parent_state.children.retain(|&entry| entry != child);
            }
            if let Some(child_state) = table.get_mut(&child) {
                child_state.parent = 0;
            }
        }
        parent
    };
    if old_parent != 0 {
        counted::release(child);
    }
}

extern "C" fn cf_tree_get_type_id() -> usize {
    *TREE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_tree_create(_allocator: usize, context: *const CFTreeContext) -> Id {
    let Some(&class) = TREE_CLASS.get() else {
        return 0;
    };
    let mut stored = if context.is_null() {
        CFTreeContext::default()
    } else {
        unsafe { *context }
    };
    if let Some(retain) = stored.retain {
        stored.info = retain(stored.info);
    }
    let object_id = runtime::alloc_instance(class);
    trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        object_id,
        TreeState {
            context: stored,
            parent: 0,
            children: Vec::new(),
        },
    );
    counted::track(object_id, clean_up_tree);
    object_id
}

extern "C" fn cf_tree_append_child(tree: Id, new_child: Id) {
    if tree == 0 || new_child == 0 || tree == new_child {
        return;
    }
    detach_child(new_child);
    let mut table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !table.contains_key(&tree) || !table.contains_key(&new_child) {
        return;
    }
    if let Some(parent) = table.get_mut(&tree) {
        parent.children.push(new_child);
    }
    if let Some(child) = table.get_mut(&new_child) {
        child.parent = tree;
    }
    drop(table);
    counted::retain(new_child);
}

extern "C" fn cf_tree_prepend_child(tree: Id, new_child: Id) {
    if tree == 0 || new_child == 0 || tree == new_child {
        return;
    }
    detach_child(new_child);
    let mut table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !table.contains_key(&tree) || !table.contains_key(&new_child) {
        return;
    }
    if let Some(parent) = table.get_mut(&tree) {
        parent.children.insert(0, new_child);
    }
    if let Some(child) = table.get_mut(&new_child) {
        child.parent = tree;
    }
    drop(table);
    counted::retain(new_child);
}

extern "C" fn cf_tree_insert_sibling(tree: Id, new_sibling: Id) {
    if tree == 0 || new_sibling == 0 || tree == new_sibling {
        return;
    }
    let parent = trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&tree)
        .map_or(0, |state| state.parent);
    if parent == 0 {
        return;
    }
    detach_child(new_sibling);
    let mut table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(parent_state) = table.get_mut(&parent) {
        if let Some(position) = parent_state.children.iter().position(|&entry| entry == tree) {
            parent_state.children.insert(position + 1, new_sibling);
            if let Some(sibling_state) = table.get_mut(&new_sibling) {
                sibling_state.parent = parent;
            }
            drop(table);
            counted::retain(new_sibling);
        }
    }
}

extern "C" fn cf_tree_apply_function_to_children(tree: Id, applier: Option<extern "C" fn(Id, usize)>, context: usize) {
    let Some(applier) = applier else {
        return;
    };
    let children = trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&tree)
        .map(|state| state.children.clone())
        .unwrap_or_default();
    for child in children {
        applier(child, context);
    }
}

extern "C" fn cf_tree_find_root(tree: Id) -> Id {
    let table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut current = tree;
    while let Some(state) = table.get(&current) {
        if state.parent == 0 {
            break;
        }
        current = state.parent;
    }
    current
}

extern "C" fn cf_tree_get_child_at_index(tree: Id, index: isize) -> Id {
    if index < 0 {
        return 0;
    }
    trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&tree)
        .and_then(|state| state.children.get(index as usize).copied())
        .unwrap_or(0)
}

extern "C" fn cf_tree_get_child_count(tree: Id) -> isize {
    trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&tree)
        .map_or(0, |state| state.children.len() as isize)
}

extern "C" fn cf_tree_get_children(tree: Id, children_out: *mut Id) {
    if children_out.is_null() {
        return;
    }
    let children = trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&tree)
        .map(|state| state.children.clone())
        .unwrap_or_default();
    for (index, child) in children.into_iter().enumerate() {
        unsafe { *children_out.add(index) = child };
    }
}

extern "C" fn cf_tree_get_context(tree: Id, context: *mut CFTreeContext) {
    if context.is_null() {
        return;
    }
    if let Some(stored) = trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&tree)
        .map(|state| state.context)
    {
        unsafe { *context = stored };
    }
}

extern "C" fn cf_tree_get_first_child(tree: Id) -> Id {
    cf_tree_get_child_at_index(tree, 0)
}

extern "C" fn cf_tree_get_next_sibling(tree: Id) -> Id {
    let table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(parent) = table.get(&tree).map(|state| state.parent).filter(|&parent| parent != 0) else {
        return 0;
    };
    let Some(parent_state) = table.get(&parent) else {
        return 0;
    };
    parent_state
        .children
        .iter()
        .position(|&entry| entry == tree)
        .and_then(|index| parent_state.children.get(index + 1).copied())
        .unwrap_or(0)
}

extern "C" fn cf_tree_get_parent(tree: Id) -> Id {
    trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&tree)
        .map_or(0, |state| state.parent)
}

extern "C" fn cf_tree_remove(tree: Id) {
    if tree != 0 {
        detach_child(tree);
    }
}

extern "C" fn cf_tree_remove_all_children(tree: Id) {
    let children = {
        let mut table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let list = table
            .get_mut(&tree)
            .map(|state| std::mem::take(&mut state.children))
            .unwrap_or_default();
        for &child in &list {
            if let Some(child_state) = table.get_mut(&child) {
                child_state.parent = 0;
            }
        }
        list
    };
    for child in children {
        counted::release(child);
    }
}

extern "C" fn cf_tree_set_context(tree: Id, context: *const CFTreeContext) {
    if tree == 0 || context.is_null() {
        return;
    }
    let mut updated = unsafe { *context };
    if let Some(retain) = updated.retain {
        updated.info = retain(updated.info);
    }
    let previous = {
        let mut table = trees().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&tree)
            .map(|state| std::mem::replace(&mut state.context, updated))
    };
    if let Some(old) = previous {
        if let Some(release) = old.release {
            release(old.info);
        }
    }
}

extern "C" fn cf_tree_sort_children(
    tree: Id,
    comparator: Option<extern "C" fn(Id, Id, usize) -> isize>,
    context: usize,
) {
    let Some(comparator) = comparator else {
        return;
    };
    let mut children = trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&tree)
        .map(|state| state.children.clone())
        .unwrap_or_default();
    if children.len() < 2 {
        return;
    }
    children = collections::merge_sort(children, &mut |first, second| {
        compare_raw(comparator(first, second, context))
    });
    if let Some(state) = trees()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&tree)
    {
        state.children = children;
    }
}
