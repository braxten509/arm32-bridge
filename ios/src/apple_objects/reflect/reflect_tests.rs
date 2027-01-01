//! Unit tests for Objective-C reflection, swizzling, runtime class pairs, protocols, and properties.
//!
//! Run by `cargo test` as a companion module of `apple_objects::reflect`. Uses `super`
//! (`reflect::classes`, `reflect::metadata`, `reflect` methods), `super::super::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: test callbacks and class-building helpers, method-swizzling tests,
//! runtime class-pair and hierarchy tests, protocol list tests, and property attribute tests.

use std::ffi::CString;

use crate::loader::symbols::{leak, leak_cstr};

use super::super::runtime::{self, cstr, lock, Class, ClassObject, Id, Sel};
use super::classes::{
    allocate_class_pair, get_meta_class, get_superclass, is_meta_class, read_class_pair, register_class_pair,
};
use super::metadata::{
    attribute_string, get_instance_variable, object_get_indexed_ivars, object_get_ivar, parse_attributes,
};
use super::protocols::{
    add_included_protocol, add_method_description, add_protocol_property, allocate_protocol, get_protocol_property,
    protocol_copy_method_descriptions, protocol_copy_protocols, register_protocol,
};
use super::{add_method, class_read_only, get_instance_method, method_set_implementation, read, replace_method};

/// Swizzling a parent's method after its answer was cached reaches
/// both the parent and a child that inherits it.
#[own_test]
fn set_implementation_reaches_cached_callers() {
    let parent = new_class("ReflectTestParent", 0);
    let child = new_class("ReflectTestChild", parent);
    let selector = runtime::sel("reflectTestValue");
    assert!(add_method(parent, selector, answer_one as usize, 0));
    let object = runtime::alloc_instance(child);
    assert_eq!(call(object, "reflectTestValue"), 1);
    let method = get_instance_method(child, selector);
    assert_ne!(method, 0);
    assert_eq!(method, get_instance_method(parent, selector));
    assert_eq!(
        method_set_implementation(method, answer_two as usize),
        answer_one as usize
    );
    assert_eq!(call(object, "reflectTestValue"), 2);
    assert_eq!(call(runtime::alloc_instance(parent), "reflectTestValue"), 2);
}

/// class_addMethod overrides a parent but refuses a second add;
/// class_replaceMethod swaps it, and the Method handle follows.
#[own_test]
fn add_and_replace_keep_tables_and_handles_in_step() {
    let parent = new_class("ReflectTestBase", 0);
    let child = new_class("ReflectTestDerived", parent);
    let selector = runtime::sel("reflectTestOther");
    assert!(add_method(parent, selector, answer_one as usize, 0));
    let object = runtime::alloc_instance(child);
    assert_eq!(call(object, "reflectTestOther"), 1);
    assert!(add_method(child, selector, answer_two as usize, 0));
    assert!(!add_method(child, selector, answer_three as usize, 0));
    assert_eq!(call(object, "reflectTestOther"), 2);
    let method = get_instance_method(child, selector);
    assert_eq!(
        replace_method(child, selector, answer_three as usize, 0),
        answer_two as usize
    );
    assert_eq!(call(object, "reflectTestOther"), 3);
    assert_eq!(
        unsafe { (*(method as *const runtime::MethodObject)).imp },
        answer_three as usize
    );
    assert_eq!(call(runtime::alloc_instance(parent), "reflectTestOther"), 1);
}

/// A class made at run time is hidden until registered, and its class
/// object has room for the extra bytes asked for.
#[own_test]
fn class_pairs_register_and_give_extra_bytes() {
    let name = CString::new("ReflectTestMade").unwrap();
    let class = allocate_class_pair(0, name.as_ptr(), 32);
    assert_ne!(class, 0);
    assert_eq!(runtime::class_named("ReflectTestMade"), 0);
    register_class_pair(class);
    assert_eq!(runtime::class_named("ReflectTestMade"), class);
    assert_eq!(allocate_class_pair(0, name.as_ptr(), 0), 0);
    assert!(!is_meta_class(class));
    let meta = get_meta_class(name.as_ptr());
    assert!(is_meta_class(meta));
    assert_eq!(
        object_get_indexed_ivars(class),
        class + std::mem::size_of::<ClassObject>()
    );
}

/// Code that copies a compiled class into a new pair reads where the
/// parent's fields end, writes its own field list and final size, then
/// registers; objects then get that size and the field is found.
#[own_test]
fn copied_class_metadata_sets_sizes() {
    let parent = lock().define_class("ReflectTestSized", 0, 24);
    let name = CString::new("ReflectTestCopied").unwrap();
    let class = allocate_class_pair(parent, name.as_ptr(), 0);
    let read_only = class_read_only(class);
    let meta = lock().classes[&class].partner;
    unsafe {
        assert_eq!((read::<u32>(read_only + 4), read::<u32>(read_only + 8)), (24, 24));
        assert_eq!(
            (
                read::<u32>(class_read_only(meta) + 4),
                read::<u32>(class_read_only(meta) + 8)
            ),
            (40, 40)
        );
        // ivar_list_t { entsize 32, count 1 } + ivar_t { offset*, name, type, alignment 3, size 8 }
        let ivars = leak([
            32 | (1usize << 32),
            leak(24i32),
            leak_cstr("_extra"),
            leak_cstr("@"),
            3 | (8usize << 32),
        ]);
        *((read_only + 48) as *mut usize) = ivars;
        *((read_only + 8) as *mut u32) = 32;
        register_class_pair(class);
        assert_eq!(lock().classes[&class].instance_size, 32);
        let object = runtime::alloc_instance(class);
        *((object + 24) as *mut usize) = 0x1234;
        assert_eq!(object_get_indexed_ivars(object), object + 32);
        let field = CString::new("_extra").unwrap();
        let ivar = get_instance_variable(class, field.as_ptr());
        assert_eq!(ivar, ivars + 8);
        assert_eq!(object_get_ivar(object, ivar), 0x1234);
    }
}

/// Every hierarchy's metaclasses point at its own root metaclass, and a
/// compiler-laid-out root class can be read in.
#[own_test]
fn root_classes_keep_their_own_hierarchy() {
    let root_name = CString::new("ReflectTestRootA").unwrap();
    let root = allocate_class_pair(0, root_name.as_ptr(), 0);
    let sizes = |class: Class| unsafe {
        (
            read::<u32>(class_read_only(class) + 4),
            read::<u32>(class_read_only(class) + 8),
        )
    };
    let first_meta = lock().classes[&root].partner;
    assert_eq!(sizes(root), (0, 8));
    assert_eq!(sizes(first_meta), (40, 40));
    // The root metaclass grows (as class_addIvar on it would); its
    // children's metaclasses start and end where it ends.
    unsafe { *((class_read_only(first_meta) + 8) as *mut u32) = 64 };
    register_class_pair(root);
    let child = new_class("ReflectTestRootAChild", root);
    let child_meta = lock().classes[&child].partner;
    assert_eq!(sizes(child_meta), (64, 64));
    assert_eq!(object_get_indexed_ivars(child), child + 64);
    let other = new_class("ReflectTestRootB", 0);
    let (root_meta, child_meta, other_meta) = {
        let runtime = lock();
        (
            runtime.classes[&root].partner,
            runtime.classes[&child].partner,
            runtime.classes[&other].partner,
        )
    };
    assert_eq!(isa(root_meta), root_meta);
    assert_eq!(get_superclass(root_meta), root);
    assert_eq!(isa(child_meta), root_meta);
    assert_eq!(isa(other_meta), other_meta);
    assert_ne!(other_meta, root_meta);

    // class_ro_t words: flags | instance_start << 32, instance_size, ivar_layout, name, ...
    let name = leak_cstr("ReflectTestReadRoot");
    let class_ro_words = leak([2usize, 8, 0, name, 0, 0, 0, 0, 0]);
    let meta_ro_words = leak([3usize, 40, 0, name, 0, 0, 0, 0, 0]);
    let class = leak(ClassObject {
        isa: 0,
        superclass: 0,
        cache: 0,
        vtable: 0,
        data: class_ro_words,
    });
    let meta = leak(ClassObject {
        isa: 0,
        superclass: class,
        cache: 0,
        vtable: 0,
        data: meta_ro_words,
    });
    unsafe {
        (*(class as *mut ClassObject)).isa = meta;
        (*(meta as *mut ClassObject)).isa = meta;
    }
    assert_eq!(read_class_pair(class, 0), class);
    assert_eq!(runtime::class_named("ReflectTestReadRoot"), class);
    assert!(is_meta_class(meta));
    assert_eq!(get_superclass(meta), class);
    let selector = runtime::sel("reflectTestRootValue");
    assert!(add_method(class, selector, answer_two as usize, 0));
    assert_eq!(call(runtime::alloc_instance(class), "reflectTestRootValue"), 2);
}

/// A class that Swift lays out while running is laid out once, by its first message and before `+initialize`.
///
/// Without this its fields all lie at 0 and overwrite the object's own class.
#[own_test]
fn swift_prepares_classes_before_their_first_use() {
    use std::sync::Mutex;

    static STEPS: Mutex<Vec<(&str, Class)>> = Mutex::new(Vec::new());
    extern "C" fn set_up(class: Class, _nothing: usize) -> Class {
        // Swift asks for the class itself again on the way.
        runtime::ensure_initialized(class);
        STEPS.lock().unwrap().push(("set up", class));
        class
    }
    extern "C" fn initialize(class: Class, _: Sel) {
        STEPS.lock().unwrap().push(("initialize", class));
    }

    let name = leak_cstr("ReflectTestSwiftRoot");
    // As `objc_readClassPair` gets it, with the flag (64) and the function behind the list of properties.
    let class_ro_words = leak([2usize | 64, 8, 0, name, 0, 0, 0, 0, 0, set_up as usize]);
    let meta_ro_words = leak([3usize, 40, 0, name, 0, 0, 0, 0, 0, 0]);
    let object = |superclass, data| {
        leak(ClassObject {
            isa: 0,
            superclass,
            cache: 0,
            vtable: 0,
            data,
        })
    };
    let class = object(0, class_ro_words);
    let meta = object(class, meta_ro_words);
    unsafe {
        (*(class as *mut ClassObject)).isa = meta;
        (*(meta as *mut ClassObject)).isa = meta;
    }
    assert_eq!(read_class_pair(class, 0), class);
    assert!(add_method(meta, runtime::sel("initialize"), initialize as usize, 0));
    assert!(STEPS.lock().unwrap().is_empty(), "laid out before anyone used it");
    for _ in 0..2 {
        runtime::ensure_initialized(class);
    }
    assert_eq!(*STEPS.lock().unwrap(), [("set up", class), ("initialize", class)]);
}

/// A new method's type string is the runtime's own copy.
#[own_test]
fn method_types_outlive_the_callers_buffer() {
    let class = new_class("ReflectTestTypes", 0);
    let (added, replaced) = (runtime::sel("reflectTestAdded"), runtime::sel("reflectTestReplaced"));
    let mut buffer = *b"v@:\0";
    assert!(add_method(class, added, answer_one as usize, buffer.as_ptr() as usize));
    assert_eq!(
        replace_method(class, replaced, answer_two as usize, buffer.as_ptr() as usize),
        0
    );
    buffer.copy_from_slice(b"XXX\0");
    std::hint::black_box(&buffer);
    for selector in [added, replaced] {
        let method = get_instance_method(class, selector);
        let types = unsafe { (*(method as *const runtime::MethodObject)).types };
        assert_eq!(unsafe { cstr(types) }, "v@:");
    }
}

/// A protocol built while running is not known until registered, then reads back as a compiled one
/// does, and no longer changes.
#[own_test]
fn protocol_built_while_running_reads_back() {
    let parent = allocate_protocol(c"ReflectTestBuiltBase".as_ptr());
    add_protocol_property(parent, c"inherited".as_ptr(), 0, 0, 1, 1);
    register_protocol(parent);
    let built = allocate_protocol(c"ReflectTestBuilt".as_ptr());
    assert_eq!(runtime::protocol_named("ReflectTestBuilt"), 0);
    add_included_protocol(built, parent);
    add_method_description(built, runtime::sel("first"), c"v@:".as_ptr(), 1, 1);
    add_method_description(built, runtime::sel("second:"), c"v@:@".as_ptr(), 1, 1);
    register_protocol(built);
    add_method_description(built, runtime::sel("late"), c"v@:".as_ptr(), 1, 1);
    assert_eq!(runtime::protocol_named("ReflectTestBuilt"), built);
    assert_eq!(allocate_protocol(c"ReflectTestBuilt".as_ptr()), 0, "the name is taken");

    let mut count = 0u32;
    let list = protocol_copy_method_descriptions(built, 1, 1, &mut count);
    assert_eq!(count, 2);
    let words = unsafe { std::slice::from_raw_parts(list as *const usize, 4) };
    let text = |at: usize| unsafe { cstr(words[at]) };
    assert_eq!(
        [text(0), text(1), text(2), text(3)],
        ["first", "v@:", "second:", "v@:@"]
    );
    unsafe { libc::free(list as *mut _) };
    assert_ne!(get_protocol_property(built, c"inherited".as_ptr(), 1, 1), 0);
    assert_eq!(get_protocol_property(built, c"inherited".as_ptr(), 1, 0), 0);
}

/// protocol_t { isa, name, protocols, instanceMethods, classMethods, optional... }
#[own_test]
fn protocol_lists_are_copied() {
    let child = leak([0usize, leak_cstr("ReflectTestChildProtocol"), 0, 0, 0, 0, 0, 0, 0]);
    let entry = |name: &str, types: &str| [leak_cstr(name), leak_cstr(types), 0];
    let (first, second) = (entry("reflectFirst", "v@:"), entry("reflectSecond:", "v@:@"));
    let methods = leak([24 | (2usize << 32), first[0], first[1], 0, second[0], second[1], 0]);
    let included = leak([1usize, child]);
    let protocol = leak([
        0usize,
        leak_cstr("ReflectTestProtocol"),
        included,
        methods,
        0,
        0,
        0,
        0,
        0,
    ]);
    let mut count = 99u32;
    let list = protocol_copy_method_descriptions(protocol, 1, 1, &mut count);
    assert_eq!(count, 2);
    unsafe {
        // Two pairs, then the zeroed pair that ends the list.
        let pairs = std::slice::from_raw_parts(list as *const usize, 6);
        assert_eq!(
            pairs,
            [
                runtime::sel("reflectFirst"),
                first[1],
                runtime::sel("reflectSecond:"),
                second[1],
                0,
                0
            ]
        );
        libc::free(list as *mut _);
    }
    assert_eq!(protocol_copy_method_descriptions(protocol, 0, 1, &mut count), 0);
    assert_eq!(count, 0);
    let list = protocol_copy_protocols(protocol, &mut count);
    assert_eq!(count, 1);
    assert_eq!(
        unsafe { std::slice::from_raw_parts(list as *const usize, 2) },
        [child, 0]
    );
    unsafe { libc::free(list as *mut _) };
}

#[own_test]
fn property_attributes_round_trip() {
    let pairs = vec![
        ("T".to_string(), "@\"NSString\"".to_string()),
        ("C".to_string(), String::new()),
        ("custom".to_string(), "x".to_string()),
        ("V".to_string(), "_title".to_string()),
    ];
    let text = attribute_string(&pairs);
    assert_eq!(text, "T@\"NSString\",C,\"custom\"x,V_title");
    assert_eq!(parse_attributes(&text), pairs);
}

extern "C" fn answer_one(_: Id, _: Sel) -> usize {
    1
}

extern "C" fn answer_two(_: Id, _: Sel) -> usize {
    2
}

extern "C" fn answer_three(_: Id, _: Sel) -> usize {
    3
}

fn new_class(name: &str, superclass: Class) -> Class {
    let raw_name = CString::new(name).unwrap();
    let class = allocate_class_pair(superclass, raw_name.as_ptr(), 0);
    register_class_pair(class);
    class
}

fn call(object: Id, name: &str) -> usize {
    runtime::send(object, name, &[])
}

fn isa(object: usize) -> usize {
    unsafe { (*(object as *const ClassObject)).isa }
}
