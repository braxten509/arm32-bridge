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

extern "C" fn plain_root_bounds(_: Id, _: Sel) -> geometry::Rect {
    geometry::Rect::new(1.0, 2.0, 3.0, 4.0)
}

/// Verifies `class_getInstanceMethod` on framework classes reports each class's own type row.
#[test]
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
#[test]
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
}

/// Verifies `class_copyPropertyList` returns category properties before class properties.
#[test]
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
