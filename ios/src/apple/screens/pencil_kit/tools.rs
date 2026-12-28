//! PencilKit inks, tools, tool picker items, canvas view, and responder state.
//!
//! Used by `super::register`. Uses `core_data::{collections, string}`, `graphics::geometry`,
//! `shared::{counted, described, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `CLASSES` table (`PKInk`, `PKTool`, `PKInkingTool`, `PKEraserTool`,
//! `PKLassoTool`, `PKResponderState`, `PKToolPicker*`, `PKCanvasView`), `register`, width/color
//! helpers, tool picker observers, and `UIResponder.pencilKitResponderState`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::tool_tables::CLASSES;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::described::describe;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

struct WeakSlot {
    slot: Box<Id>,
}

impl WeakSlot {
    fn new(object: Id) -> Self {
        let mut slot = Box::new(0usize);
        counted::store_weak(&mut *slot, object);
        Self { slot }
    }

    fn load_retained(&self) -> Id {
        counted::load_weak_retained(&*self.slot)
    }

    fn clear(&mut self) {
        counted::store_weak(&mut *self.slot, 0);
    }
}

impl Drop for WeakSlot {
    fn drop(&mut self) {
        self.clear();
    }
}

fn picker_observers() -> &'static Mutex<HashMap<Id, Vec<WeakSlot>>> {
    static STORE: OnceLock<Mutex<HashMap<Id, Vec<WeakSlot>>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers PencilKit tools, tool picker, canvas view, and `UIResponder.pencilKitResponderState`.
pub(super) fn register() {
    describe(CLASSES);
    wire_inking_tool();
    wire_eraser_tool();
    wire_picker_items();
    wire_tool_picker();
    wire_canvas_and_responder();
}

fn wire_inking_tool() {
    let class = runtime::class_named("PKInkingTool");
    class_methods(
        class,
        &[
            ("defaultWidthForInkType:", inking_default_width as usize),
            ("minimumWidthForInkType:", inking_minimum_width as usize),
            ("maximumWidthForInkType:", inking_maximum_width as usize),
            ("convertColor:fromUserInterfaceStyle:to:", inking_convert_color as usize),
            ("invertColor:", inking_invert_color as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithInk:width:", inking_init_ink_width as usize),
            ("initWithInkType:color:", inking_init_type_color as usize),
            ("initWithInkType:color:width:", inking_init_type_color_width as usize),
            (
                "initWithInkType:color:width:azimuth:",
                inking_init_type_color_width_azimuth as usize,
            ),
        ],
    );
}

fn wire_eraser_tool() {
    let class = runtime::class_named("PKEraserTool");
    class_methods(
        class,
        &[
            ("defaultWidthForEraserType:", eraser_default_width as usize),
            ("minimumWidthForEraserType:", eraser_minimum_width as usize),
            ("maximumWidthForEraserType:", eraser_maximum_width as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithEraserType:", eraser_init as usize),
            ("initWithEraserType:width:", eraser_init_width as usize),
        ],
    );
}

fn wire_picker_items() {
    let inking = runtime::class_named("PKToolPickerInkingItem");
    methods(
        inking,
        &[
            ("initWithInkType:", picker_inking_init_type as usize),
            ("initWithInkType:color:", picker_inking_init_color as usize),
            ("initWithInkType:width:", picker_inking_init_width as usize),
            ("initWithInkType:color:width:", picker_inking_init_color_width as usize),
            (
                "initWithInkType:color:width:identifier:",
                picker_inking_init_identifier as usize,
            ),
            (
                "initWithInkType:color:width:azimuth:identifier:",
                picker_inking_init_full as usize,
            ),
        ],
    );
    let eraser = runtime::class_named("PKToolPickerEraserItem");
    methods(
        eraser,
        &[
            ("initWithEraserType:", picker_eraser_init as usize),
            ("initWithEraserType:width:", picker_eraser_init_width as usize),
        ],
    );
    let lasso = runtime::class_named("PKToolPickerLassoItem");
    methods(lasso, &[("init", picker_lasso_init as usize)]);
}

fn wire_tool_picker() {
    let picker = runtime::class_named("PKToolPicker");
    methods(
        picker,
        &[
            ("init", picker_init as usize),
            ("initWithToolItems:", picker_init_items as usize),
            ("addObserver:", picker_add_observer as usize),
            ("removeObserver:", picker_remove_observer as usize),
            ("setVisible:forFirstResponder:", picker_set_visible as usize),
            ("frameObscuredInView:", picker_frame_obscured as usize),
            ("dealloc", picker_dealloc as usize),
        ],
    );
}

fn wire_canvas_and_responder() {
    let canvas = runtime::class_named("PKCanvasView");
    methods(
        canvas,
        &[
            ("init", canvas_init as usize),
            ("initWithFrame:", canvas_init_frame as usize),
        ],
    );
    let responder = runtime::class_named("UIResponder");
    if responder != 0 {
        methods(
            responder,
            &[("pencilKitResponderState", responder_pencil_state as usize)],
        );
    }
}

fn width_for_ink(ink_type: Id) -> (f64, f64, f64, bool) {
    let name = if ink_type != 0 {
        string::get(ink_type)
    } else {
        String::new()
    };
    match name.as_str() {
        "com.apple.ink.pencil" => (2.4, 2.4, 16.0, true),
        "com.apple.ink.marker" => (20.625, 7.5, 60.0, true),
        "com.apple.ink.monoline" => (0.5, 0.5, 4.0, false),
        "com.apple.ink.fountainpen" => (4.0, 1.5, 14.0, false),
        "com.apple.ink.watercolor" => (40.0, 10.0, 80.0, false),
        "com.apple.ink.crayon" => (30.0, 10.0, 50.0, false),
        _ => (2.6799, 0.8782, 25.6593, true),
    }
}

extern "C" fn inking_default_width(_: Class, _: Sel, ink_type: Id) -> f64 {
    width_for_ink(ink_type).0
}
extern "C" fn inking_minimum_width(_: Class, _: Sel, ink_type: Id) -> f64 {
    width_for_ink(ink_type).1
}
extern "C" fn inking_maximum_width(_: Class, _: Sel, ink_type: Id) -> f64 {
    width_for_ink(ink_type).2
}
extern "C" fn inking_convert_color(_: Class, _: Sel, color: Id, _from: isize, _to: isize) -> Id {
    color
}
extern "C" fn inking_invert_color(_: Class, _: Sel, color: Id) -> Id {
    color
}

fn fill_inking(this: Id, ink_type: Id, color: Id, width: f64, azimuth: f64) -> Id {
    let effective_type = if ink_type != 0 {
        ink_type
    } else {
        counted::autorelease(string::make("com.apple.ink.pen"))
    };
    let (default_width, min_width, max_width, clamp_width) = width_for_ink(effective_type);
    let safe_width = if width.is_finite() { width } else { default_width };
    let effective_width = if clamp_width {
        safe_width.max(min_width).min(max_width)
    } else {
        safe_width
    };
    let ink = counted::autorelease(runtime::alloc_instance(runtime::class_named("PKInk")));
    property_set_object(ink, "inkType", effective_type);
    property_set_object(ink, "color", color);
    property_set_object(this, "ink", ink);
    property_set_object(this, "inkType", effective_type);
    property_set_object(this, "color", color);
    property_set(this, "width", effective_width.to_bits());
    property_set(this, "azimuth", azimuth.to_bits());
    this
}

extern "C" fn inking_init_ink_width(this: Id, _: Sel, ink: Id, width: f64) -> Id {
    let ink_type = if ink != 0 {
        property_get(ink, "inkType").unwrap_or(0) as Id
    } else {
        0
    };
    let color = if ink != 0 {
        property_get(ink, "color").unwrap_or(0) as Id
    } else {
        0
    };
    fill_inking(this, ink_type, color, width, 0.0)
}

extern "C" fn inking_init_type_color(this: Id, _: Sel, ink_type: Id, color: Id) -> Id {
    fill_inking(this, ink_type, color, width_for_ink(ink_type).0, 0.0)
}

extern "C" fn inking_init_type_color_width(this: Id, _: Sel, ink_type: Id, color: Id, width: f64) -> Id {
    fill_inking(this, ink_type, color, width, 0.0)
}

extern "C" fn inking_init_type_color_width_azimuth(
    this: Id,
    _: Sel,
    ink_type: Id,
    color: Id,
    width: f64,
    azimuth: f64,
) -> Id {
    fill_inking(this, ink_type, color, width, azimuth)
}

const BITMAP_ERASER_STOPS: [f64; 5] = [8.0, 16.4, 32.0, 64.0, 128.0];
const FIXED_BITMAP_ERASER_DEFAULT: f64 = 16.4;
const FIXED_BITMAP_ERASER_MIN: f64 = 2.45;
const FIXED_BITMAP_ERASER_MAX: f64 = 148.55;

fn snap_bitmap_eraser_width(width: f64) -> f64 {
    if !width.is_finite() || width <= 0.0 {
        return 0.0;
    }
    BITMAP_ERASER_STOPS
        .iter()
        .copied()
        .min_by(|left, right| (left - width).abs().total_cmp(&(right - width).abs()))
        .unwrap_or(FIXED_BITMAP_ERASER_DEFAULT)
}

extern "C" fn eraser_default_width(_: Class, _: Sel, kind: isize) -> f64 {
    if kind == 2 {
        FIXED_BITMAP_ERASER_DEFAULT
    } else {
        0.0
    }
}

extern "C" fn eraser_minimum_width(_: Class, _: Sel, kind: isize) -> f64 {
    if kind == 2 {
        FIXED_BITMAP_ERASER_MIN
    } else {
        0.0
    }
}

extern "C" fn eraser_maximum_width(_: Class, _: Sel, kind: isize) -> f64 {
    if kind == 2 {
        FIXED_BITMAP_ERASER_MAX
    } else {
        0.0
    }
}

extern "C" fn eraser_init(this: Id, _: Sel, kind: isize) -> Id {
    property_set(this, "eraserType", kind as u64);
    let default_width = eraser_default_width(0, 0, kind);
    property_set(this, "width", default_width.to_bits());
    this
}

extern "C" fn eraser_init_width(this: Id, _: Sel, kind: isize, width: f64) -> Id {
    property_set(this, "eraserType", kind as u64);
    let effective_width = match kind {
        0 => 0.0,
        1 => snap_bitmap_eraser_width(width),
        2 => {
            if width.is_finite() && width > 0.0 {
                width.clamp(FIXED_BITMAP_ERASER_MIN, FIXED_BITMAP_ERASER_MAX)
            } else {
                FIXED_BITMAP_ERASER_DEFAULT
            }
        }
        _ => {
            if width.is_finite() && width >= 0.0 {
                width
            } else {
                0.0
            }
        }
    };
    property_set(this, "width", effective_width.to_bits());
    this
}

fn fill_picker_inking(this: Id, ink_type: Id, color: Id, width: f64, azimuth: f64, identifier: Id) -> Id {
    let tool = counted::autorelease(fill_inking(
        runtime::alloc_instance(runtime::class_named("PKInkingTool")),
        ink_type,
        color,
        width,
        azimuth,
    ));
    property_set_object(this, "inkingTool", tool);
    property_set_object(this, "tool", tool);
    if identifier != 0 {
        property_set_object(this, "identifier", identifier);
    }
    this
}

extern "C" fn picker_inking_init_type(this: Id, _: Sel, ink_type: Id) -> Id {
    fill_picker_inking(this, ink_type, 0, width_for_ink(ink_type).0, 0.0, 0)
}
extern "C" fn picker_inking_init_color(this: Id, _: Sel, ink_type: Id, color: Id) -> Id {
    fill_picker_inking(this, ink_type, color, width_for_ink(ink_type).0, 0.0, 0)
}
extern "C" fn picker_inking_init_width(this: Id, _: Sel, ink_type: Id, width: f64) -> Id {
    fill_picker_inking(this, ink_type, 0, width, 0.0, 0)
}
extern "C" fn picker_inking_init_color_width(this: Id, _: Sel, ink_type: Id, color: Id, width: f64) -> Id {
    fill_picker_inking(this, ink_type, color, width, 0.0, 0)
}
extern "C" fn picker_inking_init_identifier(
    this: Id,
    _: Sel,
    ink_type: Id,
    color: Id,
    width: f64,
    identifier: Id,
) -> Id {
    fill_picker_inking(this, ink_type, color, width, 0.0, identifier)
}
extern "C" fn picker_inking_init_full(
    this: Id,
    _: Sel,
    ink_type: Id,
    color: Id,
    width: f64,
    azimuth: f64,
    identifier: Id,
) -> Id {
    fill_picker_inking(this, ink_type, color, width, azimuth, identifier)
}

extern "C" fn picker_eraser_init(this: Id, _: Sel, kind: isize) -> Id {
    picker_eraser_init_width(this, 0, kind, 16.0)
}

extern "C" fn picker_eraser_init_width(this: Id, _: Sel, kind: isize, width: f64) -> Id {
    let tool = counted::autorelease(eraser_init_width(
        runtime::alloc_instance(runtime::class_named("PKEraserTool")),
        0,
        kind,
        width,
    ));
    property_set_object(this, "eraserTool", tool);
    property_set_object(this, "tool", tool);
    this
}

extern "C" fn picker_lasso_init(this: Id, _: Sel) -> Id {
    let tool = counted::autorelease(runtime::alloc_instance(runtime::class_named("PKLassoTool")));
    property_set_object(this, "lassoTool", tool);
    property_set_object(this, "tool", tool);
    this
}

extern "C" fn picker_init(this: Id, _: Sel) -> Id {
    let empty = counted::autorelease(collections::array_from(&[]));
    property_set_object(this, "toolItems", empty);
    property_set_object(this, "defaultToolItems", empty);
    let default_tool = counted::autorelease(fill_inking(
        runtime::alloc_instance(runtime::class_named("PKInkingTool")),
        0,
        0,
        5.0,
        0.0,
    ));
    property_set_object(this, "selectedTool", default_tool);
    this
}

extern "C" fn picker_init_items(this: Id, _: Sel, items: Id) -> Id {
    picker_init(this, 0);
    property_set_object(this, "toolItems", items);
    if let Some(&first) = collections::array_items(items).first() {
        property_set_object(this, "selectedToolItem", first);
        let tool = property_get(first, "tool").unwrap_or(0) as Id;
        if tool != 0 {
            property_set_object(this, "selectedTool", tool);
        }
    }
    this
}

extern "C" fn picker_add_observer(this: Id, _: Sel, observer: Id) {
    if observer == 0 {
        return;
    }
    let mut store = picker_observers().lock().unwrap();
    let list = store.entry(this).or_default();
    let mut exists = false;
    list.retain(|entry| {
        let live = entry.load_retained();
        if live == 0 {
            false
        } else {
            if live == observer {
                exists = true;
            }
            counted::release(live);
            true
        }
    });
    if !exists {
        list.push(WeakSlot::new(observer));
    }
}

extern "C" fn picker_remove_observer(this: Id, _: Sel, observer: Id) {
    let mut store = picker_observers().lock().unwrap();
    if let Some(list) = store.get_mut(&this) {
        list.retain(|entry| {
            let live = entry.load_retained();
            if live == 0 {
                false
            } else {
                let keep = live != observer;
                counted::release(live);
                keep
            }
        });
    }
}

extern "C" fn picker_dealloc(this: Id, _: Sel) {
    let removed = picker_observers().lock().unwrap().remove(&this);
    drop(removed);
    let selector = runtime::sel("dealloc");
    let base_class = runtime::class_named("NSObject");
    let implementation = {
        let mut state = runtime::lock();
        state.lookup(base_class, selector)
    };
    if let Some(function) = implementation {
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(function) };
        dealloc(this, selector);
    }
}

extern "C" fn picker_set_visible(this: Id, _: Sel, visible: bool, _responder: Id) {
    property_set(this, "isVisible", visible as u64);
    let live_observers: Vec<Id> = {
        let mut store = picker_observers().lock().unwrap();
        let mut live = Vec::new();
        if let Some(list) = store.get_mut(&this) {
            list.retain(|entry| {
                let retained = entry.load_retained();
                if retained == 0 {
                    false
                } else {
                    live.push(retained);
                    true
                }
            });
        }
        live
    };
    for observer in live_observers {
        if runtime::responds(observer, "toolPickerVisibilityDidChange:") {
            runtime::send(observer, "toolPickerVisibilityDidChange:", &[this]);
        }
        counted::release(observer);
    }
}

extern "C" fn picker_frame_obscured(_: Id, _: Sel, _view: Id) -> Rect {
    Rect {
        origin: Point { x: 0.0, y: 0.0 },
        size: Size {
            width: 0.0,
            height: 0.0,
        },
    }
}

extern "C" fn canvas_init(this: Id, _: Sel) -> Id {
    let drawing = counted::autorelease(runtime::send(
        runtime::alloc_instance(runtime::class_named("PKDrawing")),
        "init",
        &[],
    ));
    let tool = counted::autorelease(fill_inking(
        runtime::alloc_instance(runtime::class_named("PKInkingTool")),
        0,
        0,
        5.0,
        0.0,
    ));
    property_set_object(this, "drawing", drawing);
    property_set_object(this, "tool", tool);
    property_set_object(
        this,
        "selectedStrokeIDs",
        counted::autorelease(crate::apple::services::extras::set_from(&[])),
    );
    this
}

extern "C" fn canvas_init_frame(this: Id, _: Sel, frame: Rect) -> Id {
    property_set(this, "frameX", frame.origin.x.to_bits());
    property_set(this, "frameY", frame.origin.y.to_bits());
    property_set(this, "frameW", frame.size.width.to_bits());
    property_set(this, "frameH", frame.size.height.to_bits());
    canvas_init(this, 0)
}

extern "C" fn responder_pencil_state(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "pkResponderState").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let state = counted::autorelease(runtime::alloc_instance(runtime::class_named("PKResponderState")));
    property_set_object(this, "pkResponderState", state);
    state
}
