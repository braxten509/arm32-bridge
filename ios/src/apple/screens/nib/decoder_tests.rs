//! Unit tests for `UINibDecoder`, connections, key-value attributes, nested nibs, and lifecycle.
//!
//! Used by `cargo test` via `super::decoder_tests`. Exercises `super::decoder`,
//! `super::connections`, and `super::loader` using `super::test_support` and
//! `super::archive_tests::scene_controller_nib`.
//!
//! Main parts, in order: decode-selector tests, placeholder/outlet/action/wake tests, UIKit
//! instantiation ordering and button-inset tests, nested nibs, cyclic collections, and coder cleanup.

use std::sync::Mutex;

use super::archive_tests::scene_controller_nib;
use super::decoder::decode_object;
use super::test_support::{
    ask, class_of, coder_for, floats, new_object, nib_from, record, test_classes, Builder, Put, MADE,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::Insets;
use crate::apple_objects::runtime::{self, Id, Sel};

static FINISHED: Mutex<Vec<Id>> = Mutex::new(Vec::new());

fn note_finished(object: Id) {
    FINISHED.lock().unwrap().push(object);
}

#[own_test]
fn nib_coder_answers_every_decode_message() {
    test_classes();
    let mut builder = Builder::new();
    let title = builder.string("hello");
    let three = builder.object("NSNumber", vec![("NS.intval", Put::I8(3))]);
    let four = builder.object("NSNumber", vec![("NS.intval", Put::I32(4))]);
    let items = builder.list("NSMutableArray", &[three, four]);
    let key = builder.string("key");
    let value = builder.object("NSMutableString", vec![("NS.bytes", Put::Data(b"value".to_vec()))]);
    let table = builder.list("NSDictionary", &[key, value]);
    let shared = builder.object("NibTestRecorder", vec![]);
    let mut precise = vec![7];
    precise.extend(0.25f64.to_le_bytes());
    precise.extend(0.75f64.to_le_bytes());
    let first = builder.object(
        "NibTestRecorder",
        vec![
            ("count", Put::I32(7)),
            ("flag", Put::True),
            ("alpha", Put::F32(0.5)),
            ("size", Put::F64(12.5)),
            ("UICenter", Put::Data(floats(6, &[10.0, 20.0]))),
            ("precise", Put::Data(precise)),
            ("UIBounds", Put::Data(floats(6, &[0.0, 0.0, 100.0, 50.0]))),
            ("UIShadowOffset", Put::Data(floats(6, &[1.0, -1.0]))),
            ("title", Put::Ref(title)),
            ("items", Put::Ref(items)),
            ("table", Put::Ref(table)),
            ("shared", Put::Ref(shared)),
            ("blob", Put::Data(vec![1, 2, 3])),
        ],
    );
    let second = builder.object(
        "NibTestRecorder",
        vec![
            ("shared", Put::Ref(shared)),
            ("count", Put::I8(2)),
            ("flag", Put::False),
        ],
    );
    builder.standard_root(&[first, second, shared], &[first, second], &[]);
    let nib = nib_from(&builder.bytes());
    let top = runtime::send(nib, "instantiateWithOwner:options:", &[0, 0]);
    let top = collections::array_items(top);
    assert_eq!(top.len(), 2);
    let (first_record, second_record) = (record(top[0]), record(top[1]));
    assert_eq!(class_of(top[0]), "NibTestRecorder");
    assert_eq!(
        (
            first_record.count,
            first_record.int32,
            first_record.flag,
            first_record.alpha,
            first_record.size
        ),
        (7, 7, true, 0.5, 12.5)
    );
    assert_eq!(first_record.center, Point { x: 10.0, y: 20.0 });
    assert_eq!(first_record.precise, Point { x: 0.25, y: 0.75 });
    assert_eq!(first_record.bounds, Rect::new(0.0, 0.0, 100.0, 50.0));
    assert_eq!(
        first_record.offset,
        Size {
            width: 1.0,
            height: -1.0
        }
    );
    assert_eq!(first_record.title, "hello");
    assert_eq!(first_record.items, [3, 4]);
    assert_eq!(first_record.table, [("key".to_string(), "value".to_string())]);
    assert_eq!(first_record.bytes, [1, 2, 3]);
    assert!(first_record.has_count && !first_record.has_missing);
    // One archive object is one live object, however often it is named.
    assert_ne!(first_record.shared, 0);
    assert_eq!(first_record.shared, second_record.shared);
    assert_eq!(class_of(first_record.shared), "NibTestRecorder");
    assert_eq!((second_record.count, second_record.flag), (2, false));
    assert_eq!(second_record.title, "");
    assert!(
        first_record.awake_order != 0 && second_record.awake_order != 0 && record(first_record.shared).awake_order != 0
    );
}

#[own_test]
fn nib_resolves_placeholders_connects_and_wakes() {
    test_classes();
    let mut builder = Builder::new();
    let owner_proxy = builder.proxy("IBFilesOwner");
    let outside_proxy = builder.proxy("Upstream-1");
    let responder_proxy = builder.proxy("IBFirstResponder");
    let first = builder.object("NibTestRecorder", vec![]);
    let second = builder.object("NibTestRecorder", vec![]);
    let child_name = builder.string("NibTestRecorderChild");
    let original_name = builder.string("NibTestRecorder");
    let swapped = builder.object(
        "UIClassSwapper",
        vec![
            ("UIClassName", Put::Ref(child_name)),
            ("UIOriginalClassName", Put::Ref(original_name)),
        ],
    );
    let missing_name = builder.string("NibTestNoSuchClass");
    let swapped_back = builder.object(
        "UIClassSwapper",
        vec![
            ("UIClassName", Put::Ref(missing_name)),
            ("UIOriginalClassName", Put::Ref(original_name)),
        ],
    );
    let fallen_back = builder.object_with_fallbacks("NibTestAlsoMissing", &["NibTestRecorder"], vec![]);
    let fielded = builder.object("NibTestFielded", vec![]);
    let partner = builder.string("partner");
    let thing = builder.string("thing");
    let extra = builder.string("extra");
    let tapped = builder.string("tapped:");
    let outlet = |builder: &mut Builder, label: usize, source: usize, destination: usize| {
        builder.object(
            "UIRuntimeOutletConnection",
            vec![
                ("UILabel", Put::Ref(label)),
                ("UISource", Put::Ref(source)),
                ("UIDestination", Put::Ref(destination)),
            ],
        )
    };
    let connections = vec![
        outlet(&mut builder, partner, first, second),
        outlet(&mut builder, thing, owner_proxy, first),
        outlet(&mut builder, partner, second, outside_proxy),
        outlet(&mut builder, extra, fielded, first),
        builder.object(
            "UIRuntimeEventConnection",
            vec![
                ("UILabel", Put::Ref(tapped)),
                ("UISource", Put::Ref(second)),
                ("UIDestination", Put::Ref(owner_proxy)),
                ("UIEventMask", Put::I8(64)),
            ],
        ),
        builder.object(
            "UIRuntimeEventConnection",
            vec![
                ("UILabel", Put::Ref(tapped)),
                ("UISource", Put::Ref(first)),
                ("UIDestination", Put::Ref(responder_proxy)),
                ("UIEventMask", Put::I16(4096)),
            ],
        ),
    ];
    builder.standard_root(
        &[
            owner_proxy,
            outside_proxy,
            responder_proxy,
            first,
            second,
            swapped,
            swapped_back,
            fallen_back,
            fielded,
        ],
        &[owner_proxy, first, swapped, swapped_back, fallen_back],
        &connections,
    );
    let owner = new_object("NibTestOwner");
    let outside = new_object("NibTestRecorder");
    let externals = collections::dictionary_from(&[(string::make("Upstream-1"), outside)]);
    let options = collections::dictionary_from(&[(string::make("UINibExternalObjects"), externals)]);
    let nib = nib_from(&builder.bytes());
    let top = collections::array_items(runtime::send(nib, "instantiateWithOwner:options:", &[owner, options]));
    // Placeholders are not in the top-level list.
    assert_eq!(top.len(), 4);
    assert_eq!(class_of(top[0]), "NibTestRecorder");
    assert_eq!(
        class_of(top[1]),
        "NibTestRecorderChild",
        "the swapper makes the game's class"
    );
    assert_eq!(
        class_of(top[2]),
        "NibTestRecorder",
        "a missing class falls back to the original one"
    );
    assert_eq!(
        class_of(top[3]),
        "NibTestRecorder",
        "a missing class falls back to the archive's fallback"
    );
    let (first_object, second_object) = (top[0], record(top[0]).partner);
    assert_ne!(second_object, 0, "the outlet was set through setPartner:");
    assert_eq!(record(owner).thing, first_object, "the owner's outlet was set");
    assert_eq!(
        record(second_object).partner,
        outside,
        "an external object stands in for its placeholder"
    );
    assert_eq!(record(second_object).targets, [(owner, "tapped:".to_string(), 64)]);
    assert_eq!(
        record(first_object).targets,
        [(0, "tapped:".to_string(), 4096)],
        "the first responder is a nil target"
    );
    // Every object wakes after all connections are made; placeholders don't.
    assert_eq!(record(first_object).partner_when_woken, second_object);
    assert_eq!(record(second_object).partner_when_woken, outside);
    for object in &top {
        assert_ne!(record(*object).awake_order, 0, "{} woke", class_of(*object));
    }
    assert_eq!(record(outside).awake_order, 0);
}

/// Instantiates objects in UIKit's order and applies accessibility and key-value settings.
#[own_test]
fn nib_objects_are_made_in_uikits_order_and_get_their_settings() {
    test_classes();
    let mut builder = Builder::new();
    let owner = builder.proxy("IBFilesOwner");
    let plain = builder.object("NibTestOrdered", vec![]);
    let connected = builder.object("NibTestOrdered", vec![]);
    let class_name = builder.string("NibTestOrdered");
    let original = builder.string("UICustomObject");
    let custom = builder.object(
        "UIClassSwapper",
        vec![
            ("UIClassName", Put::Ref(class_name)),
            ("UIOriginalClassName", Put::Ref(original)),
        ],
    );
    let thing = builder.string("thing");
    let outlet = builder.object(
        "UIRuntimeOutletConnection",
        vec![
            ("UILabel", Put::Ref(thing)),
            ("UISource", Put::Ref(owner)),
            ("UIDestination", Put::Ref(connected)),
        ],
    );
    let (path, value) = (builder.string("partner"), builder.string("hello"));
    let pair = builder.object(
        "UINibKeyValuePair",
        vec![
            ("UIObject", Put::Ref(plain)),
            ("UIKeyPath", Put::Ref(path)),
            ("UIValue", Put::Ref(value)),
        ],
    );
    let label = builder.string("Close");
    let access = builder.object(
        "UIRuntimeAccessibilityConfiguration",
        vec![
            ("UIAccessibileObject", Put::Ref(plain)),
            ("UIAccessibilityLabel", Put::Ref(label)),
        ],
    );
    let lists = [
        (
            "UINibObjectsKey",
            builder.list("NSArray", &[owner, plain, connected, custom]),
        ),
        ("UINibTopLevelObjectsKey", builder.list("NSArray", &[plain, custom])),
        ("UINibConnectionsKey", builder.list("NSArray", &[outlet])),
        ("UINibVisibleWindowsKey", builder.list("NSArray", &[])),
        ("UINibKeyValuePairsKey", builder.list("NSArray", &[pair])),
        (
            "UINibAccessibilityConfigurationsKey",
            builder.list("NSArray", &[access]),
        ),
    ];
    builder.root(lists.iter().map(|&(key, list)| (key, Put::Ref(list))).collect());
    MADE.lock().unwrap().clear();
    let nib_owner = new_object("NibTestOwner");
    let top = collections::array_items(runtime::send(
        nib_from(&builder.bytes()),
        "instantiateWithOwner:options:",
        &[nib_owner, 0],
    ));
    assert_eq!(top.len(), 2);
    let made_connected = record(nib_owner).thing;
    let made: Vec<(Id, &str)> = MADE.lock().unwrap().clone();
    assert_eq!(
        made,
        [
            (made_connected, "initWithCoder:"),
            (top[0], "initWithCoder:"),
            (top[1], "init")
        ]
    );
    let set = record(top[0]).partner;
    assert_eq!(
        if set == 0 { String::new() } else { string::get(set) },
        "hello",
        "the user-defined attribute was set"
    );
    assert_eq!(string::get(runtime::send(top[0], "accessibilityLabel", &[])), "Close");
}

/// Decodes button edge insets from 32-bit float archive structs via `-decodeUIEdgeInsetsForKey:`.
#[own_test]
fn nib_button_insets_are_read_from_the_archive() {
    test_classes();
    let mut builder = Builder::new();
    let button = builder.object(
        "UIButton",
        vec![
            ("UIContentEdgeInsets", Put::Data(floats(6, &[15.0, 0.0, 0.0, 0.0]))),
            ("UIImageEdgeInsets", Put::Data(floats(6, &[11.0, 13.0, 91.0, 13.0]))),
        ],
    );
    builder.standard_root(&[button], &[button], &[]);
    let top = collections::array_items(runtime::send(
        nib_from(&builder.bytes()),
        "instantiateWithOwner:options:",
        &[0, 0],
    ));
    let insets = |name: &str| {
        let selector = runtime::sel(name);
        let implementation = runtime::imp_for(top[0], selector).unwrap();
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Insets>(implementation)(top[0], selector) }
    };
    assert_eq!(
        insets("contentEdgeInsets"),
        Insets {
            top: 15.0,
            left: 0.0,
            bottom: 0.0,
            right: 0.0
        }
    );
    assert_eq!(
        insets("imageEdgeInsets"),
        Insets {
            top: 11.0,
            left: 13.0,
            bottom: 91.0,
            right: 13.0
        }
    );
}

/// An outlet with no setter writes the object's `_name` instance variable.
#[own_test]
fn nib_outlet_without_setter_sets_the_field() {
    test_classes();
    let mut builder = Builder::new();
    let fielded = builder.object("NibTestFielded", vec![]);
    let target = builder.object("NibTestRecorder", vec![]);
    let extra = builder.string("extra");
    let outlet = builder.object(
        "UIRuntimeOutletConnection",
        vec![
            ("UILabel", Put::Ref(extra)),
            ("UISource", Put::Ref(fielded)),
            ("UIDestination", Put::Ref(target)),
        ],
    );
    builder.standard_root(&[fielded, target], &[fielded, target], &[outlet]);
    let top = collections::array_items(runtime::send(
        nib_from(&builder.bytes()),
        "instantiateWithOwner:options:",
        &[0, 0],
    ));
    assert_eq!(top.len(), 2);
    assert_eq!(unsafe { *((top[0] + 16) as *const Id) }, top[1]);
}

/// Instantiates a storyboard scene controller nib with storyboard external objects.
#[own_test]
fn nib_instantiates_scene_controller_nib() {
    test_classes();
    let scene = new_object("NibTestOwner");
    let storyboard = new_object("NibTestRecorder");
    let externals = collections::dictionary_from(&[(string::make("UIStoryboardPlaceholder"), storyboard)]);
    let options = collections::dictionary_from(&[(string::make("UINibExternalObjects"), externals)]);
    let top = collections::array_items(runtime::send(
        nib_from(&scene_controller_nib()),
        "instantiateWithOwner:options:",
        &[scene, options],
    ));
    assert_eq!(top.len(), 1, "one controller; the placeholders are left out");
    let controller = top[0];
    assert_eq!(class_of(controller), "NibTestSceneController");
    assert_eq!(
        record(controller).thing,
        storyboard,
        "-setStoryboard: got the placeholder's object"
    );
    assert_eq!(
        record(scene).partner,
        controller,
        "-setSceneViewController: on the owner"
    );
    assert_ne!(record(controller).awake_order, 0);
}

/// A nested nib inside another nib (such as a table cell nib) decodes into a `UINib`.
#[own_test]
fn nib_inside_nib_becomes_nib() {
    test_classes();
    let mut inner = Builder::new();
    let thing = inner.object("NibTestRecorder", vec![("count", Put::I8(5))]);
    inner.standard_root(&[thing], &[thing], &[]);
    let mut builder = Builder::new();
    let bytes = builder.object("NSData", vec![("NS.bytes", Put::Data(inner.bytes()))]);
    let nested = builder.object(
        "UINib",
        vec![
            ("captureEnclosingNIBBundleOnDecode", Put::True),
            ("archiveData", Put::Ref(bytes)),
        ],
    );
    builder.standard_root(&[nested], &[nested], &[]);
    let top = collections::array_items(runtime::send(
        nib_from(&builder.bytes()),
        "instantiateWithOwner:options:",
        &[0, 0],
    ));
    assert_eq!(top.len(), 1);
    assert_eq!(class_of(top[0]), "UINib");
    let cells = collections::array_items(runtime::send(top[0], "instantiateWithOwner:options:", &[0, 0]));
    assert_eq!(cells.len(), 1);
    assert_eq!(record(cells[0]).count, 5);
}

/// A list or dictionary that holds itself decodes as one object without infinite recursion.
#[own_test]
fn nib_collections_that_hold_themselves_decode() {
    let mut builder = Builder::new();
    let name = builder.string("name");
    let list = builder.objects.len();
    builder.object(
        "NSMutableArray",
        vec![
            ("NSInlinedValue", Put::True),
            ("UINibEncoderEmptyKey", Put::Ref(list)),
            ("UINibEncoderEmptyKey", Put::Ref(name)),
        ],
    );
    let table = builder.objects.len();
    builder.object(
        "NSMutableDictionary",
        vec![
            ("NSInlinedValue", Put::True),
            ("UINibEncoderEmptyKey", Put::Ref(name)),
            ("UINibEncoderEmptyKey", Put::Ref(table)),
        ],
    );
    builder.root(vec![("list", Put::Ref(list)), ("table", Put::Ref(table))]);
    let coder = coder_for(&builder);
    let array = decode_object(coder, 0, string::make("list"));
    let items = collections::array_items(array);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0], array);
    assert_eq!(string::get(items[1]), "name");
    assert_eq!(class_of(array), "NSMutableArray");
    let dictionary = decode_object(coder, 0, string::make("table"));
    assert_eq!(collections::dictionary_pairs(dictionary), [(items[1], dictionary)]);
    assert_eq!(class_of(dictionary), "NSMutableDictionary");
}

/// Releases coder state after `-instantiateWithOwner:options:` and notifies object-finished hooks.
#[own_test]
fn nib_coder_is_let_go_after_instantiation() {
    test_classes();
    runtime::on_object_finished(note_finished);
    let mut builder = Builder::new();
    let thing = builder.object("NibTestRecorder", vec![("count", Put::I8(4))]);
    builder.standard_root(&[thing], &[thing], &[]);
    let top = collections::array_items(runtime::send(
        nib_from(&builder.bytes()),
        "instantiateWithOwner:options:",
        &[0, 0],
    ));
    let recorded = record(top[0]);
    assert_eq!(recorded.count, 4);
    assert_ne!(recorded.coder, 0);
    assert_eq!(
        unsafe { *((recorded.coder + 8) as *const usize) },
        0,
        "the coder's state was dropped"
    );
    assert!(
        FINISHED.lock().unwrap().contains(&recorded.coder),
        "the coder was announced as finished"
    );
    assert_eq!(ask::<i64>(recorded.coder, "decodeIntegerForKey:", "count"), 0);
    assert_eq!(ask::<Id>(recorded.coder, "decodeObjectForKey:", "count"), 0);
}
