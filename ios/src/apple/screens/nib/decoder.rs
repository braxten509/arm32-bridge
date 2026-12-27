//! `UINibDecoder`: keyed coder handing each archived nib object its decoded values and references.
//!
//! Used by `super::loader` during nib instantiation, `super::connections` for bundle lookup and
//! event masks, and Objective-C `-initWithCoder:` implementations across UIKit.
//!
//! Uses `super::archive`, `crate::apple::core_data::{collections, data, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::screens::controls::Insets`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: layout constants, `Decoding` state type, `register` and shared coder
//! lifecycle helpers, object/collection/placeholder instantiation, and Objective-C decode methods.

use std::sync::{Arc, Mutex};

use super::archive::{struct_fields, Archive, Value};
use super::log_once;
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::Insets;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const ROOT_INSTANCE_SIZE: usize = 8;
const DECODER_INSTANCE_SIZE: usize = 16;
const STATE_OFFSET: usize = 8;

/// Live decoding state for one nib instantiation pass.
pub(super) struct Decoding {
    pub(super) archive: Arc<Archive>,
    pub(super) bundle: Id,
    pub(super) owner: Id,
    pub(super) externals: Id,
    /// Archive object index whose values decode messages currently read.
    pub(super) current: usize,
    /// Live Objective-C object created for each archive index, once instantiated.
    pub(super) made: Vec<Option<Id>>,
    /// Objects supplied for placeholders (excluded from top-level objects and not woken).
    pub(super) placeholders: Vec<Id>,
    /// Extra retains held by inlined collections on placeholder objects, released at finish.
    pub(super) lent: Vec<Id>,
    /// Raw byte buffers returned by `-decodeBytesForKey:returnedLength:`.
    pub(super) kept: Vec<Vec<u8>>,
}

/// Registers `NSCoder` (if absent) and `UINibDecoder` with all keyed decoding selectors.
pub(super) fn register() {
    if runtime::class_named("NSCoder") == 0 {
        define_class("NSCoder", "NSObject", ROOT_INSTANCE_SIZE);
    }
    let decoder = define_class("UINibDecoder", "NSCoder", DECODER_INSTANCE_SIZE);
    methods(
        decoder,
        &[
            ("decodeObjectForKey:", decode_object as usize),
            ("decodeBoolForKey:", decode_bool as usize),
            ("decodeIntegerForKey:", decode_integer as usize),
            ("decodeInt64ForKey:", decode_integer as usize),
            ("decodeIntForKey:", decode_int32 as usize),
            ("decodeInt32ForKey:", decode_int32 as usize),
            ("decodeFloatForKey:", decode_float as usize),
            ("decodeDoubleForKey:", decode_double as usize),
            ("decodeCGPointForKey:", decode_point as usize),
            ("decodeCGSizeForKey:", decode_size as usize),
            ("decodeCGRectForKey:", decode_rect as usize),
            ("decodeUIEdgeInsetsForKey:", decode_insets as usize),
            ("containsValueForKey:", contains_value as usize),
            ("decodeBytesForKey:returnedLength:", decode_bytes as usize),
            ("allowsKeyedCoding", allows_keyed_coding as usize),
            ("gamebridgeNibBundle", coder_bundle as usize),
            ("gamebridgeNibStoryboard", coder_storyboard as usize),
        ],
    );
}

extern "C" fn coder_bundle(this: Id, _: Sel) -> Id {
    with_state(this, |state| state.bundle).unwrap_or(0)
}

extern "C" fn coder_storyboard(this: Id, _: Sel) -> Id {
    let externals = with_state(this, |state| state.externals).unwrap_or(0);
    collections::dictionary_get(externals, string::hand_out("UIStoryboardPlaceholder"))
}

/// Runs `action` against the locked `Decoding` state of `coder`, if it is a live `UINibDecoder`.
pub(super) fn with_state<ResultType>(
    coder: Id,
    action: impl FnOnce(&mut Decoding) -> ResultType,
) -> Option<ResultType> {
    decoding(coder).map(|state| action(&mut state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())))
}

/// Allocates a new `UINibDecoder` positioned at root object 0 of `archive`.
pub(super) fn new_coder(archive: Arc<Archive>, bundle: Id, owner: Id, externals: Id) -> Id {
    let count = archive.objects.len();
    let state = Decoding {
        archive,
        bundle,
        owner,
        externals,
        current: 0,
        made: vec![None; count],
        placeholders: Vec::new(),
        lent: Vec::new(),
        kept: Vec::new(),
    };
    let coder = runtime::alloc_instance(runtime::class_named("UINibDecoder"));
    unsafe { *((coder + STATE_OFFSET) as *mut *const Mutex<Decoding>) = Box::into_raw(Box::new(Mutex::new(state))) };
    coder
}

/// Drops a coder's decoding state and notifies the runtime that the coder has finished.
///
/// Late messages read nothing and handed-out byte pointers expire, matching Apple's lifecycle,
/// while the 32-bit bridge releases its guest copies for this coder.
pub(super) fn finish_coder(coder: Id) {
    let slot = (coder + STATE_OFFSET) as *mut *mut Mutex<Decoding>;
    let state = unsafe { std::ptr::replace(slot, std::ptr::null_mut()) };
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state) });
    }
    runtime::object_finished(coder);
}

/// `-[UINibDecoder decodeObjectForKey:]`: instantiates or returns the referenced archive object.
pub(super) extern "C" fn decode_object(this: Id, _: Sel, key: Id) -> Id {
    match value_for(this, key) {
        Some(Value::Object(index)) => object_at(this, index),
        _ => 0,
    }
}

/// `-[UINibDecoder decodeIntegerForKey:]` and `-decodeInt64ForKey:`.
pub(super) extern "C" fn decode_integer(this: Id, _: Sel, key: Id) -> i64 {
    integer_of(value_for(this, key))
}

fn decoding(coder: Id) -> Option<&'static Mutex<Decoding>> {
    if coder == 0 {
        return None;
    }
    let decoder_class = runtime::class_named("UINibDecoder");
    let is_ours = {
        let runtime_lock = runtime::lock();
        runtime_lock.is_subclass(runtime_lock.class_of(coder), decoder_class)
    };
    let state = unsafe { *((coder + STATE_OFFSET) as *const *const Mutex<Decoding>) };
    if !is_ours || state.is_null() {
        return None;
    }
    Some(unsafe { &*state })
}

fn remember(coder: Id, index: usize, object: Id) {
    with_state(coder, |state| state.made[index] = Some(object));
}

/// Returns the live object for archive index `index`, creating it on first request.
fn object_at(coder: Id, index: usize) -> Id {
    let Some((archive, known)) = with_state(coder, |state| {
        (state.archive.clone(), state.made.get(index).copied().flatten())
    }) else {
        return 0;
    };
    if let Some(object) = known {
        return object;
    }
    let class = archive.class_name(index).to_string();
    let made = match class.as_str() {
        "NSString" | "NSMutableString" | "NSLocalizableString" => {
            let text = string::make(&archive.text(index).unwrap_or_default());
            if class == "NSMutableString" {
                runtime::send(text, "mutableCopy", &[])
            } else {
                text
            }
        }
        "NSNumber" => match archive.entries(index).next().map(|(_, value)| value) {
            Some(Value::Integer(value)) => collections::number_int(*value),
            Some(Value::Bool(value)) => collections::number_bool(*value),
            Some(Value::Float(value)) => collections::number_float(*value as f64),
            Some(Value::Double(value)) => collections::number_float(*value),
            _ => collections::number_int(0),
        },
        "NSData" | "NSMutableData" => {
            let bytes = match archive.value(index, "NS.bytes") {
                Some(Value::Data(bytes)) => data::make(bytes),
                _ => data::make(&[]),
            };
            if class == "NSMutableData" {
                runtime::send(bytes, "mutableCopy", &[])
            } else {
                bytes
            }
        }
        "NSNull" => runtime::send(runtime::class_named("NSNull"), "null", &[]),
        "NSArray"
        | "NSMutableArray"
        | "NSSet"
        | "NSMutableSet"
        | "NSDictionary"
        | "NSMutableDictionary"
        | "NSOrderedSet"
        | "NSMutableOrderedSet" => return collection(coder, &archive, index, &class),
        "UIProxyObject" => placeholder(coder, &archive, index),
        _ => return make_instance(coder, &archive, index, &class),
    };
    remember(coder, index, made);
    made
}

/// Instantiates an inlined array, set, or dictionary, remembering it early for self-references.
fn collection(coder: Id, archive: &Archive, index: usize, class_name: &str) -> Id {
    // NSOrderedSet is not one of ours: an array keeps the order.
    let made_as = match class_name {
        "NSOrderedSet" => "NSArray",
        "NSMutableOrderedSet" => "NSMutableArray",
        other => other,
    };
    let object = runtime::alloc_instance(runtime::class_named(made_as));
    remember(coder, index, object);
    let items: Vec<Id> = archive
        .items(index)
        .into_iter()
        .map(|item| object_at(coder, item))
        .collect();
    let filled = if made_as.ends_with("Dictionary") {
        let pairs: Vec<(Id, Id)> = items.chunks_exact(2).map(|pair| (pair[0], pair[1])).collect();
        runtime::send(object, "initWithDictionary:", &[collections::dictionary_from(&pairs)])
    } else {
        runtime::send(object, "initWithArray:", &[collections::array_from(&items)])
    };
    remember(coder, index, filled);
    // Each item is held twice (the list made to fill it, then the collection
    // itself) and our collections never go away. On Apple both go with the
    // coder, so they never keep the owner or an external object alive (its
    // maker holds it): a screen's controller is freed once let go of, and its
    // -dealloc runs. Other items keep their holds: our views don't retain
    // their subviews, so those lists are what holds a game's views.
    with_state(coder, |state| {
        let lent: Vec<Id> = items
            .iter()
            .copied()
            .filter(|&item| item != 0 && state.placeholders.contains(&item))
            .collect();
        for item in lent {
            state.lent.extend([item, item]);
        }
    });
    filled
}

/// Resolves the live object represented by a `UIProxyObject` placeholder.
fn placeholder(coder: Id, archive: &Archive, index: usize) -> Id {
    let identifier = archive.text_at(index, "UIProxiedObjectIdentifier").unwrap_or_default();
    let Some((owner, externals)) = with_state(coder, |state| (state.owner, state.externals)) else {
        return 0;
    };
    let object = match identifier.as_str() {
        "IBFilesOwner" => owner,
        "IBFirstResponder" => 0,
        _ => {
            let found = if externals == 0 {
                0
            } else {
                runtime::send(externals, "objectForKey:", &[string::make(&identifier)])
            };
            if found == 0 {
                log_once(format!(
                    "UINib: no object given for the placeholder {identifier} (UINibExternalObjects)"
                ));
            }
            found
        }
    };
    with_state(coder, |state| state.placeholders.push(object));
    object
}

/// Allocates the resolved class (or swapper target) and initializes it with `coder`.
fn make_instance(coder: Id, archive: &Archive, index: usize, class_name: &str) -> Id {
    let names: Vec<String> = if class_name == "UIClassSwapper" {
        ["UIClassName", "UIOriginalClassName"]
            .iter()
            .filter_map(|key| archive.text_at(index, key))
            .collect()
    } else {
        let fallbacks = archive.classes[archive.objects[index].class].fallbacks.iter();
        std::iter::once(class_name.to_string())
            .chain(fallbacks.map(|&fallback| archive.classes[fallback].name.clone()))
            .collect()
    };
    let Some((name, class)) = super::swapped_class(names.iter().map(String::as_str)) else {
        log_once(format!(
            "UINib: no class {} (nor a fallback for it); left out",
            names.first().map(String::as_str).unwrap_or(class_name)
        ));
        remember(coder, index, 0);
        return 0;
    };
    if Some(name) != names.first().map(String::as_str) {
        log_once(format!("UINib: no class {}; made a {name} instead", names[0]));
    }
    if let Some(made) = created_by_block(coder, class, index) {
        return made;
    }
    let object = runtime::send(class, "alloc", &[]);
    // A reference back to this object while it reads its values gets this one.
    remember(coder, index, object);
    let Some(outer) = with_state(coder, |state| std::mem::replace(&mut state.current, index)) else {
        return 0;
    };
    // A custom object (Interface Builder's plain "Object", UICustomObject)
    // is made with -init, as UIClassSwapper does: its class needn't read nibs.
    let custom = class_name == "UIClassSwapper"
        && archive.text_at(index, "UIOriginalClassName").as_deref() == Some("UICustomObject");
    let controller_class = runtime::class_named("UIViewController");
    let owner = with_state(coder, |state| state.owner).unwrap_or(0);
    let is_controller = lock().is_subclass(class, controller_class);
    let creator = is_controller && runtime::responds(owner, "gamebridgeCreateViewControllerWithCoder:");
    let created = if creator {
        runtime::send(owner, "gamebridgeCreateViewControllerWithCoder:", &[coder])
    } else {
        0
    };
    let result = if created != 0 {
        counted::release(object);
        created
    } else if custom {
        runtime::send(object, "init", &[])
    } else if runtime::responds(object, "initWithCoder:") {
        runtime::send(object, "initWithCoder:", &[coder])
    } else {
        log_once(format!(
            "UINib: {name} can't be read from a nib (no -initWithCoder:); made with -init"
        ));
        runtime::send(object, "init", &[])
    };
    with_state(coder, |state| state.current = outer);
    remember(coder, index, result);
    result
}

thread_local! {
    /// The block that makes the view controller of the scene being read, until it has made it.
    static CREATOR: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reads with `creator` (a `UIViewController *(^)(NSCoder *)`, or 0) making the first view controller.
pub(in crate::apple::screens) fn with_creator<Output>(creator: usize, read: impl FnOnce() -> Output) -> Output {
    let before = CREATOR.replace(creator);
    let output = read();
    CREATOR.set(before);
    output
}

/// The view controller the program's own block made from the coder; `None` to make it as usual.
fn created_by_block(coder: Id, class: runtime::Class, index: usize) -> Option<Id> {
    let creator = CREATOR.get();
    let controller = runtime::class_named("UIViewController");
    if creator == 0 || !lock().is_subclass(class, controller) {
        return None;
    }
    CREATOR.set(0);
    let outer = with_state(coder, |state| std::mem::replace(&mut state.current, index))?;
    // SAFETY: the block takes the coder and answers the controller it made with it.
    let invoke: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute((*(creator as *const BlockHeader)).invoke) };
    let made = invoke(creator, coder);
    with_state(coder, |state| state.current = outer);
    // Nil leaves it to `-initWithCoder:`.
    if made == 0 {
        return None;
    }
    counted::retain(made);
    remember(coder, index, made);
    Some(made)
}

fn value_for(coder: Id, key: Id) -> Option<Value> {
    let key = string::get(key);
    with_state(coder, |state| state.archive.value(state.current, &key).cloned()).flatten()
}

fn integer_of(value: Option<Value>) -> i64 {
    match value {
        Some(Value::Integer(value)) => value,
        Some(Value::Bool(value)) => value as i64,
        Some(Value::Float(value)) => value as i64,
        Some(Value::Double(value)) => value as i64,
        _ => 0,
    }
}

fn double_of(value: Option<Value>) -> f64 {
    match value {
        Some(Value::Float(value)) => value as f64,
        Some(Value::Double(value)) => value,
        Some(Value::Integer(value)) => value as f64,
        Some(Value::Bool(value)) => value as i64 as f64,
        _ => 0.0,
    }
}

fn fields_for(coder: Id, key: Id) -> Vec<f64> {
    match value_for(coder, key) {
        Some(Value::Data(bytes)) => struct_fields(&bytes).unwrap_or_default(),
        _ => Vec::new(),
    }
}

extern "C" fn decode_bool(this: Id, _: Sel, key: Id) -> bool {
    integer_of(value_for(this, key)) != 0
}

extern "C" fn decode_int32(this: Id, _: Sel, key: Id) -> i32 {
    integer_of(value_for(this, key)) as i32
}

extern "C" fn decode_float(this: Id, _: Sel, key: Id) -> f32 {
    double_of(value_for(this, key)) as f32
}

extern "C" fn decode_double(this: Id, _: Sel, key: Id) -> f64 {
    double_of(value_for(this, key))
}

extern "C" fn decode_point(this: Id, _: Sel, key: Id) -> Point {
    match fields_for(this, key)[..] {
        [x, y, ..] => Point { x, y },
        _ => Point::default(),
    }
}

extern "C" fn decode_size(this: Id, _: Sel, key: Id) -> Size {
    match fields_for(this, key)[..] {
        [width, height, ..] => Size { width, height },
        _ => Size::default(),
    }
}

extern "C" fn decode_rect(this: Id, _: Sel, key: Id) -> Rect {
    match fields_for(this, key)[..] {
        [x, y, width, height, ..] => Rect::new(x, y, width, height),
        _ => Rect::default(),
    }
}

/// Decodes a `UIEdgeInsets` struct (`top`, `left`, `bottom`, `right`).
extern "C" fn decode_insets(this: Id, _: Sel, key: Id) -> Insets {
    match fields_for(this, key)[..] {
        [top, left, bottom, right, ..] => Insets {
            top,
            left,
            bottom,
            right,
        },
        _ => Insets::default(),
    }
}

extern "C" fn contains_value(this: Id, _: Sel, key: Id) -> bool {
    value_for(this, key).is_some()
}

extern "C" fn decode_bytes(this: Id, _: Sel, key: Id, length: *mut usize) -> *const u8 {
    let bytes = match value_for(this, key) {
        Some(Value::Data(bytes)) => Some(bytes),
        _ => None,
    };
    if !length.is_null() {
        unsafe { *length = bytes.as_ref().map(Vec::len).unwrap_or(0) };
    }
    let Some(bytes) = bytes else { return std::ptr::null() };
    with_state(this, |state| {
        state.kept.push(bytes);
        state.kept.last().unwrap().as_ptr()
    })
    .unwrap_or(std::ptr::null())
}

extern "C" fn allows_keyed_coding(_this: Id, _: Sel) -> bool {
    true
}
