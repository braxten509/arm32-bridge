//! `UIRuntimeOutletCollectionConnection` decoding, collection construction, and KVC connection.
//!
//! Used by `super::register` (`register`) to define `UIRuntimeOutletCollectionConnection` and by
//! `super::loader` (`with_nib_placeholders`) to balance placeholder retains across untracked
//! bridge collections created during nib connection.
//!
//! Uses `super::connections` (`CONNECTION_INSTANCE_SIZE`, `class_name_of`, `connection_fields`,
//! `connection_init_with_coder`, `set_outlet`), `super::log_once`,
//! `crate::apple::core_data::{collections, exception, string}`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: layout constants, placeholder-scope tracking, `register`, Objective-C
//! accessors and `-performConnect`, collection helpers, and KVC append helpers.

use std::cell::RefCell;

use super::connections::{
    class_name_of, connection_fields, connection_init_with_coder, set_outlet, CONNECTION_INSTANCE_SIZE,
};
use super::log_once;
use crate::apple::core_data::{collections, exception, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{self, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OUTLET_COLLECTION_FIELDS_OFFSET: usize = CONNECTION_INSTANCE_SIZE;
const OUTLET_COLLECTION_INSTANCE_SIZE: usize = 56;
const BOOL_BYTE_MASK: usize = 0xFF;

thread_local! {
    static NIB_PLACEHOLDERS: RefCell<Vec<Vec<Id>>> = const { RefCell::new(Vec::new()) };
}

/// Tracks active nib placeholders (`IBFilesOwner`, externals) while connections run.
///
/// Untracked permanent bridge collections created or mutated during `-performConnect` never drop
/// their element holds; scoping active placeholders lets us autorelease only confirmed hold growth.
pub(super) fn with_nib_placeholders<Output>(placeholders: &[Id], body: impl FnOnce() -> Output) -> Output {
    NIB_PLACEHOLDERS.with(|stack| stack.borrow_mut().push(placeholders.to_vec()));
    struct PopGuard;
    impl Drop for PopGuard {
        fn drop(&mut self) {
            NIB_PLACEHOLDERS.with(|stack| {
                stack.borrow_mut().pop();
            });
        }
    }
    let _guard = PopGuard;
    body()
}

/// Registers `UIRuntimeOutletCollectionConnection` as a subclass of `UIRuntimeConnection`.
pub(super) fn register() {
    let outlet_collection = define_class(
        "UIRuntimeOutletCollectionConnection",
        "UIRuntimeConnection",
        OUTLET_COLLECTION_INSTANCE_SIZE,
    );
    methods(
        outlet_collection,
        &[
            ("initWithCoder:", outlet_collection_init_with_coder as usize),
            ("connect", outlet_collection_connect as usize),
            ("performConnect", outlet_collection_perform_connect as usize),
            ("runtimeCollectionClassName", outlet_collection_class_name as usize),
            (
                "setRuntimeCollectionClassName:",
                outlet_collection_set_class_name as usize,
            ),
            (
                "addsContentToExistingCollection",
                outlet_collection_adds_content as usize,
            ),
            (
                "setAddsContentToExistingCollection:",
                outlet_collection_set_adds_content as usize,
            ),
        ],
    );
}

fn outlet_collection_fields(this: Id) -> &'static mut [usize; 2] {
    unsafe { &mut *((this + OUTLET_COLLECTION_FIELDS_OFFSET) as *mut [usize; 2]) }
}

fn copy_immutable_string(value: Id) -> Id {
    if value == 0 {
        0
    } else {
        string::make(&string::get(value))
    }
}

extern "C" fn outlet_collection_init_with_coder(this: Id, selector: Sel, coder: Id) -> Id {
    let this = connection_init_with_coder(this, selector, coder);
    if this == 0 {
        return 0;
    }
    let raw_name = runtime::send(
        coder,
        "decodeObjectForKey:",
        &[string::make("runtimeCollectionClassName")],
    );
    let adds_content = runtime::responds(coder, "decodeBoolForKey:")
        && runtime::send(
            coder,
            "decodeBoolForKey:",
            &[string::make("addsContentToExistingCollection")],
        ) & BOOL_BYTE_MASK
            != 0;
    *outlet_collection_fields(this) = [copy_immutable_string(raw_name), usize::from(adds_content)];
    this
}

extern "C" fn outlet_collection_class_name(this: Id, _: Sel) -> Id {
    outlet_collection_fields(this)[0]
}

extern "C" fn outlet_collection_set_class_name(this: Id, _: Sel, class_name: Id) {
    outlet_collection_fields(this)[0] = copy_immutable_string(class_name);
}

extern "C" fn outlet_collection_adds_content(this: Id, _: Sel) -> bool {
    outlet_collection_fields(this)[1] != 0
}

extern "C" fn outlet_collection_set_adds_content(this: Id, _: Sel, adds_content: u8) {
    outlet_collection_fields(this)[1] = usize::from(adds_content != 0);
}

extern "C" fn outlet_collection_connect(this: Id, _: Sel) {
    runtime::send(this, "performConnect", &[]);
}

/// Applies an `IBOutletCollection` connection matching Apple's `UIRuntimeOutletCollectionConnection`.
///
/// Compiled nibs store all targets in an `NSArray` at `UIDestination`; non-collection destinations
/// are wrapped as one element as an explicit compatibility extension. When
/// `addsContentToExistingCollection` is set, incoming items are appended through KVC rules instead
/// of replacing an existing collection.
extern "C" fn outlet_collection_perform_connect(this: Id, _: Sel) {
    let [label, source, destination, _] = *connection_fields(this);
    if source == 0 || label == 0 {
        return;
    }
    let key_path = string::get(label);
    if key_path.is_empty() {
        return;
    }
    let [class_name_object, adds_flag] = *outlet_collection_fields(this);
    let class_name = if class_name_object == 0 {
        String::new()
    } else {
        string::get(class_name_object)
    };
    let Some(collection_class) = resolve_collection_class(&class_name) else {
        let source_class = class_name_of(source);
        log_once(format!(
            "UINib: outlet collection {key_path} of {source_class} uses unsupported class {class_name}; not connected"
        ));
        return;
    };
    let incoming = destination_collection_items(destination);
    if adds_flag != 0 {
        let existing = get_outlet(source, &key_path);
        if try_append_via_proxy_or_indexed(source, label, &key_path, existing, &incoming) {
            return;
        }
        if existing != 0 {
            append_via_setter_or_ivar(source, &key_path, existing, collection_class, &incoming);
            return;
        }
    }
    let collection = make_collection(collection_class, &incoming);
    set_outlet(source, &key_path, collection);
    counted::release(collection);
}

fn is_untracked_permanent(object: Id) -> bool {
    object != 0 && !counted::is_tracked(object) && counted::game_count(object).is_none()
}

fn snapshot_placeholder_counts(entries: &[Id]) -> Vec<(Id, usize)> {
    let active = NIB_PLACEHOLDERS.with(|stack| stack.borrow().last().cloned());
    let Some(active) = active else {
        return Vec::new();
    };
    let mut counts = Vec::new();
    for &entry in entries {
        if entry != 0 && active.contains(&entry) && !counts.iter().any(|&(seen, _)| seen == entry) {
            if let Some(before) = counted::game_count(entry) {
                counts.push((entry, before));
            }
        }
    }
    counts
}

fn balance_placeholder_retains(before_counts: &[(Id, usize)]) {
    for &(entry, before) in before_counts {
        let after = counted::game_count(entry).unwrap_or(before);
        for _ in 0..after.saturating_sub(before) {
            counted::game_autorelease(entry);
        }
    }
}

fn get_outlet(object: Id, key_path: &str) -> Id {
    if object == 0 || key_path.is_empty() {
        return 0;
    }
    if key_path.contains('.') {
        if !runtime::responds(object, "valueForKeyPath:") {
            return 0;
        }
        let (value, raised) =
            exception::catching(|| runtime::send(object, "valueForKeyPath:", &[string::make(key_path)]));
        return if raised.is_some() { 0 } else { value };
    }
    if runtime::responds(object, "valueForKey:") {
        let (value, raised) = exception::catching(|| runtime::send(object, "valueForKey:", &[string::make(key_path)]));
        return if raised.is_some() { 0 } else { value };
    }
    if runtime::responds(object, key_path) {
        runtime::send(object, key_path, &[])
    } else {
        0
    }
}

fn resolve_key_path_target(object: Id, key_path: &str) -> Option<(Id, &str)> {
    match key_path.rsplit_once('.') {
        Some((prefix, leaf)) => {
            let resolved = get_outlet(object, prefix);
            (resolved != 0).then_some((resolved, leaf))
        }
        None => Some((object, key_path)),
    }
}

/// Resolves the runtime collection class named by a nib outlet-collection connection.
///
/// UIKit 6.1 requires an `NSArray` subclass. For broader compatibility across nib versions, an
/// empty class name defaults to `NSArray`, and `NSOrderedSet`/`NSSet` subclasses implementing
/// `-initWithArray:` are also accepted (`UINibDecoder` decodes inlined ordered sets as arrays).
fn resolve_collection_class(class_name: &str) -> Option<Class> {
    let array_class = runtime::class_named("NSArray");
    if class_name.is_empty() {
        return Some(array_class);
    }
    let class = runtime::existing_class(class_name, false)?;
    let ordered_set_class = runtime::class_named("NSOrderedSet");
    let set_class = runtime::class_named("NSSet");
    let init_selector = runtime::sel("initWithArray:");
    let mut runtime_lock = runtime::lock();
    let is_supported = runtime_lock.is_subclass(class, array_class)
        || (ordered_set_class != 0 && runtime_lock.is_subclass(class, ordered_set_class))
        || (set_class != 0 && runtime_lock.is_subclass(class, set_class));
    if is_supported && runtime_lock.lookup(class, init_selector).is_some() {
        Some(class)
    } else {
        None
    }
}

fn append_target_class(existing: Id, collection_class: Class) -> Class {
    let pairs = [
        ("NSArray", "NSMutableArray"),
        ("NSOrderedSet", "NSMutableOrderedSet"),
        ("NSSet", "NSMutableSet"),
    ];
    let runtime_lock = runtime::lock();
    let existing_class = runtime_lock.class_of(existing);
    for (immutable_name, mutable_name) in pairs {
        let immutable = runtime_lock.by_name.get(immutable_name).copied().unwrap_or(0);
        let mutable = runtime_lock.by_name.get(mutable_name).copied().unwrap_or(0);
        if immutable != 0
            && mutable != 0
            && collection_class == immutable
            && runtime_lock.is_subclass(existing_class, mutable)
        {
            return mutable;
        }
    }
    collection_class
}

fn collection_items(object: Id) -> Option<Vec<Id>> {
    if object == 0 {
        return None;
    }
    if collections::is_array(object) {
        return Some(collections::array_items(object));
    }
    let ordered_set_class = runtime::class_named("NSOrderedSet");
    let set_class = runtime::class_named("NSSet");
    let (is_ordered_set, is_set) = {
        let runtime_lock = runtime::lock();
        let class = runtime_lock.class_of(object);
        (
            ordered_set_class != 0 && runtime_lock.is_subclass(class, ordered_set_class),
            set_class != 0 && runtime_lock.is_subclass(class, set_class),
        )
    };
    if is_ordered_set {
        let array = if runtime::responds(object, "array") {
            runtime::send(object, "array", &[])
        } else {
            0
        };
        return Some(collections::array_items(array));
    }
    if is_set {
        let array = if runtime::responds(object, "allObjects") {
            runtime::send(object, "allObjects", &[])
        } else {
            0
        };
        return Some(collections::array_items(array));
    }
    None
}

fn destination_collection_items(destination: Id) -> Vec<Id> {
    if destination == 0 {
        return Vec::new();
    }
    collection_items(destination).unwrap_or_else(|| vec![destination])
}

fn make_collection(collection_class: Class, entries: &[Id]) -> Id {
    let before = snapshot_placeholder_counts(entries);
    let created = if collection_class == runtime::class_named("NSArray") {
        collections::array_from(entries)
    } else {
        let backing = collections::array_from_unretained(entries);
        let allocated = runtime::send(collection_class, "alloc", &[]);
        if allocated == 0 {
            return 0;
        }
        runtime::send(allocated, "initWithArray:", &[backing])
    };
    if is_untracked_permanent(created) {
        balance_placeholder_retains(&before);
    }
    created
}

fn make_index_set(location: usize, length: usize) -> Id {
    let class = runtime::class_named("NSIndexSet");
    let selector = runtime::sel("indexSetWithIndexesInRange:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let function: extern "C" fn(Class, Sel, string::Range) -> Id = unsafe { std::mem::transmute(implementation) };
    function(class, selector, string::Range { location, length })
}

/// Tries appending through `-mutableArrayValueForKeyPath:` or indexed KVC insertion accessors.
///
/// Runs even when `existing == 0` so indexed-only outlets (without a simple getter or ivar) still
/// append cleanly via `insert<Key>:atIndexes:` or `insertObject:in<Key>AtIndex:`.
fn try_append_via_proxy_or_indexed(source: Id, label: Id, key_path: &str, existing: Id, incoming: &[Id]) -> bool {
    if existing != 0 && runtime::responds(source, "mutableArrayValueForKeyPath:") {
        let (proxy, raised) = exception::catching(|| runtime::send(source, "mutableArrayValueForKeyPath:", &[label]));
        if raised.is_none() && proxy != 0 && runtime::responds(proxy, "addObjectsFromArray:") {
            if !incoming.is_empty() {
                let addition = collections::array_from_unretained(incoming);
                runtime::send(proxy, "addObjectsFromArray:", &[addition]);
            }
            return true;
        }
    }
    let Some((target, leaf)) = resolve_key_path_target(source, key_path) else {
        return false;
    };
    let title = object::capitalized(leaf);
    let batch_selector = format!("insert{title}:atIndexes:");
    let single_selector = format!("insertObject:in{title}AtIndex:");
    let has_batch = runtime::responds(target, &batch_selector);
    let has_single = runtime::responds(target, &single_selector);
    if !has_batch && !has_single {
        return false;
    }
    if incoming.is_empty() {
        return true;
    }
    let count_selector = format!("countOf{title}");
    let base_count = if runtime::responds(target, &count_selector) {
        runtime::send(target, &count_selector, &[])
    } else {
        collection_items(existing).map_or(0, |items| items.len())
    };
    if has_batch {
        let indexes = make_index_set(base_count, incoming.len());
        if indexes != 0 {
            let addition = collections::array_from_unretained(incoming);
            runtime::send(target, &batch_selector, &[addition, indexes]);
            return true;
        }
    }
    if has_single {
        for (offset, &item) in incoming.iter().enumerate() {
            runtime::send(target, &single_selector, &[item, base_count + offset]);
        }
        return true;
    }
    false
}

/// Appends `incoming` via setter (`set<Key>:`/`_set<Key>:`) or directly accessible object ivar.
fn append_via_setter_or_ivar(source: Id, key_path: &str, existing: Id, collection_class: Class, incoming: &[Id]) {
    if incoming.is_empty() {
        return;
    }
    let Some((target, leaf)) = resolve_key_path_target(source, key_path) else {
        return;
    };
    let title = object::capitalized(leaf);
    let has_direct_setter =
        runtime::responds(target, &format!("set{title}:")) || runtime::responds(target, &format!("_set{title}:"));
    if has_direct_setter {
        replace_with_combined(source, key_path, existing, collection_class, incoming);
        return;
    }
    if let Some(backing_value) = object::object_ivar(target, leaf) {
        if backing_value != 0
            && collection_items(backing_value).is_some()
            && runtime::responds(backing_value, "addObjectsFromArray:")
        {
            let before = snapshot_placeholder_counts(incoming);
            let addition = collections::array_from_unretained(incoming);
            runtime::send(backing_value, "addObjectsFromArray:", &[addition]);
            if is_untracked_permanent(backing_value) {
                balance_placeholder_retains(&before);
            }
            return;
        }
        replace_with_combined(source, key_path, existing, collection_class, incoming);
        return;
    }
    let source_class = class_name_of(source);
    log_once(format!(
        "UINib: outlet collection {key_path} of {source_class} is read-only; not appended"
    ));
}

fn replace_with_combined(source: Id, key_path: &str, existing: Id, collection_class: Class, incoming: &[Id]) {
    let target_class = append_target_class(existing, collection_class);
    let mut combined = collection_items(existing).unwrap_or_default();
    combined.extend_from_slice(incoming);
    let collection = make_collection(target_class, &combined);
    set_outlet(source, key_path, collection);
    counted::release(collection);
}
