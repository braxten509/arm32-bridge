//! Retained Objective-C blocks, protocol attachment, color helpers, and typed message senders.
//!
//! Used across every `sprite_kit` submodule to invoke Objective-C blocks and ABI-typed methods
//! without holding any internal mutex, attach `NSCopying`/`NSCoding` protocols, and read `UIColor`.
//!
//! Uses `crate::apple::graphics::{drawing, geometry}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: `RetainedBlock` and `RetainedObject`, protocol helpers, typed Objective-C message
//! dispatch helpers, and `UIColor` conversion helpers.

use std::ffi::CString;
use std::sync::{Arc, OnceLock};

use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Heap-copied Objective-C block released automatically when the last Rust reference drops.
pub(super) struct RetainedBlock {
    pointer: usize,
}

unsafe impl Send for RetainedBlock {}
unsafe impl Sync for RetainedBlock {}

impl RetainedBlock {
    /// Copies a stack or heap Objective-C block pointer into an `Arc<RetainedBlock>`.
    pub(super) fn capture(raw_block: usize) -> Option<Arc<RetainedBlock>> {
        if raw_block == 0 {
            return None;
        }
        let copied = block_copy(raw_block as *mut BlockHeader) as usize;
        if copied == 0 {
            return None;
        }
        Some(Arc::new(RetainedBlock { pointer: copied }))
    }

    /// Returns the copied Objective-C block pointer.
    pub(super) fn raw(&self) -> usize {
        self.pointer
    }

    /// Invokes a zero-argument `void (^)(void)` Objective-C block.
    pub(super) fn call_void(&self) {
        let invoke = unsafe { (*(self.pointer as *const BlockHeader)).invoke };
        if invoke != 0 {
            let function: extern "C" fn(usize) = unsafe { std::mem::transmute(invoke) };
            function(self.pointer);
        }
    }

    /// Invokes a SpriteKit timing function `float (^)(float)`.
    pub(super) fn call_timing(&self, progress: f32) -> f32 {
        let invoke = unsafe { (*(self.pointer as *const BlockHeader)).invoke };
        if invoke != 0 {
            let function: extern "C" fn(usize, f32) -> f32 = unsafe { std::mem::transmute(invoke) };
            function(self.pointer, progress)
        } else {
            progress
        }
    }

    /// Invokes `void (^)(void *pixels, size_t length)`.
    pub(super) fn call_with_pixels(&self, pixels: &mut [u8]) {
        let invoke = unsafe { (*(self.pointer as *const BlockHeader)).invoke };
        if invoke != 0 {
            let function: extern "C" fn(usize, *mut u8, usize) = unsafe { std::mem::transmute(invoke) };
            function(self.pointer, pixels.as_mut_ptr(), pixels.len());
        }
    }

    /// Invokes a custom action block `void (^)(SKNode *, CGFloat)`.
    pub(super) fn call_custom_action(&self, node: Id, elapsed_time: f64) {
        let invoke = unsafe { (*(self.pointer as *const BlockHeader)).invoke };
        if invoke != 0 {
            let function: extern "C" fn(usize, Id, f64) = unsafe { std::mem::transmute(invoke) };
            function(self.pointer, node, elapsed_time);
        }
    }
}

impl Drop for RetainedBlock {
    fn drop(&mut self) {
        if self.pointer != 0 {
            block_release(self.pointer as *mut BlockHeader);
        }
    }
}

/// An object that is kept for as long as this is.
pub(super) struct RetainedObject(Id);

impl RetainedObject {
    pub(super) fn keep(object: Id) -> Arc<RetainedObject> {
        counted::retain(object);
        Arc::new(RetainedObject(object))
    }

    pub(super) fn object(&self) -> Id {
        self.0
    }
}

impl Drop for RetainedObject {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

/// Ensures `NSCopying` and `NSCoding` protocols exist in the Objective-C runtime.
pub(super) fn ensure_protocols() {
    static PROTOCOLS_READY: OnceLock<()> = OnceLock::new();
    PROTOCOLS_READY.get_or_init(|| {
        for name in ["NSCopying", "NSCoding"] {
            if runtime::protocol_named(name) == 0 {
                let raw_name = CString::new(name).expect("protocol name").into_raw() as usize;
                // Up to the word that holds the record's size (0: it ends before the class properties).
                let record = Box::leak(Box::new([0usize, raw_name, 0, 0, 0, 0, 0, 0, 0]));
                runtime::register_protocol(name, record.as_ptr() as usize);
            }
        }
    });
}

/// Attaches the named Objective-C protocols to `class`.
pub(super) fn attach_protocols(class: Class, names: &[&str]) {
    let pointers: Vec<usize> = names
        .iter()
        .map(|name| runtime::protocol_named(name))
        .filter(|&pointer| pointer != 0)
        .collect();
    if !pointers.is_empty() {
        runtime::add_protocols(class, &pointers);
    }
}

/// Reports whether `object` is an instance of `class_name` or one of its subclasses.
pub(super) fn class_is(object: Id, class_name: &str) -> bool {
    let target_class = runtime::class_named(class_name);
    if object == 0 || target_class == 0 {
        return false;
    }
    let guard = lock();
    guard.is_subclass(guard.class_of(object), target_class)
}

/// Sends a one-`f64` Objective-C message (such as `update:`).
pub(super) fn send_void_f64(receiver: Id, selector_name: &str, value: f64) {
    if receiver == 0 {
        return;
    }
    let selector = runtime::sel(selector_name);
    if let Some(implementation) = runtime::imp_to_tell(receiver, selector) {
        let function: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
        function(receiver, selector, value);
    }
}

/// Sends an `(f64, Id)` Objective-C message (such as `update:forScene:`).
pub(super) fn send_void_f64_object(receiver: Id, selector_name: &str, value: f64, object: Id) {
    if receiver == 0 {
        return;
    }
    let selector = runtime::sel(selector_name);
    if let Some(implementation) = runtime::imp_to_tell(receiver, selector) {
        let function: extern "C" fn(Id, Sel, f64, Id) = unsafe { std::mem::transmute(implementation) };
        function(receiver, selector, value, object);
    }
}

/// Sends a zero-argument `Rect`-returning Objective-C message (such as `bounds`).
pub(super) fn send_rect(receiver: Id, selector_name: &str) -> Rect {
    if receiver == 0 {
        return Rect::default();
    }
    let selector = runtime::sel(selector_name);
    if let Some(implementation) = runtime::imp_to_tell(receiver, selector) {
        let function: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
        function(receiver, selector)
    } else {
        Rect::default()
    }
}

/// Sends a one-`Id` Objective-C message returning a `Point` (such as `locationInView:`).
pub(super) fn send_point_for_object(receiver: Id, selector_name: &str, argument: Id) -> Point {
    if receiver == 0 {
        return Point::default();
    }
    let selector = runtime::sel(selector_name);
    if let Some(implementation) = runtime::imp_to_tell(receiver, selector) {
        let function: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(implementation) };
        function(receiver, selector, argument)
    } else {
        Point::default()
    }
}

/// Sends a zero-argument `f64`-returning Objective-C message (such as `contentScaleFactor`).
pub(super) fn send_f64(receiver: Id, selector_name: &str, fallback: f64) -> f64 {
    if receiver == 0 {
        return fallback;
    }
    let selector = runtime::sel(selector_name);
    if let Some(implementation) = runtime::imp_to_tell(receiver, selector) {
        let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
        function(receiver, selector)
    } else {
        fallback
    }
}

/// Reads an optional `UIColor` / `CGColor` into `[f64; 4]`, returning `fallback` when nil.
pub(super) fn read_color(color: Id, fallback: [f64; 4]) -> [f64; 4] {
    if color == 0 {
        fallback
    } else {
        drawing::color_rgba(color).unwrap_or(fallback)
    }
}

/// Returns a `UIColor` for `rgba` (creating one if `cached` is nil).
pub(super) fn color_object_or_make(cached: Id, rgba: [f64; 4]) -> Id {
    if cached != 0 {
        cached
    } else {
        drawing::make_color(rgba)
    }
}
