//! Shared helpers, Objective-C messaging wrappers, and geometry types for UIKit controls.
//!
//! Used by sibling modules under `screens::controls`, plus `screens::{nib, pickers, storyboard,
//! views}`, `graphics::pictures`, and `services::{game_center, store_kit, unavailable}`.
//!
//! Uses `core_data::{run_loop, string}`, `graphics::{drawing, geometry}`, `screens::views`,
//! `shared::{counted, object, properties}`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: logging constants, `Insets` and property macros, public logging and
//! delegate/block dispatch helpers, and internal view/property/selector helpers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::run_loop::{post, Work};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::make_color;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::views::{screen_points, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Asks the stack view arranging `view`, if one does, to lay out again: its size may have changed.
pub(crate) fn relayout_holding_stack(view: Id) {
    if let Some(stack) = property_get(view, "stackedIn").filter(|&stack| stack != 0) {
        super::auto_layout::layout_changed(stack as Id);
        runtime::send(stack as Id, "setNeedsLayout", &[]);
    }
}

/// Maximum number of individual "not drawn yet" messages printed before summarizing.
const MAX_NOT_DRAWN_LOGS: usize = 60;
/// Instance size in bytes for `UIView` subclasses.
pub(super) const VIEW_INSTANCE_SIZE: usize = 16;
/// Instance size in bytes for plain `NSObject` subclasses.
pub(super) const OBJECT_INSTANCE_SIZE: usize = 8;

/// `UIEdgeInsets` layout padding around a view or button part.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Insets {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

/// Generates an Objective-C getter and setter storing an `Insets` value in the shared table.
macro_rules! insets_property {
    ($get:ident, $set:ident, $key:literal) => {
        insets_property!($get, $set, $key, |_this: $crate::apple_objects::runtime::Id| {});
    };
    ($get:ident, $set:ident, $key:literal, $then:expr) => {
        extern "C" fn $get(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
        ) -> $crate::apple::screens::controls::Insets {
            match $crate::apple::shared::properties::property_get(this, $key) {
                Some(pointer) => unsafe { *(pointer as *const $crate::apple::screens::controls::Insets) },
                None => $crate::apple::screens::controls::Insets::default(),
            }
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: $crate::apple::screens::controls::Insets,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, $crate::loader::symbols::leak(value) as u64);
            ($then)(this);
        }
    };
}
pub(super) use insets_property;

/// Generates an Objective-C getter and setter storing a two-float struct across two keys.
macro_rules! pair_property {
    ($get:ident, $set:ident, $kind:ident, $first:ident, $second:ident, $first_key:literal, $second_key:literal) => {
        extern "C" fn $get(this: $crate::apple_objects::runtime::Id, _: $crate::apple_objects::runtime::Sel) -> $kind {
            $kind {
                $first: $crate::apple::screens::controls::helpers::get_float(this, $first_key, 0.0),
                $second: $crate::apple::screens::controls::helpers::get_float(this, $second_key, 0.0),
            }
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: $kind,
        ) {
            $crate::apple::screens::controls::helpers::set_float(this, $first_key, value.$first);
            $crate::apple::screens::controls::helpers::set_float(this, $second_key, value.$second);
        }
    };
}
pub(super) use pair_property;

/// Logs something the game would see on screen that isn't drawn yet.
///
/// Prints the first 60 occurrences so games updating text every frame do not flood the log.
pub fn not_drawn(what: &str) {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    if count < MAX_NOT_DRAWN_LOGS {
        crate::log!("not drawn yet: {what}");
    } else if count == MAX_NOT_DRAWN_LOGS {
        crate::log!("not drawn yet: (more not logged)");
    }
}

/// Runs `work` later on the main run loop where UIKit invokes delegates.
pub fn later(work: impl FnOnce() + Send + 'static) {
    post(Work::Native(Box::new(work)));
}

/// The view controller that can present over the key window.
pub(super) fn presenter() -> Id {
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let window = runtime::send(application, "keyWindow", &[]);
    if window == 0 {
        return 0;
    }
    let mut controller = runtime::send(window, "rootViewController", &[]);
    while controller != 0 {
        let next = runtime::send(controller, "presentedViewController", &[]);
        if next == 0 {
            break;
        }
        controller = next;
    }
    controller
}

/// Sends a delegate message if `delegate` is non-nil and responds to `name`.
pub fn tell(delegate: Id, name: &str, arguments: &[usize]) -> Option<usize> {
    if delegate != 0 && runtime::responds(delegate, name) {
        Some(runtime::send(delegate, name, arguments))
    } else {
        None
    }
}

/// Calls an Objective-C block later on the main run loop with up to three pointer-sized arguments.
///
/// A block taking fewer parameters ignores the rest. Our copied block is released after it runs.
pub fn call_block_later(block: usize, arguments: [usize; 3]) {
    call_block_later_releasing(block, arguments, Vec::new());
}

/// As `call_block_later`, then lets go of `made`: objects created only to be passed to the block.
pub fn call_block_later_releasing(block: usize, arguments: [usize; 3], made: Vec<Id>) {
    let release_made = move || {
        for object in made {
            runtime::send(object, "release", &[]);
        }
    };
    if block == 0 {
        return release_made();
    }
    let block = block_copy(block as *mut _) as usize;
    later(move || {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, usize, usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, arguments[0], arguments[1], arguments[2]);
        block_release(block as *mut _);
        release_made();
    });
}

/// Reads an object identifier property, defaulting to nil (`0`).
pub(in crate::apple::screens) fn get_id(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

/// Reads an `f64` property stored as raw IEEE-754 bits, or `default` if unset.
pub(super) fn get_float(this: Id, key: &'static str, default: f64) -> f64 {
    property_get(this, key).map(f64::from_bits).unwrap_or(default)
}

/// Stores an `f64` property as raw IEEE-754 bits.
pub(super) fn set_float(this: Id, key: &'static str, value: f64) {
    property_set(this, key, value.to_bits());
}

/// Reads a boolean property, or `default` if unset.
pub(super) fn get_flag(this: Id, key: &'static str, default: bool) -> bool {
    property_get(this, key).map(|value| value != 0).unwrap_or(default)
}

/// Returns a fresh copy of an `NSString`, matching UIKit's `copy` string properties.
pub(super) fn copied(text: Id) -> Id {
    if text == 0 || !string::is_string(text) {
        text
    } else {
        string::make(&string::get(text))
    }
}

/// Sends a selector taking a `Rect` and returning an `Id`.
pub(super) fn call_rect(this: Id, name: &str, rect: Rect) -> Id {
    let selector = runtime::sel(name);
    match runtime::imp_for(this, selector) {
        Some(imp) => {
            let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(imp) };
            function(this, selector, rect)
        }
        None => 0,
    }
}

/// The end of our own `dealloc`: what `NSObject` does.
pub(in crate::apple::screens) fn object_dealloc(this: Id, selector: Sel) {
    let parent = runtime::class_named("NSObject");
    let up = runtime::lock().lookup(parent, selector);
    if let Some(up) = up {
        let up: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(up) };
        up(this, selector);
    }
}

/// Invokes `[super initWithFrame:]` starting lookup at `parent`.
pub(super) fn super_init_frame(this: Id, parent: &str, frame: Rect) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let parent = runtime::class_named(parent);
    let imp = lock().lookup(parent, selector).expect("UIView initWithFrame:");
    let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(imp) };
    function(this, selector, frame)
}

/// Allocates and initializes a view of `class` with `frame`.
pub(super) fn new_view(class: Class, frame: Rect) -> Id {
    let object = runtime::send(class, "alloc", &[]);
    call_rect(object, "initWithFrame:", frame)
}

/// Allocates and initializes a view of the named class with `frame`.
pub(in crate::apple::screens) fn new_view_named(class: &str, frame: Rect) -> Id {
    new_view(runtime::class_named(class), frame)
}

/// Whether what is in a view goes from right to left, as in Arabic.
pub(super) fn reads_leftwards(view: Id) -> bool {
    runtime::send(view, "effectiveUserInterfaceLayoutDirection", &[]) == 1
}

/// Allocates and initializes a plain Objective-C object of the named class.
pub(super) fn new_object(class: &str) -> Id {
    let object = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(object, "init", &[])
}

/// Returns the main screen bounds in points.
pub(super) fn screen_rect() -> Rect {
    let (w, h, _) = screen_points();
    Rect::new(0.0, 0.0, w, h)
}

/// How far tables and lists this wide keep their contents from the sides.
pub(super) fn side_room(width: f64) -> f64 {
    const NARROW: f64 = 320.0;
    if width > NARROW {
        20.0
    } else {
        16.0
    }
}

/// Reads a view's current frame rectangle.
pub(super) fn frame_of(view: Id) -> Rect {
    view_state(view).frame
}

/// Reports whether `object` is an instance of `name` or a subclass of it.
pub(super) fn class_is(object: Id, name: &str) -> bool {
    let class = runtime::class_named(name);
    object != 0 && class != 0 && {
        let runtime_table = lock();
        runtime_table.is_subclass(runtime_table.class_of(object), class)
    }
}

/// Extracts the Rust string from an `NSString`, or an empty string for nil.
pub(super) fn text_of(object: Id) -> String {
    if object == 0 {
        String::new()
    } else {
        string::get(object)
    }
}

/// Sends a method taking a `Point` through the receiver's dynamic implementation.
pub(super) fn send_point(view: Id, name: &str, point: Point) {
    let selector = runtime::sel(name);
    if let Some(imp) = runtime::imp_for(view, selector) {
        let function: extern "C" fn(Id, Sel, Point) = unsafe { std::mem::transmute(imp) };
        function(view, selector, point);
    }
}

/// Sends `-setFrame:` to `view` using its dynamic implementation.
pub(super) fn set_frame(view: Id, frame: Rect) {
    let selector = runtime::sel("setFrame:");
    if let Some(imp) = runtime::imp_for(view, selector) {
        let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(imp) };
        function(view, selector, frame);
    }
}

/// Creates a `UIColor` from RGBA components.
///
/// Each color is made once and kept, since rows and headings ask for theirs whenever they are laid out.
pub(crate) fn colored(rgba: [f64; 4]) -> Id {
    static MADE: Mutex<Option<HashMap<[u64; 4], Id>>> = Mutex::new(None);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *made
        .get_or_insert_with(HashMap::new)
        .entry(rgba.map(f64::to_bits))
        .or_insert_with(|| counted::retain(make_color(rgba)))
}

/// Sends a message with one `CGFloat` to `object`.
pub(super) fn set_float_of(object: Id, name: &str, value: f64) {
    crate::apple::graphics::layers::send_struct(object, name, value);
}

/// Defines a `UIView` subclass with standard view instance size.
pub(super) fn view_class(name: &str, parent: &str) -> Class {
    define_class(name, parent, VIEW_INSTANCE_SIZE)
}
