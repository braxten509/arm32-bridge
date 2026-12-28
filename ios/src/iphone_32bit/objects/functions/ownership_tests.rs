//! Unit tests for ARC ownership, properties, autorelease pools, dealloc teardown, and Foundation C calls.
//!
//! Run by `cargo test` as a companion module of `objects::functions`. Uses `objects::testing::Fake`,
//! `apple_objects::runtime`, and `apple::core_data::string`.
//!
//! Exercises `objc_retain`, `objc_storeStrong`, `objc_getProperty`/`setProperty`, ivar accessors,
//! `objc_autoreleasePoolPush`/`Pop`, associated objects, weak-slot zeroing on dealloc,
//! `NSAllocateObject`, `NSGetSizeAndAlignment`, and `CFStringAppendFormat`.
//!
//! Main parts, in order: counted host-class test fixtures, retain/property/ivar test, thread-local
//! autorelease pool test, dealloc cleanup test, and Foundation allocation/layout/format test.

use super::super::bridge::{install, Bridge, GuestSide};
use super::super::testing::Fake;
use super::{call_function, Ctx};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;
use guest32_image::{ClassRo32, ClassTarget, Ivar32, ObjcClass32, ObjcMetadata32};
use std::sync::{Mutex, Once};

static COUNTS: Mutex<Vec<(Id, &'static str)>> = Mutex::new(Vec::new());

extern "C" fn alloc_host(class: Class, _: Sel) -> Id {
    runtime::alloc_instance(class)
}

extern "C" fn retain_host(this: Id, _: Sel) -> Id {
    COUNTS.lock().unwrap().push((this, "retain"));
    this
}

extern "C" fn release_host(this: Id, _: Sel) {
    COUNTS.lock().unwrap().push((this, "release"));
}

extern "C" fn copy_host(this: Id, _: Sel) -> Id {
    COUNTS.lock().unwrap().push((this, "copy"));
    let class = runtime::lock().class_of(this);
    runtime::alloc_instance(class)
}

extern "C" fn return_same(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn do_nothing(_: Id, _: Sel) {}

fn counted_class() -> Class {
    let mut state = runtime::lock();
    let class = state.define_class("G32Counted", 0, 16);
    let meta = state.classes[&class].partner;
    for (target, name, implementation) in [
        (meta, "alloc", alloc_host as usize),
        (class, "retain", retain_host as usize),
        (class, "release", release_host as usize),
        (class, "copy", copy_host as usize),
        (class, "autorelease", return_same as usize),
    ] {
        let selector = state.sel(name);
        state.add_method(target, selector, implementation);
    }
    class
}

fn events(object: Id) -> Vec<&'static str> {
    COUNTS
        .lock()
        .unwrap()
        .iter()
        .filter(|entry| entry.0 == object)
        .map(|entry| entry.1)
        .collect()
}

#[own_test]
fn runtime_functions_retain_store_properties_classes_and_ivars() {
    let host_class = counted_class();
    let guest = Fake::new();
    let (class, meta) = (guest.alloc_permanent(20), guest.alloc_permanent(20));
    guest.put_words(class, &[meta]);
    let offset_variable = guest.words(&[8]);
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32Holder".into(),
            superclass: ClassTarget::External("G32Counted".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("G32Counted".into()),
            meta_superclass: ClassTarget::External("G32Counted".into()),
            instance: ClassRo32 {
                instance_start: 8,
                instance_size: 16,
                ivars: vec![Ivar32 {
                    offset_address: offset_variable,
                    offset: 8,
                    name: "_thing".into(),
                    type_encoding: "@".into(),
                    alignment: 2,
                    size: 4,
                }],
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, guest, &metadata).unwrap();
    let context = Ctx { bridge, g: guest };
    let call = |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &read_word).unwrap() as u32
    };
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(guest, name);

    // retain/release reach the host object.
    let host = runtime::alloc_instance(host_class);
    let proxy = bridge.lock().unwrap().guest_object(guest, host).unwrap();
    assert_eq!(call("objc_retain", &[proxy]), proxy);
    let slot = guest.words(&[0]);
    call("objc_storeStrong", &[slot, proxy]);
    assert_eq!(guest.u32_at(slot), proxy);
    call("objc_storeStrong", &[slot, 0]);
    assert_eq!(guest.u32_at(slot), 0);
    assert_eq!(events(host), ["retain", "retain", "release"]);

    // Properties read and write the ivar at the given offset.
    let object = call("objc_msgSend", &[class, selector("alloc")]);
    guest.put_words(object + 8, &[proxy]);
    assert_eq!(call("objc_getProperty", &[object, 0, 8, 0]), proxy);
    let other = bridge
        .lock()
        .unwrap()
        .guest_object(guest, runtime::alloc_instance(host_class))
        .unwrap();
    call("objc_setProperty", &[object, 0, 8, other, 0, 1]);
    let copied = guest.u32_at(object + 8);
    assert!(copied != other && copied != 0);
    assert!(events(bridge.lock().unwrap().host_object(other).unwrap()).contains(&"copy"));

    // Classes, superclasses, and ivars.
    let name = guest.text("G32Holder");
    assert_eq!(call("objc_getClass", &[name]), class);
    let framework = call("objc_getClass", &[guest.text("G32Counted")]);
    assert_eq!(call("class_getSuperclass", &[class]), framework);
    assert_eq!(call("objc_getClass", &[guest.text("G32NoSuchClass")]), 0);
    assert_eq!(call("object_getClass", &[object]), class);
    let ivar = call("class_getInstanceVariable", &[class, guest.text("_thing")]);
    assert_eq!(call("ivar_getOffset", &[ivar]), 8);
    assert_eq!(guest.read(call("ivar_getName", &[ivar]), 7), b"_thing\0");
    assert_eq!(call("class_getInstanceSize", &[class]), 16);
    // object_setIvar stores without retaining; object_getIvar reads it back.
    call("object_setIvar", &[object, ivar, proxy]);
    assert_eq!(
        (guest.u32_at(object + 8), call("object_getIvar", &[object, ivar])),
        (proxy, proxy)
    );

    // class_addMethod installs a method answering guest and host messages.
    guest.code(0x3001, |words| u64::from(words[2]) + 1);
    assert_eq!(
        call(
            "class_addMethod",
            &[class, selector("bump:"), 0x3001, guest.text("i12@0:4i8")]
        ),
        1
    );
    assert_eq!(
        call(
            "class_addMethod",
            &[class, selector("bump:"), 0x3001, guest.text("i12@0:4i8")]
        ),
        0
    );
    assert_eq!(call("objc_msgSend", &[object, selector("bump:"), 41]), 42);
    let method = call("class_getInstanceMethod", &[class, selector("bump:")]);
    assert_eq!(guest.u32_at(method + 8), 0x3001);

    // Associated objects are keyed per (object, key).
    call("objc_setAssociatedObject", &[object, 0x77, proxy, 1]);
    assert_eq!(call("objc_getAssociatedObject", &[object, 0x77]), proxy);
    assert_eq!(call("objc_getAssociatedObject", &[object, 0x78]), 0);
}

#[own_test]
fn autorelease_pools_belong_to_their_thread() {
    // Thread 1 pushes, thread 2 pushes, thread 1 pops, then thread 2 pops its own pool.
    fn pool(name: &str, token: u32) -> Result<u64, String> {
        let bridge: &'static Mutex<Bridge> =
            Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
        let words = [token];
        call_function(&Ctx { bridge, g: Fake::new() }, name, &|i| {
            words.get(i as usize).copied().unwrap_or(0)
        })
    }
    let first_token = pool("objc_autoreleasePoolPush", 0).unwrap() as u32;
    let (pushed, popped) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
    let worker = std::thread::spawn(move || {
        let token = pool("objc_autoreleasePoolPush", 0).unwrap() as u32;
        pushed.0.send(()).unwrap();
        popped.1.recv().unwrap();
        pool("objc_autoreleasePoolPop", token)
    });
    pushed.1.recv().unwrap();
    pool("objc_autoreleasePoolPop", first_token).unwrap();
    popped.0.send(()).unwrap();
    assert!(
        worker.join().unwrap().is_ok(),
        "thread B's pool survived thread A's pop"
    );
}

#[own_test]
fn game_object_dealloc_releases_associated_objects_and_clears_weak_references() {
    let host_class = {
        let mut state = runtime::lock();
        let class = state.define_class("G32DyingRoot", 0, 16);
        let meta = state.classes[&class].partner;
        for (target, name, implementation) in [
            (meta, "alloc", alloc_host as usize),
            (class, "retain", retain_host as usize),
            (class, "release", release_host as usize),
            (class, "dealloc", do_nothing as usize),
        ] {
            let selector = state.sel(name);
            state.add_method(target, selector, implementation);
        }
        class
    };
    let guest = Fake::new();
    let (class, meta) = (guest.alloc_permanent(20), guest.alloc_permanent(20));
    guest.put_words(class, &[meta]);
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32Dying".into(),
            superclass: ClassTarget::External("G32DyingRoot".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("G32DyingRoot".into()),
            meta_superclass: ClassTarget::External("G32DyingRoot".into()),
            instance: ClassRo32 {
                instance_start: 8,
                instance_size: 16,
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, guest, &metadata).unwrap();
    let context = Ctx { bridge, g: guest };
    let call = |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &read_word).unwrap() as u32
    };
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(guest, name);
    let object = call("objc_msgSend", &[class, selector("alloc")]);
    let survivor = call("objc_msgSend", &[class, selector("alloc")]);
    let value_host = runtime::alloc_instance(host_class);
    let value = bridge.lock().unwrap().guest_object(guest, value_host).unwrap();
    call("objc_setAssociatedObject", &[object, 0x55, value, 1]);
    assert_eq!(events(value_host), ["retain"]);
    let (weak, moved_from, moved_to, other) = (
        guest.words(&[0]),
        guest.words(&[0]),
        guest.words(&[0]),
        guest.words(&[0]),
    );
    call("objc_initWeak", &[weak, object]);
    call("objc_initWeak", &[moved_from, object]);
    call("objc_moveWeak", &[moved_to, moved_from]);
    call("objc_storeWeak", &[other, survivor]);

    call("objc_msgSend", &[object, selector("dealloc")]);
    assert_eq!(
        events(value_host),
        ["retain", "release"],
        "the associated value was released once"
    );
    assert_eq!(call("objc_getAssociatedObject", &[object, 0x55]), 0);
    assert_eq!(call("objc_loadWeak", &[weak]), 0, "weak references to it read nil");
    assert_eq!(call("objc_loadWeak", &[moved_to]), 0, "including a moved one");
    assert_eq!(
        call("objc_loadWeak", &[other]),
        survivor,
        "a weak reference to another object stays"
    );
}

/// Verifies `NSAllocateObject`, `NSGetSizeAndAlignment`, and `CFStringAppendFormat`.
#[own_test]
fn foundation_allocation_layout_and_format_functions() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    {
        let mut state = runtime::lock();
        let class = state.define_class("G32AllocRoot", 0, 16);
        let meta = state.classes[&class].partner;
        let selector = state.sel("alloc");
        state.add_method(meta, selector, alloc_host as usize);
    }
    let guest = Fake::new();
    let (class, meta) = (guest.alloc_permanent(20), guest.alloc_permanent(20));
    guest.put_words(class, &[meta]);
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32Allocated".into(),
            superclass: ClassTarget::External("G32AllocRoot".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("G32AllocRoot".into()),
            meta_superclass: ClassTarget::External("G32AllocRoot".into()),
            instance: ClassRo32 {
                instance_start: 4,
                instance_size: 12,
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, guest, &metadata).unwrap();
    let context = Ctx { bridge, g: guest };
    let call = |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &read_word).unwrap() as u32
    };

    let zone = call("NSDefaultMallocZone", &[]);
    assert_ne!(zone, 0);
    let object = call("NSAllocateObject", &[class, 40, zone]);
    assert_eq!(guest.u32_at(object), class, "an instance of the game class");
    assert_eq!(guest.read(object + 4, 48), [0; 48], "its own and extra bytes, zeroed");
    let host = bridge.lock().unwrap().host_object(object).expect("a host side");
    assert_eq!(bridge.lock().unwrap().guest_object(guest, host).unwrap(), object);
    let next = guest.alloc(4);
    assert!(
        next >= object + 52,
        "the extra bytes are the object's ({object:#x}, next {next:#x})"
    );

    // NSGetSizeAndAlignment(type, &size, &align) -> the type after it (offsets skipped).
    let (size, align) = (guest.words(&[0]), guest.words(&[0]));
    let types = guest.text("{Pair=cd}12@0");
    let rest = call("NSGetSizeAndAlignment", &[types, size, align]);
    assert_eq!(
        (guest.u32_at(size), guest.u32_at(align), rest),
        (12, 4, types + 11),
        "a double is 4-byte aligned on armv7"
    );
    assert_eq!(
        call("NSGetSizeAndAlignment", &[rest, 0, align]),
        rest + 2,
        "NULL outputs are skipped"
    );
    assert_eq!(guest.u32_at(align), 4);

    // CFStringAppendFormat(string, options, format, ...)
    let mutable = runtime::send(
        runtime::class_named("NSMutableString"),
        "stringWithString:",
        &[string::make("x")],
    );
    let to_guest = |host_id: usize| bridge.lock().unwrap().guest_object(guest, host_id).unwrap();
    let (target, format, word) = (
        to_guest(mutable),
        to_guest(string::make("%d-%@")),
        to_guest(string::make("hi")),
    );
    call("CFStringAppendFormat", &[target, 0, format, 42, word]);
    assert_eq!(string::get(mutable), "x42-hi");

    // CFStringCreateWithFormat(allocator, options, format, ...)
    let created = call("CFStringCreateWithFormat", &[0, 0, format, 99, word]) as u32;
    assert_ne!(created, 0);
    let created_host = bridge.lock().unwrap().host_object_for(guest, created).unwrap();
    assert_eq!(string::get(created_host), "99-hi");
}
