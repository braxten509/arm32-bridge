//! Core Graphics PDF tagged structure trees, marked-content items, and block appliers.
//!
//! Used by `super::register` to expose `CGPDFStructureElement*`, `CGPDFMarkedContentItem*`,
//! `CGPDFContext*` structure-tree and marked-content functions, `CGPDFArrayApplyBlock`, and
//! `CGPDFDictionaryApplyBlock`.
//!
//! Uses `super::{define_counted_class, make_counted, object_state, objects}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: structure-element and marked-content state structs, `register`,
//! structure-element C functions, context tagging functions, and block appliers.

use std::collections::HashMap;
use std::ffi::c_char;
use std::sync::{Mutex, OnceLock};

use super::context::take_layer;
use super::objects::{pdf_array_state, pdf_dictionary_state};
use super::writer::{Document, Element};
use super::{define_counted_class, make_counted, object_state};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

static ELEMENT_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static MARKED_ITEM_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

#[derive(Default)]
struct StructureElementState {
    tag_type: String,
    title: String,
    language: String,
    actual_text: String,
    alternative_text: String,
    expansion_text: String,
    children: Vec<Id>,
    marked_items: Vec<Id>,
}

impl Drop for StructureElementState {
    fn drop(&mut self) {
        for &child in &self.children {
            counted::release(child);
        }
        for &item in &self.marked_items {
            counted::release(item);
        }
    }
}

struct MarkedContentItemState {
    tag_name: String,
    properties: Id,
}

impl Drop for MarkedContentItemState {
    fn drop(&mut self) {
        if self.properties != 0 {
            counted::release(self.properties);
        }
    }
}

#[derive(Default)]
struct ContextTaggingState {
    root_children: Vec<Id>,
    id_tree: Id,
    parent_tree: Id,
    page_tree: Id,
    marked_stack: Vec<Id>,
    object_reference_stack: Vec<Id>,
}

fn context_tagging() -> &'static Mutex<HashMap<Id, ContextTaggingState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ContextTaggingState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ensure_element_class() -> (Class, usize) {
    *ELEMENT_CLASS.get_or_init(|| define_counted_class("CGPDFStructureElement"))
}

fn ensure_marked_item_class() -> (Class, usize) {
    *MARKED_ITEM_CLASS.get_or_init(|| define_counted_class("CGPDFMarkedContentItem"))
}

/// Registers PDF structure-tree, marked-content, and container block-applier C functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_element_class();
    ensure_marked_item_class();

    for (name, function) in [
        ("CGPDFStructureElementCreate", element_create as usize),
        ("CGPDFStructureElementRetain", element_retain as usize),
        ("CGPDFStructureElementRelease", element_release as usize),
        (
            "CGPDFStructureElementAddMarkedContentItem",
            element_add_marked_item as usize,
        ),
        ("CGPDFStructureElementAddStructureElement", element_add_child as usize),
        ("CGPDFStructureElementSetActualText", element_set_actual_text as usize),
        (
            "CGPDFStructureElementSetAlternativeText",
            element_set_alternative_text as usize,
        ),
        (
            "CGPDFStructureElementSetExpansionText",
            element_set_expansion_text as usize,
        ),
        (
            "CGPDFStructureElementSetLanguageIdentifier",
            element_set_language as usize,
        ),
        ("CGPDFStructureElementSetTitle", element_set_title as usize),
        ("CGPDFMarkedContentItemRetain", marked_item_retain as usize),
        ("CGPDFMarkedContentItemRelease", marked_item_release as usize),
        ("CGPDFContextAddStructureTreeRootChild", context_add_root_child as usize),
        (
            "CGPDFContextBeginMarkedContentSequence",
            context_begin_marked_content as usize,
        ),
        (
            "CGPDFContextBeginNonStructuralMarkedContentSequence",
            context_begin_non_structural_marked as usize,
        ),
        (
            "CGPDFContextEndMarkedContentSequence",
            context_end_marked_content as usize,
        ),
        ("CGPDFContextBeginObjectReference", context_begin_object_ref as usize),
        ("CGPDFContextEndObjectReference", context_end_object_ref as usize),
        ("CGPDFContextSetIDTree", context_set_id_tree as usize),
        ("CGPDFContextSetPageTagStructureTree", context_set_page_tree as usize),
        ("CGPDFContextSetParentTree", context_set_parent_tree as usize),
        ("CGPDFArrayApplyBlock", array_apply_block as usize),
        ("CGPDFDictionaryApplyBlock", dictionary_apply_block as usize),
    ] {
        registry.function(name, function);
    }
}

// ----- CGPDFStructureElement & CGPDFMarkedContentItem -----

extern "C" fn element_create(tag_type: Id, _attributes: Id) -> Id {
    let (class, _) = ensure_element_class();
    let mut element_state = StructureElementState::default();
    element_state.tag_type = string::get(tag_type);
    make_counted(class, Mutex::new(element_state))
}

extern "C" fn element_retain(element: Id) -> Id {
    counted::retain(element)
}

extern "C" fn element_release(element: Id) {
    counted::release(element);
}

extern "C" fn element_add_marked_item(element: Id, item: Id) {
    let Some(mutex) = object_state::<Mutex<StructureElementState>>(element, ensure_element_class().0) else {
        return;
    };
    if item != 0 {
        counted::retain(item);
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .marked_items
            .push(item);
    }
}

extern "C" fn element_add_child(element: Id, child: Id) {
    let Some(mutex) = object_state::<Mutex<StructureElementState>>(element, ensure_element_class().0) else {
        return;
    };
    if child != 0 {
        counted::retain(child);
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .children
            .push(child);
    }
}

extern "C" fn element_set_actual_text(element: Id, text: Id) {
    if let Some(mutex) = object_state::<Mutex<StructureElementState>>(element, ensure_element_class().0) {
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .actual_text = string::get(text);
    }
}

extern "C" fn element_set_alternative_text(element: Id, text: Id) {
    if let Some(mutex) = object_state::<Mutex<StructureElementState>>(element, ensure_element_class().0) {
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .alternative_text = string::get(text);
    }
}

extern "C" fn element_set_expansion_text(element: Id, text: Id) {
    if let Some(mutex) = object_state::<Mutex<StructureElementState>>(element, ensure_element_class().0) {
        mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .expansion_text = string::get(text);
    }
}

extern "C" fn element_set_language(element: Id, language: Id) {
    if let Some(mutex) = object_state::<Mutex<StructureElementState>>(element, ensure_element_class().0) {
        mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).language = string::get(language);
    }
}

extern "C" fn element_set_title(element: Id, title: Id) {
    if let Some(mutex) = object_state::<Mutex<StructureElementState>>(element, ensure_element_class().0) {
        mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).title = string::get(title);
    }
}

extern "C" fn marked_item_retain(item: Id) -> Id {
    counted::retain(item)
}

extern "C" fn marked_item_release(item: Id) {
    counted::release(item);
}

/// Returns the active marked-content item and its tag name on `context`, if any.
pub(super) fn active_marked_item(context: Id) -> Option<(Id, String)> {
    let item = context_tagging()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&context)?
        .marked_stack
        .last()
        .copied()?;
    let tag_name = object_state::<MarkedContentItemState>(item, ensure_marked_item_class().0)
        .map(|state| state.tag_name.clone())
        .unwrap_or_else(|| String::from("Span"));
    Some((item, tag_name))
}

/// Returns the active object-reference `CGPDFStructureElement` on `context`, if any.
pub(super) fn active_object_reference(context: Id) -> Option<Id> {
    context_tagging()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&context)?
        .object_reference_stack
        .last()
        .copied()
}

fn flatten_structure_element(
    element: Id,
    parent: Option<usize>,
    document: &mut Document,
    element_indices: &mut HashMap<Id, usize>,
    item_to_element: &mut HashMap<Id, usize>,
) {
    if element == 0 || element_indices.contains_key(&element) {
        return;
    }
    let Some(mutex) = object_state::<Mutex<StructureElementState>>(element, ensure_element_class().0) else {
        return;
    };
    let (kind, texts, children, marked_items) = {
        let guard = mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut texts = Vec::new();
        if !guard.title.is_empty() {
            texts.push(("T", guard.title.clone()));
        }
        if !guard.alternative_text.is_empty() {
            texts.push(("Alt", guard.alternative_text.clone()));
        }
        if !guard.actual_text.is_empty() {
            texts.push(("ActualText", guard.actual_text.clone()));
        }
        if !guard.language.is_empty() {
            texts.push(("Lang", guard.language.clone()));
        }
        if !guard.expansion_text.is_empty() {
            texts.push(("E", guard.expansion_text.clone()));
        }
        let kind = if guard.tag_type.is_empty() {
            String::from("Part")
        } else {
            guard.tag_type.clone()
        };
        (kind, texts, guard.children.clone(), guard.marked_items.clone())
    };
    let index = document.elements.len();
    document.elements.push(Element { kind, parent, texts });
    element_indices.insert(element, index);
    for item in marked_items {
        item_to_element.insert(item, index);
    }
    for child in children {
        flatten_structure_element(child, Some(index), document, element_indices, item_to_element);
    }
}

/// Flushes recorded `CGPDFStructureElement` roots, marked-content items, and IDTree into `document`.
pub(super) fn apply_to_document(context: Id, document: &mut Document) {
    let (roots, id_tree, page_tree) = {
        let table = context_tagging()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&context) else {
            return;
        };
        (state.root_children.clone(), state.id_tree, state.page_tree)
    };
    let mut element_indices = HashMap::new();
    let mut item_to_element = HashMap::new();
    for root in roots {
        flatten_structure_element(root, None, document, &mut element_indices, &mut item_to_element);
    }
    if page_tree != 0 {
        flatten_structure_element(page_tree, None, document, &mut element_indices, &mut item_to_element);
    }
    if id_tree != 0 && collections::is_dictionary(id_tree) {
        for (key, value) in collections::dictionary_pairs(id_tree) {
            if let Some(&element_index) = element_indices.get(&value) {
                document.id_entries.push((string::get(key), element_index));
            }
        }
    }
    for page in &mut document.pages {
        for (index, (layer_element, _)) in page.contents.iter_mut().enumerate() {
            if layer_element.is_none() {
                if let Some(Some(item_id)) = page.marked_items.get(index) {
                    if let Some(&element_index) = item_to_element.get(item_id) {
                        *layer_element = Some(element_index);
                    }
                }
            }
        }
        for owner in &mut page.link_elements {
            if let Some(element_id) = *owner {
                *owner = element_indices.get(&element_id).copied();
            }
        }
    }
}

/// Releases tagging state held for a closed PDF context.
pub(super) fn forget_context(context: Id) {
    let removed = context_tagging()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&context);
    if let Some(state) = removed {
        for element in state.root_children {
            counted::release(element);
        }
        for item in state.marked_stack {
            counted::release(item);
        }
        for element in state.object_reference_stack {
            counted::release(element);
        }
        counted::release(state.id_tree);
        counted::release(state.parent_tree);
        counted::release(state.page_tree);
    }
}

// ----- CGPDFContext Tagging -----

extern "C" fn context_add_root_child(context: Id, element: Id) {
    if context == 0 || element == 0 {
        return;
    }
    counted::retain(element);
    context_tagging()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(context)
        .or_default()
        .root_children
        .push(element);
}

extern "C" fn context_begin_marked_content(context: Id, tag: Id, properties: Id) -> Id {
    if context != 0 {
        take_layer(context);
    }
    let (class, _) = ensure_marked_item_class();
    if properties != 0 {
        counted::retain(properties);
    }
    let name = if tag != 0 {
        string::get(tag)
    } else {
        String::from("Span")
    };
    let item = make_counted(
        class,
        MarkedContentItemState {
            tag_name: name,
            properties,
        },
    );
    if context != 0 {
        counted::retain(item);
        context_tagging()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(context)
            .or_default()
            .marked_stack
            .push(item);
    }
    item
}

extern "C" fn context_begin_non_structural_marked(context: Id, tag: Id, properties: Id) {
    let item = context_begin_marked_content(context, tag, properties);
    counted::release(item);
}

extern "C" fn context_end_marked_content(context: Id) {
    if context == 0 {
        return;
    }
    take_layer(context);
    let popped = context_tagging()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&context)
        .and_then(|state| state.marked_stack.pop());
    if let Some(item) = popped {
        counted::release(item);
    }
}

extern "C" fn context_begin_object_ref(context: Id, element: Id) {
    if context == 0 || element == 0 {
        return;
    }
    counted::retain(element);
    context_tagging()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(context)
        .or_default()
        .object_reference_stack
        .push(element);
}

extern "C" fn context_end_object_ref(context: Id) {
    if context == 0 {
        return;
    }
    let popped = context_tagging()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&context)
        .and_then(|state| state.object_reference_stack.pop());
    if let Some(element) = popped {
        counted::release(element);
    }
}

extern "C" fn context_set_id_tree(context: Id, tree: Id) {
    if context == 0 {
        return;
    }
    counted::keep(tree);
    let old = {
        let mut table = context_tagging()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.entry(context).or_default();
        std::mem::replace(&mut state.id_tree, tree)
    };
    counted::release(old);
}

extern "C" fn context_set_page_tree(context: Id, tree: Id) {
    if context == 0 {
        return;
    }
    counted::keep(tree);
    let old = {
        let mut table = context_tagging()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.entry(context).or_default();
        std::mem::replace(&mut state.page_tree, tree)
    };
    counted::release(old);
}

extern "C" fn context_set_parent_tree(context: Id, tree: Id) {
    if context == 0 {
        return;
    }
    counted::keep(tree);
    let old = {
        let mut table = context_tagging()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.entry(context).or_default();
        std::mem::replace(&mut state.parent_tree, tree)
    };
    counted::release(old);
}

// ----- CGPDFArrayApplyBlock & CGPDFDictionaryApplyBlock -----

extern "C" fn array_apply_block(array: Id, block: usize, info: usize) -> bool {
    if block == 0 {
        return false;
    }
    let Some(state) = pdf_array_state(array) else {
        return false;
    };
    let invoke: extern "C" fn(usize, usize, Id, usize) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for (index, &item) in state.items.iter().enumerate() {
        if !invoke(block, index, item, info) {
            return false;
        }
    }
    true
}

extern "C" fn dictionary_apply_block(dictionary: Id, block: usize, info: usize) -> bool {
    if block == 0 {
        return false;
    }
    let Some(state) = pdf_dictionary_state(dictionary) else {
        return false;
    };
    let invoke: extern "C" fn(usize, *const c_char, Id, usize) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for (key, value) in &state.entries {
        if !invoke(block, key.as_ptr(), *value, info) {
            return false;
        }
    }
    true
}
