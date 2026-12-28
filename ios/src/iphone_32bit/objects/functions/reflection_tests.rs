//! Unit tests for Objective-C class, method, and property reflection C functions.
//!
//! Run by `cargo test` as a companion module of `objects::functions`. Exercises per-class
//! framework method type reporting, `instanceMethodForSelector:` / `methodForSelector:` stubs
//! (including `stret` rect returns), and `class_copyPropertyList` ordering with categories.
//! Uses `objects::testing::Fake`, `apple_objects::runtime`, and `apple::graphics::geometry`.
//!
//! Main parts, in order: host helper callbacks, framework type-encoding test, `methodForSelector:`
//! dispatch test, and category property-list metadata test.

use super::super::bridge::{install, Bridge, GuestSide};
use super::super::testing::Fake;
use super::{call_function, Ctx};
use crate::apple::graphics::geometry;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;
use guest32_image::{ClassRo32, ClassTarget, ObjcCategory32, ObjcClass32, ObjcMetadata32, Property32};
use std::sync::{Mutex, Once};

extern "C" fn alloc_host(class: Class, _: Sel) -> Id {
    runtime::alloc_instance(class)
}

extern "C" fn plain_root_bounds(_: Id, selector: Sel) -> geometry::Rect {
    let y = if selector == runtime::sel("alternateBounds") {
        5.0
    } else {
        2.0
    };
    geometry::Rect::new(1.0, y, 3.0, 4.0)
}

/// Verifies `class_getInstanceMethod` on framework classes reports each class's own type row.
#[own_test]
fn framework_methods_report_their_class_own_types() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let context = Ctx { bridge, g: guest };
    let call = |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &read_word).unwrap() as u32
    };
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(guest, name);
    let types = |class_name: &str| {
        let class = call("objc_getClass", &[guest.text(class_name)]);
        let method = call("class_getInstanceMethod", &[class, selector("setTransform:")]);
        let text = guest.read(guest.u32_at(method + 4), 64);
        String::from_utf8_lossy(&text[..text.iter().position(|&byte| byte == 0).unwrap()]).into_owned()
    };
    assert_eq!(types("CALayer"), "v@:{CATransform3D=ffffffffffffffff}");
    assert_eq!(types("UIView"), "v@:{CGAffineTransform=ffffff}");
}

/// Verifies `instanceMethodForSelector:` and `methodForSelector:` return game IMPs or `objc_msgSend` stubs.
#[own_test]
fn method_for_selector_gives_the_game_own_function() {
    {
        let mut state = runtime::lock();
        let class = state.define_class("G32PlainRoot", 0, 16);
        let meta = state.classes[&class].partner;
        let alloc_selector = state.sel("alloc");
        state.add_method(meta, alloc_selector, alloc_host as usize);
        let bounds_selector = state.sel("bounds");
        state.add_method(class, bounds_selector, plain_root_bounds as usize);
    }
    let guest = Fake::new();
    let (class, meta) = (guest.alloc_permanent(20), guest.alloc_permanent(20));
    guest.put_words(class, &[meta]);
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32Timer".into(),
            superclass: ClassTarget::External("G32PlainRoot".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("G32PlainRoot".into()),
            meta_superclass: ClassTarget::External("G32PlainRoot".into()),
            instance: ClassRo32 {
                instance_start: 8,
                instance_size: 8,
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
    guest.code(0x3101, |words| u64::from(words[2]) * 2);
    assert_eq!(
        call(
            "class_addMethod",
            &[class, selector("update:"), 0x3101, guest.text("v12@0:4f8")]
        ),
        1
    );
    let object = call("objc_msgSend", &[class, selector("alloc")]);
    assert_eq!(
        call(
            "objc_msgSend",
            &[class, selector("instanceMethodForSelector:"), selector("update:")]
        ),
        0x3101
    );
    assert_eq!(
        call(
            "objc_msgSend",
            &[object, selector("methodForSelector:"), selector("update:")]
        ),
        0x3101
    );
    // Framework methods return objc_msgSend (or objc_msgSend_stret for struct results).
    let stub = call(
        "objc_msgSend",
        &[class, selector("instanceMethodForSelector:"), selector("description")],
    );
    assert_eq!(
        (stub, guest.function_at(stub).as_deref()),
        (guest.function_address("objc_msgSend"), Some("objc_msgSend"))
    );
    let stret = call(
        "objc_msgSend",
        &[object, selector("methodForSelector:"), selector("bounds")],
    );
    assert_eq!(
        guest.function_at(stret).as_deref(),
        Some("objc_msgSend_stret"),
        "a CGRect result"
    );
    // Invoking the returned stret stub fills the hidden output rect buffer.
    let result = guest.alloc_permanent(16);
    let make_words = |words: Vec<u32>| move |i: u32| words.get(i as usize).copied().unwrap_or(0);
    call_function(
        &context,
        &guest.function_at(stret).unwrap(),
        &make_words(vec![result, object, selector("bounds")]),
    )
    .unwrap();
    let floats: Vec<f32> = (0..4).map(|i| f32::from_bits(guest.u32_at(result + 4 * i))).collect();
    assert_eq!(floats, [1.0, 2.0, 3.0, 4.0]);

    // A saved struct-return IMP keeps its code after the method is replaced,
    // and still receives the caller's selector on an object of a subclass.
    let bounds = selector("bounds");
    let method = call("class_getInstanceMethod", &[class, bounds]);
    let before = call("class_getMethodImplementation_stret", &[class, bounds]);
    assert_eq!(call("method_getImplementation", &[method]), before);
    assert_eq!(call("method_setImplementation", &[method, 0x3101]), before);
    assert_eq!(call("class_getMethodImplementation_stret", &[class, bounds]), 0x3101);
    call_function(
        &context,
        &guest.function_at(before).unwrap(),
        &make_words(vec![result, object, selector("alternateBounds")]),
    )
    .unwrap();
    let floats: Vec<f32> = (0..4).map(|i| f32::from_bits(guest.u32_at(result + 4 * i))).collect();
    assert_eq!(floats, [1.0, 5.0, 3.0, 4.0]);
}

/// Verifies `class_copyPropertyList` returns category properties before class properties.
#[own_test]
fn property_lists_come_from_the_game_metadata() {
    runtime::lock().define_class("G32PropertyRoot", 0, 16);
    let guest = Fake::new();
    let (class, meta) = (guest.alloc_permanent(20), guest.alloc_permanent(20));
    let (bare, bare_meta) = (guest.alloc_permanent(20), guest.alloc_permanent(20));
    guest.put_words(class, &[meta]);
    guest.put_words(bare, &[bare_meta]);
    // Each declaration is a property_t { name, attributes } in the image.
    let property = |name: &str, attributes: &str| Property32 {
        address: guest.words(&[guest.text(name), guest.text(attributes)]),
        name: name.into(),
        attributes: attributes.into(),
    };
    let level = property("level", "Ti,R,N");
    let volume_again = property("volume", "Tf,R,N");
    let class_record = |address: u32, meta_address: u32, name: &str, properties: Vec<Property32>| ObjcClass32 {
        address,
        name: name.into(),
        superclass: ClassTarget::External("G32PropertyRoot".into()),
        meta_address,
        meta_isa: ClassTarget::External("G32PropertyRoot".into()),
        meta_superclass: ClassTarget::External("G32PropertyRoot".into()),
        instance: ClassRo32 {
            instance_start: 8,
            instance_size: 8,
            properties,
            ..Default::default()
        },
        meta: ClassRo32 {
            flags: 1,
            ..Default::default()
        },
    };
    let metadata = ObjcMetadata32 {
        classes: vec![
            class_record(
                class,
                meta,
                "G32Settings",
                vec![
                    property("volume", "Tf,N,V_volume"),
                    property("name", "T@\"NSString\",C,N,V_name"),
                ],
            ),
            class_record(bare, bare_meta, "G32Bare", Vec::new()),
        ],
        categories: vec![ObjcCategory32 {
            address: guest.alloc_permanent(24),
            name: "Extra".into(),
            class: ClassTarget::Local(class),
            instance_methods: Vec::new(),
            class_methods: Vec::new(),
            protocols: Vec::new(),
            instance_properties: vec![level.clone(), volume_again.clone()],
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
    let text = |address: u32| unsafe { runtime::cstr(guest.host_address(address)) };
    let count = guest.words(&[99]);
    let list = call("class_copyPropertyList", &[class, count]);
    assert_eq!(guest.u32_at(count), 4);
    let pointers: Vec<u32> = (0..4).map(|i| guest.u32_at(list + 4 * i)).collect();
    let entries: Vec<(String, String)> = pointers
        .iter()
        .map(|&entry| {
            (
                text(call("property_getName", &[entry])),
                text(call("property_getAttributes", &[entry])),
            )
        })
        .collect();
    assert_eq!(
        entries,
        [
            ("level", "Ti,R,N"),
            ("volume", "Tf,R,N"),
            ("volume", "Tf,N,V_volume"),
            ("name", "T@\"NSString\",C,N,V_name")
        ]
        .map(|(property_name, attributes)| (property_name.to_string(), attributes.to_string()))
    );
    assert_eq!((pointers[0], pointers[1]), (level.address, volume_again.address));
    assert_ne!(
        pointers[1], pointers[2],
        "a redeclared property keeps both declarations"
    );
    assert_eq!(guest.u32_at(list + 16), 0, "the list ends with NULL");
    let again = call("class_copyPropertyList", &[class, 0]);
    assert_ne!(again, list);
    assert_eq!(guest.u32_at(again), guest.u32_at(list));
    assert_eq!(call("class_copyPropertyList", &[bare, count]), 0);
    assert_eq!(guest.u32_at(count), 0);
    assert_eq!(call("class_copyPropertyList", &[meta, count]), 0);
}

#[own_test]
fn dynamic_class_pairs_method_swizzling_and_class_lists_work_on_32bit() {
    crate::loader::run::setup();
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let context = Ctx { bridge, g: guest };
    let call = |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &read_word).unwrap() as u32
    };
    let text = |address: u32| unsafe { runtime::cstr(guest.host_address(address)) };

    let parent = call("objc_getClass", &[guest.text("NSObject")]);
    assert_ne!(parent, 0);
    let dynamic_name = guest.text("Phase3DynamicGuestClass");
    let dynamic_class = call("objc_allocateClassPair", &[parent, dynamic_name, 16]);
    assert_ne!(dynamic_class, 0);
    // Hidden by name until objc_registerClassPair runs.
    assert_eq!(call("objc_getClass", &[dynamic_name]), 0);
    assert_eq!(call("object_getIndexedIvars", &[dynamic_class]), dynamic_class + 20);

    let first_selector = call("sel_registerName", &[guest.text("alpha")]);
    let second_selector = call("sel_registerName", &[guest.text("beta:")]);
    assert_eq!(
        call(
            "class_addMethod",
            &[dynamic_class, first_selector, 0x5101, guest.text("i8@0:4")]
        ),
        1
    );
    assert_eq!(
        call(
            "class_addMethod",
            &[dynamic_class, second_selector, 0x5201, guest.text("v12@0:4@8")]
        ),
        1
    );
    call("objc_registerClassPair", &[dynamic_class]);
    assert_eq!(call("objc_getClass", &[dynamic_name]), dynamic_class);
    assert_eq!(call("objc_getRequiredClass", &[dynamic_name]), dynamic_class);

    // class_copyMethodList lists both methods and method_exchangeImplementations swaps their IMPs.
    let method_count = guest.words(&[0]);
    let method_list = call("class_copyMethodList", &[dynamic_class, method_count]);
    assert_eq!(guest.u32_at(method_count), 2);
    assert_ne!(method_list, 0);
    let first_method = call("class_getInstanceMethod", &[dynamic_class, first_selector]);
    let second_method = call("class_getInstanceMethod", &[dynamic_class, second_selector]);
    assert_eq!(call("method_getNumberOfArguments", &[second_method]), 3);
    assert_eq!(text(call("method_copyReturnType", &[first_method])), "i");
    assert_eq!(text(call("method_copyArgumentType", &[second_method, 2])), "@");

    call("method_exchangeImplementations", &[first_method, second_method]);
    assert_eq!(
        call("class_getMethodImplementation", &[dynamic_class, first_selector]),
        0x5201
    );
    assert_eq!(
        call("class_getMethodImplementation", &[dynamic_class, second_selector]),
        0x5101
    );

    // objc_getClassList includes the dynamically registered class.
    let total = call("objc_getClassList", &[0, 0]);
    assert!(total > 10);
    let class_buffer = guest.alloc(total * 4);
    // Tests running alongside may add classes between the two calls; the count only grows.
    assert!(call("objc_getClassList", &[class_buffer, total]) >= total);
    let listed: Vec<u32> = (0..total).map(|i| guest.u32_at(class_buffer + 4 * i)).collect();
    assert!(listed.contains(&dynamic_class));

    call("objc_disposeClassPair", &[dynamic_class]);
    assert_eq!(call("objc_getClass", &[dynamic_name]), 0);
}
