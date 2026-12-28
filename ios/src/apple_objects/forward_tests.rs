//! Unit tests for 64-bit Objective-C message forwarding and dynamic method resolution.
//!
//! Run by `cargo test` as a companion test module of `apple_objects::forward`. Uses
//! `super::{forward, runtime}`, `crate::loader::{run, symbols}`, and `crate::fw::{object, string}`.
//!
//! Main parts, in order: shared test fixtures and proxy callbacks, proxy target and
//! invocation tests, and resolver refusal, super-send, and metaclass fallback tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use crate::apple::shared::object::class_methods;
use crate::loader::run;
use crate::loader::symbols::leak_cstr;

use super::forward;
use super::runtime::{self, Class, Id, Sel};

const TEST_LABEL_SENTINEL: usize = 0x5150;
const TEST_INSTANCE_SIZE: usize = 16;

static DICTIONARY: AtomicUsize = AtomicUsize::new(0);
static REAL: AtomicUsize = AtomicUsize::new(0);
static UNRECOGNIZED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static RESOLVED_AFTER_NO: AtomicUsize = AtomicUsize::new(0);
static START_SEEN: AtomicUsize = AtomicUsize::new(0);
static REFUSALS: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[own_test]
fn host_proxies_forward_by_target_and_by_invocation() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let target = define_test_class(
        "H64FwdTarget",
        "NSProxy",
        &[("forwardingTargetForSelector:", target_for as usize)],
    );
    let invoker = define_test_class(
        "H64FwdInvoker",
        "NSProxy",
        &[
            ("methodSignatureForSelector:", signature_for as usize),
            ("forwardInvocation:", forward_invocation as usize),
            ("doesNotRecognizeSelector:", does_not_recognize as usize),
        ],
    );
    let real = define_test_class(
        "H64FwdReal",
        "NSObject",
        &[
            ("label", label as usize),
            ("twice:", twice as usize),
            ("rectScaled:", rect_scaled as usize),
        ],
    );
    REAL.store(runtime::alloc_instance(real), Ordering::Relaxed);
    let dictionary = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    runtime::send(
        dictionary,
        "setObject:forKey:",
        &[
            crate::apple::core_data::string::make("value"),
            crate::apple::core_data::string::make("key"),
        ],
    );
    DICTIONARY.store(dictionary, Ordering::Relaxed);
    let (proxy, invoking) = (runtime::alloc_instance(target), runtime::alloc_instance(invoker));
    let selector = runtime::sel;

    let is_proxy: extern "C" fn(Id, Sel) -> bool = message();
    assert!(is_proxy(proxy, selector("isProxy")));
    let object_for_key: extern "C" fn(Id, Sel, Id) -> Id = message();
    let value = object_for_key(
        proxy,
        selector("objectForKey:"),
        crate::apple::core_data::string::make("key"),
    );
    assert_eq!(crate::apple::core_data::string::get(value), "value");

    let get: extern "C" fn(Id, Sel) -> Id = message();
    assert_eq!(get(invoking, selector("label")), TEST_LABEL_SENTINEL);
    let double: extern "C" fn(Id, Sel, f64) -> f64 = message();
    assert_eq!(double(invoking, selector("twice:"), 1.25), 2.5);
    let rect: extern "C" fn(Id, Sel, f64) -> Rect = message();
    assert_eq!(
        rect(invoking, selector("rectScaled:"), 2.0),
        Rect {
            x: 2.0,
            y: 4.0,
            w: 6.0,
            h: 8.0,
        }
    );
    let responds: extern "C" fn(Id, Sel, Sel) -> bool = message();
    assert!(responds(invoking, selector("respondsToSelector:"), selector("twice:")));
    // Our own code tells such a go-between what it says it wants.
    assert!(runtime::responds(invoking, "twice:") && !runtime::responds(invoking, "unheardOf:"));
    let told = runtime::imp_to_tell(invoking, selector("twice:")).expect("passed on");
    // SAFETY: `twice:` takes and gives a number.
    let told: extern "C" fn(Id, Sel, f64) -> f64 = unsafe { std::mem::transmute(told) };
    assert_eq!(told(invoking, selector("twice:"), 4.0), 8.0);

    // No signature: -doesNotRecognizeSelector: gets the selector.
    let unknown: extern "C" fn(Id, Sel, usize) -> usize = message();
    assert_eq!(unknown(invoking, selector("frobnicate:"), 7), 0);
    assert_eq!(*UNRECOGNIZED.lock().unwrap(), ["frobnicate:"]);
}

/// objc4 looks the method up again whatever the resolver returned.
#[own_test]
fn resolver_that_says_no_still_resolves_when_it_added_the_method() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = forwarding_class("H64FwdResolverNo", "NSObject");
    class_methods(class, &[("resolveInstanceMethod:", add_and_say_no as usize)]);
    let object = runtime::alloc_instance(class);
    assert!(runtime::send(object, "respondsToSelector:", &[runtime::sel("fwdAddedAnyway")]) != 0);
    assert_eq!(runtime::send(object, "fwdAddedAnyway", &[]), 42);
}

/// A super send's miss is resolved by the class the lookup started at,
/// not by the receiver's class.
#[own_test]
fn super_send_resolves_against_its_start_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let parent = forwarding_class("H64FwdStartParent", "NSObject");
    class_methods(parent, &[("resolveInstanceMethod:", add_to_start as usize)]);
    let child = crate::apple::shared::object::define_class("H64FwdStartChild", "H64FwdStartParent", TEST_INSTANCE_SIZE);
    let mut receiver = runtime::alloc_instance(child);
    let implementation = forward::after_miss(&mut receiver, parent, runtime::sel("fwdSuperOnly"), 0);
    assert_eq!(
        START_SEEN.load(Ordering::Relaxed),
        parent,
        "resolved against the receiver's class instead of the start class"
    );
    assert_eq!(implementation, Some(answer_42 as usize));
}

/// A resolver that added nothing is not asked again for that class until
/// the class's methods change.
#[own_test]
fn refused_resolution_is_remembered_until_class_gains_method() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = forwarding_class("H64FwdRefusal", "NSObject");
    class_methods(class, &[("resolveInstanceMethod:", refuse as usize)]);
    let mut receiver = runtime::alloc_instance(class);
    let first = runtime::sel("fwdRefusedOne");
    forward::after_miss(&mut receiver, class, first, 0);
    forward::after_miss(&mut receiver, class, first, 0);
    assert_eq!(
        REFUSALS.load(Ordering::Relaxed),
        1,
        "the resolver was asked again for the same refusal"
    );
    let other = runtime::sel("fwdRefusalOther");
    runtime::lock().add_method(class, other, answer_42 as usize);
    forward::after_miss(&mut receiver, class, runtime::sel("fwdRefusedTwo"), 0);
    assert_eq!(
        REFUSALS.load(Ordering::Relaxed),
        2,
        "a method added to the class did not clear its refusals"
    );
}

/// A class-method miss falls back to +resolveInstanceMethod: on the
/// metaclass, as objc4 does.
#[own_test]
fn class_message_falls_back_to_metaclass_resolve_instance_method() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    // A root class: its metaclass is its own isa, so the fallback message
    // reaches this class's own +resolveInstanceMethod:.
    let class = runtime::lock().define_class("H64FwdMetaRoot", 0, TEST_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("resolveClassMethod:", class_resolver_no as usize),
            ("resolveInstanceMethod:", meta_resolver_yes as usize),
            ("methodSignatureForSelector:", no_signature as usize),
            ("doesNotRecognizeSelector:", ignore_selector as usize),
        ],
    );
    let meta = runtime::lock().classes[&class].partner;
    let mut receiver = class;
    let implementation = forward::after_miss(&mut receiver, meta, runtime::sel("fwdMetaOnly"), 0);
    assert_eq!(implementation, Some(answer_42 as usize));
}

extern "C" fn target_for(_: Id, _: Sel, _: Sel) -> Id {
    DICTIONARY.load(Ordering::Relaxed)
}

extern "C" fn signature_for(_: Id, _: Sel, selector: Sel) -> Id {
    let types = match runtime::lock().sel_name(selector).as_str() {
        "label" => "@@:",
        "twice:" => "d@:d",
        "rectScaled:" => "{CGRect={CGPoint=dd}{CGSize=dd}}@:d",
        "respondsToSelector:" => "c@::",
        _ => return 0,
    };
    runtime::send(
        runtime::class_named("NSMethodSignature"),
        "signatureWithObjCTypes:",
        &[leak_cstr(types)],
    )
}

extern "C" fn forward_invocation(_: Id, _: Sel, invocation: Id) {
    runtime::send(invocation, "invokeWithTarget:", &[REAL.load(Ordering::Relaxed)]);
}

extern "C" fn does_not_recognize(_: Id, _: Sel, selector: Sel) {
    let name = runtime::lock().sel_name(selector);
    UNRECOGNIZED.lock().unwrap().push(name);
}

extern "C" fn label(_: Id, _: Sel) -> Id {
    TEST_LABEL_SENTINEL
}

extern "C" fn twice(_: Id, _: Sel, value: f64) -> f64 {
    value * 2.0
}

extern "C" fn rect_scaled(_: Id, _: Sel, scale: f64) -> Rect {
    Rect {
        x: scale,
        y: 2.0 * scale,
        w: 3.0 * scale,
        h: 4.0 * scale,
    }
}

fn define_test_class(name: &str, parent: &str, methods: &[(&str, usize)]) -> Class {
    let class = crate::apple::shared::object::define_class(name, parent, TEST_INSTANCE_SIZE);
    crate::apple::shared::object::methods(class, methods);
    class
}

/// Our objc_msgSend as game code calls it, typed for one message.
fn message<F: Copy>() -> F {
    assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<usize>());
    unsafe { std::mem::transmute_copy(&(runtime::ios_objc_msgSend as usize)) }
}

extern "C" fn answer_42(_: Id, _: Sel) -> usize {
    42
}

extern "C" fn no_signature(_: Id, _: Sel, _: Sel) -> Id {
    0
}

extern "C" fn ignore_selector(_: Id, _: Sel, _: Sel) {}

/// A class that asks for work but says no: forwarding is enabled so a
/// miss ends at -doesNotRecognizeSelector: instead of the missing report.
fn forwarding_class(name: &str, parent: &str) -> Class {
    define_test_class(
        name,
        parent,
        &[
            ("methodSignatureForSelector:", no_signature as usize),
            ("doesNotRecognizeSelector:", ignore_selector as usize),
        ],
    )
}

extern "C" fn add_and_say_no(class: Class, _: Sel, selector: Sel) -> bool {
    RESOLVED_AFTER_NO.fetch_add(1, Ordering::Relaxed);
    runtime::lock().add_method(class, selector, answer_42 as usize);
    false
}

extern "C" fn add_to_start(class: Class, _: Sel, selector: Sel) -> bool {
    START_SEEN.store(class, Ordering::Relaxed);
    runtime::lock().add_method(class, selector, answer_42 as usize);
    true
}

extern "C" fn refuse(_: Class, _: Sel, _: Sel) -> bool {
    REFUSALS.fetch_add(1, Ordering::Relaxed);
    false
}

extern "C" fn class_resolver_no(_: Class, _: Sel, _: Sel) -> bool {
    false
}

extern "C" fn meta_resolver_yes(class: Class, _: Sel, selector: Sel) -> bool {
    runtime::lock().add_method(class, selector, answer_42 as usize);
    true
}
