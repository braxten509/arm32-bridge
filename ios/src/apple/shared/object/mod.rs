//! Root Objective-C classes (`NSObject`, `NSProxy` and `Object`), class helpers, and exception builders.
//!
//! Used by `crate::apple::register` at startup and by every Apple framework module to define classes,
//! attach instance/class methods, observe key paths (KVO), and access keys/ivars (KVC). Uses
//! `crate::apple_objects::runtime`, `crate::loader::symbols`, `super::counted`, and `crate::fw`.
//!
//! Submodules own Key-Value Observing (`observing`), Key-Value Coding (`coding`), and method type
//! encodings plus direct instance-variable access (`fields`), and the questions objects answer about
//! their kind (`kind_questions`) and the old `Object` root class (`old_root`), re-exported here so callers use one shared `object` path.
//!
//! Main parts, in order: submodules and public re-exports, imports and constants, public class and
//! exception entry points, shared submodule helpers, and private `NSObject`/`NSProxy` methods.

mod coding;
pub mod fields;
mod kind_questions;
pub mod observing;
mod old_root;

#[cfg(feature = "own_tests")]
mod object_tests;
#[cfg(feature = "own_tests")]
mod observing_tests;

pub use coding::register_collection_coding;
pub use fields::{float_as_double, set_extra_fields, set_extra_method_types, type_codes, Field};
pub use kind_questions::register_kind_questions;
pub use observing::{
    changing, did_change, is_observed_setter, kvo_active, kvo_forget_object, kvo_notify, kvo_object_gone,
    kvo_observes_key, kvo_registrations_naming, observed_setter_key, tells_itself, will_change, SETTERS_ADDED,
};
pub use old_root::define_old_root;

use crate::apple_objects::reflect::get_method_implementation;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::symbols::{leak, leak_cstr, Registry};

/// Instance size (8-byte `isa` pointer only) for root classes `NSObject` and `NSProxy`.
const ROOT_INSTANCE_SIZE: usize = 8;
/// Default placeholder reference count reported by `-[NSObject retainCount]`.
const DEFAULT_RETAIN_COUNT: usize = 1;
/// Number of pointer-sized words in an Objective-C protocol descriptor.
const PROTOCOL_WORD_COUNT: usize = 9;
/// The word of a protocol descriptor that holds its name.
const PROTOCOL_NAME_WORD: usize = 1;
/// The word of a protocol descriptor that holds its required instance methods list.
const PROTOCOL_REQUIRED_INSTANCE_WORD: usize = 3;
/// The word of a protocol descriptor that holds its optional instance methods list.
const PROTOCOL_OPTIONAL_INSTANCE_WORD: usize = 5;
/// Size in bytes of one non-relative `objc_method_description` / `method_t` entry (3 pointers).
const PROTOCOL_METHOD_ENTRY_BYTES: usize = 24;

/// Defines `NSObject` and registers its core, KVO, and KVC instance and class methods.
pub fn define(_: &mut Registry) -> Class {
    let object_class = lock().define_class("NSObject", 0, ROOT_INSTANCE_SIZE);
    methods(
        object_class,
        &[
            ("init", return_self as usize),
            ("self", return_self as usize),
            ("retain", retain as usize),
            ("autorelease", autorelease as usize),
            ("release", release as usize),
            ("dealloc", dealloc as usize),
            ("finalize", nothing as usize),
            ("retainCount", retain_count as usize),
            ("_tryRetain", try_retain as usize),
            ("_isDeallocating", is_deallocating as usize),
            ("allowsWeakReference", allows_weak_reference as usize),
            ("retainWeakReference", retain_weak_reference as usize),
            ("class", class_of_instance as usize),
            ("superclass", superclass_of_instance as usize),
            ("isKindOfClass:", is_kind_of as usize),
            ("isMemberOfClass:", is_member_of as usize),
            ("respondsToSelector:", responds_to as usize),
            ("conformsToProtocol:", conforms_to as usize),
            ("methodForSelector:", method_for_selector as usize),
            ("hash", hash as usize),
            ("isEqual:", is_equal as usize),
            ("description", description as usize),
            ("debugDescription", debug_description as usize),
            ("copy", copy as usize),
            ("setValuesForKeysWithDictionary:", set_values_for_keys as usize),
            ("mutableCopy", mutable_copy as usize),
            ("autoContentAccessingProxy", return_self as usize),
            ("classForArchiver", class_for_archiver as usize),
            ("replacementObjectForArchiver:", return_self_object as usize),
            ("replacementObjectForKeyedArchiver:", return_self_object as usize),
            ("performSelector:", perform as usize),
            ("performSelector:withObject:", perform_with as usize),
            ("performSelector:withObject:withObject:", perform_with_with as usize),
            ("zone", hash_zero as usize),
            (
                "addObserver:forKeyPath:options:context:",
                observing::add_key_observer as usize,
            ),
            ("removeObserver:forKeyPath:", observing::remove_key_observer as usize),
            (
                "removeObserver:forKeyPath:context:",
                observing::remove_key_observer_context as usize,
            ),
            ("willChangeValueForKey:", observing::will_change_value_for_key as usize),
            ("didChangeValueForKey:", observing::did_change_value_for_key as usize),
            (
                "willChangeValueForKey:withSetMutation:usingObjects:",
                observing::will_change_value_for_key as usize,
            ),
            (
                "didChangeValueForKey:withSetMutation:usingObjects:",
                observing::did_change_value_for_key as usize,
            ),
            (
                "willChange:valuesAtIndexes:forKey:",
                observing::will_change_values_at as usize,
            ),
            (
                "didChange:valuesAtIndexes:forKey:",
                observing::did_change_values_at as usize,
            ),
            ("valueForKey:", coding::value_for_key as usize),
            ("setValue:forKey:", coding::set_value_for_key as usize),
            ("valueForKeyPath:", coding::value_for_key_path as usize),
            ("setValue:forKeyPath:", coding::set_value_for_key_path as usize),
            (
                "dictionaryWithValuesForKeys:",
                coding::dictionary_with_values_for_keys as usize,
            ),
            ("valueForUndefinedKey:", coding::value_for_undefined_key as usize),
            (
                "setValue:forUndefinedKey:",
                coding::set_value_for_undefined_key as usize,
            ),
            ("setNilValueForKey:", coding::set_nil_value_for_key as usize),
            ("doesNotRecognizeSelector:", does_not_recognize as usize),
            ("isProxy", answer_no as usize),
            ("forwardingTargetForSelector:", no_forwarding_target as usize),
            ("forwardInvocation:", forward_invocation as usize),
        ],
    );
    class_methods(
        object_class,
        &[
            ("alloc", alloc as usize),
            ("allocWithZone:", alloc_with_zone as usize),
            ("new", new as usize),
            ("init", return_self as usize),
            ("self", return_self as usize),
            ("class", return_self as usize),
            ("superclass", superclass_of_class as usize),
            ("initialize", nothing as usize),
            ("load", nothing as usize),
            ("retain", return_self as usize),
            ("release", nothing as usize),
            ("autorelease", return_self as usize),
            ("retainCount", class_retain_count as usize),
            ("dealloc", nothing as usize),
            ("finalize", nothing as usize),
            ("_tryRetain", class_answer_yes as usize),
            ("_isDeallocating", class_answer_no as usize),
            ("allowsWeakReference", class_answer_yes as usize),
            ("retainWeakReference", class_answer_yes as usize),
            ("copy", return_self as usize),
            ("copyWithZone:", return_self_with as usize),
            ("mutableCopy", return_self as usize),
            ("mutableCopyWithZone:", return_self_with as usize),
            ("zone", hash_zero as usize),
            ("hash", hash as usize),
            ("isEqual:", is_equal as usize),
            ("isKindOfClass:", is_kind_of as usize),
            ("isMemberOfClass:", is_member_of as usize),
            ("isSubclassOfClass:", is_subclass_of as usize),
            ("respondsToSelector:", responds_to as usize),
            ("instancesRespondToSelector:", instances_respond_to as usize),
            ("methodForSelector:", method_for_selector as usize),
            ("instanceMethodForSelector:", instance_method_for_selector as usize),
            ("conformsToProtocol:", class_conforms_to as usize),
            ("description", class_description as usize),
            ("debugDescription", debug_description as usize),
            ("isProxy", class_answer_no as usize),
            ("resolveInstanceMethod:", resolve_nothing as usize),
            ("resolveClassMethod:", resolve_nothing as usize),
            ("forwardingTargetForSelector:", no_forwarding_target as usize),
            ("forwardInvocation:", forward_invocation as usize),
            ("doesNotRecognizeSelector:", does_not_recognize as usize),
            (
                "automaticallyNotifiesObserversForKey:",
                observing::automatically_notifies as usize,
            ),
            (
                "keyPathsForValuesAffectingValueForKey:",
                observing::key_paths_affecting as usize,
            ),
            ("accessInstanceVariablesDirectly", class_answer_yes as usize),
        ],
    );
    super::sweeper::sweep_releasing_class(object_class, |_| {});
    define_protocol_class(object_class);
    object_class
}

static PROTOCOL_CLASS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn define_protocol_class(object_class: Class) {
    let protocol_class = lock().define_class("Protocol", object_class, ROOT_INSTANCE_SIZE);
    PROTOCOL_CLASS.store(protocol_class, std::sync::atomic::Ordering::Relaxed);
    methods(
        protocol_class,
        &[
            ("name", protocol_name as usize),
            ("conformsTo:", protocol_conforms_to as usize),
            ("isEqual:", protocol_is_equal as usize),
            ("hash", protocol_hash as usize),
            ("description", protocol_description as usize),
            ("retain", return_self as usize),
            ("release", nothing as usize),
            ("autorelease", return_self as usize),
            ("retainCount", class_retain_count as usize),
        ],
    );
}

/// Defines `NSProxy`, the alternate root class that forwards everything outside `NSObject` bookkeeping.
///
/// Subclasses override `-methodSignatureForSelector:` and `-forwardInvocation:` to handle forwarded
/// messages; the default implementations throw `NSInvalidArgumentException`.
pub fn define_proxy() -> Class {
    let proxy_class = lock().define_class("NSProxy", 0, ROOT_INSTANCE_SIZE);
    methods(
        proxy_class,
        &[
            ("retain", retain as usize),
            ("autorelease", autorelease as usize),
            ("release", release as usize),
            ("dealloc", dealloc as usize),
            ("finalize", nothing as usize),
            ("retainCount", retain_count as usize),
            ("_tryRetain", try_retain as usize),
            ("_isDeallocating", is_deallocating as usize),
            ("allowsWeakReference", allows_weak_reference as usize),
            ("retainWeakReference", retain_weak_reference as usize),
            ("zone", hash_zero as usize),
            ("self", return_self as usize),
            ("class", class_of_instance as usize),
            ("superclass", superclass_of_instance as usize),
            ("hash", hash as usize),
            ("isEqual:", is_equal as usize),
            ("description", description as usize),
            ("debugDescription", debug_description as usize),
            ("isProxy", answer_yes as usize),
            ("performSelector:", perform as usize),
            ("performSelector:withObject:", perform_with as usize),
            ("performSelector:withObject:withObject:", perform_with_with as usize),
            ("doesNotRecognizeSelector:", does_not_recognize as usize),
            ("methodSignatureForSelector:", proxy_method_signature as usize),
            ("forwardInvocation:", proxy_forward_invocation as usize),
        ],
    );
    class_methods(
        proxy_class,
        &[
            ("alloc", alloc as usize),
            ("allocWithZone:", alloc_with_zone as usize),
            ("class", return_self as usize),
            ("superclass", superclass_of_class as usize),
            ("initialize", nothing as usize),
            ("load", nothing as usize),
            ("respondsToSelector:", responds_to as usize),
            ("instancesRespondToSelector:", instances_respond_to as usize),
            ("isSubclassOfClass:", is_subclass_of as usize),
            ("conformsToProtocol:", class_conforms_to as usize),
            ("description", class_description as usize),
            ("resolveInstanceMethod:", resolve_nothing as usize),
            ("resolveClassMethod:", resolve_nothing as usize),
        ],
    );
    proxy_class
}

/// Defines a new Objective-C subclass of `parent` with the given `instance_size`.
pub fn define_class(name: &str, parent: &str, instance_size: usize) -> Class {
    let mut state = lock();
    let parent_class = state
        .by_name
        .get(parent)
        .copied()
        .unwrap_or_else(|| panic!("parent class {parent} not defined yet"));
    state.define_class(name, parent_class, instance_size)
}

/// Registers a protocol that lists no methods, so classes can say they conform to it.
pub fn register_empty_protocol(name: &str) -> usize {
    register_protocol_methods(name, &[], &[])
}

/// Registers a protocol with optional instance methods discoverable via protocol reflection.
pub fn register_protocol(name: &str, optional_methods: &[(&str, &str)]) -> usize {
    register_protocol_methods(name, &[], optional_methods)
}

/// Registers a protocol with required and optional instance `(selector, type_encoding)` descriptions.
pub fn register_protocol_methods(
    name: &str,
    required_methods: &[(&str, &str)],
    optional_methods: &[(&str, &str)],
) -> usize {
    let mut descriptor = [0usize; PROTOCOL_WORD_COUNT];
    descriptor[0] = PROTOCOL_CLASS.load(std::sync::atomic::Ordering::Relaxed);
    descriptor[PROTOCOL_NAME_WORD] = leak_cstr(name);
    if !required_methods.is_empty() {
        descriptor[PROTOCOL_REQUIRED_INSTANCE_WORD] = build_protocol_method_list(required_methods);
    }
    if !optional_methods.is_empty() {
        descriptor[PROTOCOL_OPTIONAL_INSTANCE_WORD] = build_protocol_method_list(optional_methods);
    }
    runtime::register_protocol(name, leak(descriptor))
}

fn build_protocol_method_list(method_descriptions: &[(&str, &str)]) -> usize {
    let count = method_descriptions.len();
    let mut words = Vec::with_capacity(1 + count * 3);
    words.push(PROTOCOL_METHOD_ENTRY_BYTES | (count << 32));
    for &(selector, encoding) in method_descriptions {
        words.push(leak_cstr(selector));
        words.push(leak_cstr(encoding));
        words.push(0);
    }
    Box::leak(words.into_boxed_slice()).as_ptr() as usize
}

/// Adds instance methods to one of our classes.
pub fn methods(class: Class, list: &[(&str, usize)]) {
    let mut state = lock();
    for (name, implementation) in list {
        let selector = state.sel(name);
        state.add_method(class, selector, *implementation);
    }
}

/// Adds class methods to one of our classes.
pub fn class_methods(class: Class, list: &[(&str, usize)]) {
    let mut state = lock();
    let metaclass = state.classes[&class].partner;
    for (name, implementation) in list {
        let selector = state.sel(name);
        state.add_method(metaclass, selector, *implementation);
    }
}

/// Builds the `NSInvalidArgumentException` Apple's `NSProxy` raises for an unimplemented method.
pub fn proxy_abstract_exception(selector: &str) -> Id {
    let reason = format!("-[NSProxy {selector}] called!");
    exception_named("NSInvalidArgumentException", &reason)
}

/// Builds the `NSInvalidArgumentException` Apple raises when `selector` is unrecognized on `this`.
pub fn unrecognized_selector_exception(this: Id, selector: &str) -> Id {
    let (class_name, is_meta) = {
        let state = lock();
        let class = state.class_of(this);
        (
            state.class_name(class),
            state.classes.get(&class).is_some_and(|record| record.meta),
        )
    };
    let reason = format!(
        "{}[{class_name} {selector}]: unrecognized selector sent to {} {this:#x}",
        if is_meta { "+" } else { "-" },
        if is_meta { "class" } else { "instance" }
    );
    exception_named("NSInvalidArgumentException", &reason)
}

pub fn capitalized(key: &str) -> String {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Reads a directly accessible object ivar backing `key` (host or 32-bit guest), if one exists.
pub fn object_ivar(this: Id, key: &str) -> Option<Id> {
    let field = fields::ivar_for(this, key)?;
    field
        .kind
        .starts_with('@')
        .then(|| fields::read_field(&field))
        .flatten()
}

pub(super) fn exception_named(name: &str, reason: &str) -> Id {
    runtime::send(
        runtime::class_named("NSException"),
        "exceptionWithName:reason:userInfo:",
        &[
            crate::apple::core_data::string::make(name),
            crate::apple::core_data::string::make(reason),
            0,
        ],
    )
}

pub(super) extern "C" fn is_kind_of(this: Id, _: Sel, class: Class) -> bool {
    let state = lock();
    state.is_subclass(state.class_of(this), class)
}

/// Like Apple's `_objc_rootAlloc`: a class with its own `+allocWithZone:` is asked through it.
pub(crate) fn root_alloc(class: Class) -> Id {
    match runtime::imp_for(class, runtime::sel("allocWithZone:")) {
        Some(implementation) if implementation as usize != alloc_with_zone as usize => {
            runtime::send(class, "allocWithZone:", &[0])
        }
        _ => runtime::alloc_instance(class),
    }
}

extern "C" fn alloc(class: Class, _: Sel) -> Id {
    root_alloc(class)
}

extern "C" fn alloc_with_zone(class: Class, _: Sel, _zone: usize) -> Id {
    runtime::alloc_instance(class)
}

extern "C" fn new(class: Class, _: Sel) -> Id {
    let object = runtime::send(class, "alloc", &[]);
    runtime::send(object, "init", &[])
}

extern "C" fn return_self(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn return_self_with(this: Id, _: Sel, _zone: usize) -> Id {
    this
}

extern "C" fn return_self_object(this: Id, _: Sel, _other: Id) -> Id {
    this
}

extern "C" fn class_for_archiver(this: Id, _: Sel) -> Class {
    runtime::send(this, "classForCoder", &[])
}

extern "C" fn nothing(_this: Id, _: Sel) {}

// Reference counting (`counted.rs`): the game's objects and those of our counted classes. Others stay for good.
extern "C" fn retain(this: Id, _: Sel) -> Id {
    super::counted::root_retain(this)
}

extern "C" fn release(this: Id, _: Sel) {
    super::counted::root_release(this);
    super::counted::end_now();
}

extern "C" fn autorelease(this: Id, _: Sel) -> Id {
    super::counted::root_autorelease(this)
}

extern "C" fn dealloc(this: Id, _: Sel) {
    if super::self_counted::counts_itself(this) && !crate::apple_objects::endings::is_ending_in_hook(this) {
        crate::apple_objects::reflect::dispose_object(this);
    }
}

extern "C" fn try_retain(this: Id, _: Sel) -> bool {
    super::counted::root_try_retain(this)
}

extern "C" fn is_deallocating(this: Id, _: Sel) -> bool {
    super::counted::root_is_deallocating(this)
}

extern "C" fn allows_weak_reference(this: Id, _: Sel) -> bool {
    runtime::send(this, "_isDeallocating", &[]) & 0xFF == 0
}

extern "C" fn retain_weak_reference(this: Id, _: Sel) -> bool {
    runtime::send(this, "_tryRetain", &[]) & 0xFF != 0
}

extern "C" fn class_retain_count(_class: Class, _: Sel) -> usize {
    usize::MAX
}

extern "C" fn class_answer_no(_class: Class, _: Sel) -> bool {
    false
}

extern "C" fn retain_count(this: Id, _: Sel) -> usize {
    super::counted::count(this)
        .or_else(|| super::counted::game_count(this))
        .unwrap_or(DEFAULT_RETAIN_COUNT)
}

extern "C" fn class_of_instance(this: Id, _: Sel) -> Class {
    lock().class_of(this)
}

extern "C" fn superclass_of_instance(this: Id, _: Sel) -> Class {
    let state = lock();
    let class = state.class_of(this);
    state.classes.get(&class).map(|record| record.superclass).unwrap_or(0)
}

extern "C" fn superclass_of_class(this: Class, _: Sel) -> Class {
    lock().classes.get(&this).map(|record| record.superclass).unwrap_or(0)
}

extern "C" fn is_member_of(this: Id, _: Sel, class: Class) -> bool {
    lock().class_of(this) == class
}

extern "C" fn is_subclass_of(this: Class, _: Sel, class: Class) -> bool {
    lock().is_subclass(this, class)
}

/// The code of `NSObject`'s own `respondsToSelector:`.
pub(crate) fn plain_responds() -> usize {
    responds_to as usize
}

/// What `NSObject`'s own `respondsToSelector:` says.
pub fn plainly_responds(object: Id, selector: Sel) -> bool {
    responds_to(object, 0 as Sel, selector)
}

extern "C-unwind" fn responds_to(this: Id, _: Sel, selector: Sel) -> bool {
    let class = lock().class_of(this);
    crate::apple_objects::forward::resolve_method(class, selector)
}

extern "C-unwind" fn instances_respond_to(this: Class, _: Sel, selector: Sel) -> bool {
    crate::apple_objects::forward::resolve_method(this, selector)
}

/// The code the object runs for `selector`; for a class, that of its class method.
extern "C-unwind" fn method_for_selector(this: Id, _: Sel, selector: Sel) -> usize {
    let class = lock().class_of(this);
    get_method_implementation(class, selector)
}

extern "C-unwind" fn instance_method_for_selector(this: Class, _: Sel, selector: Sel) -> usize {
    get_method_implementation(this, selector)
}

extern "C" fn conforms_to(this: Id, _: Sel, protocol: usize) -> bool {
    let class = lock().class_of(this);
    let target_class = if lock().classes.get(&class).map(|record| record.meta).unwrap_or(false) {
        this
    } else {
        class
    };
    runtime::conforms(target_class, protocol)
}

extern "C" fn class_conforms_to(this: Class, _: Sel, protocol: usize) -> bool {
    runtime::conforms(this, protocol)
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    this
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let name = {
        let state = lock();
        let class = state.class_of(this);
        state.class_name(class)
    };
    crate::apple::core_data::string::make(&format!("<{name}: {this:#x}>"))
}

/// Answers with the object's own `description`, whichever class wrote that.
extern "C" fn debug_description(this: Id, _: Sel) -> Id {
    runtime::send(this, "description", &[])
}

extern "C" fn class_description(this: Class, _: Sel) -> Id {
    let name = lock().class_name(this);
    crate::apple::core_data::string::make(&name)
}

/// Sends `setValue:forKey:` for each entry; `NSNull` stands for nil, as on Apple.
extern "C" fn set_values_for_keys(this: Id, _: Sel, values: Id) {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    for (key, value) in crate::apple::core_data::collections::dictionary_pairs(values) {
        let value = if value == null { 0 } else { value };
        runtime::send(this, "setValue:forKey:", &[value, key]);
    }
}

extern "C" fn copy(this: Id, _: Sel) -> Id {
    runtime::send(this, "copyWithZone:", &[0])
}

extern "C" fn mutable_copy(this: Id, _: Sel) -> Id {
    runtime::send(this, "mutableCopyWithZone:", &[0])
}

extern "C-unwind" fn perform(this: Id, _: Sel, selector: Sel) -> Id {
    // Goes through `runtime::send` so observed setters announce changes.
    let name = lock().sel_name(selector);
    runtime::send(this, &name, &[])
}

extern "C-unwind" fn perform_with(this: Id, _: Sel, selector: Sel, object: Id) -> Id {
    let name = lock().sel_name(selector);
    runtime::send(this, &name, &[object])
}

extern "C-unwind" fn perform_with_with(this: Id, _: Sel, selector: Sel, first_object: Id, second_object: Id) -> Id {
    let name = lock().sel_name(selector);
    runtime::send(this, &name, &[first_object, second_object])
}

extern "C" fn hash_zero(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn answer_no(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn answer_yes(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn class_answer_yes(_class: Class, _: Sel) -> bool {
    true
}

pub(crate) extern "C" fn resolve_nothing(_class: Class, _: Sel, _selector: Sel) -> bool {
    false
}

extern "C" fn no_forwarding_target(_this: Id, _: Sel, _selector: Sel) -> Id {
    0
}

/// `NSObject`'s `-forwardInvocation:` gives up by sending `-doesNotRecognizeSelector:`.
extern "C" fn forward_invocation(this: Id, _: Sel, invocation: Id) {
    let selector = runtime::send(invocation, "selector", &[]);
    runtime::send(this, "doesNotRecognizeSelector:", &[selector]);
}

/// `-doesNotRecognizeSelector:` raises `NSInvalidArgumentException`, as on Apple.
extern "C" fn does_not_recognize(this: Id, _: Sel, selector: Sel) {
    let name = lock().sel_name(selector);
    crate::apple::core_data::exception::raise(unrecognized_selector_exception(this, &name));
}

extern "C" fn proxy_method_signature(_this: Id, _: Sel, _selector: Sel) -> Id {
    crate::apple::core_data::exception::throw(proxy_abstract_exception("methodSignatureForSelector:"))
}

extern "C" fn proxy_forward_invocation(_this: Id, _: Sel, _invocation: Id) {
    crate::apple::core_data::exception::throw(proxy_abstract_exception("forwardInvocation:"))
}

fn protocol_name_bytes(protocol: Id) -> &'static [u8] {
    if protocol == 0 {
        return b"";
    }
    let pointer =
        unsafe { *((protocol + PROTOCOL_NAME_WORD * std::mem::size_of::<usize>()) as *const *const std::ffi::c_char) };
    if pointer.is_null() {
        return b"";
    }
    unsafe { std::ffi::CStr::from_ptr(pointer) }.to_bytes()
}

extern "C" fn protocol_name(this: Id, _: Sel) -> usize {
    if this == 0 {
        return 0;
    }
    unsafe { *((this + PROTOCOL_NAME_WORD * std::mem::size_of::<usize>()) as *const usize) }
}

extern "C" fn protocol_conforms_to(this: Id, _: Sel, other: Id) -> bool {
    if this == 0 || other == 0 {
        return false;
    }
    let target = String::from_utf8_lossy(protocol_name_bytes(other));
    runtime::protocol_matches(this, &target, 0)
}

extern "C" fn protocol_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if this == 0 || other == 0 {
        return false;
    }
    let protocol_class = PROTOCOL_CLASS.load(std::sync::atomic::Ordering::Relaxed);
    if lock().class_of(other) != protocol_class {
        return false;
    }
    protocol_name_bytes(this) == protocol_name_bytes(other)
}

extern "C" fn protocol_hash(this: Id, _: Sel) -> usize {
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in protocol_name_bytes(this) {
        value ^= u64::from(byte);
        value = value.wrapping_mul(0x0100_0000_01b3);
    }
    value as usize
}

extern "C" fn protocol_description(this: Id, _: Sel) -> Id {
    let name = String::from_utf8_lossy(protocol_name_bytes(this));
    crate::apple::core_data::string::make(&format!("<Protocol: {this:#x} {name}>"))
}
