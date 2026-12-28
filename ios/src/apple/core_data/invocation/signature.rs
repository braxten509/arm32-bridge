//! `NSMethodSignature` objects and method type-encoding lookup for host and loaded game classes.
//!
//! Used by `super::{message, register, invocation_tests}`, `crate::apple_objects::forward`, and
//! the 32-bit guest bridge. Uses `super::encoding`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::loader::images`.
//!
//! Main parts, in order: `OurTypes` cache, public lookup and
//! construction helpers, `register`, and private `NSMethodSignature` / `NSObject` method handlers.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use super::encoding::{parse_signature_in, Layout, Signature};
use super::{INSTANCE_SIZE, STATE_OFFSET};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{described, stored_settings};
use crate::apple_objects::runtime::{self, lock, Class, ClassObject, Id, Sel};

const MIN_SIGNATURE_PARTS: usize = 3;
const ARM64_MIN_FRAME_LENGTH: usize = 224;
const ARM64_SLOT_BYTES: usize = 8;
const ARMV7_SLOT_BYTES: usize = 4;
const MAX_SUPERCLASS_DEPTH: usize = 256;

pub(super) struct OurTypes {
    pub(super) exact: HashMap<(&'static str, bool, &'static str), &'static str>,
    /// By `(is_class_method, selector)` when every definition agrees (`None` if definitions differ).
    pub(super) by_selector: HashMap<(bool, &'static str), Option<&'static str>>,
}

/// Returns the parsed [`Signature`] held by an `NSMethodSignature` instance.
pub fn signature_of(object: Id) -> Option<Arc<Signature>> {
    signature(object)
}

/// Creates a new `NSMethodSignature` for `text` using `layout`'s sizing rules.
///
/// Returns `0` (`nil`) when `text` lacks a return type, `self`, or `_cmd`.
pub fn make_signature_in(text: &str, layout: Layout) -> Id {
    let parsed = parse_signature_in(text, layout);
    if parsed.parts.len() < MIN_SIGNATURE_PARTS {
        crate::log!("NSMethodSignature \"{text}\": needs a return type, self and _cmd; nil");
        return 0;
    }
    let object = runtime::alloc_instance(runtime::class_named("NSMethodSignature"));
    unsafe { *((object + STATE_OFFSET) as *mut *const Signature) = Arc::into_raw(Arc::new(parsed)) };
    object
}

/// Returns the Objective-C type encoding for `selector` on `class` (or metaclass for class methods).
///
/// Walks the class hierarchy to find the defining class and consults the loaded binary's method
/// tables or our generated host table. Returns `None` rather than guessing an unsafe encoding.
pub fn method_types(class: Class, selector: Sel) -> Option<String> {
    let name = lock().sel_name(selector);
    let mut current = class;
    for _ in 0..MAX_SUPERCLASS_DEPTH {
        let (defines, class_name, meta, superclass) = {
            let runtime_state = lock();
            let record = runtime_state.classes.get(&current)?;
            (
                record.methods.contains_key(&selector),
                record.name.clone(),
                record.meta,
                record.superclass,
            )
        };
        if defines {
            // Types given with class_addMethod are only known to the method's handle.
            let given = lock().method_handle_types(current, selector);
            if given.is_some() {
                return given;
            }
            if let Some(types) = game_type(current, &name) {
                return Some(types);
            }
            let ours = our_types();
            return ours
                .exact
                .get(&(class_name.as_str(), meta, name.as_str()))
                .map(|types| types.to_string())
                .or_else(|| described::wide_encoding(current, selector))
                .or_else(|| stored_settings::wide_encoding(current, selector))
                .or_else(|| {
                    let types = ours.by_selector.get(&(meta, name.as_str())).copied().flatten()?;
                    Some(types.to_string())
                });
        }
        if superclass == 0 {
            return None;
        }
        current = superclass;
    }
    None
}

/// Registers `NSMethodSignature` and `NSObject` signature lookup methods.
pub(super) fn register() {
    let signature_class = define_class("NSMethodSignature", "NSObject", INSTANCE_SIZE);
    class_methods(
        signature_class,
        &[("signatureWithObjCTypes:", signature_with_types as usize)],
    );
    methods(
        signature_class,
        &[
            ("numberOfArguments", signature_count as usize),
            ("getArgumentTypeAtIndex:", signature_argument_type as usize),
            ("methodReturnType", signature_return_type as usize),
            ("methodReturnLength", signature_return_length as usize),
            ("frameLength", signature_frame_length as usize),
            ("isOneway", signature_is_oneway as usize),
            ("isEqual:", signature_is_equal as usize),
            ("hash", signature_hash as usize),
            ("copyWithZone:", signature_copy as usize),
        ],
    );
    let root = runtime::class_named("NSObject");
    methods(
        root,
        &[("methodSignatureForSelector:", method_signature_for_selector as usize)],
    );
    class_methods(
        root,
        &[
            (
                "instanceMethodSignatureForSelector:",
                instance_method_signature_for_selector as usize,
            ),
            ("methodSignatureForSelector:", method_signature_for_selector as usize),
        ],
    );
}

pub(super) fn signature(object: Id) -> Option<Arc<Signature>> {
    if object == 0 {
        return None;
    }
    let slot = unsafe { *((object + STATE_OFFSET) as *const *const Signature) };
    if slot.is_null() {
        return None;
    }
    unsafe {
        Arc::increment_strong_count(slot);
        Some(Arc::from_raw(slot))
    }
}

pub(super) fn our_types() -> &'static OurTypes {
    static TYPES: OnceLock<OurTypes> = OnceLock::new();
    TYPES.get_or_init(|| {
        let mut exact = HashMap::new();
        let mut by_selector: HashMap<(bool, &'static str), Option<&'static str>> = HashMap::new();
        for &(class, meta, selector, types) in crate::doors::base::method_types() {
            if !class.is_empty() {
                exact.insert((class, meta, selector), types);
            }
            by_selector
                .entry((meta, selector))
                .and_modify(|known| {
                    if *known != Some(types) {
                        *known = None;
                    }
                })
                .or_insert(Some(types));
        }
        OurTypes { exact, by_selector }
    })
}

fn make_signature(text: &str) -> Id {
    make_signature_in(text, Layout::Arm64)
}

/// The encoding the game's own files give `selector` on `class`, read from their class and
/// category lists (again after another file is loaded).
fn game_type(class: Class, selector: &str) -> Option<String> {
    type Types = (usize, HashMap<(Class, String), String>);
    static TYPES: Mutex<Option<Types>> = Mutex::new(None);
    let mut types = TYPES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (files, table) = types.get_or_insert_with(Default::default);
    let loaded = crate::loader::images::all_images();
    for file in loaded.iter().skip(*files) {
        add_game_types(table, file);
    }
    *files = loaded.len();
    table.get(&(class, selector.to_string())).cloned()
}

fn add_game_types(output: &mut HashMap<(Class, String), String>, file: &crate::loader::Loaded) {
    unsafe fn read_word(address: usize) -> usize {
        std::ptr::read_unaligned(address as *const usize)
    }
    unsafe fn add_list(output: &mut HashMap<(Class, String), String>, class: Class, list: usize) {
        if class == 0 {
            return;
        }
        for method in runtime::compiled_methods(list) {
            if method.types != 0 {
                output.insert((class, runtime::cstr(method.name)), runtime::cstr(method.types));
            }
        }
    }
    let cells = |name: &str| -> Vec<usize> {
        let mut list = Vec::new();
        for segment in ["__DATA", "__DATA_CONST", "__DATA_DIRTY"] {
            if let Some(section) = file.image.section(segment, name) {
                let start = section.address.wrapping_add(file.slide) as usize;
                list.extend((0..section.size as usize / 8).map(|i| unsafe { read_word(start + i * 8) }));
            }
        }
        list
    };
    unsafe {
        for class in cells("__objc_classlist") {
            let meta = (*(class as *const ClassObject)).isa;
            add_list(
                output,
                class,
                read_word(((*(class as *const ClassObject)).data & !7) + 32),
            );
            add_list(
                output,
                meta,
                read_word(((*(meta as *const ClassObject)).data & !7) + 32),
            );
        }
        for category in cells("__objc_catlist") {
            let class = read_word(category + 8);
            let meta = lock().classes.get(&class).map(|record| record.partner).unwrap_or(0);
            add_list(output, class, read_word(category + 16));
            add_list(output, meta, read_word(category + 24));
        }
    }
}

/// Builds a signature for `selector` on `class`, or returns `0` if absent or unknown.
fn signature_for(class: Class, selector: Sel) -> Id {
    if lock().lookup(class, selector).is_none() {
        return 0;
    }
    match method_types(class, selector) {
        Some(types) => make_signature(&types),
        None => {
            let (name, class_name) = {
                let runtime_state = lock();
                (runtime_state.sel_name(selector), runtime_state.class_name(class))
            };
            // .NET games ask before each call they make.
            static SAID: Mutex<BTreeSet<Sel>> = Mutex::new(BTreeSet::new());
            if SAID.lock().unwrap().insert(selector) {
                crate::log!("NSMethodSignature: no type encoding known for {class_name} {name}; nil");
            }
            0
        }
    }
}

extern "C" fn signature_with_types(_: Class, _: Sel, types: usize) -> Id {
    if types == 0 {
        return 0;
    }
    make_signature(&unsafe { runtime::cstr(types) })
}

extern "C" fn signature_count(this: Id, _: Sel) -> usize {
    signature(this).map(|parsed| parsed.parts.len() - 1).unwrap_or(0)
}

extern "C" fn signature_argument_type(this: Id, _: Sel, index: usize) -> usize {
    signature(this)
        .and_then(|parsed| parsed.part_names.get(index + 1).copied())
        .unwrap_or(0)
}

extern "C" fn signature_return_type(this: Id, _: Sel) -> usize {
    signature(this).map(|parsed| parsed.part_names[0]).unwrap_or(0)
}

extern "C" fn signature_return_length(this: Id, _: Sel) -> usize {
    signature(this).map(|parsed| parsed.parts[0].1.size).unwrap_or(0)
}

extern "C" fn signature_frame_length(this: Id, _: Sel) -> usize {
    signature(this)
        .map(|parsed| match parsed.layout {
            Layout::Arm64 => parsed.parts[1..]
                .iter()
                .map(|(_, value_type)| value_type.size.div_ceil(ARM64_SLOT_BYTES).max(1) * ARM64_SLOT_BYTES)
                .sum::<usize>()
                .max(ARM64_MIN_FRAME_LENGTH),
            Layout::Armv7 => parsed.parts[1..]
                .iter()
                .map(|(_, value_type)| value_type.size.div_ceil(ARMV7_SLOT_BYTES).max(1) * ARMV7_SLOT_BYTES)
                .sum::<usize>(),
        })
        .unwrap_or(0)
}

extern "C" fn signature_is_oneway(this: Id, _: Sel) -> bool {
    signature(this)
        .map(|parsed| parsed.parts[0].0.contains('V'))
        .unwrap_or(false)
}

extern "C" fn signature_is_equal(this: Id, _: Sel, other: Id) -> bool {
    match (signature(this), signature(other)) {
        (Some(first), Some(second)) => first
            .parts
            .iter()
            .map(|part| &part.0)
            .eq(second.parts.iter().map(|part| &part.0)),
        _ => false,
    }
}

extern "C" fn signature_hash(this: Id, _: Sel) -> usize {
    signature(this).map_or(0, |known| known.parts.len())
}

extern "C" fn signature_copy(this: Id, _: Sel, _zone: usize) -> Id {
    crate::apple::shared::counted::retain(this)
}

extern "C" fn method_signature_for_selector(this: Id, _: Sel, selector: Sel) -> Id {
    let class = lock().class_of(this);
    signature_for(class, selector)
}

extern "C" fn instance_method_signature_for_selector(this: Class, _: Sel, selector: Sel) -> Id {
    signature_for(this, selector)
}
