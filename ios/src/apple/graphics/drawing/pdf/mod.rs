//! Core Graphics PDF parsing, object inspection, content scanning, and PDF context generation.
//!
//! Used by `drawing::register`, `context_calls`, and `context_extras` to expose all 88 `CGPDF*`
//! C functions across `CGPDFObject`, `CGPDFArray`, `CGPDFDictionary`, `CGPDFStream`, `CGPDFString`,
//! `CGPDFDocument`, `CGPDFPage`, `CGPDFContentStream`, `CGPDFOperatorTable`, `CGPDFScanner`, and
//! `CGPDFContext`.
//!
//! Uses `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, counted-object helpers, public `register()` and
//! sibling `context_extras`/`context_calls` hooks.

mod context;
mod document;
mod encryption;
mod fax;
mod filters;
mod kit;
mod loading;
mod merging;
mod objects;
mod outline;
pub(in crate::apple::graphics::drawing) mod pages;
mod parser;
mod render;
mod scanner;
mod structure_tree;
mod tags;
mod uikit;
mod vector;
mod writer;

use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

pub(crate) use context::is_pdf_context;
pub(super) use context::{
    begin_page_with_info, begin_page_with_rect, draw_pdf_page_on_context, end_page, finalize_pdf_context_on_drop,
};
pub(super) use uikit::{register_renderer, to_paper};
pub(crate) use vector::record_pdf_text;
pub(super) use vector::{keep_shape, ShapePaint};

const INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;

/// Registers all 88 `CGPDF*` C functions in the symbol registry.
pub(super) fn register(registry: &mut Registry) {
    objects::register(registry);
    document::register(registry);
    scanner::register(registry);
    structure_tree::register(registry);
    context::register(registry);
    uikit::register(registry);
    kit::register(registry);
}

/// Defines a reference-counted `CGPDF*` Objective-C class and returns `(Class, CFTypeID)`.
pub(super) fn define_counted_class(name: &str) -> (Class, usize) {
    let class = define_class(name, "NSObject", INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    (class, type_id)
}

/// Allocates a counted `CGPDF*` object wrapping boxed `state`.
pub(super) fn make_counted<StateType>(class: Class, state: StateType) -> Id {
    let object = runtime::alloc_instance(class);
    let pointer = Box::into_raw(Box::new(state)) as usize;
    unsafe { *((object + PAYLOAD_OFFSET) as *mut usize) = pointer };
    counted::track(object, drop_state::<StateType>);
    object
}

/// Returns a reference to `StateType` stored on `object` if it is a live instance of `class`.
pub(super) fn object_state<StateType>(object: Id, class: Class) -> Option<&'static StateType> {
    if object == 0 || lock().class_of(object) != class {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const StateType) };
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { &*pointer })
}

fn drop_state<StateType>(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut StateType;
    let pointer = unsafe { *slot };
    if !pointer.is_null() {
        unsafe {
            *slot = std::ptr::null_mut();
            drop(Box::from_raw(pointer));
        }
    }
}
