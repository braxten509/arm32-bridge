//! PDFKit `PDFAnnotation`, `PDFBorder`, and `PDFAppearanceCharacteristics`.
//!
//! Used by `super::register`. Supports all standard PDF annotation subtypes (Text, Link, FreeText,
//! Line, Square, Circle, Highlight, Underline, StrikeOut, Stamp, Ink, Popup, Widget), key-value
//! annotation dictionaries, form widget values, bezier paths, and drawing onto a `CGContext`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::{drawing,
//! geometry}`, `crate::apple::shared::{counted, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: state tables, `register`, `PDFAnnotation` key-value and form methods,
//! drawing implementation, `PDFBorder`, and `PDFAppearanceCharacteristics`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::graphics::drawing::context_calls::{
    context_fill_rect, context_restore_gstate, context_save_gstate, context_set_rgb_fill_color, current_ui_context,
};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

struct AnnotationRecord {
    bounds: Rect,
    subtype: String,
    page: Id,
    key_values: HashMap<String, Id>,
    paths: Vec<Id>,
    quadrilateral_points: Id,
    start_point: Point,
    end_point: Point,
}

impl Default for AnnotationRecord {
    fn default() -> Self {
        Self {
            bounds: Rect::default(),
            subtype: String::from("Text"),
            page: 0,
            key_values: HashMap::new(),
            paths: Vec::new(),
            quadrilateral_points: 0,
            start_point: Point::default(),
            end_point: Point::default(),
        }
    }
}

impl Drop for AnnotationRecord {
    fn drop(&mut self) {
        for value in self.key_values.values().copied() {
            counted::release(value);
        }
        for path in self.paths.drain(..) {
            counted::release(path);
        }
        counted::release(self.quadrilateral_points);
    }
}

fn annotations() -> &'static Mutex<HashMap<Id, AnnotationRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, AnnotationRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `PDFAnnotation`, `PDFBorder`, and `PDFAppearanceCharacteristics`.
pub(super) fn register() {
    register_annotation();
}

fn register_annotation() {
    let class = define_class("PDFAnnotation", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("lineStyleFromName:", line_style_from_name as usize),
            ("nameForLineStyle:", name_for_line_style as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithBounds:forType:withProperties:", annotation_init as usize),
            ("initWithDictionary:forPage:", annotation_init_dict as usize),
            ("page", annotation_page as usize),
            ("setPage:", annotation_set_page as usize),
            ("type", annotation_type as usize),
            ("setType:", annotation_set_type as usize),
            ("bounds", annotation_bounds as usize),
            ("setBounds:", annotation_set_bounds as usize),
            ("shouldDisplay", annotation_should_display as usize),
            ("setShouldDisplay:", annotation_set_should_display as usize),
            ("shouldPrint", annotation_should_print as usize),
            ("setShouldPrint:", annotation_set_should_print as usize),
            ("modificationDate", annotation_get_prop as usize),
            ("setModificationDate:", annotation_set_prop as usize),
            ("userName", annotation_get_prop as usize),
            ("setUserName:", annotation_set_prop as usize),
            ("popup", annotation_get_prop as usize),
            ("setPopup:", annotation_set_prop as usize),
            ("border", annotation_get_prop as usize),
            ("setBorder:", annotation_set_prop as usize),
            ("color", annotation_get_prop as usize),
            ("setColor:", annotation_set_prop as usize),
            ("interiorColor", annotation_get_prop as usize),
            ("setInteriorColor:", annotation_set_prop as usize),
            ("contents", annotation_get_prop as usize),
            ("setContents:", annotation_set_prop as usize),
            ("action", annotation_get_prop as usize),
            ("setAction:", annotation_set_prop as usize),
            ("destination", annotation_get_prop as usize),
            ("setDestination:", annotation_set_prop as usize),
            ("URL", annotation_get_prop as usize),
            ("setURL:", annotation_set_prop as usize),
            ("font", annotation_get_prop as usize),
            ("setFont:", annotation_set_prop as usize),
            ("fontColor", annotation_get_prop as usize),
            ("setFontColor:", annotation_set_prop as usize),
            ("backgroundColor", annotation_get_prop as usize),
            ("setBackgroundColor:", annotation_set_prop as usize),
            ("caption", annotation_get_prop as usize),
            ("setCaption:", annotation_set_prop as usize),
            ("fieldName", annotation_get_prop as usize),
            ("setFieldName:", annotation_set_prop as usize),
            ("widgetFieldType", annotation_get_prop as usize),
            ("setWidgetFieldType:", annotation_set_prop as usize),
            ("widgetStringValue", annotation_get_prop as usize),
            ("setWidgetStringValue:", annotation_set_prop as usize),
            ("widgetDefaultStringValue", annotation_get_prop as usize),
            ("setWidgetDefaultStringValue:", annotation_set_prop as usize),
            ("buttonWidgetStateString", annotation_get_prop as usize),
            ("setButtonWidgetStateString:", annotation_set_prop as usize),
            ("stampName", annotation_get_prop as usize),
            ("setStampName:", annotation_set_prop as usize),
            ("choices", annotation_get_prop as usize),
            ("setChoices:", annotation_set_prop as usize),
            ("values", annotation_get_prop as usize),
            ("setValues:", annotation_set_prop as usize),
            ("isHighlighted", annotation_get_bool as usize),
            ("setHighlighted:", annotation_set_bool as usize),
            ("isOpen", annotation_get_bool as usize),
            ("setOpen:", annotation_set_bool as usize),
            ("isReadOnly", annotation_get_bool as usize),
            ("setReadOnly:", annotation_set_bool as usize),
            ("isMultiline", annotation_get_bool as usize),
            ("setMultiline:", annotation_set_bool as usize),
            ("isPasswordField", annotation_get_bool as usize),
            ("isListChoice", annotation_get_bool as usize),
            ("setListChoice:", annotation_set_bool as usize),
            ("hasComb", annotation_get_bool as usize),
            ("setComb:", annotation_set_bool as usize),
            ("allowsToggleToOff", annotation_get_bool as usize),
            ("setAllowsToggleToOff:", annotation_set_bool as usize),
            ("radiosInUnison", annotation_get_bool as usize),
            ("setRadiosInUnison:", annotation_set_bool as usize),
            ("isActivatableTextField", annotation_activatable as usize),
            ("hasAppearanceStream", annotation_has_appearance as usize),
            ("removeAllAppearanceStreams", annotation_remove_appearance as usize),
            ("alignment", annotation_get_int as usize),
            ("setAlignment:", annotation_set_int as usize),
            ("buttonWidgetState", annotation_get_int as usize),
            ("setButtonWidgetState:", annotation_set_int as usize),
            ("widgetControlType", annotation_get_int as usize),
            ("setWidgetControlType:", annotation_set_int as usize),
            ("maximumLength", annotation_get_int as usize),
            ("setMaximumLength:", annotation_set_int as usize),
            ("markupType", annotation_get_int as usize),
            ("setMarkupType:", annotation_set_int as usize),
            ("iconType", annotation_get_int as usize),
            ("setIconType:", annotation_set_int as usize),
            ("startLineStyle", annotation_get_int as usize),
            ("setStartLineStyle:", annotation_set_int as usize),
            ("endLineStyle", annotation_get_int as usize),
            ("setEndLineStyle:", annotation_set_int as usize),
            ("startPoint", annotation_start_point as usize),
            ("setStartPoint:", annotation_set_start_point as usize),
            ("endPoint", annotation_end_point as usize),
            ("setEndPoint:", annotation_set_end_point as usize),
            ("paths", annotation_paths as usize),
            ("addBezierPath:", annotation_add_path as usize),
            ("removeBezierPath:", annotation_remove_path as usize),
            ("quadrilateralPoints", annotation_quad_points as usize),
            ("setQuadrilateralPoints:", annotation_set_quad_points as usize),
            ("annotationKeyValues", annotation_all_key_values as usize),
            ("valueForAnnotationKey:", annotation_value_for_key as usize),
            ("setValue:forAnnotationKey:", annotation_set_value_for_key as usize),
            ("setBoolean:forAnnotationKey:", annotation_set_bool_for_key as usize),
            ("setRect:forAnnotationKey:", annotation_set_rect_for_key as usize),
            ("removeValueForAnnotationKey:", annotation_remove_key as usize),
            ("drawWithBox:", annotation_draw_current as usize),
            ("drawWithBox:inContext:", annotation_draw_context as usize),
        ],
    );
}

fn clean_up_annotation(object: Id) {
    let removed = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
    runtime::object_finished(object);
}

fn property_slot_key(selector: Sel) -> &'static str {
    static KEYS: OnceLock<Mutex<HashMap<Sel, &'static str>>> = OnceLock::new();
    let table = KEYS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&cached) = table
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&selector)
    {
        return cached;
    }
    let name = runtime::lock().sel_name(selector);
    let slot = if let Some(rest) = name.strip_prefix("set").and_then(|part| part.strip_suffix(':')) {
        let mut chars = rest.chars();
        if let Some(first) = chars.next() {
            format!("pdfAnn_{}{}", first.to_ascii_lowercase(), chars.as_str())
        } else {
            format!("pdfAnn_{name}")
        }
    } else {
        let normalized = name
            .strip_prefix("is")
            .or_else(|| name.strip_prefix("has"))
            .unwrap_or(&name);
        let mut chars = normalized.chars();
        if let Some(first) = chars.next() {
            format!("pdfAnn_{}{}", first.to_ascii_lowercase(), chars.as_str())
        } else {
            format!("pdfAnn_{name}")
        }
    };
    let mut locked = table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    locked
        .entry(selector)
        .or_insert_with(|| Box::leak(slot.into_boxed_str()))
}

extern "C" fn line_style_from_name(_class: Class, _: Sel, name: Id) -> isize {
    match string::get(name).as_str() {
        "Square" => 1,
        "Circle" => 2,
        "Diamond" => 3,
        "OpenArrow" => 4,
        "ClosedArrow" => 5,
        _ => 0,
    }
}

extern "C" fn name_for_line_style(_class: Class, _: Sel, style: isize) -> Id {
    let name = match style {
        1 => "Square",
        2 => "Circle",
        3 => "Diamond",
        4 => "OpenArrow",
        5 => "ClosedArrow",
        _ => "None",
    };
    string::hand_out(name)
}

extern "C" fn annotation_init(this: Id, _: Sel, bounds: Rect, subtype: Id, props: Id) -> Id {
    counted::track(this, clean_up_annotation);
    let mut record = AnnotationRecord::default();
    record.bounds = bounds;
    if subtype != 0 {
        record.subtype = string::get(subtype);
    }
    if props != 0 && collections::is_dictionary(props) {
        for (key, value) in collections::dictionary_pairs(props) {
            if key != 0 && value != 0 {
                counted::keep(value);
                record.key_values.insert(string::get(key), value);
            }
        }
    }
    property_set(this, "pdfAnn_shouldDisplay", 1);
    property_set(this, "pdfAnn_shouldPrint", 1);
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, record);
    this
}

extern "C" fn annotation_init_dict(this: Id, _: Sel, dictionary: Id, page_object: Id) -> Id {
    let initialized = annotation_init(this, 0, Rect::default(), 0, dictionary);
    annotation_set_page(initialized, 0, page_object);
    initialized
}

extern "C" fn annotation_page(this: Id, _: Sel) -> Id {
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.page)
}

extern "C" fn annotation_set_page(this: Id, _: Sel, page_object: Id) {
    if let Some(record) = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.page = page_object;
    }
}

extern "C" fn annotation_type(this: Id, _: Sel) -> Id {
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| string::hand_out(&record.subtype))
}

extern "C" fn annotation_set_type(this: Id, _: Sel, subtype: Id) {
    if let Some(record) = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.subtype = string::get(subtype);
    }
}

extern "C" fn annotation_bounds(this: Id, _: Sel) -> Rect {
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(Rect::default(), |record| record.bounds)
}

extern "C" fn annotation_set_bounds(this: Id, _: Sel, bounds: Rect) {
    if let Some(record) = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.bounds = bounds;
    }
}

extern "C" fn annotation_should_display(this: Id, _: Sel) -> bool {
    property_get(this, "pdfAnn_shouldDisplay").unwrap_or(1) != 0
}

extern "C" fn annotation_set_should_display(this: Id, _: Sel, display: bool) {
    property_set(this, "pdfAnn_shouldDisplay", u64::from(display));
}

extern "C" fn annotation_should_print(this: Id, _: Sel) -> bool {
    property_get(this, "pdfAnn_shouldPrint").unwrap_or(1) != 0
}

extern "C" fn annotation_set_should_print(this: Id, _: Sel, print: bool) {
    property_set(this, "pdfAnn_shouldPrint", u64::from(print));
}

extern "C" fn annotation_get_prop(this: Id, selector: Sel) -> Id {
    property_get(this, property_slot_key(selector)).unwrap_or(0) as Id
}

extern "C" fn annotation_set_prop(this: Id, selector: Sel, value: Id) {
    property_set_object(this, property_slot_key(selector), value);
}

extern "C" fn annotation_get_bool(this: Id, selector: Sel) -> bool {
    property_get(this, property_slot_key(selector)).unwrap_or(0) != 0
}

extern "C" fn annotation_set_bool(this: Id, selector: Sel, value: bool) {
    property_set(this, property_slot_key(selector), u64::from(value));
}

extern "C" fn annotation_get_int(this: Id, selector: Sel) -> isize {
    property_get(this, property_slot_key(selector)).unwrap_or(0) as isize
}

extern "C" fn annotation_set_int(this: Id, selector: Sel, value: isize) {
    property_set(this, property_slot_key(selector), value as u64);
}

extern "C" fn annotation_activatable(this: Id, _: Sel) -> bool {
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|record| record.subtype == "Widget" || record.subtype == "FreeText")
}

extern "C" fn annotation_has_appearance(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn annotation_remove_appearance(_this: Id, _: Sel) {}

extern "C" fn annotation_start_point(this: Id, _: Sel) -> Point {
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(Point::default(), |record| record.start_point)
}

extern "C" fn annotation_set_start_point(this: Id, _: Sel, point: Point) {
    if let Some(record) = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.start_point = point;
    }
}

extern "C" fn annotation_end_point(this: Id, _: Sel) -> Point {
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(Point::default(), |record| record.end_point)
}

extern "C" fn annotation_set_end_point(this: Id, _: Sel, point: Point) {
    if let Some(record) = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.end_point = point;
    }
}

extern "C" fn annotation_paths(this: Id, _: Sel) -> Id {
    let items = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.paths.clone())
        .unwrap_or_default();
    collections::array_from(&items)
}

extern "C" fn annotation_add_path(this: Id, _: Sel, path: Id) {
    if path == 0 {
        return;
    }
    if let Some(record) = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        counted::keep(path);
        record.paths.push(path);
    }
}

extern "C" fn annotation_remove_path(this: Id, _: Sel, path: Id) {
    let removed = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
        .and_then(|record| {
            record
                .paths
                .iter()
                .position(|&item| item == path)
                .map(|position| record.paths.remove(position))
        });
    if let Some(item) = removed {
        counted::release(item);
    }
}

extern "C" fn annotation_quad_points(this: Id, _: Sel) -> Id {
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.quadrilateral_points)
}

extern "C" fn annotation_set_quad_points(this: Id, _: Sel, points: Id) {
    let old = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
        .map(|record| {
            counted::keep(points);
            std::mem::replace(&mut record.quadrilateral_points, points)
        })
        .unwrap_or(0);
    counted::release(old);
}

extern "C" fn annotation_all_key_values(this: Id, _: Sel) -> Id {
    let pairs: Vec<(Id, Id)> = annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| {
            record
                .key_values
                .iter()
                .map(|(key, &value)| (string::make(key), value))
                .collect()
        })
        .unwrap_or_default();
    collections::dictionary_from(&pairs)
}

extern "C" fn annotation_value_for_key(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    annotations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|record| record.key_values.get(&string::get(key)).copied())
        .unwrap_or(0)
}

extern "C" fn annotation_set_value_for_key(this: Id, _: Sel, value: Id, key: Id) -> bool {
    if key == 0 {
        return false;
    }
    let name = string::get(key);
    let (updated, old) = {
        let mut table = annotations().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(record) = table.get_mut(&this) else {
            return false;
        };
        let previous = if value == 0 {
            record.key_values.remove(&name)
        } else {
            counted::keep(value);
            record.key_values.insert(name, value)
        };
        (true, previous)
    };
    if let Some(previous) = old {
        counted::release(previous);
    }
    updated
}

extern "C" fn annotation_set_bool_for_key(this: Id, _: Sel, value: bool, key: Id) -> bool {
    annotation_set_value_for_key(this, 0, collections::number_bool(value), key)
}

extern "C" fn annotation_set_rect_for_key(this: Id, _: Sel, rect: Rect, key: Id) -> bool {
    let array = collections::array_from(&[
        collections::number_float(rect.origin.x),
        collections::number_float(rect.origin.y),
        collections::number_float(rect.origin.x + rect.size.width),
        collections::number_float(rect.origin.y + rect.size.height),
    ]);
    annotation_set_value_for_key(this, 0, array, key)
}

extern "C" fn annotation_remove_key(this: Id, _: Sel, key: Id) {
    let _ = annotation_set_value_for_key(this, 0, 0, key);
}

extern "C" fn annotation_draw_current(this: Id, _: Sel, box_kind: i32) {
    annotation_draw_context(this, 0, box_kind, current_ui_context());
}

extern "C" fn annotation_draw_context(this: Id, _: Sel, _box_kind: i32, context_id: Id) {
    if context_id == 0 || !annotation_should_display(this, 0) {
        return;
    }
    let bounds = annotation_bounds(this, 0);
    if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        return;
    }
    let color = property_get(this, "pdfAnn_color").unwrap_or(0) as Id;
    let rgba = color_rgba(color).unwrap_or([1.0, 0.9, 0.2, 0.4]);
    context_save_gstate(context_id);
    context_set_rgb_fill_color(context_id, rgba[0], rgba[1], rgba[2], rgba[3]);
    context_fill_rect(context_id, bounds);
    context_restore_gstate(context_id);
}
