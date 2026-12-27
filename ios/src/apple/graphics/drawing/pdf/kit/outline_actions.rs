//! PDFKit `PDFOutline`, `PDFDestination`, and `PDFAction` subclasses.
//!
//! Used by `super::register` and `super::document`. Builds outline trees from Core Graphics PDF
//! outline dictionaries and implements GoTo, RemoteGoTo, URL, Named, and ResetForm actions.
//!
//! Uses `super::UNSPECIFIED_DESTINATION_VALUE`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `OutlineRecord` table, `register`, `build_outline_node`, `PDFOutline`,
//! `PDFDestination`, and `PDFAction*` methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::UNSPECIFIED_DESTINATION_VALUE;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;

struct OutlineRecord {
    document: Id,
    parent: Id,
    label: String,
    destination: Id,
    action: Id,
    is_open: bool,
    children: Vec<Id>,
}

impl Drop for OutlineRecord {
    fn drop(&mut self) {
        counted::release(self.destination);
        counted::release(self.action);
        for child in self.children.drain(..) {
            counted::release(child);
        }
    }
}

fn outlines() -> &'static Mutex<HashMap<Id, OutlineRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, OutlineRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clean_up_outline(object: Id) {
    let removed = outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
    runtime::object_finished(object);
}

/// Zeroes weak document pointers inside live outlines when `document_id` is freed.
pub(super) fn forget_document(document_id: Id) {
    let mut table = outlines().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for record in table.values_mut() {
        if record.document == document_id {
            record.document = 0;
        }
    }
}

/// Registers `PDFOutline`, `PDFDestination`, and all `PDFAction` subclasses.
pub(super) fn register() {
    register_outline();
    register_destination();
    register_actions();
}

fn register_outline() {
    let class = define_class("PDFOutline", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("init", outline_init as usize),
            ("document", outline_document as usize),
            ("parent", outline_parent as usize),
            ("numberOfChildren", outline_child_count as usize),
            ("index", outline_index as usize),
            ("childAtIndex:", outline_child_at_index as usize),
            ("insertChild:atIndex:", outline_insert_child as usize),
            ("removeFromParent", outline_remove_from_parent as usize),
            ("label", outline_label as usize),
            ("setLabel:", outline_set_label as usize),
            ("isOpen", outline_is_open as usize),
            ("setIsOpen:", outline_set_is_open as usize),
            ("destination", outline_destination as usize),
            ("setDestination:", outline_set_destination as usize),
            ("action", outline_action as usize),
            ("setAction:", outline_set_action as usize),
        ],
    );
}

fn register_destination() {
    let class = define_class("PDFDestination", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithPage:atPoint:", destination_init as usize),
            ("page", destination_page as usize),
            ("point", destination_point as usize),
            ("zoom", destination_zoom as usize),
            ("setZoom:", destination_set_zoom as usize),
            ("compare:", destination_compare as usize),
        ],
    );
}

fn register_actions() {
    let action = define_class("PDFAction", "NSObject", INSTANCE_SIZE);
    methods(action, &[("type", action_type as usize)]);

    let go_to = define_class("PDFActionGoTo", "PDFAction", INSTANCE_SIZE);
    methods(
        go_to,
        &[
            ("initWithDestination:", action_goto_init as usize),
            ("destination", action_goto_destination as usize),
            ("setDestination:", action_goto_set_destination as usize),
            ("type", action_type_goto as usize),
        ],
    );

    let remote = define_class("PDFActionRemoteGoTo", "PDFAction", INSTANCE_SIZE);
    methods(
        remote,
        &[
            ("initWithPageIndex:atPoint:fileURL:", action_remote_init as usize),
            ("pageIndex", action_remote_page_index as usize),
            ("setPageIndex:", action_remote_set_page_index as usize),
            ("point", action_remote_point as usize),
            ("setPoint:", action_remote_set_point as usize),
            ("URL", action_remote_url as usize),
            ("setURL:", action_remote_set_url as usize),
            ("type", action_type_remote as usize),
        ],
    );

    let url_action = define_class("PDFActionURL", "PDFAction", INSTANCE_SIZE);
    methods(
        url_action,
        &[
            ("initWithURL:", action_url_init as usize),
            ("URL", action_remote_url as usize),
            ("setURL:", action_remote_set_url as usize),
            ("type", action_type_url as usize),
        ],
    );

    let named = define_class("PDFActionNamed", "PDFAction", INSTANCE_SIZE);
    methods(
        named,
        &[
            ("initWithName:", action_named_init as usize),
            ("name", action_named_name as usize),
            ("setName:", action_named_set_name as usize),
            ("type", action_type_named as usize),
        ],
    );

    let reset = define_class("PDFActionResetForm", "PDFAction", INSTANCE_SIZE);
    methods(
        reset,
        &[
            ("init", action_reset_init as usize),
            ("fields", action_reset_fields as usize),
            ("setFields:", action_reset_set_fields as usize),
            ("fieldsIncludedAreCleared", action_reset_cleared as usize),
            ("setFieldsIncludedAreCleared:", action_reset_set_cleared as usize),
            ("type", action_type_reset as usize),
        ],
    );
}

pub(super) fn build_outline_node(document_id: Id, parent: Id, dict: Id, pages: &[Id]) -> Id {
    let node = runtime::alloc_instance(runtime::class_named("PDFOutline"));
    let title = collections::dictionary_named(dict, "Title");
    let label = if title != 0 { string::get(title) } else { String::new() };
    let destination_value = collections::dictionary_named(dict, "Destination");
    let destination = if destination_value != 0 && collections::is_number(destination_value) {
        let page_number = collections::number_as_f64(destination_value) as usize;
        if page_number >= 1 {
            pages.get(page_number - 1).copied().map_or(0, |page_object| {
                let dest = runtime::alloc_instance(runtime::class_named("PDFDestination"));
                destination_init(
                    dest,
                    0,
                    page_object,
                    Point {
                        x: 0.0,
                        y: UNSPECIFIED_DESTINATION_VALUE,
                    },
                )
            })
        } else {
            0
        }
    } else {
        0
    };
    let mut children = Vec::new();
    let kids = collections::dictionary_named(dict, "Children");
    if kids != 0 && collections::is_array(kids) {
        for child_dict in collections::array_items(kids) {
            let child = build_outline_node(document_id, node, child_dict, pages);
            children.push(child);
        }
    }
    counted::track(node, clean_up_outline);
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            node,
            OutlineRecord {
                document: document_id,
                parent,
                label,
                destination,
                action: 0,
                is_open: true,
                children,
            },
        );
    node
}

// ----- PDFOutline -----

extern "C" fn outline_init(this: Id, _: Sel) -> Id {
    counted::track(this, clean_up_outline);
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            this,
            OutlineRecord {
                document: 0,
                parent: 0,
                label: String::new(),
                destination: 0,
                action: 0,
                is_open: false,
                children: Vec::new(),
            },
        );
    this
}

extern "C" fn outline_document(this: Id, _: Sel) -> Id {
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.document)
}

extern "C" fn outline_parent(this: Id, _: Sel) -> Id {
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.parent)
}

extern "C" fn outline_child_count(this: Id, _: Sel) -> usize {
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.children.len())
}

extern "C" fn outline_index(this: Id, _: Sel) -> usize {
    let table = outlines().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(parent) = table.get(&this).map(|record| record.parent) else {
        return 0;
    };
    table
        .get(&parent)
        .and_then(|record| record.children.iter().position(|&item| item == this))
        .unwrap_or(0)
}

extern "C" fn outline_child_at_index(this: Id, _: Sel, index: usize) -> Id {
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|record| record.children.get(index).copied())
        .unwrap_or(0)
}

extern "C" fn outline_insert_child(this: Id, _: Sel, child: Id, index: usize) {
    if child == 0 {
        return;
    }
    let mut table = outlines().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(parent_record) = table.get_mut(&this) {
        let clamped = index.min(parent_record.children.len());
        counted::keep(child);
        parent_record.children.insert(clamped, child);
    }
    if let Some(child_record) = table.get_mut(&child) {
        child_record.parent = this;
    }
}

extern "C" fn outline_remove_from_parent(this: Id, _: Sel) {
    let removed = {
        let mut table = outlines().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let parent = table.get(&this).map_or(0, |record| record.parent);
        let mut had_parent = false;
        if parent != 0 {
            if let Some(parent_record) = table.get_mut(&parent) {
                let before = parent_record.children.len();
                parent_record.children.retain(|&item| item != this);
                had_parent = parent_record.children.len() < before;
            }
        }
        if let Some(record) = table.get_mut(&this) {
            record.parent = 0;
        }
        had_parent
    };
    if removed {
        counted::release(this);
    }
}

extern "C" fn outline_label(this: Id, _: Sel) -> Id {
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| string::hand_out(&record.label))
}

extern "C" fn outline_set_label(this: Id, _: Sel, label: Id) {
    if let Some(record) = outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.label = string::get(label);
    }
}

extern "C" fn outline_is_open(this: Id, _: Sel) -> bool {
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|record| record.is_open)
}

extern "C" fn outline_set_is_open(this: Id, _: Sel, open: bool) {
    if let Some(record) = outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.is_open = open;
    }
}

extern "C" fn outline_destination(this: Id, _: Sel) -> Id {
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.destination)
}

extern "C" fn outline_set_destination(this: Id, _: Sel, destination: Id) {
    let old = outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
        .map(|record| {
            counted::keep(destination);
            std::mem::replace(&mut record.destination, destination)
        })
        .unwrap_or(0);
    counted::release(old);
}

extern "C" fn outline_action(this: Id, _: Sel) -> Id {
    outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.action)
}

extern "C" fn outline_set_action(this: Id, _: Sel, action: Id) {
    let old = outlines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
        .map(|record| {
            counted::keep(action);
            std::mem::replace(&mut record.action, action)
        })
        .unwrap_or(0);
    counted::release(old);
}

// ----- PDFDestination & PDFAction -----

pub(super) extern "C" fn destination_init(this: Id, _: Sel, page_object: Id, point: Point) -> Id {
    property_set(this, "pdfDestPage", page_object as u64);
    property_set(this, "pdfDestX", point.x.to_bits());
    property_set(this, "pdfDestY", point.y.to_bits());
    property_set(this, "pdfDestZoom", UNSPECIFIED_DESTINATION_VALUE.to_bits());
    this
}

extern "C" fn destination_page(this: Id, _: Sel) -> Id {
    property_get(this, "pdfDestPage").unwrap_or(0) as Id
}

extern "C" fn destination_point(this: Id, _: Sel) -> Point {
    let x = property_get(this, "pdfDestX").map_or(0.0, f64::from_bits);
    let y = property_get(this, "pdfDestY").map_or(0.0, f64::from_bits);
    Point { x, y }
}

extern "C" fn destination_zoom(this: Id, _: Sel) -> f64 {
    property_get(this, "pdfDestZoom").map_or(UNSPECIFIED_DESTINATION_VALUE, f64::from_bits)
}

extern "C" fn destination_set_zoom(this: Id, _: Sel, zoom: f64) {
    property_set(this, "pdfDestZoom", zoom.to_bits());
}

extern "C" fn destination_compare(this: Id, _: Sel, other: Id) -> isize {
    let left_y = destination_point(this, 0).y;
    let right_y = destination_point(other, 0).y;
    if left_y < right_y {
        1
    } else if left_y > right_y {
        -1
    } else {
        0
    }
}

extern "C" fn action_type(_this: Id, _: Sel) -> Id {
    string::hand_out("")
}

extern "C" fn action_type_goto(_this: Id, _: Sel) -> Id {
    string::hand_out("GoTo")
}

extern "C" fn action_type_remote(_this: Id, _: Sel) -> Id {
    string::hand_out("GoToR")
}

extern "C" fn action_type_url(_this: Id, _: Sel) -> Id {
    string::hand_out("URI")
}

extern "C" fn action_type_named(_this: Id, _: Sel) -> Id {
    string::hand_out("Named")
}

extern "C" fn action_type_reset(_this: Id, _: Sel) -> Id {
    string::hand_out("ResetForm")
}

extern "C" fn action_goto_init(this: Id, _: Sel, destination: Id) -> Id {
    property_set_object(this, "pdfActionDestination", destination);
    this
}

extern "C" fn action_goto_destination(this: Id, _: Sel) -> Id {
    property_get(this, "pdfActionDestination").unwrap_or(0) as Id
}

extern "C" fn action_goto_set_destination(this: Id, _: Sel, destination: Id) {
    property_set_object(this, "pdfActionDestination", destination);
}

extern "C" fn action_remote_init(this: Id, _: Sel, page_index: usize, point: Point, url: Id) -> Id {
    property_set(this, "pdfRemotePageIndex", page_index as u64);
    property_set(this, "pdfRemoteX", point.x.to_bits());
    property_set(this, "pdfRemoteY", point.y.to_bits());
    property_set_object(this, "pdfActionURL", url);
    this
}

extern "C" fn action_remote_page_index(this: Id, _: Sel) -> usize {
    property_get(this, "pdfRemotePageIndex").unwrap_or(0) as usize
}

extern "C" fn action_remote_set_page_index(this: Id, _: Sel, page_index: usize) {
    property_set(this, "pdfRemotePageIndex", page_index as u64);
}

extern "C" fn action_remote_point(this: Id, _: Sel) -> Point {
    let x = property_get(this, "pdfRemoteX").map_or(0.0, f64::from_bits);
    let y = property_get(this, "pdfRemoteY").map_or(0.0, f64::from_bits);
    Point { x, y }
}

extern "C" fn action_remote_set_point(this: Id, _: Sel, point: Point) {
    property_set(this, "pdfRemoteX", point.x.to_bits());
    property_set(this, "pdfRemoteY", point.y.to_bits());
}

extern "C" fn action_remote_url(this: Id, _: Sel) -> Id {
    property_get(this, "pdfActionURL").unwrap_or(0) as Id
}

extern "C" fn action_remote_set_url(this: Id, _: Sel, url: Id) {
    property_set_object(this, "pdfActionURL", url);
}

extern "C" fn action_url_init(this: Id, _: Sel, url: Id) -> Id {
    property_set_object(this, "pdfActionURL", url);
    this
}

extern "C" fn action_named_init(this: Id, _: Sel, name: isize) -> Id {
    property_set(this, "pdfActionNamed", name as u64);
    this
}

extern "C" fn action_named_name(this: Id, _: Sel) -> isize {
    property_get(this, "pdfActionNamed").unwrap_or(0) as isize
}

extern "C" fn action_named_set_name(this: Id, _: Sel, name: isize) {
    property_set(this, "pdfActionNamed", name as u64);
}

extern "C" fn action_reset_init(this: Id, _: Sel) -> Id {
    property_set(this, "pdfResetCleared", 1);
    this
}

extern "C" fn action_reset_fields(this: Id, _: Sel) -> Id {
    property_get(this, "pdfResetFields").unwrap_or(0) as Id
}

extern "C" fn action_reset_set_fields(this: Id, _: Sel, fields: Id) {
    property_set_object(this, "pdfResetFields", fields);
}

extern "C" fn action_reset_cleared(this: Id, _: Sel) -> bool {
    property_get(this, "pdfResetCleared").unwrap_or(1) != 0
}

extern "C" fn action_reset_set_cleared(this: Id, _: Sel, cleared: bool) {
    property_set(this, "pdfResetCleared", u64::from(cleared));
}
